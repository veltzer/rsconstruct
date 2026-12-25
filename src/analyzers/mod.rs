//! Dependency analyzers for scanning source files and adding dependencies to the build graph.
//!
//! Analyzers are separate from processors - they run after product discovery to add
//! dependency information (like header files for C/C++ or imports for Python).

mod cpp;
mod icpp;
mod markdown;
pub mod python;
mod sass;
mod tera;

use crate::deps_cache::{AnalyzerId, DepsCache, DepsCacheStats, Validation};
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::processor::{format_command, run_command_capture};
use anyhow::{Context, Result};
use indicatif::ProgressBar;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Trait for dependency analyzers that scan source files and add dependencies to the graph.
///
/// Analyzers run after processors have discovered products. They scan source files
/// to find dependencies (like #include for C/C++ or import for Python) and add
/// them to the appropriate products in the graph.
///
/// Must be Sync + Send for potential parallel execution.
pub trait DepAnalyzer: Sync + Send {
    /// Human-readable description of what this analyzer does.
    fn description(&self) -> &str;

    /// Whether this analyzer is active. Default true; override to respect
    /// the `enabled` field on an analyzer's config struct.
    fn enabled(&self) -> bool {
        true
    }

    /// Auto-detect if this analyzer is relevant for the project.
    /// Called with the file index to check for relevant file types.
    fn auto_detect(&self, file_index: &FileIndex) -> bool;

    /// Return the source path this analyzer would scan for the given product,
    /// or None if the product is not relevant. For most analyzers that is the
    /// product's primary input when it has the right extension; the default
    /// [`match_sources`](Self::match_sources) scans exactly this one source.
    fn match_product(&self, product: &Product) -> Option<PathBuf>;

    /// Every source this analyzer scans for the product, in input order.
    /// The default is the one source `match_product` returns. An analyzer
    /// whose products can carry several scannable inputs (a `cc.yaml`
    /// manifest at `inputs[0]` with the C sources it lists after it)
    /// overrides this to scan each of them: every source keeps its own
    /// deps-cache entry, and the product gets the union of what they
    /// depend on. The framework (`Analysis`) only ever calls this one.
    fn match_sources(&self, product: &Product) -> Vec<PathBuf> {
        self.match_product(product).into_iter().collect()
    }

    /// Count how many (product, source) pairs this analyzer would scan:
    /// the progress-bar total, which ticks once per product per source.
    /// Default impl sums `match_sources` over the products; override only
    /// if a cheaper count is available.
    fn count_matches(&self, graph: &BuildGraph) -> usize {
        graph
            .products()
            .iter()
            .map(|p| self.match_sources(p).len())
            .sum()
    }

    /// Return the source paths this analyzer would scan, one entry per
    /// (product, source) pair. Used to announce how many unique files the
    /// dependency phase will check. Default impl iterates over products and
    /// collects each `match_sources` result.
    fn matching_sources(&self, graph: &BuildGraph) -> Vec<PathBuf> {
        graph
            .products()
            .iter()
            .flat_map(|p| self.match_sources(p))
            .collect()
    }

    /// Scan one source file (a `match_product` result) for its dependencies.
    ///
    /// Report in `ScanResult::absent` every path the resolution probed and
    /// found missing before settling on its answer — the deps cache drops
    /// the entry once one of them appears. Iterating products, the deps
    /// cache and applying the result to the graph are the framework's job
    /// (see [`Analysis::analyze_graph`]).
    fn scan(
        &self,
        ctx: &crate::build_context::BuildContext,
        source: &Path,
        file_index: &FileIndex,
    ) -> Result<ScanResult>;

    /// Rescan every source on every run instead of trusting the deps cache.
    /// For an analyzer whose result depends on something an entry does not
    /// record: not a dependency's content, not an `absent` path, not a
    /// [`Probe`]. Prefer reporting that state as a probe; this costs a full
    /// scan of every source on every build.
    fn always_rescan(&self) -> bool {
        false
    }

    /// Answer `query` — one this analyzer's `scan` reported in
    /// `ScanResult::probes` — from the state as it is now. The deps cache
    /// asks on every lookup and drops the entry when the answer differs
    /// from the one the scan got, so this must read the state exactly as
    /// the scan does. Only called with queries the analyzer itself issued;
    /// the default is for the analyzers that issue none.
    fn probe(&self, _ctx: &crate::build_context::BuildContext, query: &str) -> Result<String> {
        anyhow::bail!("this analyzer answers no probes (asked {query:?})")
    }

    /// Everything besides file contents that decides what `scan` resolves:
    /// the analyzer's configuration and any search paths it resolves at run
    /// time (pkg-config, include-path commands). Hashed into the
    /// fingerprint every deps-cache entry is stored under, so a config
    /// change rescans instead of trusting lists resolved the old way.
    fn fingerprint_parts(&self, ctx: &crate::build_context::BuildContext) -> Result<Vec<String>>;

    /// Recompute the hash pieces this analyzer would contribute for `source`,
    /// without touching the build graph or the deps cache. Used by
    /// `analyzer show files <path> --hash-pieces` to surface the non-content
    /// state (resolved glob sets, embedded shell commands, etc.) that an
    /// analyzer mixes into a product's cache key.
    ///
    /// The default impl returns `None`, meaning "this analyzer does not
    /// contribute hash pieces" (most don't — only Tera does today). Override
    /// when the analyzer's `analyze` populates `ScanResult.hash_pieces`.
    fn scan_hash_pieces(
        &self,
        _ctx: &crate::build_context::BuildContext,
        _source: &Path,
    ) -> Result<Option<Vec<String>>> {
        Ok(None)
    }
}

/// Query pkg-config for include paths from the given packages.
/// Uses `pkg-config --cflags-only-I` and strips the `-I` prefix.
/// Returns an empty list if `packages` is empty.
///
/// Any failure is an error — pkg-config missing, an unknown package, a
/// non-zero exit. These used to be printed and skipped, which left the
/// analyzer resolving headers without the package's include directories:
/// those headers silently dropped out of every dependency list, so editing
/// one rebuilt nothing, and the build stayed green.
///
/// - `tag`: prefix for log messages (e.g., "cpp" or "icpp")
/// - `packages`: pkg-config package names to query
/// - `verbose`: whether to emit diagnostic messages to stderr
pub fn query_pkg_config_include_paths(
    ctx: &crate::build_context::BuildContext,
    tag: &str,
    packages: &[String],
    verbose: bool,
) -> Result<Vec<PathBuf>> {
    if packages.is_empty() {
        return Ok(Vec::new());
    }

    let mut cmd = Command::new("pkg-config");
    cmd.arg("--cflags-only-I");
    cmd.args(packages);

    if verbose {
        eprintln!("[{}] Querying pkg-config: {}", tag, format_command(&cmd));
    }

    let output = run_command_capture(&crate::invocation::Invocation::outside(ctx), &cmd)
        .with_context(|| format!("[{tag}] Failed to run {}", format_command(&cmd)))?;
    if !output.status.success() {
        anyhow::bail!(
            "[{}] {} failed ({}): {}",
            tag,
            format_command(&cmd),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    // A package with no -I flags (its headers live in a default directory)
    // is a valid answer, not a failure.
    let paths: Vec<PathBuf> = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|flag| flag.strip_prefix("-I").map(PathBuf::from))
        .collect();

    if verbose && !paths.is_empty() {
        eprintln!(
            "[{}] Found {} include paths from pkg-config",
            tag,
            paths.len()
        );
    }

    Ok(paths)
}

/// Run each command in `commands` via `sh -c` and collect its stdout
/// (trimmed) as an include path.
///
/// Every command must succeed and print an existing directory; anything
/// else — an empty entry, a failure, empty output, a path that is not a
/// directory — is an error naming the command. These used to be skipped
/// with a warning (the last only under `-v`), with the same silent loss of
/// dependencies as a failed pkg-config query.
///
/// - `tag`: prefix for log messages (e.g., "cpp" or "icpp")
/// - `commands`: shell command strings to run
/// - `verbose`: whether to emit diagnostic messages to stderr
pub fn run_include_path_commands(
    ctx: &crate::build_context::BuildContext,
    tag: &str,
    commands: &[String],
    verbose: bool,
) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for cmd_str in commands {
        if cmd_str.trim().is_empty() {
            anyhow::bail!("[{tag}] include_path_commands has an empty entry");
        }

        // Run via shell to support shell syntax (command substitution, etc.)
        let mut cmd = Command::new("sh");
        cmd.arg("-c");
        cmd.arg(cmd_str);

        if verbose {
            eprintln!("[{tag}] Running include path command: sh -c '{cmd_str}'");
        }

        let output = run_command_capture(&crate::invocation::Invocation::outside(ctx), &cmd)
            .with_context(|| format!("[{tag}] Failed to run include path command '{cmd_str}'"))?;
        if !output.status.success() {
            anyhow::bail!(
                "[{}] Include path command '{}' failed ({}): {}",
                tag,
                cmd_str,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }

        let path_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if path_str.is_empty() {
            anyhow::bail!("[{tag}] Include path command '{cmd_str}' printed nothing");
        }
        let path = PathBuf::from(&path_str);
        if !path.is_dir() {
            anyhow::bail!(
                "[{tag}] Include path command '{cmd_str}' printed '{path_str}', which is not a directory"
            );
        }
        if verbose {
            eprintln!(
                "[{}] Added include path from command: {}",
                tag,
                path.display()
            );
        }
        paths.push(path);
    }

    if verbose && !paths.is_empty() {
        eprintln!(
            "[{}] Found {} include paths from commands",
            tag,
            paths.len()
        );
    }

    Ok(paths)
}

/// Return the include paths cached in `cell`, resolving them with
/// `resolve` on first use. A failed resolution is returned, not cached:
/// analysis stops at the first error anyway (`Analysis::new` resolves them
/// through `fingerprint_parts` before any file is scanned).
pub fn cached_include_paths(
    cell: &std::sync::OnceLock<Vec<PathBuf>>,
    resolve: impl FnOnce() -> Result<Vec<PathBuf>>,
) -> Result<&[PathBuf]> {
    if let Some(paths) = cell.get() {
        return Ok(paths);
    }
    let paths = resolve()?;
    Ok(cell.get_or_init(|| paths))
}

/// Result of scanning a single source file: a list of dependency paths and
/// a list of structured pieces mixed into each affected product's `config_hash`.
///
/// `hash_pieces` is for analyzer state that must invalidate the cache key but
/// is *not* a file content (e.g. the sorted set of paths matching a glob
/// pattern, or the literal text of a shell command embedded in a template).
/// Each piece is a `kind:body` string; the order is determined by the analyzer
/// and must be stable across runs. The pieces are joined with `|` and mixed
/// into the existing `config_hash`, so adding/removing entries from the set or
/// rewording the command flips the key even when no individual input file's
/// content changed.
///
/// The pieces are also surfaced via `rsconstruct analyzer show files <path>
/// --hash-pieces` so users can see exactly what non-content state the analyzer
/// is tracking for a given source.
///
/// `absent` lists the paths resolution probed and found missing on the way
/// to `deps` (an earlier include directory, the `.py` candidate before the
/// package `__init__.py`). If one of them appears later it may shadow what
/// was found, so the deps cache treats the entry as stale.
///
/// `probes` lists everything else the scan read that is no file's content
/// (see [`Probe`]). Whatever `deps` or `hash_pieces` owe to such state must
/// be covered by a probe, or the cached result outlives the state it was
/// computed from.
#[derive(Debug, Default)]
pub struct ScanResult {
    pub deps: Vec<PathBuf>,
    pub hash_pieces: Vec<String>,
    pub absent: Vec<PathBuf>,
    pub probes: Vec<Probe>,
}

/// One read of state that is not a file's content, made while scanning: the
/// set of paths matching a glob, the files git tracks under a pathspec, the
/// current year. `query` names what was read, in whatever form the
/// analyzer's own `DepAnalyzer::probe` understands; `answer` is what came
/// back. The deps cache stores both and trusts the entry only while the
/// analyzer still gives the same answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub query: String,
    pub answer: String,
}

impl ScanResult {
    /// A result with dependencies and absent probes but no hash pieces —
    /// what every analyzer except the glob-aware ones returns.
    pub const fn deps(deps: Vec<PathBuf>, absent: Vec<PathBuf>) -> Self {
        Self {
            deps,
            hash_pieces: Vec::new(),
            absent,
            probes: Vec::new(),
        }
    }
}

/// The cache-key piece a scan contributes to every product it applies to,
/// or None when it has no hash pieces. Length-prefixed hash, not a '|' join:
/// pieces embed file paths, which can contain any separator.
fn joined_hash_pieces(result: &ScanResult) -> Option<String> {
    if result.hash_pieces.is_empty() {
        return None;
    }
    let parts: Vec<&str> = result.hash_pieces.iter().map(String::as_str).collect();
    Some(crate::checksum::hash_parts(&parts))
}

/// One declared, enabled analyzer instance and the deps-cache fingerprint
/// it scans under.
struct ActiveAnalyzer {
    iname: String,
    analyzer: Box<dyn DepAnalyzer>,
    fingerprint: String,
}

/// The dependency analysis of one graph: the active analyzers, in the order
/// they contribute, and the deps cache they share.
///
/// Built and run during graph construction ([`analyze_graph`]). A build
/// keeps it alive into execution: a file that some product *generates* is
/// analyzed at graph time in whatever state it is on disk — or not at all,
/// on a clean checkout — and that state is stale once its producer rebuilds
/// it. [`reanalyze`] redoes the analysis of every product that read such a
/// file right after the producer ran, so the product is checksummed,
/// ordered and cached against what it will actually read.
///
/// [`analyze_graph`]: Self::analyze_graph
/// [`reanalyze`]: Self::reanalyze
pub struct Analysis {
    /// Sorted by instance name. The order analyzers add inputs and key
    /// pieces is part of each product's cache key, so re-analysis must
    /// replay it exactly.
    analyzers: Vec<ActiveAnalyzer>,
    deps_cache: DepsCache,
    /// The project's files plus every declared output, so a reference to a
    /// file that another product will generate resolves to it.
    file_index: FileIndex,
}

impl Analysis {
    /// Fingerprint each analyzer (see `DepAnalyzer::fingerprint_parts`) and
    /// order them by instance name.
    pub fn new(
        ctx: &crate::build_context::BuildContext,
        analyzers: Vec<(String, Box<dyn DepAnalyzer>)>,
        deps_cache: DepsCache,
        file_index: FileIndex,
    ) -> Result<Self> {
        let mut active: Vec<ActiveAnalyzer> = analyzers
            .into_iter()
            .map(|(iname, analyzer)| {
                // This is where pkg-config and the include-path commands
                // run, so the context speaks of the analyzer's setup.
                let parts = analyzer
                    .fingerprint_parts(ctx)
                    .with_context(|| format!("Failed to set up analyzer '{iname}'"))?;
                // The analyzer's own version (see `AnalyzerPlugin::version`).
                // An instance is named `<analyzer>` or `<analyzer>.<name>`.
                let type_name = iname.split('.').next().unwrap_or(&iname);
                let version = crate::registries::find_analyzer_plugin(type_name)
                    .with_context(|| format!("Analyzer '{iname}' is not registered"))?
                    .version;
                let version = format!("analyzer version = {version}");
                let mut parts: Vec<&str> = parts.iter().map(String::as_str).collect();
                parts.push(&version);
                Ok(ActiveAnalyzer {
                    fingerprint: crate::checksum::hash_parts(&parts),
                    iname,
                    analyzer,
                })
            })
            .collect::<Result<_>>()?;
        active.sort_by(|a, b| a.iname.cmp(&b.iname));
        Ok(Self {
            analyzers: active,
            deps_cache,
            file_index,
        })
    }

    pub const fn is_empty(&self) -> bool {
        self.analyzers.is_empty()
    }

    /// Products matched, summed over analyzers: the progress-bar total.
    pub fn count_matches(&self, graph: &BuildGraph) -> usize {
        self.analyzers
            .iter()
            .map(|a| a.analyzer.count_matches(graph))
            .sum()
    }

    /// The distinct (analyzer index, source) pairs the analysis scans.
    pub fn unique_sources(&self, graph: &BuildGraph) -> HashSet<(usize, PathBuf)> {
        self.analyzers
            .iter()
            .enumerate()
            .flat_map(|(index, a)| {
                a.analyzer
                    .matching_sources(graph)
                    .into_iter()
                    .map(move |source| (index, source))
            })
            .collect()
    }

    pub const fn stats(&self) -> &DepsCacheStats {
        self.deps_cache.stats()
    }

    /// Analyze every product of the graph: each analyzer in turn scans each
    /// distinct source it matches once and fans the result out to every
    /// product that matched it. Ticks `progress` once per product per
    /// matched source.
    ///
    /// A source that does not exist yet is the output of a product that has
    /// not run (a clean checkout, which is what CI builds every run). It
    /// contributes nothing now; [`reanalyze`](Self::reanalyze) scans it
    /// once its producer has run.
    pub fn analyze_graph(
        &mut self,
        ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        progress: &ProgressBar,
    ) -> Result<()> {
        for index in 0..self.analyzers.len() {
            // Group product ids by source so each unique source is scanned
            // once, then fan the result out to every product that matched.
            let mut by_source: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
            for p in graph.products() {
                for source in self.analyzers[index].analyzer.match_sources(p) {
                    by_source.entry(source).or_default().push(p.id);
                }
            }
            for (source, product_ids) in &by_source {
                progress.set_message(format!(
                    "[{}] {}",
                    self.analyzers[index].iname,
                    source.display()
                ));
                if source.exists() {
                    let result = self.scan_source(ctx, index, source)?;
                    let piece = joined_hash_pieces(&result);
                    for &id in product_ids {
                        graph.add_inputs(id, &result.deps);
                        if let Some(piece) = &piece {
                            graph.extend_cache_key(id, piece);
                        }
                    }
                }
                progress.inc(product_ids.len() as u64);
            }
        }
        self.flush_deps_cache();
        Ok(())
    }

    /// Redo the analysis of every product whose analysis read a file that
    /// one of `changed` (products just built or restored) wrote: the source
    /// an analyzer scans, or a dependency it found (a generated header can
    /// include further headers). Returns whether any product's inputs or
    /// cache key moved — the caller then re-links the graph, since a new
    /// input may be a not-yet-built output.
    ///
    /// A redone product is reset to its declared inputs and analyzed by
    /// every analyzer in graph-time order, so it ends up identical to what
    /// the next build will construct from scratch.
    pub fn reanalyze(
        &mut self,
        ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        changed: &[usize],
    ) -> Result<bool> {
        if self.analyzers.is_empty() {
            return Ok(false);
        }
        let rewritten: HashSet<PathBuf> = changed
            .iter()
            .filter_map(|&id| graph.get_product(id))
            .flat_map(|p| p.outputs.iter().cloned())
            .collect();
        if rewritten.is_empty() {
            return Ok(false);
        }
        let targets: BTreeSet<usize> = graph
            .products()
            .iter()
            .filter(|p| {
                p.analyzer_inputs().iter().any(|i| rewritten.contains(i))
                    || self.analyzers.iter().any(|a| {
                        a.analyzer
                            .match_sources(p)
                            .iter()
                            .any(|source| rewritten.contains(source))
                    })
            })
            .map(|p| p.id)
            .collect();

        let mut moved = false;
        for id in targets {
            let before = graph
                .get_product(id)
                .map(|p| (p.inputs.clone(), p.cache_key.clone()));
            graph.reset_analysis(id);
            let mut pieces: Vec<String> = Vec::new();
            for index in 0..self.analyzers.len() {
                let product = graph
                    .get_product(id)
                    .expect(crate::errors::INVALID_PRODUCT_ID);
                // In path order, as `analyze_graph` visits them: the order
                // dependencies are added in is the order of the product's
                // inputs, which its checksum covers, so another order here
                // would make the next build see a changed product.
                let mut sources = self.analyzers[index].analyzer.match_sources(product);
                sources.sort();
                for source in sources {
                    if !source.exists() {
                        continue;
                    }
                    let result = self.scan_source(ctx, index, &source)?;
                    graph.add_inputs(id, &result.deps);
                    pieces.extend(joined_hash_pieces(&result));
                }
            }
            graph.set_analyzer_pieces(id, pieces);
            let after = graph
                .get_product(id)
                .map(|p| (p.inputs.clone(), p.cache_key.clone()));
            moved |= before != after;
        }
        self.flush_deps_cache();
        Ok(moved)
    }

    /// Write the entries this pass staged, in one transaction (see
    /// `DepsCache::flush`). A failure is a warning, as a failed write always
    /// was: the cache only saves rescans, and the next build rescans.
    fn flush_deps_cache(&mut self) {
        if let Err(e) = self.deps_cache.flush() {
            crate::output::warn(&format!("failed to write the dependency cache: {e:#}"));
        }
    }

    /// The dependencies of one source: from the deps cache when valid,
    /// otherwise scanned and stored. The source checksum is taken before
    /// the scan so a mid-scan edit can't pair the new content's checksum
    /// with the old content's dependencies.
    fn scan_source(
        &mut self,
        ctx: &crate::build_context::BuildContext,
        index: usize,
        source: &Path,
    ) -> Result<ScanResult> {
        let Self {
            analyzers,
            deps_cache,
            file_index,
        } = self;
        let a = &analyzers[index];
        let cached = !a.analyzer.always_rescan();
        if cached {
            // A probe the analyzer fails to answer is a miss: the rescan
            // below reads the same state and reports the failure.
            let validation = Validation {
                file_index,
                probe: &|query| a.analyzer.probe(ctx, query).ok(),
            };
            if let Some(scan) = deps_cache.get(ctx, a.id(), source, validation) {
                return Ok(ScanResult {
                    deps: scan.deps,
                    hash_pieces: scan.hash_pieces,
                    absent: Vec::new(),
                    probes: Vec::new(),
                });
            }
        } else {
            // Counted as a rescan so the summary's miss count is every
            // source actually scanned.
            deps_cache.count_uncached_scan();
        }
        let source_checksum = DepsCache::source_checksum(ctx, source)?;
        let mut result = a.analyzer.scan(ctx, source, file_index)?;
        // A path that exists, or that a product declares, was not what
        // resolution settled on, so it was never really a miss; storing it
        // would void the entry at once.
        result
            .absent
            .retain(|path| std::fs::symlink_metadata(path).is_err() && !file_index.contains(path));
        // A dependency that does not exist yet is a file another product
        // will generate. An entry naming it cannot be validated (it has no
        // checksum to compare), so none is stored; the source is scanned
        // again, mid-build once the file is generated or on the next build.
        if result.deps.iter().any(|dep| !dep.exists()) {
            return Ok(result);
        }
        // Stored even when always rescanning, so `analyzer show` can report
        // what was discovered.
        if let Err(e) = deps_cache.set(ctx, a.id(), source, source_checksum, &result) {
            crate::output::warn(&format!(
                "failed to cache dependencies for {}: {}",
                source.display(),
                e
            ));
        }
        Ok(result)
    }
}

impl ActiveAnalyzer {
    fn id(&self) -> AnalyzerId<'_> {
        AnalyzerId {
            iname: &self.iname,
            fingerprint: &self.fingerprint,
        }
    }
}

/// Extensions of the translation units the C/C++ analyzers scan. Headers
/// are reached through the includes of these, never scanned on their own.
/// The extensions the compilers themselves take as C++; `.C`, upper case,
/// is C++ to gcc and clang. The one list: the analyzers and the `cc` and
/// `cc_single_file` processors each had their own, and disagreed, so a
/// `.C` or `.c++` file was compiled as C++ by one, as C by another, and
/// never scanned for includes.
const CXX_SOURCE_EXTENSIONS: &[&str] = &["cc", "cpp", "cxx", "c++", "C"];

/// Whether `path` is a C++ translation unit (see `CXX_SOURCE_EXTENSIONS`).
pub fn is_cxx_source(path: &Path) -> bool {
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    CXX_SOURCE_EXTENSIONS.contains(&ext)
}

/// Whether `path` is a C or C++ translation unit.
pub fn is_cpp_source(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()) == Some("c") || is_cxx_source(path)
}

/// Whether a project-relative `path` matches one of an analyzer's
/// `src_exclude_dirs` segments. A segment is matched as a substring of the
/// path with a `/` in front, so `"/vendor/"` excludes the top-level
/// `vendor/` as well as `lib/vendor/`: against the bare relative path, which
/// has no leading slash, it matched only the nested one.
pub fn in_excluded_dir(path: &Path, src_exclude_dirs: &[String]) -> bool {
    let rooted = format!("/{}", path.to_string_lossy());
    src_exclude_dirs
        .iter()
        .any(|seg| rooted.contains(seg.as_str()))
}

/// The paths a search probed before `found`: every candidate up to (not
/// including) the first that matched, or all of them when none did. These
/// are a scan's `absent` paths — any of them appearing changes the answer.
/// `path` with `.` components dropped and each `..` folded into the
/// component before it. Purely lexical: no filesystem access.
///
/// A reference such as `#include "../gen/x.h"` in `src/a.c` joins to
/// `src/../gen/x.h`. The file index and the build graph compare paths
/// literally, so that never equals the `gen/x.h` another product declares:
/// the reference to a generated file went unresolved, or resolved (once the
/// file was on disk) to a path no producer owns, so no ordering edge was
/// made. A leading `..` that would leave the project is kept as written.
pub fn lexical_normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(result.components().next_back(), Some(Component::Normal(_))) =>
            {
                result.pop();
            }
            other => result.push(other),
        }
    }
    result
}

pub fn probed_before(candidates: &[PathBuf], found: Option<&PathBuf>) -> Vec<PathBuf> {
    candidates
        .iter()
        .take_while(|c| Some(*c) != found)
        .cloned()
        .collect()
}

/// `fingerprint_parts` for an analyzer whose resolution depends on its
/// config alone: one part per field of the config's `checksum_fields()`,
/// in that order, as `name = <toml value>`.
///
/// Only those fields are hashed. Every other field (`enabled`,
/// `src_exclude_dirs`) decides whether or which sources are scanned, never
/// what a scan of a given source finds, so changing one must not void every
/// cached entry — hashing the whole serialized config used to do exactly
/// that. A checksum field the config does not serialize is a bug in the
/// field list and fails here, at the analyzer's first use.
pub fn config_fingerprint<T: serde::Serialize + crate::config::KnownFields>(
    config: &T,
) -> Result<Vec<String>> {
    let value = toml::Value::try_from(config).context("Failed to serialize analyzer config")?;
    let table = value
        .as_table()
        .context("Analyzer config did not serialize to a TOML table")?;
    T::checksum_fields()
        .iter()
        .map(|field| {
            let value = table.get(*field).with_context(|| {
                format!("Analyzer checksum field '{field}' is not a field of the config")
            })?;
            Ok(format!("{field} = {value}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        CppAnalyzerConfig, IcppAnalyzerConfig, KnownFields, MarkdownAnalyzerConfig,
        PythonAnalyzerConfig, SassAnalyzerConfig, TeraAnalyzerConfig,
    };

    #[test]
    fn lexical_normalize_folds_dot_and_dotdot() {
        for (written, normal) in [
            ("src/../gen/x.h", "gen/x.h"),
            ("./a/./b/../c.md", "a/c.md"),
            ("a/b/../../c", "c"),
            ("plain/x.h", "plain/x.h"),
            ("../outside/x.h", "../outside/x.h"),
            ("a/../../x.h", "../x.h"),
            ("/abs/a/../b", "/abs/b"),
        ] {
            assert_eq!(
                lexical_normalize(Path::new(written)),
                PathBuf::from(normal),
                "{written}"
            );
        }
    }

    /// Fields that only choose which sources get scanned never enter the
    /// fingerprint: toggling them keeps every cached entry valid.
    #[test]
    fn config_fingerprint_ignores_fields_that_do_not_affect_a_scan() {
        let base = IcppAnalyzerConfig::default();
        let excluded = IcppAnalyzerConfig {
            src_exclude_dirs: vec!["/vendor/".to_string()],
            enabled: false,
            ..Default::default()
        };
        assert_eq!(
            config_fingerprint(&base).unwrap(),
            config_fingerprint(&excluded).unwrap()
        );

        let cpp_excluded = CppAnalyzerConfig {
            src_exclude_dirs: vec!["/kernel/".to_string()],
            ..Default::default()
        };
        assert_eq!(
            config_fingerprint(&CppAnalyzerConfig::default()).unwrap(),
            config_fingerprint(&cpp_excluded).unwrap()
        );
    }

    /// A field that changes what a scan resolves changes the fingerprint,
    /// and the part names the field so `analyzer show` output is readable.
    #[test]
    fn config_fingerprint_follows_fields_that_affect_a_scan() {
        let base = IcppAnalyzerConfig::default();
        let with_paths = IcppAnalyzerConfig {
            include_paths: vec!["vendor/include".to_string()],
            ..Default::default()
        };
        let angle = IcppAnalyzerConfig {
            follow_angle_brackets: true,
            ..Default::default()
        };

        let base_parts = config_fingerprint(&base).unwrap();
        let path_parts = config_fingerprint(&with_paths).unwrap();
        assert_ne!(base_parts, path_parts);
        assert_ne!(base_parts, config_fingerprint(&angle).unwrap());
        assert!(
            path_parts
                .iter()
                .any(|p| p == "include_paths = [\"vendor/include\"]"),
            "{path_parts:?}"
        );

        let sass = SassAnalyzerConfig {
            load_paths: vec!["styles".to_string()],
            ..Default::default()
        };
        assert_ne!(
            config_fingerprint(&SassAnalyzerConfig::default()).unwrap(),
            config_fingerprint(&sass).unwrap()
        );
        let mut python = PythonAnalyzerConfig::default();
        python.search_paths.push("lib".to_string());
        assert_ne!(
            config_fingerprint(&PythonAnalyzerConfig::default()).unwrap(),
            config_fingerprint(&python).unwrap()
        );
    }

    /// Every analyzer's `checksum_fields` names fields the config actually
    /// serializes (a typo would fail every build at analyzer setup), and
    /// never the fields that only select sources.
    #[test]
    fn every_analyzer_checksum_field_list_is_consistent() {
        fn check<T: serde::Serialize + KnownFields + Default>() {
            let parts = config_fingerprint(&T::default()).unwrap();
            assert_eq!(parts.len(), T::checksum_fields().len());
            for field in T::checksum_fields() {
                assert!(
                    T::known_fields().contains(field),
                    "checksum field '{field}' is not a known field"
                );
                assert_ne!(*field, "enabled");
                assert_ne!(*field, "src_exclude_dirs");
            }
        }
        check::<CppAnalyzerConfig>();
        check::<IcppAnalyzerConfig>();
        check::<PythonAnalyzerConfig>();
        check::<MarkdownAnalyzerConfig>();
        check::<SassAnalyzerConfig>();
        check::<TeraAnalyzerConfig>();
    }
}
