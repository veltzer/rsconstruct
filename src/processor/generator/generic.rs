use anyhow::Result;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::config::StandardConfig;
use crate::config::output_config_hash;
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::processor::{
    Processor, check_command_output, config_file_inputs, execute_generator_batch, run_command,
};

fn default_generator_output_extension() -> String {
    "out".into()
}

/// Generator config. Custom: `output_extension`.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct GeneratorConfig {
    #[serde(default = "default_generator_output_extension")]
    pub output_extension: String,
    #[serde(flatten)]
    pub standard: StandardConfig,
}

impl Default for GeneratorConfig {
    fn default() -> Self {
        Self {
            output_extension: "out".into(),
            standard: StandardConfig::default(),
        }
    }
}

pub struct GeneratorProcessor {
    config: GeneratorConfig,
}

impl GeneratorProcessor {
    pub const fn new(config: GeneratorConfig) -> Self {
        Self { config }
    }

    const fn should_process(&self) -> bool {
        !self.config.standard.command.is_empty()
    }

    fn execute_product(
        &self,
        ctx: &crate::invocation::Invocation<'_>,
        product: &Product,
    ) -> Result<()> {
        self.run_pairs(ctx, &[(product.primary_input(), product.primary_output())])
    }

    fn run_pairs(
        &self,
        ctx: &crate::invocation::Invocation<'_>,
        pairs: &[(&Path, &Path)],
    ) -> Result<()> {
        for pair in pairs {
            crate::processor::ensure_output_dir(pair.1)?;
        }

        let command = self
            .config
            .standard
            .require_command(crate::processor::names::GENERATOR)?;
        let mut cmd = Command::new(command);
        for arg in &self.config.standard.args {
            cmd.arg(arg);
        }
        for (input, output) in pairs {
            cmd.arg(input);
            cmd.arg(output);
        }

        let out = run_command(ctx, &cmd)?;
        check_command_output(&out, format_args!("{} ({} file(s))", command, pairs.len()))
    }
}

impl Processor for GeneratorProcessor {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    /// One product per scanned file, its output path derived from the file.
    fn discovery(&self) -> crate::processor::Discovery {
        crate::processor::Discovery::PerFile
    }

    fn config_json(&self) -> Option<String> {
        crate::processor::ProcessorBase::config_json(&self.config)
    }

    fn auto_detect(&self, file_index: &FileIndex) -> bool {
        self.should_process() && !file_index.scan(&self.config.standard, true).is_empty()
    }

    fn required_tools(&self) -> Vec<String> {
        let tools = if self.config.standard.command.is_empty() {
            Vec::new()
        } else {
            vec![self.config.standard.command.clone()]
        };
        crate::processor::with_declared_tools(tools, &self.config.standard)
    }

    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        if !self.should_process() {
            return Ok(());
        }
        let files = file_index.scan(&self.config.standard, true);
        if files.is_empty() {
            return Ok(());
        }

        let hash = Some(output_config_hash(
            &self.config,
            &crate::config::checksum_fields_of(instance_name),
        ));
        // If the command is a local file, depend on its contents
        let mut dep_inputs = self.config.standard.dep_inputs.clone();
        dep_inputs.extend(config_file_inputs(&self.config.standard.command));
        let extra =
            crate::processor::resolve_dep_inputs(&dep_inputs, &self.config.standard.dep_auto)?;
        let src_dirs = self.config.standard.src_dirs();

        for source in &files {
            let output = super::output_path(
                source,
                src_dirs,
                &self.config.standard.output_dir,
                &self.config.output_extension,
            );
            let mut inputs = Vec::with_capacity(1 + extra.len());
            inputs.push(source.clone());
            inputs.extend_from_slice(&extra);
            graph.add_product(inputs, vec![output], instance_name, hash.clone())?;
        }
        Ok(())
    }

    fn execute(&self, ctx: &crate::invocation::Invocation<'_>, product: &Product) -> Result<()> {
        self.execute_product(ctx, product)
    }

    fn execute_batch(
        &self,
        ctx: &crate::invocation::Invocation<'_>,
        products: &[&Product],
    ) -> Vec<Result<()>> {
        execute_generator_batch(ctx, products, |ctx, pairs| self.run_pairs(ctx, pairs))
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| Box::new(GeneratorProcessor::new(cfg)))
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 1,
        name: "generic",
        processor_type: crate::processor::ProcessorType::Generator,
        create: plugin_create,
        fields: &[
            crate::config::FieldSpec { name: "output_extension", ty: crate::config::FieldType::String,
                affects_output: true, required: false,
                doc: "File extension for generated output files" },
        ],
        omit_standard_fields: &["formats"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[], src_exclude_dirs: &[] }),
        // The command is handed the input and output paths, and a script
        // can put either into what it writes (a driver that includes its
        // source by path): results are keyed by path unless the user says
        // the output depends on content alone.
        defaults: Some(crate::config::ProcessorDefaults { output_dir: "out/processor.generator.generic", output_depends_on_input_name: true, ..crate::config::ProcessorDefaults::EMPTY }),
        defconfig_json: crate::registries::default_config_json::<GeneratorConfig>,
        keywords: &["generator", "generic"],
        description: "Run a user-configured script as a generator",
        implementation: crate::registries::Implementation::External,
        supports_batch: true,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: None,
    }
}
