use anyhow::Result;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::config::StandardConfig;
use crate::graph::Product;
use crate::processor::{check_command_output, run_command};

/// `ClangTidy` config. Custom fields: `compiler_args`.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ClangTidyConfig {
    #[serde(default)]
    pub compiler_args: Vec<String>,
    #[serde(flatten)]
    pub standard: StandardConfig,
}

pub struct ClangTidyProcessor {
    config: ClangTidyConfig,
}

impl ClangTidyProcessor {
    pub const fn new(config: ClangTidyConfig) -> Self {
        Self { config }
    }

    fn execute_product(
        &self,
        ctx: &crate::invocation::Invocation<'_>,
        product: &Product,
    ) -> Result<()> {
        let mut cmd = Command::new("clang-tidy");
        for arg in &self.config.standard.args {
            cmd.arg(arg);
        }
        cmd.arg(product.primary_input());
        // Add -- to separate clang-tidy args from compiler args
        cmd.arg("--");
        for arg in &self.config.compiler_args {
            cmd.arg(arg);
        }

        let output = run_command(ctx, &cmd)?;
        check_command_output(&output, "clang-tidy")
    }
}

impl crate::processor::Processor for ClangTidyProcessor {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    /// One product per scanned file (`discover_checker_products`).
    fn discovery(&self) -> crate::processor::Discovery {
        crate::processor::Discovery::PerFile
    }

    fn auto_detect(&self, file_index: &crate::file_index::FileIndex) -> bool {
        crate::processor::checker_auto_detect(&self.config.standard, file_index)
    }

    fn required_tools(&self) -> Vec<String> {
        crate::processor::with_declared_tools(vec!["clang-tidy".to_string()], &self.config.standard)
    }

    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut crate::graph::BuildGraph,
        file_index: &crate::file_index::FileIndex,
        instance_name: &str,
    ) -> anyhow::Result<()> {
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
        self.execute_product(ctx, product)
    }

    fn config_json(&self) -> Option<String> {
        serde_json::to_string(&self.config).ok()
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| Box::new(ClangTidyProcessor::new(cfg)))
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 1,
        name: "clang_tidy",
        processor_type: crate::processor::ProcessorType::Checker,
        create: plugin_create,
        fields: &[
            crate::config::FieldSpec { name: "compiler_args", ty: crate::config::FieldType::StringArray,
                affects_output: true, required: false,
                doc: "Compiler flags forwarded to clang-tidy for parsing" },
        ],
        omit_standard_fields: &["command", "formats", "output_dir", "batch"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[".c", ".cc"], src_exclude_dirs: &[] }),
        // clang-tidy finds `.clang-tidy` in the source file's parent
        // directories (that is the only name its options provider knows).
        // `compile_commands.json` is not an input: `execute_product` always
        // passes `--` with `compiler_args`, and with `--` clang-tidy uses that
        // fixed compilation database and never looks for a `compile_commands.json`.
        defaults: Some(crate::config::ProcessorDefaults { dep_auto: &[".clang-tidy"], ..crate::config::ProcessorDefaults::EMPTY }),
        defconfig_json: crate::registries::default_config_json::<ClangTidyConfig>,
        keywords: &["c", "cpp", "linter", "clang", "checker", "cc", "h", "hpp"],
        description: "Run clang-tidy static analysis on C/C++ source files",
        implementation: crate::registries::Implementation::External,
        supports_batch: false,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: None,
    }
}
inventory::submit! { crate::tools::ToolInfo {
    name: "clang-tidy", runtime: "system",
    project: None,
    machine: Some(crate::tools::InstallMethod::new("apt", "clang-tidy")),
    alternatives: &[], prefer: None, sandbox_writable: &[], needs_network: false,
} }
