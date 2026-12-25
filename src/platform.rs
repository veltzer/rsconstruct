//! Unix-specific OS operations, isolated behind named wrappers.
//!
//! `RSConstruct` is Linux-only (the platform the release matrix builds).
//! This module exists to keep `std::os::unix` imports and
//! `libc` calls out of the rest of the codebase, not to abstract over a
//! second platform: there are no `#[cfg(not(unix))]` branches here, because
//! there is no non-unix build to serve.
//!
//! The wrappers stay even though they no longer switch on anything — they
//! give the OS-level operations names the call sites can read, and they
//! remain the one place to look if a port is ever attempted.

/// Reset SIGPIPE to default behavior so piping to head/less doesn't cause errors.
pub fn reset_sigpipe() {
    // SAFETY: signal(2) with SIG_DFL installs no handler, so there is no
    // callback to be sound about; it runs first thing in main(), before any
    // thread exists.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

/// Get the Unix permission mode bits for a file.
pub fn get_mode(metadata: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode()
}

/// Whether package-manager invocations should be prefixed with `sudo`.
///
/// Returns false when:
/// - Already running as root (uid 0). sudo is a no-op and may not exist
///   (e.g. inside a bare ubuntu container).
/// - sudo is not on PATH. We can't use it; let the package manager fail
///   on its own with its native "are you root?" message.
///
/// Returns true otherwise (the normal local-dev case: non-root user with
/// passwordless or interactive sudo configured).
pub fn needs_sudo() -> bool {
    !is_root() && which::which("sudo").is_ok()
}

/// Whether the current process runs as root (effective uid 0).
pub fn is_root() -> bool {
    // SAFETY: geteuid(2) takes no arguments, touches no memory and cannot fail.
    (unsafe { libc::geteuid() }) == 0
}

/// Whether the current user may write to `path` (access(2) with `W_OK`).
/// A path that doesn't exist is "not writable" — callers that care about
/// creatability must check an existing ancestor themselves.
pub fn path_is_writable(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(cpath) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `cpath` is a NUL-terminated string that outlives the call, and
    // access(2) only reads it.
    unsafe { libc::access(cpath.as_ptr(), libc::W_OK) == 0 }
}

/// Set an environment variable for this process and everything it spawns.
///
/// `std::env::set_var` is unsafe in edition 2024 because mutating the
/// environment while another thread reads it is a data race. The one caller
/// is the PATH augmentation at the top of `main()`, before any thread —
/// tokio's included — exists. Do not call this after startup.
pub fn set_env(key: &str, value: &std::ffi::OsStr) {
    // SAFETY: the caller runs before any thread exists (see above), so no
    // other thread can be reading the environment.
    unsafe { std::env::set_var(key, value) }
}

/// The running kernel's release, as `uname -r` prints it.
pub fn kernel_release() -> std::io::Result<String> {
    std::fs::read_to_string("/proc/sys/kernel/osrelease").map(|s| s.trim().to_string())
}

/// Expand a leading `~/` to the user's home directory (`$HOME`). Any other
/// path, and `~/…` when `HOME` is unset, is returned unchanged.
pub fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{home}/{rest}");
    }
    path.to_string()
}

/// Create a symbolic link to a file.
pub fn symlink_file(original: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(original, link)
}

/// Create `path` as a new directory only its owner can enter. Fails when
/// anything already stands there: a directory someone else made first is
/// not private, whatever its mode says now.
pub fn create_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

/// Set file permissions from a Unix mode.
pub fn set_permissions_mode(path: &std::path::Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// The parts of a file's status that move when its content may have changed.
///
/// mtime alone is not enough: `cp -p`, `tar x` and `rsync -a` write new
/// content and then set mtime back to the source's. Size catches most such
/// rewrites, the inode catches a file replaced by rename, and ctime — which
/// no user-space call can set, and which every write and every mtime change
/// bumps — catches the rest. This is the set git's index compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileStamp {
    pub mtime_secs: i64,
    pub mtime_nanos: i64,
    pub ctime_secs: i64,
    pub ctime_nanos: i64,
    pub size: u64,
    pub inode: u64,
}

impl FileStamp {
    /// Whether the file's content or status changed within `window_secs`
    /// of `now_secs` (Unix time), judged by the later of mtime and ctime.
    pub const fn changed_within(&self, now_secs: i64, window_secs: i64) -> bool {
        let latest = if self.ctime_secs > self.mtime_secs {
            self.ctime_secs
        } else {
            self.mtime_secs
        };
        now_secs - latest < window_secs
    }
}

/// Read a [`FileStamp`] from already-fetched metadata.
pub fn file_stamp(metadata: &std::fs::Metadata) -> FileStamp {
    use std::os::unix::fs::MetadataExt;
    FileStamp {
        mtime_secs: metadata.mtime(),
        mtime_nanos: metadata.mtime_nsec(),
        ctime_secs: metadata.ctime(),
        ctime_nanos: metadata.ctime_nsec(),
        size: metadata.size(),
        inode: metadata.ino(),
    }
}

/// The file system's preferred I/O size for the file (`st_blksize`).
pub fn block_size(metadata: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    metadata.blksize()
}

/// The signals that ask rsconstruct to stop: Ctrl+C (SIGINT), a plain
/// `kill` or a supervisor shutting down (SIGTERM), and a closed terminal
/// (SIGHUP).
pub struct StopSignals {
    interrupt: tokio::signal::unix::Signal,
    terminate: tokio::signal::unix::Signal,
    hangup: tokio::signal::unix::Signal,
}

impl StopSignals {
    /// Wait for the next of the signals.
    pub async fn recv(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
            _ = self.hangup.recv() => {}
        }
    }
}

/// Register the stop signals. Must be called inside a tokio runtime.
///
/// All three are handled, not only SIGINT: every tool runs in a process
/// group of its own (see [`own_process_group`]), so nothing but rsconstruct
/// itself can stop it. With SIGTERM and SIGHUP left at their default
/// disposition, `kill`, a CI job being canceled or a closed terminal
/// ended rsconstruct at once and left its compilers and linters running.
///
/// Registration happens at call time — unlike `tokio::signal::ctrl_c()`,
/// which registers only when its future is first polled — so the caller can
/// signal "handler installed" deterministically and close the startup window
/// where a Ctrl+C would hit the default disposition and kill the process
/// with no cleanup.
pub fn stop_signals() -> std::io::Result<StopSignals> {
    use tokio::signal::unix::{SignalKind, signal};
    Ok(StopSignals {
        interrupt: signal(SignalKind::interrupt())?,
        terminate: signal(SignalKind::terminate())?,
        hangup: signal(SignalKind::hangup())?,
    })
}

/// Make the child `cmd` starts the leader of a new process group, so that
/// [`kill_process_group`] can reach everything it goes on to start.
pub fn own_process_group(cmd: &mut tokio::process::Command) {
    cmd.process_group(0);
}

/// Kill every process in the group led by `leader` (a child started after
/// [`own_process_group`], not yet waited for). A group that is already
/// gone is not an error: there is nothing left to kill.
pub fn kill_process_group(leader: u32) {
    let Ok(pgid) = libc::pid_t::try_from(leader) else {
        return;
    };
    // SAFETY: killpg(2) takes two integers and touches no memory of ours.
    // The leader has not been waited for, so its id still names its group
    // and cannot have been given to another process.
    unsafe {
        libc::killpg(pgid, libc::SIGKILL);
    }
}

/// Whether `metadata` describes an overlayfs whiteout: a character device
/// with device number 0:0, which overlayfs leaves in its upper directory to
/// record that a lower file was deleted. Used by the sandbox
/// (`src/sandbox.rs`) to see what a tool removed.
pub fn is_overlay_whiteout(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    metadata.file_type().is_char_device() && metadata.rdev() == 0
}

/// Read the extended attribute `name` of `path` without following a
/// symlink. `None` when the attribute is absent.
pub fn get_xattr(path: &std::path::Path, name: &str) -> std::io::Result<Option<Vec<u8>>> {
    xattr::get(path, name)
}
