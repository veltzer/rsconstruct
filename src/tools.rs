//! External tool registry and installation engine.
//!
//! Lives at the crate root because nothing here depends on the `Processor`
//! trait, and every file under `src/processor/` must be a real processor.
//! This is the data and the mechanics of "what tools exist and how do we
//! install them", which `builder/tools.rs` orchestrates on top of.

/// How a package is installed: a package manager, or one of the fixed
/// commands that install a project's own package set.
///
/// The variants are in the alphabetical order of their names, so the
/// derived `Ord` sorts a map keyed by method the way its names sort.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Method {
    Apt,
    /// A release binary downloaded from its project (see `binary_recipe`).
    Binary,
    Cargo,
    Dnf,
    Gem,
    /// Nothing rsconstruct can run: the user installs it by hand.
    Manual,
    Npm,
    /// `npm ci`: the project's package.json at its package-lock.json.
    NpmCi,
    /// `npm install`: the project's package.json, with no lockfile.
    NpmInstall,
    Pacman,
    Pip,
    Snap,
    /// `uv sync`: the project's pyproject.toml at its uv.lock.
    UvSync,
}

impl Method {
    /// Every method, in order.
    pub const ALL: [Self; 13] = [
        Self::Apt,
        Self::Binary,
        Self::Cargo,
        Self::Dnf,
        Self::Gem,
        Self::Manual,
        Self::Npm,
        Self::NpmCi,
        Self::NpmInstall,
        Self::Pacman,
        Self::Pip,
        Self::Snap,
        Self::UvSync,
    ];

    /// The method's name: what `tool list` prints, and the name of its
    /// directory in a project's tool directory and in the tool store.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Apt => "apt",
            Self::Binary => "binary",
            Self::Cargo => "cargo",
            Self::Dnf => "dnf",
            Self::Gem => "gem",
            Self::Manual => "manual",
            Self::Npm => "npm",
            Self::NpmCi => "npm-ci",
            Self::NpmInstall => "npm-install",
            Self::Pacman => "pacman",
            Self::Pip => "pip",
            Self::Snap => "snap",
            Self::UvSync => "uv-sync",
        }
    }

    /// The method called `name`, if there is one.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == name)
    }
}

impl std::fmt::Display for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A single way to install a tool.
pub struct InstallMethod {
    pub method: Method,
    /// Package name for the package manager (e.g., "taplo-cli" for cargo, "texlive-latex-base" for apt)
    pub package: &'static str,
}

/// Where an install puts a tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallTarget {
    /// Inside the project: its tool directory (`.rsconstruct/tools`), or
    /// the venv inside the repo.
    Project,
    /// Onto the machine: a system package manager, a user-wide prefix
    /// (`~/.cargo/bin`, `npm -g`, `gem --user-install`), or a venv outside
    /// the repo.
    Machine,
}

impl InstallTarget {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Machine => "machine",
        }
    }
}

/// Context for executing an install: verbosity and eatmydata preference.
///
/// `sudo` is decided at execution time via `crate::platform::needs_sudo()`;
/// callers don't need to pass it in.
pub struct InstallCtx {
    /// When true, print each subprocess argv before running it.
    pub verbose: bool,
    /// When true, prepend `eatmydata` to system-package-manager calls
    /// (apt/dnf/pacman) for faster installs. No-op when eatmydata isn't
    /// on PATH.
    pub use_eatmydata: bool,
    /// The project's rsconstruct.lock entries for `binary` installs, by
    /// recipe name: a pinned recipe downloads the locked URL and must match
    /// the locked SHA-256. Empty outside a project.
    pub binary_pins: std::collections::BTreeMap<String, crate::tool_lock::BinaryPin>,
    /// Install a `binary` recipe that has no entry in `binary_pins`. Off
    /// unless the user asked for it (`tool install machine
    /// --allow-unpinned`): an unpinned install is whatever the URL serves.
    pub allow_unpinned: bool,
}

impl InstallCtx {
    /// Whether system package managers run under `eatmydata`: asked for,
    /// and on PATH.
    pub fn eatmydata(&self) -> bool {
        self.use_eatmydata && which::which("eatmydata").is_ok()
    }
}

/// What to do about a release binary the lock does not pin.
pub const UNPINNED_HELP: &str = "An unpinned binary is whatever its URL serves today, installed with no checksum to hold it to. \
     In a project, run `rsconstruct tool lock` to pin it; \
     to install it unpinned anyway, pass --allow-unpinned to `tool install machine`.";

impl InstallMethod {
    pub const fn new(method: Method, package: &'static str) -> Self {
        Self { method, package }
    }

    pub const fn apt(package: &'static str) -> Self {
        Self::new(Method::Apt, package)
    }

    pub const fn binary(package: &'static str) -> Self {
        Self::new(Method::Binary, package)
    }

    pub const fn cargo(package: &'static str) -> Self {
        Self::new(Method::Cargo, package)
    }

    pub const fn gem(package: &'static str) -> Self {
        Self::new(Method::Gem, package)
    }

    pub const fn npm(package: &'static str) -> Self {
        Self::new(Method::Npm, package)
    }

    pub const fn pip(package: &'static str) -> Self {
        Self::new(Method::Pip, package)
    }

    pub const fn snap(package: &'static str) -> Self {
        Self::new(Method::Snap, package)
    }

    /// The targets this method can install to. A system package manager
    /// only reaches the machine; a language package manager or a release
    /// binary reaches either, depending on the prefix (or venv) it is
    /// pointed at. A `.deb` binary is installed by apt, so it is machine
    /// only; a binary kept as a whole release tree needs a prefix of its
    /// own, so it is project only. Empty for `manual`, which installs
    /// nothing, and for a binary with no recipe.
    pub fn targets(&self) -> &'static [InstallTarget] {
        const MACHINE: &[InstallTarget] = &[InstallTarget::Machine];
        const PROJECT: &[InstallTarget] = &[InstallTarget::Project];
        const BOTH: &[InstallTarget] = &[InstallTarget::Project, InstallTarget::Machine];
        match self.method {
            Method::Apt | Method::Dnf | Method::Pacman | Method::Snap => MACHINE,
            Method::Pip | Method::Npm | Method::Cargo | Method::Gem => BOTH,
            Method::UvSync | Method::NpmCi | Method::NpmInstall => PROJECT,
            Method::Binary => match binary_recipe(self.package) {
                Some(BinaryRecipe {
                    archive: ArchiveKind::Deb { .. },
                    ..
                }) => MACHINE,
                Some(BinaryRecipe {
                    archive: ArchiveKind::Tree { .. },
                    ..
                }) => PROJECT,
                Some(_) => BOTH,
                None => &[],
            },
            Method::Manual => &[],
        }
    }

    /// Human-readable preview of what installing this entry's package
    /// would do — first line of the first describe step. Lossy for
    /// multi-step installs (binary fetches), but adequate for `tool list`,
    /// which is registry-wide and so has no project lock to pin against.
    pub fn command(&self) -> String {
        let steps = describe(
            self.method,
            &[self.package],
            &std::collections::BTreeMap::new(),
            false,
        );
        steps.first().map_or_else(
            || format!("({}) {}", self.method, self.package),
            |argv| join_argv(argv),
        )
    }
}

impl ToolInfo {
    /// The tool's preferred target: `prefer` when it is set, otherwise the
    /// project when the tool has a project install, since a project runs
    /// its own tools and the machine is the last resort. None only for a
    /// tool with neither slot, which `every_slot_holds_a_method_for_its_target`
    /// rules out.
    pub fn preferred_target(&self) -> Option<InstallTarget> {
        self.prefer.or_else(|| {
            if self.project.is_some() {
                Some(InstallTarget::Project)
            } else if self.machine.is_some() {
                Some(InstallTarget::Machine)
            } else {
                None
            }
        })
    }

    /// The tool's install method for `target`, if it has one.
    pub const fn slot(&self, target: InstallTarget) -> Option<&InstallMethod> {
        match target {
            InstallTarget::Project => self.project.as_ref(),
            InstallTarget::Machine => self.machine.as_ref(),
        }
    }

    /// The method `tool install` uses for this tool: the one in the slot of
    /// its preferred target.
    pub fn preferred_method(&self) -> Option<&InstallMethod> {
        self.slot(self.preferred_target()?)
    }

    /// Every method the tool lists, each once, in the order project,
    /// machine, alternatives, with the targets it is listed for: a method
    /// that fills both slots appears once, for both.
    pub fn methods(&self) -> Vec<(&InstallMethod, Vec<InstallTarget>)> {
        let mut out: Vec<(&InstallMethod, Vec<InstallTarget>)> = Vec::new();
        for target in [InstallTarget::Project, InstallTarget::Machine] {
            if let Some(m) = self.slot(target) {
                match out
                    .iter_mut()
                    .find(|(seen, _)| seen.method == m.method && seen.package == m.package)
                {
                    Some((_, targets)) => targets.push(target),
                    None => out.push((m, vec![target])),
                }
            }
        }
        out.extend(self.alternatives.iter().map(|m| (m, Vec::new())));
        out
    }
}

/// One step of an install.
enum InstallStep {
    /// Run this argv.
    Exec(Vec<String>),
    /// Download and install the release binary of this recipe.
    Binary(String),
    /// Nothing to run: the user installs this package by hand.
    Manual(String),
}

/// The steps that install `packages` with `method`, in order (batched when
/// the method supports it). The one place that knows what each method
/// runs: [`describe`] prints these steps and [`run`] executes them, so a
/// preview cannot drift from the install. `eatmydata` prefixes the system
/// package managers that gain from it.
fn plan(method: Method, packages: &[&str], eatmydata: bool) -> Vec<InstallStep> {
    let sudo = sudo_argv();
    let wrapper: &[&str] = if eatmydata { &["eatmydata"] } else { &[] };
    let names = || packages.iter().map(|s| (*s).to_string());
    let strs = |parts: &[&str]| -> Vec<String> { parts.iter().map(|s| (*s).to_string()).collect() };
    // A system package manager: sudo when not root, then the wrapper.
    let system = |head: &[&str]| -> Vec<String> {
        sudo.iter()
            .chain(wrapper.iter())
            .chain(head.iter())
            .map(|s| (*s).to_string())
            .collect()
    };
    let with_names = |mut argv: Vec<String>| -> Vec<InstallStep> {
        argv.extend(names());
        vec![InstallStep::Exec(argv)]
    };
    match method {
        // `apt-get update` first so the package index isn't stale. CI
        // runners ship with indexes a few days old; without this, an
        // `install` for a security-updated package 404s on the mirror.
        Method::Apt => {
            let mut install = system(&["apt-get", "install", "-y"]);
            install.extend(names());
            vec![
                InstallStep::Exec(system(&["apt-get", "update"])),
                InstallStep::Exec(install),
            ]
        }
        Method::Dnf => with_names(system(&["dnf", "install", "-y"])),
        Method::Pacman => with_names(system(&["pacman", "-S", "--noconfirm"])),
        // snap doesn't need eatmydata.
        Method::Snap => {
            let mut argv = strs(sudo);
            argv.extend(strs(&["snap", "install"]));
            with_names(argv)
        }
        Method::Pip => with_names(strs(&["pip", "install"])),
        Method::Npm => with_names(strs(&["npm", "install", "-g"])),
        // The project's own package sets: these commands take no package
        // names, they read the manifest (and lockfile) in the working
        // directory (to `npm install` a name would mean "add this to
        // package.json"). `packages` is the declared list, kept for the
        // skip/preview display only.
        Method::UvSync => vec![InstallStep::Exec(uv_sync_argv())],
        Method::NpmCi => vec![InstallStep::Exec(strs(&["npm", "ci"]))],
        Method::NpmInstall => vec![InstallStep::Exec(strs(&["npm", "install"]))],
        Method::Cargo => with_names(cargo_install_argv()),
        // The bin dir a `--user-install` creates becomes visible to the
        // NEXT rsconstruct invocation, via the PATH augmentation at
        // startup. Nothing in this process probes for the tool after
        // installing it, and re-augmenting would mutate the environment
        // with tokio threads alive (see platform::set_env).
        Method::Gem => with_names(gem_install_argv()),
        Method::Binary => names().map(InstallStep::Binary).collect(),
        Method::Manual => names().map(InstallStep::Manual).collect(),
    }
}

/// Display the steps that `run(method, packages, ctx)` would execute,
/// without executing them. Used for logs and previews. `binary_pins` is
/// the lock's `[binary]` table (see [`InstallCtx::binary_pins`]): a pinned
/// recipe is described at its locked URL, exactly as `run` installs it.
/// `eatmydata` is [`InstallCtx::eatmydata`] when previewing a run.
pub fn describe(
    method: Method,
    packages: &[&str],
    binary_pins: &std::collections::BTreeMap<String, crate::tool_lock::BinaryPin>,
    eatmydata: bool,
) -> Vec<Vec<String>> {
    plan(method, packages, eatmydata)
        .into_iter()
        .flat_map(|step| match step {
            InstallStep::Exec(argv) => vec![argv],
            InstallStep::Binary(pkg) => describe_binary(&pkg, binary_pins),
            InstallStep::Manual(pkg) => vec![vec!["# manual:".to_string(), pkg]],
        })
        .collect()
}

/// Execute the install for `method` over `packages` (batched when the
/// method supports it). Each subprocess runs argv-style — never via a
/// shell. Returns Err on the first failure.
pub fn run(method: Method, packages: &[&str], ctx: &InstallCtx) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use std::process::Command;
    let exec = |argv: &[String]| -> anyhow::Result<()> {
        if ctx.verbose {
            println!("Running: {}", join_argv(argv));
        }
        // Deliberately NOT routed through run_command: installers must
        // inherit the terminal, both so `sudo` can prompt for a password and
        // so apt/dnf can render progress. Capturing would hang on the
        // password prompt. This is one of the two documented exceptions to
        // the "everything goes through the central runner" rule (see
        // docs/src/internal/architecture.md).
        let status = Command::new(&argv[0])
            .args(&argv[1..])
            .status()
            .with_context(|| format!("failed to spawn: {}", join_argv(argv)))?;
        if !status.success() {
            anyhow::bail!(
                "{} exited with code {}",
                join_argv(argv),
                status
                    .code()
                    .map_or_else(|| "unknown".to_string(), |c| c.to_string())
            );
        }
        Ok(())
    };
    if packages.is_empty() {
        return Ok(());
    }
    for step in plan(method, packages, ctx.eatmydata()) {
        match step {
            InstallStep::Exec(argv) => exec(&argv)?,
            InstallStep::Binary(pkg) => run_binary(&pkg, ctx)?,
            InstallStep::Manual(_) => anyhow::bail!(
                "method '{method}' is manual-only — install these packages by hand: {}",
                packages.join(", ")
            ),
        }
    }
    Ok(())
}

/// Install `pkg` into the empty directory `prefix`, the way a project's
/// tool directory holds it (see `tool_store`): its executables end up in
/// `prefix/bin`, and nothing outside `prefix` is written — so no sudo, and
/// no global state for another project to disagree with.
pub fn install_into_prefix(
    pkg: &crate::tool_store::Package,
    prefix: &std::path::Path,
    ctx: &InstallCtx,
) -> anyhow::Result<()> {
    let root = prefix.to_string_lossy();
    let (name, version) = (pkg.name.as_str(), pkg.version.as_str());
    let request = format!("{name}@{version}");
    match pkg.method {
        // --locked for the reason given at `cargo_install_argv`; no --force,
        // the root is empty.
        Method::Cargo => exec_inherited_env(
            &["cargo", "install", "--locked", "--root", &root, &request],
            &[],
            ctx.verbose,
        ),
        // --global with --prefix: the global layout (lib/node_modules plus
        // bin/ shims) under a prefix of our choosing.
        Method::Npm => exec_inherited_env(
            &["npm", "install", "--global", "--prefix", &root, &request],
            &[],
            ctx.verbose,
        ),
        // GEM_HOME/GEM_PATH name only the prefix, so every dependency is
        // installed into it rather than satisfied by whatever gems this
        // machine happens to have; the result runs anywhere GEM_PATH
        // includes it (see `tool_store::augment_env`).
        Method::Gem => {
            let bin = prefix.join("bin");
            exec_inherited_env(
                &[
                    "gem",
                    "install",
                    "--install-dir",
                    &root,
                    "--bindir",
                    &bin.to_string_lossy(),
                    "--no-document",
                    "--version",
                    version,
                    name,
                ],
                &[("GEM_HOME", &root), ("GEM_PATH", &root)],
                ctx.verbose,
            )?;
            keep_own_gem_executables(name, version, &root, &bin)
        }
        Method::Binary => install_binary_into_prefix(name, version, prefix, ctx),
        other => anyhow::bail!("install method '{other}' does not install into a project"),
    }
}

/// The `binary` case of [`install_into_prefix`]: download the locked asset,
/// check both hashes the lock records, and put the executable in
/// `prefix/bin`. `version` is `sha256-<executable hash>`, as
/// `tool_store::Package` records a binary.
fn install_binary_into_prefix(
    name: &str,
    version: &str,
    prefix: &std::path::Path,
    ctx: &InstallCtx,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    let recipe = binary_recipe(name)
        .ok_or_else(|| anyhow::anyhow!("no binary install recipe for '{name}'"))?;
    let pin = ctx
        .binary_pins
        .get(name)
        .with_context(|| format!("binary {name} has no rsconstruct.lock entry"))?;
    let work = prefix.join(".work");
    std::fs::create_dir_all(&work)
        .with_context(|| format!("Failed to create {}", work.display()))?;
    let cache = crate::tool_store::download_cache_root()?;
    let fetched = fetch_binary(
        &recipe,
        &pin.url,
        Some(&pin.sha256),
        &work.to_string_lossy(),
        Some(&cache),
        ctx.verbose,
    )?;
    let payload = std::path::Path::new(&fetched.payload);
    let sha = file_sha256(payload)?;
    if version != format!("sha256-{sha}") {
        anyhow::bail!(
            "the executable unpacked from {} has sha256 {sha}, but rsconstruct.lock wants {version}",
            pin.url
        );
    }
    // Both hashes held, so the lock entry is what this asset makes: record
    // it, for `tool lock` elsewhere and for pruning the asset later.
    if url_names_a_fixed_release(&recipe, &pin.url)
        && crate::tool_cache::read_pin_record(&cache, &pin.url)?.is_none()
    {
        crate::tool_cache::write_pin_record(
            &cache,
            &crate::tool_cache::PinRecord {
                name: name.to_string(),
                pin: pin.clone(),
            },
        )?;
    }
    if let ArchiveKind::Tree { exe, .. } = recipe.archive {
        // The unpacked prefix is the package's: its top-level entries move up.
        let tree = std::path::PathBuf::from(tree_dir(&work.to_string_lossy(), recipe.dest))
            .join(tree_prefix(exe));
        let entries = std::fs::read_dir(&tree)
            .with_context(|| format!("Failed to read directory {}", tree.display()))?;
        for entry in entries {
            let entry =
                entry.with_context(|| format!("Failed to read directory {}", tree.display()))?;
            let dest = prefix.join(entry.file_name());
            std::fs::rename(entry.path(), &dest).with_context(|| {
                format!(
                    "Failed to move {} into place as {}",
                    entry.path().display(),
                    dest.display()
                )
            })?;
        }
    } else {
        let bin = prefix.join("bin");
        std::fs::create_dir_all(&bin)
            .with_context(|| format!("Failed to create {}", bin.display()))?;
        let dest = bin.join(recipe.dest);
        std::fs::rename(payload, &dest).with_context(|| {
            format!(
                "Failed to move {} into place as {}",
                payload.display(),
                dest.display()
            )
        })?;
    }
    std::fs::remove_dir_all(&work).with_context(|| format!("Failed to remove {}", work.display()))
}

fn sudo_argv() -> &'static [&'static str] {
    if crate::platform::needs_sudo() {
        &["sudo"]
    } else {
        &[]
    }
}

/// The argv prefix for installing crates. `--locked` builds each crate with
/// the Cargo.lock it was published with instead of re-resolving its
/// dependencies on the installing machine, so the same crate version yields
/// the same binary everywhere. `--force` makes cargo replace a binary of the
/// same name that it did not install itself — without it cargo refuses with
/// "binary `x` already exists in destination", which is exactly what a CI
/// cache holding a prebuilt nextest tarball produced once the crate list
/// took over. It never causes extra work: only tools absent from PATH reach
/// this command, so the build was going to happen anyway. This is the
/// machine install of `tool install machine`; a project's crates
/// go into its tool directory instead (see [`install_into_prefix`]). Used by
/// both `describe` and `run` so the printed plan matches what executes.
fn cargo_install_argv() -> Vec<String> {
    vec![
        "cargo".to_string(),
        "install".to_string(),
        "--locked".to_string(),
        "--force".to_string(),
    ]
}

/// The argv prefix for installing gems. Appends `--user-install` when a
/// plain `gem install` would die on an unwritable default gem dir — the
/// apt-ruby case, where gems go to root-owned `/var/lib/gems` and rsconstruct
/// deliberately doesn't sudo-wrap language package managers. Used by both
/// `describe` and `run` so the printed plan matches what executes.
fn gem_install_argv() -> Vec<String> {
    let mut argv = vec!["gem".to_string(), "install".to_string()];
    if gem_needs_user_install() {
        argv.push("--user-install".to_string());
    }
    argv
}

/// The project install of the repo's Python packages: `uv sync` builds the
/// repo's `.venv` from uv.lock, the code's dependencies and the Python
/// tools its processors run together. `--locked` fails when uv.lock is out
/// of date with pyproject.toml instead of quietly re-resolving it.
/// `--no-install-project` leaves the project itself out: building it is
/// the build's job, not the install's, and a package whose build needs
/// something CI does not have (a build hook demanding an uncommitted
/// `client_secret.json`) failed the install outright when it was in. Used
/// by both `describe` and `run` so the printed plan matches what executes.
fn uv_sync_argv() -> Vec<String> {
    ["uv", "sync", "--locked", "--no-install-project"]
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// Whether the default gem dir is unwritable for the current user (never
/// true for root). Asks `gem env gemdir` once per process; a missing or
/// broken `gem` reports false and lets the install fail with gem's own
/// message.
fn gem_needs_user_install() -> bool {
    static NEEDS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NEEDS.get_or_init(|| {
        if crate::platform::is_root() {
            return false;
        }
        let Ok(out) = std::process::Command::new("gem")
            .args(["env", "gemdir"])
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let gemdir = std::path::Path::new(stdout.trim());
        if gemdir.as_os_str().is_empty() {
            return false;
        }
        !nearest_existing_ancestor_is_writable(gemdir)
    })
}

/// `access(W_OK)` on the path, or — when it doesn't exist yet — on its
/// nearest existing ancestor, which is what decides whether the path could
/// be created.
fn nearest_existing_ancestor_is_writable(path: &std::path::Path) -> bool {
    let mut p = path;
    loop {
        if p.exists() {
            return crate::platform::path_is_writable(p);
        }
        match p.parent() {
            Some(parent) => p = parent,
            None => return false,
        }
    }
}

/// Make the project's own Node.js executables resolvable: prepend
/// `./node_modules/.bin`, when it exists, to this process's PATH, so
/// `which`-based tool probes and every spawned child (tools, processor
/// scripts) see the packages `tool install project` put there from
/// package.json.
/// Prepended, not appended: the version the project's lock pins must win
/// over a global install of the same tool, which is the whole point of
/// installing from the lock. This is what `npm run` does for scripts.
///
/// Called once at the top of `main()`, before any thread exists — the
/// safety condition of `platform::set_env`.
pub fn augment_path_with_node_modules_bin() {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let bin = cwd.join("node_modules").join(".bin");
    if !bin.is_dir() {
        return;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(new_path) = path_with_prepended_dir(&path, &bin) {
        crate::platform::set_env("PATH", &new_path);
    }
}

/// Make the repo's Python environment the one everything runs in: prepend
/// `./.venv/bin` to this process's PATH. That is where `tool install
/// project` (`uv sync`) puts the code's dependencies and the Python tools
/// its processors run, and with it first, `python`, `ruff` and `pytest`
/// resolve to the locked copies with no venv activated, in a shell or on a
/// CI runner alike.
///
/// Only in a project directory (one with rsconstruct.toml), and like the
/// tool directory's `bin/`, even before `.venv` exists, so the environment
/// `uv sync` creates in this very invocation is found by what it runs next.
///
/// Called once at the top of `main()`, before any thread exists — the
/// safety condition of `platform::set_env`.
pub fn augment_path_with_repo_venv() {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    if !cwd.join(crate::config::CONFIG_FILE).exists() {
        return;
    }
    let bin = cwd.join(".venv").join("bin");
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(new_path) = path_with_prepended_dir(&path, &bin) {
        crate::platform::set_env("PATH", &new_path);
    }
}

/// `path` with `dir` moved to the front, or `None` when it is already
/// first. An occurrence further back is dropped rather than duplicated.
pub fn path_with_prepended_dir(
    path: &std::ffi::OsStr,
    dir: &std::path::Path,
) -> Option<std::ffi::OsString> {
    let existing: Vec<std::path::PathBuf> = std::env::split_paths(path).collect();
    if existing.first().is_some_and(|first| first == dir) {
        return None;
    }
    let rest = existing.into_iter().filter(|p| p != dir);
    // join_paths only errors on an entry containing the separator, which
    // can't happen: every entry came from split_paths or is a real dir.
    std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(rest)).ok()
}

/// Make user-installed gem executables resolvable: append the user gem bin
/// dirs that exist to this process's PATH, so `which`-based tool probes and
/// every spawned child (tools, processor scripts) see them. `gem install
/// --user-install` puts binaries in a dir that is on nobody's PATH by
/// default, which would otherwise leave a just-installed tool reported as
/// missing.
///
/// Called once at the top of `main()`, before any thread exists — the
/// safety condition of `platform::set_env`.
pub fn augment_path_with_user_gem_bins() {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let gem_home = std::env::var_os("GEM_HOME");
    let dirs = user_gem_bin_dirs(std::path::Path::new(&home), gem_home.as_deref());
    if dirs.is_empty() {
        return;
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(new_path) = path_with_appended_dirs(&path, &dirs) {
        crate::platform::set_env("PATH", &new_path);
    }
}

/// Existing user-level gem executable dirs: `$GEM_HOME/bin` plus the
/// per-ruby-version `bin` dirs of both user-install layouts —
/// `~/.gem/ruby/<version>/bin` (upstream rubygems) and
/// `~/.local/share/gem/ruby/<version>/bin` (the Debian/Ubuntu XDG patch).
/// Only dirs that exist are returned; globbing the layouts costs two
/// readdirs and avoids spawning ruby at every startup.
fn user_gem_bin_dirs(
    home: &std::path::Path,
    gem_home: Option<&std::ffi::OsStr>,
) -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(gem_home) = gem_home {
        let bin = std::path::Path::new(gem_home).join("bin");
        if bin.is_dir() {
            dirs.push(bin);
        }
    }
    for base in [home.join(".gem/ruby"), home.join(".local/share/gem/ruby")] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut versions: Vec<std::path::PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("bin"))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        dirs.append(&mut versions);
    }
    dirs
}

/// `path` with the dirs not already on it appended, or None when every dir
/// is already present. Append rather than prepend: a system-installed tool
/// keeps winning over a user gem of the same name.
fn path_with_appended_dirs(
    path: &std::ffi::OsStr,
    dirs: &[std::path::PathBuf],
) -> Option<std::ffi::OsString> {
    let existing: Vec<std::path::PathBuf> = std::env::split_paths(path).collect();
    let missing: Vec<std::path::PathBuf> = dirs
        .iter()
        .filter(|d| !existing.contains(d))
        .cloned()
        .collect();
    if missing.is_empty() {
        return None;
    }
    // join_paths only errors on an entry containing the separator, which
    // can't happen: every entry came from split_paths or is a real dir.
    std::env::join_paths(existing.into_iter().chain(missing)).ok()
}

fn join_argv(argv: &[String]) -> String {
    argv.join(" ")
}

/// The directory `run_binary` downloads and unpacks into: this process's
/// own, under the system temp directory, created private (see
/// `platform::create_private_dir`) for one install and removed after it.
///
/// It used to be `/tmp` itself, with file names made from the tool's name
/// alone. Two installs of one tool on the same host then shared every
/// path, one removing or renaming the file the other was about to hash or
/// `sudo mv`; and a name anyone can predict in a directory anyone can
/// write to is a name another user can occupy first.
fn install_work_dir() -> String {
    std::env::temp_dir()
        .join(format!("rsconstruct-install-{}", std::process::id()))
        .to_string_lossy()
        .into_owned()
}

/// Description of the steps that `run_binary` would execute, for the
/// install plan `tool install` prints and the `-i` prompt shows. Built
/// from the same [`FetchPlan`] `fetch_binary` executes, at the same URL
/// `run_binary` downloads (the locked one when `binary_pins` has an entry),
/// so the preview cannot drift from the install. The one thing it cannot
/// show is a GitHub-release `.deb`'s asset URL, which is resolved from the
/// releases API at install time: a preview must not make that call.
fn describe_binary(
    pkg: &str,
    binary_pins: &std::collections::BTreeMap<String, crate::tool_lock::BinaryPin>,
) -> Vec<Vec<String>> {
    let Some(recipe) = binary_recipe(pkg) else {
        return vec![vec![format!("# unknown binary recipe '{pkg}'")]];
    };
    let mut steps: Vec<Vec<String>> = Vec::new();
    let pin = binary_pins.get(pkg);
    let url = match (pin, &recipe.archive) {
        (Some(pin), _) => pin.url.clone(),
        (
            None,
            ArchiveKind::Deb {
                source: DebSource::Url(url),
            },
        ) => (*url).to_string(),
        (None, _) => recipe.url.to_string(),
    };
    let work_dir = install_work_dir();
    let plan = fetch_plan(&recipe, &url, &work_dir);
    steps.push(plan.curl);
    if let Some(pin) = pin {
        steps.push(vec![format!(
            "# sha256 of {} must be {} (rsconstruct.lock)",
            plan.download, pin.sha256
        )]);
    }
    steps.extend(plan.unpack.iter().map(Step::argv));
    if let ArchiveKind::Tree { exe, .. } = recipe.archive {
        let prefix = std::path::Path::new(&tree_dir(&work_dir, recipe.dest)).join(tree_prefix(exe));
        steps.push(vec![format!(
            "# {} becomes the package's prefix in {}",
            prefix.display(),
            crate::tool_store::REPO_TOOLS_DIR
        )]);
    } else {
        steps.push(install_argv(&recipe, &plan.payload));
    }
    steps
}

/// One step of turning a downloaded file into an installable one.
/// `fetch_binary` runs these and `describe_binary` prints them, from the
/// same [`FetchPlan`], so what is shown is what happens.
enum Step {
    /// Spawn argv with the terminal inherited.
    Exec(Vec<String>),
    Rename {
        from: String,
        to: String,
    },
    Remove(String),
    /// `chmod 0755`.
    MakeExecutable(String),
}

impl Step {
    /// The step as the command it amounts to, for previews.
    fn argv(&self) -> Vec<String> {
        match self {
            Self::Exec(argv) => argv.clone(),
            Self::Rename { from, to } => vec!["mv".to_string(), from.clone(), to.clone()],
            Self::Remove(path) => vec!["rm".to_string(), path.clone()],
            Self::MakeExecutable(path) => {
                vec!["chmod".to_string(), "+x".to_string(), path.clone()]
            }
        }
    }

    fn run(&self, verbose: bool) -> anyhow::Result<()> {
        use anyhow::Context as _;
        match self {
            Self::Exec(argv) => exec_inherited(
                &argv.iter().map(String::as_str).collect::<Vec<_>>(),
                verbose,
            ),
            Self::Rename { from, to } => {
                std::fs::rename(from, to).with_context(|| format!("rename {from} -> {to}"))
            }
            Self::Remove(path) => {
                std::fs::remove_file(path).with_context(|| format!("remove {path}"))
            }
            Self::MakeExecutable(path) => {
                crate::platform::set_permissions_mode(std::path::Path::new(path), 0o755)
                    .with_context(|| format!("chmod +x {path}"))
            }
        }
    }
}

/// How a recipe's payload gets from its URL to an installable file under
/// a work directory.
struct FetchPlan {
    /// Where curl puts the download: the archive, the binary itself, or
    /// the `.deb`.
    download: String,
    /// The curl argv that fetches `download`.
    curl: Vec<String>,
    /// What turns `download` into `payload`, in order, after the download's
    /// hash has been checked. Empty for a `.deb`, which apt installs as is.
    unpack: Vec<Step>,
    /// The executable ready to move into place, or the `.deb` for apt.
    payload: String,
}

/// The plan for `recipe`, downloading `url` into `base`.
fn fetch_plan(recipe: &BinaryRecipe, url: &str, base: &str) -> FetchPlan {
    let dest = recipe.dest;
    let final_tmp = format!("{base}/{dest}");
    let exec = |parts: &[&str]| Step::Exec(parts.iter().map(|s| (*s).to_string()).collect());
    let (download, unpack) = match recipe.archive {
        // A .deb is installed by apt as is: apt pulls the dependency tree
        // a bare binary would be missing, and the payload is not a single
        // executable.
        ArchiveKind::Deb { .. } => {
            let download = format!("{base}/{dest}.deb");
            return FetchPlan {
                curl: crate::download::curl_argv(url, &download),
                payload: download.clone(),
                download,
                unpack: Vec::new(),
            };
        }
        ArchiveKind::TarGz { inner } | ArchiveKind::Zip { inner } => {
            let download = format!("{base}/{dest}.dl");
            let extract = match recipe.archive {
                ArchiveKind::TarGz { .. } => exec(&["tar", "-xzf", &download, "-C", base, inner]),
                _ => exec(&["unzip", "-o", &download, inner, "-d", base]),
            };
            let mut unpack = vec![extract];
            // The member lands at <base>/<inner>, which need not be <dest>
            // (oxlint's is named after the target triple).
            let inner_path = format!("{base}/{inner}");
            if inner_path != final_tmp {
                unpack.push(Step::Rename {
                    from: inner_path,
                    to: final_tmp.clone(),
                });
            }
            unpack.push(Step::Remove(download.clone()));
            (download, unpack)
        }
        ArchiveKind::Gunzip => {
            // gunzip insists on a .gz name and strips it: the download is
            // renamed to <dest>.dl.gz, so gunzip leaves <dest>.dl, which
            // then moves to <dest>.
            let download = format!("{base}/{dest}.dl");
            let gz = format!("{download}.gz");
            let unpack = vec![
                Step::Rename {
                    from: download.clone(),
                    to: gz.clone(),
                },
                exec(&["gunzip", "-f", &gz]),
                Step::Rename {
                    from: download.clone(),
                    to: final_tmp.clone(),
                },
            ];
            (download, unpack)
        }
        ArchiveKind::Raw => {
            let download = format!("{base}/{dest}.dl");
            let unpack = vec![Step::Rename {
                from: download.clone(),
                to: final_tmp.clone(),
            }];
            (download, unpack)
        }
        // The whole archive is unpacked; the executable stays in its tree.
        ArchiveKind::Tree { packing, exe } => {
            let download = format!("{base}/{dest}.dl");
            let tree = tree_dir(base, dest);
            let payload = format!("{tree}/{exe}");
            let mut unpack = match packing {
                Packing::Zip => vec![exec(&["unzip", "-q", "-o", &download, "-d", &tree])],
                // tar finds the compression (gzip, xz) from the file itself.
                Packing::Tar => vec![
                    exec(&["mkdir", "-p", &tree]),
                    exec(&["tar", "-xf", &download, "-C", &tree]),
                ],
            };
            unpack.push(Step::Remove(download.clone()));
            unpack.push(Step::MakeExecutable(payload.clone()));
            return FetchPlan {
                curl: crate::download::curl_argv(url, &download),
                unpack,
                download,
                payload,
            };
        }
    };
    let mut unpack = unpack;
    unpack.push(Step::MakeExecutable(final_tmp.clone()));
    FetchPlan {
        curl: crate::download::curl_argv(url, &download),
        download,
        unpack,
        payload: final_tmp,
    }
}

/// Where a [`ArchiveKind::Tree`] recipe unpacks its archive under `base`.
fn tree_dir(base: &str, dest: &str) -> String {
    format!("{base}/{dest}.tree")
}

/// The install prefix inside a [`ArchiveKind::Tree`] archive: its `exe`
/// member (`<prefix>/bin/<name>`) without the `bin/<name>`. Empty when the
/// archive's root is the prefix.
fn tree_prefix(exe: &str) -> &std::path::Path {
    std::path::Path::new(exe)
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap_or_else(|| std::path::Path::new(""))
}

/// The command that installs a fetched payload: apt for a `.deb`, a move
/// into `/usr/local/bin` for an executable. Shared by `run_binary` and
/// `describe_binary`. Not for a [`ArchiveKind::Tree`], which only a
/// project's tool directory installs.
fn install_argv(recipe: &BinaryRecipe, payload: &str) -> Vec<String> {
    let mut argv: Vec<String> = sudo_argv().iter().map(|s| (*s).to_string()).collect();
    if matches!(recipe.archive, ArchiveKind::Deb { .. }) {
        argv.extend(["apt-get", "install", "-y", payload].map(str::to_string));
    } else {
        argv.extend([
            "mv".to_string(),
            payload.to_string(),
            format!("/usr/local/bin/{}", recipe.dest),
        ]);
    }
    argv
}

/// The GitHub API's description of `repo`'s latest release.
fn latest_github_release(repo: &str) -> anyhow::Result<serde_json::Value> {
    crate::download::get_json(&format!(
        "https://api.github.com/repos/{repo}/releases/latest"
    ))
}

/// The `releases/latest/download/` infix of a GitHub URL that always serves
/// the newest release's asset of that name.
const GITHUB_LATEST_DOWNLOAD: &str = "/releases/latest/download/";

/// Rewrite a `https://github.com/<owner>/<repo>/releases/latest/download/<asset>`
/// URL to the same asset of release `tag`, or None when `url` is not one.
fn pin_github_latest_url(url: &str, tag: &str) -> Option<String> {
    let rest = url.strip_prefix("https://github.com/")?;
    let at = rest.find(GITHUB_LATEST_DOWNLOAD)?;
    let repo = &rest[..at];
    let asset = &rest[at + GITHUB_LATEST_DOWNLOAD.len()..];
    Some(format!(
        "https://github.com/{repo}/releases/download/{tag}/{asset}"
    ))
}

/// The `<owner>/<repo>` of a `https://github.com/<owner>/<repo>/...` URL.
fn github_repo_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://github.com/")?;
    let owner_end = rest.find('/')?;
    let repo_end = rest[owner_end + 1..]
        .find('/')
        .map_or(rest.len(), |i| owner_end + 1 + i);
    Some(&rest[..repo_end])
}

/// Run `argv` with the terminal inherited, failing on a non-zero exit.
///
/// Same exception as `run()` above: the binary installer shells out to
/// `sudo mv` / `sudo apt-get`, which need the terminal for a password
/// prompt, so these steps cannot go through the capturing central runner.
fn exec_inherited(argv: &[&str], verbose: bool) -> anyhow::Result<()> {
    exec_inherited_env(argv, &[], verbose)
}

/// [`exec_inherited`] with extra environment variables for the child.
fn exec_inherited_env(argv: &[&str], env: &[(&str, &str)], verbose: bool) -> anyhow::Result<()> {
    use anyhow::Context as _;
    if verbose {
        println!("Running: {}", argv.join(" "));
    }
    let status = std::process::Command::new(argv[0])
        .args(&argv[1..])
        .envs(env.iter().copied())
        .status()
        .with_context(|| format!("failed to spawn: {}", argv.join(" ")))?;
    if !status.success() {
        anyhow::bail!(
            "{} exited with code {}",
            argv.join(" "),
            status
                .code()
                .map_or_else(|| "unknown".to_string(), |c| c.to_string())
        );
    }
    Ok(())
}

/// The runtime the packages of `method` are built against, for the tool
/// store's entry names (see `tool_store::RuntimeAbi`): Ruby's ABI version
/// for gems, Node's module ABI for npm packages, None for the rest.
pub fn runtime_abi(method: Method) -> anyhow::Result<Option<String>> {
    use anyhow::Context as _;
    let (prefix, argv): (&str, &[&str]) = match method {
        Method::Gem => (
            "ruby",
            &["ruby", "-e", "print RbConfig::CONFIG['ruby_version']"],
        ),
        Method::Npm => ("node", &["node", "-p", "process.versions.modules"]),
        _ => return Ok(None),
    };
    let out = std::process::Command::new(argv[0])
        .args(&argv[1..])
        .output()
        .with_context(|| format!("failed to spawn: {}", argv.join(" ")))?;
    let abi = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || abi.is_empty() {
        anyhow::bail!(
            "{} did not report the runtime {method} packages are built for: {}",
            argv.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(Some(format!("{prefix}{abi}")))
}

/// Remove from `bin` every executable that is not gem `name`'s own.
///
/// `gem install --bindir` writes a binstub for every gem it installs, the
/// dependencies included, so the package of `jekyll` came with `kramdown`,
/// `rougify`, `rake` and more. A package's executables are what a project's
/// `bin/` exposes, and two packages may not expose the same one: `jekyll`
/// and `mdl` both depend on kramdown, so a project that locked both could
/// not install its tools. The dependencies stay installed as libraries;
/// only their binstubs go, and the gem's own never needed them.
fn keep_own_gem_executables(
    name: &str,
    version: &str,
    gem_home: &str,
    bin: &std::path::Path,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    let argv = [
        "gem",
        "specification",
        name,
        "--version",
        version,
        "executables",
    ];
    let out = std::process::Command::new(argv[0])
        .args(&argv[1..])
        .envs([("GEM_HOME", gem_home), ("GEM_PATH", gem_home)])
        .output()
        .with_context(|| format!("failed to spawn: {}", argv.join(" ")))?;
    if !out.status.success() {
        anyhow::bail!(
            "{} failed: {}",
            argv.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let own = gem_executables(&String::from_utf8_lossy(&out.stdout));
    let entries = match std::fs::read_dir(bin) {
        Ok(entries) => entries,
        // A gem with no executable of its own or of any dependency.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("Failed to read {}", bin.display())),
    };
    for entry in entries {
        let entry = entry.with_context(|| format!("Failed to read {}", bin.display()))?;
        if !own.contains(&entry.file_name().to_string_lossy().into_owned()) {
            std::fs::remove_file(entry.path())
                .with_context(|| format!("Failed to remove {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// The executable names in the output of `gem specification <gem>
/// executables`: a YAML document that is a list of plain names, one `- name`
/// line each (`--- []` for a gem with none).
fn gem_executables(yaml: &str) -> Vec<String> {
    yaml.lines()
        .filter_map(|line| line.strip_prefix("- "))
        .map(|name| name.trim().trim_matches(['"', '\'']).to_string())
        .collect()
}

/// SHA-256 of a file's bytes, hex-encoded, streamed rather than read whole
/// (a `.deb` payload runs to hundreds of megabytes).
pub fn file_sha256(path: &std::path::Path) -> anyhow::Result<String> {
    use anyhow::Context as _;
    use sha2::Digest as _;
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("Failed to open {} for hashing", path.display()))?;
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut file, &mut hasher)
        .with_context(|| format!("Failed to read {} for hashing", path.display()))?;
    Ok(hex::encode(hasher.finalize()))
}

/// A binary recipe's payload, downloaded and unpacked into a work directory
/// but not yet installed.
#[derive(Debug)]
struct FetchedBinary {
    /// SHA-256 of the file as downloaded (the archive, for an archive).
    download_sha256: String,
    /// The executable ready to move into place, or the `.deb` for apt.
    payload: String,
}

/// Download `url` into `base` and unpack `recipe`'s executable from it,
/// following [`fetch_plan`]. With `expected_sha256`, a download whose hash
/// differs is an error: the lock said which bytes to install, and these
/// are not they.
///
/// Shared by `run_binary` (base [`install_work_dir`], the paths
/// `describe_binary` shows) and `tool lock` (a private directory), so a
/// locked hash is always the hash of exactly what an install downloads.
///
/// With `cache` (the machine-wide [`crate::tool_store::download_cache_root`]),
/// a URL that names a fixed release is downloaded once per machine: a copy
/// already in the cache is used instead of the network, and a fresh
/// download is added to it once its hash has passed. A cached copy is
/// hashed like a download, so one whose bytes are not the locked ones is
/// dropped and fetched again.
fn fetch_binary(
    recipe: &BinaryRecipe,
    url: &str,
    expected_sha256: Option<&str>,
    base: &str,
    cache: Option<&std::path::Path>,
    verbose: bool,
) -> anyhow::Result<FetchedBinary> {
    use anyhow::Context as _;
    let plan = fetch_plan(recipe, url, base);
    let download = std::path::Path::new(&plan.download);
    let cached = cache
        .filter(|_| url_names_a_fixed_release(recipe, url))
        .map(|dir| crate::tool_cache::download_entry(dir, url));
    let mut from_cache = false;
    if let Some(entry) = cached.as_deref().filter(|entry| entry.is_file()) {
        crate::tool_cache::mark_used(entry)?;
        std::fs::copy(entry, download).with_context(|| {
            format!(
                "Failed to copy the cached download {} to {}",
                entry.display(),
                download.display()
            )
        })?;
        from_cache = true;
        if verbose {
            println!("{url}: using the cached download {}", entry.display());
        }
    } else {
        exec_inherited(
            &plan.curl.iter().map(String::as_str).collect::<Vec<_>>(),
            verbose,
        )?;
    }
    let mut download_sha256 = file_sha256(download)?;
    if from_cache
        && let Some(expected) = expected_sha256
        && expected != download_sha256
        && let Some(entry) = cached.as_deref()
    {
        // Not the bytes the lock names: the cache entry is no good to
        // anyone. Drop it and ask the server, which has the last word.
        std::fs::remove_file(entry)
            .with_context(|| format!("Failed to remove {}", entry.display()))?;
        std::fs::remove_file(download)
            .with_context(|| format!("Failed to remove {}", download.display()))?;
        exec_inherited(
            &plan.curl.iter().map(String::as_str).collect::<Vec<_>>(),
            verbose,
        )?;
        from_cache = false;
        download_sha256 = file_sha256(download)?;
    }
    if let Some(expected) = expected_sha256
        && expected != download_sha256
    {
        std::fs::remove_file(&plan.download).ok();
        anyhow::bail!(
            "{url} does not match rsconstruct.lock: sha256 {download_sha256}, locked {expected}"
        );
    }
    if !from_cache && let Some(entry) = cached.as_deref() {
        add_to_download_cache(download, entry)?;
    }
    for step in &plan.unpack {
        if let Err(e) = step.run(verbose) {
            // With no locked hash to hold the download to (`tool lock`),
            // unpacking is the first thing that looks at the bytes. What
            // does not unpack is not the release (a proxy's error page
            // served with status 200), and left in the cache it would be
            // handed to every later run instead of asking the server again.
            if expected_sha256.is_none()
                && let Some(entry) = cached.as_deref()
                && let Err(remove) = std::fs::remove_file(entry)
                && remove.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.context(format!(
                    "and failed to remove the bad download from the cache at {}: {remove}",
                    entry.display()
                )));
            }
            return Err(e);
        }
    }
    Ok(FetchedBinary {
        download_sha256,
        payload: plan.payload,
    })
}

/// Whether the bytes at `url` are fixed, so that a copy fetched once can
/// stand in for every later fetch. A `releases/latest` URL serves whatever
/// was released last, and a vendor `.deb` URL (Chrome's) the current
/// build: neither may be cached. Every other recipe URL, and every URL
/// rsconstruct.lock records, names one release.
fn url_names_a_fixed_release(recipe: &BinaryRecipe, url: &str) -> bool {
    !url.contains(GITHUB_LATEST_DOWNLOAD)
        && !matches!(
            recipe.archive,
            ArchiveKind::Deb {
                source: DebSource::Url(_)
            }
        )
}

/// Put a copy of `download` in the cache as `entry`. The copy is written
/// beside the entry and renamed into place, so a concurrent reader (other
/// projects installing at the same time) sees the whole file or none of
/// it; two writers of one entry write the same bytes.
fn add_to_download_cache(
    download: &std::path::Path,
    entry: &std::path::Path,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    let dir = entry
        .parent()
        .context("a download cache entry always has a parent")?;
    std::fs::create_dir_all(dir).with_context(|| format!("Failed to create {}", dir.display()))?;
    let name = entry
        .file_name()
        .context("a download cache entry always has a name")?
        .to_string_lossy();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::copy(download, &tmp).with_context(|| {
        format!(
            "Failed to copy {} into the download cache as {}",
            download.display(),
            tmp.display()
        )
    })?;
    std::fs::rename(&tmp, entry).with_context(|| {
        format!(
            "Failed to move {} into place as {}",
            tmp.display(),
            entry.display()
        )
    })
}

/// The URL `pkg`'s recipe downloads when no lock entry says otherwise: a
/// vendor `.deb` URL as is, and anything else straight from the recipe.
fn unpinned_binary_url(recipe: &BinaryRecipe) -> String {
    match recipe.archive {
        ArchiveKind::Deb {
            source: DebSource::Url(url),
        } => url.to_string(),
        _ => recipe.url.to_string(),
    }
}

fn run_binary(pkg: &str, ctx: &InstallCtx) -> anyhow::Result<()> {
    use anyhow::Context as _;

    let recipe = binary_recipe(pkg)
        .ok_or_else(|| anyhow::anyhow!("no binary install recipe for '{pkg}'"))?;
    if matches!(recipe.archive, ArchiveKind::Tree { .. }) {
        anyhow::bail!(
            "the '{pkg}' binary is a whole release tree, installed only into a project \
             (`rsconstruct tool install project {pkg}`)"
        );
    }
    // A lock entry decides the exact asset and its bytes. Without one (no
    // project, or a recipe that cannot be pinned) the recipe would decide,
    // and nothing would vouch for the bytes: that takes an explicit yes.
    let pin = ctx.binary_pins.get(pkg);
    if pin.is_none() && !ctx.allow_unpinned {
        anyhow::bail!(
            "Refusing to install the release binary '{pkg}': rsconstruct.lock does not pin it\n{UNPINNED_HELP}"
        );
    }
    let url = pin.map_or_else(|| unpinned_binary_url(&recipe), |pin| pin.url.clone());
    let work_dir = install_work_dir();
    crate::platform::create_private_dir(std::path::Path::new(&work_dir)).with_context(|| {
        format!("Failed to create the install work directory {work_dir} (remove it if a crashed install left it)")
    })?;
    let cache = crate::tool_store::download_cache_root()?;
    let result = fetch_binary(
        &recipe,
        &url,
        pin.map(|p| p.sha256.as_str()),
        &work_dir,
        Some(&cache),
        ctx.verbose,
    )
    .and_then(|fetched| {
        // Nothing vouches for these bytes but the server they came from;
        // say which they were, so the install can be told from another.
        if pin.is_none() {
            crate::output::info(&format!(
                "{pkg}: not pinned in rsconstruct.lock; installing {url} (sha256 {})",
                fetched.download_sha256
            ));
        }
        let argv = install_argv(&recipe, &fetched.payload);
        exec_inherited(
            &argv.iter().map(String::as_str).collect::<Vec<_>>(),
            ctx.verbose,
        )
    });
    // The download, and whatever unpacking left beside the executable
    // that `mv` consumed or the `.deb` apt copied into its cache.
    let removed = std::fs::remove_dir_all(&work_dir)
        .with_context(|| format!("Failed to remove the install work directory {work_dir}"));
    result.and(removed)
}

/// Whether `pkg`'s binary recipe can be recorded in rsconstruct.lock. A
/// vendor `.deb` URL that always serves the current build (Chrome's) names
/// no release that could be installed again later, so it cannot.
pub fn binary_is_pinnable(pkg: &str) -> bool {
    binary_recipe(pkg).is_some_and(|r| {
        !matches!(
            r.archive,
            ArchiveKind::Deb {
                source: DebSource::Url(_)
            }
        )
    })
}

/// Whether `pkg`'s binary installs into a project's tool directory: every
/// recipe but a `.deb`, which apt installs onto the machine.
pub fn binary_is_repo_local(pkg: &str) -> bool {
    binary_recipe(pkg).is_some_and(|r| !matches!(r.archive, ArchiveKind::Deb { .. }))
}

/// Resolve `pkg`'s binary to the exact asset of today's latest release and
/// record what installing it puts on disk: the download's SHA-256, plus the
/// executable's SHA-256 (or, for a `.deb`, its package name and version) so
/// an installed copy can later be checked against the lock.
pub fn lock_binary(
    ctx: &crate::build_context::BuildContext,
    pkg: &str,
    verbose: bool,
) -> anyhow::Result<crate::tool_lock::BinaryPin> {
    use anyhow::Context as _;
    let recipe = binary_recipe(pkg)
        .ok_or_else(|| anyhow::anyhow!("no binary install recipe for '{pkg}'"))?;
    if !binary_is_pinnable(pkg) {
        anyhow::bail!("the '{pkg}' binary is a vendor URL with no versioned release to lock");
    }
    let url = if recipe.url.contains(GITHUB_LATEST_DOWNLOAD) {
        let repo = github_repo_of(recipe.url)
            .with_context(|| format!("cannot tell the GitHub repo of {}", recipe.url))?;
        let release = latest_github_release(repo)?;
        let tag = release["tag_name"]
            .as_str()
            .with_context(|| format!("the latest {repo} release has no tag_name"))?;
        pin_github_latest_url(recipe.url, tag)
            .with_context(|| format!("cannot pin {} to release {tag}", recipe.url))?
    } else {
        unpinned_binary_url(&recipe)
    };
    // A release already downloaded once on this machine was recorded then:
    // its record makes the same entry without the download.
    let cache = crate::tool_store::download_cache_root()?;
    let cacheable = url_names_a_fixed_release(&recipe, &url);
    if cacheable
        && let Some(record) = crate::tool_cache::read_pin_record(&cache, &url)?
        && record.name == pkg
        && record.pin.url == url
    {
        crate::tool_cache::mark_used(&crate::tool_cache::pin_record_path(&cache, &url))?;
        if verbose {
            println!("{url}: using the recorded hashes");
        }
        return Ok(record.pin);
    }
    let base = std::env::temp_dir().join(format!("rsconstruct-lock-{}-{pkg}", std::process::id()));
    // Created, never adopted: in a shared `/tmp` a directory of this
    // predictable name that already exists may be another user's, who can
    // then swap the download before it is hashed and have their hash
    // written into the lock.
    crate::platform::create_private_dir(&base).with_context(|| {
        format!(
            "Failed to create the lock work directory {} (remove it if a crashed run left it)",
            base.display()
        )
    })?;
    let result = (|| {
        let fetched = fetch_binary(
            &recipe,
            &url,
            None,
            &base.to_string_lossy(),
            Some(&cache),
            verbose,
        )?;
        let mut pin = crate::tool_lock::BinaryPin {
            url: url.clone(),
            sha256: fetched.download_sha256,
            executable_sha256: None,
            deb_package: None,
            deb_version: None,
        };
        if matches!(recipe.archive, ArchiveKind::Deb { .. }) {
            let mut cmd = std::process::Command::new("dpkg-deb");
            cmd.args(["-f", &fetched.payload, "Package", "Version"]);
            let out = crate::processor::run_command_capture(
                &crate::invocation::Invocation::outside(ctx),
                &cmd,
            )
            .with_context(|| format!("failed to run `dpkg-deb -f {}`", fetched.payload))?;
            if !out.status.success() {
                anyhow::bail!(
                    "`dpkg-deb -f {}` failed: {}",
                    fetched.payload,
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            let fields = String::from_utf8_lossy(&out.stdout).into_owned();
            let field = |name: &str| {
                fields.lines().find_map(|l| {
                    l.strip_prefix(name)
                        .and_then(|v| v.strip_prefix(':'))
                        .map(|v| v.trim().to_string())
                })
            };
            pin.deb_package = field("Package");
            pin.deb_version = field("Version");
            if pin.deb_package.is_none() || pin.deb_version.is_none() {
                anyhow::bail!("{url}: the .deb names no Package/Version");
            }
        } else {
            pin.executable_sha256 = Some(file_sha256(std::path::Path::new(&fetched.payload))?);
        }
        if cacheable {
            crate::tool_cache::write_pin_record(
                &cache,
                &crate::tool_cache::PinRecord {
                    name: pkg.to_string(),
                    pin: pin.clone(),
                },
            )?;
        }
        Ok(pin)
    })();
    std::fs::remove_dir_all(&base).ok();
    result
}

struct BinaryRecipe {
    url: &'static str,
    archive: ArchiveKind,
    dest: &'static str,
}

enum ArchiveKind {
    TarGz {
        inner: &'static str,
    },
    /// A `.zip` holding the binary as the member `inner`.
    Zip {
        inner: &'static str,
    },
    Gunzip,
    /// The download is the binary itself, no extraction needed.
    Raw,
    /// An archive holding an install prefix (`bin/` beside the `include/`,
    /// `lib/` or `share/` the executables find relative to their own path),
    /// kept whole. Installed only into a project's tool directory, where a
    /// package has a prefix of its own, and every executable in the
    /// prefix's `bin/` goes on PATH. `exe` is the member the lock hashes,
    /// `<prefix>/bin/<name>`: the prefix is the archive's root
    /// (`bin/protoc`) or its top directory (`node-v26.13.0-linux-x64/bin/node`).
    Tree {
        packing: Packing,
        exe: &'static str,
    },
    /// The download is a `.deb` installed with apt, not a bare binary dropped
    /// into /usr/local/bin: apt pulls the dependency tree a raw binary would
    /// be missing.
    ///
    /// `source` says where the `.deb` comes from — a GitHub release whose
    /// asset is resolved at install time (so the recipe doesn't pin a version
    /// that goes stale the moment upstream cuts a release), or a vendor URL
    /// that is already stable.
    Deb {
        source: DebSource,
    },
}

/// How a [`ArchiveKind::Tree`] archive is packed.
#[derive(Clone, Copy)]
enum Packing {
    Zip,
    /// A tarball, compressed with whatever `tar -xf` recognizes.
    Tar,
}

/// Where a [`ArchiveKind::Deb`] payload is fetched from.
enum DebSource {
    /// A vendor URL that always points at the current build.
    Url(&'static str),
}

/// How to fetch the prebuilt binary of `pkg`, when it has one. The linters
/// are here; everything else is in [`document_tool_recipe`].
fn binary_recipe(pkg: &str) -> Option<BinaryRecipe> {
    match pkg {
        // Pinned like actionlint: oxlint lives in the oxc monorepo, whose
        // "latest" release is whichever crate was tagged most recently, so
        // there is no `releases/latest/download/...` URL that reliably names
        // an oxlint asset. Bump this deliberately. The tarball holds one
        // file named after the target triple, not `oxlint`.
        "oxlint" => Some(BinaryRecipe {
            url: "https://github.com/oxc-project/oxc/releases/download/oxlint_v1.86.0/oxlint-x86_64-unknown-linux-gnu.tar.gz",
            archive: ArchiveKind::TarGz {
                inner: "oxlint-x86_64-unknown-linux-gnu",
            },
            dest: "oxlint",
        }),
        "rumdl" => Some(BinaryRecipe {
            url: "https://github.com/rvben/rumdl/releases/download/v0.2.66/rumdl-v0.2.66-x86_64-unknown-linux-gnu.tar.gz",
            archive: ArchiveKind::TarGz { inner: "rumdl" },
            dest: "rumdl",
        }),
        // Pinned rather than tracking latest, unlike taplo/hadolint below.
        // zola 0.23 renamed config keys (highlight_code -> [markdown.highlighting])
        // and swapped the syntax highlighter, so an unpinned upgrade can fail a
        // site build on config alone -- a breakage that lands in the consuming
        // project's CI, not here. Bump this deliberately.
        "zola" => Some(BinaryRecipe {
            url: "https://github.com/getzola/zola/releases/download/v0.23.3/zola-v0.23.3-x86_64-unknown-linux-gnu.tar.gz",
            archive: ArchiveKind::TarGz { inner: "zola" },
            dest: "zola",
        }),
        "taplo" => Some(BinaryRecipe {
            url: "https://github.com/tamasfe/taplo/releases/latest/download/taplo-linux-x86_64.gz",
            archive: ArchiveKind::Gunzip,
            dest: "taplo",
        }),
        // Pinned like zola: actionlint's release assets embed the version in
        // the filename (actionlint_1.7.12_linux_amd64.tar.gz), so there is no
        // stable `releases/latest/download/...` URL to track the way taplo
        // and hadolint do. Bump this deliberately.
        "actionlint" => Some(BinaryRecipe {
            url: "https://github.com/rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_linux_amd64.tar.gz",
            archive: ArchiveKind::TarGz {
                inner: "actionlint",
            },
            dest: "actionlint",
        }),
        // Pinned like actionlint: selene's release assets embed the version
        // in the filename (selene-0.32.0-linux.zip). Bump this deliberately.
        // The full build, not selene-light: only the full one carries the
        // Roblox standard library, and the size difference is irrelevant.
        "selene" => Some(BinaryRecipe {
            url: "https://github.com/Kampfkarren/selene/releases/download/0.32.0/selene-0.32.0-linux.zip",
            archive: ArchiveKind::Zip { inner: "selene" },
            dest: "selene",
        }),
        "hadolint" => Some(BinaryRecipe {
            url: "https://github.com/hadolint/hadolint/releases/latest/download/hadolint-Linux-x86_64",
            archive: ArchiveKind::Raw,
            dest: "hadolint",
        }),
        // Tracks latest like hadolint: every release in the biome repo is a
        // CLI release, so `releases/latest` always carries the raw
        // `biome-linux-x64` asset. The glibc build, not the musl one, to match
        // the rest of the registry.
        "biome" => Some(BinaryRecipe {
            url: "https://github.com/biomejs/biome/releases/latest/download/biome-linux-x64",
            archive: ArchiveKind::Raw,
            dest: "biome",
        }),
        // Pinned like actionlint: HashiCorp's release URLs carry the version
        // in the path and in the filename, with no `latest` to track. Bump
        // this deliberately.
        "terraform" => Some(BinaryRecipe {
            url: "https://releases.hashicorp.com/terraform/1.17.2/terraform_1.17.2_linux_amd64.zip",
            archive: ArchiveKind::Zip { inner: "terraform" },
            dest: "terraform",
        }),
        // Pinned like actionlint: shellcheck's release assets embed the
        // version in the filename and in the tarball's top directory. The
        // binary is statically linked. Bump this deliberately.
        "shellcheck" => Some(BinaryRecipe {
            url: "https://github.com/koalaman/shellcheck/releases/download/v0.11.0/shellcheck-v0.11.0.linux.x86_64.tar.gz",
            archive: ArchiveKind::TarGz {
                inner: "shellcheck-v0.11.0/shellcheck",
            },
            dest: "shellcheck",
        }),
        _ => document_tool_recipe(pkg),
    }
}

/// The recipes of the tools that are not linters: converters, compilers and
/// the runtimes other tools need.
fn document_tool_recipe(pkg: &str) -> Option<BinaryRecipe> {
    match pkg {
        // Tracks latest like hadolint: every jq release carries the raw,
        // statically linked `jq-linux-amd64` asset under that same name.
        "jq" => Some(BinaryRecipe {
            url: "https://github.com/jqlang/jq/releases/latest/download/jq-linux-amd64",
            archive: ArchiveKind::Raw,
            dest: "jq",
        }),
        // Tracks latest like hadolint: every rspandoc release carries the
        // raw `rspandoc-linux-x86_64` asset under that same name.
        "rspandoc" => Some(BinaryRecipe {
            url: "https://github.com/veltzer/rspandoc/releases/latest/download/rspandoc-linux-x86_64",
            archive: ArchiveKind::Raw,
            dest: "rspandoc",
        }),
        // Pinned like actionlint: pandoc's release assets embed the version
        // in the filename and in the tarball's top directory. The binary is
        // statically linked; pandoc-server and pandoc-lua beside it are not
        // needed. A new pandoc can change generated documents, so bump this
        // deliberately.
        "pandoc" => Some(BinaryRecipe {
            url: "https://github.com/jgm/pandoc/releases/download/3.13/pandoc-3.13-linux-amd64.tar.gz",
            archive: ArchiveKind::TarGz {
                inner: "pandoc-3.13/bin/pandoc",
            },
            dest: "pandoc",
        }),
        // Pinned like actionlint: protoc's release assets embed the version
        // in the filename. Kept whole: protoc finds the well-known types
        // (google/protobuf/*.proto) in the include/ beside its bin/. Code it
        // generates checks the protobuf runtime it is compiled or imported
        // against, so bump this deliberately.
        "protoc" => Some(BinaryRecipe {
            url: "https://github.com/protocolbuffers/protobuf/releases/download/v36.2/protoc-36.2-linux-x86_64.zip",
            archive: ArchiveKind::Tree {
                packing: Packing::Zip,
                exe: "bin/protoc",
            },
            dest: "protoc",
        }),
        // Pinned like actionlint: qpdf's release assets embed the version in
        // the filename. Kept whole: qpdf loads libqpdf and the libraries
        // bundled with it from the lib/ beside its bin/ (RUNPATH
        // $ORIGIN/../lib).
        "qpdf" => Some(BinaryRecipe {
            url: "https://github.com/qpdf/qpdf/releases/download/v12.4.2/qpdf-12.4.2-bin-linux-x86_64.zip",
            archive: ArchiveKind::Tree {
                packing: Packing::Zip,
                exe: "bin/qpdf",
            },
            dest: "qpdf",
        }),
        // Pinned to one release: nodejs.org keeps every version under a
        // permanent URL, but has no GitHub-style "latest" redirect that
        // `tool lock --upgrade` could follow. The current LTS. Kept whole:
        // npm and npx in its bin/ link into the lib/node_modules beside it.
        // Bump this deliberately.
        "node" => Some(BinaryRecipe {
            url: "https://nodejs.org/dist/v26.13.0/node-v26.13.0-linux-x64.tar.xz",
            archive: ArchiveKind::Tree {
                packing: Packing::Tar,
                exe: "node-v26.13.0-linux-x64/bin/node",
            },
            dest: "node",
        }),
        // Pinned like node: LilyPond publishes its binaries on GitLab, one
        // permanent URL per version. 2.24.4 is the stable release the
        // fleet's scores were engraved with; a new LilyPond changes the
        // engraving, so bump this deliberately. Kept whole: lilypond runs
        // its bundled Guile, Ghostscript and Python from the tree.
        "lilypond" => Some(BinaryRecipe {
            url: "https://gitlab.com/api/v4/projects/lilypond%2Flilypond/packages/generic/lilypond/2.24.4/lilypond-2.24.4-linux-x86_64.tar.gz",
            archive: ArchiveKind::Tree {
                packing: Packing::Tar,
                exe: "lilypond-2.24.4/bin/lilypond",
            },
            dest: "lilypond",
        }),
        // FFmpeg publishes no binaries; BtbN's static GPL builds are the
        // usual source. Pinned to a month-end autobuild: BtbN prunes the
        // daily builds after about two weeks but keeps each month's last
        // one for about two years, while its "latest" assets are replaced
        // in place and would break a locked hash. The build is static;
        // ffprobe and ffplay come with it. Bump this deliberately, to a
        // newer month-end build.
        "ffmpeg" => Some(BinaryRecipe {
            url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-09-30-13-08/ffmpeg-n8.1.3-9-g29e619e767-linux64-gpl-8.1.tar.xz",
            archive: ArchiveKind::Tree {
                packing: Packing::Tar,
                exe: "ffmpeg-n8.1.3-9-g29e619e767-linux64-gpl-8.1/bin/ffmpeg",
            },
            dest: "ffmpeg",
        }),
        // Tracks latest like hadolint: every uv release carries this asset
        // under the same name. The glibc build, like the rest of the registry.
        "uv" => Some(BinaryRecipe {
            url: "https://github.com/astral-sh/uv/releases/latest/download/uv-x86_64-unknown-linux-gnu.tar.gz",
            archive: ArchiveKind::TarGz {
                inner: "uv-x86_64-unknown-linux-gnu/uv",
            },
            dest: "uv",
        }),
        // Tracks latest like hadolint: every zizmor release carries this
        // asset under the same name, the binary at the tarball's root.
        "zizmor" => Some(BinaryRecipe {
            url: "https://github.com/zizmorcore/zizmor/releases/latest/download/zizmor-x86_64-unknown-linux-gnu.tar.gz",
            archive: ArchiveKind::TarGz { inner: "zizmor" },
            dest: "zizmor",
        }),
        // Pinned like actionlint: tectonic's release assets embed the
        // version in the filename, and its tags are `tectonic@<version>`
        // (the `%40` below). The musl build: it is statically linked, where
        // the glibc one loads the machine's fontconfig, harfbuzz and ICU. A
        // new tectonic can change typeset documents, so bump this
        // deliberately.
        "tectonic" => Some(BinaryRecipe {
            url: "https://github.com/tectonic-typesetting/tectonic/releases/download/tectonic%400.17.0/tectonic-0.17.0-x86_64-unknown-linux-musl.tar.gz",
            archive: ArchiveKind::TarGz { inner: "tectonic" },
            dest: "tectonic",
        }),
        // checkpatch.pl ships only inside the kernel tree — there is no release
        // artifact and no distro package. Fetching the single script from
        // the kernel tree is the automatable equivalent of "copy it out of a
        // kernel checkout", and keeps the tool out of the manual-only bucket
        // that `tool install machine --all` rejects.
        //
        // From git.kernel.org, the kernel's own repository, not the GitHub
        // mirror: raw.githubusercontent.com answered HTTP 429 for every
        // torvalds/linux path, authenticated or not, for hours on 2026-11-21
        // and blocked the 0.9.194 release (run 44888008849). Same commit,
        // byte-identical file (sha256 2553cc1a…820a).
        //
        // Pinned to one kernel commit, not master: icheckpatch is a port of
        // this exact script and its tests compare the two line for line, so
        // a checkpatch.pl that moved on would fail them for changes the port
        // has not followed yet. Moving the pin means porting the diff
        // between the two commits into src/engines/checkpatch/ - do both in
        // the same change.
        "checkpatch.pl" => Some(BinaryRecipe {
            url: "https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/plain/scripts/checkpatch.pl?id=e5f92606156a6a823992294d214c285b49cd72e9",
            archive: ArchiveKind::Raw,
            dest: "checkpatch.pl",
        }),
        // The Nu Html Checker's jar, from the npm registry: the checker's
        // GitHub releases are one tag, `latest`, whose assets are replaced
        // in place on every upstream commit, so a locked hash of them
        // (the self-contained vnu.linux.zip included) would break within
        // days. The registry keeps every version of the `vnu-jar` package
        // under a permanent URL; the package is the jar plus a launcher
        // script that is not used. Run with `java -jar`. New versions
        // follow the HTML standard and can report new errors, so bump this
        // deliberately.
        "vnu.jar" => Some(BinaryRecipe {
            url: "https://registry.npmjs.org/vnu-jar/-/vnu-jar-26.11.14.tgz",
            archive: ArchiveKind::TarGz {
                inner: "package/build/dist/vnu.jar",
            },
            dest: "vnu.jar",
        }),
        // Chrome is not in the Ubuntu archive — `apt install
        // google-chrome-stable` only works after adding Google's repo. The
        // vendor .deb is the official route and is not version-pinned.
        "google-chrome-stable" => Some(BinaryRecipe {
            url: "https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb",
            archive: ArchiveKind::Deb {
                source: DebSource::Url(
                    "https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb",
                ),
            },
            dest: "google-chrome",
        }),
        _ => None,
    }
}

/// Information about an external tool: its name, runtime category, and install methods.
pub struct ToolInfo {
    /// Bare binary name, as found on `$PATH` — never a path.
    ///
    /// This is the detection key: it goes straight to `which::which` (see
    /// `builder/tools.rs` and `tool_lock.rs`), so it decides whether a tool
    /// reports `installed` or `missing`, and which binary gets version-locked.
    ///
    /// `which` switches behaviour on the presence of a separator, so a name
    /// containing `/` is NOT looked up on `$PATH` — it is resolved relative to
    /// the *current working directory*. A vendored-looking entry such as
    /// `gems/bin/mdl` therefore only resolves when rsconstruct happens to be
    /// invoked from the one directory with that subtree beneath it, and reports
    /// `missing` everywhere else — including for a user who has the tool
    /// installed and on `$PATH` at, say, `~/install/gems/bin/mdl`. Two such
    /// entries were removed for exactly this reason; keep names bare.
    ///
    /// In both modes `which` also requires the executable bit, so a present but
    /// non-executable file reads as `missing`.
    ///
    /// To pin a project-local binary, set the per-processor `command` config
    /// field (`config/processor_configs.rs`) instead — that is the value that
    /// actually gets executed. This field stays a bare name so detection works
    /// from any cwd.
    pub name: &'static str,
    /// Runtime category ("python", "node", "ruby", "rust", "perl", "jvm", "system")
    pub runtime: &'static str,
    /// The preferred way to install the tool into the project. None when
    /// there is no project route (a system package, a `.deb`).
    pub project: Option<InstallMethod>,
    /// The preferred way to install the tool onto the machine.
    pub machine: Option<InstallMethod>,
    /// Other known ways to install it (a crate where a release binary is
    /// preferred, a distro package, ...). Listed by `tool list -M`, never
    /// chosen by an install.
    pub alternatives: &'static [InstallMethod],
    /// The preferred target overall, when it is not the default (the
    /// project if the tool has a project install, else the machine; see
    /// [`ToolInfo::preferred_target`]). Set only to override that default.
    pub prefer: Option<InstallTarget>,
    /// Where the tool writes its own state inside the project when it runs:
    /// caches, bytecode, build directories — files that are not a product's
    /// outputs but that the tool writes every time. Under `execution_model =
    /// "sandbox"` a processor may write the folders of every tool it runs
    /// (its `required_tools`) plus its own `sandbox_writable` config, and
    /// nothing else besides its declared outputs; see `src/sandbox.rs`.
    ///
    /// Each entry is a path relative to the project root (`target`,
    /// `.ruff_cache`), or `**/NAME` for a directory called NAME anywhere in
    /// the tree (`**/__pycache__`, which Python writes beside every module
    /// it imports, the project's `.venv` included). Empty for a tool that
    /// writes nothing but its outputs.
    pub sandbox_writable: &'static [&'static str],
    /// Whether the tool reaches the network as part of its ordinary work
    /// (a package manager installing, a checker fetching an advisory
    /// database or a schema). Under `execution_model = "sandbox"` a
    /// processor gets the network when any tool it runs (its
    /// `required_tools`) needs it, or when its config sets
    /// `sandbox_network = true`; otherwise the network is cut off, and a
    /// tool that reaches for it fails. `false` for a tool that only needs
    /// what is already on the machine, even if it can download (cargo
    /// builds from its registry cache; fetching is the install step's job).
    pub needs_network: bool,
}

/// The tools no single processor owns: language runtimes and compilers that
/// several processors run, and tools a project selects through config
/// (`required_tools`, a cc profile's cross toolchain) or that rsconstruct
/// runs itself. A tool exactly one processor runs is declared in that
/// processor's file instead (see `inventory::collect!(ToolInfo)` below);
/// `central_registry_holds_only_unowned_tools` keeps the split honest.
pub static TOOLS: &[ToolInfo] = &[
    // Python. uv, which `tool install project` runs to build the .venv, is
    // declared in `processor/mass_generator/uv.rs`: one processor runs it.
    ToolInfo {
        name: "python",
        runtime: "python",
        project: None,
        // `python-is-python3` provides `/usr/bin/python` and pulls in `python3`.
        machine: Some(InstallMethod::apt("python-is-python3")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &["**/__pycache__"],
        needs_network: false,
    },
    // The interpreter under the name `[build] python = "python3"` requires.
    ToolInfo {
        name: "python3",
        runtime: "python",
        project: None,
        machine: Some(InstallMethod::apt("python3")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &["**/__pycache__"],
        needs_network: false,
    },
    // Node
    // The project's own Node.js, npm included: its release tree goes into
    // the project's tool directory, installed ahead of `npm ci` and the
    // npm packages, which run on it.
    ToolInfo {
        name: "node",
        runtime: "node",
        project: Some(InstallMethod::binary("node")),
        machine: Some(InstallMethod::apt("nodejs")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // Ruby
    ToolInfo {
        name: "ruby",
        runtime: "ruby",
        project: None,
        machine: Some(InstallMethod::apt("ruby")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // Rust
    // The machine gets rustup, never a distro cargo: Ubuntu's rustup package
    // installs cargo, rustc, rustfmt and cargo-clippy as rustup proxies,
    // which run the toolchain the project's rust-toolchain.toml pins and
    // install it on first use. A plain `apt install cargo` would ignore that
    // file. A host that already has rustup never reaches the install path:
    // `which` finds cargo first.
    ToolInfo {
        name: "cargo",
        runtime: "rust",
        project: None,
        machine: Some(InstallMethod::apt("rustup")),
        alternatives: &[],
        prefer: None,
        // Cargo's build directory at its default place (bound straight to the
        // real tree), the one of a crate in a subdirectory, and the lockfile
        // cargo writes when there is none or updates when the manifest moved.
        sandbox_writable: &["target", "**/target", "**/Cargo.lock"],
        // cargo downloads the crates a build needs that are not in
        // ~/.cargo yet, as npm and pip do; cut off, a cold build fails
        // ("Could not resolve host: index.crates.io", seen on four rs*
        // repos in the 2026-11-09 fleet run).
        needs_network: true,
    },
    // Perl
    ToolInfo {
        name: "perl",
        runtime: "perl",
        project: None,
        machine: Some(InstallMethod::apt("perl")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "perltidy",
        runtime: "perl",
        project: None,
        machine: Some(InstallMethod::apt("perltidy")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // System
    // Run by rsconstruct itself under `execution_model = "sandbox"`
    // (src/sandbox.rs), around every sandboxed processor's tools.
    ToolInfo {
        name: "bwrap",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("bubblewrap")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // Run by rsconstruct itself under `undeclared_reads = "report"`
    // (src/read_trace.rs), around every external tool a product runs.
    ToolInfo {
        name: "strace",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("strace")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // Run by a project's own scripts (a generic processor's
    // `required_tools`), not by any one processor.
    ToolInfo {
        name: "ffmpeg",
        runtime: "system",
        project: Some(InstallMethod::binary("ffmpeg")),
        machine: Some(InstallMethod::apt("ffmpeg")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "lilypond",
        runtime: "system",
        project: Some(InstallMethod::binary("lilypond")),
        machine: Some(InstallMethod::apt("lilypond")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // ARM bare-metal cross toolchain. Debian splits it the same way as the
    // native one: the compiler driver comes from gcc-arm-none-eabi, while ar
    // and objcopy come from binutils-arm-none-eabi.
    ToolInfo {
        name: "arm-none-eabi-gcc",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("gcc-arm-none-eabi")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "arm-none-eabi-ar",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("binutils-arm-none-eabi")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "arm-none-eabi-objcopy",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("binutils-arm-none-eabi")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "gcc",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("gcc")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "g++",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("g++")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "clang",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("clang")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "clang++",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("clang")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "make",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("make")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "pdflatex",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("texlive-latex-base")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "dot",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("graphviz")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // No processor runs Go or Terraform: a project names them in the
    // `required_tools` of the script that checks its `.go` or `.tf` files.
    // `gofmt` comes with the Go toolchain.
    ToolInfo {
        name: "go",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("golang-go")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "gofmt",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("golang-go")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    ToolInfo {
        name: "terraform",
        runtime: "system",
        project: Some(InstallMethod::binary("terraform")),
        machine: Some(InstallMethod::binary("terraform")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
    // Debian/Ubuntu package the Clojure CLI, which is what makes this
    // installable without the official shell installer.
    // See https://clojure.org/guides/install_clojure
    ToolInfo {
        name: "clojure",
        runtime: "jvm",
        project: None,
        machine: Some(InstallMethod::apt("clojure")),
        alternatives: &[],
        prefer: None,
        // The CLI caches the resolved classpath in the project.
        sandbox_writable: &[".cpcache"],
        needs_network: false,
    },
    // Built-in / coreutils
    ToolInfo {
        name: "true",
        runtime: "system",
        project: None,
        machine: Some(InstallMethod::apt("coreutils")),
        alternatives: &[],
        prefer: None,
        sandbox_writable: &[],
        needs_network: false,
    },
];

// A processor owns its tools: each tool only it runs is declared in its own
// file with `inventory::submit!`, next to its plugin entry, so the install
// methods sit beside the code that runs the tool. Consumers must iterate
// `all_tools()`, never TOOLS directly.
inventory::collect!(ToolInfo);

/// Every known tool: the central table plus processor-file submissions.
pub fn all_tools() -> impl Iterator<Item = &'static ToolInfo> {
    TOOLS.iter().chain(inventory::iter::<ToolInfo>)
}

/// Look up a tool by name.
pub fn tool_info(tool: &str) -> Option<&'static ToolInfo> {
    all_tools().find(|t| t.name == tool)
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    /// A tool name must have exactly one registry entry — a processor
    /// submitting a name the central table already carries (or two
    /// processors submitting the same name) would make `tool_info`'s answer
    /// depend on iteration order.
    #[test]
    fn tool_names_are_unique_across_central_and_submitted() {
        let mut seen = std::collections::HashSet::new();
        let mut dups: Vec<&str> = Vec::new();
        for t in all_tools() {
            if !seen.insert(t.name) {
                dups.push(t.name);
            }
        }
        dups.sort_unstable();
        assert!(dups.is_empty(), "duplicate tool registry entries: {dups:?}");
    }

    /// A slot names a method that can install to the slot's target (no apt
    /// in `project`, no `manual` anywhere), every tool fills at least one
    /// slot, and `prefer` only overrides: it names a filled slot other than
    /// the one the default would pick.
    #[test]
    fn every_slot_holds_a_method_for_its_target() {
        let mut bad: Vec<String> = Vec::new();
        for t in all_tools() {
            for target in [InstallTarget::Project, InstallTarget::Machine] {
                if let Some(m) = t.slot(target)
                    && !m.targets().contains(&target)
                {
                    bad.push(format!(
                        "{}: {} slot holds {} {}, which cannot install to the {}",
                        t.name,
                        target.as_str(),
                        m.method,
                        m.package,
                        target.as_str(),
                    ));
                }
            }
            if t.project.is_none() && t.machine.is_none() {
                bad.push(format!(
                    "{}: neither a project nor a machine install",
                    t.name
                ));
            }
            if let Some(prefer) = t.prefer {
                let default = if t.project.is_some() {
                    InstallTarget::Project
                } else {
                    InstallTarget::Machine
                };
                if t.slot(prefer).is_none() {
                    bad.push(format!(
                        "{}: prefers the {}, but has no {} install",
                        t.name,
                        prefer.as_str(),
                        prefer.as_str(),
                    ));
                } else if prefer == default {
                    bad.push(format!(
                        "{}: `prefer` repeats the default ({}); leave it None",
                        t.name,
                        prefer.as_str(),
                    ));
                }
            }
        }
        assert!(bad.is_empty(), "install slots: {bad:#?}");
    }

    /// An alternative is never installed, so it must still be a method
    /// `run` knows, and must not repeat a slot.
    #[test]
    fn alternatives_are_known_and_distinct_from_the_slots() {
        let mut bad: Vec<String> = Vec::new();
        for t in all_tools() {
            for alt in t.alternatives {
                if alt.targets().is_empty() {
                    bad.push(format!(
                        "{}: alternative {} {} installs nowhere",
                        t.name, alt.method, alt.package
                    ));
                }
                let repeats = [t.project.as_ref(), t.machine.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|m| m.method == alt.method && m.package == alt.package);
                if repeats {
                    bad.push(format!(
                        "{}: alternative {} {} repeats a slot",
                        t.name, alt.method, alt.package
                    ));
                }
            }
        }
        assert!(bad.is_empty(), "install alternatives: {bad:#?}");
    }

    /// The names of the `ToolInfo` entries a processor file submits.
    fn submitted_tool_names(source: &str) -> Vec<&str> {
        source
            .split("crate::tools::ToolInfo {")
            .skip(1)
            .filter_map(|rest| rest.split_once("name: \"")?.1.split_once('"'))
            .map(|(name, _)| name)
            .collect()
    }

    /// Processors own their tools. Every processor is built with its default
    /// config and asked which tools it runs. A tool exactly one processor
    /// runs must be declared in that processor's file, not in the central
    /// table; a tool a processor file declares must be run by no other
    /// processor, or it is shared and belongs in the central table.
    #[test]
    fn central_registry_holds_only_unowned_tools() {
        let processors = crate::builder::create_all_default_processors().unwrap();
        let mut runners: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        for (pname, processor) in &processors {
            for tool in processor.required_tools() {
                runners.entry(tool).or_default().push(pname.clone());
            }
        }
        let mut bad: Vec<String> = Vec::new();
        for tool in TOOLS {
            if let Some([only]) = runners.get(tool.name).map(Vec::as_slice) {
                bad.push(format!(
                    "{}: only {only} runs it, so it belongs in that processor's file",
                    tool.name
                ));
            }
        }
        for plugin in crate::registries::all_plugins() {
            let pname = plugin.pname();
            let file = format!("src/{}.rs", pname.replace('.', "/"));
            let source = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("{pname}: cannot read {file}: {e}"));
            for name in submitted_tool_names(&source) {
                let others: Vec<&String> = runners
                    .get(name)
                    .into_iter()
                    .flatten()
                    .filter(|p| **p != pname)
                    .collect();
                if !others.is_empty() {
                    bad.push(format!(
                        "{name}: declared in {file} but also run by {others:?}, so it is \
                         shared and belongs in the central table"
                    ));
                }
            }
        }
        bad.sort();
        assert!(bad.is_empty(), "tool registry ownership: {bad:#?}");
    }

    /// This repo's test suite runs every Python-based processor against the
    /// real tool, and those tools come from the repo's own `.venv`, which uv
    /// builds from pyproject.toml. So every pip package the registry
    /// installs into a project must be in pyproject.toml's dev group: a new
    /// Python processor fails here until its tool is added there (`uv add
    /// --dev <package>`), instead of passing only where some other
    /// environment on PATH happens to carry the tool.
    #[test]
    fn pyproject_dev_group_covers_registry_pip_packages() {
        let declared: std::collections::BTreeSet<String> =
            crate::config::pyproject_python_deps(std::path::Path::new("pyproject.toml"))
                .unwrap()
                .iter()
                .map(|requirement| crate::config::normalized_distribution_name(requirement))
                .collect();
        let mut missing: Vec<&str> = all_tools()
            .filter_map(|tool| tool.project.as_ref())
            .filter(|method| method.method == Method::Pip)
            .map(|method| method.package)
            .filter(|package| {
                !declared.contains(&crate::config::normalized_distribution_name(package))
            })
            .collect();
        missing.sort_unstable();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "pip packages of the tool registry missing from pyproject.toml's dev group: {missing:?}"
        );
    }
}

/// Return the default install command for a tool, if known.
pub fn tool_install_command(tool: &str) -> Option<String> {
    tool_info(tool)
        .and_then(ToolInfo::preferred_method)
        .map(InstallMethod::command)
}

/// Return the runtime category for a tool, if known.
pub fn tool_runtime(tool: &str) -> Option<&'static str> {
    tool_info(tool).map(|t| t.runtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every method parses back from its own name, the names are unique,
    /// and `ALL` is in name order, which is what makes the derived `Ord`
    /// sort a map keyed by method the way the names sort.
    #[test]
    fn methods_round_trip_through_their_names_in_name_order() {
        let names: Vec<&str> = Method::ALL.iter().map(|m| m.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(names, sorted);
        for method in Method::ALL {
            assert_eq!(Method::parse(method.as_str()), Some(method));
        }
        let mut by_ord = Method::ALL;
        by_ord.sort();
        assert_eq!(by_ord, Method::ALL);
        assert_eq!(Method::parse("brew"), None);
    }

    /// `eatmydata` wraps the system package managers that gain from it and
    /// nothing else, in the preview exactly as in the run: both read the
    /// one `plan`.
    #[test]
    fn eatmydata_wraps_system_package_managers_only() {
        for method in [Method::Apt, Method::Dnf, Method::Pacman] {
            for argv in describe(method, &["cowsay"], &no_pins(), true) {
                assert!(
                    argv.contains(&"eatmydata".to_string()),
                    "{method}: {argv:?}"
                );
            }
            for argv in describe(method, &["cowsay"], &no_pins(), false) {
                assert!(
                    !argv.contains(&"eatmydata".to_string()),
                    "{method}: {argv:?}"
                );
            }
        }
        for method in [
            Method::Snap,
            Method::Pip,
            Method::Npm,
            Method::Cargo,
            Method::Gem,
        ] {
            for argv in describe(method, &["cowsay"], &no_pins(), true) {
                assert!(
                    !argv.contains(&"eatmydata".to_string()),
                    "{method}: {argv:?}"
                );
            }
        }
    }

    /// A manual package is described, and refused by `run`.
    #[test]
    fn a_manual_method_is_described_and_never_run() {
        assert_eq!(
            describe(Method::Manual, &["thing"], &no_pins(), false),
            vec![vec!["# manual:".to_string(), "thing".to_string()]]
        );
        let ctx = InstallCtx {
            verbose: false,
            use_eatmydata: false,
            binary_pins: no_pins(),
            allow_unpinned: false,
        };
        let err = run(Method::Manual, &["thing"], &ctx)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("manual-only") && err.contains("thing"),
            "{err}"
        );
    }

    /// `sudo_argv()` returns either `["sudo"]` or `[]` based on runtime
    /// state. Empty when running as root or when `sudo` isn't on PATH.
    #[test]
    fn sudo_argv_matches_runtime() {
        let prefix = sudo_argv();
        if crate::platform::needs_sudo() {
            assert_eq!(prefix, &["sudo"]);
        } else {
            assert!(prefix.is_empty(), "{prefix:?}");
        }
    }

    /// Only bin dirs that actually exist are collected, from all three
    /// layouts: `$GEM_HOME/bin`, `~/.gem/ruby/<v>/bin` (upstream) and
    /// `~/.local/share/gem/ruby/<v>/bin` (Debian/Ubuntu).
    #[test]
    fn user_gem_bin_dirs_collects_existing_layouts() {
        let home = tempfile::TempDir::new().unwrap();
        let none_yet = user_gem_bin_dirs(home.path(), None);
        assert!(none_yet.is_empty(), "{none_yet:?}");

        let upstream = home.path().join(".gem/ruby/3.2.0/bin");
        let debian = home.path().join(".local/share/gem/ruby/3.3.0/bin");
        let gem_home = home.path().join("mygems");
        std::fs::create_dir_all(&upstream).unwrap();
        std::fs::create_dir_all(&debian).unwrap();
        std::fs::create_dir_all(gem_home.join("bin")).unwrap();
        // A version dir without bin/ must not be collected.
        std::fs::create_dir_all(home.path().join(".gem/ruby/2.7.0")).unwrap();

        let dirs = user_gem_bin_dirs(home.path(), Some(gem_home.as_os_str()));
        assert_eq!(dirs, vec![gem_home.join("bin"), upstream, debian]);
    }

    /// Appending keeps the original PATH order, adds only what's missing,
    /// and reports None when there is nothing to add.
    #[test]
    fn path_with_appended_dirs_appends_only_missing() {
        use std::path::PathBuf;
        let path = std::ffi::OsString::from("/usr/bin:/home/u/.gem/ruby/3.2.0/bin");
        let dirs = vec![
            PathBuf::from("/home/u/.gem/ruby/3.2.0/bin"),
            PathBuf::from("/home/u/mygems/bin"),
        ];
        let new_path = path_with_appended_dirs(&path, &dirs).unwrap();
        assert_eq!(
            new_path,
            "/usr/bin:/home/u/.gem/ruby/3.2.0/bin:/home/u/mygems/bin"
        );

        assert!(path_with_appended_dirs(&new_path, &dirs).is_none());
        assert!(path_with_appended_dirs(&path, &[]).is_none());
    }

    /// `node_modules/.bin` goes first so the locked version shadows a global
    /// install; an occurrence further back is moved, not duplicated; and a
    /// PATH that already leads with it is left alone.
    #[test]
    fn path_with_prepended_dir_puts_dir_first_once() {
        use std::path::Path;
        let bin = Path::new("/proj/node_modules/.bin");
        let path = std::ffi::OsString::from("/usr/bin:/proj/node_modules/.bin:/bin");
        let new_path = path_with_prepended_dir(&path, bin).unwrap();
        assert_eq!(new_path, "/proj/node_modules/.bin:/usr/bin:/bin");

        assert!(path_with_prepended_dir(&new_path, bin).is_none());

        let without = std::ffi::OsString::from("/usr/bin:/bin");
        assert_eq!(
            path_with_prepended_dir(&without, bin).unwrap(),
            "/proj/node_modules/.bin:/usr/bin:/bin"
        );
    }

    /// A missing path is judged by its nearest existing ancestor — that is
    /// what decides whether the path could be created.
    #[test]
    fn ancestor_writability_walks_to_existing_dir() {
        let dir = tempfile::TempDir::new().unwrap();
        assert!(nearest_existing_ancestor_is_writable(
            &dir.path().join("a/b/c")
        ));
        if !crate::platform::is_root() {
            crate::platform::set_permissions_mode(dir.path(), 0o555).unwrap();
            assert!(!nearest_existing_ancestor_is_writable(
                &dir.path().join("a/b/c")
            ));
            crate::platform::set_permissions_mode(dir.path(), 0o755).unwrap();
        }
    }

    /// `apt` describe must run `apt-get update` first, then call
    /// `apt-get install -y <pkg>` exactly once with the package name
    /// after the flags. Whether `sudo` is prepended depends on runtime
    /// state.
    #[test]
    fn apt_describe_shape_is_correct() {
        let steps = describe(Method::Apt, &["cowsay"], &no_pins(), false);
        assert_eq!(steps.len(), 2);

        let update = &steps[0];
        let upd_idx = update
            .iter()
            .position(|s| s == "apt-get")
            .expect("apt-get in update argv");
        assert_eq!(update[upd_idx + 1], "update");
        assert_eq!(update.len(), upd_idx + 2);

        let install = &steps[1];
        let pkgmgr_idx = install
            .iter()
            .position(|s| s == "apt-get")
            .expect("apt-get in install argv");
        assert_eq!(install[pkgmgr_idx + 1], "install");
        assert_eq!(install[pkgmgr_idx + 2], "-y");
        assert_eq!(install[pkgmgr_idx + 3], "cowsay");
        if install[0] == "sudo" {
            assert_eq!(pkgmgr_idx, 1);
        } else {
            assert_eq!(pkgmgr_idx, 0);
        }
    }

    /// `apt` batch describe collapses many packages into one apt-get
    /// install call (still preceded by a single `apt-get update`).
    #[test]
    fn apt_batch_describe_collapses() {
        let steps = describe(Method::Apt, &["foo", "bar", "baz"], &no_pins(), false);
        assert_eq!(steps.len(), 2);
        let install = &steps[1];
        let pkgmgr_idx = install
            .iter()
            .position(|s| s == "apt-get")
            .expect("apt-get in argv");
        assert_eq!(&install[pkgmgr_idx + 3..], &["foo", "bar", "baz"]);
    }

    /// `cargo` describe is `cargo install --locked --force <crates>`: no
    /// sudo, `--locked` so the crate builds with its published Cargo.lock,
    /// and `--force` so a same-named binary cargo did not install (a
    /// prebuilt tarball in a CI cache) is replaced instead of refused.
    #[test]
    fn cargo_describe_is_locked_and_forced_without_sudo() {
        let steps = describe(Method::Cargo, &["cargo-deny", "mdbook"], &no_pins(), false);
        assert_eq!(steps.len(), 1);
        assert_eq!(
            steps[0],
            vec![
                "cargo",
                "install",
                "--locked",
                "--force",
                "cargo-deny",
                "mdbook"
            ]
        );
    }

    #[test]
    fn github_latest_urls_pin_to_a_tag() {
        assert_eq!(
            pin_github_latest_url(
                "https://github.com/tamasfe/taplo/releases/latest/download/taplo-linux-x86_64.gz",
                "0.10.0"
            )
            .as_deref(),
            Some("https://github.com/tamasfe/taplo/releases/download/0.10.0/taplo-linux-x86_64.gz")
        );
        assert_eq!(
            pin_github_latest_url("https://dl.google.com/x.deb", "1"),
            None
        );
        assert_eq!(
            github_repo_of("https://github.com/hadolint/hadolint/releases/latest/download/h"),
            Some("hadolint/hadolint")
        );
    }

    #[test]
    fn gem_executables_reads_the_yaml_list() {
        assert_eq!(gem_executables("---\n- jekyll\n"), ["jekyll"]);
        assert_eq!(
            gem_executables("---\n- mdl\n- \"odd name\"\n"),
            ["mdl", "odd name"]
        );
        assert_eq!(gem_executables("--- []\n"), Vec::<String>::new());
    }

    /// A gem package keeps its own executables and loses its dependencies'
    /// binstubs: `jekyll` and `mdl` both came with `kramdown`, and a
    /// project's `bin/` cannot hold two of one name. Runs the real `gem`
    /// against a hand-written installed spec, so nothing is downloaded.
    #[test]
    fn a_gem_package_keeps_only_its_own_executables() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let specs = home.join("specifications");
        std::fs::create_dir_all(&specs).unwrap();
        std::fs::write(
            specs.join("mytool-1.2.3.gemspec"),
            "Gem::Specification.new do |s|\n  s.name = \"mytool\"\n  s.version = \"1.2.3\"\n  \
             s.summary = \"x\"\n  s.authors = [\"x\"]\n  s.files = []\n  \
             s.executables = [\"mytool\", \"mytool-admin\"]\nend\n",
        )
        .unwrap();
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for exe in ["mytool", "mytool-admin", "kramdown", "rake"] {
            std::fs::write(bin.join(exe), "#!/bin/sh\n").unwrap();
        }

        keep_own_gem_executables("mytool", "1.2.3", &home.to_string_lossy(), &bin).unwrap();

        let mut left: Vec<String> = std::fs::read_dir(&bin)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["mytool", "mytool-admin"]);
    }

    /// Chrome's vendor URL always serves the current build, so it is the
    /// one recipe the lock cannot record; GitHub-release recipes can be.
    #[test]
    fn only_versioned_binary_recipes_are_pinnable() {
        assert!(!binary_is_pinnable("google-chrome-stable"));
        for pkg in ["rumdl", "taplo", "hadolint", "checkpatch.pl"] {
            assert!(binary_is_pinnable(pkg), "{pkg}");
        }
        assert!(!binary_is_pinnable("no-such-recipe"));
    }

    /// `pip` describe never uses sudo, regardless of runtime state.
    #[test]
    fn pip_describe_never_has_sudo() {
        let steps = describe(Method::Pip, &["ruff"], &no_pins(), false);
        assert_eq!(steps.len(), 1);
        let argv = &steps[0];
        assert_eq!(argv[0], "pip");
        assert!(!argv.contains(&"sudo".to_string()));
    }

    /// `uv-sync` is one `uv sync --locked --no-install-project`, whatever
    /// names it is handed: it reads pyproject.toml and uv.lock, leaves the
    /// project itself to the build, and never uses sudo.
    #[test]
    fn uv_sync_describe_is_a_locked_sync() {
        let steps = describe(Method::UvSync, &["ruff", "pytest"], &no_pins(), false);
        assert_eq!(
            steps,
            vec![
                ["uv", "sync", "--locked", "--no-install-project"]
                    .map(String::from)
                    .to_vec()
            ]
        );
    }

    /// `binary` describe yields a multi-step plan (download, extract,
    /// chmod, mv) with no shell metacharacters anywhere.
    #[test]
    fn binary_describe_has_no_shell_metachars() {
        for pkg in &[
            "taplo",
            "rumdl",
            "zola",
            "oxlint",
            "selene",
            "shellcheck",
            "terraform",
            "jq",
            "pandoc",
            "rspandoc",
            "protoc",
            "qpdf",
            "uv",
            "node",
            "lilypond",
            "ffmpeg",
        ] {
            let steps = describe(Method::Binary, &[pkg], &no_pins(), false);
            assert!(steps.len() >= 3, "binary {pkg} should have >=3 steps");
            for step in &steps {
                for arg in step {
                    for forbidden in &['|', '>', '<', ';', '&'] {
                        assert!(
                            !arg.contains(*forbidden),
                            "binary {pkg} step contains shell metachar '{forbidden}': {arg:?}"
                        );
                    }
                }
            }
        }
    }

    /// An empty `[binary]` lock table, for describing outside a project.
    fn no_pins() -> std::collections::BTreeMap<String, crate::tool_lock::BinaryPin> {
        std::collections::BTreeMap::new()
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| (*s).to_string()).collect()
    }

    /// The install plan `tool install` prints must name the URL the install
    /// downloads: the locked one when rsconstruct.lock has an entry. It used
    /// to show the recipe's `releases/latest` URL regardless.
    #[test]
    fn binary_describe_names_the_pinned_url() {
        let latest =
            "https://github.com/tamasfe/taplo/releases/latest/download/taplo-linux-x86_64.gz";
        let pinned =
            "https://github.com/tamasfe/taplo/releases/download/0.10.0/taplo-linux-x86_64.gz";
        let mut pins = no_pins();
        pins.insert(
            "taplo".to_string(),
            crate::tool_lock::BinaryPin {
                url: pinned.to_string(),
                sha256: "ab12".to_string(),
                executable_sha256: None,
                deb_package: None,
                deb_version: None,
            },
        );

        let steps = describe(Method::Binary, &["taplo"], &pins, false);
        assert_eq!(
            steps[0].last().map(String::as_str),
            Some(pinned),
            "{steps:?}"
        );
        assert!(
            steps[1][0].starts_with('#') && steps[1][0].contains("ab12"),
            "the locked hash is part of the plan: {steps:?}"
        );

        let steps = describe(Method::Binary, &["taplo"], &no_pins(), false);
        assert_eq!(
            steps[0].last().map(String::as_str),
            Some(latest),
            "{steps:?}"
        );
    }

    /// The described steps are the fetch's steps. Before they were derived
    /// from one plan, the preview showed `gunzip -f /tmp/taplo.dl` (gunzip
    /// rejects a name without `.gz`) and left out the rename of a tar
    /// member that is not named after the tool.
    #[test]
    fn binary_describe_shows_the_steps_fetch_takes() {
        // Every path is in this process's own work directory, not `/tmp`
        // itself under a name another install or another user shares.
        let dir = install_work_dir();
        assert!(dir.ends_with(&format!("rsconstruct-install-{}", std::process::id())));
        let at = |name: &str| format!("{dir}/{name}");

        let steps = describe(Method::Binary, &["taplo"], &no_pins(), false);
        assert_eq!(steps.len(), 6, "{steps:?}");
        assert_eq!(steps[0][0], "curl");
        assert_eq!(
            &steps[1..5],
            &[
                argv(&["mv", &at("taplo.dl"), &at("taplo.dl.gz")]),
                argv(&["gunzip", "-f", &at("taplo.dl.gz")]),
                argv(&["mv", &at("taplo.dl"), &at("taplo")]),
                argv(&["chmod", "+x", &at("taplo")]),
            ]
        );
        assert!(
            steps[5].ends_with(&argv(&["mv", &at("taplo"), "/usr/local/bin/taplo"])),
            "{steps:?}"
        );

        let steps = describe(Method::Binary, &["oxlint"], &no_pins(), false);
        assert!(
            steps.contains(&argv(&[
                "mv",
                &at("oxlint-x86_64-unknown-linux-gnu"),
                &at("oxlint")
            ])),
            "{steps:?}"
        );
        assert!(
            steps.contains(&argv(&["rm", &at("oxlint.dl")])),
            "{steps:?}"
        );

        // A member already named after the tool is not renamed onto itself.
        let steps = describe(Method::Binary, &["rumdl"], &no_pins(), false);
        assert!(
            !steps.contains(&argv(&["mv", &at("rumdl"), &at("rumdl")])),
            "{steps:?}"
        );
    }

    /// The work directory is made new and private; one already there is
    /// refused rather than adopted.
    #[test]
    fn the_install_work_directory_is_private_and_never_adopted() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("work");
        crate::platform::create_private_dir(&dir).unwrap();
        let mode = crate::platform::get_mode(&std::fs::metadata(&dir).unwrap());
        assert_eq!(mode & 0o777, 0o700);
        assert!(crate::platform::create_private_dir(&dir).is_err());
    }

    /// Run the plan for real against local files: a gzip asset comes out as
    /// `<base>/<dest>`, a tarball member not named `dest` is renamed to it,
    /// nothing is left behind, and a locked hash that differs is refused.
    #[test]
    fn fetch_binary_unpacks_gzip_and_renamed_tar_members() {
        let tmp = tempfile::TempDir::new().unwrap();
        let base = tmp.path().to_string_lossy().into_owned();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let is_executable = |path: &str| {
            let meta = std::fs::metadata(path).unwrap();
            crate::platform::get_mode(&meta) & 0o111 != 0
        };

        std::fs::write(src.join("payload"), b"#!/bin/sh\necho gz\n").unwrap();
        let status = std::process::Command::new("gzip")
            .arg("-k")
            .arg(src.join("payload"))
            .status()
            .unwrap();
        assert!(status.success());
        let recipe = BinaryRecipe {
            url: "",
            archive: ArchiveKind::Gunzip,
            dest: "fake-gz-tool",
        };
        let url = format!("file://{}", src.join("payload.gz").display());
        let fetched = fetch_binary(&recipe, &url, None, &base, None, false).unwrap();
        assert_eq!(fetched.payload, format!("{base}/fake-gz-tool"));
        assert_eq!(
            std::fs::read(&fetched.payload).unwrap(),
            b"#!/bin/sh\necho gz\n"
        );
        assert!(is_executable(&fetched.payload));
        assert!(!tmp.path().join("fake-gz-tool.dl").exists());
        assert!(!tmp.path().join("fake-gz-tool.dl.gz").exists());
        assert_eq!(
            fetched.download_sha256,
            file_sha256(&src.join("payload.gz")).unwrap()
        );

        std::fs::write(src.join("tool-x86_64-unknown-linux-gnu"), b"tar member").unwrap();
        let status = std::process::Command::new("tar")
            .arg("-czf")
            .arg(src.join("tool.tar.gz"))
            .arg("-C")
            .arg(&src)
            .arg("tool-x86_64-unknown-linux-gnu")
            .status()
            .unwrap();
        assert!(status.success());
        let recipe = BinaryRecipe {
            url: "",
            archive: ArchiveKind::TarGz {
                inner: "tool-x86_64-unknown-linux-gnu",
            },
            dest: "fake-tar-tool",
        };
        let url = format!("file://{}", src.join("tool.tar.gz").display());
        let fetched = fetch_binary(&recipe, &url, None, &base, None, false).unwrap();
        assert_eq!(fetched.payload, format!("{base}/fake-tar-tool"));
        assert_eq!(std::fs::read(&fetched.payload).unwrap(), b"tar member");
        assert!(is_executable(&fetched.payload));
        assert!(!tmp.path().join("tool-x86_64-unknown-linux-gnu").exists());
        assert!(!tmp.path().join("fake-tar-tool.dl").exists());

        let err = fetch_binary(&recipe, &url, Some("0000"), &base, None, false).unwrap_err();
        assert!(
            err.to_string().contains("does not match rsconstruct.lock"),
            "{err}"
        );
        assert!(!tmp.path().join("fake-tar-tool.dl").exists());
    }

    /// With a cache, a fixed-release URL is fetched once: the second fetch
    /// is served from the cache even after the source is gone, a cached
    /// copy whose bytes are not the locked ones is dropped and fetched
    /// again, and a `releases/latest` URL is never cached.
    #[test]
    fn fetch_binary_serves_a_fixed_release_from_the_cache() {
        let tmp = tempfile::TempDir::new().unwrap();
        let cache = tmp.path().join("cache");
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("tool"), b"#!/bin/sh\necho v1\n").unwrap();
        let recipe = BinaryRecipe {
            url: "",
            archive: ArchiveKind::Raw,
            dest: "fake-raw-tool",
        };
        let url = format!("file://{}", src.join("tool").display());
        let work = |n: &str| {
            let dir = tmp.path().join(n);
            std::fs::create_dir_all(&dir).unwrap();
            dir.to_string_lossy().into_owned()
        };

        let first = fetch_binary(&recipe, &url, None, &work("w1"), Some(&cache), false).unwrap();
        let entry = crate::tool_cache::download_entry(&cache, &url);
        assert!(entry.is_file(), "the download was cached");

        // The source is gone: only the cache can serve the second fetch.
        std::fs::remove_file(src.join("tool")).unwrap();
        let locked = first.download_sha256;
        let second = fetch_binary(
            &recipe,
            &url,
            Some(&locked),
            &work("w2"),
            Some(&cache),
            false,
        )
        .unwrap();
        assert_eq!(second.download_sha256, locked);
        assert_eq!(
            std::fs::read(&second.payload).unwrap(),
            b"#!/bin/sh\necho v1\n"
        );

        // A cached copy that is not what the lock names is dropped, and the
        // server's answer decides: here, the bytes the lock does name.
        std::fs::write(&entry, b"tampered").unwrap();
        std::fs::write(src.join("tool"), b"#!/bin/sh\necho v1\n").unwrap();
        let third = fetch_binary(
            &recipe,
            &url,
            Some(&locked),
            &work("w3"),
            Some(&cache),
            false,
        )
        .unwrap();
        assert_eq!(third.download_sha256, locked);
        assert_eq!(std::fs::read(&entry).unwrap(), b"#!/bin/sh\necho v1\n");

        // No temporary copies are left in the cache.
        let names: Vec<String> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");

        assert!(url_names_a_fixed_release(&recipe, &url));
        assert!(!url_names_a_fixed_release(
            &recipe,
            "https://github.com/o/r/releases/latest/download/tool"
        ));
        let vendor = BinaryRecipe {
            url: "",
            archive: ArchiveKind::Deb {
                source: DebSource::Url("https://dl.example.com/current.deb"),
            },
            dest: "vendor",
        };
        assert!(!url_names_a_fixed_release(
            &vendor,
            "https://dl.example.com/current.deb"
        ));
    }

    /// A release kept whole unpacks to a tree beside the work files: the
    /// executable stays at its member path, next to the directories it
    /// reads at run time, and the download is gone.
    #[test]
    fn fetch_binary_keeps_a_release_tree_whole() {
        let tmp = tempfile::TempDir::new().unwrap();
        let base = tmp.path().to_string_lossy().into_owned();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join("bin")).unwrap();
        std::fs::create_dir_all(src.join("include/google")).unwrap();
        std::fs::write(src.join("bin/tool"), b"#!/bin/sh\necho tree\n").unwrap();
        std::fs::write(src.join("include/google/a.proto"), b"syntax").unwrap();
        let status = std::process::Command::new("zip")
            .args(["-q", "-r", "../tool.zip", "bin", "include"])
            .current_dir(&src)
            .status()
            .unwrap();
        assert!(status.success());
        let recipe = BinaryRecipe {
            url: "",
            archive: ArchiveKind::Tree {
                packing: Packing::Zip,
                exe: "bin/tool",
            },
            dest: "fake-tree-tool",
        };
        let url = format!("file://{}", tmp.path().join("tool.zip").display());
        let fetched = fetch_binary(&recipe, &url, None, &base, None, false).unwrap();
        let tree = tree_dir(&base, "fake-tree-tool");
        assert_eq!(fetched.payload, format!("{tree}/bin/tool"));
        let meta = std::fs::metadata(&fetched.payload).unwrap();
        assert!(crate::platform::get_mode(&meta) & 0o111 != 0);
        assert_eq!(
            std::fs::read(format!("{tree}/include/google/a.proto")).unwrap(),
            b"syntax"
        );
        assert!(!tmp.path().join("fake-tree-tool.dl").exists());

        // A tarball whose prefix is its top directory, xz-compressed.
        let status = std::process::Command::new("tar")
            .arg("-cJf")
            .arg(tmp.path().join("tool.tar.xz"))
            .arg("--transform=s,^,tool-1.0/,")
            .args(["bin", "include"])
            .current_dir(&src)
            .status()
            .unwrap();
        assert!(status.success());
        let recipe = BinaryRecipe {
            url: "",
            archive: ArchiveKind::Tree {
                packing: Packing::Tar,
                exe: "tool-1.0/bin/tool",
            },
            dest: "fake-tar-tree-tool",
        };
        let url = format!("file://{}", tmp.path().join("tool.tar.xz").display());
        let fetched = fetch_binary(&recipe, &url, None, &base, None, false).unwrap();
        let tree = tree_dir(&base, "fake-tar-tree-tool");
        assert_eq!(fetched.payload, format!("{tree}/tool-1.0/bin/tool"));
        let meta = std::fs::metadata(&fetched.payload).unwrap();
        assert!(crate::platform::get_mode(&meta) & 0o111 != 0);
        assert_eq!(
            std::fs::read(format!("{tree}/tool-1.0/include/google/a.proto")).unwrap(),
            b"syntax"
        );
        assert!(!tmp.path().join("fake-tar-tree-tool.dl").exists());
    }

    /// A tree recipe's `exe` is `<prefix>/bin/<name>`: the prefix becomes
    /// the package's, and its bin/ is what goes on PATH.
    #[test]
    fn tree_recipes_name_an_executable_in_the_prefix_bin() {
        assert_eq!(tree_prefix("bin/protoc"), std::path::Path::new(""));
        assert_eq!(
            tree_prefix("node-v1/bin/node"),
            std::path::Path::new("node-v1")
        );
        for info in all_tools() {
            for method in [&info.project, &info.machine].into_iter().flatten() {
                if method.method != Method::Binary {
                    continue;
                }
                let Some(BinaryRecipe {
                    archive: ArchiveKind::Tree { exe, .. },
                    ..
                }) = binary_recipe(method.package)
                else {
                    continue;
                };
                let parent = std::path::Path::new(exe).parent().unwrap();
                assert!(parent.ends_with("bin"), "{}: {exe}", method.package);
            }
        }
    }

    /// node, lilypond, ffmpeg, protoc and qpdf need the directories beside
    /// their executable, so their release is kept whole and installs only
    /// into a project; a machine install of it is refused rather than half
    /// done.
    #[test]
    fn tree_binaries_install_only_into_a_project() {
        for pkg in ["protoc", "qpdf", "node", "lilypond", "ffmpeg"] {
            assert_eq!(
                InstallMethod::binary(pkg).targets(),
                &[InstallTarget::Project],
                "{pkg}"
            );
            let ctx = InstallCtx {
                verbose: false,
                use_eatmydata: false,
                binary_pins: no_pins(),
                allow_unpinned: false,
            };
            let err = run_binary(pkg, &ctx).unwrap_err();
            assert!(err.to_string().contains("only into a project"), "{err}");
        }
    }

    /// A release binary with no lock entry is not installed unless the
    /// caller said so: the refusal comes before anything is downloaded.
    #[test]
    fn an_unpinned_binary_is_refused() {
        let ctx = InstallCtx {
            verbose: false,
            use_eatmydata: false,
            binary_pins: no_pins(),
            allow_unpinned: false,
        };
        for pkg in ["taplo", "google-chrome-stable"] {
            let err = run_binary(pkg, &ctx).unwrap_err().to_string();
            assert!(
                err.contains("does not pin it") && err.contains("--allow-unpinned"),
                "{pkg}: {err}"
            );
        }
    }
}
