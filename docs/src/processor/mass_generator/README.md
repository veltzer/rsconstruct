# Mass Generators

A mass generator wraps a tool that produces many files in one invocation
*and* can say in advance which files those will be. Its planner computes a
manifest at discovery time; every entry becomes a product of its own, with its
own inputs and blob cache entry, and the tool's `command` runs at most once per
build.

That one run is a unit of work. rsconstruct waits until every product the run
writes is ready, then runs the tool once for the ones whose inputs changed;
`--retry` retries the whole run. The tool rewrites every file, but a product
whose inputs did not change gets its cached file back afterwards, so a file
the tool writes differently on every run (a feed's timestamp) does not make
what reads it rebuild. A file planned from another file of the same run, or a
run that depends on its own products through other processors, is an error:
one run cannot read what it has yet to write.

The planner runs in the processor's sandbox like the tool itself: it may read
the project, and write only its own scratch directory. See [Processor Types](../../processor-types.md#mass-generator) for how
mass generators work.

Built-in mass generators include `processor.mass_generator.generic` (driven
entirely by config — any tool that honors the manifest contract plugs into it
without a new processor file), static site and documentation builders
(`mdbook`, `jekyll`, `sphinx`, `zola`), project compilers (`cargo`, `cc`,
`linux_module`), and package installers (`gem`, `npm`, `pip`).

Run `rsconstruct processor list` for the full list with each processor's type.
