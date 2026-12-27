//! `rsconstruct.lock`: the exact versions of the external tools a project
//! builds with, the way `Cargo.lock` and `uv.lock` record its libraries.
//!
//! `rsconstruct.toml` names tools by bare name — a processor's tools, the
//! `[dependencies]` lists — and a bare name alone would let every CI runner
//! install whatever release was newest that day. This file records which
//! release the project builds with. It is written by `rsconstruct tool
//! lock`, read by `tool install` and `tool check`, and
//! checked by `build` in CI (for the processors that build; see
//! [`Coverage`]). rsconstruct itself is not locked: the fleet's
//! `scripts/ci-install-tools.sh` downloads the latest release (only the last
//! few releases stay published, so a pinned one would vanish from under CI,
//! and every release would have meant a fleet-wide lock bump). Locks written
//! before 2026-10-26 carry an `[rsconstruct]` table; it is accepted so they
//! keep parsing, ignored, and left out of the next rewrite.
//!
//! What is locked is what rsconstruct itself installs from a registry:
//! crates (`cargo`), npm packages, gems, and the release assets of the
//! `binary` install method (by URL and SHA-256). Packages a project
//! lockfile already pins (uv.lock, package-lock.json) belong to that file:
//! a project's Python packages, the Python tools its processors run
//! included, are all pinned by uv.lock, so this file never pins one.
//! System packages (apt and friends) come with the OS image and are not
//! locked.
//!
//! Outside CI a missing or incomplete lock is filled in (only the missing
//! entries are resolved; nothing already locked moves). In CI (`CI=true`)
//! it is an error: a lock written on a runner is never committed, so each
//! runner would resolve its own versions. Moving locked entries to newer
//! releases is `rsconstruct tool lock --upgrade` and nothing else.
//!
//! Crates, npm packages, gems and non-`.deb` binaries are installed into
//! the project itself (see `tool_store`), so each project runs exactly its
//! locked versions, in CI and on a developer machine alike. `.deb` binaries
//! go onto the machine.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::build_context::BuildContext;
use crate::processor::ProcessorMap;
use crate::tools::Method;

pub const LOCK_FILE: &str = "rsconstruct.lock";
/// The file `rsconstruct tool lock` wrote before rsconstruct.lock existed.
/// It recorded machine-local tool paths, so it cannot be converted; finding
/// one is an error that says to delete it.
pub const LEGACY_LOCK_FILE: &str = ".tools.versions";
const LOCK_VERSION: u32 = 1;

const LOCK_HEADER: &str = "\
# rsconstruct.lock: the exact tool versions this project builds with.
# Written by `rsconstruct tool lock`; move to newer releases with
# `rsconstruct tool lock --upgrade`. Commit this file; do not edit it by hand.
";

/// The registry-backed install methods whose versions the lock records,
/// besides `binary`.
const VERSIONED_METHODS: [Method; 3] = [Method::Cargo, Method::Gem, Method::Npm];

/// The parsed contents of rsconstruct.lock.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolLock {
    pub version: u32,
    /// The `[rsconstruct]` table of a lock written before 2026-10-26, when
    /// `tool lock` recorded the release it ran as for CI to download. Read
    /// so a committed lock keeps parsing under `deny_unknown_fields`, never
    /// consulted, and never written: a rewrite drops it (see
    /// [`describe_changes`]).
    #[serde(default, skip_serializing)]
    pub rsconstruct: Option<LegacySelfPin>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cargo: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub gem: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub npm: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub binary: BTreeMap<String, BinaryPin>,
}

/// The body of the legacy `[rsconstruct]` table: the release `tool lock` ran
/// as. Only ever parsed, see [`ToolLock::rsconstruct`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacySelfPin {
    pub version: String,
}

/// One `binary` recipe, pinned: the exact asset to download, the hash it
/// must have, and how to recognize the installed result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinaryPin {
    pub url: String,
    /// SHA-256 of the downloaded file (the archive, for an archive).
    pub sha256: String,
    /// SHA-256 of the installed executable, for every recipe but a `.deb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable_sha256: Option<String>,
    /// A `.deb`'s package name and version, as dpkg will report them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deb_package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deb_version: Option<String>,
}

impl ToolLock {
    fn empty() -> Self {
        Self {
            version: LOCK_VERSION,
            ..Self::default()
        }
    }

    fn versions(&self, method: Method) -> &BTreeMap<String, String> {
        match method {
            Method::Cargo => &self.cargo,
            Method::Gem => &self.gem,
            Method::Npm => &self.npm,
            other => unreachable!("not a versioned lock method: {other}"),
        }
    }

    fn versions_mut(&mut self, method: Method) -> &mut BTreeMap<String, String> {
        match method {
            Method::Cargo => &mut self.cargo,
            Method::Gem => &mut self.gem,
            Method::Npm => &mut self.npm,
            other => unreachable!("not a versioned lock method: {other}"),
        }
    }

    /// The locked version of `name` under the versioned `method`.
    pub fn version(&self, method: Method, name: &str) -> Option<&String> {
        self.versions(method).get(name)
    }

    /// `package` as an install request for `method`, pinned to its locked
    /// version: `name@1.2.3` for cargo and npm, `name:1.2.3` for gem.
    /// Returned unchanged for a method the lock does not version, when the
    /// lock has no entry for it, or when the entry already carries its own
    /// version constraint, which then stands as written.
    pub fn pinned(&self, method: Method, package: &str) -> String {
        if !VERSIONED_METHODS.contains(&method) || !is_bare(method, package) {
            return package.to_string();
        }
        let Some(version) = self.versions(method).get(package) else {
            return package.to_string();
        };
        match method {
            Method::Gem => format!("{package}:{version}"),
            _ => format!("{package}@{version}"),
        }
    }
}

/// Whether `package` is a bare name the lock can pin, rather than a request
/// that already says which version it wants (`pkg@1.0`, `rake:13.0`).
fn is_bare(method: Method, package: &str) -> bool {
    match method {
        // A scoped package starts with '@'; only a later '@' is a version.
        Method::Npm => package.rfind('@').is_none_or(|i| i == 0),
        Method::Gem => !package.contains(':'),
        Method::Cargo => !package.contains('@'),
        _ => false,
    }
}

/// A cargo, npm or gem request that names its own version (`pkg@1.2.0`,
/// `@scope/pkg@2.0.0`, `rake:13.0`), split into name and version. None for a
/// bare name, which the lock pins instead, and for other methods.
pub fn split_versioned(method: Method, package: &str) -> Option<(String, String)> {
    let (name, version) = match method {
        Method::Cargo => package.split_once('@')?,
        Method::Npm => match package.rfind('@') {
            Some(i) if i > 0 => (&package[..i], &package[i + 1..]),
            _ => return None,
        },
        Method::Gem => package.split_once(':')?,
        _ => return None,
    };
    (!name.is_empty() && !version.is_empty()).then(|| (name.to_string(), version.to_string()))
}

/// Everything a project's lock must hold: the tools its configured
/// processors install from a registry and its `[dependencies]` packages,
/// by install method.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub cargo: BTreeSet<String>,
    pub gem: BTreeSet<String>,
    pub npm: BTreeSet<String>,
    pub binary: BTreeSet<String>,
    /// `[dependencies]` requests that name their own version (`pkg@1.2.0`),
    /// as `(method, name) -> version`. The lock does not pin them, the
    /// config does; they are checked against what is installed all the
    /// same, or a version edited in rsconstruct.toml passed every check
    /// while the old one kept running.
    pub versioned: BTreeMap<(Method, String), String>,
}

impl Wanted {
    fn names(&self, method: Method) -> &BTreeSet<String> {
        match method {
            Method::Cargo => &self.cargo,
            Method::Gem => &self.gem,
            Method::Npm => &self.npm,
            Method::Binary => &self.binary,
            other => unreachable!("not a lock method: {other}"),
        }
    }

    /// Record `package` under `method` when the lock can pin it. Returns
    /// whether it was recorded.
    fn add(&mut self, method: Method, package: &str) -> bool {
        let set = match method {
            Method::Cargo => &mut self.cargo,
            Method::Gem => &mut self.gem,
            Method::Npm => &mut self.npm,
            Method::Binary => {
                if !crate::tools::binary_is_pinnable(package) {
                    return false;
                }
                self.binary.insert(package.to_string());
                return true;
            }
            _ => return false,
        };
        if !is_bare(method, package) {
            return false;
        }
        set.insert(package.to_string());
        true
    }
}

/// Collect what the project's lock must hold.
///
/// Processor tools are taken by the install method `tool install` uses for
/// them (the one in the slot of their preferred target). A processor tool
/// that a project lockfile already pins — a Python package in uv.lock, a
/// Node package in package-lock.json — is left to that file: `tool install
/// project` installs it from there, and a second pin here could only
/// disagree with it. A Python tool uv.lock does not pin is an error: the
/// repo's `.venv` is uv's, so pyproject.toml is the one place to declare
/// it. `[dependencies]` entries are always included; `tool install
/// project` installs them with these pins.
pub fn collect_wanted(
    processors: &ProcessorMap,
    enabled: &dyn Fn(&str) -> bool,
    deps: &crate::config::DependenciesConfig,
    root: &Path,
) -> Result<Wanted> {
    let LockfileOwned {
        pip: uv_owned,
        npm: npm_owned,
    } = lockfile_owned(deps, root)?;

    let mut unpinned_python: BTreeSet<String> = BTreeSet::new();
    let mut wanted = Wanted::default();
    let mut names: Vec<&String> = processors.keys().collect();
    names.sort();
    for name in names {
        if !enabled(name) {
            continue;
        }
        for tool in processors[name].required_tools() {
            // A repo-local script (`scripts/check.py`) is not installed.
            if tool.contains('/') {
                continue;
            }
            let Some(method) =
                crate::tools::tool_info(&tool).and_then(crate::tools::ToolInfo::preferred_method)
            else {
                continue;
            };
            match method.method {
                Method::Pip => {
                    let name = crate::config::normalized_distribution_name(method.package);
                    if !uv_owned.contains(&name) {
                        unpinned_python.insert(method.package.to_string());
                    }
                }
                Method::Npm if npm_owned.contains(method.package) => {}
                _ => {
                    wanted.add(method.method, method.package);
                }
            }
        }
    }
    // uv builds a Python project's .venv, so the project locks the uv that
    // `tool install project` installs ahead of `uv sync`.
    if crate::config::has_python_deps(root)?
        && let Some(method) =
            crate::tools::tool_info("uv").and_then(crate::tools::ToolInfo::preferred_method)
    {
        wanted.add(method.method, method.package);
    }
    if !unpinned_python.is_empty() {
        let names: Vec<&str> = unpinned_python.iter().map(String::as_str).collect();
        return Err(crate::exit_code::config_error(format!(
            "these Python tools are not pinned by uv.lock: {}. The repo's .venv is uv's, so \
             add them to pyproject.toml's dev dependency group (`uv add --dev {}`), which \
             also updates uv.lock",
            names.join(", "),
            names.join(" "),
        )));
    }
    for (method, list) in [
        (Method::Cargo, &deps.cargo),
        (Method::Gem, &deps.gem),
        (Method::Npm, &deps.npm),
    ] {
        for package in list {
            if !wanted.add(method, package)
                && let Some((name, version)) = split_versioned(method, package)
            {
                wanted.versioned.insert((method, name), version);
            }
        }
    }
    // npm installs a Node project's packages and they run on node, so the
    // project locks the node `tool install project` installs ahead of them.
    if (!wanted.npm.is_empty() || !deps.node_deps(root)?.is_empty())
        && let Some(method) =
            crate::tools::tool_info("node").and_then(crate::tools::ToolInfo::preferred_method)
    {
        wanted.add(method.method, method.package);
    }
    Ok(wanted)
}

/// The packages a project lockfile pins, which rsconstruct.lock therefore
/// leaves alone.
#[derive(Debug, Default, PartialEq, Eq)]
struct LockfileOwned {
    /// PEP 503-normalized names pinned by uv.lock.
    pip: BTreeSet<String>,
    /// Names pinned by package-lock.json.
    npm: BTreeSet<String>,
}

/// What uv.lock and package-lock.json own. package-lock.json counts only
/// when `tool install project` installs from it: one that is on disk but
/// not the configured source (`npm_source = "package-json"`) pins nothing,
/// so its packages must be locked here or they float.
fn lockfile_owned(deps: &crate::config::DependenciesConfig, root: &Path) -> Result<LockfileOwned> {
    let mut owned = LockfileOwned::default();
    let uv_lock = root.join("uv.lock");
    if uv_lock.exists() {
        owned.pip = crate::config::uv_lock_pinned_deps(&uv_lock)?
            .iter()
            .map(|req| crate::config::normalized_distribution_name(req))
            .collect();
    }
    let package_lock = root.join("package-lock.json");
    if deps.npm_source == crate::config::NpmSource::PackageLock && package_lock.exists() {
        owned.npm = crate::config::package_lock_pins(&package_lock)?
            .into_keys()
            .collect();
    }
    Ok(owned)
}

/// Fail when the pre-rsconstruct.lock file is still around.
fn reject_legacy_lock() -> Result<()> {
    if Path::new(LEGACY_LOCK_FILE).exists() {
        return Err(crate::exit_code::config_error(format!(
            "{LEGACY_LOCK_FILE} is no longer read: rsconstruct.lock replaced it, and its \
             machine-local tool paths cannot be converted. Delete {LEGACY_LOCK_FILE} and run \
             `rsconstruct tool lock`."
        )));
    }
    Ok(())
}

/// Read rsconstruct.lock. Returns None if it doesn't exist.
pub fn read_lock_file() -> Result<Option<ToolLock>> {
    let path = Path::new(LOCK_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let content =
        fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    parse_lock(&content).map(Some)
}

/// Read the rsconstruct.lock at `path` (another project's, for one).
pub fn read_lock_at(path: &Path) -> Result<ToolLock> {
    let content =
        fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    parse_lock(&content).with_context(|| format!("in {}", path.display()))
}

fn parse_lock(content: &str) -> Result<ToolLock> {
    let lock: ToolLock = toml::from_str(content)
        .map_err(|e| crate::exit_code::config_error(format!("Failed to parse {LOCK_FILE}: {e}")))?;
    if lock.version != LOCK_VERSION {
        return Err(crate::exit_code::config_error(format!(
            "{LOCK_FILE} has format version {}, but this rsconstruct reads version \
             {LOCK_VERSION}",
            lock.version
        )));
    }
    Ok(lock)
}

fn render_lock(lock: &ToolLock) -> Result<String> {
    let body = toml::to_string(lock).context("Failed to serialize rsconstruct.lock")?;
    Ok(format!("{LOCK_HEADER}\n{body}"))
}

/// Write rsconstruct.lock atomically (temp file + rename), so a crash
/// never leaves a truncated lock. Under the project's lock: the tools a
/// running build was started with do not change beneath it.
fn write_lock_file(lock: &ToolLock) -> Result<()> {
    crate::state::lock()?;
    let path = Path::new(LOCK_FILE);
    let text = render_lock(lock)?;
    let tmp = format!("{LOCK_FILE}.tmp");
    fs::write(&tmp, text).with_context(|| format!("Failed to write {tmp}"))?;
    fs::rename(&tmp, path)
        .with_context(|| format!("Failed to move {tmp} into place as {}", path.display()))?;
    Ok(())
}

/// Lock entries as `(method, name)` pairs.
type Entries = Vec<(Method, String)>;

/// The entries `wanted` needs that `lock` lacks, and the ones `lock` holds
/// that nothing needs any more.
fn diff(lock: &ToolLock, wanted: &Wanted) -> (Entries, Entries) {
    let mut missing = Vec::new();
    let mut stale = Vec::new();
    for method in VERSIONED_METHODS {
        let locked = lock.versions(method);
        let names = wanted.names(method);
        missing.extend(
            names
                .iter()
                .filter(|n| !locked.contains_key(*n))
                .map(|n| (method, n.clone())),
        );
        stale.extend(
            locked
                .keys()
                .filter(|n| !names.contains(*n))
                .map(|n| (method, n.clone())),
        );
    }
    missing.extend(
        wanted
            .binary
            .iter()
            .filter(|n| !lock.binary.contains_key(*n))
            .map(|n| (Method::Binary, n.clone())),
    );
    stale.extend(
        lock.binary
            .keys()
            .filter(|n| !wanted.binary.contains(*n))
            .map(|n| (Method::Binary, n.clone())),
    );
    (missing, stale)
}

/// The latest release of `name` in `method`'s registry.
fn resolve_version(method: Method, name: &str) -> Result<String> {
    let (url, pointer) = match method {
        Method::Cargo => (
            format!("https://crates.io/api/v1/crates/{name}"),
            "/crate/max_stable_version",
        ),
        Method::Gem => (
            format!("https://rubygems.org/api/v1/versions/{name}/latest.json"),
            "/version",
        ),
        // A scoped name's '/' is part of the package, not a path step.
        Method::Npm => (
            format!(
                "https://registry.npmjs.org/{}/latest",
                name.replace('/', "%2F")
            ),
            "/version",
        ),
        other => unreachable!("not a versioned lock method: {other}"),
    };
    let json = crate::download::get_json(&url)?;
    json.pointer(pointer)
        .and_then(serde_json::Value::as_str)
        .filter(|v| !v.is_empty() && *v != "unknown")
        .map(str::to_string)
        .with_context(|| format!("{url} names no released version of {method} package {name}"))
}

/// Fill `lock`'s entry for `(method, name)` from the registry.
fn resolve_into(
    ctx: &BuildContext,
    lock: &mut ToolLock,
    method: Method,
    name: &str,
    verbose: bool,
) -> Result<()> {
    if verbose {
        println!("Resolving {method} {name}");
    }
    if method == Method::Binary {
        let pin = crate::tools::lock_binary(ctx, name, verbose)
            .with_context(|| format!("Failed to lock binary {name}"))?;
        lock.binary.insert(name.to_string(), pin);
    } else {
        let version = resolve_version(method, name)
            .with_context(|| format!("Failed to lock {method} package {name}"))?;
        lock.versions_mut(method).insert(name.to_string(), version);
    }
    Ok(())
}

/// How much of the lock a check against it judges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    /// The lock holds exactly what is wanted: nothing missing, nothing
    /// unused. `tool check` and the installs in CI, which see the whole
    /// project.
    Exact,
    /// The lock holds at least what is wanted; what else it holds is not
    /// judged. The `build` check, which sees only the processors with
    /// products in the graph (after `-p`/`-x`): an entry that selection does
    /// not need may still be needed by a processor outside it.
    AtLeast,
}

/// The committed lock, as CI reads it: it must exist and cover `wanted` to
/// the degree `coverage` asks.
fn read_locked(wanted: &Wanted, coverage: Coverage) -> Result<ToolLock> {
    reject_legacy_lock()?;
    let Some(lock) = read_lock_file()? else {
        return Err(lock_error(format!(
            "No {LOCK_FILE} found. Run `rsconstruct tool lock` outside CI and commit it."
        )));
    };
    let (missing, stale) = diff(&lock, wanted);
    let mut problems: Vec<String> = Vec::new();
    problems.extend(
        missing
            .iter()
            .map(|(m, n)| format!("{m} {n} — needed but not locked")),
    );
    if coverage == Coverage::Exact {
        problems.extend(
            stale
                .iter()
                .map(|(m, n)| format!("{m} {n} — locked but no longer needed")),
        );
    }
    if !problems.is_empty() {
        return Err(lock_error(format!(
            "{LOCK_FILE} does not match this project (run `rsconstruct tool lock` \
             outside CI and commit the result):\n{}",
            problems.join("\n")
        )));
    }
    Ok(lock)
}

/// How a command treats a lock that is missing or does not cover the
/// project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockMode {
    /// The lock must exist and cover the project exactly; anything else is
    /// an error. CI.
    Locked,
    /// Resolve and add what is missing, drop what nothing needs; never move
    /// an entry that is already locked. Outside CI.
    Fill,
    /// Resolve every entry afresh. `tool lock --upgrade`; the named form
    /// is [`upgrade_named`].
    Upgrade,
}

impl LockMode {
    /// The mode for installs and builds: Locked in CI, Fill elsewhere.
    pub fn for_environment() -> Self {
        if crate::config::running_in_ci() {
            Self::Locked
        } else {
            Self::Fill
        }
    }
}

/// The lock after `sync`, and what syncing changed in it.
pub struct Synced {
    pub lock: ToolLock,
    /// No lock existed before; this one was just written.
    pub created: bool,
    /// One `+ method name version`, `- method name` or
    /// `~ method name old -> new` line per change.
    pub changes: Vec<String>,
}

impl Synced {
    /// Print what changed, unless nothing did. A lock that was just created
    /// is always announced, even one with no entries (a project whose tools
    /// are all apt packages): the file is new and must be committed.
    pub fn report(&self) {
        if self.changes.is_empty() && !self.created {
            return;
        }
        for line in &self.changes {
            println!("  {line}");
        }
        if self.created {
            println!("Created {LOCK_FILE}; commit it.");
        } else {
            println!("Updated {LOCK_FILE}; commit it.");
        }
    }
}

fn entry_label(lock: &ToolLock, method: Method, name: &str) -> String {
    if method == Method::Binary {
        lock.binary
            .get(name)
            .map_or_else(String::new, |p| p.url.clone())
    } else {
        lock.versions(method).get(name).cloned().unwrap_or_default()
    }
}

/// Bring rsconstruct.lock in line with `wanted` according to `mode`, and
/// return it.
pub fn sync(ctx: &BuildContext, wanted: &Wanted, mode: LockMode, verbose: bool) -> Result<Synced> {
    if mode == LockMode::Locked {
        let lock = read_locked(wanted, Coverage::Exact)?;
        return Ok(Synced {
            lock,
            created: false,
            changes: Vec::new(),
        });
    }

    reject_legacy_lock()?;
    let existing = read_lock_file()?;
    let upgrade_all = mode == LockMode::Upgrade;
    rewrite(ctx, wanted, existing, upgrade_all, &[], verbose)
}

/// `tool lock --upgrade <name>...`: everything `tool lock` does, plus
/// re-resolve the entries `names` select to their latest release. A name
/// selects that tool under every install method the project locks it for.
/// A name the project does not lock is an error, not a no-op: a typo must
/// not look like "already the latest" (and `rsconstruct` is such a name —
/// rsconstruct itself is not locked).
pub fn upgrade_named(
    ctx: &BuildContext,
    wanted: &Wanted,
    names: &[String],
    verbose: bool,
) -> Result<Synced> {
    reject_legacy_lock()?;
    let targets = select_entries(wanted, names)?;
    let existing = read_lock_file()?;
    rewrite(ctx, wanted, existing, false, &targets, verbose)
}

/// The `(method, name)` entries `names` select from `wanted`.
fn select_entries(wanted: &Wanted, names: &[String]) -> Result<Entries> {
    let mut targets = Vec::new();
    let mut unknown = Vec::new();
    for name in names {
        let before = targets.len();
        for method in VERSIONED_METHODS.iter().copied().chain([Method::Binary]) {
            if wanted.names(method).contains(name) {
                targets.push((method, name.clone()));
            }
        }
        if targets.len() == before {
            unknown.push(name.as_str());
        }
    }
    if !unknown.is_empty() {
        return Err(crate::exit_code::config_error(format!(
            "not a tool this project locks: {} (see the entries in {LOCK_FILE})",
            unknown.join(", ")
        )));
    }
    Ok(targets)
}

/// Write the lock for `wanted`, starting from `existing`: drop unused
/// entries, resolve missing ones, and re-resolve `reresolve` (or, with
/// `fresh`, every entry). A legacy `[rsconstruct]` table is dropped.
fn rewrite(
    ctx: &BuildContext,
    wanted: &Wanted,
    existing: Option<ToolLock>,
    fresh: bool,
    reresolve: &[(Method, String)],
    verbose: bool,
) -> Result<Synced> {
    let created = existing.is_none();
    let before = existing.unwrap_or_else(ToolLock::empty);
    let mut lock = if fresh {
        ToolLock::empty()
    } else {
        before.clone()
    };
    for &(method, ref name) in reresolve {
        if method == Method::Binary {
            lock.binary.remove(name);
        } else {
            lock.versions_mut(method).remove(name);
        }
    }
    let (missing, stale) = diff(&lock, wanted);
    for &(method, ref name) in &stale {
        if method == Method::Binary {
            lock.binary.remove(name);
        } else {
            lock.versions_mut(method).remove(name);
        }
    }
    for &(method, ref name) in &missing {
        resolve_into(ctx, &mut lock, method, name, verbose)?;
    }
    lock.rsconstruct = None;

    let changes = describe_changes(&before, &lock);
    if created || lock != before {
        write_lock_file(&lock)?;
    }
    Ok(Synced {
        lock,
        created,
        changes,
    })
}

/// One line per entry that differs between `before` and `after`.
fn describe_changes(before: &ToolLock, after: &ToolLock) -> Vec<String> {
    let mut changes = Vec::new();
    // Dropping the legacy table is a change the user must see: without this
    // line a rewrite that did nothing else would be reported as "up to
    // date" while the file on disk changed.
    if let (Some(old), None) = (&before.rsconstruct, &after.rsconstruct) {
        changes.push(format!(
            "- rsconstruct {} (rsconstruct itself is no longer locked; CI downloads the latest release)",
            old.version
        ));
    }
    let methods = VERSIONED_METHODS.iter().copied().chain([Method::Binary]);
    for method in methods {
        let keys = |l: &ToolLock| -> BTreeSet<String> {
            if method == Method::Binary {
                l.binary.keys().cloned().collect()
            } else {
                l.versions(method).keys().cloned().collect()
            }
        };
        let all: BTreeSet<String> = keys(before).union(&keys(after)).cloned().collect();
        for name in all {
            let old = entry_label(before, method, &name);
            let new = entry_label(after, method, &name);
            match (old.is_empty(), new.is_empty()) {
                (true, false) => changes.push(format!("+ {method} {name} {new}")),
                (false, true) => changes.push(format!("- {method} {name}")),
                (false, false) if old != new => {
                    changes.push(format!("~ {method} {name} {old} -> {new}"));
                }
                _ => {}
            }
        }
    }
    changes
}

fn lock_error(msg: String) -> anyhow::Error {
    crate::exit_code::RsconstructError::new(crate::exit_code::RsconstructExitCode::ToolError, msg)
        .into()
}

/// A locked tool whose installed copy is not the locked one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub method: Method,
    pub name: String,
    pub locked: String,
    /// What is installed instead, or None when nothing is.
    pub installed: Option<String>,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.installed {
            Some(found) => write!(
                f,
                "{} {} — locked {}, installed {found}",
                self.method, self.name, self.locked
            ),
            None => write!(
                f,
                "{} {} — locked {}, not installed",
                self.method, self.name, self.locked
            ),
        }
    }
}

/// The Python packages installed in the environment the `[build] python`
/// interpreter on PATH
/// belongs to (the repo's `.venv`, which rsconstruct puts first on PATH),
/// with their versions, among `names`. Asks the interpreter itself, not
/// `pip show`: a uv-managed venv has no pip. Used by `doctor`.
pub fn installed_pip_versions(ctx: &BuildContext, names: &[&str]) -> BTreeMap<String, String> {
    const SCRIPT: &str = "\
import sys, importlib.metadata as m
for n in sys.argv[1:]:
    try:
        print(n, m.version(n))
    except m.PackageNotFoundError:
        pass
";
    let mut cmd = std::process::Command::new(crate::python_env::interpreter());
    cmd.arg("-c").arg(SCRIPT).args(names);
    let Ok(out) =
        crate::processor::run_command_capture(&crate::invocation::Invocation::outside(ctx), &cmd)
    else {
        return BTreeMap::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(n, v)| (n.to_string(), v.trim().to_string()))
        .collect()
}

/// The installed version of a pinned `.deb` binary, as dpkg reports it.
fn installed_deb_version(ctx: &BuildContext, package: &str) -> Option<String> {
    let mut cmd = std::process::Command::new("dpkg-query");
    cmd.args(["-W", "-f", "${Version}", package]);
    let out =
        crate::processor::run_command_capture(&crate::invocation::Invocation::outside(ctx), &cmd)
            .ok()?;
    let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !version.is_empty()).then_some(version)
}

/// How the project's tool directory records a pinned binary: by the
/// SHA-256 of its executable. None for a `.deb`, which is not installed
/// there.
pub fn binary_version(pin: &BinaryPin) -> Option<String> {
    if pin.deb_package.is_some() {
        return None;
    }
    pin.executable_sha256
        .as_ref()
        .map(|sha| format!("sha256-{sha}"))
}

/// The locked tools among `wanted` whose installed copy is not the locked
/// one. Crates, npm packages, gems and non-`.deb` binaries are judged by
/// the project's tool directory, and `.deb` binaries by dpkg.
pub fn mismatches(ctx: &BuildContext, lock: &ToolLock, wanted: &Wanted) -> Vec<Mismatch> {
    let mut found = Vec::new();
    let mut push = |method: Method, name: &str, locked: &str, installed: Option<String>| {
        found.push(Mismatch {
            method,
            name: name.to_string(),
            locked: locked.to_string(),
            installed,
        });
    };

    let in_project = crate::tool_store::installed_versions(Path::new("."));
    let project_version = |method: Method, name: &str| -> Option<String> {
        in_project
            .get(&(method, name.to_string()))
            .map(|versions| versions.join(", "))
    };
    // The right version in `pkgs/` is not yet a tool that runs: the build
    // finds tools through `bin/`, and with an entry missing there (a sync
    // that stopped half way, a link removed by hand) the machine's copy of
    // the tool answers instead, at whatever version it has.
    let judge = |method: Method, name: &str, locked: &str| -> Option<Option<String>> {
        let have = project_version(method, name);
        if have.as_deref() != Some(locked) {
            return Some(have);
        }
        let package = crate::tool_store::Package::new(method, name, locked);
        let unlinked = crate::tool_store::unlinked_executables(Path::new("."), &package);
        (!unlinked.is_empty()).then(|| {
            Some(format!(
                "{locked}, but not linked into the project's tool bin/: {}",
                unlinked.join(", ")
            ))
        })
    };
    for method in VERSIONED_METHODS {
        for name in wanted.names(method) {
            if let Some(locked) = lock.versions(method).get(name)
                && let Some(have) = judge(method, name, locked)
            {
                push(method, name, locked, have);
            }
        }
    }
    for (&(method, ref name), version) in &wanted.versioned {
        if let Some(have) = judge(method, name, version) {
            push(method, name, version, have);
        }
    }
    for name in &wanted.binary {
        let Some(pin) = lock.binary.get(name) else {
            continue;
        };
        let (locked, have) = match (&pin.deb_package, &pin.deb_version) {
            (Some(package), Some(version)) => {
                (version.clone(), installed_deb_version(ctx, package))
            }
            _ => match binary_version(pin) {
                Some(version) => match judge(Method::Binary, name, &version) {
                    Some(have) => (version, have),
                    None => continue,
                },
                None => continue,
            },
        };
        if have.as_ref() != Some(&locked) {
            push(Method::Binary, name, &locked, have);
        }
    }
    found
}

/// Check that rsconstruct.lock covers `wanted` (exactly, or at least — see
/// [`Coverage`]) and that every wanted tool is installed at its locked
/// version. `tool check` asks for the whole project exactly; the `build`
/// check in CI and with `--verify-tool-versions` asks for the processors
/// that build.
pub fn verify(ctx: &BuildContext, wanted: &Wanted, coverage: Coverage) -> Result<ToolLock> {
    let lock = read_locked(wanted, coverage)?;
    let found = mismatches(ctx, &lock, wanted);
    if !found.is_empty() {
        let lines: Vec<String> = found.iter().map(ToString::to_string).collect();
        return Err(lock_error(format!(
            "Installed tools do not match {LOCK_FILE} (run `rsconstruct tool install machine` \
             and `rsconstruct tool install project`):\n{}",
            lines.join("\n")
        )));
    }
    Ok(lock)
}

/// Identify a single tool for cache-keying purposes.
///
/// A tool of the machine (a system binary, the interpreter a venv links
/// to) is identified by the resolved binary's `(path, size, mtime)` — no
/// `--version` subprocess and, critically, no read of the file's bytes.
///
/// Content-hashing the binary was the obvious choice and measured terribly:
/// tool binaries are big (pandoc is ~200 MB here) and there are dozens of
/// them, which made this 45% of a cold build. `(path, size, mtime)` is the
/// same identity assumption the mtime cache already makes for every input
/// file in the project, so keying tools this way is not a weaker standard
/// than the rest of the build — and it is strictly stronger than a
/// `--version` string, which misses a rebuilt binary reporting an unchanged
/// version. Reinstalling a tool changes its mtime, which is the case that
/// has to invalidate.
///
/// The mtime says nothing, though, about a file that is written anew
/// wherever the project is set up, and a tool inside the project is one: a
/// checkout stamps `scripts/check.py` with the time of the checkout, and
/// `uv sync` writes `.venv/bin/ruff` when it creates the venv. A CI run
/// does both on every push, so keyed by mtime every product of such a tool
/// was rebuilt on every run with nothing changed (22,000 of the fleet's
/// 94,000 products, 2026-12). A tool inside the project is therefore
/// identified by its path in the project and its content, like any input
/// file and through the same mtime cache, so only a file whose stamp moved
/// is read: the two big ones, ruff and pyrefly, hash in 0.1s together.
///
/// A tool installed into the project's tool directory
/// (`.rsconstruct/tools`, see `tool_store`) is identified by the package
/// it belongs to: its install method, name and version — for a `binary`
/// recipe the SHA-256 of the executable — which is what rsconstruct.lock
/// pins and what the directory it is installed into is named after. That
/// identity is the same on every machine that installed the lock, so a
/// remote cache entry one of them stored is a hit for the others. Such a
/// tool used to fall under `(path, size, mtime)`, where the path is
/// absolute and the mtime is the moment that machine installed it: no two
/// machines, and no two CI runners, ever agreed on a key for a product
/// with a locked tool. A gem's entry in `bin` is a launcher rsconstruct
/// writes, naming the package directory it runs; it is identified by its
/// content.
///
/// A Python console script in the venv (`.venv/bin/pytest`) is a few lines
/// that import the package, the same for every release of it. What such a
/// tool runs is the venv's packages, and that is the `python_env` component
/// of the key (see `python_env.rs`), not this one.
///
/// Returns None for a tool that is not on PATH: a missing tool is the tool
/// preflight's problem, not the cache key's, and failing here would break
/// builds whose products don't need that processor at all.
fn tool_identity(ctx: &BuildContext, tool: &str) -> Option<String> {
    let path = which::which(tool).ok()?;
    let root = match std::env::current_dir() {
        Ok(root) => root,
        Err(e) => {
            crate::output::warn(&format!(
                "Cannot read the working directory to identify tool '{tool}': {e} — excluding it from cache keys"
            ));
            return None;
        }
    };
    // The project root is the working directory, so the path in the
    // project is the path the mtime cache knows the file by.
    identity_at(tool, &path, &root, &|in_project| {
        crate::checksum::checksum_fast(ctx, in_project).map(|(checksum, _)| checksum)
    })
}

/// rsconstruct's own directory in the project: the cache and, under
/// `tools`, the project's installed tools.
const STATE_DIR: &str = crate::state::DIR;

/// Where the file `path` resolves to (symlinks followed) lies, as far as
/// identifying a tool goes.
enum ToolPlace {
    /// A file of the project, by its path in it: a script, a venv tool.
    Project(PathBuf),
    /// A file of a package in the project's tool directory
    /// (`.rsconstruct/tools/pkgs/<method>/<name>@<version>/…`), as
    /// `<method>/<name>@<version>/<path in the package>`.
    Package(String),
    /// A launcher rsconstruct wrote into the tool directory's `bin` (a
    /// gem's), by its path in the project.
    Launcher(PathBuf),
    /// Anything else: a system binary, the interpreter a venv links to.
    Machine,
}

/// Classify the file `path` resolves to, for the project at `root`.
/// `.venv/bin/python` is a symlink to the system interpreter and so is the
/// machine's, not the project's.
fn tool_place(path: &Path, root: &Path) -> ToolPlace {
    let (Ok(resolved), Ok(root)) = (fs::canonicalize(path), fs::canonicalize(root)) else {
        return ToolPlace::Machine;
    };
    let Ok(in_project) = resolved.strip_prefix(&root) else {
        return ToolPlace::Machine;
    };
    if !in_project.starts_with(STATE_DIR) {
        return ToolPlace::Project(in_project.to_path_buf());
    }
    let Ok(in_tools) = in_project.strip_prefix(crate::tool_store::REPO_TOOLS_DIR) else {
        return ToolPlace::Machine;
    };
    if let Some(package) = crate::tool_store::package_path(in_tools) {
        return ToolPlace::Package(package);
    }
    if crate::tool_store::is_launcher(in_tools) {
        return ToolPlace::Launcher(in_project.to_path_buf());
    }
    ToolPlace::Machine
}

/// For a tool file under a `node_modules` directory, the file that changes
/// when what the tool runs changes. `node_modules/.bin/eslint` resolves to
/// `node_modules/eslint/bin/eslint.js`, a few lines that `require` the
/// package and can be the same bytes in every release, so the file's own
/// content says nothing about an upgrade (the Node counterpart of the
/// Python console script, which `python_env` covers).
///
/// npm writes `node_modules/.package-lock.json`, the versions of everything
/// it installed, and that is the record when it is there: it also moves
/// when only a dependency of the tool is upgraded. Without it (another
/// package manager) the tool's own `package.json`, which carries its
/// version, is the record.
fn node_install_record(rel: &Path, root: &Path) -> Option<PathBuf> {
    let mut node_modules = PathBuf::new();
    let mut found = false;
    for component in rel.components() {
        node_modules.push(component);
        if component.as_os_str() == "node_modules" {
            found = true;
            break;
        }
    }
    if !found {
        return None;
    }
    let lock = node_modules.join(".package-lock.json");
    if root.join(&lock).is_file() {
        return Some(lock);
    }
    rel.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(&node_modules) && *dir != node_modules)
        .map(|dir| dir.join("package.json"))
        .find(|manifest| root.join(manifest).is_file())
}

/// [`tool_identity`] for a tool already resolved to `path`, in the project
/// at `root`. `checksum` takes the content checksum of a file given by its
/// path in the project.
fn identity_at(
    tool: &str,
    path: &Path,
    root: &Path,
    checksum: &dyn Fn(&Path) -> Result<String>,
) -> Option<String> {
    // A tool that IS on PATH but can't be stat'd or read (dangling symlink,
    // unreadable parent) must not silently drop out of the cache key — that
    // reopens the "tool upgrade leaves stale PASSes valid" hole this
    // mechanism exists to close. Surface it.
    let unusable = |what: &str, e: &dyn std::fmt::Display| {
        crate::output::warn(&format!(
            "Cannot {what} tool '{tool}' at {}: {e} — excluding it from cache keys",
            path.display()
        ));
    };
    let read_failed = |identity: Result<String>| match identity {
        Ok(identity) => Some(identity),
        Err(e) => {
            unusable("read", &format!("{e:#}"));
            None
        }
    };
    match tool_place(path, root) {
        ToolPlace::Project(rel) => {
            use std::fmt::Write as _;
            return read_failed(checksum(&rel).and_then(|content| {
                let mut identity = format!("{tool}@{}:content:{content}", rel.display());
                if let Some(manifest) = node_install_record(&rel, root) {
                    let _ = write!(identity, ":node:{}", checksum(&manifest)?);
                }
                Ok(identity)
            }));
        }
        ToolPlace::Package(package) => return Some(format!("{tool}@package:{package}")),
        ToolPlace::Launcher(rel) => {
            return read_failed(
                checksum(&rel).map(|content| format!("{tool}@launcher:content:{content}")),
            );
        }
        ToolPlace::Machine => {}
    }
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            unusable("stat", &e);
            return None;
        }
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some(format!("{tool}@{}:{}:{mtime}", path.display(), meta.len()))
}

/// Compute a tool version hash per processor.
///
/// Returns a map from processor name to a hash of its tools' identities, for
/// mixing into every product that processor builds — so upgrading a tool
/// invalidates what that tool produced. Set `[build] hash_tool_versions =
/// false` to opt out.
pub fn processor_tool_hashes(
    ctx: &BuildContext,
    processors: &ProcessorMap,
    enabled: &dyn Fn(&str) -> bool,
) -> std::collections::HashMap<String, String> {
    let mut result = std::collections::HashMap::new();

    let mut names: Vec<&String> = processors.keys().collect();
    names.sort();

    // Collect the distinct tool set first. One tool is typically required by
    // several processors; resolving and hashing it once per processor would
    // multiply the work for nothing.
    let mut wanted: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in &names {
        if !enabled(name) {
            continue;
        }
        let tools = processors[*name].required_tools();
        if tools.is_empty() {
            continue;
        }
        wanted.insert((*name).clone(), tools);
    }
    let distinct: BTreeSet<String> = wanted.values().flatten().cloned().collect();

    // Resolve each distinct tool once. This is a `which` plus a stat per
    // tool, so it stays serial deliberately: an earlier attempt to thread
    // this measured *slower* on a cold page cache (~2.4s vs ~1.5s), because
    // the threads contended on one large sequential read. Making the identity
    // cheap beat making it concurrent — see `tool_identity`.
    let identity_cache: BTreeMap<String, Option<String>> = distinct
        .iter()
        .map(|t| (t.clone(), tool_identity(ctx, t)))
        .collect();

    for name in names {
        let Some(tools) = wanted.get(name) else {
            continue;
        };

        let mut version_parts: Vec<String> = Vec::new();
        for tool in tools {
            if let Some(Some(identity)) = identity_cache.get(tool) {
                version_parts.push(identity.clone());
            }
        }

        if !version_parts.is_empty() {
            version_parts.sort();
            // Length-prefixed parts, not a newline join: identities embed
            // filesystem paths, which can contain newlines.
            let parts: Vec<&str> = version_parts.iter().map(String::as_str).collect();
            result.insert(name.clone(), crate::checksum::hash_parts(&parts));
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Put a file's mtime an hour back, as a stand-in for "written at
    /// another time": a fresh checkout, a recreated venv.
    fn age(path: &Path) {
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(then)
            .unwrap();
    }

    /// A project with a script and a venv holding one tool.
    fn project_with_tools() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().to_path_buf();
        let script = root.join("scripts/check.py");
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        fs::write(&script, "#!/usr/bin/env python\nprint(1)\n").unwrap();
        let ruff = root.join(".venv/bin/ruff");
        fs::create_dir_all(ruff.parent().unwrap()).unwrap();
        fs::write(&ruff, "ruff 0.1.0").unwrap();
        (tmp, script, ruff)
    }

    /// The identity of `tool` at `path`, reading content straight from disk.
    fn identity(tool: &str, path: &Path, root: &Path) -> String {
        identity_at(tool, path, root, &|in_project| {
            Ok(crate::checksum::bytes_checksum(&fs::read(
                root.join(in_project),
            )?))
        })
        .unwrap()
    }

    /// A checkout gives every file the time of the checkout; a script of
    /// the project is the same tool for it, and another one once edited.
    #[test]
    fn project_script_is_identified_by_content_not_mtime() {
        let (tmp, script, _) = project_with_tools();
        let root = tmp.path();
        let before = identity("scripts/check.py", &script, root);
        assert!(
            before.starts_with("scripts/check.py@scripts/check.py:content:"),
            "{before}"
        );
        age(&script);
        assert_eq!(identity("scripts/check.py", &script, root), before);
        fs::write(&script, "#!/usr/bin/env python\nprint(2)\n").unwrap();
        assert_ne!(identity("scripts/check.py", &script, root), before);
    }

    /// `uv sync` into a new venv writes the same binary with a new mtime;
    /// another release of the tool is other bytes.
    #[test]
    fn venv_tool_is_identified_by_content_not_mtime() {
        let (tmp, _, ruff) = project_with_tools();
        let root = tmp.path();
        let before = identity("ruff", &ruff, root);
        assert!(
            before.starts_with("ruff@.venv/bin/ruff:content:"),
            "{before}"
        );
        age(&ruff);
        assert_eq!(identity("ruff", &ruff, root), before);
        fs::write(&ruff, "ruff 0.2.0").unwrap();
        assert_ne!(identity("ruff", &ruff, root), before);
    }

    /// A Node tool's entry file is the same bytes across releases; what
    /// npm installed is in `node_modules/.package-lock.json`, and without
    /// that in the package's own `package.json`.
    #[test]
    fn node_tool_is_identified_by_what_is_installed() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        let entry = root.join("node_modules/eslint/bin/eslint.js");
        fs::create_dir_all(entry.parent().unwrap()).unwrap();
        fs::write(&entry, "require('../lib/cli')").unwrap();
        let manifest = root.join("node_modules/eslint/package.json");
        fs::write(&manifest, r#"{"version":"9.0.0"}"#).unwrap();
        let link = root.join("node_modules/.bin/eslint");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("../eslint/bin/eslint.js", &link).unwrap();

        let v9 = identity("eslint", &link, root);
        fs::write(&manifest, r#"{"version":"9.1.0"}"#).unwrap();
        let v91 = identity("eslint", &link, root);
        assert_ne!(v9, v91, "the package's version is part of the identity");

        let lock = root.join("node_modules/.package-lock.json");
        fs::write(
            &lock,
            r#"{"packages":{"node_modules/espree":{"version":"1"}}}"#,
        )
        .unwrap();
        let with_lock = identity("eslint", &link, root);
        fs::write(
            &lock,
            r#"{"packages":{"node_modules/espree":{"version":"2"}}}"#,
        )
        .unwrap();
        assert_ne!(
            identity("eslint", &link, root),
            with_lock,
            "an upgraded dependency is part of the identity"
        );
    }

    /// The venv's `python` is a symlink to the system interpreter, which no
    /// sync rewrites: it keeps the `(path, size, mtime)` identity and is
    /// not read.
    #[test]
    fn tools_outside_the_project_keep_the_mtime_identity() {
        let (tmp, _, _) = project_with_tools();
        let root = tmp.path();
        let elsewhere = tempfile::TempDir::new().unwrap();
        let system = elsewhere.path().join("python3.14");
        fs::write(&system, "interpreter").unwrap();
        let link = root.join(".venv/bin/python");
        std::os::unix::fs::symlink(&system, &link).unwrap();
        let unread = || {
            identity_at("python", &link, root, &|in_project| {
                panic!("{} must not be read", in_project.display())
            })
            .unwrap()
        };
        let before = unread();
        age(&system);
        assert_ne!(unread(), before);
    }

    /// A tool installed from rsconstruct.lock is the same tool on every
    /// machine: two projects in different places, installed at different
    /// times, give it one identity, and another version gives another.
    #[test]
    fn locked_tool_is_identified_by_its_package_on_every_machine() {
        let install = |version: &str| {
            let tmp = tempfile::TempDir::new().unwrap();
            let tools = tmp.path().join(".rsconstruct/tools");
            let exe = tools.join(format!("pkgs/cargo/taplo-cli@{version}/bin/taplo"));
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            fs::write(&exe, "binary").unwrap();
            fs::create_dir_all(tools.join("bin.gen-1-0")).unwrap();
            std::os::unix::fs::symlink("bin.gen-1-0", tools.join("bin")).unwrap();
            std::os::unix::fs::symlink(
                format!("../pkgs/cargo/taplo-cli@{version}/bin/taplo"),
                tools.join("bin.gen-1-0/taplo"),
            )
            .unwrap();
            tmp
        };
        let unread = |project: &tempfile::TempDir| {
            let root = project.path();
            identity_at(
                "taplo",
                &root.join(".rsconstruct/tools/bin/taplo"),
                root,
                &|in_project| panic!("{} must not be read", in_project.display()),
            )
            .unwrap()
        };
        let here = install("0.9.3");
        let there = install("0.9.3");
        age(&there
            .path()
            .join(".rsconstruct/tools/pkgs/cargo/taplo-cli@0.9.3/bin/taplo"));
        assert_eq!(
            unread(&here),
            "taplo@package:cargo/taplo-cli@0.9.3/bin/taplo"
        );
        assert_eq!(unread(&here), unread(&there));
        assert_ne!(unread(&here), unread(&install("0.9.4")));
    }

    /// A gem's `bin` entry is a launcher naming the package it runs: the
    /// same text wherever and whenever it was written, other text for
    /// another version.
    #[test]
    fn gem_launcher_is_identified_by_content() {
        let install = |version: &str| {
            let tmp = tempfile::TempDir::new().unwrap();
            let generation = tmp.path().join(".rsconstruct/tools/bin.gen-7-0");
            fs::create_dir_all(&generation).unwrap();
            fs::write(generation.join("mdl"), format!("run mdl@{version}")).unwrap();
            tmp
        };
        let identify = |project: &tempfile::TempDir| {
            let root = project.path();
            identity(
                "mdl",
                &root.join(".rsconstruct/tools/bin.gen-7-0/mdl"),
                root,
            )
        };
        let here = install("0.13.0");
        let there = install("0.13.0");
        age(&there.path().join(".rsconstruct/tools/bin.gen-7-0/mdl"));
        assert!(identify(&here).starts_with("mdl@launcher:content:"));
        assert_eq!(identify(&here), identify(&there));
        assert_ne!(identify(&here), identify(&install("0.14.0")));
    }

    fn sample_lock() -> ToolLock {
        let mut lock = ToolLock::empty();
        lock.cargo
            .insert("cargo-deny".to_string(), "0.18.3".to_string());
        lock.npm
            .insert("@scope/tool".to_string(), "2.0.0".to_string());
        lock.gem.insert("mdl".to_string(), "0.13.0".to_string());
        lock.binary.insert(
            "rumdl".to_string(),
            BinaryPin {
                url: "https://example.com/rumdl.tar.gz".to_string(),
                sha256: "aa".to_string(),
                executable_sha256: Some("bb".to_string()),
                deb_package: None,
                deb_version: None,
            },
        );
        lock
    }

    #[test]
    fn lock_round_trips_through_toml_with_header() {
        let lock = sample_lock();
        let text = render_lock(&lock).unwrap();
        assert!(text.starts_with("# rsconstruct.lock"), "{text}");
        assert_eq!(parse_lock(&text).unwrap(), lock);
    }

    /// A lock written before 2026-10-26 carries an `[rsconstruct]` table.
    /// It must still parse (the fleet's committed locks have it), and a
    /// rewrite leaves it out and says so.
    #[test]
    fn legacy_rsconstruct_table_parses_and_is_dropped_on_rewrite() {
        let old = "version = 1\n\n[rsconstruct]\nversion = \"0.9.140\"\n\n[cargo]\ncargo-deny = \"0.20.2\"\n";
        let before = parse_lock(old).unwrap();
        assert_eq!(
            before.rsconstruct.as_ref().map(|p| p.version.as_str()),
            Some("0.9.140")
        );

        let mut after = before.clone();
        after.rsconstruct = None;
        let text = render_lock(&after).unwrap();
        assert!(!text.contains("[rsconstruct]"), "{text}");
        assert!(text.contains("[cargo]\ncargo-deny = \"0.20.2\""), "{text}");
        // Rendering never writes the table, whatever the struct holds.
        assert!(!render_lock(&before).unwrap().contains("[rsconstruct]"));

        let changes = describe_changes(&before, &after);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(
            changes[0].starts_with("- rsconstruct 0.9.140"),
            "{changes:?}"
        );
    }

    #[test]
    fn empty_sections_are_left_out() {
        let text = render_lock(&ToolLock::empty()).unwrap();
        assert!(!text.contains("[cargo]"), "{text}");
        assert!(!text.contains("[binary"), "{text}");
    }

    #[test]
    fn other_format_versions_and_unknown_keys_are_errors() {
        assert!(parse_lock("version = 2\n").is_err());
        assert!(parse_lock("version = 1\n[surprise]\n").is_err());
        assert!(parse_lock("version = 1\n").is_ok());
    }

    #[test]
    fn pinned_formats_each_package_manager() {
        let lock = sample_lock();
        assert_eq!(
            lock.pinned(Method::Cargo, "cargo-deny"),
            "cargo-deny@0.18.3"
        );
        assert_eq!(lock.pinned(Method::Npm, "@scope/tool"), "@scope/tool@2.0.0");
        assert_eq!(lock.pinned(Method::Gem, "mdl"), "mdl:0.13.0");
    }

    /// Unlocked names, explicit constraints and unversioned methods pass
    /// through untouched. pip is one of those: uv.lock pins Python
    /// packages, not this file.
    #[test]
    fn pinned_leaves_other_requests_alone() {
        let lock = sample_lock();
        assert_eq!(lock.pinned(Method::Cargo, "cargo-nextest"), "cargo-nextest");
        assert_eq!(
            lock.pinned(Method::Cargo, "cargo-deny@0.1.0"),
            "cargo-deny@0.1.0"
        );
        assert_eq!(lock.pinned(Method::Pip, "ruff"), "ruff");
        assert_eq!(lock.pinned(Method::Apt, "ruff"), "ruff");
    }

    #[test]
    fn wanted_skips_constrained_and_unlocked_entries() {
        let mut wanted = Wanted::default();
        assert!(!wanted.add(Method::Pip, "ruff"));
        assert!(wanted.add(Method::Npm, "@scope/tool"));
        assert!(!wanted.add(Method::Npm, "@scope/tool@1.0.0"));
        assert!(!wanted.add(Method::Apt, "aspell"));
        assert!(!wanted.add(Method::Binary, "google-chrome-stable"));
        assert!(wanted.add(Method::Binary, "rumdl"));
        assert_eq!(wanted.npm.len(), 1);
        assert_eq!(wanted.binary.len(), 1);
    }

    #[test]
    fn diff_reports_missing_and_stale_entries() {
        let lock = sample_lock();
        let mut wanted = Wanted::default();
        wanted.add(Method::Cargo, "cargo-deny");
        wanted.add(Method::Cargo, "cargo-nextest");
        wanted.add(Method::Binary, "rumdl");
        let (missing, stale) = diff(&lock, &wanted);
        assert_eq!(missing, vec![(Method::Cargo, "cargo-nextest".to_string())]);
        let stale: Vec<String> = stale.iter().map(|(m, n)| format!("{m} {n}")).collect();
        assert_eq!(stale, vec!["gem mdl", "npm @scope/tool"]);
    }

    /// A name selects its tool under every method the project locks it
    /// for; an unknown name is an error, and `rsconstruct` is one
    /// (rsconstruct itself is not locked).
    #[test]
    fn select_entries_matches_names_across_methods() {
        let mut wanted = Wanted::default();
        wanted.add(Method::Cargo, "oxlint");
        wanted.add(Method::Binary, "oxlint");
        let names = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();

        let targets = select_entries(&wanted, &names(&["oxlint"])).unwrap();
        let targets: Vec<String> = targets.iter().map(|(m, n)| format!("{m} {n}")).collect();
        assert_eq!(targets, vec!["cargo oxlint", "binary oxlint"]);

        let err = select_entries(&wanted, &names(&["rsconstruct"])).unwrap_err();
        assert!(err.to_string().contains("rsconstruct"), "{err}");

        let err = select_entries(&wanted, &names(&["oxlint", "nosuch"])).unwrap_err();
        assert!(err.to_string().contains("nosuch"), "{err}");
    }

    #[test]
    fn describe_changes_lists_additions_removals_and_moves() {
        let before = sample_lock();
        let mut after = before.clone();
        after
            .cargo
            .insert("cargo-deny".to_string(), "0.19.0".to_string());
        after.gem.remove("mdl");
        after
            .cargo
            .insert("mdbook".to_string(), "0.4.40".to_string());
        assert_eq!(
            describe_changes(&before, &after),
            vec![
                "~ cargo cargo-deny 0.18.3 -> 0.19.0",
                "+ cargo mdbook 0.4.40",
                "- gem mdl",
            ]
        );
    }

    #[test]
    fn split_versioned_takes_explicit_versions_only() {
        let split = |m: Method, p: &str| split_versioned(m, p);
        let pair = |n: &str, v: &str| Some((n.to_string(), v.to_string()));
        assert_eq!(
            split(Method::Cargo, "cargo-deny@0.18.3"),
            pair("cargo-deny", "0.18.3")
        );
        assert_eq!(
            split(Method::Npm, "@scope/tool@2.0.0"),
            pair("@scope/tool", "2.0.0")
        );
        assert_eq!(split(Method::Gem, "rake:13.0"), pair("rake", "13.0"));
        assert_eq!(split(Method::Npm, "@scope/tool"), None);
        assert_eq!(split(Method::Cargo, "cargo-deny"), None);
        assert_eq!(split(Method::Pip, "ruff==0.1"), None);
    }

    /// A non-`.deb` binary is recorded by its executable's hash; a `.deb`
    /// is not installed into the project at all.
    #[test]
    fn binary_version_is_the_executable_hash() {
        let lock = sample_lock();
        assert_eq!(
            binary_version(&lock.binary["rumdl"]).as_deref(),
            Some("sha256-bb")
        );
        let deb = BinaryPin {
            url: "https://example.com/x.deb".to_string(),
            sha256: "aa".to_string(),
            executable_sha256: None,
            deb_package: Some("x".to_string()),
            deb_version: Some("1.0".to_string()),
        };
        assert_eq!(binary_version(&deb), None);
    }

    /// package-lock.json owns its packages only when `tool install project`
    /// installs from it. With `npm_source = "package-json"`, one on disk
    /// pins nothing, so the packages it names must still be locked here —
    /// before this, `tool lock` dropped them and they floated. uv.lock is
    /// always the source of the repo's .venv, so it always owns its pins.
    #[test]
    fn lockfiles_own_packages_only_when_they_are_the_source() {
        let tmp = tempfile::TempDir::new().unwrap();
        fs::write(
            tmp.path().join("package-lock.json"),
            r#"{"lockfileVersion": 3, "packages": {"node_modules/markdownlint-cli": {"version": "0.45.0"}}}"#,
        )
        .unwrap();
        fs::write(
            tmp.path().join("uv.lock"),
            "version = 1\n\n[[package]]\nname = \"ruff\"\nversion = \"0.14.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n",
        )
        .unwrap();

        let defaults = crate::config::DependenciesConfig::default();
        let owned = lockfile_owned(&defaults, tmp.path()).unwrap();
        assert_eq!(
            owned.npm.iter().collect::<Vec<_>>(),
            vec!["markdownlint-cli"]
        );
        assert_eq!(owned.pip.iter().collect::<Vec<_>>(), vec!["ruff"]);

        let floating = crate::config::DependenciesConfig {
            npm_source: crate::config::NpmSource::PackageJson,
            ..Default::default()
        };
        let owned = lockfile_owned(&floating, tmp.path()).unwrap();
        assert!(owned.npm.is_empty(), "{owned:?}");
        assert_eq!(owned.pip.iter().collect::<Vec<_>>(), vec!["ruff"]);
    }

    /// A Python tool a processor runs must be pinned by uv.lock: the repo's
    /// .venv is uv's, so pyproject.toml is the one place to declare it.
    /// Pinned, it is left to uv.lock and not locked here; what is locked
    /// here is the uv binary that builds the .venv.
    #[test]
    fn python_tools_must_be_pinned_by_uv_lock() {
        let tmp = tempfile::TempDir::new().unwrap();
        let processors = crate::builder::create_all_default_processors().unwrap();
        let ruff = "processor.checker.ruff";
        let deps = crate::config::DependenciesConfig::default();

        let err = collect_wanted(&processors, &|p| p == ruff, &deps, tmp.path()).unwrap_err();
        assert!(err.to_string().contains("uv add --dev ruff"), "{err}");

        fs::write(
            tmp.path().join("uv.lock"),
            "version = 1\n\n[[package]]\nname = \"ruff\"\nversion = \"0.14.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n",
        )
        .unwrap();
        let wanted = collect_wanted(&processors, &|p| p == ruff, &deps, tmp.path()).unwrap();
        let mut expected = Wanted::default();
        expected.add(Method::Binary, "uv");
        assert_eq!(wanted, expected);
    }

    /// A project without a Python environment does not lock uv.
    #[test]
    fn uv_is_locked_only_for_a_python_project() {
        let tmp = tempfile::TempDir::new().unwrap();
        let processors = crate::builder::create_all_default_processors().unwrap();
        let deps = crate::config::DependenciesConfig::default();
        let wanted = collect_wanted(&processors, &|_| false, &deps, tmp.path()).unwrap();
        assert_eq!(wanted, Wanted::default());
    }

    /// A Node project locks the node its npm steps run on, whether its
    /// packages come from package-lock.json or from `[dependencies] npm`.
    #[test]
    fn node_is_locked_for_a_node_project() {
        let processors = crate::builder::create_all_default_processors().unwrap();
        let with_node = || {
            let mut want = Wanted::default();
            want.add(Method::Binary, "node");
            want
        };

        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"devDependencies": {"eslint": "^9"}}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("package-lock.json"),
            r#"{"lockfileVersion": 3, "packages": {"node_modules/eslint": {"version": "9.0.0"}}}"#,
        )
        .unwrap();
        let deps = crate::config::DependenciesConfig::default();
        let wanted = collect_wanted(&processors, &|_| false, &deps, tmp.path()).unwrap();
        assert_eq!(wanted, with_node());

        let tmp = tempfile::TempDir::new().unwrap();
        let deps = crate::config::DependenciesConfig {
            npm: vec!["eslint".to_string()],
            ..Default::default()
        };
        let wanted = collect_wanted(&processors, &|_| false, &deps, tmp.path()).unwrap();
        let mut expected = with_node();
        expected.add(Method::Npm, "eslint");
        assert_eq!(wanted, expected);
    }
}
