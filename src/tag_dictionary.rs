//! Immutable display/search dictionary for automatic tags.
//!
//! The bundled dictionary belongs to the application, independently of the model
//! add-on. File reads and JSON parsing in `load`/`reload` belong on a worker.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use serde::Deserialize;

use crate::settings::AutoTagNameMode;
use crate::tags_db::normalize_tag_key;

const BUNDLED_DICTIONARY: &[u8] = include_bytes!("../assets/tagger/ja-dictionary.json");

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum AutoTagCategory {
    General,
    Character,
    Copyright,
}

impl AutoTagCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Character => "character",
            Self::Copyright => "copyright",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "general" => Some(Self::General),
            "character" => Some(Self::Character),
            "copyright" => Some(Self::Copyright),
            _ => None,
        }
    }

    pub(crate) fn index(self) -> usize {
        match self {
            Self::General => 0,
            Self::Character => 1,
            Self::Copyright => 2,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct DictionaryEntry {
    cat: Option<AutoTagCategory>,
    ja: Option<String>,
    hide: Option<bool>,
}

#[derive(Deserialize)]
struct DictionaryFile {
    format: u32,
    vocab: String,
    entries: BTreeMap<String, DictionaryEntry>,
}

#[derive(Clone, Debug)]
pub struct TagDictionary {
    version: u64,
    vocab: Arc<str>,
    entries: Arc<BTreeMap<String, DictionaryEntry>>,
    japanese: Arc<BTreeMap<String, Vec<String>>>,
}

/// A worker result. The caller surfaces `warning` once through its notification
/// path; the failed override is never partially installed or rewritten.
#[derive(Clone, Debug)]
pub struct DictionaryLoad {
    pub dictionary: Arc<TagDictionary>,
    pub warning: Option<String>,
}

impl TagDictionary {
    pub fn bundled(version: u64) -> Self {
        Self::from_json(BUNDLED_DICTIONARY, None, version)
            .expect("the embedded automatic tag dictionary must be valid")
    }

    /// Parse the complete default and, if supplied, merge only fields written in
    /// the override. A malformed override rejects the entire merge.
    pub fn from_json(
        default_json: &[u8],
        override_json: Option<&[u8]>,
        version: u64,
    ) -> Result<Self, String> {
        let mut base = parse_file(default_json)?;
        if let Some(bytes) = override_json {
            let overrides = parse_file(bytes)?;
            if overrides.vocab != base.vocab {
                return Err(format!(
                    "dictionary vocabulary mismatch: expected {}, found {}",
                    base.vocab, overrides.vocab
                ));
            }
            for (tag, entry) in overrides.entries {
                let target = base.entries.entry(tag).or_default();
                if entry.cat.is_some() {
                    target.cat = entry.cat;
                }
                if entry.ja.is_some() {
                    target.ja = entry.ja;
                }
                if entry.hide.is_some() {
                    target.hide = entry.hide;
                }
            }
        }
        let mut japanese: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (tag, entry) in &base.entries {
            if entry.hide == Some(true) {
                continue;
            }
            if let Some(name) = entry.ja.as_deref().filter(|name| !name.is_empty()) {
                let key = normalize_tag_key(name);
                if !key.is_empty() {
                    japanese.entry(key).or_default().push(tag.clone());
                }
            }
        }
        Ok(Self {
            version,
            vocab: Arc::from(base.vocab),
            entries: Arc::new(base.entries),
            japanese: Arc::new(japanese),
        })
    }

    /// Worker-only: load the user override without requiring the model add-on.
    pub fn load(data_dir: &Path, version: u64) -> DictionaryLoad {
        let start = Instant::now();
        let override_path = data_dir.join("tagger").join("ja-overrides.json");
        let result = match std::fs::read(&override_path) {
            Ok(bytes) => Self::from_json(BUNDLED_DICTIONARY, Some(&bytes), version)
                .map_err(|error| format!("{}: {error}", override_path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Self::bundled(version))
            }
            Err(error) => Err(format!("{}: {error}", override_path.display())),
        };
        let (dictionary, warning) = match result {
            Ok(dictionary) => (dictionary, None),
            Err(error) => {
                let warning = format!("AI タグの上書き辞書を読み込めませんでした: {error}");
                crate::logger::log(&warning);
                (Self::bundled(version), Some(warning))
            }
        };
        crate::perf::event(
            "auto_tags",
            "dictionary_load",
            None,
            version,
            &[
                ("ms", (start.elapsed().as_secs_f64() * 1000.0).into()),
                ("override_failed", warning.is_some().into()),
                ("entries", dictionary.entries.len().into()),
            ],
        );
        DictionaryLoad {
            dictionary: Arc::new(dictionary),
            warning,
        }
    }

    /// Capture the current display-settings version before dispatching this to a
    /// worker. Its result is installed only if that version is still current.
    pub fn reload(data_dir: &Path, current_version: u64) -> DictionaryLoad {
        Self::load(data_dir, current_version.wrapping_add(1))
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn vocab(&self) -> &str {
        &self.vocab
    }

    /// Version rebinding shares the dictionaries; no parsing or file I/O occurs.
    pub(crate) fn with_version(&self, version: u64) -> Self {
        Self {
            version,
            ..self.clone()
        }
    }

    /// `Both` uses the Japanese primary label. Its English tooltip is supplied
    /// separately by the caller, so copying the label produces the shown name.
    pub fn display_name<'a>(&'a self, tag: &'a str, mode: AutoTagNameMode) -> Cow<'a, str> {
        if mode == AutoTagNameMode::English {
            Cow::Borrowed(tag)
        } else {
            Cow::Borrowed(self.japanese_name(tag).unwrap_or(tag))
        }
    }

    pub fn japanese_name(&self, tag: &str) -> Option<&str> {
        self.entries
            .get(tag)?
            .ja
            .as_deref()
            .filter(|name| !name.is_empty())
    }

    /// Exact lookup with the same normalization as hand-written tags. Several
    /// English tags may intentionally share one Japanese name.
    pub fn english_for_japanese(&self, query: &str) -> Vec<&str> {
        self.japanese
            .get(&normalize_tag_key(query))
            .map(|tags| tags.iter().map(String::as_str).collect())
            .unwrap_or_default()
    }

    pub fn is_hidden_by_user(&self, tag: &str) -> bool {
        self.entries
            .get(tag)
            .is_some_and(|entry| entry.hide == Some(true))
    }

    pub fn category(&self, tag: &str) -> Option<AutoTagCategory> {
        self.entries.get(tag)?.cat
    }
}

fn parse_file(bytes: &[u8]) -> Result<DictionaryFile, String> {
    let file: DictionaryFile = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if file.format != 1 {
        return Err(format!("unsupported dictionary format: {}", file.format));
    }
    if file.vocab.is_empty()
        || file
            .entries
            .keys()
            .any(|tag| normalize_tag_key(tag).is_empty())
    {
        return Err("dictionary vocabulary and English tags must not be empty".to_owned());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &[u8] = br#"{"format":1,"vocab":"test@1","entries":{"long_hair":{"cat":"general","ja":"long"},"other":{"cat":"character","ja":"other"}}}"#;

    #[test]
    fn auto_tag_dictionary_all_bundled_japanese_names_are_valid_manual_tags() {
        let dictionary = TagDictionary::bundled(0);
        let invalid: Vec<_> = dictionary
            .entries
            .iter()
            .filter_map(|(tag, entry)| {
                let name = entry.ja.as_deref()?;
                (!crate::tags_db::is_valid_tag_display_name(name)).then_some((tag, name))
            })
            .collect();
        assert!(
            invalid.is_empty(),
            "invalid bundled Japanese names: {invalid:?}"
        );
    }

    #[test]
    fn auto_tag_dictionary_bundled_names_survive_without_an_addon() {
        let dictionary = TagDictionary::bundled(9);
        assert_eq!(dictionary.version(), 9);
        assert_eq!(
            dictionary.display_name("long_hair", AutoTagNameMode::Both),
            "長い髪"
        );
        assert_eq!(
            dictionary.display_name("long_hair", AutoTagNameMode::English),
            "long_hair"
        );
        assert_eq!(
            dictionary.display_name("unknown", AutoTagNameMode::Japanese),
            "unknown"
        );
        // The bundled dictionary may give several English tags the same Japanese name.
        assert!(
            dictionary
                .english_for_japanese(" #長い髪 ")
                .contains(&"long_hair")
        );
        assert_eq!(
            dictionary.category("hatsune_miku"),
            Some(AutoTagCategory::Character)
        );
        assert!(!dictionary.is_hidden_by_user("unknown"));
    }

    #[test]
    fn auto_tag_dictionary_overrides_only_supplied_fields_and_empty_name_means_english() {
        let overrides = br#"{"format":1,"vocab":"test@1","entries":{"long_hair":{"ja":""},"other":{"hide":true},"new":{"cat":"copyright","ja":"NEW"}}}"#;
        let dictionary = TagDictionary::from_json(BASE, Some(overrides), 2).unwrap();
        assert_eq!(
            dictionary.display_name("long_hair", AutoTagNameMode::Both),
            "long_hair"
        );
        assert_eq!(
            dictionary.category("long_hair"),
            Some(AutoTagCategory::General)
        );
        assert!(dictionary.english_for_japanese("long").is_empty());
        assert!(dictionary.is_hidden_by_user("other"));
        assert!(dictionary.english_for_japanese("other").is_empty());
        assert_eq!(dictionary.english_for_japanese("#ＮＥＷ"), vec!["new"]);
    }

    #[test]
    fn auto_tag_dictionary_reverse_names_are_normalized_and_can_have_multiple_tags() {
        let overrides = br#"{"format":1,"vocab":"test@1","entries":{"long_hair":{"ja":"Same"},"other":{"ja":"SAME"}}}"#;
        let dictionary = TagDictionary::from_json(BASE, Some(overrides), 0).unwrap();
        assert_eq!(
            dictionary.english_for_japanese(" #ＳＡＭＥ "),
            vec!["long_hair", "other"]
        );
        assert_eq!(dictionary.with_version(4).version(), 4);
        assert_eq!(dictionary.version(), 0);
    }

    #[test]
    fn auto_tag_dictionary_rejects_wrong_format_vocabulary_and_malformed_json() {
        for bytes in [
            &b"{"[..],
            &br#"{"format":2,"vocab":"test@1","entries":{}}"#[..],
            &br#"{"format":1,"vocab":"another","entries":{}}"#[..],
        ] {
            assert!(TagDictionary::from_json(BASE, Some(bytes), 0).is_err());
        }
    }

    #[test]
    fn auto_tag_dictionary_worker_load_missing_broken_and_reloaded_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let missing = TagDictionary::load(dir.path(), 3);
        assert!(missing.warning.is_none());
        std::fs::create_dir(dir.path().join("tagger")).unwrap();
        let path = dir.path().join("tagger/ja-overrides.json");
        std::fs::write(&path, b"{").unwrap();
        let broken = TagDictionary::reload(dir.path(), 3);
        assert_eq!(broken.dictionary.version(), 4);
        assert!(broken.warning.is_some());
        assert_eq!(
            broken
                .dictionary
                .display_name("long_hair", AutoTagNameMode::Both),
            "長い髪"
        );
        std::fs::write(&path, br#"{"format":1,"vocab":"haruka-tagger@a65f3de8a32d","entries":{"long_hair":{"hide":true}}}"#).unwrap();
        let reloaded = TagDictionary::reload(dir.path(), 4);
        assert!(reloaded.warning.is_none());
        assert!(reloaded.dictionary.is_hidden_by_user("long_hair"));
        assert!(!missing.dictionary.is_hidden_by_user("long_hair"));
    }
}
