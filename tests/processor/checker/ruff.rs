test_checker!(ruff, tool: "ruff", processor: "processor.checker.ruff",
    files: [("test.py", "x = 1\n")]);

/// An unused import fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn ruff_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "ruff",
        "[processor.checker.ruff]\nsrc_dirs = [\".\"]\n",
        &[("test.py", "import os\n")],
        "test.py",
    );
}
