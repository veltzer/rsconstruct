//! What a command is run for: the build it belongs to and, when a product
//! (or a batch of them) is executing, what that product declares.
//!
//! An [`Invocation`] is handed to `Processor::execute` / `execute_batch`
//! and from there to every `run_command*` call, which reads three things
//! from it: the tools the processor declared (checked in debug builds), the
//! sandbox spec the command is wrapped by, and the read-trace spec it is
//! watched under. It dereferences to the [`BuildContext`], so everything
//! that takes the build context takes an invocation as well.
//!
//! Until 2026-12 those three lived in three thread-locals, set and cleared
//! by hand around `execute` at each executor site. Nothing tied a command
//! to them but the thread it happened to run on: a processor that ran a
//! command from a thread of its own lost the sandbox, the trace and the
//! tool check without a word. Carried as a value, the invocation goes
//! wherever the processor takes it, and a command run without one says so
//! in its source ([`Invocation::outside`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::build_context::BuildContext;

/// The build a command runs in and the product it runs for.
pub struct Invocation<'a> {
    build: &'a BuildContext,
    /// The tools the running processor declared; `None` when nothing is
    /// checked (outside a product, in a sandboxed child's parent, or for a
    /// command the user wrote — see [`unchecked`](Self::unchecked)).
    tools: Option<Vec<String>>,
    /// The sandbox the product's commands run in. Shared, not copied, by
    /// [`unchecked`](Self::unchecked): a processor adds to it while it
    /// executes and a settled run updates it.
    sandbox: Arc<crate::sandbox::Slot>,
    read_trace: Option<Arc<crate::read_trace::Spec>>,
    /// The graph being executed, for [`is_declared_output`](Self::is_declared_output).
    /// Set by the executor; None outside a build's execution (a planner, a
    /// sandboxed child, a test).
    graph: Option<&'a parking_lot::RwLock<crate::graph::BuildGraph>>,
}

impl<'a> Invocation<'a> {
    /// A command that belongs to no product and no processor: a tool
    /// probe, an install, an analyzer's scan. It runs natively, untraced
    /// and with no tool check, but under the build's interrupt handling
    /// and command timeout like any other.
    pub fn outside(build: &'a BuildContext) -> Self {
        Self::of_product(build, None, None, None)
    }

    /// A planner: a command the processor instance `label` runs during
    /// discovery to learn what its products are. No product exists yet, so
    /// it has a sandbox of its own, made from what the processor declares:
    /// its config (`standard`: execution model, `sandbox_writable`,
    /// network) and its `tools`, which are checked like a product's. It
    /// may write beneath `scratch`, the directories rsconstruct gave it,
    /// and nowhere else in the project.
    pub fn of_planner(
        build: &'a BuildContext,
        label: &str,
        standard: &crate::config::StandardConfig,
        tools: Vec<String>,
        scratch: &[PathBuf],
    ) -> Self {
        let sandbox = crate::sandbox::spec_for_planner(
            standard,
            build.execution_model(),
            label,
            scratch,
            &tools,
        );
        Self::of_product(build, Some(tools), sandbox, None)
    }

    /// The invocation of a product (or batch) of a processor that declared
    /// `tools`, sandboxed by `sandbox` and traced by `read_trace` where
    /// those are given.
    pub fn of_product(
        build: &'a BuildContext,
        tools: Option<Vec<String>>,
        sandbox: Option<crate::sandbox::Spec>,
        read_trace: Option<crate::read_trace::Spec>,
    ) -> Self {
        Self {
            build,
            tools,
            sandbox: Arc::new(crate::sandbox::Slot::new(sandbox)),
            read_trace: read_trace.map(Arc::new),
            graph: None,
        }
    }

    /// This invocation, as part of executing `graph`.
    pub const fn in_graph(
        mut self,
        graph: &'a parking_lot::RwLock<crate::graph::BuildGraph>,
    ) -> Self {
        self.graph = Some(graph);
        self
    }

    /// Whether some product of the graph being executed owns `path`: it is
    /// a declared output file, or it lies under a declared output
    /// directory (`BuildGraph::owner_of`). A processor that inspects a
    /// shared output directory after its tool ran (the mass generator's
    /// plan-vs-build check) asks this to tell a neighbor's file from one
    /// its tool wrote off-plan.
    ///
    /// The graph itself answers, as it is now: this used to be a set copied
    /// into the build context before execution, a second copy that a graph
    /// changed mid-build (re-analysis) would have left stale.
    pub fn is_declared_output(&self, path: &Path) -> bool {
        self.graph
            .is_some_and(|graph| graph.read().owner_of(path).is_some())
    }

    /// This invocation without the declared-tools check, for a command the
    /// user wrote (a source file's shell directive): it may name any
    /// program. Still the same product, in the same sandbox.
    pub fn unchecked(&self) -> Self {
        Self {
            build: self.build,
            tools: None,
            sandbox: Arc::clone(&self.sandbox),
            read_trace: self.read_trace.clone(),
            graph: self.graph,
        }
    }

    /// The tools the running processor declared, when they are checked.
    pub fn declared_tools(&self) -> Option<&[String]> {
        self.tools.as_deref()
    }

    /// The sandbox this invocation's commands run in.
    pub(crate) const fn sandbox(&self) -> &Arc<crate::sandbox::Slot> {
        &self.sandbox
    }

    /// The read-trace spec this invocation's commands are watched under.
    pub(crate) fn read_trace(&self) -> Option<&crate::read_trace::Spec> {
        self.read_trace.as_deref()
    }

    /// Whether the product runs inside bwrap: it runs sandboxed, or this
    /// whole process does (an rsconstruct started by a sandboxed tool, such
    /// as a test run by a sandboxed `cargo nextest`, runs its own products
    /// natively but still inside the outer bwrap). A processor whose tool
    /// runs Chromium asks this to turn Chromium's own sandbox off, which
    /// cannot start inside bwrap; natively it stays on. See
    /// docs/src/internal/sandbox-chromium.md.
    pub fn in_sandbox(&self) -> bool {
        self.sandbox.is_sandboxed() || crate::sandbox::inside_outer_sandbox()
    }

    /// Add `dir` to the product's output directories, if it runs sandboxed.
    /// For the private directories rsconstruct itself gives a tool to write
    /// into during a product — a mass generator's staging and doctrees
    /// directories under `.rsconstruct/` — whose contents rsconstruct
    /// checks against its own plan afterwards. A no-op natively.
    pub fn declare_output_dir(&self, dir: &Path) {
        self.sandbox.declare_output_dir(dir);
    }

    /// Let the product, when it runs sandboxed, write anything beneath
    /// `dirs`. A mass generator calls this with its `output_dirs`: it
    /// checks what its tool wrote there against its plan itself (an error,
    /// or a warning with `loose_manifest`), with a message that says which
    /// files are off the plan, so the sandbox leaves those directories to
    /// that check. pdflatex calls it with the scratch directory its passes
    /// share and it removes afterwards. Natively it does nothing.
    pub fn allow_output_dirs(&self, dirs: &[PathBuf]) {
        self.sandbox.allow_output_dirs(dirs);
    }
}

impl std::ops::Deref for Invocation<'_> {
    type Target = BuildContext;

    fn deref(&self) -> &BuildContext {
        self.build
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// The graph answers who owns a path, as it stands when asked: a
    /// declared file, anything under a declared output directory, and a
    /// product added after the invocation was made.
    #[test]
    fn declared_outputs_are_asked_of_the_live_graph() {
        let build = BuildContext::new();
        let mut g = crate::graph::BuildGraph::new();
        g.add_product(
            vec!["a.md".into()],
            vec!["_site/data/companies.json.gz".into()],
            "site",
            None,
        )
        .unwrap();
        g.add_product_with(
            vec!["logos.src".into()],
            Vec::new(),
            "logos",
            None,
            None,
            vec!["_site/logos".into()],
        )
        .unwrap();
        let graph = parking_lot::RwLock::new(g);
        let ctx = Invocation::of_product(&build, None, None, None).in_graph(&graph);
        assert!(ctx.is_declared_output(Path::new("_site/data/companies.json.gz")));
        assert!(ctx.is_declared_output(Path::new("_site/logos/redhat.svg")));
        assert!(ctx.is_declared_output(Path::new("_site/logos/deep/er.svg")));
        assert!(!ctx.is_declared_output(Path::new("_site/logos-old/x.svg")));
        assert!(!ctx.is_declared_output(Path::new("_site/en/index.html")));
        assert!(
            ctx.unchecked()
                .is_declared_output(Path::new("_site/logos/a.svg"))
        );

        graph
            .write()
            .add_product(
                vec!["en.md".into()],
                vec!["_site/en/index.html".into()],
                "late",
                None,
            )
            .unwrap();
        assert!(ctx.is_declared_output(Path::new("_site/en/index.html")));

        let outside = Invocation::outside(&build);
        assert!(!outside.is_declared_output(Path::new("_site/logos/a.svg")));
    }

    /// The declared-tools check goes with the invocation onto a thread the
    /// processor starts itself. Kept in thread-locals it stayed behind on
    /// the worker thread, and such a command ran unchecked and unsandboxed.
    ///
    /// The check is asked directly, not through the panic it raises: that
    /// panic is a `debug_assert!`, which a release build leaves out, so a
    /// test that waited for it failed under `cargo test --release`.
    #[test]
    fn a_command_on_another_thread_is_still_the_products() {
        crate::runtime_flags::init_for_test();
        let build = BuildContext::new();
        let invocation = Invocation::of_product(&build, Some(vec!["true".into()]), None, None);
        let undeclared = |program: &'static str| {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        crate::processor::undeclared_tool(&invocation, &Command::new(program))
                    })
                    .join()
                    .unwrap()
            })
        };
        assert_eq!(undeclared("true"), None);
        assert_eq!(undeclared("/bin/true"), None);
        assert_eq!(
            undeclared("false"),
            Some("false".to_string()),
            "an undeclared tool must be seen on any thread"
        );
        // The declared tool runs from that thread like from any other.
        let ran = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    crate::processor::run_command_capture(&invocation, &Command::new("true"))
                        .map(|output| output.status.success())
                })
                .join()
                .unwrap()
        });
        assert!(matches!(ran, Ok(true)));
    }

    /// A command the user wrote may name any program; one outside a
    /// product is not checked at all.
    #[test]
    fn unchecked_and_outside_invocations_run_any_program() {
        crate::runtime_flags::init_for_test();
        let build = BuildContext::new();
        let invocation = Invocation::of_product(&build, Some(vec!["true".into()]), None, None);
        for ctx in [invocation.unchecked(), Invocation::outside(&build)] {
            let output =
                crate::processor::run_command_capture(&ctx, &Command::new("false")).unwrap();
            assert!(!output.status.success());
        }
    }
}
