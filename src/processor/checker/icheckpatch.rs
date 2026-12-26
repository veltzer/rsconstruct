//! icheckpatch checker: the Linux kernel's `checkpatch.pl`, in-process.
//!
//! The engine is `crate::engines::checkpatch`, a port of `checkpatch.pl`
//! as `--no-tree -f` runs it on one file. This file is the processor
//! around it: each file is checked on its own, as `checkpatch.pl --no-tree
//! -f FILE` checks it, and a file fails on any ERROR, WARNING or CHECK,
//! with checkpatch's report as the message.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::config::StandardConfig;
use crate::engines::checkpatch::{Checker, Outcome, timestamp};

pub struct IcheckpatchProcessor {
    config: StandardConfig,
}

impl IcheckpatchProcessor {
    pub const fn new(config: StandardConfig) -> Self {
        Self { config }
    }

    fn check_file(file: &Path) -> Result<()> {
        let bytes =
            std::fs::read(file).with_context(|| format!("Failed to read {}", file.display()))?;
        let metadata = std::fs::metadata(file)
            .with_context(|| format!("Failed to stat {}", file.display()))?;
        let block = usize::try_from(crate::platform::block_size(&metadata)).unwrap_or(usize::MAX);
        let mtime = metadata
            .modified()
            .with_context(|| format!("Failed to read the mtime of {}", file.display()))?;
        let name = file.as_os_str().as_encoded_bytes();
        match Checker::check_file(name, &bytes, block, &timestamp(mtime)) {
            Outcome::Report { clean: true, .. } => Ok(()),
            Outcome::Report {
                output,
                clean: false,
            } => {
                bail!(
                    "{}",
                    String::from_utf8_lossy(&output).trim_end_matches('\n')
                )
            }
            Outcome::Fatal(message) => bail!("checkpatch died on {}: {message}", file.display()),
        }
    }
}

impl crate::processor::FileCheck for IcheckpatchProcessor {
    type Config = StandardConfig;

    fn config(&self) -> &StandardConfig {
        &self.config
    }

    fn standard(&self) -> &crate::config::StandardConfig {
        &self.config
    }

    /// No `execute_batch`: checking in-process has no start-up cost for a
    /// batch to share, and a batch runs its files one after another on a
    /// single worker, so files are checked in parallel as separate
    /// products instead (`supports_batch: false`).
    fn check(&self, file: &std::path::Path) -> Result<()> {
        Self::check_file(file)
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| {
        Box::new(crate::processor::BuiltinChecker(IcheckpatchProcessor::new(
            cfg,
        )))
    })
}
inventory::submit! {
    crate::registries::RustAlternative { replaces: "processor.checker.checkpatch", by: "processor.checker.icheckpatch" }
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 2,
        name: "icheckpatch",
        processor_type: crate::processor::ProcessorType::Checker,
        create: plugin_create,
        defconfig_json: crate::registries::default_config_json::<StandardConfig>,
        fields: &[],
        omit_standard_fields: &[
        "command",
        "formats",
        "args",
        "output_dir",
        "required_tools",
        "batch",
    ],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[".c", ".h"], src_exclude_dirs: &[] }),
        defaults: None,
        keywords: &["c", "linux", "kernel", "checker", "patch", "checkpatch", "rust"],
        description: "Check C source files with the Linux kernel's checkpatch.pl rules (in-process)",
        implementation: crate::registries::Implementation::Builtin,
        supports_batch: false,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: None,
    }
}
