test_checker!(htmlhint, tool: "htmlhint", processor: "processor.checker.htmlhint",
    files: [("test.html", "<!DOCTYPE html>\n<html><head><title>Test</title></head><body></body></html>\n")]);

/// A document without a doctype fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn htmlhint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "htmlhint",
        "[processor.checker.htmlhint]\nsrc_dirs = [\".\"]\n",
        &[(
            "test.html",
            "<html><head><title>Test</title></head><body></body></html>\n",
        )],
        "test.html",
    );
}
