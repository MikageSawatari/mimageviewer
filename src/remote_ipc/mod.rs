mod ai_job;
mod archive_job;
mod collections;
mod container;
mod heavy_queue;
mod live_favorites;
mod long_job;
mod page_jobs;
mod path_guard;
mod persistent_collections;
mod raw_flights;
mod raw_prefetch;
mod read_only_db;
mod service;
mod thumbnail;
mod video_jump;
mod video_stream;

pub(crate) use container::file_image_dims_cancellable;

#[cfg(windows)]
mod pipe;
#[cfg(windows)]
pub(crate) use pipe::current_user_pipe_security;
pub(crate) mod session;
pub(crate) use live_favorites::RemoteSettingsReaderControl;
pub(crate) use service::{RemoteServiceControl, RemoteServiceManager, RemoteServiceStatus};

/// One settings reader/control for both read lanes. Restoring settings pauses exactly
/// this LiveFavorites connection; borrowing it never opens a second persistent reader.
pub(crate) struct SharedReaders {
    favorites: std::sync::Arc<live_favorites::LiveFavorites>,
    auto_tag_context: std::sync::Arc<
        std::sync::RwLock<Option<std::sync::Arc<crate::auto_tags::AutoTagReadContext>>>,
    >,
    collections: std::sync::Arc<collections::CollectionEngine>,
    pub(crate) fts: std::sync::RwLock<Option<std::sync::Arc<crate::fts_index::FtsIndex>>>,
    book_composition: std::sync::RwLock<Option<crate::book_composition::BookCompositionService>>,
    collection_store: std::sync::RwLock<Option<crate::collection_store::CollectionStoreClient>>,
    folder_order: std::sync::RwLock<Option<crate::folder_order::FolderOrderHandle>>,
}

impl SharedReaders {
    pub(crate) fn open(
        settings: &crate::settings::Settings,
    ) -> Result<std::sync::Arc<Self>, String> {
        let favorites = live_favorites::LiveFavorites::live(settings.favorites.clone())?;
        let auto_tag_context = std::sync::Arc::new(std::sync::RwLock::new(None));
        let mut collections = collections::CollectionEngine::new_with_live_favorites(
            settings.clone(),
            std::sync::Arc::clone(&favorites),
        );
        collections.auto_tag_context = std::sync::Arc::clone(&auto_tag_context);
        Ok(std::sync::Arc::new(Self {
            collections: std::sync::Arc::new(collections),
            auto_tag_context,
            favorites,
            fts: std::sync::RwLock::new(None),
            book_composition: std::sync::RwLock::new(None),
            collection_store: std::sync::RwLock::new(None),
            folder_order: std::sync::RwLock::new(None),
        }))
    }

    /// Publish App's immutable dictionary/policy snapshot to both reader lanes.
    pub(crate) fn install_auto_tag_context(
        &self,
        context: Option<std::sync::Arc<crate::auto_tags::AutoTagReadContext>>,
    ) {
        *self.auto_tag_context.write().unwrap() = context;
    }

    pub(crate) fn auto_tag_context(
        &self,
    ) -> Option<std::sync::Arc<crate::auto_tags::AutoTagReadContext>> {
        self.auto_tag_context.read().unwrap().clone()
    }

    pub(crate) fn settings_reader_control(&self) -> RemoteSettingsReaderControl {
        self.favorites.control()
    }

    pub(crate) fn install_collection_store(
        &self,
        client: crate::collection_store::CollectionStoreClient,
    ) {
        *self.collection_store.write().unwrap() = Some(client);
    }

    pub(crate) fn collection_store(
        &self,
    ) -> Option<crate::collection_store::CollectionStoreClient> {
        self.collection_store.read().unwrap().clone()
    }

    pub(crate) fn install_book_composition(
        &self,
        service: crate::book_composition::BookCompositionService,
    ) {
        *self.book_composition.write().unwrap() = Some(service);
    }

    pub(crate) fn book_composition(
        &self,
    ) -> Option<crate::book_composition::BookCompositionService> {
        self.book_composition.read().unwrap().clone()
    }

    pub(crate) fn install_folder_order(&self, handle: crate::folder_order::FolderOrderHandle) {
        *self.folder_order.write().unwrap() = Some(handle);
    }

    pub(crate) fn folder_order(&self) -> Option<crate::folder_order::FolderOrderHandle> {
        self.folder_order.read().unwrap().clone()
    }

    pub(crate) fn favorites(
        &self,
    ) -> Result<
        std::sync::Arc<Vec<crate::settings::FavoriteEntry>>,
        mimageviewer_agent_ipc::AgentError,
    > {
        self.favorites.current().map_err(|error| {
            mimageviewer_agent_ipc::AgentError::new(
                if error.is_busy() {
                    mimageviewer_agent_ipc::ErrorCode::Busy
                } else {
                    mimageviewer_agent_ipc::ErrorCode::Internal
                },
                "閲覧起点を読み込めませんでした",
            )
        })
    }

    pub(crate) fn agent_tags(
        &self,
        choice: mimageviewer_agent_ipc::TagChoice,
        permissions: mimageviewer_agent_ipc::PermissionSnapshot,
    ) -> Result<Vec<mimageviewer_agent_ipc::Tag>, mimageviewer_agent_ipc::AgentError> {
        self.collections.agent_tags(choice, permissions)
    }

    pub(crate) fn agent_tag_items(
        &self,
        tag: &str,
        kind: Option<mimageviewer_agent_ipc::ItemKind>,
        wanted: usize,
        cancel: &std::sync::atomic::AtomicBool,
        permissions: mimageviewer_agent_ipc::PermissionSnapshot,
    ) -> Result<(Vec<mimageviewer_agent_ipc::Item>, bool), mimageviewer_agent_ipc::AgentError> {
        self.collections
            .agent_tag_items(tag, kind, wanted, cancel, permissions)
    }
}

#[cfg(test)]
mod auto_tag_context_tests {
    use super::*;
    use std::sync::{Arc, RwLock};

    #[test]
    fn shared_auto_tag_context_replacement_reaches_both_reader_lanes() {
        let settings = crate::settings::Settings::default();
        let favorites = live_favorites::LiveFavorites::snapshot(Vec::new());
        let engine =
            collections::CollectionEngine::new_with_favorites(settings, Arc::clone(&favorites));
        let context = Arc::clone(&engine.auto_tag_context);
        let readers = SharedReaders {
            favorites,
            collections: Arc::new(engine),
            auto_tag_context: context,
            fts: RwLock::new(None),
            book_composition: RwLock::new(None),
            collection_store: RwLock::new(None),
            folder_order: RwLock::new(None),
        };
        assert!(readers.auto_tag_context().is_none());
        for version in [1, 2] {
            let snapshot = Arc::new(crate::auto_tags::AutoTagReadContext::new(
                crate::auto_tags::AutoTagReadPolicy {
                    settings_version: version,
                    ..Default::default()
                },
                Arc::new(crate::tag_dictionary::TagDictionary::bundled(version)),
            ));
            readers.install_auto_tag_context(Some(Arc::clone(&snapshot)));
            let agent = readers.auto_tag_context().unwrap();
            let remote = readers
                .collections
                .auto_tag_context
                .read()
                .unwrap()
                .clone()
                .unwrap();
            assert!(Arc::ptr_eq(&agent, &snapshot));
            assert!(Arc::ptr_eq(&remote, &snapshot));
            assert_eq!(agent.for_mcp(false).policy.ai_visible, Some(false));
            assert_eq!(remote.policy.ai_visible, None);
        }
        readers.install_auto_tag_context(None);
        assert!(readers.auto_tag_context().is_none());
        assert!(
            readers
                .collections
                .auto_tag_context
                .read()
                .unwrap()
                .is_none()
        );
    }
}

#[cfg(test)]
pub(crate) use container::resolve_remote_effective_params_for_test;
pub(crate) mod ui;

pub(super) const BOOK_SORT_LOCK_REASON: &str =
    "本として表示中は名前順固定です（一覧の並べ替えは使えません）。";
pub(super) const FIXED_LIST_SORT_LOCK_REASON: &str = "この一覧では並び順が固定されています。";
pub(super) const MANUAL_FOLDER_SORT_LOCK_REASON: &str =
    "このフォルダは手動順です。並び順の変更は PC 側で行ってください。";
/// Dynamic JSON budget for container and collection entry lists.
///
/// The IPC reader accepts 64 MiB response frames. Capping the repeated list data at
/// 40 MiB leaves 24 MiB for the response envelope, fixed payload fields, and future
/// protocol additions without making ordinary 100,000-entry lists hit the wire limit.
pub(super) const REMOTE_LIST_RESPONSE_BUDGET_BYTES: usize = 40 * 1024 * 1024;
const MAX_REMOTE_AGGREGATE_SIDECAR_PARENT_SCANS: usize = 64;

pub(super) fn serialized_json_len<T: serde::Serialize>(value: &T) -> usize {
    struct ByteCounter(usize);

    impl std::io::Write for ByteCounter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut counter = ByteCounter(0);
    serde_json::to_writer(&mut counter, value)
        .expect("remote IPC response values must serialize to JSON");
    counter.0
}

pub(super) fn response_entry_limit(
    configured_limit: usize,
    returned: usize,
    truncated: bool,
) -> usize {
    if truncated {
        returned
    } else {
        configured_limit
    }
}

/// Remote grid thumbnail provenance shared by physical folders and aggregate lists.
///
/// Sidecar discovery remains owned by `folder_scan::filter_video_image_duplicates`.
/// Aggregate lists group videos and audio by physical parent and feed one scan per parent
/// into that existing rule; they never remove entries from the aggregate result set.
#[derive(Default)]
pub(super) struct RemoteThumbnailSources {
    video_sidecars: std::collections::HashMap<String, std::path::PathBuf>,
}

impl RemoteThumbnailSources {
    pub(super) fn from_pairs(pairs: &[(std::path::PathBuf, std::path::PathBuf)]) -> Self {
        let mut video_sidecars = std::collections::HashMap::new();
        for (video, image) in pairs {
            video_sidecars.insert(crate::path_key::normalize_keep_drive(video), image.clone());
        }
        Self { video_sidecars }
    }

    pub(super) fn for_remote_entries(
        settings: &crate::settings::Settings,
        entries: &[mimageviewer_ipc::RemoteEntry],
    ) -> Self {
        Self::for_paths_while(
            settings,
            &entries
                .iter()
                .map(|entry| (std::path::PathBuf::from(&entry.path), entry.kind))
                .collect::<Vec<_>>(),
            || true,
        )
        .expect("unconditional remote sidecar discovery cannot be cancelled")
    }

    /// Both listing producers use the canonical core discovery. No endpoint rescans.
    pub(super) fn for_paths_while(
        settings: &crate::settings::Settings,
        paths: &[(std::path::PathBuf, mimageviewer_ipc::RemoteEntryKind)],
        keep_running: impl FnMut() -> bool,
    ) -> Option<Self> {
        if !settings.skip_image_if_video_exists || !settings.video_thumb_use_sidecar_image {
            return Some(Self::default());
        }
        let media = paths
            .iter()
            .filter(|(_, kind)| {
                matches!(
                    kind,
                    mimageviewer_ipc::RemoteEntryKind::Video
                        | mimageviewer_ipc::RemoteEntryKind::Audio
                )
            })
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        let discovered = crate::app::folder_scan::discover_aggregate_video_sidecars_while(
            settings,
            &media,
            MAX_REMOTE_AGGREGATE_SIDECAR_PARENT_SCANS,
            keep_running,
        )?;
        for (parent, error) in &discovered.scan_errors {
            crate::logger::log(format!(
                "remote_ipc: aggregate sidecar scan failed parent={} error={error}",
                parent.display()
            ));
        }
        if discovered.skipped_parents > 0 {
            crate::logger::log(format!(
                "remote_ipc: aggregate sidecar parent scan capped limit={} scanned={} skipped_parents={}",
                MAX_REMOTE_AGGREGATE_SIDECAR_PARENT_SCANS,
                discovered.scanned_parents,
                discovered.skipped_parents
            ));
        }
        Some(Self {
            video_sidecars: discovered.by_video_path,
        })
    }

    pub(super) fn source_address(
        &self,
        path: &std::path::Path,
        kind: mimageviewer_ipc::RemoteEntryKind,
    ) -> Option<mimageviewer_ipc::RemoteAddress> {
        if !matches!(
            kind,
            mimageviewer_ipc::RemoteEntryKind::Video | mimageviewer_ipc::RemoteEntryKind::Audio
        ) {
            return None;
        }
        let source = self
            .video_sidecars
            .get(&crate::path_key::normalize_keep_drive(path))?;
        let logical = path_guard::resolve_existing(source.to_string_lossy().as_ref())
            .map(|resolved| resolved.logical)
            .unwrap_or_else(|_| source.clone());
        Some(mimageviewer_ipc::RemoteAddress::file(
            logical.to_string_lossy().into_owned(),
        ))
    }

    pub(super) fn populate_remote_entries(&self, entries: &mut [mimageviewer_ipc::RemoteEntry]) {
        for entry in entries {
            entry.thumbnail_address =
                self.source_address(std::path::Path::new(&entry.path), entry.kind);
        }
    }
}

#[cfg(test)]
mod remote_thumbnail_source_tests {
    use super::*;

    fn entry(path: &std::path::Path) -> mimageviewer_ipc::RemoteEntry {
        mimageviewer_ipc::RemoteEntry {
            path: path.to_string_lossy().into_owned(),
            thumbnail_address: None,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            kind: mimageviewer_ipc::RemoteEntryKind::Video,
            detail: None,
            progress_current: None,
            progress_total: None,
            rating: None,
        }
    }

    fn create_video_and_sidecar(root: &std::path::Path, index: usize) -> std::path::PathBuf {
        let parent = root.join(format!("parent-{index:03}"));
        std::fs::create_dir(&parent).unwrap();
        let video = parent.join("clip.mp4");
        std::fs::write(&video, b"video").unwrap();
        std::fs::write(parent.join("clip.jpg"), b"sidecar").unwrap();
        video
    }

    #[test]
    fn aggregate_audio_sidecars_use_shared_discovery_and_cancellation() {
        let temp = tempfile::tempdir().unwrap();
        let audio = temp.path().join("song.flac");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(temp.path().join("song.jpg"), b"image").unwrap();
        let mut entry = entry(&audio);
        entry.kind = mimageviewer_ipc::RemoteEntryKind::Audio;
        let settings = crate::settings::Settings::default();
        let sources = RemoteThumbnailSources::for_remote_entries(&settings, &[entry]);
        assert!(
            sources
                .source_address(&audio, mimageviewer_ipc::RemoteEntryKind::Audio)
                .is_some()
        );
        assert!(
            RemoteThumbnailSources::for_paths_while(
                &settings,
                &[(audio, mimageviewer_ipc::RemoteEntryKind::Audio)],
                || false
            )
            .is_none()
        );
    }

    #[test]
    fn aggregate_sidecar_scan_covers_every_parent_below_the_limit() {
        let temp = tempfile::tempdir().unwrap();
        let videos = (0..3)
            .map(|index| create_video_and_sidecar(temp.path(), index))
            .collect::<Vec<_>>();
        let entries = videos.iter().map(|path| entry(path)).collect::<Vec<_>>();

        let sources = RemoteThumbnailSources::for_remote_entries(
            &crate::settings::Settings::default(),
            &entries,
        );

        for video in videos {
            assert!(
                sources
                    .source_address(&video, mimageviewer_ipc::RemoteEntryKind::Video)
                    .is_some()
            );
        }
    }

    #[test]
    fn aggregate_sidecar_scan_caps_parents_and_leaves_the_rest_for_shell() {
        let temp = tempfile::tempdir().unwrap();
        let videos = (0..=MAX_REMOTE_AGGREGATE_SIDECAR_PARENT_SCANS)
            .map(|index| create_video_and_sidecar(temp.path(), index))
            .collect::<Vec<_>>();
        let entries = videos.iter().map(|path| entry(path)).collect::<Vec<_>>();

        let sources = RemoteThumbnailSources::for_remote_entries(
            &crate::settings::Settings::default(),
            &entries,
        );

        for video in videos
            .iter()
            .take(MAX_REMOTE_AGGREGATE_SIDECAR_PARENT_SCANS)
        {
            assert!(
                sources
                    .source_address(video, mimageviewer_ipc::RemoteEntryKind::Video)
                    .is_some()
            );
        }
        assert!(
            sources
                .source_address(
                    &videos[MAX_REMOTE_AGGREGATE_SIDECAR_PARENT_SCANS],
                    mimageviewer_ipc::RemoteEntryKind::Video,
                )
                .is_none()
        );
    }
}

pub(super) fn sort_order_wire_value(order: crate::settings::SortOrder) -> String {
    serde_json::to_value(order)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .expect("SortOrder serializes as a string")
}

pub(super) fn parse_sort_order_wire(
    value: &str,
) -> Result<crate::settings::SortOrder, &'static str> {
    let order: crate::settings::SortOrder =
        serde_json::from_value(serde_json::Value::String(value.to_owned()))
            .map_err(|_| "並び順が正しくありません")?;
    if let Some(metric) = order.lazy_metric() {
        return Err(match metric {
            crate::settings::LazyMetric::Duration => "Remoteでは長さ順を使えません",
            crate::settings::LazyMetric::PageCount => "Remoteではページ数順を使えません",
        });
    }
    Ok(order)
}

pub(super) fn remote_sort_order(order: crate::settings::SortOrder) -> crate::settings::SortOrder {
    crate::app::listing_sort::without_lazy_metric_order(order)
}

pub(super) fn remote_grid_sort_state(
    selected: crate::settings::SortOrder,
    locked_reason: Option<&str>,
) -> mimageviewer_ipc::RemoteGridSortState {
    mimageviewer_ipc::RemoteGridSortState {
        selected: sort_order_wire_value(remote_sort_order(selected)),
        options: crate::settings::SortOrder::all()
            .iter()
            .copied()
            .filter(|order| order.lazy_metric().is_none())
            .map(|order| mimageviewer_ipc::RemoteGridSortOption {
                value: sort_order_wire_value(order),
                label: if order == crate::settings::SortOrder::Shuffle {
                    "シャッフル"
                } else {
                    order.label()
                }
                .to_owned(),
                short_label: order.short_label().to_owned(),
            })
            .collect(),
        locked_reason: locked_reason.map(str::to_owned),
    }
}

pub(super) fn remote_manual_folder_sort_state() -> mimageviewer_ipc::RemoteGridSortState {
    mimageviewer_ipc::RemoteGridSortState {
        selected: "manual".to_owned(),
        options: vec![mimageviewer_ipc::RemoteGridSortOption {
            value: "manual".to_owned(),
            label: "手動順".to_owned(),
            short_label: "手動順".to_owned(),
        }],
        locked_reason: Some(MANUAL_FOLDER_SORT_LOCK_REASON.to_owned()),
    }
}

pub(super) fn post_filter_wire_value(filter: crate::adjustment::PostFilter) -> String {
    serde_json::to_value(filter)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .expect("PostFilter serializes as a string")
}

pub(super) fn parse_post_filter_wire(
    value: &str,
) -> Result<crate::adjustment::PostFilter, &'static str> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|_| "ポストフィルタの選択値が不正です")
}

pub(super) fn remote_post_filter_state(
    selected: crate::adjustment::PostFilter,
) -> mimageviewer_ipc::RemotePostFilterState {
    mimageviewer_ipc::RemotePostFilterState {
        selected: post_filter_wire_value(selected),
        groups: crate::adjustment::POST_FILTER_GROUPS
            .iter()
            .map(|group| mimageviewer_ipc::RemotePostFilterGroup {
                label: group.label.to_owned(),
                options: group
                    .filters
                    .iter()
                    .copied()
                    .map(|filter| mimageviewer_ipc::RemotePostFilterOption {
                        value: post_filter_wire_value(filter),
                        label: filter.display_label().to_owned(),
                        rewrites_pixels: filter.rewrites_pixels(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub(super) fn normalize_remote_view_trim_state(
    value: &serde_json::Value,
) -> Result<crate::view_trim::ViewTrimBookState, &'static str> {
    #[derive(serde::Deserialize)]
    struct WireState {
        preference: crate::view_trim::ViewTrimBookPreference,
        book_settings: crate::view_trim::ViewTrimBookSettings,
    }
    // effective_apply_mode is a server-owned readout, never an input to resolution.
    let state: WireState =
        serde_json::from_value(value.clone()).map_err(|_| "表示トリム設定が正しくありません")?;
    let state = crate::view_trim::ViewTrimBookState {
        preference: state.preference,
        book_settings: state.book_settings.clamped(),
    };
    Ok(state)
}

pub(super) fn remote_view_trim_wire_state(
    state: crate::view_trim::ViewTrimBookState,
    global_auto_enabled: bool,
    legacy_auto: bool,
) -> serde_json::Value {
    serde_json::json!({
        "preference": state.preference,
        "effective_apply_mode": crate::view_trim::resolve_view_trim_apply_mode(
            state.preference, global_auto_enabled, legacy_auto, None),
        "book_settings": state.book_settings.clamped(),
    })
}

pub(super) enum RemoteSortSettingsSource {
    Live,
    #[cfg(test)]
    Snapshot(crate::settings::SortOrder),
}

impl RemoteSortSettingsSource {
    pub(super) fn load(
        &self,
    ) -> Result<crate::settings::SortOrder, crate::settings_db::SettingsDbError> {
        let order = match self {
            Self::Live => crate::settings_db::with_db_result(|db| db.load_sort_order()),
            #[cfg(test)]
            Self::Snapshot(order) => Ok(*order),
        }?;
        Ok(remote_sort_order(order))
    }
}

pub(crate) fn remote_adjustment_values(
    params: &crate::adjustment::AdjustParams,
) -> mimageviewer_ipc::RemoteAdjustmentValues {
    mimageviewer_ipc::RemoteAdjustmentValues {
        brightness: params.brightness,
        contrast: params.contrast,
        gamma: params.gamma,
        saturation: params.saturation,
        temperature: params.temperature,
        black_point: params.black_point,
        white_point: params.white_point,
        midtone: params.midtone,
        auto_mode: params.auto_mode.map(|mode| match mode {
            crate::adjustment::AutoMode::Auto => mimageviewer_ipc::RemoteAutoMode::Auto,
            crate::adjustment::AutoMode::MangaCleanup => {
                mimageviewer_ipc::RemoteAutoMode::MangaCleanup
            }
        }),
        colorize: remote_colorize_params(&params.colorize),
        post_filter: Some(post_filter_wire_value(params.post_filter)),
        ai: Some(mimageviewer_ipc::RemoteAiAdjustmentValues {
            upscale_model: params.upscale_model.clone(),
            denoise_model: params.denoise_model.clone(),
        }),
    }
}

pub(crate) fn remote_colorize_params(
    params: &crate::colorize::ColorizeParams,
) -> mimageviewer_ipc::RemoteColorizeParams {
    mimageviewer_ipc::RemoteColorizeParams {
        mode: match params.mode {
            crate::colorize::ColorizeMode::Disabled => {
                mimageviewer_ipc::RemoteColorizeMode::Disabled
            }
            crate::colorize::ColorizeMode::MonochromeOnly => {
                mimageviewer_ipc::RemoteColorizeMode::MonochromeOnly
            }
            crate::colorize::ColorizeMode::AllImages => {
                mimageviewer_ipc::RemoteColorizeMode::AllImages
            }
        },
        mono_tolerance: params.mono_tolerance,
        palette: match params.palette {
            crate::colorize::ColorizePalette::Legacy4Color => {
                mimageviewer_ipc::RemoteColorizePalette::Legacy4Color
            }
            crate::colorize::ColorizePalette::LegacySkin => {
                mimageviewer_ipc::RemoteColorizePalette::LegacySkin
            }
            crate::colorize::ColorizePalette::Custom => {
                mimageviewer_ipc::RemoteColorizePalette::Custom
            }
        },
        control_points: params
            .control_points
            .iter()
            .map(|point| mimageviewer_ipc::RemoteColorizeControlPoint {
                color: point.color,
                strength: point.strength,
            })
            .collect(),
        luminance_weight: params.luminance_weight,
        density_normalization_strength: params.density_normalization_strength,
        tone_method: match params.tone_method {
            crate::colorize::ToneDensityMethod::Off => {
                mimageviewer_ipc::RemoteToneDensityMethod::Off
            }
            crate::colorize::ToneDensityMethod::Fast => {
                mimageviewer_ipc::RemoteToneDensityMethod::Fast
            }
            crate::colorize::ToneDensityMethod::LocalMean => {
                mimageviewer_ipc::RemoteToneDensityMethod::LocalMean
            }
            crate::colorize::ToneDensityMethod::Gaussian => {
                mimageviewer_ipc::RemoteToneDensityMethod::Gaussian
            }
        },
        tone_radius: params.tone_radius,
        tone_strength: params.tone_strength,
    }
}

/// Tests without an App bridge intentionally cannot select a slot.
#[cfg(test)]
fn apply_remote_adjustment_values_without_slots_for_test(
    params: crate::adjustment::AdjustParams,
    values: &mimageviewer_ipc::RemoteAdjustmentValues,
) -> Result<crate::adjustment::AdjustParams, &'static str> {
    apply_remote_adjustment_values_with_selection(params, values, None, None)
}

/// 非公開の AI / filter 値を保った完全パラメータへ、remote 編集値を重ねる。
pub(crate) fn apply_remote_adjustment_values_with_selection(
    mut params: crate::adjustment::AdjustParams,
    values: &mimageviewer_ipc::RemoteAdjustmentValues,
    // A bridge-less/headless caller can edit ordinary values, but cannot select
    // slots. Never synthesize an owner that hides the App's definitions.
    selection: Option<&crate::ai::upscale_slots::UpscaleSelectionAdmission>,
    mode: Option<crate::settings::AiFeatureMode>,
) -> Result<crate::adjustment::AdjustParams, &'static str> {
    let finite = [
        values.brightness,
        values.contrast,
        values.gamma,
        values.saturation,
        values.temperature,
        values.midtone,
    ]
    .into_iter()
    .all(f32::is_finite);
    if !finite
        || !(-100.0..=100.0).contains(&values.brightness)
        || !(-100.0..=100.0).contains(&values.contrast)
        || !(0.2..=5.0).contains(&values.gamma)
        || !(-100.0..=100.0).contains(&values.saturation)
        || !(-100.0..=100.0).contains(&values.temperature)
        || !(0.1..=10.0).contains(&values.midtone)
        || values.black_point > 254
        || values.white_point < 1
    {
        return Err("画像補正値が範囲外です");
    }
    let colorize = &values.colorize;
    if !(1..=64).contains(&colorize.mono_tolerance)
        || colorize.luminance_weight > 100
        || colorize.density_normalization_strength > 100
        || !colorize.tone_radius.is_finite()
        || !(0.1..=4.0).contains(&colorize.tone_radius)
        || colorize.tone_strength > 100
        || !(2..=10).contains(&colorize.control_points.len())
        || colorize
            .control_points
            .iter()
            .any(|point| !point.strength.is_finite() || !(0.0..=10.0).contains(&point.strength))
    {
        return Err("カラー化設定が範囲外です");
    }
    params.brightness = values.brightness;
    params.contrast = values.contrast;
    params.gamma = values.gamma;
    params.saturation = values.saturation;
    params.temperature = values.temperature;
    params.black_point = values.black_point;
    params.white_point = values.white_point;
    params.midtone = values.midtone;
    params.auto_mode = values.auto_mode.map(|mode| match mode {
        mimageviewer_ipc::RemoteAutoMode::Auto => crate::adjustment::AutoMode::Auto,
        mimageviewer_ipc::RemoteAutoMode::MangaCleanup => crate::adjustment::AutoMode::MangaCleanup,
    });
    params.colorize = crate::colorize::ColorizeParams {
        // The remote protocol edits LUT controls only. Preserve local AI choices.
        method: params.colorize.method,
        ai_mix: params.colorize.ai_mix,
        ai_tags: params.colorize.ai_tags,
        mode: match colorize.mode {
            mimageviewer_ipc::RemoteColorizeMode::Disabled => {
                crate::colorize::ColorizeMode::Disabled
            }
            mimageviewer_ipc::RemoteColorizeMode::MonochromeOnly => {
                crate::colorize::ColorizeMode::MonochromeOnly
            }
            mimageviewer_ipc::RemoteColorizeMode::AllImages => {
                crate::colorize::ColorizeMode::AllImages
            }
        },
        mono_tolerance: colorize.mono_tolerance,
        palette: match colorize.palette {
            mimageviewer_ipc::RemoteColorizePalette::Legacy4Color => {
                crate::colorize::ColorizePalette::Legacy4Color
            }
            mimageviewer_ipc::RemoteColorizePalette::LegacySkin => {
                crate::colorize::ColorizePalette::LegacySkin
            }
            mimageviewer_ipc::RemoteColorizePalette::Custom => {
                crate::colorize::ColorizePalette::Custom
            }
        },
        control_points: colorize
            .control_points
            .iter()
            .map(|point| crate::colorize::ColorizeControlPoint {
                color: point.color,
                strength: point.strength,
            })
            .collect(),
        luminance_weight: colorize.luminance_weight,
        density_normalization_strength: colorize.density_normalization_strength,
        tone_method: match colorize.tone_method {
            mimageviewer_ipc::RemoteToneDensityMethod::Off => {
                crate::colorize::ToneDensityMethod::Off
            }
            mimageviewer_ipc::RemoteToneDensityMethod::Fast => {
                crate::colorize::ToneDensityMethod::Fast
            }
            mimageviewer_ipc::RemoteToneDensityMethod::LocalMean => {
                crate::colorize::ToneDensityMethod::LocalMean
            }
            mimageviewer_ipc::RemoteToneDensityMethod::Gaussian => {
                crate::colorize::ToneDensityMethod::Gaussian
            }
        },
        tone_radius: colorize.tone_radius,
        tone_strength: colorize.tone_strength,
    };
    if let Some(value) = values.post_filter.as_deref() {
        params.post_filter = parse_post_filter_wire(value)?;
    }
    if let Some(ai) = values.ai.as_ref() {
        if matches!(
            crate::ai::upscale_selection::UpscaleRequest::from_saved(ai.upscale_model.as_deref()),
            crate::ai::upscale_selection::UpscaleRequest::Model(
                crate::ai::model_catalog::UpscaleModelRef::User(_)
            )
        ) && mode != Some(crate::settings::AiFeatureMode::HighQuality)
        {
            return Err("持ち込みのモデルは高画質モードで使えます");
        }
        if let Some(key) = ai.upscale_model.as_deref()
            && key != "auto"
            && !match crate::ai::upscale_selection::UpscaleRequest::from_saved(Some(key)) {
                request @ (crate::ai::upscale_selection::UpscaleRequest::SelectSlot(_)
                | crate::ai::upscale_selection::UpscaleRequest::Model(
                    crate::ai::model_catalog::UpscaleModelRef::User(_),
                )) => selection
                    .and_then(|selection| selection.try_admit(request, None))
                    .is_some_and(|admitted| {
                        admitted
                            .snapshot
                            .as_ref()
                            .is_some_and(|snapshot| snapshot.selectable(&admitted.request))
                    }),
                _ => crate::ai::model_catalog::builtin_from_id(key).is_some_and(|entry| {
                    entry.purpose == crate::ai::model_catalog::ModelPurpose::Upscale
                }),
            }
        {
            return Err("AI アップスケールの選択値が不正です");
        }
        if let Some(key) = ai.denoise_model.as_deref()
            && !crate::ai::model_catalog::builtin_from_id(key).is_some_and(|entry| {
                entry.purpose == crate::ai::model_catalog::ModelPurpose::Denoise
            })
        {
            return Err("AI デノイズの選択値が不正です");
        }
        params.upscale_model = ai.upscale_model.clone();
        params.denoise_model = ai.denoise_model.clone();
    }
    Ok(params)
}

#[cfg(test)]
mod adjustment_value_tests {
    use super::*;

    #[test]
    fn ai_colorize_remote_overlay_preserves_saved_method_mix_and_tags() {
        for method in [
            crate::colorize::ColorizeMethod::Ai,
            crate::colorize::ColorizeMethod::Unknown,
        ] {
            let mut base = crate::adjustment::AdjustParams::default();
            base.colorize.method = method;
            base.colorize.ai_mix = 37;
            base.colorize.ai_tags = crate::ai::sana_colorize::tags::AiColorizeTags {
                mood: 2,
                time_of_day: 3,
                lighting: 4,
                saturation: 1,
                palette: 5,
            };
            let mut values = remote_adjustment_values(&base);
            values.brightness = 12.0;
            values.colorize.palette = mimageviewer_ipc::RemoteColorizePalette::LegacySkin;
            let applied =
                apply_remote_adjustment_values_without_slots_for_test(base.clone(), &values)
                    .unwrap();
            assert_eq!(applied.colorize.method, method);
            assert_eq!(applied.colorize.ai_mix, base.colorize.ai_mix);
            assert_eq!(applied.colorize.ai_tags, base.colorize.ai_tags);
            assert_eq!(applied.brightness, 12.0);
            assert_eq!(remote_colorize_params(&applied.colorize), values.colorize);
        }
    }

    #[test]
    fn remote_colorize_default_matches_core_default() {
        assert_eq!(
            remote_colorize_params(&crate::colorize::ColorizeParams::default()),
            mimageviewer_ipc::RemoteColorizeParams::default()
        );
    }

    #[test]
    fn remote_overlay_applies_colorize_and_preserves_hidden_adjustment_fields() {
        let base = crate::adjustment::AdjustParams {
            manga_upscale: Some("future:8x".to_owned()),
            manga_mono_tolerance: 28,
            manga_levels_strength: 45,
            upscale_model: Some("auto".to_owned()),
            denoise_model: Some("denoise_realplksr".to_owned()),
            post_filter: crate::adjustment::PostFilter::CrtFull,
            smart_sharpen: 42,
            ..Default::default()
        };
        let mut values = remote_adjustment_values(&base);
        values.brightness = 10.0;
        values.contrast = -5.0;
        values.gamma = 1.2;
        values.saturation = 7.0;
        values.temperature = 3.0;
        values.black_point = 4;
        values.white_point = 247;
        values.midtone = 0.8;
        values.auto_mode = Some(mimageviewer_ipc::RemoteAutoMode::MangaCleanup);
        values.post_filter = Some("sepia".to_owned());
        values.colorize.mode = mimageviewer_ipc::RemoteColorizeMode::AllImages;
        values.colorize.palette = mimageviewer_ipc::RemoteColorizePalette::Custom;
        values.colorize.control_points = vec![
            mimageviewer_ipc::RemoteColorizeControlPoint {
                color: [1, 2, 3],
                strength: 2.5,
            },
            mimageviewer_ipc::RemoteColorizeControlPoint {
                color: [240, 230, 220],
                strength: 0.75,
            },
        ];

        let applied =
            apply_remote_adjustment_values_without_slots_for_test(base.clone(), &values).unwrap();
        assert_eq!(applied.manga_upscale.as_deref(), Some("future:8x"));
        assert_eq!(applied.manga_mono_tolerance, 28);
        assert_eq!(applied.manga_levels_strength, 45);

        assert_eq!(
            applied.upscale_model,
            values.ai.as_ref().unwrap().upscale_model
        );
        assert_eq!(
            applied.denoise_model,
            values.ai.as_ref().unwrap().denoise_model
        );
        assert_eq!(remote_colorize_params(&applied.colorize), values.colorize);
        assert_eq!(applied.post_filter, crate::adjustment::PostFilter::Sepia);
        assert_eq!(applied.smart_sharpen, base.smart_sharpen);
        assert_eq!(remote_adjustment_values(&applied), values);
    }

    #[test]
    fn mangajanai_remote_saved_tolerance_clamps_and_public_values_preserve_it() {
        for (input, expected) in [(0, 1), (1, 1), (12, 12), (64, 64), (255, 64)] {
            let base: crate::adjustment::AdjustParams = serde_json::from_value(serde_json::json!({
                "manga_upscale": "mono:2x", "manga_mono_tolerance": input,
            }))
            .unwrap();
            let values = remote_adjustment_values(&base);
            let wire = serde_json::to_value(&values).unwrap();
            assert!(wire.get("manga_mono_tolerance").is_none());
            assert!(wire["ai"].get("manga_mono_tolerance").is_none());
            let applied =
                apply_remote_adjustment_values_without_slots_for_test(base, &values).unwrap();
            assert_eq!(applied.manga_mono_tolerance, expected);
        }
        let mut values = remote_adjustment_values(&Default::default());
        for invalid in [0, 65, 255] {
            values.colorize.mono_tolerance = invalid;
            assert!(
                apply_remote_adjustment_values_without_slots_for_test(Default::default(), &values)
                    .is_err()
            );
        }
    }

    #[test]
    fn mangajanai_remote_levels_save_clamps_and_web_roundtrip_preserves_hidden_strength() {
        for overlay in [None, Some("future:8x"), Some("all:2x"), Some("mono:2x")] {
            for (input, expected) in [(0, 0), (1, 1), (50, 50), (100, 100), (255, 100)] {
                let base: crate::adjustment::AdjustParams =
                    serde_json::from_value(serde_json::json!({
                        "manga_upscale": overlay,
                        "manga_levels_strength": input,
                    }))
                    .unwrap();
                let mut wire = serde_json::to_value(remote_adjustment_values(&base)).unwrap();
                assert!(wire.get("manga_levels_strength").is_none());
                assert!(wire["ai"].get("manga_levels_strength").is_none());
                // The Web editor sends the complete public values object, without
                // the PC-only manga fields, even when editing a single slider.
                wire["brightness"] = serde_json::json!(17.0);
                let values = serde_json::from_value(wire).unwrap();
                let applied =
                    apply_remote_adjustment_values_without_slots_for_test(base, &values).unwrap();
                assert_eq!(applied.manga_upscale.as_deref(), overlay);
                assert_eq!(applied.manga_levels_strength, expected);
                assert_eq!(applied.brightness, 17.0);
            }
        }
    }

    #[test]
    fn remote_immediate_overlay_rejects_non_finite_values() {
        let mut values = remote_adjustment_values(&crate::adjustment::AdjustParams::default());
        values.gamma = f32::NAN;
        assert!(
            apply_remote_adjustment_values_without_slots_for_test(Default::default(), &values)
                .is_err()
        );
    }

    #[test]
    fn missing_remote_ai_values_preserve_saved_models() {
        let base = crate::adjustment::AdjustParams {
            upscale_model: Some("auto".to_owned()),
            denoise_model: Some("denoise_realplksr".to_owned()),
            ..Default::default()
        };
        let mut values = remote_adjustment_values(&base);
        values.ai = None;
        let applied =
            apply_remote_adjustment_values_without_slots_for_test(base.clone(), &values).unwrap();
        assert_eq!(applied.upscale_model, base.upscale_model);
        assert_eq!(applied.denoise_model, base.denoise_model);
    }

    #[test]
    fn missing_remote_post_filter_value_preserves_saved_filter() {
        let base = crate::adjustment::AdjustParams {
            post_filter: crate::adjustment::PostFilter::CrtFull,
            ..Default::default()
        };
        let mut payload = serde_json::to_value(remote_adjustment_values(&base)).unwrap();
        payload.as_object_mut().unwrap().remove("post_filter");
        let values: mimageviewer_ipc::RemoteAdjustmentValues =
            serde_json::from_value(payload).unwrap();
        assert_eq!(values.post_filter, None);

        let applied =
            apply_remote_adjustment_values_without_slots_for_test(base.clone(), &values).unwrap();
        assert_eq!(applied.post_filter, base.post_filter);
    }

    #[test]
    fn remote_post_filter_value_rejects_unknown_filter() {
        let mut values = remote_adjustment_values(&crate::adjustment::AdjustParams::default());
        values.post_filter = Some("future_filter".to_owned());
        assert!(
            apply_remote_adjustment_values_without_slots_for_test(Default::default(), &values)
                .is_err()
        );
    }

    #[test]
    fn remote_post_filter_state_uses_core_groups_labels_and_pixel_metadata() {
        let selected = crate::adjustment::PostFilter::CrtFull;
        let state = remote_post_filter_state(selected);
        assert_eq!(state.selected, post_filter_wire_value(selected));
        assert_eq!(
            state
                .groups
                .iter()
                .map(|group| group.label.as_str())
                .collect::<Vec<_>>(),
            crate::adjustment::POST_FILTER_GROUPS
                .iter()
                .map(|group| group.label)
                .collect::<Vec<_>>()
        );

        let options = state
            .groups
            .iter()
            .flat_map(|group| group.options.iter())
            .collect::<Vec<_>>();
        for option in &options {
            let filter = parse_post_filter_wire(&option.value).unwrap();
            assert_eq!(option.label, filter.display_label());
            assert_eq!(option.rewrites_pixels, filter.rewrites_pixels());
        }
        assert_eq!(
            options
                .iter()
                .filter(|option| !option.rewrites_pixels)
                .map(|option| option.value.as_str())
                .collect::<Vec<_>>(),
            [
                "none",
                "nearest",
                "upscale_sharp",
                "upscale_anime",
                "upscale_pixel_art",
            ]
        );
    }

    #[test]
    fn remote_ai_values_reject_unknown_or_wrong_kind_models() {
        let mut values = remote_adjustment_values(&crate::adjustment::AdjustParams::default());
        values.ai.as_mut().unwrap().upscale_model = Some("denoise_realplksr".to_owned());
        assert!(
            apply_remote_adjustment_values_without_slots_for_test(Default::default(), &values)
                .is_err()
        );

        values.ai.as_mut().unwrap().upscale_model = Some("realcugan_4x".to_owned());
        values.ai.as_mut().unwrap().denoise_model = Some("realcugan_4x".to_owned());
        assert!(
            apply_remote_adjustment_values_without_slots_for_test(Default::default(), &values)
                .is_err()
        );
    }

    #[test]
    fn remote_colorize_overlay_rejects_invalid_custom_control_points() {
        let mut values = remote_adjustment_values(&crate::adjustment::AdjustParams::default());
        values.colorize.control_points.truncate(1);
        assert!(
            apply_remote_adjustment_values_without_slots_for_test(Default::default(), &values)
                .is_err()
        );

        let mut values = remote_adjustment_values(&crate::adjustment::AdjustParams::default());
        values.colorize.control_points[0].strength = f32::INFINITY;
        assert!(
            apply_remote_adjustment_values_without_slots_for_test(Default::default(), &values)
                .is_err()
        );
    }

    #[test]
    fn remote_view_trim_normalization_clamps_every_book_margin_and_ignores_effective_mode() {
        let value = serde_json::json!({
            "preference": "manual",
            "effective_apply_mode": "none",
            "book_settings": {
                "enabled": true,
                "spread_separate": true,
                "single": { "left": -1.0, "top": 0.8, "right": 0.9, "bottom": -0.2 },
                "spread_linked": { "top": 0.7, "bottom": -0.1, "inner": 0.6, "outer": 0.5 },
                "spread_left": { "left": 0.4, "top": 0.3, "right": -0.4, "bottom": 0.8 },
                "spread_right": { "left": -0.2, "top": 0.5, "right": 0.7, "bottom": 0.6 }
            }
        });
        let normalized = normalize_remote_view_trim_state(&value).unwrap();
        assert_eq!(
            normalized.preference,
            crate::view_trim::ViewTrimBookPreference::Manual
        );
        for margin in [
            normalized.book_settings.single.left,
            normalized.book_settings.single.top,
            normalized.book_settings.single.right,
            normalized.book_settings.single.bottom,
            normalized.book_settings.spread_linked.top,
            normalized.book_settings.spread_linked.bottom,
            normalized.book_settings.spread_linked.inner,
            normalized.book_settings.spread_linked.outer,
            normalized.book_settings.spread_left.left,
            normalized.book_settings.spread_left.top,
            normalized.book_settings.spread_left.right,
            normalized.book_settings.spread_left.bottom,
            normalized.book_settings.spread_right.left,
            normalized.book_settings.spread_right.top,
            normalized.book_settings.spread_right.right,
            normalized.book_settings.spread_right.bottom,
        ] {
            assert!((0.0..=crate::view_trim::MAX_VIEW_TRIM_MARGIN).contains(&margin));
        }
    }

    #[test]
    fn remote_view_trim_wire_roundtrips_four_preferences_without_accepting_effective_mode() {
        use crate::view_trim::{ViewTrimBookPreference as Preference, ViewTrimBookState};
        for preference in [
            Preference::FollowGlobal,
            Preference::None,
            Preference::Auto,
            Preference::Manual,
        ] {
            for global in [false, true] {
                let state = ViewTrimBookState {
                    preference,
                    ..Default::default()
                };
                let mut wire = remote_view_trim_wire_state(state, global, false);
                assert_eq!(
                    wire["effective_apply_mode"],
                    serde_json::to_value(preference.resolve(global)).unwrap()
                );
                assert!(wire.get("version").is_none());
                assert!(wire.get("apply_mode").is_none());
                wire["effective_apply_mode"] = serde_json::json!("page");
                assert_eq!(normalize_remote_view_trim_state(&wire).unwrap(), state);
            }
        }
        assert!(
            normalize_remote_view_trim_state(&serde_json::json!({
                "preference": "book", "book_settings": {}
            }))
            .is_err()
        );
        assert!(
            normalize_remote_view_trim_state(&serde_json::json!({
                "apply_mode": "auto", "book_settings": {}
            }))
            .is_err()
        );
    }

    #[test]
    fn remote_sort_state_uses_core_values_and_labels() {
        let state = remote_grid_sort_state(crate::settings::SortOrder::DateDesc, None);
        let options = crate::settings::SortOrder::all()
            .iter()
            .filter(|order| order.lazy_metric().is_none())
            .collect::<Vec<_>>();
        assert_eq!(state.options.len(), options.len());
        for (option, order) in state.options.iter().zip(options) {
            assert_eq!(option.value, sort_order_wire_value(*order));
            let expected_label = if *order == crate::settings::SortOrder::Shuffle {
                order.short_label()
            } else {
                order.label()
            };
            assert_eq!(option.label, expected_label);
            assert_eq!(option.short_label, order.short_label());
            assert_eq!(parse_sort_order_wire(&option.value), Ok(*order));
        }
        assert_eq!(
            state.selected,
            sort_order_wire_value(crate::settings::SortOrder::DateDesc)
        );
    }

    #[test]
    fn remote_duration_sort_is_name_order_and_cannot_be_selected() {
        use crate::settings::SortOrder;
        for order in [
            SortOrder::DurationAsc,
            SortOrder::DurationDesc,
            SortOrder::PageCountAsc,
            SortOrder::PageCountDesc,
        ] {
            let state = remote_grid_sort_state(order, None);
            assert_eq!(state.selected, sort_order_wire_value(SortOrder::FileName));
            assert!(
                !state
                    .options
                    .iter()
                    .any(|option| option.value == sort_order_wire_value(order))
            );
            assert!(parse_sort_order_wire(&sort_order_wire_value(order)).is_err());
            assert_eq!(
                RemoteSortSettingsSource::Snapshot(order).load().unwrap(),
                SortOrder::FileName
            );
        }
    }
}

pub(crate) struct RemoteIpcServer {
    #[cfg(windows)]
    _guard: pipe::ServerGuard,
}

#[derive(Clone)]
pub(crate) struct RemoteIpcServerControl {
    #[cfg(windows)]
    inner: pipe::ServerControl,
}

impl RemoteIpcServerControl {
    pub(crate) fn begin_app_exit(&self) {
        #[cfg(windows)]
        self.inner.begin_app_exit();
    }
}

impl RemoteIpcServer {
    pub(crate) fn start(
        settings: crate::settings::Settings,
        readers: std::sync::Arc<SharedReaders>,
        persistent_collection_producer: Option<
            crate::collection_store::CollectionRemoteProducerControl,
        >,
        raw_develop_executor: std::sync::Arc<crate::raw::RawDevelopExecutor>,
        io_sem: std::sync::Arc<crate::io_semaphore::GlobalIoSemaphore>,
    ) -> Result<Self, String> {
        #[cfg(windows)]
        {
            return pipe::ServerGuard::start(
                settings,
                readers,
                persistent_collection_producer,
                raw_develop_executor,
                io_sem,
            )
            .map(|guard| Self { _guard: guard });
        }
        #[cfg(not(windows))]
        {
            let _ = (
                settings,
                readers,
                persistent_collection_producer,
                raw_develop_executor,
                io_sem,
            );
            Err("リモート接続は Windows の名前付きパイプ専用です".to_owned())
        }
    }

    pub(crate) fn session_handle(&self) -> session::SessionHandle {
        #[cfg(windows)]
        {
            self._guard.session_handle()
        }
        #[cfg(not(windows))]
        {
            unreachable!("remote IPC server is Windows-only")
        }
    }

    pub(crate) fn control(&self) -> RemoteIpcServerControl {
        #[cfg(windows)]
        {
            RemoteIpcServerControl {
                inner: self._guard.control(),
            }
        }
        #[cfg(not(windows))]
        {
            unreachable!("remote IPC server is Windows-only")
        }
    }
}

/// Snapshot presentation once per adopted listing; thumbnail generation is unaffected.
pub(super) fn thumbnail_presentation(
    settings: &crate::settings::Settings,
) -> mimageviewer_ipc::ThumbnailPresentation {
    use crate::settings::AudioThumbnailIndicator;
    use mimageviewer_ipc::RemoteAudioThumbnailIndicator;
    mimageviewer_ipc::ThumbnailPresentation {
        audio_indicator: match settings.audio_thumbnail_indicator.normalized() {
            AudioThumbnailIndicator::BottomLeftBadge => {
                RemoteAudioThumbnailIndicator::BottomLeftBadge
            }
            AudioThumbnailIndicator::Hidden => RemoteAudioThumbnailIndicator::Hidden,
            _ => RemoteAudioThumbnailIndicator::MusicNoteIcon,
        },
    }
}
