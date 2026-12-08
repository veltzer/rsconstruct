# Zspell Processor

## Purpose

Checks documentation files for spelling errors using Hunspell-compatible
dictionaries (via the `zspell` crate, pure Rust).

## How It Works

Discovers files matching the configured extensions, extracts words from
markdown content (stripping code blocks, inline code, URLs, and HTML tags),
and checks each word against the system Hunspell dictionary and a custom
words file (if it exists). Fails with a list of misspelled words on error.

A word is a run of letters. An apostrophe between letters stays in the word,
so a contraction is looked up whole: `doesn't` and `they've` are in the
dictionary, `doesn` and `ve` are not. A word with an apostrophe that the
dictionary does not have is judged by its parts, so the possessive of an
accepted word passes (`rsconstruct's`, given `rsconstruct` in the words
file) and a misspelled one is reported without its apostrophe. The words file
therefore never holds an apostrophe.

Dictionaries (`<language>.aff` and `<language>.dic`) are read from `dict_dir`,
`/usr/share/hunspell` by default.

This processor supports batch mode when `auto_add_words` is enabled, collecting
all misspelled words across files and writing them to the words file at the end.

## Source Files

- Input: `**/*{src_extensions}` (default: `**/*.md`)
- Output: none (checker)

## Custom Words File

The processor loads custom words from the file specified by `words_file`
(default: `.zspell-words`) if the file exists. Format: one word per line,
`#` comments supported, blank lines ignored.

The words file and the two dictionary files are always inputs of every
zspell product (they are added to whatever `dep_auto` lists, and a missing
one is skipped like any `dep_auto` entry), so removing a word from either
invalidates cached passing checks. This cannot be turned off.

## Configuration

```toml
[processor.checker.zspell]
src_extensions = [".md"]                  # File extensions to check (default: [".md"])
language = "en_US"                    # Hunspell dictionary language (default: "en_US")
words_file = ".zspell-words"          # Path to custom words file (default: ".zspell-words")
auto_add_words = false                # Auto-add misspelled words to words_file (default: false)
dict_dir = "/usr/share/hunspell"      # Directory of the hunspell .aff/.dic files (default: "/usr/share/hunspell")
dep_auto = []                       # Extra inputs that are skipped when missing (default: [])
dep_inputs = []                     # Additional files that trigger rebuilds when changed
```

| Key | Type | Default | Description |
| ----- | ------ | --------- | ------------- |
| `src_extensions` | string[] | `[".md"]` | File extensions to discover |
| `language` | string | `"en_US"` | Hunspell dictionary language (requires system package) |
| `words_file` | string | `".zspell-words"` | Path to custom words file (relative to project root) |
| `auto_add_words` | bool | `false` | Auto-add misspelled words to words_file instead of failing (also available as `--auto-add-words` CLI flag) |
| `dict_dir` | string | `"/usr/share/hunspell"` | Directory containing the hunspell `.aff`/`.dic` files for `language` |
| `dep_auto` | string[] | `[]` | Extra inputs that are skipped when missing; the words file and dictionary files are added to this list automatically |
| `dep_inputs` | string[] | `[]` | Extra files whose changes trigger rebuilds |

## Batch support

The tool accepts multiple files on the command line. When batching is enabled (default), rsconstruct passes all files in a single invocation for better performance.

## Clean behavior

This processor is a Checker — `rsconstruct clean outputs` is a no-op for it (checkers produce no outputs). See [Clean behavior](../../processors.md#clean-behavior) and [`rsconstruct clean`](../../commands.md#rsconstruct-clean).
