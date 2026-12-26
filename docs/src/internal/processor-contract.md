# Processor Contract

Rules that all processors must follow.

## Fail hard, never degrade gracefully

When something fails, it must fail the entire build. Do not try-and-fallback,
do not silently substitute defaults for missing resources, do not swallow errors.
If a processor is configured to use a file and that file does not exist, that is
an error. The user must fix their configuration or their project, not the code.

Optional features must be opt-in via explicit configuration (default off).
When the user enables a feature, all resources it requires must exist.

## No work without source files

An enabled processor must not fail the build if no source files match its
file patterns. Zero matching files means zero products discovered; the
processor simply does nothing. This is not an error — it is the normal
state for a freshly initialized project.

## Single responsibility

Each processor handles one type of transformation or check.
A processor discovers its own products and knows how to execute, clean, and
report on them.

## Deterministic discovery

`discover()` receives the `BuildContext` and an `instance_name` parameter.
A processor that must run a command to plan its products (the mass
generators' planners) runs it with
`run_command_capture(&Invocation::of_planner(..), ..)`, never with a spawn
of its own: that is what makes an interrupt stop it, `[build]
command_timeout_secs` bound it, and the processor's sandbox hold it. A
planner may write only the scratch directories it names; anything else it
changes in the project fails discovery, as it would fail a product. `instance_name` identifies the processor
instance (e.g., `"ruff"` or `"script.lint_a"` for multi-instance processors).
Use this name when calling `graph.add_product()` — do not use hardcoded
processor type constants.

`discover()` must return the same products given the same filesystem state.
File discovery, processor iteration, and topological sort must all produce
sorted, deterministic output so builds are reproducible.

## Incremental correctness

Products must declare all their inputs. If any declared input changes,
the product is rebuilt. If no inputs change, the cached result is reused.
Processors must not rely on undeclared side inputs for correctness
(support files read at execution time but excluded from the input list
are acceptable only when changes to those files can never cause a
previously-passing product to fail).

A config file the processor's own TOML names (`config_file`, `profile`,
`rcfile`, `schema`) is such an input, and so is whatever that file reads
in turn (a yamllint `extends`, an `<xs:include>`). A processor on the
default `discover()` declares them through `extra_dep_inputs()`; a named
file that does not exist is an error there (`named_config_file`), never a
silent fall back to the tool's defaults. Default files found by `dep_auto`
may be absent.

`config_json()` is a required method with no default: every processor
hands over the config struct its plugin deserializes
(`ProcessorBase::config_json(&self.config)`), never a part of it. It used
to default to the standard fields, so a processor with an `affects_output`
field of its own that forgot the override left that field out of the cache
key, and nothing said so.

The default `discover()` hashes the processor's whole `config_json()`
over the checksum fields its plugin declares (the standard ones plus every
`FieldSpec` with `affects_output: true`), so changing such a field changes
every product's cache key. A processor with its own `discover()` must do
the same (`output_config_hash(&self.config,
&checksum_fields_of(instance_name))`): hashing `StandardConfig` alone
prints the `Config changed` notice and restores the stale verdicts anyway.

## Execution isolation

A processor's `execute()` must only write to the declared output paths
(or, for an explicit stanza with `output_dirs`, inside those directories).
It must not modify source files, other products' outputs, or global state.

`execute()` is handed an `Invocation` (`src/invocation.rs`): the build
context plus what this product declares — its tools, its sandbox, its read
trace. Pass it to every `run_command*` call, including from a thread the
processor starts itself; it is what puts the command in the product's
sandbox. A user-written command that may name any program runs with
`ctx.unchecked()`.

## Ownership and ordering

A product owns its declared output files and everything below a directory
it declares in `output_dirs` that no product declares as a file
(`BuildGraph::owner_of`). A product is ordered after the owner of each of
its inputs, so a consumer of a file inside an explicit stanza's output
directory runs after that stanza.

## Cleaning

A processor's `clean(product, verbose)` is responsible only for removing
what *that* product produced. Concretely:

- **Checkers** override nothing — the default `clean()` returns 0 (no outputs).
- **Generators** must remove every file in `product.outputs` and only those
  files. The `clean_outputs()` helper does exactly this with `fs::remove_file`.
  Generators must not recurse into directories.
- **Explicit** processors remove the files of `output_files` and, through the
  `clean_output_dir()` helper, every directory in `product.output_dirs`
  recursively (the contents are unenumerated by design — the tool produces
  an unknown set of files inside). They must not delete anything outside
  their declared outputs.
- **Mass generators** remove every predicted file in `product.outputs`,
  like Generators. Their `output_dirs` only bound where predicted files may
  live and are never removed: the directory is shared by design.

Recursive directory removal is reserved for the user-declared `output_dirs`
of Explicit. All other processor types remove individually
declared files and nothing else.

After every product's `clean()` has run, the executor performs an
**empty-directory sweep**: it collects every parent directory of every
removed output (and every parent of every removed `output_dir`), sorts
deepest-first, and calls `fs::remove_dir` on each one. `remove_dir` is
non-recursive, so it only succeeds on already-empty directories — anything
still containing files is left in place. The sweep climbs upward through
parents until it hits a non-empty directory or the project root.

The sweep is part of the orchestrator, not the per-processor `clean()`.
Processors should not pre-empt it by removing parent directories themselves
— let the sweep handle directory cleanup so the rule "files I produced,
nothing else" stays clean. Users can disable the sweep with
`rsconstruct clean outputs --no-empty-dirs`.

## Output directory caching

A product with `output_dirs` (an explicit stanza that declares them) is
cached as a tree. After successful execution, the executor walks the output
directories, skips every file another product declares as its output, stores
each remaining file as a content-addressed object, and records a manifest
with paths, checksums, and Unix permissions. On restore, those files are
written back in place. See [Shared Output Directory](shared-output-directory.md)
for the ownership rules.

## Error reporting

On failure, `execute()` returns an `Err` with a clear message including
the relevant file path and the nature of the problem. The executor
decides whether to abort or continue based on `--keep-going`.

## Batch execution and partial failure

A processor declares whether it can take several inputs in one invocation
with the `supports_batch` flag on its `ProcessorPlugin` (every plugin sets
it; `processor list` and `processor info` show it). A batch-capable one
overrides `execute_batch()`, which receives multiple products and must return
one `Result` per product, in the same order as the input. The executor calls
it only when the flag is true and the stanza's `batch` field (default true)
has not switched batching off.

**External tool processors** that invoke a single subprocess for the entire
batch typically use `execute_generator_batch()`, which maps a single exit code
to all-success or all-failure. If the tool fails, all products in the batch
are marked failed — there is no way to determine which outputs are valid.

**Internal processors** (e.g., `imarkdown2html`, `isass`, `ipdfunite`) that process
files in-process should return per-file results so that partial failure is
handled correctly — only the actually-failed products are rebuilt on the next run.

**Chunk sizing:** By default a batch-capable processor's rebuilding products
go to the tool in one chunk, whether or not `--keep-going` is given. An
explicit `--batch-size N` limits chunks to N products; `--batch-size -1`
disables batching, so each product is cached individually, which gives the
best incremental recovery. A batch-capable checker is also *held*: its
products are dispatched only when the last of them is ready, so files that
depend on a generated file do not split the checker into two overlapping
invocations (pytest over `__init__.py` files alone collects no tests; two
mypy processes race on `.mypy_cache`).
