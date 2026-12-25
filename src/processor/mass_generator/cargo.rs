use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{OnceTool, require_planned_output};
use crate::analyzers::lexical_normalize;
use crate::config::{StandardConfig, output_config_hash, resolve_extra_inputs};
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::processor::{
    Processor, SiblingFilter, anchor_display_dir, check_command_output, run_in_anchor_dir,
};

fn default_cargo() -> String {
    "cargo".into()
}

fn default_cargo_profiles() -> Vec<String> {
    vec!["dev".into(), "release".into()]
}

/// Cargo config. Custom: cargo, profiles.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct CargoConfig {
    #[serde(default = "default_cargo")]
    pub cargo: String,
    #[serde(default = "default_cargo_profiles")]
    pub profiles: Vec<String>,
    #[serde(flatten)]
    pub standard: StandardConfig,
}

impl Default for CargoConfig {
    fn default() -> Self {
        Self {
            cargo: "cargo".into(),
            profiles: default_cargo_profiles(),
            standard: StandardConfig::default(),
        }
    }
}

/// Map a Cargo `--profile` name to the subdirectory under `target/`.
fn profile_dir_name(profile: &str) -> &str {
    match profile {
        "dev" | "test" => "debug",
        "release" | "bench" => "release",
        other => other,
    }
}

/// Read and parse a Cargo manifest.
fn read_manifest(cargo_toml: &Path) -> Result<toml::Value> {
    let text = fs::read_to_string(cargo_toml)
        .with_context(|| format!("Failed to read {}", cargo_toml.display()))?;
    toml::from_str(&text).with_context(|| format!("Failed to parse {}", cargo_toml.display()))
}

/// Whether a `[workspace]` path entry is a glob pattern rather than a
/// literal path.
fn is_glob(entry: &str) -> bool {
    entry.contains(['*', '?', '['])
}

/// The directories a list of `[workspace]` path entries (`members`,
/// `default-members`, `exclude`) names, relative to the project root like
/// every graph path: each entry resolved against the workspace directory,
/// a glob (`crates/*`) expanded to the directories it matches. A literal
/// entry must be a directory; a glob match that is not one (a README next
/// to the crates) is passed over.
fn workspace_paths(ws_dir: &Path, entries: &[toml::Value], what: &str) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for entry in entries.iter().filter_map(toml::Value::as_str) {
        let pattern = crate::processor::resolve_anchor_path(ws_dir, entry);
        if is_glob(entry) {
            let pattern_text = pattern.to_string_lossy();
            let matches = glob::glob(&pattern_text).with_context(|| {
                format!("[workspace] {what} entry '{entry}' is not a valid glob")
            })?;
            for found in matches {
                let found = crate::errors::ctx(
                    found,
                    &format!("Failed to expand [workspace] {what} entry '{entry}'"),
                )?;
                if found.is_dir() {
                    dirs.push(lexical_normalize(&found));
                }
            }
        } else {
            dirs.push(lexical_normalize(&pattern));
        }
    }
    dirs.sort();
    dirs.dedup();
    Ok(dirs)
}

/// The `[workspace] members` of the workspace rooted at `ws_toml`: the
/// member directories (globs expanded) minus `exclude` (an excluded
/// directory takes everything below it with it). Every member must hold a
/// `Cargo.toml`: cargo refuses such a workspace, and predicting nothing for
/// the member would silently drop its artifacts from the plan.
fn workspace_member_dirs(ws_toml: &Path, doc: &toml::Value) -> Result<Vec<PathBuf>> {
    let ws_dir = crate::processor::parent_dir_or_empty(ws_toml);
    let workspace = doc.get("workspace");
    let list = |key: &str| -> Vec<toml::Value> {
        workspace
            .and_then(|w| w.get(key))
            .and_then(toml::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let excluded = workspace_paths(ws_dir, &list("exclude"), "exclude")?;
    let mut members = Vec::new();
    for dir in workspace_paths(ws_dir, &list("members"), "members")? {
        if excluded.iter().any(|ex| dir.starts_with(ex)) {
            continue;
        }
        if !dir.join("Cargo.toml").is_file() {
            anyhow::bail!(
                "{}: [workspace] member '{}' has no Cargo.toml",
                ws_toml.display(),
                dir.display()
            );
        }
        members.push(dir);
    }
    Ok(members)
}

/// What a plain `cargo build` in the workspace directory of `ws_toml`
/// builds: whether the root package is in, and which member directories
/// are. With `--workspace` (or `--all`) in `args` (`all_members`), every
/// member and the root; otherwise `default-members` when the manifest sets
/// it (`.` standing for the root); otherwise every member of a virtual
/// manifest, or the root package alone of a manifest that has one.
fn workspace_build_selection(
    ws_toml: &Path,
    doc: &toml::Value,
    all_members: bool,
) -> Result<(bool, Vec<PathBuf>)> {
    let ws_dir = lexical_normalize(crate::processor::parent_dir_or_empty(ws_toml));
    let members = workspace_member_dirs(ws_toml, doc)?;
    let has_root_package = doc.get("package").is_some();
    if all_members {
        return Ok((has_root_package, members));
    }
    if let Some(defaults) = doc
        .get("workspace")
        .and_then(|w| w.get("default-members"))
        .and_then(toml::Value::as_array)
    {
        let selected = workspace_paths(
            crate::processor::parent_dir_or_empty(ws_toml),
            defaults,
            "default-members",
        )?;
        let root_selected = has_root_package && selected.contains(&ws_dir);
        let member_dirs = members
            .into_iter()
            .filter(|m| selected.contains(m))
            .collect();
        return Ok((root_selected, member_dirs));
    }
    if has_root_package {
        Ok((true, Vec::new()))
    } else {
        Ok((false, members))
    }
}

/// The root manifest of the workspace `cargo_toml` is a member of, if any:
/// the one `[package] workspace` names, else the nearest ancestor manifest
/// (up to the project root) with a `[workspace]` — a member when that
/// workspace lists it, standalone when it is excluded, as cargo decides.
/// A workspace rooted above the project root is out of sight: paths are
/// project-relative, and such a layout is not one rsconstruct builds.
fn enclosing_workspace_root(cargo_toml: &Path, doc: &toml::Value) -> Result<Option<PathBuf>> {
    let crate_dir = lexical_normalize(crate::processor::parent_dir_or_empty(cargo_toml));
    if let Some(named) = doc
        .get("package")
        .and_then(|p| p.get("workspace"))
        .and_then(toml::Value::as_str)
    {
        let root_toml =
            lexical_normalize(&crate::processor::resolve_anchor_path(&crate_dir, named))
                .join("Cargo.toml");
        if !root_toml.is_file() {
            anyhow::bail!(
                "{}: [package] workspace = '{named}' but {} does not exist",
                cargo_toml.display(),
                root_toml.display()
            );
        }
        return Ok(Some(root_toml));
    }
    let mut dir = crate_dir.parent();
    while let Some(candidate_dir) = dir {
        let candidate = candidate_dir.join("Cargo.toml");
        if candidate.is_file() {
            let candidate_doc = read_manifest(&candidate)?;
            if candidate_doc.get("workspace").is_some() {
                let members = workspace_member_dirs(&candidate, &candidate_doc)?;
                return Ok(members.contains(&crate_dir).then_some(candidate));
            }
        }
        dir = candidate_dir.parent();
    }
    Ok(None)
}

/// The sibling filter of a crate directory: what, in it, a cargo run reads.
pub const CRATE_SIBLINGS: SiblingFilter<'static> = SiblingFilter {
    extensions: &[".rs", ".toml", "Cargo.lock"],
    excludes: &["/.git/", "/target/", "/.rsconstruct/"],
};

/// The `path = "..."` dependencies a manifest declares, as project-relative
/// directories: in `[dependencies]`, `[dev-dependencies]`,
/// `[build-dependencies]`, their `[target.*]` forms, and
/// `[workspace.dependencies]`.
fn path_dependency_dirs(cargo_toml: &Path, doc: &toml::Value) -> Vec<PathBuf> {
    const TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
    let crate_dir = crate::processor::parent_dir_or_empty(cargo_toml);
    let mut holders: Vec<&toml::Value> = vec![doc];
    holders.extend(doc.get("workspace"));
    if let Some(targets) = doc.get("target").and_then(toml::Value::as_table) {
        holders.extend(targets.values());
    }
    let mut dirs = Vec::new();
    for holder in holders {
        for table in TABLES {
            let Some(deps) = holder.get(table).and_then(toml::Value::as_table) else {
                continue;
            };
            for dep in deps.values() {
                if let Some(path) = dep.get("path").and_then(toml::Value::as_str) {
                    dirs.push(lexical_normalize(&crate::processor::resolve_anchor_path(
                        crate_dir, path,
                    )));
                }
            }
        }
    }
    dirs
}

/// The files `include_str!`, `include_bytes!` and `include!` name with a
/// string literal in the Rust source `text` of `source`, resolved as rustc
/// resolves them (relative to the source file) and kept when they exist. A
/// path built at compile time (`concat!(env!("OUT_DIR"), ...)`) is not a
/// literal and is not found here; such a file belongs in `dep_inputs`.
fn included_files(source: &Path, text: &str) -> Vec<PathBuf> {
    static INCLUDE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"\binclude(?:_str|_bytes)?!\s*\(\s*"([^"\\]+)"\s*\)"#)
            .expect("a valid regex")
    });
    let dir = crate::processor::parent_dir_or_empty(source);
    INCLUDE
        .captures_iter(text)
        .map(|c| lexical_normalize(&crate::processor::resolve_anchor_path(dir, &c[1])))
        .filter(|path| path.is_file())
        .collect()
}

/// What a cargo run on the crate at `cargo_toml` reads outside the crate's
/// own Rust and manifest files (`siblings`, the crate directory through
/// [`CRATE_SIBLINGS`]), so that editing any of it runs cargo again:
///
/// - the crates it depends on by `path`, and theirs, wherever they are in
///   the project;
/// - the workspace root's manifest and `Cargo.lock`, which decide a
///   member's dependency versions, features and profiles;
/// - the files its sources embed with `include_str!` and friends
///   (templates, SQL, data files), which are not `.rs` and so are not
///   siblings.
pub fn inputs_beyond_crate_dir(
    cargo_toml: &Path,
    siblings: &[PathBuf],
    file_index: &FileIndex,
) -> Result<Vec<PathBuf>> {
    let query = |dir: &Path| {
        file_index.query(
            dir,
            CRATE_SIBLINGS.extensions,
            CRATE_SIBLINGS.excludes,
            &[],
            &[],
            &[],
        )
    };
    let mut seen: std::collections::BTreeSet<PathBuf> = siblings.iter().cloned().collect();
    seen.insert(cargo_toml.to_path_buf());
    let mut found: Vec<PathBuf> = Vec::new();
    let mut add = |path: PathBuf, found: &mut Vec<PathBuf>| {
        if seen.insert(path.clone()) {
            found.push(path);
        }
    };

    // Path dependencies, transitively. A dependency outside the project
    // root, or one whose manifest is not there, is cargo's to report.
    let mut visited: std::collections::BTreeSet<PathBuf> =
        std::collections::BTreeSet::from([cargo_toml.to_path_buf()]);
    let mut manifests = vec![cargo_toml.to_path_buf()];
    let doc = read_manifest(cargo_toml)?;
    if let Some(root_toml) = enclosing_workspace_root(cargo_toml, &doc)? {
        let root_dir = crate::processor::parent_dir_or_empty(&root_toml);
        add(root_dir.join("Cargo.lock"), &mut found);
        add(root_toml.clone(), &mut found);
        if visited.insert(root_toml.clone()) {
            manifests.push(root_toml);
        }
    }
    while let Some(manifest) = manifests.pop() {
        let manifest_doc = read_manifest(&manifest)?;
        for dir in path_dependency_dirs(&manifest, &manifest_doc) {
            if dir.starts_with("..") {
                continue;
            }
            let dep_toml = dir.join("Cargo.toml");
            if !dep_toml.is_file() || !visited.insert(dep_toml.clone()) {
                continue;
            }
            for file in query(&dir) {
                add(file, &mut found);
            }
            manifests.push(dep_toml);
        }
    }
    found.retain(|path| path.is_file());

    // Embedded files, of the crate's sources and of its path dependencies'.
    let sources: Vec<PathBuf> = siblings
        .iter()
        .chain(found.iter())
        .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        .cloned()
        .collect();
    for source in sources {
        // Read as bytes: a source file need not be UTF-8 for rustc to be
        // the one to say so.
        let bytes =
            fs::read(&source).with_context(|| format!("Failed to read {}", source.display()))?;
        if !bytes.windows(7).any(|w| w == b"include") {
            continue;
        }
        for included in included_files(&source, &String::from_utf8_lossy(&bytes)) {
            add(included, &mut found);
        }
    }
    Ok(found)
}

/// The directory cargo keeps `target/` in for `cargo_toml`: the workspace
/// root's when the crate is a member, the crate's own otherwise. Cargo runs
/// without `--target-dir`, so this is where it writes.
fn target_root(cargo_toml: &Path, doc: &toml::Value) -> Result<PathBuf> {
    let root_toml = enclosing_workspace_root(cargo_toml, doc)?;
    let dir = root_toml.as_deref().map_or_else(
        || crate::processor::parent_dir_or_empty(cargo_toml),
        crate::processor::parent_dir_or_empty,
    );
    Ok(dir.to_path_buf())
}

/// Enumerate the top-level artifact filenames (`<bin>`, `lib<name>.rlib`,
/// `lib<name>.so`/`.dylib`, `lib<name>.a`) that `cargo build` run in the
/// directory of `cargo_toml` writes into the workspace's
/// `target/<profile_dir>/`: the manifest's own package when cargo's
/// selection includes it, and the workspace members it builds
/// ([`workspace_build_selection`]).
fn planned_cargo_artifacts(
    cargo_toml: &Path,
    doc: &toml::Value,
    all_members: bool,
    features: &FeatureSelection,
) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let (root_selected, member_dirs) = workspace_build_selection(cargo_toml, doc, all_members)?;
    if root_selected {
        collect_package_artifacts(cargo_toml, doc, features, &mut out)?;
    }
    for member_dir in member_dirs {
        let member_toml = member_dir.join("Cargo.toml");
        let member_doc = read_manifest(&member_toml)?;
        collect_package_artifacts(&member_toml, &member_doc, features, &mut out)?;
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// The files the library target produces, one for each of its crate types.
fn push_lib_artifacts(lib_table: Option<&toml::Table>, pkg_name: &str, out: &mut Vec<String>) {
    let raw_name = lib_table
        .and_then(|t| t.get("name"))
        .and_then(toml::Value::as_str)
        .unwrap_or(pkg_name);
    let lib_name = raw_name.replace('-', "_");
    let proc_macro = lib_table
        .and_then(|t| t.get("proc-macro").or_else(|| t.get("proc_macro")))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false);
    let crate_types: Vec<&str> = lib_table
        .and_then(|t| t.get("crate-type").or_else(|| t.get("crate_type")))
        .and_then(toml::Value::as_array)
        .map_or_else(
            || {
                if proc_macro {
                    vec!["proc-macro"]
                } else {
                    vec!["rlib"]
                }
            },
            |arr| arr.iter().filter_map(toml::Value::as_str).collect(),
        );
    for ct in crate_types {
        match ct {
            "lib" | "rlib" => out.push(format!("lib{lib_name}.rlib")),
            "staticlib" => out.push(format!("lib{lib_name}.a")),
            "dylib" | "cdylib" | "proc-macro" => out.push(format!(
                "{}{lib_name}{}",
                std::env::consts::DLL_PREFIX,
                std::env::consts::DLL_SUFFIX
            )),
            _ => {}
        }
    }
}

/// The features a cargo command line turns on: `--all-features`,
/// `--no-default-features`, and the names given to `--features` / `-F`
/// (separated by commas or spaces, repeatable, `=` form included).
#[derive(Debug, Default, PartialEq, Eq)]
struct FeatureSelection {
    all: bool,
    no_default: bool,
    named: std::collections::BTreeSet<String>,
}

impl FeatureSelection {
    fn from_args(args: &[String]) -> Self {
        let mut selection = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let list = match arg.as_str() {
                "--all-features" => {
                    selection.all = true;
                    continue;
                }
                "--no-default-features" => {
                    selection.no_default = true;
                    continue;
                }
                "--features" | "-F" => args.next().map(String::as_str),
                other => other
                    .strip_prefix("--features=")
                    .or_else(|| other.strip_prefix("-F")),
            };
            if let Some(list) = list {
                selection.named.extend(
                    list.split([',', ' '])
                        .filter(|f| !f.is_empty())
                        .map(str::to_string),
                );
            }
        }
        selection
    }

    /// The features of the package in `doc` that are on: the selected ones
    /// (the defaults unless turned off) and every feature those enable in
    /// the `[features]` table. `None` when all are (`--all-features`).
    fn enabled(&self, doc: &toml::Value) -> Option<std::collections::BTreeSet<String>> {
        if self.all {
            return None;
        }
        let table = doc.get("features").and_then(toml::Value::as_table);
        let mut pending: Vec<String> = self.named.iter().cloned().collect();
        if !self.no_default {
            pending.push("default".to_string());
        }
        let mut enabled = std::collections::BTreeSet::new();
        while let Some(feature) = pending.pop() {
            if !enabled.insert(feature.clone()) {
                continue;
            }
            let implied = table
                .and_then(|t| t.get(&feature))
                .and_then(toml::Value::as_array);
            for other in implied
                .into_iter()
                .flatten()
                .filter_map(toml::Value::as_str)
            {
                pending.push(other.to_string());
            }
        }
        Some(enabled)
    }

    /// Whether cargo builds the `[[bin]]` target `bin` of the package in
    /// `doc`: a target with `required-features` is skipped, without an
    /// error, unless every one of them is on.
    fn builds(&self, doc: &toml::Value, bin: &toml::Value) -> bool {
        let Some(required) = bin.get("required-features").and_then(toml::Value::as_array) else {
            return true;
        };
        self.enabled(doc).is_none_or(|enabled| {
            required
                .iter()
                .filter_map(toml::Value::as_str)
                .all(|feature| enabled.contains(feature))
        })
    }
}

/// The artifacts of the `[package]` in `doc` (none for a virtual manifest).
fn collect_package_artifacts(
    cargo_toml: &Path,
    doc: &toml::Value,
    features: &FeatureSelection,
    out: &mut Vec<String>,
) -> Result<()> {
    let crate_dir = crate::processor::parent_dir_or_empty(cargo_toml);

    if let Some(pkg) = doc.get("package").and_then(toml::Value::as_table) {
        let pkg_name = pkg
            .get("name")
            .and_then(toml::Value::as_str)
            .with_context(|| format!("{} [package] is missing `name`", cargo_toml.display()))?;
        let autolib = pkg
            .get("autolib")
            .and_then(toml::Value::as_bool)
            .unwrap_or(true);
        let autobins = pkg
            .get("autobins")
            .and_then(toml::Value::as_bool)
            .unwrap_or(true);

        let lib_table = doc.get("lib").and_then(toml::Value::as_table);
        let has_lib = lib_table.is_some()
            || (autolib
                && crate::processor::resolve_anchor_path(crate_dir, "src/lib.rs").is_file());
        if has_lib {
            push_lib_artifacts(lib_table, pkg_name, out);
        }

        let mut bin_names = Vec::new();
        // Names a `[[bin]]` claims whether or not it is built, so that
        // auto-discovery below does not plan a target the manifest
        // declares and the selected features leave out.
        let mut declared_names: Vec<String> = Vec::new();
        let mut main_rs_claimed = false;
        if let Some(bins) = doc.get("bin").and_then(toml::Value::as_array) {
            for bin in bins {
                if let Some(name) = bin.get("name").and_then(toml::Value::as_str) {
                    declared_names.push(name.to_string());
                    if features.builds(doc, bin) {
                        bin_names.push(name.to_string());
                    }
                }
                if bin
                    .get("path")
                    .and_then(toml::Value::as_str)
                    .is_some_and(|p| p == "src/main.rs")
                {
                    main_rs_claimed = true;
                }
            }
        }
        if autobins {
            if !main_rs_claimed
                && !declared_names.iter().any(|n| n == pkg_name)
                && crate::processor::resolve_anchor_path(crate_dir, "src/main.rs").is_file()
            {
                bin_names.push(pkg_name.to_string());
            }
            let src_bin = crate::processor::resolve_anchor_path(crate_dir, "src/bin");
            if src_bin.is_dir() {
                let entries = fs::read_dir(&src_bin)
                    .with_context(|| format!("Failed to read {}", src_bin.display()))?;
                for entry in entries {
                    let entry =
                        entry.with_context(|| format!("Failed to read {}", src_bin.display()))?;
                    let path = entry.path();
                    if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("rs") {
                        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                            && !declared_names.iter().any(|n| n == stem)
                        {
                            declared_names.push(stem.to_string());
                            bin_names.push(stem.to_string());
                        }
                    } else if path.is_dir()
                        && path.join("main.rs").is_file()
                        && let Some(stem) = path.file_name().and_then(|s| s.to_str())
                        && !declared_names.iter().any(|n| n == stem)
                    {
                        declared_names.push(stem.to_string());
                        bin_names.push(stem.to_string());
                    }
                }
            }
        }
        out.extend(bin_names);
    }

    Ok(())
}

/// The `(name, directory)` of every package a `cargo build` run in the
/// directory of `cargo_toml` compiles itself: the manifest's own package when
/// cargo's selection includes it, and the workspace members it builds
/// ([`workspace_build_selection`]). Directories are project-relative.
fn built_packages(
    cargo_toml: &Path,
    doc: &toml::Value,
    all_members: bool,
) -> Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    let mut push = |toml_path: &Path, doc: &toml::Value| {
        if let Some(name) = doc
            .get("package")
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
        {
            out.push((
                name.to_string(),
                crate::processor::parent_dir_or_empty(toml_path).to_path_buf(),
            ));
        }
    };
    let (root_selected, member_dirs) = workspace_build_selection(cargo_toml, doc, all_members)?;
    if root_selected {
        push(cargo_toml, doc);
    }
    for member_dir in member_dirs {
        let member_toml = member_dir.join("Cargo.toml");
        push(&member_toml, &read_manifest(&member_toml)?);
    }
    Ok(out)
}

/// The `output` file of the last run of `package`'s build script under
/// `build_dir` (`target/<profile_dir>/build`), if it has run: cargo keeps one
/// `<package>-<16 hex digits>` directory per build-script unit (features and
/// profiles each get their own, and old ones are never swept), so the most
/// recently written `output` among them is the one the current tree produced.
fn latest_build_script_output(build_dir: &Path, package: &str) -> Option<PathBuf> {
    let prefix = format!("{package}-");
    fs::read_dir(build_dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix(&prefix))
                .is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .filter_map(|entry| {
            let output = entry.path().join("output");
            let mtime = fs::metadata(&output).and_then(|m| m.modified()).ok()?;
            Some((mtime, output))
        })
        .max_by_key(|(mtime, _)| *mtime)
        .map(|(_, output)| output)
}

/// What a build script's `output` tells cargo to watch: the paths of its
/// `cargo:rerun-if-changed=` lines and the variable names of its
/// `cargo:rerun-if-env-changed=` lines (either spelling, `cargo:` or
/// `cargo::`), in order of appearance.
fn parse_build_script_watches(output: &str) -> (Vec<&str>, Vec<&str>) {
    let mut paths = Vec::new();
    let mut env_vars = Vec::new();
    for line in output.lines() {
        let Some(directive) = line
            .strip_prefix("cargo::")
            .or_else(|| line.strip_prefix("cargo:"))
        else {
            continue;
        };
        if let Some(path) = directive.strip_prefix("rerun-if-changed=") {
            paths.push(path);
        } else if let Some(var) = directive.strip_prefix("rerun-if-env-changed=") {
            env_vars.push(var);
        }
    }
    (paths, env_vars)
}

/// `path` (as cargo got it from a build script of the package in
/// `package_dir`) as a graph path, with each directory expanded to the
/// files under it, as cargo watches a directory by everything in it. A
/// relative path is the package directory's, as for cargo; an absolute one
/// counts only when it lies inside the project (`project_root`), since
/// graph paths are project-relative. A path that does not exist is passed
/// over: there is nothing to hash, and cargo itself reruns such a script on
/// every build, which no input could mirror.
fn watched_files(package_dir: &Path, path: &str, project_root: &Path) -> Vec<PathBuf> {
    let raw = Path::new(path);
    let resolved = if raw.is_absolute() {
        match raw.strip_prefix(project_root) {
            Ok(rel) => rel.to_path_buf(),
            Err(_) => return Vec::new(),
        }
    } else {
        lexical_normalize(&crate::processor::resolve_anchor_path(package_dir, path))
    };
    if resolved.is_file() {
        return vec![resolved];
    }
    if !resolved.is_dir() {
        return Vec::new();
    }
    let mut files: Vec<PathBuf> = ignore::WalkBuilder::new(&resolved)
        .standard_filters(false)
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|t| t.is_file()))
        .map(ignore::DirEntry::into_path)
        .collect();
    files.sort();
    files
}

/// What the build scripts of the packages a `cargo build` of `cargo_toml`
/// compiles told cargo, on their last run in `target/<profile_dir>/`, to
/// rerun them for: the watched files (graph paths, sorted, each once) and
/// the watched environment variables as `NAME=value` (`NAME` alone when
/// unset), sorted.
///
/// A build script makes the artifacts depend on whatever it reads, and
/// cargo relinks them whenever one of those changes. When rsconstruct does
/// not know that input, its cache key stays put while cargo's artifact
/// moves on: the build restores the stale cached artifact on every run, and
/// the next cargo invocation over the same `target/` (`cargo nextest run`)
/// relinks the current one under it. The fleet's build.rs, which embeds the
/// git SHA, dirty flag and build time and watches `.git/HEAD`, `.git/index`
/// and every tracked file, hit exactly that after every commit and every
/// edit to a non-Rust file. Nothing is found before the first build, which
/// is right: with no cache entry the first build runs cargo anyway.
fn build_script_watches(
    cargo_toml: &Path,
    doc: &toml::Value,
    all_members: bool,
    profile_dir: &Path,
) -> Result<(Vec<PathBuf>, Vec<String>)> {
    let project_root = std::env::current_dir().context("Failed to read the current directory")?;
    let build_dir = target_root(cargo_toml, doc)?
        .join("target")
        .join(profile_dir)
        .join("build");
    let mut files = std::collections::BTreeSet::new();
    let mut env = std::collections::BTreeSet::new();
    for (package, package_dir) in built_packages(cargo_toml, doc, all_members)? {
        let Some(output) = latest_build_script_output(&build_dir, &package) else {
            continue;
        };
        let text = fs::read_to_string(&output)
            .with_context(|| format!("Failed to read {}", output.display()))?;
        let (paths, env_vars) = parse_build_script_watches(&text);
        for path in paths {
            files.extend(watched_files(&package_dir, path, &project_root));
        }
        for var in env_vars {
            env.insert(
                std::env::var(var)
                    .map_or_else(|_| var.to_string(), |value| format!("{var}={value}")),
            );
        }
    }
    Ok((files.into_iter().collect(), env.into_iter().collect()))
}

pub struct CargoProcessor {
    config: CargoConfig,
    runs: Mutex<BTreeMap<(PathBuf, String), Arc<OnceTool>>>,
}

impl CargoProcessor {
    pub const fn new(config: CargoConfig) -> Self {
        Self {
            config,
            runs: Mutex::new(BTreeMap::new()),
        }
    }

    fn run_guard(&self, cargo_toml: &Path, profile: &str) -> Arc<OnceTool> {
        let mut guard = self.runs.lock();
        Arc::clone(
            guard
                .entry((cargo_toml.to_path_buf(), profile.to_string()))
                .or_insert_with(|| Arc::new(OnceTool::new())),
        )
    }

    /// The directory under `target/` that `profile` is built into:
    /// `<profile_dir>`, or `<triple>/<profile_dir>` when `args` carry
    /// `--target <triple>`. Several `--target`s build the artifacts once
    /// per triple, which the plan does not model, so that is refused by
    /// name rather than left to fail as a missing output.
    fn profile_subdir(&self, profile: &str) -> Result<PathBuf> {
        let args = &self.config.standard.args;
        let mut triples: Vec<&str> = Vec::new();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            if arg == "--target" {
                triples.extend(iter.next().map(String::as_str));
            } else if let Some(triple) = arg.strip_prefix("--target=") {
                triples.push(triple);
            }
        }
        match triples.as_slice() {
            [] => Ok(PathBuf::from(profile_dir_name(profile))),
            [triple] => Ok(Path::new(triple).join(profile_dir_name(profile))),
            _ => anyhow::bail!(
                "cargo args name {} targets ({}); one instance builds for one target, \
                 so give each target its own [processor.mass_generator.cargo.<name>] instance",
                triples.len(),
                triples.join(", ")
            ),
        }
    }

    /// Whether `args` select the whole workspace (`--workspace`, or its old
    /// spelling `--all`).
    fn builds_all_members(&self) -> bool {
        self.config
            .standard
            .args
            .iter()
            .any(|arg| arg == "--workspace" || arg == "--all")
    }

    /// The files one `cargo <command> --profile <profile>` run in the
    /// directory of `cargo_toml` produces, as graph paths, and whether they
    /// are stamps rsconstruct writes itself. For `build`: the artifacts of
    /// the crate (and of the workspace members a root builds) under the
    /// workspace's `target/<profile_dir>/` — the workspace root's for a
    /// member crate, since cargo runs without `--target-dir`. For a command
    /// that produces nothing (`check`, `clippy`) or a package with no
    /// artifact: one stamp under the crate's own `target/<profile_dir>/`,
    /// so every crate of a workspace keeps a stamp of its own.
    fn planned_outputs(&self, cargo_toml: &Path, profile: &str) -> Result<(Vec<PathBuf>, bool)> {
        let subcommand = self
            .config
            .standard
            .require_command(crate::processor::names::CARGO)?;
        let doc = read_manifest(cargo_toml)?;
        let profile_dir = self.profile_subdir(profile)?;
        if subcommand == "build" {
            let artifacts = planned_cargo_artifacts(
                cargo_toml,
                &doc,
                self.builds_all_members(),
                &FeatureSelection::from_args(&self.config.standard.args),
            )?;
            if !artifacts.is_empty() {
                let target_dir = target_root(cargo_toml, &doc)?
                    .join("target")
                    .join(&profile_dir);
                return Ok((
                    artifacts.iter().map(|a| target_dir.join(a)).collect(),
                    false,
                ));
            }
        }
        let own_target_dir = crate::processor::parent_dir_or_empty(cargo_toml)
            .join("target")
            .join(&profile_dir);
        Ok((
            vec![own_target_dir.join(format!(".rsconstruct-{subcommand}.stamp"))],
            true,
        ))
    }

    /// Run cargo build in the Cargo.toml's directory with the given profile
    fn execute_cargo(
        &self,
        ctx: &crate::invocation::Invocation<'_>,
        cargo_toml: &Path,
        profile: &str,
    ) -> Result<()> {
        let subcommand = self
            .config
            .standard
            .require_command(crate::processor::names::CARGO)?;
        let (planned, is_stamp) = self.planned_outputs(cargo_toml, profile)?;
        for path in &planned {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(anyhow::Error::from(e)
                        .context(format!("Failed to remove stale output {}", path.display())));
                }
            }
        }

        let mut cmd = Command::new(&self.config.cargo);
        cmd.arg(subcommand);
        cmd.args(["--profile", profile]);
        for arg in &self.config.standard.args {
            cmd.arg(arg);
        }
        let output = run_in_anchor_dir(ctx, &mut cmd, cargo_toml)?;
        check_command_output(
            &output,
            format_args!(
                "cargo {} --profile {} in {}",
                subcommand,
                profile,
                anchor_display_dir(cargo_toml)
            ),
        )?;
        if is_stamp {
            for path in &planned {
                crate::processor::ensure_output_dir(path)?;
                fs::write(path, format!("{subcommand} {profile}\n"))
                    .with_context(|| format!("Failed to write {}", path.display()))?;
            }
        }
        Ok(())
    }
}

impl Processor for CargoProcessor {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    fn config_json(&self) -> Option<String> {
        crate::processor::ProcessorBase::config_json(&self.config)
    }

    fn replaces_own_outputs(&self) -> bool {
        true
    }

    fn required_tools(&self) -> Vec<String> {
        crate::processor::with_declared_tools(
            vec![self.config.cargo.clone()],
            &self.config.standard,
        )
    }

    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        let Some(files) = crate::processor::scan_or_skip(&self.config.standard, file_index) else {
            return Ok(());
        };

        let siblings = CRATE_SIBLINGS;
        let config_hash = output_config_hash(
            &self.config,
            &crate::config::checksum_fields_of(instance_name),
        );
        let extra = resolve_extra_inputs(&self.config.standard.dep_inputs)?;
        let scanned: std::collections::BTreeSet<&PathBuf> = files.iter().collect();

        for anchor in &files {
            let anchor_dir = crate::processor::parent_dir_or_empty(anchor);

            // A member crate whose workspace root is scanned too, and whose
            // root `cargo build` builds it, is the root's business: the root
            // already plans its artifacts (under the one shared `target/`),
            // and a second run from the member directory would race it.
            let doc = read_manifest(anchor)?;
            if let Some(root_toml) = enclosing_workspace_root(anchor, &doc)?
                && scanned.contains(&root_toml)
            {
                let root_doc = read_manifest(&root_toml)?;
                let (_, built) =
                    workspace_build_selection(&root_toml, &root_doc, self.builds_all_members())?;
                if built.contains(&lexical_normalize(anchor_dir)) {
                    continue;
                }
            }

            let sibling_files = file_index.query(
                anchor_dir,
                siblings.extensions,
                siblings.excludes,
                &[],
                &[],
                &[],
            );

            let mut base_inputs =
                crate::processor::build_anchor_inputs(anchor, &sibling_files, &extra);
            for input in inputs_beyond_crate_dir(anchor, &sibling_files, file_index)? {
                if !base_inputs.contains(&input) {
                    base_inputs.push(input);
                }
            }

            for profile in &self.config.profiles {
                let (outputs, _) = self.planned_outputs(anchor, profile)?;
                let (watched, watched_env) = build_script_watches(
                    anchor,
                    &doc,
                    self.builds_all_members(),
                    &self.profile_subdir(profile)?,
                )?;
                let mut inputs = base_inputs.clone();
                let mut seen: std::collections::BTreeSet<PathBuf> =
                    inputs.iter().cloned().collect();
                inputs.extend(watched.into_iter().filter(|p| seen.insert(p.clone())));
                let watched_env = watched_env.join("\n");
                for output_path in outputs {
                    let hash = crate::checksum::hash_parts(&[
                        &config_hash,
                        profile,
                        &output_path.display().to_string(),
                        &watched_env,
                    ]);
                    graph.add_product_with(
                        inputs.clone(),
                        vec![output_path],
                        instance_name,
                        Some(hash),
                        Some(profile),
                        Vec::new(),
                    )?;
                }
            }
        }

        Ok(())
    }

    fn execute(&self, ctx: &crate::invocation::Invocation<'_>, product: &Product) -> Result<()> {
        let profile = product.variant.as_deref().unwrap_or("dev");
        let cargo_toml = product.primary_input();
        let guard = self.run_guard(cargo_toml, profile);
        guard.run(&self.config.cargo, || {
            self.execute_cargo(ctx, cargo_toml, profile)
        })?;
        require_planned_output(product, &self.config.cargo)
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| Box::new(CargoProcessor::new(cfg)))
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 2,
        name: "cargo",
        processor_type: crate::processor::ProcessorType::MassGenerator,
        create: plugin_create,
        fields: &[
            crate::config::FieldSpec { name: "cargo", ty: crate::config::FieldType::String,
                affects_output: true, required: false,
                doc: "Path to the cargo executable" },
            crate::config::FieldSpec { name: "profiles", ty: crate::config::FieldType::StringArray,
                affects_output: true, required: false,
                doc: "Build profiles to run (e.g. dev, release)" },
        ],
        omit_standard_fields: &["formats", "dep_auto", "output_dir", "batch"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &["Cargo.toml"], src_exclude_dirs: &[] }),
        defaults: Some(crate::config::ProcessorDefaults { command: "build", ..crate::config::ProcessorDefaults::EMPTY }),
        defconfig_json: crate::registries::default_config_json::<CargoConfig>,
        keywords: &["rust", "builder", "cargo", "rs", "package-manager"],
        description: "Build Rust projects using Cargo",
        implementation: crate::registries::Implementation::ExternalRust,
        supports_batch: false,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: Some(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A package manifest with a `src/lib.rs` in `dir`.
    fn write_lib_crate(dir: &Path, name: &str) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )
        .unwrap();
        std::fs::write(dir.join("src/lib.rs"), "").unwrap();
    }

    /// `tmp/ws`: a workspace whose members are `crates/*` minus
    /// `crates/skipped`, with crates `foo`, `bar`, `skipped` and a README
    /// under `crates/`, plus `tools/standalone` outside the workspace.
    fn write_workspace(tmp: &Path, root_manifest: &str) -> PathBuf {
        let ws = tmp.join("ws");
        std::fs::create_dir_all(ws.join("crates")).unwrap();
        std::fs::write(ws.join("Cargo.toml"), root_manifest).unwrap();
        std::fs::write(ws.join("crates/README.md"), "not a crate\n").unwrap();
        write_lib_crate(&ws.join("crates/foo"), "foo");
        write_lib_crate(&ws.join("crates/bar"), "bar");
        write_lib_crate(&ws.join("crates/skipped"), "skipped");
        write_lib_crate(&ws.join("tools/standalone"), "standalone");
        ws
    }

    const VIRTUAL_ROOT: &str =
        "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/skipped\"]\n";

    /// A `cargo build` processor with `args`. The `build` command is the
    /// plugin default the registry applies; `CargoConfig::default()` alone
    /// has none.
    fn build_processor(args: &[&str]) -> CargoProcessor {
        let mut cfg = CargoConfig::default();
        cfg.standard.command = "build".to_string();
        cfg.standard.args = args.iter().map(|a| (*a).to_string()).collect();
        CargoProcessor::new(cfg)
    }

    #[test]
    fn build_script_watches_parse_both_spellings_and_ignore_the_rest() {
        let output = "cargo:rustc-env=GIT_SHA=abc\n\
                      cargo:rerun-if-changed=.git/HEAD\n\
                      cargo::rerun-if-changed=src/main.rs\n\
                      cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH\n\
                      cargo::rerun-if-env-changed=CC\n\
                      warning: cargo:rerun-if-changed=not-a-directive\n";
        let (paths, env) = parse_build_script_watches(output);
        assert_eq!(paths, vec![".git/HEAD", "src/main.rs"]);
        assert_eq!(env, vec!["SOURCE_DATE_EPOCH", "CC"]);
    }

    /// The newest `output` of the package's own `<name>-<hash>` directories
    /// wins; a package whose name merely starts with it (`foo-bar`) and a
    /// directory with no `output` (the compiled script's) are not it.
    #[test]
    fn latest_build_script_output_picks_the_newest_of_the_package() {
        let tmp = tempfile::TempDir::new().unwrap();
        let build = tmp.path();
        let write = |dir: &str, secs: u64| {
            std::fs::create_dir_all(build.join(dir)).unwrap();
            let out = build.join(dir).join("output");
            std::fs::write(&out, dir).unwrap();
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options()
                .write(true)
                .open(&out)
                .unwrap()
                .set_modified(t)
                .unwrap();
        };
        write("foo-0123456789abcdef", 1_000);
        write("foo-fedcba9876543210", 2_000);
        write("foo-bar-0123456789abcdef", 3_000);
        std::fs::create_dir_all(build.join("foo-aaaaaaaaaaaaaaaa")).unwrap();
        assert_eq!(
            latest_build_script_output(build, "foo"),
            Some(build.join("foo-fedcba9876543210/output"))
        );
        assert_eq!(latest_build_script_output(build, "baz"), None);
        assert_eq!(
            latest_build_script_output(&build.join("missing"), "foo"),
            None
        );
    }

    /// Relative paths are the package directory's, a directory stands for
    /// the files under it, and what does not exist or lies outside the
    /// project is passed over.
    #[test]
    fn watched_files_resolve_expand_and_skip() {
        let tmp = tempfile::TempDir::new().unwrap();
        let pkg = tmp.path().join("pkg");
        std::fs::create_dir_all(pkg.join("assets/sub")).unwrap();
        std::fs::write(pkg.join("build.rs"), "").unwrap();
        std::fs::write(pkg.join("assets/a.txt"), "").unwrap();
        std::fs::write(pkg.join("assets/sub/b.txt"), "").unwrap();
        assert_eq!(
            watched_files(&pkg, "build.rs", tmp.path()),
            vec![pkg.join("build.rs")]
        );
        assert_eq!(
            watched_files(&pkg, "assets", tmp.path()),
            vec![pkg.join("assets/a.txt"), pkg.join("assets/sub/b.txt")]
        );
        assert_eq!(
            watched_files(&pkg, "missing.txt", tmp.path()),
            Vec::<PathBuf>::new()
        );
        assert_eq!(
            watched_files(&pkg, "/etc/hostname", tmp.path()),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn workspace_members_expand_globs_and_honour_exclude() {
        let tmp = tempfile::TempDir::new().unwrap();
        let ws = write_workspace(tmp.path(), VIRTUAL_ROOT);
        let root_toml = ws.join("Cargo.toml");
        let members =
            workspace_member_dirs(&root_toml, &read_manifest(&root_toml).unwrap()).unwrap();
        assert_eq!(members, vec![ws.join("crates/bar"), ws.join("crates/foo")]);

        // A literal member without a manifest is an error, not a silent gap.
        std::fs::write(
            &root_toml,
            "[workspace]\nmembers = [\"crates/foo\", \"crates/missing\"]\n",
        )
        .unwrap();
        let err =
            workspace_member_dirs(&root_toml, &read_manifest(&root_toml).unwrap()).unwrap_err();
        assert!(
            format!("{err:#}").contains("member") && format!("{err:#}").contains("crates/missing"),
            "{err:#}"
        );
    }

    #[test]
    fn member_crates_find_their_workspace_root_and_its_target_dir() {
        let tmp = tempfile::TempDir::new().unwrap();
        let ws = write_workspace(tmp.path(), VIRTUAL_ROOT);
        let root_toml = ws.join("Cargo.toml");

        let foo = ws.join("crates/foo/Cargo.toml");
        let foo_doc = read_manifest(&foo).unwrap();
        assert_eq!(
            enclosing_workspace_root(&foo, &foo_doc).unwrap(),
            Some(root_toml.clone())
        );
        assert_eq!(target_root(&foo, &foo_doc).unwrap(), ws);

        // Excluded by the nearest workspace: standalone, its own target dir.
        let skipped = ws.join("crates/skipped/Cargo.toml");
        let skipped_doc = read_manifest(&skipped).unwrap();
        assert_eq!(
            enclosing_workspace_root(&skipped, &skipped_doc).unwrap(),
            None
        );
        assert_eq!(
            target_root(&skipped, &skipped_doc).unwrap(),
            ws.join("crates/skipped")
        );

        // `[package] workspace` names the root outright.
        let standalone = ws.join("tools/standalone/Cargo.toml");
        let mut text = std::fs::read_to_string(&standalone).unwrap();
        text.push_str("workspace = \"../..\"\n");
        std::fs::write(&standalone, text).unwrap();
        let standalone_doc = read_manifest(&standalone).unwrap();
        assert_eq!(
            enclosing_workspace_root(&standalone, &standalone_doc).unwrap(),
            Some(root_toml)
        );

        // Planned outputs of a member land under the workspace's target dir.
        let processor = build_processor(&[]);
        let (outputs, is_stamp) = processor.planned_outputs(&foo, "dev").unwrap();
        assert!(!is_stamp);
        assert_eq!(outputs, vec![ws.join("target/debug/libfoo.rlib")]);
    }

    /// What a root `cargo build` builds: every member of a virtual
    /// workspace, only the root package of a root-package workspace (all
    /// members with `--workspace`), and `default-members` when set.
    #[test]
    fn root_build_predicts_what_cargo_selects() {
        let tmp = tempfile::TempDir::new().unwrap();
        let ws = write_workspace(tmp.path(), VIRTUAL_ROOT);
        let root_toml = ws.join("Cargo.toml");
        let artifacts = |processor: &CargoProcessor| -> Vec<String> {
            let (outputs, is_stamp) = processor.planned_outputs(&root_toml, "dev").unwrap();
            assert!(!is_stamp);
            outputs
                .iter()
                .map(|p| {
                    assert_eq!(p.parent().unwrap(), ws.join("target/debug"));
                    p.file_name().unwrap().to_string_lossy().into_owned()
                })
                .collect()
        };
        let plain = build_processor(&[]);
        assert_eq!(artifacts(&plain), vec!["libbar.rlib", "libfoo.rlib"]);

        // A root package: alone by default, with every member on --workspace.
        std::fs::write(
            &root_toml,
            "[package]\nname = \"root\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/skipped\"]\n",
        )
        .unwrap();
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(ws.join("src/main.rs"), "fn main() {}\n").unwrap();
        assert_eq!(artifacts(&plain), vec!["root"]);
        let whole = build_processor(&["--workspace"]);
        assert_eq!(
            artifacts(&whole),
            vec!["libbar.rlib", "libfoo.rlib", "root"]
        );

        // default-members narrows the plain build; `.` would keep the root.
        std::fs::write(
            &root_toml,
            "[package]\nname = \"root\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/skipped\"]\ndefault-members = [\"crates/foo\"]\n",
        )
        .unwrap();
        assert_eq!(artifacts(&plain), vec!["libfoo.rlib"]);
    }

    /// A crate's inputs reach past its directory: a path dependency
    /// elsewhere in the project, the workspace root's manifest and lock,
    /// and the files its sources embed.
    #[test]
    fn inputs_reach_path_dependencies_workspace_root_and_embedded_files() {
        const FILES: [(&str, &str); 7] = [
            ("Cargo.toml", "[workspace]\nmembers = [\"app\"]\n"),
            ("Cargo.lock", ""),
            (
                "app/Cargo.toml",
                "[package]\nname = \"app\"\n[dependencies]\nlib = { path = \"../lib\" }\n",
            ),
            (
                "app/src/main.rs",
                "const T: &str = include_str!(\"../templates/page.html\");\nfn main() {}\n",
            ),
            ("app/templates/page.html", "<p>"),
            ("lib/Cargo.toml", "[package]\nname = \"lib\"\n"),
            ("lib/src/lib.rs", ""),
        ];
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        for (path, text) in FILES {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let index = FileIndex::from_paths(FILES.iter().map(|(p, _)| root.join(p)).collect());
        let siblings = vec![root.join("app/Cargo.toml"), root.join("app/src/main.rs")];
        let mut found =
            inputs_beyond_crate_dir(&root.join("app/Cargo.toml"), &siblings, &index).unwrap();
        found.sort();
        let expected: Vec<PathBuf> = [
            "Cargo.lock",
            "Cargo.toml",
            "app/templates/page.html",
            "lib/Cargo.toml",
            "lib/src/lib.rs",
        ]
        .iter()
        .map(|p| root.join(p))
        .collect();
        assert_eq!(found, expected);
    }

    /// A `[[bin]]` with `required-features` is built only when they are
    /// on, directly, through the defaults, or through another feature.
    #[test]
    fn required_features_decide_whether_a_bin_is_planned() {
        let tmp = tempfile::TempDir::new().unwrap();
        let manifest = tmp.path().join("Cargo.toml");
        fs::write(
            &manifest,
            "[package]\nname = \"app\"\n[features]\ndefault = [\"base\"]\nbase = []\n\
             cli = [\"extra\"]\nextra = []\n\
             [[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\nrequired-features = [\"extra\"]\n\
             [[bin]]\nname = \"basic\"\npath = \"src/basic.rs\"\nrequired-features = [\"base\"]\n",
        )
        .unwrap();
        let doc = read_manifest(&manifest).unwrap();
        let planned = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
            planned_cargo_artifacts(&manifest, &doc, false, &FeatureSelection::from_args(&args))
                .unwrap()
        };
        assert_eq!(planned(&[]), ["basic"]);
        assert_eq!(planned(&["--features", "cli"]), ["basic", "tool"]);
        assert_eq!(planned(&["-Fextra", "--no-default-features"]), ["tool"]);
        assert_eq!(planned(&["--all-features"]), ["basic", "tool"]);
    }

    #[test]
    fn a_target_triple_moves_the_profile_directory() {
        assert_eq!(
            build_processor(&[]).profile_subdir("dev").unwrap(),
            Path::new("debug")
        );
        assert_eq!(
            build_processor(&["--target", "x86_64-unknown-linux-musl"])
                .profile_subdir("release")
                .unwrap(),
            Path::new("x86_64-unknown-linux-musl/release")
        );
        assert!(
            build_processor(&["--target=a", "--target=b"])
                .profile_subdir("dev")
                .is_err()
        );
    }

    #[test]
    fn lexical_normalize_folds_dot_and_dotdot() {
        assert_eq!(
            lexical_normalize(Path::new("./crates/foo")),
            PathBuf::from("crates/foo")
        );
        assert_eq!(
            lexical_normalize(Path::new("crates/foo/../bar")),
            PathBuf::from("crates/bar")
        );
        assert_eq!(
            lexical_normalize(Path::new("crates/foo/../..")),
            PathBuf::from("")
        );
    }
}
