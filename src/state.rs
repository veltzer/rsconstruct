//! The one owner of `.rsconstruct/`, the project's state directory.
//!
//! Every store rsconstruct keeps for a project lives in that directory:
//! the cache index and its objects, the dependency, mtime and web caches,
//! the record of the last build's outputs, the installed tools, and the
//! scratch directories of the sandbox, the read trace and the mass
//! generators. Each used to spell the directory's name itself (twelve
//! modules held a `".rsconstruct"` literal), open its own database with its
//! own error text, and decide alone what a damaged entry means. This module
//! holds the three things they must agree on:
//!
//! - **The layout.** Every path below the directory is a constant here, so
//!   the list of what `.rsconstruct/` contains is this file.
//! - **Opening a database.** [`open`] is the only way a store's database is
//!   opened. A database that cannot be opened is an error that says which
//!   of three things happened (see `db::open`): another process holds it,
//!   the file system refused, or the file is damaged and `rsconstruct cache
//!   clear` removes it. No store deletes or recreates a database by itself.
//! - **A damaged entry.** [`decode`] is the only way a stored entry is
//!   parsed. An entry that does not parse is a miss, so the build computes
//!   it again and writes it over, and it is reported: once per store and
//!   run, not once per entry.
//!
//! Removing the directory ([`clear_state_dir`]) lives here for the same
//! reason: what survives a clear is a fact about the layout.

use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The state directory, relative to the project root.
pub const DIR: &str = ".rsconstruct";

/// The installed tools of the project (see `tool_store`). Not build state:
/// they survive every clear.
pub const TOOLS_DIR: &str = ".rsconstruct/tools";
/// The name of [`TOOLS_DIR`] inside the state directory.
const TOOLS_NAME: &str = "tools";

/// The cached objects, named by content (see `object_store`).
pub const OBJECTS_DIR: &str = ".rsconstruct/objects";

/// Where each sandboxed run keeps its overlay directories (see `sandbox`).
/// Inside the project so that moving an output from the upper directory
/// into the tree is a rename, not a copy.
pub const SANDBOX_DIR: &str = ".rsconstruct/sandbox";
/// The name of [`SANDBOX_DIR`] inside the state directory.
pub const SANDBOX_NAME: &str = "sandbox";

/// The files the read trace writes (see `read_trace`).
pub const READ_TRACE_DIR: &str = ".rsconstruct/read-trace";

/// Staging and state directories of the mass generators.
pub const MASS_GENERATOR_DIR: &str = ".rsconstruct/mass_generator";

/// The record of the outputs the last full build wrote (see `orphans`).
pub const OUTPUT_RECORD: &str = ".rsconstruct/outputs.json";
/// The name of [`OUTPUT_RECORD`] inside the state directory.
const OUTPUT_RECORD_NAME: &str = "outputs.json";

/// A database of the state directory. Each is one redb file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Db {
    /// The cache index: descriptors, processor configs, tree owners.
    Cache,
    /// What each analyzer found each source file depends on.
    Deps,
    /// The checksum of each file by path, size and mtime.
    Mtime,
    /// Bodies of fetched URLs.
    Web,
}

impl Db {
    /// The file name inside the state directory.
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Cache => "db.redb",
            Self::Deps => "deps.redb",
            Self::Mtime => "mtime.redb",
            Self::Web => "webcache.redb",
        }
    }

    /// What error messages call it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cache => "Cache database",
            Self::Deps => "Dependency cache",
            Self::Mtime => "Mtime cache",
            Self::Web => "Web cache",
        }
    }

    /// The path of the database of the project at `root` (`""` for the
    /// current directory).
    pub fn path_in(self, root: &Path) -> PathBuf {
        root.join(DIR).join(self.file_name())
    }

    /// The path of the database of the project in the current directory.
    pub fn path(self) -> PathBuf {
        self.path_in(Path::new(""))
    }

    /// The flag that records that a damaged entry of this database was
    /// already reported in this run.
    const fn reported(self) -> &'static AtomicBool {
        static CACHE: AtomicBool = AtomicBool::new(false);
        static DEPS: AtomicBool = AtomicBool::new(false);
        static MTIME: AtomicBool = AtomicBool::new(false);
        static WEB: AtomicBool = AtomicBool::new(false);
        match self {
            Self::Cache => &CACHE,
            Self::Deps => &DEPS,
            Self::Mtime => &MTIME,
            Self::Web => &WEB,
        }
    }
}

/// Open a database of the project in the current directory, creating the
/// state directory and the database when they do not exist.
pub fn open(db: Db) -> Result<redb::Database> {
    open_in(db, Path::new(""))
}

/// [`open`] for the project at `root`. Lets tests use a tempdir without
/// changing the process-wide current directory.
pub fn open_in(db: Db, root: &Path) -> Result<redb::Database> {
    let dir = root.join(DIR);
    fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create the state directory {}", dir.display()))?;
    crate::db::open(&db.path_in(root), db.label())
}

/// Parse a stored entry of `db`. An entry that does not parse is a miss
/// (`None`): the caller computes the value again and writes it over the
/// damaged one. The first such entry of each database is reported; the
/// rest are not, since a format that changed damages every entry at once
/// and one line says so as well as ten thousand.
pub fn decode<T: serde::de::DeserializeOwned>(db: Db, key: &str, bytes: &[u8]) -> Option<T> {
    match serde_json::from_slice(bytes) {
        Ok(value) => Some(value),
        Err(e) => {
            if !db.reported().swap(true, Ordering::Relaxed) {
                crate::output::warn(&format!(
                    "{} ({}): the entry for '{key}' cannot be read ({e}); treating it and any \
                     other such entry as a miss, the build rewrites them",
                    db.label(),
                    db.path().display()
                ));
            }
            None
        }
    }
}

/// How much of the state directory [`clear_state_dir`] removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    /// `cache clear`: everything a build can compute again. The record of
    /// the outputs the last full build wrote ([`OUTPUT_RECORD`])
    /// stays: without it, outputs whose product has since gone are never
    /// recognized as orphans and stay on disk for good.
    Cache,
    /// `clean all`: the whole reset, the record included (the outputs it
    /// lists are removed by the same command).
    Everything,
}

/// Whether the entry `name` of the state directory survives a clear: the
/// installed tools always (they are not a cache of anything the build
/// produced, and a build right after a clear needs them), the output
/// record under [`Clear::Cache`].
fn survives_clear(name: &std::ffi::OsStr, clear: Clear) -> bool {
    name == TOOLS_NAME || (clear == Clear::Cache && name == OUTPUT_RECORD_NAME)
}

/// Take the lock redb holds on each database in `dir`, so that the
/// directory is cleared only when no other rsconstruct process is using
/// it. The files are locked, not opened as databases: clearing must work
/// on a corrupted one. The returned files hold the locks until dropped.
fn lock_databases(dir: &Path) -> Result<Vec<fs::File>> {
    let entries =
        fs::read_dir(dir).with_context(|| format!("Failed to read directory {}", dir.display()))?;
    let mut locked = Vec::new();
    for entry in entries {
        let path = entry
            .with_context(|| format!("Failed to read directory {}", dir.display()))?
            .path();
        if path.extension().is_none_or(|ext| ext != "redb") || !path.is_file() {
            continue;
        }
        let file =
            fs::File::open(&path).with_context(|| format!("Failed to open {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => locked.push(file),
            Err(fs::TryLockError::WouldBlock) => anyhow::bail!(
                "Another rsconstruct process is using {}: not clearing {} under it.\n\
                 Wait for it to finish, or check for stale processes.",
                path.display(),
                dir.display()
            ),
            Err(fs::TryLockError::Error(e)) => {
                return Err(e).with_context(|| format!("Failed to lock {}", path.display()));
            }
        }
    }
    Ok(locked)
}

/// Remove the `.rsconstruct` state directory `dir`, except for its `tools/`
/// and, for `cache clear`, the record of the last build's outputs (see
/// [`Clear`]). Returns whether anything was removed.
///
/// `cache clear` is refused while another rsconstruct process has a
/// database in `dir` open: it used to delete the cache from under a running
/// build, which then failed on, or wrote into, a directory that was half
/// gone.
///
/// The sandbox directory goes first, through the sandbox's own removal: a
/// build killed mid-run leaves overlayfs `work/work` directories with mode
/// 000 in it, which a plain `remove_dir_all` cannot delete.
pub fn clear_state_dir(dir: &Path, clear: Clear) -> Result<bool> {
    if !dir.exists() {
        return Ok(false);
    }
    // `clean all` runs with a `Builder`, which has the cache database open
    // and so holds its lock already; taking it again here would only
    // collide with ourselves.
    let _databases = match clear {
        Clear::Cache => lock_databases(dir)?,
        Clear::Everything => Vec::new(),
    };
    let sandbox = dir.join(SANDBOX_NAME);
    let mut removed = sandbox.exists();
    crate::sandbox::remove_sandbox_dir(&sandbox)?;
    let entries =
        fs::read_dir(dir).with_context(|| format!("Failed to read directory {}", dir.display()))?;
    let mut kept = false;
    for entry in entries {
        let entry = entry.with_context(|| format!("Failed to read directory {}", dir.display()))?;
        if survives_clear(&entry.file_name(), clear) {
            kept = true;
            continue;
        }
        let path = entry.path();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        let result = if is_dir {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        result.with_context(|| format!("Failed to remove {}", path.display()))?;
        removed = true;
    }
    if !kept {
        fs::remove_dir(dir).with_context(|| format!("Failed to remove {}", dir.display()))?;
        removed = true;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The full paths and the names inside the directory are spelled out
    /// separately (a constant cannot be joined from two others without a
    /// macro); this keeps them in step, and every path inside `DIR`.
    #[test]
    fn the_layout_is_consistent() {
        let inside = |name: &str| Path::new(DIR).join(name);
        assert_eq!(Path::new(TOOLS_DIR), inside(TOOLS_NAME));
        assert_eq!(Path::new(SANDBOX_DIR), inside(SANDBOX_NAME));
        assert_eq!(Path::new(OUTPUT_RECORD), inside(OUTPUT_RECORD_NAME));
        for path in [OBJECTS_DIR, READ_TRACE_DIR, MASS_GENERATOR_DIR] {
            assert!(Path::new(path).starts_with(DIR), "{path}");
        }
        let all = [Db::Cache, Db::Deps, Db::Mtime, Db::Web];
        let mut files: Vec<&str> = all.iter().map(|db| db.file_name()).collect();
        files.sort_unstable();
        files.dedup();
        assert_eq!(files.len(), all.len(), "two databases share a file");
        for db in all {
            assert!(db.path().starts_with(DIR));
            assert_eq!(
                Path::new(db.file_name()).extension(),
                Some(std::ffi::OsStr::new("redb")),
                "`cache compact` and the clear lock find databases by this extension"
            );
        }
    }

    /// A damaged entry is a miss, never an error, and a good one parses.
    #[test]
    fn a_damaged_entry_is_a_miss() {
        assert_eq!(decode::<Vec<u32>>(Db::Web, "k", b"[1,2]"), Some(vec![1, 2]));
        assert_eq!(decode::<Vec<u32>>(Db::Web, "k", b"not json"), None);
        assert_eq!(decode::<Vec<u32>>(Db::Web, "k2", b"{"), None);
    }

    /// Opening creates the state directory, and a second open of the same
    /// database is refused with the message that names the other process.
    #[test]
    fn open_creates_the_directory_and_reports_a_held_lock() {
        let tmp = tempfile::TempDir::new().unwrap();
        let db = open_in(Db::Deps, tmp.path()).unwrap();
        assert!(tmp.path().join(DIR).join("deps.redb").is_file());
        let err = open_in(Db::Deps, tmp.path()).unwrap_err().to_string();
        assert!(
            err.contains("Another rsconstruct process is using"),
            "{err}"
        );
        drop(db);
        open_in(Db::Deps, tmp.path()).unwrap();
    }

    /// Clearing the state directory keeps the tools and nothing else.
    #[test]
    fn clear_state_dir_keeps_tools() {
        let tmp = tempfile::TempDir::new().unwrap();
        let state = tmp.path().join(".rsconstruct");
        fs::create_dir_all(state.join("tools/bin")).unwrap();
        fs::create_dir_all(state.join("objects")).unwrap();
        fs::write(state.join("mtime.redb"), "").unwrap();
        assert!(clear_state_dir(&state, Clear::Everything).unwrap());
        let left: Vec<String> = fs::read_dir(&state)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, vec!["tools"]);

        // The record of the last build's outputs is not cache: `cache
        // clear` keeps it, the whole reset does not.
        fs::write(state.join("outputs.json"), "{}").unwrap();
        fs::write(state.join("mtime.redb"), "").unwrap();
        assert!(clear_state_dir(&state, Clear::Cache).unwrap());
        assert!(state.join("outputs.json").is_file());
        assert!(!state.join("mtime.redb").exists());
        assert!(clear_state_dir(&state, Clear::Everything).unwrap());
        assert!(!state.join("outputs.json").exists());

        let bare = tmp.path().join("bare");
        fs::create_dir_all(bare.join("objects")).unwrap();
        assert!(clear_state_dir(&bare, Clear::Everything).unwrap());
        assert!(!bare.exists());
        assert!(!clear_state_dir(&bare, Clear::Everything).unwrap());
    }

    /// A clear does not delete the cache from under a process that has it
    /// open, and goes through once that process is done.
    #[test]
    fn clear_state_dir_refuses_a_cache_in_use() {
        let tmp = tempfile::TempDir::new().unwrap();
        let state = tmp.path().join(".rsconstruct");
        fs::create_dir_all(state.join("objects")).unwrap();
        let db = open_in(Db::Mtime, tmp.path()).unwrap();
        let err = clear_state_dir(&state, Clear::Cache)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("Another rsconstruct process is using"),
            "{err}"
        );
        assert!(state.join("objects").is_dir(), "nothing was removed");
        drop(db);
        assert!(clear_state_dir(&state, Clear::Cache).unwrap());
        assert!(!state.exists());
    }

    /// A run a killed build left in the sandbox has a mode-000 overlayfs
    /// `work/work`; clearing the state directory removes it anyway, with and
    /// without a tools directory beside it.
    #[test]
    fn clear_state_dir_removes_leftover_sandbox_runs() {
        let tmp = tempfile::TempDir::new().unwrap();
        for with_tools in [true, false] {
            let state = tmp.path().join(format!("state-{with_tools}"));
            if with_tools {
                fs::create_dir_all(state.join("tools/bin")).unwrap();
            }
            let work = state.join(SANDBOX_NAME).join("4242-0/work/work");
            fs::create_dir_all(&work).unwrap();
            crate::platform::set_permissions_mode(&work, 0o000).unwrap();
            assert!(clear_state_dir(&state, Clear::Cache).unwrap());
            if with_tools {
                assert!(!state.join(SANDBOX_NAME).exists());
                assert!(state.join("tools").is_dir());
            } else {
                assert!(!state.exists());
            }
        }
    }
}
