test_checker!(biome, tool: "biome", processor: "processor.checker.biome",
    files: [("test.css", "a {\n\tcolor: red;\n}\n")]);

/// An unclosed block fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn biome_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "biome",
        "[processor.checker.biome]\nsrc_dirs = [\".\"]\n",
        &[("test.css", "a {\n\tcolor: red;\n")],
        "test.css",
    );
}
