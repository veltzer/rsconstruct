use crate::common::run_rsconstruct_with_env;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const CONFIG: &str = "[processor.checker.iluacheck]\nsrc_dirs = [\"src\"]\n";

fn setup_project(config: &str, files: &[(&str, &str)]) -> TempDir {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    fs::write(temp_dir.path().join("rsconstruct.toml"), config)
        .expect("Failed to write rsconstruct.toml");
    for (name, content) in files {
        let path = temp_dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).expect("Failed to create dir");
        fs::write(&path, content).expect("Failed to write source file");
    }
    temp_dir
}

fn build(project_path: &Path) -> std::process::Output {
    run_rsconstruct_with_env(project_path, &["build"], &[("NO_COLOR", "1")])
}

fn combined_output(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_passes(output: &std::process::Output, what: &str) {
    assert!(
        output.status.success(),
        "{what} must pass: {}",
        combined_output(output)
    );
}

fn assert_fails_with(output: &std::process::Output, what: &str, needle: &str) {
    assert!(!output.status.success(), "{what} must fail");
    let text = combined_output(output);
    assert!(
        text.contains(needle),
        "{what}: {needle:?} not reported: {text}"
    );
}

/// Thousands of nested parentheses recurse deep in the Lua parser. On the
/// default 2 MiB thread stack that overflowed and aborted the whole process
/// with SIGABRT; build workers now run on `[build] worker_stack_mib`, so the
/// file is checked like any other and the real finding is reported.
#[test]
fn iluacheck_survives_deeply_nested_input() {
    let depth = 20_000;
    let source = format!(
        "local x = {}1{}\nreturn x\n",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let temp_dir = setup_project(CONFIG, &[("src/deep.lua", &source)]);
    let output = build(temp_dir.path());
    assert!(
        output.status.code().is_some(),
        "the build must exit, not die on a signal: {}",
        combined_output(&output)
    );
    assert_fails_with(&output, "a 40k-character line", "(W631) line is too long");
}

#[test]
fn iluacheck_clean_file_passes() {
    let temp_dir = setup_project(CONFIG, &[("src/ok.lua", "local x = 1\nprint(x)\n")]);
    assert_passes(&build(temp_dir.path()), "a clean Lua file");
}

#[test]
fn iluacheck_reports_in_luacheck_format() {
    let source = "local x = 1\ny = 2\nprint(z.w)\n";
    let temp_dir = setup_project(CONFIG, &[("src/bad.lua", source)]);
    let output = build(temp_dir.path());
    assert_fails_with(
        &output,
        "an unused local",
        "src/bad.lua:1:7: (W211) unused variable 'x'",
    );
    assert_fails_with(
        &output,
        "a global assignment",
        "src/bad.lua:2:1: (W111) setting non-standard global variable 'y'",
    );
    assert_fails_with(
        &output,
        "an undefined global",
        "src/bad.lua:3:7: (W113) accessing undefined variable 'z'",
    );
}

/// With `allow_defined_top`, a global set at the top of one file is
/// defined for every file checked together, as in one luacheck run.
#[test]
fn iluacheck_implicit_globals_span_files() {
    let config = "[processor.checker.iluacheck]\nsrc_dirs = [\"src\"]\nallow_defined_top = true\n";
    let temp_dir = setup_project(
        config,
        &[
            ("src/a.lua", "SHARED = {}\n"),
            ("src/b.lua", "print(SHARED)\n"),
        ],
    );
    assert_passes(&build(temp_dir.path()), "a global defined in another file");
}

#[test]
fn iluacheck_reads_luacheckrc() {
    let temp_dir = setup_project(
        CONFIG,
        &[
            ("src/vimrc.lua", "vim.opt.number = true\n"),
            (".luacheckrc", "files[\"src\"] = {globals = {\"vim\"}}\n"),
        ],
    );
    assert_passes(
        &build(temp_dir.path()),
        "a global the configuration declares",
    );
}

#[test]
fn iluacheck_rejects_an_invalid_configuration() {
    let temp_dir = setup_project(
        CONFIG,
        &[
            ("src/a.lua", "print(1)\n"),
            (".luacheckrc", "std = \"nope\"\n"),
        ],
    );
    assert_fails_with(
        &build(temp_dir.path()),
        "an unknown std",
        "in config loaded from .luacheckrc: invalid value of option 'std': unknown std 'nope'",
    );
}

#[test]
fn iluacheck_honours_inline_options() {
    let temp_dir = setup_project(
        CONFIG,
        &[(
            "src/a.lua",
            "-- luacheck: globals FOO\nFOO = 1\nlocal unused = 1 -- luacheck: ignore\n",
        )],
    );
    assert_passes(&build(temp_dir.path()), "findings silenced inline");
}

const CONFIG_FILE_CONFIG: &str =
    "[processor.checker.iluacheck]\nsrc_dirs = [\"src\"]\nconfig_file = \"conf/luacheckrc.lua\"\n";

/// A `config_file` other than `.luacheckrc` is an input of the product:
/// editing it re-checks files that passed, without a `dep_inputs` entry
/// naming it.
#[test]
fn iluacheck_config_file_edit_rechecks() {
    let temp_dir = setup_project(
        CONFIG_FILE_CONFIG,
        &[
            ("conf/luacheckrc.lua", "globals = {\"vim\"}\n"),
            ("src/a.lua", "vim = 1\n"),
        ],
    );
    assert_passes(
        &build(temp_dir.path()),
        "a global the named config declares",
    );
    fs::write(
        temp_dir.path().join("conf/luacheckrc.lua"),
        "globals = {}\n",
    )
    .unwrap();
    assert_fails_with(
        &build(temp_dir.path()),
        "the same file once the config declares no globals",
        "src/a.lua:1:1: (W111) setting non-standard global variable 'vim'",
    );
}

/// A `config_file` that does not exist fails the build naming it, as
/// `luacheck --config` does; only the default `.luacheckrc` may be absent.
#[test]
fn iluacheck_missing_config_file_fails() {
    let temp_dir = setup_project(
        CONFIG_FILE_CONFIG,
        &[("src/a.lua", "local x = 1\nreturn x\n")],
    );
    assert_fails_with(
        &build(temp_dir.path()),
        "a missing configuration file",
        "iluacheck config_file not found: conf/luacheckrc.lua",
    );
}

/// The processor reports what `luacheck --codes` prints for the engine's
/// fixtures (`src/engines/luacheck/testdata`): the same warnings and
/// errors at the same positions. luacheck is given every file in one run,
/// as the processor checks them: a global one file sets is defined for
/// the others.
#[test]
fn iluacheck_matches_luacheck() {
    crate::common::require_tool("luacheck");
    let (project, files) = crate::common::engine_fixture_project(
        "luacheck",
        "[processor.checker.iluacheck]\nsrc_dirs = [\"src\"]\n",
    );
    let mut args = vec!["--no-color", "--codes", "--formatter", "plain"];
    args.extend(files.iter().map(String::as_str));
    let out = crate::common::run_tool(project.path(), "luacheck", &args);
    let expected: Vec<String> = crate::common::output_lines(&out.stdout)
        .into_iter()
        .filter(|l| l.starts_with("src/"))
        .collect();
    let native = crate::common::failed_product_lines(project.path());
    crate::common::assert_same_findings(&native, expected, 15);
}
