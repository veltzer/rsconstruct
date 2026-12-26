test_checker!(taplo, tool: "taplo", processor: "processor.checker.taplo",
    files: [("test.toml", "[section]\nkey = \"value\"\n")]);

/// A key without a value fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn taplo_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "taplo",
        "[processor.checker.taplo]\nsrc_dirs = [\".\"]\n",
        &[("test.toml", "[section]\nkey = \n")],
        "test.toml",
    );
}
