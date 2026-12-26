use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

use super::{CacheDescriptor, ExplainAction, ObjectStore, RebuildReason, TreeEntry};

impl ObjectStore {
    /// Restore outputs from a cache descriptor. Returns Ok(true) if restored.
    ///
    /// Both the descriptor and the objects it names are pulled from the
    /// remote cache on a local miss when `remote_pull` is enabled.
    pub fn restore_from_descriptor(
        &self,
        ctx: &crate::build_context::BuildContext,
        cache_key: &str,
        output_paths: &[PathBuf],
        output_dirs: &[std::sync::Arc<PathBuf>],
    ) -> Result<bool> {
        let Some(descriptor) = self.get_descriptor_pulling(ctx, cache_key) else {
            return Ok(false);
        };
        match descriptor {
            CacheDescriptor::Marker => Ok(true),
            CacheDescriptor::Blob { checksum, mode } => {
                let Some(output_path) = output_paths.first() else {
                    return Ok(true);
                };
                // Verify content like the Tree path does: a modified or
                // corrupted output must be re-restored, not reported OK.
                // Uses the mtime-cached path, matching needs_rebuild_descriptor
                // — a full re-read here was the third redundant hash of every
                // cached output byte on a no-op build.
                if output_path.exists() {
                    if let Some(existing) = Self::verify_checksum(ctx, output_path)
                        && existing == checksum
                    {
                        return Ok(true);
                    }
                    fs::remove_file(output_path).with_context(|| {
                        format!(
                            "Failed to remove stale cached file: {}",
                            output_path.display()
                        )
                    })?;
                }
                if !self.ensure_object(ctx, &checksum) {
                    return Ok(false);
                }
                if let Some(parent) = output_path.parent() {
                    fs::create_dir_all(parent).with_context(|| {
                        format!("Failed to create output directory: {}", parent.display())
                    })?;
                }
                self.restore_verified(&checksum, output_path, mode)
                    .with_context(|| {
                        format!("Failed to restore blob to: {}", output_path.display())
                    })
            }
            CacheDescriptor::Tree { entries } => {
                super::validate_tree_entries(&entries)?;
                // A tree restores only what the product declares. An entry
                // anywhere else (a descriptor from a remote cache naming
                // `src`, `.git/hooks/...`, or the output directory itself)
                // would be written over, or `remove_stale_entry` would
                // delete a whole directory for it: such a descriptor is not
                // this product's, so the product is built instead.
                if let Some(foreign) = entries.iter().find(|e| {
                    !super::is_declared_output(Path::new(&e.path), output_paths, output_dirs)
                }) {
                    crate::output::warn(&format!(
                        "cache descriptor {cache_key} names '{}', which is not an output of the \
                         product it was looked up for; ignoring it and rebuilding",
                        foreign.path
                    ));
                    return Ok(false);
                }
                for entry in &entries {
                    let file_path = super::safe_entry_path(&entry.path)?;
                    if Self::entry_is_current(ctx, entry) {
                        continue;
                    }
                    if entry.link.is_none() && !self.ensure_object(ctx, &entry.checksum) {
                        return Ok(false);
                    }
                    Self::remove_stale_entry(file_path)?;
                    if let Some(parent) = file_path.parent() {
                        fs::create_dir_all(parent).with_context(|| {
                            format!(
                                "Failed to create directory for tree restore: {}",
                                parent.display()
                            )
                        })?;
                    }
                    if let Some(target) = &entry.link {
                        crate::platform::symlink_file(Path::new(target), file_path).with_context(
                            || format!("Failed to restore symlink: {}", file_path.display()),
                        )?;
                        continue;
                    }
                    let intact = self
                        .restore_verified(&entry.checksum, file_path, entry.mode)
                        .with_context(|| {
                            format!("Failed to restore tree entry: {}", file_path.display())
                        })?;
                    if !intact {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
        }
    }

    /// Restore one file from its object and check that what came out is
    /// what the checksum names. `Ok(false)` when it is not: the object is
    /// damaged, so it and the file just restored from it are removed, and
    /// the product is built instead.
    ///
    /// An object is written to a temp file and renamed into place without
    /// being synced, so a power loss can leave an empty or short file
    /// under a valid name. Nothing looked at an object's content again:
    /// the damaged bytes were restored, the next build found the output
    /// did not match and restored the same bytes once more, and every
    /// build reported "restored" over an output that stayed wrong.
    ///
    /// An object kept only compressed is decoded here, before anything is
    /// written: one cut short does not decode at all, and that used to
    /// fail the product on every build (the restore errored before the
    /// check below, and a rebuild did not rewrite an object that exists).
    fn restore_verified(&self, checksum: &str, path: &Path, mode: Option<u32>) -> Result<bool> {
        if !self.object_path(checksum).exists() {
            let compressed = self.compressed_object_path(checksum);
            let raw = fs::read(&compressed)
                .with_context(|| format!("Failed to read cached object: {checksum}"))?;
            return match zstd::decode_all(raw.as_slice()) {
                Ok(content) if Self::calculate_checksum_bytes(&content) == checksum => {
                    Self::write_restored(path, &content, mode)?;
                    Ok(true)
                }
                _ => {
                    crate::output::warn(&format!(
                        "cache object {checksum} is damaged (it does not decompress to the \
                         content its name says); removing it and rebuilding {}",
                        path.display()
                    ));
                    self.remove_object(checksum)?;
                    Ok(false)
                }
            };
        }
        self.restore_file(checksum, path, mode)?;
        let content = fs::read(path)
            .with_context(|| format!("Failed to read back restored file: {}", path.display()))?;
        if Self::calculate_checksum_bytes(&content) == checksum {
            return Ok(true);
        }
        crate::output::warn(&format!(
            "cache object {checksum} is damaged (its content does not match its name); \
             removing it and rebuilding {}",
            path.display()
        ));
        fs::remove_file(path).with_context(|| format!("Failed to remove {}", path.display()))?;
        self.remove_object(checksum)?;
        Ok(false)
    }

    /// Whether a tree entry is on disk as recorded: a symbolic link with
    /// the recorded target, or a regular file with the recorded content. A
    /// link standing where a file was recorded is not current, whatever it
    /// points at, and neither is a file where a link was recorded.
    fn entry_is_current(ctx: &crate::build_context::BuildContext, entry: &TreeEntry) -> bool {
        let path = Path::new(&entry.path);
        entry.link.as_ref().map_or_else(
            || {
                fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
                    && Self::verify_checksum(ctx, path).as_ref() == Some(&entry.checksum)
            },
            |target| super::is_link_to(path, target),
        )
    }

    /// Remove whatever stands where a tree entry is about to be restored:
    /// nothing, a file, a link, or a directory left by an earlier shape of
    /// the tree.
    fn remove_stale_entry(path: &Path) -> Result<()> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(e).with_context(|| format!("Failed to stat {}", path.display()));
            }
        };
        if metadata.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
        .with_context(|| format!("Failed to remove stale cached entry: {}", path.display()))
    }

    /// Checksum an output for verification, consulting the persistent mtime
    /// cache so an unchanged file is not re-read.
    ///
    /// Output verification runs on every no-op build (classify, then again
    /// per level), so full-reading each output is what made cached trees
    /// like `.venv` catastrophically slow. `checksum_fast` degrades to the
    /// same full read when the mtime doesn't match, so the answer is
    /// identical — only the cost changes.
    fn verify_checksum(ctx: &crate::build_context::BuildContext, path: &Path) -> Option<String> {
        crate::checksum::checksum_output(ctx, path)
            .ok()
            .map(|(c, _)| c)
    }

    /// Where a product stands against its cache entry: the one answer to
    /// "skip, restore or build", for the build and for every command that
    /// only reports.
    ///
    /// There used to be three functions here (`needs_rebuild_descriptor`,
    /// `can_restore_descriptor` and `explain_descriptor`), each with its own
    /// walk over marker, blob and tree, kept equal by comments. They were
    /// not equal: explaining a tree with one stale entry asked for that
    /// entry's object alone, where the build needs every object. And a
    /// product with no entry looked its descriptor up in the remote cache
    /// twice, once per function.
    ///
    /// `access` is the only difference between the callers: a build pulls
    /// what it finds in the remote cache, an inspection must leave the
    /// local cache as it was.
    pub fn standing(
        &self,
        ctx: &crate::build_context::BuildContext,
        cache_key: &str,
        output_paths: &[PathBuf],
        access: Access,
    ) -> Standing {
        let descriptor = match access {
            Access::Build => self.get_descriptor_pulling(ctx, cache_key),
            Access::Inspect => self.get_descriptor_peeking(ctx, cache_key),
        };
        let Some(descriptor) = descriptor else {
            return Standing::NoEntry;
        };
        // Asked first and alone: the objects of a product that is going to
        // be skipped are not looked for, so nothing is downloaded for it.
        let Some(stale) = Self::stale_output(ctx, &descriptor, output_paths) else {
            return Standing::Current;
        };
        if self.objects_obtainable(ctx, &descriptor, access) {
            Standing::Restorable(stale)
        } else {
            Standing::Lost(stale)
        }
    }

    /// The first output that is not on disk as the descriptor records it,
    /// or `None` when all of them are.
    ///
    /// A marker records no output. A blob records the content of the first
    /// output only, so the others are checked for existence. A tree records
    /// every file it stored, and the declared outputs are checked for
    /// existence as well: a tree holds only what the previous run produced,
    /// so an output the product declares now but the tree never saw would
    /// otherwise go unnoticed.
    fn stale_output(
        ctx: &crate::build_context::BuildContext,
        descriptor: &CacheDescriptor,
        output_paths: &[PathBuf],
    ) -> Option<String> {
        match descriptor {
            CacheDescriptor::Marker => None,
            CacheDescriptor::Blob { checksum, .. } => output_paths
                .iter()
                .enumerate()
                .find(|(i, p)| {
                    if *i == 0 {
                        Self::verify_checksum(ctx, p).as_ref() != Some(checksum)
                    } else {
                        !p.exists()
                    }
                })
                .map(|(_, p)| p.display().to_string()),
            CacheDescriptor::Tree { entries } => output_paths
                .iter()
                .find(|p| !p.exists())
                .map(|p| p.display().to_string())
                .or_else(|| {
                    entries
                        .iter()
                        .find(|e| !Self::entry_is_current(ctx, e))
                        .map(|e| e.path.clone())
                }),
        }
    }

    /// Whether every object the descriptor names can be had. A build
    /// fetches the missing ones from the remote cache, which also warms the
    /// local store for the restore that follows; an inspection only asks
    /// the remote whether it has them.
    fn objects_obtainable(
        &self,
        ctx: &crate::build_context::BuildContext,
        descriptor: &CacheDescriptor,
        access: Access,
    ) -> bool {
        let obtainable = |checksum: &str| match access {
            Access::Build => self.ensure_object(ctx, checksum),
            Access::Inspect => self.object_available(ctx, checksum),
        };
        match descriptor {
            CacheDescriptor::Marker => true,
            CacheDescriptor::Blob { checksum, .. } => obtainable(checksum),
            CacheDescriptor::Tree { entries } => {
                // Not short-circuiting: a build must pull every object, not
                // just those up to the first miss, or the restore that
                // follows finds a half-warmed local store. `all` would stop
                // at the first miss, and pulling is a side effect.
                let mut all_present = true;
                for e in entries {
                    if e.link.is_none() && !obtainable(&e.checksum) {
                        all_present = false;
                    }
                }
                all_present
            }
        }
    }

    /// Explain what action will be taken based on descriptor state.
    ///
    /// Read-only: this backs `status`, `product show`, `build --dry-run` and
    /// `--explain`, none of which may change the cache. It is
    /// [`ObjectStore::standing`] asked as an inspection, so it cannot
    /// disagree with what the build does.
    pub fn explain_descriptor(
        &self,
        ctx: &crate::build_context::BuildContext,
        descriptor_key: &str,
        output_paths: &[PathBuf],
        force: bool,
    ) -> ExplainAction {
        if force {
            return ExplainAction::Rebuild(RebuildReason::Force);
        }
        match self.standing(ctx, descriptor_key, output_paths, Access::Inspect) {
            Standing::NoEntry => ExplainAction::Rebuild(RebuildReason::NoCacheEntry),
            Standing::Current => ExplainAction::Skip,
            Standing::Restorable(path) => {
                ExplainAction::Restore(RebuildReason::OutputMissing(path))
            }
            Standing::Lost(path) => ExplainAction::Rebuild(RebuildReason::OutputMissing(path)),
        }
    }
}

/// How a lookup may touch the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// A build: a descriptor or object found only in the remote cache is
    /// pulled into the local one, because the restore that follows needs it.
    Build,
    /// A report (`status`, `product show`, `--dry-run`, `--explain`): the
    /// remote cache is asked, and nothing is written locally.
    Inspect,
}

/// Where a product stands against its cache entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// No entry for this key: the product is new or its inputs changed.
    NoEntry,
    /// Every output is on disk as recorded.
    Current,
    /// The named output is missing or changed, and every recorded object
    /// can be had, so the outputs can be restored.
    Restorable(String),
    /// The named output is missing or changed, and an object needed to
    /// restore it is gone, so the product must be built.
    Lost(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_context::BuildContext;

    /// What the build asks first: is anything other than a skip needed?
    fn needs_rebuild(
        store: &ObjectStore,
        ctx: &BuildContext,
        key: &str,
        outputs: &[PathBuf],
    ) -> bool {
        store.standing(ctx, key, outputs, Access::Build) != Standing::Current
    }

    /// Whether the entry exists and nothing it needs is lost.
    fn usable(store: &ObjectStore, ctx: &BuildContext, key: &str, outputs: &[PathBuf]) -> bool {
        matches!(
            store.standing(ctx, key, outputs, Access::Build),
            Standing::Current | Standing::Restorable(_)
        )
    }

    /// Marker descriptors are the checker fast-path: a stored PASS must
    /// never trigger a rebuild, and a missing descriptor always must.
    #[test]
    fn marker_never_rebuilds_missing_descriptor_always_does() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = BuildContext::new();
        // The mtime cache is CWD-relative (.rsconstruct/mtime.redb); disable it
        // so parallel unit tests do not share persistent state.
        ctx.set_mtime_check(false);

        assert!(needs_rebuild(&store, &ctx, "absent99", &[]));
        assert!(!usable(&store, &ctx, "absent99", &[]));

        store.store_marker(&ctx, "cafe1234").unwrap();
        assert!(!needs_rebuild(&store, &ctx, "cafe1234", &[]));
        assert!(usable(&store, &ctx, "cafe1234", &[]));
    }

    /// An object whose content no longer matches its name (emptied by a
    /// power loss, say) is not restored: the restore reports that it could
    /// not be done, the damaged object and the file made from it are gone,
    /// and once the product is built again the entry restores normally.
    #[test]
    fn a_damaged_object_is_dropped_instead_of_restored() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = BuildContext::new();
        ctx.set_mtime_check(false);

        let out = tmp.path().join("out.txt");
        fs::write(&out, b"the real content").unwrap();
        store.store_blob_descriptor(&ctx, "feed0001", &out).unwrap();
        let checksum = ObjectStore::calculate_checksum_bytes(b"the real content");

        // Damage the object the way a lost write does, and lose the output.
        let object = store.object_path(&checksum);
        crate::platform::set_permissions_mode(&object, 0o644).unwrap();
        fs::write(&object, b"").unwrap();
        fs::remove_file(&out).unwrap();

        let outputs = std::slice::from_ref(&out);
        assert!(
            !store
                .restore_from_descriptor(&ctx, "feed0001", outputs, &[])
                .unwrap()
        );
        assert!(
            !out.exists(),
            "the damaged bytes must not be left as output"
        );
        assert!(!store.has_object(&checksum), "the damaged object must go");
        assert!(!usable(&store, &ctx, "feed0001", outputs));

        // Built again, the entry is whole and restores.
        fs::write(&out, b"the real content").unwrap();
        store.store_blob_descriptor(&ctx, "feed0001", &out).unwrap();
        fs::remove_file(&out).unwrap();
        assert!(
            store
                .restore_from_descriptor(&ctx, "feed0001", outputs, &[])
                .unwrap()
        );
        assert_eq!(fs::read(&out).unwrap(), b"the real content");
    }

    /// Blob verification is tiered: the first output is content-verified
    /// (its checksum is the descriptor), the remaining outputs are
    /// existence-checked only — their checksums were never recorded.
    #[test]
    fn blob_rebuild_verification_is_tiered() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = BuildContext::new();
        // The mtime cache is CWD-relative (.rsconstruct/mtime.redb); disable it
        // so parallel unit tests do not share persistent state.
        ctx.set_mtime_check(false);
        let key = "beef5678";

        let first = tmp.path().join("first.out");
        let second = tmp.path().join("second.out");
        fs::write(&first, b"primary").unwrap();
        store.store_blob_descriptor(&ctx, key, &first).unwrap();

        let outputs = vec![first.clone(), second.clone()];
        assert!(
            needs_rebuild(&store, &ctx, key, &outputs),
            "second output missing → rebuild"
        );

        fs::write(&second, b"anything at all").unwrap();
        assert!(
            !needs_rebuild(&store, &ctx, key, &outputs),
            "extra outputs are existence-checked only"
        );

        fs::write(&first, b"tampered").unwrap();
        assert!(
            needs_rebuild(&store, &ctx, key, &outputs),
            "first output is content-verified"
        );
    }

    /// A corrupted output must be re-materialized from the cache, not
    /// reported OK; a descriptor whose object is gone must report false so
    /// the caller falls back to building.
    #[test]
    fn restore_replaces_corrupted_output_and_reports_missing_object() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = BuildContext::new();
        // The mtime cache is CWD-relative (.rsconstruct/mtime.redb); disable it
        // so parallel unit tests do not share persistent state.
        ctx.set_mtime_check(false);
        let key = "feed9abc";

        let out = tmp.path().join("out.txt");
        fs::write(&out, b"cached bytes").unwrap();
        store.store_blob_descriptor(&ctx, key, &out).unwrap();

        fs::write(&out, b"corrupted").unwrap();
        assert!(
            store
                .restore_from_descriptor(&ctx, key, std::slice::from_ref(&out), &[])
                .unwrap()
        );
        assert_eq!(
            fs::read(&out).unwrap(),
            b"cached bytes",
            "restore must replace corrupted content with the cached bytes"
        );

        // Remove the object behind the descriptor: restore must decline.
        let checksum = ObjectStore::calculate_checksum_bytes(&fs::read(&out).unwrap());
        fs::remove_file(store.object_path(&checksum)).unwrap();
        fs::remove_file(&out).unwrap();
        assert!(
            !store
                .restore_from_descriptor(&ctx, key, std::slice::from_ref(&out), &[])
                .unwrap(),
            "no object → cannot restore, caller must build"
        );
    }

    /// Tree descriptors content-verify every entry — corrupting any one
    /// file flags a rebuild, and restore puts the recorded bytes back.
    #[test]
    fn tree_verifies_and_restores_every_entry() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = BuildContext::new();
        // The mtime cache is CWD-relative (.rsconstruct/mtime.redb); disable it
        // so parallel unit tests do not share persistent state.
        ctx.set_mtime_check(false);
        let key = "dead4321";

        let outdir = tmp.path().join("outdir");
        fs::create_dir_all(&outdir).unwrap();
        fs::write(outdir.join("a.txt"), b"alpha").unwrap();
        fs::write(outdir.join("b.txt"), b"beta").unwrap();
        let dirs = [std::sync::Arc::new(outdir.clone())];
        store
            .store_tree_descriptor(&ctx, key, &dirs, &[], &|_| false)
            .unwrap();

        assert!(!needs_rebuild(&store, &ctx, key, &[]));

        fs::write(outdir.join("b.txt"), b"tampered").unwrap();
        assert!(
            needs_rebuild(&store, &ctx, key, &[]),
            "any corrupted tree entry must flag a rebuild"
        );

        assert!(
            store
                .restore_from_descriptor(&ctx, key, &[], &dirs)
                .unwrap()
        );
        assert_eq!(fs::read(outdir.join("b.txt")).unwrap(), b"beta");
        assert!(!needs_rebuild(&store, &ctx, key, &[]));
    }

    /// `explain_descriptor` must agree with `needs_rebuild_descriptor` on a
    /// tree whose *declared* output is gone from disk. The Tree arm used to
    /// check only the recorded entries, so `status`, `product show` and
    /// `build --dry-run` reported "up-to-date" where the build would act.
    #[test]
    fn explain_tree_sees_a_missing_declared_output() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = BuildContext::new();
        // The mtime cache is CWD-relative (.rsconstruct/mtime.redb); disable it
        // so parallel unit tests do not share persistent state.
        ctx.set_mtime_check(false);
        let key = "ace00011";

        let outdir = tmp.path().join("outdir");
        fs::create_dir_all(&outdir).unwrap();
        fs::write(outdir.join("a.txt"), b"alpha").unwrap();
        let dirs = [std::sync::Arc::new(outdir.clone())];
        store
            .store_tree_descriptor(&ctx, key, &dirs, &[], &|_| false)
            .unwrap();

        // A file the product declares now but the recorded tree never saw.
        let declared = tmp.path().join("declared.txt");
        let outputs = vec![declared.clone()];
        assert!(
            needs_rebuild(&store, &ctx, key, &outputs),
            "the build acts on the missing declared output"
        );
        assert!(
            matches!(
                store.explain_descriptor(&ctx, key, &outputs, false),
                ExplainAction::Restore(RebuildReason::OutputMissing(ref p)) if p == &declared.display().to_string()
            ),
            "explain must report the missing declared output, not Skip"
        );

        fs::write(&declared, b"present").unwrap();
        assert!(!needs_rebuild(&store, &ctx, key, &outputs));
        assert!(matches!(
            store.explain_descriptor(&ctx, key, &outputs, false),
            ExplainAction::Skip
        ));

        // A recorded entry gone from disk is reported the same way.
        fs::remove_file(outdir.join("a.txt")).unwrap();
        assert!(matches!(
            store.explain_descriptor(&ctx, key, &outputs, false),
            ExplainAction::Restore(RebuildReason::OutputMissing(_))
        ));
    }

    /// The report and the build give the same answer for a tree with one
    /// file changed and the object of another gone. The report used to ask
    /// for the changed file's object alone and say "restore", where the
    /// build, which needs every object, rebuilds.
    #[test]
    fn explain_and_build_agree_on_a_tree_missing_an_object() {
        let tmp = tempfile::TempDir::new().unwrap();
        let store = ObjectStore::new_in(tmp.path());
        let ctx = BuildContext::new();
        ctx.set_mtime_check(false);
        let key = "ace00022";

        let outdir = tmp.path().join("outdir");
        fs::create_dir_all(&outdir).unwrap();
        fs::write(outdir.join("a.txt"), b"alpha").unwrap();
        fs::write(outdir.join("b.txt"), b"beta").unwrap();
        let dirs = [std::sync::Arc::new(outdir.clone())];
        store
            .store_tree_descriptor(&ctx, key, &dirs, &[], &|_| false)
            .unwrap();

        fs::write(outdir.join("a.txt"), b"tampered").unwrap();
        assert!(matches!(
            store.standing(&ctx, key, &[], Access::Build),
            Standing::Restorable(_)
        ));
        assert!(matches!(
            store.explain_descriptor(&ctx, key, &[], false),
            ExplainAction::Restore(_)
        ));

        store
            .remove_object(&ObjectStore::calculate_checksum_bytes(b"beta"))
            .unwrap();
        for access in [Access::Build, Access::Inspect] {
            assert!(
                matches!(store.standing(&ctx, key, &[], access), Standing::Lost(_)),
                "{access:?}"
            );
        }
        assert!(matches!(
            store.explain_descriptor(&ctx, key, &[], false),
            ExplainAction::Rebuild(RebuildReason::OutputMissing(_))
        ));
    }

    /// Explaining is read-only: a descriptor that only the remote holds is
    /// consulted (so the verdict is "restore", as the build would) but not
    /// written into the local `descriptors/` store. The build path's
    /// `get_descriptor_pulling` does persist it — `status`, `product show`
    /// and `build --dry-run` went through that and populated the cache.
    #[test]
    fn explain_does_not_write_a_pulled_descriptor_locally() {
        let tmp = tempfile::TempDir::new().unwrap();
        let remote_dir = tmp.path().join("remote");
        let ctx = BuildContext::new();
        ctx.set_mtime_check(false);
        let key = "0dde5678";

        let out = tmp.path().join("out.txt");
        fs::write(&out, b"produced bytes").unwrap();
        {
            let producer =
                ObjectStore::new_with_remote(&tmp.path().join("a"), "a.redb", &remote_dir);
            producer.store_blob_descriptor(&ctx, key, &out).unwrap();
        }
        fs::remove_file(&out).unwrap();

        let consumer_dir = tmp.path().join("b");
        let consumer = ObjectStore::new_with_remote(&consumer_dir, "b.redb", &remote_dir);
        assert!(consumer.get_descriptor(key).is_none(), "cold local cache");

        let verdict = consumer.explain_descriptor(&ctx, key, std::slice::from_ref(&out), false);
        assert!(
            matches!(
                verdict,
                ExplainAction::Restore(RebuildReason::OutputMissing(_))
            ),
            "the remote descriptor and object make this a restore: {verdict:?}"
        );
        assert!(
            !consumer.has_descriptor(key),
            "explaining must not populate the local descriptor store"
        );
        assert!(
            consumer.descriptor_rows().unwrap().is_empty(),
            "no descriptor was stored by the read-only lookup"
        );
        assert!(
            !consumer.has_object(&ObjectStore::calculate_checksum_bytes(b"produced bytes")),
            "nor was the object downloaded"
        );

        // The build path is the one that warms the local store.
        assert!(usable(&consumer, &ctx, key, std::slice::from_ref(&out)));
        assert!(consumer.has_descriptor(key));
    }
}
