mod execution;
mod handlers;
mod policy;

pub use policy::{BuildPolicy, IncrementalPolicy, ProductAction};

use anyhow::Result;
use indicatif::ProgressBar;
use parking_lot::Mutex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::color;
use crate::display::DisplayOptions;
use crate::errors;
use crate::graph::BuildGraph;
use crate::object_store::{ExplainAction, ObjectStore};
use crate::processor::ProcessorMap;
use crate::stats::ProcessStats;

/// Result of the per-item skip/restore pre-check.
enum PreCheckResult {
    /// Item was handled (skipped, restored, or failed restore). Caller should move on.
    Handled,
    /// Item needs execution. Caller should proceed with running the processor.
    NeedsExecution,
}

/// Outcome of a cache restore attempt.
enum RestoreOutcome {
    /// Product was successfully restored from cache.
    Restored,
    /// Restore failed (error already handled/reported).
    Failed,
    /// Product is not restorable; caller should proceed with execution.
    NotRestorable,
}

/// A product dispatched to a worker.
struct WorkItem {
    product_id: usize,
    /// The product as it was when dispatched. A worker runs from this copy
    /// and does not hold the graph while the tool runs, so re-analysis can
    /// update products that have not been dispatched yet in the meantime.
    product: crate::graph::Product,
    /// Taken when the product is dispatched — after every upstream product
    /// ran — and the key its outputs are cached under (see `handle_success`).
    input_checksum: String,
    /// The policy's decision at dispatch time. This, not the up-front
    /// [`Classification`], is what the executor acts on.
    action: ProductAction,
}

/// Called by the executor as products complete, with the products that
/// built or restored since the last call, before any product they feed is
/// dispatched. It may grow the inputs of products that have not run yet —
/// re-analysis of a source one of those products regenerated — and returns
/// whether the graph changed, in which case the executor re-links it and
/// recounts which products are ready.
pub type GraphRefresh<'r> = dyn FnMut(&mut BuildGraph, &[usize]) -> Result<bool> + 'r;

/// Context passed to handler methods for a single product operation.
/// Groups the parameters common across `handle_restore`, `handle_error`, `handle_success`.
struct HandlerContext<'b> {
    product: &'b crate::graph::Product,
    id: usize,
    input_checksum: &'b str,
    proc_name: &'b str,
    shared: &'b SharedState,
    pb: &'b ProgressBar,
}

/// Prepared work for one wave of products that became ready together,
/// split into runs, batch groups and non-batch items.
struct LevelWork {
    batch_groups: HashMap<String, Vec<WorkItem>>,
    non_batch_items: Vec<WorkItem>,
    /// Per run with work to do (see `Processor::run_of`), its processor
    /// and every product of it in the wave: the ones to build, and the
    /// clean ones the tool run writes over.
    runs: Vec<(String, Vec<WorkItem>)>,
}

impl LevelWork {
    /// Remove and return every item the policy decided to skip. Batch
    /// grouping is unaffected: it was decided on the items that run.
    fn take_skips(&mut self) -> Vec<WorkItem> {
        let is_skip = |item: &mut WorkItem| item.action == ProductAction::Skip;
        let mut skips: Vec<WorkItem> = self.non_batch_items.extract_if(.., is_skip).collect();
        for items in self.batch_groups.values_mut() {
            skips.extend(items.extract_if(.., is_skip));
        }
        self.batch_groups.retain(|_, items| !items.is_empty());
        skips
    }
}

/// How a run treats the cache, failures and timing.
#[derive(Debug, Clone, Copy)]
pub struct RunFlags {
    /// Rebuild everything, ignoring the cache.
    pub force: bool,
    /// Keep building independent products after a failure.
    pub keep_going: bool,
    /// Record per-product timings.
    pub timings: bool,
}

/// Options for configuring an Executor instance.
#[derive(Debug)]
pub struct ExecutorOptions {
    /// Worker threads building products.
    pub parallel: usize,
    /// Threads re-classifying a wave of products at dispatch.
    pub classify_parallel: usize,
    pub verbose: bool,
    pub display_opts: DisplayOptions,
    pub batch_size: Option<usize>,
    pub explain: bool,
    pub retry: usize,
    pub run: RunFlags,
    /// Stack size of each worker thread, in bytes (`[build] worker_stack_mib`).
    pub worker_stack_bytes: usize,
    /// What a sandboxed builtin processor's child run needs (see
    /// `sandbox::execute_builtin`).
    pub builtin_setup: crate::sandbox::BuiltinSetup,
    /// Children a sandboxed non-batching builtin's ready products are split
    /// into (`[build] sandbox_builtin_children`, 0 = one per parallel job).
    pub sandbox_builtin_children: usize,
}

/// Shared mutable state passed to product processing helpers.
#[derive(Debug)]
struct SharedState {
    stats: Arc<Mutex<HashMap<String, ProcessStats>>>,
    errors: Arc<Mutex<Vec<anyhow::Error>>>,
    failed_products: Arc<Mutex<HashSet<usize>>>,
    /// How many of `failed_products` did not fail themselves but were not
    /// run because of a failure: a failed dependency, or, failing fast, a
    /// processor that already failed. They are in `failed_products` so
    /// their own dependents are held back too, but each has no error of its
    /// own and must not be counted as one.
    blocked: Arc<AtomicUsize>,
    failed_messages: Arc<Mutex<Vec<String>>>,
    /// Products that built or restored in the current level — what the
    /// [`GraphRefresh`] hook gets to see. Drained after each level.
    changed: Arc<Mutex<Vec<usize>>>,
    /// Products a worker got to — skipped, restored or run, whatever the
    /// outcome. A product predicted to change that is not in here when the
    /// run ends never ran (a failed dependency, an error, Ctrl+C), and its
    /// stale outputs are removed then.
    attempted: Arc<Mutex<HashSet<usize>>>,
    /// Products that got a completion event, whatever its status. The
    /// rest are reported as `not_run` when the build is over.
    ended: Arc<Mutex<HashSet<usize>>>,
    global_current: Arc<AtomicUsize>,
    global_total: usize,
}

/// Per-product classification recorded by [`classify_products`].
/// `input_checksum` is empty when the checksum could not be computed
/// (which forces Build).
pub struct ClassifiedProduct {
    pub id: usize,
    pub action: ProductAction,
    pub input_checksum: String,
    /// Predicted to build because a dependency will change; the policy was
    /// not consulted.
    pub dep_changed: bool,
}

/// Result of [`classify_products`]: counts plus per-product actions in
/// topological order.
///
/// This is a *prediction*, made before anything runs. It sizes the progress
/// bar, feeds the "N to build" summary and names the products whose outputs
/// are removed at the end of the run if they never ran (see
/// `remove_outputs_never_rebuilt`). What actually happens to each product
/// is decided again when it is dispatched — see `Executor::execute`.
pub struct Classification {
    pub skip_count: usize,
    pub restore_count: usize,
    pub build_count: usize,
    pub products: Vec<ClassifiedProduct>,
}

/// Pre-build classification: predict how many products will be skipped,
/// restored, or built. A fast read-only pass (checksums + cache lookups, no
/// mutations), in topological order so that changes propagate.
///
/// The prediction is pessimistic downstream of a change: a product whose
/// dependency will build or restore is predicted to build, since its inputs
/// are about to be rewritten and their checksums taken now mean nothing.
/// The policy only sees products whose inputs are settled. At dispatch the
/// executor asks the policy again with the real inputs, so a dependency that
/// rebuilt to identical bytes still lets the product skip or restore.
///
/// The work (stat and checksum every input, read every descriptor, verify
/// outputs) runs on up to `parallel` threads, one dependency level at a
/// time: a product's level is one more than its deepest dependency's, so
/// the products of one level never depend on each other and the "will a
/// dependency change" question is answered from finished levels only. The
/// policy is consulted for exactly the products the one-thread walk
/// consulted it for — which matters because asking it can pull from the
/// remote cache. The result lists products in `order`.
pub fn classify_products(
    ctx: &crate::build_context::BuildContext,
    policy: &dyn BuildPolicy,
    graph: &BuildGraph,
    order: &[usize],
    object_store: &ObjectStore,
    force: bool,
    parallel: usize,
) -> Classification {
    let classify_one = |id: usize, will_change: &HashSet<usize>| -> ClassifiedProduct {
        let product = graph.get_product(id).expect(errors::INVALID_PRODUCT_ID);
        let dep_changed = graph
            .get_dependencies(id)
            .iter()
            .any(|d| will_change.contains(d));
        let Ok(input_checksum) = crate::checksum::combined_input_checksum(ctx, &product.inputs)
        else {
            return ClassifiedProduct {
                id,
                action: ProductAction::Build,
                input_checksum: String::new(),
                dep_changed: false,
            };
        };
        let action = if dep_changed {
            ProductAction::Build
        } else {
            policy.classify(ctx, product, object_store, &input_checksum, force)
        };
        ClassifiedProduct {
            id,
            action,
            input_checksum,
            dep_changed,
        }
    };

    // Every distinct input once, in parallel, before the per-level walk.
    let mut seen: HashSet<&Path> = HashSet::new();
    let inputs: Vec<&Path> = order
        .iter()
        .flat_map(|&id| {
            &graph
                .get_product(id)
                .expect(errors::INVALID_PRODUCT_ID)
                .inputs
        })
        .map(PathBuf::as_path)
        .filter(|p| seen.insert(p))
        .collect();
    crate::checksum::fill_session(ctx, &inputs, parallel);

    let grain = classify_grain(object_store);
    let mut will_change: HashSet<usize> = HashSet::new();
    let mut by_position: Vec<Option<ClassifiedProduct>> = Vec::new();
    by_position.resize_with(order.len(), || None);
    for level in dependency_levels(graph, order) {
        let results = map_in_parallel(&level, parallel, grain, |&(_, id)| {
            classify_one(id, &will_change)
        });
        for (&(position, id), classified) in level.iter().zip(results) {
            if classified.action != ProductAction::Skip {
                will_change.insert(id);
            }
            by_position[position] = Some(classified);
        }
    }

    let products: Vec<ClassifiedProduct> = by_position
        .into_iter()
        .map(|c| c.expect("every product in order belongs to one level"))
        .collect();
    let count = |action| products.iter().filter(|c| c.action == action).count();
    Classification {
        skip_count: count(ProductAction::Skip),
        restore_count: count(ProductAction::Restore),
        build_count: count(ProductAction::Build),
        products,
    }
}

/// `order` (a topological order) split into dependency levels, each a list
/// of (position in `order`, product id). Level 0 holds the products with no
/// dependencies; every other product sits one level above its deepest
/// dependency.
fn dependency_levels(graph: &BuildGraph, order: &[usize]) -> Vec<Vec<(usize, usize)>> {
    let mut level_of: HashMap<usize, usize> = HashMap::with_capacity(order.len());
    let mut levels: Vec<Vec<(usize, usize)>> = Vec::new();
    for (position, &id) in order.iter().enumerate() {
        let level = graph
            .get_dependencies(id)
            .iter()
            .filter_map(|d| level_of.get(d))
            .max()
            .map_or(0, |deepest| deepest + 1);
        level_of.insert(id, level);
        if levels.len() <= level {
            levels.resize_with(level + 1, Vec::new);
        }
        levels[level].push((position, id));
    }
    levels
}

/// Below this many items per thread, work that only touches local disk
/// (stat, checksum, read a descriptor) stays on the calling thread:
/// starting threads would cost more than the work.
pub const MIN_ITEMS_PER_THREAD: usize = 64;

/// How many products one thread should classify at least, for
/// [`map_in_parallel`]. Asking the policy about a product can pull its
/// descriptor and objects from the remote cache, and one such round trip
/// outweighs starting a thread many times over, so with a remote cache to
/// pull from every product may have a thread of its own.
pub fn classify_grain(object_store: &ObjectStore) -> usize {
    if object_store.pulls_from_remote() {
        1
    } else {
        MIN_ITEMS_PER_THREAD
    }
}

/// `f` applied to every item, on up to `parallel` scoped threads, results
/// in item order. `min_per_thread` sets how many threads the items are
/// worth: one per that many items.
///
/// Each thread takes the next item nobody has taken, so a thread that drew
/// slow items (a remote round trip, a large file to hash) does not hold a
/// fixed share of the list while the others sit finished. A panic in `f`
/// is raised again here with its own message.
pub fn map_in_parallel<T: Sync, R: Send>(
    items: &[T],
    parallel: usize,
    min_per_thread: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = parallel.min(items.len() / min_per_thread.max(1)).max(1);
    if threads == 1 {
        return items.iter().map(&f).collect();
    }
    let next = AtomicUsize::new(0);
    let take = || {
        let mut taken: Vec<(usize, R)> = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else {
                return taken;
            };
            taken.push((index, f(item)));
        }
    };
    let mut slots: Vec<Option<R>> = Vec::new();
    slots.resize_with(items.len(), || None);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads).map(|_| scope.spawn(take)).collect();
        for handle in handles {
            let taken = handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            for (index, result) in taken {
                slots[index] = Some(result);
            }
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.expect("every item is taken by exactly one thread"))
        .collect()
}

/// Executor handles running products through their processors
/// It respects dependency order and can parallelize independent products
pub struct Executor<'a> {
    processors: &'a ProcessorMap,
    build_ctx: &'a crate::build_context::BuildContext,
    policy: &'a dyn BuildPolicy,
    parallel: usize,
    classify_parallel: usize,
    verbose: bool,
    display_opts: DisplayOptions,
    batch_size: Option<usize>,
    explain: bool,
    retry: usize,
    run: RunFlags,
    worker_stack_bytes: usize,
    builtin_setup: crate::sandbox::BuiltinSetup,
    sandbox_builtin_children: usize,
}

impl<'a> Executor<'a> {
    pub fn new(
        processors: &'a ProcessorMap,
        build_ctx: &'a crate::build_context::BuildContext,
        policy: &'a dyn BuildPolicy,
        opts: ExecutorOptions,
    ) -> Self {
        Self {
            processors,
            build_ctx,
            policy,
            parallel: opts.parallel,
            classify_parallel: opts.classify_parallel,
            // Verbose progress lines are human output: under --json (or
            // --quiet) they would corrupt the machine-readable stream, so
            // verbosity is forced off there rather than gated at each of
            // the half-dozen println! sites.
            verbose: opts.verbose && crate::json_output::human_output_enabled(),
            display_opts: opts.display_opts,
            batch_size: opts.batch_size,
            explain: opts.explain,
            retry: opts.retry,
            run: opts.run,
            worker_stack_bytes: opts.worker_stack_bytes,
            builtin_setup: opts.builtin_setup,
            sandbox_builtin_children: opts.sandbox_builtin_children,
        }
    }

    /// Check if the build was interrupted (Ctrl+C).
    fn is_interrupted(&self) -> bool {
        self.build_ctx.is_interrupted()
    }

    /// Whether no further product may start: the build was interrupted, or
    /// it fails fast and a product has failed. Asked before anything is
    /// done to a product, the removal of its stale outputs included: a
    /// product that is not going to run keeps its outputs.
    fn should_stop(&self, shared: &SharedState) -> bool {
        self.is_interrupted() || (!self.run.keep_going && !shared.errors.lock().is_empty())
    }

    /// Display a product with the current display options.
    fn product_display(&self, product: &crate::graph::Product) -> String {
        product.display(self.display_opts)
    }

    /// Increment the global product counter only (no progress bar advancement).
    fn inc_global(shared: &SharedState) {
        shared.global_current.fetch_add(1, Ordering::SeqCst);
    }

    /// Increment both the progress bar and the global product counter.
    fn inc_progress(pb: &ProgressBar, shared: &SharedState) {
        Self::inc_global(shared);
        pb.inc(1);
    }

    /// Print an explain line for a product showing what action will be taken and why.
    fn print_explain(&self, product: &crate::graph::Product, action: &ExplainAction) {
        let styled = match action {
            ExplainAction::Skip => color::dim("SKIP"),
            ExplainAction::Restore(_) => color::cyan("RESTORE"),
            ExplainAction::Rebuild(_) => color::yellow("BUILD"),
        };
        crate::output::info(&format!(
            "[{}] {} {} ({})",
            product.processor,
            styled,
            self.product_display(product),
            action
        ));
    }

    /// Clean all products.
    /// Returns a map of processor name → number of files removed.
    pub fn clean(&self, graph: &BuildGraph, verbose: bool) -> Result<HashMap<String, usize>> {
        let mut stats: HashMap<String, usize> = HashMap::new();
        for product in graph.products() {
            // Nothing else in this serial loop observes the flag; without
            // this check a clean over a large graph cannot be Ctrl+C'd.
            if self.is_interrupted() {
                return Err(crate::exit_code::interrupted());
            }
            if let Some(processor) = self.processors.get(&product.processor) {
                let count = processor.clean(product, verbose)?;
                if count > 0 {
                    *stats.entry(product.processor.clone()).or_default() += count;
                }
            }
        }
        Ok(stats)
    }
}

/// Check if any dependency of a product has failed
pub fn has_failed_dependency(graph: &BuildGraph, id: usize, failed: &HashSet<usize>) -> bool {
    for &dep_id in graph.get_dependencies(id) {
        if failed.contains(&dep_id) {
            return true;
        }
    }
    false
}

/// Where a product is in the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProductState {
    /// Some dependency has not finished.
    Waiting,
    /// Handed out by [`ReadyTracker::take_ready`]; not finished yet.
    Dispatched,
    /// Finished, whatever the outcome.
    Done,
}

/// Which products may run now: each product's count of unfinished
/// dependencies, and the products whose count reached zero.
///
/// This replaces scheduling by levels. A product is ready the moment its
/// last dependency finishes, not when everything in an earlier level has —
/// a level was a barrier, and one slow product held up the whole next one.
///
/// The exception is a *held* processor: a batching checker. Its products
/// become ready at different moments when some of its files depend on a
/// generated file and most do not, and each wave of them would be a tool
/// invocation of its own, the invocations overlapping. pytest over a wave
/// holding only `__init__.py` files collects no tests and exits 5; two mypy
/// processes share `.mypy_cache` and one dies with INTERNAL ERROR. So a
/// held processor's ready products are kept back while any product of it
/// still waits on a dependency, and all go out in one wave, which the
/// executor turns into one batch. Only checkers are held: nothing depends
/// on a checker's products, so holding them cannot hold up anything else,
/// while a generator's products may feed each other.
///
/// The products of one *run* are held the same way, for a different
/// reason: one run of a mass generator's tool writes the files of all of
/// them (`Processor::run_of`), so the run is one unit of work. It goes out
/// in one wave, once every product of it is ready, and the executor runs
/// the tool once for the wave. Unlike a checker's, a run's products have
/// dependents; holding them is sound only when the runs, taken as single
/// nodes, still form an acyclic graph, which [`ReadyTracker::check_runs`]
/// verifies.
struct ReadyTracker {
    unfinished_deps: Vec<usize>,
    state: Vec<ProductState>,
    /// Ready, not yet handed out. Ordered by product id, so a single worker
    /// runs products in a stable order.
    ready: BTreeSet<usize>,
    /// Handed out and not yet finished.
    in_flight: usize,
    /// For a product of a held processor or of a run, the index of its
    /// group.
    group: Vec<Option<usize>>,
    /// Per group, how many of its products still wait on a dependency.
    group_waiting: Vec<usize>,
    /// The groups from this index on are runs.
    first_run: usize,
}

impl ReadyTracker {
    /// `held` names the processors whose products go out together, and
    /// `run_of` gives the run a product belongs to, if any.
    fn new(
        graph: &BuildGraph,
        held: &HashSet<String>,
        run_of: &dyn Fn(&crate::graph::Product) -> Option<String>,
    ) -> Self {
        let count = graph.products().len();
        let mut group_of_processor: HashMap<&str, usize> = HashMap::new();
        let mut group: Vec<Option<usize>> = vec![None; count];
        for (id, slot) in group.iter_mut().enumerate() {
            let product = graph.get_product(id).expect(errors::INVALID_PRODUCT_ID);
            // A product something depends on is never held: the hold waits
            // for the group's dependencies, and a dependent of the group
            // that one of those dependencies needs would be a deadlock.
            if !held.contains(&product.processor) || !graph.get_dependents(id).is_empty() {
                continue;
            }
            let next = group_of_processor.len();
            *slot = Some(
                *group_of_processor
                    .entry(product.processor.as_str())
                    .or_insert(next),
            );
        }
        let first_run = group_of_processor.len();
        let mut group_of_run: HashMap<(&str, String), usize> = HashMap::new();
        for (id, slot) in group.iter_mut().enumerate() {
            let product = graph.get_product(id).expect(errors::INVALID_PRODUCT_ID);
            if let Some(key) = run_of(product) {
                let next = first_run + group_of_run.len();
                *slot = Some(
                    *group_of_run
                        .entry((product.processor.as_str(), key))
                        .or_insert(next),
                );
            }
        }
        let mut tracker = Self {
            unfinished_deps: vec![0; count],
            state: vec![ProductState::Waiting; count],
            ready: BTreeSet::new(),
            in_flight: 0,
            group,
            group_waiting: vec![0; first_run + group_of_run.len()],
            first_run,
        };
        tracker.recount(graph);
        tracker
    }

    /// The run `id` belongs to, as a group index.
    fn run_of(&self, id: usize) -> Option<usize> {
        self.group[id].filter(|&group| group >= self.first_run)
    }

    /// Check that every run can be dispatched as one unit: no product of a
    /// run is an input of another product of the same run, and the graph
    /// with each run taken as a single node has no cycle. Either would mean
    /// the one tool run both feeds and consumes its own products, and the
    /// hold on its products would never be released.
    fn check_runs(&self, graph: &BuildGraph) -> Result<()> {
        let count = self.state.len();
        let describe = |id: usize| -> String {
            let product = graph.get_product(id).expect(errors::INVALID_PRODUCT_ID);
            let file = product
                .outputs
                .first()
                .or_else(|| product.inputs.first())
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            format!("[{}] {file}", product.processor)
        };
        // A run is node `count + run`; any other product is its own node.
        let node = |id: usize| self.run_of(id).map_or(id, |run| count + run);
        let mut waiting_on = vec![0usize; count + self.group_waiting.len()];
        for id in 0..count {
            for &dep in graph.get_dependencies(id) {
                if self.run_of(id).is_some() && self.run_of(id) == self.run_of(dep) {
                    anyhow::bail!(
                        "{} is planned from {}, which the same run of its tool writes. \
                         One run cannot read a file it has yet to write: plan it from the \
                         files the tool reads",
                        describe(id),
                        describe(dep)
                    );
                }
                waiting_on[node(id)] += 1;
            }
        }
        if self.first_run == self.group_waiting.len() {
            return Ok(());
        }
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); self.group_waiting.len()];
        for id in 0..count {
            if let Some(run) = self.run_of(id) {
                members[run].push(id);
            }
        }
        let mut free: Vec<usize> = (0..count).filter(|&id| waiting_on[node(id)] == 0).collect();
        let mut freed = vec![false; count];
        while let Some(id) = free.pop() {
            if std::mem::replace(&mut freed[id], true) {
                continue;
            }
            for &dependent in graph.get_dependents(id) {
                let n = node(dependent);
                waiting_on[n] -= 1;
                if waiting_on[n] == 0 {
                    // The whole run is free once its last dependency is.
                    match self.run_of(dependent) {
                        Some(run) => free.extend(members[run].iter().copied()),
                        None => free.push(dependent),
                    }
                }
            }
        }
        if let Some(stuck) = (0..count).find(|&id| !freed[id] && self.run_of(id).is_some()) {
            anyhow::bail!(
                "the run that writes {} depends on its own products through other \
                 processors, so the tool would have to run before its own inputs exist. \
                 Break the cycle: one run of a tool writes all of its files at once",
                describe(stuck)
            );
        }
        Ok(())
    }

    /// Recompute every waiting product's count from the graph — after the
    /// graph gained edges mid-build (re-analysis), a product that looked
    /// ready may now wait for a product that has not run.
    fn recount(&mut self, graph: &BuildGraph) {
        self.ready.clear();
        self.group_waiting.fill(0);
        for id in 0..self.state.len() {
            if self.state[id] != ProductState::Waiting {
                continue;
            }
            self.unfinished_deps[id] = graph
                .get_dependencies(id)
                .iter()
                .filter(|&&dep| self.state[dep] != ProductState::Done)
                .count();
            if self.unfinished_deps[id] == 0 {
                self.ready.insert(id);
            } else if let Some(group) = self.group[id] {
                self.group_waiting[group] += 1;
            }
        }
    }

    /// Hand out every ready product, except those of a held processor
    /// that still has a product waiting on a dependency.
    fn take_ready(&mut self) -> Vec<usize> {
        let (ready, held): (Vec<usize>, Vec<usize>) = std::mem::take(&mut self.ready)
            .into_iter()
            .partition(|&id| self.group[id].is_none_or(|group| self.group_waiting[group] == 0));
        self.ready.extend(held);
        for &id in &ready {
            self.state[id] = ProductState::Dispatched;
        }
        self.in_flight += ready.len();
        ready
    }

    /// The products that have not finished, in id order.
    fn unfinished(&self) -> Vec<usize> {
        self.state
            .iter()
            .enumerate()
            .filter(|(_, state)| **state != ProductState::Done)
            .map(|(id, _)| id)
            .collect()
    }

    /// Record that a handed-out product finished; its dependents with no
    /// unfinished dependency left become ready.
    fn finish(&mut self, graph: &BuildGraph, id: usize) {
        debug_assert_eq!(self.state[id], ProductState::Dispatched);
        self.state[id] = ProductState::Done;
        self.in_flight -= 1;
        for &dependent in graph.get_dependents(id) {
            if self.state[dependent] == ProductState::Waiting {
                self.unfinished_deps[dependent] -= 1;
                if self.unfinished_deps[dependent] == 0 {
                    self.ready.insert(dependent);
                    if let Some(group) = self.group[dependent] {
                        self.group_waiting[group] -= 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_runs(_: &crate::graph::Product) -> Option<String> {
        None
    }

    /// Every product of the processor `site` is written by one run.
    fn site_run(product: &crate::graph::Product) -> Option<String> {
        (product.processor == "site").then(String::new)
    }

    /// A product is ready the moment its own dependencies finish, whatever
    /// else is still running: in a diamond plus a slow independent chain,
    /// `left` and `right` become ready as soon as `top` finishes, while
    /// `slow` is still in flight — no level barrier.
    #[test]
    fn ready_tracker_releases_dependents_without_a_barrier() {
        let mut g = BuildGraph::new();
        let top = g
            .add_product(vec!["a.src".into()], vec!["a.o".into()], "cc", None)
            .unwrap();
        let left = g
            .add_product(vec!["a.o".into()], vec!["b.o".into()], "cc", None)
            .unwrap();
        let right = g
            .add_product(vec!["a.o".into()], vec!["c.o".into()], "cc", None)
            .unwrap();
        let bottom = g
            .add_product(
                vec!["b.o".into(), "c.o".into()],
                vec!["d.o".into()],
                "cc",
                None,
            )
            .unwrap();
        let slow = g
            .add_product(vec!["x.src".into()], vec!["x.o".into()], "cc", None)
            .unwrap();
        g.resolve_dependencies();

        let mut tracker = ReadyTracker::new(&g, &HashSet::new(), &no_runs);
        assert_eq!(tracker.take_ready(), vec![top, slow]);
        tracker.finish(&g, top);
        assert_eq!(tracker.take_ready(), vec![left, right], "slow still runs");
        tracker.finish(&g, left);
        assert_eq!(
            tracker.take_ready(),
            Vec::<usize>::new(),
            "bottom needs right"
        );
        tracker.finish(&g, right);
        assert_eq!(tracker.take_ready(), vec![bottom]);
        tracker.finish(&g, bottom);
        assert_eq!(tracker.in_flight, 1, "slow is still in flight");
        tracker.finish(&g, slow);
        assert_eq!(tracker.in_flight, 0);
        assert_eq!(tracker.take_ready(), Vec::<usize>::new());
    }

    /// `unfinished` is what the coordinator checks before it reports
    /// success: every product that was not finished, dispatched or not.
    #[test]
    fn ready_tracker_reports_unfinished_products() {
        let mut g = BuildGraph::new();
        let first = g
            .add_product(vec!["a.src".into()], vec!["a.mid".into()], "one", None)
            .unwrap();
        let second = g
            .add_product(vec!["a.mid".into()], vec!["a.out".into()], "two", None)
            .unwrap();
        g.resolve_dependencies();

        let mut tracker = ReadyTracker::new(&g, &HashSet::new(), &no_runs);
        assert_eq!(tracker.unfinished(), vec![first, second]);
        assert_eq!(tracker.take_ready(), vec![first]);
        assert_eq!(tracker.unfinished(), vec![first, second], "dispatched only");
        tracker.finish(&g, first);
        assert_eq!(tracker.unfinished(), vec![second]);
        assert_eq!(tracker.take_ready(), vec![second]);
        tracker.finish(&g, second);
        assert_eq!(tracker.unfinished(), Vec::<usize>::new());
    }

    /// Edges added mid-build (re-analysis found a generated input) make a
    /// ready product wait again for a producer that has not run.
    #[test]
    fn ready_tracker_recount_respects_new_edges() {
        let mut g = BuildGraph::new();
        let producer = g
            .add_product(vec!["gen.src".into()], vec!["gen.h".into()], "gen", None)
            .unwrap();
        let blocker = g
            .add_product(vec!["b.src".into()], vec!["b.o".into()], "cc", None)
            .unwrap();
        let consumer = g
            .add_product(vec!["main.c".into()], vec!["main.o".into()], "cc", None)
            .unwrap();
        g.resolve_dependencies();

        // All three are ready while nothing links them.
        let mut tracker = ReadyTracker::new(&g, &HashSet::new(), &no_runs);
        assert_eq!(
            tracker.ready.iter().copied().collect::<Vec<_>>(),
            vec![producer, blocker, consumer]
        );

        // Re-analysis finds that the consumer reads the producer's output.
        g.add_inputs(consumer, &["gen.h".into()]);
        g.resolve_dependencies();
        tracker.recount(&g);
        assert_eq!(
            tracker.take_ready(),
            vec![producer, blocker],
            "consumer waits for gen.h"
        );
        tracker.finish(&g, producer);
        assert_eq!(tracker.take_ready(), vec![consumer]);
    }

    /// The up-front prediction is pessimistic downstream of a change: a
    /// product whose dependency will build is predicted to build even when
    /// its own cache entry matches, since its inputs are about to change.
    /// (At dispatch the policy decides again on the real inputs.)
    #[test]
    fn classify_predicts_build_downstream_of_a_change() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = crate::build_context::BuildContext::new();
        // The mtime cache is CWD-relative; keep parallel tests apart.
        ctx.set_mtime_check(false);
        let src = tmp.path().join("a.src");
        let mid = tmp.path().join("a.mid");
        std::fs::write(&src, "a").unwrap();
        std::fs::write(&mid, "m").unwrap();

        let mut g = BuildGraph::new();
        let producer = g
            .add_product(vec![src], vec![mid.clone()], "gen", None)
            .unwrap();
        let checker = g
            .add_product(vec![mid.clone()], vec![], "check", None)
            .unwrap();
        g.resolve_dependencies();

        // The checker has a matching PASS marker; the producer has nothing
        // cached, so it builds.
        let mid_checksum =
            crate::checksum::combined_input_checksum(&ctx, std::slice::from_ref(&mid)).unwrap();
        let marker_key = g
            .get_product(checker)
            .unwrap()
            .descriptor_key(&mid_checksum);
        store.store_marker(&ctx, &marker_key).unwrap();

        let order = g.topological_sort().unwrap();
        let classification =
            classify_products(&ctx, &IncrementalPolicy, &g, &order, &store, false, 1);
        let action_of = |id: usize| {
            classification
                .products
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.action)
        };
        assert_eq!(action_of(producer), Some(ProductAction::Build));
        assert_eq!(action_of(checker), Some(ProductAction::Build));
        assert_eq!(
            IncrementalPolicy.classify(
                &ctx,
                g.get_product(checker).unwrap(),
                &store,
                &mid_checksum,
                false
            ),
            ProductAction::Skip,
            "the policy alone, on unchanged inputs, would skip it"
        );
    }

    /// The threaded walk gives the one-thread answer: a level large enough
    /// to be split across threads still sees which dependencies change, and
    /// the products come back in `order`.
    #[test]
    fn parallel_classify_matches_the_one_thread_walk() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = crate::build_context::BuildContext::new();
        ctx.set_mtime_check(false);

        // 300 producer -> checker pairs. Even pairs are fully cached (both
        // skip); odd pairs have no cache entry for the producer, so it
        // builds and its checker is predicted to build too.
        let mut g = BuildGraph::new();
        let mut pairs = Vec::new();
        for i in 0..300 {
            let src = tmp.path().join(format!("{i}.src"));
            let mid = tmp.path().join(format!("{i}.mid"));
            std::fs::write(&src, format!("s{i}")).unwrap();
            std::fs::write(&mid, format!("m{i}")).unwrap();
            let producer = g
                .add_product(vec![src.clone()], vec![mid.clone()], "gen", None)
                .unwrap();
            let checker = g
                .add_product(vec![mid.clone()], vec![], "check", None)
                .unwrap();
            pairs.push((i, producer, checker, src, mid));
        }
        g.resolve_dependencies();
        for (i, producer, checker, src, mid) in &pairs {
            let mid_sum =
                crate::checksum::combined_input_checksum(&ctx, std::slice::from_ref(mid)).unwrap();
            let checker_key = g.get_product(*checker).unwrap().descriptor_key(&mid_sum);
            store.store_marker(&ctx, &checker_key).unwrap();
            if i % 2 == 0 {
                let src_sum =
                    crate::checksum::combined_input_checksum(&ctx, std::slice::from_ref(src))
                        .unwrap();
                let producer_key = g.get_product(*producer).unwrap().descriptor_key(&src_sum);
                store.store_marker(&ctx, &producer_key).unwrap();
            }
        }

        let order = g.topological_sort().unwrap();
        let one = classify_products(&ctx, &IncrementalPolicy, &g, &order, &store, false, 1);
        let many = classify_products(&ctx, &IncrementalPolicy, &g, &order, &store, false, 8);
        let summary = |c: &Classification| -> Vec<(usize, ProductAction, bool)> {
            c.products
                .iter()
                .map(|p| (p.id, p.action, p.dep_changed))
                .collect()
        };
        assert_eq!(summary(&one), summary(&many));
        assert_eq!(
            many.products.iter().map(|p| p.id).collect::<Vec<_>>(),
            order,
            "products come back in order"
        );
        assert_eq!(
            (many.skip_count, many.restore_count, many.build_count),
            (300, 0, 300)
        );
        for (i, _, checker, _, _) in &pairs {
            let c = many.products.iter().find(|p| p.id == *checker).unwrap();
            assert_eq!(c.dep_changed, i % 2 == 1, "pair {i}");
        }
    }

    /// Levels put every product strictly above its dependencies.
    #[test]
    fn dependency_levels_follow_the_deepest_dependency() {
        let mut graph = BuildGraph::new();
        let first = graph
            .add_product(vec!["a.src".into()], vec!["a.o".into()], "cc", None)
            .unwrap();
        let second = graph
            .add_product(vec!["a.o".into()], vec!["b.o".into()], "cc", None)
            .unwrap();
        let both = graph
            .add_product(
                vec!["a.o".into(), "b.o".into()],
                vec!["c.o".into()],
                "cc",
                None,
            )
            .unwrap();
        let alone = graph
            .add_product(vec!["d.src".into()], vec!["d.o".into()], "cc", None)
            .unwrap();
        graph.resolve_dependencies();
        let order = graph.topological_sort().unwrap();
        let ids = |level: &Vec<(usize, usize)>| -> Vec<usize> {
            let mut ids: Vec<usize> = level.iter().map(|&(_, id)| id).collect();
            ids.sort_unstable();
            ids
        };
        let levels = dependency_levels(&graph, &order);
        let mut roots = vec![first, alone];
        roots.sort_unstable();
        assert_eq!(levels.len(), 3);
        assert_eq!(ids(&levels[0]), roots);
        assert_eq!(ids(&levels[1]), vec![second]);
        assert_eq!(ids(&levels[2]), vec![both]);
    }

    /// Every product is handed out exactly once — a dropped product would
    /// silently never build.
    #[test]
    fn ready_tracker_hands_out_every_product_once() {
        let mut g = BuildGraph::new();
        g.add_product(vec!["a.src".into()], vec!["a.o".into()], "cc", None)
            .unwrap();
        g.add_product(vec!["a.o".into()], vec!["b.o".into()], "cc", None)
            .unwrap();
        g.add_product(vec!["free.src".into()], vec!["free.o".into()], "cc", None)
            .unwrap();
        g.resolve_dependencies();

        let mut tracker = ReadyTracker::new(&g, &HashSet::new(), &no_runs);
        let mut handed_out: Vec<usize> = Vec::new();
        loop {
            let wave = tracker.take_ready();
            if wave.is_empty() {
                break;
            }
            for &id in &wave {
                tracker.finish(&g, id);
            }
            handed_out.extend(wave);
        }
        handed_out.sort_unstable();
        assert_eq!(handed_out, vec![0, 1, 2]);
    }

    /// A held processor's products go out together: `check_gen` waits for
    /// the generator, so `check_src`, ready from the start, is kept back
    /// until `gen` finishes, and both are handed out in one wave. A product
    /// of another processor is not held, and a recount keeps the hold.
    #[test]
    fn ready_tracker_holds_a_batching_checker_for_its_last_product() {
        let mut g = BuildGraph::new();
        let generator = g
            .add_product(vec!["b.src".into()], vec!["b.gen".into()], "gen", None)
            .unwrap();
        let check_src = g
            .add_product(vec!["a.src".into()], vec![], "check", None)
            .unwrap();
        let check_gen = g
            .add_product(vec!["b.gen".into()], vec![], "check", None)
            .unwrap();
        let other = g
            .add_product(vec!["c.src".into()], vec!["c.o".into()], "cc", None)
            .unwrap();
        g.resolve_dependencies();

        let held: HashSet<String> = ["check".to_string()].into();
        let mut tracker = ReadyTracker::new(&g, &held, &no_runs);
        tracker.recount(&g);
        assert_eq!(
            tracker.take_ready(),
            vec![generator, other],
            "check_src is held while check_gen waits"
        );
        assert_eq!(tracker.take_ready(), Vec::<usize>::new());
        tracker.finish(&g, generator);
        assert_eq!(
            tracker.take_ready(),
            vec![check_src, check_gen],
            "the whole group goes out at once"
        );
        tracker.finish(&g, other);
        tracker.finish(&g, check_src);
        tracker.finish(&g, check_gen);
        assert_eq!(tracker.in_flight, 0);
    }

    /// Results come back in item order whatever the grain, and a grain of
    /// one gives a handful of items a thread each: what classifying
    /// against a remote cache needs, where the default grain of 64 would
    /// keep a wave of twenty round trips on one thread.
    #[test]
    fn map_in_parallel_honours_the_grain() {
        let items: Vec<usize> = (0..6).collect();
        let on = |grain: usize| -> (Vec<usize>, usize) {
            // Slow enough that no one thread takes every item before the
            // others have started.
            let results = map_in_parallel(&items, 4, grain, |&i| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                (i * 2, std::thread::current().id())
            });
            let threads: HashSet<_> = results.iter().map(|(_, thread)| *thread).collect();
            (
                results.iter().map(|(doubled, _)| *doubled).collect(),
                threads.len(),
            )
        };
        let (fine, fine_threads) = on(1);
        let (coarse, coarse_threads) = on(MIN_ITEMS_PER_THREAD);
        assert_eq!(fine, [0, 2, 4, 6, 8, 10]);
        assert_eq!(coarse, fine);
        assert!(fine_threads > 1, "a grain of one spreads six items out");
        assert_eq!(coarse_threads, 1, "six local items stay on one thread");
        assert!(!on(0).0.is_empty(), "a grain of zero is taken as one");
    }

    /// A thread that drew a slow item does not keep a fixed share of the
    /// list: the others take what is left while it is busy.
    #[test]
    fn map_in_parallel_hands_items_out_as_threads_free_up() {
        let items: Vec<usize> = (0..40).collect();
        let results = map_in_parallel(&items, 2, 1, |&i| {
            if i == 0 {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            (i, std::thread::current().id())
        });
        assert_eq!(
            results.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            items,
            "results in item order"
        );
        let slow = results[0].1;
        let by_the_slow_thread = results.iter().filter(|(_, t)| *t == slow).count();
        assert!(
            by_the_slow_thread < 20,
            "the thread stuck on item 0 took {by_the_slow_thread} of 40 items; a fixed half would be 20"
        );
    }

    /// A panic in the mapped function reaches the caller with its message.
    #[test]
    fn map_in_parallel_reraises_a_panic_with_its_message() {
        let items: Vec<usize> = (0..4).collect();
        let panic = std::panic::catch_unwind(|| {
            map_in_parallel(&items, 4, 1, |&i| {
                assert!(i != 2, "item {i} cannot be classified");
                i
            })
        })
        .expect_err("the panic is raised again");
        let message = panic
            .downcast_ref::<String>()
            .expect("the original payload");
        assert!(message.contains("item 2 cannot be classified"), "{message}");
    }

    /// A store that pulls from a remote cache is classified one product
    /// per thread; a local-only store in chunks.
    #[test]
    fn classify_grain_follows_the_remote_cache() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("local")).expect("create the local store");
        let local = ObjectStore::new_in(&dir.path().join("local"));
        assert_eq!(classify_grain(&local), MIN_ITEMS_PER_THREAD);
        let remote = ObjectStore::new_with_remote(
            &dir.path().join("cache"),
            "db.redb",
            &dir.path().join("remote"),
        );
        assert_eq!(classify_grain(&remote), 1);
    }

    /// The products of a run go out together: `atom` is ready from the
    /// start but waits for `page`, and the two are one wave.
    #[test]
    fn ready_tracker_dispatches_a_run_as_one_wave() {
        let mut g = BuildGraph::new();
        let info = g
            .add_product(
                vec![".git/HEAD".into()],
                vec!["info.toml".into()],
                "info",
                None,
            )
            .unwrap();
        let atom = g
            .add_product(
                vec!["post.md".into()],
                vec!["_site/atom.xml".into()],
                "site",
                None,
            )
            .unwrap();
        let page = g
            .add_product(
                vec!["info.toml".into(), "about.md".into()],
                vec!["_site/about.html".into()],
                "site",
                None,
            )
            .unwrap();
        let feed = g
            .add_product(
                vec!["_site/atom.xml".into()],
                vec!["feed.xml".into()],
                "feed",
                None,
            )
            .unwrap();
        g.resolve_dependencies();

        let mut tracker = ReadyTracker::new(&g, &HashSet::new(), &site_run);
        tracker.check_runs(&g).unwrap();
        assert_eq!(tracker.take_ready(), vec![info], "atom waits for page");
        tracker.recount(&g);
        assert_eq!(
            tracker.take_ready(),
            Vec::<usize>::new(),
            "a recount keeps the wait"
        );
        tracker.finish(&g, info);
        assert_eq!(tracker.take_ready(), vec![atom, page]);
        tracker.finish(&g, atom);
        assert_eq!(tracker.take_ready(), vec![feed]);
        tracker.finish(&g, page);
        tracker.finish(&g, feed);
        assert_eq!(tracker.in_flight, 0);
    }

    /// A run whose products feed each other through another product cannot
    /// be one run of the tool, and is refused by name.
    #[test]
    fn a_run_that_feeds_itself_is_refused() {
        let mut g = BuildGraph::new();
        g.add_product(
            vec!["a.md".into()],
            vec!["_site/a.html".into()],
            "site",
            None,
        )
        .unwrap();
        g.add_product(
            vec!["_site/a.html".into()],
            vec!["index.toml".into()],
            "index",
            None,
        )
        .unwrap();
        g.add_product(
            vec!["index.toml".into()],
            vec!["_site/b.html".into()],
            "site",
            None,
        )
        .unwrap();
        g.resolve_dependencies();

        let tracker = ReadyTracker::new(&g, &HashSet::new(), &site_run);
        let err = tracker.check_runs(&g).unwrap_err().to_string();
        assert!(
            err.contains("depends on its own products") && err.contains("[site] _site/"),
            "{err}"
        );
    }

    /// A product planned from another file of the same run is refused too.
    #[test]
    fn a_run_product_planned_from_its_own_run_is_refused() {
        let mut g = BuildGraph::new();
        g.add_product(
            vec!["a.md".into()],
            vec!["_site/a.html".into()],
            "site",
            None,
        )
        .unwrap();
        g.add_product(
            vec!["_site/a.html".into()],
            vec!["_site/b.html".into()],
            "site",
            None,
        )
        .unwrap();
        g.resolve_dependencies();

        let tracker = ReadyTracker::new(&g, &HashSet::new(), &site_run);
        let err = tracker.check_runs(&g).unwrap_err().to_string();
        assert!(
            err.contains("[site] _site/b.html is planned from [site] _site/a.html"),
            "{err}"
        );
    }

    /// Two runs that do not feed each other, and a run fed by an ordinary
    /// product, pass the check.
    #[test]
    fn independent_runs_pass_the_check() {
        let mut g = BuildGraph::new();
        g.add_product(vec!["x".into()], vec!["gen.md".into()], "gen", None)
            .unwrap();
        g.add_product(
            vec!["gen.md".into()],
            vec!["_site/a.html".into()],
            "site",
            None,
        )
        .unwrap();
        g.add_product(
            vec!["b.md".into()],
            vec!["_site/b.html".into()],
            "site",
            None,
        )
        .unwrap();
        g.add_product(
            vec!["_site/b.html".into()],
            vec!["b.min".into()],
            "min",
            None,
        )
        .unwrap();
        g.resolve_dependencies();
        let tracker = ReadyTracker::new(&g, &HashSet::new(), &site_run);
        tracker.check_runs(&g).unwrap();
    }

    /// Only direct dependencies count as failed here — transitive failure
    /// propagates as each skipped product is itself marked failed before its
    /// dependents are dispatched.
    #[test]
    fn failed_dependency_is_direct_only() {
        let mut g = BuildGraph::new();
        let a = g
            .add_product(vec!["a.src".into()], vec!["a.o".into()], "cc", None)
            .unwrap();
        let b = g
            .add_product(vec!["a.o".into()], vec!["b.o".into()], "cc", None)
            .unwrap();
        let c = g
            .add_product(vec!["b.o".into()], vec!["c.o".into()], "cc", None)
            .unwrap();
        g.resolve_dependencies();

        let failed: HashSet<usize> = [a].into();
        assert!(
            has_failed_dependency(&g, b, &failed),
            "b directly depends on failed a"
        );
        assert!(
            !has_failed_dependency(&g, c, &failed),
            "c depends on a only through b; direct check must not see it"
        );
        assert!(
            !has_failed_dependency(&g, a, &failed),
            "a has no dependencies"
        );
    }
}
