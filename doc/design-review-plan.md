# Plan: what is left from the December 2026 design review

A whole-codebase design review in December 2026 produced 15 findings and a
list of opportunities. Findings 1-5 shipped in 0.9.228, findings 6-10 in
0.9.229 and findings 11-15 in 0.9.230. This file holds everything that was
not done: the follow-ups the shipped fixes left open, and the opportunities.

Each item says what is wrong, what the fix would be, and how sure the claim
is. "Confirmed" means the decisive lines were read during the review;
"reported" means a reviewer said so and nobody re-read the code. Nothing
here was reproduced by running it, so check an item before building on it.

A finished item is deleted from this file; the commit records it. A decision
not to do an item stays, with the reason.

## Suggested order

1. The mass generator follow-up. It is the one item that leaves a known
   wrong result in place.
2. The other follow-ups. Each is a limit of a fix that shipped.
3. The opportunities, as time allows.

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

### `--json` does not cover every command (finding 13)

A build, `watch` and the `clean` commands now report through `--json`. The
`--json` stream has no event for a product the build never reached: those
are counted in the summary's `not_run` and not listed one by one.

### The state directory: what section 5 still asks for (finding 14)

`src/state.rs` owns the layout, the opening of databases and the meaning of
a damaged entry. Three parts of section 5 of the appendix of
`doc/ARCHITECTURE.md` are still open: the descriptor format has no schema
version, the single-process decision has not been taken (so the
multi-process scaffolding stays), and the remote backends have no shared
conformance tests.

### Move the fleet to the new release

No fleet repository has been moved to 0.9.228 or later yet. On the first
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
