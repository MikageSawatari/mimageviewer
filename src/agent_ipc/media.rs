//! Request-owned media reads. Only the agent read worker opens these catalogs.
use super::*;
use crate::catalog::{CatalogAccess, CatalogAdmission, CatalogDb, MediaTagsCache, VideoMeta};
use crate::media_tags::{ContainerTags, MEDIA_TAGS_EXTRACTOR_VERSION};
use std::path::PathBuf;

const DESCRIPTION_CHARS: usize = 4_000;
const STORED_DESCRIPTION_CHARS: usize = 16_384;

/// Reserve time for enrichment, trimming and publishing after a media read.
/// The per-item deadline includes waiting for the I/O permit.
pub(super) fn item_read_budget(remaining: Duration) -> Duration {
    remaining
        .saturating_sub(Duration::from_secs(1))
        .min(Duration::from_secs(10))
}

#[derive(Clone, Serialize, Deserialize)]
struct CachedMedia {
    tags: ContainerTags,
    duration_secs: Option<f64>,
    dims: Option<(u32, u32)>,
    codec: Option<String>,
    post: Option<crate::xmp_reader::XmpTweetInfo>,
}

enum ProbeResult {
    Read(CachedMedia, bool), // The bool records a successful XMP read, including absence.
    Unreadable,
    Interrupted,
}

trait MediaSource {
    fn probe(&self, path: &Path, audio: bool, interrupted: &dyn Fn() -> bool) -> ProbeResult;
    #[cfg(test)]
    fn before_accept(&self, _path: &Path) {}
}

struct FileMediaSource;
impl MediaSource for FileMediaSource {
    fn probe(&self, path: &Path, audio: bool, interrupted: &dyn Fn() -> bool) -> ProbeResult {
        use ffmpeg_the_third as ffmpeg;
        if interrupted() || ffmpeg::init().is_err() {
            return ProbeResult::Interrupted;
        }
        // Latch callback interruption even when a demuxer subsequently returns success.
        let stopped = std::cell::Cell::new(false);
        let stop = || {
            if interrupted() {
                stopped.set(true);
            }
            stopped.get()
        };
        let result = (|| {
            #[cfg(test)]
            record_measurement(|counts| counts.ffmpeg_opens += 1);
            let input = ffmpeg::format::input_with_interrupt(path, &stop)?;
            let details = crate::media_tags::probe_input_details(&input, audio, &stop)?;
            let tags = crate::media_tags::read_container_tags(&input);
            Ok::<_, ffmpeg::Error>((tags, details))
        })();
        if stop() {
            return ProbeResult::Interrupted;
        }
        match result {
            Ok((mut tags, details)) => {
                cap_stored(&mut tags.description);
                tags.chapters.truncate(30);
                let (mut post, post_readable) = if !audio && post_video(path) {
                    match crate::xmp_reader::read_tweet_info_for_agent(path, &stop) {
                        Ok(post) => (post, true),
                        Err(_) => (None, false),
                    }
                } else {
                    (None, true)
                };
                if let Some(post) = &mut post {
                    cap_stored(&mut post.description);
                }
                if stop() {
                    return ProbeResult::Interrupted;
                }
                ProbeResult::Read(
                    CachedMedia {
                        tags,
                        duration_secs: details.duration_secs,
                        dims: details.dims,
                        codec: details.codec,
                        post,
                    },
                    post_readable,
                )
            }
            Err(
                ffmpeg::Error::InvalidData
                | ffmpeg::Error::DecoderNotFound
                | ffmpeg::Error::DemuxerNotFound
                | ffmpeg::Error::StreamNotFound,
            ) => ProbeResult::Unreadable,
            Err(_) => ProbeResult::Interrupted,
        }
    }
}

fn cap_stored(value: &mut Option<String>) {
    if let Some(value) = value {
        truncate(value, STORED_DESCRIPTION_CHARS);
    }
}

fn post_video(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["mp4", "mov", "m4v"]
                .iter()
                .any(|wanted| ext.eq_ignore_ascii_case(wanted))
        })
}

enum CatalogState {
    Empty,
    Open(PathBuf, OpenCatalog),
    Disabled,
}

struct OpenCatalog {
    db: CatalogDb,
    #[cfg(test)]
    counts: Option<std::rc::Rc<std::cell::RefCell<MeasurementCounts>>>,
}
impl OpenCatalog {
    fn new(db: CatalogDb) -> Self {
        Self {
            db,
            #[cfg(test)]
            counts: MEASUREMENT.with(|slot| {
                let counts = slot.borrow().clone();
                if let Some(counts) = &counts {
                    let mut counts = counts.borrow_mut();
                    counts.open_catalogs += 1;
                    counts.max_catalogs = counts.max_catalogs.max(counts.open_catalogs);
                }
                counts
            }),
        }
    }
}
impl std::ops::Deref for OpenCatalog {
    type Target = CatalogDb;
    fn deref(&self) -> &Self::Target {
        &self.db
    }
}
#[cfg(test)]
impl Drop for OpenCatalog {
    fn drop(&mut self) {
        if let Some(counts) = &self.counts {
            counts.borrow_mut().open_catalogs -= 1;
        }
    }
}

#[cfg(test)]
#[derive(Clone, Default, Debug)]
struct MeasurementCounts {
    ffmpeg_opens: usize,
    open_catalogs: usize,
    max_catalogs: usize,
}
#[cfg(test)]
thread_local! {
    static MEASUREMENT: std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<MeasurementCounts>>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
fn record_measurement(update: impl FnOnce(&mut MeasurementCounts)) {
    MEASUREMENT.with(|slot| {
        if let Some(counts) = slot.borrow().as_ref() {
            update(&mut counts.borrow_mut());
        }
    });
}
#[cfg(test)]
struct Measurement {
    counts: std::rc::Rc<std::cell::RefCell<MeasurementCounts>>,
    previous: Option<std::rc::Rc<std::cell::RefCell<MeasurementCounts>>>,
}
#[cfg(test)]
impl Measurement {
    fn start() -> Self {
        let counts = std::rc::Rc::new(std::cell::RefCell::new(MeasurementCounts::default()));
        let previous = MEASUREMENT.with(|slot| slot.replace(Some(counts.clone())));
        Self { counts, previous }
    }
}
#[cfg(test)]
impl Drop for Measurement {
    fn drop(&mut self) {
        MEASUREMENT.with(|slot| {
            slot.replace(self.previous.take());
        });
    }
}

/// Admission and cache location are captured once, before the request's first
/// source read. Replacing Open drops the old connection before opening another.
pub(super) struct MediaRequest<'a> {
    ctx: &'a ReadContext,
    cache_dir: PathBuf,
    access: Arc<CatalogAccess>,
    admission: CatalogAdmission,
    catalog: CatalogState,
    io: Arc<crate::io_semaphore::GlobalIoSemaphore>,
    source: Box<dyn MediaSource>,
    started: Instant,
    count: usize,
    hits: usize,
    opens: usize,
    failed: usize,
}

pub(super) struct MediaValue {
    pub(super) media: InfoField<MediaTagsInfo>,
    pub(super) post: PostField,
    pub(super) dimensions: InfoField<Dimensions>,
}

impl MediaValue {
    fn unavailable(path: &Path, audio: bool) -> Self {
        Self {
            media: InfoField::Unavailable,
            post: if !audio && post_video(path) {
                PostField::Unavailable
            } else {
                PostField::NotApplicable
            },
            dimensions: if audio {
                InfoField::NotApplicable
            } else {
                InfoField::Unavailable
            },
        }
    }
}

impl<'a> MediaRequest<'a> {
    pub(super) fn item_budget(&self) -> Duration {
        item_read_budget(self.ctx.remaining())
    }
    pub(super) fn new(ctx: &'a ReadContext) -> Result<Self, AgentError> {
        let cache_dir = crate::catalog::default_cache_dir();
        let access = CatalogAccess::for_cache_dir(&cache_dir);
        let admission = access.admit();
        let settings = crate::settings_db::with_db_result(|db| db.load_into_settings())
            .map_err(|_| internal())?;
        Ok(Self {
            ctx,
            cache_dir,
            access,
            admission,
            catalog: CatalogState::Empty,
            io: crate::io_semaphore::GlobalIoSemaphore::process_shared(
                settings.indexer_speed_profile.io_permits(),
            ),
            source: Box::new(FileMediaSource),
            started: Instant::now(),
            count: 0,
            hits: 0,
            opens: 0,
            failed: 0,
        })
    }

    fn cache_error(&mut self, error: impl std::fmt::Display) {
        if self.access.is_admitted(self.admission) {
            // Paths and metadata values must not appear in agent diagnostics.
            log::warn!("agent_ipc: media cache operation failed: {error}");
            self.access
                .record_cache_error(format!("media cache: {error}"));
        }
        self.catalog = CatalogState::Disabled;
    }

    fn open_catalog(&mut self, path: &Path) {
        if !self.access.is_admitted(self.admission) {
            self.catalog = CatalogState::Disabled;
        }
        if matches!(self.catalog, CatalogState::Disabled) {
            return;
        }
        let Some(parent) = path.parent() else { return };
        if matches!(&self.catalog, CatalogState::Open(current, _) if current == parent) {
            return;
        }
        self.catalog = CatalogState::Empty;
        match CatalogDb::open_admitted(&self.cache_dir, parent, self.admission) {
            Ok(db) => {
                self.catalog = CatalogState::Open(parent.to_owned(), OpenCatalog::new(db));
            }
            Err(error) => self.cache_error(error),
        }
    }

    /// One item's budget includes the I/O permit, FFmpeg, XMP and final stat.
    pub(super) fn read(&mut self, path: &Path, audio: bool, budget: Duration) -> MediaValue {
        self.read_with_date_limit(path, audio, budget, 64)
    }

    pub(super) fn read_folder(
        &mut self,
        path: &Path,
        audio: bool,
        budget: Duration,
    ) -> FolderMediaField {
        folder_value(self.read_with_date_limit(path, audio, budget, 200))
    }

    fn read_with_date_limit(
        &mut self,
        path: &Path,
        audio: bool,
        budget: Duration,
        date_limit: usize,
    ) -> MediaValue {
        self.count += 1;
        let deadline = self.ctx.now() + budget;
        let unavailable = || MediaValue::unavailable(path, audio);
        if budget.is_zero() || self.ctx.cancel.load(Ordering::Acquire) {
            return unavailable();
        }
        let Some(identity) = crate::catalog::media_source_identity(path) else {
            self.failed += 1;
            return unavailable();
        };
        self.open_catalog(path);
        let cached = if let CatalogState::Open(_, db) = &self.catalog {
            db.get_media_tags(path, identity.0, identity.1, MEDIA_TAGS_EXTRACTOR_VERSION)
        } else {
            Ok(None)
        };
        let cached = match cached {
            Ok(value) => value,
            Err(error) => {
                self.cache_error(error);
                None
            }
        };
        let (result, from_cache) = if let Some(cached) = cached {
            if !cached.readable {
                (ProbeResult::Unreadable, true)
            } else {
                match cached
                    .payload
                    .and_then(|payload| serde_json::from_str(&payload).ok())
                {
                    Some(payload) => (ProbeResult::Read(payload, true), true),
                    None => {
                        self.cache_error("invalid media payload");
                        (self.probe(path, audio, deadline), false)
                    }
                }
            }
        } else {
            (self.probe(path, audio, deadline), false)
        };
        if from_cache {
            self.hits += 1;
        }
        #[cfg(test)]
        self.source.before_accept(path);
        // The entire source result has a single acceptance boundary. A failed
        // save (including retired admission) never decides response acceptance.
        let fresh = crate::catalog::media_source_identity(path) == Some(identity);
        let interrupted = self.ctx.cancel.load(Ordering::Acquire) || self.ctx.now() >= deadline;
        if !fresh || interrupted {
            self.failed += 1;
            return unavailable();
        }
        if !from_cache {
            self.save(path, identity, &result, deadline);
        }
        // A stat performed by a save can overlap an external edit. Reuse the
        // same whole-result decision even when the SQL save returned Ok(false).
        if crate::catalog::media_source_identity(path) != Some(identity)
            || self.ctx.cancel.load(Ordering::Acquire)
            || self.ctx.now() >= deadline
        {
            self.failed += 1;
            return unavailable();
        }
        match result {
            ProbeResult::Read(value, post_readable) => project_with_date_limit(
                value,
                path,
                audio,
                self.ctx.granted.0.gps,
                post_readable,
                date_limit,
            ),
            _ => {
                self.failed += 1;
                unavailable()
            }
        }
    }

    fn probe(&mut self, path: &Path, audio: bool, deadline: Instant) -> ProbeResult {
        let ctx = self.ctx;
        let Some(_permit) = self.io.acquire_cancellable_until(
            crate::io_semaphore::IoPriority::Normal,
            &ctx.cancel,
            || deadline.saturating_duration_since(ctx.now()),
        ) else {
            return ProbeResult::Interrupted;
        };
        self.opens += 1;
        self.source.probe(path, audio, &|| {
            ctx.cancel.load(Ordering::Acquire) || ctx.now() >= deadline
        })
    }

    fn save(&mut self, path: &Path, identity: (i64, i64), result: &ProbeResult, deadline: Instant) {
        let (cache, video) = match result {
            ProbeResult::Read(value, post_readable) => {
                let cache = if *post_readable {
                    match serde_json::to_string(value) {
                        Ok(payload) => Some(MediaTagsCache {
                            readable: true,
                            payload: Some(payload),
                        }),
                        Err(error) => {
                            self.cache_error(error);
                            return;
                        }
                    }
                } else {
                    None
                };
                (
                    cache,
                    VideoMeta::Read {
                        duration_secs: value.duration_secs,
                        dims: value.dims,
                        codec: value.codec.clone(),
                    },
                )
            }
            ProbeResult::Unreadable => (
                Some(MediaTagsCache {
                    readable: false,
                    payload: None,
                }),
                VideoMeta::Unreadable,
            ),
            ProbeResult::Interrupted => return,
        };
        let result = (|| {
            let CatalogState::Open(_, db) = &self.catalog else {
                return Ok(());
            };
            if let Some(cache) = cache {
                db.set_media_tags_with_cancel_check(
                    path,
                    identity.0,
                    identity.1,
                    MEDIA_TAGS_EXTRACTOR_VERSION,
                    &cache,
                    &|| self.ctx.cancel.load(Ordering::Acquire) || self.ctx.now() >= deadline,
                )?;
            }
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                if db.get_video_meta(name, identity.0, identity.1)?.is_none() {
                    db.set_video_meta_with_cancel_check(
                        path,
                        name,
                        identity.0,
                        identity.1,
                        &video,
                        &|| self.ctx.cancel.load(Ordering::Acquire) || self.ctx.now() >= deadline,
                    )?;
                }
            }
            Ok::<_, rusqlite::Error>(())
        })();
        if let Err(error) = result {
            self.cache_error(error);
        }
    }
}

impl Drop for MediaRequest<'_> {
    fn drop(&mut self) {
        crate::perf::event(
            "agent",
            "media_tags",
            None,
            0,
            &[
                ("count", self.count.into()),
                ("cache_hits", self.hits.into()),
                ("reads", self.opens.into()),
                ("failed", self.failed.into()),
                ("ms", (self.started.elapsed().as_secs_f64() * 1000.0).into()),
            ],
        );
    }
}

fn truncate(value: &mut String, max: usize) -> bool {
    if let Some((boundary, _)) = value.char_indices().nth(max) {
        value.truncate(boundary);
        true
    } else {
        false
    }
}

fn short(
    value: Option<String>,
    max: usize,
    field: &str,
    truncated: &mut Vec<String>,
) -> Option<String> {
    value.map(|mut value| {
        if truncate(&mut value, max) {
            truncated.push(field.to_owned());
        }
        value
    })
}

fn description(value: Option<String>) -> Option<TextValue> {
    value.map(|mut text| {
        let truncated = truncate(&mut text, DESCRIPTION_CHARS);
        TextValue { text, truncated }
    })
}

fn url(value: Option<String>) -> Option<String> {
    value.and_then(|value| crate::external_links::normalize_http_url(&value))
}

#[cfg(test)]
fn project(
    value: CachedMedia,
    path: &Path,
    audio: bool,
    gps: bool,
    post_readable: bool,
) -> MediaValue {
    project_with_date_limit(value, path, audio, gps, post_readable, 64)
}

fn project_with_date_limit(
    value: CachedMedia,
    path: &Path,
    audio: bool,
    gps: bool,
    post_readable: bool,
    date_limit: usize,
) -> MediaValue {
    let tags = value.tags;
    let mut truncated = Vec::new();
    let media = MediaTagsInfo {
        title: short(tags.title, 500, "title", &mut truncated),
        artist: short(tags.artist, 500, "artist", &mut truncated),
        album: short(tags.album, 500, "album", &mut truncated),
        genre: short(tags.genre, 500, "genre", &mut truncated),
        date: short(tags.date, date_limit, "date", &mut truncated),
        creation_time: short(tags.creation_time, 64, "creation_time", &mut truncated),
        original_url: url(tags.original_url),
        description: description(tags.description),
        chapters: tags
            .chapters
            .into_iter()
            .take(30)
            .map(|title| {
                let mut title = title.unwrap_or_default();
                if truncate(&mut title, 200) && !truncated.iter().any(|name| name == "chapters") {
                    truncated.push("chapters".into());
                }
                title
            })
            .collect(),
        chapter_count: tags.chapter_count as u64,
        duration_secs: value.duration_secs,
        width: if audio {
            None
        } else {
            value.dims.map(|dims| dims.0)
        },
        height: if audio {
            None
        } else {
            value.dims.map(|dims| dims.1)
        },
        codec: value.codec,
        gps: if gps {
            tags.gps.map(|gps| GpsInfo {
                latitude: gps.latitude,
                longitude: gps.longitude,
                altitude: gps.altitude,
            })
        } else {
            None
        },
        truncated_fields: truncated,
    };
    MediaValue {
        dimensions: if audio {
            InfoField::NotApplicable
        } else {
            value
                .dims
                .map_or(InfoField::Unavailable, |(width, height)| {
                    InfoField::Present(Dimensions {
                        width,
                        height,
                        unit: DimensionUnit::Pixels,
                    })
                })
        },
        media: InfoField::Present(media),
        post: if audio || !post_video(path) {
            PostField::NotApplicable
        } else if !post_readable {
            PostField::Unavailable
        } else {
            project_post(value.post)
        },
    }
}

pub(super) fn folder_value(value: MediaValue) -> FolderMediaField {
    let InfoField::Present(value) = value.media else {
        return FolderMediaField::Unavailable;
    };
    let mut truncated = value
        .truncated_fields
        .into_iter()
        .filter(|name| {
            ["title", "artist", "album", "date", "genre", "original_url"].contains(&name.as_str())
        })
        .collect::<Vec<_>>();
    let mut field = |value, name| {
        let mut added = Vec::new();
        let value = short(value, 200, name, &mut added);
        if !added.is_empty() && !truncated.iter().any(|field| field == name) {
            truncated.push(name.to_owned());
        }
        value
    };
    FolderMediaField::Present(FolderMediaInfo {
        title: field(value.title, "title"),
        artist: field(value.artist, "artist"),
        album: field(value.album, "album"),
        date: field(value.date, "date"),
        genre: field(value.genre, "genre"),
        original_url: field(value.original_url, "original_url"),
        duration_secs: value.duration_secs,
        width: value.width,
        height: value.height,
        truncated_fields: truncated,
    })
}

pub(super) fn project_post(value: Option<crate::xmp_reader::XmpTweetInfo>) -> PostField {
    let Some(value) = value.filter(|value| value.is_populated()) else {
        return PostField::None;
    };
    let mut truncated = Vec::new();
    PostField::Present(PostInfo {
        post_url: url(value.tweet_url),
        author_name: short(
            value.author_display_name.or(value.creator),
            200,
            "author_name",
            &mut truncated,
        ),
        author_handle: short(
            value.author_screen_name,
            200,
            "author_handle",
            &mut truncated,
        ),
        author_url: url(value.author_url),
        posted_at: short(value.posted_at, 200, "posted_at", &mut truncated),
        saved_from: short(value.source, 200, "saved_from", &mut truncated),
        discovered_at: short(value.discovered_at, 200, "discovered_at", &mut truncated),
        thread_part: value.thread_part,
        media_index: value.media_index,
        media_count: value.media_count,
        text: description(value.description),
        quoted_by_url: url(value.quoted_by_url),
        quoted_by_handle: short(
            value.quoted_by_screen_name,
            200,
            "quoted_by_handle",
            &mut truncated,
        ),
        truncated_fields: truncated,
    })
}

pub(super) fn image_post(path: &Path, cancel: &AtomicBool) -> PostField {
    match crate::xmp_reader::read_tweet_info_for_agent(path, &|| cancel.load(Ordering::Acquire)) {
        Ok(value) => project_post(value),
        Err(_) => PostField::Unavailable,
    }
}

pub(super) fn bytes_post(bytes: &[u8], cancel: &AtomicBool) -> PostField {
    match crate::xmp_reader::read_tweet_info_from_bytes_for_agent(bytes, &|| {
        cancel.load(Ordering::Acquire)
    }) {
        Ok(value) => project_post(value),
        Err(_) => PostField::Unavailable,
    }
}

pub(super) fn sidecar(path: &Path, permission: bool, cancel: &AtomicBool) -> SidecarField {
    // Keep the permission boundary before detection, not just projection.
    if !permission {
        return SidecarField::NotPermitted;
    }
    match crate::external_metadata::read_for_agent(path, &|| cancel.load(Ordering::Acquire)) {
        Ok(Some(value)) => project_sidecar(value.file, value.content),
        Ok(None) => SidecarField::None,
        Err(_) => SidecarField::Unavailable,
    }
}

fn project_sidecar(
    file: String,
    content: crate::external_metadata::SidecarDisplay,
) -> SidecarField {
    let mut info = SidecarInfo {
        file,
        text: None,
        entries: Vec::new(),
        entries_truncated: false,
    };
    match content {
        crate::external_metadata::SidecarDisplay::Text(value) => {
            info.text = description(Some(value))
        }
        crate::external_metadata::SidecarDisplay::Json(value) => {
            flatten(&value, String::new(), &mut info)
        }
    }
    SidecarField::Present(info)
}

fn flatten(value: &serde_json::Value, mut key: String, info: &mut SidecarInfo) {
    // Once a prefix reaches the output bound, descendants cannot change it.
    // Keep traversal paths bounded as well as their final serialized keys.
    truncate(&mut key, 200);
    match value {
        serde_json::Value::Object(values) => {
            for (name, value) in values {
                let name = name.chars().take(200).collect::<String>();
                flatten(
                    value,
                    if key.is_empty() {
                        name
                    } else {
                        format!("{key}.{name}")
                    },
                    info,
                );
                if info.entries_truncated {
                    break;
                }
            }
        }
        serde_json::Value::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                flatten(value, format!("{key}[{index}]"), info);
                if info.entries_truncated {
                    break;
                }
            }
        }
        serde_json::Value::Null => {}
        serde_json::Value::String(value) if value.is_empty() => {}
        value => {
            if info.entries.len() == 100 {
                info.entries_truncated = true;
                return;
            }
            let (text, truncated) = if let Some(value) = value.as_str() {
                (
                    value.chars().take(500).collect(),
                    value.chars().nth(500).is_some(),
                )
            } else {
                let mut text = value.to_string();
                let truncated = truncate(&mut text, 500);
                (text, truncated)
            };
            info.entries.push(SidecarEntry {
                key,
                value: TextValue { text, truncated },
            });
        }
    }
}

#[cfg(test)]
#[path = "media_tags_tests.rs"]
mod tests;
