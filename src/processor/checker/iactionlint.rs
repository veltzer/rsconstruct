//! iactionlint checker: actionlint's rules, in-process.
//!
//! The engine is `crate::engines::actionlint`, a port of actionlint v1.7.12. This
//! file is the processor around it: which config file is read, how the
//! repository root is found, how problems are reported.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::StandardConfig;
use crate::engines::actionlint::{Config as LintConfig, Linter};

/// Where actionlint looks for its configuration, in order.
const CONFIG_FILES: &[&str] = &[".github/actionlint.yaml", ".github/actionlint.yml"];

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct IactionlintConfig {
    /// The actionlint config file to read. Empty means actionlint's own
    /// lookup: `.github/actionlint.yaml`, then `.github/actionlint.yml`,
    /// else no configuration.
    #[serde(default)]
    pub config_file: String,
    #[serde(flatten)]
    pub standard: StandardConfig,
}

pub struct IactionlintProcessor {
    config: IactionlintConfig,
    /// The linter with its configuration and per-repository caches, built
    /// once per build. The error is kept as text so every product reports
    /// the same config failure.
    linter: crate::processor::BuiltOnce<Linter>,
}

impl IactionlintProcessor {
    pub const fn new(config: IactionlintConfig) -> Self {
        Self {
            config,
            linter: crate::processor::BuiltOnce::new(),
        }
    }

    fn read_config(&self) -> Result<Option<LintConfig>> {
        let path = if self.config.config_file.is_empty() {
            match CONFIG_FILES.iter().map(Path::new).find(|p| p.is_file()) {
                Some(p) => p.to_path_buf(),
                None => return Ok(None),
            }
        } else {
            PathBuf::from(&self.config.config_file)
        };
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read actionlint config {}", path.display()))?;
        let config = LintConfig::parse(&text)
            .map_err(|e| anyhow::anyhow!("could not parse config file {}: {e}", path.display()))?;
        Ok(Some(config))
    }

    fn build_linter(&self) -> Result<Linter> {
        let config = self.read_config()?;
        // rsconstruct runs in the project root, which is the repository
        // root actionlint resolves `./.github/actions/...` against.
        let root = std::env::current_dir().context("Failed to get the current directory")?;
        Ok(Linter::new(Some(root.clone()), root, config))
    }

    fn linter(&self) -> Result<&Linter> {
        self.linter.get(|| self.build_linter())
    }

    fn check_files(&self, files: &[&Path]) -> Result<()> {
        let linter = self.linter()?;
        let mut failures = Vec::new();
        for file in files {
            let bytes = std::fs::read(file)
                .with_context(|| format!("Failed to read {}", file.display()))?;
            let path = file.display().to_string();
            for error in linter.lint(&path, &bytes) {
                failures.push(format!("{path}:{error}"));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            bail!("{}", failures.join("\n"))
        }
    }
}

impl crate::processor::FileCheck for IactionlintProcessor {
    type Config = IactionlintConfig;

    fn config(&self) -> &IactionlintConfig {
        &self.config
    }

    fn standard(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    /// A named `config_file` is an input of every product (it must exist);
    /// the default files are `dep_auto` inputs.
    fn extra_dep_inputs(&self) -> Result<Vec<String>> {
        let named = crate::processor::named_config_file(
            "iactionlint",
            "config_file",
            &self.config.config_file,
            "",
        )?;
        Ok(named.into_iter().collect())
    }

    fn check(&self, file: &std::path::Path) -> Result<()> {
        self.check_files(&[file])
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| {
        Box::new(crate::processor::BuiltinChecker(IactionlintProcessor::new(
            cfg,
        )))
    })
}
inventory::submit! {
    crate::registries::RustAlternative { replaces: "processor.checker.actionlint", by: "processor.checker.iactionlint" }
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 2,
        name: "iactionlint",
        processor_type: crate::processor::ProcessorType::Checker,
        create: plugin_create,
        defconfig_json: crate::registries::default_config_json::<IactionlintConfig>,
        fields: &[
            crate::config::FieldSpec { name: "config_file", ty: crate::config::FieldType::Path,
                affects_output: true, required: false,
                doc: "actionlint config file to read; empty means .github/actionlint.yaml, then .github/actionlint.yml, else no configuration" },
        ],
        omit_standard_fields: &["command", "formats", "args", "output_dir", "required_tools", "batch"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[".yml", ".yaml"], src_exclude_dirs: &[] }),
        defaults: Some(crate::config::ProcessorDefaults { dep_auto: CONFIG_FILES, ..crate::config::ProcessorDefaults::EMPTY }),
        keywords: &["github", "actions", "workflow", "ci", "linter", "yaml", "actionlint", "rust"],
        description: "Lint GitHub Actions workflow files with actionlint's rules (in-process)",
        implementation: crate::registries::Implementation::Builtin,
        supports_batch: false,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: None,
    }
}
