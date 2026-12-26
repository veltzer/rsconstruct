use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    PlannedOutput, add_planned_products, fresh_staging_dir, fresh_state_dir, install_staged,
    plan_cache_path, plan_input_checksum, read_plan_cache, remove_dir_if_present,
    resolve_dep_inputs_and_auto, run_results, write_plan_cache,
};
use crate::config::{StandardConfig, output_config_hash};
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::processor::{
    Processor, anchor_display_dir, check_command_output, resolve_anchor_path, run_command_capture,
    run_in_anchor_dir,
};

const PLAN_VERSION: u32 = 1;

/// Embedded Ruby planner that loads Jekyll (`Jekyll::Site`), runs `reset`,
/// `read` and `generate` without rendering or writing, and prints the
/// destination files relative to the output directory.
const PLAN_SCRIPT: &str = r#"
require "json"
require "rubygems"

source_dir, dest_dir, jekyll_cmd = ARGV[0], ARGV[1], ARGV[2]
# The scratch dir arrives relative to the project root. Jekyll resolves a
# relative item destination against its own (already absolute) destination,
# which doubles the path, so hand every consumer below one absolute path.
dest_dir = File.expand_path(dest_dir)
real_stdout = $stdout.dup
$stdout.reopen($stderr)

begin
  require "jekyll"
rescue LoadError
  bin = if jekyll_cmd.include?("/")
    jekyll_cmd
  else
    ENV.fetch("PATH", "").split(File::PATH_SEPARATOR)
      .map { |d| File.join(d, jekyll_cmd) }
      .find { |p| File.executable?(p) && !File.directory?(p) }
  end
  if bin && File.exist?(bin)
    gem_root = File.expand_path("../..", File.realpath(bin))
    ENV["GEM_PATH"] = [gem_root, ENV["GEM_PATH"]].compact.reject(&:empty?).join(File::PATH_SEPARATOR)
    Gem.clear_paths
  end
  require "jekyll"
end

# The `jekyll build` arguments that decide which files are written. The
# build gets them all; the plan has to see these, or it predicts a site the
# build does not produce. The disk cache is off, as it is for the build:
# planning writes nothing into the site.
overrides = { "disable_disk_cache" => true }
build_args = ARGV[3..] || []
until build_args.empty?
  arg = build_args.shift
  name, inline = arg.split("=", 2)
  value = lambda { inline || build_args.shift }
  case name
  when "--drafts", "-D" then overrides["show_drafts"] = true
  when "--future" then overrides["future"] = true
  when "--unpublished" then overrides["unpublished"] = true
  when "--limit_posts" then overrides["limit_posts"] = value.call.to_i
  when "--config"
    # The build runs in the source directory; the planner runs at the
    # project root.
    overrides["config"] = value.call.to_s.split(",").map { |f| File.expand_path(f, source_dir) }
  end
end

Jekyll.logger.log_level = :error
cfg = Jekyll.configuration(overrides.merge({
  "source" => source_dir,
  "destination" => dest_dir,
  "quiet" => true,
}))
site = Jekyll::Site.new(cfg)
site.reset
site.read
site.generate

prefix = File.expand_path(dest_dir) + "/"
files = []
(site.pages + site.docs_to_write + site.static_files).each do |item|
  d = File.expand_path(item.destination(dest_dir))
  files << d.delete_prefix(prefix) if d.start_with?(prefix)
end
files.uniq!
files.sort!
real_stdout.puts(JSON.generate({ "version" => 1, "files" => files }))
"#;

fn default_ruby() -> String {
    "ruby".to_string()
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct JekyllConfig {
    /// The Ruby interpreter the planner runs with.
    #[serde(default = "default_ruby")]
    pub ruby: String,
    /// Report plan-vs-build mismatches as warnings instead of errors.
    #[serde(default)]
    pub loose_manifest: bool,
    #[serde(flatten)]
    pub standard: StandardConfig,
}

impl Default for JekyllConfig {
    fn default() -> Self {
        Self {
            ruby: default_ruby(),
            loose_manifest: false,
            standard: StandardConfig::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    version: u32,
    files: Vec<String>,
}

struct SitePlan {
    output_dir: PathBuf,
    outputs: Vec<PlannedOutput>,
    relative: BTreeSet<String>,
}

pub struct JekyllProcessor {
    config: JekyllConfig,
    /// The plan of each site, with the sorted inputs (sources and extra
    /// inputs) it was computed from. Discovery runs `discover` again
    /// whenever a round adds files to the index — an upstream generator
    /// writing a page into the site — and a site whose inputs changed is
    /// planned again; one whose inputs are the same keeps its plan.
    plans: Mutex<BTreeMap<PathBuf, CachedSitePlan>>,
}

/// A site's plan and the sorted inputs it was computed from.
type CachedSitePlan = (Vec<PathBuf>, Arc<SitePlan>);

/// `sources` and `extra` as one sorted, deduplicated list: the identity of
/// the inputs a plan was computed from.
fn plan_inputs(sources: &[PathBuf], extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = sources.iter().chain(extra).cloned().collect();
    all.sort();
    all.dedup();
    all
}

impl JekyllProcessor {
    pub const fn new(config: JekyllConfig) -> Self {
        Self {
            config,
            plans: Mutex::new(BTreeMap::new()),
        }
    }

    fn plan_site(
        &self,
        ctx: &crate::build_context::BuildContext,
        config_yml: &Path,
        sources: &[PathBuf],
        extra: &[PathBuf],
        instance_name: &str,
    ) -> Result<Arc<SitePlan>> {
        let inputs = plan_inputs(sources, extra);
        let mut guard = self.plans.lock();
        if let Some((planned_from, plan)) = guard.get(config_yml)
            && *planned_from == inputs
        {
            return Ok(Arc::clone(plan));
        }

        let anchor_dir = crate::processor::parent_dir_or_empty(config_yml);
        let output_dir = resolve_anchor_path(anchor_dir, &self.config.standard.output_dir);
        let flat = config_yml.to_string_lossy().replace('/', "_");
        let cache_id = format!("{instance_name}.{flat}");
        let key = self.plan_key(&cache_id, &inputs)?;
        let cache_path = plan_cache_path(&cache_id);
        let invalid = || format!("[{instance_name}] the jekyll planner printed an invalid plan");

        let raw = if let Some(raw) = read_plan_cache(&cache_path, &key)? {
            raw
        } else {
            let raw = self.run_planner(ctx, anchor_dir, &cache_id)?;
            parse_plan(&raw).with_context(invalid)?;
            write_plan_cache(&cache_path, &key, &raw)?;
            raw
        };
        let relative = parse_plan(&raw).with_context(invalid)?;
        let outputs = relative
            .iter()
            .map(|rel| PlannedOutput {
                path: output_dir.join(rel),
                sources: sources.to_vec(),
            })
            .collect();
        let plan = Arc::new(SitePlan {
            output_dir,
            outputs,
            relative,
        });
        guard.insert(config_yml.to_path_buf(), (inputs, Arc::clone(&plan)));
        drop(guard);
        Ok(plan)
    }

    /// The key a cached plan is valid for: the rsconstruct version, the
    /// site, the whole config, and the path and content of every input
    /// (`plan_inputs`), so a new, removed or edited file means a fresh plan.
    fn plan_key(&self, cache_id: &str, inputs: &[PathBuf]) -> Result<String> {
        let config = serde_json::to_string(&self.config)
            .context("Failed to serialize jekyll config for the plan key")?;
        let mut parts: Vec<String> = vec![
            env!("CARGO_PKG_VERSION").to_string(),
            cache_id.to_string(),
            config,
        ];
        for path in inputs {
            parts.push(path.display().to_string());
            parts.push(plan_input_checksum(path)?);
        }
        let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
        Ok(crate::checksum::hash_parts(&refs))
    }

    /// Run the planner in a fresh scratch directory and return what it
    /// printed. It runs during discovery, before any product exists, as a
    /// planner: in the processor's sandbox, writing only its scratch
    /// directory.
    fn run_planner(
        &self,
        ctx: &crate::build_context::BuildContext,
        anchor_dir: &Path,
        cache_id: &str,
    ) -> Result<String> {
        let scratch = fresh_state_dir(cache_id, ".plan")?;
        let source_arg = if anchor_dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            anchor_dir
        };
        let mut cmd = Command::new(&self.config.ruby);
        cmd.arg("-e")
            .arg(PLAN_SCRIPT)
            .arg(source_arg)
            .arg(&scratch)
            .arg(&self.config.standard.command)
            .args(&self.config.standard.args);
        let what = format!(
            "[{cache_id}] the jekyll planner ({} -e <planner> {} {})",
            self.config.ruby,
            source_arg.display(),
            scratch.display()
        );
        let planner = crate::invocation::Invocation::of_planner(
            ctx,
            cache_id,
            &self.config.standard,
            self.required_tools(),
            std::slice::from_ref(&scratch),
        );
        let output =
            run_command_capture(&planner, &cmd).with_context(|| format!("Failed to run {what}"))?;
        remove_dir_if_present(&scratch)?;
        check_command_output(&output, &what)?;
        String::from_utf8(output.stdout).with_context(|| format!("{what} printed non-UTF-8 output"))
    }

    fn execute_jekyll(
        &self,
        ctx: &crate::invocation::Invocation<'_>,
        config_yml: &Path,
        instance_name: &str,
    ) -> Result<()> {
        let plan = self
            .plans
            .lock()
            .get(config_yml)
            .map(|(_, plan)| Arc::clone(plan))
            .with_context(|| format!("[{instance_name}] executed before its plan was loaded"))?;
        let flat = config_yml.to_string_lossy().replace('/', "_");
        let staging = fresh_staging_dir(ctx, instance_name, &format!(".{flat}.staging"))?;
        let cwd =
            std::env::current_dir().context("Failed to get current directory for jekyll build")?;
        let staging_abs = cwd.join(&staging);

        let command = self.config.standard.require_command("jekyll")?;
        let mut cmd = Command::new(command);
        cmd.args(["build", "--disable-disk-cache", "-d"])
            .arg(&staging_abs);
        for arg in &self.config.standard.args {
            cmd.arg(arg);
        }
        let output = run_in_anchor_dir(ctx, &mut cmd, config_yml)?;
        check_command_output(
            &output,
            format_args!("jekyll build in {}", anchor_display_dir(config_yml)),
        )?;

        install_staged(
            &staging,
            &plan.relative,
            &plan.output_dir,
            instance_name,
            command,
            self.config.loose_manifest,
        )
    }
}

/// Directories under a site that hold no sources: the build's own output,
/// Jekyll's cache, and rsconstruct's.
const SITE_EXCLUDES: &[&str] = &[
    "/.git/",
    "/out/",
    "/.rsconstruct/",
    "/_site/",
    "/.jekyll-cache/",
];

/// Every indexed file under `anchor_dir` outside [`SITE_EXCLUDES`]: a
/// Jekyll site reads all of them (pages, posts, layouts, includes, data,
/// static files), so each is a source of every planned page.
/// `FileIndex::files_under` is the "any file" query: `FileIndex::query`
/// matches names by extension or by exact name, and the `extensions: [""]`
/// this used to pass it matched nothing, leaving `_config.yml` the sole
/// input.
fn site_files(file_index: &FileIndex, anchor_dir: &Path) -> Vec<PathBuf> {
    file_index.files_under(anchor_dir, SITE_EXCLUDES)
}

fn parse_plan(raw: &str) -> Result<BTreeSet<String>> {
    let parsed: PlanFile = serde_json::from_str(raw).context("plan is not valid JSON")?;
    if parsed.version != PLAN_VERSION {
        anyhow::bail!(
            "plan version {} is not supported (this rsconstruct understands version {PLAN_VERSION})",
            parsed.version
        );
    }
    let mut files = BTreeSet::new();
    for file in parsed.files {
        let plain = !file.is_empty()
            && !file.starts_with('/')
            && file
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..");
        if !plain {
            anyhow::bail!("plan entry '{file}' is not a plain relative path");
        }
        if !files.insert(file.clone()) {
            anyhow::bail!("plan lists '{file}' twice");
        }
    }
    if files.is_empty() {
        anyhow::bail!("plan lists no files");
    }
    Ok(files)
}

impl Processor for JekyllProcessor {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    fn config_json(&self) -> Option<String> {
        crate::processor::ProcessorBase::config_json(&self.config)
    }

    fn auto_detect(&self, file_index: &FileIndex) -> bool {
        !file_index.scan(&self.config.standard, true).is_empty()
    }

    fn required_tools(&self) -> Vec<String> {
        crate::processor::with_declared_tools(
            vec![
                self.config.standard.command.clone(),
                self.config.ruby.clone(),
            ],
            &self.config.standard,
        )
    }

    fn discover(
        &self,
        ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        let Some(files) = crate::processor::scan_or_skip(&self.config.standard, file_index) else {
            return Ok(());
        };
        let config_hash = output_config_hash(
            &self.config,
            &crate::config::checksum_fields_of(instance_name),
        );
        let extra = resolve_dep_inputs_and_auto(&self.config.standard)?;
        let mut all_planned = Vec::new();
        for config_yml in files {
            let anchor_dir = crate::processor::parent_dir_or_empty(&config_yml);
            let sibling_files = site_files(file_index, anchor_dir);
            let sources = crate::processor::build_anchor_inputs(&config_yml, &sibling_files, &[]);
            let plan = self.plan_site(ctx, &config_yml, &sources, &extra, instance_name)?;
            all_planned.extend(plan.outputs.clone());
        }

        add_planned_products(graph, &all_planned, instance_name, &config_hash, &extra)
    }

    fn execute(&self, ctx: &crate::invocation::Invocation<'_>, product: &Product) -> Result<()> {
        super::run_alone(self, ctx, product)
    }

    /// One run per manifest writes every file planned from it.
    fn run_of(&self, product: &Product) -> Option<String> {
        Some(product.primary_input().display().to_string())
    }

    fn execute_run(
        &self,
        ctx: &crate::invocation::Invocation<'_>,
        products: &[&Product],
    ) -> Vec<Result<()>> {
        let first = products[0];
        let anchor = first.primary_input();
        let run = self.execute_jekyll(ctx, anchor, &first.processor);
        run_results(run, products, &self.config.standard.command)
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_create(toml, |cfg| Box::new(JekyllProcessor::new(cfg)))
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 2,
        name: "jekyll",
        processor_type: crate::processor::ProcessorType::MassGenerator,
        create: plugin_create,
        fields: &[
            crate::config::FieldSpec { name: "ruby", ty: crate::config::FieldType::String,
                affects_output: false, required: false,
                doc: "The Ruby interpreter the planner runs with; it must load the same Jekyll gem as `command`" },
            crate::config::FieldSpec { name: "loose_manifest", ty: crate::config::FieldType::Bool,
                affects_output: false, required: false,
                doc: "Report plan-vs-build mismatches as warnings instead of failing the build" },
        ],
        omit_standard_fields: &["formats", "batch"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &["_config.yml"], src_exclude_dirs: &[] }),
        defaults: Some(crate::config::ProcessorDefaults { command: "jekyll", output_dir: "_site", ..crate::config::ProcessorDefaults::EMPTY }),
        defconfig_json: crate::registries::default_config_json::<JekyllConfig>,
        keywords: &["ruby", "jekyll", "static-site", "html", "markdown", "web", "gem"],
        description: "Build Jekyll sites",
        implementation: crate::registries::Implementation::External,
        supports_batch: false,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: Some(1),
    }
}
inventory::submit! { crate::tools::ToolInfo {
    name: "jekyll", runtime: "ruby",
    project: Some(crate::tools::InstallMethod::gem("jekyll")),
    machine: Some(crate::tools::InstallMethod::gem("jekyll")),
    alternatives: &[], prefer: None, sandbox_writable: &[".jekyll-cache"], needs_network: false,
} }
