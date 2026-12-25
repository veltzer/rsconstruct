//! In-process implementations of external tools, each a port of a specific
//! release, named after the tool it reproduces. A processor in
//! `src/processor/` is the front end; the engine here does the work.

pub mod actionlint;
pub mod checkpatch;
pub mod checkstyle;
pub mod cpplint;
pub mod hadolint;
pub mod luacheck;
pub mod perlcritic;
pub mod shellcheck;
pub mod svglint;
pub mod tidy;
pub mod xmllint;
pub mod yamllint;

#[cfg(test)]
mod tests {
    //! The engine fingerprint record: what stops an engine from changing
    //! under a cache that still vouches for its old verdicts.
    //!
    //! An in-process checker runs no tool, so nothing in a product's cache
    //! key follows the engine's code except the plugin `version` of its
    //! front end, bumped by hand (`docs/src/internal/processor-versioning.md`).
    //! That bump was forgotten for every engine fix made before 2026-12-25:
    //! a file that passed the old, laxer engine stayed "checked" forever.
    //! The record below makes the decision impossible to skip. It holds,
    //! per front end, the plugin version and a hash of the front end plus
    //! its engine's sources; a source change fails the test until the
    //! version is bumped (the verdict on some file can change) or the
    //! change is declared neutral, and the record is written again.

    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    /// The record, relative to the crate root.
    const RECORD: &str = "src/engines/fingerprints.toml";
    /// Set to write the record instead of checking it.
    const BLESS: &str = "RSCONSTRUCT_BLESS_ENGINES";

    #[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq, Debug)]
    struct Recorded {
        version: u32,
        sources: String,
    }

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    /// Every `.rs` file under `dir`, sorted.
    fn rust_files(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }

    /// The engines `source` (a front end's text) names as `engines::<name>`.
    fn engines_named(source: &str) -> Vec<String> {
        let re = regex::Regex::new(r"\bengines::([a-z_0-9]+)").unwrap();
        let mut names: Vec<String> = re.captures_iter(source).map(|c| c[1].to_string()).collect();
        names.sort();
        names.dedup();
        names
    }

    /// The current state: one entry per processor file that uses an engine,
    /// keyed by the processor's full name.
    fn current() -> BTreeMap<String, Recorded> {
        let root = root();
        let mut out = BTreeMap::new();
        for front_end in rust_files(&root.join("src/processor")) {
            let source = std::fs::read_to_string(&front_end).unwrap();
            let engines = engines_named(&source);
            if engines.is_empty() {
                continue;
            }
            let type_segment = front_end.parent().unwrap().file_name().unwrap();
            let pname = crate::registries::processor::pname_from_parts(
                type_segment.to_str().unwrap(),
                front_end.file_stem().unwrap().to_str().unwrap(),
            );
            let version = crate::registries::processor_version(&pname)
                .unwrap_or_else(|| panic!("{pname} uses an engine but is not a processor"));
            let mut files = vec![front_end];
            for engine in &engines {
                files.extend(rust_files(&root.join("src/engines").join(engine)));
            }
            let mut parts: Vec<String> = Vec::new();
            for file in &files {
                parts.push(file.strip_prefix(&root).unwrap().display().to_string());
                parts.push(std::fs::read_to_string(file).unwrap());
            }
            let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
            out.insert(
                pname,
                Recorded {
                    version,
                    sources: crate::checksum::hash_parts(&refs),
                },
            );
        }
        out
    }

    #[test]
    fn engines_named_finds_each_engine_once() {
        assert_eq!(
            engines_named(
                "use crate::engines::tidy::Options; crate::engines::tidy::run(); engines::xmllint::x"
            ),
            ["tidy", "xmllint"]
        );
        assert_eq!(engines_named("no engine here"), Vec::<String>::new());
    }

    #[test]
    fn engine_sources_match_the_recorded_versions() {
        let current = current();
        assert!(!current.is_empty(), "no engine front end found");
        let record = root().join(RECORD);
        if std::env::var_os(BLESS).is_some() {
            let header = "# Written by the test `engine_sources_match_the_recorded_versions`; see\n\
                          # src/engines/mod.rs. Do not edit by hand.\n\n";
            let body = toml::to_string(&current).unwrap();
            std::fs::write(&record, format!("{header}{body}")).unwrap();
            return;
        }
        let recorded: BTreeMap<String, Recorded> =
            toml::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
        let mut problems = Vec::new();
        for (pname, now) in &current {
            match recorded.get(pname) {
                None => problems.push(format!("{pname}: not in the record")),
                Some(then) if then == now => {}
                Some(then) if then.version == now.version => problems.push(format!(
                    "{pname}: its engine or front end changed since version {} was recorded",
                    then.version
                )),
                Some(_) => problems.push(format!("{pname}: the record is out of date")),
            }
        }
        for pname in recorded.keys() {
            if !current.contains_key(pname) {
                problems.push(format!("{pname}: recorded but no longer uses an engine"));
            }
        }
        assert!(
            problems.is_empty(),
            "{}\n\nFor each changed engine: if the change can alter the verdict on any \
             file, bump `version` in its front end (src/processor/checker/i<tool>.rs) so \
             cached passes are checked again. Then write the record:\n  \
             {BLESS}=1 cargo test engine_sources_match_the_recorded_versions",
            problems.join("\n")
        );
    }
}
