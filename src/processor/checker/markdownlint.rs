use anyhow::Result;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::config::StandardConfig;
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::processor::{Processor, check_command_output, run_command};

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct MarkdownlintConfig {
    #[serde(flatten)]
    pub standard: StandardConfig,
}

pub struct MarkdownlintProcessor {
    config: MarkdownlintConfig,
}

impl MarkdownlintProcessor {
    pub const fn new(config: MarkdownlintConfig) -> Self {
        Self { config }
    }
}

impl Processor for MarkdownlintProcessor {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    /// One product per scanned file (`discover_checker_products`).
    fn discovery(&self) -> crate::processor::Discovery {
        crate::processor::Discovery::PerFile
    }

    // Serialize the FULL config (the trait default covers StandardConfig
    // only), so the extra fields reach config-change detection.
    fn config_json(&self) -> Option<String> {
        crate::processor::ProcessorBase::config_json(&self.config)
    }

    fn required_tools(&self) -> Vec<String> {
        crate::processor::with_declared_tools(
            vec![self.config.standard.command.clone()],
            &self.config.standard,
        )
    }

    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        crate::processor::discover_checker_products(
            graph,
            &self.config.standard,
            file_index,
            &self.config.standard.dep_inputs,
            &self.config.standard.dep_auto,
            crate::config::output_config_hash(
                &self.config,
                &crate::config::checksum_fields_of(instance_name),
            ),
            instance_name,
        )
    }

    fn execute(&self, ctx: &crate::invocation::Invocation<'_>, product: &Product) -> Result<()> {
        let file = product.primary_input();
        let mut cmd = Command::new(&self.config.standard.command);
        for arg in &self.config.standard.args {
            cmd.arg(arg);
        }
        cmd.arg(file);
        let output = run_command(ctx, &cmd)?;
        check_command_output(&output, format_args!("markdownlint {}", file.display()))
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| Box::new(MarkdownlintProcessor::new(cfg)))
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 1,
        name: "markdownlint",
        processor_type: crate::processor::ProcessorType::Checker,
        create: plugin_create,
        fields: &[],
        omit_standard_fields: &["formats", "output_dir", "batch"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[".md"], src_exclude_dirs: &[] }),
        // markdownlint-cli's `projectConfigFiles` (looked up in the working
        // directory) plus the `.markdownlintignore` it reads by default.
        defaults: Some(crate::config::ProcessorDefaults { command: "markdownlint", dep_auto: &[".markdownlint.jsonc", ".markdownlint.json", ".markdownlint.yaml", ".markdownlint.yml", ".markdownlintignore"], ..crate::config::ProcessorDefaults::EMPTY }),
        defconfig_json: crate::registries::default_config_json::<MarkdownlintConfig>,
        keywords: &["markdown", "md", "linter", "node", "npm"],
        description: "Lint Markdown files using markdownlint",
        implementation: crate::registries::Implementation::External,
        supports_batch: false,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: None,
    }
}
inventory::submit! { crate::tools::ToolInfo {
    name: "markdownlint", runtime: "node",
    project: Some(crate::tools::InstallMethod::new("npm", "markdownlint-cli")),
    machine: Some(crate::tools::InstallMethod::new("npm", "markdownlint-cli")),
    alternatives: &[], prefer: None, sandbox_writable: &[], needs_network: false,
} }
