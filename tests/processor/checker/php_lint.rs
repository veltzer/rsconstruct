test_checker!(php_lint, tool: "php", processor: "processor.checker.php_lint",
    files: [("test.php", "<?php\necho \"hello\";\n")]);

/// A file that does not parse fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn php_lint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "php",
        "[processor.checker.php_lint]\nsrc_dirs = [\".\"]\n",
        &[("test.php", "<?php\necho \"hello\"\n}\n")],
        "test.php",
    );
}
