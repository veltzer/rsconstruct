# Environment Variables

## The problem

Build tools that inherit the user's environment variables produce non-deterministic builds. Consider a C compiler invoked by a build tool:

- If the user has `CFLAGS=-O2` in their shell, the build produces optimized output.
- If they unset it, the build produces debug output.
- Two developers on the same project get different results from the same source files.

This breaks caching (the cache key doesn't account for env vars), breaks reproducibility (builds differ across machines), and makes debugging harder (a build failure may depend on an env var the developer forgot they set).

Common examples of environment variables that silently affect build output:

| Variable | Effect |
| --- | --- |
| `CC`, `CXX` | Changes which compiler is used |
| `CFLAGS`, `CXXFLAGS`, `LDFLAGS` | Changes compiler/linker flags |
| `PATH` | Changes which tool versions are found |
| `PYTHONPATH` | Changes Python module resolution |
| `LANG`, `LC_ALL` | Changes locale-dependent output (sorting, error messages) |
| `HOME` | Changes where config files are read from |

## RSConstruct's approach

RSConstruct does **not** use environment variables from the user's environment to control build behavior. All configuration comes from explicit, versioned sources:

1. **`rsconstruct.toml`** — all processor configuration (compiler flags, linter args, scan dirs, etc.)
2. **Source file directives** — per-file flags embedded in comments (e.g., `// EXTRA_COMPILE_FLAGS_BEFORE=-pthread`)
3. **Tool lock file** — [`rsconstruct.lock`](tool-lock.md) pins the release of every tool rsconstruct installs, enforced in CI

This means:

- The same source tree always produces the same build, regardless of the user's shell environment.
- Cache keys are computed from file contents and config values, not ambient env vars.
- Remote cache sharing works because two machines with different environments still produce identical cache keys for identical inputs.

## Rules for processor authors

When implementing a processor:

1. **Never read `std::env::var()`** to determine build behavior. If a value is configurable, add it to the processor's config struct in `rsconstruct.toml`.

2. **Never call `cmd.env()`** to pass environment variables to external tools, unless the variable is derived from explicit config (not from `std::env`). The user's environment is inherited by default — the goal is to avoid *adding* env-based configuration on top.

3. **Tool paths come from `PATH`** — RSConstruct does inherit the user's `PATH` to find tools like `gcc`, `ruff`, etc. This is acceptable because each tool's identity is part of the cache key of everything it produces: resolving a different binary, or the same binary with different content, invalidates that processor's cached results. See [`hash_tool_versions`](configuration.md#build). `rsconstruct tool lock` additionally pins exact versions, and `tool check` (always run by a CI build) makes drift a hard error.

4. **Config values, not env vars** — if a tool needs a flag that varies per project, put it in `rsconstruct.toml` under the processor's config section. Config values are hashed into cache keys automatically.

## What RSConstruct does inherit

RSConstruct inherits the full parent environment for subprocess execution. This is unavoidable — tools need `PATH` to be found, `HOME` to read their own config files, etc. The key design decision is that RSConstruct itself never *reads* env vars to make build decisions, and processors never *add* env vars derived from the user's environment.

The exceptions are:

- `NO_COLOR` — RSConstruct respects this standard env var to disable colored output, which is a display concern and does not affect build output.
- `RSCONSTRUCT_THREADS` — Sets the number of parallel jobs (equivalent to `-j`). Priority: CLI `-j` flag > `RSCONSTRUCT_THREADS` env var > `[build] parallel` config. A value that is not a non-negative integer fails the build, even when `-j` overrides it. This is a performance tuning concern and does not affect build correctness or output.
- `RSCONSTRUCT_TOOL_STORE` — Where the machine-wide tool store lives (default `$XDG_CACHE_HOME/rsconstruct/tools`, else `~/.cache/rsconstruct/tools`); see [Tool Caches](tool-caches.md#the-tool-store). It decides only where a tool version is installed before being linked into the project, never which version: that is rsconstruct.lock's. Set it where tools are baked into an image and a job may run there with another `$HOME`.
- `RSCONSTRUCT_DOWNLOAD_CACHE` — Where the machine-wide cache of downloaded release assets lives (default `$XDG_CACHE_HOME/rsconstruct/downloads`, else `~/.cache/rsconstruct/downloads`); see [Tool Caches](tool-caches.md#the-download-cache). Like the store, it decides only where an asset is kept, never which one: every cached copy is checked against rsconstruct.lock's hash.

In a project directory, rsconstruct also *sets* `PATH` for itself and the tools it runs: `.rsconstruct/tools/bin`, the project's installed tools, goes first, so the version the project's lock names is the one that runs.
