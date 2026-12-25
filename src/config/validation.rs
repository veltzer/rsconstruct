//! Config validation: the raw-TOML schema checks run before deserializing
//! (unknown processors, analyzers and fields; field types; required
//! fields), and the semantic checks run on the loaded config.

use anyhow::Result;
use std::path::Path;

use super::{
    BuildConfig, CacheConfig, FieldProvenance, ProcessorConfig, ProcessorInstance, RestoreMethod,
    SCAN_CONFIG_FIELDS, STANDARD_EXTRA_FIELDS, SectionShape, find_registry_entry, is_builtin_type,
    provenance::SourceFiles,
};
use crate::registries::{self as registry, ProcessorPlugin};

use super::{DotSrcDirs, MissingEntry};

/// A mistake in the config, and the key it is about. The checks here run on
/// the merged value, which has no positions; the path is what
/// [`SourceFiles::locate`] turns back into the file and line to edit.
#[derive(Debug)]
pub struct ConfigIssue {
    /// The key's path from the document root (`["build", "parallel"]`).
    pub path: Vec<String>,
    pub message: String,
}

impl ConfigIssue {
    /// An issue about the section (or key) at `path`.
    pub(super) fn at(path: &[&str], message: String) -> Self {
        Self {
            path: path.iter().map(ToString::to_string).collect(),
            message,
        }
    }

    /// An issue about `field` of the section at `section`.
    pub(super) fn field(section: &[&str], field: &str, message: String) -> Self {
        let mut issue = Self::at(section, message);
        issue.path.push(field.to_string());
        issue
    }

    /// The message, led by `file:line:` when the key is in a file.
    pub(super) fn located(&self, sources: &SourceFiles) -> String {
        sources.locate(&self.path).map_or_else(
            || self.message.clone(),
            |location| format!("{location}: {}", self.message),
        )
    }

    /// This issue alone as a config error.
    pub(super) fn into_error(self, sources: &SourceFiles) -> anyhow::Error {
        crate::exit_code::config_error(self.located(sources))
    }
}

impl std::fmt::Display for ConfigIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConfigIssue {}

/// Record an issue about the section (or key) at `path`.
fn add(errors: &mut Vec<ConfigIssue>, path: &[&str], message: String) {
    errors.push(ConfigIssue::at(path, message));
}

/// Every issue on its own line, each led by where it is.
pub(super) fn describe_issues(issues: &[ConfigIssue], sources: &SourceFiles) -> String {
    issues
        .iter()
        .map(|issue| issue.located(sources))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Expected TOML type for a config field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    String,
    /// A string naming a file or directory relative to the project root.
    /// Normalized on load (`Config::normalize_paths`): a leading `./` is
    /// dropped, so the value compares equal to the paths of the file index.
    /// Not for a command: `./tool` runs the file, `tool` searches `PATH`.
    Path,
    Bool,
    Integer,
    StringArray,
    /// An array of project-relative paths (or globs), normalized like
    /// [`FieldType::Path`].
    PathArray,
    /// Array of tables (e.g., `[[processor.cc_single_file.compilers]]`)
    TableArray,
    /// Inline table (e.g., `tags.field_types` = { author = "string" })
    Table,
    /// Array with element types the validator doesn't constrain
    /// (e.g. `tags.required_field_groups` is an array of string arrays).
    Array,
}

impl FieldType {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::String | Self::Path => "a string",
            Self::Bool => "a boolean",
            Self::Integer => "an integer",
            Self::StringArray | Self::PathArray => "an array of strings",
            Self::TableArray => "an array of tables",
            Self::Table => "a table",
            Self::Array => "an array",
        }
    }

    /// Check whether a TOML value matches this expected type.
    pub(super) fn matches(self, value: &toml::Value) -> bool {
        match self {
            Self::String | Self::Path => value.is_str(),
            Self::Bool => value.as_bool().is_some(),
            Self::Integer => value.is_integer(),
            Self::StringArray | Self::PathArray => value
                .as_array()
                .is_some_and(|arr| arr.iter().all(toml::Value::is_str)),
            Self::TableArray => value
                .as_array()
                .is_some_and(|arr| arr.iter().all(toml::Value::is_table)),
            Self::Table => value.is_table(),
            Self::Array => value.is_array(),
        }
    }

    /// Whether the field holds project-relative paths.
    pub(super) const fn is_path(self) -> bool {
        matches!(self, Self::Path | Self::PathArray)
    }

    pub(super) const fn describe_value(value: &toml::Value) -> &'static str {
        match value {
            toml::Value::String(_) => "a string",
            toml::Value::Integer(_) => "an integer",
            toml::Value::Float(_) => "a float",
            toml::Value::Boolean(_) => "a boolean",
            toml::Value::Datetime(_) => "a datetime",
            toml::Value::Array(_) => "an array",
            toml::Value::Table(_) => "a table",
        }
    }
}

/// Return the expected TOML type for a processor config field.
/// Fields common to all processors (scan fields, enabled, args, `dep_inputs`)
/// are handled generically. Processor-specific fields are looked up by processor name.
pub(super) fn expected_field_type(processor: &str, field: &str) -> Option<FieldType> {
    // Scan fields — shared by all processors
    match field {
        // String-array fields: the scan fields, then the common processor
        // fields, then `formats` (a near-universal field from
        // StandardConfig — declared by almost every processor, so it is
        // validated generically rather than repeated in every
        // processor-specific arm below).
        "src_dirs" | "src_exclude_paths" | "src_files" | "dep_inputs" => {
            return Some(FieldType::PathArray);
        }
        "src_extensions"
        | "src_exclude_dirs"
        | "src_exclude_files"
        | "args"
        | "dep_auto"
        | "required_tools"
        | super::SANDBOX_WRITABLE
        | "formats" => return Some(FieldType::StringArray),
        "max_jobs" => return Some(FieldType::Integer),
        "enabled"
        | super::OUTPUT_DEPENDS_ON_INPUT_NAME
        | super::HASH_PYTHON_ENV
        | super::SANDBOX_NETWORK
        | "batch"
        | super::BATCH_BY_DIR => return Some(FieldType::Bool),
        // `command` and `output_dir` are near-universal StandardConfig
        // fields, validated generically like `formats` above.
        super::ENABLED_IF_DIR_EXISTS | "output_dir" => return Some(FieldType::Path),
        super::EXECUTION_MODEL | "command" => {
            return Some(FieldType::String);
        }
        _ => {}
    }

    // Processor-specific fields: the type comes from the processor's own
    // FieldSpec list (a ~120-arm (processor, field) match table used to
    // live here — dead arms in it were provably invisible to the tests).
    find_registry_entry(processor)?
        .fields
        .iter()
        .find(|s| s.name == field)
        .map(|s| s.ty)
}

/// The checks on how a processor's jobs run: `max_jobs` and the two batch settings.
fn check_job_settings(
    type_name: &str,
    section_label: &str,
    table: &toml::map::Map<String, toml::Value>,
    report: &mut impl FnMut(&str, String),
) {
    // A zero-permit semaphore can never grant a permit: max_jobs = 0 would
    // deadlock the build waiting forever, so reject it at load time.
    if table.get("max_jobs").and_then(toml::Value::as_integer) == Some(0) {
        report(
            "max_jobs",
            format!(
                "[{section_label}]: 'max_jobs' must be greater than 0 (use 'enabled = false' to turn the processor off)",
            ),
        );
    }

    // `batch_by_dir` implies batching, so an explicit `batch = false` next to
    // it contradicts it. A plugin whose own default is `batch = false`
    // (cppcheck) has that default injected into the table too, where it
    // cannot be told from the user's, so it is exempt from the check.
    let default_batch = find_registry_entry(type_name)
        .and_then(|p| p.defaults)
        .and_then(|d| d.batch);
    if table
        .get(super::BATCH_BY_DIR)
        .and_then(toml::Value::as_bool)
        == Some(true)
        && table.get("batch").and_then(toml::Value::as_bool) == Some(false)
        && default_batch != Some(false)
    {
        report(
            super::BATCH_BY_DIR,
            format!(
                "[{section_label}]: 'batch_by_dir = true' batches the processor, which contradicts 'batch = false'"
            ),
        );
    }
}

/// Validate fields in a single processor config table.
pub(super) fn validate_single_processor(
    type_name: &str,
    section_label: &str,
    section: &[&str],
    table: &toml::map::Map<String, toml::Value>,
    errors: &mut Vec<ConfigIssue>,
) {
    let own_fields: Vec<&'static str> = match ProcessorConfig::known_fields_for(type_name) {
        Some(fields) => fields,
        None => return, // not a registered processor; reported by the raw check
    };
    // Every mistake found here is about one field of the section.
    let mut report =
        |field: &str, message: String| errors.push(ConfigIssue::field(section, field, message));

    check_job_settings(type_name, section_label, table, &mut report);

    for (key, field_value) in table {
        if !own_fields.contains(&key.as_str())
            && !SCAN_CONFIG_FIELDS.contains(&key.as_str())
            && !STANDARD_EXTRA_FIELDS.contains(&key.as_str())
        {
            let all_fields: Vec<&str> = own_fields
                .iter()
                .chain(SCAN_CONFIG_FIELDS.iter())
                .chain(STANDARD_EXTRA_FIELDS.iter())
                .copied()
                .collect();
            report(
                key,
                format!(
                    "[{}]: unknown field '{}' (valid fields: {})",
                    section_label,
                    key,
                    all_fields.join(", ")
                ),
            );
            continue;
        }

        if let Some(expected) = expected_field_type(type_name, key)
            && !expected.matches(field_value)
        {
            report(
                key,
                format!(
                    "[{}]: field '{}' must be {}, got {} ({})",
                    section_label,
                    key,
                    expected.label(),
                    FieldType::describe_value(field_value),
                    field_value,
                ),
            );
        } else if key == super::EXECUTION_MODEL
            && field_value
                .clone()
                .try_into::<super::ExecutionModel>()
                .is_err()
        {
            report(
                key,
                format!(
                    "[{section_label}]: field '{key}' must be \"native\" or \"sandbox\", got {field_value}",
                ),
            );
        } else if key == super::SANDBOX_WRITABLE
            && let Some(entries) = field_value.as_array()
        {
            for entry in entries.iter().filter_map(toml::Value::as_str) {
                if let Err(e) = crate::sandbox::Writable::parse(entry) {
                    report(key, format!("[{section_label}]: {e}"));
                }
            }
        }
    }

    // Check that all must_fields are present and non-empty
    if let Some(must) = ProcessorConfig::must_fields_for(type_name) {
        for field in &must {
            match table.get(*field) {
                None => {
                    report(
                        field,
                        format!("[{section_label}]: required field '{field}' must be specified"),
                    );
                }
                Some(toml::Value::Array(arr)) if arr.is_empty() => {
                    report(
                        field,
                        format!("[{section_label}]: required field '{field}' must not be empty"),
                    );
                }
                Some(toml::Value::String(s)) if s.is_empty() => {
                    report(
                        field,
                        format!("[{section_label}]: required field '{field}' must not be empty"),
                    );
                }
                _ => {} // present and non-empty: OK
            }
        }
    }
}

/// Range-check `[build]` values whose zero cases silently break the build:
/// `max_discovery_passes = 0` skips discovery entirely and reports an empty
/// build as success; `max_arg_len = 0` degenerates every batch to one file
/// per process spawn. (`parallel = 0` and `batch_size = 0` are documented
/// sentinels and stay valid.) Same message shape as the per-processor
/// `max_jobs != 0` guard.
pub(super) fn validate_build_config(build: &BuildConfig) -> Result<(), ConfigIssue> {
    let issue = |field: &str, message: &str| ConfigIssue::field(&["build"], field, message.into());
    if build.max_discovery_passes == 0 {
        return Err(issue(
            "max_discovery_passes",
            "[build] max_discovery_passes must be at least 1 — 0 would skip discovery entirely and report an empty build as success",
        ));
    }
    if build.max_arg_len == 0 {
        return Err(issue(
            "max_arg_len",
            "[build] max_arg_len must be at least 1 — 0 would split every batch into one file per tool invocation",
        ));
    }
    if build.worker_stack_mib == 0 {
        return Err(issue(
            "worker_stack_mib",
            "[build] worker_stack_mib must be at least 1",
        ));
    }
    if build.python.trim().is_empty() {
        return Err(issue(
            "python",
            "[build] python must name an interpreter (e.g. \"python\" or \"python3\")",
        ));
    }
    Ok(())
}

/// Cross-field checks on `[cache]`. Here rather than where the object store
/// is built, so `toml check` rejects what every building command rejects.
pub(super) fn validate_cache_config(cache: &CacheConfig) -> Result<(), ConfigIssue> {
    // A hardlinked output shares the cached object's bytes, and a compressed
    // object's bytes are not the output's.
    if cache.compression && cache.restore_method.resolve() == RestoreMethod::Hardlink {
        return Err(ConfigIssue::field(
            &["cache"],
            "compression",
            "[cache] compression cannot be used with the hardlink restore method. \
             Set restore_method = \"copy\" or disable compression."
                .to_string(),
        ));
    }
    Ok(())
}

/// Every `dep_auto` entry the user listed must exist on disk.
///
/// Only user-set lists are checked (the config file or a CLI override): a processor's default `dep_auto` (`.pylintrc`, `ruff.toml`,
/// ...) is optional by nature and stays skip-if-absent, and entries a
/// processor computes at discovery time never pass through here. Disabled
/// instances are skipped, as they are everywhere else. `[build]
/// allow_missing_dep_auto = true` turns the check off. Runs after the span
/// maps are applied so the message can point at the config line.
pub(super) fn validate_dep_auto_exist(
    instances: &[ProcessorInstance],
    build: &BuildConfig,
) -> Result<()> {
    if build.allow_missing_dep_auto == MissingEntry::Skip {
        return Ok(());
    }
    let mut errors = Vec::new();
    for inst in instances {
        let Some(source) = inst.provenance.get("dep_auto") else {
            continue;
        };
        let user_set = matches!(
            source,
            FieldProvenance::UserToml { .. } | FieldProvenance::CliOverride
        );
        if !user_set {
            continue;
        }
        let disabled = inst
            .config_toml
            .get("enabled")
            .and_then(toml::Value::as_bool)
            == Some(false);
        if disabled {
            continue;
        }
        let Some(entries) = inst
            .config_toml
            .get("dep_auto")
            .and_then(toml::Value::as_array)
        else {
            continue;
        };
        for entry in entries.iter().filter_map(toml::Value::as_str) {
            if !Path::new(entry).exists() {
                errors.push(format!(
                    "  [{}] dep_auto file not found: {entry} ({source})",
                    inst.instance_name
                ));
            }
        }
    }
    if errors.is_empty() {
        return Ok(());
    }
    Err(crate::exit_code::config_error(format!(
        "Invalid config:\n{}\nEvery dep_auto entry listed in the config must exist — remove the entry, \
         or set [build] allow_missing_dep_auto = true to skip absent entries as before",
        errors.join("\n")
    )))
}

/// With `[build] reject_dot_src_dirs = true`, no enabled instance may list
/// `"."` in `src_dirs`. `"."` and `""` both mean the whole project tree; the
/// switch exists for projects that want that spelled out — as `""`, which
/// the reference documents as the deliberate whole-tree form — or, better,
/// replaced by the directories the stanza actually covers. Runs after the
/// span maps are applied so the message can point at the config line.
pub(super) fn validate_no_dot_src_dirs(
    instances: &[ProcessorInstance],
    build: &BuildConfig,
) -> Result<()> {
    if build.reject_dot_src_dirs == DotSrcDirs::Allow {
        return Ok(());
    }
    let mut errors = Vec::new();
    for inst in instances {
        let disabled = inst
            .config_toml
            .get("enabled")
            .and_then(toml::Value::as_bool)
            == Some(false);
        if disabled {
            continue;
        }
        let Some(entries) = inst
            .config_toml
            .get("src_dirs")
            .and_then(toml::Value::as_array)
        else {
            continue;
        };
        if entries
            .iter()
            .filter_map(toml::Value::as_str)
            .any(|e| e == ".")
        {
            let source = inst
                .provenance
                .get("src_dirs")
                .map_or_else(String::new, |s| format!(" ({s})"));
            errors.push(format!(
                "  [{}] src_dirs contains \".\"{source}",
                inst.instance_name
            ));
        }
    }
    if errors.is_empty() {
        return Ok(());
    }
    Err(crate::exit_code::config_error(format!(
        "Invalid config:\n{}\n[build] reject_dot_src_dirs is on: \".\" means the whole project tree, \
         the same as \"\" — name the directories the stanza covers, or write \"\" if sweeping \
         the tree is intended",
        errors.join("\n")
    )))
}

/// Validate the processors declared under one `[processor.<type>]` table:
/// each must name a processor of that type, and its section or instances
/// must hold valid fields.
fn validate_type_table(
    type_key: &str,
    type_table: &toml::map::Map<String, toml::Value>,
    errors: &mut Vec<ConfigIssue>,
) {
    for (short, value) in type_table {
        let Some(table) = value.as_table() else {
            add(
                errors,
                &["processor", type_key, short],
                format!(
                    "[processor.{type_key}]: '{short}' must be a section (e.g. [processor.{type_key}.{short}]), got {}",
                    FieldType::describe_value(value),
                ),
            );
            continue;
        };
        let pname = registry::pname_from_parts(type_key, short);

        if !is_builtin_type(&pname) {
            let elsewhere: Vec<String> = registry::all_plugins()
                .filter(|p| p.name == short)
                .map(ProcessorPlugin::pname)
                .collect();
            let hint = if elsewhere.is_empty() {
                format!(" (run `rsconstruct processor list --type {type_key}`)")
            } else {
                format!(" — did you mean [{}]?", elsewhere.join("] or ["))
            };
            add(
                errors,
                &["processor", type_key, short],
                format!("[{pname}]: there is no {type_key} processor named '{short}'{hint}"),
            );
            continue;
        }

        // Check if multi-instance
        match ProcessorConfig::classify_section(&pname, table) {
            SectionShape::MultiInstance => {
                for (inst_name, inst_value) in table {
                    // An instance is addressed as `<pname>.<instance>`
                    // everywhere (`-p`, the cache key, the output
                    // directory): an empty segment or one with a dot
                    // in it is a name `parse_name` cannot take apart.
                    if inst_name.is_empty() || inst_name.contains('.') {
                        add(
                            errors,
                            &["processor", type_key, short, inst_name],
                            format!(
                                "[{pname}]: invalid instance name '{inst_name}': an instance \
                             name must be non-empty and contain no '.'"
                            ),
                        );
                        continue;
                    }
                    if let Some(inst_table) = inst_value.as_table() {
                        let section = format!("{pname}.{inst_name}");
                        validate_single_processor(
                            &pname,
                            &section,
                            &["processor", type_key, short, inst_name],
                            inst_table,
                            errors,
                        );
                    }
                }
            }
            SectionShape::SingleInstance => {
                validate_single_processor(
                    &pname,
                    &pname,
                    &["processor", type_key, short],
                    table,
                    errors,
                );
            }
            // The section reads as both a config-field table and a set of
            // named instances. Guessing here is what let a config silently
            // change meaning when a future release added a field whose name
            // matched an existing user's instance — so it is rejected
            // instead, naming the exact keys to rename.
            SectionShape::Ambiguous { colliding } => {
                add(
                    errors,
                    &["processor", type_key, short],
                    format!(
                        "[{pname}]: ambiguous section — {} also {} a config field of \
                 '{pname}', so this could be read either as config or as named \
                 instance{}. Rename the instance{}, or move the config fields to \
                 [{pname}] and keep only instances as sub-tables.",
                        colliding
                            .iter()
                            .map(|c| format!("'{c}'"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        if colliding.len() == 1 {
                            "names"
                        } else {
                            "name"
                        },
                        if colliding.len() == 1 { "" } else { "s" },
                        if colliding.len() == 1 { "" } else { "s" },
                    ),
                );
            }
        }
    }
}

/// Validate that all fields in `[processor.X]` sections are known fields for that processor
/// and have the correct TOML types. Supports both single-instance and multi-instance formats.
/// Returns a list of error strings (empty if valid). `Config::load` combines this with the
/// analyzer validator output under a single "Invalid config:" header.
pub(super) fn validate_processor_fields_raw(raw: &toml::Value) -> Vec<ConfigIssue> {
    let processor_table = match raw.get("processor") {
        None => return Vec::new(),
        Some(toml::Value::Table(table)) => table,
        // `processor = "ruff"` or `[[processor]]` declares nothing the
        // parser can read; loading it as "no processors" would build
        // nothing and say so quietly.
        Some(other) => {
            return vec![ConfigIssue::at(
                &["processor"],
                format!(
                    "'processor' must be a table of [processor.<type>.<name>] sections, got {}",
                    other.type_str()
                ),
            )];
        }
    };

    let mut errors = Vec::new();
    let type_names = {
        use strum::IntoEnumIterator;
        crate::processor::ProcessorType::iter()
            .map(crate::processor::ProcessorType::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    };

    for (type_key, type_value) in processor_table {
        // A scalar under [processor] (e.g. `checker = true`) is a config
        // mistake that would otherwise be silently dropped.
        let Some(type_table) = type_value.as_table() else {
            add(
                &mut errors,
                &["processor", type_key],
                format!(
                    "[processor]: '{type_key}' must be a table of processors (e.g. [processor.{type_key}.NAME]), got {}",
                    FieldType::describe_value(type_value),
                ),
            );
            continue;
        };
        if crate::processor::ProcessorType::parse(type_key).is_none() {
            // The most likely cause is a pre-rename config: `[processor.ruff]`
            // where `[processor.checker.ruff]` is meant. Say so when the
            // key names a processor of some type.
            let hint = registry::all_plugins()
                .find(|p| p.name == type_key)
                .map(|p| format!(" — did you mean [{}]?", p.pname()))
                .unwrap_or_default();
            add(
                &mut errors,
                &["processor", type_key],
                format!(
                    "[processor.{type_key}]: unknown processor type '{type_key}' (processors are named \
                 processor.<type>.<name>; types: {type_names}){hint}",
                ),
            );
            continue;
        }

        validate_type_table(type_key, type_table, &mut errors);
    }

    errors
}

/// Validate `[analyzer.X]` sections: reject unknown analyzer types and unknown
/// fields within each section. Runs at config-load time, before any analyzer
/// is instantiated, so users see schema errors up front instead of at build
/// time. Returns a list of error strings (empty if valid). `Config::load`
/// combines this with the processor validator output under a single
/// "Invalid config:" header.
pub(super) fn validate_analyzer_fields_raw(raw: &toml::Value) -> Vec<ConfigIssue> {
    let analyzer_table = match raw.get("analyzer") {
        None => return Vec::new(),
        Some(toml::Value::Table(table)) => table,
        Some(other) => {
            return vec![ConfigIssue::at(
                &["analyzer"],
                format!(
                    "'analyzer' must be a table of [analyzer.<name>] sections, got {}",
                    other.type_str()
                ),
            )];
        }
    };

    let mut errors = Vec::new();

    for (type_name, value) in analyzer_table {
        let Some(table) = value.as_table() else {
            add(
                &mut errors,
                &["analyzer", type_name],
                format!("[analyzer.{type_name}]: expected a table"),
            );
            continue;
        };

        let Some(plugin) = registry::find_analyzer_plugin(type_name) else {
            add(
                &mut errors,
                &["analyzer", type_name],
                format!(
                    "[analyzer.{type_name}]: unknown analyzer type '{type_name}' (run 'rsconstruct analyzer list' to see available)",
                ),
            );
            continue;
        };

        // Multi-instance: `[analyzer.cpp.kernel]` / `[analyzer.cpp.userspace]`.
        // Detected iff every value is itself a table.
        let is_multi_instance = !table.is_empty() && table.values().all(toml::Value::is_table);

        if is_multi_instance {
            for (inst_name, inst_value) in table {
                if let Some(inst_table) = inst_value.as_table() {
                    let section = format!("analyzer.{type_name}.{inst_name}");
                    validate_analyzer_section(
                        plugin,
                        &section,
                        &["analyzer", type_name, inst_name],
                        inst_table,
                        &mut errors,
                    );
                }
            }
        } else {
            let section = format!("analyzer.{type_name}");
            validate_analyzer_section(
                plugin,
                &section,
                &["analyzer", type_name],
                table,
                &mut errors,
            );
        }
    }

    errors
}

/// Check a single analyzer section's fields against the plugin's `known_fields` list.
fn validate_analyzer_section(
    plugin: &registry::AnalyzerPlugin,
    section_label: &str,
    section: &[&str],
    table: &toml::map::Map<String, toml::Value>,
    errors: &mut Vec<ConfigIssue>,
) {
    let known = (plugin.known_fields)();
    for key in table.keys() {
        if !known.contains(&key.as_str()) {
            errors.push(ConfigIssue::field(
                section,
                key,
                format!(
                    "[{}]: unknown field '{}' (valid fields: {})",
                    section_label,
                    key,
                    known.join(", ")
                ),
            ));
        }
    }
}
