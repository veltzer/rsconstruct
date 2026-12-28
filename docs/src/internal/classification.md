# Classification

Classification decides, for every product, whether it is skipped, restored
from the cache or built. This chapter says when that decision is taken, how
the work is spread over threads, and which knobs set the thread count.

The code is in `src/executor/mod.rs` (`classify_products`,
`dependency_levels`, `classify_grain`, `map_in_parallel`),
`src/executor/policy.rs` (`BuildPolicy`, `IncrementalPolicy`) and
`prepare_level_work` in `src/executor/execution.rs`.

## The three verdicts

A product's inputs are checksummed into one combined input checksum, which
gives the key of its cache descriptor. `IncrementalPolicy` asks the object
store how that descriptor stands and answers with a `ProductAction`:

| Verdict | When |
| --- | --- |
| **Skip** | The cache has an entry for this input checksum and the outputs on disk are the ones it recorded. |
| **Restore** | The cache has the entry, but the outputs on disk are missing or differ; they are put back from the cache. |
| **Build** | There is no entry, the entry's objects are lost, or `--force` was given. |

A lookup that misses locally goes on to the
[remote cache](../remote-caching.md) when one is configured to pull from, so
asking the policy about one product can be a network round trip: the
descriptor, and for a generator its objects. See [Cache System](cache.md)
for descriptors and objects, and [Checksum Cache](checksum-cache.md) for how
an input's checksum is taken without rehashing an unchanged file.

## Classification happens twice

### Up front: a prediction

Before anything runs, `classify_products` walks every product in the plan.
This is the classify phase of a build (`[build] N products to check for
updates`, then `N to build, N to restore (N up-to-date)`), and it is all
that `build --dry-run` and `build --stop-after classify` do.

Its result, a `Classification`, is a prediction. It sizes the progress bar,
gives the counts in the summary line, and names the products whose outputs
are removed at the end of an interrupted run if they were predicted to
change and never ran. It does not decide what the executor does.

The prediction is pessimistic downstream of a change. A product whose
dependency is predicted to build or restore is predicted to build, and the
policy is not asked about it: its inputs are about to be rewritten, so their
checksums taken now mean nothing.

### At dispatch: the decision

The executor decides each product's fate again when the product is
dispatched, after every product it depends on has finished. It takes the
input checksum afresh, because an upstream product may just have written
one of the inputs, and asks the policy with that checksum. This verdict is
the one acted on, and the checksum is the key the product's outputs are
cached under.

So a dependency that was rebuilt to identical bytes still lets the products
downstream of it skip or restore, although the prediction counted them as
builds.

## How the work is spread over threads

Both passes hand their work to `map_in_parallel`, which runs a function over
a list on scoped threads, each thread taking one contiguous chunk, and
returns the results in list order. It takes two limits:

- a ceiling on the number of threads, which is the classify thread count
  described below;
- a grain, the least number of items one thread is worth starting for.

The number of threads used for a list is the smaller of the ceiling and
`items / grain`, and at least one. With one thread the work stays on the
calling thread and no thread is started.

### The up-front pass

1. **Input checksums.** Every distinct input of every product is
   checksummed once (`checksum::fill_session`), with a grain of 64 files
   per thread (`MIN_ITEMS_PER_THREAD`). After this the per-product work
   reads checksums from memory.
2. **Dependency levels.** The topological order is split into levels
   (`dependency_levels`): level 0 holds the products with no dependencies,
   and every other product sits one level above its deepest dependency.
   Products of one level never depend on each other.
3. **One level at a time.** Each level is classified in parallel. "Will a
   dependency change" is answered from the levels already finished, which
   is why levels run in order and only the products inside one level run
   side by side.

The policy is asked about exactly the products a one-thread walk would ask
it about. That matters because asking can pull from the remote cache.

### The dispatch pass

The coordinator thread dispatches products in waves: the products that
became ready together. For each wave it takes the input checksums and the
policy's verdicts in parallel, then acts on them in wave order. Before
0.9.235 the coordinator did this alone, one product after another, and on a
cold local cache the build workers sat idle behind its remote round trips.

### The grain

`classify_grain` picks the grain for classifying products:

| Cache | Grain | Effect |
| --- | --- | --- |
| Local only | 64 products per thread | A level or wave of fewer than 128 products is classified on one thread; 16 threads need 1,024 products. |
| Remote cache to pull from | 1 product per thread | The thread count is the smaller of the ceiling and the number of products. |

Classifying against the local cache is a stat, a hash-map read and a
descriptor read per product, and starting a thread for a handful of those
costs more than it saves. One remote round trip outweighs starting a thread
many times over, so there every product may have a thread of its own.

## The thread count

The ceiling is its own setting, apart from the number of threads that
build:

| Where | Setting | Meaning |
| --- | --- | --- |
| `rsconstruct.toml` | `[build] classify_parallel` | `0` (the default) is one thread per CPU core, `1` is one thread. |
| Command line | `--classify-jobs N` on `build` and `watch` | Overrides the config; same meaning of `0`. |

It covers both passes and `--dry-run`. It does not follow `-j`,
`RSCONSTRUCT_THREADS` or `[build] parallel`, and they do not follow it:

```bash
rsconstruct build -j1                      # one build thread, classification on every core
rsconstruct build --classify-jobs 1        # the one-thread walk, under a parallel build
rsconstruct build -j1 --classify-jobs 1    # nothing runs in parallel
```

Until 2026-12-28 classification used the build's thread count; the knob was
split off so that either side can be made single-threaded without the
other.

The verdicts are the same for any thread count; only the time taken
changes. Two tests hold that: `parallel_classify_matches_the_one_thread_walk`
in `src/executor/mod.rs` compares the walk on one thread and on eight, and
`classify_threads_are_set_apart_from_build_threads` in
`tests/tests_mod/build.rs` drives both knobs through the command line and
the config.

## Measurements

[Profiling](profiling.md) records what classifying in parallel gained
against a remote cache (the 2026-12-26 run). Whether a remote cache is
served better by more threads than cores, since that work waits on the
network and not on the CPU, has not been measured; the default stays at one
per core until it is.
