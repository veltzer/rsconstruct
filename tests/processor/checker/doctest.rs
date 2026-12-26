test_checker!(doctest, tool: "python", processor: "processor.checker.doctest",
    files: [("example.py", "def add(a, b):\n    \"\"\"\n    >>> add(1, 2)\n    3\n    \"\"\"\n    return a + b\n")]);

/// A doctest whose expected output is wrong fails the build: a checker that accepted every file would pass
/// the tests above.
#[test]
fn doctest_rejects_a_bad_file() {
    crate::common::assert_checker_rejects(
        "python",
        "[processor.checker.doctest]\nsrc_dirs = [\".\"]\n",
        &[(
            "example.py",
            "def add(a, b):\n    \"\"\"\n    >>> add(1, 2)\n    4\n    \"\"\"\n    return a + b\n",
        )],
        "example.py",
    );
}
