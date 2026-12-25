/// Add context to a Result with automatic <file:line> location.
///
/// Usage:
///   `ctx(fs::read(&path)`, "Failed to read config")?;
///   let data = `ctx(fs::read(&path)`, &format!("Failed to read {}", `path.display()`))?;
///
/// Produces error messages like:
///   "Failed to read config at src/config/mod.rs:42: No such file or directory"
///
/// The source error is kept in the anyhow chain (context, not a formatted
/// string): `classify_error` walks the chain looking for `io::Error`, so a
/// version of this that stringified the source made exit code 5 (`IoError`)
/// unreachable for everything routed through here.
#[track_caller]
pub fn ctx<T, E>(r: Result<T, E>, msg: &str) -> anyhow::Result<T>
where
    E: std::error::Error + Send + Sync + 'static,
{
    let loc = std::panic::Location::caller();
    r.map_err(|e| {
        anyhow::Error::new(e).context(format!("{} at {}:{}", msg, loc.file(), loc.line()))
    })
}

/// Like `ctx()` but for Option — converts None to an error with <file:line> location.
#[track_caller]
pub fn ctx_opt<T>(r: Option<T>, msg: &str) -> anyhow::Result<T> {
    let loc = std::panic::Location::caller();
    r.ok_or_else(|| anyhow::anyhow!("{} at {}:{}", msg, loc.file(), loc.line()))
}

/// Run one processor call, turning a panic into an error for its products.
///
/// The builtin checkers parse arbitrary user files; an "internal error"
/// `panic!` in one of them used to unwind the worker, and the thread scope
/// re-raised it on exit, so one bad file failed the whole build instead of
/// its own product. `what` names the call in the error.
///
/// The guard goes around one file's work, not around a loop over files: a
/// guard around the loop gave every file of a batch (or of a sandboxed
/// child) the error of the one that panicked.
pub fn guard_panic<T>(
    what: impl FnOnce() -> String,
    call: impl FnOnce() -> T,
) -> anyhow::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).map_err(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".to_string());
        anyhow::anyhow!("{} panicked: {message}", what())
    })
}

/// Centralized catalog of `.expect()` messages for internal errors.
///
/// Every `expect()` in production code should reference a constant from this
/// module so that messages stay consistent and are easy to grep for.
// -- Product / graph lookups --
pub const INVALID_PRODUCT_ID: &str = "internal error: invalid product id";
pub const EMPTY_PRODUCT_INPUTS: &str = "internal error: product has no inputs";
pub const EMPTY_PRODUCT_OUTPUTS: &str = "internal error: product has no outputs";
pub const PROCESSOR_NOT_IN_MAP: &str = "internal error: processor not in map";
pub const PROCESSOR_NOT_IN_TOTALS: &str =
    "internal error: processor not in total_per_processor map";

// -- Progress bar --
pub const INVALID_PROGRESS_TEMPLATE: &str = "internal error: invalid progress bar template";

// -- Regex compilation (compile-time constant patterns) --
pub const INVALID_REGEX: &str = "internal error: invalid regex";

// -- Serialization --
pub const JSON_SERIALIZE: &str = "internal error: failed to serialize JSON";
pub const CONFIG_SERIALIZE: &str = "internal error: failed to serialize config";

// -- Config resolution --
pub const SCAN_CONFIG_NOT_RESOLVED: &str = "internal error: scan fields not resolved";
pub const CAPTURE_GROUP_MISSING: &str = "internal error: capture group missing";

// -- Runtime / system --
pub const TOKIO_RUNTIME: &str = "internal error: failed to create tokio runtime";
pub const SIGNAL_HANDLER_RUNTIME: &str = "internal error: failed to create signal handler runtime";
pub const SIGNAL_LISTEN: &str = "internal error: failed to listen for Ctrl+C";
pub const SYSTEM_CLOCK: &str = "internal error: system clock before UNIX epoch";

#[cfg(test)]
mod tests {
    use super::*;

    /// A panicking processor call becomes an error naming the call and the
    /// panic message; a normal return passes through untouched.
    #[test]
    fn guard_panic_turns_a_panic_into_an_error() {
        assert_eq!(guard_panic(|| "call".to_string(), || 7).unwrap(), 7);
        let err = guard_panic(
            || "[p] a.lua".to_string(),
            || -> i32 { panic!("internal error: bad offset") },
        )
        .unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "[p] a.lua panicked: internal error: bad offset"
        );
        let n = 3;
        let err =
            guard_panic(|| "x".to_string(), || -> i32 { panic!("failed at {n}") }).unwrap_err();
        assert_eq!(format!("{err:#}"), "x panicked: failed at 3");
    }
}
