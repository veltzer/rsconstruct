//! svgo checker — registered as a {`SimpleChecker`}.
//! Runs `svgo -o - --quiet [args] <file>` to validate SVG files; stdout is
//! discarded and we only care about svgo's exit code (non-zero = malformed SVG).
//! Batch is disabled: svgo requires matching input/output counts, so N inputs
//! with the single `-o -` would be rejected. (`-o -` writes to stdout, which
//! also avoids the non-portable /dev/null.)

use crate::config::SimpleCheckerParams;
use crate::processor::SimpleChecker;

fn create_svgo(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| {
        Box::new(SimpleChecker::new(
            cfg,
            SimpleCheckerParams {
                description: "Validate SVG files using svgo (stdout discarded; non-zero exit = malformed SVG)",
                subcommand: None,
                // No trailing `-i`: the user's `args` are inserted after
                // these, so `-i` would take the first of them as the input
                // file. svgo reads its input from the positional argument.
                //
                // `--quiet` comes after `-o -`, never before: `-o` takes
                // any number of values, up to the next option. Written
                // last (`--quiet -o - file.svg`) it took the file as a
                // second output, svgo had no input, did nothing and
                // exited 0, and no SVG was ever checked unless `args`
                // happened to put an option in between.
                prepend_args: &["-o", "-", "--quiet"],
                extra_tools: &[],
            },
        ))
    })
}
inventory::submit! { crate::registries::ProcessorPlugin {
    version: 1,
    name: "svgo", processor_type: crate::processor::ProcessorType::Checker, create: create_svgo,
    fields: &[],
    omit_standard_fields: &["formats", "output_dir", "batch"],
    scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[".svg"], src_exclude_dirs: &[] }),
    defaults: Some(crate::config::ProcessorDefaults { command: "svgo", dep_auto: &["svgo.config.js", "svgo.config.mjs", "svgo.config.cjs"], ..crate::config::ProcessorDefaults::EMPTY }),
    defconfig_json: crate::registries::default_config_json::<crate::config::StandardConfig>,
    keywords: &["svg", "optimizer", "xml", "node", "npm"],
    description: "Validate SVG files using svgo (stdout discarded; non-zero exit = malformed SVG)",
    implementation: crate::registries::Implementation::External,
    supports_batch: false,
    caches_outputs: true,
    sandboxable: true,
    max_jobs_cap: None,
} }
inventory::submit! { crate::tools::ToolInfo {
    name: "svgo", runtime: "node",
    project: Some(crate::tools::InstallMethod::npm("svgo")),
    machine: Some(crate::tools::InstallMethod::npm("svgo")),
    alternatives: &[], prefer: None, sandbox_writable: &[], needs_network: false,
} }
