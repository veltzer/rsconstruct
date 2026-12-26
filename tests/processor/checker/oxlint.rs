test_checker!(oxlint, tool: "oxlint", processor: "processor.checker.oxlint",
    files: [("test.js", "var x = 1;\nconsole.log(x);\n")]);

/// A file that does not parse fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn oxlint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "oxlint",
        "[processor.checker.oxlint]\nsrc_dirs = [\".\"]\n",
        &[("test.js", "var x = ;\n")],
        "test.js",
    );
}
