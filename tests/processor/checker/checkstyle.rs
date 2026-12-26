test_checker!(checkstyle, tool: "checkstyle", processor: "processor.checker.checkstyle",
    config: "[processor.checker.checkstyle]\nargs = [\"-c\", \"/google_checks.xml\"]\nsrc_dirs = [\".\"]\n",
    files: [("Test.java", "public class Test {\n    public static void main(String[] args) {\n    }\n}\n")]);

/// A class that does not parse fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn checkstyle_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "checkstyle",
        "[processor.checker.checkstyle]\nargs = [\"-c\", \"/google_checks.xml\"]\nsrc_dirs = [\".\"]\n",
        &[(
            "Test.java",
            "public class Test {\n    public static void main(String[] args) {\n",
        )],
        "Test.java",
    );
}
