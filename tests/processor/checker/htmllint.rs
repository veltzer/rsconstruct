test_checker!(htmllint, tool: "htmllint", processor: "processor.checker.htmllint",
    files: [(".htmllintrc", "{}\n"), ("test.html", "<!DOCTYPE html>\n<html><head><title>Test</title></head><body></body></html>\n")]);

/// htmllint reads `.htmllintrc` from the working directory, so it is an
/// input when it exists.
#[test]
fn htmllint_default_dep_auto_tracks_htmllintrc() {
    let defconfig = crate::common::processor_defconfig("processor.checker.htmllint");
    assert_eq!(defconfig["dep_auto"], serde_json::json!([".htmllintrc"]));
}

/// A duplicate id and an image without `alt` fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn htmllint_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "htmllint",
        "[processor.checker.htmllint]\nsrc_dirs = [\".\"]\n",
        &[
            (".htmllintrc", "{}\n"),
            (
                "test.html",
                "<!DOCTYPE html>\n<html><head><title>Test</title></head><body><img src=\"a.png\"><div id=\"x\"></div><div id=\"x\"></div></body></html>\n",
            ),
        ],
        "test.html",
    );
}
