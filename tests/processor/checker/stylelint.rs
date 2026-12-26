test_checker!(stylelint, tool: "stylelint", processor: "processor.checker.stylelint",
    files: [(".stylelintrc.json", "{\"rules\": {}}\n"), ("test.css", "body {\n  color: red;\n}\n")]);

/// An invalid hex colour, with the rule on fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn stylelint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "stylelint",
        "[processor.checker.stylelint]\nsrc_dirs = [\".\"]\n",
        &[
            (
                ".stylelintrc.json",
                "{\"rules\": {\"color-no-invalid-hex\": true}}\n",
            ),
            ("test.css", "body {\n  color: #zzz;\n}\n"),
        ],
        "test.css",
    );
}
