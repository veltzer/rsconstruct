test_checker!(tidy, tool: "tidy", processor: "processor.checker.tidy",
    files: [("test.html", "<!DOCTYPE html>\n<html><head><title>Test</title></head><body><p>Hello</p></body></html>\n")]);

/// An element HTML does not have fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn tidy_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "tidy",
        "[processor.checker.tidy]\nsrc_dirs = [\".\"]\n",
        &[(
            "test.html",
            "<!DOCTYPE html>\n<html><head><title>Test</title></head><body><bogus>Hello</bogus></body></html>\n",
        )],
        "test.html",
    );
}
