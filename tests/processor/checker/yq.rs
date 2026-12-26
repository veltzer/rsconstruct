test_checker!(yq, tool: "yq", processor: "processor.checker.yq",
    files: [("test.yaml", "---\nname: test\nvalue: 42\n")]);

/// A document that is not YAML fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn yq_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "yq",
        "[processor.checker.yq]\nsrc_dirs = [\".\"]\n",
        &[("test.yaml", "---\nname: test\n  value: [42\n")],
        "test.yaml",
    );
}
