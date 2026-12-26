test_checker!(shellcheck, tool: "shellcheck", processor: "processor.checker.shellcheck",
    files: [("test.sh", "#!/bin/bash\necho \"hello\"\n")]);

/// An unquoted expansion fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn shellcheck_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "shellcheck",
        "[processor.checker.shellcheck]\nsrc_dirs = [\".\"]\n",
        &[("test.sh", "#!/bin/bash\necho $1\n")],
        "test.sh",
    );
}
