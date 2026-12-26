test_checker!(pyrefly, tool: "pyrefly", processor: "processor.checker.pyrefly",
    files: [("test.py", "x: int = 1\n")]);

/// A call of a name nothing defines fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn pyrefly_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "pyrefly",
        "[processor.checker.pyrefly]\nsrc_dirs = [\".\"]\n",
        &[("test.py", "undefined_thing()\n")],
        "test.py",
    );
}
