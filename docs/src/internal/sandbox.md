# Sandboxed Execution

**Status: first version implemented (2026-11-07).** `[build]
execution_model = "sandbox"` works on Linux and catches undeclared writes and
network access; see [Measured on rsconstruct itself](#measured-on-rsconstruct-itself)
and [Open questions](#open-questions) for what is left. It builds on
[Undeclared Reads](undeclared-reads.md), which covers the read side. The
code is `src/sandbox.rs`; user-facing docs are the `execution_model`,
`sandbox_network` and `sandbox_writable` entries in
[Configuration](../configuration.md).

## Goal: correctness, not security

The sandbox exists to make builds **correct**: a product's result must
depend only on what rsconstruct knows about it, and a tool must write only
what its product declares. It catches build mistakes, not attackers.

**Security is explicitly not a goal.** The sandbox does not defend against
a malicious or untrusted tool. It does not hide `$HOME`, secrets, SSH keys
or the rest of the filesystem, it filters no syscalls, and it makes no
promise that a determined tool cannot escape. Every tool rsconstruct runs
is one the project chose to install and trust. Treating the sandbox as a
security boundary would demand a minimal filesystem view, seccomp filters
and much else that breaks tools, for a threat this build tool does not
model. A design change that adds restrictions *for security's sake* is out
of scope; one that adds restrictions to catch a *correctness* bug belongs
here.

The mistakes it is meant to catch:

- **Undeclared writes.** A tool writes a file its product does not declare
  as an output: a stray temp file, a cache directory in the tree, an output
  written to the wrong path. Natively such a file is invisible to the cache,
  `clean` never removes it, and a downstream product may read it without
  any dependency edge.
- **Undeclared removals.** A tool deletes something in the tree that is not
  its own output.
- **Hidden network access.** A tool that fetches something at build time
  produces a result that depends on the network, which no cache key
  covers.
- **Partial outputs.** A tool that fails halfway leaves half-written
  outputs in the tree.

Undeclared *reads* are left to tracing (see
[Undeclared Reads](undeclared-reads.md)).

## Sandboxing is the default

Since 0.9.163 (2026-11-09) the sandbox is **on by default**. Until then it
was opt-in; it became the default once the whole test suite and the fleet's
GitHub runners passed sandboxed (see open question 4 and "Running the
tests").

- `[build] execution_model = "sandbox"` is the default. A project turns it
  off for the whole build with `[build] execution_model = "native"`, and
  any processor can override the build-wide value with its own
  `execution_model` field.
- **A missing `bwrap` fails the build; it never falls back to native.** A
  build in which anything runs sandboxed fails in the tool preflight with
  "Missing required tools: bwrap" and an install hint (strict by default,
  and a fallback would make the check silently disappear on exactly the
  machines nobody looks at). `tool install machine` installs it on Linux.
  A machine that cannot have it (a minimal container) builds by
  setting `execution_model = "native"`, in the project or in the user
  config.
- **A nested build runs natively.** An rsconstruct started inside a
  sandboxed run (a test under a sandboxed `cargo nextest`, a script that
  calls `rsconstruct build`) sees `RSCONSTRUCT_IN_SANDBOX` and runs its
  products natively (`sandbox::is_sandboxed`). It has to: bwrap cannot
  start inside bwrap where unprivileged user namespaces are restricted
  (Ubuntu: "No permissions to create a new namespace"), which is what
  rsconstruct's own gate hit when the default changed, since its test suite
  starts builds from inside the sandboxed `nextest` product. Nothing is
  lost: the outer run's overlay holds every write the nested build makes,
  and the outer product's declared outputs are what get checked. This is
  not a fallback for a missing bwrap; a top-level build still needs it.
- The sandbox never changes what a successful product produces, so it is
  not part of any cache key. A product cached by a sandboxed build is valid
  for an unsandboxed one and the other way round.

It stays a **check**, not a security boundary, and it stays a setting:
`native` builds exactly as rsconstruct always has.

## Why not a Bazel-style sandbox

Bazel's sandbox exposes only an action's declared inputs, so an undeclared
read fails with "file not found". That works because a `BUILD` file
declares every input of every action. rsconstruct *discovers* inputs
instead (scan settings, analyzers, `dep_inputs`), and its tools find their
configuration by walking up directories and read files nobody would think
to declare: Sphinx's `conf.py` imports, `Cargo.lock`, `node_modules`, a
whole `.venv`. Hiding everything undeclared would break most processors
until every such file was listed, reversing the design. Undeclared reads
are better caught by observing them (strace), which keeps tools running
unchanged.

## Design

### What a sandboxed tool sees

Each external tool run (one invocation: one product, or one batch) runs as

```text
bwrap --die-with-parent --ro-bind / / --bind $HOME $HOME --bind /tmp /tmp \
      --dev-bind /dev /dev --proc /proc [--unshare-net] \
      --overlay-src <root> --overlay <upper> <work> <root> \
      [--bind <root>/<writable> <root>/<writable> ...] \
      --chdir <cwd> -- <tool> <args...>
```

- **The whole filesystem, read-only**, at the same paths, so config
  discovery, the `.venv`, `node_modules` and system tools all keep working.
- **`$HOME` and `/tmp` writable, as natively.** Tools write their caches
  under `~/.cache`, `~/.cargo`, `~/.npm`; Chromium needs `/dev/shm`;
  libreoffice serializes through a lock under `/tmp`. Writes outside the
  project are not what this sandbox checks, and keeping them working is
  what lets tools run unchanged. (A throwaway overlay on `$HOME` was tried
  and is rejected by the kernel with `EINVAL` when the upper layer is a
  tmpfs inside bwrap's namespace; it would also have thrown away every
  tool cache after each run.)
- **An overlay over the project root.** Every write the tool makes inside
  the project lands in a private upper directory under
  `.rsconstruct/sandbox/<pid>-<n>/`, never in the real tree. The upper
  directory is inside the project so that moving an output out of it is a
  `rename`, not a copy; the kernel accepts an upper directory below the
  lower one.
- **No network** (`--unshare-net`: a fresh network namespace with only
  loopback), unless a tool the processor runs declares that it needs it
  (`ToolInfo::needs_network`: `cargo-deny` for its advisory database,
  `taplo` for its schemas, and the installers `npm`, `pip`, `uv`,
  `bundle`), or the processor sets `sandbox_network = true` (for a
  script that downloads, whose tool rsconstruct does not know). cargo
  itself is `false`: it builds from its registry cache in `$HOME`, and a
  run that has to download a crate first is the finding the sandbox is
  for. `cargo deny` declares `cargo-deny` wherever it is installed: the
  project's tool directory, which is how the fleet installs it, or a
  global install that cargo finds.
- **Tool state allowed.** Every tool declares where it writes its own
  state in the project (`ToolInfo::sandbox_writable` in `src/tools.rs` or
  in the processor file that owns the tool): `target` for cargo,
  `.ruff_cache`, `.pytest_cache`, `.mypy_cache`, `.rumdl_cache`,
  `.jekyll-cache`, `.cpcache` for clojure, `.git` for git (read-only git
  commands still refresh the index), `.venv` for uv and pip,
  `node_modules` for npm, and `**/__pycache__` for every tool that runs a
  Python interpreter, which writes bytecode beside each module it
  imports, the project's `.venv` included. A sandboxed processor may
  write the places of every tool in its `required_tools`, plus its own
  `sandbox_writable` config (for a script, whose tool is unknown). An
  entry is a root-relative path or `**/NAME`. A path that already exists
  is bind-mounted read-write on top of the overlay, so a large incremental
  state such as `target` is written in place, without copy-up. Anything
  else in an allowed place is captured by the overlay and moved into the
  tree after a successful run, like an output. Nothing is created in
  advance: an empty `.git` would turn a directory into a broken
  repository.
  Two places are writable for every sandboxed run, whatever its tools
  (`ALWAYS_WRITABLE`): `**/__pycache__`, since any script may run Python
  without rsconstruct knowing, and `.rsconstruct/tools`, the project's
  tool installs, where LilyPond keeps its fontconfig cache. Both came from
  the first fleet-wide sandboxed run (see "Fleet run, 2026-11-09").
  A writable place a run created itself, because it did not exist when
  the run started, may exist in the real tree by the time the run ends,
  made by a parallel run that is still writing into it (cargo's `target`).
  It is merged into, never emptied and replaced.
- **Runtime directory writable.** `$XDG_RUNTIME_DIR`, when set, is bound
  read-write like `/tmp`: dotnet makes its named mutexes there.

### After the tool exits

rsconstruct reads the upper directory. overlayfs records three kinds of
change there:

| In the upper directory | Meaning |
| --- | --- |
| a file or symlink | written (created or modified) |
| a character device 0:0 (a *whiteout*) | the path was removed |
| a directory with xattr `user.overlay.opaque = y` over an existing directory | the directory was removed and created anew |

A plain directory in the upper layer is not a change: overlayfs copies a
directory up whenever something inside it changes, and an empty new
directory is left alone. An opaque directory with nothing in the real tree
beneath it is just a new directory. Nor is a file identical to the real
one, with the same bytes and mode (`sandbox::same_as_real`): overlayfs
copies a file up as soon as a tool opens it for writing, even when it
writes nothing, as Python's `shelve` does to read its database.

Before the tool starts, nothing in the real tree is touched. A native run
first unlinks the product's stale outputs (a restored output is a
read-only hardlink the tool could not overwrite; see
[Stale outputs before a rebuild](cache.md#stale-outputs-before-a-rebuild))
and creates its output directories. A sandboxed run does both inside the
overlay instead: the command bwrap runs is a short `sh` prelude that
removes those files and creates those directories, then `exec`s the tool
(`sandbox::inner_command`). The removals become whiteouts like any other,
are always allowed, and reach the real tree only with the rest of an
accepted run. The first applied run of a product clears the list, so a
second command of the same product does not remove what the first wrote;
a failed attempt is discarded and the retry removes them again. A
sandboxed builtin processor (below) gets the same prelude in front of its
child.

Then:

1. If the tool failed (non-zero exit, spawn error, timeout, interrupt),
   everything is discarded: a failed product leaves no partial outputs.
2. If any change is outside the product's declared outputs, output
   directories and its tools' state places, the product fails with a
   message naming the processor and each path (`wrote    stray.log`), and
   everything is discarded. A removed or replaced directory is judged by
   the files the real tree held beneath it, each checked on its own: a
   tool that runs `rm -rf docx` and writes `docx/` anew passes when every
   file `docx` held is a declared output, and each one that is not is
   reported as `removed`. A mass generator's staging and doctrees
   directories under `.rsconstruct/mass_generator/` count as output
   directories of the running product (`fresh_state_dir` declares them
   through `sandbox::declare_output_dir`); `install_staged` then checks
   their contents against the plan.
   In both cases the real tree is exactly as it was before the run,
   previous outputs included.
3. Otherwise removals are applied first (so a replaced directory is
   emptied), then written files are renamed into the real tree. Nothing
   is deleted while this happens: a file or directory that is removed or
   overwritten is renamed into the run directory (`replaced/`), and every
   step is recorded. If a step fails (a file where the tree has a
   directory, a read-only directory), the recorded steps are reversed,
   newest first, and the product fails with the tree as the tool found
   it. If reversing fails too, the error says so and the run directory
   is kept, since it holds what was set aside.
4. The run directory is removed. overlayfs leaves `work/work` with mode
   000, so its mode is opened up first.

A build killed mid-run (SIGKILL, the OOM killer, power loss) never gets to
step 4. Every build therefore starts by removing whatever is under
`.rsconstruct/sandbox/`, and the directory itself, whatever its execution
model, and prints how many runs it removed
(`sandbox::remove_leftover_runs`). Nothing there can be in use: the build
holds the project's lock (see [the cache](cache.md#one-process-per-project)),
so no other rsconstruct process is running in the project, and this one has
not started a run yet. Nothing there is worth keeping either: a run
reaches the tree only once it is accepted.

For a batched invocation the declared set is the union of the chunk's
products' outputs.

### Mechanism: bubblewrap

- It needs no root: it uses unprivileged user namespaces. Ubuntu restricts
  those (`kernel.apparmor_restrict_unprivileged_userns = 1`) but ships an
  AppArmor profile (`bwrap-userns-restrict`) that allows bwrap.
- It is the mechanism Flatpak relies on, so its behaviour across kernels is
  well exercised.
- It keeps namespace and mount code (unsafe, Linux-specific, easy to get
  wrong) out of `src/platform.rs`. The only platform helpers the sandbox
  needs are whiteout detection and an xattr read (through the `xattr`
  crate).
- It fits the tool model: `bwrap` has a central `ToolInfo` entry (apt
  `bubblewrap`), because rsconstruct itself runs it, not any one processor.
- Overlay support needs bubblewrap 0.9 or newer. Developed against 0.11.1.

### Where it hooks in

- **Config.** `[build] execution_model` (`ExecutionModel` in
  `src/config/settings.rs`) is copied onto the `BuildContext` with the other
  build-wide settings. The per-processor `execution_model`,
  `sandbox_network` and `sandbox_writable` are universal `StandardConfig`
  fields, listed in `STANDARD_EXTRA_FIELDS`. The tools' own places come
  from `ToolInfo::sandbox_writable` (`sandbox::writable_for`). None is part
  of the cache key. A misspelled `execution_model` or a malformed
  `sandbox_writable` entry is a config error.
- **Which product is running.** The executor builds one `Invocation`
  (`src/invocation.rs`) per product or batch and hands it to `execute` /
  `execute_batch`: the build context plus the `sandbox::Spec` (declared
  outputs, output directories, network, writable directories), the
  declared tools and the read-trace spec. Every `run_command*` call takes
  it, so a command belongs to its product wherever it is run from. Until
  2026-12 the three were thread-locals set and cleared around `execute`,
  and a command a processor ran from a thread of its own lost all of them
  silently.
- **One spawn point.** `processor::run_command_inner` asks
  `sandbox::prepare` to wrap the command and calls `Run::finish` once the
  tool exited. Every product tool run goes through it. The sphinx,
  jekyll, generic and zola planners run during discovery, before any
  product exists; they get a spec of their own (`spec_for_planner`,
  through `Invocation::of_planner`): no output file, the planner's
  scratch directory as its one output directory, and the processor's
  `sandbox_writable` and network. A planner that writes into the project
  is refused like any tool. Version probes, `doctor` and `tool install`
  belong to no processor: they go through the same spawn point with
  `Invocation::outside`, which carries no spec, so they run natively by
  design (but under the interrupt handling and command timeout like
  everything else).
- **Preflight.** `check_required_tools` requires `bwrap` when any enabled
  processor resolves to the sandbox, builtins included (a sandboxed builtin
  runs in a child inside bwrap). `tool install machine` installs `bwrap`
  (apt `bubblewrap`) under the same condition, through the same
  `sandbox::sandboxed_processors`, so a sandboxed repo's CI gets it from the
  usual install step without listing it anywhere.
- **Processors that cannot be sandboxed.** Every plugin entry carries
  `sandboxable` (`ProcessorPlugin` in `src/registries/processor.rs`),
  shown by `processor list` as `Sandbox`. Today every processor is `true`:
  marp, mermaid and chromium were `false` until they learned to turn
  Chromium's own sandbox off when sandboxed (open question 1,
  [Sandboxing Chromium](sandbox-chromium.md)). Before anything else, `build` calls
  `sandbox::check_sandboxable` over the configured instances: an enabled
  instance of a non-sandboxable processor that resolves to the sandbox is a
  config error naming every such instance, so the build fails in
  milliseconds instead of on each product. It reads the raw instance
  tables, so it judges every configured instance, including one that
  matches no file in this repo.

### Builtin processors

A builtin processor (`tera`, `iyamllint`, `ishellcheck`, ...) does its work
in rsconstruct's own code, so there is no tool to wrap. Natively it runs in
the build's process, as always. When it resolves to the sandbox (the
build-wide or its own `execution_model = "sandbox"`, and only then), the
executor runs rsconstruct itself instead, through the same sandbox as any
tool (`sandbox::execute_builtin`):

1. The command is the running executable with the hidden subcommand
   `sandbox-run` and the build's output flags (`--color`, `--json`,
   `--quiet`, `--show-output`, `--show-child-processes`). Its standard
   input is a JSON job: the instance's resolved config (overrides
   included), the products (inputs, outputs, output directories,
   variant), whether to run them as one batch, and what the build sets
   up around a processor (how it walks the tree, `[build] python`,
   `max_arg_len`, `command_timeout_secs`).
2. The child recreates the processor from that config and runs its
   discovery on a scratch graph, because a processor may keep state from
   discovery for execute (tera keeps the templates `{% include %}` can
   name). It then executes the products, with `execute` or, for a batch,
   `execute_batch`, exactly as the executor would natively.
3. It prints whatever the processor printed, then a marker line and one
   result per product (`null`, or the error). The parent passes the
   printed text on and maps the results back to the products. A child
   that fails outright (a config the processor rejects) fails every
   product of the job.
4. Being an ordinary sandboxed command, its writes land in the overlay and
   are judged like a tool's: declared outputs are applied, anything else
   fails the products and is discarded. Commands the processor runs (tera
   runs `python`, `sh`, `git`) execute directly inside that sandbox.

**How products are grouped into children.** A builtin that batches
(`supports_batch`, such as `ixmllint`) sends each batch to one child and the
child runs `execute_batch`, as it would natively. A builtin that does not
batch (`icheckstyle`, `ishellcheck`) is still grouped under the sandbox:
`supports_batch: false` means "no start-up cost for a batch to share", which
is true in process and false here, where each child costs a bwrap and an
rsconstruct start-up (about 40 ms, see "Cost"). The executor splits its
ready products into `[build] sandbox_builtin_children` children (0, the
default, means one per parallel job), and each child runs `execute` on its
share in turn (`Executor::groups_children`). This needs no per-processor
flag: it follows from the processor being builtin and sandboxed. It is
independent of `batch_size`, which is about tools that take many files at
once. Every product keeps its own result and cache entry, so one failing
file fails only its own product. The cost: the products of one child share
one overlay, so a write none of them declares fails the whole child, and the
error cannot say which product made it; a product can also write another
product's declared output in the same child without that being caught. The
checkers grouped this way write nothing, so neither has been seen; rerun the
products natively to tell which one did it.

The child cannot use the build's caches, which the parent holds open: the
mtime cache is off, and the webcache (`.rsconstruct/webcache.redb`) is not
read or written, because a write to it would be undeclared and children
running side by side cannot share its lock, so `iyamlschema` downloads its
schemas on every sandboxed run. A builtin with no tool that still needs the
network says so through its config default: `iyamlschema` defaults to
`sandbox_network = true` (`ProcessorDefaults::sandbox_network`).

### Not covered

- **Undeclared reads.** Everything is readable by design; see
  [Undeclared Reads](undeclared-reads.md).
- **Writes outside the project** (`$HOME`, `/tmp`) are allowed and not
  checked; see above.
- **What a tool-running processor's own code does in-process** between
  tool runs (renaming a generated file, writing a manifest) is rsconstruct
  code and runs natively. Only builtin processors, whose whole work is
  rsconstruct code, run in a sandboxed child.

## Measured on rsconstruct itself

A forced cold build of this repository (187 products) with `execution_model
= "sandbox"`:

1. **Before `sandbox_writable`:** every rumdl product failed on
   `.rumdl_cache/workspace_index.bin`, and the cargo-based checkers and the
   cargo mass generator failed on `target/`. These are tool state, not
   outputs, which is what led to `sandbox_writable` and its defaults.
2. **With it:** 185 of 187 products pass. The two failures:
   - `processor.checker.clippy.deny`: `cargo deny` fetches the RustSec
     advisory database from GitHub at build time. A correct finding: its
     result depends on the network. Fixed by `cargo-deny` declaring
     `needs_network`.
   - `processor.checker.clippy.nextest`: one test,
     `build::svg_change_rebuilds_marp_and_ipdfunite`, runs marp, whose
     Chromium cannot start inside the sandbox (see open question 1).

Product-level results otherwise matched the native build.

## Cost

Measured on 2026-11-08 with rsconstruct 0.9.157 on a 16-core Linux machine.
Each repository got four forced builds (`rsconstruct build --force -j 8`),
alternating native and sandboxed, in the repository's own venv. The
sandboxed builds set `execution_model = "sandbox"` through a throwaway user
config, so the repositories themselves were unchanged. Every build
succeeded. Times are the mean of the two runs of each mode.

| Repository        | Products |  Native | Sandbox |          Extra |
| ----------------- | -------: | ------: | ------: | -------------: |
| pyawskit          |       90 |  0.89 s |  0.98 s | +0.09 s (+10%) |
| demos-lang-python |     2230 |  5.20 s |  5.24 s |  +0.04 s (+1%) |
| teaching-syllabi  |     4791 | 143.1 s | 146.9 s |   +3.8 s (+3%) |
| demos-os-linux    |     6659 |  86.7 s |  96.4 s |  +9.7 s (+11%) |
| demos-lang-java   |     1306 |  1.19 s |  6.78 s | +5.6 s (+470%) |

Each sandboxed run pays a fixed cost, so the overhead grows with the number
of runs, not with the size of the work:

- **External tools:** one bwrap start-up plus an overlay mount per tool
  invocation, a few milliseconds each. A batched checker pays it once per
  batch, which is why demos-lang-python, almost all batched checkers,
  barely moves. demos-os-linux pays it on every compiler, cppcheck and
  clang-tidy run, which is the 11%. Where the tools do real work, as in
  teaching-syllabi's pandoc runs, it disappears into the run time.
- **Builtin processors** are where the sandbox costs the most. Natively they
  run in-process, in well under a millisecond per product. Sandboxed, each
  job is a fresh rsconstruct child inside bwrap (see "Builtin processors"),
  which also recreates the processor and reruns its discovery. Measured
  with `--timings`, a non-batched builtin goes from 0.000 s to 0.033–0.044 s
  per product. demos-lang-java is that case: about 1150 `icheckstyle`
  products, at about 38 ms each across 8 jobs, are the whole 5.6 s.

That last case is now fixed: a non-batching builtin's products are grouped
into one child per job (see "Builtin processors"). Measured the same way
afterwards, demos-lang-java builds in 1.28 s natively and 1.33 s sandboxed,
down from 6.78 s. The table above shows the numbers from before the fix.

## Open questions

1. **Chromium inside the sandbox.** Ubuntu's `bwrap-userns-restrict`
   AppArmor profile stops processes inside bwrap from creating user
   namespaces of their own. Chromium needs one for its own sandbox, falls
   back to the SUID helper, and aborts ("The SUID sandbox helper binary was
   found, but is not configured correctly"). Anything built on Chromium
   (marp, mermaid, chromium, puppeteer-based tools) therefore fails under
   the sandbox on Ubuntu. Measured on 2026-11-07, outside any other
   sandbox: marp and google-chrome work natively and abort inside bwrap.
   It is an environment limitation,
   not a correctness finding. **Resolved on 2026-11-08:** when sandboxed,
   each of them turns Chromium's own sandbox off (`--no-sandbox`,
   `CHROME_NO_SANDBOX=1`, or a puppeteer config) and bwrap confines the run
   instead; all of them are now `sandboxable: true`. Measurements and details:
   [Sandboxing Chromium](sandbox-chromium.md).
2. **Changes to the real tree during a run.** overlayfs documents changes
   to the lower layer while it is mounted as undefined behaviour. With
   `-j` > 1, other products move their outputs into the real tree while a
   sandboxed tool's overlay is mounted on it. Dependency ordering means a
   product's own inputs are complete before it starts, so the paths that
   change are ones it should not read; no wrong result has been observed,
   but this deserves watching.
3. **Tools that succeed with a non-zero exit.** A run counts as successful
   only on exit status 0; anything else discards what the tool wrote. A
   processor that accepts a non-zero status and still uses the outputs
   would lose them under the sandbox. None is known yet.
4. **GitHub runners.** Answered for the fleet's runner on 2026-11-08 with
   rsconstruct 0.9.158: a throwaway branch of demos-lang-shell set
   `execution_model = "sandbox"` and changed nothing else, so the fleet's
   unchanged `build.yml` ran it on `ubuntu-26.04`. All 23 products built
   sandboxed (builtins `ishellcheck`, `iactionlint`, `iperlcritic`; tools
   `taplo`, `rumdl`, `cppcheck`). A second commit added a probe stanza whose
   script writes a declared output and an undeclared `stray.txt`; the run
   failed with "the tool changed paths its product does not declare ... wrote
   stray.txt", exactly as locally, so the overlay and the check are live on
   the runner, not just bwrap starting. bwrap was already on the runner
   image, so `tool install machine` did not need to install it there; on an
   image without it, the install step adds it (see "Preflight"). Not covered
   by that run: the Chromium-based processors (made sandboxable after it,
   see open question 1; no fleet repo uses them).
   A Python-heavy repo followed on 2026-11-09 with rsconstruct 0.9.159: the
   same kind of throwaway branch of pytconf ran cold and sandboxed on
   `ubuntu-26.04`. All 85 products built: `ruff` (17), `pyrefly` (17),
   `pytest` (3), the `sphinx` mass generator (40 pages, autodoc importing the
   package), `taplo`, `rumdl` and the builtins `tera`, `iactionlint` and
   `iluacheck`. None of them tripped the undeclared-write check. A
   second commit added a Python probe script that writes an undeclared
   `stray.txt`, and the run failed with the same "does not declare" error.
   The build's `deploy` job failed only because Pages accepts deploys from
   `master` alone.
   The test suite runs sandboxed by default since the sandbox became the
   build default (see "Running the tests").
5. **Cost.** Measured; see "Cost" above. The slow case, non-batching
   builtins, is grouped into children since that measurement.
6. **Cargo's target directory.** cargo declares `target` at the project
   root (bound straight to the real tree) and `**/target`, the directory of
   a crate in a subdirectory. A `CARGO_TARGET_DIR` elsewhere inside the
   project still needs its own `sandbox_writable` entry.

## Fleet run, 2026-11-09

Right after 0.9.163 made the sandbox the default, the latest CI run of
every fleet repo was re-run on GitHub: 197 `build.yml` repos, with their
Actions caches deleted first so each built cold rather than restoring
products, and the test job of the 20 other rs* repos (`ci.yml`, which
always builds cold). 192 passed, 25 failed.

Fixed in rsconstruct (0.9.164):

| Failure | Repos | Fix |
| --- | --- | --- |
| "Failed to remove target: Directory not empty" | rsear, rstype | a writable place a run created is merged into the real one a parallel run made, not replaced |
| cargo cannot resolve index.crates.io | rsimagetag, rsshell, rssite, rstube | cargo declares `needs_network` |
| `__pycache__` written by scripts whose tool is not known as Python, in `.venv` and beside sources | teaching-animations, teaching-slides, teaching-syllabi, veltzer.github.io, web-schemas | `**/__pycache__` is writable for every run |
| LilyPond's fontconfig cache in its install prefix | book-openbook, demos-lang-lilypond | `.rsconstruct/tools` is writable for every run |
| dotnet: `mkdtemp("/run/user/1001/...")`: EROFS | demos-lang-cs | `$XDG_RUNTIME_DIR` is writable |

Real findings, for each repo's own config (a script that downloads needs
`sandbox_network = true`; a tool writing beside its output needs the
file declared or its scratch moved):

| Repo | What the sandbox caught |
| --- | --- |
| demos-hw-stm32 | a build script `git clone`s STM32CubeWL from GitHub |
| demos-lang-haskell | ghc writes `out/Main.o` and `out/Main.hi` beside the declared output |
| demos-lang-python | the `make` checker builds SWIG extensions in the source tree |
| demos-lang-python-ds | notebooks download seaborn's datasets |
| demos-lang-rust | `cargo_build.py` makes rustup download the pinned toolchain |
| myworld-gwt, myworld-pf | `mvn_package.py`: maven downloads its plugins |
| embeddings | the `web` stanza downloads into `download/` (already failing before the run) |

Unrelated to the sandbox: pyblueprint and pypathutil hit HTTP 500s from
GitHub while downloading, and rscontacts fails `cargo deny` on a new
advisory against `libsqlite3-sys`.

Second round, with 0.9.164: the eight repo fixes were pushed with their
caches deleted, and the 16 repos the rsconstruct fixes covered were re-run
cold. 22 of 24 passed. The two failures were gaps the first round could
not reach, because those builds had died earlier:

| Repo | What the sandbox caught | Fix |
| --- | --- | --- |
| demos-hw-stm32 | the HAL library script keeps compiled objects in `exercises/common/.rsc_hal_obj_<core>` as an incremental cache | the cache directory is in `sandbox_writable` |
| demos-lang-cs | `dotnet build` restores its packages from nuget.org (hidden in round one by the `$XDG_RUNTIME_DIR` failure) | `sandbox_network = true` |

Both passed after the fix, so every repo that failed in the first round
now builds sandboxed on GitHub except rscontacts, whose failure is the
`cargo deny` advisory.

## Running the tests

`cargo nextest run` runs the suite under the default, `sandbox`, so it
needs `bwrap`. `RSCONSTRUCT_TEST_NATIVE=1 cargo nextest run` runs it with
`execution_model = "native"`: the harness (`tests/common/mod.rs`) points
every test's rsconstruct at a user config that turns the sandbox off,
instead of at an empty one. A fixture that sets its own `execution_model`
still wins. Both runs must pass. (Before the default changed, the switch
was the other way round, `RSCONSTRUCT_TEST_SANDBOX=1`.) Run by
`rsconstruct build`, the suite is itself a sandboxed product, so the builds
its tests start are nested and run natively (see "Sandboxing is the
default"); the sandboxed suite is the one run directly with `cargo nextest
run`.

The first sandboxed run, on 2026-11-09, failed 62 of 1399 tests. The fixes
fell into three groups.

**Real gaps** that would have failed real projects:

| Processor | What it did | Fix |
| --- | --- | --- |
| `protobuf` | `--cpp_out` writes `.pb.h` beside the declared `.pb.cc` | Both are outputs (`DiscoverMode::SingleFormatWithCompanions`); natively too, so the cache and `clean` know the header |
| `sass` | Dart Sass writes `<output>.map` by default | `--no-source-map` unless `args` choose a source-map option |
| `pdflatex` | its passes share a scratch directory under `out/` | the scratch directory is the product's (`sandbox::allow_output_dirs`) |
| `linux_module` | kbuild builds in the source directory, and `make clean` removes the leftovers | the module directory is the product's for that run |
| mass generators | the sandbox refused off-plan files before the plan check could judge them, so `loose_manifest = true` failed | `output_dirs` are the product's; the plan check decides (an error, or a warning when loose) |
| `cargo`, `clippy` | write `Cargo.lock` when missing; a crate in a subdirectory writes its own `target/` | cargo declares `**/Cargo.lock` and `**/target` |
| `gem` | writes `Gemfile.lock`, installs into `gem_home` | bundle declares `**/Gemfile.lock`; the processor adds `gem_home` |
| `npm` | writes `package-lock.json`; `node_modules` beside a nested `package.json` | npm declares `**/package-lock.json` and `**/node_modules` |
| `zspell` | `auto_add_words` writes the words file from inside the sandboxed child | the words file is writable when `auto_add_words` is on |
| `slidev` | `slidev build` writes `dist/` and `node_modules/.slidev` | both are the tool's state, as natively (it is a checker, so nothing declares the deck) |
| `iyamlschema` | a sandboxed child ignored the webcache: it downloaded every schema on every build and stored nothing | the child reads the cache read-only and reports what it downloaded; the build stores it after the products ran |
| builtins | a sandboxed child ran its products on the main thread, 8 MiB of stack, so deeply nested input overflowed it | the child uses a `worker_stack_mib` thread, as the build's workers do |

**Fixtures that write on purpose**: run counters and logs (`runs.log`,
`invocations.log`, the concurrency counters) are declared with
`sandbox_writable`. Counters that parallel runs share live exist before the
build, so the sandbox binds them to the real tree.

**Fixtures whose subject is native behavior** pin `execution_model =
"native"`, with a comment saying why: a tool that edits its own input
(standing in for a user's edit), and a product that waits for a file
another product writes while it runs, an undeclared input a sandbox rightly
hides.

## Rollout

1. ~~Route every product's tool runs through one spawn point.~~ Already the
   case; the remaining direct spawns are discovery-time.
2. ~~Implement the opt-in write and network sandbox.~~ Done.
3. ~~Run cold fleet builds with `execution_model = "sandbox"` and count
   violations per processor and repository.~~ Done; see "Fleet run,
   2026-11-09".
4. ~~Fix the violations: declare outputs, add `sandbox_writable` defaults,
   set `sandbox_network` where a download is the point.~~ Done in 0.9.164
   and in the repos' own configs.
5. ~~Make the sandbox the default.~~ Done in 0.9.163, failing outright
   where `bwrap` is missing.
6. ~~Separately, add the strace-based undeclared-reads report.~~ Done:
   `[build] undeclared_reads = "report"`; see
   [Undeclared Reads](undeclared-reads.md).
