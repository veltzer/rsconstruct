test_checker!(jslint, tool: "jslint", processor: "processor.checker.jslint",
    files: [("test.js", "\"use strict\";\nvar x = 1;\n")]);

/// A file that does not parse fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn jslint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "jslint",
        "[processor.checker.jslint]\nsrc_dirs = [\".\"]\n",
        &[("test.js", "var x = ;\n")],
        "test.js",
    );
}
