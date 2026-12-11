# tera

Scans Tera template files for `{% include %}`, `{% import %}`, and `{% extends %}` directives and adds referenced template files as dependencies.

**Builtin**: Yes.

**Auto-detects**: Projects with `.tera` files.

## Features

- Extracts paths from `{% include "path" %}`, `{% import "path" %}`, and `{% extends "path" %}`
- Handles both double- and single-quoted paths
- Tracks the file read by `load_python`, `load_lua`, `load_data`, `load_json`, `load_toml`, `load_csv`, `toml_get` (their `path=` argument) and `version_str` (`path=`, or `config/version.py` when called without one) as a content-tracked input
- Mixes the resolved file set of `glob`, `git_count_files`, `grep_count` and `workflow_names` and the command text of `shell_output` into the product's cache key (see the [tera processor](../processor/generator/tera.md) for what each function does)
- Resolves a template or data file that another product generates, before it exists: the template is rendered after its producer (see [Generated files](../analyzers.md#generated-files))

This ensures that when an included template changes, any template that includes it is rebuilt.

## Caching

A template's scan is cached in the dependency cache like any analyzer's, with its cache-key pieces. The entry is dropped, and the template scanned again, when:

- the template or any file it depends on changes (an included template is a dependency, so a `glob` call added inside an include is found);
- a path the template names that resolved to nothing now exists, or is now declared as the output of a product;
- a glob (`glob`, `grep_count`, `workflow_names`, a `depends_on` pattern of `shell_output`) matches a different set of files, `git_count_files` sees a different set of tracked files, or the year `copyright_years` renders has changed. The scan records each of these reads as a probe and every build repeats them: a glob is expanded and `git ls-files` runs once per template that uses it, which is what a build always paid.

A template that uses none of the functions in the last item costs a `stat` of itself and of each dependency. Until version 0.9.220 the analyzer scanned every template on every build; a project with thousands of templates spent most of a no-op build there.

## Path resolution

Every path is resolved against the project root and nothing else, exactly as the tera processor resolves it: the processor registers each includable template under its project-relative path (so `{% include "tera.snippets/footer.tera" %}` is the only spelling that renders), and the loader functions open `path=` relative to the directory rsconstruct runs in. A path relative to the template's own directory is neither rendered nor tracked. The analyzer resolving a path the processor would not read (or the reverse) would track the wrong file, so the two deliberately share one rule.

## Function arguments

The analyzer reads function calls the way the Tera parser does: arguments are `name=value` pairs in any order, string literals may use `"`, `'` or backticks, and a `)` or `,` inside a string literal is part of the string. `shell_output(command="echo $(uname -r)", depends_on=["conf/*"])` is therefore a complete call with its `depends_on`. Only literal values can be tracked: `shell_output` requires `depends_on` to be a literal list of glob patterns, and a `path=` or `pattern=` that is a variable is not followed.

## Configuration

```toml
[analyzer.tera]
enabled = true   # the only field; false keeps the stanza but skips the analyzer
```
