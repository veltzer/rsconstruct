test_checker!(yamllint, tool: "yamllint", processor: "processor.checker.yamllint",
    files: [("test.yaml", "---\nname: test\nvalue: 42\n")]);

/// A duplicated key fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn yamllint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "yamllint",
        "[processor.checker.yamllint]\nsrc_dirs = [\".\"]\n",
        &[("test.yaml", "---\nname: test\nname: again\n")],
        "test.yaml",
    );
}
