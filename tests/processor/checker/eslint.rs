test_checker!(eslint, tool: "eslint", processor: "processor.checker.eslint",
    files: [("eslint.config.js", "export default [];\n"), ("test.js", "var x = 1;\n")]);

/// A file that does not parse fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn eslint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "eslint",
        "[processor.checker.eslint]\nsrc_dirs = [\".\"]\n",
        &[
            ("eslint.config.js", "export default [];\n"),
            ("test.js", "var x = ;\n"),
        ],
        "test.js",
    );
}
