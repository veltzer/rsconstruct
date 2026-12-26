test_checker!(jsonlint, tool: "jsonlint", processor: "processor.checker.jsonlint",
    files: [("test.json", "{\"name\": \"test\", \"value\": 42}\n")]);

/// A document that is not JSON fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn jsonlint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "jsonlint",
        "[processor.checker.jsonlint]\nsrc_dirs = [\".\"]\n",
        &[("test.json", "{\"name\": \"test\", \"value\": }\n")],
        "test.json",
    );
}
