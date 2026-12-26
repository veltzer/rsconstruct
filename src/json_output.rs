//! JSON output mode for machine-readable build events.
//!
//! When enabled, rsconstruct outputs JSON Lines (one JSON object per line) instead of
//! human-readable text. This is useful for CI integration, build dashboards,
//! and IDE integration.

use serde::Serialize;

use crate::errors;
use std::io::{self, Write};
use std::time::Duration;

/// Check if JSON output mode is enabled.
pub fn is_json_mode() -> bool {
    crate::runtime_flags::json_mode()
}

/// Whether human-readable text may be written to stdout.
///
/// False under `--json` (stdout carries only JSON events, so any prose
/// would corrupt the stream) and under `--quiet`. Every human-facing
/// `println!` on the build path must be gated on this — checking only
/// `quiet()` is the mistake that let progress lines leak into `--json`
/// output.
/// Uses the non-panicking flag accessors so it is safe to call from library
/// code exercised by unit tests, which never run `runtime_flags::init`.
pub fn human_output_enabled() -> bool {
    !crate::runtime_flags::json_mode_or_default() && !crate::runtime_flags::quiet_or_default()
}

/// Status of a completed product in a build.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductStatus {
    Success,
    Failed,
    Skipped,
    Restored,
    /// Not run, because a product it depends on failed.
    Blocked,
    /// Started, and its tool was stopped by an interrupt before it
    /// finished. It did not fail and will run again in the next build.
    Interrupted,
    /// Never reached: the build was interrupted or stopped on an error
    /// before this product's turn came. Reported when the build is over.
    NotRun,
}

/// Build event types for JSON output.
#[derive(Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum BuildEvent {
    /// Build is starting
    BuildStart {
        /// Total number of products to process
        total_products: usize,
    },

    /// A product is about to be processed
    ProductStart {
        /// Product identifier
        product: String,
        /// Processor name
        processor: String,
    },

    /// A product completed successfully
    ProductComplete {
        /// Product identifier
        product: String,
        /// Processor name
        processor: String,
        /// Build status
        status: ProductStatus,
        /// Duration in milliseconds (if executed)
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        /// Error message (if failed)
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },

    /// Build completed
    BuildSummary {
        /// Total products
        total: usize,
        /// Successfully processed
        success: usize,
        /// Failed: one entry of `errors` each
        failed: usize,
        /// Not run because a product they depend on failed
        blocked: usize,
        /// Skipped (unchanged)
        skipped: usize,
        /// Restored from cache
        restored: usize,
        /// Never reached: the build stopped (an interrupt, or an error
        /// without `--keep-going`) before these products were considered
        not_run: usize,
        /// Whether an interrupt (Ctrl+C, SIGTERM, SIGHUP) stopped the build
        interrupted: bool,
        /// Total duration in milliseconds
        duration_ms: u64,
        /// List of error messages
        #[serde(skip_serializing_if = "Vec::is_empty")]
        errors: Vec<String>,
    },

    /// What a build did with outputs no product declares any more
    /// (`[build] remove_orphan_outputs`). Emitted after the summary, and
    /// only when there was such an output.
    OrphanOutputs {
        /// Removed from disk
        removed: Vec<String>,
        /// Kept, because they changed since the build that wrote them
        kept_changed: Vec<String>,
        /// Kept, because git tracks them
        kept_tracked: Vec<String>,
    },

    /// `watch` saw a change and is about to build again
    WatchRebuild,

    /// A build under `watch` ended in an error, or could not start because
    /// the configuration did not load, or the file watcher itself reported
    /// one. `watch` keeps running. A build that got as far as running
    /// products has also emitted its own summary, with the failures in it.
    WatchError {
        /// The full error chain
        error: String,
    },
}

/// Processor file entry for `rsconstruct processor files --json`.
#[derive(Debug, Serialize)]
pub struct ProcessorFileEntry {
    pub processor: String,
    pub processor_type: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

/// What a processor can do, as `processor list --json` reports it.
#[derive(Debug, Serialize)]
pub struct ProcessorCapabilities {
    /// Whether the processor can take several input files in one tool
    /// invocation (the plugin's `supports_batch`, as `info --json` reports
    /// it). A user's `batch = false` can switch batching off for an instance,
    /// but never on for a processor that reports `false` here.
    pub supports_batch: bool,
    /// Whether a cache hit stands in for a run (see `ProcessorPlugin::caches_outputs`).
    pub caches_outputs: bool,
    /// Whether the processor can run under `execution_model = "sandbox"`
    /// (see `ProcessorPlugin::sandboxable`).
    pub sandboxable: bool,
}

/// Entry for `rsconstruct processor list --json`.
#[derive(Debug, Serialize)]
pub struct ProcessorListEntry {
    pub name: String,
    pub processor_type: String,
    // No enabled/detected here: this is the registry, read without a
    // project. `processor used` says what a project enables and detects.
    /// What the processor can do (serialized as three keys of this entry).
    #[serde(flatten)]
    pub capabilities: ProcessorCapabilities,
    pub builtin: bool,
    /// Whether the implementation (rsconstruct itself for a builtin processor,
    /// the external tool otherwise) is written in Rust.
    pub rust: bool,
    /// The Rust processors that can replace this one (empty when it is
    /// Rust already, or when none can).
    pub rust_alternatives: Vec<String>,
    pub description: String,
}

/// A single install method for a tool.
#[derive(Debug, Serialize)]
pub struct ToolInstallMethodEntry {
    pub method: String,
    pub command: String,
    /// The targets ("project", "machine") this method can install to.
    pub targets: Vec<String>,
    /// The targets this method is the tool's install for; empty for an
    /// alternative, which no install chooses.
    pub slots: Vec<String>,
}

impl ToolInstallMethodEntry {
    /// One entry per method the tool lists (see `ToolInfo::methods`).
    pub fn all(info: &crate::tools::ToolInfo) -> Vec<Self> {
        info.methods()
            .into_iter()
            .map(|(m, targets)| Self {
                method: m.method.to_string(),
                command: m.command(),
                targets: m.targets().iter().map(|t| t.as_str().to_string()).collect(),
                slots: targets.iter().map(|t| t.as_str().to_string()).collect(),
            })
            .collect()
    }
}

/// Entry for `rsconstruct tool list --json`.
#[derive(Debug, Serialize)]
pub struct ToolListEntry {
    pub tool: String,
    pub installed: bool,
    pub runtime: String,
    pub processor: Vec<String>,
    /// The target `tool install` uses for this tool ("project" or "machine").
    pub preferred: Option<String>,
    pub install_methods: Vec<ToolInstallMethodEntry>,
    /// Where the tool writes its own state in the project, which a
    /// sandboxed processor running it may write (`ToolInfo::sandbox_writable`).
    pub sandbox_writable: Vec<String>,
    /// Whether the tool reaches the network, which gives a sandboxed
    /// processor running it the network (`ToolInfo::needs_network`).
    pub needs_network: bool,
}

impl ToolListEntry {
    /// The entry for `tool`, run by `processor`. `info` is None for a tool
    /// the registry does not know (a `required_tools` name).
    pub fn new(tool: &str, info: Option<&crate::tools::ToolInfo>, processor: Vec<String>) -> Self {
        Self {
            tool: tool.to_string(),
            installed: which::which(tool).is_ok(),
            runtime: info.map_or("unknown", |i| i.runtime).to_string(),
            processor,
            preferred: info
                .and_then(crate::tools::ToolInfo::preferred_target)
                .map(|t| t.as_str().to_string()),
            install_methods: info.map(ToolInstallMethodEntry::all).unwrap_or_default(),
            sandbox_writable: info.map_or_else(Vec::new, |i| {
                i.sandbox_writable
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            }),
            needs_network: info.is_some_and(|i| i.needs_network),
        }
    }
}

/// Output for `rsconstruct tool stats --json`.
#[derive(Debug, Serialize)]
pub struct ToolStatsOutput {
    pub tools: Vec<ToolStat>,
    pub runtimes: Vec<RuntimeStat>,
    pub summary: StatsSummary,
}

/// Per-tool availability info for `rsconstruct tool stats --json`.
#[derive(Debug, Serialize)]
pub struct ToolStat {
    pub name: String,
    pub installed: bool,
    pub runtime: String,
    pub processor: Vec<String>,
    pub install_command: Option<String>,
}

/// Per-runtime summary for `rsconstruct tool stats --json`.
#[derive(Debug, Serialize)]
pub struct RuntimeStat {
    pub runtime: String,
    pub total: usize,
    pub installed: usize,
    pub missing: usize,
}

/// Overall summary for `rsconstruct tool stats --json`.
#[derive(Debug, Serialize)]
pub struct StatsSummary {
    pub total_tools: usize,
    pub installed: usize,
    pub missing: usize,
}

/// Per-language SLOC entry for JSON output.
#[derive(Debug, Serialize)]
pub struct SlocLanguageEntry {
    pub language: String,
    pub files: usize,
    pub blank: usize,
    pub comment: usize,
    pub code: usize,
}

/// SLOC totals for JSON output.
#[derive(Debug, Serialize)]
pub struct SlocTotals {
    pub files: usize,
    pub blank: usize,
    pub comment: usize,
    pub code: usize,
}

/// COCOMO estimation for JSON output.
#[derive(Debug, Serialize)]
pub struct SlocCocomoEstimate {
    pub effort_person_months: f64,
    pub schedule_months: f64,
    pub people: f64,
    pub cost: f64,
    pub salary: u64,
}

/// Top-level SLOC output for JSON mode.
#[derive(Debug, Serialize)]
pub struct SlocOutput {
    pub languages: Vec<SlocLanguageEntry>,
    pub total: SlocTotals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cocomo: Option<SlocCocomoEstimate>,
}

/// Emit a JSON event to stdout.
pub fn emit(event: &BuildEvent) {
    if !is_json_mode() {
        return;
    }

    let json = serde_json::to_string(event).expect(errors::JSON_SERIALIZE);
    let mut stdout = io::stdout().lock();
    // Intentionally discard write errors: stdout may be a broken pipe (SIGPIPE)
    // when the consumer closes early, which is not an error we can recover from.
    let _ = writeln!(stdout, "{json}");
}

/// Emit a `watch_error` event carrying the whole error chain.
pub fn emit_watch_error(error: &str) {
    emit(&BuildEvent::WatchError {
        error: error.to_string(),
    });
}

/// Emit a build start event.
pub fn emit_build_start(total_products: usize) {
    emit(&BuildEvent::BuildStart { total_products });
}

/// Emit a product start event.
pub fn emit_product_start(product: &str, processor: &str) {
    emit(&BuildEvent::ProductStart {
        product: product.to_string(),
        processor: processor.to_string(),
    });
}

/// Emit a product complete event.
pub fn emit_product_complete(
    product: &str,
    processor: &str,
    status: ProductStatus,
    duration: Option<Duration>,
    error: Option<&str>,
) {
    emit(&BuildEvent::ProductComplete {
        product: product.to_string(),
        processor: processor.to_string(),
        status,
        duration_ms: duration.map(crate::numeric::duration_millis),
        error: error.map(std::string::ToString::to_string),
    });
}

/// How a build's products ended, for the summary event. `total` is the sum
/// of the others plus the products the build never reached ([`BuildCounts::not_run`]).
#[derive(Debug, Clone, Copy)]
pub struct BuildCounts {
    pub total: usize,
    pub success: usize,
    /// Products that failed: one entry of the summary's `errors` each.
    pub failed: usize,
    /// Products not run because a product they depend on failed.
    pub blocked: usize,
    pub skipped: usize,
    pub restored: usize,
    /// Whether an interrupt stopped the build.
    pub interrupted: bool,
}

impl BuildCounts {
    /// The products the build never reached: what is left of `total` once
    /// every product that ended one way or another is taken out.
    pub const fn not_run(&self) -> usize {
        self.total.saturating_sub(
            self.success + self.failed + self.blocked + self.skipped + self.restored,
        )
    }
}

/// Emit a build summary event.
pub fn emit_build_summary(counts: BuildCounts, duration: Duration, errors: &[String]) {
    emit(&BuildEvent::BuildSummary {
        total: counts.total,
        success: counts.success,
        failed: counts.failed,
        blocked: counts.blocked,
        skipped: counts.skipped,
        restored: counts.restored,
        not_run: counts.not_run(),
        interrupted: counts.interrupted,
        duration_ms: crate::numeric::duration_millis(duration),
        errors: errors.to_vec(),
    });
}
