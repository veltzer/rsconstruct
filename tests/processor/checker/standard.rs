test_checker!(standard, tool: "standard", processor: "processor.checker.standard",
    files: [("test.js", "var x = 1\nconsole.log(x)\n")]);

/// Semicolons fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn standard_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "standard",
        "[processor.checker.standard]\nsrc_dirs = [\".\"]\n",
        &[("test.js", "var x = 1;\nconsole.log(x);\n")],
        "test.js",
    );
}
