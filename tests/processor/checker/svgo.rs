test_checker!(svgo, tool: "svgo", processor: "processor.checker.svgo",
    files: [("test.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><circle cx=\"50\" cy=\"50\" r=\"40\"/></svg>\n")]);

/// A document that is not well-formed fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn svgo_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "svgo",
        "[processor.checker.svgo]\nsrc_dirs = [\".\"]\n",
        &[(
            "test.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><circle></svg>\n",
        )],
        "test.svg",
    );
}
