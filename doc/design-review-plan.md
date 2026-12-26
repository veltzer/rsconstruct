# Plan: what is left from the December 2026 design review

A whole-codebase design review in December 2026 produced 15 findings and a
list of opportunities. Findings 1-5 shipped in 0.9.228, findings 6-10 in
0.9.229 and findings 11-15 in 0.9.230; the opportunities were taken up
after 0.9.234. This file holds what was not done: the follow-ups the shipped
fixes left open.

Each item says what is wrong, what the fix would be, and how sure the claim
is. "Confirmed" means the decisive lines were read during the review;
"reported" means a reviewer said so and nobody re-read the code. Nothing
here was reproduced by running it, so check an item before building on it.

A finished item is deleted from this file; the commit records it. A decision
not to do an item stays, with the reason.

## Suggested order

1. Move the fleet to the new release. Until then no shipped fix is in use
   outside this repository.
2. The other follow-ups. Each is a limit of a fix that shipped.

## Follow-ups to the shipped fixes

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

Three later changes can fail a project that passed before. Since 0.9.233 a
mass generator's plan command may not write into the project, and a run
whose products feed each other is refused. And `processor.checker.svgo`
checks its files for the first time: until the release after 0.9.234 svgo
was started with the file taken as a second output, read nothing and exited
0, so a repository with a malformed SVG under that checker now fails.
