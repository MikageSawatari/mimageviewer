//! The sole display/search read boundary for automatic tags (worker-only).
//!
//! Every consumer receives the same immutable policy/dictionary snapshot. MCP
//! permission, per-item exclusions, thresholds and category caps are applied
//! before matching, counting or limiting. Hand-written tags are never read here.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;

use rusqlite::{Connection, params_from_iter};

use crate::settings::{AutoTagNameMode, Settings};
pub use crate::tag_dictionary::AutoTagCategory;
use crate::tag_dictionary::TagDictionary;
use crate::tags_db::normalize_tag_key;

pub const AUTO_TAG_SCORE_FLOOR: f64 = 0.2;

/// Automatic-layer writers publish separately from hand-tag list preparation.
/// AT1b hide/restore/remove use this epoch; copying to hand tags also uses TAG_WRITES.
pub(crate) static AUTO_TAG_WRITES: crate::page_edit_write_epoch::EditWriteEpoch =
    crate::page_edit_write_epoch::EditWriteEpoch::new();

/// Startup performs no dictionary parsing or filesystem access on the UI thread.
/// The warning is retained for AT1b to surface once its notification UI is wired.
pub enum AutoTagDisplayStartup {
    Loading {
        policy: AutoTagReadPolicy,
        name_mode: AutoTagNameMode,
        result: std::sync::mpsc::Receiver<crate::tag_dictionary::DictionaryLoad>,
    },
    Ready {
        display: AutoTagDisplaySettings,
        warning: Option<String>,
    },
    Reloading {
        display: AutoTagDisplaySettings,
        warning: Option<String>,
        result: std::sync::mpsc::Receiver<crate::tag_dictionary::DictionaryLoad>,
    },
    Failed(String),
}

impl AutoTagDisplayStartup {
    /// Capture settings only. All JSON/file work happens on the spawned worker.
    pub fn start(
        data_dir: std::path::PathBuf,
        policy: AutoTagReadPolicy,
        name_mode: AutoTagNameMode,
        repaint: egui::Context,
    ) -> Self {
        let (tx, result) = std::sync::mpsc::channel();
        let version = policy.settings_version;
        match std::thread::Builder::new()
            .name("auto-tag-dictionary".into())
            .spawn(move || {
                let loaded = TagDictionary::load(&data_dir, version);
                let _ = tx.send(loaded);
                repaint.request_repaint();
            }) {
            Ok(_) => Self::Loading {
                policy,
                name_mode,
                result,
            },
            Err(error) => {
                let error = format!("auto_tag dictionary worker: {error}");
                crate::logger::log(&error);
                Self::Failed(error)
            }
        }
    }

    pub fn display(&self) -> Option<&AutoTagDisplaySettings> {
        match self {
            Self::Ready { display, .. } | Self::Reloading { display, .. } => Some(display),
            _ => None,
        }
    }
    pub fn display_mut(&mut self) -> Option<&mut AutoTagDisplaySettings> {
        match self {
            Self::Ready { display, .. } | Self::Reloading { display, .. } => Some(display),
            _ => None,
        }
    }
    pub fn update_from_settings(&mut self, settings: &Settings) -> bool {
        match self {
            Self::Ready { display, .. } | Self::Reloading { display, .. } => {
                display.update_from_settings(settings)
            }
            Self::Loading {
                policy, name_mode, ..
            } => {
                let mut next = AutoTagReadPolicy::from_settings(settings);
                next.settings_version = policy.settings_version;
                if &next == policy && settings.auto_tag_name_mode == *name_mode {
                    return false;
                }
                next.settings_version = next.settings_version.wrapping_add(1);
                *policy = next;
                *name_mode = settings.auto_tag_name_mode;
                true
            }
            Self::Failed(_) => false,
        }
    }
    pub fn take_warning(&mut self) -> Option<String> {
        match self {
            Self::Ready { warning, .. } | Self::Reloading { warning, .. } => warning.take(),
            Self::Failed(error) if !error.is_empty() => Some(std::mem::take(error)),
            _ => None,
        }
    }
    pub fn reload_busy(&self) -> bool {
        matches!(self, Self::Loading { .. } | Self::Reloading { .. })
    }
    pub fn request_reload(
        &mut self,
        data_dir: std::path::PathBuf,
        repaint: egui::Context,
    ) -> Result<bool, String> {
        let Self::Ready { display, .. } = self else {
            return Ok(false);
        };
        let expected_version = display.context().settings_version;
        let (tx, result) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("auto-tag-dictionary-reload".into())
            .spawn(move || {
                let loaded = TagDictionary::reload(&data_dir, expected_version);
                let _ = tx.send(loaded);
                repaint.request_repaint();
            })
            .map_err(|error| error.to_string())?;
        let Self::Ready { display, warning } = std::mem::replace(self, Self::Failed(String::new()))
        else {
            unreachable!()
        };
        *self = Self::Reloading {
            display,
            warning,
            result,
        };
        Ok(true)
    }
    pub fn poll(&mut self) {
        let received = match self {
            Self::Loading { result, .. } | Self::Reloading { result, .. } => {
                match result.try_recv() {
                    Ok(loaded) => Ok(loaded),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        Err("auto_tag dictionary worker disconnected".to_owned())
                    }
                }
            }
            _ => return,
        };
        let previous = std::mem::replace(self, Self::Failed(String::new()));
        *self = match (previous, received) {
            (
                Self::Loading {
                    policy, name_mode, ..
                },
                Ok(loaded),
            ) => Self::Ready {
                display: AutoTagDisplaySettings::new(policy, loaded.dictionary, name_mode),
                warning: loaded.warning,
            },
            (
                Self::Reloading {
                    mut display,
                    warning,
                    ..
                },
                Ok(loaded),
            ) => {
                // Only one reload can be in flight. Preferences may advance the
                // policy meanwhile; install the dictionary into that current policy.
                let current_version = display.context().settings_version;
                display.replace_dictionary(current_version, loaded.dictionary);
                Self::Ready {
                    display,
                    warning: loaded.warning.or(warning),
                }
            }
            (Self::Reloading { display, .. }, Err(error)) => {
                crate::logger::log(&error);
                Self::Ready {
                    display,
                    warning: Some(error),
                }
            }
            (_, Err(error)) => {
                crate::logger::log(&error);
                Self::Failed(error)
            }
            _ => unreachable!(),
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoTagThresholds {
    pub general: f64,
    pub character: f64,
    pub copyright: f64,
}

impl Default for AutoTagThresholds {
    fn default() -> Self {
        Self {
            general: 0.35,
            character: 0.35,
            copyright: 0.35,
        }
    }
}

impl AutoTagThresholds {
    fn for_category(self, category: AutoTagCategory) -> f64 {
        let value = match category {
            AutoTagCategory::General => self.general,
            AutoTagCategory::Character => self.character,
            AutoTagCategory::Copyright => self.copyright,
        };
        if value.is_finite() {
            value.clamp(AUTO_TAG_SCORE_FLOOR, 0.95)
        } else {
            0.35
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoTagCaps {
    pub general: usize,
    pub character: usize,
    pub copyright: usize,
}

impl Default for AutoTagCaps {
    fn default() -> Self {
        Self {
            general: 20,
            character: 3,
            copyright: 2,
        }
    }
}

impl AutoTagCaps {
    fn for_category(self, category: AutoTagCategory) -> usize {
        match category {
            AutoTagCategory::General => self.general,
            AutoTagCategory::Character => self.character,
            AutoTagCategory::Copyright => self.copyright,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoTagReadPolicy {
    pub thresholds: AutoTagThresholds,
    pub caps: AutoTagCaps,
    pub settings_version: u64,
    /// Only MCP callers pass `Some`; denied requests perform no SQL reads.
    pub ai_visible: Option<bool>,
}

impl Default for AutoTagReadPolicy {
    fn default() -> Self {
        Self {
            thresholds: AutoTagThresholds::default(),
            caps: AutoTagCaps::default(),
            settings_version: 0,
            ai_visible: None,
        }
    }
}

impl AutoTagReadPolicy {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            thresholds: AutoTagThresholds {
                general: f64::from(settings.auto_tag_threshold_general),
                character: f64::from(settings.auto_tag_threshold_character),
                copyright: f64::from(settings.auto_tag_threshold_copyright),
            },
            caps: AutoTagCaps {
                general: settings.auto_tag_cap_general,
                character: settings.auto_tag_cap_character,
                copyright: settings.auto_tag_cap_copyright,
            },
            ..Self::default()
        }
    }

    fn allowed(&self) -> bool {
        self.ai_visible != Some(false)
    }
}

#[derive(Clone, Debug)]
pub struct AutoTagReadContext {
    pub policy: AutoTagReadPolicy,
    pub dictionary: Arc<TagDictionary>,
    pub settings_version: u64,
    pub name_mode: AutoTagNameMode,
}

impl AutoTagReadContext {
    pub fn new(policy: AutoTagReadPolicy, dictionary: Arc<TagDictionary>) -> Self {
        let settings_version = policy.settings_version;
        let dictionary = if dictionary.version() == settings_version {
            dictionary
        } else {
            Arc::new(dictionary.with_version(settings_version))
        };
        Self {
            policy,
            dictionary,
            settings_version,
            name_mode: AutoTagNameMode::default(),
        }
    }

    /// Capture the MCP permission at request time without changing the shared
    /// display policy. Response permission-epoch validation remains the caller's.
    pub fn for_mcp(&self, ai_visible: bool) -> Self {
        let mut context = self.clone();
        context.policy.ai_visible = Some(ai_visible);
        context
    }
}

/// Pure, in-memory owner shared by the future display-settings entry points.
/// Loading/reloading dictionaries happens on a worker before publication here.
pub struct AutoTagDisplaySettings {
    context: AutoTagReadContext,
}

impl AutoTagDisplaySettings {
    pub fn new(
        policy: AutoTagReadPolicy,
        dictionary: Arc<TagDictionary>,
        name_mode: AutoTagNameMode,
    ) -> Self {
        let mut context = AutoTagReadContext::new(policy, dictionary);
        context.name_mode = name_mode;
        Self { context }
    }

    pub fn context(&self) -> AutoTagReadContext {
        self.context.clone()
    }

    pub fn name_mode(&self) -> AutoTagNameMode {
        self.context.name_mode
    }

    pub fn update_from_settings(&mut self, settings: &Settings) -> bool {
        self.update_policy(
            AutoTagReadPolicy::from_settings(settings),
            settings.auto_tag_name_mode,
        )
    }

    /// Return whether dependent displays/caches need to be closed and rebuilt.
    pub fn update_policy(
        &mut self,
        mut policy: AutoTagReadPolicy,
        name_mode: AutoTagNameMode,
    ) -> bool {
        policy.settings_version = self.context.settings_version;
        if policy == self.context.policy && name_mode == self.context.name_mode {
            return false;
        }
        policy.settings_version = self.context.settings_version.wrapping_add(1);
        self.context = AutoTagReadContext::new(policy, Arc::clone(&self.context.dictionary));
        self.context.name_mode = name_mode;
        true
    }

    /// Replace the dictionary only in the expected current owner, preserving its
    /// policy/name mode. The single in-flight UI reload supplies the adoption-time
    /// version so preferences accepted during the load are retained. Installation
    /// advances once, including fallback to the bundled dictionary with warning.
    pub fn replace_dictionary(
        &mut self,
        expected_version: u64,
        dictionary: Arc<TagDictionary>,
    ) -> bool {
        if expected_version != self.context.settings_version {
            return false;
        }
        let mut policy = self.context.policy.clone();
        policy.settings_version = policy.settings_version.wrapping_add(1);
        let name_mode = self.context.name_mode;
        self.context = AutoTagReadContext::new(policy, dictionary);
        self.context.name_mode = name_mode;
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoTag {
    pub tag: String,
    pub category: AutoTagCategory,
    pub score: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutoTagRatings {
    pub general: f64,
    pub sensitive: f64,
    pub questionable: f64,
    pub explicit: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoTagRecord {
    pub run_id: i64,
    pub model_id: String,
    pub vocab_version: String,
    pub score_floor: f64,
    pub mtime: Option<i64>,
    pub size: Option<i64>,
    pub cover_ref: Option<String>,
    pub rotation: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoTagHidden {
    pub tag: String,
    pub hidden_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoItem {
    pub item_key: String,
    pub record: AutoTagRecord,
    pub ratings: AutoTagRatings,
    pub tags: Vec<AutoTag>,
    /// Includes exclusions no longer present in the latest inference output.
    pub hidden_tags: Vec<AutoTagHidden>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoItemSummary {
    pub ratings: AutoTagRatings,
    pub tags: Vec<AutoTag>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermMatchKind {
    Exact,
    Prefix,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoTagTermMatch {
    pub item_key: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermMatches {
    pub term: String,
    pub kind: TermMatchKind,
    pub items: Vec<AutoTagTermMatch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoTagCount {
    pub tag: String,
    pub category: AutoTagCategory,
    pub count: usize,
    pub last_created_at: i64,
}

/// Worker-only. An existing inference record remains `Some` when all its tags
/// are filtered out, preserving the distinction from an unprocessed item.
pub fn read_item(
    conn: &Connection,
    item_key: &str,
    context: &AutoTagReadContext,
) -> rusqlite::Result<Option<AutoItem>> {
    if !context.policy.allowed() {
        return Ok(None);
    }
    let _span = ReadSpan::new("read_item", context.settings_version);
    read_snapshot(conn, |conn| {
        let keys = [item_key.to_owned()];
        let mut items = read_filtered(conn, Some(&keys), context)?;
        let Some(mut item) = items.remove(item_key) else {
            return Ok(None);
        };
        let mut statement = conn.prepare(
            "SELECT tag, hidden_at FROM auto_tag_hidden WHERE item_key = ?1 ORDER BY tag",
        )?;
        item.hidden_tags = statement
            .query_map([item_key], |row| {
                Ok(AutoTagHidden {
                    tag: row.get(0)?,
                    hidden_at: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(item))
    })
}

/// Worker-only. Reads only requested keys, using bounded parameter batches in
/// one SQLite read snapshot; duplicate input keys do not duplicate items.
pub fn read_items_bulk(
    conn: &Connection,
    keys: &[String],
    context: &AutoTagReadContext,
) -> rusqlite::Result<HashMap<String, AutoItemSummary>> {
    if !context.policy.allowed() || keys.is_empty() {
        return Ok(HashMap::new());
    }
    let _span = ReadSpan::new("read_items_bulk", context.settings_version);
    read_snapshot(conn, |conn| {
        let mut result = HashMap::new();
        for keys in keys.chunks(400) {
            result.extend(read_filtered(conn, Some(keys), context)?.into_iter().map(
                |(key, item)| {
                    (
                        key,
                        AutoItemSummary {
                            ratings: item.ratings,
                            tags: item.tags,
                        },
                    )
                },
            ));
        }
        Ok(result)
    })
}

/// Worker-only. For each normalized term choose exact matches when any visible
/// tag matches exactly, otherwise prefix matches (English or Japanese). Return
/// complete per-term item sets: AND, union with hand tags, sorting and LIMIT are
/// applied by the tag-view caller after combining the two independent layers.
pub fn match_terms(
    conn: &Connection,
    terms: &[String],
    context: &AutoTagReadContext,
) -> rusqlite::Result<Vec<TermMatches>> {
    if !context.policy.allowed() || terms.is_empty() {
        return Ok(Vec::new());
    }
    let _span = ReadSpan::new("match_terms", context.settings_version);
    let terms: Vec<_> = terms.iter().map(|term| normalize_tag_key(term)).collect();
    read_snapshot(conn, |conn| {
        let items = read_filtered(conn, None, context)?;
        Ok(terms
            .into_iter()
            .map(|term| {
                let mut exact = Vec::new();
                let mut prefix = Vec::new();
                if !term.is_empty() {
                    for item in items.values() {
                        let matched = || AutoTagTermMatch {
                            item_key: item.item_key.clone(),
                            created_at: item.record.created_at,
                        };
                        if item
                            .tags
                            .iter()
                            .any(|tag| name_matches(&tag.tag, &term, &context.dictionary, true))
                        {
                            exact.push(matched());
                        } else if item
                            .tags
                            .iter()
                            .any(|tag| name_matches(&tag.tag, &term, &context.dictionary, false))
                        {
                            prefix.push(matched());
                        }
                    }
                }
                let (kind, mut items) = if exact.is_empty() {
                    (TermMatchKind::Prefix, prefix)
                } else {
                    (TermMatchKind::Exact, exact)
                };
                items.sort_by(|a, b| a.item_key.cmp(&b.item_key));
                TermMatches { term, kind, items }
            })
            .collect())
    })
}

/// Worker-only. The caller chooses one match kind for both manual and automatic
/// layers. No exact/prefix fallback or LIMIT is performed inside this boundary.
pub fn match_terms_with_kinds(
    conn: &Connection,
    terms: &[(String, TermMatchKind)],
    context: &AutoTagReadContext,
) -> rusqlite::Result<Vec<TermMatches>> {
    if !context.policy.allowed() || terms.is_empty() {
        return Ok(Vec::new());
    }
    let _span = ReadSpan::new("match_terms_with_kinds", context.settings_version);
    read_snapshot(conn, |conn| {
        let items = read_filtered(conn, None, context)?;
        Ok(terms
            .iter()
            .map(|(term, kind)| {
                let term = normalize_tag_key(term);
                let mut matches = items
                    .values()
                    .filter(|item| {
                        !term.is_empty()
                            && item.tags.iter().any(|tag| {
                                name_matches(
                                    &tag.tag,
                                    &term,
                                    &context.dictionary,
                                    *kind == TermMatchKind::Exact,
                                )
                            })
                    })
                    .map(|item| AutoTagTermMatch {
                        item_key: item.item_key.clone(),
                        created_at: item.record.created_at,
                    })
                    .collect::<Vec<_>>();
                matches.sort_by(|a, b| a.item_key.cmp(&b.item_key));
                TermMatches {
                    term,
                    kind: *kind,
                    items: matches,
                }
            })
            .collect())
    })
}

/// Worker-only. Popularity sorting happens before LIMIT, after visibility filters.
pub fn popular_tag_counts(
    conn: &Connection,
    context: &AutoTagReadContext,
    limit: usize,
) -> rusqlite::Result<Vec<AutoTagCount>> {
    let mut counts = tag_counts(conn, context, None, usize::MAX)?;
    counts.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
    counts.truncate(limit);
    Ok(counts)
}

/// Worker-only. Counts are per item, per English model tag; tags sharing a
/// Japanese name remain separate automatic entries. All filters precede LIMIT.
pub fn tag_counts(
    conn: &Connection,
    context: &AutoTagReadContext,
    prefix: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<AutoTagCount>> {
    if !context.policy.allowed() || limit == 0 {
        return Ok(Vec::new());
    }
    let _span = ReadSpan::new("tag_counts", context.settings_version);
    let prefix = prefix.map(normalize_tag_key);
    read_snapshot(conn, |conn| {
        let mut counts: BTreeMap<String, AutoTagCount> = BTreeMap::new();
        for item in read_filtered(conn, None, context)?.into_values() {
            for tag in item.tags {
                if prefix.as_ref().is_some_and(|prefix| {
                    !name_matches(&tag.tag, prefix, &context.dictionary, false)
                }) {
                    continue;
                }
                let entry = counts.entry(tag.tag.clone()).or_insert(AutoTagCount {
                    tag: tag.tag,
                    category: tag.category,
                    count: 0,
                    last_created_at: item.record.created_at,
                });
                entry.count += 1;
                entry.last_created_at = entry.last_created_at.max(item.record.created_at);
            }
        }
        let mut counts: Vec<_> = counts.into_values().collect();
        counts.sort_by(|a, b| {
            b.last_created_at
                .cmp(&a.last_created_at)
                .then_with(|| a.tag.cmp(&b.tag))
        });
        counts.truncate(limit);
        Ok(counts)
    })
}

fn name_matches(tag: &str, term: &str, dictionary: &TagDictionary, exact: bool) -> bool {
    let matches = |name: &str| {
        let key = normalize_tag_key(name);
        if exact {
            key == term
        } else {
            key.starts_with(term)
        }
    };
    matches(tag) || dictionary.japanese_name(tag).is_some_and(matches)
}

/// Join exclusions at the ownership boundary. SQL deliberately has no tag
/// predicate or LIMIT: even a nonmatching high-score tag consumes its category
/// cap before a query is evaluated. Persisted categories, not dictionary
/// categories, describe inference output and remain valid without a dictionary.
fn read_filtered(
    conn: &Connection,
    keys: Option<&[String]>,
    context: &AutoTagReadContext,
) -> rusqlite::Result<HashMap<String, AutoItem>> {
    let mut sql = String::from(
        "SELECT i.item_key, i.run_id, i.model_id, i.vocab_version, i.score_floor,
                i.mtime, i.size, i.cover_ref, i.rotation, i.created_at,
                i.rating_general, i.rating_sensitive, i.rating_questionable, i.rating_explicit,
                t.tag, t.category, t.score, h.hidden_at
         FROM auto_tag_items i
         LEFT JOIN auto_item_tags t ON t.item_key = i.item_key
         LEFT JOIN auto_tag_hidden h ON h.item_key = t.item_key AND h.tag = t.tag",
    );
    if let Some(keys) = keys {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        sql.push_str(" WHERE i.item_key IN (");
        sql.push_str(&vec!["?"; keys.len()].join(","));
        sql.push(')');
    }
    // Score ties have a deterministic English-tag tiebreaker, shared by every
    // read route so cap membership cannot depend on query or row iteration order.
    sql.push_str(" ORDER BY i.item_key, t.score DESC, t.tag ASC");
    let mut statement = conn.prepare(&sql)?;
    let parameters = keys.unwrap_or(&[]).iter().map(String::as_str);
    let mut rows = statement.query(params_from_iter(parameters))?;
    let mut items: HashMap<String, AutoItem> = HashMap::new();
    let mut current_key = String::new();
    let mut used = [0usize; 3];
    while let Some(row) = rows.next()? {
        let item_key: String = row.get(0)?;
        if item_key != current_key {
            current_key.clone_from(&item_key);
            used = [0; 3];
        }
        if !items.contains_key(&item_key) {
            items.insert(
                item_key.clone(),
                AutoItem {
                    item_key: item_key.clone(),
                    record: AutoTagRecord {
                        run_id: row.get(1)?,
                        model_id: row.get(2)?,
                        vocab_version: row.get(3)?,
                        score_floor: row.get(4)?,
                        mtime: row.get(5)?,
                        size: row.get(6)?,
                        cover_ref: row.get(7)?,
                        rotation: row.get(8)?,
                        created_at: row.get(9)?,
                    },
                    ratings: AutoTagRatings {
                        general: row.get(10)?,
                        sensitive: row.get(11)?,
                        questionable: row.get(12)?,
                        explicit: row.get(13)?,
                    },
                    tags: Vec::new(),
                    hidden_tags: Vec::new(),
                },
            );
        }
        let item = items.get_mut(&item_key).expect("inserted above");
        let Some(tag) = row.get::<_, Option<String>>(14)? else {
            continue;
        };
        let category: String = row.get(15)?;
        let Some(category) = AutoTagCategory::parse(&category) else {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                15,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("unknown automatic tag category: {category}"),
                )),
            ));
        };
        let score: f64 = row.get(16)?;
        let hidden: Option<i64> = row.get(17)?;
        let floor = item.record.score_floor.max(AUTO_TAG_SCORE_FLOOR);
        if hidden.is_some()
            || context.dictionary.is_hidden_by_user(&tag)
            || !score.is_finite()
            || score < context.policy.thresholds.for_category(category).max(floor)
            || used[category.index()] >= context.policy.caps.for_category(category)
        {
            continue;
        }
        used[category.index()] += 1;
        item.tags.push(AutoTag {
            tag,
            category,
            score,
        });
    }
    Ok(items)
}

/// A caller's existing transaction is already a snapshot. Otherwise establish
/// one for multi-query item/bulk reads so a job commit cannot split the result.
pub(crate) fn read_snapshot<T>(
    conn: &Connection,
    read: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    if conn.is_autocommit() {
        let transaction = conn.unchecked_transaction()?;
        let result = read(&transaction)?;
        transaction.commit()?;
        Ok(result)
    } else {
        read(conn)
    }
}

struct ReadSpan {
    kind: &'static str,
    version: u64,
    start: Instant,
}

impl ReadSpan {
    fn new(kind: &'static str, version: u64) -> Self {
        Self {
            kind,
            version,
            start: Instant::now(),
        }
    }
}

impl Drop for ReadSpan {
    fn drop(&mut self) {
        crate::perf::event(
            "auto_tags",
            self.kind,
            None,
            self.version,
            &[("ms", (self.start.elapsed().as_secs_f64() * 1000.0).into())],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    #[test]
    fn auto_tags_startup_adopts_worker_context_and_retains_notification_without_ui() {
        let (tx, result) = std::sync::mpsc::channel();
        let mut startup = AutoTagDisplayStartup::Loading {
            policy: AutoTagReadPolicy {
                settings_version: 12,
                ..Default::default()
            },
            name_mode: AutoTagNameMode::English,
            result,
        };
        startup.poll();
        assert!(matches!(startup, AutoTagDisplayStartup::Loading { .. }));
        tx.send(crate::tag_dictionary::DictionaryLoad {
            dictionary: Arc::new(TagDictionary::bundled(12)),
            warning: Some("invalid override".into()),
        })
        .unwrap();
        startup.poll();
        let AutoTagDisplayStartup::Ready { display, warning } = startup else {
            panic!()
        };
        assert_eq!(display.context().settings_version, 12);
        assert_eq!(display.context().dictionary.version(), 12);
        assert_eq!(display.name_mode(), AutoTagNameMode::English);
        assert_eq!(warning.as_deref(), Some("invalid override"));
    }

    #[test]
    fn auto_tags_reload_after_preferences_ok_keeps_current_policy_and_applies_names_and_hide() {
        let settings = Settings::default();
        let display = AutoTagDisplaySettings::new(
            AutoTagReadPolicy::from_settings(&settings),
            Arc::new(TagDictionary::bundled(0)),
            settings.auto_tag_name_mode,
        );
        let (tx, result) = std::sync::mpsc::channel();
        let mut startup = AutoTagDisplayStartup::Reloading {
            display,
            warning: None,
            result,
        };
        let mut changed = settings;
        changed.auto_tag_threshold_general = 0.8;
        changed.auto_tag_cap_general = 1;
        changed.auto_tag_name_mode = AutoTagNameMode::Japanese;
        assert!(startup.update_from_settings(&changed));
        let base = br#"{"format":1,"vocab":"test-vocab@1","entries":{}}"#;
        let overrides = serde_json::json!({"format":1,"vocab":"test-vocab@1","entries":{
            "long_hair":{"ja":"変更した日本語名"}, "blue_eyes":{"hide":true}
        }});
        tx.send(crate::tag_dictionary::DictionaryLoad {
            dictionary: Arc::new(
                TagDictionary::from_json(base, Some(&serde_json::to_vec(&overrides).unwrap()), 1)
                    .unwrap(),
            ),
            warning: None,
        })
        .unwrap();
        startup.poll();
        assert!(!startup.reload_busy());
        let context = startup.display().unwrap().context();
        assert_eq!(context.settings_version, 2);
        assert_eq!(context.dictionary.version(), 2);
        assert_eq!(
            context.policy.thresholds.general,
            f64::from(changed.auto_tag_threshold_general)
        );
        assert_eq!(context.policy.caps.general, 1);
        assert_eq!(
            startup.display().unwrap().name_mode(),
            AutoTagNameMode::Japanese
        );
        assert_eq!(
            context
                .dictionary
                .display_name("long_hair", AutoTagNameMode::Japanese),
            "変更した日本語名"
        );
        let (_dir, db) = database();
        insert_item(db.connection(), "reload", 1, 0.2);
        insert_tag(db.connection(), "reload", "long_hair", "general", 0.9);
        insert_tag(db.connection(), "reload", "blue_eyes", "general", 0.99);
        let item = read_item(db.connection(), "reload", &context)
            .unwrap()
            .unwrap();
        assert_eq!(
            names(&item.tags),
            ["long_hair"],
            "the newly hidden higher-score term must not consume the cap"
        );
        assert!(startup.take_warning().is_none());
        startup.poll();
        assert_eq!(startup.display().unwrap().context().settings_version, 2);
    }

    #[test]
    fn auto_tags_reload_fallback_publishes_once_and_worker_failure_retains_the_dictionary() {
        for disconnected in [false, true] {
            let settings = Settings::default();
            let display = AutoTagDisplaySettings::new(
                AutoTagReadPolicy::from_settings(&settings),
                Arc::new(TagDictionary::bundled(0)),
                settings.auto_tag_name_mode,
            );
            let (tx, result) = std::sync::mpsc::channel();
            let mut startup = AutoTagDisplayStartup::Reloading {
                display,
                warning: None,
                result,
            };
            if !disconnected {
                tx.send(crate::tag_dictionary::DictionaryLoad {
                    dictionary: Arc::new(TagDictionary::bundled(1)),
                    warning: Some("invalid override".into()),
                })
                .unwrap();
            }
            drop(tx);
            startup.poll();
            assert!(!startup.reload_busy());
            assert_eq!(
                startup.display().unwrap().context().settings_version,
                u64::from(!disconnected)
            );
            assert!(startup.take_warning().is_some());
            assert!(startup.take_warning().is_none());
        }
    }

    fn database() -> (tempfile::TempDir, crate::tags_db::TagsDb) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        (dir, db)
    }

    fn context() -> AutoTagReadContext {
        let base = br#"{"format":1,"vocab":"test@1","entries":{}}"#;
        let overrides = r#"{"format":1,"vocab":"test@1","entries":{
            "dictionary_hidden":{"hide":true},
            "long_hair":{"cat":"general","ja":"長い髪"},
            "flowing_hair":{"cat":"general","ja":"長い髪"},
            "short_hair":{"cat":"general","ja":"短い髪"}
        }}"#;
        AutoTagReadContext::new(
            AutoTagReadPolicy::default(),
            Arc::new(TagDictionary::from_json(base, Some(overrides.as_bytes()), 0).unwrap()),
        )
    }

    fn insert_item(conn: &Connection, key: &str, created_at: i64, score_floor: f64) {
        conn.execute(
            "INSERT INTO auto_tag_items
             (item_key, run_id, model_id, vocab_version, score_floor, mtime, size,
              cover_ref, rotation, rating_general, rating_sensitive,
              rating_questionable, rating_explicit, created_at)
             VALUES (?1, 7, 'test-model@1', 'test-vocab@1', ?2, 101, 202,
                     'cover/page', 90, 0.1, 0.2, 0.3, 0.4, ?3)",
            params![key, score_floor, created_at],
        )
        .unwrap();
    }

    fn insert_tag(conn: &Connection, key: &str, tag: &str, category: &str, score: f64) {
        conn.execute(
            "INSERT INTO auto_item_tags (item_key, tag, category, score) VALUES (?1, ?2, ?3, ?4)",
            params![key, tag, category, score],
        )
        .unwrap();
    }

    fn hide(conn: &Connection, key: &str, tag: &str) {
        conn.execute(
            "INSERT INTO auto_tag_hidden (item_key, tag, hidden_at) VALUES (?1, ?2, 500)",
            params![key, tag],
        )
        .unwrap();
    }

    fn names(tags: &[AutoTag]) -> Vec<&str> {
        tags.iter().map(|tag| tag.tag.as_str()).collect()
    }

    fn matched_keys(term: &TermMatches) -> Vec<&str> {
        term.items
            .iter()
            .map(|item| item.item_key.as_str())
            .collect()
    }

    #[test]
    fn auto_tags_explicit_match_kind_does_not_choose_a_layer_local_fallback() {
        let (_dir, db) = database();
        insert_item(db.connection(), "exact", 1, 0.2);
        insert_tag(db.connection(), "exact", "long_hair", "general", 0.9);
        insert_item(db.connection(), "prefix", 2, 0.2);
        insert_tag(db.connection(), "prefix", "long_hair_style", "general", 0.9);
        let matches = match_terms_with_kinds(
            db.connection(),
            &[
                ("long_hair".into(), TermMatchKind::Exact),
                ("long_hair".into(), TermMatchKind::Prefix),
                ("missing".into(), TermMatchKind::Exact),
            ],
            &context(),
        )
        .unwrap();
        assert_eq!(matched_keys(&matches[0]), ["exact"]);
        assert_eq!(matched_keys(&matches[1]), ["exact", "prefix"]);
        assert!(matches[2].items.is_empty());
    }

    #[test]
    fn auto_tags_popular_counts_sort_by_count_before_twenty_row_limit() {
        let (_dir, db) = database();
        for i in 0..21 {
            let key = format!("recent-{i}");
            insert_item(db.connection(), &key, 100 + i, 0.2);
            insert_tag(
                db.connection(),
                &key,
                &format!("recent_tag_{i:02}"),
                "general",
                0.9,
            );
        }
        for i in 0..3 {
            let key = format!("old-{i}");
            insert_item(db.connection(), &key, 1, 0.2);
            insert_tag(db.connection(), &key, "popular_old_tag", "general", 0.9);
        }
        let counts = popular_tag_counts(db.connection(), &context(), 20).unwrap();
        assert_eq!(counts.len(), 20);
        assert_eq!(counts[0].tag, "popular_old_tag");
        assert_eq!(counts[0].count, 3);
        assert!(
            popular_tag_counts(db.connection(), &context().for_mcp(false), 20)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn auto_tags_read_item_filters_before_caps_and_preserves_record_and_all_hidden_terms() {
        let (_dir, db) = database();
        let conn = db.connection();
        insert_item(conn, "item", 123, 0.2);
        for (tag, category, score) in [
            ("excluded", "general", 0.99),
            ("dictionary_hidden", "general", 0.98),
            ("best", "general", 0.9),
            ("capped", "general", 0.8),
            ("low", "general", 0.34),
            ("character_a", "character", 0.7),
            ("character_b", "character", 0.6),
            ("copyright_a", "copyright", 0.5),
            ("copyright_b", "copyright", 0.4),
        ] {
            insert_tag(conn, "item", tag, category, score);
        }
        hide(conn, "item", "excluded");
        hide(conn, "item", "no_longer_generated");
        let mut ctx = context();
        ctx.policy.caps = AutoTagCaps {
            general: 1,
            character: 1,
            copyright: 1,
        };
        let item = read_item(conn, "item", &ctx).unwrap().unwrap();
        assert_eq!(
            names(&item.tags),
            vec!["best", "character_a", "copyright_a"]
        );
        assert_eq!(item.record.run_id, 7);
        assert_eq!(item.record.mtime, Some(101));
        assert_eq!(item.record.size, Some(202));
        assert_eq!(item.record.cover_ref.as_deref(), Some("cover/page"));
        assert_eq!(item.record.rotation, Some(90));
        assert_eq!(item.record.created_at, 123);
        assert_eq!(
            item.ratings,
            AutoTagRatings {
                general: 0.1,
                sensitive: 0.2,
                questionable: 0.3,
                explicit: 0.4
            }
        );
        assert_eq!(
            item.hidden_tags,
            vec![
                AutoTagHidden {
                    tag: "excluded".to_owned(),
                    hidden_at: 500
                },
                AutoTagHidden {
                    tag: "no_longer_generated".to_owned(),
                    hidden_at: 500
                },
            ]
        );
        let summaries = read_items_bulk(conn, &["item".to_owned()], &ctx).unwrap();
        assert_eq!(summaries["item"].tags, item.tags);
        assert_eq!(summaries["item"].ratings, item.ratings);
        let counts = tag_counts(conn, &ctx, None, 10).unwrap();
        assert_eq!(counts.len(), 3);
        assert!(counts.iter().all(|count| count.count == 1));
        for term in [
            "excluded",
            "dictionary_hidden",
            "capped",
            "low",
            "character_b",
            "copyright_b",
        ] {
            let matches = match_terms(conn, &[term.to_owned()], &ctx).unwrap();
            assert!(matches[0].items.is_empty(), "{term}");
        }
    }

    #[test]
    fn auto_tags_row_floor_and_category_thresholds_apply_to_every_consumer() {
        let (_dir, db) = database();
        let conn = db.connection();
        insert_item(conn, "older-floor", 2, 0.6);
        insert_tag(conn, "older-floor", "unavailable", "general", 0.59);
        insert_tag(conn, "older-floor", "boundary", "general", 0.6);
        insert_item(conn, "categories", 3, 0.2);
        insert_tag(conn, "categories", "below-storage-floor", "general", 0.19);
        insert_tag(conn, "categories", "general", "general", 0.2);
        insert_tag(conn, "categories", "character", "character", 0.6);
        insert_tag(conn, "categories", "copyright", "copyright", 0.7);
        let mut ctx = context();
        ctx.policy.thresholds = AutoTagThresholds {
            general: 0.0,
            character: 0.65,
            copyright: 0.7,
        };
        assert_eq!(
            names(&read_item(conn, "older-floor", &ctx).unwrap().unwrap().tags),
            vec!["boundary"]
        );
        assert_eq!(
            names(&read_item(conn, "categories", &ctx).unwrap().unwrap().tags),
            vec!["copyright", "general"]
        );
        let counts = tag_counts(conn, &ctx, None, 20).unwrap();
        assert_eq!(counts.len(), 3);
        assert!(
            match_terms(
                conn,
                &["unavailable".to_owned(), "character".to_owned()],
                &ctx
            )
            .unwrap()
            .iter()
            .all(|term| term.items.is_empty())
        );
    }

    #[test]
    fn auto_tags_caps_use_score_order_and_deterministic_ties_before_query_matching() {
        let (_dir, db) = database();
        let conn = db.connection();
        insert_item(conn, "item", 1, 0.2);
        insert_tag(conn, "item", "z_query_target", "general", 0.7);
        insert_tag(conn, "item", "a_other", "general", 0.7);
        let mut ctx = context();
        ctx.policy.caps.general = 1;
        assert_eq!(
            names(&read_item(conn, "item", &ctx).unwrap().unwrap().tags),
            vec!["a_other"]
        );
        assert!(tag_counts(conn, &ctx, Some("z_"), 1).unwrap().is_empty());
        assert!(
            match_terms(conn, &["z_query_target".to_owned()], &ctx).unwrap()[0]
                .items
                .is_empty()
        );
        ctx.policy.caps.general = 0;
        assert!(
            read_item(conn, "item", &ctx)
                .unwrap()
                .unwrap()
                .tags
                .is_empty()
        );
        assert!(tag_counts(conn, &ctx, None, 10).unwrap().is_empty());
    }

    #[test]
    fn auto_tags_counts_limit_follows_thresholds_exclusions_and_item_deduplication() {
        let (_dir, db) = database();
        let conn = db.connection();
        insert_item(conn, "hidden-latest", 999, 0.2);
        insert_tag(conn, "hidden-latest", "hidden", "general", 0.99);
        hide(conn, "hidden-latest", "hidden");
        insert_tag(conn, "hidden-latest", "dictionary_hidden", "general", 0.99);
        insert_tag(conn, "hidden-latest", "below_threshold", "general", 0.3);
        for (key, at) in [("one", 1), ("two", 2)] {
            insert_item(conn, key, at, 0.2);
            insert_tag(conn, key, "long_hair", "general", 0.9);
            insert_tag(conn, key, "flowing_hair", "general", 0.8);
        }
        let ctx = context();
        let counts = tag_counts(conn, &ctx, Some("長い"), 1).unwrap();
        assert_eq!(
            counts,
            vec![AutoTagCount {
                tag: "flowing_hair".to_owned(),
                category: AutoTagCategory::General,
                count: 2,
                last_created_at: 2
            }]
        );
        let matches = match_terms(conn, &["長い髪".to_owned()], &ctx).unwrap();
        assert_eq!(matched_keys(&matches[0]), vec!["one", "two"]);
        assert_eq!(matches[0].items[1].created_at, 2);
    }

    #[test]
    fn auto_tags_terms_match_english_and_japanese_with_exact_before_prefix_without_limit() {
        let (_dir, db) = database();
        let conn = db.connection();
        for (key, tag) in [
            ("exact", "long_hair"),
            ("prefix", "long_hair_extra"),
            ("other", "short_hair"),
        ] {
            insert_item(conn, key, 11, 0.2);
            insert_tag(conn, key, tag, "general", 0.8);
        }
        let ctx = context();
        let matches = match_terms(
            conn,
            &[
                " #ＬＯＮＧ＿ＨＡＩＲ ".to_owned(),
                "long_".to_owned(),
                "長い髪".to_owned(),
                "長い".to_owned(),
                "short%".to_owned(),
                String::new(),
            ],
            &ctx,
        )
        .unwrap();
        assert_eq!(matches[0].kind, TermMatchKind::Exact);
        assert_eq!(matched_keys(&matches[0]), vec!["exact"]);
        assert_eq!(matches[1].kind, TermMatchKind::Prefix);
        assert_eq!(matched_keys(&matches[1]), vec!["exact", "prefix"]);
        assert_eq!(matched_keys(&matches[2]), vec!["exact"]);
        assert_eq!(matched_keys(&matches[3]), vec!["exact"]);
        assert!(matches[4].items.is_empty());
        assert!(matches[5].items.is_empty());
        hide(conn, "exact", "long_hair");
        let fallback = match_terms(conn, &["long_hair".to_owned()], &ctx).unwrap();
        assert_eq!(fallback[0].kind, TermMatchKind::Prefix);
        assert_eq!(matched_keys(&fallback[0]), vec!["prefix"]);
    }

    #[test]
    fn auto_tags_mcp_denial_performs_no_sql_for_all_read_routes() {
        // There are deliberately no tables: touching the automatic layer would
        // produce a SQL error, including existence/count side channels.
        let conn = Connection::open_in_memory().unwrap();
        let ctx = context().for_mcp(false);
        assert!(read_item(&conn, "item", &ctx).unwrap().is_none());
        assert!(
            read_items_bulk(&conn, &["item".to_owned()], &ctx)
                .unwrap()
                .is_empty()
        );
        assert!(
            match_terms(&conn, &["tag".to_owned()], &ctx)
                .unwrap()
                .is_empty()
        );
        assert!(tag_counts(&conn, &ctx, None, 10).unwrap().is_empty());
        assert!(read_item(&conn, "item", &context().for_mcp(true)).is_err());
    }

    #[test]
    fn auto_tags_bulk_handles_parameter_batches_and_retains_processed_items_without_tags() {
        let (_dir, db) = database();
        let conn = db.connection();
        let mut keys = Vec::new();
        conn.execute_batch("BEGIN").unwrap();
        for index in 0..405 {
            let key = format!("item-{index:03}");
            insert_item(conn, &key, index, 0.2);
            keys.push(key);
        }
        conn.execute_batch("COMMIT").unwrap();
        keys.push(keys[0].clone());
        keys.push("not-processed".to_owned());
        let result = read_items_bulk(conn, &keys, &context()).unwrap();
        assert_eq!(result.len(), 405);
        assert!(result.values().all(|item| item.tags.is_empty()));
        assert!(
            read_item(conn, "not-processed", &context())
                .unwrap()
                .is_none()
        );
        assert!(read_item(conn, "item-000", &context()).unwrap().is_some());
        assert!(read_items_bulk(conn, &[], &context()).unwrap().is_empty());
    }

    #[test]
    fn auto_tags_read_api_accepts_a_callers_existing_transaction_without_committing_it() {
        let (_dir, db) = database();
        let conn = db.connection();
        conn.execute_batch("BEGIN").unwrap();
        insert_item(conn, "pending", 1, 0.2);
        assert!(read_item(conn, "pending", &context()).unwrap().is_some());
        assert!(!conn.is_autocommit());
        conn.execute_batch("ROLLBACK").unwrap();
        assert!(read_item(conn, "pending", &context()).unwrap().is_none());
        assert!(conn.is_autocommit());
    }

    #[test]
    fn auto_tags_display_owner_uses_one_version_for_settings_and_dictionary_reload() {
        let ctx = context();
        let mut owner =
            AutoTagDisplaySettings::new(ctx.policy, ctx.dictionary, AutoTagNameMode::Both);
        let original = owner.context();
        assert!(!owner.update_policy(original.policy.clone(), AutoTagNameMode::Both));
        let mut changed = original.policy.clone();
        changed.thresholds.general = 0.8;
        assert!(owner.update_policy(changed, AutoTagNameMode::Both));
        assert_eq!(owner.context().settings_version, 1);
        assert_eq!(owner.context().dictionary.version(), 1);
        assert!(!owner.replace_dictionary(0, Arc::new(TagDictionary::bundled(1))));
        assert!(owner.replace_dictionary(1, Arc::new(TagDictionary::bundled(2))));
        assert_eq!(owner.context().settings_version, 2);
        assert_eq!(owner.context().policy.settings_version, 2);
        assert_eq!(owner.context().dictionary.version(), 2);
        assert!(owner.update_policy(owner.context().policy, AutoTagNameMode::English));
        assert_eq!(owner.context().settings_version, 3);
        assert_eq!(owner.name_mode(), AutoTagNameMode::English);
        assert_eq!(owner.context().name_mode, AutoTagNameMode::English);
        assert!(owner.replace_dictionary(3, Arc::new(TagDictionary::bundled(4))));
        assert_eq!(owner.context().name_mode, AutoTagNameMode::English);
        assert_eq!(original.name_mode, AutoTagNameMode::Both);
        assert_eq!(original.settings_version, 0);
        assert_eq!(original.dictionary.version(), 0);
        assert_eq!(original.policy.thresholds.general, 0.35);
    }

    #[test]
    fn auto_tags_display_owner_can_capture_settings_without_ui_or_io() {
        let settings = Settings::default();
        let policy = AutoTagReadPolicy::from_settings(&settings);
        let mut owner = AutoTagDisplaySettings::new(
            policy,
            Arc::new(TagDictionary::bundled(0)),
            settings.auto_tag_name_mode,
        );
        assert!(!owner.update_from_settings(&settings));
        let mut changed = settings;
        changed.auto_tag_cap_general = 1;
        assert!(owner.update_from_settings(&changed));
        assert_eq!(owner.context().policy.caps.general, 1);
        assert_eq!(owner.context().settings_version, 1);
    }
}
