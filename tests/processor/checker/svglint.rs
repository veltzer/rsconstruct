test_checker!(svglint, tool: "svglint", processor: "processor.checker.svglint",
    files: [("test.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><circle cx=\"50\" cy=\"50\" r=\"40\"/></svg>\n")]);

/// A document that is not well-formed fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn svglint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "svglint",
        "[processor.checker.svglint]\nsrc_dirs = [\".\"]\n",
        &[(
            "test.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><circle></svg>\n",
        )],
        "test.svg",
    );
}
