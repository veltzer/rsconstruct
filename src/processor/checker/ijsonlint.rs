use anyhow::{Context, Result};
use std::path::Path;

use crate::config::CheckerConfig;

pub struct IjsonlintProcessor {
    config: CheckerConfig,
}

impl IjsonlintProcessor {
    pub const fn new(config: CheckerConfig) -> Self {
        Self { config }
    }

    fn check_files(files: &[&Path]) -> Result<()> {
        let mut errors = Vec::new();

        for file in files {
            let contents = std::fs::read_to_string(file)
                .with_context(|| format!("Failed to read {}", file.display()))?;
            if let Err(e) = serde_json::from_str::<serde_json::Value>(&contents) {
                errors.push(format!("{}: {}", file.display(), e));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            anyhow::bail!("Invalid JSON:\n{}", errors.join("\n"))
        }
    }
}

impl crate::processor::FileCheck for IjsonlintProcessor {
    type Config = CheckerConfig;

    fn config(&self) -> &CheckerConfig {
        &self.config
    }

    fn standard(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    fn check(&self, file: &std::path::Path) -> Result<()> {
        Self::check_files(&[file])
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| {
        Box::new(crate::processor::BuiltinChecker(IjsonlintProcessor::new(
            cfg,
        )))
    })
}
inventory::submit! {
    crate::registries::RustAlternative { replaces: "processor.checker.jsonlint", by: "processor.checker.ijsonlint" }
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 1,
        name: "ijsonlint",
        processor_type: crate::processor::ProcessorType::Checker,
        create: plugin_create,
        defconfig_json: crate::registries::default_config_json::<crate::config::CheckerConfig>,
        fields: &[],
        omit_standard_fields: &["command", "formats", "args", "output_dir", "required_tools", "batch"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[".json"], src_exclude_dirs: &[] }),
        defaults: None,
        keywords: &["json", "linter", "validator"],
        description: "Lint JSON files (in-process)",
        implementation: crate::registries::Implementation::Builtin,
        supports_batch: false,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: None,
    }
}
