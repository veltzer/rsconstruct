use serde::Deserialize;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

/// A directory that holds no user config, so tests see built-in defaults.
fn no_user_config_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("rsconstruct-tests-no-user-config")
}

/// Set to run the whole suite with `execution_model = "native"`: every
/// test's rsconstruct then reads a user config that turns the sandbox off,
/// instead of none (the default, `sandbox`). A fixture's own
/// `execution_model` still wins. See docs/src/internal/sandbox.md,
/// "Running the tests natively".
const NATIVE_SUITE_ENV: &str = "RSCONSTRUCT_TEST_NATIVE";

/// The user config directory every test's rsconstruct reads: none, or with
/// [`NATIVE_SUITE_ENV`] set, one whose config turns the sandbox off.
fn test_user_config_dir() -> std::path::PathBuf {
    if std::env::var_os(NATIVE_SUITE_ENV).is_none() {
        return no_user_config_dir();
    }
    let dir = std::env::temp_dir().join("rsconstruct-tests-native-user-config");
    let config = dir.join("rsconstruct/config.toml");
    fs::create_dir_all(config.parent().unwrap()).expect("Failed to create native user config dir");
    // Tests run in parallel: write a private file and rename it into place,
    // so a reader never sees a half-written config.
    let tmp = config.with_extension(format!(
        "{}-{:?}.tmp",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::write(&tmp, "[build]\nexecution_model = \"native\"\n")
        .expect("Failed to write native user config");
    fs::rename(&tmp, &config).expect("Failed to move native user config into place");
    dir
}

/// The tool store tests install into, never the developer's own.
fn test_tool_store() -> std::path::PathBuf {
    std::env::temp_dir().join("rsconstruct-tests-tool-store")
}

/// The download cache every test run shares, beside the test tool store.
fn test_download_cache() -> std::path::PathBuf {
    std::env::temp_dir().join("rsconstruct-tests-download-cache")
}

/// Assert that an external tool is available on PATH.
/// Panics if the tool is missing — a missing tool must fail the test,
/// never silently skip it. Only presence is checked (some tools, like
/// pdfunite, have no --version flag); whether the tool actually works
/// is the test body's job.
pub fn require_tool(name: &str) {
    let available = Command::new(name)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok();
    assert!(
        available,
        "required tool '{name}' is not installed — install it; missing tools fail tests, they never skip"
    );
}

/// Build a project holding `files` under `config` and assert that the
/// build fails and that the failure names `named` (the rejected file).
///
/// The counterpart of `test_checker!`'s valid-input tests: a checker that
/// accepted everything would pass those, and fails this.
pub fn assert_checker_rejects(tool: &str, config: &str, files: &[(&str, &str)], named: &str) {
    require_tool(tool);
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let project_path = temp_dir.path();
    fs::write(project_path.join("rsconstruct.toml"), config).expect("write rsconstruct.toml");
    for (name, content) in files {
        fs::write(project_path.join(name), content).expect("write a project file");
    }
    let output = run_rsconstruct_with_env(project_path, &["build"], &[("NO_COLOR", "1")]);
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "the build must fail: {all}");
    assert!(all.contains(named), "the failure must name {named}: {all}");
}

/// A new project whose `src/` is a copy of an engine's fixtures
/// (`src/engines/<engine>/testdata`) and whose `rsconstruct.toml` is
/// `config`, with the fixtures' project-relative names, sorted.
///
/// The corpus of a differential test: the native processor and the tool it
/// replaces are run over these same files and must report the same.
pub fn engine_fixture_project(engine: &str, config: &str) -> (TempDir, Vec<String>) {
    fn copy(from: &Path, to: &Path, name: &str, names: &mut Vec<String>) {
        fs::create_dir_all(to).expect("create a fixture directory");
        for entry in fs::read_dir(from).expect("read the engine's testdata") {
            let path = entry.expect("testdata entry").path();
            let file_name = path.file_name().expect("a fixture has a name");
            let name = format!("{name}/{}", file_name.to_string_lossy());
            if path.is_dir() {
                copy(&path, &to.join(file_name), &name, names);
            } else {
                fs::copy(&path, to.join(file_name)).expect("copy a fixture");
                names.push(name);
            }
        }
    }
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    fs::write(temp_dir.path().join("rsconstruct.toml"), config).expect("write rsconstruct.toml");
    let testdata = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/engines")
        .join(engine)
        .join("testdata");
    let mut names = Vec::new();
    copy(&testdata, &temp_dir.path().join("src"), "src", &mut names);
    names.sort();
    (temp_dir, names)
}

/// Every line the failed products of `rsconstruct --json build -k` report
/// in `project`, sorted: a native checker's findings, one per line.
pub fn failed_product_lines(project: &Path) -> Vec<String> {
    let output = rsconstruct_command(project)
        .args(["--json", "build", "-k"])
        .env("NO_COLOR", "1")
        .output()
        .expect("run rsconstruct");
    let mut lines: Vec<String> = json_lines(&output.stdout)
        .iter()
        .filter(|event| event["event"] == "product_complete" && event["status"] == "failed")
        .flat_map(|event| {
            event["error"]
                .as_str()
                .expect("a failed product has an error")
                .split('\n')
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect();
    lines.sort();
    lines
}

/// Run `tool args` in `project`.
pub fn run_tool(project: &Path, tool: &str, args: &[&str]) -> std::process::Output {
    Command::new(tool)
        .current_dir(project)
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .unwrap_or_else(|e| panic!("run {tool}: {e}"))
}

/// The lines of a tool's output stream.
pub fn output_lines(stream: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stream)
        .split('\n')
        .map(str::to_string)
        .collect()
}

/// A differential test's verdict: the native processor's findings are the
/// tool's, line for line, and there are at least `at_least` of them (a
/// corpus both sides find nothing in would prove nothing).
pub fn assert_same_findings(native: &[String], mut tool: Vec<String>, at_least: usize) {
    tool.sort();
    assert!(
        tool.len() >= at_least,
        "the fixtures have findings: {tool:#?}"
    );
    assert_eq!(
        native, tool,
        "the native processor (left) and the tool (right)"
    );
}

/// Helper to create a test project structure (tera processor only)
pub fn setup_test_project() -> TempDir {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    // Create directories
    fs::create_dir_all(temp_dir.path().join("tera.templates"))
        .expect("Failed to create tera.templates dir");
    fs::create_dir_all(temp_dir.path().join("config")).expect("Failed to create config dir");

    // Only enable the tera processor so config/*.py files aren't picked up by linters.
    // src_dirs is explicit because no processor defaults to scanning anywhere —
    // a bare [processor.generator.tera] matches no files at all.
    fs::write(
        temp_dir.path().join("rsconstruct.toml"),
        "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n",
    )
    .expect("Failed to write rsconstruct.toml");

    temp_dir
}

/// The one place a test builds a command for the rsconstruct binary. Every
/// spawn goes through here so every test is hermetic: it never reads the
/// developer's ~/.config/rsconstruct/config.toml, whose `[build]` keys
/// (`reject_dot_src_dirs = true`, say) would otherwise change what the
/// binary under test accepts. A test that wants a user config sets
/// `XDG_CONFIG_HOME` itself, which overrides this because later `env()` calls win.
///
/// `CI` is removed for the same reason: in CI the binary enforces
/// rsconstruct.lock, which no fixture project carries, so a suite running on
/// a runner would otherwise test different behavior than the same suite run
/// locally. A test about CI behavior sets `CI` itself.
///
/// The tool store is redirected too, so no test installs into (or links
/// from) the developer's own; a test that needs a store sets its own.
pub fn rsconstruct_command(dir: &Path) -> Command {
    let rsconstruct_path = env!("CARGO_BIN_EXE_rsconstruct");
    let mut cmd = Command::new(rsconstruct_path);
    cmd.env("XDG_CONFIG_HOME", test_user_config_dir());
    cmd.env("RSCONSTRUCT_TOOL_STORE", test_tool_store());
    // Downloads made by tests stay out of the user's own cache.
    cmd.env("RSCONSTRUCT_DOWNLOAD_CACHE", test_download_cache());
    cmd.env_remove("CI");
    cmd.current_dir(dir);
    cmd
}

/// Helper to run rsconstruct command in a directory
pub fn run_rsconstruct(dir: &Path, args: &[&str]) -> std::process::Output {
    run_rsconstruct_with_env(dir, args, &[])
}

/// Helper to run rsconstruct command with extra environment variables
pub fn run_rsconstruct_with_env(
    dir: &Path,
    args: &[&str],
    env_vars: &[(&str, &str)],
) -> std::process::Output {
    let mut cmd = rsconstruct_command(dir);
    cmd.args(args);
    for (key, val) in env_vars {
        cmd.env(key, val);
    }
    cmd.output().expect("Failed to execute rsconstruct")
}

/// `rsconstruct --json processor defconfig <pname>`: the processor's default
/// configuration as JSON. Asserts a plugin's defaults (`dep_auto`,
/// `output_depends_on_input_name`, ...) without the tool installed and
/// without a project.
pub fn processor_defconfig(pname: &str) -> serde_json::Value {
    processor_json(&["--json", "processor", "defconfig", pname])
}

/// `rsconstruct --json processor info <pname>`: the plugin's capabilities
/// (`supports_batch`, ...) — the single entry of the list it prints.
pub fn processor_info(pname: &str) -> serde_json::Value {
    let mut entries = processor_json(&["--json", "processor", "info", pname]);
    let entries = entries
        .as_array_mut()
        .expect("processor info prints a list of entries");
    assert_eq!(entries.len(), 1, "one info entry for {pname}");
    entries.remove(0)
}

fn processor_json(args: &[&str]) -> serde_json::Value {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let output = run_rsconstruct_with_env(temp_dir.path(), args, &[("NO_COLOR", "1")]);
    assert!(
        output.status.success(),
        "rsconstruct {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "rsconstruct {} printed invalid JSON: {e}\n{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

/// Create a temp dir with a rsconstruct.toml containing the given config string.
pub fn setup_project_with_config(config: &str) -> TempDir {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    fs::write(temp_dir.path().join("rsconstruct.toml"), config).unwrap();
    temp_dir
}

/// Mark a file executable, so a test can put a script on PATH and have the
/// build actually invoke it. Unconditionally unix (the project targets
/// Linux only — `#[cfg]` forks are forbidden as untestable dead code).
pub fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

/// Write the Cargo.lock for the crate at `crate_dir` with `cargo
/// generate-lockfile`, the way a committed lockfile exists in a real
/// project. The cargo and clippy processors track Cargo.lock as an input,
/// so a fixture without one sees cargo create it on the first build and
/// legitimately rebuilds on the second; tests that assert a skip need the
/// lockfile in place before the first build.
pub fn generate_lockfile(crate_dir: &Path) {
    let status = Command::new("cargo")
        .arg("generate-lockfile")
        .arg("--offline")
        .current_dir(crate_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .status()
        .unwrap_or_else(|e| {
            panic!(
                "running cargo generate-lockfile in {}: {e}",
                crate_dir.display()
            )
        });
    assert!(
        status.success(),
        "cargo generate-lockfile failed in {}",
        crate_dir.display()
    );
}

/// Create a file at the given path, creating parent directories as needed.
pub fn write_file(base: &Path, relative: &str, content: &str) {
    let path = base.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

/// Helper to set up a C project with the cc processor enabled
pub fn setup_cc_project(project_path: &Path) {
    fs::create_dir_all(project_path.join("src")).unwrap();
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.generator.cc_single_file]\nsrc_dirs = [\"src\"]\n[analyzer.icpp]\n",
    )
    .unwrap();
}

// --- JSON output parsing for tests ---

/// Run rsconstruct with --json flag and return parsed build result
pub fn run_rsconstruct_json(dir: &Path, args: &[&str]) -> BuildResult {
    let mut full_args = vec!["--json"];
    full_args.extend(args);
    let output = run_rsconstruct(dir, &full_args);
    BuildResult::parse(&output)
}

/// Run rsconstruct with --json flag and extra environment variables
pub fn run_rsconstruct_json_with_env(
    dir: &Path,
    args: &[&str],
    env_vars: &[(&str, &str)],
) -> BuildResult {
    let mut full_args = vec!["--json"];
    full_args.extend(args);
    let output = run_rsconstruct_with_env(dir, &full_args, env_vars);
    BuildResult::parse(&output)
}

/// Every non-empty line of `stdout` as a JSON value, failing on a line
/// that is not JSON: under `--json` nothing else may be on stdout.
pub fn json_lines(stdout: &[u8]) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"))
        })
        .collect()
}

/// JSON event from rsconstruct --json output
#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum BuildEvent {
    BuildStart {
        total_products: usize,
    },
    ProductComplete {
        product: String,
        processor: String,
        status: String,
    },
    BuildSummary {
        success: usize,
        failed: usize,
        skipped: usize,
        restored: usize,
        duration_ms: u64,
        #[serde(default)]
        errors: Vec<String>,
    },
}

/// Parsed build result from rsconstruct --json output
#[derive(Debug, Default)]
pub struct BuildResult {
    pub exit_success: bool,
    pub total_products: usize,
    pub success: usize,
    pub failed: usize,
    pub skipped: usize,
    pub restored: usize,
    pub duration_ms: u64,
    pub errors: Vec<String>,
    pub products: Vec<ProductResult>,
}

/// Individual product result
#[derive(Debug, Clone)]
pub struct ProductResult {
    pub product: String,
    pub processor: String,
    pub status: String,
}

impl BuildResult {
    /// Parse rsconstruct --json output into structured `BuildResult`
    pub fn parse(output: &std::process::Output) -> Self {
        let mut result = Self {
            exit_success: output.status.success(),
            ..Default::default()
        };

        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(event) = serde_json::from_str::<BuildEvent>(line) {
                match event {
                    BuildEvent::BuildStart { total_products } => {
                        result.total_products = total_products;
                    }
                    BuildEvent::ProductComplete {
                        product,
                        processor,
                        status,
                    } => {
                        result.products.push(ProductResult {
                            product,
                            processor,
                            status,
                        });
                    }
                    BuildEvent::BuildSummary {
                        success,
                        failed,
                        skipped,
                        restored,
                        duration_ms,
                        errors,
                    } => {
                        result.success = success;
                        result.failed = failed;
                        result.skipped = skipped;
                        result.restored = restored;
                        result.duration_ms = duration_ms;
                        result.errors = errors;
                    }
                }
            }
        }
        result
    }

    /// Count products with a specific status
    pub fn count_status(&self, status: &str) -> usize {
        self.products.iter().filter(|p| p.status == status).count()
    }

    /// Check if a product with given name was processed with given status
    pub fn has_product(&self, name: &str, status: &str) -> bool {
        self.products
            .iter()
            .any(|p| p.product.contains(name) && p.status == status)
    }
}

/// Generate standard checker processor tests: valid file + incremental skip.
///
/// Usage:
/// ```ignore
/// test_checker!(eslint, tool: "eslint", processor: "eslint",
///     files: [(".eslintrc.json", "{}\n"), ("test.js", "var x = 1;\n")]);
/// ```
///
/// For build tools that don't have simple files to test, use `no_project`:
/// ```ignore
/// test_checker!(cmake, tool: "cmake", processor: "cmake", no_project);
/// ```
macro_rules! test_checker {
    // Full test: valid file + incremental skip
    ($mod_name:ident, tool: $tool:expr, processor: $proc:expr,
     files: [ $( ($fname:expr, $content:expr) ),+ $(,)? ]) => {
        pastey::paste! {
            #[test]
            fn [<$mod_name _valid>]() {
                crate::common::require_tool($tool);

                let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
                let project_path = temp_dir.path();

                std::fs::write(
                    project_path.join("rsconstruct.toml"),
                    format!("[{}]\nsrc_dirs = [\".\"]\n", $proc),
                ).unwrap();

                $( std::fs::write(project_path.join($fname), $content).unwrap(); )+

                let output = crate::common::run_rsconstruct_with_env(
                    project_path, &["build", "-v"], &[("NO_COLOR", "1")]);
                assert!(
                    output.status.success(),
                    "Build should succeed: stdout={}, stderr={}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }

            #[test]
            fn [<$mod_name _incremental_skip>]() {
                crate::common::require_tool($tool);

                let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
                let project_path = temp_dir.path();

                std::fs::write(
                    project_path.join("rsconstruct.toml"),
                    format!("[{}]\nsrc_dirs = [\".\"]\n", $proc),
                ).unwrap();

                $( std::fs::write(project_path.join($fname), $content).unwrap(); )+

                let output1 = crate::common::run_rsconstruct_with_env(
                    project_path, &["build"], &[("NO_COLOR", "1")]);
                assert!(output1.status.success());

                let output2 = crate::common::run_rsconstruct_with_env(
                    project_path, &["build", "--verbose"], &[("NO_COLOR", "1")]);
                assert!(output2.status.success());
                let stdout2 = String::from_utf8_lossy(&output2.stdout);
                assert!(
                    stdout2.contains(&format!("[{}] Skipping (unchanged):", $proc)),
                    "Second build should skip: {}", stdout2
                );
            }
        }
    };

    // No-project test: just verify the processor works with no matching files
    ($mod_name:ident, tool: $tool:expr, processor: $proc:expr, no_project) => {
        pastey::paste! {
            #[test]
            fn [<$mod_name _no_project_discovered>]() {
                crate::common::require_tool($tool);

                let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
                let project_path = temp_dir.path();

                std::fs::write(
                    project_path.join("rsconstruct.toml"),
                    format!("[{}]\nsrc_dirs = [\".\"]\n", $proc),
                ).unwrap();

                let output = crate::common::run_rsconstruct_with_env(
                    project_path, &["build", "-v"], &[("NO_COLOR", "1")]);
                assert!(
                    output.status.success(),
                    "Build should succeed with no files: stdout={}, stderr={}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    };

    // Custom config test: with extra TOML config
    ($mod_name:ident, tool: $tool:expr, processor: $proc:expr,
     config: $config:expr,
     files: [ $( ($fname:expr, $content:expr) ),+ $(,)? ]) => {
        pastey::paste! {
            #[test]
            fn [<$mod_name _valid>]() {
                crate::common::require_tool($tool);

                let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
                let project_path = temp_dir.path();

                std::fs::write(project_path.join("rsconstruct.toml"), $config).unwrap();

                $( std::fs::write(project_path.join($fname), $content).unwrap(); )+

                let output = crate::common::run_rsconstruct_with_env(
                    project_path, &["build", "-v"], &[("NO_COLOR", "1")]);
                assert!(
                    output.status.success(),
                    "Build should succeed: stdout={}, stderr={}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }

            #[test]
            fn [<$mod_name _incremental_skip>]() {
                crate::common::require_tool($tool);

                let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
                let project_path = temp_dir.path();

                std::fs::write(project_path.join("rsconstruct.toml"), $config).unwrap();

                $( std::fs::write(project_path.join($fname), $content).unwrap(); )+

                let output1 = crate::common::run_rsconstruct_with_env(
                    project_path, &["build"], &[("NO_COLOR", "1")]);
                assert!(output1.status.success());

                let output2 = crate::common::run_rsconstruct_with_env(
                    project_path, &["build", "--verbose"], &[("NO_COLOR", "1")]);
                assert!(output2.status.success());
                let stdout2 = String::from_utf8_lossy(&output2.stdout);
                assert!(
                    stdout2.contains(&format!("[{}] Skipping (unchanged):", $proc)),
                    "Second build should skip: {}", stdout2
                );
            }
        }
    };
}
