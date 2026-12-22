//! Incremental-build correctness: what a build caches, under which key, and
//! when a product's inputs are known.

use crate::common::{make_executable, run_rsconstruct_json_with_env};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Write `body` as an executable `/bin/sh` script `toolbin/<name>`.
fn write_tool(project: &Path, name: &str, body: &str) {
    let bin_dir = project.join("toolbin");
    fs::create_dir_all(&bin_dir).unwrap();
    let tool = bin_dir.join(name);
    fs::write(&tool, format!("#!/bin/sh\n{body}")).unwrap();
    make_executable(&tool);
}

/// Build with `toolbin/` first on PATH, as JSON.
fn build(project: &Path) -> crate::common::BuildResult {
    build_with(project, &[])
}

/// `build` plus `extra` arguments, with `toolbin/` first on PATH, as JSON.
fn build_with(project: &Path, extra: &[&str]) -> crate::common::BuildResult {
    let path_env = format!(
        "{}:{}",
        project.join("toolbin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut args = vec!["build"];
    args.extend_from_slice(extra);
    run_rsconstruct_json_with_env(project, &args, &[("NO_COLOR", "1"), ("PATH", &path_env)])
}

/// A two-step chain: `first` keeps only the first line of `src/a.src` (and
/// fails on an input containing `FAIL`), `second` copies its output.
fn first_line_chain() -> TempDir {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    write_tool(
        project,
        "first_line",
        "grep -q FAIL \"$1\" && { echo 'FAIL in input' >&2; exit 1; }\nhead -n 1 \"$1\" > \"$2\"\n",
    );
    write_tool(project, "copy", "cp \"$1\" \"$2\"\n");
    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[processor.generator.generic.first]
command = "first_line"
output_dir = "mid"
output_extension = "mid"
batch = false
src_extensions = [".src"]
src_dirs = ["src"]

[processor.generator.generic.second]
command = "copy"
output_dir = "out/second"
output_extension = "out"
batch = false
src_extensions = [".mid"]
src_dirs = ["mid"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/a.src"), "title\n").unwrap();
    temp_dir
}

fn status_of<'a>(result: &'a crate::common::BuildResult, processor: &str) -> Option<&'a str> {
    result
        .products
        .iter()
        .find(|p| p.processor == processor)
        .map(|p| p.status.as_str())
}

/// Unchanged-output pruning: when a product rebuilds to identical bytes,
/// the products reading it are skipped, outputs untouched — not re-run, and
/// not restored from the cache either. (Their outputs used to be deleted
/// before the run because a dependency was predicted to change, so they
/// ended as a restore.)
#[test]
fn rebuilding_to_identical_bytes_skips_the_dependents() {
    let temp_dir = first_line_chain();
    let project = temp_dir.path();

    let first = build(project);
    assert!(first.exit_success, "{:?}", first.errors);
    assert_eq!(first.success, 2);

    // The first line is unchanged, so `first` writes the same bytes.
    fs::write(project.join("src/a.src"), "title\nmore\n").unwrap();
    let second = build(project);
    assert!(second.exit_success, "{:?}", second.errors);
    assert_eq!(
        status_of(&second, "processor.generator.generic.first"),
        Some("success")
    );
    assert_eq!(
        status_of(&second, "processor.generator.generic.second"),
        Some("skipped"),
        "an unchanged dependency must not rerun or restore its consumer: {second:?}"
    );
    assert_eq!(second.restored, 0, "{second:?}");
}

/// When a product fails, what depends on it never runs, and keeps its
/// output: a failure must not cost the products it blocked their files.
/// The build is red, and the next build rebuilds them. Checked for both a
/// build that stops at the failure and one that keeps going.
#[test]
fn a_failed_dependency_keeps_the_downstream_output() {
    for keep_going in [false, true] {
        let temp_dir = first_line_chain();
        let project = temp_dir.path();
        let downstream = project.join("out/second/a.out");

        let first = build(project);
        assert!(first.exit_success, "{:?}", first.errors);
        assert!(downstream.exists());

        fs::write(project.join("src/a.src"), "FAIL\n").unwrap();
        let args: &[&str] = if keep_going { &["--keep-going"] } else { &[] };
        let second = build_with(project, args);
        assert!(!second.exit_success, "the first step must fail");
        // One product failed; the one it blocked did not fail and has no
        // error of its own. Keeping going used to count it as a second
        // failure, against a list of one error.
        assert_eq!(second.failed, 1, "keep_going = {keep_going}: {second:?}");
        assert_eq!(second.errors.len(), 1, "keep_going = {keep_going}");
        assert!(
            downstream.exists(),
            "keep_going = {keep_going}: the blocked downstream output must be kept"
        );

        // Fixed, the chain rebuilds: the kept output is not mistaken for
        // a current one.
        fs::write(project.join("src/a.src"), "fixed\n").unwrap();
        let third = build_with(project, args);
        assert!(third.exit_success, "{:?}", third.errors);
        assert_eq!(
            status_of(&third, "processor.generator.generic.second"),
            Some("success"),
            "keep_going = {keep_going}: {third:?}"
        );
    }
}

/// A source that one product generates and an analyzer scans is analyzed
/// after its producer runs, not only at graph time.
///
/// `gen/doc.md` is generated, and the markdown analyzer finds that it
/// references `img/pic.png` — itself generated, two steps down another
/// chain. On a clean checkout `doc.md` does not exist when the graph is
/// built, so its reference is only discovered mid-build. The page product
/// must then (1) wait for `img/pic.png`, which it reads (the `needpic` tool
/// fails without it), and (2) be cached under a key that includes the
/// picture, so the very next build finds everything up to date.
#[test]
fn generated_source_is_analyzed_before_its_consumer_runs() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();

    write_tool(
        project,
        "mkdoc",
        "{ cat \"$1\"; echo; echo '![p](img/pic.png)'; } > \"$2\"\n",
    );
    write_tool(project, "copy", "cp \"$1\" \"$2\"\n");
    write_tool(
        project,
        "needpic",
        "test -f img/pic.png || { echo 'img/pic.png missing' >&2; exit 1; }\ncp \"$1\" \"$2\"\n",
    );

    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[analyzer.markdown]

[processor.generator.generic.doc]
command = "mkdoc"
output_dir = "gen"
output_extension = "md"
batch = false
src_extensions = [".txt"]
src_dirs = ["src"]

[processor.generator.generic.stage]
command = "copy"
output_dir = "stage"
output_extension = "mid"
batch = false
src_extensions = [".raw"]
src_dirs = ["raw"]

[processor.generator.generic.pic]
command = "copy"
output_dir = "img"
output_extension = "png"
batch = false
src_extensions = [".mid"]
src_dirs = ["stage"]

[processor.generator.generic.page]
command = "needpic"
output_dir = "out/page"
output_extension = "html"
batch = false
src_extensions = [".md"]
src_dirs = ["gen"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::create_dir_all(project.join("raw")).unwrap();
    fs::write(project.join("src/doc.txt"), "# Doc\n").unwrap();
    fs::write(project.join("raw/pic.raw"), "pixels v1\n").unwrap();
    // The markdown analyzer only activates when the tree has a .md file.
    fs::write(project.join("README.md"), "# readme\n").unwrap();

    let first = build(project);
    assert!(
        first.exit_success,
        "clean build must order the page after the picture it references: {:?}",
        first.errors
    );
    assert_eq!(first.success, 4, "all four products build: {first:?}");

    let second = build(project);
    assert!(second.exit_success, "{:?}", second.errors);
    assert_eq!(
        second.success, 0,
        "the page was cached under its full input set, so nothing reruns: {second:?}"
    );

    // The picture is a real input of the page now.
    fs::write(project.join("raw/pic.raw"), "pixels v2\n").unwrap();
    let third = build(project);
    assert!(third.exit_success, "{:?}", third.errors);
    let status_of = |processor: &str| {
        third
            .products
            .iter()
            .find(|p| p.processor == processor)
            .map(|p| p.status.as_str())
    };
    assert_eq!(
        status_of("processor.generator.generic.page"),
        Some("success"),
        "a changed picture must rebuild the page: {third:?}"
    );
    assert_eq!(
        status_of("processor.generator.generic.doc"),
        Some("skipped"),
        "the document itself did not change: {third:?}"
    );
}

/// Build a project whose `use` product loads `need`, a file the `make`
/// product generates and which does not exist before the first build, then
/// check the analyzer ordered `use` after `make`, cached it under its full
/// input set, and rebuilds it when the generated file changes.
fn assert_generated_reference_resolves(project: &Path, maker_input: &str, need: &str) {
    let first = build(project);
    assert!(
        first.exit_success,
        "clean build must order the consumer after the file it loads: {:?}",
        first.errors
    );
    assert_eq!(first.success, 2, "both products build: {first:?}");

    let second = build(project);
    assert!(second.exit_success, "{:?}", second.errors);
    assert_eq!(
        second.success, 0,
        "the consumer was cached under its full input set: {second:?}"
    );

    fs::write(project.join(maker_input), "v2\n").unwrap();
    let third = build(project);
    assert!(third.exit_success, "{:?}", third.errors);
    let status_of = |processor: &str| {
        third
            .products
            .iter()
            .find(|p| p.processor == processor)
            .map(|p| p.status.as_str())
    };
    assert_eq!(
        status_of("processor.generator.generic.use"),
        Some("success"),
        "a changed {need} must rebuild its consumer: {third:?}"
    );
}

/// Build a generator whose output names its input, rename the input
/// without changing its content, and build again. Returns the second
/// build and the renamed output's text.
fn rename_with_name_in_output(name_in_key: Option<bool>) -> (crate::common::BuildResult, String) {
    let name_in_key = name_in_key
        .map(|on| format!("output_depends_on_input_name = {on}\n"))
        .unwrap_or_default();
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    write_tool(
        project,
        "stamp",
        "{ echo \"generated from $1\"; cat \"$1\"; } > \"$2\"\n",
    );
    fs::write(
        project.join("rsconstruct.toml"),
        format!(
            r#"[build]
hash_tool_versions = false

[processor.generator.generic.stamp]
command = "stamp"
output_dir = "out/stamp"
output_extension = "txt"
batch = false
src_extensions = [".src"]
src_dirs = ["src"]
{name_in_key}"#
        ),
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/a.src"), "same content\n").unwrap();

    let first = build(project);
    assert!(first.exit_success, "{:?}", first.errors);
    assert_eq!(first.success, 1, "{first:?}");
    let unchanged = build(project);
    assert_eq!(
        unchanged.success + unchanged.restored,
        0,
        "an unchanged input is skipped either way: {unchanged:?}"
    );

    fs::rename(project.join("src/a.src"), project.join("src/b.src")).unwrap();
    let renamed = build(project);
    assert!(renamed.exit_success, "{:?}", renamed.errors);
    let text = fs::read_to_string(project.join("out/stamp/b.txt")).unwrap();
    (renamed, text)
}

/// With `output_depends_on_input_name` off the cache key is path-free: a
/// renamed input with the same content restores the cached output, even
/// one that names the old file.
#[test]
fn renamed_input_restores_by_default() {
    let (renamed, text) = rename_with_name_in_output(Some(false));
    assert_eq!(renamed.restored, 1, "{renamed:?}");
    assert!(
        text.contains("generated from src/a.src"),
        "the restored output still names the old file: {text}"
    );
}

/// `output_depends_on_input_name` puts the input paths in the cache key, so
/// the renamed input is rebuilt and its output names the new file.
#[test]
fn output_depends_on_input_name_rebuilds_renamed_input() {
    let (renamed, text) = rename_with_name_in_output(Some(true));
    assert_eq!(renamed.success, 1, "rebuilt, not restored: {renamed:?}");
    assert_eq!(renamed.restored, 0, "{renamed:?}");
    assert!(
        text.contains("generated from src/b.src"),
        "the output names the renamed file: {text}"
    );
}

/// `processor.generator.generic` keys by input path unless told otherwise:
/// its command is handed the paths and may write them into the output, as
/// this one does. A stanza that says nothing rebuilds a renamed input
/// instead of restoring output that names the old file.
#[test]
fn generic_generator_rebuilds_renamed_input_by_default() {
    let (renamed, text) = rename_with_name_in_output(None);
    assert_eq!(renamed.success, 1, "rebuilt, not restored: {renamed:?}");
    assert_eq!(renamed.restored, 0, "{renamed:?}");
    assert!(
        text.contains("generated from src/b.src"),
        "the output names the renamed file: {text}"
    );
}

/// An output whose product is gone is not a source. `second` scans `mid/`,
/// where `first` writes; after `src/a.src` is renamed, `mid/a.mid` is still
/// on disk but nothing produces it. The build must not hand it to `second`
/// (which used to build `out/second/a.out` from it once more), and removes
/// both files of the old name in that one build.
#[test]
fn output_of_a_renamed_source_is_not_discovered_as_a_source() {
    let temp_dir = first_line_chain();
    let project = temp_dir.path();
    let first = build(project);
    assert!(first.exit_success, "{:?}", first.errors);
    assert!(project.join("out/second/a.out").exists());

    fs::rename(project.join("src/a.src"), project.join("src/b.src")).unwrap();
    let renamed = build(project);
    assert!(renamed.exit_success, "{:?}", renamed.errors);
    assert_eq!(
        renamed.total_products, 2,
        "one product per step, none from the stale mid/a.mid: {renamed:?}"
    );
    assert!(project.join("out/second/b.out").exists());
    assert!(!project.join("mid/a.mid").exists());
    assert!(
        !project.join("out/second/a.out").exists(),
        "the old name's outputs are all removed by this build"
    );
}

/// A file the last build wrote and that was edited by hand since is a
/// source: it is not hidden from discovery with the untouched outputs.
#[test]
fn output_edited_by_hand_stays_a_source() {
    let temp_dir = first_line_chain();
    let project = temp_dir.path();
    let first = build(project);
    assert!(first.exit_success, "{:?}", first.errors);

    fs::remove_file(project.join("src/a.src")).unwrap();
    fs::write(project.join("mid/a.mid"), "written by hand\n").unwrap();
    let edited = build(project);
    assert!(edited.exit_success, "{:?}", edited.errors);
    assert_eq!(
        fs::read_to_string(project.join("out/second/a.out")).unwrap(),
        "written by hand\n",
        "second builds from the hand-written mid/a.mid: {edited:?}"
    );
}

/// The sass analyzer resolves a `@use` of a partial another product
/// generates, through the declared outputs in the file index.
#[test]
fn sass_use_of_generated_partial_is_a_dependency() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();

    write_tool(project, "copy", "cp \"$1\" \"$2\"\n");
    write_tool(
        project,
        "needpartial",
        "test -f partials/_colors.scss || { echo 'partials/_colors.scss missing' >&2; exit 1; }\ncp \"$1\" \"$2\"\n",
    );
    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[analyzer.sass]
load_paths = ["partials"]

[processor.generator.generic.make]
command = "copy"
output_dir = "partials"
output_extension = "scss"
batch = false
src_extensions = [".pal"]
src_dirs = ["pal"]

[processor.generator.generic.use]
command = "needpartial"
output_dir = "out/css"
output_extension = "css"
batch = false
src_extensions = [".scss"]
src_dirs = ["styles"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("pal")).unwrap();
    fs::create_dir_all(project.join("styles")).unwrap();
    fs::write(project.join("pal/_colors.pal"), "v1\n").unwrap();
    fs::write(project.join("styles/main.scss"), "@use \"colors\";\n").unwrap();

    assert_generated_reference_resolves(project, "pal/_colors.pal", "partial");
}

/// The tera analyzer resolves an `{% include %}` of a template another
/// product generates, through the declared outputs in the file index.
#[test]
fn tera_include_of_generated_template_is_a_dependency() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();

    write_tool(project, "copy", "cp \"$1\" \"$2\"\n");
    write_tool(
        project,
        "needpart",
        "test -f gen/part.tera || { echo 'gen/part.tera missing' >&2; exit 1; }\ncp \"$1\" \"$2\"\n",
    );
    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[analyzer.tera]

[processor.generator.generic.make]
command = "copy"
output_dir = "gen"
output_extension = "tera"
batch = false
src_extensions = [".part"]
src_dirs = ["parts"]

[processor.generator.generic.use]
command = "needpart"
output_dir = "out/pages"
output_extension = "html"
batch = false
src_extensions = [".tera"]
src_dirs = ["pages"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("parts")).unwrap();
    fs::create_dir_all(project.join("pages")).unwrap();
    fs::write(project.join("parts/part.part"), "v1\n").unwrap();
    fs::write(
        project.join("pages/index.tera"),
        "{% include \"gen/part.tera\" %}\n",
    )
    .unwrap();

    assert_generated_reference_resolves(project, "parts/part.part", "template");
}

/// A product whose `dep_inputs` glob matches its own output does not depend
/// on that output. Otherwise the output joins the inputs once it exists, and
/// the second build sees a different key than the first and reruns.
#[test]
fn own_output_matched_by_dep_inputs_is_not_an_input() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();

    write_tool(project, "copy", "cp \"$1\" \"$2\"\n");
    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[processor.generator.generic]
command = "copy"
output_dir = "out/g"
output_extension = "txt"
batch = false
src_extensions = [".src"]
src_dirs = ["src"]
dep_inputs = ["out/g/*.txt"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/a.src"), "a\n").unwrap();

    let first = build(project);
    assert!(first.exit_success, "{:?}", first.errors);
    assert_eq!(first.success, 1);

    let second = build(project);
    assert!(second.exit_success, "{:?}", second.errors);
    assert_eq!(
        second.success, 0,
        "the product's own output must not make its key unstable: {second:?}"
    );
    assert_eq!(second.skipped, 1, "{second:?}");
}

/// An input rewritten with its mtime restored (`cp -p`, `tar x`,
/// `rsync -a`) must still rebuild. The mtime cache used to trust a
/// matching mtime and serve the old checksum, so the build skipped with an
/// output made from the old content.
#[test]
fn input_rewritten_with_mtime_restored_rebuilds() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();

    write_tool(project, "copy", "cp \"$1\" \"$2\"\n");
    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[processor.generator.generic]
command = "copy"
output_dir = "out/g"
output_extension = "txt"
batch = false
src_extensions = [".src"]
src_dirs = ["src"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    let input = project.join("src/a.src");
    fs::write(&input, "aaaa\n").unwrap();
    let old_mtime = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let set_old_mtime = || {
        fs::File::options()
            .write(true)
            .open(&input)
            .unwrap()
            .set_modified(old_mtime)
            .unwrap();
    };
    set_old_mtime();
    // Files changed within the last two seconds (by mtime or ctime) are
    // never stored in the mtime cache; wait so the first build stores one.
    std::thread::sleep(std::time::Duration::from_millis(2_500));

    let first = build(project);
    assert!(first.exit_success, "{:?}", first.errors);
    assert_eq!(first.success, 1);

    // Same length, different bytes, mtime put back.
    fs::write(&input, "bbbb\n").unwrap();
    set_old_mtime();

    let second = build(project);
    assert!(second.exit_success, "{:?}", second.errors);
    assert_eq!(
        second.success, 1,
        "rewritten content must rebuild despite the restored mtime: {second:?}"
    );
    assert_eq!(
        fs::read_to_string(project.join("out/g/a.txt")).unwrap(),
        "bbbb\n"
    );
}

/// A project whose one generator copies its input and then edits it,
/// standing in for a user saving the file while the build runs. Native:
/// the tool itself does the editing here, and a sandboxed tool that writes
/// its input fails, rightly; a real user's edit comes from outside the
/// sandbox. `build_extra` is appended to the `[build]` section.
fn setup_input_edited_while_running(project: &Path, build_extra: &str) {
    write_tool(
        project,
        "copy_then_touch",
        "cp \"$1\" \"$2\"\necho edited >> \"$1\"\n",
    );
    fs::write(
        project.join("rsconstruct.toml"),
        format!(
            r#"[build]
hash_tool_versions = false
execution_model = "native"
{build_extra}

[processor.generator.generic]
command = "copy_then_touch"
output_dir = "out/g"
output_extension = "txt"
batch = false
src_extensions = [".src"]
src_dirs = ["src"]
"#
        ),
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/a.src"), "a\n").unwrap();
}

/// By default (`[build] inputs_changed_during_run = "error"`), a product
/// whose input changed while its tool ran fails, and since its outputs were
/// not cached, the next build runs it again.
#[test]
fn input_edited_while_running_fails_by_default() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    setup_input_edited_while_running(project, "");

    let first = build(project);
    assert!(!first.exit_success, "{first:?}");
    assert_eq!(first.failed, 1, "{first:?}");
    assert!(
        first
            .errors
            .iter()
            .any(|e| e.contains("inputs changed while it ran")),
        "{:?}",
        first.errors
    );

    let second = build(project);
    assert_eq!(
        second.failed, 1,
        "a product whose outputs were not cached must run again: {second:?}"
    );
}

/// Outputs are cached under the inputs the tool started on. When an input
/// changes while the tool runs, the outputs match neither version: they are
/// not cached, and the next build runs the product again. (Caching them
/// under the edited content, as keying by a post-run checksum did, makes
/// the next build skip with outputs built from the old content.) With
/// `inputs_changed_during_run = "warn"` the product counts as built.
#[test]
fn input_edited_while_running_is_not_cached() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    setup_input_edited_while_running(project, "inputs_changed_during_run = \"warn\"");

    let first = build(project);
    assert!(first.exit_success, "{:?}", first.errors);
    assert_eq!(first.success, 1);

    let second = build(project);
    assert!(second.exit_success, "{:?}", second.errors);
    assert_eq!(
        second.success, 1,
        "outputs built from content that was edited mid-run must not be reused: {second:?}"
    );
}

/// Two independent products that fail at the same time, without
/// `--keep-going`. Both are running when the first failure lands, so both
/// fail; both failures must be reported, each once, each with its
/// `[processor] product:` prefix — the build used to return the first
/// error only and lose the other. The JSON summary lists both and counts
/// both.
#[test]
fn concurrent_failures_are_all_reported_without_keep_going() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    // The sleep keeps both tools running until both have started, so
    // neither is skipped because the other already failed.
    write_tool(
        project,
        "failslow",
        "sleep 1\necho \"tool failed on $*\" >&2\nexit 1\n",
    );
    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[processor.explicit.generic.one]
command = "failslow"
inputs = ["src/a.txt"]
output_files = ["out/a.out"]

[processor.explicit.generic.two]
command = "failslow"
inputs = ["src/b.txt"]
output_files = ["out/b.out"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/a.txt"), "a\n").unwrap();
    fs::write(project.join("src/b.txt"), "b\n").unwrap();

    let prefixes = [
        "[processor.explicit.generic.one] ",
        "[processor.explicit.generic.two] ",
    ];

    let result = build_with(project, &["-j", "2"]);
    assert!(!result.exit_success);
    assert_eq!(result.failed, 2, "{result:?}");
    assert_eq!(result.errors.len(), 2, "{result:?}");
    for prefix in prefixes {
        assert_eq!(
            result
                .errors
                .iter()
                .filter(|e| e.starts_with(prefix))
                .count(),
            1,
            "one summary error per failed product: {:?}",
            result.errors
        );
    }

    let path_env = format!(
        "{}:{}",
        project.join("toolbin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = crate::common::run_rsconstruct_with_env(
        project,
        &["build", "-j", "2"],
        &[("NO_COLOR", "1"), ("PATH", &path_env)],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    for prefix in prefixes {
        assert_eq!(
            stderr.matches(prefix).count(),
            1,
            "each failure is reported exactly once: {stderr}"
        );
    }
    assert!(
        stderr.contains("2 products failed:"),
        "the build's error carries every failure: {stderr}"
    );
}
