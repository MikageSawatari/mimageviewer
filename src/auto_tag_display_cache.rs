//! Process-owned automatic-tag display cache. File/SQLite reads stay on one worker.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use crate::ai_caption_db::FileSignature;
use crate::app::book_cover::{BookCover, BookCoverEnv, BookKind, resolve_book_cover};
use crate::auto_tags::{AutoItem, AutoTagReadContext};
use crate::rotation_db::Rotation;

const MAX_ENTRIES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CurrentAutoTagSource {
    pub signature: FileSignature,
    pub cover_ref: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AutoTagDisplayValue {
    pub item: Option<AutoItem>,
    pub current: Option<CurrentAutoTagSource>,
    pub rotation: Rotation,
}

impl AutoTagDisplayValue {
    pub fn is_stale(&self) -> bool {
        self.item
            .as_ref()
            .zip(self.current.as_ref())
            .is_some_and(|(item, source)| {
                item.record.mtime != Some(source.signature.mtime_ms)
                    || item.record.size != i64::try_from(source.signature.size).ok()
                    || item.record.cover_ref.as_deref().unwrap_or("") != source.cover_ref
                    || item.record.rotation.unwrap_or(0) != i64::from(self.rotation.degrees())
            })
    }
}

pub(crate) enum AutoTagDisplaySource {
    Image { books_root: Option<PathBuf> },
    Book { kind: BookKind, env: BookCoverEnv },
}

enum Entry {
    Pending {
        generation: u64,
        previous: Option<AutoTagDisplayValue>,
        rotations: Vec<Arc<HashSet<String>>>,
    },
    Loaded {
        generation: u64,
        value: AutoTagDisplayValue,
        rotation_key: Option<String>,
    },
}

impl Entry {
    fn generation(&self) -> u64 {
        match self {
            Self::Pending { generation, .. } | Self::Loaded { generation, .. } => *generation,
        }
    }
    fn value(&self) -> Option<&AutoTagDisplayValue> {
        match self {
            Self::Pending { previous, .. } => previous.as_ref(),
            Self::Loaded { value, .. } => Some(value),
        }
    }
}

struct ReadRequest {
    key: String,
    path: PathBuf,
    source: AutoTagDisplaySource,
    context: AutoTagReadContext,
    epoch: u64,
    generation: u64,
    repaint: egui::Context,
}

struct ReadResult {
    key: String,
    epoch: u64,
    generation: u64,
    settings_version: u64,
    value: AutoTagDisplayValue,
    rotation_key: Option<String>,
    warning: Option<String>,
}

struct Worker {
    requests: Sender<ReadRequest>,
    results: Receiver<ReadResult>,
}

impl Worker {
    fn start(db_path: Option<PathBuf>) -> std::io::Result<Self> {
        let (requests, rx) = mpsc::channel::<ReadRequest>();
        let (tx, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("auto-tag-display".into())
            .spawn(move || {
                let db_path = db_path.unwrap_or_else(crate::tags_db::TagsDb::db_path);
                while let Ok(request) = rx.recv() {
                    let (value, rotation_key, warning) = read_value(
                        &db_path,
                        &request.key,
                        &request.path,
                        &request.source,
                        &request.context,
                    );
                    let result = ReadResult {
                        key: request.key,
                        epoch: request.epoch,
                        generation: request.generation,
                        settings_version: request.context.settings_version,
                        value,
                        rotation_key,
                        warning,
                    };
                    if tx.send(result).is_err() {
                        break;
                    }
                    request.repaint.request_repaint_of(egui::ViewportId::ROOT);
                }
            })?;
        Ok(Self { requests, results })
    }
}

/// MCP workers reuse the panel's original-key read and freshness comparison.
/// Permission is applied by the caller through its private context.for_mcp copy.
pub(crate) fn read_for_agent(
    db_path: &Path,
    key: &str,
    path: &Path,
    source: &AutoTagDisplaySource,
    context: &AutoTagReadContext,
) -> Result<AutoTagDisplayValue, String> {
    let (value, _, warning) = read_value(db_path, key, path, source, context);
    match warning {
        Some(error) => Err(error),
        None => Ok(value),
    }
}

fn read_value(
    db_path: &Path,
    key: &str,
    path: &Path,
    source: &AutoTagDisplaySource,
    context: &AutoTagReadContext,
) -> (AutoTagDisplayValue, Option<String>, Option<String>) {
    let started = std::time::Instant::now();
    let read = (|| -> Result<_, String> {
        match std::fs::metadata(db_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
            Ok(_) => {}
        }
        let db = crate::tags_db::TagsDb::open_readonly(db_path).map_err(|e| e.to_string())?;
        crate::auto_tags::read_item(db.connection(), key, context).map_err(|e| e.to_string())
    })();
    let (item, warning) = match read {
        Ok(item) => (item, None),
        Err(error) => {
            crate::logger::log(format!("auto_tag display: {key}: {error}"));
            (None, Some(error))
        }
    };
    let mut rotation_key = None;
    let current = match source {
        AutoTagDisplaySource::Image { books_root } => {
            let root = books_root
                .clone()
                .unwrap_or_else(crate::books::default_books_root);
            rotation_key = crate::edit_source::caption_rotation_key(
                &crate::thumb_loader::ReadLocation::File(path.to_owned()),
                Some(&root),
            );
            std::fs::metadata(path)
                .ok()
                .as_ref()
                .and_then(FileSignature::from_metadata)
                .map(|signature| CurrentAutoTagSource {
                    signature,
                    cover_ref: String::new(),
                })
        }
        AutoTagDisplaySource::Book { kind, env } if item.is_some() => {
            match resolve_book_cover(path, *kind, env) {
                BookCover::Readable(cover) => {
                    rotation_key = cover.rotation_key;
                    Some(CurrentAutoTagSource {
                        signature: cover.signature,
                        cover_ref: cover.cover_ref,
                    })
                }
                BookCover::VideoFrame {
                    signature,
                    cover_ref,
                    ..
                } => Some(CurrentAutoTagSource {
                    signature,
                    cover_ref,
                }),
                BookCover::Unreadable(_) => None,
            }
        }
        AutoTagDisplaySource::Book { .. } => None,
    };
    let rotation = (|| -> rusqlite::Result<Rotation> {
        let path = db_path.with_file_name("rotation.db");
        if rotation_key.is_none()
            || !path
                .try_exists()
                .map_err(|_| rusqlite::Error::InvalidQuery)?
        {
            return Ok(Rotation::None);
        }
        let db = crate::rotation_db::RotationDb::open_readonly_at(&path)?;
        crate::edit_source::read_caption_rotation(Some(&db), rotation_key.as_deref())
    })()
    .unwrap_or_else(|error| {
        crate::logger::log(format!("auto_tag display rotation: {key}: {error}"));
        Rotation::None
    });
    crate::perf::event(
        "auto_tag",
        "display_read",
        Some(key),
        context.settings_version,
        &[(
            "ms",
            serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
        )],
    );
    (
        AutoTagDisplayValue {
            item,
            current,
            rotation,
        },
        rotation_key,
        warning,
    )
}

#[derive(Default)]
pub(crate) struct AutoTagDisplayCache {
    entries: HashMap<String, Entry>,
    epoch: u64,
    generation: u64,
    settings_version: Option<u64>,
    worker: Option<Worker>,
}

impl AutoTagDisplayCache {
    pub fn get(&self, key: &str) -> Option<&AutoTagDisplayValue> {
        self.entries.get(key).and_then(Entry::value)
    }
    pub fn needs_request(&self, key: &str, refresh: bool) -> bool {
        refresh || !self.entries.contains_key(key)
    }
    pub fn request_image(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        path: &Path,
        refresh: bool,
        books_root: Option<PathBuf>,
        context: AutoTagReadContext,
    ) -> Result<bool, String> {
        self.request(
            ctx,
            key,
            path,
            refresh,
            AutoTagDisplaySource::Image { books_root },
            context,
        )
    }
    pub fn request_book(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        path: &Path,
        refresh: bool,
        kind: BookKind,
        env: BookCoverEnv,
        context: AutoTagReadContext,
    ) -> Result<bool, String> {
        self.request(
            ctx,
            key,
            path,
            refresh,
            AutoTagDisplaySource::Book { kind, env },
            context,
        )
    }
    fn request(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        path: &Path,
        refresh: bool,
        source: AutoTagDisplaySource,
        context: AutoTagReadContext,
    ) -> Result<bool, String> {
        if self.settings_version != Some(context.settings_version) {
            self.clear();
            self.settings_version = Some(context.settings_version);
        }
        if !self.needs_request(key, refresh) {
            return Ok(false);
        }
        if !self.entries.contains_key(key) && self.entries.len() >= MAX_ENTRIES {
            self.clear();
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let previous = self.entries.remove(key).and_then(|entry| match entry {
            Entry::Loaded { value, .. } => Some(value),
            Entry::Pending { previous, .. } => previous,
        });
        self.entries.insert(
            key.to_owned(),
            Entry::Pending {
                generation,
                previous,
                rotations: Vec::new(),
            },
        );
        let request = ReadRequest {
            key: key.to_owned(),
            path: path.to_owned(),
            source,
            context,
            epoch: self.epoch,
            generation,
            repaint: ctx.clone(),
        };
        if self.worker.is_none() {
            match Worker::start(None) {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    self.fail_request(key, generation);
                    return Err(error.to_string());
                }
            }
        }
        if self
            .worker
            .as_ref()
            .unwrap()
            .requests
            .send(request)
            .is_err()
        {
            self.fail_request(key, generation);
            return Err("automatic tag display reader disconnected".into());
        }
        Ok(true)
    }
    fn fail_request(&mut self, key: &str, generation: u64) {
        self.entries.insert(
            key.to_owned(),
            Entry::Loaded {
                generation,
                value: AutoTagDisplayValue::default(),
                rotation_key: None,
            },
        );
    }
    pub fn invalidate(&mut self, key: &str) {
        self.entries.remove(key);
    }
    pub fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.entries.clear();
    }
    pub fn invalidate_rotation_keys<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        let keys: Arc<HashSet<String>> = Arc::new(keys.into_iter().map(str::to_owned).collect());
        if keys.is_empty() {
            return;
        }
        self.entries.retain(|_, entry| match entry {
            Entry::Loaded { rotation_key, .. } => {
                !rotation_key.as_ref().is_some_and(|key| keys.contains(key))
            }
            Entry::Pending { rotations, .. } => {
                rotations.push(keys.clone());
                true
            }
        });
    }
    pub fn poll(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        while let Some(result) = self.worker.as_ref().and_then(|w| w.results.try_recv().ok()) {
            if let Some(warning) = self.adopt(result) {
                warnings.push(warning);
            }
        }
        warnings
    }
    fn adopt(&mut self, result: ReadResult) -> Option<String> {
        if self.epoch != result.epoch
            || self.settings_version != Some(result.settings_version)
            || self.entries.get(&result.key).map(Entry::generation) != Some(result.generation)
        {
            return None;
        }
        let changed_rotation = match self.entries.get(&result.key) {
            Some(Entry::Pending { rotations, .. }) => result
                .rotation_key
                .as_ref()
                .is_some_and(|key| rotations.iter().any(|keys| keys.contains(key))),
            _ => false,
        };
        // Automatic writes invalidate their changed keys through on_auto_tags_changed.
        // A global writer stamp would also reject this result for unrelated items.
        if changed_rotation {
            self.entries.remove(&result.key);
            return None;
        }
        self.entries.insert(
            result.key,
            Entry::Loaded {
                generation: result.generation,
                value: result.value,
                rotation_key: result.rotation_key,
            },
        );
        result.warning
    }
    #[cfg(test)]
    pub(crate) fn seed_for_test(&mut self, key: &str) {
        self.generation = self.generation.wrapping_add(1);
        self.entries.insert(
            key.into(),
            Entry::Loaded {
                generation: self.generation,
                value: AutoTagDisplayValue::default(),
                rotation_key: None,
            },
        );
    }
    #[cfg(test)]
    pub(crate) fn contains_for_test(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto_tags::{AUTO_TAG_WRITES, AutoTagReadPolicy};
    use crate::tag_dictionary::TagDictionary;

    fn context(version: u64) -> AutoTagReadContext {
        AutoTagReadContext::new(
            AutoTagReadPolicy {
                settings_version: version,
                ..Default::default()
            },
            Arc::new(TagDictionary::bundled(version)),
        )
    }
    fn cache() -> (AutoTagDisplayCache, Receiver<ReadRequest>) {
        let (requests, rx) = mpsc::channel();
        let (_tx, results) = mpsc::channel();
        (
            AutoTagDisplayCache {
                worker: Some(Worker { requests, results }),
                ..Default::default()
            },
            rx,
        )
    }
    fn request(
        cache: &mut AutoTagDisplayCache,
        rx: &Receiver<ReadRequest>,
        key: &str,
        version: u64,
    ) -> ReadRequest {
        cache
            .request_image(
                &egui::Context::default(),
                key,
                Path::new(key),
                false,
                None,
                context(version),
            )
            .unwrap();
        rx.try_recv().unwrap()
    }
    fn result(request: ReadRequest, rotation_key: Option<&str>) -> ReadResult {
        ReadResult {
            key: request.key,
            epoch: request.epoch,
            generation: request.generation,
            settings_version: request.context.settings_version,
            value: AutoTagDisplayValue::default(),
            rotation_key: rotation_key.map(str::to_owned),
            warning: None,
        }
    }

    #[test]
    fn auto_tag_display_rejects_results_after_key_global_and_settings_invalidation() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let (mut cache, rx) = cache();
        let old = request(&mut cache, &rx, "one", 0);
        cache.invalidate("one");
        let current = request(&mut cache, &rx, "one", 0);
        cache.adopt(result(old, None));
        assert!(cache.get("one").is_none());
        cache.adopt(result(current, None));
        assert!(cache.get("one").is_some());
        let old = request(&mut cache, &rx, "two", 0);
        cache.clear();
        cache.adopt(result(old, None));
        assert!(!cache.contains_for_test("two"));
        let old = request(&mut cache, &rx, "old-version", 0);
        let current = request(&mut cache, &rx, "new-version", 1);
        cache.adopt(result(old, None));
        assert!(!cache.contains_for_test("old-version"));
        cache.adopt(result(current, None));
        assert!(cache.get("new-version").is_some());
    }

    #[test]
    fn auto_tag_display_discards_pending_rotation_and_store_changes_without_losing_siblings() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let (mut cache, rx) = cache();
        let first = request(&mut cache, &rx, "book", 0);
        let sibling = request(&mut cache, &rx, "sibling", 0);
        cache.adopt(result(sibling, Some("sibling-rotation")));
        cache.invalidate_rotation_keys(["cover-rotation"]);
        cache.adopt(result(first, Some("cover-rotation")));
        assert!(!cache.contains_for_test("book"));
        assert!(cache.get("sibling").is_some());
        let first = request(&mut cache, &rx, "book", 0);
        let old = result(first, None);
        drop(AUTO_TAG_WRITES.begin_for_key("book"));
        cache.invalidate("book");
        cache.adopt(old);
        assert!(!cache.contains_for_test("book"));
        assert!(cache.get("sibling").is_some());
    }

    #[test]
    fn auto_tag_display_accepts_a_read_after_another_key_changes_but_rejects_its_own_change() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let (mut cache, rx) = cache();
        let a = request(&mut cache, &rx, "A", 0);
        let a = result(a, None);
        drop(AUTO_TAG_WRITES.begin_for_key("B"));
        // The same per-key invalidation used by inference and FIFO completion.
        cache.invalidate("B");
        cache.adopt(a);
        assert!(cache.get("A").is_some());

        cache.invalidate("A");
        let old_a = request(&mut cache, &rx, "A", 0);
        let old_a = result(old_a, None);
        drop(AUTO_TAG_WRITES.begin_for_key("A"));
        cache.invalidate("A");
        let new_a = request(&mut cache, &rx, "A", 0);
        cache.adopt(old_a);
        assert!(
            cache.get("A").is_none(),
            "the changed key's old request cannot replace its new request"
        );
        cache.adopt(result(new_a, None));
        assert!(cache.get("A").is_some());
    }

    fn save_record(
        conn: &rusqlite::Connection,
        key: &str,
        signature: FileSignature,
        cover_ref: &str,
    ) {
        conn.execute(
            "INSERT INTO auto_tag_items
            (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
             rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
            VALUES (?1,1,'model','vocab',0.2,?2,?3,?4,0,0.1,0.8,0.2,0.1,1)",
            rusqlite::params![key, signature.mtime_ms, signature.size as i64, cover_ref],
        )
        .unwrap();
    }

    #[test]
    fn auto_tag_display_reads_book_key_and_compares_cover_signature_reference_and_rotation() {
        let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
        use crate::folder_thumb_pins::{FileKind, FolderPinSource, FolderThumbPinDb};
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("book");
        std::fs::create_dir(&folder).unwrap();
        let first = folder.join("a.png");
        std::fs::write(&first, b"cover A").unwrap();
        std::fs::write(folder.join("b.png"), b"cover B").unwrap();
        let pins = Arc::new(FolderThumbPinDb::open_at(&tmp.path().join("pins.db")).unwrap());
        let source = |rel: &str| FolderPinSource::File {
            rel: rel.into(),
            kind: FileKind::Image,
        };
        pins.set(&folder, &source("a.png")).unwrap();
        let env = BookCoverEnv {
            pin_db: Some(pins.clone()),
            ..Default::default()
        };
        let BookCover::Readable(cover) = resolve_book_cover(&folder, BookKind::Folder, &env) else {
            panic!()
        };
        let db_path = tmp.path().join("tags.db");
        let db = crate::tags_db::TagsDb::open_at(&db_path).unwrap();
        let key = crate::tags_db::item_key_for_path(&folder);
        save_record(db.connection(), &key, cover.signature, &cover.cover_ref);
        let display_source = AutoTagDisplaySource::Book {
            kind: BookKind::Folder,
            env: env.clone(),
        };
        let (value, rotation_key, warning) =
            read_value(&db_path, &key, &folder, &display_source, &context(0));
        assert!(warning.is_none());
        assert_eq!(value.item.as_ref().unwrap().item_key, key);
        assert!(!value.is_stale());
        if let Some(rotation_key) = rotation_key {
            let rotation =
                crate::rotation_db::RotationDb::open_at(&tmp.path().join("rotation.db")).unwrap();
            rotation.set_key(&rotation_key, Rotation::Cw90).unwrap();
            assert!(
                read_value(&db_path, &key, &folder, &display_source, &context(0))
                    .0
                    .is_stale()
            );
            rotation.set_key(&rotation_key, Rotation::None).unwrap();
        }
        pins.set(&folder, &source("b.png")).unwrap();
        let (value, _, _) = read_value(&db_path, &key, &folder, &display_source, &context(0));
        assert!(value.is_stale());
        assert_eq!(
            value.item.as_ref().unwrap().record.cover_ref.as_deref(),
            Some(cover.cover_ref.as_str())
        );
    }
}
