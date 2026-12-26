use crate::common::run_rsconstruct_with_env;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const CONFIG: &str = "[processor.checker.isvglint]\nsrc_dirs = [\"img\"]\n";

/// A project with one SVG file under `img/`.
fn setup_project_with(config: &str, svg: &str) -> TempDir {
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    fs::write(temp_dir.path().join("rsconstruct.toml"), config)
        .expect("Failed to write rsconstruct.toml");
    fs::create_dir_all(temp_dir.path().join("img")).unwrap();
    fs::write(temp_dir.path().join("img/icon.svg"), svg).expect("Failed to write icon.svg");
    temp_dir
}

fn build(project_path: &Path) -> std::process::Output {
    run_rsconstruct_with_env(project_path, &["build"], &[("NO_COLOR", "1")])
}

fn combined_output(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn assert_passes(output: &std::process::Output, what: &str) {
    assert!(
        output.status.success(),
        "{what} must pass: {}",
        combined_output(output)
    );
}

fn assert_fails_with(output: &std::process::Output, what: &str, needle: &str) {
    assert!(!output.status.success(), "{what} must fail");
    let text = combined_output(output);
    assert!(
        text.contains(needle),
        "{what}: {needle:?} not reported: {text}"
    );
}

const VALID: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" role=\"img\" viewBox=\"0 0 24 24\">\n  <title>t</title>\n  <path d=\"M1 1\" fill=\"red\"/>\n</svg>\n";

#[test]
fn isvglint_valid_document() {
    let temp_dir = setup_project_with(CONFIG, VALID);
    assert_passes(&build(temp_dir.path()), "a well-formed SVG");
}

/// With no rules configured, only `valid` runs, as in svglint; its message
/// is fast-xml-parser's.
#[test]
fn isvglint_reports_malformed_xml() {
    let temp_dir = setup_project_with(CONFIG, "<svg>\n<g>\n<path d=\"M1 1\"/>\n</svg>\n");
    assert_fails_with(
        &build(temp_dir.path()),
        "a mismatched closing tag",
        "img/icon.svg: valid: Expected closing tag 'g' (opened in line 2, col 1) instead of closing tag 'svg'.",
    );
}

#[test]
fn isvglint_elm_rule() {
    let config = "[processor.checker.isvglint]\nsrc_dirs = [\"img\"]\n[processor.checker.isvglint.elm]\n\"svg > title\" = 1\n\"rect\" = false\n";
    let svg =
        "<svg xmlns=\"http://www.w3.org/2000/svg\">\n  <rect width=\"1\" height=\"1\"/>\n</svg>\n";
    let temp_dir = setup_project_with(config, svg);
    let output = build(temp_dir.path());
    assert_fails_with(
        &output,
        "a forbidden element",
        "img/icon.svg:2:3: elm: Element disallowed (<rect>)",
    );
    assert_fails_with(
        &output,
        "a missing element",
        "img/icon.svg: elm: Found 0 elements for 'svg > title', expected 1",
    );
}

#[test]
fn isvglint_attr_rule() {
    let config = "[processor.checker.isvglint]\nsrc_dirs = [\"img\"]\n[[processor.checker.isvglint.attr]]\n\"rule::selector\" = \"svg\"\n\"rule::whitelist\" = true\nxmlns = \"http://www.w3.org/2000/svg\"\nviewBox = { regex = \"^0 0 \\\\d+ \\\\d+$\" }\n";
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24\" width=\"24\"/>\n";
    let temp_dir = setup_project_with(config, svg);
    let output = build(temp_dir.path());
    assert_fails_with(
        &output,
        "a value not matching its pattern",
        "img/icon.svg:1:1: attr-1: Expected attribute 'viewBox' to match /^0 0 \\d+ \\d+$/, was \"0 0 24\" (<svg>)",
    );
    assert_fails_with(
        &output,
        "an attribute outside the whitelist",
        "Found extra attributes [\"width\"] with whitelisting enabled",
    );
}

#[test]
fn isvglint_valid_can_be_disabled() {
    let config = "[processor.checker.isvglint]\nsrc_dirs = [\"img\"]\nvalid = false\n";
    let temp_dir = setup_project_with(config, "<svg><g></svg>\n");
    assert_passes(
        &build(temp_dir.path()),
        "malformed XML with the valid rule off",
    );
}

#[test]
fn isvglint_rejects_bad_rules() {
    let config = "[processor.checker.isvglint]\nsrc_dirs = [\"img\"]\n[processor.checker.isvglint.elm]\n\"svg:root\" = true\n";
    let temp_dir = setup_project_with(config, VALID);
    assert_fails_with(
        &build(temp_dir.path()),
        "an unsupported selector",
        "unsupported pseudo-class :root",
    );
}

/// What `svglint --ci` reports for `files`, as `file: rule: message
/// (<element>)` lines.
///
/// svglint's reporter is made for a terminal: one `x <file>` line, then
/// under it `  x <rule> [<line>:<column>] <message>`, a message wrapped at
/// 80 columns onto lines indented to where it began, and the element on a
/// line of its own (`At node <path> (2:2)`). The lines are put back
/// together here. The position is dropped: it is 0-based and not always
/// the element's.
fn svglint_findings(project: &std::path::Path, files: &[String]) -> Vec<String> {
    fn is_position(word: &str) -> bool {
        word.split_once(':')
            .is_some_and(|(l, c)| l.parse::<u32>().is_ok() && c.parse::<u32>().is_ok())
    }
    let mut args = vec!["--ci", "--no-color"];
    args.extend(files.iter().map(String::as_str));
    let out = crate::common::run_tool(project, "svglint", &args);
    let mut findings: Vec<String> = Vec::new();
    let mut file = String::new();
    let mut indent = 0;
    for line in crate::common::output_lines(&out.stdout) {
        if line.starts_with('-') && line.contains(" Summary ") {
            break;
        }
        if let Some(name) = line.strip_prefix("x ") {
            file = name.to_string();
        } else if let Some(rest) = line.strip_prefix("  x ") {
            let (rule, rest) = rest.split_once(' ').expect("a finding has a message");
            let (position_len, message) = match rest.split_once(' ') {
                Some((position, message)) if is_position(position) => (position.len() + 1, message),
                _ => (0, rest),
            };
            indent = 4 + rule.len() + 1 + position_len;
            findings.push(format!("{file}: {rule}: {message}"));
        } else if line.len() > indent && line.starts_with("    ") {
            let continued = &line[indent..];
            let last = findings
                .last_mut()
                .expect("a continuation follows a finding");
            match continued.trim_start().strip_prefix("At node ") {
                Some(node) => {
                    let element = node.split(' ').next().expect("a node has a name");
                    last.push_str(" (");
                    last.push_str(element);
                    last.push(')');
                }
                None => last.push_str(continued),
            }
        }
    }
    findings
}

/// An isvglint line without the `:line:column` after the file name.
fn position_dropped(line: &str) -> String {
    let mut parts = line.splitn(4, ':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(file), Some(l), Some(c), Some(rest))
            if l.parse::<u32>().is_ok() && c.parse::<u32>().is_ok() =>
        {
            format!("{file}:{rest}")
        }
        _ => line.to_string(),
    }
}

/// The rules of the second differential run, as isvglint reads them.
const RULES_TOML: &str = r#"[processor.checker.isvglint]
src_dirs = ["src"]
[processor.checker.isvglint.elm]
"svg > title" = 1
"rect" = false
"svg > path" = [1, 3]
[[processor.checker.isvglint.attr]]
"rule::selector" = "svg"
"rule::whitelist" = true
xmlns = "http://www.w3.org/2000/svg"
viewBox = { regex = "^0 0 \\d+ \\d+$" }
[[processor.checker.isvglint.attr]]
"rule::selector" = "svg > path"
fill = ["red", "blue"]
d = true
"stroke?" = "none"
"#;

/// The same rules as svglint reads them.
const RULES_JS: &str = r#"export default {
    rules: {
        elm: { "svg > title": 1, "rect": false, "svg > path": [1, 3] },
        attr: [
            { "rule::selector": "svg", "rule::whitelist": true, xmlns: "http://www.w3.org/2000/svg", viewBox: /^0 0 \d+ \d+$/ },
            { "rule::selector": "svg > path", fill: ["red", "blue"], d: true, "stroke?": "none" },
        ],
    },
};
"#;

/// The processor reports what `svglint` prints for the engine's fixtures
/// (`src/engines/svglint/testdata`) with no rules configured, where only
/// `valid` runs: the same files fail with the same messages.
#[test]
fn isvglint_matches_svglint() {
    crate::common::require_tool("svglint");
    let (project, files) = crate::common::engine_fixture_project(
        "svglint",
        "[processor.checker.isvglint]\nsrc_dirs = [\"src\"]\n",
    );
    let expected = svglint_findings(project.path(), &files);
    let native: Vec<String> = crate::common::failed_product_lines(project.path())
        .iter()
        .map(|l| position_dropped(l))
        .collect();
    crate::common::assert_same_findings(&native, expected, 5);
}

/// The same under `elm` and `attr` rules, given to svglint as a
/// `.svglintrc.js` and to the processor as its config tables: the same
/// findings about the same elements.
#[test]
fn isvglint_rules_match_svglint() {
    crate::common::require_tool("svglint");
    let (project, files) = crate::common::engine_fixture_project("svglint", RULES_TOML);
    std::fs::write(project.path().join(".svglintrc.js"), RULES_JS).expect("write .svglintrc.js");
    let expected = svglint_findings(project.path(), &files);
    let mut native: Vec<String> = crate::common::failed_product_lines(project.path())
        .iter()
        .map(|l| position_dropped(l))
        .collect();
    native.sort();
    crate::common::assert_same_findings(&native, expected, 10);
}
