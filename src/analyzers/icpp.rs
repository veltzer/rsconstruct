//! In-process C/C++ dependency analyzer (`icpp`).
//!
//! Uses a pure-Rust regex scanner to find `#include` directives — no external tools.
//! For projects that need compiler-accurate scanning (macros, conditional includes),
//! use the `cpp` analyzer instead.

use anyhow::Result;
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::config::IcppAnalyzerConfig;
use crate::errors;
use crate::file_index::FileIndex;
use crate::graph::Product;

use super::{DepAnalyzer, ScanResult, is_cpp_source};

/// In-process C/C++ dependency analyzer using a pure-Rust regex scanner.
pub struct IcppDepAnalyzer {
    config: IcppAnalyzerConfig,
    verbose: bool,
    /// Cached include paths discovered from pkg-config
    pkg_config_include_paths: OnceLock<Vec<PathBuf>>,
    /// Cached include paths from `include_path_commands`
    command_include_paths: OnceLock<Vec<PathBuf>>,
}

/// C or C++ source with its comments blanked: `/* ... */` (line breaks
/// kept, so every remaining line stays a line) and `// ...` to the end of
/// the line. String and character literals are copied as they are, so a
/// `"/*"` in one opens nothing. An `#include` inside a block comment is
/// text, and following it failed the build with "Include not found" for a
/// file the compiler never asks for.
///
/// Conditional compilation is not evaluated: an include under `#if 0` is
/// still followed, as is one under any other condition.
fn without_comments(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("/*") {
            let end = rest[2..].find("*/").map_or(rest.len(), |at| at + 4);
            out.extend(rest[..end].chars().filter(|&c| c == '\n'));
            out.push(' ');
            rest = &rest[end..];
        } else if rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        } else if c == '"' || c == '\'' {
            // To the closing quote, or the end of the line when there is
            // none (an apostrophe in an `#error` message).
            let mut end = 1;
            let mut escaped = false;
            for ch in rest[1..].chars() {
                if ch == '\n' {
                    break;
                }
                end += ch.len_utf8();
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == c {
                    break;
                }
            }
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

impl IcppDepAnalyzer {
    pub const fn new(config: IcppAnalyzerConfig, verbose: bool) -> Self {
        Self {
            config,
            verbose,
            pkg_config_include_paths: OnceLock::new(),
            command_include_paths: OnceLock::new(),
        }
    }

    fn is_excluded(&self, path: &Path) -> bool {
        super::in_excluded_dir(path, &self.config.src_exclude_dirs)
    }

    /// Query pkg-config for include paths (lazy, cached).
    fn get_pkg_config_include_paths(
        &self,
        ctx: &crate::build_context::BuildContext,
    ) -> Result<&[PathBuf]> {
        super::cached_include_paths(&self.pkg_config_include_paths, || {
            super::query_pkg_config_include_paths(
                ctx,
                "icpp",
                &self.config.pkg_config,
                self.verbose,
            )
        })
    }

    /// Run configured `include_path_commands` to get additional include paths (lazy, cached).
    fn get_command_include_paths(
        &self,
        ctx: &crate::build_context::BuildContext,
    ) -> Result<&[PathBuf]> {
        super::cached_include_paths(&self.command_include_paths, || {
            super::run_include_path_commands(
                ctx,
                "icpp",
                &self.config.include_path_commands,
                self.verbose,
            )
        })
    }

    /// Resolve a single `#include` directive to a file, if any, along with
    /// the candidates probed and found missing before it.
    /// Searches in order: including file's directory, configured `include_paths`,
    /// pkg-config-discovered include paths, then include paths from configured commands.
    /// A candidate matches when it is on disk or another product generates
    /// it (`file_index` holds declared outputs).
    fn resolve_include(
        &self,
        ctx: &crate::build_context::BuildContext,
        include: &str,
        including_dir: &Path,
        file_index: &FileIndex,
    ) -> Result<(Option<PathBuf>, Vec<PathBuf>)> {
        let candidates: Vec<PathBuf> = std::iter::once(including_dir.join(include))
            .chain(
                self.config
                    .include_paths
                    .iter()
                    .map(|dir| Path::new(dir).join(include)),
            )
            .chain(
                self.get_pkg_config_include_paths(ctx)?
                    .iter()
                    .map(|dir| dir.join(include)),
            )
            .chain(
                self.get_command_include_paths(ctx)?
                    .iter()
                    .map(|dir| dir.join(include)),
            )
            .map(|candidate| super::lexical_normalize(&candidate))
            .collect();
        let found = candidates
            .iter()
            .find(|c| c.is_file() || file_index.contains(c))
            .cloned();
        let absent = super::probed_before(&candidates, found.as_ref());
        Ok((found, absent))
    }

    /// Scan a single file for `#include` directives. Returns resolved dep
    /// paths and the paths probed and found missing (see `ScanResult`).
    /// Errors if a `"quoted"` include can't be resolved (system headers via `<angle>`
    /// are allowed to be unresolved — they may live in system include paths).
    fn scan_file_includes(
        &self,
        ctx: &crate::build_context::BuildContext,
        source: &Path,
        file_index: &FileIndex,
    ) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
        static INCLUDE_RE: OnceLock<Regex> = OnceLock::new();

        let content = errors::ctx(
            fs::read_to_string(source),
            &format!("Failed to read {}", source.display()),
        )?;

        let re = INCLUDE_RE.get_or_init(|| {
            // Capture group 1: opening delimiter ("" or "<"), group 2: include path
            Regex::new(r#"^\s*#\s*include\s*(["<])([^>"]+)[>"]"#).expect(errors::INVALID_REGEX)
        });

        let parent = crate::processor::parent_dir_or_empty(source);
        let mut deps = Vec::new();
        let mut absent = Vec::new();
        let code = without_comments(&content);
        for line in code.lines() {
            if let Some(caps) = re.captures(line) {
                let is_quoted = &caps[1] == "\"";
                let include = &caps[2];
                if !is_quoted && !self.config.follow_angle_brackets {
                    continue;
                }
                let (found, probed) = self.resolve_include(ctx, include, parent, file_index)?;
                absent.extend(probed);
                match found {
                    Some(resolved) => deps.push(resolved),
                    None if is_quoted && !self.config.skip_not_found => {
                        anyhow::bail!(
                            "Include not found: #include \"{}\" in {}",
                            include,
                            source.display()
                        );
                    }
                    None => {}
                }
            }
        }
        Ok((deps, absent))
    }

    /// Recursively scan `source` for transitive includes: the full set of
    /// project-local header files it depends on (excluding the source
    /// itself), and every path probed and found missing along the way.
    /// A header another product has yet to generate is a dependency but
    /// cannot be read yet; the source is analyzed again once it is written
    /// (`Analysis::reanalyze`).
    /// Propagates errors from `scan_file_includes` (including "Include not found").
    fn scan_includes(
        &self,
        ctx: &crate::build_context::BuildContext,
        source: &Path,
        file_index: &FileIndex,
    ) -> Result<ScanResult> {
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut headers: Vec<PathBuf> = Vec::new();
        let mut absent: Vec<PathBuf> = Vec::new();
        let mut queue: Vec<PathBuf> = vec![source.to_path_buf()];

        while let Some(file) = queue.pop() {
            let (direct_deps, probed) = self.scan_file_includes(ctx, &file, file_index)?;
            absent.extend(probed);
            for dep in direct_deps {
                if seen.insert(dep.clone()) {
                    headers.push(dep.clone());
                    if dep.exists() {
                        queue.push(dep);
                    }
                }
            }
        }
        absent.sort();
        absent.dedup();

        Ok(ScanResult::deps(headers, absent))
    }
}

impl DepAnalyzer for IcppDepAnalyzer {
    fn description(&self) -> &'static str {
        "Scan C/C++ source files for #include dependencies (in-process, regex-based)"
    }

    fn enabled(&self) -> bool {
        self.config.enabled
    }

    fn auto_detect(&self, file_index: &FileIndex) -> bool {
        let extensions = [".c", ".cc", ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx"];
        for ext in extensions {
            if file_index.has_extension(ext) {
                return true;
            }
        }
        false
    }

    fn match_product(&self, p: &Product) -> Option<PathBuf> {
        self.match_sources(p).into_iter().next()
    }

    /// Every C/C++ source among the product's inputs, wherever it sits: a
    /// compiler product has its source first, but a `cc.yaml` or
    /// `linux-module.yaml` product has the manifest first and the sources
    /// it lists after it.
    fn match_sources(&self, p: &Product) -> Vec<PathBuf> {
        p.inputs
            .iter()
            .filter(|input| is_cpp_source(input) && !self.is_excluded(input))
            .cloned()
            .collect()
    }

    fn scan(
        &self,
        ctx: &crate::build_context::BuildContext,
        source: &Path,
        file_index: &FileIndex,
    ) -> Result<ScanResult> {
        self.scan_includes(ctx, source, file_index)
    }

    /// Resolves pkg-config and the include-path commands, so a failure in
    /// either stops the build before any file is scanned.
    fn fingerprint_parts(&self, ctx: &crate::build_context::BuildContext) -> Result<Vec<String>> {
        let mut parts = super::config_fingerprint(&self.config)?;
        parts.extend(
            self.get_pkg_config_include_paths(ctx)?
                .iter()
                .chain(self.get_command_include_paths(ctx)?)
                .map(|p| p.display().to_string()),
        );
        Ok(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_are_blanked_and_lines_kept() {
        let source = "/*\n#include \"gone.h\"\n*/\n#include \"a.h\" // why\nchar *s = \"/* not a comment\";\n#include <b.h>\n";
        let code = without_comments(source);
        assert_eq!(code.lines().count(), source.lines().count());
        assert!(!code.contains("gone.h"));
        assert!(code.contains("#include \"a.h\""));
        assert!(code.contains("#include <b.h>"));
        assert!(code.contains("\"/* not a comment\""));
    }

    fn product(inputs: &[&str]) -> Product {
        Product::new(
            inputs.iter().map(PathBuf::from).collect(),
            vec![],
            "x",
            0,
            None,
        )
    }

    /// A `cc.yaml` product carries the manifest first and the sources it
    /// lists after it; every one of those sources is scanned, and the
    /// manifest and headers are not. A plain compiler product still scans
    /// exactly its primary input.
    #[test]
    fn icpp_match_sources_finds_every_source_behind_a_manifest() {
        let analyzer = IcppDepAnalyzer::new(IcppAnalyzerConfig::default(), false);
        let manifest = product(&["linux-module.yaml", "mod.c", "mod.h", "util.cc"]);
        assert_eq!(
            analyzer.match_sources(&manifest),
            vec![PathBuf::from("mod.c"), PathBuf::from("util.cc")]
        );
        assert_eq!(
            analyzer.match_product(&manifest),
            Some(PathBuf::from("mod.c"))
        );

        let single = product(&["src/main.cpp"]);
        assert_eq!(
            analyzer.match_sources(&single),
            vec![PathBuf::from("src/main.cpp")]
        );
        assert_eq!(
            analyzer.match_sources(&product(&["linux-module.yaml"])),
            Vec::<PathBuf>::new()
        );
        assert_eq!(analyzer.match_product(&product(&["doc.md"])), None);
    }

    /// `src_exclude_dirs` applies per source, not per product.
    #[test]
    fn icpp_match_sources_excludes_per_source() {
        let config = IcppAnalyzerConfig {
            src_exclude_dirs: vec!["/vendor/".to_string()],
            ..IcppAnalyzerConfig::default()
        };
        let analyzer = IcppDepAnalyzer::new(config, false);
        let p = product(&["cc.yaml", "src/vendor/v.c", "src/a.c"]);
        assert_eq!(analyzer.match_sources(&p), vec![PathBuf::from("src/a.c")]);
    }
}

inventory::submit! {
    crate::registries::AnalyzerPlugin {
        name: "icpp",
        description: "Scan C/C++ source files for #include dependencies (in-process, regex-based)",
        is_builtin: true,
        version: 1,
        create: |toml_value, verbose| {
            let cfg: IcppAnalyzerConfig = crate::registries::deserialize_config(toml_value)?;
            Ok(Box::new(IcppDepAnalyzer::new(cfg, verbose)))
        },
        defconfig_toml: || {
            toml::to_string_pretty(&crate::config::IcppAnalyzerConfig::default()).ok()
        },
        known_fields: crate::registries::typed_known_fields::<crate::config::IcppAnalyzerConfig>,
    }
}
