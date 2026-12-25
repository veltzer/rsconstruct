use crate::config::variables::{
    extract_var_names, remove_vars_section, substitute_variables, value_to_toml_inline,
};

// Tests for value_to_toml_inline

#[test]
fn value_to_toml_inline_string() {
    let value = toml::Value::String("hello".into());
    assert_eq!(value_to_toml_inline(&value), "\"hello\"");
}

#[test]
fn value_to_toml_inline_string_with_quotes() {
    let value = toml::Value::String("say \"hello\"".into());
    assert_eq!(value_to_toml_inline(&value), "\"say \\\"hello\\\"\"");
}

#[test]
fn value_to_toml_inline_string_with_backslash() {
    let value = toml::Value::String("path\\to\\file".into());
    assert_eq!(value_to_toml_inline(&value), "\"path\\\\to\\\\file\"");
}

#[test]
fn value_to_toml_inline_integer() {
    let value = toml::Value::Integer(42);
    assert_eq!(value_to_toml_inline(&value), "42");
}

#[test]
fn value_to_toml_inline_negative_integer() {
    let value = toml::Value::Integer(-123);
    assert_eq!(value_to_toml_inline(&value), "-123");
}

#[test]
fn value_to_toml_inline_float() {
    let value = toml::Value::Float(2.72);
    assert_eq!(value_to_toml_inline(&value), "2.72");
}

#[test]
fn value_to_toml_inline_boolean_true() {
    let value = toml::Value::Boolean(true);
    assert_eq!(value_to_toml_inline(&value), "true");
}

#[test]
fn value_to_toml_inline_boolean_false() {
    let value = toml::Value::Boolean(false);
    assert_eq!(value_to_toml_inline(&value), "false");
}

#[test]
fn value_to_toml_inline_array_of_strings() {
    let value = toml::Value::Array(vec![
        toml::Value::String("a".into()),
        toml::Value::String("b".into()),
        toml::Value::String("c".into()),
    ]);
    assert_eq!(value_to_toml_inline(&value), "[\"a\", \"b\", \"c\"]");
}

#[test]
fn value_to_toml_inline_array_of_integers() {
    let value = toml::Value::Array(vec![
        toml::Value::Integer(1),
        toml::Value::Integer(2),
        toml::Value::Integer(3),
    ]);
    assert_eq!(value_to_toml_inline(&value), "[1, 2, 3]");
}

#[test]
fn value_to_toml_inline_empty_array() {
    let value = toml::Value::Array(vec![]);
    assert_eq!(value_to_toml_inline(&value), "[]");
}

#[test]
fn value_to_toml_inline_table() {
    let mut table = toml::map::Map::new();
    table.insert("key".into(), toml::Value::String("value".into()));
    let value = toml::Value::Table(table);
    assert_eq!(value_to_toml_inline(&value), "{ \"key\" = \"value\" }");
}

// Tests for remove_vars_section

#[test]
fn remove_vars_section_basic() {
    let content = "[vars]\nfoo = \"bar\"\n\n[other]\nkey = \"value\"\n";
    let result = remove_vars_section(content).unwrap();
    assert!(!result.contains("[vars]"));
    assert!(!result.contains("foo = \"bar\""));
    assert!(result.contains("[other]"));
    assert!(result.contains("key = \"value\""));
}

/// The header of the table after `[vars]` may be indented; it is not part
/// of the section.
#[test]
fn remove_vars_section_keeps_an_indented_next_header() {
    let content = "[a]\nx = 1\n[vars]\nv = 2\n  [b]\ny = 3\n";
    let result = remove_vars_section(content).unwrap();
    assert_eq!(result, "[a]\nx = 1\n\n\n  [b]\ny = 3\n");
}

/// A table's keys are written quoted, so a key with a dot or a space
/// survives as one key.
#[test]
fn value_to_toml_inline_quotes_table_keys() {
    let value: toml::Value = toml::from_str("t = { \"a.b\" = 1, \"c d\" = 2 }").unwrap();
    let inline = value_to_toml_inline(&value["t"]);
    let back: toml::Value = toml::from_str(&format!("t = {inline}")).unwrap();
    assert_eq!(back, value);
}

#[test]
fn remove_vars_section_at_end() {
    let content = "[other]\nkey = \"value\"\n\n[vars]\nfoo = \"bar\"\n";
    let result = remove_vars_section(content).unwrap();
    assert!(!result.contains("[vars]"));
    assert!(!result.contains("foo = \"bar\""));
    assert!(result.contains("[other]"));
    assert!(result.contains("key = \"value\""));
}

#[test]
fn remove_vars_section_no_vars() {
    let content = "[other]\nkey = \"value\"\n";
    let result = remove_vars_section(content).unwrap();
    assert_eq!(result, "[other]\nkey = \"value\"\n");
}

#[test]
fn remove_vars_section_multiple_vars() {
    let content = "[vars]\nfoo = \"bar\"\nbaz = [1, 2, 3]\n\n[other]\nkey = \"value\"\n";
    let result = remove_vars_section(content).unwrap();
    assert!(!result.contains("[vars]"));
    assert!(!result.contains("foo = \"bar\""));
    assert!(!result.contains("baz = [1, 2, 3]"));
    assert!(result.contains("[other]"));
}

/// Blanked (not deleted) vars lines keep every following line at its original
/// line number, so provenance spans stay correct.
#[test]
fn remove_vars_section_preserves_line_numbers() {
    let content = "[vars]\nfoo = \"bar\"\n\n[other]\nkey = \"value\"\n";
    let result = remove_vars_section(content).unwrap();
    let lines: Vec<&str> = result.lines().collect();
    assert_eq!(lines.len(), 5, "line count must be unchanged");
    assert_eq!(lines[3], "[other]", "[other] must stay on line 4");
    assert_eq!(lines[4], "key = \"value\"", "key must stay on line 5");
}

/// A var referencing another var must resolve regardless of definition order
/// (previously only alphabetically-earlier references happened to work).
#[test]
fn substitute_variables_nested_reference_any_order() {
    let content = "[vars]\nb = \"x\"\nz = \"${b}\"\n\n[other]\nkey = \"${z}\"\n";
    let result = substitute_variables(content).unwrap();
    assert!(
        result.contains("key = \"x\""),
        "nested var must resolve: {result}"
    );
    assert!(
        !result.contains("${"),
        "no raw references may remain: {result}"
    );
}

/// A reference cycle in [vars] must be a clear error, not a hang.
#[test]
fn substitute_variables_cycle_errors() {
    let content = "[vars]\na = \"${b}\"\nb = \"${a}\"\n\n[other]\nkey = \"${a}\"\n";
    let err = substitute_variables(content).unwrap_err();
    assert!(
        err.to_string().contains("cycle"),
        "should mention cycle: {err}"
    );
}

/// `${...}` inside a comment must not fail the undefined-variable check.
#[test]
fn substitute_variables_ignores_comments() {
    let content = "# example: x = \"${my_var}\"\n[other]\nkey = \"value\"\n";
    let result = substitute_variables(content).unwrap();
    assert!(result.contains("key = \"value\""));
}

/// Provenance reports user-set fields as `rsconstruct.toml:<line>`, and it
/// walks the *substituted* text. If substitution changed the line count,
/// every reported line number after the substitution point would be wrong.
/// This pins the whole-pipeline invariant across the value shapes most likely
/// to break it: a multi-element array, a table, and strings containing real
/// newlines and tabs.
#[test]
fn line_preservation_invariant_holds() {
    let content = concat!(
        "[vars]\n",
        "dirs = [\"a\", \"b\", \"c\"]\n",
        "multiline = \"one\\ntwo\\nthree\"\n",
        "tbl = { x = 1, y = 2 }\n",
        "\n",
        "[processor.checker.ruff]\n",
        "src_dirs = \"${dirs}\"\n",
        "note = \"${multiline}\"\n",
        "opts = \"${tbl}\"\n",
    );
    let before = content.lines().count();
    let result = substitute_variables(content).unwrap();
    assert_eq!(
        result.lines().count(),
        before,
        "substitution changed the line count, which silently corrupts every \
         provenance line number below the change:\n{result}"
    );
    // And the substituted values must still be on their original lines.
    let lines: Vec<&str> = result.lines().collect();
    assert!(
        lines[6].contains("[\"a\", \"b\", \"c\"]"),
        "line 7 was: {}",
        lines[6]
    );
    assert!(
        !lines[7].contains('\n'),
        "embedded newline leaked into the output"
    );
    assert!(
        lines[7].contains("\\n"),
        "newlines must be escaped, line 8 was: {}",
        lines[7]
    );
}

/// The blanking half of the same invariant, isolated: `remove_vars_section`
/// must blank the `[vars]` lines rather than delete them.
#[test]
fn remove_vars_section_preserves_line_count() {
    let content =
        "[vars]\na = \"1\"\nb = \"2\"\n\n[processor.checker.ruff]\nsrc_dirs = [\"src\"]\n";
    let before = content.lines().count();
    let result = remove_vars_section(content).unwrap();
    assert_eq!(
        result.lines().count(),
        before,
        "vars removal must not shift lines"
    );
    assert!(
        !result.contains("[vars]"),
        "the section header must be gone"
    );
    // The surviving section must still be at its original line index.
    let lines: Vec<&str> = result.lines().collect();
    assert_eq!(
        lines[4], "[processor.checker.ruff]",
        "line 5 moved: {lines:?}"
    );
}

/// `value_to_toml_inline` is the function that would break the invariant
/// first, so assert its no-newline contract directly over every value shape.
#[test]
fn value_to_toml_inline_never_emits_newlines() {
    let cases = vec![
        toml::Value::String("has\nnewline\rand\ttab".to_string()),
        toml::Value::Array(vec![
            toml::Value::String("a\nb".to_string()),
            toml::Value::Integer(2),
        ]),
        toml::Value::Table({
            let mut t = toml::map::Map::new();
            t.insert("k".to_string(), toml::Value::String("v\nw".to_string()));
            t
        }),
        toml::Value::Boolean(true),
        toml::Value::Integer(42),
    ];
    for case in cases {
        let out = value_to_toml_inline(&case);
        assert!(
            !out.contains('\n') && !out.contains('\r'),
            "value_to_toml_inline emitted a line break for {case:?}: {out:?}"
        );
    }
}

// Tests for extract_var_names

/// Order is not part of the contract — the names are only ever used for
/// membership tests in the undefined-variable check.
fn sorted_var_names(content: &str) -> Vec<String> {
    let mut names = extract_var_names(content);
    names.sort();
    names
}

#[test]
fn extract_var_names_basic() {
    let content = "[vars]\nfoo = \"bar\"\nbaz = [1, 2]\n\n[other]\nkey = \"value\"\n";
    assert_eq!(sorted_var_names(content), vec!["baz", "foo"]);
}

/// A multi-line array whose items contain `=` must not contribute bogus
/// names. The old line-based scanner split each line on the first `=` and
/// recorded `"a` as a variable, which made the undefined-variable check
/// too permissive — a genuinely undefined `${a}` would pass.
#[test]
fn extract_var_names_ignores_equals_inside_array_items() {
    let content = "[vars]\npatterns = [\n  \"a=b\",\n  \"c=d\",\n]\nreal = \"x\"\n";
    assert_eq!(sorted_var_names(content), vec!["patterns", "real"]);
}

/// The consequence of the above, end to end: `${a}` is undefined even
/// though an array item happens to start with `a=`.
#[test]
fn equals_in_array_item_does_not_define_a_variable() {
    let content = "[vars]\npatterns = [\n  \"a=b\",\n]\n\n[processor.generator.tera]\nsrc_dirs = [\"${a}\"]\n";
    let err = substitute_variables(content).unwrap_err().to_string();
    assert!(
        err.contains("Undefined variable"),
        "expected undefined-variable error, got: {err}"
    );
}

#[test]
fn extract_var_names_no_vars_section() {
    let content = "[other]\nkey = \"value\"\n";
    let names = extract_var_names(content);
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn extract_var_names_empty_vars_section() {
    let content = "[vars]\n\n[other]\nkey = \"value\"\n";
    let names = extract_var_names(content);
    assert!(names.is_empty(), "{names:?}");
}

#[test]
fn extract_var_names_with_comments() {
    let content = "[vars]\n# This is a comment\nfoo = \"bar\"\n# Another comment\nbaz = 42\n";
    assert_eq!(sorted_var_names(content), vec!["baz", "foo"]);
}

#[test]
fn extract_var_names_with_whitespace() {
    let content = "[vars]\n  foo   =   \"bar\"\n\tbaz\t=\t42\n";
    assert_eq!(sorted_var_names(content), vec!["baz", "foo"]);
}

// Tests for substitute_variables

#[test]
fn substitute_variables_string() {
    let content = "[vars]\nmy_dir = \"templates\"\n\n[processor]\nsome_field = \"${my_dir}\"\n";
    let result = substitute_variables(content).expect("variable substitution failed");
    assert!(result.contains("some_field = \"templates\""));
    assert!(!result.contains("${my_dir}"));
    assert!(!result.contains("[vars]"));
}

#[test]
fn substitute_variables_array() {
    let content = "[vars]\nexcludes = [\"/a/\", \"/b/\"]\n\n[processor]\nsrc_exclude_dirs = \"${excludes}\"\n";
    let result = substitute_variables(content).expect("variable substitution failed");
    assert!(result.contains("src_exclude_dirs = [\"/a/\", \"/b/\"]"));
    assert!(!result.contains("${excludes}"));
}

#[test]
fn substitute_variables_multiple_uses() {
    let content = "[vars]\nval = \"shared\"\n\n[a]\nx = \"${val}\"\n\n[b]\ny = \"${val}\"\n";
    let result = substitute_variables(content).expect("variable substitution failed");
    assert!(result.contains("x = \"shared\""));
    assert!(result.contains("y = \"shared\""));
}

#[test]
fn substitute_variables_no_vars_section() {
    let content = "[processor]\nsome_field = \"src\"\n";
    let result = substitute_variables(content).expect("variable substitution failed");
    assert_eq!(result, content);
}

#[test]
fn substitute_variables_undefined_error() {
    let content = "[processor]\nsome_field = \"${undefined}\"\n";
    let result = substitute_variables(content);
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("Undefined variable"));
    assert!(err.contains("undefined"));
}

#[test]
fn substitute_variables_undefined_with_vars_section() {
    let content = "[vars]\nfoo = \"bar\"\n\n[processor]\nx = \"${foo}\"\ny = \"${missing}\"\n";
    let result = substitute_variables(content);
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("missing"));
}

#[test]
fn substitute_variables_integer() {
    let content = "[vars]\ncount = 42\n\n[processor]\nvalue = \"${count}\"\n";
    let result = substitute_variables(content).expect("variable substitution failed");
    assert!(result.contains("value = 42"));
}

#[test]
fn substitute_variables_boolean() {
    let content = "[vars]\nenabled = true\n\n[processor]\nflag = \"${enabled}\"\n";
    let result = substitute_variables(content).expect("variable substitution failed");
    assert!(result.contains("flag = true"));
}

// Tests for the pre-construction config validators. These are the pass that
// runs before any processor or analyzer is created, so regressions here would
// push schema errors past config-load and into the Builder where they produce
// worse messages.

/// The messages of the analyzer validator's issues: what these tests read.
fn validate_analyzer_fields_raw(raw: &toml::Value) -> Vec<String> {
    crate::config::validate_analyzer_fields_raw(raw)
        .into_iter()
        .map(|issue| issue.message)
        .collect()
}

/// The messages of the processor validator's issues.
fn validate_processor_fields_raw(raw: &toml::Value) -> Vec<String> {
    crate::config::validate_processor_fields_raw(raw)
        .into_iter()
        .map(|issue| issue.message)
        .collect()
}

/// Each issue names the key it is about, which is what gets it a file and
/// a line: the field for a field mistake, the section for a missing field's
/// neighbours or a section-level mistake.
#[test]
fn validator_issues_carry_the_key_path() {
    let raw = toml_of(
        "[processor.checker.ruff]\nbogus = 1\n\n[processor.checker.pylint.core]\nmax_jobs = 0\n\n[processor.checker.nosuch]\n\n[analyzer.python]\nenabeld = false\n\n[analyzer.cpp.kernel]\ntypo = 1\n",
    );
    let mut paths: Vec<String> = crate::config::validate_processor_fields_raw(&raw)
        .into_iter()
        .chain(crate::config::validate_analyzer_fields_raw(&raw))
        .map(|issue| issue.path.join("/"))
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "analyzer/cpp/kernel/typo",
            "analyzer/python/enabeld",
            "processor/checker/nosuch",
            "processor/checker/pylint/core/max_jobs",
            "processor/checker/ruff/bogus",
        ]
    );
}

fn toml_of(s: &str) -> toml::Value {
    toml::from_str(s).expect("test fixture must be valid TOML")
}

#[test]
fn analyzer_validator_accepts_known_fields() {
    let raw = toml_of("[analyzer.python]\nenabled = false\n");
    let errors = validate_analyzer_fields_raw(&raw);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
}

#[test]
fn analyzer_validator_accepts_empty_section() {
    // `[analyzer.python]` with no fields is valid — everything defaults.
    let raw = toml_of("[analyzer.python]\n");
    let errors = validate_analyzer_fields_raw(&raw);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
}

#[test]
fn analyzer_validator_rejects_unknown_type() {
    let raw = toml_of("[analyzer.nonsense]\n");
    let errors = validate_analyzer_fields_raw(&raw);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("nonsense"));
    assert!(errors[0].contains("unknown analyzer type"));
}

#[test]
fn analyzer_validator_rejects_unknown_field() {
    let raw = toml_of("[analyzer.python]\nenabeld = false\n");
    let errors = validate_analyzer_fields_raw(&raw);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("enabeld"));
    assert!(errors[0].contains("unknown field"));
    // Error should list valid fields to help the user fix it.
    assert!(errors[0].contains("enabled"));
}

#[test]
fn analyzer_validator_collects_multiple_errors() {
    let raw = toml_of(
        r"
[analyzer.python]
enabeld = false

[analyzer.nonsense]
",
    );
    let errors = validate_analyzer_fields_raw(&raw);
    assert!(
        errors.len() >= 2,
        "expected multiple errors, got: {errors:?}"
    );
    assert!(errors.iter().any(|e| e.contains("enabeld")));
    assert!(errors.iter().any(|e| e.contains("nonsense")));
}

#[test]
fn analyzer_validator_handles_multi_instance() {
    // `[analyzer.cpp.kernel]` and `[analyzer.cpp.userspace]` — multi-instance
    // syntax. Each sub-section must still reject unknown fields.
    let raw = toml_of(
        r#"
[analyzer.cpp.kernel]
include_paths = ["kernel/include"]

[analyzer.cpp.userspace]
typo_field = true
"#,
    );
    let errors = validate_analyzer_fields_raw(&raw);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("typo_field"));
    assert!(errors[0].contains("analyzer.cpp.userspace"));
}

#[test]
fn analyzer_validator_is_noop_without_analyzer_section() {
    let raw = toml_of("[processor.checker.ruff]\nsrc_dirs = [\".\"]\n");
    let errors = validate_analyzer_fields_raw(&raw);
    assert!(errors.is_empty(), "{errors:?}");
}

// Tests for merge_toml_values (how rsconstruct.toml is laid over the user config)

use crate::config::merge_toml_values;

#[test]
fn merge_tables_recursively() {
    let mut base = toml_of("[processor.checker.mypy]\nsrc_dirs = [\"src\"]\nbatch = true\n");
    let overlay = toml_of("[processor.checker.mypy]\nbatch = false\n");
    merge_toml_values(&mut base, overlay);
    let mypy = base
        .get("processor")
        .unwrap()
        .get("checker")
        .unwrap()
        .get("mypy")
        .unwrap();
    // Untouched key survives; overlaid key is replaced.
    assert_eq!(mypy.get("src_dirs").unwrap().as_array().unwrap().len(), 1);
    assert_eq!(mypy.get("batch").unwrap().as_bool(), Some(false));
}

#[test]
fn merge_arrays_replace_wholesale() {
    let mut base = toml_of("[processor.checker.ruff]\nsrc_dirs = [\"src\", \"config\"]\n");
    let overlay = toml_of("[processor.checker.ruff]\nsrc_dirs = [\"scripts\"]\n");
    merge_toml_values(&mut base, overlay);
    let dirs = base
        .get("processor")
        .unwrap()
        .get("checker")
        .unwrap()
        .get("ruff")
        .unwrap()
        .get("src_dirs")
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(dirs, vec![toml::Value::String("scripts".into())]);
}

#[test]
fn merge_adds_overlay_only_sections() {
    let mut base = toml_of("[processor.generator.tera]\n");
    let overlay = toml_of(
        "[dependencies]\npip = [\"requests\"]\n\n[processor.checker.ruff]\nsrc_dirs = [\"src\"]\n",
    );
    merge_toml_values(&mut base, overlay);
    assert!(base.get("dependencies").is_some());
    let processor = base.get("processor").unwrap();
    assert!(processor.get("generator").unwrap().get("tera").is_some());
    assert!(processor.get("checker").unwrap().get("ruff").is_some());
}

#[test]
fn merge_scalar_replaces_scalar() {
    let mut base = toml_of("[build]\noutput_dir = \"out\"\n");
    let overlay = toml_of("[build]\noutput_dir = \"dist\"\n");
    merge_toml_values(&mut base, overlay);
    assert_eq!(
        base.get("build")
            .unwrap()
            .get("output_dir")
            .unwrap()
            .as_str(),
        Some("dist")
    );
}

#[test]
fn processor_and_analyzer_validators_are_independent() {
    // Processor errors and analyzer errors must both be reported — neither
    // short-circuits the other. This is the regression that would return if
    // somebody changed `Config::load` to `?` on the first validator.
    let raw = toml_of(
        r#"
[processor.checker.ruff]
unknown_proc_field = "x"

[analyzer.python]
enabeld = false
"#,
    );
    let proc_errors = validate_processor_fields_raw(&raw);
    let analyzer_errors = validate_analyzer_fields_raw(&raw);
    assert!(
        !proc_errors.is_empty(),
        "processor validator should have caught something"
    );
    assert!(
        !analyzer_errors.is_empty(),
        "analyzer validator should have caught something"
    );
}

/// A reference embedded in a larger string ("${base}/src") can't be
/// substituted (only whole quoted values are) — it must be a config error,
/// not a silent literal pass-through.
#[test]
fn substitute_variables_rejects_partial_references() {
    let content =
        "[vars]\nbase = \"proj\"\n\n[processor.generator.tera]\nsrc_dirs = [\"${base}/src\"]\n";
    let err = substitute_variables(content).unwrap_err();
    assert!(
        err.to_string().contains("entire quoted value"),
        "expected the partial-reference error, got: {err}"
    );
}

/// A partial reference to an *undefined* variable must also error — before
/// the residual scan it flowed through silently.
#[test]
fn substitute_variables_rejects_partial_undefined_references() {
    let content = "[processor.generator.tera]\nsrc_dirs = [\"${nope}/src\"]\n";
    let err = substitute_variables(content).unwrap_err();
    assert!(
        err.to_string().contains("Unresolved variable reference"),
        "expected the residual-reference error, got: {err}"
    );
}

// Schema tests.
//
// The field schema is the plugin's FieldSpec list — known/checksum/must
// fields, descriptions, and expected types are all projections of it, so
// the old cross-list drift class (dead type arms, checksum entries naming
// removed fields, undocumented fields) is impossible by construction. The
// properties that remain checkable are the ones the data itself can get
// wrong.

use crate::config::SCAN_CONFIG_FIELDS;
use crate::registries::processor::all_plugins;

/// Every processor describes itself: `processor info` and `processor list`
/// show the description, and a blank one leaves the user guessing.
#[test]
fn every_processor_has_a_description() {
    let blank: Vec<String> = all_plugins()
        .filter(|p| p.description.trim().is_empty())
        .map(crate::registries::ProcessorPlugin::pname)
        .collect();
    assert_eq!(
        blank,
        Vec::<String>::new(),
        "processors without a description"
    );
}

/// Python linters and iluacheck judge a file by its path as well as its
/// content (per-file-ignores, module names, luacheck's `files[...]`
/// overrides), and the three `generic` processors run a user's command
/// that is handed the paths. Single-file compilers can embed source paths
/// through file!() or __FILE__. All default to path-sensitive cache keys.
#[test]
fn path_sensitive_processors_default_output_depends_on_input_name() {
    let resolve = |pname: &str, user: &str| {
        let mut value = toml_of(user);
        let mut prov = crate::config::ProvenanceMap::new();
        crate::config::apply_processor_defaults(pname, &mut value, &mut prov);
        value
            .get(crate::config::OUTPUT_DEPENDS_ON_INPUT_NAME)
            .and_then(toml::Value::as_bool)
    };
    for pname in [
        "processor.checker.ruff",
        "processor.checker.pylint",
        "processor.checker.mypy",
        "processor.checker.iluacheck",
        "processor.generator.cc_single_file",
        "processor.generator.rust_single_file",
        "processor.explicit.generic",
        "processor.generator.generic",
        "processor.mass_generator.generic",
    ] {
        assert_eq!(resolve(pname, ""), Some(true), "{pname} default");
        assert_eq!(
            resolve(pname, "output_depends_on_input_name = false"),
            Some(false),
            "{pname} must keep the user's value"
        );
    }
    assert_eq!(
        resolve("processor.checker.black", ""),
        None,
        "black has no path-dependent rules"
    );
}

/// `FieldSpec` entries must be well-formed: non-empty name, non-empty doc
/// (a blank doc is a blank cell in `processor defconfig`), no duplicate
/// names within a plugin, and no collision with scan fields (scan fields
/// are validated generically; a spec shadowing one would create two
/// authorities for its type).
#[test]
fn every_field_spec_is_well_formed() {
    let mut bad: Vec<String> = Vec::new();
    for plugin in all_plugins() {
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for spec in plugin.fields {
            if spec.name.is_empty() {
                bad.push(format!("{}: empty field name", plugin.name));
            }
            if spec.doc.is_empty() {
                bad.push(format!("{}.{}: empty doc", plugin.name, spec.name));
            }
            if !seen.insert(spec.name) {
                bad.push(format!(
                    "{}.{}: duplicate FieldSpec",
                    plugin.name, spec.name
                ));
            }
            if SCAN_CONFIG_FIELDS.contains(&spec.name) {
                bad.push(format!(
                    "{}.{}: FieldSpec shadows a scan field",
                    plugin.name, spec.name
                ));
            }
        }
        for omitted in plugin.omit_standard_fields {
            use crate::config::KnownFields as _;
            if !crate::config::StandardConfig::known_fields().contains(omitted) {
                bad.push(format!(
                    "{}: omit_standard_fields names non-standard field '{omitted}'",
                    plugin.name
                ));
            }
        }
    }
    bad.sort();
    assert!(bad.is_empty(), "malformed FieldSpec entries: {bad:#?}");
}

/// The standard field names a processor file's doc comment lists after
/// "Unused `StandardConfig` fields:", up to the end of that sentence; empty
/// when the file has no such sentence. Words in the sentence that are not
/// standard fields ("and the scan fields") are ignored.
fn documented_unused_standard_fields(source: &str) -> Vec<String> {
    use crate::config::KnownFields as _;
    const PHRASE: &str = "Unused `StandardConfig` fields:";
    let prose: String = source
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("///"))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    let Some(at) = prose.find(PHRASE) else {
        return Vec::new();
    };
    let sentence = prose[at + PHRASE.len()..].split('.').next().unwrap_or("");
    sentence
        .split(',')
        .map(|word| word.trim().trim_start_matches("and ").trim_matches('`'))
        .filter(|word| crate::config::StandardConfig::known_fields().contains(word))
        .map(str::to_string)
        .collect()
}

/// `omit_standard_fields` is the one statement of which standard fields a
/// processor never reads, and two other places must agree with it. The
/// field table of `processor defconfig`/`processor info` must not show an
/// omitted field: the validator rejects it, so the table would advertise a
/// knob that cannot be set (it used to show `batch` and `dep_auto` for
/// every processor). And a processor file's own doc comment must not call
/// a field unused while the plugin still accepts it: five processors said
/// "Unused `StandardConfig` fields: command, formats, `output_dir`" over
/// an empty `omit_standard_fields`, so the fields were silently ignored.
///
/// `batch` has a third authority: the executor reads it only when the
/// plugin's `supports_batch` is true (`effective_supports_batch`), so a
/// plugin that cannot batch must omit the field and one that can must
/// keep it.
#[test]
fn omitted_standard_fields_are_neither_shown_nor_merely_documented() {
    let mut bad: Vec<String> = Vec::new();
    for plugin in all_plugins() {
        let pname = plugin.pname();
        let omits_batch = plugin.omit_standard_fields.contains(&"batch");
        if plugin.supports_batch && omits_batch {
            bad.push(format!(
                "{pname}: supports_batch is true but omit_standard_fields lists 'batch'"
            ));
        }
        if !plugin.supports_batch && !omits_batch {
            bad.push(format!(
                "{pname}: supports_batch is false, so 'batch' is never read and must be omitted"
            ));
        }
        for field in crate::builder::processor::processor_fields(&pname) {
            if plugin.omit_standard_fields.contains(&field.name) {
                bad.push(format!(
                    "{pname}: field table shows omitted field '{}'",
                    field.name
                ));
            }
        }
        let source_file = format!(
            "src/processor/{}/{}.rs",
            docs_dir_for(plugin.processor_type),
            plugin.name
        );
        let source = std::fs::read_to_string(&source_file)
            .unwrap_or_else(|e| panic!("{pname}: cannot read {source_file}: {e}"));
        for field in documented_unused_standard_fields(&source) {
            if !plugin.omit_standard_fields.contains(&field.as_str()) {
                bad.push(format!(
                    "{pname}: doc comment calls '{field}' unused but omit_standard_fields \
                     does not list it, so the validator still accepts it"
                ));
            }
        }
    }
    bad.sort();
    assert!(
        bad.is_empty(),
        "omit_standard_fields disagreements: {bad:#?}"
    );
}

/// `processor defconfig` shows `batch` twice: in the field table and in the
/// `--json` defaults, and the two must agree. Both must also state the
/// effective default, i.e. what the executor does when the user sets
/// nothing: a plugin whose `supports_batch` is false never batches, so it
/// shows no `batch` field at all, and one that can batch shows the boolean
/// default its config carries (`true`, or `false` where the plugin's
/// defaults turn batching off, as cppcheck's do). The table used to say
/// `false` for `processor.generator.a2x` while the JSON said `true`.
#[test]
fn defconfig_table_and_json_agree_on_batch() {
    let mut bad: Vec<String> = Vec::new();
    for plugin in all_plugins() {
        let pname = plugin.pname();
        let json = crate::builder::processor::defconfig_value(&pname)
            .unwrap_or_else(|e| panic!("{pname}: no default config: {e:#}"));
        let json_batch = json.get("batch").cloned();
        let table_batch = crate::builder::processor::processor_fields(&pname)
            .into_iter()
            .find(|f| f.name == "batch")
            .map(|f| f.default);
        if table_batch != json_batch.clone().map(Some) {
            bad.push(format!(
                "{pname}: table batch default is {table_batch:?}, JSON says {json_batch:?}"
            ));
        }
        match (plugin.supports_batch, &json_batch) {
            (false, None) | (true, Some(serde_json::Value::Bool(_))) => {}
            (supports, shown) => bad.push(format!(
                "{pname}: supports_batch is {supports} but the batch default shown is {shown:?}"
            )),
        }
    }
    assert!(bad.is_empty(), "batch default disagreements: {bad:#?}");
}

/// The `docs/src/processor/` subdirectory holding the pages of one
/// processor type. Pages are grouped by type, so a page filed under the
/// wrong type counts as missing.
fn docs_dir_for(processor_type: crate::processor::ProcessorType) -> &'static str {
    use crate::processor::ProcessorType;
    match processor_type {
        ProcessorType::Checker => "checker",
        ProcessorType::Generator => "generator",
        ProcessorType::Explicit => "explicit",
        ProcessorType::MassGenerator => "mass_generator",
    }
}

/// `processor defconfig` must produce every plugin's real defaults. After
/// names became `processor.<type>.<name>`, `defconfig_json` kept passing the
/// plugin's short name into the defaults machinery, which is keyed by full
/// names: every default came back empty, and in debug builds the
/// undeclared-field guard panicked for marp. Pin one visible default per
/// processor type alongside the "resolves at all" check.
#[test]
fn defconfig_applies_defaults_for_every_plugin() {
    for plugin in all_plugins() {
        let pname = plugin.pname();
        let json = ProcessorConfig::defconfig_json(&pname)
            .unwrap_or_else(|| panic!("{pname}: defconfig_json returned None"));
        serde_json::from_str::<serde_json::Value>(&json)
            .unwrap_or_else(|e| panic!("{pname}: defconfig is not JSON: {e}"));
    }
    let field = |pname: &str, key: &str| -> serde_json::Value {
        let json = ProcessorConfig::defconfig_json(pname).unwrap();
        serde_json::from_str::<serde_json::Value>(&json).unwrap()[key].clone()
    };
    assert_eq!(field("processor.checker.ruff", "command"), "ruff");
    assert_eq!(
        field("processor.generator.marp", "output_dir"),
        "out/processor.generator.marp"
    );
    assert_eq!(
        field("processor.mass_generator.sphinx", "command"),
        "sphinx-build"
    );
}

/// A processor is one file — but three touch-points necessarily live
/// outside it, and nothing but this test enforces them: the docs page, the
/// integration test file, and (checked separately below) the `mod`
/// declaration. A missing docs page or test file is invisible to the
/// compiler; `prettier` once shipped silently half-registered exactly this
/// way. Every processor has its docs page, so that check has no exceptions;
/// grandfathered test-file gaps are allowlisted — shrink that list, never
/// grow it. An allowlisted processor that has gained its test file fails
/// too: the entry is stale and must go, or the list silently stops
/// shrinking (`cpplint` and `explicit.generic` sat on it with their test
/// files in place).
#[test]
fn every_plugin_has_docs_and_tests() {
    const TESTS_ALLOWLIST: &[&str] = &[
        "processor.checker.checkpatch",
        "processor.generator.chromium",
        "processor.checker.encoding",
        "processor.checker.ijq",
        "processor.checker.ijsonlint",
        "processor.generator.imarkdown2html",
        "processor.generator.ipdfunite",
        "processor.checker.itaplo",
        "processor.generator.objdump",
        "processor.checker.prettier",
        "processor.generator.yaml2json",
    ];

    let mut missing: Vec<String> = Vec::new();
    let mut stale: Vec<String> = Vec::new();
    for plugin in all_plugins() {
        let pname = plugin.pname();
        // Docs and tests mirror the source tree: one directory per type, one
        // file per processor, so `generic` can exist once per type.
        let dir = docs_dir_for(plugin.processor_type);
        let docs_page = format!("docs/src/processor/{dir}/{}.md", plugin.name);
        if !std::path::Path::new(&docs_page).exists() {
            missing.push(format!("{pname}: no {docs_page}"));
        }
        let test_file = format!("tests/processor/{dir}/{}.rs", plugin.name);
        let has_test = std::path::Path::new(&test_file).exists();
        let allowlisted = TESTS_ALLOWLIST.contains(&pname.as_str());
        if !allowlisted && !has_test {
            missing.push(format!("{pname}: no {test_file}"));
        }
        if allowlisted && has_test {
            stale.push(format!("{pname}: {test_file} exists"));
        }
    }
    missing.sort();
    assert!(
        missing.is_empty(),
        "processors missing their out-of-file touch-points (add the file, or — for \
         pre-existing gaps only — the allowlist entry): {missing:#?}"
    );
    stale.sort();
    assert!(
        stale.is_empty(),
        "stale TESTS_ALLOWLIST entries (the test file exists; remove the entry): {stale:#?}"
    );
}

/// Every `.rs` file under `src/processor/<category>/` must be declared in
/// that category's `mod.rs`. A forgotten `mod` line is the one-file
/// design's silent kill switch: the file compiles as dead code, submits
/// nothing to inventory, and the processor simply does not exist.
#[test]
fn every_processor_file_is_declared() {
    let mut missing: Vec<String> = Vec::new();
    for dir in [
        "src/processor/checker",
        "src/processor/generator",
        "src/processor/explicit",
        "src/processor/mass_generator",
    ] {
        let mod_src = std::fs::read_to_string(format!("{dir}/mod.rs")).unwrap();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem == "mod" || path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            if !mod_src.contains(&format!("mod {stem};")) {
                missing.push(format!("{dir}/{stem}.rs not declared in {dir}/mod.rs"));
            }
        }
    }
    missing.sort();
    assert!(
        missing.is_empty(),
        "processor files invisible to the build (missing mod declaration): {missing:#?}"
    );
}

/// A processor's source file sits in the directory of its type: a processor
/// is named `processor.<type>.<name>` exactly as its module path, so a file
/// under `generator/` that registers a different type names itself wrongly.
#[test]
fn every_processor_file_sits_in_its_type_directory() {
    let mut misplaced: Vec<String> = Vec::new();
    for (dir, variant) in [
        ("checker", "Checker"),
        ("generator", "Generator"),
        ("explicit", "Explicit"),
        ("mass_generator", "MassGenerator"),
    ] {
        let path = format!("src/processor/{dir}");
        for entry in std::fs::read_dir(&path).unwrap() {
            let file = entry.unwrap().path();
            if file.extension().is_none_or(|e| e != "rs")
                || file.file_stem().is_some_and(|s| s == "mod")
            {
                continue;
            }
            let src = std::fs::read_to_string(&file).unwrap();
            for line in src.lines().filter(|l| l.contains("processor_type: ")) {
                if !line.contains(&format!("ProcessorType::{variant},")) {
                    misplaced.push(format!("{}: {}", file.display(), line.trim()));
                }
            }
        }
    }
    misplaced.sort();
    assert!(
        misplaced.is_empty(),
        "processor files registering a type other than their directory's: {misplaced:#?}"
    );
}

// Tests for processor section shape classification (finding 11)

use crate::config::{ProcessorConfig, SectionShape};

fn classify(toml_src: &str) -> SectionShape {
    let value: toml::Value = toml::from_str(toml_src).unwrap();
    let table = value
        .get("processor")
        .unwrap()
        .get("checker")
        .unwrap()
        .get("pylint")
        .unwrap()
        .as_table()
        .unwrap();
    ProcessorConfig::classify_section("processor.checker.pylint", table)
}

#[test]
fn section_with_config_fields_is_single_instance() {
    assert_eq!(
        classify("[processor.checker.pylint]\nargs = [\"--x\"]\n"),
        SectionShape::SingleInstance,
    );
}

#[test]
fn section_with_only_subtables_is_multi_instance() {
    assert_eq!(
        classify(
            "[processor.checker.pylint.core]\nargs = [\"--x\"]\n\n[processor.checker.pylint.tests]\nargs = [\"--y\"]\n"
        ),
        SectionShape::MultiInstance,
    );
}

#[test]
fn empty_section_is_single_instance() {
    assert_eq!(
        classify("[processor.checker.pylint]\n"),
        SectionShape::SingleInstance
    );
}

/// An instance named after a known config field reads as both shapes. This
/// used to silently resolve to single-instance — which meant adding a config
/// field in a future release could retroactively change how an existing
/// user's config parsed. It is now rejected, naming the colliding key.
#[test]
fn instance_named_after_a_config_field_is_ambiguous() {
    let shape = classify(
        "[processor.checker.pylint.args]\nargs = [\"--x\"]\n\n[processor.checker.pylint.other]\nargs = [\"--y\"]\n",
    );
    match shape {
        SectionShape::Ambiguous { colliding } => {
            assert_eq!(colliding, vec!["args"]);
        }
        other => panic!("expected Ambiguous, got {other:?}"),
    }
}

/// Scan fields count as known fields too — they are appended to every
/// processor's field list during validation, so an instance named
/// `src_dirs` is just as ambiguous as one named `args`.
#[test]
fn instance_named_after_a_scan_field_is_ambiguous() {
    let shape = classify(
        "[processor.checker.pylint.src_dirs]\nargs = [\"--x\"]\n\n[processor.checker.pylint.other]\nargs = [\"--y\"]\n",
    );
    assert!(
        matches!(shape, SectionShape::Ambiguous { .. }),
        "got {shape:?}"
    );
}

/// A single known field holding a table is config, not an ambiguity —
/// there is no second sub-table for it to be an instance alongside.
/// (Both readings exist in principle; the error message tells the user how
/// to disambiguate, so being conservative here would be pure noise.)
#[test]
fn mixed_scalar_and_table_values_are_single_instance() {
    assert_eq!(
        classify(
            "[processor.checker.pylint]\nargs = [\"--x\"]\n\n[processor.checker.pylint.core]\nargs = [\"--y\"]\n"
        ),
        SectionShape::SingleInstance,
    );
}

/// `required_tools` reaches `required_tools()`, so a wrapper script's real
/// tool is installable and version-lockable.
///
/// Without it, a `command` that shells out to something else leaves that tool
/// invisible: `tool install` reports nothing missing and the build fails
/// later, inside the wrapper. veltzer.github.io hit exactly this -- its
/// `command` is a Python script that runs zola.
#[test]
fn required_tools_is_a_known_standard_field() {
    use crate::config::KnownFields as _;
    assert!(
        crate::config::StandardConfig::known_fields().contains(&"required_tools"),
        "required_tools must be a known field or the validator rejects it"
    );
}

/// Every field shared by all processors has a type the validator checks.
/// `expected_field_type` lists them by hand, and `required_tools` was added
/// to `known_fields` without a type: a wrong value passed the unknown-field
/// check, skipped the type check, and failed later with a raw serde message
/// instead of `[section]: field 'x' must be ...`. A processor name that has
/// no own fields keeps the lookup to the shared arms.
#[test]
fn every_shared_field_has_an_expected_type() {
    use crate::config::KnownFields as _;
    let mut untyped: Vec<&str> = crate::config::StandardConfig::known_fields()
        .iter()
        .chain(crate::config::SCAN_CONFIG_FIELDS.iter())
        .chain(crate::config::STANDARD_EXTRA_FIELDS.iter())
        .copied()
        .filter(|f| crate::config::expected_field_type("processor.checker.ruff", f).is_none())
        .collect();
    untyped.sort_unstable();
    assert!(
        untyped.is_empty(),
        "shared fields with no expected type in expected_field_type: {untyped:?}"
    );
}

/// The field round-trips from TOML rather than being silently dropped by serde.
#[test]
fn required_tools_deserializes_from_toml() {
    let cfg: crate::config::StandardConfig =
        toml::from_str("command = \"scripts/build.py\"\nrequired_tools = [\"zola\"]\n")
            .expect("should deserialize");
    assert_eq!(cfg.required_tools, vec!["zola".to_string()]);
}

/// Defaults to empty, so every existing stanza keeps its current behaviour.
#[test]
fn required_tools_defaults_to_empty() {
    let cfg: crate::config::StandardConfig =
        toml::from_str("command = \"eslint\"\n").expect("should deserialize");
    assert!(cfg.required_tools.is_empty(), "{:?}", cfg.required_tools);
}

// Tests for pyproject.toml dependency reading (python_deps and friends)

#[test]
fn normalized_distribution_name_strips_specifiers_extras_markers() {
    use crate::config::normalized_distribution_name as norm;
    assert_eq!(norm("Flask"), "flask");
    assert_eq!(norm("types_PyYAML"), "types-pyyaml");
    assert_eq!(norm("ruamel.yaml"), "ruamel-yaml");
    assert_eq!(norm("requests>=2.0"), "requests");
    assert_eq!(norm("uvicorn[standard]==0.30"), "uvicorn");
    assert_eq!(norm("tomli; python_version < \"3.11\""), "tomli");
    assert_eq!(norm("A.-_b"), "a-b");
}

#[test]
fn pyproject_python_deps_missing_file_is_empty() {
    let tmp = tempfile::TempDir::new().unwrap();
    let deps = crate::config::pyproject_python_deps(&tmp.path().join("pyproject.toml"))
        .expect("missing file should not error");
    assert!(deps.is_empty(), "{deps:?}");
}

#[test]
fn pyproject_python_deps_collects_all_sections() {
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("pyproject.toml");
    std::fs::write(
        &path,
        r#"
[project]
name = "demo"
dependencies = ["flask", "requests>=2.0"]

[project.optional-dependencies]
docs = ["sphinx"]

[dependency-groups]
dev = ["mypy", {include-group = "test"}]
test = ["pytest"]
"#,
    )
    .unwrap();
    let deps = crate::config::pyproject_python_deps(&path).expect("should parse");
    let mut sorted = deps.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        vec!["flask", "mypy", "pytest", "requests>=2.0", "sphinx"]
    );
    // include-group tables are skipped, not errors, and groups are read anyway
    assert!(deps.contains(&"pytest".to_string()));
}

#[test]
fn pyproject_python_deps_invalid_toml_errors() {
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("pyproject.toml");
    std::fs::write(&path, "not [ valid toml").unwrap();
    assert!(crate::config::pyproject_python_deps(&path).is_err());
}

#[test]
fn package_json_deps_missing_file_is_empty() {
    let tmp = tempfile::TempDir::new().unwrap();
    let deps = crate::config::package_json_deps(&tmp.path().join("package.json"))
        .expect("missing file should not error");
    assert!(deps.is_empty(), "{deps:?}");
}

/// All three sections `npm ci` installs are collected, in section order,
/// and a name declared twice is listed once.
#[test]
fn package_json_deps_collects_all_sections() {
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("package.json");
    std::fs::write(
        &path,
        r#"{
  "name": "demo",
  "dependencies": {"@mermaid-js/mermaid-cli": "latest", "express": "^5"},
  "devDependencies": {"stylelint": "latest", "express": "^5"},
  "optionalDependencies": {"fsevents": "*"}
}"#,
    )
    .unwrap();
    let deps = crate::config::package_json_deps(&path).expect("should parse");
    assert_eq!(
        deps,
        vec![
            "@mermaid-js/mermaid-cli",
            "express",
            "stylelint",
            "fsevents"
        ]
    );
}

#[test]
fn package_json_deps_invalid_json_errors() {
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("package.json");
    std::fs::write(&path, "{not json").unwrap();
    assert!(crate::config::package_json_deps(&path).is_err());
}

/// Only the packages directly under `node_modules` are top-level pins; a
/// nested copy belongs to the package that carries it, and the root entry
/// (the project itself) has no version to pin.
#[test]
fn package_lock_pins_reads_top_level_entries_only() {
    let tmp = tempfile::TempDir::new().unwrap();
    let path = tmp.path().join("package-lock.json");
    std::fs::write(
        &path,
        r#"{
  "lockfileVersion": 3,
  "packages": {
    "": {"devDependencies": {"stylelint": "latest"}},
    "node_modules/stylelint": {"version": "17.14.1"},
    "node_modules/@scope/pkg": {"version": "2.0.0"},
    "node_modules/stylelint/node_modules/nested": {"version": "9.9.9"}
  }
}"#,
    )
    .unwrap();
    let pins = crate::config::package_lock_pins(&path).expect("should parse");
    assert_eq!(pins.get("stylelint").map(String::as_str), Some("17.14.1"));
    assert_eq!(pins.get("@scope/pkg").map(String::as_str), Some("2.0.0"));
    assert!(!pins.contains_key("nested"));
    assert_eq!(pins.len(), 2);
}

#[test]
fn installed_node_package_version_reads_node_modules() {
    let tmp = tempfile::TempDir::new().unwrap();
    let pkg = tmp.path().join("node_modules").join("@scope").join("pkg");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("package.json"), r#"{"version": "1.2.3"}"#).unwrap();
    assert_eq!(
        crate::config::installed_node_package_version(tmp.path(), "@scope/pkg").as_deref(),
        Some("1.2.3")
    );
    assert!(crate::config::installed_node_package_version(tmp.path(), "absent").is_none());
}

/// package-lock mode mirrors uv-lock mode: a manifest that declares
/// packages without a lock beside it is an error, an empty manifest is
/// fine, and package-json mode needs no lock.
#[test]
fn node_deps_requires_lock_in_package_lock_mode() {
    let tmp = tempfile::TempDir::new().unwrap();
    let deps = crate::config::DependenciesConfig::default();

    let without_manifest = deps.node_deps(tmp.path()).unwrap();
    assert!(without_manifest.is_empty(), "{without_manifest:?}");

    std::fs::write(tmp.path().join("package.json"), r#"{"name": "demo"}"#).unwrap();
    let without_deps = deps.node_deps(tmp.path()).unwrap();
    assert!(without_deps.is_empty(), "{without_deps:?}");

    std::fs::write(
        tmp.path().join("package.json"),
        r#"{"devDependencies": {"stylelint": "latest"}}"#,
    )
    .unwrap();
    let err = deps.node_deps(tmp.path()).unwrap_err().to_string();
    assert!(err.contains("package-lock.json"), "{err}");

    let floating = crate::config::DependenciesConfig {
        npm_source: crate::config::NpmSource::PackageJson,
        ..Default::default()
    };
    assert_eq!(floating.node_deps(tmp.path()).unwrap(), vec!["stylelint"]);

    std::fs::write(
        tmp.path().join("package-lock.json"),
        r#"{"lockfileVersion": 3, "packages": {}}"#,
    )
    .unwrap();
    assert_eq!(deps.node_deps(tmp.path()).unwrap(), vec!["stylelint"]);
}

/// No pyproject.toml and no uv.lock: no Python environment, and no error.
#[test]
fn python_deps_without_pyproject_is_empty() {
    let tmp = tempfile::TempDir::new().unwrap();
    assert!(!crate::config::has_python_deps(tmp.path()).unwrap());
    assert_eq!(
        crate::config::python_deps(tmp.path()).unwrap(),
        Vec::<String>::new()
    );
}

/// Python packages live in pyproject.toml and uv.lock only: the
/// `[dependencies]` Python knobs are gone, and naming one is a config error
/// rather than a setting silently ignored.
#[test]
fn dependencies_python_knobs_are_rejected() {
    for knob in [
        "pip = [\"ruff\"]\n",
        "pip_source = \"pyproject\"\n",
        "python_installer = \"pip\"\n",
    ] {
        let parsed: Result<crate::config::DependenciesConfig, _> = toml::from_str(knob);
        assert!(parsed.is_err(), "{knob} should be rejected");
    }
}

#[test]
fn uv_lock_pinned_deps_pins_registry_packages_and_skips_the_project() {
    let tmp = tempfile::TempDir::new().unwrap();
    let lock = tmp.path().join("uv.lock");
    std::fs::write(
        &lock,
        r#"
version = 1
requires-python = ">=3.14"

[[package]]
name = "demo"
version = "0.1.0"
source = { editable = "." }

[[package]]
name = "flask"
version = "3.1.0"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "gunicorn"
version = "23.0.0"
source = { registry = "https://pypi.org/simple" }
"#,
    )
    .unwrap();
    let pins = crate::config::uv_lock_pinned_deps(&lock).expect("should parse");
    assert_eq!(pins, vec!["flask==3.1.0", "gunicorn==23.0.0"]);
}

/// Only `editable = "."` is the project. An editable package elsewhere is a
/// dependency, and one this function cannot pin: an error, not a silent
/// omission from the pins.
#[test]
fn uv_lock_pinned_deps_rejects_an_editable_package_that_is_not_the_project() {
    let tmp = tempfile::TempDir::new().unwrap();
    let lock = tmp.path().join("uv.lock");
    std::fs::write(
        &lock,
        r#"
version = 1

[[package]]
name = "demo"
version = "0.1.0"
source = { editable = "." }

[[package]]
name = "sibling"
version = "0.1.0"
source = { editable = "../sibling" }
"#,
    )
    .unwrap();
    let err = crate::config::uv_lock_pinned_deps(&lock).unwrap_err();
    assert!(err.to_string().contains("sibling"), "{err}");
}

#[test]
fn uv_lock_pinned_deps_rejects_unknown_source_kinds() {
    let tmp = tempfile::TempDir::new().unwrap();
    let lock = tmp.path().join("uv.lock");
    std::fs::write(
        &lock,
        r#"
version = 1

[[package]]
name = "somelib"
version = "1.0.0"
source = { git = "https://example.com/somelib.git" }
"#,
    )
    .unwrap();
    assert!(crate::config::uv_lock_pinned_deps(&lock).is_err());
}

#[test]
fn python_deps_is_the_lock_closure() {
    let tmp = tempfile::TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("pyproject.toml"),
        r#"
[project]
name = "demo"
dependencies = ["flask"]
"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("uv.lock"),
        r#"
version = 1

[[package]]
name = "demo"
version = "0.1.0"
source = { virtual = "." }

[[package]]
name = "flask"
version = "3.1.0"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "werkzeug"
version = "3.1.3"
source = { registry = "https://pypi.org/simple" }
"#,
    )
    .unwrap();
    // The transitive closure (werkzeug) is there even though pyproject
    // never names it; the project itself is not.
    let deps = crate::config::python_deps(tmp.path()).expect("should read");
    assert_eq!(deps, vec!["flask==3.1.0", "werkzeug==3.1.3"]);
}

#[test]
fn python_deps_errors_without_a_lock() {
    let tmp = tempfile::TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("pyproject.toml"),
        r#"
[project]
name = "demo"
dependencies = ["flask"]
"#,
    )
    .unwrap();
    let err = crate::config::python_deps(tmp.path())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("uv lock"),
        "error should point at uv lock: {err}"
    );
}

/// `[build] command_timeout_secs` is opt-in: absent means 0 (no limit), and
/// a value parses through. The knob exists for builds that must not sit
/// forever, never as a stand-in for fixing a tool that hangs.
#[test]
fn build_command_timeout_secs_is_zero_unless_set() {
    let absent: super::BuildConfig = toml::from_str("").unwrap();
    assert_eq!(absent.command_timeout_secs, 0);
    assert_eq!(super::BuildConfig::default().command_timeout_secs, 0);
    let set: super::BuildConfig = toml::from_str("command_timeout_secs = 30\n").unwrap();
    assert_eq!(set.command_timeout_secs, 30);
}

/// `[build] python` names the interpreter: `python` unless set, switchable
/// to `python3` with the one key, and never empty.
#[test]
fn build_python_defaults_to_python_and_is_switchable() {
    let absent: super::BuildConfig = toml::from_str("").unwrap();
    assert_eq!(absent.python, "python");
    assert_eq!(super::BuildConfig::default().python, "python");
    let set: super::BuildConfig = toml::from_str("python = \"python3\"\n").unwrap();
    assert_eq!(set.python, "python3");
    super::validate_build_config(&set).unwrap();
    let empty: super::BuildConfig = toml::from_str("python = \"\"\n").unwrap();
    let err = super::validate_build_config(&empty)
        .unwrap_err()
        .to_string();
    assert!(err.contains("[build] python"), "{err}");
}

/// `[build] execution_model` is `sandbox` unless set; `native` is the one
/// other value.
#[test]
fn build_execution_model_defaults_to_sandbox() {
    use super::ExecutionModel;
    let absent: super::BuildConfig = toml::from_str("").unwrap();
    assert_eq!(absent.execution_model, ExecutionModel::Sandbox);
    assert_eq!(
        super::BuildConfig::default().execution_model,
        ExecutionModel::Sandbox
    );
    let set: super::BuildConfig = toml::from_str("execution_model = \"native\"\n").unwrap();
    assert_eq!(set.execution_model, ExecutionModel::Native);
    assert!(toml::from_str::<super::BuildConfig>("execution_model = \"docker\"\n").is_err());
}

/// The per-processor sandbox fields are accepted on any processor, and a
/// misspelled `execution_model` is a config error, not a late build error.
#[test]
fn processor_sandbox_fields_validate() {
    let ok = toml_of(
        "[processor.checker.ruff]\nexecution_model = \"sandbox\"\nsandbox_network = true\nsandbox_writable = [\".cache\", \"**/__pycache__\"]\n",
    );
    let errors = validate_processor_fields_raw(&ok);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    let bad = toml_of("[processor.checker.ruff]\nexecution_model = \"sandbx\"\n");
    let errors = validate_processor_fields_raw(&bad);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("\"native\" or \"sandbox\""),
        "{errors:?}"
    );
    let bad = toml_of("[processor.checker.ruff]\nsandbox_writable = [\"../up\", \"*.pyc\"]\n");
    let errors = validate_processor_fields_raw(&bad);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(
        errors[0].contains("'../up'") && errors[1].contains("'*.pyc'"),
        "{errors:?}"
    );
}

/// An instance is addressed as `<pname>.<instance>`, so an instance name
/// that is empty or has a dot in it is a name nothing can take apart
/// again. Both used to pass validation.
#[test]
fn instance_names_must_be_one_non_empty_segment() {
    let ok = toml_of("[processor.checker.ruff.core]\n[processor.checker.ruff.tests]\n");
    let errors = validate_processor_fields_raw(&ok);
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");
    for bad in [
        "[processor.checker.ruff.\"\"]\n",
        "[processor.checker.ruff.\"a.b\"]\n",
    ] {
        let errors = validate_processor_fields_raw(&toml_of(bad));
        assert_eq!(errors.len(), 1, "{bad}: {errors:?}");
        assert!(errors[0].contains("invalid instance name"), "{errors:?}");
    }
}

/// The section ends at the next table header of the document, not at the
/// first line that looks like one: a multi-line array of arrays inside
/// `[vars]` has such lines, and stopping there left half an array behind
/// as a syntax error on valid TOML. Line numbers after the section hold.
#[test]
fn remove_vars_section_is_not_fooled_by_lines_that_look_like_headers() {
    let content = "[vars]\nmatrix = [\n  [\"a\"],\n  [\"b\"],\n]\nname = \"x\" # [not.a.header]\n\n[build]\nparallel = 2\n";
    let result = remove_vars_section(content).unwrap();
    assert_eq!(result, "\n\n\n\n\n\n\n[build]\nparallel = 2\n");

    // An indented header, a `[[array]]` header and a nested table end it
    // too, and what precedes the section stays.
    let content = "[build]\nparallel = 2\n  [vars] # comment\na = 1\n[[extra]]\nb = 2\n";
    let result = remove_vars_section(content).unwrap();
    assert_eq!(result, "[build]\nparallel = 2\n\n\n[[extra]]\nb = 2\n");
}

/// Variables written without a `[vars]` header have no lines that are the
/// section; that is an error saying so, not "unknown field 'vars'".
#[test]
fn vars_must_be_a_table_with_a_header() {
    for content in ["vars.a = 1\n", "vars = { a = 1 }\n"] {
        let err = remove_vars_section(content).unwrap_err().to_string();
        assert!(err.contains("[vars] table"), "{content}: {err}");
    }
}

/// A path written with a leading `./` is the same path without it.
#[test]
fn path_fields_lose_their_leading_dot_slash() {
    let mut config = crate::config::Config::default();
    config.build.output_dir = "./build".to_string();
    config.processor = crate::config::ProcessorConfig::from_toml(
        &toml::from_str::<toml::Value>(
            "[checker.ruff]\nsrc_dirs = [\"./src\", \"././lib\", \"./\", \"plain\"]\nsrc_files = [\"./x.py\"]\n",
        )
        .unwrap(),
    );
    config.normalize_paths();
    assert_eq!(config.build.output_dir, "build");
    let table = config.processor.instances[0]
        .config_toml
        .as_table()
        .unwrap();
    let strings = |field: &str| -> Vec<String> {
        table[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(strings("src_dirs"), ["src", "lib", ".", "plain"]);
    assert_eq!(strings("src_files"), ["x.py"]);
}

/// A processor's own path fields are normalized too, found through its
/// `FieldSpec`s: `source_dir = "./marp/courses"` matched no indexed
/// `marp/...` file, so pdfunite declared no product and the build was green.
/// A command is not a path: `./check.sh` runs that file, `check.sh` would be
/// searched on `PATH`.
#[test]
fn processor_path_fields_lose_their_leading_dot_slash() {
    let mut config = crate::config::Config::default();
    config.processor = crate::config::ProcessorConfig::from_toml(
        &toml::from_str::<toml::Value>(
            "[generator.pdfunite]\nsource_dir = \"./marp/courses\"\nsource_output_dir = \"./out/marp\"\n\
             [generator.tags]\ntags_dir = \"./tags\"\n\
             [checker.script]\ncommand = \"./check.sh\"\n",
        )
        .unwrap(),
    );
    config.normalize_paths();
    let field = |pname: &str, field: &str| -> String {
        let inst = config
            .processor
            .instances
            .iter()
            .find(|i| i.pname == pname)
            .unwrap_or_else(|| panic!("no instance of {pname}"));
        inst.config_toml.as_table().unwrap()[field]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        field("processor.generator.pdfunite", "source_dir"),
        "marp/courses"
    );
    assert_eq!(
        field("processor.generator.pdfunite", "source_output_dir"),
        "out/marp"
    );
    assert_eq!(field("processor.generator.tags", "tags_dir"), "tags");
    assert_eq!(field("processor.checker.script", "command"), "./check.sh");
}

/// Every string field whose description calls it a file or a directory is
/// typed as a path, so it is normalized. Executables are exempt (see above).
#[test]
fn fields_documented_as_paths_are_typed_as_paths() {
    let mut untyped = Vec::new();
    for plugin in crate::config::registry_entries() {
        for spec in plugin.fields {
            let doc = spec.doc.to_lowercase();
            let names_a_path = doc.starts_with("directory ")
                || doc.starts_with("path to ")
                || doc.starts_with("path of ")
                || doc.starts_with("directories ");
            let executable = doc.contains("executable");
            if names_a_path
                && !executable
                && matches!(
                    spec.ty,
                    crate::config::FieldType::String | crate::config::FieldType::StringArray
                )
            {
                untyped.push(format!("{}.{}", plugin.pname(), spec.name));
            }
        }
    }
    assert!(
        untyped.is_empty(),
        "path fields typed as plain strings (use FieldType::Path / PathArray): {untyped:?}"
    );
}

/// A builtin processor does its work in rsconstruct's own code, so a batch
/// has no tool start-up to share: its `execute_batch` can only be a loop
/// over the files on one worker, and with the default `batch_size` (no
/// limit) that loop was every file of the project on one core. Eighteen
/// in-process checkers batched like that until 2026-12-25. A builtin that
/// does have something to share across a batch is listed here with what.
#[test]
fn builtin_processors_do_not_batch() {
    // zspell: with `auto_add_words`, the words collected over the batch are
    // written to the words file once, after the last file.
    const SHARES_ACROSS_A_BATCH: &[&str] = &["processor.checker.zspell"];
    let batching: Vec<String> = all_plugins()
        .filter(|p| p.is_builtin() && p.supports_batch)
        .map(crate::registries::ProcessorPlugin::pname)
        .filter(|pname| !SHARES_ACROSS_A_BATCH.contains(&pname.as_str()))
        .collect();
    assert!(
        batching.is_empty(),
        "builtin processors with supports_batch: true (set it to false and drop execute_batch, \
         so files are checked in parallel as separate products): {batching:?}"
    );
}
