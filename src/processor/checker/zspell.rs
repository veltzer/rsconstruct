use anyhow::{Context, Result};
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::config::StandardConfig;
use crate::errors;
use crate::file_index::FileIndex;
use crate::graph::{BuildGraph, Product};
use crate::processor::{Processor, discover_checker_products};
use crate::word_manager::WordManager;

fn default_zspell_language() -> String {
    "en_US".into()
}

fn default_zspell_words_file() -> String {
    ".zspell-words".into()
}

fn default_zspell_dict_dir() -> String {
    "/usr/share/hunspell".into()
}

/// Zspell config. Custom fields: language, `words_file`, `auto_add_words`, `dict_dir`.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ZspellConfig {
    #[serde(default = "default_zspell_language")]
    pub language: String,
    #[serde(default = "default_zspell_words_file")]
    pub words_file: String,
    /// When true, automatically add misspelled words to `words_file` instead of failing
    #[serde(default)]
    pub auto_add_words: bool,
    /// Directory holding the hunspell .aff/.dic files for `language`.
    #[serde(default = "default_zspell_dict_dir")]
    pub dict_dir: String,
    #[serde(flatten)]
    pub standard: StandardConfig,
}

impl Default for ZspellConfig {
    fn default() -> Self {
        Self {
            language: "en_US".into(),
            words_file: ".zspell-words".into(),
            auto_add_words: false,
            dict_dir: default_zspell_dict_dir(),
            standard: StandardConfig::default(),
        }
    }
}

pub struct ZspellProcessor {
    config: ZspellConfig,
    /// Cached dictionary, built once on first use and reused across all `execute()` calls
    cached_dict: OnceLock<Result<zspell::Dictionary, String>>,
    words: WordManager,
}

impl ZspellProcessor {
    pub fn new(mut config: ZspellConfig) -> Result<Self> {
        // With auto_add_words the check writes the words file, on purpose.
        // Sandboxed, zspell runs in a child under bwrap, so that write must
        // be one it may make. A words file outside the project needs nothing:
        // there is no overlay there.
        let words_path = Path::new(&config.words_file);
        if config.auto_add_words
            && words_path.is_relative()
            && !words_path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            && !config
                .standard
                .sandbox_writable
                .contains(&config.words_file)
        {
            config
                .standard
                .sandbox_writable
                .push(config.words_file.clone());
        }
        let words_path = Path::new(&config.words_file);
        // An unreadable words file is an error — treating it as empty would
        // report every allow-listed word as misspelled.
        let custom_words = if words_path.exists() {
            Self::load_custom_words(words_path)?
        } else {
            HashSet::new()
        };
        let words = WordManager::new(custom_words, config.words_file.clone(), None);
        Ok(Self {
            config,
            cached_dict: OnceLock::new(),
            words,
        })
    }

    /// Load custom words from the words file
    fn load_custom_words(words_path: &Path) -> Result<HashSet<String>> {
        let content = crate::errors::ctx(
            fs::read_to_string(words_path),
            &format!("Failed to read words file: {}", words_path.display()),
        )?;
        let mut words = HashSet::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                words.insert(trimmed.to_lowercase());
            }
        }
        Ok(words)
    }

    /// Build a zspell Dictionary from system hunspell files
    fn build_dictionary(&self) -> Result<zspell::Dictionary> {
        let lang = &self.config.language;
        let dict_dir = Path::new(&self.config.dict_dir);
        let aff_path = dict_dir.join(format!("{lang}.aff"));
        let dic_path = dict_dir.join(format!("{lang}.dic"));

        let aff_content = fs::read_to_string(&aff_path).with_context(|| {
            format!(
                "Failed to read affix file: {}. Is the hunspell dictionary for '{}' installed?",
                aff_path.display(),
                lang
            )
        })?;
        let dic_content = fs::read_to_string(&dic_path)
            .with_context(|| format!("Failed to read dictionary file: {}. Is the hunspell dictionary for '{}' installed?", dic_path.display(), lang))?;

        let dict = zspell::builder()
            .config_str(&aff_content)
            .dict_str(&dic_content)
            .build()
            .context("Failed to build zspell dictionary")?;

        Ok(dict)
    }

    /// Get or build the cached dictionary (built once, reused across all files)
    fn get_dictionary(&self) -> Result<&zspell::Dictionary> {
        let result = self
            .cached_dict
            .get_or_init(|| self.build_dictionary().map_err(|e| e.to_string()));
        match result {
            Ok(dict) => Ok(dict),
            Err(msg) => anyhow::bail!("{msg}"),
        }
    }

    /// Extract words from markdown text, stripping code blocks, inline code, URLs, and HTML tags
    fn extract_words(text: &str) -> Vec<String> {
        let mut result = Vec::new();
        let mut in_fenced_block = false;

        for line in text.lines() {
            let trimmed = line.trim();

            // Toggle fenced code blocks
            if trimmed.starts_with("```") {
                in_fenced_block = !in_fenced_block;
                continue;
            }
            if in_fenced_block {
                continue;
            }

            // Skip indented code blocks (4 spaces or 1 tab)
            if line.starts_with("    ") || line.starts_with('\t') {
                continue;
            }

            let cleaned = Self::strip_markdown(line);

            // Split on everything that is not a letter. An apostrophe between
            // letters stays in the word, so a contraction reaches the
            // dictionary whole ("doesn't", not "doesn" and a stray "t").
            for token in cleaned.split(|c: char| !c.is_alphabetic() && !Self::is_apostrophe(c)) {
                let word = token.trim_matches(Self::is_apostrophe);
                if word.len() >= 2 {
                    result.push(word.replace('\u{2019}', "'"));
                }
            }
        }

        result
    }

    /// The two characters written as an apostrophe: ASCII and typographic.
    const fn is_apostrophe(c: char) -> bool {
        matches!(c, '\'' | '\u{2019}')
    }

    /// The words of `word` that are misspelled. A word without an apostrophe
    /// is itself; one with an apostrophe is accepted whole when the
    /// dictionary has it ("doesn't", "they've"), and is otherwise judged by
    /// its parts, which is what makes a possessive of an accepted name pass
    /// ("rsconstruct's") and keeps apostrophes out of the words file.
    fn misspelled_parts(&self, dict: &zspell::Dictionary, word: &str) -> Vec<String> {
        let lower = word.to_lowercase();
        if self.words.is_known(&lower) || dict.check_word(&lower) || dict.check_word(word) {
            return Vec::new();
        }
        if !word.contains('\'') {
            return vec![word.to_string()];
        }
        word.split('\'')
            .filter(|part| part.len() >= 2)
            .filter(|part| {
                let part_lower = part.to_lowercase();
                !self.words.is_known(&part_lower) && !dict.check_word(&part_lower)
            })
            .map(ToString::to_string)
            .collect()
    }

    /// Strip markdown syntax from a line using a single regex pass.
    fn strip_markdown(line: &str) -> String {
        static MARKDOWN_RE: OnceLock<Regex> = OnceLock::new();
        let re = MARKDOWN_RE.get_or_init(|| {
            Regex::new(concat!(
                r"`[^`]*`",                // inline code spans
                r"|\[([^\]]*)\]\([^)]*\)", // [text](url) — capture group 1 = link text
                r#"|https?://[^\s)>""]+"#, // bare URLs
                r"|<[^>]*>",               // HTML tags
            ))
            .expect(errors::INVALID_REGEX)
        });

        re.replace_all(line, |caps: &regex::Captures| {
            // For markdown links, keep the link text; for everything else, replace with space
            caps.get(1)
                .map_or_else(|| " ".to_string(), |m| m.as_str().to_string())
        })
        .into_owned()
    }

    /// Check a single file for spelling errors
    fn check_file(&self, doc_file: &Path) -> Result<()> {
        let dict = self.get_dictionary()?;

        let content = fs::read_to_string(doc_file)
            .with_context(|| format!("Failed to read document file: {}", doc_file.display()))?;

        let words = Self::extract_words(&content);
        let mut misspelled: Vec<String> = Vec::new();
        let mut seen = HashSet::new();

        for word in &words {
            let lower = word.to_lowercase();
            if seen.contains(&lower) {
                continue;
            }
            seen.insert(lower.clone());

            for part in self.misspelled_parts(dict, word) {
                if !misspelled.contains(&part) {
                    misspelled.push(part);
                }
            }
        }

        misspelled.sort();
        self.words
            .handle_misspelled(&misspelled, doc_file, self.config.auto_add_words)
    }
}

impl Processor for ZspellProcessor {
    fn scan_config(&self) -> &crate::config::StandardConfig {
        &self.config.standard
    }

    /// One product per scanned file; the dictionaries it adds as inputs are
    /// read from disk, not from the index.
    fn discovery(&self) -> crate::processor::Discovery {
        crate::processor::Discovery::PerFile
    }

    fn config_json(&self) -> Option<String> {
        crate::processor::ProcessorBase::config_json(&self.config)
    }

    fn discover(
        &self,
        _ctx: &crate::build_context::BuildContext,
        graph: &mut BuildGraph,
        file_index: &FileIndex,
        instance_name: &str,
    ) -> Result<()> {
        // The personal dictionary is a real input: removing a word must
        // invalidate cached passing checks. dep_auto only includes the file
        // when it exists.
        let mut dep_auto = self.config.standard.dep_auto.clone();
        dep_auto.push(self.config.words_file.clone());
        // The system dictionary decides pass/fail just as much: a hunspell
        // package update that removes a word must invalidate cached passes.
        // These are absolute paths (a documented exception — the descriptor
        // key hashes input *content*, not paths, so cache portability is
        // unaffected).
        let dict_dir = Path::new(&self.config.dict_dir);
        dep_auto.push(
            dict_dir
                .join(format!("{}.aff", self.config.language))
                .to_string_lossy()
                .into_owned(),
        );
        dep_auto.push(
            dict_dir
                .join(format!("{}.dic", self.config.language))
                .to_string_lossy()
                .into_owned(),
        );

        discover_checker_products(
            graph,
            &self.config.standard,
            file_index,
            &self.config.standard.dep_inputs,
            &dep_auto,
            crate::config::output_config_hash(
                &self.config,
                &crate::config::checksum_fields_of(instance_name),
            ),
            instance_name,
        )
    }

    fn execute(&self, _ctx: &crate::invocation::Invocation<'_>, product: &Product) -> Result<()> {
        self.words.execute_with_flush(
            product,
            self.config.auto_add_words,
            |file| self.check_file(file),
            "zspell",
        )
    }

    fn execute_batch(
        &self,
        _ctx: &crate::invocation::Invocation<'_>,
        products: &[&Product],
    ) -> Vec<Result<()>> {
        self.words.execute_batch_with_flush(
            products,
            self.config.auto_add_words,
            |file| self.check_file(file),
            "zspell",
        )
    }
}

fn plugin_create(toml: &toml::Value) -> anyhow::Result<Box<dyn crate::processor::Processor>> {
    crate::registries::deserialize_and_try_create(toml, |cfg| {
        Ok(Box::new(ZspellProcessor::new(cfg)?))
    })
}
inventory::submit! {
    crate::registries::ProcessorPlugin {
        version: 1,
        name: "zspell",
        processor_type: crate::processor::ProcessorType::Checker,
        create: plugin_create,
        fields: &[
            crate::config::FieldSpec { name: "language", ty: crate::config::FieldType::String,
                affects_output: true, required: false,
                doc: "Language/locale for spell checking" },
            crate::config::FieldSpec { name: "words_file", ty: crate::config::FieldType::Path,
                affects_output: false, required: false,
                doc: "Path to a personal dictionary file" },
            crate::config::FieldSpec { name: "auto_add_words", ty: crate::config::FieldType::Bool,
                affects_output: true, required: false,
                doc: "When true, automatically add misspelled words to words_file instead of failing" },
            crate::config::FieldSpec { name: "dict_dir", ty: crate::config::FieldType::Path,
                affects_output: true, required: false,
                doc: "Directory containing hunspell .aff/.dic files" },
        ],
        omit_standard_fields: &["command", "formats", "args", "output_dir", "required_tools"],
        scan_defaults: Some(crate::config::ScanDefaultsData { src_extensions: &[".md"], src_exclude_dirs: &[] }),
        defaults: None,
        defconfig_json: crate::registries::default_config_json::<ZspellConfig>,
        keywords: &["spellcheck", "spelling", "markdown", "md", "english"],
        description: "Check documentation files for spelling errors",
        implementation: crate::registries::Implementation::Builtin,
        supports_batch: true,
        caches_outputs: true,
        sandboxable: true,
        max_jobs_cap: None,
    }
}
