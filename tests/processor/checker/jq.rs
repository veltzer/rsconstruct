test_checker!(jq, tool: "jq", processor: "processor.checker.jq",
    files: [("test.json", "{\"name\": \"test\", \"value\": 42}\n")]);

/// A document that is not JSON fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn jq_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "jq",
        "[processor.checker.jq]\nsrc_dirs = [\".\"]\n",
        &[("test.json", "{\"name\": \"test\", \"value\": }\n")],
        "test.json",
    );
}
