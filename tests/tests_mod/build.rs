use crate::common::{
    make_executable, rsconstruct_command, run_rsconstruct, run_rsconstruct_json,
    run_rsconstruct_json_with_env, run_rsconstruct_with_env, setup_test_project, write_file,
};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

#[test]
fn clean_command() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Create and build a template
    fs::write(project_path.join("config/clean_test.py"), "test = 'clean'")
        .expect("Failed to write config");

    fs::write(
        project_path.join("tera.templates/cleanme.txt.tera"),
        "{% set c = load_python(path='config/clean_test.py') %}{{ c.test }}",
    )
    .expect("Failed to write template");

    // Build
    let build_output = run_rsconstruct(project_path, &["build"]);
    assert!(build_output.status.success());

    // Verify files exist
    assert!(project_path.join("cleanme.txt").exists());
    assert!(project_path.join(".rsconstruct/db.redb").exists());

    // Clean
    let clean_output = run_rsconstruct(project_path, &["clean", "outputs"]);
    assert!(clean_output.status.success());

    // Verify build outputs are removed but cache is preserved
    assert!(!project_path.join("cleanme.txt").exists());
    assert!(project_path.join(".rsconstruct").exists());
}

#[test]
fn force_rebuild() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Create template
    fs::write(project_path.join("config/force.py"), "mode = 'force'")
        .expect("Failed to write config");

    fs::write(
        project_path.join("tera.templates/force.txt.tera"),
        "{% set c = load_python(path='config/force.py') %}Mode: {{ c.mode }}",
    )
    .expect("Failed to write template");

    // First build
    let first_build = run_rsconstruct(project_path, &["build"]);
    assert!(
        first_build.status.success(),
        "First build failed: {}",
        String::from_utf8_lossy(&first_build.stderr)
    );

    // Force rebuild - should process, not skip
    let result = run_rsconstruct_json(project_path, &["build", "--force"]);
    assert!(result.exit_success);
    assert_eq!(result.success, 1, "Should have 1 successful build");
    assert_eq!(result.skipped, 0, "Should not skip anything with --force");
}

/// A build removes the sandbox runs a killed build left in the project,
/// including overlayfs's mode-000 `work/work`, and says so.
#[test]
fn build_removes_leftover_sandbox_runs() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    let sandbox = project_path.join(".rsconstruct/sandbox");
    let work = sandbox.join("4242-0/work/work");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(sandbox.join("4242-0/upper")).unwrap();
    fs::write(sandbox.join("4242-0/upper/half.txt"), "half").unwrap();
    fs::set_permissions(&work, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();

    let output = run_rsconstruct_with_env(project_path, &["build"], &[("NO_COLOR", "1")]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!sandbox.exists(), "the leftover run must be removed");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        all.contains("removed 1 sandbox run(s) left by an interrupted build"),
        "{all}"
    );
}

/// A builtin processor under the sandbox runs in a child inside bwrap, so a
/// project whose only processor is a builtin still needs bwrap: without it
/// on PATH the build fails up front, naming it, instead of on each product.
#[test]
fn sandboxed_builtin_needs_bwrap() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    fs::write(
        project.join("rsconstruct.toml"),
        "[build]\nexecution_model = \"sandbox\"\n\n\
         [processor.checker.iyamllint]\nsrc_dirs = [\"y\"]\n",
    )
    .unwrap();
    fs::create_dir_all(project.join("y")).unwrap();
    fs::write(project.join("y/a.yaml"), "a: 1\n").unwrap();
    let empty_path = TempDir::new().unwrap();
    // A top-level build: when this suite itself runs inside a sandboxed
    // build, the inherited marker would make it a nested one.
    let output = rsconstruct_command(project)
        .args(["build"])
        .env("PATH", empty_path.path())
        .env_remove(IN_SANDBOX_ENV)
        .output()
        .expect("Failed to execute rsconstruct");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{all}");
    assert!(
        all.contains("Missing required tools") && all.contains("bwrap"),
        "{all}"
    );
}

/// What every sandboxed run's environment carries (`sandbox::INSIDE_ENV`).
const IN_SANDBOX_ENV: &str = "RSCONSTRUCT_IN_SANDBOX";

/// An rsconstruct started inside a sandboxed run (a test under a sandboxed
/// `cargo nextest`) cannot start bwrap again, so it runs its products
/// natively: an undeclared write is the outer run's to judge, not this
/// build's. Sandboxed, the same build fails on `stray.txt`.
#[test]
fn nested_build_runs_natively() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    fs::write(
        project.join("rsconstruct.toml"),
        "[build]\nexecution_model = \"sandbox\"\n\n\
         [processor.explicit.generic.stray]\n\
         command = \"./gen.sh\"\n\
         inputs = [\"in.txt\"]\n\
         output_files = [\"out.txt\"]\n",
    )
    .unwrap();
    fs::write(project.join("in.txt"), "in\n").unwrap();
    let script = project.join("gen.sh");
    fs::write(
        &script,
        "#!/bin/sh\necho out > out.txt\necho stray > stray.txt\n",
    )
    .unwrap();
    make_executable(&script);
    let output = rsconstruct_command(project)
        .args(["build"])
        .env(IN_SANDBOX_ENV, "1")
        .output()
        .expect("Failed to execute rsconstruct");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{all}");
    assert!(project.join("out.txt").exists(), "{all}");
    assert!(project.join("stray.txt").exists(), "{all}");
}

/// A project whose generic stanza's script reads its declared input and
/// `extra.txt`, which it does not declare, with `build_section` as the
/// `[build]` table. Returns the build's combined output.
fn build_reading_extra(build_section: &str) -> (bool, String) {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    fs::write(
        project.join("rsconstruct.toml"),
        format!(
            "[build]\n{build_section}\n\n\
             [processor.explicit.generic.reader]\n\
             command = \"./gen.sh\"\n\
             inputs = [\"gen.sh\", \"in.txt\"]\n\
             output_files = [\"out.txt\"]\n"
        ),
    )
    .unwrap();
    fs::write(project.join("in.txt"), "in\n").unwrap();
    fs::write(project.join("extra.txt"), "extra\n").unwrap();
    let script = project.join("gen.sh");
    fs::write(&script, "#!/bin/sh\ncat in.txt extra.txt > out.txt\n").unwrap();
    make_executable(&script);
    let output = rsconstruct_command(project)
        .args(["--color", "never", "build"])
        .output()
        .expect("Failed to execute rsconstruct");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), all)
}

/// `undeclared_reads = "report"` warns about the file the tool read without
/// declaring it, and only that one: not the declared input, nor the script.
#[test]
fn undeclared_read_is_reported() {
    let (ok, all) = build_reading_extra("undeclared_reads = \"report\"");
    assert!(ok, "{all}");
    assert!(
        all.contains("the tool read files its product does not declare"),
        "{all}"
    );
    assert!(all.contains("read     extra.txt"), "{all}");
    assert!(!all.contains("read     in.txt"), "{all}");
    assert!(!all.contains("read     gen.sh"), "{all}");
}

/// Off by default: the same build says nothing about reads.
#[test]
fn undeclared_reads_are_not_watched_by_default() {
    let (ok, all) = build_reading_extra("");
    assert!(ok, "{all}");
    assert!(!all.contains("does not declare"), "{all}");
}

/// Run the hidden `sandbox-run` subcommand with `job` on its standard input,
/// as a sandboxed build runs it under bwrap (here without bwrap: the child's
/// half of the exchange does not depend on it). Returns its stdout split at
/// the results marker: what the processor printed, and the results.
fn sandbox_run(dir: &Path, job: &serde_json::Value) -> (String, serde_json::Value) {
    use std::io::Write;
    let mut child = crate::common::rsconstruct_command(dir)
        .args(["--color", "never", "sandbox-run"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(job.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let marker = "\u{1e}rsconstruct-sandbox-results\u{1e}";
    let at = stdout.rfind(marker).expect("results marker");
    let mut reported: serde_json::Value =
        serde_json::from_str(stdout[at + marker.len()..].trim()).unwrap();
    assert_eq!(
        reported["fetched"],
        serde_json::json!([]),
        "nothing downloaded"
    );
    (stdout[..at].to_string(), reported["results"].take())
}

fn sandbox_job(
    pname: &str,
    config: &serde_json::Value,
    products: &[(&str, &str)],
    batch: bool,
) -> serde_json::Value {
    serde_json::json!({
        "setup": {
            "instances": [],
            "force_dirs": [],
            "exclude_roots": [],
            "warn_symlinks": false,
            "python": "python",
            "max_arg_len": 100_000,
            "command_timeout_secs": 0,
            "webcache_ttl_secs": 0,
            "worker_stack_mib": 256,
        },
        "instance": { "instance": pname, "pname": pname, "config": config },
        "products": products.iter().enumerate().map(|(id, (input, output))| serde_json::json!({
            "id": id,
            "inputs": [input],
            "outputs": if output.is_empty() { vec![] } else { vec![*output] },
            "output_dirs": [],
            "variant": null,
        })).collect::<Vec<_>>(),
        "batch": batch,
    })
}

/// A sandboxed builtin generator runs in the child: tera renders a template
/// whose `{% include %}` names another template, which works only because
/// the child repeats the processor's discovery (where tera collects the
/// includable templates) before executing.
#[test]
fn sandbox_run_executes_a_builtin_generator() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::write(project_path.join("tera.templates/part.tera"), "from part\n").unwrap();
    fs::write(
        project_path.join("tera.templates/page.txt.tera"),
        "{% include \"tera.templates/part.tera\" %}and the page\n",
    )
    .unwrap();
    let job = sandbox_job(
        "processor.generator.tera",
        &serde_json::json!({ "src_dirs": ["tera.templates"] }),
        &[("tera.templates/page.txt.tera", "page.txt")],
        false,
    );
    let (_, results) = sandbox_run(project_path, &job);
    assert_eq!(results, serde_json::json!([null]));
    assert_eq!(
        fs::read_to_string(project_path.join("page.txt")).unwrap(),
        "from part\nand the page\n"
    );
}

/// A batched builtin checker reports one result per product, in order: the
/// failing file's error, nothing for the passing one.
#[test]
fn sandbox_run_reports_each_products_result() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::create_dir_all(project_path.join("yaml")).unwrap();
    fs::write(project_path.join("yaml/good.yaml"), "---\na: 1\n").unwrap();
    fs::write(project_path.join("yaml/bad.yaml"), "---\na: 1\na: 2\n").unwrap();
    let job = sandbox_job(
        "processor.checker.iyamllint",
        &serde_json::json!({ "src_dirs": ["yaml"] }),
        &[("yaml/good.yaml", ""), ("yaml/bad.yaml", "")],
        true,
    );
    let (_, results) = sandbox_run(project_path, &job);
    let results = results.as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert!(results[0].is_null(), "{results:?}");
    let error = results[1].as_str().unwrap();
    assert!(error.contains("duplication of key \"a\""), "{error}");
}

#[test]
fn no_color_env() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Create a template so there's something to process
    fs::write(
        project_path.join("tera.templates/color_test.txt.tera"),
        "hello",
    )
    .unwrap();

    // Run with NO_COLOR set
    let output = run_rsconstruct_with_env(project_path, &["build"], &[("NO_COLOR", "1")]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);

    // ANSI escape codes start with \x1b[
    assert!(
        !stdout.contains("\x1b["),
        "Output should not contain ANSI escape codes when NO_COLOR is set"
    );
}

#[test]
fn timings_flag() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Create a template
    fs::write(
        project_path.join("tera.templates/timing_test.txt.tera"),
        "hello",
    )
    .unwrap();

    // Run with --timings
    let output =
        run_rsconstruct_with_env(project_path, &["build", "--timings"], &[("NO_COLOR", "1")]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should contain timing information
    assert!(
        stdout.contains("Timing:"),
        "Output should contain 'Timing:' header"
    );
    assert!(
        stdout.contains("Total:"),
        "Output should contain 'Total:' line"
    );
}

#[test]
fn no_timings_by_default() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Create a template
    fs::write(
        project_path.join("tera.templates/no_timing.txt.tera"),
        "hello",
    )
    .unwrap();

    // Run without --timings (and without --verbose)
    let output = run_rsconstruct(project_path, &["build"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should NOT contain timing information
    assert!(
        !stdout.contains("Timing:"),
        "Output should not contain timing info without --timings flag"
    );
    assert!(
        !stdout.contains("Total:"),
        "Output should not contain total timing without --timings flag"
    );
}

#[test]
fn keep_going_continues_after_failure() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Create one bad template and one good template
    fs::write(
        project_path.join("tera.templates/bad.txt.tera"),
        "{{ invalid",
    )
    .unwrap();
    fs::write(project_path.join("tera.templates/good.txt.tera"), "hello").unwrap();

    // Run with --keep-going
    let output = run_rsconstruct_with_env(
        project_path,
        &["build", "-v", "--keep-going"],
        &[("NO_COLOR", "1")],
    );

    // Should exit non-zero because of the failure
    assert!(
        !output.status.success(),
        "Build should fail with bad template"
    );

    // The good template should still have been processed (verify via output)
    let stdout = String::from_utf8_lossy(&output.stdout);
    // With --keep-going, both files should be attempted to be processed
    // ("Processing:" each, or one "Processing batch:" for a sandboxed group)
    assert!(
        stdout.contains("Processing:") || stdout.contains("Processing batch:"),
        "Files should be processed with --keep-going"
    );
}

#[test]
fn keep_going_short_flag() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Create one bad template
    fs::write(
        project_path.join("tera.templates/bad_k.txt.tera"),
        "{{ invalid",
    )
    .unwrap();

    // Run with -k (short form)
    let output = run_rsconstruct_with_env(project_path, &["build", "-k"], &[("NO_COLOR", "1")]);

    // Should exit non-zero since the template has invalid content
    assert!(
        !output.status.success(),
        "Build should fail with bad template"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should contain error reporting in stdout or stderr
    let combined = format!("{stdout}{stderr}");
    assert!(
        combined.contains("error") || combined.contains("Error"),
        "Should report errors: stdout={stdout}, stderr={stderr}"
    );
}

#[test]
fn build_stops_on_first_error() {
    // Without --keep-going, build should stop immediately on first error
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // "aaa" sorts before "zzz" alphabetically, so it will be processed first
    fs::write(
        project_path.join("tera.templates/aaa.txt.tera"),
        "{{ invalid",
    )
    .unwrap();
    fs::write(project_path.join("tera.templates/zzz.txt.tera"), "hello").unwrap();

    // Build should fail on aaa.txt.tera and stop. Both products are ready
    // at once, so zzz may already be running when aaa fails, and then it
    // finishes: rendering registers only the templates a template reaches,
    // so the broken one does not fail its neighbor (it did while every
    // render registered every template). Every failure that did happen is
    // counted and reported with its processor prefix (the summary used to
    // hard-code a single failure).
    let result = run_rsconstruct_json(project_path, &["build"]);
    assert!(!result.exit_success, "Build should fail with bad template");
    assert!(result.failed >= 1, "{result:?}");
    assert_eq!(result.errors.len(), result.failed, "{result:?}");
    assert!(
        result
            .errors
            .iter()
            .all(|e| e.starts_with("[processor.generator.tera] tera.templates/")),
        "{:?}",
        result.errors
    );
    assert!(
        result
            .products
            .iter()
            .any(|p| p.product == "tera.templates/aaa.txt.tera" && p.status == "failed"),
        "the broken template is reported failed: {:?}",
        result.products
    );
}

#[test]
fn keep_going_continues_after_error() {
    // With --keep-going, independent products should still be processed.
    // Use an undefined variable (runtime error) rather than a parse error,
    // because Tera loads all templates at once and a parse error poisons them all.
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    fs::write(
        project_path.join("tera.templates/bad.txt.tera"),
        "{{ undefined_var }}",
    )
    .unwrap();
    fs::write(project_path.join("tera.templates/good.txt.tera"), "hello").unwrap();

    // First build with --keep-going — should fail but process all files
    let result1 = run_rsconstruct_json(project_path, &["build", "--keep-going"]);
    assert!(!result1.exit_success, "Build should fail with bad template");
    assert_eq!(result1.failed, 1, "Should have 1 failure");
    assert_eq!(result1.success, 1, "Should have 1 success (good.txt)");
    assert!(
        result1.has_product("good.txt", "success"),
        "Good template should be processed with --keep-going"
    );

    // Fix the bad file
    fs::write(project_path.join("tera.templates/bad.txt.tera"), "fixed").unwrap();

    // Second build — good.txt should be skipped (cached)
    let result2 = run_rsconstruct_json(project_path, &["build"]);
    assert!(result2.exit_success, "Second build should succeed");
    assert_eq!(
        result2.skipped, 1,
        "Good template should be skipped (cached)"
    );
    assert_eq!(
        result2.success, 1,
        "Bad template (now fixed) should be processed"
    );
}

/// Classification has a thread count of its own: `--classify-jobs` and
/// `[build] classify_parallel` set it apart from `-j`, with neither it is
/// the build's count, and the verdict is the same for any value. The
/// `threads:` line is what shows the setting reached the build: the verdicts
/// cannot, being the same by design. 200 products, so that several threads
/// really share a level (below 128 it stays on one thread whatever the
/// setting).
#[test]
fn classify_threads_are_set_apart_from_build_threads() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    for n in 0..200 {
        fs::write(
            project_path.join(format!("tera.templates/t{n}.txt.tera")),
            format!("content {n}"),
        )
        .unwrap();
    }
    let config = |build: &str| {
        fs::write(
            project_path.join("rsconstruct.toml"),
            format!("{build}[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n"),
        )
        .unwrap();
    };
    let threads_line = |args: &[&str]| -> String {
        let output = run_rsconstruct(project_path, args);
        assert!(output.status.success(), "{args:?}");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find(|line| line.starts_with("[rsconstruct] threads:"))
            .unwrap_or_else(|| panic!("no threads line for {args:?}"))
            .to_string()
    };

    let built = run_rsconstruct_json(project_path, &["build", "-j1", "--classify-jobs", "4"]);
    assert!(built.exit_success);
    assert_eq!(built.success, 200);

    // One thread, from the command line, sees the same up-to-date build.
    let one = run_rsconstruct_json(project_path, &["build", "-j4", "--classify-jobs", "1"]);
    assert!(one.exit_success);
    assert_eq!(one.skipped, 200);

    // The command line sets each count on its own.
    assert_eq!(
        threads_line(&["build", "-j1", "--classify-jobs", "4"]),
        "[rsconstruct] threads: 1 build, 4 classify"
    );
    assert_eq!(
        threads_line(&["build", "-j4", "--classify-jobs", "1"]),
        "[rsconstruct] threads: 4 build, 1 classify"
    );
    // With neither knob set, classification follows the build.
    assert_eq!(
        threads_line(&["build", "-j3"]),
        "[rsconstruct] threads: 3 build, 3 classify"
    );
    // The config sets it, and the command line overrides the config.
    config("[build]\nparallel = 2\nclassify_parallel = 5\n\n");
    assert_eq!(
        threads_line(&["build"]),
        "[rsconstruct] threads: 2 build, 5 classify"
    );
    assert_eq!(
        threads_line(&["build", "-j1"]),
        "[rsconstruct] threads: 1 build, 5 classify"
    );
    assert_eq!(
        threads_line(&["build", "--classify-jobs", "7"]),
        "[rsconstruct] threads: 2 build, 7 classify"
    );

    // A changed input is found by any number of classify threads.
    fs::write(project_path.join("tera.templates/t7.txt.tera"), "changed").unwrap();
    let changed = run_rsconstruct_json(project_path, &["build", "-j1", "--classify-jobs", "0"]);
    assert!(changed.exit_success);
    assert_eq!(changed.success, 1);
    assert_eq!(changed.skipped, 199);
}

/// `RSCONSTRUCT_THREADS` that is not a number fails the build and names the
/// value; it used to be ignored, leaving the config's count in force.
#[test]
fn a_malformed_threads_variable_fails_the_build() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::write(project_path.join("tera.templates/a.txt.tera"), "a").unwrap();

    let bad = run_rsconstruct_with_env(project_path, &["build"], &[("RSCONSTRUCT_THREADS", "abc")]);
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("RSCONSTRUCT_THREADS=abc is not a thread count"),
        "{stderr}"
    );

    let good = run_rsconstruct_with_env(project_path, &["build"], &[("RSCONSTRUCT_THREADS", "2")]);
    assert!(good.status.success());
    assert!(
        String::from_utf8_lossy(&good.stdout)
            .contains("[rsconstruct] threads: 2 build, 2 classify")
    );
}

#[test]
fn parallel_build_with_j_flag() {
    // Verify -j flag enables parallel execution and all products are built
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    for name in &["alpha", "beta", "gamma", "delta"] {
        fs::write(
            project_path.join(format!("tera.templates/{name}.txt.tera")),
            format!("content of {name}"),
        )
        .unwrap();
    }

    let result = run_rsconstruct_json(project_path, &["build", "-j2"]);
    assert!(
        result.exit_success,
        "Parallel build with -j2 should succeed"
    );
    assert_eq!(result.success, 4, "Should process all 4 templates");
    assert_eq!(result.total_products, 4);
}

#[test]
fn parallel_keep_going_continues_after_failure() {
    // Verify --keep-going processes all independent products even when one fails
    // under parallel execution.
    // Use an undefined variable (runtime error) rather than a parse error,
    // because Tera loads all templates at once and a parse error poisons them all.
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    fs::write(
        project_path.join("tera.templates/aaa_bad.txt.tera"),
        "{{ undefined_var }}",
    )
    .unwrap();
    fs::write(project_path.join("tera.templates/good1.txt.tera"), "hello1").unwrap();
    fs::write(project_path.join("tera.templates/good2.txt.tera"), "hello2").unwrap();
    fs::write(project_path.join("tera.templates/good3.txt.tera"), "hello3").unwrap();
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n\n[build]\nparallel = 2\n",
    )
    .unwrap();

    let result = run_rsconstruct_json(project_path, &["build", "--keep-going"]);

    // Should fail overall
    assert!(
        !result.exit_success,
        "Build should fail with bad template even with --keep-going"
    );
    assert_eq!(result.failed, 1, "Should have 1 failure");
    assert_eq!(
        result.success, 3,
        "All 3 good templates should be processed with --keep-going"
    );
}

#[test]
fn parallel_builds_all_independent_products() {
    // Verify parallel config in rsconstruct.toml works and all products complete
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    for i in 0..8 {
        fs::write(
            project_path.join(format!("tera.templates/task_{i:02}.txt.tera")),
            format!("content of task {i}"),
        )
        .unwrap();
    }
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n\n[build]\nparallel = 4\n",
    )
    .unwrap();

    let result = run_rsconstruct_json(project_path, &["build"]);
    assert!(
        result.exit_success,
        "Parallel build with 8 products and 4 jobs should succeed"
    );
    assert_eq!(result.success, 8, "Should process all 8 templates");
    assert_eq!(result.total_products, 8);

    // Incremental: second build should skip everything
    let result2 = run_rsconstruct_json(project_path, &["build"]);
    assert!(result2.exit_success);
    assert_eq!(
        result2.skipped, 8,
        "All 8 products should be skipped on second build"
    );
}

#[test]
fn parallel_timings_flag() {
    // Verify --timings output works with parallel builds.
    //
    // Each template gets distinct content so the produced output blobs
    // also differ. Identical content across products triggers a data race
    // in the object store's store_object check-then-write path under
    // parallel execution: two threads both observe the blob path missing
    // and both try to fs::write it, with the second hitting EACCES after
    // the first has already set the file read-only.
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    for name in &["one", "two", "three"] {
        fs::write(
            project_path.join(format!("tera.templates/{name}.txt.tera")),
            format!("hello from {name}"),
        )
        .unwrap();
    }
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n\n[build]\nparallel = 2\n",
    )
    .unwrap();

    let output =
        run_rsconstruct_with_env(project_path, &["build", "--timings"], &[("NO_COLOR", "1")]);
    assert!(
        output.status.success(),
        "Parallel build with --timings should succeed: stdout={}, stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Timing:"),
        "Should contain 'Timing:' header in parallel mode"
    );
    assert!(
        stdout.contains("Total:"),
        "Should contain 'Total:' line in parallel mode"
    );

    // Should have timing entries
    let timing_lines = stdout
        .lines()
        .filter(|l| l.contains("[processor.generator.tera]") && l.contains("(0."))
        .count();
    assert!(
        timing_lines >= 1,
        "Should have at least one timing entry: {stdout}"
    );
}

#[test]
fn deterministic_build_order() {
    // Run two separate builds with multiple templates and verify
    // that the processing order is identical both times.
    let outputs: Vec<Vec<String>> = (0..2)
        .map(|_| {
            let temp_dir = setup_test_project();
            let project_path = temp_dir.path();

            // Create several template files with distinct names and content
            for name in &["zebra", "alpha", "mango", "banana", "cherry"] {
                fs::write(
                    project_path.join(format!("tera.templates/{name}.txt.tera")),
                    format!("content of {name}"),
                )
                .unwrap();
            }

            let output = run_rsconstruct_with_env(
                project_path,
                &["build", "-v", "-j", "1"],
                &[("NO_COLOR", "1")],
            );
            assert!(
                output.status.success(),
                "Build failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );

            // Extract the target names from "Processing: <name>" lines, or
            // from "Processing batch: N files: <a>, <b>, ..." when they run
            // as one group (a builtin under the sandbox).
            let stdout = String::from_utf8_lossy(&output.stdout);
            let processing_names: Vec<String> = stdout
                .lines()
                .flat_map(|l| {
                    l.split("Processing batch:").nth(1).map_or_else(
                        || {
                            l.split("Processing:")
                                .nth(1)
                                .map_or_else(Vec::new, |rest| vec![rest.trim().to_string()])
                        },
                        |rest| {
                            let files = rest.split_once("files:").map_or("", |(_, f)| f);
                            files.split(',').map(|s| s.trim().to_string()).collect()
                        },
                    )
                })
                .collect();
            assert_eq!(
                processing_names.len(),
                5,
                "Should process all 5 templates: {stdout}"
            );
            processing_names
        })
        .collect();

    assert_eq!(
        outputs[0], outputs[1],
        "Build order must be deterministic across runs.\nFirst:  {:?}\nSecond: {:?}",
        outputs[0], outputs[1]
    );
}

/// Test that `classify_products` propagates dependency changes transitively.
/// Setup: tera generates step1.txt, a second tera template depends on step1.txt via `dep_inputs`.
/// When the first tera template changes, both products should be classified as needing
/// rebuild — not just the first product.
#[test]
fn classify_propagates_through_dependencies() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Phase 1: build with tera to create the output file
    fs::write(project_path.join("config/gen.py"), "val = 1").unwrap();
    fs::write(
        project_path.join("tera.templates/step1.txt.tera"),
        "{% set c = load_python(path='config/gen.py') %}step1={{ c.val }}",
    )
    .unwrap();

    let output1 = run_rsconstruct_with_env(project_path, &["build"], &[("NO_COLOR", "1")]);
    assert!(
        output1.status.success(),
        "Phase 1 build failed: stdout={}, stderr={}",
        String::from_utf8_lossy(&output1.stdout),
        String::from_utf8_lossy(&output1.stderr)
    );
    assert!(
        project_path.join("step1.txt").exists(),
        "Tera should generate step1.txt"
    );

    // Phase 2: add a second template with dep_inputs pointing to the first tera output
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\ndep_inputs = [\"step1.txt\"]\n",
    )
    .unwrap();
    fs::write(project_path.join("tera.templates/step2.txt.tera"), "step2").unwrap();

    // Build both products
    let output2 = run_rsconstruct_with_env(project_path, &["build"], &[("NO_COLOR", "1")]);
    assert!(
        output2.status.success(),
        "Phase 2 build failed: stdout={}, stderr={}",
        String::from_utf8_lossy(&output2.stdout),
        String::from_utf8_lossy(&output2.stderr)
    );

    // Verify everything is up-to-date
    let output3 = run_rsconstruct_with_env(
        project_path,
        &["build", "--stop-after", "classify"],
        &[("NO_COLOR", "1")],
    );
    assert!(output3.status.success());
    let stdout3 = String::from_utf8_lossy(&output3.stdout);
    assert!(
        stdout3.contains("0 to build, 0 to restore (2 up-to-date)"),
        "Both products should be up-to-date: {stdout3}"
    );

    // Wait so mtime differs
    std::thread::sleep(std::time::Duration::from_millis(100));

    // Modify the first tera template
    fs::write(
        project_path.join("tera.templates/step1.txt.tera"),
        "{% set c = load_python(path='config/gen.py') %}modified={{ c.val }}",
    )
    .unwrap();

    // Classify: both products should need work (tera rebuild + second rebuild/restore)
    let output4 = run_rsconstruct_with_env(
        project_path,
        &["build", "--stop-after", "classify"],
        &[("NO_COLOR", "1")],
    );
    assert!(output4.status.success());
    let stdout4 = String::from_utf8_lossy(&output4.stdout);
    assert!(
        stdout4.contains("0 up-to-date"),
        "No products should be up-to-date when root dependency changed: {stdout4}"
    );
}

#[test]
fn checker_and_generator_both_rebuild_on_shared_input_change() {
    // Regression test: when a checker and generator share the same input file,
    // modifying the input must cause BOTH to rebuild, not just the checker.
    // Bug scenario: checker runs first, updates the input hash in cache,
    // then generator sees matching hash and skips even though its output is stale.
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Enable both tera (generator) and script (checker) on .tera files
    fs::write(
        project_path.join("rsconstruct.toml"),
        concat!(
            "[processor.generator.tera]\n",
            "src_dirs = [\"tera.templates\"]\n",
            "\n",
            "[processor.checker.script]\n",
            "src_dirs = [\"tera.templates\"]\n",
            "src_extensions = [\".tera\"]\n",
            "command = \"true\"\n",
        ),
    )
    .unwrap();

    // Create a template
    fs::write(
        project_path.join("tera.templates/shared.txt.tera"),
        "version1",
    )
    .unwrap();

    // First build: both checker and generator should run
    let result1 = run_rsconstruct_json(project_path, &["build"]);
    assert!(result1.exit_success, "First build should succeed");
    assert!(
        result1.has_product("shared.txt", "success"),
        "Tera should process: {:?}",
        result1.products
    );
    assert_eq!(result1.failed, 0, "No failures expected");

    // Verify the output was created
    assert!(
        project_path.join("shared.txt").exists(),
        "Tera output should exist after first build"
    );
    let content1 = fs::read_to_string(project_path.join("shared.txt")).unwrap();
    assert_eq!(content1, "version1");

    // Second build: everything should be skipped (no changes)
    let result2 = run_rsconstruct_json(project_path, &["build"]);
    assert!(result2.exit_success);
    assert_eq!(
        result2.skipped, result2.total_products,
        "All products should be skipped on second build (no changes)"
    );

    // Wait for mtime to differ
    std::thread::sleep(std::time::Duration::from_millis(100));

    // Modify the shared input file
    fs::write(
        project_path.join("tera.templates/shared.txt.tera"),
        "version2",
    )
    .unwrap();

    // Third build: BOTH checker and generator must rebuild
    let result3 = run_rsconstruct_json(project_path, &["build"]);
    assert!(
        result3.exit_success,
        "Third build should succeed: {:?}",
        result3.errors
    );
    assert_eq!(
        result3.skipped, 0,
        "No products should be skipped after input change, got: {:?}",
        result3.products
    );
    assert!(
        result3.has_product("shared.txt", "success"),
        "Tera generator MUST rebuild after input change: {:?}",
        result3.products
    );

    // Verify the output was updated
    let content3 = fs::read_to_string(project_path.join("shared.txt")).unwrap();
    assert_eq!(
        content3, "version2",
        "Output should contain new content after rebuild"
    );
}

/// Test that cross-processor dependencies work: a downstream processor discovers
/// products whose inputs are declared outputs of an upstream processor, even on
/// a clean build where those output files don't exist on disk yet.
#[test]
fn cross_processor_discovery() {
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();

    // Enable tera (generates files) and ascii (checks files).
    // Configure ascii to scan .txt files at the project root — exactly where
    // tera will output them.
    fs::write(
        project_path.join("rsconstruct.toml"),
        r#"
[processor.generator.tera]
src_dirs = ["tera.templates"]

[processor.checker.ascii]
src_dirs = ["."]
src_extensions = [".txt"]
"#,
    )
    .unwrap();

    // Create a tera template that generates a .txt file
    fs::create_dir_all(project_path.join("tera.templates")).unwrap();
    fs::write(
        project_path.join("tera.templates/generated.txt.tera"),
        "hello world",
    )
    .unwrap();

    // The generated.txt does NOT exist on disk yet — this is a clean build.
    assert!(!project_path.join("generated.txt").exists());

    // Ask rsconstruct to list processor files (discovery only, no build).
    // The ascii processor should discover generated.txt as an input,
    // because the fixed-point discovery loop injects tera's declared output
    // as a virtual file.
    let output = run_rsconstruct_with_env(
        project_path,
        &["--json", "processor", "files"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        output.status.success(),
        "processor files failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Vec<serde_json::Value> = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("JSON parse failed: {e}\nOutput: {stdout}"));

    // Find the ascii processor's entries
    let ascii_products: Vec<&serde_json::Value> = parsed
        .iter()
        .filter(|p| p["processor"].as_str() == Some("processor.checker.ascii"))
        .collect();

    assert!(
        !ascii_products.is_empty(),
        "ascii processor should have discovered products from tera's output.\n\
         All products: {parsed:?}"
    );

    // Verify that generated.txt is an input to ascii
    let has_generated_input = ascii_products.iter().any(|p| {
        p["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i.as_str().unwrap().contains("generated.txt"))
    });
    assert!(
        has_generated_input,
        "ascii should have generated.txt as input.\nascii products: {ascii_products:?}"
    );
}

/// Discovery routes each generated file to every processor whose settings
/// accept it, through any number of steps, on a clean checkout. Covers
/// each kind of consumer: per-file generators chained three deep (each
/// handed only the files the previous step declared), a per-file checker
/// fed from two different steps, and an explicit processor whose glob
/// collects the last step's files (it rediscovers over the whole index).
#[test]
fn routing_reaches_every_consumer_through_a_chain() {
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();
    fs::write(
        project_path.join("rsconstruct.toml"),
        r#"
[processor.generator.generic.to_b]
command = "true"
output_dir = "stage"
output_extension = "b"
batch = false
src_extensions = [".a"]
src_dirs = ["src"]

[processor.generator.generic.to_c]
command = "true"
output_dir = "mid"
output_extension = "c"
batch = false
src_extensions = [".b"]
src_dirs = ["stage"]

[processor.checker.ascii]
src_dirs = ["stage", "mid"]
src_extensions = [".b", ".c"]

[processor.explicit.generic.collect]
command = "true"
input_globs = ["mid/*.c"]
output_files = ["out/all.txt"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project_path.join("src")).unwrap();
    for name in ["one", "two", "three"] {
        fs::write(project_path.join(format!("src/{name}.a")), name).unwrap();
    }

    let output = run_rsconstruct_with_env(
        project_path,
        &["--json", "processor", "files"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        output.status.success(),
        "processor files failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed: Vec<serde_json::Value> =
        serde_json::from_str(&String::from_utf8_lossy(&output.stdout)).unwrap();
    let inputs_of = |processor: &str| -> Vec<Vec<String>> {
        let mut found: Vec<Vec<String>> = parsed
            .iter()
            .filter(|p| p["processor"].as_str() == Some(processor))
            .map(|p| {
                p["inputs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i.as_str().unwrap().to_string())
                    .filter(|i| !i.starts_with("toolbin") && i != "true")
                    .collect()
            })
            .collect();
        found.sort();
        found
    };
    let primaries = |processor: &str| -> Vec<String> {
        inputs_of(processor)
            .into_iter()
            .map(|inputs| inputs[0].clone())
            .collect()
    };

    assert_eq!(
        primaries("processor.generator.generic.to_c"),
        vec!["stage/one.b", "stage/three.b", "stage/two.b"]
    );
    assert_eq!(
        primaries("processor.checker.ascii"),
        vec![
            "mid/one.c",
            "mid/three.c",
            "mid/two.c",
            "stage/one.b",
            "stage/three.b",
            "stage/two.b",
        ]
    );
    let collect = inputs_of("processor.explicit.generic.collect");
    assert_eq!(collect.len(), 1, "one explicit product: {collect:?}");
    for c in ["mid/one.c", "mid/two.c", "mid/three.c"] {
        assert!(
            collect[0].iter().any(|i| i == c),
            "the explicit product must collect {c}: {collect:?}"
        );
    }
}

/// Test the explicit processor: declares inputs, `input_globs`, and outputs explicitly.
/// Verifies discovery creates a single product with all resolved inputs and the declared output.
#[test]
fn explicit_processor_discovery() {
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();

    // Create input files
    fs::create_dir_all(project_path.join("data")).unwrap();
    fs::write(project_path.join("config.txt"), "config").unwrap();
    fs::write(project_path.join("data/a.csv"), "a").unwrap();
    fs::write(project_path.join("data/b.csv"), "b").unwrap();
    fs::write(project_path.join("data/skip.txt"), "not a csv").unwrap();

    // Configure an explicit processor with literal inputs and a glob
    fs::write(
        project_path.join("rsconstruct.toml"),
        r#"
[processor.explicit.generic.report]
command = "scripts/build_report.py"
inputs = ["config.txt"]
input_globs = ["data/*.csv"]
output_files = ["out/report.html"]
src_dirs = ["."]
"#,
    )
    .unwrap();

    let output = run_rsconstruct_with_env(
        project_path,
        &["--json", "processor", "files"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        output.status.success(),
        "processor files failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Vec<serde_json::Value> = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("JSON parse failed: {e}\nOutput: {stdout}"));

    // Should have exactly one product
    let explicit_products: Vec<&serde_json::Value> = parsed
        .iter()
        .filter(|p| p["processor"].as_str().unwrap().contains("explicit"))
        .collect();
    assert_eq!(
        explicit_products.len(),
        1,
        "Expected 1 explicit product, got {}: {:?}",
        explicit_products.len(),
        explicit_products
    );

    let product = explicit_products[0];

    // Check inputs: config.txt (literal) + data/a.csv, data/b.csv (glob, sorted)
    let inputs: Vec<&str> = product["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(inputs.len(), 3, "Expected 3 inputs: {inputs:?}");
    assert_eq!(inputs[0], "config.txt");
    assert!(
        inputs[1].ends_with("a.csv"),
        "Expected a.csv, got {}",
        inputs[1]
    );
    assert!(
        inputs[2].ends_with("b.csv"),
        "Expected b.csv, got {}",
        inputs[2]
    );
    // skip.txt should NOT be included (not matching *.csv)
    assert!(
        !inputs.iter().any(|i| i.contains("skip.txt")),
        "skip.txt should not be an input"
    );

    // Check output
    let outputs: Vec<&str> = product["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(outputs, vec!["out/report.html"]);
}

/// Test that a downstream processor discovers files in a directory that doesn't
/// exist on disk yet — the directory is created by an upstream generator.
/// This is a clean-build scenario: the generator outputs to out/generated/,
/// and ascii is configured to scan out/generated/ for .txt files.
/// The out/generated/ directory does NOT exist before the build.
#[test]
fn cross_processor_nonexistent_output_dir() {
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();

    // Create a tera template that generates a .txt file into a subdirectory.
    // Tera scans tera.templates/ and strips the scan_dir prefix, so
    // tera.templates/out/generated/hello.txt.tera → out/generated/hello.txt
    fs::create_dir_all(project_path.join("tera.templates/out/generated")).unwrap();
    fs::write(
        project_path.join("tera.templates/out/generated/hello.txt.tera"),
        "hello world",
    )
    .unwrap();

    // Configure tera (generator) and ascii (checker scanning out/generated/).
    // The directory out/generated/ does NOT exist on disk.
    fs::write(
        project_path.join("rsconstruct.toml"),
        r#"
[processor.generator.tera]
src_dirs = ["tera.templates"]

[processor.checker.ascii]
src_dirs = ["out/generated"]
src_extensions = [".txt"]
"#,
    )
    .unwrap();

    // Verify out/generated/ does not exist on disk
    assert!(
        !project_path.join("out/generated").exists(),
        "out/generated/ should not exist before discovery"
    );

    // Run discovery via processor files (JSON)
    let output = run_rsconstruct_with_env(
        project_path,
        &["--json", "processor", "files"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        output.status.success(),
        "processor files failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Vec<serde_json::Value> = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("JSON parse failed: {e}\nOutput: {stdout}"));

    // Tera should have 1 product
    let tera_products: Vec<&serde_json::Value> = parsed
        .iter()
        .filter(|p| p["processor"].as_str() == Some("processor.generator.tera"))
        .collect();
    assert_eq!(
        tera_products.len(),
        1,
        "Expected 1 tera product: {tera_products:?}"
    );

    // ASCII should discover the tera output even though out/generated/ doesn't exist on disk.
    // The fixed-point discovery loop injects tera's declared output as a virtual file.
    let ascii_products: Vec<&serde_json::Value> = parsed
        .iter()
        .filter(|p| p["processor"].as_str() == Some("processor.checker.ascii"))
        .collect();
    assert_eq!(
        ascii_products.len(),
        1,
        "ascii should discover 1 product from tera's output in nonexistent dir.\n\
         All products: {parsed:?}"
    );

    // Verify the ascii product's input is the tera output
    let ascii_input = ascii_products[0]["inputs"].as_array().unwrap()[0]
        .as_str()
        .unwrap();
    assert!(
        ascii_input.contains("out/generated/hello.txt"),
        "ascii input should be out/generated/hello.txt, got: {ascii_input}"
    );
}

#[test]
fn max_jobs_limits_per_processor_concurrency() {
    // Verify that max_jobs limits concurrency for a specific processor.
    // Uses the script processor with a bash script that tracks peak concurrency
    // via a shared counter file protected by flock.
    //
    // Setup: 8 input files, global -j8, but max_jobs=2 for the script processor.
    // The script sleeps 0.3s per file, so without max_jobs all 8 would run at once.
    // With max_jobs=2, peak concurrency must never exceed 2.

    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();

    // Create the concurrency-tracking script
    let script_content = r#"#!/bin/bash
# Track concurrency: atomically increment counter, record peak, sleep, decrement.
COUNTER_FILE="$PROJECT_ROOT/.concurrency_counter"
PEAK_FILE="$PROJECT_ROOT/.concurrency_peak"
LOCK_FILE="$PROJECT_ROOT/.concurrency_lock"

# Increment and record peak
(
    flock 9
    current=$(cat "$COUNTER_FILE" 2>/dev/null || echo 0)
    current=$((current + 1))
    echo "$current" > "$COUNTER_FILE"
    peak=$(cat "$PEAK_FILE" 2>/dev/null || echo 0)
    if [ "$current" -gt "$peak" ]; then
        echo "$current" > "$PEAK_FILE"
    fi
) 9>"$LOCK_FILE"

# Hold the slot for a bit so concurrency can be observed
sleep 0.3

# Decrement
(
    flock 9
    current=$(cat "$COUNTER_FILE" 2>/dev/null || echo 0)
    current=$((current - 1))
    echo "$current" > "$COUNTER_FILE"
) 9>"$LOCK_FILE"
"#;

    let script_path = project_path.join("check_concurrency.sh");
    fs::write(&script_path, script_content).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    // Create rsconstruct.toml with script processor, max_jobs=2, batch disabled
    let config = format!(
        r#"[processor.checker.script]
command = "bash"
args = ["{script}"]
src_extensions = [".txt"]
src_dirs = ["inputs"]
max_jobs = 2
batch = false
sandbox_writable = [".concurrency_counter", ".concurrency_peak", ".concurrency_lock"]
"#,
        script = script_path.display(),
    );
    fs::write(project_path.join("rsconstruct.toml"), &config).unwrap();

    // Create 8 input files
    fs::create_dir_all(project_path.join("inputs")).unwrap();
    for i in 0..8 {
        fs::write(
            project_path.join(format!("inputs/file_{i:02}.txt")),
            format!("content {i}"),
        )
        .unwrap();
    }

    // Initialize counter files
    fs::write(project_path.join(".concurrency_counter"), "0").unwrap();
    fs::write(project_path.join(".concurrency_peak"), "0").unwrap();
    // Exists beforehand so a sandboxed run locks the real file
    // (`sandbox_writable`), the one every other run locks.
    fs::write(project_path.join(".concurrency_lock"), "").unwrap();

    // Run build with -j8 global parallelism
    let result = run_rsconstruct_json_with_env(
        project_path,
        &["build", "-j8"],
        &[
            ("NO_COLOR", "1"),
            ("PROJECT_ROOT", project_path.to_str().unwrap()),
        ],
    );

    assert!(
        result.exit_success,
        "Build should succeed. Errors: {:?}",
        result.errors
    );
    assert_eq!(result.success, 8, "All 8 files should be processed");

    // Read peak concurrency
    let peak: usize = fs::read_to_string(project_path.join(".concurrency_peak"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    assert!(
        peak <= 2,
        "Peak concurrency was {peak} but max_jobs=2 should limit it to 2"
    );
    assert!(
        peak >= 1,
        "Peak concurrency should be at least 1, got {peak}"
    );
}

#[test]
fn max_jobs_unset_allows_full_parallelism() {
    // Verify that without max_jobs, the processor uses full global parallelism.
    // Same setup as above but without max_jobs — peak should be > 2.

    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();

    let script_content = r#"#!/bin/bash
COUNTER_FILE="$PROJECT_ROOT/.concurrency_counter"
PEAK_FILE="$PROJECT_ROOT/.concurrency_peak"
LOCK_FILE="$PROJECT_ROOT/.concurrency_lock"

(
    flock 9
    current=$(cat "$COUNTER_FILE" 2>/dev/null || echo 0)
    current=$((current + 1))
    echo "$current" > "$COUNTER_FILE"
    peak=$(cat "$PEAK_FILE" 2>/dev/null || echo 0)
    if [ "$current" -gt "$peak" ]; then
        echo "$current" > "$PEAK_FILE"
    fi
) 9>"$LOCK_FILE"

sleep 0.3

(
    flock 9
    current=$(cat "$COUNTER_FILE" 2>/dev/null || echo 0)
    current=$((current - 1))
    echo "$current" > "$COUNTER_FILE"
) 9>"$LOCK_FILE"
"#;

    let script_path = project_path.join("check_concurrency.sh");
    fs::write(&script_path, script_content).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    // No max_jobs, batch disabled — should use full parallelism
    let config = format!(
        r#"[processor.checker.script]
command = "bash"
args = ["{script}"]
src_extensions = [".txt"]
src_dirs = ["inputs"]
batch = false
sandbox_writable = [".concurrency_counter", ".concurrency_peak", ".concurrency_lock"]
"#,
        script = script_path.display(),
    );
    fs::write(project_path.join("rsconstruct.toml"), &config).unwrap();

    fs::create_dir_all(project_path.join("inputs")).unwrap();
    for i in 0..8 {
        fs::write(
            project_path.join(format!("inputs/file_{i:02}.txt")),
            format!("content {i}"),
        )
        .unwrap();
    }

    fs::write(project_path.join(".concurrency_counter"), "0").unwrap();
    fs::write(project_path.join(".concurrency_peak"), "0").unwrap();
    // Exists beforehand so a sandboxed run locks the real file
    // (`sandbox_writable`), the one every other run locks.
    fs::write(project_path.join(".concurrency_lock"), "").unwrap();

    let result = run_rsconstruct_json_with_env(
        project_path,
        &["build", "-j8"],
        &[
            ("NO_COLOR", "1"),
            ("PROJECT_ROOT", project_path.to_str().unwrap()),
        ],
    );

    assert!(
        result.exit_success,
        "Build should succeed. Errors: {:?}",
        result.errors
    );
    assert_eq!(result.success, 8, "All 8 files should be processed");

    let peak: usize = fs::read_to_string(project_path.join(".concurrency_peak"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    // Without max_jobs and -j8, peak should be higher than 2
    // (on any machine with >= 2 cores)
    assert!(
        peak > 2,
        "Without max_jobs, peak concurrency should exceed 2 with -j8, got {peak}"
    );
}

#[test]
fn generator_non_batch_partial_failure_only_rebuilds_failed() {
    // In non-batch mode (default fail-fast with chunk_size=1), each product
    // executes independently. Successful products are cached and skipped on
    // the next run — only the failed product needs rebuilding.
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();

    // Script that copies input to output but fails if input contains "FAIL"
    let script_path = project_path.join("transform.sh");
    fs::write(
        &script_path,
        r#"#!/bin/bash
input="$1"; output="$2"
if grep -q "FAIL" "$input"; then
    echo "Error: $input contains FAIL" >&2
    exit 1
fi
cp "$input" "$output"
"#,
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fs::create_dir_all(project_path.join("src")).unwrap();
    fs::write(project_path.join("src/aaa_good1.txt"), "content1\n").unwrap();
    fs::write(project_path.join("src/aaa_good2.txt"), "content2\n").unwrap();
    fs::write(project_path.join("src/zzz_bad.txt"), "FAIL\n").unwrap();

    fs::write(
        project_path.join("rsconstruct.toml"),
        format!(
            r#"[processor.generator.generic]
command = "{script}"
src_extensions = [".txt"]
src_dirs = ["src"]
output_extension = "out"
batch = false
"#,
            script = script_path.display(),
        ),
    )
    .unwrap();

    // First build with --keep-going: good files succeed, bad file fails
    let result1 = run_rsconstruct_json_with_env(
        project_path,
        &["build", "--keep-going"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        !result1.exit_success,
        "First build should fail (zzz_bad.txt)"
    );
    assert_eq!(result1.success, 2, "Two good files should succeed");
    assert_eq!(result1.failed, 1, "One bad file should fail");

    // Fix the bad file
    fs::write(project_path.join("src/zzz_bad.txt"), "fixed\n").unwrap();

    // Second build: good files should be skipped (cached), only bad file rebuilt
    let result2 = run_rsconstruct_json_with_env(project_path, &["build"], &[("NO_COLOR", "1")]);
    assert!(result2.exit_success, "Second build should succeed");
    assert_eq!(
        result2.skipped, 2,
        "Two good files should be skipped (cached)"
    );
    assert_eq!(result2.success, 1, "Only the fixed file should be rebuilt");
}

/// Helper: write a minimal 2-processor project (`tera` + `ruff`) so we can
/// exercise `-x` against a known set of processors without pulling in real
/// external tools for actual execution.
fn setup_two_processor_project() -> tempfile::TempDir {
    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let p = temp_dir.path();
    fs::create_dir_all(p.join("tera.templates")).unwrap();
    fs::create_dir_all(p.join("src")).unwrap();
    fs::write(p.join("rsconstruct.toml"), "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n\n[processor.checker.ruff]\nsrc_dirs = [\"src\"]\n").unwrap();
    fs::write(p.join("src/hello.py"), "print('hi')\n").unwrap();
    temp_dir
}

/// `-x tera` must exclude only tera; other processors still run.
#[test]
fn exclude_processor_runs_everything_else() {
    let temp_dir = setup_two_processor_project();
    let project_path = temp_dir.path();

    // Build with ruff excluded via -x. The tera processor should still be
    // active — we verify by checking the classify line reports at least one
    // product (tera) and zero ruff-attributable activity.
    let output = run_rsconstruct_with_env(
        project_path,
        &["build", "-x", "processor.checker.ruff"],
        &[("NO_COLOR", "1")],
    );
    // Build should succeed (tera has no templates so it's a no-op but valid).
    assert!(
        output.status.success(),
        "build with -x ruff must succeed: stdout={}, stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    // Stdout/stderr must not mention processing the ruff product for hello.py.
    assert!(
        !combined.contains("[processor.checker.ruff]"),
        "ruff must not run when -x ruff is passed: {combined}"
    );
}

/// `-x unknown` must fail with a `CONFIG_ERROR`, same as `-p unknown`.
#[test]
fn exclude_unknown_processor_is_config_error() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    let output = run_rsconstruct_with_env(
        project_path,
        &["build", "-x", "nonexistent"],
        &[("NO_COLOR", "1")],
    );
    assert!(!output.status.success());
    let exit_code = output.status.code().unwrap();
    assert_eq!(exit_code, 2, "Expected CONFIG_ERROR (2), got {exit_code}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Unknown processor"),
        "Error should name the unknown processor: {stderr}"
    );
}

/// `-p foo -x foo` must reject the conflicting intent.
#[test]
fn include_and_exclude_same_processor_is_error() {
    let temp_dir = setup_two_processor_project();
    let project_path = temp_dir.path();

    let output = run_rsconstruct_with_env(
        project_path,
        &[
            "build",
            "-p",
            "processor.generator.tera",
            "-x",
            "processor.generator.tera",
        ],
        &[("NO_COLOR", "1")],
    );
    assert!(!output.status.success(), "-p tera -x tera must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("both -p and -x"),
        "Error should explain the conflict: {stderr}"
    );
}

/// Regression test for the chain SVG → marp → ipdfunite.
///
/// The markdown analyzer must surface the SVG referenced by a marp deck as a
/// dependency of the deck's PDF product. When the SVG content changes, the
/// marp PDF must be classified for rebuild, and that change must transitively
/// propagate to the ipdfunite product that merges the deck PDFs — otherwise a
/// stale merged PDF can survive even though its source content changed.
///
/// Requires marp (`node` + the marp-cli npm package); ipdfunite is
/// in-process so always runs when reached.
#[test]
fn svg_change_rebuilds_marp_and_ipdfunite() {
    crate::common::require_tool("marp");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let project_path = temp_dir.path();

    // Layout:
    //   marp/courses/deck/a.md   → references svg/img.svg
    //   svg/img.svg              → real SVG, picked up by [analyzer.markdown]
    //   rsconstruct.toml         → marp + ipdfunite + markdown analyzer
    fs::create_dir_all(project_path.join("marp/courses/deck")).unwrap();
    fs::create_dir_all(project_path.join("svg")).unwrap();
    fs::write(
        project_path.join("svg/img.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#,
    ).unwrap();
    fs::write(
        project_path.join("marp/courses/deck/a.md"),
        "# Slide\n\n![img](svg/img.svg)\n",
    )
    .unwrap();
    // Generous marp timeout for shared CI hosts — marp/Chrome can be slow
    // to launch under load. We do not care about render performance here.
    fs::write(
        project_path.join("rsconstruct.toml"),
        concat!(
            "[processor.generator.marp]\n",
            "src_dirs = [\"marp\"]\n",
            "timeout_secs = 120\n",
            "max_attempts = 3\n",
            "[processor.generator.ipdfunite]\n",
            "src_dirs = [\"marp\"]\n",
            "[analyzer.markdown]\n",
        ),
    )
    .unwrap();

    // Phase 1: clean build. Both marp and ipdfunite must succeed.
    let result1 = run_rsconstruct_json(project_path, &["build"]);
    assert!(
        result1.exit_success,
        "Phase 1 build failed (errors={:?}, products={:?})",
        result1.errors, result1.products
    );
    assert!(
        project_path
            .join("out/processor.generator.marp/courses/deck/a.pdf")
            .exists(),
        "marp output PDF should exist on disk"
    );
    assert!(
        project_path
            .join("out/processor.generator.ipdfunite/deck.pdf")
            .exists(),
        "ipdfunite merged PDF should exist on disk"
    );

    // Wait so mtime differs and the markdown analyzer's mtime shortcut
    // doesn't decide nothing changed before reading content.
    std::thread::sleep(std::time::Duration::from_millis(100));

    // Phase 2: modify the SVG that the marp deck references. The point of
    // the test: this change must flow through to BOTH the marp PDF and the
    // ipdfunite merged PDF.
    fs::write(
        project_path.join("svg/img.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="blue"/></svg>"#,
    ).unwrap();

    // Classify-only first: prove the marp product is flagged for rebuild
    // BEFORE anything runs. This is the load-bearing assertion for the
    // markdown analyzer / SVG-dep wiring — independent of caching quirks
    // downstream.
    let classify = run_rsconstruct_with_env(
        project_path,
        &["build", "--stop-after", "classify"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        classify.status.success(),
        "Classify should succeed: stderr={}",
        String::from_utf8_lossy(&classify.stderr)
    );
    let classify_out = String::from_utf8_lossy(&classify.stdout);
    assert!(
        !classify_out.contains("(2 up-to-date)"),
        "After SVG change, not every product should be up-to-date: {classify_out}"
    );

    // Phase 3: actually rebuild and confirm BOTH products ran (or restored).
    // The user-facing contract: a stale ipdfunite output must NOT survive an
    // SVG change.
    let result3 = run_rsconstruct_json(project_path, &["build"]);
    assert!(
        result3.exit_success,
        "Phase 3 build failed (errors={:?})",
        result3.errors
    );
    let marp_ran = result3
        .products
        .iter()
        .any(|p| p.processor == "processor.generator.marp" && p.status == "success");
    assert!(
        marp_ran,
        "marp must rebuild when its referenced SVG changes: {:?}",
        result3.products
    );
    let ipdfunite_ran = result3
        .products
        .iter()
        .any(|p| p.processor == "processor.generator.ipdfunite" && p.status == "success");
    assert!(
        ipdfunite_ran,
        "ipdfunite must rebuild when its upstream marp PDF changes: {:?}",
        result3.products
    );
}

/// Under `--json`, stdout carries a machine-readable event stream: every
/// line must parse as JSON. Human progress lines leaking onto stdout make
/// the output unparseable for any consumer that doesn't defensively skip
/// junk (the test harness itself used to silently discard such lines,
/// which is why this went unnoticed).
///
/// Covers the three shapes that leaked: plain `--json` (build phase
/// summaries), `--json -v` (per-product progress), and the incremental
/// re-run (skip lines). `--color=always` is included because JSON mode
/// must never emit ANSI escapes onto stdout either.
#[test]
fn json_mode_stdout_is_pure_json() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    for i in 1..=3 {
        fs::write(
            project_path.join(format!("tera.templates/f{i}.txt.tera")),
            format!("Hello {i}\n"),
        )
        .unwrap();
    }

    let cases: [&[&str]; 4] = [
        &["--json", "build"],
        &["--json", "-v", "build", "--force"],
        &["--json", "-v", "build"],
        &["--json", "--color=always", "-v", "build", "--force"],
    ];

    for args in cases {
        let output = run_rsconstruct_with_env(project_path, args, &[]);
        assert!(
            output.status.success(),
            "build failed for {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
            assert!(
                !line.contains('\u{1b}'),
                "ANSI escape on stdout in JSON mode ({args:?}): {line:?}"
            );
            assert!(
                serde_json::from_str::<serde_json::Value>(line).is_ok(),
                "non-JSON line on stdout in JSON mode ({args:?}): {line:?}"
            );
        }
    }
}

/// No processor scans the project tree by default. An omitted or empty
/// `src_dirs` matches nothing, so a processor declared without it builds
/// nothing rather than sweeping `node_modules`/, .venv/ and vendored code.
/// Scanning everything stays available, but only as a deliberate opt-in via
/// the empty string, which means the project root.
#[test]
fn src_dirs_never_defaults_to_scanning_the_tree() {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let project_path = temp_dir.path();
    fs::create_dir_all(project_path.join("sub")).unwrap();
    fs::write(project_path.join("a.py"), "x = 1\n").unwrap();
    fs::write(project_path.join("sub/b.py"), "y = 2\n").unwrap();

    // (config, expect_any_products) — ruff defaults to src_dirs = [].
    let cases: [(&str, bool); 4] = [
        ("[processor.checker.ruff]\n", false),
        ("[processor.checker.ruff]\nsrc_dirs = []\n", false),
        ("[processor.checker.ruff]\nsrc_dirs = [\"sub\"]\n", true),
        ("[processor.checker.ruff]\nsrc_dirs = [\"\"]\n", true),
    ];

    for (config, expect_products) in cases {
        fs::write(project_path.join("rsconstruct.toml"), config).unwrap();
        let output = run_rsconstruct(project_path, &["build"]);
        assert!(
            output.status.success(),
            "build should succeed for config {config:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let stdout = String::from_utf8_lossy(&output.stdout);
        let built_nothing = stdout.contains("Nothing to build");
        assert_eq!(
            !built_nothing,
            expect_products,
            "config {config:?} should {} have matched files, got:\n{stdout}",
            if expect_products { "" } else { "not" }
        );
    }
}

/// The file index must never pick up rsconstruct's own state directory.
///
/// Regression test: `FileIndex::build` used to index `.rsconstruct/` like any
/// other directory — only the user's `.gitignore` accidentally excluded it.
/// In a project without one, a root-scanning checker would lint the tool's
/// own cache internals and fail the build.
#[test]
fn state_dir_is_never_indexed() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Root-scanning internal JSON checker; the test project has no
    // .gitignore, so nothing but the file index itself excludes .rsconstruct.
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.checker.ijsonlint]\nsrc_dirs = [\"\"]\n",
    )
    .unwrap();
    fs::write(project_path.join("good.json"), "{\"ok\": true}\n").unwrap();

    // First build creates .rsconstruct/
    let build1 = run_rsconstruct(project_path, &["build"]);
    assert!(
        build1.status.success(),
        "first build failed: stdout={} stderr={}",
        String::from_utf8_lossy(&build1.stdout),
        String::from_utf8_lossy(&build1.stderr)
    );
    assert!(project_path.join(".rsconstruct").exists());

    // Plant an invalid JSON file inside the state dir. If the index picks it
    // up, ijsonlint discovers it as a product and fails the build.
    fs::write(project_path.join(".rsconstruct/bad.json"), "{not json").unwrap();

    let build2 = run_rsconstruct(project_path, &["build"]);
    let stdout = String::from_utf8_lossy(&build2.stdout);
    let stderr = String::from_utf8_lossy(&build2.stderr);
    assert!(
        build2.status.success(),
        "build must not lint the tool's own state dir: stdout={stdout} stderr={stderr}"
    );
    assert!(
        !stdout.contains(".rsconstruct/bad.json") && !stderr.contains(".rsconstruct/bad.json"),
        "state-dir file leaked into the build: stdout={stdout} stderr={stderr}"
    );
}

/// The symlink warning is off by default and on with `[build] warn_symlinks`.
///
/// The walker never follows symlinks, so a symlinked source is absent from
/// the index — never checked, never built. That gap is only reported when
/// the user asks for it; the default is quiet.
#[test]
fn warn_symlinks_knob_controls_the_symlink_warning() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    fs::write(project_path.join("good.json"), "{\"ok\": true}\n").unwrap();
    std::os::unix::fs::symlink("good.json", project_path.join("linked.json")).unwrap();

    let quiet_config = "[processor.checker.ijsonlint]\nsrc_dirs = [\"\"]\n";
    let loud_config =
        "[build]\nwarn_symlinks = true\n\n[processor.checker.ijsonlint]\nsrc_dirs = [\"\"]\n";

    for (config, expect_warning) in [(quiet_config, false), (loud_config, true)] {
        fs::write(project_path.join("rsconstruct.toml"), config).unwrap();
        let build = run_rsconstruct(project_path, &["build"]);
        let stdout = String::from_utf8_lossy(&build.stdout);
        let stderr = String::from_utf8_lossy(&build.stderr);
        let warned = stdout.contains("linked.json") || stderr.contains("linked.json");
        assert_eq!(
            warned,
            expect_warning,
            "warn_symlinks={expect_warning} should {} warn about the symlink: stdout={stdout} stderr={stderr}",
            if expect_warning { "" } else { "not" }
        );
    }
}

/// Configured output roots must never be indexed as project source.
///
/// Regression test: the file index used to pick up generated files under the
/// output directory — only the user's `.gitignore` accidentally excluded
/// them, and builds were non-idempotent (build 1 generates a file, build 2
/// lints it). The exclusion must follow the configured name, not a
/// hardcoded "out".
#[test]
fn output_roots_are_not_indexed() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // Renamed global output root plus a per-processor output_dir outside it.
    // No .gitignore exists, so only the file index exclusion protects them.
    // yaml2json is a generator that writes under `output_dir` (tera renders
    // next to its templates and rejects the field).
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[build]\noutput_dir = \"artifacts\"\n\n\
         [processor.generator.yaml2json]\nsrc_dirs = [\"config\"]\noutput_dir = \"generated\"\n\n\
         [processor.checker.ijsonlint]\nsrc_dirs = [\"\"]\n",
    )
    .unwrap();
    fs::write(project_path.join("good.json"), "{\"ok\": true}\n").unwrap();
    fs::create_dir_all(project_path.join("artifacts")).unwrap();
    fs::write(project_path.join("artifacts/bad.json"), "{not json").unwrap();
    fs::create_dir_all(project_path.join("generated")).unwrap();
    fs::write(project_path.join("generated/bad.json"), "{not json").unwrap();

    let build = run_rsconstruct(project_path, &["build"]);
    let stdout = String::from_utf8_lossy(&build.stdout);
    let stderr = String::from_utf8_lossy(&build.stderr);
    assert!(
        build.status.success(),
        "build must not lint files under output roots: stdout={stdout} stderr={stderr}"
    );
    assert!(
        !stdout.contains("bad.json") && !stderr.contains("bad.json"),
        "output-root file leaked into the build: stdout={stdout} stderr={stderr}"
    );
}

/// Listing a directory under an output root in `src_dirs` is the explicit
/// opt-in to scan generated files there — the exclusion must not apply.
#[test]
fn src_dirs_under_output_root_are_scanned() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.checker.ijsonlint]\nsrc_dirs = [\"out/checkme\"]\n",
    )
    .unwrap();
    fs::create_dir_all(project_path.join("out/checkme")).unwrap();
    fs::write(project_path.join("out/checkme/bad.json"), "{not json").unwrap();
    // Sibling dir under the same output root, NOT named in src_dirs: excluded.
    fs::create_dir_all(project_path.join("out/other")).unwrap();
    fs::write(project_path.join("out/other/unscanned.json"), "{not json").unwrap();

    let build = run_rsconstruct(project_path, &["build"]);
    let stdout = String::from_utf8_lossy(&build.stdout);
    let stderr = String::from_utf8_lossy(&build.stderr);
    assert!(
        !build.status.success(),
        "explicitly opted-in dir under the output root must be scanned (and fail on the bad file): stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("out/checkme/bad.json") || stderr.contains("out/checkme/bad.json"),
        "the opted-in file should be the reported failure: stdout={stdout} stderr={stderr}"
    );
    assert!(
        !stdout.contains("unscanned.json") && !stderr.contains("unscanned.json"),
        "non-opted-in output dir must stay excluded: stdout={stdout} stderr={stderr}"
    );
}

/// Zero values for `[build]` knobs whose zero case silently breaks the
/// build must be rejected at config load, not silently obeyed
/// (`max_discovery_passes = 0` used to skip discovery and report an empty
/// build as success).
#[test]
fn zero_value_build_knobs_are_rejected() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    for (toml, needle) in [
        (
            "[build]\nmax_discovery_passes = 0\n",
            "max_discovery_passes",
        ),
        ("[build]\nmax_arg_len = 0\n", "max_arg_len"),
    ] {
        fs::write(project_path.join("rsconstruct.toml"), toml).unwrap();
        let out = run_rsconstruct(project_path, &["build"]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "{needle} = 0 must be a config error, not a silent no-op build"
        );
        assert!(
            stderr.contains(needle),
            "error must name the offending field: {stderr}"
        );
    }
}

/// With mtime checking off, builds over a processor chain must converge.
///
/// Regression test: the in-session checksum cache had no invalidation, so
/// under --no-mtime-cache any input rewritten mid-build by an upstream
/// product kept serving its pre-rewrite checksum for the rest of the run.
/// The downstream product's cache descriptor was then keyed by content that
/// no longer existed: the build after a change either skipped the downstream
/// product entirely (stale output) or rebuilt it again on the next run.
#[test]
fn no_mtime_cache_chain_converges() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();

    // tera renders doc.md in-place at the project root; imarkdown2html
    // consumes it. On an incremental build the classify pass hashes the
    // pre-rewrite doc.md into the in-session cache, then tera rewrites it
    // mid-build.
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n\n\
         [processor.generator.imarkdown2html]\nsrc_dirs = [\"\"]\n",
    )
    .unwrap();
    fs::write(project_path.join("tera.templates/doc.md.tera"), "# one\n").unwrap();

    let b1 = run_rsconstruct(project_path, &["build", "--no-mtime-cache"]);
    assert!(
        b1.status.success(),
        "first build failed: stderr={}",
        String::from_utf8_lossy(&b1.stderr)
    );

    // Change the template: doc.md's content changes mid-build in build 2.
    fs::write(project_path.join("tera.templates/doc.md.tera"), "# two\n").unwrap();
    let b2 = run_rsconstruct(project_path, &["build", "--no-mtime-cache"]);
    assert!(
        b2.status.success(),
        "second build failed: stderr={}",
        String::from_utf8_lossy(&b2.stderr)
    );

    // Build 3: nothing changed — the whole chain must be cached.
    let b3 = run_rsconstruct_with_env(
        project_path,
        &["build", "--no-mtime-cache", "-v"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        b3.status.success(),
        "third build failed: stderr={}",
        String::from_utf8_lossy(&b3.stderr)
    );
    let stdout3 = String::from_utf8_lossy(&b3.stdout);
    assert!(
        !stdout3.contains("Processing:"),
        "an unchanged project must be fully cached under --no-mtime-cache: {stdout3}"
    );
}

/// A `dep_auto` entry the user listed must exist.
///
/// Every `dep_auto` entry used to be skipped silently when absent, so a
/// typo — or a shared config listing files only some repos carry — left a
/// dependency that tracked nothing and nobody noticed. Now a listed entry
/// that is missing is a config error naming the processor, the file and the
/// config line; entries that exist are not reported; `[build]
/// allow_missing_dep_auto = true` restores the old skip.
#[test]
fn user_listed_dep_auto_must_exist() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::write(project_path.join("config/present.py"), "x = 1\n").unwrap();
    fs::write(project_path.join("tera.templates/t.txt.tera"), "hello\n").unwrap();

    let strict = "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n\
                  dep_auto = [\"config/present.py\", \"config/missing.py\"]\n";
    fs::write(project_path.join("rsconstruct.toml"), strict).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "a listed dep_auto file that does not exist must fail the build: {stderr}"
    );
    for needle in [
        "processor.generator.tera",
        "config/missing.py",
        "rsconstruct.toml:3",
        "allow_missing_dep_auto",
    ] {
        assert!(
            stderr.contains(needle),
            "error must mention {needle}: {stderr}"
        );
    }
    assert!(
        !stderr.contains("config/present.py"),
        "the entry that exists must not be reported: {stderr}"
    );

    let lenient = format!("[build]\nallow_missing_dep_auto = true\n\n{strict}");
    fs::write(project_path.join("rsconstruct.toml"), lenient).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    assert!(
        out.status.success(),
        "allow_missing_dep_auto must restore the skip: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        project_path.join("t.txt").exists(),
        "the lenient build must still render the template"
    );
}

/// A `src_dirs` entry must name a directory that exists.
///
/// A missing directory used to be skipped silently (reported only under
/// `--phases`), so a stanza whose directory moved or never existed kept the
/// build green while checking nothing. Now it is a config error naming the
/// processor and the entry; entries that exist are not reported; `[build]
/// allow_missing_src_dirs = true` restores the old skip.
#[test]
fn src_dirs_entry_must_exist() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::write(project_path.join("tera.templates/t.txt.tera"), "hello\n").unwrap();

    let strict =
        "[processor.generator.tera]\nsrc_dirs = [\"tera.templates\", \"templates_moved\"]\n";
    fs::write(project_path.join("rsconstruct.toml"), strict).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "a src_dirs entry that does not exist must fail the build: {stderr}"
    );
    assert_eq!(
        out.status.code(),
        Some(2),
        "a missing src_dirs entry is a config error (exit 2): {stderr}"
    );
    for needle in [
        "processor.generator.tera",
        "templates_moved",
        "allow_missing_src_dirs",
    ] {
        assert!(
            stderr.contains(needle),
            "error must mention {needle}: {stderr}"
        );
    }
    assert!(
        !stderr.contains("'tera.templates'"),
        "the entry that exists must not be reported: {stderr}"
    );

    let lenient = format!("[build]\nallow_missing_src_dirs = true\n\n{strict}");
    fs::write(project_path.join("rsconstruct.toml"), lenient).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    assert!(
        out.status.success(),
        "allow_missing_src_dirs must restore the skip: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        project_path.join("t.txt").exists(),
        "the lenient build must still render the template"
    );
}

/// A `src_dirs` entry that an upstream processor creates is not "missing".
///
/// The directory does not exist before the build, but the upstream
/// generator declares its outputs under it, so discovery sees them as
/// virtual files. That is the one legitimate absent directory and it must
/// keep working without `allow_missing_src_dirs`.
#[test]
fn src_dirs_entry_backed_by_upstream_output_is_not_missing() {
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();
    let script_path = project_path.join("to_md.sh");
    fs::write(
        &script_path,
        "#!/bin/bash\nprintf '# %s\\n' \"$(cat \"$1\")\" > \"$2\"\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::create_dir_all(project_path.join("src")).unwrap();
    fs::write(project_path.join("src/a.txt"), "hello\n").unwrap();
    fs::write(
        project_path.join("rsconstruct.toml"),
        format!(
            r#"[processor.generator.generic]
command = "{script}"
src_extensions = [".txt"]
src_dirs = ["src"]
output_dir = "out/gen"
output_extension = "md"
batch = false

[processor.checker.markdownlint]
src_dirs = ["out/gen"]
"#,
            script = script_path.display(),
        ),
    )
    .unwrap();
    assert!(!project_path.join("out/gen").exists());

    // Discovery only: the check runs after the fixed-point loop, so this is
    // exactly where a false "missing" would surface.
    let output =
        run_rsconstruct_with_env(project_path, &["processor", "files"], &[("NO_COLOR", "1")]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "a src_dirs entry fed by an upstream output must not be reported as missing: {stderr}"
    );
    assert!(
        !stderr.contains("does not exist or is not a directory"),
        "no missing-directory report expected: {stderr}"
    );
}

/// A `src_files` entry must name a file that exists, and unlike a
/// directory it is never forgiven: `allow_missing_src_dirs` does not cover it.
#[test]
fn src_files_entry_must_exist() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::write(project_path.join("tera.templates/t.txt.tera"), "hello\n").unwrap();

    let strict = "[processor.generator.tera]\nsrc_files = [\"tera.templates/t.txt.tera\", \"tera.templates/gone.tera\"]\n";
    fs::write(project_path.join("rsconstruct.toml"), strict).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(2),
        "a missing src_files entry must fail as a config error: {stderr}"
    );
    assert!(
        stderr.contains("processor.generator.tera") && stderr.contains("tera.templates/gone.tera"),
        "error must name the processor and the entry: {stderr}"
    );
    assert!(
        !stderr.contains("'tera.templates/t.txt.tera'"),
        "the entry that exists must not be reported: {stderr}"
    );

    let lenient = format!("[build]\nallow_missing_src_dirs = true\n\n{strict}");
    fs::write(project_path.join("rsconstruct.toml"), lenient).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "allow_missing_src_dirs must not forgive a missing file: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A `src_files` entry that an upstream processor produces is not missing.
#[test]
fn src_files_entry_backed_by_upstream_output_is_not_missing() {
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();
    let script_path = project_path.join("to_md.sh");
    fs::write(
        &script_path,
        "#!/bin/bash\nprintf '# %s\\n' \"$(cat \"$1\")\" > \"$2\"\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::create_dir_all(project_path.join("src")).unwrap();
    fs::write(project_path.join("src/a.txt"), "hello\n").unwrap();
    fs::write(
        project_path.join("rsconstruct.toml"),
        format!(
            r#"[processor.generator.generic]
command = "{script}"
src_extensions = [".txt"]
src_dirs = ["src"]
output_dir = "out/gen"
output_extension = "md"
batch = false

[processor.checker.markdownlint]
src_files = ["out/gen/a.md"]
"#,
            script = script_path.display(),
        ),
    )
    .unwrap();
    assert!(!project_path.join("out/gen/a.md").exists());
    let output =
        run_rsconstruct_with_env(project_path, &["processor", "files"], &[("NO_COLOR", "1")]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "a src_files entry fed by an upstream output must not be reported as missing: {stderr}"
    );
}

/// `src_files` on its own matches exactly the named files. It used to fall
/// back to scanning the project root, so a stanza naming one file linted
/// every file of that type in the tree.
#[test]
fn src_files_alone_matches_only_the_named_files() {
    let temp_dir = tempfile::TempDir::new().unwrap();
    let project_path = temp_dir.path();
    fs::write(project_path.join("a.md"), "# a\n").unwrap();
    fs::create_dir_all(project_path.join("sub")).unwrap();
    fs::write(project_path.join("sub/b.md"), "# b\n").unwrap();
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.checker.markdownlint]\nsrc_files = [\"a.md\"]\n",
    )
    .unwrap();
    let output = run_rsconstruct_with_env(
        project_path,
        &["--json", "processor", "files"],
        &[("NO_COLOR", "1")],
    );
    assert!(
        output.status.success(),
        "processor files failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Vec<serde_json::Value> = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("JSON parse failed: {e}\nOutput: {stdout}"));
    let inputs: Vec<String> = parsed
        .iter()
        .filter(|p| p["processor"].as_str() == Some("processor.checker.markdownlint"))
        .flat_map(|p| p["inputs"].as_array().unwrap().iter())
        .map(|i| i.as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        inputs,
        vec!["a.md".to_string()],
        "only the named file may be matched, got {inputs:?}"
    );
}

/// `src_dirs = ["."]` is accepted by default and rejected as a config error
/// with `[build] reject_dot_src_dirs = true`; `""` stays accepted either way.
#[test]
fn reject_dot_src_dirs_is_opt_in() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::write(project_path.join("tera.templates/t.txt.tera"), "hello\n").unwrap();

    let dot = "[processor.generator.tera]\nsrc_dirs = [\".\"]\n";
    fs::write(project_path.join("rsconstruct.toml"), dot).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    assert!(
        out.status.success(),
        "\".\" must be accepted by default: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(project_path.join("t.txt").exists());

    let strict = format!("[build]\nreject_dot_src_dirs = true\n\n{dot}");
    fs::write(project_path.join("rsconstruct.toml"), strict).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(2),
        "with the switch on, \".\" must be a config error: {stderr}"
    );
    for needle in [
        "processor.generator.tera",
        "reject_dot_src_dirs",
        "rsconstruct.toml:5",
    ] {
        assert!(
            stderr.contains(needle),
            "error must mention {needle}: {stderr}"
        );
    }

    let root =
        "[build]\nreject_dot_src_dirs = true\n\n[processor.generator.tera]\nsrc_dirs = [\"\"]\n";
    fs::write(project_path.join("rsconstruct.toml"), root).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    assert!(
        out.status.success(),
        "\"\" is the documented whole-tree spelling and must stay accepted: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let disabled = "[build]\nreject_dot_src_dirs = true\n\n[processor.generator.tera]\nsrc_dirs = [\".\"]\nenabled = false\n";
    fs::write(project_path.join("rsconstruct.toml"), disabled).unwrap();
    let out = run_rsconstruct(project_path, &["build"]);
    assert!(
        out.status.success(),
        "a disabled stanza is not checked: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A processor's default `dep_auto` list stays skip-if-absent.
///
/// The defaults name the well-known config files a tool honours when
/// present (`.shellcheckrc`, `.pylintrc`, ...); a project without them is
/// the normal case, not a misconfiguration, so the existence check applies
/// only to lists the user wrote. `ishellcheck` runs in-process, so the test
/// needs no external tool.
#[test]
fn default_dep_auto_stays_optional() {
    let temp_dir = setup_test_project();
    let project_path = temp_dir.path();
    fs::write(project_path.join("ok.sh"), "#!/bin/sh\necho ok\n").unwrap();
    fs::write(
        project_path.join("rsconstruct.toml"),
        "[processor.checker.ishellcheck]\nsrc_dirs = [\"\"]\n",
    )
    .unwrap();
    assert!(!project_path.join(".shellcheckrc").exists());

    let out = run_rsconstruct(project_path, &["build"]);
    assert!(
        out.status.success(),
        "an absent default dep_auto file must not fail the build: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A two-step chain on a clean checkout: `first` copies `src/a.a` to
/// `mid/a.b`, `second` copies that to `out/second/a.c`.
fn copy_chain() -> TempDir {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    fs::write(
        project.join("rsconstruct.toml"),
        r#"[build]
hash_tool_versions = false

[processor.generator.generic.first]
command = "cp"
output_dir = "mid"
output_extension = "b"
batch = false
src_extensions = [".a"]
src_dirs = ["src"]

[processor.generator.generic.second]
command = "cp"
output_dir = "out/second"
output_extension = "c"
batch = false
src_extensions = [".b"]
src_dirs = ["mid"]
"#,
    )
    .unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("src/a.a"), "a\n").unwrap();
    temp_dir
}

/// `-p` selects a processor together with the processors generating its
/// inputs, as `--target` does for products. `-p` used to restrict discovery
/// instead: the producer never ran, and on a clean checkout the selected
/// processor found none of its generated inputs and did nothing.
#[test]
fn processor_filter_pulls_in_the_producers_of_its_inputs() {
    let temp_dir = copy_chain();
    let project = temp_dir.path();
    let result = run_rsconstruct_json_with_env(
        project,
        &["build", "-p", "processor.generator.generic.second"],
        &[("NO_COLOR", "1")],
    );
    assert!(result.exit_success, "{:?}", result.errors);
    assert_eq!(result.success, 2, "the producer must run too: {result:?}");
    assert!(project.join("out/second/a.c").exists());
}

/// An excluded processor is never pulled back in, and what needs its
/// outputs is dropped with it — it could only run against files nobody is
/// producing — whether or not it was selected with `-p`.
#[test]
fn excluded_producer_drops_its_consumers() {
    for args in [
        vec!["build", "-x", "processor.generator.generic.first"],
        vec![
            "build",
            "-p",
            "processor.generator.generic.second",
            "-x",
            "processor.generator.generic.first",
        ],
    ] {
        let temp_dir = copy_chain();
        let project = temp_dir.path();
        let result = run_rsconstruct_json_with_env(project, &args, &[("NO_COLOR", "1")]);
        assert!(result.exit_success, "{args:?}: {:?}", result.errors);
        assert_eq!(result.total_products, 0, "{args:?}: {result:?}");
        assert!(!project.join("out/second/a.c").exists());
    }
}

/// `[build] remove_orphan_outputs`: a full build removes the output of a
/// template that was deleted, and the directory that leaves empty; a build
/// narrowed with `-p` does not, since it does not see every product. On by
/// default; set to false, the output stays.
#[test]
fn orphan_outputs_are_removed_by_a_full_build_only_when_enabled() {
    for (setting, enabled) in [
        ("", true),
        ("[build]\nremove_orphan_outputs = true\n\n", true),
        ("[build]\nremove_orphan_outputs = false\n\n", false),
    ] {
        let temp_dir = setup_test_project();
        let project = temp_dir.path();
        fs::write(
            project.join("rsconstruct.toml"),
            format!("{setting}[processor.generator.tera]\nsrc_dirs = [\"tera.templates\"]\n"),
        )
        .unwrap();
        fs::create_dir_all(project.join("tera.templates/gen")).unwrap();
        fs::write(project.join("tera.templates/gen/gone.txt.tera"), "gone\n").unwrap();
        fs::write(project.join("tera.templates/kept.txt.tera"), "kept\n").unwrap();
        let output = run_rsconstruct(project, &["build"]);
        assert!(output.status.success(), "{output:?}");
        assert!(project.join("gen/gone.txt").exists());

        fs::remove_file(project.join("tera.templates/gen/gone.txt.tera")).unwrap();
        let output = run_rsconstruct(project, &["build", "-p", "processor.generator.tera"]);
        assert!(output.status.success(), "{output:?}");
        assert!(
            project.join("gen/gone.txt").exists(),
            "a narrowed build removes nothing"
        );

        let output = run_rsconstruct(project, &["build"]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            project.join("gen").exists(),
            !enabled,
            "{setting:?}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(project.join("kept.txt").exists());
    }
}

/// The files an explicit stanza wrote into its `output_dirs` are orphans
/// once the stanza is gone, and a full build removes them. A file put into
/// the same directory by hand was never the stanza's, so it stays, and so
/// does the directory holding it.
#[test]
fn orphan_files_in_output_dirs_are_removed() {
    let temp_dir = TempDir::new().unwrap();
    let project = temp_dir.path();
    write_file(
        project,
        "gen.sh",
        "#!/bin/bash\nset -e\nmkdir -p site/sub\necho one > site/sub/one.txt\necho two > site/two.txt\n",
    );
    make_executable(&project.join("gen.sh"));
    write_file(project, "a.txt", "aaa\n");
    write_file(
        project,
        "rsconstruct.toml",
        "[processor.explicit.generic.site]\ncommand = \"./gen.sh\"\ninputs = [\"a.txt\"]\noutput_dirs = [\"site\"]\n",
    );
    let output = run_rsconstruct(project, &["build"]);
    assert!(output.status.success(), "{output:?}");
    assert!(project.join("site/sub/one.txt").exists());
    write_file(project, "site/hand.txt", "mine\n");

    write_file(project, "rsconstruct.toml", "");
    let output = run_rsconstruct(project, &["build"]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!project.join("site/sub").exists(), "{stdout}");
    assert!(!project.join("site/two.txt").exists(), "{stdout}");
    assert!(project.join("site/hand.txt").exists(), "{stdout}");
}
