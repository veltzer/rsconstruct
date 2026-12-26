# Plan: what is left from the December 2026 design review

A whole-codebase design review in December 2026 produced 15 findings and a
list of opportunities. Findings 1-5 shipped in 0.9.228 and findings 6-10 in
0.9.229. This file holds everything that was not done: the five remaining
findings, the follow-ups the shipped fixes left open, and the opportunities.

Each item says what is wrong, what the fix would be, and how sure the claim
is. "Confirmed" means the decisive lines were read during the review;
"reported" means a reviewer said so and nobody re-read the code. Nothing
here was reproduced by running it, so check an item before building on it.

A finished item is deleted from this file; the commit records it. A decision
not to do an item stays, with the reason.

## Suggested order

1. Finding 15, then the mass generator follow-up. These are the two items
   that leave a known wrong result in place.
2. Findings 11-14. These are structural: nothing is wrong today, but each
   makes a future mistake easy.
3. The opportunities, as time allows.

## Remaining findings

### 11. `config_json()` defaults to standard fields only

A processor with an `affects_output` field that forgets to override
`config_json()` under-keys the cache silently: changing that field does not
rebuild anything. About 50 processor files carry the same one-line override.
No current offender was found.

Fix: replace the default with one required config accessor, so that a
processor cannot be written without handing over its whole config.

Confidence: confirmed.

### 12. "Current / restorable / must build" is implemented four times

`src/object_store/restore.rs` answers the same question separately for
markers, blobs and trees, and the copies are kept equal by comments. Two
reviewers flagged this independently. A remote miss is also looked up twice
(`src/executor/policy.rs`).

Fix: one classification function that returns the three-way answer, used by
every caller, and one remote lookup per product.

Confidence: confirmed.

### 13. `--json` covers only the executor

Orphan removal (`src/builder/build.rs`) reports only through human output.
The `clean` commands and `watch` reportedly do the same. Blocked and
interrupted products get no completion event, so a JSON consumer cannot tell
that they ended.

Fix: route these reports through the same event stream the executor uses,
and emit a completion event for every product whatever its outcome.

Confidence: orphan removal confirmed; `clean` and `watch` reported.

### 14. Persistence has no single owner

Each store declares its own path, its own open logic and its own corruption
policy, and the policies range from a hard error to a silent miss. This is
section 5 of the appendix of `doc/ARCHITECTURE.md`, not yet done.

Fix: one module that owns the state directory layout, opens every store and
applies one corruption policy.

Confidence: reported.

### 15. `analyzer build` keeps its own copy of the pipeline

`src/builder/analyzers.rs` builds the graph with its own sequence of steps
instead of calling the one the real build uses. It reportedly omits two
graph steps, so it analyzes a different graph from the one that gets built.

Fix: have `analyzer build` call the shared pipeline and stop after analysis.

Confidence: the separate copy is confirmed; the two missing steps are
reported.

## Follow-ups to the shipped fixes

### Mass generators: one run is still not one unit (finding 5)

The shipped fix evicts session checksums for every file a mass generator run
rewrote. That is the minimal version. Two problems remain:

- A tool that writes different bytes for an unchanged product on every run
  still makes its consumer rebuild on the next build, and a product can flap
  between restored and rebuilt.
- `--retry` does nothing for mass generators.

Fix: model "one action, N products" directly. `OnceTool`,
`replaces_own_outputs` and `declare_replaced_outputs` all exist to
compensate for the missing concept and would go away.

### Batch panics: external tools are not covered (finding 3)

A panic is now caught per file for builtin checkers. A panic inside the
batch of an external tool still fails the whole batch and copies the error
to every product in it.

### Planners still run unsandboxed (finding 10)

The generic, sphinx, jekyll and zola planners now run through
`run_command_capture`, so an interrupt stops them and `command_timeout_secs`
bounds them. They still run outside the sandbox and outside the declared-tool
check, because they run during discovery, where no product exists yet.

Fix: give discovery a sandbox of its own, declared by the processor.

### `is_declared_output` is a snapshot (finding 6)

The graph now has one `owner_of(path)`. `BuildContext::is_declared_output`
is still a separate set, filled from the graph before execution. It is
correct today, but it is a second copy that can go stale if the graph
changes during a build.

Fix: have the build context ask the graph.

### Move the fleet to 0.9.229

No fleet repository has been moved to the new release yet. On the first
build after the move, every project re-lints once with the 12 engine
checkers (their versions were bumped) and rebuilds the products of locked
tools once (their cache keys changed).

## Opportunities

None of these is a defect. Each removes repetition or closes a gap in
coverage.

### Boilerplate families

The 18 in-process checkers repeat one shape, and so do nine
`OnceLock<Result<T, String>>` config loaders. A third `Simple*` helper for
builtin checkers and a `MassTool` adapter for mass generators would absorb
most of it.

### Install methods are strings

The install method of a tool is a string matched in about a dozen places.
An enum with one `plan()` function would serve both the preview and the
execution, and a new method would be added in one place.

### Parity tests for the engines

Only 4 of the 12 engines have a committed differential test against the real
tool. The comparisons for the other 8 were run from a scratch directory and
are not in the repository.

### Coordinator I/O

The coordinator thread computes checksums, classifies products and fetches
from the remote cache inline. On a cold local cache the `-j` workers sit
idle behind it.

### Checker tests without a failing input

About 30 checker tests have no failing-input case. A checker that never
fails would pass them.
