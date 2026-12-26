test_checker!(mypy, tool: "mypy", processor: "processor.checker.mypy",
    files: [("test.py", "x: int = 1\n")]);

/// A string assigned to an `int` fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn mypy_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "mypy",
        "[processor.checker.mypy]\nsrc_dirs = [\".\"]\n",
        &[("test.py", "x: int = \"one\"\n")],
        "test.py",
    );
}
