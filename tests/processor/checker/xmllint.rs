test_checker!(xmllint, tool: "xmllint", processor: "processor.checker.xmllint",
    files: [("test.xml", "<?xml version=\"1.0\"?>\n<root><item>test</item></root>\n")]);

/// A document that is not well-formed fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn xmllint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "xmllint",
        "[processor.checker.xmllint]\nsrc_dirs = [\".\"]\n",
        &[(
            "test.xml",
            "<?xml version=\"1.0\"?>\n<root><item>test</root>\n",
        )],
        "test.xml",
    );
}
