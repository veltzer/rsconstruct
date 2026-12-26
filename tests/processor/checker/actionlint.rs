test_checker!(actionlint, tool: "actionlint", processor: "processor.checker.actionlint",
    files: [("ci.yml", "name: CI\non: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hello\n")]);

/// A job without `runs-on` fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn actionlint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "actionlint",
        "[processor.checker.actionlint]\nsrc_dirs = [\".\"]\n",
        &[(
            "ci.yml",
            "name: CI\non: push\njobs:\n  test:\n    steps:\n      - run: echo hello\n",
        )],
        "ci.yml",
    );
}
