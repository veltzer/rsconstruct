use super::Builder;
use crate::cli::DisplayOptions;
use crate::color;
use crate::executor::{Executor, ExecutorOptions, RunFlags};
use anyhow::{Context, Result, bail};
use std::collections::HashSet;
use std::fmt::Write;
use std::fs;
use std::path::PathBuf;

/// Every directory a clean may leave empty: the parent of each output file
/// and of each output directory (which becomes a candidate once the
/// directory itself is removed).
fn output_parent_dirs(graph: &crate::graph::BuildGraph) -> HashSet<PathBuf> {
    let mut dirs: HashSet<PathBuf> = HashSet::new();
    for product in graph.products() {
        let outputs = product.outputs.iter().map(PathBuf::as_path);
        let output_dirs = product.output_dirs.iter().map(|dir| dir.as_path());
        for path in outputs.chain(output_dirs) {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                dirs.insert(parent.to_path_buf());
            }
        }
    }
    dirs
}

impl Builder {
    /// The executor settings for a clean: nothing runs, so one thread and
    /// no batching, retry or sandbox.
    fn clean_executor_options(&self) -> ExecutorOptions {
        ExecutorOptions {
            parallel: 1,
            classify_parallel: 1,
            verbose: false,
            display_opts: DisplayOptions::minimal(),
            batch_size: None,
            explain: false,
            retry: 0,
            run: RunFlags {
                force: false,
                keep_going: false,
                timings: false,
            },
            worker_stack_bytes: self.config.build.worker_stack_mib * 1024 * 1024,
            // Cleaning executes no product.
            builtin_setup: crate::sandbox::BuiltinSetup::default(),
            sandbox_builtin_children: 0,
        }
    }

    /// Clean build artifacts using the dependency graph.
    /// If `processor_filter` is `Some`, only clean outputs from the selected
    /// processors; the selectors are the ones `build -p` takes (names with or
    /// without the `processor.` prefix, instances, `@type`, `@tool`, `@short`).
    /// When `sweep_empty_dirs` is true (default), directories left empty after
    /// per-product cleanup are removed bottom-up.
    pub fn clean(
        &self,
        ctx: &crate::build_context::BuildContext,
        verbose: bool,
        processor_filter: Option<&[String]>,
        sweep_empty_dirs: bool,
    ) -> Result<()> {
        // Create processors and build graph (fast path: skip dependency scanning)
        let processors = self.create_processors()?;
        let allowed = super::build::resolve_processor_filter(processor_filter, None, &processors)?;
        if let Some(names) = &allowed {
            crate::output::info(&color::bold(&format!(
                "Cleaning outputs for: {}",
                names.join(", ")
            )));
        } else {
            crate::output::info(&color::bold("Cleaning build artifacts..."));
        }
        let mut graph = self.build_graph_for_clean_with_processors(ctx, &processors)?;

        // Filter the graph to only include products from the selected processors
        if let Some(names) = &allowed {
            let filter_set: HashSet<&str> = names.iter().map(std::string::String::as_str).collect();
            graph.retain_products(|p| filter_set.contains(p.processor.as_str()));
        }

        let candidate_dirs = output_parent_dirs(&graph);

        let policy = crate::executor::IncrementalPolicy;
        let executor = Executor::new(&processors, ctx, &policy, self.clean_executor_options());
        let stats = executor.clean(&graph, verbose)?;

        // Walk every candidate directory bottom-up: try fs::remove_dir (only
        // succeeds if empty), then climb to the parent and try again. Stops at
        // the project root. Try-and-ignore avoids the TOCTOU race where another
        // process populates the dir between an emptiness check and the removal.
        let dirs_removed = if sweep_empty_dirs {
            remove_empty_ancestors(&candidate_dirs, verbose)
        } else {
            0
        };

        // Print summary
        let total_files: usize = stats.values().sum();
        let by_processor: std::collections::BTreeMap<&String, &usize> = stats.iter().collect();
        crate::output::document(&serde_json::json!({
            "processors": by_processor,
            "files": total_files,
            "empty_dirs": dirs_removed,
        }));
        if total_files == 0 && dirs_removed == 0 {
            crate::output::info(&color::dim("Clean summary: nothing to clean"));
        } else {
            crate::output::info(&color::bold("Clean summary:"));
            let sorted_stats: std::collections::BTreeMap<_, _> = stats.iter().collect();
            for (proc, count) in &sorted_stats {
                crate::output::info(&format!("  {proc}: {count} file(s)"));
            }
            if dirs_removed > 0 {
                crate::output::info(&format!("  {dirs_removed} empty dir(s) removed"));
            }
            crate::output::info(&color::green(&format!(
                "Total: {total_files} file(s) removed",
            )));
        }
        Ok(())
    }

    /// `clean all -p`: remove everything of the selected processors, output
    /// files and cache entries both, so the next build runs their products
    /// again instead of restoring them. `selectors` is the `build -p`
    /// language and must select at least one processor (without `-p`,
    /// `clean all` is `distclean`). With `dry_run`, print what would go and
    /// remove nothing.
    ///
    /// The cache entry removed is the one for each product's current inputs
    /// (the key the next build would look up); entries for earlier inputs are
    /// `cache remove-stale`'s business, and the blobs are `cache trim`'s. A
    /// remote cache, when pull is on, may still satisfy the next build.
    pub fn clean_all_of(
        &self,
        ctx: &crate::build_context::BuildContext,
        verbose: bool,
        selectors: &[String],
        dry_run: bool,
        sweep_empty_dirs: bool,
    ) -> Result<()> {
        let processors = self.create_processors()?;
        let allowed = super::build::resolve_processor_filter(Some(selectors), None, &processors)?
            .unwrap_or_default();
        if allowed.is_empty() {
            bail!("clean all -p selected no processor");
        }
        crate::output::info(&color::bold(&format!(
            "{} everything of: {}",
            if dry_run { "Would clean" } else { "Cleaning" },
            allowed.join(", ")
        )));

        // The full graph, dependencies included: the cache key of a product
        // mixes in its input checksums, and generated inputs are only known
        // once dependencies are resolved.
        let mut graph = self.build_graph_with_processors(ctx, &processors)?;
        let filter_set: HashSet<&str> = allowed.iter().map(String::as_str).collect();
        require_known_cache_keys(&graph, &filter_set)?;
        graph.retain_products(|p| filter_set.contains(p.processor.as_str()));

        let mut cache_keys: Vec<(String, String)> = Vec::new();
        for product in graph.products() {
            let input_checksum = crate::checksum::combined_input_checksum(ctx, &product.inputs)?;
            cache_keys.push((
                product.processor.clone(),
                product.descriptor_key(&input_checksum),
            ));
        }

        if dry_run {
            self.report_clean_all_dry_run(&graph, &cache_keys, verbose);
            return Ok(());
        }

        let candidate_dirs = output_parent_dirs(&graph);
        let policy = crate::executor::IncrementalPolicy;
        let executor = Executor::new(&processors, ctx, &policy, self.clean_executor_options());
        let stats = executor.clean(&graph, verbose)?;

        let mut entries: std::collections::BTreeMap<&str, usize> =
            std::collections::BTreeMap::new();
        for (processor, key) in &cache_keys {
            if self.object_store.remove_descriptor(key)? {
                *entries.entry(processor.as_str()).or_default() += 1;
            }
        }

        let dirs_removed = if sweep_empty_dirs {
            remove_empty_ancestors(&candidate_dirs, verbose)
        } else {
            0
        };

        let total_files: usize = stats.values().sum();
        let total_entries: usize = entries.values().sum();
        let by_processor: std::collections::BTreeMap<&str, serde_json::Value> = allowed
            .iter()
            .map(|name| {
                (
                    name.as_str(),
                    serde_json::json!({
                        "files": stats.get(name).copied().unwrap_or(0),
                        "cache_entries": entries.get(name.as_str()).copied().unwrap_or(0),
                    }),
                )
            })
            .collect();
        crate::output::document(&serde_json::json!({
            "dry_run": false,
            "processors": by_processor,
            "files": total_files,
            "cache_entries": total_entries,
            "empty_dirs": dirs_removed,
        }));
        if total_files == 0 && total_entries == 0 && dirs_removed == 0 {
            crate::output::info(&color::dim("Clean summary: nothing to clean"));
            return Ok(());
        }
        crate::output::info(&color::bold("Clean summary:"));
        for name in &allowed {
            let files = stats.get(name).copied().unwrap_or(0);
            let cached = entries.get(name.as_str()).copied().unwrap_or(0);
            crate::output::info(&format!(
                "  {}: {files} file(s), {cached} cache entr{}",
                crate::tables::short_processor_name(name),
                if cached == 1 { "y" } else { "ies" }
            ));
        }
        if dirs_removed > 0 {
            crate::output::info(&format!("  {dirs_removed} empty dir(s) removed"));
        }
        crate::output::info(&color::green(&format!(
            "Total: {total_files} file(s) and {total_entries} cache entr{} removed; the next build runs these products again",
            if total_entries == 1 { "y" } else { "ies" }
        )));
        Ok(())
    }

    /// `clean all -p --dry-run`: say what would go, removing nothing.
    fn report_clean_all_dry_run(
        &self,
        graph: &crate::graph::BuildGraph,
        cache_keys: &[(String, String)],
        verbose: bool,
    ) {
        let mut files = 0usize;
        let mut dirs = 0usize;
        for product in graph.products() {
            for output in &product.outputs {
                if output.exists() {
                    files += 1;
                    if verbose {
                        crate::output::info(&format!("  would remove {}", output.display()));
                    }
                }
            }
            for dir in &product.output_dirs {
                if dir.exists() {
                    dirs += 1;
                    if verbose {
                        crate::output::info(&format!("  would remove {}/", dir.display()));
                    }
                }
            }
        }
        let entries = cache_keys
            .iter()
            .filter(|(_, key)| self.object_store.has_descriptor(key))
            .count();
        crate::output::document(&serde_json::json!({
            "dry_run": true,
            "files": files,
            "dirs": dirs,
            "cache_entries": entries,
            "products": graph.products().len(),
        }));
        crate::output::info(&format!(
            "Would remove {files} output file(s), {dirs} output dir(s) and {entries} cache entr{} for {} product(s); nothing removed (--dry-run)",
            if entries == 1 { "y" } else { "ies" },
            graph.products().len()
        ));
    }

    /// `clean all` without `-p`: remove the build output and cache
    /// directories (.rsconstruct/ and out/) outright — all of .rsconstruct/
    /// but the project's installed tools in .rsconstruct/tools/, which are
    /// not build state. With `dry_run`, name them and remove nothing.
    pub fn distclean(&self, dry_run: bool) -> Result<()> {
        crate::output::info(&color::bold(if dry_run {
            "Would remove build directories..."
        } else {
            "Removing build directories..."
        }));

        // The configured output root, not a hardcoded "out" — when it is a
        // directory that holds nothing but outputs (see
        // `removable_output_root`).
        let mut dirs = vec![std::path::PathBuf::from(crate::state::DIR)];
        dirs.extend(removable_output_root(&self.config.build.output_dir)?);
        let mut named: Vec<String> = Vec::new();
        for dir in dirs {
            if !dir.exists() {
                continue;
            }
            named.push(dir.display().to_string());
            if dry_run {
                crate::output::info(&format!("Would remove {}/", dir.display()));
                continue;
            }
            if dir == std::path::Path::new(crate::state::DIR) {
                crate::state::clear_state_dir(&dir, crate::state::Clear::Everything)?;
            } else {
                fs::remove_dir_all(&dir)
                    .with_context(|| format!("Failed to remove {}/ directory", dir.display()))?;
            }
            crate::output::info(&format!("Removed {}", dir.display()));
        }

        crate::output::document(&serde_json::json!({
            "dry_run": dry_run,
            "dirs": named,
        }));
        if dry_run {
            crate::output::info(&color::dim("Nothing removed (--dry-run)"));
        } else {
            crate::output::info(&color::green("Distclean completed!"));
        }
        Ok(())
    }

    /// Hard clean using `git clean -qffxd`. Requires a git repository.
    pub fn hardclean(ctx: &crate::build_context::BuildContext) -> Result<()> {
        use std::process::Command;

        if !std::path::Path::new(".git").exists() {
            bail!("Not a git repository. Hardclean requires a git repository.");
        }

        crate::output::info(&color::bold("Running git clean -qffxd..."));

        let mut cmd = Command::new("git");
        cmd.args(["clean", "-qffxd"]);
        let output = crate::processor::run_command_capture(
            &crate::invocation::Invocation::outside(ctx),
            &cmd,
        )
        .context("Failed to run git clean")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("git clean failed:\n{stderr}");
        }

        crate::output::report(
            &color::green("Hardclean completed!"),
            &serde_json::json!({ "cleaned": true }),
        );
        Ok(())
    }

    /// The files in the project tree that git does not track and no product
    /// declares as an output.
    fn walk_unknown_files(
        respect_gitignore: bool,
        git_tracked: &std::collections::BTreeSet<PathBuf>,
        rsconstruct_outputs: &HashSet<PathBuf>,
        rsconstruct_output_dirs: &[PathBuf],
    ) -> Result<Vec<PathBuf>> {
        use ignore::WalkBuilder;
        // Walk the project tree, respecting .gitignore so that intentionally
        // ignored files (IDE configs, virtualenvs, *.pyc, etc.) are not flagged
        // as unknown. RSConstruct outputs in gitignored directories (e.g. out/)
        // are already excluded via the rsconstruct_outputs/rsconstruct_output_dirs
        // checks, so respecting .gitignore doesn't hide anything we care about.
        let mut unknown_files: Vec<PathBuf> = Vec::new();
        let walker = WalkBuilder::new(".")
            .hidden(false)
            .git_ignore(respect_gitignore)
            .git_global(respect_gitignore)
            .git_exclude(respect_gitignore)
            // A directory holding its own `.git` (a clone or a worktree
            // dropped into the tree, neither tracked nor ignored) is another
            // repository: its files, its `.git` included, are not ours to
            // judge unknown.
            .filter_entry(|entry| {
                entry.depth() == 0
                    || !(entry.file_type().is_some_and(|ft| ft.is_dir())
                        && entry.path().join(".git").exists())
            })
            .build();

        for entry in walker {
            // An unreadable directory hides whatever is below it; listing
            // the rest as "all the unknown files" would be a wrong answer.
            let entry = entry.context("Failed to walk the project tree for unknown files")?;
            // Skip directories — we only care about files
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let path = entry
                .path()
                .strip_prefix("./")
                .unwrap_or_else(|_| entry.path());
            let path = PathBuf::from(path);

            // Skip .git/ and .rsconstruct/
            if path.starts_with(".git") || path.starts_with(crate::state::DIR) {
                continue;
            }

            // Skip git-tracked files
            if git_tracked.contains(&path) {
                continue;
            }

            // Skip everything below a tracked path. A tracked path with
            // files under it is a submodule: git lists only its gitlink, so
            // none of its files are in the tracked set, and they belong to
            // that repository, not to this one.
            if path
                .ancestors()
                .skip(1)
                .any(|dir| git_tracked.contains(dir))
            {
                continue;
            }

            // Skip RSConstruct output files
            if rsconstruct_outputs.contains(&path) {
                continue;
            }

            // Skip files inside RSConstruct output directories
            if rsconstruct_output_dirs
                .iter()
                .any(|dir| path.starts_with(dir))
            {
                continue;
            }

            unknown_files.push(path);
        }
        Ok(unknown_files)
    }

    /// Remove the directories that removing `files` left empty, deepest
    /// first, up the whole parent chain of each. Returns how many went.
    fn remove_emptied_parents(files: &[PathBuf]) -> usize {
        let mut dirs_to_check: HashSet<PathBuf> = HashSet::new();
        for path in files {
            let mut current = path.parent();
            while let Some(dir) = current {
                if dir == std::path::Path::new("") {
                    break;
                }
                dirs_to_check.insert(dir.to_path_buf());
                current = dir.parent();
            }
        }
        let mut sorted_dirs: Vec<PathBuf> = dirs_to_check.into_iter().collect();
        // Sort by depth descending so we remove leaf dirs first
        sorted_dirs.sort_by_key(|b| std::cmp::Reverse(b.components().count()));
        // Removing succeeds only for an empty directory.
        sorted_dirs
            .iter()
            .filter(|dir| fs::remove_dir(dir).is_ok())
            .count()
    }

    /// Remove files not tracked by git and not known as `RSConstruct` build outputs.
    /// Lists them when `force` is false, deletes them when it is true. The
    /// CLI deletes unless `--dry-run` is given.
    pub fn clean_unknown(
        &self,
        ctx: &crate::build_context::BuildContext,
        force: bool,
        verbose: bool,
        respect_gitignore: bool,
    ) -> Result<()> {
        if !std::path::Path::new(".git").exists() {
            bail!("Not a git repository. clean unknown requires a git repository.");
        }

        // Build graph to discover RSConstruct outputs
        let processors = self.create_processors()?;
        let graph = self.build_graph_for_clean_with_processors(ctx, &processors)?;

        // Collect RSConstruct-known output files
        let mut rsconstruct_outputs: HashSet<PathBuf> = HashSet::new();
        let mut rsconstruct_output_dirs: Vec<PathBuf> = Vec::new();
        for product in graph.products() {
            for output in &product.outputs {
                rsconstruct_outputs.insert(output.clone());
            }
            for dir in &product.output_dirs {
                rsconstruct_output_dirs.push(dir.as_ref().clone());
            }
        }

        // Get git-tracked files. `git_tracked` reads `ls-files -z`: the
        // line-oriented form quotes and octal-escapes any name with a
        // non-ASCII or special character, which then matches no walked path
        // and gets a tracked file deleted as "unknown".
        let git_tracked = crate::orphans::git_tracked(ctx)?;

        let mut unknown_files = Self::walk_unknown_files(
            respect_gitignore,
            &git_tracked,
            &rsconstruct_outputs,
            &rsconstruct_output_dirs,
        )?;

        unknown_files.sort();

        let listed: Vec<String> = unknown_files
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        if unknown_files.is_empty() {
            crate::output::report(
                &color::green("No unknown files found."),
                &serde_json::json!({ "unknown": listed, "removed": 0 }),
            );
            return Ok(());
        }

        if force {
            crate::output::info(&color::bold("Removing unknown files..."));
            let mut removed = 0usize;
            let mut failed: Vec<String> = Vec::new();
            for path in &unknown_files {
                if let Err(e) = fs::remove_file(path) {
                    failed.push(format!("{}: {e}", path.display()));
                } else {
                    if verbose {
                        crate::output::info(&format!("  {}", path.display()));
                    }
                    removed += 1;
                }
            }

            let dirs_removed = Self::remove_emptied_parents(&unknown_files);

            let mut summary = format!("Removed {removed} unknown file(s)");
            if dirs_removed > 0 {
                let _ = write!(summary, ", {dirs_removed} empty dir(s)");
            }
            if !failed.is_empty() {
                crate::output::info(&summary);
                bail!(
                    "Failed to remove {} unknown file(s):\n  {}",
                    failed.len(),
                    failed.join("\n  ")
                );
            }
            crate::output::report(
                &color::green(&summary),
                &serde_json::json!({
                    "unknown": listed,
                    "removed": removed,
                    "dirs_removed": dirs_removed,
                }),
            );
        } else {
            let mut text = color::bold(&format!("Found {} unknown file(s):", unknown_files.len()))
                .into_owned();
            for path in &listed {
                let _ = write!(text, "\n  {path}");
            }
            let _ = write!(
                text,
                "\n\n{}",
                color::dim("This is a dry run. Run without --dry-run to delete them.")
            );
            crate::output::report(
                &text,
                &serde_json::json!({ "unknown": listed, "removed": 0 }),
            );
        }

        Ok(())
    }
}

/// Remove every empty directory rooted at any of the given candidates, walking
/// upward toward the project root. `fs::remove_dir` only succeeds on empty
/// directories, so non-empty ones (and their ancestors) are left intact.
/// Returns the number of directories removed.
/// The `[build] output_dir` as a directory `clean all` may remove
/// wholesale, or `None` when outputs are written in place.
///
/// `""` and `"."` mean in-place output at the project root: there is no
/// output directory, and removing "it" would remove the project. Any other
/// value must name a directory strictly inside the project: an absolute
/// path, one with `..`, or one that is the git or rsconstruct state
/// directory is refused, because `remove_dir_all` on it destroys things
/// this tool did not make.
fn removable_output_root(output_dir: &str) -> Result<Option<PathBuf>> {
    use std::path::Component;
    let path: PathBuf = std::path::Path::new(output_dir)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    if path.as_os_str().is_empty() {
        return Ok(None);
    }
    let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
    if !inside || path.starts_with(".git") || path.starts_with(crate::state::DIR) {
        bail!(
            "[build] output_dir = \"{output_dir}\" is not a directory inside the project that clean may remove; \
             remove it by hand, or use `clean outputs` to remove the declared output files"
        );
    }
    Ok(Some(path))
}

fn remove_empty_ancestors(candidates: &HashSet<PathBuf>, verbose: bool) -> usize {
    let mut all: HashSet<PathBuf> = HashSet::new();
    for dir in candidates {
        let mut current: Option<&std::path::Path> = Some(dir.as_path());
        while let Some(p) = current {
            if p.as_os_str().is_empty() || p == std::path::Path::new(".") {
                break;
            }
            all.insert(p.to_path_buf());
            current = p.parent();
        }
    }

    // Deepest first so children are tried before their parents.
    let mut sorted: Vec<PathBuf> = all.into_iter().collect();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.components().count()));

    let mut removed = 0usize;
    for dir in &sorted {
        if fs::remove_dir(dir).is_ok() {
            removed += 1;
            if verbose {
                crate::output::info(&format!("Removed empty directory: {}", dir.display()));
            }
        }
    }
    removed
}

/// Fail when a product of one of `processors` has an input that another
/// product generates and that is not on disk.
///
/// Such an input hashes as missing, so the cache key computed for the
/// product would not be the one it was cached under: its entry would stay
/// and the next build would restore the product, which is what `clean all
/// -p` exists to prevent. As in `Builder::valid_cache_keys`, refuse rather
/// than report a clean that did not happen.
fn require_known_cache_keys(
    graph: &crate::graph::BuildGraph,
    processors: &HashSet<&str>,
) -> Result<()> {
    for product in graph
        .products()
        .iter()
        .filter(|p| processors.contains(p.processor.as_str()))
    {
        if let Some(absent) = product
            .inputs
            .iter()
            .find(|input| graph.owner_of(input).is_some() && !input.exists())
        {
            bail!(
                "cannot find the cache entry of [{}] {}: its input {} is generated by another \
                 product and is not on disk. Run a build first.",
                product.processor,
                product.primary_input().display(),
                absent.display(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_directory_inside_the_project_is_a_removable_output_root() {
        assert_eq!(
            removable_output_root("out").unwrap(),
            Some(PathBuf::from("out"))
        );
        assert_eq!(
            removable_output_root("./build/gen/").unwrap(),
            Some(PathBuf::from("build/gen"))
        );
        for in_place in ["", ".", "./"] {
            assert_eq!(removable_output_root(in_place).unwrap(), None, "{in_place}");
        }
        for refused in [
            "..",
            "../other",
            "out/../..",
            "/tmp/out",
            ".git",
            ".rsconstruct/x",
        ] {
            assert!(removable_output_root(refused).is_err(), "{refused}");
        }
    }
}
