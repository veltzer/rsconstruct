use anyhow::{Context, Result};
use indicatif::ProgressBar;
use parking_lot::{Condvar, Mutex, RwLock};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Instant;

use crate::color;
use crate::errors;
use crate::graph::{BuildGraph, Product};
use crate::invocation::Invocation;
use crate::json_output;
use crate::object_store::ObjectStore;
use crate::progress;
use crate::stats::{BuildStats, ProductTiming};

use super::{
    Classification, Executor, GraphRefresh, HandlerContext, LevelWork, PreCheckResult,
    ProductAction, ReadyTracker, RestoreOutcome, SharedState, WorkItem,
};

/// The product failures of a fail-fast build (no `--keep-going`): one
/// message per failed product, each `[processor] product: error`, in the
/// order they were recorded.
///
/// Without `--keep-going` nothing is printed when a product fails; the
/// failures are reported once, together, as the build's error. Products run
/// in parallel, so a level can fail several products before the stop takes
/// effect, and returning only the first (as the executor once did) lost the
/// others entirely. Keeping them in one error rather than printing each as
/// it happens keeps the fail-fast output as it was: the failures appear once,
/// at the end, next to the exit status — and lets the JSON summary list them
/// individually.
#[derive(Debug)]
pub struct BuildFailures {
    pub messages: Vec<String>,
    /// What the build did before it stopped, for the JSON summary: a
    /// fail-fast build that ran 500 products and failed one used to report
    /// zero of each.
    pub processed: usize,
    pub skipped: usize,
    pub restored: usize,
}

impl std::fmt::Display for BuildFailures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.messages.as_slice() {
            [single] => f.write_str(single),
            many => {
                writeln!(f, "{} products failed:", many.len())?;
                f.write_str(&many.join("\n"))
            }
        }
    }
}

impl std::error::Error for BuildFailures {}

/// Compute the effective `max_jobs` for a processor instance. The config
/// field is capped by the plugin's static `max_jobs_cap`; `None` on either
/// side means no limit on that side.
fn effective_max_jobs(name: &str, proc: &dyn crate::processor::Processor) -> Option<usize> {
    let plugin = crate::registries::processor::find_plugin(name);
    let user_set = proc.scan_config().max_jobs;
    let static_cap = plugin.and_then(|p| p.max_jobs_cap);
    match (user_set, static_cap) {
        (Some(c), Some(m)) => Some(c.min(m)),
        (Some(c), None) => Some(c),
        (None, Some(m)) => Some(m),
        (None, None) => None,
    }
}

/// Compute the effective `supports_batch` for a processor instance: the
/// plugin's static capability flag must be true, AND the user config must
/// request batching.
fn effective_supports_batch(name: &str, proc: &dyn crate::processor::Processor) -> bool {
    let plugin_ok =
        crate::registries::processor::find_plugin(name).is_some_and(|p| p.supports_batch);
    let batching = proc.scan_config().batching;
    plugin_ok && (batching.batch || batching.batch_by_dir)
}

/// Whether a processor instance batches per directory (`batch_by_dir`): the
/// plugin can batch and the user config asks for it.
fn effective_batch_by_dir(name: &str, proc: &dyn crate::processor::Processor) -> bool {
    effective_supports_batch(name, proc) && proc.scan_config().batching.batch_by_dir
}

/// Split `items` into one group per directory that directly contains the
/// item's file (`path_of`), in directory order, each group keeping the input
/// order. Never mixes directories and never splits one.
fn group_by_dir<T>(items: Vec<T>, path_of: impl Fn(&T) -> &Path) -> Vec<Vec<T>> {
    let mut groups: BTreeMap<PathBuf, Vec<T>> = BTreeMap::new();
    for item in items {
        let dir = path_of(&item)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        groups.entry(dir).or_default().push(item);
    }
    groups.into_values().collect()
}

/// Chunk size for one batch group. `0` means no limit — the whole group in
/// one chunk. Batching disabled (`batch_size: None`) never forms batch
/// groups (see [`should_batch`]), so this only sees explicit sizes. Never
/// returns 0 — `chunks(0)` panics.
fn batch_chunk_size(batch_size: usize, n_items: usize) -> usize {
    if batch_size == 0 {
        n_items.max(1)
    } else {
        batch_size
    }
}

/// Chunk size that splits `n_items` products of a sandboxed non-batching
/// builtin into `children` children (`[build] sandbox_builtin_children`, 0 =
/// one per parallel job). Never returns 0 — `chunks(0)` panics.
fn child_chunk_size(children: usize, parallel: usize, n_items: usize) -> usize {
    let children = if children == 0 { parallel } else { children };
    n_items.div_ceil(children.max(1)).max(1)
}

/// Whether a processor's items take the batch path. Batching requires an
/// explicit batch size (`batch_size: None` disables it entirely), a
/// processor that supports it, and more than one item actually rebuilding.
const fn should_batch(batching_enabled: bool, supports_batch: bool, rebuild_count: usize) -> bool {
    batching_enabled && supports_batch && rebuild_count > 1
}

/// One piece of work for a worker: a single product, a chunk of one
/// batching processor's products run in one tool invocation, or the
/// products one run of a tool writes (`Processor::run_of`).
enum Unit {
    Single(WorkItem),
    Batch {
        processor: String,
        items: Vec<WorkItem>,
    },
    Run {
        processor: String,
        items: Vec<WorkItem>,
    },
}

impl Unit {
    fn processor(&self) -> &str {
        match self {
            Self::Single(item) => &item.product.processor,
            Self::Batch { processor, .. } | Self::Run { processor, .. } => processor,
        }
    }

    fn product_ids(&self) -> Vec<usize> {
        match self {
            Self::Single(item) => vec![item.product_id],
            Self::Batch { items, .. } | Self::Run { items, .. } => {
                items.iter().map(|i| i.product_id).collect()
            }
        }
    }
}

/// The units waiting for a worker, and how many each processor has running.
struct QueueState {
    units: VecDeque<Unit>,
    running: HashMap<String, usize>,
    closed: bool,
}

/// Work shared by the worker pool. A worker takes the first unit whose
/// processor is below its `max_jobs` cap, so a capped processor never holds
/// a worker idle — the semaphores this replaces made a worker that picked
/// such a product block until a permit freed, while other work waited.
struct WorkQueue {
    state: Mutex<QueueState>,
    changed: Condvar,
}

impl WorkQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(QueueState {
                units: VecDeque::new(),
                running: HashMap::new(),
                closed: false,
            }),
            changed: Condvar::new(),
        }
    }

    fn push(&self, units: Vec<Unit>) {
        if units.is_empty() {
            return;
        }
        self.state.lock().units.extend(units);
        self.changed.notify_all();
    }

    /// Block until a unit can run under `caps`, and return it; `None` once
    /// the queue is closed.
    fn pop(&self, caps: &HashMap<String, usize>) -> Option<Unit> {
        let mut state = self.state.lock();
        loop {
            if state.closed {
                return None;
            }
            let runnable = state.units.iter().position(|unit| {
                caps.get(unit.processor()).is_none_or(|&cap| {
                    state.running.get(unit.processor()).copied().unwrap_or(0) < cap
                })
            });
            if let Some(index) = runnable {
                let unit = state.units.remove(index).expect("index from position");
                *state
                    .running
                    .entry(unit.processor().to_string())
                    .or_insert(0) += 1;
                drop(state);
                return Some(unit);
            }
            self.changed.wait(&mut state);
        }
    }

    /// A unit of `processor` finished: free its slot under the cap.
    fn done(&self, processor: &str) {
        let mut state = self.state.lock();
        if let Some(n) = state.running.get_mut(processor) {
            *n -= 1;
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Wake every worker and make `pop` return `None`; units still queued
    /// are dropped (the run is over or was stopped).
    fn close(&self) {
        self.state.lock().closed = true;
        self.changed.notify_all();
    }
}

/// Reports a unit's products as finished to the coordinator when dropped —
/// including when the unit panicked, so the coordinator is never left
/// waiting for products that will not report.
struct FinishOnDrop<'q> {
    ids: Vec<usize>,
    processor: String,
    queue: &'q WorkQueue,
    tx: mpsc::Sender<Vec<usize>>,
}

impl Drop for FinishOnDrop<'_> {
    fn drop(&mut self) {
        self.queue.done(&self.processor);
        let _ = self.tx.send(std::mem::take(&mut self.ids));
    }
}

/// Run a batch of `count` products, and when the batch panics, run each
/// product on its own instead, so that only a product whose own run
/// panics fails.
///
/// A panic in a batch names no product: it happened somewhere in the
/// processor's code for the whole chunk (reading the tool's report,
/// usually). Failing every product of the chunk with it, as used to
/// happen, blamed up to `batch_size` files for one file's trouble and hid
/// what the others would have reported. Run singly, each product gets its
/// own result, and the one that makes the processor panic is the one that
/// fails, with the panic's message and its own name on it.
///
/// A batch of one is not run again: its panic is already that product's.
fn isolate_batch_panic(
    proc_name: &str,
    count: usize,
    batch: impl FnOnce() -> Vec<anyhow::Result<()>>,
    single: impl Fn(usize) -> anyhow::Result<()>,
    display: impl Fn(usize) -> String,
) -> Vec<anyhow::Result<()>> {
    let panic =
        match errors::guard_panic(|| format!("[{proc_name}] batch of {count} products"), batch) {
            Ok(results) => return results,
            Err(e) => e,
        };
    if count == 1 {
        return vec![Err(panic)];
    }
    crate::output::warn(&format!(
        "{panic:#}; running its {count} products one at a time to find which one"
    ));
    (0..count)
        .map(|index| {
            errors::guard_panic(
                || format!("[{proc_name}] {}", display(index)),
                || single(index),
            )
            .and_then(|result| result)
        })
        .collect()
}

/// Remove existing output files before executing a product.
///
/// Cache objects are stored read-only to prevent corruption via hardlinks.
/// When a restored hardlink exists and a rebuild is needed, the tool cannot
/// overwrite the read-only file. Removing outputs first ensures the tool
/// can create fresh files.
///
/// For products with `output_dirs` (explicit stanzas), we do NOT wipe entire directories
/// because other processors may contribute files to the same directory. Instead,
/// we remove just the files recorded in this product's last tree descriptor
/// (falling back to creating empty dirs if there is no prior tree).
///
/// "Last" means the tree that is actually on disk, which is not the tree
/// under the current descriptor key: that key mixes in the new input
/// checksum, and on a real rebuild no descriptor exists for it yet. The
/// object store keeps a pointer from the product's `owner_key` to the
/// descriptor it last built or restored (`record_last_tree`), and that is
/// what names the files to unlink. Without it every rebuild after a
/// hardlink restore failed: sphinx and friends open their outputs for
/// writing in place, and a read-only cache hardlink refuses.
pub(super) fn remove_stale_outputs(
    product: &Product,
    object_store: &ObjectStore,
    input_checksum: &str,
) -> anyhow::Result<()> {
    for file in stale_outputs(product, object_store, input_checksum) {
        fs::remove_file(&file)
            .with_context(|| format!("Failed to remove stale output: {}", file.display()))?;
    }
    // Ensure output dirs still exist (the tool may assume they do)
    for output_dir in &product.output_dirs {
        fs::create_dir_all(output_dir.as_ref()).with_context(|| {
            format!(
                "Failed to create output directory: {}",
                output_dir.display()
            )
        })?;
    }
    Ok(())
}

/// The files [`remove_stale_outputs`] removes, without removing them: the
/// product's declared outputs, and for a tree product the files it owned
/// in its previous run, that exist on disk. A product that runs sandboxed
/// hands this list to the sandbox instead, which removes the files inside
/// its overlay (see `crate::sandbox::Spec::stale`).
pub(super) fn stale_outputs(
    product: &Product,
    object_store: &ObjectStore,
    input_checksum: &str,
) -> Vec<PathBuf> {
    let mut stale: BTreeSet<PathBuf> = BTreeSet::new();
    if !product.output_dirs.is_empty() {
        // A tree product: only files we owned in the previous run. Files
        // that belong to other processors (sharing the same directory) are
        // left alone and restored/rebuilt independently.
        let cache_key = product.descriptor_key(input_checksum);
        stale.extend(object_store.previous_tree_paths(&cache_key));
        match object_store.last_tree_key(&product.owner_key()) {
            Some(last_key) => stale.extend(object_store.previous_tree_paths(&last_key)),
            // No pointer: the outputs on disk predate the pointer table
            // (built by an older rsconstruct). Fall back to the one signature
            // a restore leaves behind that a tool cannot write over.
            None => stale.extend(restored_hardlinks_under(&product.output_dirs)),
        }
    }
    stale.extend(product.outputs.iter().cloned());
    stale.into_iter().filter(|file| file.exists()).collect()
}

/// Files under `dirs` that a hardlink restore put there: read-only and
/// sharing their inode with a cache object, so with a link count above one.
/// Nothing else in a build tree has both properties, and these are exactly
/// the files a rebuilding tool cannot open for writing.
fn restored_hardlinks_under(dirs: &[Arc<PathBuf>]) -> Vec<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    dirs.iter()
        .flat_map(|dir| {
            // This scan is a heuristic for outputs an older rsconstruct
            // left behind; a directory it cannot read is reported and
            // contributes no candidates, and the tool then fails on any
            // read-only file left in it.
            crate::object_store::walk_files(dir).unwrap_or_else(|e| {
                crate::output::warn(&format!(
                    "cannot look for restored hardlinks under {}: {e:#}",
                    dir.display()
                ));
                Vec::new()
            })
        })
        .filter(|file| {
            fs::metadata(file).is_ok_and(|m| m.permissions().readonly() && m.nlink() > 1)
        })
        .collect()
}

/// Per-processor progress counters shared across non-batch threads.
struct ProgressCounters {
    total_per_processor: Arc<HashMap<String, usize>>,
    current_per_processor: Arc<Mutex<HashMap<String, usize>>>,
}

/// Context shared by every worker for the whole run.
struct LevelContext<'b> {
    /// Read briefly by workers (who owns a path, when caching an
    /// `output_dirs` tree); written by the coordinator when re-analysis adds inputs. A
    /// worker runs its tool from its own copy of the product, never holding
    /// this lock.
    graph: &'b RwLock<BuildGraph>,
    object_store: &'b ObjectStore,
    timings: bool,
    shared: &'b SharedState,
    pb: &'b ProgressBar,
    build_start: Instant,
    /// The up-front prediction per product, used only to keep the progress
    /// bar (sized from it) honest when dispatch decides differently.
    predicted: &'b HashMap<usize, ProductAction>,
}

impl Executor<'_> {
    /// Execute all products in the graph that need rebuilding.
    ///
    /// `classification` is the up-front prediction from
    /// [`classify_products`](super::classify_products); it only sizes the
    /// progress bar. Each product's fate is decided when it is dispatched,
    /// after all its dependencies ran: its input checksum is taken then,
    /// and the policy classifies it against that. A dependency that rebuilt
    /// to identical bytes therefore leaves the product skippable, and the
    /// checksum the outputs are cached under is the one the product read.
    ///
    /// `refresh`, when given, runs as products complete (see
    /// [`GraphRefresh`]); the graph is mutable for its sake.
    pub fn execute(
        &self,
        graph: &mut BuildGraph,
        object_store: &ObjectStore,
        classification: &Classification,
        refresh: Option<&mut GraphRefresh<'_>>,
    ) -> Result<BuildStats> {
        let build_start = Instant::now();
        let order = graph.topological_sort()?;

        // Emit JSON build start event
        json_output::emit_build_start(order.len());

        let result = self.execute_parallel(graph, &order, object_store, classification, refresh);

        match result {
            Ok(mut stats) => {
                stats.total_duration = build_start.elapsed();

                // Emit JSON build summary. The total is every product of
                // the graph, so what an interrupted build never reached
                // shows as `not_run` instead of going missing.
                let ended = stats.total_processed()
                    + stats.total_skipped()
                    + stats.total_restored()
                    + stats.failed_count
                    + stats.blocked_count;
                json_output::emit_build_summary(
                    json_output::BuildCounts {
                        total: ended.max(graph.products().len()),
                        success: stats.total_processed(),
                        failed: stats.failed_count,
                        blocked: stats.blocked_count,
                        skipped: stats.total_skipped(),
                        restored: stats.total_restored(),
                        interrupted: self.is_interrupted(),
                    },
                    stats.total_duration,
                    &stats.failed_messages,
                );

                Ok(stats)
            }
            Err(e) => {
                // Emit JSON build summary even on failure. A fail-fast
                // build's error carries its product failures one by one;
                // any other error is the build's single failure.
                let duration = build_start.elapsed();
                let failures = e.downcast_ref::<BuildFailures>();
                let messages: Vec<String> = failures.map_or_else(
                    || vec![format!("{e:#}")],
                    |failures| failures.messages.clone(),
                );
                let (processed, skipped, restored) =
                    failures.map_or((0, 0, 0), |f| (f.processed, f.skipped, f.restored));
                json_output::emit_build_summary(
                    json_output::BuildCounts {
                        total: order.len(),
                        success: processed,
                        failed: messages.len(),
                        blocked: 0,
                        skipped,
                        restored,
                        interrupted: self.is_interrupted(),
                    },
                    duration,
                    &messages,
                );
                Err(e)
            }
        }
    }

    /// The per-processor product totals the progress display counts against.
    fn progress_counters(graph: &BuildGraph, order: &[usize]) -> ProgressCounters {
        let mut total_per_processor: HashMap<String, usize> = HashMap::new();
        for &product_id in order {
            let product = graph
                .get_product(product_id)
                .expect(errors::INVALID_PRODUCT_ID);
            *total_per_processor
                .entry(product.processor.clone())
                .or_insert(0) += 1;
        }

        ProgressCounters {
            total_per_processor: Arc::new(total_per_processor),
            current_per_processor: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// The state the worker threads share for one run, all of it empty.
    fn shared_state(global_total: usize) -> SharedState {
        SharedState {
            stats: Arc::new(Mutex::new(HashMap::new())),
            errors: Arc::new(Mutex::new(Vec::new())),
            failed_products: Arc::new(Mutex::new(HashSet::new())),
            blocked: Arc::new(AtomicUsize::new(0)),
            failed_messages: Arc::new(Mutex::new(Vec::new())),
            changed: Arc::new(Mutex::new(Vec::new())),
            attempted: Arc::new(Mutex::new(HashSet::new())),
            ended: Arc::new(Mutex::new(HashSet::new())),
            global_current: Arc::new(AtomicUsize::new(0)),
            global_total,
        }
    }

    /// Execute products in parallel as their dependencies allow.
    ///
    /// A coordinator (this thread) tracks which products are ready —
    /// every dependency finished — and a pool of exactly `parallel` workers
    /// runs them. Whenever products become ready, the coordinator prepares
    /// them together (checksum and policy decision at dispatch, failed
    /// dependencies, batch grouping) and queues them as units: one product,
    /// or a chunk of a batching processor's products run in one invocation.
    /// A finished unit makes its dependents ready at once; nothing waits
    /// for unrelated products, as a level barrier used to make it.
    ///
    /// `-j` is the number of workers, so it caps everything, batch units
    /// included; a processor's `max_jobs` caps how many of its units run at
    /// once.
    fn execute_parallel(
        &self,
        graph: &mut BuildGraph,
        order: &[usize],
        object_store: &ObjectStore,
        classification: &Classification,
        refresh: Option<&mut GraphRefresh<'_>>,
    ) -> Result<BuildStats> {
        let build_start = Instant::now();
        let keep_going = self.run.keep_going;
        let predicted: HashMap<usize, ProductAction> = classification
            .products
            .iter()
            .map(|c| (c.id, c.action))
            .collect();

        // Count total products per processor for progress display
        let counters = Self::progress_counters(graph, order);
        let global_total = order.len();

        // Use the caller-provided classification for progress bar sizing.
        let work_count = classification.restore_count + classification.build_count;

        // Create progress bar sized to actual work (excludes instant skips)
        let pb = progress::create_bar(
            work_count as u64,
            self.verbose || json_output::is_json_mode() || crate::runtime_flags::quiet(),
        );

        let shared = Self::shared_state(global_total);

        // max_jobs caps, enforced by the queue when it hands out units.
        let caps: HashMap<String, usize> = self
            .processors
            .iter()
            .filter_map(|(name, proc)| {
                effective_max_jobs(name, proc.as_ref()).map(|max| (name.clone(), max))
            })
            .collect();

        // The graph goes behind a lock for the run (see LevelContext::graph)
        // and comes back afterwards.
        let graph_lock = RwLock::new(std::mem::take(graph));
        let queue = WorkQueue::new();
        let (tx, rx) = mpsc::channel::<Vec<usize>>();
        let lctx = LevelContext {
            graph: &graph_lock,
            object_store,
            timings: self.run.timings,
            shared: &shared,
            pb: &pb,
            build_start,
            predicted: &predicted,
        };

        let result = thread::scope(|s| -> Result<()> {
            let tx = tx;
            for n in 0..self.parallel.max(1) {
                let tx = tx.clone();
                let (queue, caps, lctx, counters) = (&queue, &caps, &lctx, &counters);
                // A large stack, so a deeply nested input file fails its
                // product in a builtin parser instead of overflowing the
                // stack, which aborts the process ([build] worker_stack_mib).
                let spawned = thread::Builder::new()
                    .name(format!("rsconstruct-worker-{n}"))
                    .stack_size(self.worker_stack_bytes)
                    .spawn_scoped(s, move || {
                        while let Some(unit) = queue.pop(caps) {
                            let _finished = FinishOnDrop {
                                ids: unit.product_ids(),
                                processor: unit.processor().to_string(),
                                queue,
                                tx: tx.clone(),
                            };
                            self.run_unit(unit, lctx, counters);
                        }
                    });
                if let Err(e) = spawned {
                    // Release the workers already started, or the scope
                    // waits for them forever.
                    queue.close();
                    return Err(anyhow::Error::from(e).context(format!(
                        "Failed to start build worker thread {n} with a {} MiB stack \
                         ([build] worker_stack_mib)",
                        self.worker_stack_bytes / (1024 * 1024)
                    )));
                }
            }
            // Only the workers hold senders now: if they all exit, the
            // coordinator's receive fails instead of waiting forever.
            drop(tx);
            let outcome = self.coordinate(&lctx, &queue, &rx, refresh);
            // Release the workers whatever happened, or the scope never ends.
            queue.close();
            outcome
        });
        *graph = graph_lock.into_inner();

        pb.finish_and_clear();
        self.report_products_not_run(graph, order, &shared);
        if self.is_interrupted() {
            crate::output::info(&color::yellow("Interrupted, saving progress..."));
        }
        // The coordinator itself failed (re-analysis of regenerated sources,
        // a scheduler stall). Products may have failed before that, and
        // their failures are only reported from the statistics collected
        // below, which this return skips: carry them on the error, or the
        // user sees the coordinator's error alone and never learns that a
        // product failed.
        if let Err(e) = result {
            let mut recorded: Vec<String> = shared
                .errors
                .lock()
                .iter()
                .map(|error| format!("{error:#}"))
                .collect();
            recorded.extend(shared.failed_messages.lock().iter().cloned());
            if recorded.is_empty() {
                return Err(e);
            }
            return Err(e.context(format!(
                "the build stopped on an error after {} product failure(s):\n  {}\nthe error that \
                 stopped it",
                recorded.len(),
                recorded.join("\n  ")
            )));
        }
        Self::remove_outputs_never_rebuilt(graph, object_store, classification, &shared)?;
        Self::collect_build_stats(shared, keep_going, self.is_interrupted())
    }

    /// Give every product the build never reached its completion event,
    /// with the status `not_run`, in build order: the build was
    /// interrupted, stopped on an error without `--keep-going`, or its
    /// coordinator failed. They used to be a number in the summary and
    /// nothing else, so a consumer of the stream knew how many products
    /// were left and not which.
    fn report_products_not_run(&self, graph: &BuildGraph, order: &[usize], shared: &SharedState) {
        let ended = shared.ended.lock();
        for id in order.iter().filter(|id| !ended.contains(id)) {
            let product = graph.get_product(*id).expect(errors::INVALID_PRODUCT_ID);
            json_output::emit_product_complete(
                &self.product_display(product),
                &product.processor,
                json_output::ProductStatus::NotRun,
                None,
                None,
            );
        }
    }

    /// Remove the outputs of every product that was predicted to change but
    /// never ran because the build was interrupted (Ctrl+C). Its inputs
    /// changed, so what is on disk is stale, and leaving it there would
    /// look like the build succeeded. Outputs used to be removed for every
    /// predicted change before the run started; removing them only now, for
    /// products that did not run, is what lets a product whose dependency
    /// rebuilt to identical bytes be skipped with its outputs intact.
    ///
    /// When a product failed, nothing is removed: the products that never
    /// ran are then the ones it blocked (its dependents, or everything left
    /// when the build stops on the error), and a failure must not cost them
    /// their outputs. The build is red, and the next build rebuilds them
    /// anyway, since their inputs still differ from what was built.
    fn remove_outputs_never_rebuilt(
        graph: &BuildGraph,
        object_store: &ObjectStore,
        classification: &Classification,
        shared: &SharedState,
    ) -> Result<()> {
        if !shared.failed_products.lock().is_empty() || !shared.errors.lock().is_empty() {
            return Ok(());
        }
        // Pick the products first, so the lock on `attempted` is not held
        // across the file removals.
        let never_rebuilt: Vec<_> = {
            let attempted = shared.attempted.lock();
            classification
                .products
                .iter()
                .filter(|c| c.action != ProductAction::Skip && !attempted.contains(&c.id))
                .collect()
        };
        for c in never_rebuilt {
            let product = graph.get_product(c.id).expect(errors::INVALID_PRODUCT_ID);
            remove_stale_outputs(product, object_store, &c.input_checksum)?;
        }
        Ok(())
    }

    /// The coordinator loop: hand ready products to the workers, record
    /// what they finish, and re-analyze as products complete. Returns when
    /// nothing is running and nothing is ready — every product ran, or the
    /// build stopped (an error without `--keep-going`, or Ctrl+C) and the
    /// running products drained.
    fn coordinate(
        &self,
        lctx: &LevelContext<'_>,
        queue: &WorkQueue,
        finished: &mpsc::Receiver<Vec<usize>>,
        mut refresh: Option<&mut GraphRefresh<'_>>,
    ) -> Result<()> {
        let (graph, object_store, shared) = (lctx.graph, lctx.object_store, lctx.shared);
        // Batching checkers run once over all their files (see
        // `ReadyTracker`); with batching off every product is its own
        // invocation and there is nothing to hold together.
        let held: HashSet<String> = if self.batch_size.is_some() {
            self.processors
                .iter()
                .filter(|(name, processor)| {
                    crate::registries::processor::processor_type_of(name)
                        == crate::processor::ProcessorType::Checker
                        && effective_supports_batch(name, processor.as_ref())
                })
                .map(|(name, _)| name.clone())
                .collect()
        } else {
            HashSet::new()
        };
        // One tool run writes every product of a run (see `ReadyTracker`).
        let run_of = |product: &Product| -> Option<String> {
            self.processors
                .get(&product.processor)
                .and_then(|processor| processor.run_of(product))
        };
        let mut tracker = ReadyTracker::new(&graph.read(), &held, &run_of);
        tracker.check_runs(&graph.read())?;
        loop {
            let stopping = self.should_stop(shared);
            if !stopping {
                let wave = tracker.take_ready();
                if !wave.is_empty() {
                    let mut work =
                        self.prepare_level_work(&graph.read(), &wave, object_store, shared);
                    // A product that skips does no work: settle it here
                    // rather than queue it. Through the queue every skip
                    // cost a worker hand-off, a completion message and
                    // their allocations, and on a build where most
                    // products skip, the workers spent their time
                    // contending for the allocator and the shared locks
                    // instead (a no-op build of 18k products lost ~100 ms
                    // to it). Settled products are finished below.
                    for item in work.take_skips() {
                        self.try_skip_or_restore(&item, &item.product.processor, lctx);
                    }
                    let units = self.units_of(work);
                    let queued: HashSet<usize> = units.iter().flat_map(Unit::product_ids).collect();
                    // Products prepare settled without running — a failed
                    // dependency, an unreadable input — are finished now,
                    // which may make more products ready.
                    let g = graph.read();
                    for &id in wave.iter().filter(|id| !queued.contains(id)) {
                        tracker.finish(&g, id);
                    }
                    drop(g);
                    queue.push(units);
                    continue;
                }
            }
            if tracker.in_flight == 0 {
                // Nothing is running and nothing can start. Unless the
                // build is stopping, every product must have finished by
                // now: one that has not is waiting on something that will
                // never release it, and returning success here would
                // report a build that silently skipped it.
                let stuck = if stopping {
                    Vec::new()
                } else {
                    tracker.unfinished()
                };
                if stuck.is_empty() {
                    return Ok(());
                }
                let names: Vec<String> = graph
                    .read()
                    .products()
                    .iter()
                    .filter(|product| stuck.contains(&product.id))
                    .take(5)
                    .map(|product| {
                        // `display`, not `primary_input`: that panics on
                        // a product without inputs, and would replace this
                        // report with a panic.
                        format!("[{}] {}", product.processor, self.product_display(product))
                    })
                    .collect();
                anyhow::bail!(
                    "internal error: the scheduler stalled with {} product(s) never run, starting with: {}",
                    stuck.len(),
                    names.join("; ")
                );
            }

            // Wait for a unit to finish, then take every other report that
            // is already in.
            let mut done = finished
                .recv()
                .context("internal error: every worker exited with products in flight")?;
            while let Ok(more) = finished.try_recv() {
                done.extend(more);
            }
            let g = graph.read();
            for id in done {
                tracker.finish(&g, id);
            }
            drop(g);

            // Re-analysis of what the finished products regenerated, before
            // anything they feed is dispatched.
            let changed = std::mem::take(&mut *shared.changed.lock());
            if let Some(refresh) = refresh.as_deref_mut()
                && !changed.is_empty()
            {
                let mut g = graph.write();
                if refresh(&mut g, &changed).context("Failed to re-analyze regenerated sources")? {
                    // A new input may be the output of a product that has
                    // not run, which must now run first.
                    g.resolve_dependencies();
                    g.topological_sort()?;
                    tracker.recount(&g);
                    tracker.check_runs(&g)?;
                }
                drop(g);
            }
        }
    }

    /// Turn a prepared wave into units: each batch group's products that
    /// will run the tool become chunks of at most `batch_size` (run in
    /// parallel with each other, not one after another), and everything
    /// else — non-batching processors, and batching processors' products
    /// that skip or restore — becomes one unit per product.
    fn units_of(&self, work: LevelWork) -> Vec<Unit> {
        let LevelWork {
            batch_groups,
            non_batch_items,
            runs,
        } = work;
        let mut units: Vec<Unit> = non_batch_items.into_iter().map(Unit::Single).collect();
        units.extend(
            runs.into_iter()
                .map(|(processor, items)| Unit::Run { processor, items }),
        );
        let mut groups: Vec<(String, Vec<WorkItem>)> = batch_groups.into_iter().collect();
        groups.sort_by(|a, b| a.0.cmp(&b.0));
        for (processor, items) in groups {
            let (to_run, settled): (Vec<WorkItem>, Vec<WorkItem>) = items
                .into_iter()
                .partition(|item| item.action == ProductAction::Build);
            units.extend(settled.into_iter().map(Unit::Single));
            if self
                .processors
                .get(&processor)
                .is_some_and(|p| effective_batch_by_dir(&processor, p.as_ref()))
            {
                // One invocation per directory, whatever `batch_size` says.
                for items in group_by_dir(to_run, |item| item.product.primary_input()) {
                    units.push(Unit::Batch {
                        processor: processor.clone(),
                        items,
                    });
                }
                continue;
            }
            let chunk_size = if self.groups_children(&processor) {
                child_chunk_size(self.sandbox_builtin_children, self.parallel, to_run.len())
            } else {
                batch_chunk_size(
                    self.batch_size
                        .expect("batch groups only form when batching is enabled"),
                    to_run.len(),
                )
            };
            let mut to_run = to_run.into_iter().peekable();
            while to_run.peek().is_some() {
                let chunk: Vec<WorkItem> = to_run.by_ref().take(chunk_size).collect();
                units.push(Unit::Batch {
                    processor: processor.clone(),
                    items: chunk,
                });
            }
        }
        units
    }

    /// Run one unit on a worker.
    fn run_unit(&self, unit: Unit, lctx: &LevelContext, counters: &ProgressCounters) {
        match unit {
            Unit::Single(item) => self.process_non_batch_chunk(
                std::slice::from_ref(&item),
                lctx,
                &counters.total_per_processor,
                &counters.current_per_processor,
            ),
            Unit::Batch { processor, items } => {
                self.process_batch_group(&processor, &items, lctx);
            }
            Unit::Run { processor, items } => self.process_run(&processor, &items, lctx, counters),
        }
    }

    /// Whether the stale outputs of `proc_name`'s products are removed by the
    /// sandbox, inside its overlay, instead of by the executor before the
    /// run: the processor runs sandboxed.
    fn sandbox_removes_stale(&self, proc_name: &str) -> bool {
        self.processors.get(proc_name).is_some_and(|p| {
            crate::sandbox::is_sandboxed(p.scan_config(), self.build_ctx.execution_model())
        })
    }

    /// Whether `proc_name` runs in a sandboxed child rsconstruct
    /// (`sandbox::execute_builtin`): a builtin processor, whose work is
    /// rsconstruct's own code, under the sandbox execution model. Natively,
    /// and for every processor that runs a tool, the processor executes in
    /// this process (its tool, if sandboxed, is wrapped on its own).
    fn runs_in_child(&self, proc_name: &str, processor: &dyn crate::processor::Processor) -> bool {
        crate::registries::processor::is_builtin(proc_name)
            && crate::sandbox::is_sandboxed(
                processor.scan_config(),
                self.build_ctx.execution_model(),
            )
    }

    /// Whether `proc_name`'s products are grouped into shared sandboxed
    /// children: a builtin that runs in a child ([`Self::runs_in_child`]) but
    /// does not batch. Natively such a processor checks each product in
    /// process at no start-up cost, so separate products are right; in the
    /// sandbox every child costs a bwrap and rsconstruct start-up, so its
    /// products are split into `[build] sandbox_builtin_children` children,
    /// each running `execute` on its share in turn. Independent of
    /// `batch_size`, which is about tools that take many files at once.
    fn groups_children(&self, proc_name: &str) -> bool {
        self.processors.get(proc_name).is_some_and(|p| {
            !effective_supports_batch(proc_name, p.as_ref())
                && self.runs_in_child(proc_name, p.as_ref())
        })
    }

    /// The tools `proc_name` may run, for the debug check on every command.
    /// None when it runs in a child: the command here is rsconstruct itself,
    /// and the child checks the processor's own commands.
    fn declared_tools(
        &self,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
    ) -> Option<Vec<String>> {
        (!self.runs_in_child(proc_name, processor)).then(|| processor.required_tools())
    }

    /// What running `items` of `proc_name` (one product, or a batch) is
    /// run for: the tools its processor declared, the sandbox its commands
    /// run in and the read trace they are watched under. Everything the
    /// processor runs for these products is handed this value.
    fn invocation<'i>(
        &'i self,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
        items: &[&WorkItem],
        lctx: &'i LevelContext<'_>,
    ) -> Invocation<'i> {
        Invocation::of_product(
            self.build_ctx,
            self.declared_tools(proc_name, processor),
            self.sandbox_spec(proc_name, processor, items, lctx.object_store),
            self.read_trace_spec(proc_name, processor, items),
        )
        .in_graph(lctx.graph)
    }

    /// Execute one product: in this process, or in a sandboxed child for a
    /// sandboxed builtin (see [`Self::runs_in_child`]).
    fn execute_product(
        &self,
        invocation: &Invocation<'_>,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
        product: &Product,
    ) -> anyhow::Result<()> {
        if self.runs_in_child(proc_name, processor) {
            let mut results = crate::sandbox::execute_builtin(
                invocation,
                &self.builtin_setup,
                proc_name,
                &[product],
                false,
            );
            return results.remove(0);
        }
        processor.execute(invocation, product)
    }

    /// Execute a batch, like [`Self::execute_product`]. In a child, a
    /// processor that does not batch runs `execute` on each product in turn
    /// (see [`Self::groups_children`]).
    fn execute_products(
        &self,
        invocation: &Invocation<'_>,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
        products: &[&Product],
    ) -> Vec<anyhow::Result<()>> {
        if self.runs_in_child(proc_name, processor) {
            return crate::sandbox::execute_builtin(
                invocation,
                &self.builtin_setup,
                proc_name,
                products,
                effective_supports_batch(proc_name, processor),
            );
        }
        processor.execute_batch(invocation, products)
    }

    /// The sandbox spec for running `items` of `proc_name` (one product, or a
    /// batch), or `None` when it runs natively: [`crate::sandbox::spec_for`]
    /// plus the stale outputs the sandbox removes before the tool starts.
    fn sandbox_spec(
        &self,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
        items: &[&WorkItem],
        object_store: &ObjectStore,
    ) -> Option<crate::sandbox::Spec> {
        let products: Vec<&Product> = items.iter().map(|item| &item.product).collect();
        let mut spec = crate::sandbox::spec_for(
            processor.scan_config(),
            self.build_ctx.execution_model(),
            &products,
            &processor.required_tools(),
        )?;
        if self.sandbox_removes_stale(proc_name) {
            spec.stale = items
                .iter()
                .flat_map(|item| stale_outputs(&item.product, object_store, &item.input_checksum))
                .collect();
        }
        Some(spec)
    }

    /// The undeclared-reads spec for running `items` of `proc_name`, or
    /// `None` when the report is off or the processor is a builtin, whose
    /// work is rsconstruct's own code, not a tool's.
    fn read_trace_spec(
        &self,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
        items: &[&WorkItem],
    ) -> Option<crate::read_trace::Spec> {
        if !self.build_ctx.reports_undeclared_reads()
            || crate::registries::processor::is_builtin(proc_name)
        {
            return None;
        }
        let products: Vec<&Product> = items.iter().map(|item| &item.product).collect();
        Some(crate::read_trace::spec_for(
            processor.scan_config(),
            &products,
            &processor.required_tools(),
        ))
    }

    /// A product is being dispatched: count it as attempted, and with
    /// `--explain` say what will be done with it and why.
    fn note_dispatch(&self, item: &WorkItem, lctx: &LevelContext) {
        lctx.shared.attempted.lock().insert(item.product_id);
        if self.explain {
            let action = self.policy.explain(
                self.build_ctx,
                &item.product,
                lctx.object_store,
                &item.input_checksum,
                self.run.force,
            );
            self.print_explain(&item.product, &action);
        }
    }

    /// Report a product as skipped.
    fn settle_skip(&self, item: &WorkItem, lctx: &LevelContext) {
        self.handle_skip(&item.product, lctx.shared);
        // The bar counts predicted work; a product predicted to change
        // that skips after all still has to tick it off.
        if lctx.predicted.get(&item.product_id) != Some(&ProductAction::Skip) {
            lctx.pb.inc(1);
        }
    }

    /// Put a clean product's outputs back from the cache, without reporting
    /// anything. Only called when the cache can supply them (see
    /// `settle_clean_after_run`), since what is on disk goes first.
    fn put_back(&self, item: &WorkItem, object_store: &ObjectStore) -> Result<()> {
        let product = &item.product;
        let key = product.descriptor_key(&item.input_checksum);
        remove_stale_outputs(product, object_store, &item.input_checksum)?;
        let restored = object_store.restore_from_descriptor(
            self.build_ctx,
            &key,
            &product.outputs,
            &product.output_dirs,
        )?;
        anyhow::ensure!(
            restored,
            "its outputs were in the cache a moment ago and can no longer be restored"
        );
        if product.has_output_dirs() {
            object_store.record_last_tree(&product.owner_key(), &key)?;
        }
        crate::checksum::forget_in_session(self.build_ctx, &product.outputs, &product.output_dirs);
        Ok(())
    }

    /// Run the tool of a run for `build`, retrying the whole run while a
    /// product of it fails: one run writes every file, so there is no
    /// retrying a part of it. `covered` is every product whose files the
    /// run may write. Returns one result per product of `build`.
    fn execute_run_with_retry(
        &self,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
        build: &[&WorkItem],
        covered: &[&WorkItem],
        lctx: &LevelContext,
    ) -> Vec<anyhow::Result<()>> {
        let products: Vec<&Product> = build.iter().map(|item| &item.product).collect();
        let invocation = self.invocation(proc_name, processor, covered, lctx);
        let max_attempts = 1 + self.retry;
        let mut attempt = 1;
        loop {
            let results = match errors::guard_panic(
                || format!("[{proc_name}] run of {} products", products.len()),
                || processor.execute_run(&invocation, &products),
            ) {
                Ok(results) => results,
                Err(e) => products
                    .iter()
                    .map(|_| Err(anyhow::anyhow!("{e:#}")))
                    .collect(),
            };
            assert_eq!(
                results.len(),
                products.len(),
                "execute_run returned {} results for {} products (processor: {proc_name})",
                results.len(),
                products.len(),
            );
            let failed = results.iter().any(Result::is_err);
            if failed && attempt < max_attempts && !self.is_interrupted() {
                crate::output::info(&format!(
                    "[{proc_name}] {} run of {} products (attempt {attempt}/{max_attempts}, retrying...)",
                    color::yellow("Retry:"),
                    products.len(),
                ));
                attempt += 1;
                continue;
            }
            if !failed && attempt > 1 {
                lctx.shared
                    .stats
                    .lock()
                    .entry(proc_name.to_string())
                    .or_default()
                    .flaky += 1;
                crate::output::info(&format!(
                    "[{proc_name}] {} run of {} products (passed on attempt {attempt})",
                    color::yellow("FLAKY:"),
                    products.len(),
                ));
            }
            return results;
        }
    }

    /// A run with nothing to build: restore what is to be restored and
    /// report the rest as skipped. Returns the products the cache turned
    /// out not to supply, which the tool must build after all; when there
    /// are any, the skips are left for after the run. `settled` receives
    /// the products restored (or failed) here.
    fn restore_without_run<'w>(
        &self,
        clean: &[&'w WorkItem],
        proc_name: &str,
        settled: &mut HashSet<usize>,
        lctx: &LevelContext,
    ) -> Vec<&'w WorkItem> {
        let mut build: Vec<&WorkItem> = Vec::new();
        for item in clean
            .iter()
            .filter(|item| item.action == ProductAction::Restore)
        {
            let ctx = Self::handler_context(item, proc_name, lctx);
            if let Err(e) =
                remove_stale_outputs(&item.product, lctx.object_store, &item.input_checksum)
            {
                self.handle_error(&ctx, &e, None);
                Self::inc_progress(lctx.pb, lctx.shared);
                settled.insert(item.product_id);
                continue;
            }
            match self.handle_restore(&ctx, lctx.object_store) {
                RestoreOutcome::Restored | RestoreOutcome::Failed => {
                    settled.insert(item.product_id);
                }
                RestoreOutcome::NotRestorable => build.push(item),
            }
        }
        if build.is_empty() {
            for item in clean
                .iter()
                .filter(|item| item.action == ProductAction::Skip)
            {
                self.settle_skip(item, lctx);
            }
        }
        build
    }

    /// Process one run unit: the products one run of a tool writes
    /// (`Processor::run_of`), handed out together.
    ///
    /// The tool runs at most once, for the products that need building. It
    /// writes the files of the run's clean products too, so those get their
    /// cached outputs back afterwards, whether the run passed or failed: a
    /// product whose inputs did not change keeps the bytes it had, and what
    /// reads it is not rebuilt because the tool wrote a timestamp
    /// differently. Only a clean product the cache cannot supply keeps the
    /// tool's copy, and is cached as built.
    fn process_run(
        &self,
        proc_name: &str,
        items: &[WorkItem],
        lctx: &LevelContext,
        counters: &ProgressCounters,
    ) {
        if self.should_stop(lctx.shared) {
            return;
        }
        let Some(processor) = self.processors.get(proc_name) else {
            return;
        };
        for item in items {
            self.note_dispatch(item, lctx);
        }
        let (mut build, clean): (Vec<&WorkItem>, Vec<&WorkItem>) = items
            .iter()
            .partition(|item| item.action == ProductAction::Build);
        // Restored before the run, and so already reported.
        let mut settled: HashSet<usize> = HashSet::new();
        if build.is_empty() {
            build = self.restore_without_run(&clean, proc_name, &mut settled, lctx);
            if build.is_empty() {
                return;
            }
        }
        if self.is_interrupted() {
            return;
        }
        let building: HashSet<usize> = build.iter().map(|item| item.product_id).collect();
        let clean: Vec<&WorkItem> = clean
            .into_iter()
            .filter(|item| !building.contains(&item.product_id))
            .collect();

        let product_refs: Vec<&Product> = build.iter().map(|item| &item.product).collect();
        for product in &product_refs {
            self.announce_product(
                product,
                lctx,
                &counters.total_per_processor,
                &counters.current_per_processor,
            );
            json_output::emit_product_start(&self.product_display(product), &product.processor);
        }
        let run_start = Instant::now();

        // The tool writes every file of the run, and cannot write over a
        // read-only hardlink a restore left. Sandboxed, the overlay removes
        // them (`sandbox_spec`); natively they are removed here.
        let covered: Vec<&WorkItem> = items.iter().collect();
        let cleared = if self.sandbox_removes_stale(proc_name) {
            Ok(())
        } else {
            covered.iter().try_for_each(|item| {
                remove_stale_outputs(&item.product, lctx.object_store, &item.input_checksum)
            })
        };
        let results = match cleared {
            Ok(()) => {
                self.execute_run_with_retry(proc_name, processor.as_ref(), &build, &covered, lctx)
            }
            Err(e) => build
                .iter()
                .map(|_| Err(anyhow::anyhow!("{e:#}")))
                .collect(),
        };
        let run_duration = run_start.elapsed();

        for (item, result) in build.iter().zip(results) {
            let ctx = Self::handler_context(item, proc_name, lctx);
            match result {
                Ok(()) => {
                    self.handle_success(&ctx, lctx.object_store, lctx.graph, None);
                }
                Err(_) if self.is_interrupted() => self.handle_interrupted(&ctx),
                Err(e) => self.handle_error(&ctx, &e, None),
            }
            Self::inc_progress(lctx.pb, lctx.shared);
        }
        for item in clean {
            self.settle_clean_after_run(item, proc_name, settled.contains(&item.product_id), lctx);
        }

        if lctx.timings {
            let timing = ProductTiming {
                display: format!("run ({} files)", product_refs.len()),
                processor: proc_name.to_string(),
                duration: run_duration,
                start_offset: Some(run_start.duration_since(lctx.build_start)),
            };
            let mut stats = lctx.shared.stats.lock();
            let proc_stats = stats.entry(proc_name.to_string()).or_default();
            proc_stats.duration += run_duration;
            proc_stats.product_timings.push(timing);
            drop(stats);
        }
    }

    /// After the tool run of its run: give a clean product its cached
    /// outputs back and report it as what it was — skipped or restored.
    /// `settled` says it was restored, and reported, before the run.
    ///
    /// The cache is asked before anything is touched. What the tool wrote
    /// may be exactly what the cache holds, and then nothing is done. A
    /// product the cache cannot supply keeps what the tool wrote and is
    /// cached as built; if the tool wrote nothing for it, it fails.
    fn settle_clean_after_run(
        &self,
        item: &WorkItem,
        proc_name: &str,
        settled: bool,
        lctx: &LevelContext,
    ) {
        use crate::object_store::{Access, Standing};
        let ctx = Self::handler_context(item, proc_name, lctx);
        let product = &item.product;
        // The tool wrote these files (or they were removed for it): what
        // the session remembers of them is from before.
        crate::checksum::forget_in_session(self.build_ctx, &product.outputs, &product.output_dirs);
        let standing = lctx.object_store.standing(
            self.build_ctx,
            &product.descriptor_key(&item.input_checksum),
            &product.outputs,
            Access::Build,
        );
        match standing {
            Standing::Current => {
                if !settled {
                    if item.action == ProductAction::Restore {
                        // Missing before the run, there now.
                        lctx.shared.changed.lock().push(item.product_id);
                    }
                    self.settle_skip(item, lctx);
                }
            }
            Standing::Restorable(_) if item.action == ProductAction::Restore && !settled => {
                if let Err(e) =
                    remove_stale_outputs(product, lctx.object_store, &item.input_checksum)
                {
                    self.handle_error(&ctx, &e, None);
                    Self::inc_progress(lctx.pb, lctx.shared);
                    return;
                }
                if matches!(
                    self.handle_restore(&ctx, lctx.object_store),
                    RestoreOutcome::NotRestorable
                ) {
                    let e = anyhow::anyhow!(
                        "its outputs were in the cache a moment ago and can no longer be restored"
                    );
                    self.handle_error(&ctx, &e, None);
                    Self::inc_progress(lctx.pb, lctx.shared);
                }
            }
            Standing::Restorable(_) => match self.put_back(item, lctx.object_store) {
                Ok(()) => {
                    if !settled {
                        self.settle_skip(item, lctx);
                    }
                }
                Err(e) => {
                    self.handle_error(&ctx, &e, None);
                    Self::inc_progress(lctx.pb, lctx.shared);
                }
            },
            // The cache cannot supply it: what the tool wrote is its output.
            Standing::NoEntry | Standing::Lost(_) => {
                if self.is_interrupted() {
                    self.handle_interrupted(&ctx);
                } else if product.outputs.iter().all(|output| output.is_file()) {
                    self.handle_success(&ctx, lctx.object_store, lctx.graph, None);
                } else {
                    let e = anyhow::anyhow!(
                        "its outputs are not in the cache, and the run of its tool did not \
                         write them"
                    );
                    self.handle_error(&ctx, &e, None);
                }
                Self::inc_progress(lctx.pb, lctx.shared);
            }
        }
    }

    fn handler_context<'b>(
        item: &'b WorkItem,
        proc_name: &'b str,
        lctx: &'b LevelContext,
    ) -> HandlerContext<'b> {
        HandlerContext {
            product: &item.product,
            id: item.product_id,
            input_checksum: &item.input_checksum,
            proc_name,
            shared: lctx.shared,
            pb: lctx.pb,
        }
    }

    /// Pre-check a work item: handle explain, skip-if-unchanged, and cache restore.
    ///
    /// Returns `Handled` if the item was fully processed (skip/restore/failed),
    /// or `NeedsExecution` if the caller should proceed to execute the product.
    fn try_skip_or_restore(
        &self,
        item: &WorkItem,
        proc_name: &str,
        lctx: &LevelContext,
    ) -> PreCheckResult {
        let product = &item.product;
        self.note_dispatch(item, lctx);

        let ctx = HandlerContext {
            product,
            id: item.product_id,
            input_checksum: &item.input_checksum,
            proc_name,
            shared: lctx.shared,
            pb: lctx.pb,
        };
        if item.action == ProductAction::Skip {
            // Unchanged: its outputs on disk are current and stay put. A
            // product predicted to build because a dependency changed lands
            // here when the dependency rebuilt to identical bytes —
            // unchanged-output pruning: no rerun, no restore, no file touched.
            self.settle_skip(item, lctx);
            return PreCheckResult::Handled;
        }

        // About to restore or rebuild: clear the outputs the previous build
        // left (a restored hardlink is read-only, and a tool that writes in
        // place cannot overwrite it). Done here, per product, and not for
        // every product predicted to change before the run starts — that
        // turned a product whose dependency rebuilt to identical bytes into
        // a restore instead of a skip. Products that never get here are
        // swept at the end of the run (see `execute_parallel`).
        //
        // A product about to run sandboxed keeps them here too: the sandbox
        // removes them inside its overlay before the tool starts, so a run
        // that fails leaves the tree exactly as it was. A restore is not a
        // sandboxed run, and clears them here as always.
        let sandbox_removes =
            item.action == ProductAction::Build && self.sandbox_removes_stale(proc_name);
        if !sandbox_removes
            && let Err(e) = remove_stale_outputs(product, lctx.object_store, &item.input_checksum)
        {
            self.handle_error(&ctx, &e, None);
            Self::inc_progress(lctx.pb, lctx.shared);
            return PreCheckResult::Handled;
        }
        match item.action {
            ProductAction::Restore => match self.handle_restore(&ctx, lctx.object_store) {
                RestoreOutcome::Restored | RestoreOutcome::Failed => PreCheckResult::Handled,
                RestoreOutcome::NotRestorable => PreCheckResult::NeedsExecution,
            },
            ProductAction::Skip | ProductAction::Build => PreCheckResult::NeedsExecution,
        }
    }

    /// Say that a batch is starting: a full line when verbose, otherwise the
    /// progress bar's message.
    fn announce_batch(
        &self,
        proc_name: &str,
        product_refs: &[&crate::graph::Product],
        proc_current: usize,
        proc_total: usize,
        lctx: &LevelContext,
    ) {
        if self.verbose {
            let display = product_refs
                .iter()
                .map(|p| self.product_display(p))
                .collect::<Vec<_>>()
                .join(", ");
            let gc = lctx.shared.global_current.load(Ordering::SeqCst);
            crate::output::info(&format!(
                "[{}] ({}/{}) ({}/{}) {} {} files: {}",
                proc_name,
                gc + 1,
                lctx.shared.global_total,
                proc_current,
                proc_total,
                color::green("Processing batch:"),
                product_refs.len(),
                display
            ));
        } else {
            lctx.pb.set_message(format!(
                "[{}] batch {} files",
                proc_name,
                product_refs.len()
            ));
        }
    }

    /// Run one batch, retrying the products that fail. Returns the final
    /// result of every product of the chunk, in order.
    fn run_batch_with_retry(
        &self,
        proc_name: &str,
        processor: &dyn crate::processor::Processor,
        chunk: &[&WorkItem],
        product_refs: &[&crate::graph::Product],
        lctx: &LevelContext,
    ) -> Vec<Option<anyhow::Result<()>>> {
        // Retry: the first attempt covers the whole chunk; each retry
        // re-runs only the products that failed the previous attempt, so
        // `--retry` keeps its per-product meaning on the batch path
        // (it used to be silently ignored here).
        let max_attempts = 1 + self.retry;
        let mut final_results: Vec<Option<anyhow::Result<()>>> =
            (0..chunk.len()).map(|_| None).collect();
        let mut pending: Vec<usize> = (0..chunk.len()).collect();
        // A batched invocation may write the outputs of any product in
        // the chunk; retries re-run a subset, which the union covers.
        let invocation = self.invocation(proc_name, processor, chunk, lctx);
        for attempt in 1..=max_attempts {
            let refs: Vec<&crate::graph::Product> =
                pending.iter().map(|&i| product_refs[i]).collect();
            let results = isolate_batch_panic(
                proc_name,
                refs.len(),
                || self.execute_products(&invocation, proc_name, processor, &refs),
                |index| self.execute_product(&invocation, proc_name, processor, refs[index]),
                |index| self.product_display(refs[index]),
            );

            // Validate batch returned correct number of results
            assert_eq!(
                results.len(),
                refs.len(),
                "execute_batch returned {} results for {} products (processor: {})",
                results.len(),
                refs.len(),
                proc_name
            );

            let mut still_failing: Vec<usize> = Vec::new();
            for (&idx, result) in pending.iter().zip(results) {
                if result.is_err() && attempt < max_attempts && !self.is_interrupted() {
                    crate::output::info(&format!(
                        "[{}] {} {} (attempt {}/{}, retrying...)",
                        proc_name,
                        color::yellow("Retry:"),
                        self.product_display(product_refs[idx]),
                        attempt,
                        max_attempts
                    ));
                    still_failing.push(idx);
                } else {
                    if result.is_ok() && attempt > 1 {
                        // Passed on a retry: report flaky, like the non-batch path.
                        lctx.shared
                            .stats
                            .lock()
                            .entry(proc_name.to_string())
                            .or_default()
                            .flaky += 1;
                        crate::output::info(&format!(
                            "[{}] {} {} (passed on attempt {})",
                            proc_name,
                            color::yellow("FLAKY:"),
                            self.product_display(product_refs[idx]),
                            attempt
                        ));
                    }
                    final_results[idx] = Some(result);
                }
            }
            pending = still_failing;
            if pending.is_empty() {
                break;
            }
        }
        final_results
    }

    /// Process one batch unit: a chunk of a batching processor's products,
    /// run in one invocation of its tool.
    fn process_batch_group(&self, proc_name: &str, items: &[WorkItem], lctx: &LevelContext) {
        // Before the skip/restore pass below, which removes each item's
        // stale outputs: checked only after it, a fail-fast build that had
        // already failed deleted the outputs of a whole chunk and then did
        // not run it.
        if self.should_stop(lctx.shared) {
            return;
        }

        let Some(processor) = self.processors.get(proc_name) else {
            return;
        };

        // Handle skip/restore for items that don't need rebuild
        let mut to_execute: Vec<&WorkItem> = Vec::new();
        for item in items {
            match self.try_skip_or_restore(item, proc_name, lctx) {
                // Already skipped or restored — nothing left to execute.
                PreCheckResult::Handled => {}
                PreCheckResult::NeedsExecution => to_execute.push(item),
            }
        }

        if to_execute.is_empty() || self.is_interrupted() {
            return;
        }

        let proc_total = items.len();
        let mut proc_current = items.len() - to_execute.len();

        // `units_of` already cut the group to its chunk size, and skipping
        // or restoring only shrinks it, so this is one chunk.
        let chunk_size = to_execute.len();

        // Process in chunks
        for chunk in to_execute.chunks(chunk_size) {
            // Only an interrupt stops the chunk here. The pass above has
            // already removed these products' stale outputs, so a failure
            // elsewhere since then (another worker, a restore in this very
            // chunk) must not leave them unbuilt: a failure does not cost
            // other products their outputs (see
            // `remove_outputs_never_rebuilt`).
            if self.is_interrupted() {
                break;
            }

            // Execute batch chunk
            let product_refs: Vec<&crate::graph::Product> =
                chunk.iter().map(|item| &item.product).collect();

            proc_current += chunk.len();
            self.announce_batch(proc_name, &product_refs, proc_current, proc_total, lctx);

            // Stale outputs were removed per product in try_skip_or_restore
            // (or are removed by the sandbox); just announce starts.
            for p in &product_refs {
                json_output::emit_product_start(&self.product_display(p), &p.processor);
            }

            let batch_start = Instant::now();

            let final_results = self.run_batch_with_retry(
                proc_name,
                processor.as_ref(),
                chunk,
                &product_refs,
                lctx,
            );
            let batch_duration = batch_start.elapsed();

            // Process per-product results
            for (item, result) in chunk.iter().zip(final_results) {
                let result =
                    result.expect("the retry loop records a final result for every product");
                let product = &item.product;

                let ctx = HandlerContext {
                    product,
                    id: item.product_id,
                    input_checksum: &item.input_checksum,
                    proc_name,
                    shared: lctx.shared,
                    pb: lctx.pb,
                };
                match result {
                    Ok(()) => {
                        // handle_success returns false if cache_outputs failed
                        self.handle_success(&ctx, lctx.object_store, lctx.graph, None);
                    }
                    Err(_) if self.is_interrupted() => self.handle_interrupted(&ctx),
                    Err(e) => {
                        self.handle_error(&ctx, &e, None);
                    }
                }
                Self::inc_progress(lctx.pb, lctx.shared);
            }

            // Record batch timing for this chunk
            if lctx.timings {
                let timing = ProductTiming {
                    display: format!("batch ({} files)", product_refs.len()),
                    processor: proc_name.to_string(),
                    duration: batch_duration,
                    start_offset: Some(batch_start.duration_since(lctx.build_start)),
                };
                let mut stats = lctx.shared.stats.lock();
                let proc_stats = stats.entry(proc_name.to_string()).or_default();
                proc_stats.duration += batch_duration;
                proc_stats.product_timings.push(timing);
                drop(stats);
            }
        }
    }

    /// Count the product against its processor's total and say that it is
    /// starting: a full line when verbose, otherwise the progress bar's message.
    fn announce_product(
        &self,
        product: &crate::graph::Product,
        lctx: &LevelContext,
        total_per_processor: &HashMap<String, usize>,
        current_per_processor: &Mutex<HashMap<String, usize>>,
    ) {
        // Update progress counter
        let current = *current_per_processor
            .lock()
            .entry(product.processor.clone())
            .and_modify(|c| *c += 1)
            .or_insert(1);
        let total = total_per_processor
            .get(&product.processor)
            .copied()
            .expect(errors::PROCESSOR_NOT_IN_TOTALS);

        let variant_tag = product
            .variant
            .as_ref()
            .map(|v| format!(":{v}"))
            .unwrap_or_default();
        if self.verbose {
            let gc = lctx.shared.global_current.load(Ordering::SeqCst) + 1;
            crate::output::info(&format!(
                "[{}{}] ({}/{}) ({}/{}) {} {}",
                product.processor,
                variant_tag,
                gc,
                lctx.shared.global_total,
                current,
                total,
                color::green("Processing:"),
                self.product_display(product)
            ));
        } else {
            lctx.pb.set_message(format!(
                "[{}{}] {}",
                product.processor,
                variant_tag,
                self.product_display(product)
            ));
        }
    }

    /// Book a product that built: flaky when it needed a retry, and its
    /// duration (non-batch only).
    fn record_success(
        &self,
        product: &crate::graph::Product,
        attempt: usize,
        duration: std::time::Duration,
        product_start: Instant,
        lctx: &LevelContext,
    ) {
        // Mark as flaky if it passed on a retry
        if attempt > 1 {
            lctx.shared
                .stats
                .lock()
                .entry(product.processor.clone())
                .or_default()
                .flaky += 1;
            crate::output::info(&format!(
                "[{}] {} {} (passed on attempt {})",
                product.processor,
                color::yellow("FLAKY:"),
                self.product_display(product),
                attempt
            ));
        }

        // Record per-product duration (non-batch only)
        {
            let mut stats = lctx.shared.stats.lock();
            let proc_stats = stats.entry(product.processor.clone()).or_default();
            proc_stats.duration += duration;
            if lctx.timings {
                proc_stats.product_timings.push(ProductTiming {
                    display: self.product_display(product),
                    processor: product.processor.clone(),
                    duration,
                    start_offset: Some(product_start.duration_since(lctx.build_start)),
                });
            }
            drop(stats);
        }
    }

    /// Process non-batch work items, one after another.
    fn process_non_batch_chunk(
        &self,
        chunk: &[WorkItem],
        lctx: &LevelContext,
        total_per_processor: &HashMap<String, usize>,
        current_per_processor: &Mutex<HashMap<String, usize>>,
    ) {
        for item in chunk {
            if self.should_stop(lctx.shared) {
                break;
            }

            let product = &item.product;

            if matches!(
                self.try_skip_or_restore(item, &product.processor, lctx),
                PreCheckResult::Handled
            ) {
                continue;
            }

            if let Some(processor) = self.processors.get(&product.processor) {
                let ctx = HandlerContext {
                    product,
                    id: item.product_id,
                    input_checksum: &item.input_checksum,
                    proc_name: &product.processor,
                    shared: lctx.shared,
                    pb: lctx.pb,
                };

                self.announce_product(product, lctx, total_per_processor, current_per_processor);

                json_output::emit_product_start(&self.product_display(product), &product.processor);
                let product_start = Instant::now();
                let mut last_error = None;
                let max_attempts = 1 + self.retry;
                let invocation =
                    self.invocation(&product.processor, processor.as_ref(), &[item], lctx);
                for attempt in 1..=max_attempts {
                    let outcome = errors::guard_panic(
                        || format!("[{}] {}", product.processor, self.product_display(product)),
                        || {
                            self.execute_product(
                                &invocation,
                                &product.processor,
                                processor.as_ref(),
                                product,
                            )
                        },
                    )
                    .and_then(|r| r);
                    match outcome {
                        Ok(()) => {
                            let duration = product_start.elapsed();
                            last_error = None; // Clear before handle_success to avoid double-failure if caching fails

                            if !self.handle_success(
                                &ctx,
                                lctx.object_store,
                                lctx.graph,
                                Some(duration),
                            ) {
                                // cache_outputs failed and error was handled
                                break;
                            }

                            self.record_success(product, attempt, duration, product_start, lctx);
                            break;
                        }
                        Err(_) if self.is_interrupted() => {
                            self.handle_interrupted(&ctx);
                            last_error = None;
                            break;
                        }
                        Err(e) => {
                            if attempt < max_attempts {
                                crate::output::info(&format!(
                                    "[{}] {} {} (attempt {}/{}, retrying...)",
                                    product.processor,
                                    color::yellow("Retry:"),
                                    self.product_display(product),
                                    attempt,
                                    max_attempts
                                ));
                                last_error = Some(e);
                            } else {
                                let duration = product_start.elapsed();
                                self.handle_error(&ctx, &e, Some(duration));
                                last_error = None; // error already handled
                            }
                        }
                    }
                }
                // Safety: if we broke out of retry loop with unhandled error, handle it
                if let Some(e) = last_error {
                    let duration = product_start.elapsed();
                    self.handle_error(&ctx, &e, Some(duration));
                }
                Self::inc_progress(lctx.pb, lctx.shared);
            }
        }
    }

    /// Collect final build stats from shared state after all levels complete.
    fn collect_build_stats(
        shared: SharedState,
        keep_going: bool,
        interrupted: bool,
    ) -> Result<BuildStats> {
        let final_stats = Arc::try_unwrap(shared.stats)
            .map_err(|_| anyhow::anyhow!("internal error: outstanding Arc reference to stats"))?
            .into_inner();
        let mut stats = BuildStats::default();
        for (_, proc_stats) in final_stats {
            stats.add(proc_stats);
        }

        let final_failed = Arc::try_unwrap(shared.failed_products)
            .map_err(|_| {
                anyhow::anyhow!("internal error: outstanding Arc reference to failed products")
            })?
            .into_inner();
        let final_msgs = Arc::try_unwrap(shared.failed_messages)
            .map_err(|_| {
                anyhow::anyhow!("internal error: outstanding Arc reference to failed messages")
            })?
            .into_inner();
        stats.blocked_count = shared.blocked.load(Ordering::Relaxed);
        stats.failed_count = final_failed.len() - stats.blocked_count;
        stats.failed_messages = final_msgs;

        // In non-keep-going mode, the failures are the build's error (see
        // `BuildFailures`), returned after the products already running
        // got to finish and be cached. Every failure is in it, not just
        // the first: others may have failed in parallel before the stop.
        if !keep_going && !interrupted {
            let errs = Arc::try_unwrap(shared.errors)
                .map_err(|_| {
                    anyhow::anyhow!("internal error: outstanding Arc reference to errors")
                })?
                .into_inner();
            if !errs.is_empty() {
                return Err(BuildFailures {
                    messages: errs.iter().map(|e| format!("{e:#}")).collect(),
                    processed: stats.total_processed(),
                    skipped: stats.total_skipped(),
                    restored: stats.total_restored(),
                }
                .into());
            }
        }

        Ok(stats)
    }

    /// Split the products of runs out of a wave's work items. The products
    /// of a run stay together (the tracker hands a run out in one wave)
    /// unless every one of them skips: then no tool runs, and each is
    /// settled on its own like any other skip.
    fn split_runs(
        &self,
        work_items: Vec<WorkItem>,
    ) -> (Vec<(String, Vec<WorkItem>)>, Vec<WorkItem>) {
        let mut by_run: BTreeMap<(String, String), Vec<WorkItem>> = BTreeMap::new();
        let mut rest: Vec<WorkItem> = Vec::new();
        for item in work_items {
            let run = self
                .processors
                .get(&item.product.processor)
                .and_then(|processor| processor.run_of(&item.product));
            match run {
                Some(key) => by_run
                    .entry((item.product.processor.clone(), key))
                    .or_default()
                    .push(item),
                None => rest.push(item),
            }
        }
        let mut runs: Vec<(String, Vec<WorkItem>)> = Vec::new();
        for ((processor, _), items) in by_run {
            if items.iter().all(|item| item.action == ProductAction::Skip) {
                rest.extend(items);
            } else {
                runs.push((processor, items));
            }
        }
        (runs, rest)
    }

    /// Prepare work items for a single parallel level.
    ///
    /// Skips products with failed dependencies, takes each product's input
    /// checksum from current on-disk state, has the policy decide its action,
    /// and separates items into batch groups vs non-batch items.
    pub(super) fn prepare_level_work(
        &self,
        graph: &BuildGraph,
        level: &[usize],
        object_store: &ObjectStore,
        shared: &SharedState,
    ) -> LevelWork {
        let mut work_items: Vec<WorkItem> = Vec::new();

        // First pass: identify products with failed dependencies
        let mut skipped_ids: HashSet<usize> = HashSet::new();
        {
            let failed_guard = shared.failed_products.lock();
            for &id in level {
                if super::has_failed_dependency(graph, id, &failed_guard) {
                    let product = graph.get_product(id).expect(errors::INVALID_PRODUCT_ID);
                    crate::output::detail(
                        self.verbose,
                        &format!(
                            "[{}] {} {}",
                            product.processor,
                            color::yellow("Skipping (dependency failed):"),
                            self.product_display(product)
                        ),
                    );
                    skipped_ids.insert(id);
                }
            }
        }
        if !skipped_ids.is_empty() {
            let mut failed_guard = shared.failed_products.lock();
            for id in &skipped_ids {
                if failed_guard.insert(*id) {
                    shared.blocked.fetch_add(1, Ordering::Relaxed);
                    // Every product that ends gets a completion event: a
                    // blocked one used to end silently, so a consumer of
                    // the stream could not tell it from one still to come.
                    let product = graph.get_product(*id).expect(errors::INVALID_PRODUCT_ID);
                    self.complete(
                        shared,
                        product,
                        json_output::ProductStatus::Blocked,
                        None,
                        None,
                    );
                }
            }
        }

        // Second pass: determine work items for non-skipped products.
        //
        // Each product's checksum and the policy's decision are taken on
        // up to `classify_parallel` threads, then acted on here in wave order. On
        // this thread alone, as it used to be, the coordinator read every
        // input an upstream product had just written and asked the policy
        // about every product one after another — and asking the policy
        // can pull a descriptor and its objects from the remote cache — so
        // on a cold local cache the `-j` workers sat idle behind it.
        let to_classify: Vec<usize> = level
            .iter()
            .copied()
            .filter(|id| !skipped_ids.contains(id))
            .collect();
        let (build_ctx, policy, force) = (self.build_ctx, self.policy, self.run.force);
        let classified = super::map_in_parallel(
            &to_classify,
            self.classify_parallel,
            super::classify_grain(object_store),
            |&id| {
                let product = graph.get_product(id).expect(errors::INVALID_PRODUCT_ID);
                // Take the input checksum here (per-level, in topological
                // order) rather than reusing the classify-time value. By the
                // time we reach this level, every upstream level has completed,
                // so the inputs give the post-upstream content that the cache
                // descriptor must be keyed by (an input an upstream product
                // wrote or restored was evicted from the session's checksums
                // by `forget_in_session`, so it is read afresh) — critical for
                // products whose primary inputs are produced by an upstream
                // (e.g., ipdfunite consuming marp's PDF). The classify-time
                // value can carry MISSING: for inputs that didn't exist yet,
                // which would mint a cache key the next classify can never match.
                //
                // This checksum is final: a product's inputs never include
                // its own outputs (the graph strips them), so nothing the
                // product itself writes can change it, and `handle_success`
                // caches under exactly this key.
                let input_checksum =
                    crate::checksum::combined_input_checksum(build_ctx, &product.inputs)?;
                // The one place a product's fate is decided (see `execute`).
                let action =
                    policy.classify(build_ctx, product, object_store, &input_checksum, force);
                Ok::<_, anyhow::Error>((input_checksum, action))
            },
        );
        for (&id, classified) in to_classify.iter().zip(classified) {
            let product = graph.get_product(id).expect(errors::INVALID_PRODUCT_ID);
            match classified {
                Ok((input_checksum, action)) => work_items.push(WorkItem {
                    product_id: id,
                    product: product.clone(),
                    input_checksum,
                    action,
                }),
                // Its inputs cannot be read: failed like any other
                // product, before it was ever started.
                Err(e) => self.fail_product(shared, id, product, &e, None),
            }
        }

        let (runs, work_items) = self.split_runs(work_items);

        // Separate work items into batch groups and non-batch items.
        // Batch groups: processor supports batch AND has >1 item that needs rebuild.
        let mut batch_groups: HashMap<String, Vec<WorkItem>> = HashMap::new();
        let mut non_batch_items: Vec<WorkItem> = Vec::new();

        // Group all items by processor name
        let mut by_processor: HashMap<String, Vec<WorkItem>> = HashMap::new();
        for item in work_items {
            by_processor
                .entry(item.product.processor.clone())
                .or_default()
                .push(item);
        }

        // Separate into batch vs non-batch
        // batch_size: None = disable batching, Some(0) = no limit, Some(n) = max n items
        let batching_enabled = self.batch_size.is_some();
        for (proc_name, items) in by_processor {
            let processor = self.processors.get(&proc_name);
            let supports_batch =
                processor.is_some_and(|p| effective_supports_batch(&proc_name, p.as_ref()));
            // Count items that actually need rebuild (not just cache-skip)
            let rebuild_count = items
                .iter()
                .filter(|item| item.action != ProductAction::Skip)
                .count();

            if should_batch(batching_enabled, supports_batch, rebuild_count)
                || (self.groups_children(&proc_name) && rebuild_count > 1)
            {
                batch_groups.insert(proc_name, items);
            } else {
                non_batch_items.extend(items);
            }
        }

        LevelWork {
            batch_groups,
            non_batch_items,
            runs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A checker for [`a_panic_in_a_batch_of_a_build_fails_one_product`]:
    /// it panics on `bad`, alone or in a batch, and records each call.
    struct PanicsOn {
        scan: crate::config::StandardConfig,
        bad: PathBuf,
        calls: Arc<Mutex<Vec<usize>>>,
    }

    impl crate::processor::Processor for PanicsOn {
        fn scan_config(&self) -> &crate::config::StandardConfig {
            &self.scan
        }

        fn config_json(&self) -> Option<String> {
            None
        }

        fn execute(&self, ctx: &Invocation<'_>, product: &Product) -> anyhow::Result<()> {
            self.execute_batch(ctx, &[product])
                .pop()
                .expect("one result for one product")
        }

        fn execute_batch(
            &self,
            _ctx: &Invocation<'_>,
            products: &[&Product],
        ) -> Vec<anyhow::Result<()>> {
            self.calls.lock().push(products.len());
            assert!(
                products.iter().all(|p| p.inputs[0] != self.bad),
                "cannot read the report"
            );
            products.iter().map(|_| Ok(())).collect()
        }
    }

    /// The same through a build: three files of a batching checker go to it
    /// in one batch, which panics because of one of them. The build runs
    /// the three singly, fails that one alone with its name and the panic's
    /// message, and records the other two as checked.
    #[test]
    fn a_panic_in_a_batch_of_a_build_fails_one_product() {
        crate::runtime_flags::init_for_test();
        // A plugin that can batch, which is what lets its instance batch.
        let name = "processor.checker.prettier";
        let files = ["Cargo.toml", "LICENSE", "README.md"];
        let mut scan = crate::config::StandardConfig::default();
        scan.batching.batch = true;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut processors = crate::processor::ProcessorMap::new();
        processors.insert(
            name.to_string(),
            Box::new(PanicsOn {
                scan,
                bad: PathBuf::from("LICENSE"),
                calls: Arc::clone(&calls),
            }),
        );
        let mut graph = BuildGraph::new();
        for file in files {
            graph
                .add_product(vec![PathBuf::from(file)], Vec::new(), name, None)
                .unwrap();
        }
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = crate::build_context::BuildContext::new();
        ctx.set_mtime_check(false);
        let policy = crate::executor::IncrementalPolicy;
        let run = crate::executor::RunFlags {
            force: false,
            keep_going: true,
            timings: false,
        };
        let executor = Executor::new(
            &processors,
            &ctx,
            &policy,
            crate::executor::ExecutorOptions {
                parallel: 1,
                classify_parallel: 1,
                verbose: false,
                display_opts: crate::display::DisplayOptions::default(),
                batch_size: Some(0),
                explain: false,
                retry: 0,
                run,
                worker_stack_bytes: 8 * 1024 * 1024,
                builtin_setup: crate::sandbox::BuiltinSetup::default(),
                sandbox_builtin_children: 0,
            },
        );
        let order = graph.topological_sort().unwrap();
        let classification =
            crate::executor::classify_products(&ctx, &policy, &graph, &order, &store, false, 1);
        let stats = executor
            .execute(&mut graph, &store, &classification, None)
            .unwrap();

        assert_eq!(*calls.lock(), [3, 1, 1, 1], "the batch, then each alone");
        assert_eq!(stats.failed_count, 1, "{:?}", stats.failed_messages);
        assert_eq!(stats.total_processed(), 2);
        let message = &stats.failed_messages[0];
        assert!(message.contains("LICENSE"), "{message}");
        assert!(message.contains("cannot read the report"), "{message}");
        assert!(!message.contains("Cargo.toml"), "{message}");
    }

    /// `0` means the whole group in one chunk; an explicit size wins.
    /// A batch that panics is run again product by product: the one whose
    /// own run panics fails, with its name, and the others get the result
    /// they would have had.
    #[test]
    fn a_panicking_batch_fails_only_the_product_that_panics() {
        let results = isolate_batch_panic(
            "check",
            3,
            || panic!("report line 7 is not a diagnostic"),
            |index| match index {
                0 => Ok(()),
                1 => panic!("report line 7 is not a diagnostic"),
                _ => Err(anyhow::anyhow!("b.py:3: unused import")),
            },
            |index| format!("file{index}.py"),
        );
        assert!(results[0].is_ok());
        let panicked = format!("{:#}", results[1].as_ref().unwrap_err());
        assert!(
            panicked.contains("[check] file1.py") && panicked.contains("line 7"),
            "{panicked}"
        );
        let failed = format!("{:#}", results[2].as_ref().unwrap_err());
        assert_eq!(failed, "b.py:3: unused import");
    }

    /// A batch that does not panic is run once, and a batch of one is not
    /// run a second time.
    #[test]
    fn a_batch_is_rerun_singly_only_after_a_panic_of_several() {
        let singles = std::cell::Cell::new(0);
        let count_single = |_: usize| {
            singles.set(singles.get() + 1);
            Ok(())
        };
        let results = isolate_batch_panic(
            "check",
            2,
            || vec![Ok(()), Err(anyhow::anyhow!("no"))],
            count_single,
            |index| index.to_string(),
        );
        assert!(results[0].is_ok() && results[1].is_err());
        let results = isolate_batch_panic(
            "check",
            1,
            || panic!("boom"),
            count_single,
            |index| index.to_string(),
        );
        assert_eq!(results.len(), 1);
        assert!(format!("{:#}", results[0].as_ref().unwrap_err()).contains("boom"));
        assert_eq!(singles.get(), 0);
    }

    #[test]
    fn batch_chunk_size_decision_table() {
        assert_eq!(batch_chunk_size(0, 7), 7, "0 means no limit");
        assert_eq!(batch_chunk_size(3, 7), 3, "explicit size wins");
        assert_eq!(
            batch_chunk_size(3, 2),
            3,
            "size larger than group is harmless"
        );
    }

    /// Files are grouped by the directory directly containing them: two
    /// directories give two groups, a nested directory is its own group, and
    /// the order inside a group is the input order.
    #[test]
    fn group_by_dir_groups_by_direct_parent() {
        let files: Vec<PathBuf> = [
            "b/x.c",
            "a/main.c",
            "a/sub/s.c",
            "b/y.c",
            "a/util.c",
            "top.c",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let groups = group_by_dir(files, |p| p.as_path());
        let shown: Vec<Vec<&str>> = groups
            .iter()
            .map(|g| g.iter().map(|p| p.to_str().unwrap()).collect())
            .collect();
        assert_eq!(
            shown,
            vec![
                vec!["top.c"],
                vec!["a/main.c", "a/util.c"],
                vec!["a/sub/s.c"],
                vec!["b/x.c", "b/y.c"],
            ]
        );
    }

    #[test]
    fn group_by_dir_of_nothing_is_nothing() {
        let none: Vec<PathBuf> = Vec::new();
        assert_eq!(group_by_dir(none, |p| p.as_path()).len(), 0);
    }

    /// `chunks(0)` panics; the sizing function must never return 0 even for
    /// degenerate inputs.
    #[test]
    fn batch_chunk_size_never_zero() {
        assert_eq!(batch_chunk_size(0, 0), 1);
    }

    /// A sandboxed non-batching builtin's products are split into one child
    /// per job by default, or into the configured number of children; the
    /// size never reaches 0.
    #[test]
    fn child_chunk_size_decision_table() {
        assert_eq!(
            child_chunk_size(0, 8, 1147),
            144,
            "0 means one child per job"
        );
        assert_eq!(child_chunk_size(4, 8, 1147), 287, "explicit count wins");
        assert_eq!(child_chunk_size(0, 8, 3), 1, "fewer products than jobs");
        assert_eq!(
            child_chunk_size(0, 0, 5),
            5,
            "a zero job count is one child"
        );
        assert_eq!(child_chunk_size(0, 8, 0), 1, "never 0");
    }

    /// Batching needs all three conditions; in particular a single rebuilding
    /// item must go down the non-batch path, and `batch_size: None`
    /// (`--batch-size -1`) disables batching no matter what the processor
    /// supports.
    #[test]
    fn should_batch_requires_all_conditions() {
        assert!(should_batch(true, true, 2));
        assert!(
            !should_batch(true, true, 1),
            "one rebuilding item is not a batch"
        );
        assert!(!should_batch(true, true, 0));
        assert!(
            !should_batch(true, false, 5),
            "processor must support batching"
        );
        assert!(
            !should_batch(false, true, 5),
            "batch_size None disables batching entirely"
        );
    }

    /// The no-pointer fallback must pick out exactly what a hardlink restore
    /// leaves behind — read-only *and* multiply linked — and nothing else.
    #[test]
    fn restored_hardlinks_are_read_only_and_multiply_linked() {
        let tmp = tempfile::TempDir::new().unwrap();
        let out = tmp.path().join("out");
        fs::create_dir_all(&out).unwrap();

        let object = tmp.path().join("object");
        fs::write(&object, b"cached").unwrap();
        let mut perms = fs::metadata(&object).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&object, perms).unwrap();
        let restored = out.join("restored.txt");
        fs::hard_link(&object, &restored).unwrap();

        let written = out.join("written.txt");
        fs::write(&written, b"tool output").unwrap();

        let read_only_copy = out.join("readonly.txt");
        fs::write(&read_only_copy, b"copy").unwrap();
        let mut perms = fs::metadata(&read_only_copy).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&read_only_copy, perms).unwrap();

        let found = restored_hardlinks_under(&[Arc::new(out)]);
        assert_eq!(found, vec![restored]);
    }
}
