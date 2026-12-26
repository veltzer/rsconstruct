mod checker;
mod explicit;
pub mod generator;
mod mass_generator;

use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use crate::color;
use crate::config::{
    CheckerConfig, SimpleCheckerParams, StandardConfig, output_config_hash, resolve_extra_inputs,
};
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::invocation::Invocation;

/// Processor name constants for the handful of processors referenced by name
/// in core code. The authoritative plugin registry is
/// `src/registries/processor.rs`, populated at link time via
/// `inventory::submit!` from each processor file.
pub mod names {
    pub const TERA: &str = "processor.generator.tera";
    pub const TAGS: &str = "processor.generator.tags";
    pub const CC_SINGLE_FILE: &str = "processor.generator.cc_single_file";
    pub const CARGO: &str = "processor.mass_generator.cargo";
    pub const CLIPPY: &str = "processor.checker.clippy";
    pub const SCRIPT: &str = "processor.checker.script";
    pub const TERMS: &str = "processor.checker.terms";
    pub const GENERATOR: &str = "processor.generator.generic";
    pub const EXPLICIT: &str = "processor.explicit.generic";
}

/// Resolve a relative path against an anchor directory.
/// If the anchor directory is empty, the relative path is returned as-is.
pub fn resolve_anchor_path(anchor_dir: &Path, rel: &str) -> PathBuf {
    if anchor_dir.as_os_str().is_empty() {
        PathBuf::from(rel)
    } else {
        anchor_dir.join(rel)
    }
}

/// The directory containing `path`, as a relative path.
///
/// A bare filename (`a.md`) yields the empty path, which is what
/// `Path::parent` returns for it: joining onto it gives a project-relative
/// path with no `./` prefix, so results still compare equal to paths in the
/// file index. Only a path with no parent at all (the empty path, `/`)
/// yields `.`. The empty path is not usable as a working directory; a
/// caller that needs one must map it to `.` itself.
pub fn parent_dir(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new("."))
}

/// The directory containing `path`, as an empty path when there is none.
///
/// Distinct from [`parent_dir`]: callers that feed the result to
/// [`resolve_anchor_path`] rely on "" meaning "no anchor, use the relative
/// path as-is", where "." would produce a `./`-prefixed path instead.
pub fn parent_dir_or_empty(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new(""))
}

/// A processor's `required_tools()`: its built-in tools followed by the
/// user-declared `required_tools` of its standard config, duplicates
/// dropped with the first occurrence kept. `command` is often a wrapper
/// script, so the tools it shells out to are only visible if the config
/// names them; every processor that runs an external command funnels its
/// list through here so `tool install`/`tool lock`, the tool-version hash and
/// the missing-tool check see those extras the same way everywhere.
pub fn with_declared_tools(builtin: Vec<String>, standard: &StandardConfig) -> Vec<String> {
    let mut tools: Vec<String> = Vec::with_capacity(builtin.len() + standard.required_tools.len());
    for tool in builtin
        .into_iter()
        .chain(standard.required_tools.iter().cloned())
    {
        if !tools.contains(&tool) {
            tools.push(tool);
        }
    }
    tools
}

/// Format a `Command` as a shell-like string for display.
pub fn format_command(cmd: &Command) -> String {
    let program = cmd.get_program().to_string_lossy();
    let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
    if args.is_empty() {
        program.into_owned()
    } else {
        format!("{} {}", program, args.join(" "))
    }
}

/// If --show-child-processes is enabled, print the command that is about to be executed.
pub fn log_command(cmd: &Command) {
    if crate::runtime_flags::show_child_processes() {
        let cwd = cmd
            .get_current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        if cwd.is_empty() {
            eprintln!("{} {}", color::dim("[exec]"), format_command(cmd));
        } else {
            let cwd_info = format!("(in {cwd})");
            eprintln!(
                "{} {} {}",
                color::dim("[exec]"),
                format_command(cmd),
                color::dim(&cwd_info)
            );
        }
    }
}

/// The program `cmd` runs, when the running processor did not declare it
/// as a tool; `None` when it did, or when the invocation is not checked.
pub fn undeclared_tool(ctx: &Invocation<'_>, cmd: &Command) -> Option<String> {
    let tools = ctx.declared_tools()?;
    let program = cmd.get_program().to_string_lossy();
    let basename = program.rsplit('/').next().unwrap_or(&program);
    let declared = tools
        .iter()
        .any(|t| t.rsplit('/').next().unwrap_or(t) == basename);
    (!declared).then(|| basename.to_string())
}

/// In debug builds, check that the program about to run is one the running
/// processor declared as a tool. Always compiled, no `#[cfg]` fork: only
/// the *panic* is debug-gated, by `debug_assert!`.
fn debug_assert_tool_declared(ctx: &Invocation<'_>, cmd: &Command) {
    let undeclared = undeclared_tool(ctx, cmd);
    debug_assert!(
        undeclared.is_none(),
        "Processor executed undeclared tool '{}'. Declared: {:?}",
        undeclared.unwrap_or_default(),
        ctx.declared_tools(),
    );
}

/// Wire the child's standard streams: output inherited or captured, stdin
/// piped only when there is data to feed it. The child dies with its handle.
fn set_stdio(cmd: &mut tokio::process::Command, inherit_stdio: bool, pipe_stdin: bool) {
    if inherit_stdio {
        cmd.stdout(std::process::Stdio::inherit());
        cmd.stderr(std::process::Stdio::inherit());
    } else {
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());
    }
    if pipe_stdin {
        cmd.stdin(std::process::Stdio::piped());
    } else {
        // No terminal to read: the child is in a process group of its own
        // (below), and a background group that reads the terminal is
        // stopped by the kernel, which would hang the build. A build step
        // has nobody to ask anyway; it gets end-of-file.
        cmd.stdin(std::process::Stdio::null());
    }
    cmd.kill_on_drop(true);
    // A group of its own, so that a timeout or an interrupt can kill what
    // the tool started along with the tool. Killing the child alone left
    // the compiler under `make`, or the node under `npm`, running on: still
    // writing outputs after the build had given up on them, and holding
    // the pipes open.
    crate::platform::own_process_group(cmd);
}

/// The error text for a command that could not be spawned. An argument list
/// too long for the OS (E2BIG) gets its own explanation.
fn spawn_failure(program: &std::ffi::OsStr, args: &[std::ffi::OsString]) -> String {
    let prog = program.to_string_lossy();
    let total_len: usize = prog.len() + args.iter().map(|a| a.len() + 1).sum::<usize>();
    let arg_count = args.len();
    if total_len > 100_000 {
        format!(
            "Failed to spawn '{prog}' with {arg_count} arguments (total command length ~{total_len} bytes). \
             This usually means the argument list is too long for the OS (E2BIG). \
             Consider reducing the number of files or excluding directories."
        )
    } else {
        format!(
            "Failed to spawn: {} {}",
            prog,
            args.iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        )
    }
}

/// Shared inner function for running commands interruptibly using tokio.
///
/// - `inherit_stdio`: if true, inherit stdout/stderr (for --show-output mode);
///   if false, always capture via pipes.
/// - `timeout`: if Some, kill the child and return an error if it runs longer than this.
/// - `stdin_data`: if Some, piped to the child's stdin concurrently with
///   draining its output. Feeding stdin fully before reading deadlocks as
///   soon as the child fills the pipe buffer, so the write is driven by the
///   same async runtime that drains stdout/stderr.
fn run_command_inner(
    ctx: &Invocation<'_>,
    cmd: &Command,
    inherit_stdio: bool,
    timeout: Option<Duration>,
    stdin_data: Option<&[u8]>,
) -> Result<Output> {
    log_command(cmd);

    debug_assert_tool_declared(ctx, cmd);

    if ctx.is_interrupted() {
        return Err(crate::exit_code::interrupted());
    }

    // Under the sandbox execution model the command runs wrapped in bwrap;
    // the run is settled (declared outputs applied, the rest refused or
    // discarded) once the tool has exited.
    let sandbox = crate::sandbox::prepare(ctx.sandbox(), cmd)?;
    let cmd = sandbox.as_ref().map_or(cmd, |run| &run.command);
    // With the undeclared-reads report on, strace goes outermost: it
    // follows the tool into bwrap and logs what it opens there.
    let trace = crate::read_trace::prepare(ctx.read_trace(), cmd)?;
    let cmd = trace.as_ref().map_or(cmd, |t| &t.command);

    let program = cmd.get_program().to_os_string();
    let args: Vec<_> = cmd.get_args().map(std::ffi::OsStr::to_os_string).collect();
    let current_dir = cmd.get_current_dir().map(std::path::Path::to_path_buf);
    let envs: Vec<_> = cmd
        .get_envs()
        .filter_map(|(k, v)| v.map(|val| (k.to_os_string(), val.to_os_string())))
        .collect();

    let result = ctx.runtime().block_on(async {
        let mut tokio_cmd = tokio::process::Command::new(&program);
        tokio_cmd.args(&args);
        if let Some(dir) = &current_dir {
            tokio_cmd.current_dir(dir);
        }
        for (key, val) in &envs {
            tokio_cmd.env(key, val);
        }
        set_stdio(&mut tokio_cmd, inherit_stdio, stdin_data.is_some());

        let mut child = tokio_cmd
            .spawn()
            .with_context(|| spawn_failure(&program, &args))?;

        let mut interrupt_rx = ctx.interrupt_receiver();
        let group = child.id();
        let kill_group = || {
            if let Some(leader) = group {
                crate::platform::kill_process_group(leader);
            }
        };

        if ctx.is_interrupted() {
            kill_group();
            return Err(crate::exit_code::interrupted());
        }

        // Drive the stdin write concurrently with draining the child's
        // output. A failed write is not fatal on its own — a tool that
        // exits early (or ignores stdin) closes the pipe and gives EPIPE,
        // which is normal — so it is reported only when the child also
        // failed, where truncated input is the likely cause.
        let stdin_pipe = child.stdin.take();
        let stdin_write = async move {
            match (stdin_data, stdin_pipe) {
                (Some(data), Some(mut pipe)) => {
                    use tokio::io::AsyncWriteExt;
                    let result = pipe.write_all(data).await;
                    // Drop closes the pipe, which is what signals EOF to the
                    // child; without it a reader like `aspell list` blocks
                    // forever waiting for more input.
                    drop(pipe);
                    result
                }
                _ => Ok(()),
            }
        };

        let wait = async {
            let (write_result, output) = tokio::join!(stdin_write, child.wait_with_output());
            let output = crate::errors::ctx(output, "Failed to wait for child process")?;
            if !output.status.success() {
                write_result.with_context(|| format!(
                    "Failed to write to stdin of: {}", program.to_string_lossy()
                ))?;
            }
            Ok(output)
        };

        if let Some(dur) = timeout { tokio::select! {
            biased;

            _ = interrupt_rx.changed() => {
                kill_group();
                Err(crate::exit_code::interrupted())
            }
            () = tokio::time::sleep(dur) => {
                kill_group();
                let prog = program.to_string_lossy();
                let args_str = args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ");
                anyhow::bail!(
                    "Command timed out after {}s and was killed: {} {}",
                    dur.as_secs(), prog, args_str
                )
            }
            result = wait => result,
        } } else { tokio::select! {
            biased;

            _ = interrupt_rx.changed() => {
                kill_group();
                Err(crate::exit_code::interrupted())
            }
            result = wait => result,
        } }
    });

    let succeeded = matches!(&result, Ok(output) if output.status.success());
    let traced = trace.map_or(Ok(()), |t| t.finish(succeeded));
    let Some(run) = sandbox else {
        traced?;
        return result;
    };
    let finished = run.finish(succeeded);
    let output = result?;
    finished?;
    traced?;
    Ok(output)
}

/// Run a command under the build-wide `[build] command_timeout_secs` limit
/// (none by default). A processor with its own timeout uses
/// `run_command_with_timeout` instead, so its explicit value wins.
pub fn run_command(ctx: &Invocation<'_>, cmd: &Command) -> Result<Output> {
    let show = crate::runtime_flags::show_output();
    run_command_inner(ctx, cmd, show, ctx.command_timeout(), None)
}

pub fn run_command_with_timeout(
    ctx: &Invocation<'_>,
    cmd: &Command,
    timeout: Duration,
) -> Result<Output> {
    let show = crate::runtime_flags::show_output();
    run_command_inner(ctx, cmd, show, Some(timeout), None)
}

pub fn run_command_capture(ctx: &Invocation<'_>, cmd: &Command) -> Result<Output> {
    run_command_inner(ctx, cmd, false, ctx.command_timeout(), None)
}

/// Run a command, feeding `stdin_data` to its standard input and capturing
/// its output.
///
/// Exists so processors that pipe content to a tool (aspell) don't have to
/// hand-roll a spawn, which is how they used to lose interrupt handling,
/// `kill_on_drop`, `log_command` and the declared-tools debug check.
pub fn run_command_with_stdin(
    ctx: &Invocation<'_>,
    cmd: &Command,
    stdin_data: &[u8],
) -> Result<Output> {
    run_command_inner(ctx, cmd, false, ctx.command_timeout(), Some(stdin_data))
}

/// Check that a command exited successfully.
/// On failure, includes any captured stdout/stderr in the error message for debugging.
pub fn check_command_output(output: &Output, context: impl std::fmt::Display) -> Result<()> {
    if !output.status.success() {
        use std::fmt::Write;
        let mut msg = format!("{context} failed");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !stderr.is_empty() {
            let _ = write!(msg, "\nstderr:\n{}", stderr.trim_end());
        }
        if !stdout.is_empty() {
            let _ = write!(msg, "\nstdout:\n{}", stdout.trim_end());
        }
        anyhow::bail!("{msg}");
    }
    Ok(())
}

/// Convert a DOT graph string to SVG using the `dot` command.
///
/// The single implementation: `BuildGraph::to_svg` used to carry a
/// byte-for-byte duplicate of this, each with its own hand-rolled spawn.
pub fn dot_to_svg(ctx: &crate::build_context::BuildContext, dot_content: &str) -> Result<String> {
    use std::process::Command;
    let mut cmd = Command::new("dot");
    cmd.arg("-Tsvg");
    let output = run_command_with_stdin(&Invocation::outside(ctx), &cmd, dot_content.as_bytes())
        .context("Failed to run Graphviz 'dot'. Install Graphviz to use SVG format")?;
    check_command_output(&output, "dot")?;
    String::from_utf8(output.stdout).context("Graphviz 'dot' produced non-UTF-8 SVG output")
}

/// Append new words to a words file without truncating existing content.
/// Used by aspell and zspell processors for their `auto_add_words` feature.
/// `existing` is the set of words already on disk, `new_words` the words to add.
/// If `header_line` is Some and the file does not yet exist, it is written as the
/// first line (e.g. aspell .pws header). New words are appended to the end of the
/// file so that existing content is never lost.
pub fn flush_words(
    existing: &HashSet<String>,
    new_words: &HashSet<String>,
    words_path: &Path,
    header_line: Option<&str>,
) -> Result<()> {
    // Dedupe against the file's CURRENT contents, not just the caller's
    // snapshot: another instance (or an earlier flush in a watch session)
    // may have appended since the snapshot was taken at construction, and
    // append-only writing would silently accumulate duplicates.
    let mut known: HashSet<String> = existing.clone();
    match std::fs::read_to_string(words_path) {
        Ok(content) => {
            known.extend(
                content
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string),
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e)
                .with_context(|| format!("Failed to read words file: {}", words_path.display()));
        }
    }
    let to_add: Vec<_> = new_words.iter().filter(|w| !known.contains(*w)).collect();
    if to_add.is_empty() {
        return Ok(());
    }
    let mut sorted: Vec<_> = to_add;
    sorted.sort();

    // If the file doesn't exist yet, create it with the header line.
    // Otherwise just append — never truncate.
    let file_exists = words_path.exists();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(words_path)
        .with_context(|| format!("Failed to open words file: {}", words_path.display()))?;
    if !file_exists && let Some(header) = header_line {
        writeln!(file, "{header}").with_context(|| {
            format!(
                "Failed to write header to words file: {}",
                words_path.display()
            )
        })?;
    }
    for word in &sorted {
        writeln!(file, "{word}").with_context(|| {
            format!(
                "Failed to append word to words file: {}",
                words_path.display()
            )
        })?;
    }
    if crate::json_output::human_output_enabled() {
        println!("Added {} word(s) to {}", sorted.len(), words_path.display());
    }
    Ok(())
}

/// The config file a processor's TOML field names, for
/// [`Processor::extra_dep_inputs`]. `None` when the field is empty or
/// still holds `default`: that file is `dep_auto`'s business and may be
/// absent. `Some(path)` when the user named one, which must then exist —
/// a missing file the user asked for is an error naming the field, never
/// a silent fall back to the tool's defaults.
pub fn named_config_file(
    processor: &str,
    field: &str,
    path: &str,
    default: &str,
) -> Result<Option<String>> {
    if path.is_empty() || path == default {
        return Ok(None);
    }
    if !Path::new(path).is_file() {
        anyhow::bail!("{processor} {field} not found: {path}");
    }
    Ok(Some(path.to_string()))
}

/// Check if a config file exists and return it as extra inputs for discover.
/// Used by processors that auto-detect config files (e.g. mypy.ini, .pylintrc).
pub fn config_file_inputs(path: &str) -> Vec<String> {
    if Path::new(path).exists() {
        vec![path.to_string()]
    } else {
        Vec::new()
    }
}

/// The files every product of a processor reads besides its own inputs:
/// the `dep_inputs` (which must exist, globs expanded) plus every
/// `dep_auto` entry that exists on disk, each file once. This is the one
/// place the two `StandardConfig` fields are merged, for every processor
/// shape — the checker and generator helpers below, `SimpleGenerator`, and
/// each hand-written `discover`. A generator that resolved `dep_inputs` on
/// its own used to accept `dep_auto` (validated at config load) and then
/// ignore it, so an edit to a listed file never rebuilt anything.
pub fn resolve_dep_inputs(dep_inputs: &[String], dep_auto: &[String]) -> Result<Vec<PathBuf>> {
    // A file named twice (a `config_file` that is also a `dep_auto` entry)
    // is one input, not two.
    let mut merged: Vec<String> = Vec::new();
    for dep in dep_inputs
        .iter()
        .cloned()
        .chain(dep_auto.iter().flat_map(|ai| config_file_inputs(ai)))
    {
        if !merged.contains(&dep) {
            merged.push(dep);
        }
    }
    resolve_extra_inputs(&merged)
}

/// Create the parent directory of an output path if it doesn't exist.
/// Used by generator processors before writing output files.
pub fn ensure_output_dir(output: &Path) -> Result<()> {
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create output directory: {}", parent.display()))?;
    }
    Ok(())
}

/// Remove the `output_dirs` of a product. Used by the explicit processor's `clean()`.
/// Returns the number of directories removed.
pub fn clean_output_dir(product: &Product, processor_name: &str, verbose: bool) -> Result<usize> {
    let mut count = 0;
    for output_dir in &product.output_dirs {
        if output_dir.exists() {
            if verbose {
                println!(
                    "Removing {} output directory: {}",
                    processor_name,
                    output_dir.display()
                );
            }
            crate::errors::ctx(
                fs::remove_dir_all(output_dir.as_ref()),
                &format!(
                    "Failed to remove output directory: {}",
                    output_dir.display()
                ),
            )?;
            count += 1;
        }
    }
    Ok(count)
}

/// Build the input list for an anchor-file product (the mass generators
/// `cargo`, `gem`, `jekyll`): anchor first, then sibling files
/// (excluding the anchor to avoid duplicates), then extra inputs.
pub fn build_anchor_inputs(
    anchor: &Path,
    sibling_files: &[PathBuf],
    extra: &[PathBuf],
) -> Vec<PathBuf> {
    let mut inputs: Vec<PathBuf> = Vec::with_capacity(1 + sibling_files.len() + extra.len());
    inputs.push(anchor.to_path_buf());
    for file in sibling_files {
        if *file != anchor {
            inputs.push(file.clone());
        }
    }
    inputs.extend_from_slice(extra);
    inputs
}

/// Scan and skip-if-empty, the pattern several processors repeat in their `discover()`
/// methods. Returns None if no files were found, otherwise the file list.
pub fn scan_or_skip(
    scan: &crate::config::StandardConfig,
    file_index: &FileIndex,
) -> Option<Vec<PathBuf>> {
    let files = file_index.scan(scan, true);
    if files.is_empty() {
        return None;
    }
    Some(files)
}

/// Clean outputs for a product: remove each output file.
/// When `verbose` is true, prints a message for each removed file.
/// Returns the number of files removed.
pub fn clean_outputs(product: &Product, label: &str, verbose: bool) -> Result<usize> {
    let mut count = 0;
    for output in &product.outputs {
        match fs::remove_file(output) {
            Ok(()) => {
                count += 1;
                if verbose {
                    println!("Removed {} output: {}", label, output.display());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(anyhow::Error::from(e).context(format!(
                    "Failed to remove {} output: {}",
                    label,
                    output.display()
                )));
            }
        }
    }
    Ok(count)
}

/// Options for filtering sibling files in directory-based product discovery.
#[derive(Debug)]
pub struct SiblingFilter<'a> {
    /// Names to take, as `FileIndex::query` matches them (`".rs"` suffix,
    /// `"Cargo.lock"` exact name). Empty means every file: a query entry of
    /// `""` matches no name at all, which once left `make` with the Makefile
    /// as its only input.
    pub extensions: &'a [&'a str],
    pub excludes: &'a [&'a str],
}

/// Finds the inputs of a directory unit that lie outside its directory,
/// from the unit's anchor file and its sibling files.
pub type BeyondDir<'a> = dyn Fn(&Path, &[PathBuf]) -> Result<Vec<PathBuf>> + 'a;

/// Options for `discover_directory_products`.
pub struct DirectoryProductOpts<'a, H: serde::Serialize> {
    pub scan: &'a crate::config::StandardConfig,
    pub file_index: &'a FileIndex,
    pub dep_inputs: &'a [String],
    pub cfg_hash: &'a H,
    /// Allowlist of field names to include in the config-change checksum,
    /// derived from the plugin's `FieldSpec` list (`checksum_fields_of`).
    pub checksum_fields: Vec<&'static str>,
    pub siblings: &'a SiblingFilter<'a>,
    pub processor_name: &'a str,
    /// Inputs of the unit at an anchor that are not in its directory, given
    /// the anchor and its sibling files (a crate's path dependencies and
    /// embedded files). `None` when the directory is all there is.
    pub beyond: Option<&'a BeyondDir<'a>>,
}

/// Discover directory-based products: each discovered file anchors a product whose inputs
/// include all sibling files under the same directory (filtered by extensions/excludes).
///
/// Used by processors like `make` and `cargo` where a manifest file (Makefile, Cargo.toml)
/// represents a build unit and all files in its directory are inputs.
/// All paths are relative to project root.
pub fn discover_directory_products(
    graph: &mut BuildGraph,
    opts: DirectoryProductOpts<'_, impl serde::Serialize>,
) -> Result<()> {
    let DirectoryProductOpts {
        scan,
        file_index,
        dep_inputs,
        cfg_hash,
        checksum_fields,
        siblings,
        processor_name,
        beyond,
    } = opts;
    let files = file_index.scan(scan, true);
    if files.is_empty() {
        return Ok(());
    }

    let hash = Some(output_config_hash(cfg_hash, &checksum_fields));
    let extra = resolve_dep_inputs(dep_inputs, &scan.dep_auto)?;

    for anchor in files {
        let anchor_dir = anchor
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default();

        // Collect all matching sibling files under the anchor's directory as inputs
        let sibling_files = if siblings.extensions.is_empty() {
            file_index.files_under(&anchor_dir, siblings.excludes)
        } else {
            file_index.query(
                &anchor_dir,
                siblings.extensions,
                siblings.excludes,
                &[],
                &[],
                &[],
            )
        };

        let mut inputs = build_anchor_inputs(&anchor, &sibling_files, &extra);
        if let Some(beyond) = beyond {
            for input in beyond(&anchor, &sibling_files)? {
                if !inputs.contains(&input) {
                    inputs.push(input);
                }
            }
        }

        // The outputs are empty: the cache entry is a success record.
        graph.add_product(inputs, vec![], processor_name, hash.clone())?;
    }

    Ok(())
}

/// Discover checker products: one product per source file, empty outputs.
///
/// This is the single entry point for checker discovery. It merges
/// `dep_inputs` (explicit extra inputs) with `dep_auto` (config file
/// patterns like `"ruff.toml"` that expand to existing files). Both are
/// from `StandardConfig`.
///
/// Replaces the former `discover_checker_products` (no `dep_auto` merge)
/// and `checker_discover` (with `dep_auto` merge) — the split was a
/// correctness hazard since picking the wrong one silently lost `dep_auto`.
/// `dep_inputs` and `dep_auto` look redundant with `scan` but are not —
/// `terms` and `zspell` pass computed lists rather than the config's own, so
/// folding them into `scan` would silently change what those two processors
/// depend on. `config_hash` is the processor config's `output_config_hash`.
pub fn discover_checker_products(
    graph: &mut BuildGraph,
    scan: &crate::config::StandardConfig,
    file_index: &FileIndex,
    dep_inputs: &[String],
    dep_auto: &[String],
    config_hash: String,
    processor_name: &str,
) -> Result<()> {
    let files = file_index.scan(scan, true);
    if files.is_empty() {
        return Ok(());
    }
    let hash = Some(config_hash);
    let extra = resolve_dep_inputs(dep_inputs, dep_auto)?;
    for file in files {
        let mut inputs = Vec::with_capacity(1 + extra.len());
        inputs.push(file);
        inputs.extend_from_slice(&extra);
        graph.add_product(inputs, vec![], processor_name, hash.clone())?;
    }
    Ok(())
}

/// Standard checker `auto_detect`: check if scan finds any files.
/// When `check_scan_root` is true, also validates that the scan root
/// directory exists (used by processors like `clang_tidy` that have a
/// meaningful `scan_root` guard).
pub fn checker_auto_detect(scan: &crate::config::StandardConfig, file_index: &FileIndex) -> bool {
    !file_index.scan(scan, true).is_empty()
}

/// Run a command in the parent directory of an anchor file (e.g., Makefile, Cargo.toml).
/// Sets `current_dir` to the parent directory (unless it's the project root).
/// Returns a display-friendly directory name for error messages.
pub fn run_in_anchor_dir(ctx: &Invocation<'_>, cmd: &mut Command, anchor: &Path) -> Result<Output> {
    let anchor_dir = anchor
        .parent()
        .context("Anchor file has no parent directory")?;
    if !anchor_dir.as_os_str().is_empty() {
        cmd.current_dir(anchor_dir);
    }
    run_command(ctx, cmd)
}

/// Format the parent directory of an anchor file for display.
/// Returns `"."` for root-level files.
pub fn anchor_display_dir(anchor: &Path) -> &str {
    anchor
        .parent()
        .and_then(|p| {
            if p.as_os_str().is_empty() {
                None
            } else {
                p.to_str()
            }
        })
        .unwrap_or(".")
}

/// Run a checker tool on one or more files.
///
/// Builds a command from the tool name, optional subcommand, config args, and file paths,
/// then runs it and checks the output. `max_arg_len` is the threshold (in bytes) at
/// which the invocation is split into multiple calls; it is sourced from
/// `build.max_arg_len` in rsconstruct.toml.
pub fn run_checker(
    ctx: &Invocation<'_>,
    tool: &str,
    subcommand: Option<&str>,
    args: &[String],
    files: &[&Path],
    max_arg_len: usize,
) -> Result<()> {
    let mut files: Vec<&Path> = files.to_vec();
    files.sort();
    files.dedup();
    let files = &files[..];

    let base_len: usize = tool.len()
        + subcommand.map_or(0, |s| s.len() + 1)
        + args.iter().map(|a| a.len() + 1).sum::<usize>();

    let files_len: usize = files.iter().map(|f| f.as_os_str().len() + 1).sum();
    if base_len + files_len <= max_arg_len {
        return run_checker_once(ctx, tool, subcommand, args, files);
    }

    for (start, end) in checker_chunk_ranges(base_len, files, max_arg_len) {
        run_checker_once(ctx, tool, subcommand, args, &files[start..end])?;
    }
    Ok(())
}

/// Greedily pack `files` into chunks whose command line stays within
/// `max_arg_len`, returning half-open (start, end) index ranges. Every chunk
/// re-pays `base_len` (tool + subcommand + config args). A single path longer
/// than the limit still gets its own over-limit chunk so packing always makes
/// progress.
fn checker_chunk_ranges(
    base_len: usize,
    files: &[&Path],
    max_arg_len: usize,
) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut chunk_start = 0;
    while chunk_start < files.len() {
        let mut chunk_len = base_len;
        let mut chunk_end = chunk_start;
        while chunk_end < files.len() {
            let file_len = files[chunk_end].as_os_str().len() + 1;
            if chunk_len + file_len > max_arg_len && chunk_end > chunk_start {
                break;
            }
            chunk_len += file_len;
            chunk_end += 1;
        }
        ranges.push((chunk_start, chunk_end));
        chunk_start = chunk_end;
    }
    ranges
}

fn run_checker_once(
    ctx: &Invocation<'_>,
    tool: &str,
    subcommand: Option<&str>,
    args: &[String],
    files: &[&Path],
) -> Result<()> {
    let mut cmd = Command::new(tool);
    if let Some(sub) = subcommand {
        cmd.arg(sub);
    }
    for arg in args {
        cmd.arg(arg);
    }
    for file in files {
        cmd.arg(file_operand(file).as_os_str());
    }
    let output = run_command(ctx, &cmd)?;
    check_command_output(&output, tool)
}

/// `file` as a command-line operand no tool can take for an option. A file
/// at the project root whose name starts with `-` (`-rf.md`, `--fix.py`)
/// is passed as `./-rf.md`: given bare, the tool read it as flags, which
/// at best failed the check and at worst changed what the tool did.
pub fn file_operand(file: &Path) -> std::borrow::Cow<'_, Path> {
    if file.as_os_str().as_encoded_bytes().first() == Some(&b'-') {
        std::borrow::Cow::Owned(Path::new(".").join(file))
    } else {
        std::borrow::Cow::Borrowed(file)
    }
}

/// Single-invocation batch execution for external-tool checkers. The tool
/// runs once over all files, so its exit status necessarily applies to the
/// whole chunk.
pub fn execute_checker_batch<F>(
    ctx: &Invocation<'_>,
    products: &[&Product],
    batch_fn: F,
) -> Vec<Result<()>>
where
    F: Fn(&Invocation<'_>, &[&Path]) -> Result<()>,
{
    let input_paths: Vec<&Path> = products.iter().map(|p| p.primary_input()).collect();

    match batch_fn(ctx, &input_paths) {
        Ok(()) => products.iter().map(|_| Ok(())).collect(),
        Err(e) => {
            // `{e:#}`: the whole context chain. `to_string()` keeps only the
            // outermost context and drops the cause (the OS error).
            let err_msg = format!("{e:#}");
            products
                .iter()
                .map(|_| Err(anyhow::anyhow!("{err_msg}")))
                .collect()
        }
    }
}

pub fn execute_generator_batch<F>(
    ctx: &Invocation<'_>,
    products: &[&Product],
    batch_fn: F,
) -> Vec<Result<()>>
where
    F: Fn(&Invocation<'_>, &[(&Path, &Path)]) -> Result<()>,
{
    let pairs: Vec<(&Path, &Path)> = products
        .iter()
        .map(|p| (p.primary_input(), p.primary_output()))
        .collect();

    match batch_fn(ctx, &pairs) {
        Ok(()) => products.iter().map(|_| Ok(())).collect(),
        Err(e) => {
            // `{e:#}`: the whole context chain. `to_string()` keeps only the
            // outermost context and drops the cause (the OS error).
            let err_msg = format!("{e:#}");
            products
                .iter()
                .map(|_| Err(anyhow::anyhow!("{err_msg}")))
                .collect()
        }
    }
}

pub use checker::terms;
pub use generator::tags as tags_cmd;

/// Map from processor name to processor instance. Used throughout the build pipeline.
pub type ProcessorMap = HashMap<String, Box<dyn Processor>>;

/// The type of processor - whether it generates new files, checks existing files,
/// or produces a planned mass of output files.
///
/// # Caching Behavior
///
/// All processor types use the cache to avoid redundant work:
///
/// - **Generators** produce output files (e.g., executables, rendered templates). The cache
///   stores copies of these outputs. On `rsconstruct clean`, output files are deleted but the cache
///   remains intact. On the next `rsconstruct build`, outputs are restored from cache (fast copy/hardlink)
///   instead of being regenerated.
///
/// - **Checkers** validate input files but produce no output files. The cache entry itself
///   serves as a "success marker". On `rsconstruct clean`, there's nothing to delete. On the next
///   `rsconstruct build`, if the cache entry exists and inputs haven't changed, the check is skipped
///   entirely (instant).
///
/// - **`MassGenerators`** plan their outputs in advance, creating one cached product per
///   output file while running the underlying build tool at most once per manifest per build.
///
/// This design ensures that `rsconstruct clean && rsconstruct build` is fast for all types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::EnumIter)]
pub enum ProcessorType {
    /// Generates new output files from input files (e.g., tera, `cc_single_file`).
    /// Products have non-empty `outputs` which are cached and can be restored.
    Generator,
    /// Checks/validates input files without producing output files (e.g., ruff, pylint, shellcheck).
    /// Products have empty `outputs`; the cache entry serves as the success marker.
    Checker,
    /// Many inputs aggregated into (possibly) many output files and/or directories.
    /// Unlike Generator (one product per input file), creates a single product.
    Explicit,
    /// Runs a tool that enumerates its outputs in advance (`predict_command`
    /// prints a manifest). Every predicted file is its own product with its
    /// own inputs and blob cache entry; the tool itself runs at most once per
    /// manifest per build, when any of that manifest's products is dirty.
    MassGenerator,
}

impl ProcessorType {
    /// The type named by a segment of a processor name (`checker` in
    /// `processor.checker.ruff`); `None` for anything that is not a type.
    pub fn parse(s: &str) -> Option<Self> {
        use strum::IntoEnumIterator;
        Self::iter().find(|t| t.as_str() == s)
    }

    /// Returns the string representation
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generator => "generator",
            Self::Checker => "checker",
            Self::Explicit => "explicit",
            Self::MassGenerator => "mass_generator",
        }
    }

    /// Returns a human-readable description of this processor type.
    pub const fn description(self) -> &'static str {
        match self {
            Self::Generator => {
                "Generates output files from input files (1 input -> 1 output per format)"
            }
            Self::Checker => "Validates input files without producing outputs",
            Self::Explicit => {
                "Many inputs aggregated into (possibly) many output files and/or directories"
            }
            Self::MassGenerator => {
                "Runs a tool that enumerates its outputs in advance; one cached product per predicted file"
            }
        }
    }

    /// Whether the type's contract lets one tool invocation take more than
    /// one input: `optional` when it is up to the processor (its plugin's
    /// `supports_batch`, which `processor list` shows), `always` when the
    /// type works that way by construction and no processor can do
    /// otherwise. See `batching` for the one-line contract.
    pub const fn batch(self) -> &'static str {
        match self {
            Self::Generator | Self::Checker => "optional",
            Self::Explicit | Self::MassGenerator => "always",
        }
    }

    /// The batching contract of the type, as `processor types --verbose`
    /// prints it.
    pub const fn batching(self) -> &'static str {
        match self {
            Self::Generator => {
                "A processor that supports it runs once over the inputs that are ready; the others run once per input"
            }
            Self::Checker => {
                "A processor that supports it waits for every file and runs once over all of them; the others run once per file"
            }
            Self::Explicit => "One product and one invocation take every declared input",
            Self::MassGenerator => {
                "The tool runs once per manifest it finds (a Cargo.toml, a linux-module.yaml), and that run writes every product of the manifest"
            }
        }
    }
}

/// Helper namespace for processor boilerplate (`config_json`).
/// No state — description and `processor_type` now live on the plugin metadata.
pub struct ProcessorBase;

impl ProcessorBase {
    pub fn config_json<C: Serialize>(config: &C) -> Option<String> {
        serde_json::to_string(config).ok()
    }
}

/// Trait for processors that can discover products for the build graph.
///
/// Processors come in four types (see [`ProcessorType`]):
/// - **Generators**: Create output files from inputs (must override `clean()`)
/// - **Checkers**: Validate inputs without producing outputs (use default `clean()`)
/// - **Explicit**: One product from declared inputs to declared output files and directories
/// - **Mass generators**: One tool run whose output files are predicted before it runs,
///   each its own product
///
/// The processor type, name, and description live in the plugin
/// registration (`inventory::submit!` of a `ProcessorPlugin`), not on this
/// trait — metadata must be available without instantiating a processor.
///
/// # Implementing a Checker
///
/// Checkers are simpler - just implement the required methods and use defaults for the rest:
///
/// ```ignore
/// impl Processor for MyChecker {
///     fn scan_config(&self) -> &StandardConfig { &self.config.standard }
///     fn execute(&self, ctx: &BuildContext, product: &Product) -> Result<()> {
///         run_mytool(ctx, product.primary_input())
///     }
/// }
/// ```
///
/// # Implementing a Generator
///
/// Generators must also declare outputs in `discover()` and override `clean()`:
///
/// ```ignore
/// impl Processor for MyGenerator {
///     fn scan_config(&self) -> &StandardConfig { &self.config.standard }
///     fn discover(&self, _ctx: &crate::build_context::BuildContext, graph: &mut BuildGraph, file_index: &FileIndex, instance_name: &str) -> Result<()> {
///         graph.add_product(inputs, outputs, instance_name, ...)?;  // non-empty outputs
///     }
///     fn execute(&self, ctx: &BuildContext, product: &Product) -> Result<()> { ... }
///     // `clean` needs no override: the default removes the declared outputs.
/// }
/// ```
///
/// Must be Sync + Send for parallel execution support.
/// How a processor's discovery takes files that other processors generate.
///
/// Discovery routes each newly declared output to the processors whose scan
/// settings accept it (docs/src/internal/output-routing.md). What happens
/// next depends on the processor:
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discovery {
    /// One product per scanned file, built from that file alone (plus
    /// `dep_inputs` and other files read from disk). Such a processor is
    /// handed an index of just the new files its scan settings accept, and
    /// discovers only those. Claiming this for a processor that looks at
    /// the rest of the index — sibling files, a set of files, state captured
    /// from the whole index — would lose products or corrupt that state.
    PerFile,
    /// Anything else: products over sets of files, sibling lookups, state
    /// read from the whole index. Rediscovered over the full index whenever
    /// a round declares new files — exactly what every processor did under
    /// the old fixed-point loop.
    WholeIndex,
}

pub trait Processor: Sync + Send {
    /// Access the standard config fields shared by every processor.
    ///
    /// Required, and the single accessor: there used to be a second,
    /// `standard_config() -> Option<&StandardConfig>`, which every one of
    /// its 27 implementations returned the same `&self.config.standard`
    /// from. The `Option` meant the `discover` default had to `.expect()` —
    /// a required method wearing a default's clothes, which panicked at
    /// runtime for any processor that implemented one accessor but not the
    /// other.
    fn scan_config(&self) -> &crate::config::StandardConfig;

    /// Files every product of this processor reads besides its own input
    /// and the `dep_inputs`/`dep_auto` of `scan_config`: the config files
    /// the processor's own fields name (`config_file`, `profile`,
    /// `rcfile`, `schema`) and whatever those read in turn (a yamllint
    /// `extends`, an `<xs:include>`). The default `discover` adds them to
    /// every product's inputs, so an edit to one re-checks what passed.
    /// A file the user named that does not exist is an error, never a
    /// silent fall back to defaults ([`named_config_file`]); a default
    /// looked up by `dep_auto` is tracked only when it exists.
    fn extra_dep_inputs(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// Discover all products this processor can produce.
    ///
    /// Default: one product per scanned file, with `dep_inputs`/`dep_auto`
    /// from `scan_config` and [`Processor::extra_dep_inputs`] as the
    /// shared inputs. The config hash covers the processor's whole config
    /// ([`Processor::config_json`]), filtered to the checksum fields its
    /// plugin declares: a custom field with `affects_output: true` then
    /// changes every product's cache key, as the `Config changed` notice
    /// (which reads the same JSON) promises. It used to hash the standard
    /// fields only, so editing such a field printed the notice and
    /// restored the stale verdicts anyway.
    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        let cfg = self.scan_config();
        let mut dep_inputs = cfg.dep_inputs.clone();
        dep_inputs.extend(self.extra_dep_inputs()?);
        let json = self.config_json().ok_or_else(|| {
            anyhow::anyhow!("{instance_name}: {}", crate::errors::CONFIG_SERIALIZE)
        })?;
        let config: serde_json::Value = serde_json::from_str(&json)
            .with_context(|| format!("{instance_name}: config JSON is not valid: {json}"))?;
        discover_checker_products(
            graph,
            cfg,
            file_index,
            &dep_inputs,
            &cfg.dep_auto,
            output_config_hash(&config, &crate::config::checksum_fields_of(instance_name)),
            instance_name,
        )
    }

    /// How this processor's discovery takes files other processors generate
    /// (see [`Discovery`]). The default, [`Discovery::WholeIndex`], is
    /// correct for any `discover`; [`Discovery::PerFile`] is an optimization
    /// a processor may claim only when its products depend on nothing in
    /// the index but the file each was made for.
    fn discovery(&self) -> Discovery {
        Discovery::WholeIndex
    }

    /// Discover products for clean operation (outputs only, skip expensive dependency scanning).
    fn discover_for_clean(
        &self,
        ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        self.discover(ctx, graph, file_index, instance_name)
    }

    /// Execute a single product
    fn execute(&self, ctx: &Invocation<'_>, product: &Product) -> Result<()>;

    /// Clean outputs for a product: remove each declared output file and
    /// return how many were removed. A checker declares no outputs, so this
    /// removes nothing for it. Override only to remove more than the
    /// declared files (see `processor.explicit.generic`, which also removes
    /// its output directories).
    fn clean(&self, product: &Product, verbose: bool) -> Result<usize> {
        clean_outputs(product, &product.processor, verbose)
    }

    /// Auto-detect whether this processor is relevant for the current project.
    /// Default: check if scan finds any files.
    fn auto_detect(&self, file_index: &FileIndex) -> bool {
        checker_auto_detect(self.scan_config(), file_index)
    }

    /// Return the names of external tools required by this processor
    fn required_tools(&self) -> Vec<String> {
        Vec::new()
    }

    /// Execute multiple products in one invocation.
    /// Only called when the plugin's `supports_batch` flag is true AND the
    /// user config has `batch = true`.
    fn execute_batch(&self, ctx: &Invocation<'_>, products: &[&Product]) -> Vec<Result<()>> {
        products.iter().map(|p| self.execute(ctx, p)).collect()
    }

    /// The tool run that writes `product`, for a processor whose one run
    /// of its tool writes the outputs of many products (the mass
    /// generators): a key, the same for every product one run writes and
    /// different between runs. None, the default, for a processor that
    /// runs its tool for each product (or batch) on its own.
    ///
    /// A run is one unit of work. The executor dispatches its products
    /// together, once every one of them is ready, and runs the tool at most
    /// once for them through [`execute_run`](Self::execute_run). The run's
    /// products whose inputs did not change keep their cached outputs,
    /// whatever the tool wrote over them.
    fn run_of(&self, _product: &Product) -> Option<String> {
        None
    }

    /// Run the tool once for `products`, all of one run (see
    /// [`run_of`](Self::run_of)): the products of it that need building.
    /// One result per product, in order.
    fn execute_run(&self, ctx: &Invocation<'_>, products: &[&Product]) -> Vec<Result<()>> {
        products.iter().map(|p| self.execute(ctx, p)).collect()
    }

    /// Return the processor's whole configuration as JSON. The default
    /// `discover` hashes it into every product's cache key and the
    /// `config changed` notice diffs it.
    ///
    /// Required, with no default: a default that serialized the standard
    /// fields let a processor with an `affects_output` field of its own
    /// leave that field out of the cache key without anyone noticing.
    /// Hand over the config struct the plugin deserializes
    /// (`ProcessorBase::config_json(&self.config)`), never a part of it.
    fn config_json(&self) -> Option<String>;
}

// ----------------------------------------------------------------------------
// Shared runtime types for data-driven per-processor files.
//
// Most single-file processors don't need their own Processor struct — they
// configure one of these generic runtimes instead and submit a plugin entry.
// Moved here from checker/simple.rs and generator/simple.rs so the
// checker/ and generator/ directories contain ONLY per-processor files.
// ----------------------------------------------------------------------------

/// A value a processor builds from its configuration at most once per
/// build, on the first product that needs it: parsed rules, a profile, a
/// schema, a dictionary.
///
/// A failure to build it is kept as text and handed to every product that
/// asks, so each of them fails with the same configuration error and the
/// work is not repeated per product. Nine processors each carried this as
/// an `OnceLock<Result<T, String>>` field with the same accessor around it.
pub struct BuiltOnce<T>(std::sync::OnceLock<Result<T, String>>);

impl<T> BuiltOnce<T> {
    pub const fn new() -> Self {
        Self(std::sync::OnceLock::new())
    }

    /// The value, built with `build` if this is the first call.
    pub fn get(&self, build: impl FnOnce() -> Result<T>) -> Result<&T> {
        match self.0.get_or_init(|| build().map_err(|e| format!("{e:#}"))) {
            Ok(value) => Ok(value),
            Err(e) => anyhow::bail!("{e}"),
        }
    }
}

/// What a checker that runs in this process, one file at a time, has to
/// say for itself: its config and how it checks a file. [`BuiltinChecker`]
/// makes a [`Processor`] of it.
pub trait FileCheck: Send + Sync {
    /// The config struct the plugin deserializes. All of it is serialized
    /// for config-change detection, so a field of the checker's own cannot
    /// be left out of the cache key.
    type Config: Serialize;

    fn config(&self) -> &Self::Config;

    /// The standard fields inside [`config`](Self::config).
    fn standard(&self) -> &crate::config::StandardConfig;

    /// See [`Processor::extra_dep_inputs`].
    fn extra_dep_inputs(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// Check one file: `Ok` when it passes, the findings as the error when
    /// it does not.
    fn check(&self, file: &Path) -> Result<()>;
}

/// The processor around a [`FileCheck`]: one product per scanned file (the
/// default `discover`, taken per file), no external tool, and no batch —
/// checking in-process has no start-up cost for a batch to share, and
/// separate products are checked in parallel.
///
/// The third `Simple*` runtime, next to [`SimpleChecker`] and
/// [`SimpleGenerator`] for external tools: seventeen builtin checkers each
/// wrote out this same `Processor` impl.
pub struct BuiltinChecker<C>(pub C);

impl<C: FileCheck> Processor for BuiltinChecker<C> {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        self.0.standard()
    }

    fn config_json(&self) -> Option<String> {
        ProcessorBase::config_json(self.0.config())
    }

    fn extra_dep_inputs(&self) -> Result<Vec<String>> {
        self.0.extra_dep_inputs()
    }

    fn discovery(&self) -> Discovery {
        Discovery::PerFile
    }

    fn execute(&self, _ctx: &Invocation<'_>, product: &Product) -> Result<()> {
        self.0.check(product.primary_input())
    }
}

/// A simple checker processor driven entirely by data.
/// Each trivial checker file (ruff.rs, pylint.rs, etc.) registers an instance
/// of this struct with its own `SimpleCheckerParams`.
pub struct SimpleChecker {
    config: CheckerConfig,
    params: SimpleCheckerParams,
}

impl SimpleChecker {
    pub const fn new(config: CheckerConfig, params: SimpleCheckerParams) -> Self {
        Self { config, params }
    }

    fn check_files(&self, ctx: &Invocation<'_>, files: &[&Path]) -> Result<()> {
        let tool = self
            .config
            .standard
            .require_command(self.params.description)?;
        if self.params.prepend_args.is_empty() {
            run_checker(
                ctx,
                tool,
                self.params.subcommand,
                &self.config.standard.args,
                files,
                ctx.max_arg_len(),
            )
        } else {
            let mut combined_args: Vec<String> = self
                .params
                .prepend_args
                .iter()
                .map(std::string::ToString::to_string)
                .collect();
            combined_args.extend_from_slice(&self.config.standard.args);
            run_checker(
                ctx,
                tool,
                self.params.subcommand,
                &combined_args,
                files,
                ctx.max_arg_len(),
            )
        }
    }
}

impl Processor for SimpleChecker {
    fn scan_config(&self) -> &StandardConfig {
        &self.config.standard
    }

    fn config_json(&self) -> Option<String> {
        crate::processor::ProcessorBase::config_json(&self.config)
    }

    fn auto_detect(&self, file_index: &FileIndex) -> bool {
        !file_index.scan(&self.config.standard, true).is_empty()
    }

    fn required_tools(&self) -> Vec<String> {
        let mut tools = vec![self.config.standard.command.clone()];
        for t in self.params.extra_tools {
            tools.push(t.name());
        }
        with_declared_tools(tools, &self.config.standard)
    }

    /// One product per scanned file (`discover_checker_products`).
    fn discovery(&self) -> Discovery {
        Discovery::PerFile
    }

    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        discover_checker_products(
            graph,
            &self.config.standard,
            file_index,
            &self.config.standard.dep_inputs,
            &self.config.standard.dep_auto,
            output_config_hash(
                &self.config,
                <crate::config::CheckerConfig as crate::config::KnownFields>::checksum_fields(),
            ),
            instance_name,
        )
    }

    fn execute(&self, ctx: &Invocation<'_>, product: &Product) -> Result<()> {
        self.check_files(ctx, &[product.primary_input()])
    }

    fn execute_batch(&self, ctx: &Invocation<'_>, products: &[&Product]) -> Vec<Result<()>> {
        execute_checker_batch(ctx, products, |ctx, files| self.check_files(ctx, files))
    }
}

/// How a simple generator discovers its products.
#[derive(Copy, Clone)]
pub enum DiscoverMode {
    /// Discover one product per source x format (uses config.formats).
    MultiFormat,
    /// Discover one product per source file with a fixed output extension.
    SingleFormat(&'static str),
    /// Like `SingleFormat`, for a tool that always writes more than one
    /// file per source: the product's outputs are the first extension's
    /// file (its primary output), then one file per companion extension.
    SingleFormatWithCompanions(&'static str, &'static [&'static str]),
}

/// Parameters for a [`SimpleGenerator`]. Each trivial generator file
/// (mermaid.rs, pandoc.rs, etc.) configures one and registers it via the
/// processor registry.
/// Parameters for a [`SimpleGenerator`] over config type `C`.
///
/// `execute_fn` receives the whole `&C`, not just its `StandardConfig`, which
/// is what lets a generator with extra config fields (pandoc's `pdf_engine`,
/// say) use `SimpleGenerator` instead of hand-rolling the whole trait.
/// `extra_tools_fn` covers the other reason generators used to be hand-rolled:
/// a required tool named by a config field rather than a constant.
/// `source_filter` covers a third: a scanned file that must not become a
/// product for a reason the scan fields cannot express (isass's `_partial.scss`).
pub struct SimpleGeneratorParams<C> {
    pub extra_tools: &'static [&'static str],
    /// Additional required tools derived from the config (e.g. pandoc's
    /// `pdf_engine`). `None` means the static `extra_tools` are the whole set.
    pub extra_tools_fn: Option<fn(&C) -> Vec<String>>,
    /// Keep only the scanned sources this returns `true` for; `None` keeps
    /// every scanned source. Runs after the `src_*` scan fields, per file.
    pub source_filter: Option<fn(&C, &Path) -> bool>,
    pub discover_mode: DiscoverMode,
    pub execute_fn: fn(&Invocation<'_>, &C, &Product) -> Result<()>,
    pub is_builtin: bool,
}

// Manual Copy/Clone: `#[derive]` would demand `C: Copy`/`C: Clone`, but every
// field here is a fn pointer or plain data — the config type is only named in
// their signatures, never stored.
impl<C> Clone for SimpleGeneratorParams<C> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<C> Copy for SimpleGeneratorParams<C> {}

/// Data-driven generator processor. Replaces identical boilerplate across
/// generators with standard discover logic.
///
/// Generic over the config type so a generator needing one extra field does
/// not have to reimplement `Processor`. `C: AsRef<StandardConfig>` supplies
/// the scan/discover half; `KnownFields` supplies the checksum allowlist.
pub struct SimpleGenerator<C> {
    config: C,
    params: SimpleGeneratorParams<C>,
}

impl<C> SimpleGenerator<C> {
    pub const fn new(config: C, params: SimpleGeneratorParams<C>) -> Self {
        Self { config, params }
    }
}

impl<C> Processor for SimpleGenerator<C>
where
    C: AsRef<StandardConfig> + serde::Serialize + Send + Sync,
{
    fn scan_config(&self) -> &StandardConfig {
        self.config.as_ref()
    }

    fn config_json(&self) -> Option<String> {
        ProcessorBase::config_json(&self.config)
    }

    fn required_tools(&self) -> Vec<String> {
        let mut tools = if self.params.is_builtin {
            Vec::new()
        } else {
            vec![self.config.as_ref().command.clone()]
        };
        for t in self.params.extra_tools {
            tools.push(t.to_string());
        }
        if let Some(f) = self.params.extra_tools_fn {
            tools.extend(f(&self.config));
        }
        with_declared_tools(tools, self.config.as_ref())
    }

    /// One product per scanned file and format (`discover_multi_format`).
    fn discovery(&self) -> Discovery {
        Discovery::PerFile
    }

    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        let scan = self.config.as_ref();
        let params = generator::DiscoverParams {
            scan,
            dep_inputs: &scan.dep_inputs,
            config: &self.config,
            output_dir: &scan.output_dir,
            processor_name: instance_name,
            checksum_fields: crate::config::checksum_fields_of(instance_name),
            source_filter: self.params.source_filter,
        };
        match &self.params.discover_mode {
            DiscoverMode::MultiFormat => {
                generator::discover_multi_format(graph, file_index, &params, &scan.formats)
            }
            DiscoverMode::SingleFormat(ext) => {
                generator::discover_single_format(graph, file_index, &params, ext, &[])
            }
            DiscoverMode::SingleFormatWithCompanions(ext, companions) => {
                generator::discover_single_format(graph, file_index, &params, ext, companions)
            }
        }
    }

    fn execute(&self, ctx: &Invocation<'_>, product: &Product) -> Result<()> {
        (self.params.execute_fn)(ctx, &self.config, product)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_operand_shields_names_that_look_like_options() {
        assert_eq!(file_operand(Path::new("-rf.md")), Path::new("./-rf.md"));
        assert_eq!(
            file_operand(Path::new("docs/-x.md")),
            Path::new("docs/-x.md")
        );
        assert_eq!(file_operand(Path::new("a.md")), Path::new("a.md"));
    }
    use crate::builder::create_all_default_processors;

    /// One product, reduced to what discovery decided about it.
    fn product_signature(product: &Product) -> String {
        format!(
            "{} | {:?} -> {:?} | {:?} | {}",
            product.processor,
            product.inputs,
            product.outputs,
            product.variant,
            product.descriptor_key("fixed-checksum"),
        )
    }

    /// Every product `processor` discovers over an index of `files`, as
    /// (primary input, signature) pairs.
    fn discovered(
        processor: &dyn Processor,
        files: &[PathBuf],
        name: &str,
    ) -> Vec<(PathBuf, String)> {
        let mut graph = BuildGraph::new();
        processor
            .discover(
                &crate::build_context::BuildContext::new(),
                &mut graph,
                &FileIndex::from_paths(files.to_vec()),
                name,
            )
            .unwrap_or_else(|e| panic!("{name}: discover failed: {e:#}"));
        let mut found: Vec<(PathBuf, String)> = graph
            .products()
            .iter()
            .map(|p| (p.primary_input().to_path_buf(), product_signature(p)))
            .collect();
        found.sort();
        found
    }

    /// The processor `pname` scanning the fixture directory `fixture`,
    /// configured so it discovers something:
    /// - `src_extensions = [".txt"]` when it has no default extensions
    ///   (generic generator, script: they scan nothing until told what);
    /// - `command = "true"` when it has no default command (a generic
    ///   generator or script with no command discovers nothing);
    /// - `checker.terms` gets an existing (empty) term directory, without
    ///   which its discovery stops early.
    fn fixture_processor(
        pname: &str,
        fixture: &std::path::Path,
        scratch: &std::path::Path,
    ) -> Box<dyn Processor> {
        let create = |table: &toml::map::Map<String, toml::Value>| {
            crate::builder::create_processor_for_instance(pname, &toml::Value::Table(table.clone()))
        };
        let mut table = toml::map::Map::new();
        table.insert(
            "src_dirs".into(),
            toml::Value::from(vec![fixture.display().to_string()]),
        );
        if pname == "processor.checker.terms" {
            table.insert(
                "dir_terms_unambiguous".into(),
                toml::Value::from(scratch.display().to_string()),
            );
        }
        let plain = create(&table)
            .unwrap_or_else(|e| panic!("{pname}: {e:#}"))
            .unwrap();
        if plain.scan_config().src_extensions().is_empty() {
            table.insert("src_extensions".into(), toml::Value::from(vec![".txt"]));
        }
        if plain.scan_config().command.is_empty() {
            let mut with_command = table.clone();
            with_command.insert("command".into(), toml::Value::from("true"));
            if let Ok(Some(processor)) = create(&with_command) {
                return processor;
            }
        }
        create(&table)
            .unwrap_or_else(|e| panic!("{pname}: {e:#}"))
            .unwrap()
    }

    /// The contract a processor signs by returning `Discovery::PerFile`:
    /// discovering over part of the index finds exactly the products the
    /// full index finds for that part. Discovery relies on it — in rounds
    /// after the first, a `PerFile` processor is handed only the newly
    /// generated files — so a processor whose `discover` starts looking at
    /// other files in the index (siblings, a whole set) must fail here
    /// rather than silently lose products.
    ///
    /// It compares products only. State a `discover` stores from the index
    /// for later use — `generator.tera` records every includable template —
    /// is invisible here; such a processor must not be marked `PerFile` in
    /// the first place (see `Discovery::PerFile`).
    ///
    /// Every registered `PerFile` processor is configured to scan a fixture
    /// directory holding three files per accepted extension at different
    /// depths, plus one file nothing accepts. Its products from the full
    /// index, restricted to those whose primary input is in a half-subset,
    /// must equal its products from the subset alone. The fixture is also
    /// written to disk (in a temporary directory, by absolute path), since
    /// some processors read the file during discovery — `mass_generator.cc` and
    /// `mass_generator.linux_module` parse their YAML manifests. That is allowed:
    /// both index views see the same disk.
    #[test]
    fn per_file_discovery_over_a_subset_matches_the_full_index() {
        let processors = create_all_default_processors().unwrap();
        let mut names: Vec<&String> = processors
            .iter()
            .filter(|(_, p)| p.discovery() == Discovery::PerFile)
            .map(|(name, _)| name)
            .collect();
        names.sort();

        let scratch = tempfile::TempDir::new().unwrap();
        let mut exercised: Vec<&str> = Vec::new();
        let mut idle: Vec<&str> = Vec::new();
        for (i, name) in names.into_iter().enumerate() {
            let fixture = scratch.path().join(format!("p{i}"));
            let processor = fixture_processor(name, &fixture, scratch.path());
            // The smallest file each processor's discovery can parse.
            let content = match name.as_str() {
                "processor.mass_generator.cc" => "programs:\n  - name: a\n    sources: [a.c]\n",
                "processor.mass_generator.linux_module" => {
                    "modules:\n  - name: a\n    sources: [a.c]\n"
                }
                _ => "",
            };
            let mut full: Vec<PathBuf> = vec![fixture.join("unrelated.zzz-none")];
            // Stems are unique per extension: `one.scss` and `one.sass` would
            // both map to `one.css`, an output conflict of the fixture's own
            // making.
            for (n, ext) in processor.scan_config().src_extensions().iter().enumerate() {
                for (dir, stem) in [("", "one"), ("sub", "two"), ("sub/deep", "three")] {
                    let file = if ext.starts_with('.') {
                        format!("{stem}{n}{ext}")
                    } else {
                        ext.clone()
                    };
                    full.push(fixture.join(dir).join(file));
                }
            }
            full.sort();
            full.dedup();
            for path in &full {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
            let subset: Vec<PathBuf> = full.iter().step_by(2).cloned().collect();

            let from_full = discovered(processor.as_ref(), &full, name);
            let from_subset = discovered(processor.as_ref(), &subset, name);
            let expected: Vec<&String> = from_full
                .iter()
                .filter(|(primary, _)| subset.contains(primary))
                .map(|(_, signature)| signature)
                .collect();
            let actual: Vec<&String> = from_subset.iter().map(|(_, signature)| signature).collect();
            assert_eq!(
                actual, expected,
                "{name} is marked Discovery::PerFile, but discovering over part of the \
                 index does not give the full index's products for that part"
            );
            if actual.is_empty() {
                idle.push(name);
            } else {
                exercised.push(name);
            }
        }
        assert_eq!(
            idle,
            Vec::<&str>::new(),
            "these PerFile processors produced no products from the fixture, so the \
             comparison checked nothing for them — extend `fixture_processor` until \
             they discover something ({} others were checked)",
            exercised.len()
        );
    }

    /// User-declared tools follow the built-in ones, and a name in both
    /// lists (or twice in one) appears once, at its first position.
    #[test]
    fn with_declared_tools_appends_and_dedups() {
        let standard = StandardConfig {
            required_tools: vec!["pandoc".into(), "make".into(), "pandoc".into()],
            ..StandardConfig::default()
        };
        assert_eq!(
            super::with_declared_tools(vec!["make".into(), "ruby".into()], &standard),
            vec!["make", "ruby", "pandoc"]
        );
    }

    /// Verify that every tool declared by any processor's `required_tools()` has
    /// an entry in the tool registry (install command + runtime category).
    /// This prevents silent gaps like the missing `ar` tool.
    #[test]
    fn all_required_tools_have_registry_entries() {
        let processors = create_all_default_processors().unwrap();
        for (proc_name, proc) in &processors {
            for tool in proc.required_tools() {
                if tool.is_empty() {
                    continue;
                }
                assert!(
                    crate::tools::tool_install_command(&tool).is_some(),
                    "Processor '{proc_name}' requires tool '{tool}' which has no install command in TOOLS"
                );
                assert!(
                    crate::tools::tool_runtime(&tool).is_some(),
                    "Processor '{proc_name}' requires tool '{tool}' which has no runtime category in TOOLS"
                );
            }
        }
    }

    /// `SimpleGenerator` declares `is_builtin` twice — once in
    /// `SimpleGeneratorParams` (where it makes `required_tools()` drop
    /// `config.command`) and once in the plugin registration (where it
    /// drives `processor list`). Nothing linked them, so flipping one alone
    /// left a processor listed as builtin while still demanding a binary, or
    /// the reverse.
    ///
    /// The two are reconciled here through observable behavior: for a
    /// `SimpleGenerator` the params flag is the *only* thing that decides
    /// whether the default `command` appears in `required_tools()`, so
    /// comparing that against the registry flag pins them together.
    ///
    /// Scoped to `SimpleGenerator` deliberately. Hand-written processors have
    /// legitimate reasons to be builtin yet name tools (tera renders
    /// in-process but its template functions can shell out to `git`), and
    /// non-builtin ones may run something other than their configured command
    /// (clippy runs `cargo`).
    #[test]
    fn simple_generator_is_builtin_declarations_agree() {
        // Each entry: (processor name, the params flag it was constructed
        // with). Kept next to the assertion rather than derived, because
        // SimpleGenerator does not know its own name at runtime — which is
        // the root cause of the duplication in the first place.
        let simple_generators: &[(&str, bool)] = &[
            ("processor.generator.yaml2json", true),
            ("processor.generator.imarkdown2html", true),
            ("processor.generator.isass", true),
            ("processor.generator.markdown2html", false),
            ("processor.generator.sass", false),
            ("processor.generator.a2x", false),
            ("processor.generator.chromium", false),
            ("processor.generator.protobuf", false),
            ("processor.generator.objdump", false),
            ("processor.generator.mermaid", false),
            ("processor.generator.libreoffice", false),
            ("processor.generator.pandoc", false),
        ];

        // Completeness: the list above is a hand-maintained copy, and it
        // silently skipped pandoc once. Pin it against the actual number of
        // SimpleGeneratorParams construction sites in the generators tree
        // (source-scanning at test time, same technique as the bare-println
        // scanner) so a new SimpleGenerator that skips this list fails here.
        let mut param_sites = 0;
        for entry in std::fs::read_dir("src/processor/generator").unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "rs") {
                let src = std::fs::read_to_string(&path).unwrap();
                param_sites += src.matches("SimpleGeneratorParams {").count();
            }
        }
        assert_eq!(
            simple_generators.len(),
            param_sites,
            "SimpleGenerator construction sites and this list disagree — a \
             new SimpleGenerator must be added here so its is_builtin \
             declarations stay pinned"
        );

        for (name, params_builtin) in simple_generators {
            let registry_builtin = crate::registries::is_builtin(name);
            assert_eq!(
                *params_builtin, registry_builtin,
                "Processor '{name}': SimpleGeneratorParams says is_builtin={params_builtin} \
                 but the plugin registration says is_builtin={registry_builtin}. These are \
                 two hand-maintained copies of one fact; update both.",
            );
        }
    }

    /// Chunks must respect the limit, and their concatenation must be
    /// exactly the input — no file dropped, none duplicated.
    #[test]
    fn checker_chunks_respect_limit_and_cover_all_files() {
        let bufs: Vec<PathBuf> = (0..6).map(|i| PathBuf::from(format!("fil{i}"))).collect();
        let files: Vec<&Path> = bufs.iter().map(PathBuf::as_path).collect();
        // base 10 + two files of cost 5 each = 20 exactly; a third would overflow.
        let ranges = checker_chunk_ranges(10, &files, 20);

        assert_eq!(ranges, vec![(0, 2), (2, 4), (4, 6)]);
        for &(start, end) in &ranges {
            let cost: usize = 10
                + files[start..end]
                    .iter()
                    .map(|f| f.as_os_str().len() + 1)
                    .sum::<usize>();
            assert!(cost <= 20, "chunk {start}..{end} costs {cost}");
        }
    }

    /// A single path longer than the limit must still get its own
    /// (over-limit) chunk — the alternative is an infinite loop.
    #[test]
    fn checker_chunks_oversized_path_still_makes_progress() {
        let long = PathBuf::from("x".repeat(50));
        let small = PathBuf::from("ok");
        let files: Vec<&Path> = vec![long.as_path(), small.as_path()];
        let ranges = checker_chunk_ranges(5, &files, 20);
        assert_eq!(
            ranges,
            vec![(0, 1), (1, 2)],
            "oversized path alone, then the rest"
        );
    }

    /// Every chunk re-pays the base command length — with a base that
    /// nearly fills the limit, each chunk holds exactly one file.
    #[test]
    fn checker_chunks_repay_base_len_per_chunk() {
        let bufs: Vec<PathBuf> = (0..4).map(|i| PathBuf::from(format!("{i}"))).collect();
        let files: Vec<&Path> = bufs.iter().map(PathBuf::as_path).collect();
        // base 18 + one file of cost 2 = 20; a second file would need 22.
        let ranges = checker_chunk_ranges(18, &files, 20);
        assert_eq!(
            ranges.len(),
            files.len(),
            "base_len must be budgeted in every chunk, not only the first"
        );
    }

    /// External-tool batches have one exit status for the whole chunk, so a
    /// failure must fan out to every product in it — and a success must not.
    #[test]
    fn checker_batch_failure_fans_out_to_all_products() {
        let build = crate::build_context::BuildContext::new();
        let ctx = Invocation::outside(&build);
        let mut g = crate::graph::BuildGraph::new();
        for name in ["a.py", "b.py", "c.py"] {
            g.add_product(vec![PathBuf::from(name)], vec![], "check", None)
                .unwrap();
        }
        let products: Vec<&crate::graph::Product> = g.products().iter().collect();

        let failed = execute_checker_batch(&ctx, &products, |_, files| {
            assert_eq!(files.len(), 3, "tool must see the whole chunk");
            anyhow::bail!("tool reported problems")
        });
        assert_eq!(failed.len(), 3);
        for r in &failed {
            let msg = r.as_ref().unwrap_err().to_string();
            assert!(msg.contains("tool reported problems"), "got: {msg}");
        }

        let passed = execute_checker_batch(&ctx, &products, |_, _| Ok(()));
        assert!(passed.iter().all(Result::is_ok));
    }

    /// `run_command_with_stdin` must survive a child that writes far more
    /// than a pipe buffer's worth of output while we are still feeding it.
    ///
    /// This is the deadlock the hand-rolled aspell spawn worked around with
    /// a writer thread: feeding all of stdin before draining stdout wedges
    /// as soon as the child fills its output pipe. 1 MB is well past the
    /// typical 64 KB pipe buffer in both directions.
    #[test]
    fn stdin_and_output_are_pumped_concurrently() {
        crate::runtime_flags::init_for_test();
        let build = crate::build_context::BuildContext::new();
        let ctx = Invocation::outside(&build);
        let payload = "x".repeat(1024 * 1024);

        let mut cmd = Command::new("cat");
        let output = run_command_with_stdin(&ctx, &cmd, payload.as_bytes()).unwrap();
        assert!(output.status.success());
        assert_eq!(
            output.stdout.len(),
            payload.len(),
            "cat must echo every byte we wrote"
        );

        // A child that ignores stdin entirely must not hang or error: it
        // closes the pipe early (EPIPE on our side), which is normal.
        cmd = Command::new("true");
        let output = run_command_with_stdin(&ctx, &cmd, payload.as_bytes()).unwrap();
        assert!(output.status.success());
    }

    /// A stdin write failure is reported only when the child also failed —
    /// where truncated input is a plausible cause. A successful child that
    /// simply stopped reading is not an error.
    #[test]
    fn failing_child_that_ignored_stdin_reports_its_own_failure() {
        crate::runtime_flags::init_for_test();
        let build = crate::build_context::BuildContext::new();
        let ctx = Invocation::outside(&build);
        let payload = "y".repeat(1024 * 1024);

        let cmd = Command::new("false");
        let result = run_command_with_stdin(&ctx, &cmd, payload.as_bytes());
        // Either an Err (stdin write surfaced) or a non-zero exit is
        // acceptable; a hang or a spurious Ok(success) is not.
        if let Ok(output) = result {
            assert!(!output.status.success());
        }
    }

    /// `dep_inputs` and `dep_auto` merge into one deduplicated list: a
    /// `dep_auto` file that exists is an input, one that does not is
    /// skipped (the config load already rejected a user-listed missing
    /// one), and a file named by both is one input.
    #[test]
    fn resolve_dep_inputs_merges_dep_auto_that_exists() {
        let dir = tempfile::tempdir().unwrap();
        let present = dir.path().join("present.toml");
        let listed = dir.path().join("listed.toml");
        std::fs::write(&present, "a = 1\n").unwrap();
        std::fs::write(&listed, "b = 2\n").unwrap();
        let present_s = present.display().to_string();
        let listed_s = listed.display().to_string();
        let missing_s = dir.path().join("missing.toml").display().to_string();

        let resolved = resolve_dep_inputs(
            std::slice::from_ref(&listed_s),
            &[present_s, missing_s, listed_s.clone()],
        )
        .unwrap();
        assert_eq!(resolved, vec![listed, present]);
    }

    /// A directory-anchored product (make, clippy) carries the `dep_auto`
    /// files of its stanza as inputs, like every other product shape; it
    /// used to resolve `dep_inputs` alone, so an edit to a `dep_auto` file
    /// never re-ran the anchor.
    #[test]
    fn directory_products_carry_dep_auto_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let auto = dir.path().join("shared.mk");
        std::fs::write(&auto, "CFLAGS=-O2\n").unwrap();
        let fixture = dir.path().join("proj");
        std::fs::create_dir_all(&fixture).unwrap();
        let makefile = fixture.join("Makefile");
        std::fs::write(&makefile, "all:\n").unwrap();

        let mut scan = StandardConfig {
            src_dirs: Some(vec![fixture.display().to_string()]),
            src_extensions: Some(vec!["Makefile".into()]),
            src_exclude_dirs: Some(Vec::new()),
            src_exclude_files: Some(Vec::new()),
            src_exclude_paths: Some(Vec::new()),
            src_files: Some(Vec::new()),
            ..StandardConfig::default()
        };
        scan.dep_auto = vec![auto.display().to_string()];
        let file_index = FileIndex::from_paths(vec![makefile]);
        let mut graph = BuildGraph::new();
        discover_directory_products(
            &mut graph,
            DirectoryProductOpts {
                scan: &scan,
                file_index: &file_index,
                dep_inputs: &scan.dep_inputs,
                cfg_hash: &scan,
                checksum_fields: Vec::new(),
                siblings: &SiblingFilter {
                    extensions: &["Makefile"],
                    excludes: &[],
                },
                processor_name: "processor.checker.make",
                beyond: None,
            },
        )
        .unwrap();

        let products = graph.products();
        assert_eq!(products.len(), 1, "one product per anchor");
        assert!(
            products[0].inputs.contains(&auto),
            "the dep_auto file must be an input: {:?}",
            products[0].inputs
        );
    }
}
