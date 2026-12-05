//! 明示メタ情報 import 完了後の viewer-context cache 再構築。
//!
//! import worker は DB 更新だけを担当し、途中の値を UI へ配信しない。各 context の
//! 現在項目キーを compact な snapshot として受け取り、DB の一括読込結果を所有権ごと
//! UI へ返す。UI は `items_generation` が一致する結果だけを swap する。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use super::ViewerContextId;
use crate::book_scope::BookScopeKey;
use crate::metadata_transfer::{ImportChangedSections, ImportPageStateSnapshot};
use crate::spread_shift::ShiftReadReply;

/// SQLiteのbind上限回避と終了時cancel応答を兼ねるworker work unit。
const DB_KEY_CHUNK: usize = 500;

#[derive(Debug)]
pub(crate) struct ItemKey {
    pub(crate) index: usize,
    /// rating / tag / page-state が同じidentityならこの1本を共用する。
    pub(crate) key: String,
    pub(crate) rating: bool,
    pub(crate) tags: bool,
    pub(crate) page: bool,
    /// import前にこのpage identityへ編集状態が存在したか。DB再取得後の状態と
    /// ORして、削除・追加のどちらでもmaterialized thumbnailを失効させる。
    pub(crate) had_page_state: bool,
    /// page identityだけが共有キーと異なる稀な項目で追加保持する。
    pub(crate) alternate_page_key: Option<String>,
    pub(crate) container_path: Option<PathBuf>,
    pub(crate) video_path: Option<PathBuf>,
    pub(crate) video_size: u64,
}

impl ItemKey {
    fn page_key(&self) -> Option<&str> {
        if let Some(key) = self.alternate_page_key.as_deref() {
            Some(key)
        } else if self.page {
            Some(&self.key)
        } else {
            None
        }
    }
}

#[derive(Debug)]
pub(crate) struct ContextRequest {
    pub(crate) pin_materialization: super::pin_materialization::Request,
    pub(crate) context_id: ViewerContextId,
    pub(crate) items_generation: u64,
    pub(crate) items: Vec<ItemKey>,
    pub(crate) current_rating_key: Option<String>,
    pub(crate) spread_container_path: Option<PathBuf>,
    pub(crate) spread_container_fallback: Option<PathBuf>,
    pub(crate) spread_changed: bool,
    /// UI admission captures the scope and FIFO read point; only this worker waits.
    pub(crate) shift_read: Option<(BookScopeKey, std::sync::mpsc::Receiver<ShiftReadReply>)>,
    pub(crate) old_folder_pin_keys: HashSet<String>,
    pub(crate) folder_pin_paths: Vec<PathBuf>,
    pub(crate) folder_pin_aliases: Vec<(String, String)>,
}

pub(crate) struct ContextResult {
    pub(crate) context_id: ViewerContextId,
    pub(crate) items_generation: u64,
    pub(crate) rating_cache: Option<HashMap<usize, u8>>,
    pub(crate) tags_cache: Option<HashMap<String, Vec<String>>>,
    pub(crate) current_rating: Option<(String, u8)>,
    pub(crate) page_state: Option<PageStateResult>,
    pub(crate) folder_pin_map: Option<HashMap<String, crate::folder_thumb_pins::FolderPin>>,
    pub(crate) folder_pin_materializations: Option<super::pin_materialization::Prepared>,
    pub(crate) video_pin_blobs: Option<HashMap<PathBuf, Vec<u8>>>,
    pub(crate) video_items: Option<Vec<(usize, PathBuf, u64)>>,
    pub(crate) container_state: Option<ContainerStateResult>,
    pub(crate) shift_read: Option<(BookScopeKey, ShiftReadReply)>,
}

pub(crate) struct ContainerStateResult {
    /// None means no committed spread-row change; Some(default()) means removal.
    /// Other container preferences are still refreshed independently.
    pub(crate) spread: Option<crate::spread_db::StoredSpreadState>,
    pub(crate) final_cover_spread_preference: crate::settings::FinalCoverSpreadPreference,
    pub(crate) singleton_spread_endpoint_preferences:
        crate::settings::SingletonSpreadEndpointPreferences,
    pub(crate) page_alone_preferences: crate::settings::PageAlonePreferences,
    pub(crate) view_trim: crate::view_trim_db::ViewTrimBookLoad,
}

pub(crate) struct PageStateResult {
    pub(crate) adjustment_page_params: HashMap<usize, crate::adjustment::AdjustParams>,
    pub(crate) local_adjust_pages: HashSet<usize>,
    pub(crate) export_crop_page_settings: HashMap<usize, crate::export_crop::CropSettings>,
    pub(crate) view_trim_page_overrides: HashMap<usize, crate::view_trim::ViewTrimPageOverride>,
    pub(crate) mask_pages: HashSet<usize>,
    pub(crate) conceal_pages: HashSet<usize>,
    pub(crate) comic_pages: HashSet<usize>,
    pub(crate) rotation_cache: HashMap<usize, crate::rotation_db::Rotation>,
    pub(crate) thumbnail_reset_indices: Vec<usize>,
}

pub(crate) struct RefreshResult {
    pub(crate) contexts: Vec<ContextResult>,
    pub(crate) page_snapshot: Option<ImportPageStateSnapshot>,
    pub(crate) errors: Vec<String>,
}

pub(crate) fn run(
    data_dir: PathBuf,
    requests: Vec<ContextRequest>,
    changed: ImportChangedSections,
    cancel: &AtomicBool,
) -> Option<RefreshResult> {
    let started = std::time::Instant::now();
    let context_count = requests.len();
    let item_count = requests
        .iter()
        .map(|request| request.items.len())
        .sum::<usize>();
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut errors = Vec::new();
    let page_snapshot = if changed.page_state {
        match crate::metadata_transfer::load_import_page_state_snapshot_cancellable(
            &data_dir, cancel,
        ) {
            Ok(snapshot) => Some(snapshot),
            Err(crate::metadata_transfer::TransferError::Cancelled) => return None,
            Err(error) => {
                errors.push(format!("編集状態索引を再構築できませんでした: {error}"));
                None
            }
        }
    } else {
        None
    };

    let rating_db = changed.ratings.then(|| {
        crate::rating_db::RatingDb::open_readonly(data_dir.join("rating.db"))
            .map_err(|error| format!("評価DBを再読込できませんでした: {error}"))
    });
    let tags_db = changed.tags.then(|| {
        crate::tags_db::TagsDb::open_readonly(&data_dir.join("tags.db"))
            .map_err(|error| format!("タグDBを再読込できませんでした: {error}"))
    });
    let adjustment_db = changed.page_state.then(|| {
        crate::adjustment_db::AdjustmentDb::open_at(&data_dir.join("adjustment.db"))
            .map_err(|error| format!("画像補正DBを再読込できませんでした: {error}"))
    });
    let local_adjust_db = changed.page_state.then(|| {
        crate::local_adjust_db::LocalAdjustDb::open_readonly(&data_dir.join("local_adjust.db"))
            .map_err(|error| format!("ローカル補正DBを再読込できませんでした: {error}"))
    });
    let crop_db = changed.page_state.then(|| {
        crate::export_crop::CropDb::open_at(&data_dir.join("export_crop.db"))
            .map_err(|error| format!("クロップDBを再読込できませんでした: {error}"))
    });
    let view_trim_db = changed.page_state.then(|| {
        crate::view_trim_db::ViewTrimDb::open_at(&data_dir.join("view_trim.db"))
            .map_err(|error| format!("表示トリムDBを再読込できませんでした: {error}"))
    });
    let mask_db = changed.page_state.then(|| {
        crate::mask_db::MaskDb::open_at(&data_dir.join("mask.db"))
            .map_err(|error| format!("マスクDBを再読込できませんでした: {error}"))
    });
    let conceal_db = changed.page_state.then(|| {
        crate::conceal_db::ConcealDb::open_at(&data_dir.join("conceal.db"))
            .map_err(|error| format!("隠蔽DBを再読込できませんでした: {error}"))
    });
    let comic_db = changed.page_state.then(|| {
        crate::comic_db::ComicDb::open_at(&data_dir.join("comic.db"))
            .map_err(|error| format!("注釈DBを再読込できませんでした: {error}"))
    });
    let rotation_db = changed.page_state.then(|| {
        crate::rotation_db::RotationDb::open_at(&data_dir.join("rotation.db"))
            .map_err(|error| format!("回転DBを再読込できませんでした: {error}"))
    });
    let folder_pin_db = changed.thumbnail_pins.then(|| {
        crate::folder_thumb_pins::FolderThumbPinDb::open_at(&data_dir.join("folder_thumb_pins.db"))
            .map_err(|error| format!("フォルダピンDBを再読込できませんでした: {error}"))
    });
    let video_pin_db = changed.thumbnail_pins.then(|| {
        crate::video_pins::VideoPinDb::open_readonly(&data_dir.join("video_pins.db"))
            .map_err(|error| format!("動画ピンDBを再読込できませんでした: {error}"))
    });
    let spread_db = changed.container_state.then(|| {
        crate::spread_db::SpreadDb::open_at(&data_dir.join("spread.db"))
            .map_err(|error| format!("見開きDBを再読込できませんでした: {error}"))
    });
    let container_trim_db = changed.container_state.then(|| {
        crate::view_trim_db::ViewTrimDb::open_at(&data_dir.join("view_trim.db"))
            .map_err(|error| format!("本の表示トリムDBを再読込できませんでした: {error}"))
    });

    for result in [
        rating_db.as_ref().and_then(|result| result.as_ref().err()),
        tags_db.as_ref().and_then(|result| result.as_ref().err()),
        adjustment_db
            .as_ref()
            .and_then(|result| result.as_ref().err()),
        local_adjust_db
            .as_ref()
            .and_then(|result| result.as_ref().err()),
        crop_db.as_ref().and_then(|result| result.as_ref().err()),
        view_trim_db
            .as_ref()
            .and_then(|result| result.as_ref().err()),
        mask_db.as_ref().and_then(|result| result.as_ref().err()),
        conceal_db.as_ref().and_then(|result| result.as_ref().err()),
        comic_db.as_ref().and_then(|result| result.as_ref().err()),
        rotation_db
            .as_ref()
            .and_then(|result| result.as_ref().err()),
        folder_pin_db
            .as_ref()
            .and_then(|result| result.as_ref().err()),
        video_pin_db
            .as_ref()
            .and_then(|result| result.as_ref().err()),
        spread_db.as_ref().and_then(|result| result.as_ref().err()),
        container_trim_db
            .as_ref()
            .and_then(|result| result.as_ref().err()),
    ]
    .into_iter()
    .flatten()
    {
        errors.push(result.clone());
    }

    let mut contexts = Vec::with_capacity(requests.len());
    for mut request in requests {
        let shift_read = if changed.spread_shift {
            request
                .shift_read
                .take()
                .and_then(|(scope, receiver)| match receiver.recv() {
                    Ok(reply) => match &reply.status {
                        Ok(()) => Some((scope, reply)),
                        Err(error) => {
                            errors.push(format!("見開き調整を再読込できませんでした: {error}"));
                            None
                        }
                    },
                    Err(error) => {
                        errors.push(format!("見開き調整を再読込できませんでした: {error}"));
                        None
                    }
                })
        } else {
            None
        };
        let mut context = build_context_result(
            request,
            changed,
            rating_db.as_ref().and_then(|result| result.as_ref().ok()),
            tags_db.as_ref().and_then(|result| result.as_ref().ok()),
            adjustment_db
                .as_ref()
                .and_then(|result| result.as_ref().ok()),
            local_adjust_db
                .as_ref()
                .and_then(|result| result.as_ref().ok()),
            crop_db.as_ref().and_then(|result| result.as_ref().ok()),
            view_trim_db
                .as_ref()
                .and_then(|result| result.as_ref().ok()),
            mask_db.as_ref().and_then(|result| result.as_ref().ok()),
            conceal_db.as_ref().and_then(|result| result.as_ref().ok()),
            comic_db.as_ref().and_then(|result| result.as_ref().ok()),
            rotation_db.as_ref().and_then(|result| result.as_ref().ok()),
            folder_pin_db
                .as_ref()
                .and_then(|result| result.as_ref().ok()),
            video_pin_db
                .as_ref()
                .and_then(|result| result.as_ref().ok()),
            spread_db.as_ref().and_then(|result| result.as_ref().ok()),
            container_trim_db
                .as_ref()
                .and_then(|result| result.as_ref().ok()),
            cancel,
        )?;
        context.shift_read = shift_read;
        contexts.push(context);
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let result = RefreshResult {
        contexts,
        page_snapshot,
        errors,
    };
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    crate::logger::log(format!(
        "metadata import refresh: contexts={context_count} items={item_count} \
         errors={} elapsed_ms={elapsed_ms:.1}",
        result.errors.len()
    ));
    if crate::perf::is_enabled() {
        crate::perf::event(
            "metadata_import",
            "terminal_refresh",
            None,
            0,
            &[
                ("contexts", serde_json::Value::from(context_count as u64)),
                ("items", serde_json::Value::from(item_count as u64)),
                (
                    "errors",
                    serde_json::Value::from(result.errors.len() as u64),
                ),
                ("ms", serde_json::Value::from(elapsed_ms)),
            ],
        );
    }
    Some(result)
}

#[allow(clippy::too_many_arguments)]
fn build_context_result(
    mut request: ContextRequest,
    changed: ImportChangedSections,
    rating_db: Option<&crate::rating_db::RatingDb>,
    tags_db: Option<&crate::tags_db::TagsDb>,
    adjustment_db: Option<&crate::adjustment_db::AdjustmentDb>,
    local_adjust_db: Option<&crate::local_adjust_db::LocalAdjustDb>,
    crop_db: Option<&crate::export_crop::CropDb>,
    view_trim_db: Option<&crate::view_trim_db::ViewTrimDb>,
    mask_db: Option<&crate::mask_db::MaskDb>,
    conceal_db: Option<&crate::conceal_db::ConcealDb>,
    comic_db: Option<&crate::comic_db::ComicDb>,
    rotation_db: Option<&crate::rotation_db::RotationDb>,
    folder_pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    video_pin_db: Option<&crate::video_pins::VideoPinDb>,
    spread_db: Option<&crate::spread_db::SpreadDb>,
    container_trim_db: Option<&crate::view_trim_db::ViewTrimDb>,
    cancel: &AtomicBool,
) -> Option<ContextResult> {
    let mut rating_cache = (changed.ratings && rating_db.is_some()).then(HashMap::new);
    let mut tags_cache = (changed.tags && tags_db.is_some()).then(HashMap::new);
    let all_page_databases_available = [
        adjustment_db.is_some(),
        local_adjust_db.is_some(),
        crop_db.is_some(),
        view_trim_db.is_some(),
        mask_db.is_some(),
        conceal_db.is_some(),
        comic_db.is_some(),
        rotation_db.is_some(),
    ]
    .into_iter()
    .all(|available| available);
    let mut page_state =
        (changed.page_state && all_page_databases_available).then(PageStateResult::default);

    for chunk in request.items.chunks(DB_KEY_CHUNK) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let rating_keys = chunk
            .iter()
            .filter(|item| item.rating)
            .map(|item| item.key.clone())
            .collect::<Vec<_>>();
        let tag_keys = chunk
            .iter()
            .filter(|item| item.tags)
            .map(|item| item.key.clone())
            .collect::<Vec<_>>();
        if let (Some(cache), Some(db)) = (rating_cache.as_mut(), rating_db) {
            let loaded = db.get_many(&rating_keys);
            for item in chunk.iter().filter(|item| item.rating) {
                cache.insert(item.index, loaded.get(&item.key).copied().unwrap_or(0));
            }
        }
        if let (Some(cache), Some(db)) = (tags_cache.as_mut(), tags_db) {
            // `tags_cache` の空 Vec は「DB読込済みだがタグなし」を表す sentinel。
            // 行があるキーだけを載せると facet の Tagged 判定が未ロード扱いで
            // permissive になるため、対象キーを先に空で初期化してから実値で上書きする。
            for key in &tag_keys {
                cache.entry(key.clone()).or_default();
            }
            for (key, tags) in db.get_many_display_tags(&tag_keys) {
                cache.insert(key, tags);
            }
        }

        let page_items = chunk
            .iter()
            .filter_map(|item| item.page_key().map(|key| (item.index, key)))
            .collect::<Vec<_>>();
        let page_keys = page_items.iter().map(|(_, key)| *key).collect::<Vec<_>>();
        if let Some(state) = page_state.as_mut() {
            let reset_start = state.thumbnail_reset_indices.len();
            if let Some(db) = adjustment_db {
                let loaded = db.load_page_params_many(&page_keys);
                for (index, key) in &page_items {
                    if let Some(value) = loaded.get(*key) {
                        state.adjustment_page_params.insert(*index, value.clone());
                    }
                }
            }
            if let Some(db) = local_adjust_db {
                let owned = page_keys
                    .iter()
                    .map(|key| (*key).to_string())
                    .collect::<Vec<_>>();
                let loaded = db.load_existing_layer_keys(&owned);
                for (index, key) in &page_items {
                    if loaded.contains(*key) {
                        state.local_adjust_pages.insert(*index);
                    }
                }
            }
            if let Some(db) = crop_db {
                let loaded = db.load_many(&page_keys);
                for (index, key) in &page_items {
                    if let Some(value) = loaded.get(*key) {
                        state.export_crop_page_settings.insert(*index, *value);
                    }
                }
            }
            if let Some(db) = view_trim_db {
                let loaded = db.load_page_overrides_many(&page_keys);
                for (index, key) in &page_items {
                    if let Some(value) = loaded.get(*key) {
                        state.view_trim_page_overrides.insert(*index, *value);
                    }
                }
            }
            if let Some(db) = mask_db {
                let loaded = db.load_existing_mask_keys(&page_keys);
                collect_indices(&mut state.mask_pages, &page_items, &loaded);
            }
            if let Some(db) = conceal_db {
                let loaded = db.load_existing_conceal_keys(&page_keys);
                collect_indices(&mut state.conceal_pages, &page_items, &loaded);
            }
            if let Some(db) = comic_db {
                let loaded = db.load_existing_comic_keys(&page_keys);
                collect_indices(&mut state.comic_pages, &page_items, &loaded);
            }
            if let Some(db) = rotation_db {
                let loaded = db.get_many(page_keys.iter().copied());
                for (index, key) in &page_items {
                    state.rotation_cache.insert(
                        *index,
                        loaded
                            .get(*key)
                            .copied()
                            .unwrap_or(crate::rotation_db::Rotation::None),
                    );
                }
            }
            for item in chunk.iter().filter(|item| item.page_key().is_some()) {
                let has_new_state = state.adjustment_page_params.contains_key(&item.index)
                    || state.local_adjust_pages.contains(&item.index)
                    || state.export_crop_page_settings.contains_key(&item.index)
                    || state.view_trim_page_overrides.contains_key(&item.index)
                    || state.mask_pages.contains(&item.index)
                    || state.conceal_pages.contains(&item.index)
                    || state.comic_pages.contains(&item.index)
                    || state
                        .rotation_cache
                        .get(&item.index)
                        .is_some_and(|rotation| !rotation.is_none());
                if item.had_page_state || has_new_state {
                    state.thumbnail_reset_indices.push(item.index);
                }
            }
            debug_assert!(
                state.thumbnail_reset_indices[reset_start..]
                    .windows(2)
                    .all(|pair| pair[0] < pair[1])
            );
        }
    }

    let current_rating = request
        .current_rating_key
        .as_deref()
        .and_then(|key| rating_db.map(|db| (key.to_owned(), db.get(key))));
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let folder_pin_map = if changed.thumbnail_pins {
        folder_pin_db.map(|db| {
            let mut pins = HashMap::new();
            for chunk in request.items.chunks(DB_KEY_CHUNK) {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                pins.extend(
                    db.lookup_many(
                        chunk
                            .iter()
                            .filter_map(|item| item.container_path.as_deref()),
                    ),
                );
            }
            for chunk in request.folder_pin_paths.chunks(DB_KEY_CHUNK) {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                pins.extend(db.lookup_many(chunk));
            }
            if !cancel.load(Ordering::Relaxed) {
                crate::app::App::apply_folder_pin_aliases(&mut pins, &request.folder_pin_aliases);
            }
            pins
        })
    } else {
        None
    };
    let folder_pin_reset_indices = folder_pin_map.as_ref().map(|pins| {
        let affected = request
            .old_folder_pin_keys
            .iter()
            .chain(pins.keys())
            .collect::<HashSet<_>>();
        request
            .items
            .iter()
            .filter_map(|item| {
                let path = item.container_path.as_deref()?;
                affected
                    .contains(&crate::path_key::normalize_keep_drive(path))
                    .then_some(item.index)
            })
            .collect()
    });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let video_pin_blobs =
        if changed.thumbnail_pins {
            video_pin_db.map(|db| {
                let mut blobs = HashMap::new();
                // VideoPinDb側も500件ずつqueryするため、同じ境界でcancelを確認する。
                for chunk in request.items.chunks(DB_KEY_CHUNK) {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    blobs.extend(db.lookup_webps_many(
                        chunk.iter().filter_map(|item| item.video_path.as_deref()),
                    ));
                }
                blobs
            })
        } else {
            None
        };
    let video_items = video_pin_blobs.as_ref().map(|_| {
        request
            .items
            .iter_mut()
            .filter_map(|item| {
                let path = item.video_path.take()?;
                Some((item.index, path, item.video_size))
            })
            .collect()
    });
    let container_state = if changed.container_state && spread_db.is_some() {
        request.spread_container_path.as_deref().and_then(|path| {
            let fallback = request.spread_container_fallback.as_deref();
            let stored = spread_db
                .map(|db| db.get_state_with_fallback(path, fallback))
                .unwrap_or_default();
            let final_cover_spread_preference = spread_db
                .map(|db| db.get_final_cover_spread_preference_with_fallback(path, fallback))
                .unwrap_or_default();
            let singleton_spread_endpoint_preferences = match spread_db
                .map(|db| {
                    db.get_singleton_spread_endpoint_preferences_with_fallback(path, fallback)
                })
                .transpose()
            {
                Ok(value) => value.unwrap_or_default(),
                Err(error) => {
                    crate::logger::log(format!(
                        "spread: metadata refresh endpoint read failed: {error}"
                    ));
                    return None;
                }
            };
            let page_alone_preferences = match spread_db
                .map(|db| db.get_page_alone_preferences_with_fallback(path, fallback))
                .transpose()
            {
                Ok(value) => value.unwrap_or_default(),
                Err(error) => {
                    crate::logger::log(format!(
                        "spread: metadata refresh page-alone read failed: {error}"
                    ));
                    return None;
                }
            };
            let view_trim = container_trim_db.map_or_else(
                || {
                    crate::view_trim_db::ViewTrimBookLoad::Error(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CANTOPEN),
                        Some("表示トリムDBを利用できません".to_string()),
                    ))
                },
                |db| db.load_book_preference_with_fallback(path, fallback),
            );
            Some(ContainerStateResult {
                spread: request.spread_changed.then_some(stored),
                final_cover_spread_preference,
                singleton_spread_endpoint_preferences,
                page_alone_preferences,
                view_trim,
            })
        })
    } else {
        None
    };

    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let folder_pin_materializations = if let Some(pins) = &folder_pin_map {
        Some(request.pin_materialization.prepare(
            folder_pin_reset_indices.unwrap_or_default(),
            pins,
            folder_pin_db,
            video_pin_db,
            cancel,
        )?)
    } else {
        None
    };
    Some(ContextResult {
        context_id: request.context_id,
        items_generation: request.items_generation,
        rating_cache,
        tags_cache,
        current_rating,
        page_state,
        folder_pin_map,
        folder_pin_materializations,
        video_pin_blobs,
        video_items,
        container_state,
        shift_read: None,
    })
}

fn collect_indices(
    destination: &mut HashSet<usize>,
    page_items: &[(usize, &str)],
    loaded: &HashSet<String>,
) {
    for (index, key) in page_items {
        if loaded.contains(*key) {
            destination.insert(*index);
        }
    }
}

impl Default for PageStateResult {
    fn default() -> Self {
        Self {
            adjustment_page_params: HashMap::new(),
            local_adjust_pages: HashSet::new(),
            export_crop_page_settings: HashMap::new(),
            view_trim_page_overrides: HashMap::new(),
            mask_pages: HashSet::new(),
            conceal_pages: HashSet::new(),
            comic_pages: HashSet::new(),
            rotation_cache: HashMap::new(),
            thumbnail_reset_indices: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shift_request(
        scope: BookScopeKey,
        receiver: std::sync::mpsc::Receiver<ShiftReadReply>,
    ) -> ContextRequest {
        ContextRequest {
            pin_materialization: Default::default(),
            context_id: ViewerContextId::for_test(3),
            items_generation: 19,
            items: Vec::new(),
            current_rating_key: None,
            spread_container_path: None,
            spread_container_fallback: None,
            spread_changed: true,
            shift_read: Some((scope, receiver)),
            old_folder_pin_keys: HashSet::new(),
            folder_pin_paths: Vec::new(),
            folder_pin_aliases: Vec::new(),
        }
    }

    #[test]
    fn shift_only_import_preserves_fenced_row_and_covered_clear_without_other_refresh() {
        let temp = tempfile::TempDir::new().unwrap();
        let scope = BookScopeKey::folder(std::path::Path::new("c:/books/book")).unwrap();
        for row in [
            Some(crate::spread_shift::SpreadShiftPageRef::RelativePath(
                "chapter/page.jpg".into(),
            )),
            None,
        ] {
            let reply = ShiftReadReply {
                cutoff: 7,
                completed_through: 9,
                maintenance_epoch: 4,
                row,
                status: Ok(()),
            };
            let (sender, receiver) = std::sync::mpsc::channel();
            sender.send(reply.clone()).unwrap();
            let result = run(
                temp.path().join("missing-data-dir"),
                vec![shift_request(scope.clone(), receiver)],
                ImportChangedSections {
                    spread_shift: true,
                    ..Default::default()
                },
                &AtomicBool::new(false),
            )
            .unwrap();

            assert!(result.errors.is_empty());
            assert!(result.page_snapshot.is_none());
            let context = &result.contexts[0];
            assert_eq!(context.context_id, ViewerContextId::for_test(3));
            assert_eq!(context.items_generation, 19);
            assert_eq!(context.shift_read, Some((scope.clone(), reply)));
            assert!(context.rating_cache.is_none());
            assert!(context.tags_cache.is_none());
            assert!(context.current_rating.is_none());
            assert!(context.page_state.is_none());
            assert!(context.container_state.is_none());
            assert!(context.folder_pin_map.is_none());
            assert!(context.folder_pin_materializations.is_none());
            assert!(context.video_pin_blobs.is_none());
            assert!(context.video_items.is_none());
            assert!(!temp.path().join("missing-data-dir").exists());
        }
    }

    #[test]
    fn shift_read_failure_reports_error_without_publishing_an_empty_shift() {
        let scope = BookScopeKey::folder(std::path::Path::new("c:/books/book")).unwrap();
        for reply in [
            Some(ShiftReadReply {
                cutoff: 7,
                completed_through: 7,
                maintenance_epoch: 4,
                row: None,
                status: Err("saved shift unavailable".into()),
            }),
            None,
        ] {
            let (sender, receiver) = std::sync::mpsc::channel();
            if let Some(reply) = reply {
                sender.send(reply).unwrap();
            }
            drop(sender);
            let result = run(
                PathBuf::from("unused"),
                vec![shift_request(scope.clone(), receiver)],
                ImportChangedSections {
                    spread_shift: true,
                    ..Default::default()
                },
                &AtomicBool::new(false),
            )
            .unwrap();

            assert_eq!(result.errors.len(), 1);
            assert!(result.contexts[0].shift_read.is_none());
        }
    }

    #[test]
    fn unchanged_shift_section_does_not_wait_for_captured_shift_read() {
        let scope = BookScopeKey::folder(std::path::Path::new("c:/books/book")).unwrap();
        let (_sender, receiver) = std::sync::mpsc::channel();
        let result = run(
            PathBuf::from("unused"),
            vec![shift_request(scope, receiver)],
            ImportChangedSections::default(),
            &AtomicBool::new(false),
        )
        .unwrap();

        assert!(result.errors.is_empty());
        assert!(result.contexts[0].shift_read.is_none());
    }

    #[test]
    fn worker_reloads_rating_and_tags_for_compact_context_keys() {
        let temp = tempfile::TempDir::new().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let key = "c:/pictures/a.jpg".to_string();
        let legacy_xmp_path = temp.path().join("legacy-only.jpg");
        let xmp = br#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
  <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
    <rdf:Description rdf:about='' xmlns:dc='http://purl.org/dc/elements/1.1/'>
      <dc:subject><rdf:Bag><rdf:li>#legacy-only</rdf:li></rdf:Bag></dc:subject>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#;
        let xmp_id = b"http://ns.adobe.com/xap/1.0/\0";
        let payload = xmp_id.iter().chain(xmp.iter()).copied().collect::<Vec<_>>();
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02, 0xff, 0xd9]);
        std::fs::write(&legacy_xmp_path, &jpeg).unwrap();
        assert_eq!(
            crate::xmp_reader::try_read_dc_subject(&legacy_xmp_path).unwrap(),
            vec!["#legacy-only".to_string()],
            "一般XMP readerはmetadata refreshでも現役"
        );
        let untagged_key = crate::tags_db::item_key_for_path(&legacy_xmp_path);
        let tag_only_key = "c:/pictures/search-container".to_string();
        crate::rating_db::RatingDb::open_at(data_dir.join("rating.db"))
            .unwrap()
            .set(&key, 4)
            .unwrap();
        crate::tags_db::TagsDb::open_at(&data_dir.join("tags.db"))
            .unwrap()
            .set_item_tags(&key, ["portable"], crate::tags_db::source::METADATA_IMPORT)
            .unwrap();

        let result = run(
            data_dir,
            vec![ContextRequest {
                pin_materialization: Default::default(),
                context_id: ViewerContextId::for_test(0),
                items_generation: 7,
                items: vec![
                    ItemKey {
                        index: 3,
                        key: key.clone(),
                        rating: true,
                        tags: true,
                        page: true,
                        had_page_state: false,
                        alternate_page_key: None,
                        container_path: None,
                        video_path: None,
                        video_size: 0,
                    },
                    ItemKey {
                        index: 4,
                        key: untagged_key.clone(),
                        rating: true,
                        tags: true,
                        page: true,
                        had_page_state: false,
                        alternate_page_key: None,
                        container_path: None,
                        video_path: None,
                        video_size: 0,
                    },
                    ItemKey {
                        index: 5,
                        key: tag_only_key.clone(),
                        rating: false,
                        tags: true,
                        page: false,
                        had_page_state: false,
                        alternate_page_key: None,
                        container_path: None,
                        video_path: None,
                        video_size: 0,
                    },
                ],
                current_rating_key: Some(key.clone()),
                spread_container_path: None,
                spread_container_fallback: None,
                spread_changed: true,
                shift_read: None,
                old_folder_pin_keys: HashSet::new(),
                folder_pin_paths: Vec::new(),
                folder_pin_aliases: Vec::new(),
            }],
            ImportChangedSections {
                ratings: true,
                tags: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .expect("refresh should complete");

        assert!(result.errors.is_empty());
        let context = &result.contexts[0];
        assert_eq!(context.rating_cache.as_ref().unwrap().get(&3), Some(&4));
        assert_eq!(
            context.tags_cache.as_ref().unwrap().get(&key),
            Some(&vec!["#portable".to_string()])
        );
        assert_eq!(
            context.tags_cache.as_ref().unwrap().get(&untagged_key),
            Some(&Vec::new()),
            "DB行がない対象も、読込済みの空タグsentinelとして返す"
        );
        assert_eq!(
            context.tags_cache.as_ref().unwrap().get(&tag_only_key),
            Some(&Vec::new()),
            "rating対象外でもtag対象なら空sentinelを返す"
        );
        assert!(!context.rating_cache.as_ref().unwrap().contains_key(&5));
        assert_eq!(context.current_rating, Some((key, 4)));
        assert_eq!(
            std::fs::read(&legacy_xmp_path).unwrap(),
            jpeg,
            "metadata refreshは旧XMP原本を変更しない"
        );
    }

    #[test]
    fn worker_error_does_not_publish_empty_replacement_cache() {
        let temp = tempfile::TempDir::new().unwrap();
        let result = run(
            temp.path().join("missing"),
            vec![ContextRequest {
                pin_materialization: Default::default(),
                context_id: ViewerContextId::for_test(0),
                items_generation: 1,
                items: vec![ItemKey {
                    index: 0,
                    key: "c:/missing.jpg".to_string(),
                    rating: true,
                    tags: true,
                    page: false,
                    had_page_state: false,
                    alternate_page_key: None,
                    container_path: None,
                    video_path: None,
                    video_size: 0,
                }],
                current_rating_key: None,
                spread_container_path: None,
                spread_container_fallback: None,
                spread_changed: true,
                shift_read: None,
                old_folder_pin_keys: HashSet::new(),
                folder_pin_paths: Vec::new(),
                folder_pin_aliases: Vec::new(),
            }],
            ImportChangedSections {
                ratings: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .expect("refresh should report DB errors");
        assert!(!result.errors.is_empty());
        assert!(result.contexts[0].rating_cache.is_none());
    }

    #[test]
    fn worker_honors_terminal_refresh_cancel_before_database_work() {
        let cancel = AtomicBool::new(true);
        let result = run(
            PathBuf::from("unused"),
            Vec::new(),
            ImportChangedSections {
                ratings: true,
                page_state: true,
                ..Default::default()
            },
            &cancel,
        );
        assert!(result.is_none());
    }

    #[test]
    fn view_trim_refresh_open_error_returns_terminal_no_trim_instead_of_retaining_old_state() {
        let temp = tempfile::tempdir().unwrap();
        crate::spread_db::SpreadDb::open_at(&temp.path().join("spread.db")).unwrap();
        let unavailable = temp.path().join("view_trim.db");
        std::fs::create_dir(&unavailable).unwrap();
        let request = ContextRequest {
            pin_materialization: Default::default(),
            context_id: ViewerContextId::for_test(0),
            items_generation: 1,
            items: Vec::new(),
            current_rating_key: None,
            spread_container_path: Some(PathBuf::from("c:/books/book.zip")),
            spread_container_fallback: None,
            spread_changed: true,
            shift_read: None,
            old_folder_pin_keys: HashSet::new(),
            folder_pin_paths: Vec::new(),
            folder_pin_aliases: Vec::new(),
        };
        let result = run(
            temp.path().to_owned(),
            vec![request],
            ImportChangedSections {
                container_state: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(!result.errors.is_empty());
        let container = result
            .contexts
            .into_iter()
            .next()
            .unwrap()
            .container_state
            .unwrap();
        assert!(matches!(
            container.view_trim,
            crate::view_trim_db::ViewTrimBookLoad::Error(_)
        ));
        assert_eq!(
            container.view_trim.state_or_default().preference,
            crate::view_trim::ViewTrimBookPreference::None
        );
        assert!(unavailable.is_dir());
    }

    #[test]
    fn spread_preferences_refresh_preserves_nested_fallback_and_explicit_follow_global() {
        use crate::settings::{
            FinalCoverSpreadPreference, PageAlonePreference, PageAlonePreferences,
            SingletonSpreadPlacementPreference,
        };

        let temp = tempfile::TempDir::new().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let root = PathBuf::from("c:/books/outer.zip");
        let nested = root.join("inner/book");
        let spread_db = crate::spread_db::SpreadDb::open_at(&data_dir.join("spread.db")).unwrap();
        let trim_db =
            crate::view_trim_db::ViewTrimDb::open_at(&data_dir.join("view_trim.db")).unwrap();
        let inherited_trim = crate::view_trim::ViewTrimBookState {
            preference: crate::view_trim::ViewTrimBookPreference::Manual,
            book_settings: crate::view_trim::ViewTrimBookSettings {
                enabled: true,
                single: crate::view_trim::ViewTrimMargins {
                    left: 0.07,
                    ..Default::default()
                },
                ..Default::default()
            },
        };
        trim_db.set_book_state(&root, None, inherited_trim).unwrap();
        spread_db
            .set_final_cover_spread_preference(&root, None, FinalCoverSpreadPreference::Off)
            .unwrap();
        spread_db
            .set_singleton_spread_endpoint_preferences(
                &root,
                None,
                SingletonSpreadPlacementPreference::Center.into(),
            )
            .unwrap();
        spread_db
            .set_page_alone_preferences(
                &root,
                None,
                PageAlonePreferences {
                    after_cover: PageAlonePreference::On,
                    last: PageAlonePreference::Off,
                },
            )
            .unwrap();

        let refresh = || {
            run(
                data_dir.clone(),
                vec![ContextRequest {
                    pin_materialization: Default::default(),
                    context_id: ViewerContextId::for_test(0),
                    items_generation: 1,
                    items: Vec::new(),
                    current_rating_key: None,
                    spread_container_path: Some(nested.clone()),
                    spread_container_fallback: Some(root.clone()),
                    spread_changed: true,
                    shift_read: None,
                    old_folder_pin_keys: HashSet::new(),
                    folder_pin_paths: Vec::new(),
                    folder_pin_aliases: Vec::new(),
                }],
                ImportChangedSections {
                    container_state: true,
                    ..Default::default()
                },
                &AtomicBool::new(false),
            )
            .expect("refresh should complete")
            .contexts
            .into_iter()
            .next()
            .and_then(|context| context.container_state)
            .expect("container state should be rebuilt")
        };

        let state = refresh();
        assert_eq!(state.view_trim.state_or_default(), inherited_trim);
        assert_eq!(
            state.final_cover_spread_preference,
            FinalCoverSpreadPreference::Off
        );
        assert_eq!(
            state.singleton_spread_endpoint_preferences,
            SingletonSpreadPlacementPreference::Center
        );
        assert_eq!(
            state.page_alone_preferences,
            PageAlonePreferences {
                after_cover: PageAlonePreference::On,
                last: PageAlonePreference::Off
            }
        );

        spread_db
            .set_final_cover_spread_preference(
                &nested,
                Some(&root),
                FinalCoverSpreadPreference::FollowGlobal,
            )
            .unwrap();
        spread_db
            .set_singleton_spread_endpoint_preferences(
                &nested,
                Some(&root),
                SingletonSpreadPlacementPreference::FollowGlobal.into(),
            )
            .unwrap();
        spread_db
            .set_page_alone_preferences(&nested, Some(&root), PageAlonePreferences::default())
            .unwrap();
        trim_db
            .set_book_state(&nested, Some(&root), Default::default())
            .unwrap();
        let state = refresh();
        assert_eq!(state.view_trim.state_or_default(), Default::default());
        assert_eq!(
            state.final_cover_spread_preference,
            FinalCoverSpreadPreference::FollowGlobal
        );
        assert_eq!(
            state.singleton_spread_endpoint_preferences,
            SingletonSpreadPlacementPreference::FollowGlobal
        );
        assert_eq!(
            state.page_alone_preferences,
            PageAlonePreferences::default()
        );
    }

    #[test]
    fn page_refresh_resets_thumbnails_for_added_and_removed_edit_state() {
        let temp = tempfile::TempDir::new().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let added_key = "c:/pictures/added.jpg".to_string();
        let removed_key = "c:/pictures/removed.jpg".to_string();
        crate::adjustment_db::AdjustmentDb::open_at(&data_dir.join("adjustment.db")).unwrap();
        crate::local_adjust_db::LocalAdjustDb::open_at(&data_dir.join("local_adjust.db")).unwrap();
        crate::export_crop::CropDb::open_at(&data_dir.join("export_crop.db")).unwrap();
        crate::view_trim_db::ViewTrimDb::open_at(&data_dir.join("view_trim.db")).unwrap();
        crate::mask_db::MaskDb::open_at(&data_dir.join("mask.db")).unwrap();
        crate::conceal_db::ConcealDb::open_at(&data_dir.join("conceal.db")).unwrap();
        crate::comic_db::ComicDb::open_at(&data_dir.join("comic.db")).unwrap();
        crate::rotation_db::RotationDb::open_at(&data_dir.join("rotation.db"))
            .unwrap()
            .set_key(&added_key, crate::rotation_db::Rotation::Cw90)
            .unwrap();

        let result = run(
            data_dir,
            vec![ContextRequest {
                pin_materialization: Default::default(),
                context_id: ViewerContextId::for_test(0),
                items_generation: 4,
                items: vec![
                    ItemKey {
                        index: 10,
                        key: added_key,
                        rating: false,
                        tags: false,
                        page: true,
                        had_page_state: false,
                        alternate_page_key: None,
                        container_path: None,
                        video_path: None,
                        video_size: 0,
                    },
                    ItemKey {
                        index: 20,
                        key: removed_key,
                        rating: false,
                        tags: false,
                        page: true,
                        had_page_state: true,
                        alternate_page_key: None,
                        container_path: None,
                        video_path: None,
                        video_size: 0,
                    },
                    ItemKey {
                        index: 30,
                        key: "c:/pictures/unrotated.jpg".to_owned(),
                        rating: false,
                        tags: false,
                        page: true,
                        had_page_state: false,
                        alternate_page_key: None,
                        container_path: None,
                        video_path: None,
                        video_size: 0,
                    },
                ],
                current_rating_key: None,
                spread_container_path: None,
                spread_container_fallback: None,
                spread_changed: true,
                shift_read: None,
                old_folder_pin_keys: HashSet::new(),
                folder_pin_paths: Vec::new(),
                folder_pin_aliases: Vec::new(),
            }],
            ImportChangedSections {
                page_state: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .expect("refresh should complete");
        let page = result.contexts[0].page_state.as_ref().unwrap();
        assert_eq!(page.thumbnail_reset_indices, vec![10, 20]);
        assert_eq!(
            page.rotation_cache.get(&20),
            Some(&crate::rotation_db::Rotation::None)
        );
        assert_eq!(
            page.rotation_cache.get(&30),
            Some(&crate::rotation_db::Rotation::None)
        );
        assert_eq!(
            page.rotation_cache.get(&10),
            Some(&crate::rotation_db::Rotation::Cw90)
        );
    }

    #[test]
    fn worker_restores_folder_aliases_and_reports_video_without_a_remaining_pin() {
        let temp = tempfile::TempDir::new().unwrap();
        let data_dir = temp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let effective = PathBuf::from("c:/books/outer.zip/book/inner");
        let literal = PathBuf::from("c:/books/outer.zip/book");
        let source = crate::folder_thumb_pins::FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "book/inner/cover.jpg".to_string(),
        };
        crate::folder_thumb_pins::FolderThumbPinDb::open_at(&data_dir.join("folder_thumb_pins.db"))
            .unwrap()
            .set(&effective, &source)
            .unwrap();
        // DBは存在するが対象動画の行はない。これはimportでpinが削除された状態と同じ。
        crate::video_pins::VideoPinDb::open_at(&data_dir.join("video_pins.db")).unwrap();
        let video = PathBuf::from("c:/books/movie.mp4");
        let effective_key = crate::path_key::normalize_keep_drive(&effective);
        let literal_key = crate::path_key::normalize_keep_drive(&literal);

        let result = run(
            data_dir,
            vec![ContextRequest {
                pin_materialization: Default::default(),
                context_id: ViewerContextId::for_test(0),
                items_generation: 9,
                items: vec![ItemKey {
                    index: 4,
                    key: crate::path_key::normalize_keep_drive(&video),
                    rating: true,
                    tags: true,
                    page: false,
                    had_page_state: false,
                    alternate_page_key: None,
                    container_path: None,
                    video_path: Some(video.clone()),
                    video_size: 123,
                }],
                current_rating_key: None,
                spread_container_path: None,
                spread_container_fallback: None,
                spread_changed: true,
                shift_read: None,
                old_folder_pin_keys: HashSet::new(),
                folder_pin_paths: vec![effective],
                folder_pin_aliases: vec![(literal_key.clone(), effective_key)],
            }],
            ImportChangedSections {
                thumbnail_pins: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .expect("refresh should complete");

        let context = &result.contexts[0];
        assert_eq!(
            context
                .folder_pin_map
                .as_ref()
                .and_then(|pins| pins.get(&literal_key))
                .map(|pin| &pin.source),
            Some(&source)
        );
        assert!(context.video_pin_blobs.as_ref().unwrap().is_empty());
        assert_eq!(
            context.video_items.as_ref().unwrap(),
            &vec![(4, video, 123)],
            "pin削除でも通常サムネ再生成対象に残す"
        );
    }

    #[test]
    fn spread1430_refresh_skips_unchanged_spread_but_loads_other_container_preferences() {
        let temp = tempfile::tempdir().unwrap();
        let path = PathBuf::from("c:/books/unchanged.zip");
        let db = crate::spread_db::SpreadDb::open_at(&temp.path().join("spread.db")).unwrap();
        db.set_final_cover_spread_preference(
            &path,
            None,
            crate::settings::FinalCoverSpreadPreference::On,
        )
        .unwrap();
        let request = ContextRequest {
            pin_materialization: Default::default(),
            context_id: ViewerContextId::for_test(0),
            items_generation: 1,
            items: Vec::new(),
            current_rating_key: None,
            spread_container_path: Some(path),
            spread_container_fallback: None,
            spread_changed: false,
            shift_read: None,
            old_folder_pin_keys: HashSet::new(),
            folder_pin_paths: Vec::new(),
            folder_pin_aliases: Vec::new(),
        };
        let result = run(
            temp.path().to_path_buf(),
            vec![request],
            ImportChangedSections {
                container_state: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .unwrap();
        let state = result
            .contexts
            .into_iter()
            .next()
            .unwrap()
            .container_state
            .unwrap();
        assert!(state.spread.is_none());
        assert_eq!(
            state.final_cover_spread_preference,
            crate::settings::FinalCoverSpreadPreference::On
        );
    }
}
