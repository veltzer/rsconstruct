//! Tera template dependency analyzer for scanning include and import directives.
//!
//! Scans Tera template files for `{% include %}`, `{% import %}`, and `{% extends %}`
//! directives and adds referenced template files as dependencies to products in the build graph.
//! Also scans for the file-reading template functions (`load_python`/`load_lua`/`load_data`/
//! `load_json`/`load_toml`/`load_csv`, `toml_get` and `version_str`) so the files they read are
//! content-tracked inputs, and for `glob`/`git_count_files`/`grep_count`/`shell_output`
//! whose resolved path sets and command literals enter the cache hash.
//!
//! Every path is resolved against the project root and nothing else, exactly
//! as the tera processor does: it registers each includable template under
//! its project-relative path, and the loader functions open their `path`
//! relative to the current directory. Resolving against the template's own
//! directory too, as this analyzer once did, tracked files the renderer
//! never read.

use anyhow::{Result, bail};
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::config::TeraAnalyzerConfig;
use crate::errors;
use crate::file_index::FileIndex;
use crate::graph::Product;

use super::{DepAnalyzer, Probe, ScanResult};

/// Tera template dependency analyzer that scans for include/import/extends directives.
pub struct TeraDepAnalyzer {
    config: TeraAnalyzerConfig,
}

impl TeraDepAnalyzer {
    pub const fn new(config: TeraAnalyzerConfig) -> Self {
        Self { config }
    }

    /// Scan a Tera template file for all dependency-affecting constructs.
    /// Returns the resolved file paths (added to product.inputs) and the
    /// hash pieces that capture non-content state — the sorted set of paths
    /// matching each glob, plus the literal text of each shell command.
    ///
    /// A referenced file resolves when it is on disk or in `file_index`,
    /// which also holds the outputs other products declare.
    pub(crate) fn scan_template(
        ctx: &crate::build_context::BuildContext,
        source: &Path,
        file_index: &FileIndex,
    ) -> Result<ScanResult> {
        let mut scan = Scan {
            ctx,
            file_index,
            paths: Vec::new(),
            seen: HashSet::new(),
            hash_pieces: Vec::new(),
            absent: Vec::new(),
            probes: Vec::new(),
            scanned: HashSet::new(),
        };
        scan.template(source)?;
        Ok(ScanResult {
            deps: scan.paths,
            hash_pieces: scan.hash_pieces,
            absent: scan.absent,
            probes: scan.probes,
        })
    }
}

/// The template functions whose `path=` argument names a file the renderer
/// reads: the file is a content-tracked input. `toml_get` must be tracked
/// or a changed value (a version bump in pyproject.toml) would leave
/// rendered output cached against the old content.
const LOADER_FUNCTIONS: &[&str] = &[
    "load_python",
    "load_lua",
    "load_data",
    "load_json",
    "load_toml",
    "load_csv",
    "toml_get",
];

/// The file `version_str()` reads when called without `path`. Must mirror
/// `VersionStrFunction` in processor/generator/tera.rs or the analyzer would
/// track a different file than the renderer reads.
const VERSION_STR_DEFAULT_PATH: &str = "config/version.py";

/// Whether `c` can be part of a Tera identifier.
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Quote and bracket state while walking a Tera argument list. Tera string
/// literals (`"…"`, `'…'`, `` `…` ``) have no escape sequences: a string
/// ends at the next quote of its own kind.
#[derive(Default)]
struct ArgScanner {
    depth: usize,
    quote: Option<char>,
}

impl ArgScanner {
    /// Whether the scanner currently sits outside every string and bracket.
    const fn at_top_level(&self) -> bool {
        self.quote.is_none() && self.depth == 0
    }

    /// Advance over one character.
    const fn step(&mut self, c: char) {
        if let Some(q) = self.quote {
            if c == q {
                self.quote = None;
            }
            return;
        }
        match c {
            '"' | '\'' | '`' => self.quote = Some(c),
            '(' | '[' | '{' => self.depth += 1,
            ')' | ']' | '}' => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
    }
}

/// Index of the `)` that closes the argument list `s` starts inside of, or
/// None when no top-level `)` closes it before the end of `s`.
fn matching_close(s: &str) -> Option<usize> {
    let mut scanner = ArgScanner::default();
    for (i, c) in s.char_indices() {
        if scanner.at_top_level() && c == ')' {
            return Some(i);
        }
        scanner.step(c);
    }
    None
}

/// Split `s` at every top-level `sep` (one outside every string and bracket).
fn top_level_split(s: &str, sep: char) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut scanner = ArgScanner::default();
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if scanner.at_top_level() && c == sep {
            pieces.push(&s[start..i]);
            start = i + c.len_utf8();
        }
        scanner.step(c);
    }
    pieces.push(&s[start..]);
    pieces
}

/// Every call of one of `names` in `content`, in order of appearance, as
/// the text between its parentheses. This follows the argument grammar the
/// Tera parser accepts for a function call: string literals are opaque, so a
/// `)` or `,` inside one neither closes the call nor splits an argument, and
/// nested brackets balance. A regex stopping at the first `)` truncated
/// `shell_output(command="echo $(uname -r)", depends_on=[...])` before its
/// `depends_on` and reported it missing.
///
/// A name that is part of a longer identifier (`my_glob(`) or a keyword
/// argument (`glob=`) is not a call. A call with no closing parenthesis is
/// skipped: Tera rejects the template when it renders.
fn calls<'a>(content: &'a str, names: &[&str]) -> Vec<&'a str> {
    let mut found = Vec::new();
    // Most templates call none of `names`; a substring search settles that
    // far faster than the walk below, which every scan repeats per group
    // of functions.
    if !names.iter().any(|name| content.contains(name)) {
        return found;
    }
    let mut i = 0;
    let mut prev_ident = false;
    while i < content.len() {
        let rest = &content[i..];
        let c = rest.chars().next().expect("index is on a char boundary");
        if !prev_ident
            && let Some(name) = names
                .iter()
                .find(|n| rest.starts_with(**n) && !rest[n.len()..].starts_with(is_ident_char))
        {
            let after = rest[name.len()..].trim_start();
            if let Some(inside) = after.strip_prefix('(')
                && let Some(close) = matching_close(inside)
            {
                found.push(&inside[..close]);
                i = content.len() - inside.len() + close + 1;
                prev_ident = false;
                continue;
            }
        }
        prev_ident = is_ident_char(c);
        i += c.len_utf8();
    }
    found
}

/// The raw value of the `key=` argument in a call body, trimmed, or None
/// when the call has no such argument.
fn arg<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    top_level_split(body, ',').into_iter().find_map(|piece| {
        let (k, v) = piece.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

/// The text of a string literal value, without its quotes; None for any
/// other value (a variable, a number, a list).
fn string_literal(raw: &str) -> Option<&str> {
    let first = raw.chars().next()?;
    if !matches!(first, '"' | '\'' | '`') || raw.len() < 2 || !raw.ends_with(first) {
        return None;
    }
    Some(&raw[1..raw.len() - 1])
}

/// The `key="..."` argument of a call body, or None when it is absent or
/// not a string literal.
fn string_arg<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    arg(body, key).and_then(string_literal)
}

/// The `key="..."` argument of a call body where the analyzer has to know
/// the value: None when the argument is absent (tera reports that), and an
/// error when it is there but is not a string literal. A path or pattern
/// computed at render time names files the analyzer cannot see, so the
/// product would not be rebuilt when they change; failing here is the only
/// alternative to a build that is silently stale.
fn literal_arg<'a>(body: &'a str, key: &str) -> Result<Option<&'a str>> {
    let Some(raw) = arg(body, key) else {
        return Ok(None);
    };
    match string_literal(raw) {
        Some(literal) => Ok(Some(literal)),
        None => bail!(
            "[tera] `{key}={raw}` in `({body})` is not a string literal, so the files it names \
             cannot be tracked as dependencies; write the {key} as a literal"
        ),
    }
}

/// The string literals of a `[...]` list value; None when the value is not
/// a literal list. Entries that are not string literals are not patterns
/// the analyzer can expand and are left out.
fn string_list(raw: &str) -> Option<Vec<String>> {
    let inner = raw.strip_prefix('[')?.strip_suffix(']')?;
    Some(
        top_level_split(inner, ',')
            .into_iter()
            .map(str::trim)
            .filter(|piece| !piece.is_empty())
            .filter_map(string_literal)
            .map(str::to_string)
            .collect(),
    )
}

/// Probe queries (see `Probe`): what a scan reads besides file contents.
/// `answer_probe` answers each from the current state; `Scan::glob`,
/// `Scan::git_files` and `Scan::year` are the only places a scan reads that
/// state, and they record the query alongside.
const GLOB_PROBE: &str = "glob:";
const GIT_FILES_PROBE: &str = "git_ls_files:";
const YEAR_PROBE: &str = "year";

/// The year `copyright_years()` renders up to.
fn current_year() -> String {
    use chrono::Datelike;
    chrono::Local::now().year().to_string()
}

/// The current answer to a probe query a scan recorded.
fn answer_probe(ctx: &crate::build_context::BuildContext, query: &str) -> Result<String> {
    if let Some(pattern) = query.strip_prefix(GLOB_PROBE) {
        Ok(expand_glob(pattern)?.join("\n"))
    } else if let Some(pattern) = query.strip_prefix(GIT_FILES_PROBE) {
        Ok(git_ls_files(ctx, pattern).join("\n"))
    } else if query == YEAR_PROBE {
        Ok(current_year())
    } else {
        bail!("[tera] unknown probe query {query:?}")
    }
}

/// The state of one template scan: what it resolves against, and what it
/// has found so far in the template and everything it includes.
struct Scan<'a> {
    ctx: &'a crate::build_context::BuildContext,
    file_index: &'a FileIndex,
    /// The dependencies, in order of discovery, and the set of them.
    paths: Vec<PathBuf>,
    seen: HashSet<PathBuf>,
    /// Pieces accumulated into the `config_hash`: sorted paths from each glob,
    /// plus literal command strings. Order matters and is determined by the
    /// order in which they appear in the template, which is stable.
    hash_pieces: Vec<String>,
    /// Paths a template names that resolved to nothing. One appearing
    /// later is a new dependency, so the deps cache watches them.
    absent: Vec<PathBuf>,
    /// The state read besides file contents (see `answer_probe`).
    probes: Vec<Probe>,
    /// Templates whose contents were already scanned, to avoid infinite
    /// recursion on cyclic includes.
    scanned: HashSet<PathBuf>,
}

impl Scan<'_> {
    /// Resolve a path a template names, as the tera processor does: against
    /// the project root only. A file that another product generates is in
    /// `file_index` before it exists.
    fn resolve(&mut self, path_str: &str) -> Option<PathBuf> {
        if path_str.is_empty() {
            return None;
        }
        // Folded to the form graph paths have: `./gen.toml` is the
        // `gen.toml` another product declares as its output, and written
        // unfolded it matched neither that output nor the file index, so
        // the template was rendered before its data was generated.
        let candidate = super::lexical_normalize(Path::new(path_str));
        if candidate.is_file() || self.file_index.contains(&candidate) {
            Some(candidate)
        } else {
            self.absent.push(candidate);
            None
        }
    }

    /// Add `path` to the dependency list once.
    fn add_dep(&mut self, path: PathBuf) {
        if self.seen.insert(path.clone()) {
            self.paths.push(path);
        }
    }

    /// Record that the scan read `query` and got `answer`.
    fn record_probe(&mut self, query: String, answer: String) {
        if !self.probes.iter().any(|probe| probe.query == query) {
            self.probes.push(Probe { query, answer });
        }
    }

    /// The files matching `pattern`, recorded as a probe.
    fn glob(&mut self, pattern: &str) -> Result<Vec<String>> {
        let matched = expand_glob(pattern)?;
        self.record_probe(format!("{GLOB_PROBE}{pattern}"), matched.join("\n"));
        Ok(matched)
    }

    /// The files git tracks under `pattern`, recorded as a probe.
    fn git_files(&mut self, pattern: &str) -> Vec<String> {
        let matched = git_ls_files(self.ctx, pattern);
        self.record_probe(format!("{GIT_FILES_PROBE}{pattern}"), matched.join("\n"));
        matched
    }

    /// The current year, recorded as a probe.
    fn year(&mut self) -> String {
        let year = current_year();
        self.record_probe(YEAR_PROBE.to_string(), year.clone());
        year
    }

    /// The files a template reads through the loader functions and
    /// `version_str`.
    fn add_loader_deps(&mut self, content: &str) -> Result<()> {
        for body in calls(content, LOADER_FUNCTIONS) {
            if let Some(path_str) = literal_arg(body, "path")?
                && let Some(candidate) = self.resolve(path_str)
            {
                self.add_dep(candidate);
            }
        }
        // version_str() / version_str(path="...") — reads a `tup` from the file
        // at `path`, defaulting to config/version.py when called without one.
        for body in calls(content, &["version_str"]) {
            let path_str = literal_arg(body, "path")?.unwrap_or(VERSION_STR_DEFAULT_PATH);
            if let Some(candidate) = self.resolve(path_str) {
                self.add_dep(candidate);
            }
        }
        Ok(())
    }

    /// The `glob` and `git_count_files` calls of a template: the set of
    /// paths each one resolves to goes into the cache hash.
    fn hash_path_sets(&mut self, content: &str) -> Result<()> {
        // 2) glob(pattern="...") — contribute only the resolved path set to the
        // cache hash. The matched files are NOT added as inputs: the template
        // consumes the list of *names*, not their content, so editing one of
        // those files must not invalidate this product. Adding/removing/renaming
        // a matching file changes the path-set fingerprint and rebuilds.
        for body in calls(content, &["glob"]) {
            let Some(pattern) = literal_arg(body, "pattern")? else {
                continue;
            };
            let matched = self.glob(pattern)?;
            self.hash_pieces.push(format!("glob:{pattern}"));
            self.hash_pieces
                .push(format!("glob_resolved:{}", matched.join("\n")));
        }

        // 3) git_count_files(pattern="...") — same path-set-only semantics as
        // glob. Only the count/identity of tracked files matters, not content.
        for body in calls(content, &["git_count_files"]) {
            let Some(pattern) = literal_arg(body, "pattern")? else {
                continue;
            };
            let matched = self.git_files(pattern);
            self.hash_pieces.push(format!("git_count:{pattern}"));
            self.hash_pieces
                .push(format!("git_count_resolved:{}", matched.join("\n")));
        }
        Ok(())
    }

    /// The `grep_count`, `copyright_years` and `workflow_names` calls of a
    /// template.
    fn content_tracked_calls(&mut self, source: &Path, content: &str) -> Result<()> {
        // 3b) grep_count(pattern="<regex>", glob="<file_glob>") — content-tracked.
        // Both the regex and the resolved file set go into the hash, AND the
        // matched files are added as inputs so mtime/checksum-tracked content
        // changes invalidate the product.
        for body in calls(content, &["grep_count"]) {
            let Some(regex_pat) = string_arg(body, "pattern") else {
                bail!(
                    "[tera] {}: grep_count(...) is missing pattern=\"<regex>\". Found: grep_count({})",
                    source.display(),
                    body.trim(),
                );
            };
            let Some(file_glob) = string_arg(body, "glob") else {
                bail!(
                    "[tera] {}: grep_count(pattern=\"{}\") is missing glob=\"<file_glob>\".",
                    source.display(),
                    regex_pat,
                );
            };
            let matched = self.glob(file_glob)?;
            self.hash_pieces.push(format!("grep_count_re:{regex_pat}"));
            self.hash_pieces
                .push(format!("grep_count_glob:{file_glob}"));
            self.hash_pieces
                .push(format!("grep_count_resolved:{}", matched.join("\n")));
            for p in matched {
                self.add_dep(PathBuf::from(p));
            }
        }

        // 3c) copyright_years() — renders the years up to the current one, so
        // the year is part of what the product is made from. Untracked, a file
        // rendered in one year stayed cached with that year as its last until
        // the template was next edited.
        if !calls(content, &["copyright_years"]).is_empty() {
            let year = self.year();
            self.hash_pieces
                .push(format!("copyright_years_until:{year}"));
        }

        // 3d) workflow_names() — content-tracked like grep_count: the renderer
        // reads each workflow file's `name:` field, so the matched files are
        // inputs (renaming a workflow's name must invalidate the product) and
        // the resolved path set is a hash piece (adding/removing a workflow file
        // must too). The pattern mirrors WorkflowNamesFunction in
        // processor/generator/tera.rs; this used to be untracked — a renamed
        // workflow left stale rendered output cached indefinitely.
        if !calls(content, &["workflow_names"]).is_empty() {
            let matched = self.glob(".github/workflows/*.yml")?;
            self.hash_pieces
                .push(format!("workflow_names_resolved:{}", matched.join("\n")));
            for p in matched {
                self.add_dep(PathBuf::from(p));
            }
        }
        Ok(())
    }

    /// The `shell_output` calls of a template: require `depends_on`,
    /// harvest its patterns and the command.
    fn shell_output_calls(&mut self, source: &Path, content: &str) -> Result<()> {
        for body in calls(content, &["shell_output"]) {
            let Some(command) = string_arg(body, "command") else {
                bail!(
                    "[tera] {}: shell_output(...) call has no command= argument. \
                     Found: shell_output({})",
                    source.display(),
                    body.trim(),
                );
            };
            let Some(deps_raw) = arg(body, "depends_on") else {
                bail!(
                    "[tera] {}: shell_output(command=\"{}\") is missing depends_on=[...].\n\
                     rsconstruct cannot otherwise tell when its output should be invalidated.\n\
                     Migrate to glob(pattern=\"...\") for directory queries, or pass an explicit \
                     list (e.g. depends_on=[\"marp/**/*.md\"]).\n\
                     If your command genuinely has no file dependencies, pass depends_on=[] \
                     to acknowledge that.",
                    source.display(),
                    command,
                );
            };
            let Some(patterns) = string_list(deps_raw) else {
                bail!(
                    "[tera] {}: shell_output(command=\"{}\"): depends_on must be a literal list \
                     of glob patterns, found depends_on={}",
                    source.display(),
                    command,
                    deps_raw,
                );
            };

            self.hash_pieces.push(format!("shell_cmd:{command}"));

            if patterns.is_empty() {
                self.hash_pieces.push("shell_deps:[]".to_string());
                continue;
            }
            for pattern in &patterns {
                let matched = self.glob(pattern)?;
                self.hash_pieces.push(format!("shell_dep:{pattern}"));
                self.hash_pieces
                    .push(format!("shell_dep_resolved:{}", matched.join("\n")));
                for p in matched {
                    self.add_dep(PathBuf::from(p));
                }
            }
        }
        Ok(())
    }

    /// Scan `source` for dependencies and recurse into any `{% include %}`,
    /// `{% import %}`, or `{% extends %}` referenced templates so that
    /// `glob/git_count_files/shell_output` calls in *any* transitively-included
    /// template participate in the parent product's dependency set and cache
    /// key.
    fn template(&mut self, source: &Path) -> Result<()> {
        static INCLUDE_RE: OnceLock<Regex> = OnceLock::new();

        let canonical = source
            .canonicalize()
            .unwrap_or_else(|_| source.to_path_buf());
        if !self.scanned.insert(canonical) {
            return Ok(());
        }

        // A template that is itself a build output (e.g. a generated driver
        // template, or an included one that resolved through `file_index`)
        // does not exist before its producer runs, which is exactly the
        // situation on a cold build. Skip reading it: it is already a
        // dependency, which orders the consuming product behind the producer,
        // and once it is written the mid-build re-analysis reads it and picks
        // up its transitive dependencies. A genuinely missing hand-written
        // template still fails loudly when the tera processor tries to render
        // it.
        if !source.exists() {
            return Ok(());
        }

        let content = crate::errors::ctx(
            fs::read_to_string(source),
            &format!("Failed to read template: {}", source.display()),
        )?;

        // {% include "path" %}, {% import "path" %}, {% extends "path" %}
        let include_re = INCLUDE_RE.get_or_init(|| {
            Regex::new(r#"\{%[-~]?\s*(?:include|import|extends)\s+["']([^"']+)["']"#)
                .expect(errors::INVALID_REGEX)
        });

        // 1) include/import/extends and the loader functions. For
        // include/import/extends, also recurse into the included template so
        // its glob/shell_output/git_count calls participate in this product's
        // dependency set. The tera processor registers a template under its
        // project-relative path, so that is the only name an include resolves.
        for caps in include_re.captures_iter(&content) {
            let Some(candidate) = self.resolve(&caps[1]) else {
                continue;
            };
            self.add_dep(candidate.clone());
            self.template(&candidate)?;
        }
        self.add_loader_deps(&content)?;
        self.hash_path_sets(&content)?;
        self.content_tracked_calls(source, &content)?;
        self.shell_output_calls(source, &content)
    }
}

/// Run `git ls-files -- <pattern>` and return the sorted list of tracked
/// files matching the pathspec. This mirrors the runtime semantics of the
/// `git_count_files` Tera function so the analyzer's invalidation set
/// matches what the renderer actually counts. A failed git invocation
/// (e.g. not a git repository) yields an empty list — the function is
/// best-effort by design.
fn git_ls_files(ctx: &crate::build_context::BuildContext, pattern: &str) -> Vec<String> {
    let mut cmd = std::process::Command::new("git");
    cmd.args(["ls-files", "--", pattern]);
    let output = match crate::processor::run_command_capture(
        &crate::invocation::Invocation::outside(ctx),
        &cmd,
    ) {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut paths: Vec<String> = stdout
        .lines()
        .filter(|l| !l.is_empty())
        .map(std::string::ToString::to_string)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Expand a glob pattern into a sorted list of file paths (as strings, relative
/// to project root). Symlinks and directories are skipped — only regular files
/// participate. The sorted order matters for the deterministic hash piece.
fn expand_glob(pattern: &str) -> Result<Vec<String>> {
    let mut paths: Vec<String> = Vec::new();
    for entry in
        glob::glob(pattern).map_err(|e| anyhow::anyhow!("Invalid glob pattern '{pattern}': {e}"))?
    {
        let path =
            entry.map_err(|e| anyhow::anyhow!("Glob iteration error for '{pattern}': {e}"))?;
        if path.is_file() {
            paths.push(path.to_string_lossy().into_owned());
        }
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

impl DepAnalyzer for TeraDepAnalyzer {
    fn description(&self) -> &'static str {
        "Scan Tera templates for include/import/extends dependencies"
    }

    fn enabled(&self) -> bool {
        self.config.enabled
    }

    fn auto_detect(&self, file_index: &FileIndex) -> bool {
        file_index.has_extension(".tera")
    }

    fn match_product(&self, p: &Product) -> Option<PathBuf> {
        if p.inputs.is_empty() {
            return None;
        }
        let source = &p.inputs[0];
        let ext = source.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext == "tera" {
            Some(source.clone())
        } else {
            None
        }
    }

    fn scan(
        &self,
        ctx: &crate::build_context::BuildContext,
        source: &Path,
        file_index: &FileIndex,
    ) -> Result<ScanResult> {
        Self::scan_template(ctx, source, file_index)
    }

    fn probe(&self, ctx: &crate::build_context::BuildContext, query: &str) -> Result<String> {
        answer_probe(ctx, query)
    }

    fn fingerprint_parts(&self, _ctx: &crate::build_context::BuildContext) -> Result<Vec<String>> {
        super::config_fingerprint(&self.config)
    }

    fn scan_hash_pieces(
        &self,
        ctx: &crate::build_context::BuildContext,
        source: &Path,
    ) -> Result<Option<Vec<String>>> {
        // Hash pieces come only from templates that are read, and a
        // template is read only once it exists on disk, so resolving
        // against the disk alone yields the pieces the build used.
        let disk_only = FileIndex::from_paths(Vec::new());
        Ok(Some(
            Self::scan_template(ctx, source, &disk_only)?.hash_pieces,
        ))
    }
}

inventory::submit! {
    crate::registries::AnalyzerPlugin {
        name: "tera",
        description: "Scan Tera templates for include/import/extends dependencies",
        is_builtin: true,
        // 2: entries carry hash pieces and probes. A version 1 entry has
        // neither, and read as a hit would drop the pieces from the key.
        version: 2,
        create: |toml_value, _| {
            let cfg: TeraAnalyzerConfig = crate::registries::deserialize_config(toml_value)?;
            Ok(Box::new(TeraDepAnalyzer::new(cfg)))
        },
        defconfig_toml: || {
            toml::to_string_pretty(&TeraAnalyzerConfig::default()).ok()
        },
        known_fields: crate::registries::typed_known_fields::<TeraAnalyzerConfig>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bodies<'a>(content: &'a str, name: &str) -> Vec<&'a str> {
        calls(content, &[name])
    }

    /// A `)` inside a quoted argument does not close the call, whichever
    /// quote style the string uses, and the arguments after it survive.
    #[test]
    fn calls_keep_parentheses_inside_quoted_arguments() {
        let content = r#"{{ shell_output(command="echo $(uname -r)", depends_on=["foo"]) }}"#;
        let found = bodies(content, "shell_output");
        assert_eq!(
            found,
            vec![r#"command="echo $(uname -r)", depends_on=["foo"]"#]
        );
        assert_eq!(string_arg(found[0], "command"), Some("echo $(uname -r)"));
        assert_eq!(
            arg(found[0], "depends_on").and_then(string_list),
            Some(vec!["foo".to_string()])
        );

        let single = "{{ shell_output(command='ls (x)', depends_on=[]) }}";
        let found = bodies(single, "shell_output");
        assert_eq!(string_arg(found[0], "command"), Some("ls (x)"));
        assert_eq!(
            arg(found[0], "depends_on").and_then(string_list),
            Some(vec![])
        );

        let backtick = "{{ grep_count(pattern=`a)b`, glob=\"src/*.rs\") }}";
        let found = bodies(backtick, "grep_count");
        assert_eq!(string_arg(found[0], "pattern"), Some("a)b"));
        assert_eq!(string_arg(found[0], "glob"), Some("src/*.rs"));
    }

    /// A quote of the other kind inside a string is just a character, so
    /// `command="echo 'hi'"` is the whole command, not `echo `.
    #[test]
    fn string_arguments_may_contain_the_other_quote() {
        let content = r#"{{ shell_output(command="echo 'a, b'", depends_on=['x', "y"]) }}"#;
        let found = bodies(content, "shell_output");
        assert_eq!(string_arg(found[0], "command"), Some("echo 'a, b'"));
        assert_eq!(
            arg(found[0], "depends_on").and_then(string_list),
            Some(vec!["x".to_string(), "y".to_string()])
        );
    }

    /// Arguments come in any order, several calls are all found in file
    /// order, and whitespace around `(`, `=` and `,` is free.
    #[test]
    fn calls_find_every_call_with_arguments_in_any_order() {
        let content = "A {{ grep_count(glob=\"a/*.md\", pattern=\"x\") }}\n\
                       B {{ grep_count (\n pattern = \"y\" ,\n glob = \"b/*.md\"\n) }}";
        let found = bodies(content, "grep_count");
        assert_eq!(found.len(), 2);
        assert_eq!(string_arg(found[0], "pattern"), Some("x"));
        assert_eq!(string_arg(found[0], "glob"), Some("a/*.md"));
        assert_eq!(string_arg(found[1], "pattern"), Some("y"));
        assert_eq!(string_arg(found[1], "glob"), Some("b/*.md"));
        assert_eq!(string_arg(found[1], "nope"), None);
    }

    /// `glob=` inside `grep_count(...)` and `my_glob(...)` are not calls of
    /// `glob`; an unterminated call is skipped; a non-literal value is not
    /// a string argument.
    #[test]
    fn calls_respect_identifier_boundaries_and_literals() {
        let content = "{{ grep_count(pattern=\"x\", glob=\"*.md\") }} {{ my_glob(pattern=\"y\") }} \
                       {{ glob_two(pattern=\"z\") }} {{ glob(pattern=\"ok\") }}";
        assert_eq!(bodies(content, "glob"), vec!["pattern=\"ok\""]);

        assert_eq!(
            bodies("{{ glob(pattern=\"never closed\" }}", "glob"),
            Vec::<&str>::new()
        );

        let found = bodies("{{ glob(pattern=some_var) }}", "glob");
        assert_eq!(found, vec!["pattern=some_var"]);
        assert_eq!(arg(found[0], "pattern"), Some("some_var"));
        assert_eq!(string_arg(found[0], "pattern"), None);
        assert_eq!(string_list("some_list"), None);

        assert_eq!(bodies("{{ version_str() }}", "version_str"), vec![""]);
    }

    fn scan(dir: &Path, template: &str, index: &[&str]) -> ScanResult {
        let source = dir.join("tpl/main.tera");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, template).unwrap();
        let file_index = FileIndex::from_paths(index.iter().map(PathBuf::from).collect());
        let ctx = crate::build_context::BuildContext::new();
        TeraDepAnalyzer::scan_template(&ctx, &source, &file_index).unwrap()
    }

    /// A template calling `copyright_years()` is made from the current
    /// year too; one that does not call it is not.
    #[test]
    fn copyright_years_makes_the_year_a_hash_piece() {
        use chrono::Datelike;
        let temp = tempfile::TempDir::new().unwrap();
        let year = chrono::Local::now().year();
        let with = scan(temp.path(), "© {{ copyright_years() }}\n", &[]);
        assert_eq!(
            with.hash_pieces,
            vec![format!("copyright_years_until:{year}")]
        );
        let without = scan(temp.path(), "no years here\n", &[]);
        assert_eq!(without.hash_pieces, Vec::<String>::new());
    }

    /// Paths resolve against the project root only, as the tera processor
    /// resolves them: a file next to the template that is not also a
    /// project-relative path is not a dependency, while a project-relative
    /// path is, whether on disk or only declared in the file index.
    #[test]
    fn paths_resolve_against_the_project_root_only() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path();
        // Beside the template: the old source-directory resolution found
        // these, the renderer never reads them.
        fs::create_dir_all(dir.join("tpl")).unwrap();
        fs::write(dir.join("tpl/part.tera"), "").unwrap();
        fs::write(dir.join("tpl/cfg.py"), "").unwrap();

        let result = scan(
            dir,
            "{% include \"part.tera\" %}\n\
             {% import \"tpl/macros.tera\" as m %}\n\
             {% set c = load_python(path='cfg.py') %}\n\
             {% set d = load_toml(path=\"cfg/data.toml\") %}\n\
             {{ version_str() }}\n\
             {{ version_str(path=\"cfg/version.lua\") }}\n\
             {{ toml_get(key=\"a.b\", path=\"pyproject.toml\") }}\n",
            &[
                "tpl/macros.tera",
                "cfg/data.toml",
                "config/version.py",
                "cfg/version.lua",
                "pyproject.toml",
            ],
        );
        let deps: Vec<String> = result
            .deps
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        assert_eq!(
            deps,
            vec![
                "tpl/macros.tera",
                "cfg/data.toml",
                "pyproject.toml",
                "config/version.py",
                "cfg/version.lua",
            ]
        );
    }

    /// Whatever a scan reads besides file contents is reported as a probe
    /// that `answer_probe` answers the same way, and a path that resolves
    /// to nothing is reported absent.
    #[test]
    fn scan_reports_probes_and_absent_paths() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path();
        fs::write(dir.join("a.md"), "").unwrap();
        let pattern = format!("{}/*.md", dir.display());
        let result = scan(
            dir,
            &format!(
                "{{{{ glob(pattern=\"{pattern}\") }}}}\n\
                 {{{{ glob(pattern=\"{pattern}\") }}}}\n\
                 {{{{ copyright_years() }}}}\n\
                 {{% include \"no/such/part.tera\" %}}\n"
            ),
            &[],
        );
        let ctx = crate::build_context::BuildContext::new();
        let queries: Vec<&str> = result.probes.iter().map(|p| p.query.as_str()).collect();
        assert_eq!(queries, vec![format!("glob:{pattern}").as_str(), "year"]);
        for probe in &result.probes {
            assert_eq!(answer_probe(&ctx, &probe.query).unwrap(), probe.answer);
        }
        assert_eq!(
            result.probes[0].answer,
            dir.join("a.md").display().to_string()
        );
        assert_eq!(result.absent, vec![PathBuf::from("no/such/part.tera")]);
        assert!(answer_probe(&ctx, "nonsense").is_err());
    }

    /// A `shell_output` whose command contains `)` is complete: its
    /// `depends_on` is seen, and the command literal is the hash piece.
    #[test]
    fn shell_output_with_parentheses_in_command_is_accepted() {
        let temp = tempfile::TempDir::new().unwrap();
        let result = scan(
            temp.path(),
            "{{ shell_output(command=\"echo $(uname -r)\", depends_on=[]) }}\n",
            &[],
        );
        assert_eq!(
            result.hash_pieces,
            vec!["shell_cmd:echo $(uname -r)", "shell_deps:[]"]
        );
    }

    /// `depends_on` is required, and must be a literal list.
    #[test]
    fn shell_output_requires_a_literal_depends_on() {
        let temp = tempfile::TempDir::new().unwrap();
        let dir = temp.path();
        let source = dir.join("main.tera");
        let ctx = crate::build_context::BuildContext::new();
        let index = FileIndex::from_paths(Vec::new());

        fs::write(&source, "{{ shell_output(command=\"date\") }}").unwrap();
        let err = TeraDepAnalyzer::scan_template(&ctx, &source, &index).unwrap_err();
        assert!(
            err.to_string().contains("is missing depends_on=[...]"),
            "{err}"
        );

        fs::write(
            &source,
            "{{ shell_output(command=\"date\", depends_on=deps) }}",
        )
        .unwrap();
        let err = TeraDepAnalyzer::scan_template(&ctx, &source, &index).unwrap_err();
        assert!(
            err.to_string()
                .contains("depends_on must be a literal list"),
            "{err}"
        );
    }
}
