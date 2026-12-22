# Generator Processor

## Purpose

Runs a user-configured script or command as a generator, producing output files
from input files. The script receives input/output path pairs on the command line.

## How It Works

Discovers files matching the configured extensions, computes output paths under
`output_dir` with the configured `output_extension`, and invokes the command with
path pairs.

In single mode: `command [args...] <input> <output>`

In batch mode: `command [args...] <input1> <output1> <input2> <output2> ...`

Auto-detected when the configured scan directories contain matching files.

## Source Files

- Input: files matching `src_extensions` in `src_dirs`
- Output: `{output_dir}/{relative_path}.{output_extension}`

## Configuration

```toml
[processor.generator.generic]
command = "scripts/convert.py"
output_dir = "out/converted"
output_extension = "html"
src_dirs = ["syllabi"]
src_extensions = [".md"]
batch = true
args = []
dep_inputs = []
```

| Key | Type | Default | Description |
| ----- | ------ | --------- | ------------- |
| `command` | string | `""` | Script or command to run; there is no useful default, so every stanza sets it |
| `output_dir` | string | `"out/processor.generator.generic"` (`out/processor.generator.generic.NAME` for a named instance) | Directory for output files |
| `output_extension` | string | `"out"` | Extension for output files |
| `batch` | bool | `true` | Pass all pairs in one invocation |
| `args` | string[] | `[]` | Extra arguments prepended before file pairs |
| `dep_inputs` | string[] | `[]` | Extra files whose changes trigger rebuilds |
| `output_depends_on_input_name` | bool | `true` | Key cached results by input path as well as content, because the command is handed the paths and may write them into its output. A renamed file is rebuilt instead of restoring the output made for the old name. Set to `false` for a command whose output depends on the input's content alone, so that a rename is a cache hit |
| `required_tools` | string[] | `[]` | Extra tools the build needs on PATH beyond `command` (what a wrapper script shells out to); checked before building and covered by `tool install` and version locking |

## Batch support

Configurable via `batch = true` (default). In batch mode, the script receives all input/output pairs in a single invocation. Set `batch = false` to invoke the script once per file.

## Clean behavior

This processor is a Generator — `rsconstruct clean outputs` removes each declared output file individually with no directory recursion. After all per-product cleans complete, the orchestrator removes any parent directories that are now empty. Pass `--no-empty-dirs` to keep them. See [Clean behavior](../../processors.md#clean-behavior) and [`rsconstruct clean`](../../commands.md#rsconstruct-clean).
