use anyhow::{Result, bail};
use clap::builder::styling::{AnsiColor, Effects, Styles};
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use clap_complete::{Shell, generate};
use std::str::FromStr;

// The product-display types moved to `crate::display` so the core data model
// (`graph.rs`) can use them without importing the CLI layer. Re-exported here
// because they are still clap flag values and every `cli::DisplayOptions`
// caller reads naturally.
pub use crate::display::{DisplayOptions, InputDisplay, OutputDisplay, PathFormat};

/// Colours for every help and error message clap renders (cargo's palette).
/// clap drops them by itself when the stream is not a terminal or `NO_COLOR`
/// is set.
const STYLES: Styles = Styles::styled()
    .header(AnsiColor::Green.on_default().effects(Effects::BOLD))
    .usage(AnsiColor::Green.on_default().effects(Effects::BOLD))
    .literal(AnsiColor::Cyan.on_default().effects(Effects::BOLD))
    .placeholder(AnsiColor::Cyan.on_default())
    .error(AnsiColor::Red.on_default().effects(Effects::BOLD))
    .valid(AnsiColor::Cyan.on_default().effects(Effects::BOLD))
    .invalid(AnsiColor::Yellow.on_default().effects(Effects::BOLD));

#[derive(Parser)]
#[command(name = "rsconstruct")]
#[command(styles = STYLES)]
#[command(version = concat!(env!("CARGO_PKG_VERSION")))]
#[command(about = "Rust Build Tool - Incremental build system with templates", long_about = None)]
pub struct Cli {
    /// Show skip/restore/cache messages during build
    #[arg(short, long, global = true)]
    pub verbose: bool,

    /// What to show for output files (none, basename, path)
    #[arg(short = 'O', long, global = true, value_enum, default_value = "none")]
    pub output_display: OutputDisplay,

    /// What to show for input files (none, source, all)
    #[arg(short = 'I', long, global = true, value_enum, default_value = "source")]
    pub input_display: InputDisplay,

    /// Path format for displayed files (basename, path)
    #[arg(short = 'P', long, global = true, value_enum, default_value = "path")]
    pub path_format: PathFormat,

    #[command(flatten)]
    pub tool_output: ToolOutputArgs,

    #[command(flatten)]
    pub format: FormatArgs,

    #[command(flatten)]
    pub tables: TableArgs,

    #[command(flatten)]
    pub debug: DebugArgs,

    /// Disable persistent mtime checksum cache (useful for CI/CD where the
    /// cache won't survive the build and the write overhead isn't worth it)
    #[arg(long, global = true)]
    pub no_mtime_cache: bool,

    /// When to use ANSI color output: auto (tty only), always, or never.
    /// Also honored via the `NO_COLOR` env var (sets mode to never).
    #[arg(long, global = true, value_enum, default_value = "auto")]
    pub color: ColorMode,

    #[command(subcommand)]
    pub command: Commands,
}

/// Global flags about what the tools print (flattened into [`Cli`]).
#[derive(Args)]
pub struct ToolOutputArgs {
    /// Print each child process command before it is executed
    #[arg(long, global = true)]
    pub show_child_processes: bool,

    /// Show tool output even on success (default: only show on failure)
    #[arg(long, global = true)]
    pub show_output: bool,
}

/// Global flags about the form of rsconstruct's own output (flattened into
/// [`Cli`]).
#[derive(Args)]
pub struct FormatArgs {
    /// Output in JSON Lines format (machine-readable)
    #[arg(long, global = true)]
    pub json: bool,

    /// Suppress all output except errors (useful for CI)
    #[arg(short, long, global = true)]
    pub quiet: bool,
}

/// Global flags about what tables show (flattened into [`Cli`]).
#[derive(Args)]
pub struct TableArgs {
    /// Show every column of every table, including the ones hidden by
    /// default and the ones the user config leaves out. (On `tool install`
    /// and `tool list-configured`, which have their own `--all`, this flag
    /// goes before the command name: `rsconstruct --all tool ...`.)
    #[arg(long, global = true)]
    pub all: bool,

    /// Print each table's name and column names only, no data: the names to
    /// use under `[tables]` in the user config to choose its columns
    #[arg(long, global = true)]
    pub fields: bool,
}

/// Global flags about the build's own working (flattened into [`Cli`]).
#[derive(Args)]
pub struct DebugArgs {
    /// Show build phase messages (discover, `add_dependencies`, etc.)
    #[arg(long, global = true)]
    pub phases: bool,

    /// Print graph size (product and edge counts) at each major build stage
    #[arg(long, global = true)]
    pub graph_stats: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum ColorMode {
    /// Enable color if stdout is a tty and `NO_COLOR` is not set
    Auto,
    /// Always emit ANSI color escapes
    Always,
    /// Never emit ANSI color escapes
    Never,
}

impl Cli {
    /// Get the display options from CLI arguments
    pub const fn display_options(&self) -> DisplayOptions {
        DisplayOptions {
            output: self.output_display,
            input: self.input_display,
            path_format: self.path_format,
        }
    }
}

/// Output format for the dependency graph
#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum GraphFormat {
    /// DOT format (Graphviz)
    Dot,
    /// Mermaid diagram format (Markdown-friendly)
    Mermaid,
    /// JSON format (machine-readable)
    Json,
    /// Plain text hierarchical view
    Text,
    /// SVG format (requires Graphviz dot)
    #[default]
    Svg,
}

/// Viewer for opening the graph
#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum GraphViewer {
    /// Open as HTML with Mermaid in browser (no dependencies)
    Mermaid,
    /// Generate and open SVG using Graphviz dot
    #[default]
    Svg,
}

/// Build phases that can be stopped after
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum BuildPhase {
    /// Stop after discovering products (before dependency scanning)
    Discover,
    /// Stop after adding dependencies (before resolving graph)
    AddDependencies,
    /// Stop after resolving the dependency graph (before execution)
    Resolve,
    /// Stop after classifying products (show skip/restore/build counts)
    Classify,
    /// Run the full build (default)
    #[default]
    Build,
}

// Subcommand variants are kept in alphabetical order by their display name (kebab-case
// of the variant). Clap renders subcommands in declaration order, so this list IS the
// help output. Always insert new variants in alphabetical position.
#[derive(Subcommand)]
pub enum Commands {
    /// Manage dependency analyzers
    Analyzer {
        #[command(subcommand)]
        action: AnalyzerAction,
    },
    /// Execute an incremental build
    Build {
        /// Force rebuild even if files haven't changed
        #[arg(short, long)]
        force: bool,

        /// Show what would be built without executing anything (honors -p, -x, --target)
        #[arg(short = 'n', long, conflicts_with = "stop_after")]
        dry_run: bool,

        /// Verify the installed tools against rsconstruct.lock before
        /// building (always on in CI, when CI=true)
        #[arg(long)]
        verify_tool_versions: bool,

        /// Stop after a specific build phase
        #[arg(long, value_enum, default_value = "build")]
        stop_after: BuildPhase,

        #[command(flatten)]
        shared: SharedBuildArgs,
    },
    /// Manage the build cache
    Cache {
        #[command(subcommand)]
        action: CacheAction,
    },
    /// Clean build artifacts
    Clean {
        #[command(subcommand)]
        action: CleanAction,
    },
    /// Generate shell completion scripts
    Complete {
        /// The shells to generate completions for (if none specified, uses config file)
        #[arg(value_enum)]
        shells: Vec<Shell>,
    },
    /// Check build environment (requires config)
    Doctor,
    /// List all exit codes and their meanings (no config needed)
    Error,
    /// Inspect built-in template functions exposed to Tera templates (no config needed)
    Function {
        #[command(subcommand)]
        action: FunctionAction,
    },
    /// Display the build dependency graph
    Graph {
        #[command(subcommand)]
        action: GraphAction,
    },
    /// List registered post-config hooks (no config needed)
    Hook,
    /// Show project information
    Info {
        #[command(subcommand)]
        action: InfoAction,
    },
    /// Initialize a new rsconstruct project (no config needed)
    Init,
    /// Query GitHub Pages publishing settings from `[pages]` (requires config)
    Page {
        #[command(subcommand)]
        action: PageAction,
    },
    /// Manage processors
    Processor {
        #[command(subcommand)]
        action: ProcessorAction,
    },
    /// Inspect individual products in the build graph (requires config)
    Product {
        #[command(subcommand)]
        action: ProductAction,
    },
    /// Internal: run a builtin processor's products inside a sandbox. The
    /// build invokes it under bwrap with the job on standard input (see
    /// `sandbox::execute_builtin`); not for direct use.
    #[command(hide = true)]
    SandboxRun,
    /// Count source lines of code (SLOC) by language (no config needed)
    Sloc {
        /// Show COCOMO effort/cost estimation
        #[arg(long)]
        cocomo: bool,
        /// Annual salary for COCOMO cost estimation (default: 56286)
        #[arg(long, default_value = "56286")]
        salary: u64,
    },
    /// Smart config manipulation commands
    Smart {
        #[command(subcommand)]
        action: SmartAction,
    },
    /// Show the status of each product (requires config)
    Status {
        /// Show source file counts by extension per processor
        #[arg(long)]
        breakdown: bool,
    },
    /// Create symlinks from source folders to target folders (requires config)
    SymlinkInstall,
    /// Search and query frontmatter tags from markdown files
    Tag {
        #[command(subcommand)]
        action: TagAction,
    },
    /// Manage term checking and fixing in markdown files
    Term {
        #[command(subcommand)]
        action: TermAction,
    },
    /// Validate rsconstruct.toml configuration (no processors created)
    #[command(name = "toml")]
    Toml {
        #[command(subcommand)]
        action: TomlAction,
    },
    /// Manage external tool dependencies
    Tool {
        #[command(subcommand)]
        action: ToolAction,
    },
    /// Print version information (no config needed)
    Version,
    /// Watch source files and auto-rebuild on changes (requires config)
    Watch {
        #[command(flatten)]
        shared: SharedBuildArgs,
    },
    /// Manage the web request cache
    #[command(name = "webcache")]
    WebCache {
        #[command(subcommand)]
        action: WebCacheAction,
    },
}

#[derive(Subcommand)]
pub enum SmartAction {
    /// Auto-detect relevant processors and add them to rsconstruct.toml (requires config)
    Auto,
    /// Disable a single processor in rsconstruct.toml (no config needed)
    Disable {
        /// Processor name
        name: String,
    },
    /// Disable all processors in rsconstruct.toml (no config needed)
    DisableAll,
    /// Enable a single processor in rsconstruct.toml (no config needed)
    Enable {
        /// Processor name
        name: String,
    },
    /// Enable all processors in rsconstruct.toml (no config needed)
    EnableAll,
    /// Enable only processors whose files are detected in the project (requires config)
    EnableDetected,
    /// Enable only processors whose files are detected and tools are installed (requires config)
    EnableIfAvailable,
    /// Disable all, then enable only detected processors (requires config)
    Minimal,
    /// Disable all, then enable only the listed processors (no config needed)
    Only {
        /// Processor names to enable
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Remove processors from rsconstruct.toml that don't match any files (requires config)
    RemoveNoFileProcessors,
    /// Remove all [processor.*] sections, returning to pure defaults (requires config)
    Reset,
}

#[derive(Subcommand)]
pub enum InfoAction {
    /// Show source file counts by extension (requires config)
    Source,
}

#[derive(Subcommand)]
pub enum GraphAction {
    /// For each input file, show the products that consume it (forward lookup: source → outputs)
    LookupFwd {
        /// One or more file paths (relative to project root)
        #[arg(required = true)]
        files: Vec<String>,
    },
    /// For each output file, show the product that produced it (reverse lookup: output → sources)
    LookupRev {
        /// One or more file paths (relative to project root)
        #[arg(required = true)]
        files: Vec<String>,
    },
    /// Print the dependency graph to stdout (requires config)
    Show {
        /// Output format
        #[arg(short, long, value_enum, default_value = "svg")]
        format: GraphFormat,
    },
    /// Show graph statistics (requires config)
    Stats,
    /// List files on disk not referenced by any product in the graph (requires config)
    Unreferenced {
        /// File extensions to check, comma-separated (e.g. .svg,.png)
        #[arg(short, long, value_delimiter = ',', required = true)]
        extensions: Vec<String>,
        /// Delete the unreferenced files
        #[arg(long)]
        rm: bool,
    },
    /// Open the dependency graph in a viewer (requires config)
    View {
        /// Viewer to use
        #[arg(long, value_enum, default_value = "svg")]
        viewer: GraphViewer,
    },
}

#[derive(Subcommand)]
pub enum CleanAction {
    /// Remove outputs and cache entries: of everything (the out/ and
    /// .rsconstruct/ directories), or with -p of the selected processors
    /// only, so the next build runs their products again (requires config)
    All {
        /// Only these processors; comma-separated. Same selectors as
        /// `build -p`: a name with or without the `processor.` prefix, an
        /// instance, `@checker` (a type), `@python` (a tool), `@tera` (a
        /// short name). Without it, everything goes
        #[arg(short, long, value_delimiter = ',')]
        processor: Vec<String>,
        /// Show what would be removed without removing anything
        #[arg(long)]
        dry_run: bool,
        /// With -p: skip the post-clean sweep that removes directories left empty
        #[arg(long)]
        no_empty_dirs: bool,
    },
    /// Hard clean using git clean (requires config)
    Git,
    /// Remove build output files, preserves cache (requires config)
    Outputs {
        /// Only clean outputs of these processors; comma-separated. Same
        /// selectors as `build -p`: a name with or without the `processor.`
        /// prefix, an instance, `@checker` (a type), `@python` (a tool),
        /// `@tera` (a short name)
        #[arg(short, long, value_delimiter = ',')]
        processor: Vec<String>,
        /// Skip the post-clean sweep that removes directories left empty
        #[arg(long)]
        no_empty_dirs: bool,
    },
    /// Remove files not tracked by git and not known as build outputs (requires config)
    Unknown {
        /// Show what would be removed without actually deleting
        #[arg(long)]
        dry_run: bool,
        /// Include gitignored files as unknown (by default they are skipped)
        #[arg(long)]
        no_gitignore: bool,
    },
}

#[derive(Subcommand)]
pub enum CacheAction {
    /// Clear the entire cache (no config needed)
    Clear,
    /// Shrink the cache databases to the space their entries use (no config needed)
    Compact,
    /// List all cache entries and their status (requires config)
    List,
    /// Remove stale index entries not matching any current product (requires config)
    RemoveStale,
    /// Show cache size (requires config)
    Size,
    /// Show which cache entries are stale vs current (requires config)
    Stale,
    /// Show per-processor cache statistics (requires config)
    Stats,
    /// Remove unreferenced objects from cache (requires config)
    Trim,
}

#[derive(Subcommand)]
pub enum WebCacheAction {
    /// Clear the web cache (no config needed)
    Clear,
    /// List all cached entries (no config needed)
    List,
    /// Show web cache statistics (no config needed)
    Stats,
}

#[derive(Subcommand)]
pub enum ProductAction {
    /// Show every input, hash piece, and cache state for a single product
    Show {
        /// Output path of the product (e.g. "README.md") or its primary
        /// input. The lookup tries output paths first; if none own the path,
        /// falls back to products that have it as primary input.
        path: String,
    },
}

#[derive(Subcommand)]
pub enum ProcessorAction {
    /// Add a processor to rsconstruct.toml with must-fill fields pre-populated and comments
    Add {
        /// Processor name (pname) — the full name, `processor.<type>.<name>` (e.g., processor.checker.ruff, `processor.mass_generator.pip`)
        #[arg(value_parser = crate::registries::processor_name_parser())]
        pname: String,
        /// Print the generated TOML snippet to stdout instead of writing to rsconstruct.toml
        #[arg(long)]
        dry_run: bool,
    },
    /// Show the current processor allowlist (requires config)
    Allowlist,
    /// Show resolved configuration for a processor instance by iname (requires config)
    Config {
        /// Instance name (iname) as declared in rsconstruct.toml (omit to show all)
        iname: Option<String>,
        /// Show only fields that differ from the default configuration
        #[arg(short, long)]
        diff: bool,
    },
    /// Show default configuration for a processor type by pname (no config needed)
    Defconfig {
        /// Processor name (pname) — the full name, `processor.<type>.<name>` (e.g., processor.checker.ruff, `processor.mass_generator.pip`)
        #[arg(value_parser = crate::registries::processor_name_parser())]
        pname: String,
    },
    /// Remove a processor stanza from rsconstruct.toml entirely (requires config)
    Delete {
        /// Instance name (iname) as declared in rsconstruct.toml
        iname: String,
    },
    /// Set enabled = false on a processor stanza in rsconstruct.toml (requires config)
    Disable {
        /// Instance name (iname) as declared in rsconstruct.toml
        iname: String,
    },
    /// Set enabled = true on a processor stanza in rsconstruct.toml (requires config)
    Enable {
        /// Instance name (iname) as declared in rsconstruct.toml
        iname: String,
    },
    /// Show source and target files for each processor (requires config)
    Files {
        /// Instance name (iname) as declared in rsconstruct.toml (omit to show all)
        iname: Option<String>,
        /// Show processor headers (e.g., `[ruff] (42 products)`)
        #[arg(long)]
        headers: bool,
    },
    /// Show inter-processor dependencies (requires config)
    Graph {
        /// Output format
        #[arg(short, long, value_enum, default_value = "text")]
        format: GraphFormat,
    },
    /// Show a processor's description and config fields (no config needed)
    Info {
        /// Processor name (pname) — the full name, `processor.<type>.<name>` (omit to show all)
        #[arg(value_parser = crate::registries::processor_name_parser())]
        pname: Option<String>,
    },
    /// List all built-in processors with type and description (no config needed)
    List {
        /// Filter by processor type (checker, generator, explicit, `mass_generator`)
        #[arg(long = "type", value_name = "TYPE")]
        processor_type: Option<String>,
    },
    /// Show names of all enabled processors (one per line, requires config)
    Names,
    /// Show the recommended processor for each file extension (no config needed)
    Recommend,
    /// Search processors by name, description, or keywords
    Search {
        /// Search term (case-insensitive, matches name, description, and keywords)
        query: String,
    },
    /// List all processor types with descriptions
    Types,
    /// Show which processors are enabled and detected (requires config)
    Used,
}

#[derive(Subcommand)]
pub enum PageAction {
    /// Print the directory published to GitHub Pages. Prints nothing (still
    /// exit 0) when `[pages]` is not configured, so CI can branch on the
    /// output being empty without parsing exit codes.
    Dir,
}

#[derive(Subcommand)]
pub enum TomlAction {
    /// Validate rsconstruct.toml — check for unknown fields, type errors, and missing required fields
    Check,
    /// List every config file rsconstruct may read, lowest precedence first, and whether each exists (no config needed)
    Files,
}

#[derive(Subcommand)]
pub enum FunctionAction {
    /// List all built-in Tera template functions with documentation
    List,
}

#[derive(Subcommand)]
pub enum ToolAction {
    /// List or prune the machine-wide tool store and download cache (no config needed)
    Cache {
        #[command(subcommand)]
        action: ToolCacheAction,
    },
    /// Verify that rsconstruct.lock covers the project and the installed tools are the locked ones (requires config)
    Check,
    /// Show tool-to-processor dependency graph (uses config if available)
    Graph {
        /// Output format
        #[arg(short, long, value_enum, default_value = "dot")]
        format: GraphFormat,
        /// Open the graph in a browser instead of printing to stdout
        #[arg(long)]
        view: bool,
    },
    /// Install external tools into the project or onto the machine
    Install {
        #[command(subcommand)]
        target: InstallAction,
    },
    /// List all tools known to rsconstruct, from the tool registry (no config needed)
    List {
        /// Show all available installation methods for each tool
        #[arg(short = 'M', long)]
        methods: bool,
    },
    /// List external tools required by this project's processors (uses config if available)
    ListConfigured {
        /// Include tools from disabled processors too
        #[arg(short, long)]
        all: bool,
        /// Show all available installation methods for each tool
        #[arg(short = 'M', long)]
        methods: bool,
    },
    /// Write rsconstruct.lock: add what is missing and drop what is unused, keeping existing pins (requires config)
    Lock {
        /// Re-resolve entries to their latest release: all of them when no
        /// NAME is given, otherwise only the named tools
        #[arg(long, value_name = "NAME", num_args = 0..)]
        upgrade: Option<Vec<String>>,
    },
    /// Show tool availability statistics (uses config if available)
    Stats,
}

#[derive(Subcommand)]
pub enum ToolCacheAction {
    /// Remove every entry of the tool store and the download cache
    Clear,
    /// Show each entry of the tool store and the download cache, its size and when it was last used
    List,
    /// Remove the entries that meet every criterion given: unused for a time, used by no project, or an archive the store already holds
    #[command(group(
        clap::ArgGroup::new("criterion")
            .required(true)
            .multiple(true)
            .args(["older_than", "unreferenced_under", "installed_archives"])
    ))]
    Prune {
        /// Remove entries last used longer ago than this many days (`60d`)
        #[arg(long, value_name = "DAYS", value_parser = crate::tool_cache::parse_age)]
        older_than: Option<std::time::Duration>,
        /// Remove entries that no project under DIR uses: neither its tool directory nor its rsconstruct.lock names them (repeatable)
        #[arg(long, value_name = "DIR")]
        unreferenced_under: Vec<std::path::PathBuf>,
        /// Remove downloaded archives whose tool the store already holds, keeping their recorded hashes so `tool lock` needs no download
        #[arg(long)]
        installed_archives: bool,
        /// Show what would be removed, and remove nothing
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum InstallAction {
    /// Install onto the machine: `[dependencies]` system packages and the tools whose preferred target is the machine (uses config if available)
    Machine {
        /// Tool name to install through its machine install (omit to
        /// install what this project needs on the machine)
        name: Option<String>,
        /// Install every tool in the registry through its machine install,
        /// ignoring the config (no config needed). Nothing is skipped: a
        /// tool with no machine install is a hard error.
        #[arg(short, long, conflicts_with = "name")]
        all: bool,
        /// Install a release binary that rsconstruct.lock does not pin:
        /// whatever its URL serves today, with no checksum to hold it to.
        /// Refused without this flag
        #[arg(long)]
        allow_unpinned: bool,
        /// Prompt for confirmation before installing (default: install
        /// without asking, so CI and scripts work with no extra flags)
        #[arg(short, long)]
        interactive: bool,
        /// Don't wrap apt/dnf/pacman calls with `eatmydata` (faster but
        /// safer; the wrap is on by default when eatmydata is installed)
        #[arg(long)]
        no_eatmydata: bool,
    },
    /// Install into the project from its lockfiles: `.rsconstruct/tools`, the repo's `.venv` (uv sync) and `node_modules` (requires config)
    Project {
        /// Tool name to install through its project install (omit to
        /// install everything the project needs in it)
        name: Option<String>,
        /// Prompt for confirmation before installing (default: install
        /// without asking, so CI and scripts work with no extra flags)
        #[arg(short, long)]
        interactive: bool,
    },
}

#[derive(Subcommand)]
pub enum AnalyzerAction {
    /// Add an analyzer to rsconstruct.toml with must-fill fields pre-populated and comments
    Add {
        /// Analyzer type name (pname) (e.g., cpp, icpp, python, markdown, tera)
        #[arg(value_parser = crate::registries::analyzer_name_parser())]
        pname: String,
        /// Print the generated TOML snippet to stdout instead of writing to rsconstruct.toml
        #[arg(long)]
        dry_run: bool,
    },
    /// Run dependency analysis without building (requires config)
    Build,
    /// Clear the dependency cache (requires config)
    Clean {
        /// Only clear entries tagged with this analyzer iname (e.g., "cpp", "cpp.kernel")
        #[arg(long)]
        analyzer: Option<String>,
    },
    /// Show resolved analyzer configuration by iname (requires config)
    Config {
        /// Analyzer instance name (iname) as declared in rsconstruct.toml; omit to show all
        iname: Option<String>,
    },
    /// Show default analyzer configuration by pname (no config needed)
    Defconfig {
        /// Analyzer type name (pname) (e.g., cpp, icpp, python); omit to show all
        #[arg(value_parser = crate::registries::analyzer_name_parser())]
        pname: Option<String>,
    },
    /// Remove an analyzer stanza from rsconstruct.toml entirely (requires config)
    Delete {
        /// Instance name (iname) as declared in rsconstruct.toml
        iname: String,
    },
    /// Set enabled = false on an analyzer stanza in rsconstruct.toml (requires config)
    Disable {
        /// Instance name (iname) as declared in rsconstruct.toml
        iname: String,
    },
    /// Set enabled = true on an analyzer stanza in rsconstruct.toml (requires config)
    Enable {
        /// Instance name (iname) as declared in rsconstruct.toml
        iname: String,
    },
    /// List all available dependency analyzers (no config needed)
    List,
    /// Show cached dependencies (requires config)
    Show {
        #[command(subcommand)]
        filter: AnalyzerShowFilter,
    },
    /// Show statistics about cached dependencies by analyzer (requires config)
    Stats,
    /// Show which dependency analyzers are enabled and detected (requires config)
    Used,
}

#[derive(Subcommand)]
pub enum AnalyzerShowFilter {
    /// Show dependencies for all source files
    All,
    /// Show dependencies for files handled by specific analyzers
    Analyzers {
        /// Analyzer names (e.g., "cpp", "python")
        #[arg(required = true)]
        analyzers: Vec<String>,
    },
    /// Show dependencies for specific files
    Files {
        /// Source files to show dependencies for
        #[arg(required = true)]
        files: Vec<String>,
        /// Also print the structured hash pieces each analyzer contributes
        /// to the product's cache key (e.g. resolved `glob/git_count` file
        /// sets, embedded shell commands). Recomputed live — reflects the
        /// current filesystem state, not the last build's state.
        #[arg(long)]
        hash_pieces: bool,
    },
}

#[derive(Subcommand)]
pub enum TermAction {
    /// Auto-fix: add backticks to terms (requires config)
    Fix {
        /// Also remove backticks from non-terms
        #[arg(long, default_value_t = false)]
        remove_non_terms: bool,
    },
    /// Merge terms from another project's terms directory (requires config)
    Merge {
        /// Path to the other project's terms directory
        path: String,
    },
    /// Show term file and term count statistics (requires config)
    Stats,
}

#[derive(Subcommand)]
pub enum TagAction {
    /// Run all tag validations without building (requires config)
    Check,
    /// Scan source files and add missing tags back to the tag collection (requires config)
    Collect,
    /// Show each tag with its file count, sorted by frequency (requires config)
    Count,
    /// Show percentage of files that have each tag category (requires config)
    Coverage,
    /// List files matching given tags, AND by default, --or for OR (requires config)
    Files {
        /// Tags: bare values (e.g. "docker") or key:value (e.g. "level:advanced")
        #[arg(required = true)]
        tags: Vec<String>,
        /// Use OR semantics (match files with any of the given tags)
        #[arg(long, short)]
        or: bool,
    },
    /// List all tags for a specific file (requires config)
    ForFile {
        /// Path to the file
        path: String,
    },
    /// Show the raw frontmatter for a specific file (requires config)
    Frontmatter {
        /// Path to the file
        path: String,
    },
    /// Search for tags containing a substring (requires config)
    Grep {
        /// Text to search for in tag names
        text: String,
        /// Case-insensitive search
        #[arg(short, long)]
        ignore_case: bool,
    },
    /// List all unique tags (requires config)
    List,
    /// Show a coverage matrix of tag categories per file (requires config)
    Matrix,
    /// Merge tags from another project's tags directory (requires config)
    Merge {
        /// Path to the other project's tags directory
        path: String,
    },
    /// Find markdown files with no tags at all (requires config)
    Orphans,
    /// Show statistics about the tags database (requires config)
    Stats,
    /// Suggest tags for a file based on similarity (requires config)
    Suggest {
        /// Path to the file
        path: String,
    },
    /// Show tags grouped by prefix/category (requires config)
    Tree,
    /// List tags in the allowlist (`tags_dir`) that are not used by any file (requires config)
    Unused {
        /// Exit with error if unused tags are found (useful for CI)
        #[arg(long)]
        strict: bool,
    },
    /// Validate tags against the allowlist without building (requires config)
    Validate,
}

/// How a build proceeds and what it reports (flattened into
/// [`SharedBuildArgs`]).
#[derive(Args, Clone)]
pub struct BuildFlowArgs {
    /// Show per-product and total build timing information
    #[arg(long)]
    pub timings: bool,

    /// Continue building after errors, skipping dependents of failed products
    #[arg(short = 'k', long)]
    pub keep_going: bool,

    /// Suppress the build summary
    #[arg(long)]
    pub no_summary: bool,
}

/// How products are checked and re-checked (flattened into
/// [`SharedBuildArgs`]).
#[derive(Args, Clone)]
pub struct CheckingArgs {
    /// Automatically add misspelled words to words files instead of failing (zspell + aspell)
    #[arg(long)]
    pub auto_add_words: bool,

    /// Show why each product is skipped, restored, or rebuilt
    #[arg(long)]
    pub explain: bool,

    /// Retry failed products up to N times to detect flakiness
    #[arg(long, value_name = "N", default_value = "0")]
    pub retry: usize,

    /// Disable mtime pre-check (always compute full checksums)
    #[arg(long)]
    pub no_mtime: bool,
}

/// CLI arguments shared between Build and Watch commands.
#[derive(Args, Clone)]
pub struct SharedBuildArgs {
    /// Number of parallel jobs (overrides config file)
    #[arg(short, long)]
    pub jobs: Option<usize>,

    /// Number of threads classifying products as skip, restore or build
    /// (0 = one per CPU core; overrides config file; follows --jobs when
    /// neither says)
    #[arg(long, value_name = "N")]
    pub classify_jobs: Option<usize>,

    #[command(flatten)]
    pub flow: BuildFlowArgs,

    /// Batch size for batch-capable processors (0 = no limit, -1 = disable, omit to use config)
    #[arg(long, allow_negative_numbers = true)]
    pub batch_size: Option<i32>,

    /// Only run this processor instance (iname, as declared in rsconstruct.toml); comma-separated for several
    #[arg(short, long, value_delimiter = ',')]
    pub processor: Option<Vec<String>>,

    /// Exclude specific processors by instance name (comma-separated list).
    /// Mirrors `-p` and accepts the same shortcuts (e.g. `@checker`, `@python`).
    /// When combined with `-p`, excludes are subtracted from the included set;
    /// a processor appearing in both is an error.
    #[arg(short = 'x', long = "exclude-processor", value_delimiter = ',')]
    pub exclude_processor: Option<Vec<String>>,

    #[command(flatten)]
    pub checking: CheckingArgs,

    /// Only build products matching these file patterns (glob syntax, repeatable)
    #[arg(short, long = "target")]
    pub targets: Option<Vec<String>>,

    /// Only build products whose inputs are under these directories (repeatable)
    #[arg(short, long = "dir")]
    pub dirs: Option<Vec<String>>,

    /// Write a Chrome trace JSON file for build visualization (open in <chrome://tracing> or Perfetto)
    #[arg(long, value_name = "FILE")]
    pub trace: Option<String>,

    /// Show all config changes between runs (not just output-affecting fields)
    #[arg(long)]
    pub show_all_config_changes: bool,

    /// Override a per-instance config field (repeatable). Format: `<iname>.<field>=<value>`.
    /// The iname is the instance's full name, with or without the `processor.` prefix.
    /// Value is parsed as TOML (e.g. `generator.marp.max_jobs=2`, `generator.marp.batch=true`,
    /// `generator.marp.args=["--html"]`); strings without quoting are accepted
    /// (e.g. `generator.marp.command=marp`).
    #[arg(long, value_name = "INAME.FIELD=VALUE")]
    pub iset: Vec<String>,

    /// Override a config field on every instance of a processor type (repeatable).
    /// Format: `<pname>.<field>=<value>`, e.g. `checker.ruff.max_jobs=2`. Same value
    /// parsing as `--iset`.
    /// Errors if no instances of that pname exist.
    #[arg(long, value_name = "PNAME.FIELD=VALUE")]
    pub pset: Vec<String>,
}

/// The target glob for a `--dir` value: every file below that directory.
///
/// Product inputs are project-relative paths with no `./` prefix and no
/// doubled slashes, and the glob matches `/` literally, so the directory is
/// brought to that form first. `src/` (what shell completion types) would
/// otherwise become `src//**` and `.` become `./**`, each matching nothing
/// and leaving a build that runs no product and reports success.
fn dir_glob(dir: &str) -> String {
    let mut dir = dir.trim_end_matches('/');
    while let Some(rest) = dir.strip_prefix("./") {
        dir = rest.trim_start_matches('/');
    }
    if dir.is_empty() || dir == "." {
        "**".to_string()
    } else {
        format!("{dir}/**")
    }
}

impl SharedBuildArgs {
    /// Convert to `BuildOptions` with the given overrides for build-only fields.
    pub fn to_build_options(
        &self,
        cli: &Cli,
        force: bool,
        stop_after: BuildPhase,
        verify_tool_versions: bool,
    ) -> BuildOptions {
        // Merge --dir values into targets as glob patterns
        let targets = match (&self.targets, &self.dirs) {
            (None, None) => None,
            (Some(t), None) => Some(t.clone()),
            (None, Some(d)) => Some(d.iter().map(|dir| dir_glob(dir)).collect()),
            (Some(t), Some(d)) => {
                let mut merged = t.clone();
                merged.extend(d.iter().map(|dir| dir_glob(dir)));
                Some(merged)
            }
        };
        BuildOptions {
            run: crate::executor::RunFlags {
                force,
                keep_going: self.flow.keep_going,
                timings: self.flow.timings,
            },
            verbose: cli.verbose,
            display_opts: cli.display_options(),
            jobs: self.jobs,
            classify_jobs: self.classify_jobs,
            summary: !self.flow.no_summary,
            batch_size: self.batch_size.map(|n| {
                usize::try_from(n).map_or(BatchSizeOverride::Disabled, |size| {
                    BatchSizeOverride::Size(size)
                })
            }),
            stop_after,
            processor_filter: self.processor.clone(),
            exclude_filter: self.exclude_processor.clone(),
            processing: ProcessingOptions {
                auto_add_words: self.checking.auto_add_words,
                no_mtime: self.checking.no_mtime,
            },
            explain: self.checking.explain,
            retry: self.checking.retry,
            targets,
            trace: self.trace.clone(),
            config_checks: ConfigChecks {
                verify_tool_versions,
                show_all_config_changes: self.show_all_config_changes,
            },
            iset: self.iset.clone(),
            pset: self.pset.clone(),
        }
    }
}

/// What `--batch-size` said on the command line.
#[derive(Clone, Copy)]
pub enum BatchSizeOverride {
    /// `--batch-size -1`: batching explicitly disabled.
    Disabled,
    /// `--batch-size n`: an explicit size.
    Size(usize),
}

/// Options shared by build and watch commands.
#[derive(Clone)]
pub struct BuildOptions {
    /// Rebuild everything, keep going after failures, record timings.
    pub run: crate::executor::RunFlags,
    pub verbose: bool,
    pub display_opts: DisplayOptions,
    pub jobs: Option<usize>,
    /// `--classify-jobs`; `None` falls back to `[build] classify_parallel`,
    /// and that unset to the build's thread count.
    pub classify_jobs: Option<usize>,
    pub summary: bool,
    /// `None` = not set on the CLI (fall back to `[build] batch_size`),
    /// otherwise what `--batch-size` said.
    pub batch_size: Option<BatchSizeOverride>,
    pub stop_after: BuildPhase,
    pub processor_filter: Option<Vec<String>>,
    pub exclude_filter: Option<Vec<String>>,
    pub processing: ProcessingOptions,
    pub explain: bool,
    pub retry: usize,
    pub targets: Option<Vec<String>>,
    pub trace: Option<String>,
    pub config_checks: ConfigChecks,
    pub iset: Vec<String>,
    pub pset: Vec<String>,
}

/// How a build handles words files and the mtime pre-check.
#[derive(Clone, Copy)]
pub struct ProcessingOptions {
    pub auto_add_words: bool,
    pub no_mtime: bool,
}

/// What a build checks about the configuration and the tools.
#[derive(Clone, Copy)]
pub struct ConfigChecks {
    /// Check rsconstruct.lock for the processors that build, after
    /// discovery and the `-p`/`-x` selection (`--verify-tool-versions`, or
    /// `CI=true`).
    pub verify_tool_versions: bool,
    pub show_all_config_changes: bool,
}

/// Parse a shell name string into a Shell enum
pub fn parse_shell(name: &str) -> Option<Shell> {
    <Shell as FromStr>::from_str(name).ok()
}

/// Recursively set `hide_short_help = true` on all arguments in a command and its subcommands.
fn hide_all_flags(cmd: clap::Command) -> clap::Command {
    let cmd = cmd.mut_args(|arg| {
        if arg.get_long().is_some() || arg.get_short().is_some() {
            arg.hide_short_help(true)
        } else {
            arg
        }
    });
    cmd.mut_subcommands(hide_all_flags)
}

/// Parse CLI arguments with all flags hidden from short help (`-h`).
/// Use `--help` to see all flags.
///
/// A command group invoked without its subcommand (`rsconstruct clean`, or
/// `rsconstruct clean --verbose`) prints its subcommands via
/// `operations_help_for` instead of clap's short help, which would bury them
/// under the flags. Exit status 2 on stderr, as clap would.
pub fn parse_cli() -> Cli {
    let cmd = hide_all_flags(Cli::command());
    match cmd.try_get_matches() {
        Ok(matches) => Cli::from_arg_matches(&matches).expect("failed to parse CLI arguments"),
        Err(err) if is_missing_subcommand(&err) => {
            let args: Vec<String> = std::env::args().collect();
            anstream::eprint!("{}", operations_help_for(&args).ansi());
            std::process::exit(2);
        }
        Err(err) => err.exit(),
    }
}

/// Whether `err` says a command group was given no subcommand: either nothing
/// at all followed it, or only options did.
fn is_missing_subcommand(err: &clap::Error) -> bool {
    matches!(
        err.kind(),
        clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            | clap::error::ErrorKind::MissingSubcommand
    )
}

/// Help template for a command group invoked without its subcommand: about
/// and usage, then the subcommand list and the `--help` trailer, both passed
/// in as `after-help` (see `subcommands_list`). Options stay out; the trailer
/// points at `--help`, where they remain.
const SUBCOMMANDS_HELP_TEMPLATE: &str =
    "{before-help}{about-with-newline}\n{usage-heading} {usage}{after-help}";

/// The subcommands of `cmd`, each with its description. Hidden ones are left
/// out, as clap leaves them out of its own help, and so is clap's generated
/// `help` subcommand: it is not an operation of the group, and `--help` is
/// named in the trailer anyway.
fn subcommands_of(cmd: &clap::Command) -> Vec<(String, String)> {
    cmd.get_subcommands()
        .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
        .map(|sub| {
            let about = sub.get_about().map(ToString::to_string).unwrap_or_default();
            (sub.get_name().to_string(), about)
        })
        .collect()
}

/// The `Commands:` section listing `subcommands`, laid out the way clap lays
/// out its own: names styled as literals in a column as wide as the longest
/// one, two spaces, then the description.
fn subcommands_list(subcommands: &[(String, String)]) -> String {
    let h = STYLES.get_header();
    let l = STYLES.get_literal();
    let width = subcommands
        .iter()
        .map(|(name, _)| name.len())
        .max()
        .unwrap_or(0);
    let indent = " ".repeat(2 + width + 2);
    let mut out = format!("{h}Commands:{h:#}\n");
    for (name, help) in subcommands {
        let pad = " ".repeat(width - name.len());
        let help = help.trim().replace('\n', &format!("\n{indent}"));
        out.push_str(format!("  {l}{name}{l:#}{pad}  {help}").trim_end());
        out.push('\n');
    }
    out
}

/// The help of the command group that `args` (argv, program name included)
/// names, for printing when it is invoked without a subcommand: its about and
/// usage, its subcommands each with a description, and no flags. The deepest
/// subcommand named in `args` is the one shown; with none named, the
/// top-level command keeps its normal long help.
pub fn operations_help_for<I, S>(args: I) -> clap::builder::StyledStr
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut cmd = Cli::command();
    cmd.build();
    let mut path: Vec<String> = Vec::new();
    {
        // Words that are not a subcommand of where we are (global flags and
        // their values, as in `rsconstruct -v clean`) are stepped over.
        let mut cur = &cmd;
        for arg in args.into_iter().skip(1) {
            if let Some(sub) = cur.find_subcommand(arg.as_ref()) {
                path.push(sub.get_name().to_string());
                cur = sub;
            }
        }
    }
    if path.is_empty() {
        return cmd.render_long_help();
    }
    let full_name = format!("{} {}", cmd.get_name(), path.join(" "));
    let mut cur = &mut cmd;
    for name in &path {
        cur = cur
            .find_subcommand_mut(name)
            .expect("subcommand path was taken from this very Command");
    }
    let subcommands = subcommands_list(&subcommands_of(cur));
    cur.clone()
        .help_template(SUBCOMMANDS_HELP_TEMPLATE)
        .after_help(format!(
            "{subcommands}\nRun `{full_name} --help` for the options."
        ))
        .render_long_help()
}

/// Generate shell completions and print to stdout.
/// Post-processes the generated script to inject processor name completions
/// for `processor config`, `processor defconfig`, and `processor files`.
pub fn print_completions(shell: Shell) -> Result<()> {
    let script = generate_completion_script(shell)?;
    print!("{script}");
    Ok(())
}

/// Generate the completion script for a shell as a string.
/// Separated from `print_completions` so tests can round-trip the real
/// `clap_complete` output through the bash injection.
fn generate_completion_script(shell: Shell) -> Result<String> {
    let mut cmd = Cli::command();
    let mut buf = Vec::new();
    generate(shell, &mut cmd, "rsconstruct", &mut buf);
    let script = String::from_utf8(buf).expect("completion script should be UTF-8");

    match shell {
        Shell::Bash => inject_bash_processor_completions(&script),
        _ => Ok(script),
    }
}

/// Inject processor/analyzer completion into a bash completion script.
///
/// - `processor config`, `processor files`, `processor delete`, `processor disable`,
///   `processor enable` complete with **processor instance names** (inames) from
///   `rsconstruct.toml`.
/// - `analyzer delete`, `analyzer disable`, `analyzer enable` complete with **analyzer
///   instance names** (inames) from `rsconstruct.toml`.
/// - `--processor` / `-p` flags in `build`/`watch` complete with **instance
///   names** (inames) from `rsconstruct.toml` — you can only build a processor
///   that is declared in the project.
/// - `processor defconfig` is handled automatically by clap via `#[arg(value_parser = ...)]`.
///
/// Errors if any injection point is not found in the script — clap-complete
/// controls the script format, so a miss means its output changed and the
/// target labels/needles below must be updated. The unit test
/// `bash_iname_injection_matches_clap_complete_output` round-trips the real
/// generated script, so a format change fails `cargo test` before it can
/// reach a user.
fn inject_bash_processor_completions(script: &str) -> Result<String> {
    // Bash helpers: extract instance names from rsconstruct.toml. An instance
    // name is the whole section header: [processor.checker.ruff] or
    // [processor.checker.ruff.core]. Sub-tables that are config fields
    // ([processor.generator.tags.field_types]) come out too; the build
    // rejects them with a clear message, which beats a completion that
    // guesses at the schema.
    let helper = r#"
_rsconstruct_inames() {
    local toml="rsconstruct.toml"
    [[ -f "$toml" ]] || return
    grep -E '^\[processor\.' "$toml" | sed -E 's/^\[([^]]+)\].*/\1/'
}
_rsconstruct_analyzer_inames() {
    local toml="rsconstruct.toml"
    [[ -f "$toml" ]] || return
    # Match [analyzer.NAME] -> NAME; [analyzer.NAME.SUB] -> NAME.SUB
    grep -E '^\[analyzer\.' "$toml" | sed -E 's/^\[analyzer\.([^]]+)\].*/\1/'
}
"#;

    // Replace instance-name targets to call _rsconstruct_inames at tab time.
    // For each target section, replace the early-return COMPREPLY with a call to our helper.
    let iname_targets = [
        ("rsconstruct__subcmd__processor__subcmd__files)", 3),
        ("rsconstruct__subcmd__processor__subcmd__config)", 3),
        ("rsconstruct__subcmd__processor__subcmd__delete)", 3),
        ("rsconstruct__subcmd__processor__subcmd__disable)", 3),
        ("rsconstruct__subcmd__processor__subcmd__enable)", 3),
    ];

    // Failed injections must be reported: silently shipping completions
    // without iname support would hide a clap-complete format change.
    let mut missed: Vec<String> = Vec::new();

    let mut result = script.to_string();
    for (target, _) in &iname_targets {
        if let Some(section_start) = result.find(target) {
            let after_start = section_start + target.len();
            let section_len = result[after_start..]
                .find("\n        rsconstruct__")
                .unwrap_or(result.len() - after_start);
            let section_end = after_start + section_len;

            // Replace the early COMPREPLY line with one that calls our helper.
            // The generated code looks like:
            //   if [[ ${cur} == -* || ${COMP_CWORD} -eq N ]] ; then
            //       COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") )
            //       return 0
            //   fi
            // We inject a check: if it's a positional (not a flag), use our helper.
            let section_slice = &result[section_start..section_end];
            let needle = "COMPREPLY=( $(compgen -W \"${opts}\" -- \"${cur}\") )";
            if let Some(rel_pos) = section_slice.find(needle) {
                let abs_pos = section_start + rel_pos;
                let replacement = "if [[ ${cur} != -* ]] ; then\n                    COMPREPLY=( $(compgen -W \"$(_rsconstruct_inames)\" -- \"${cur}\") )\n                else\n                    COMPREPLY=( $(compgen -W \"${opts}\" -- \"${cur}\") )\n                fi";
                result.replace_range(abs_pos..abs_pos + needle.len(), replacement);
            } else {
                missed.push(format!("COMPREPLY line in section {target}"));
            }
        } else {
            missed.push(format!("section {target}"));
        }
    }

    // Inject analyzer iname completion for delete/disable/enable.
    let analyzer_iname_targets = [
        "rsconstruct__subcmd__analyzer__subcmd__delete)",
        "rsconstruct__subcmd__analyzer__subcmd__disable)",
        "rsconstruct__subcmd__analyzer__subcmd__enable)",
    ];
    for target in &analyzer_iname_targets {
        if let Some(section_start) = result.find(target) {
            let after_start = section_start + target.len();
            let section_len = result[after_start..]
                .find("\n        rsconstruct__")
                .unwrap_or(result.len() - after_start);
            let section_end = after_start + section_len;
            let section_slice = &result[section_start..section_end];
            let needle = "COMPREPLY=( $(compgen -W \"${opts}\" -- \"${cur}\") )";
            if let Some(rel_pos) = section_slice.find(needle) {
                let abs_pos = section_start + rel_pos;
                let replacement = "if [[ ${cur} != -* ]] ; then\n                    COMPREPLY=( $(compgen -W \"$(_rsconstruct_analyzer_inames)\" -- \"${cur}\") )\n                else\n                    COMPREPLY=( $(compgen -W \"${opts}\" -- \"${cur}\") )\n                fi";
                result.replace_range(abs_pos..abs_pos + needle.len(), replacement);
            } else {
                missed.push(format!("COMPREPLY line in section {target}"));
            }
        } else {
            missed.push(format!("section {target}"));
        }
    }

    // Inject completion for --processor/-p in build/watch: inames only,
    // read from rsconstruct.toml at tab time via _rsconstruct_inames. You can
    // only build a processor that is declared in the project.
    let old_processor =
        "                --processor)\n                    COMPREPLY=($(compgen -f \"${cur}\"))";
    let new_processor = "                --processor)\n                    COMPREPLY=($(compgen -W \"$(_rsconstruct_inames)\" -- \"${cur}\"))".to_string();
    let old_p = "                -p)\n                    COMPREPLY=($(compgen -f \"${cur}\"))";
    let new_p = "                -p)\n                    COMPREPLY=($(compgen -W \"$(_rsconstruct_inames)\" -- \"${cur}\"))".to_string();
    let old_exclude = "                --exclude-processor)\n                    COMPREPLY=($(compgen -f \"${cur}\"))";
    let new_exclude = "                --exclude-processor)\n                    COMPREPLY=($(compgen -W \"$(_rsconstruct_inames)\" -- \"${cur}\"))".to_string();
    let old_x = "                -x)\n                    COMPREPLY=($(compgen -f \"${cur}\"))";
    let new_x = "                -x)\n                    COMPREPLY=($(compgen -W \"$(_rsconstruct_inames)\" -- \"${cur}\"))".to_string();

    for (label, old) in [
        ("--processor", old_processor),
        ("-p", old_p),
        ("--exclude-processor", old_exclude),
        ("-x", old_x),
    ] {
        if !result.contains(old) {
            missed.push(format!("{label} flag completion"));
        }
    }
    let result = result
        .replace(old_processor, &new_processor)
        .replace(old_p, &new_p)
        .replace(old_exclude, &new_exclude)
        .replace(old_x, &new_x);

    if !missed.is_empty() {
        bail!(
            "bash completion iname injection failed for: {} — clap-complete output format changed; update the labels/needles in inject_bash_processor_completions",
            missed.join(", ")
        );
    }

    // Prepend the helper function before the completion function is defined.
    Ok(format!("{helper}{result}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_glob_normalizes_the_directory() {
        assert_eq!(dir_glob("src"), "src/**");
        assert_eq!(dir_glob("src/"), "src/**");
        assert_eq!(dir_glob("./src//"), "src/**");
        assert_eq!(dir_glob("a/b/"), "a/b/**");
        assert_eq!(dir_glob("."), "**");
        assert_eq!(dir_glob("./"), "**");
    }

    /// The bash iname injection locates its patch points in `clap_complete`'s
    /// generated script by exact string matching. clap-complete owns that
    /// format and has changed it before (case labels went from
    /// `rsconstruct__processor__files` to
    /// `rsconstruct__subcmd__processor__subcmd__files`). Round-trip the real
    /// generated script through the injection so any future format change
    /// fails here instead of surfacing when a user sources their completions.
    #[test]
    fn bash_iname_injection_matches_clap_complete_output() {
        let script = generate_completion_script(Shell::Bash)
            .expect("bash iname injection failed — clap-complete output format changed");

        for helper_call in [
            "compgen -W \"$(_rsconstruct_inames)\"",
            "compgen -W \"$(_rsconstruct_analyzer_inames)\"",
        ] {
            assert!(
                script.contains(helper_call),
                "injected helper call missing from bash completion script: {helper_call}"
            );
        }
    }

    /// Every command group, as the argv that names it.
    fn command_groups(cmd: &clap::Command, path: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        for sub in cmd.get_subcommands() {
            if sub.get_name() == "help" || !sub.has_subcommands() {
                continue;
            }
            path.push(sub.get_name().to_string());
            out.push(path.clone());
            command_groups(sub, path, out);
            path.pop();
        }
    }

    /// Every command group invoked without its subcommand lists its
    /// subcommands, each with its description, and nothing else: no flags, no
    /// `help` entry, and a trailer pointing at `--help`.
    #[test]
    fn every_group_lists_only_its_subcommands() {
        let mut cmd = Cli::command();
        cmd.build();
        let mut groups = Vec::new();
        command_groups(&cmd, &mut Vec::new(), &mut groups);
        assert!(!groups.is_empty(), "no command groups found");
        for group in &groups {
            let mut argv = vec!["rsconstruct".to_string()];
            argv.extend(group.iter().cloned());
            let text = operations_help_for(&argv).to_string();
            let mut sub_cmd = &cmd;
            for name in group {
                sub_cmd = sub_cmd.find_subcommand(name).unwrap();
            }
            for (name, _) in subcommands_of(sub_cmd) {
                assert!(
                    text.lines().any(|l| l.trim_start().starts_with(&name)),
                    "`{}` does not list `{name}`:\n{text}",
                    group.join(" ")
                );
            }
            assert!(
                !text.contains("Options:"),
                "`{}` lists options:\n{text}",
                group.join(" ")
            );
            assert!(
                !text.lines().any(|l| l.trim_start().starts_with('-')),
                "`{}` lists a flag:\n{text}",
                group.join(" ")
            );
            assert!(
                !text.lines().any(|l| l.trim_start().starts_with("help ")),
                "`{}` lists the help subcommand:\n{text}",
                group.join(" ")
            );
            assert!(
                text.contains(&format!(
                    "Run `rsconstruct {} --help` for the options.",
                    group.join(" ")
                )),
                "`{}` has no --help trailer:\n{text}",
                group.join(" ")
            );
        }
    }

    /// Global flags before the group do not hide which group was meant.
    #[test]
    fn operations_help_steps_over_global_flags() {
        let text = operations_help_for(["rsconstruct", "-v", "clean"]).to_string();
        assert!(text.contains("Run `rsconstruct clean --help`"), "{text}");
    }

    /// Non-bash shells must still generate without error.
    #[test]
    fn zsh_and_fish_completion_scripts_generate() {
        for shell in [Shell::Zsh, Shell::Fish] {
            let script = generate_completion_script(shell)
                .unwrap_or_else(|e| panic!("completion generation failed for {shell}: {e}"));
            assert!(!script.is_empty(), "empty completion script for {shell}");
        }
    }
}
