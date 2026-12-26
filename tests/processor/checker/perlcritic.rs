test_checker!(perlcritic, tool: "perlcritic", processor: "processor.checker.perlcritic",
    files: [("test.pl", "#!/usr/bin/perl\nuse strict;\nuse warnings;\nprint \"hello\\n\";\n")]);

/// Code before `use strict` fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn perlcritic_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "perlcritic",
        "[processor.checker.perlcritic]\nsrc_dirs = [\".\"]\n",
        &[("test.pl", "#!/usr/bin/perl\nprint \"hello\\n\";\n")],
        "test.pl",
    );
}
