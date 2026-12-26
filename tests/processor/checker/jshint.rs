test_checker!(jshint, tool: "jshint", processor: "processor.checker.jshint",
    files: [("test.js", "var x = 1;\n")]);

/// A file that does not parse fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn jshint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "jshint",
        "[processor.checker.jshint]\nsrc_dirs = [\".\"]\n",
        &[("test.js", "var x = ;\n")],
        "test.js",
    );
}
