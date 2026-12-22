use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::{PlannedOutput, add_planned_products};
use crate::config::{StandardConfig, output_config_hash, resolve_extra_inputs};
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::processor::{
    Processor, anchor_display_dir, check_command_output, ensure_output_dir, run_in_anchor_dir,
};

const STAMP_DIR: &str = "out/processor.mass_generator.pip";
const ROOT_STAMP: &str = "out/processor.mass_generator.pip/root.stamp";

fn stamp_path(anchor_dir: &Path) -> PathBuf {
    if anchor_dir.as_os_str().is_empty() {
        return PathBuf::from(ROOT_STAMP);
    }
    let flat = anchor_dir.to_string_lossy().replace('/', "_");
    Path::new(STAMP_DIR).join(format!("{flat}.stamp"))
}

/// The file a requirements line pulls in, if it is one of pip's include
/// options: `-r other.txt`, `--requirement other.txt`, `-c constraints.txt`,
/// `--constraint constraints.txt`, with a space, `=` or (short form) nothing
/// between the option and the file.
fn included_file(line: &str) -> Option<&str> {
    let line = line.split(" #").next().unwrap_or(line).trim();
    for long in ["--requirement", "--constraint"] {
        if let Some(rest) = line.strip_prefix(long) {
            // `--requirements-typo` is another word, not this option.
            if !rest.starts_with(['=', ' ', '\t']) {
                return None;
            }
            let file = rest.trim_start_matches('=').trim();
            return (!file.is_empty()).then_some(file);
        }
    }
    for short in ["-r", "-c"] {
        if let Some(rest) = line.strip_prefix(short) {
            let file = rest.trim();
            return (!file.is_empty()).then_some(file);
        }
    }
    None
}

/// The requirement and constraint files `requirements` includes, and
/// theirs, each resolved against the file that names it as pip does. They
/// decide what is installed as much as the top file, so they are inputs. A
/// URL, or a file that is not there, is left for pip to report.
fn included_requirement_files(requirements: &Path) -> Result<Vec<PathBuf>> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut pending = vec![requirements.to_path_buf()];
    while let Some(file) = pending.pop() {
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("Failed to read {}", file.display()))?;
        let dir = crate::processor::parent_dir_or_empty(&file);
        for name in text.lines().filter_map(included_file) {
            if name.contains("://") {
                continue;
            }
            let path = crate::processor::resolve_anchor_path(dir, name);
            if path.is_file() && path != requirements && !found.contains(&path) {
                found.push(path.clone());
                pending.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
/// Pip config. Custom: none (uses standard.command as the pip executable).
pub struct PipConfig {
    #[serde(flatten)]
    pub standard: StandardConfig,
}

pub struct PipProcessor {
    config: PipConfig,
}

impl PipProcessor {
    pub const fn new(config: PipConfig) -> Self {
        Self { config }
    }

    /// Run pip install -r requirements.txt in the file's directory
    fn execute_pip(
        &self,
        ctx: &crate::build_context::BuildContext,
        requirements_txt: &Path,
    ) -> Result<()> {
        let mut cmd = Command::new(&self.config.standard.command);
        cmd.arg("install");
        cmd.arg("-r").arg(
            requirements_txt
                .file_name()
                .context("requirements.txt path has no filename")?,
        );
        for arg in &self.config.standard.args {
            cmd.arg(arg);
        }
        let output = run_in_anchor_dir(ctx, &mut cmd, requirements_txt)?;
        check_command_output(
            &output,
            format_args!("pip install in {}", anchor_display_dir(requirements_txt)),
        )
    }
}

impl Processor for PipProcessor {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    /// One product per scanned requirements file; no sibling lookup.
    fn discovery(&self) -> crate::processor::Discovery {
        crate::processor::Discovery::PerFile
    }

    fn auto_detect(&self, file_index: &FileIndex) -> bool {
        !file_index.scan(&self.config.standard, false).is_empty()
    }

    fn config_json(&self) -> Option<String> {
        serde_json::to_string(&self.config).ok()
    }

    fn required_tools(&self) -> Vec<String> {
        crate::processor::with_declared_tools(
            vec![
                self.config.standard.command.clone(),
                crate::python_env::interpreter(),
            ],
            &self.config.standard,
        )
    }

    fn discover(
        &self,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        let files = file_index.scan(&self.config.standard, false);
        if files.is_empty() {
            return Ok(());
        }

        let config_hash = output_config_hash(
            &self.config,
            &crate::config::checksum_fields_of(instance_name),
        );
        let extra = resolve_extra_inputs(&self.config.standard.dep_inputs)?;

        let mut planned = Vec::with_capacity(files.len());
        for anchor in files {
            let anchor_dir = anchor
                .parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default();
            let mut sources = vec![anchor.clone()];
            sources.extend(included_requirement_files(&anchor)?);
            planned.push(PlannedOutput {
                path: stamp_path(&anchor_dir),
                sources,
            });
        }

        add_planned_products(graph, &planned, instance_name, &config_hash, &extra)
    }

    fn execute(&self, ctx: &crate::build_context::BuildContext, product: &Product) -> Result<()> {
        self.execute_pip(ctx, product.primary_input())?;
        let stamp = product.primary_output();
        ensure_output_dir(stamp)?;
        std::fs::write(stamp, "installed\n")
            .with_context(|| format!("Failed to write pip install stamp {}", stamp.display()))
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| Box::new(PipProcessor::new(cfg)))
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 2,
        name: "pip",
        processor_type: crate::processor::ProcessorType::MassGenerator,
        create: plugin_create,
        fields: &[],
        omit_standard_fields: &["formats", "dep_auto", "output_dir", "batch"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &["requirements.txt"], src_exclude_dirs: &[] }),
        defaults: Some(crate::config::ProcessorDefaults { command: "pip", ..crate::config::ProcessorDefaults::EMPTY }),
        defconfig_json: crate::registries::default_config_json::<PipConfig>,
        keywords: &["python", "pip", "package-manager", "py"],
        description: "Install Python dependencies using pip",
        implementation: crate::registries::Implementation::External,
        supports_batch: false,
        caches_outputs: false,
        sandboxable: true,
        max_jobs_cap: Some(1),
    }
}
inventory::submit! { crate::tools::ToolInfo {
    name: "pip", runtime: "python",
    project: None,
    machine: Some(crate::tools::InstallMethod::new("apt", "python3-pip")),
    // pip downloads packages and installs them into the active environment,
    // the project's `.venv`.
    alternatives: &[], prefer: None, sandbox_writable: &[".venv", "**/__pycache__"], needs_network: true,
} }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_options_are_recognised_in_every_spelling() {
        assert_eq!(included_file("-r base.txt"), Some("base.txt"));
        assert_eq!(included_file("-rbase.txt"), Some("base.txt"));
        assert_eq!(
            included_file("-c constraints.txt  # pins"),
            Some("constraints.txt")
        );
        assert_eq!(included_file("--requirement base.txt"), Some("base.txt"));
        assert_eq!(included_file("--constraint=c.txt"), Some("c.txt"));
        assert_eq!(included_file("requests"), None);
        assert_eq!(included_file("--requirements-typo x"), None);
    }

    #[test]
    fn included_files_are_followed_from_the_file_that_names_them() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("requirements.txt"), "-r sub/base.txt\nrequests\n").unwrap();
        std::fs::write(root.join("sub/base.txt"), "-c pins.txt\n-r missing.txt\n").unwrap();
        std::fs::write(root.join("sub/pins.txt"), "requests==1\n").unwrap();
        assert_eq!(
            included_requirement_files(&root.join("requirements.txt")).unwrap(),
            vec![root.join("sub/base.txt"), root.join("sub/pins.txt")]
        );
    }
}
