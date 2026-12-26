//! The explicit processor under fixed-point discovery: one stanza is one
//! product, however many rounds it takes for its inputs to appear. The
//! upstream generator is tera (`tera.templates/gen.txt.tera` renders to
//! `gen.txt` at the project root), so `gen.txt` is absent from disk and from
//! the file index on round 0 and only shows up as a declared output on
//! round 1. The command records its argv so the tests can see what the
//! explicit product was actually run with.

use crate::common::{
    json_lines, make_executable, run_rsconstruct_json_with_env, run_rsconstruct_with_env,
    write_file,
};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const RECORD_SCRIPT: &str = r#"#!/bin/bash
set -e
mkdir -p outdir
echo "$@" > outdir/result.txt
echo run >> runs.log
"#;

fn setup(explicit_stanza: &str) -> TempDir {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let root = temp_dir.path();
    write_file(root, "gen.sh", RECORD_SCRIPT);
    make_executable(&root.join("gen.sh"));
    write_file(root, "tera.templates/gen.txt.tera", "generated\n");
    write_file(root, "a.txt", "aaa\n");
    write_file(
        root,
        "rsconstruct.toml",
        &format!(
            "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n\n{explicit_stanza}"
        ),
    );
    temp_dir
}

fn argv_recorded(root: &Path) -> String {
    fs::read_to_string(root.join("outdir/result.txt")).expect("the explicit command ran")
}

fn runs(root: &Path) -> usize {
    fs::read_to_string(root.join("runs.log")).map_or(0, |s| s.lines().count())
}

/// A literal `inputs` entry that only an upstream generator produces, with
/// `output_dirs` only. Round 0 resolved nothing and used to add a product
/// with no inputs; round 1 added a second one; the build then panicked in
/// `primary_input` ("internal error: product has no inputs").
#[test]
fn generic_upstream_generated_literal_input_with_output_dirs_only() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
inputs = ["gen.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();

    let result = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(result.exit_success, "build failed: {result:?}");
    assert_eq!(
        result.total_products, 2,
        "one tera product and one explicit product: {result:?}"
    );
    assert_eq!(result.count_status("success"), 2, "{result:?}");
    assert_eq!(runs(root), 1, "the explicit command ran once");
    assert_eq!(
        argv_recorded(root).trim(),
        "--inputs gen.txt --output-dirs outdir"
    );

    let again = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(again.exit_success, "{again:?}");
    assert_eq!(
        again.success, 0,
        "nothing changed, nothing rebuilt: {again:?}"
    );
    assert_eq!(runs(root), 1);
}

/// With a generated file first in `inputs` and a real file second, round 0
/// keyed the checker-style dedup on `a.txt` and round 1 on `gen.txt`, so
/// the stanza became two products ("3 built"). The product's identity is
/// its instance, and its input order is the declared order.
#[test]
fn generic_mixed_literal_inputs_with_output_dirs_only_is_one_product() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
inputs = ["gen.txt", "a.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();

    let result = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(result.exit_success, "build failed: {result:?}");
    assert_eq!(result.total_products, 2, "{result:?}");
    assert_eq!(result.count_status("success"), 2, "{result:?}");
    assert_eq!(runs(root), 1, "the explicit command ran once");
    assert_eq!(
        argv_recorded(root).trim(),
        "--inputs gen.txt a.txt --output-dirs outdir",
        "inputs are passed in declared order"
    );

    // An edit to the generated file's source reaches the explicit product.
    write_file(root, "tera.templates/gen.txt.tera", "regenerated\n");
    let again = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(again.exit_success, "{again:?}");
    assert_eq!(again.success, 2, "both products rebuild: {again:?}");
    assert_eq!(runs(root), 2);
}

/// `input_globs` that match only upstream outputs resolve to nothing on
/// round 0: the stanza waits for the round that injects them, and is still
/// a single product.
#[test]
fn generic_input_globs_matching_only_upstream_outputs_wait_a_round() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
input_globs = ["gen*.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();

    let result = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(result.exit_success, "build failed: {result:?}");
    assert_eq!(result.total_products, 2, "{result:?}");
    assert_eq!(runs(root), 1);
    assert_eq!(
        argv_recorded(root).trim(),
        "--inputs gen.txt --output-dirs outdir"
    );
}

/// A literal `inputs` entry that exists neither on disk nor as any
/// processor's declared output is a config error naming the file — it used
/// to be dropped without a word, and the command ran without it.
#[test]
fn generic_missing_literal_input_is_a_config_error() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
inputs = ["gen.txt", "a.txt", "nope.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();

    let output = run_rsconstruct_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    let text = format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.status.code(),
        Some(2),
        "config error exit code: {text}"
    );
    assert!(
        text.contains(
            "[processor.explicit.generic.collect] inputs entry 'nope.txt' does not exist"
        ),
        "the error names the stanza and the file: {text}"
    );
    assert!(
        !text.contains("gen.txt' does not exist"),
        "the upstream-generated input is not reported: {text}"
    );
    assert_eq!(runs(root), 0, "nothing ran");

    // `clean` is tolerant of it: the outputs of a build whose sources have
    // since gone must still be removable.
    let clean = run_rsconstruct_with_env(root, &["clean", "outputs"], &[("NO_COLOR", "1")]);
    assert!(
        clean.status.success(),
        "clean must not fail on a missing input: {}",
        String::from_utf8_lossy(&clean.stderr)
    );
}

/// A stanza whose `input_globs` match nothing, on disk or among declared
/// outputs, is a config error naming it. It used to vanish from the build:
/// exit 0, and its output never produced.
#[test]
fn generic_stanza_without_any_input_is_a_config_error() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
input_globs = ["nomatch/*.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();

    let output = run_rsconstruct_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("[processor.explicit.generic.collect] no input"),
        "the error names the stanza: {stderr}"
    );
    assert_eq!(runs(root), 0, "nothing ran");
}

/// The `inputs` and `input_globs` lists are part of the cache key: they
/// are passed to the command as `--inputs`, so listing the same files
/// under another spelling is a different run.
#[test]
fn generic_input_list_change_is_a_config_change() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
inputs = ["gen.txt", "a.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();
    let first = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(first.exit_success, "{first:?}");
    assert_eq!(runs(root), 1);

    // Same files, other order: the command sees a different argv.
    write_file(
        root,
        "rsconstruct.toml",
        r#"[processor.generator.tera]
src_dirs = ["tera.templates"]

[processor.explicit.generic.collect]
command = "./gen.sh"
inputs = ["a.txt", "gen.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let second = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(second.exit_success, "{second:?}");
    assert_eq!(runs(root), 2, "a reordered input list reruns the command");
    assert_eq!(
        argv_recorded(root).trim(),
        "--inputs a.txt gen.txt --output-dirs outdir"
    );
}

/// A `command` that is a project file is an input of the product even when
/// `inputs` does not list it: editing the script reruns the stanza. It is
/// not handed to the script in `--inputs`, which keeps the configured list.
#[test]
fn generic_command_file_is_an_input_but_not_an_argument() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
inputs = ["a.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();
    let first = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(first.exit_success, "{first:?}");
    assert_eq!(runs(root), 1);
    assert_eq!(
        argv_recorded(root).trim(),
        "--inputs a.txt --output-dirs outdir"
    );

    let unchanged = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(unchanged.exit_success, "{unchanged:?}");
    assert_eq!(runs(root), 1, "nothing changed, nothing reruns");

    write_file(root, "gen.sh", &format!("{RECORD_SCRIPT}# edited\n"));
    let edited = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(edited.exit_success, "{edited:?}");
    assert_eq!(
        runs(root),
        2,
        "editing the command script reruns the stanza"
    );
}

/// A command script that `inputs` does list is still passed, as before.
#[test]
fn generic_listed_command_file_stays_an_argument() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.collect]
command = "./gen.sh"
inputs = ["gen.sh", "a.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();
    let first = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(first.exit_success, "{first:?}");
    assert_eq!(
        argv_recorded(root).trim(),
        "--inputs gen.sh a.txt --output-dirs outdir"
    );
}

/// Symbolic links under `output_dirs` are cached and restored as links: to
/// a file, to a directory, and dangling. They used to be followed, so a
/// restore turned a file link into a copy, a directory link into a copy of
/// the directory, and dropped a dangling link.
#[test]
fn generic_output_dir_symlinks_are_restored_as_links() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.links]
command = "./links.sh"
inputs = ["a.txt"]
output_dirs = ["linked"]
"#,
    );
    let root = temp_dir.path();
    write_file(
        root,
        "links.sh",
        "#!/bin/bash\nset -e\nmkdir -p linked/sub\necho a > linked/a.txt\necho s > linked/sub/s.txt\n\
         ln -sfn a.txt linked/file-link\nln -sfn sub linked/dir-link\nln -sfn nowhere linked/dangling\n",
    );
    make_executable(&root.join("links.sh"));

    let first = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(first.exit_success, "build failed: {first:?}");

    fs::remove_dir_all(root.join("linked")).unwrap();
    let second = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(second.exit_success, "restore failed: {second:?}");
    assert_eq!(second.restored, 1, "{second:?}");

    for (link, target) in [
        ("file-link", "a.txt"),
        ("dir-link", "sub"),
        ("dangling", "nowhere"),
    ] {
        let path = root.join("linked").join(link);
        assert_eq!(
            fs::read_link(&path).unwrap_or_else(|e| panic!("{link} is not a link: {e}")),
            Path::new(target)
        );
    }
    assert_eq!(
        fs::read_to_string(root.join("linked/dir-link/s.txt")).unwrap(),
        "s\n"
    );

    // Restored, the tree is current: links are not judged by what they
    // point at, so the dangling one does not force a restore every build.
    let third = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(third.exit_success, "{third:?}");
    assert_eq!((third.success, third.restored), (0, 0), "{third:?}");

    // A link replaced by a regular file with the same content is not the
    // recorded tree: it is put back.
    fs::remove_file(root.join("linked/file-link")).unwrap();
    fs::write(root.join("linked/file-link"), "a\n").unwrap();
    let fourth = run_rsconstruct_json_with_env(root, &["build"], &[("NO_COLOR", "1")]);
    assert!(fourth.exit_success, "{fourth:?}");
    assert_eq!(
        fs::read_link(root.join("linked/file-link")).unwrap(),
        Path::new("a.txt")
    );
}

/// A stanza that reads a file inside another stanza's `output_dirs` runs
/// after it. Only declared output files used to order products, so the
/// reader had no edge to the stanza that fills the directory and, being
/// discovered first, ran before the file existed.
#[test]
fn generic_consumer_of_a_file_in_an_output_dir_runs_after_its_owner() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.a_reader]
command = "./read.sh"
inputs = ["outdir/result.txt"]
output_files = ["copy.txt"]

[processor.explicit.generic.z_writer]
command = "./gen.sh"
inputs = ["a.txt"]
output_dirs = ["outdir"]
sandbox_writable = ["runs.log"]
"#,
    );
    let root = temp_dir.path();
    write_file(
        root,
        "read.sh",
        "#!/bin/bash\nset -e\ncp outdir/result.txt copy.txt\n",
    );
    make_executable(&root.join("read.sh"));

    let result = run_rsconstruct_json_with_env(root, &["build", "-j1"], &[("NO_COLOR", "1")]);
    assert!(result.exit_success, "build failed: {result:?}");
    assert_eq!(
        fs::read_to_string(root.join("copy.txt")).unwrap(),
        argv_recorded(root),
        "the reader saw what the writer produced"
    );
}

/// Every product that ends says so in the `--json` stream. A product whose
/// dependency failed used to end without an event, so a consumer could not
/// tell it from one still to come; and the summary now accounts for every
/// product of the graph.
#[test]
fn generic_json_stream_reports_a_blocked_product() {
    let temp_dir = setup(
        r#"[processor.explicit.generic.a_reader]
command = "./read.sh"
inputs = ["made.txt"]
output_files = ["copy.txt"]

[processor.explicit.generic.z_writer]
command = "./fail.sh"
inputs = ["a.txt"]
output_files = ["made.txt"]
"#,
    );
    let root = temp_dir.path();
    write_file(root, "fail.sh", "#!/bin/bash\nexit 3\n");
    make_executable(&root.join("fail.sh"));
    write_file(root, "read.sh", "#!/bin/bash\ncp made.txt copy.txt\n");
    make_executable(&root.join("read.sh"));

    let output = run_rsconstruct_with_env(
        root,
        &["--json", "build", "--keep-going", "-j1"],
        &[("NO_COLOR", "1")],
    );
    assert!(!output.status.success());
    let events = json_lines(&output.stdout);
    let status_of = |name: &str| -> Vec<String> {
        events
            .iter()
            .filter(|e| e["event"] == "product_complete")
            .filter(|e| e["processor"].as_str().is_some_and(|p| p.ends_with(name)))
            .map(|e| e["status"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(status_of("z_writer"), ["failed"], "{events:?}");
    assert_eq!(status_of("a_reader"), ["blocked"], "{events:?}");

    let summary = events
        .iter()
        .find(|e| e["event"] == "build_summary")
        .expect("a build summary");
    assert_eq!(summary["failed"], 1, "{summary}");
    assert_eq!(summary["blocked"], 1, "{summary}");
    assert_eq!(summary["not_run"], 0, "{summary}");
    assert_eq!(summary["interrupted"], false, "{summary}");
    assert_eq!(
        summary["total"], 3,
        "tera's product and the two stanzas: {summary}"
    );
}
