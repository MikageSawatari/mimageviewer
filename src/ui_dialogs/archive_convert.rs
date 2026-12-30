//! RAR / 7z / LZH → ZIP 変換の確認・進捗ダイアログ。
//!
//! フロー:
//!   1. グリッドで RAR / 7z / LZH をクリック → `App::request_archive_convert` が
//!      `ArchiveConvertState::Scanning` に遷移し、バックグラウンドで画像エントリを数える。
//!   2. スキャン完了 → `Confirm` フェーズに遷移し、画像数・サイズ見積もりを表示。
//!   3. [ 変換して開く ] → `Converting` フェーズに遷移、変換ワーカーを spawn。
//!   4. 完了 → キャッシュ DB に記録し、`pending_post_convert_nav` にキャッシュ ZIP パスを
//!      セット → 次フレームで通常の ZIP として開く。
//!
//! キャンセルは `Arc<AtomicBool>` を立ててワーカーにシグナルする。ワーカーは
//! 各エントリ境界で検査する。

#![allow(unused_imports)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use eframe::egui;

#[cfg(test)]
mod rar_cache_tests;

use crate::app::App;
use crate::archive_cache::ArchiveCacheDb;
use crate::archive_converter::{
    ArchiveFormat, ArchiveImageSummary, ConvertError, ConvertOptions, ConvertProgress,
    convert_to_zip_with_password, scan_summary_with_password_cancelable,
};

// ──────────────────────────────────────────────────────────────────────
// ステート型
// ──────────────────────────────────────────────────────────────────────

/// スキャン完了 / 変換完了通知用メッセージ。
pub(crate) enum ArchiveConvertMsg {
    ScanDone(Result<ArchiveScanOutcome, ConvertError>),
    /// 変換完了。Ok なら (summary, cached_zip_path, cached_zip_size)
    ConvertDone(Result<(ArchiveImageSummary, PathBuf, i64), ConvertError>),
    SiblingConvertDone(Result<(ArchiveImageSummary, PathBuf, i64), ConvertError>),
}

/// Worker-owned decision after header resolution; UI never looks up a clicked volume's cache.
pub(crate) enum ArchiveScanOutcome {
    Direct {
        source: PathBuf,
    },
    CachedZip {
        source: PathBuf,
        path: PathBuf,
    },
    NeedsConversion {
        source: PathBuf,
        summary: ArchiveImageSummary,
    },
    Rejected {
        message: String,
    },
}

pub(crate) enum ArchiveScanPurpose {
    Open {
        cache_db: Option<Arc<ArchiveCacheDb>>,
        visibility: crate::file_type_visibility::FileTypeVisibility,
    },
    SiblingZip,
}

/// What may happen after this archive state reaches a readable backing archive.
///
/// Bookmark and detached-grid variants carry the same request owner used at dispatch. Keeping
/// this as one typed policy prevents a conversion result from falling back to unowned navigation.
pub(crate) enum ArchiveConvertCompletionPolicy {
    Navigation(crate::app::ViewerContextId),
    MainGridArchive(
        crate::app::ViewerContextId,
        crate::app::MainGridArchiveTransitionIntent,
    ),
    Bookmark(
        crate::app::ViewerContextId,
        crate::bookmark_browser::BookmarkOpenRequestOwner,
    ),
    DetachedGridArchive(
        crate::app::ViewerContextId,
        crate::app::DetachedGridArchiveOpenRequestOwner,
    ),
    StagedHistory(crate::app::ViewerContextId, u64),
    SiblingZip(crate::app::ViewerContextId),
    CollectionNavigation(
        Box<crate::app::collection_navigation::PreparedCollectionPhysicalNavigation>,
    ),
}

impl ArchiveConvertCompletionPolicy {
    pub(crate) fn context(&self) -> crate::app::ViewerContextId {
        match self {
            Self::Navigation(context)
            | Self::SiblingZip(context)
            | Self::MainGridArchive(context, _)
            | Self::Bookmark(context, _)
            | Self::DetachedGridArchive(context, _)
            | Self::StagedHistory(context, _) => *context,
            Self::CollectionNavigation(owner) => owner.context(),
        }
    }

    fn take_from(state: &mut ArchiveConvertState) -> Self {
        let context = state.completion.context();
        std::mem::replace(&mut state.completion, Self::Navigation(context))
    }

    fn is_sibling_zip(&self) -> bool {
        matches!(self, Self::SiblingZip(_))
    }

    pub(crate) fn bookmark_owner(
        &self,
    ) -> Option<&crate::bookmark_browser::BookmarkOpenRequestOwner> {
        match self {
            Self::Bookmark(_, owner) => Some(owner),
            Self::Navigation(_)
            | Self::MainGridArchive(_, _)
            | Self::DetachedGridArchive(_, _)
            | Self::StagedHistory(_, _)
            | Self::SiblingZip(_)
            | Self::CollectionNavigation(_) => None,
        }
    }

    pub(crate) fn detached_grid_archive_owner(
        &self,
    ) -> Option<&crate::app::DetachedGridArchiveOpenRequestOwner> {
        match self {
            Self::DetachedGridArchive(_, owner) => Some(owner),
            Self::Navigation(_)
            | Self::MainGridArchive(_, _)
            | Self::Bookmark(_, _)
            | Self::StagedHistory(_, _)
            | Self::SiblingZip(_)
            | Self::CollectionNavigation(_) => None,
        }
    }

    #[cfg(all(windows, feature = "test-script"))]
    fn starts_new_folder_load_owner(&self) -> bool {
        match self {
            Self::StagedHistory(_, _) | Self::SiblingZip(_) | Self::CollectionNavigation(_) => {
                false
            }
            Self::MainGridArchive(_, intent) => !matches!(
                intent.smart_folder_owner,
                crate::app::SmartGridArchiveOwner::Transition(_)
            ),
            Self::Navigation(_) | Self::Bookmark(_, _) | Self::DetachedGridArchive(_, _) => true,
        }
    }

    fn open_owner(&self) -> Option<crate::app::OpenRequestOwner> {
        match self {
            Self::Navigation(_) => Some(crate::app::OpenRequestOwner::Navigation),
            Self::MainGridArchive(_, intent) => Some(
                crate::app::OpenRequestOwner::MainGridArchive(intent.clone()),
            ),
            Self::Bookmark(_, owner) => Some(crate::app::OpenRequestOwner::Bookmark(owner.clone())),
            Self::DetachedGridArchive(_, _)
            | Self::StagedHistory(_, _)
            | Self::SiblingZip(_)
            | Self::CollectionNavigation(_) => None,
        }
    }
}

impl std::fmt::Debug for ArchiveConvertCompletionPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self {
            Self::Navigation(_) => "Navigation",
            Self::MainGridArchive(..) => "MainGridArchive",
            Self::Bookmark(..) => "Bookmark",
            Self::DetachedGridArchive(..) => "DetachedGridArchive",
            Self::StagedHistory(..) => "StagedHistory",
            Self::SiblingZip(_) => "SiblingZip",
            Self::CollectionNavigation(_) => "CollectionNavigation",
        };
        f.debug_tuple(kind).field(&self.context()).finish()
    }
}

/// 進捗の共有ハンドル。変換ワーカーが書き、UI スレッドが読む。
pub(crate) struct ArchiveConvertProgressShared {
    pub files_done: AtomicU64,
    pub files_total: AtomicU64,
    pub bytes_written: AtomicU64,
}

impl ArchiveConvertProgressShared {
    pub fn new() -> Self {
        Self {
            files_done: AtomicU64::new(0),
            files_total: AtomicU64::new(0),
            bytes_written: AtomicU64::new(0),
        }
    }
}

/// 変換ダイアログのフェーズ。
pub(crate) enum ArchiveConvertPhase {
    /// The worker may continue, but the accepted competing candidate must finish before
    /// this lifecycle can acquire a visible modal. No separate queue or timer owns it.
    WaitingForModal(Box<ArchiveConvertPhase>),
    OpeningCollection {
        backing: CollectionArchiveBacking,
        preflight: crate::app::collection_navigation::PhysicalHistoryPreflight,
    },
    CollectionBackingReady(CollectionArchiveBacking),
    /// 事前スキャン中 (画像数カウント)
    Scanning,
    /// 変換層が再試行可能と判定したパスワード入力待ち
    PasswordRequired {
        message: Option<String>,
        resume: ArchivePasswordResume,
    },
    /// スキャン完了、ユーザーの確認待ち
    Confirm {
        summary: ArchiveImageSummary,
    },
    /// 変換実行中
    Converting {
        progress: Arc<ArchiveConvertProgressShared>,
    },
    /// エラー (ユーザーが閉じるまで表示)
    Error {
        message: String,
    },
}

pub(crate) enum CollectionArchiveBacking {
    Direct(PathBuf),
    Cached(PathBuf),
    Converted(PathBuf),
}

impl CollectionArchiveBacking {
    fn path(&self) -> &PathBuf {
        match self {
            Self::Direct(path) | Self::Cached(path) | Self::Converted(path) => path,
        }
    }
    fn is_converted(&self) -> bool {
        matches!(self, Self::Converted(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchivePasswordResume {
    Scan,
    Convert,
}

#[derive(Clone, Debug)]
pub(crate) struct ArchiveConvertDeferredFullscreen {
    /// Conversion is App-global; only this viewer's close retires its reopen intent.
    pub owner_context: crate::app::ViewerContextId,
    pub reopen: crate::app::DeferredFsReopen,
    pub restore_video_tile: bool,
}

pub(crate) struct ArchiveConvertState {
    pub src_path: PathBuf,
    /// Correlation id owned by the pointer/open request that created this lifecycle.
    pub input_seq: u64,
    pub format: ArchiveFormat,
    pub password: Option<String>,
    pub password_input: String,
    pub phase: ArchiveConvertPhase,
    /// One cancellation owner for the entire scan / password retry / conversion lifecycle.
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<ArchiveConvertMsg>,
    /// 変換完了後にメイン UI がナビゲーションに使うキャッシュ ZIP パス。
    /// `update()` が毎フレーム見に行き、Some なら `load_folder` を呼んでクリアする。
    pub pending_nav: Option<PathBuf>,
    /// Direct-readable RAR path waiting to enter the ZipImage-compatible viewer.
    pub pending_direct_nav: Option<PathBuf>,
    /// Probe flat non-solid RAR before falling back to conversion/cache.
    pub allow_direct_read: bool,
    pub completion: ArchiveConvertCompletionPolicy,
    /// The original open's final presentation intent survives scan, password and conversion.
    pub restore_intent: crate::app::StartupListIntent,
    pub pending_sibling_output: Option<PathBuf>,
    /// この変換完了後に 1 ページ目を自動フルスクリーン表示するか。明示的なオープン
    /// (グリッド Enter / ダブルクリック / ゲームパッド × 設定 ON) のときだけ true。
    /// キャンセル時は state ごと drop されるので stale フラグが残らない。
    pub auto_fullscreen: bool,
    /// Ctrl+↑↓ 等のフルスクリーン横断ナビ中に、確認なしの自動変換を挟んだ場合の
    /// 復帰予約。確認ダイアログ / パスワード入力 / エラーに入ったら破棄する。
    pub deferred_fullscreen: Option<ArchiveConvertDeferredFullscreen>,
    /// true の場合、Scanning のウィンドウを出さず、Confirm を自動通過する。
    /// 変換中の進捗、パスワード入力、エラーは表示する。
    pub suppress_confirm: bool,
    /// Confirm 画面の「次回から表示しない」。変換開始時に設定へ反映する。
    pub suppress_confirm_next_time: bool,
}

impl Drop for ArchiveConvertState {
    fn drop(&mut self) {
        // The state owns every worker in this archive-open lifecycle. Dropping the receiver makes
        // late results inert; setting the same token first also stops scan/convert work itself.
        self.cancel.store(true, Ordering::Relaxed);
    }
}

const RAR_NO_IMAGES_MESSAGE: &str =
    "画像が見つかりません。分割RARの場合は最初のファイルを開いてください。";

fn later_rar_volume_message(first: &std::path::Path) -> String {
    crate::rar_loader::RarVolumeProof::Subsequent {
        first: first.to_path_buf(),
    }
    .rejection_message()
    .expect("subsequent proof has a message")
}

pub(crate) fn spawn_archive_scan(
    src: PathBuf,
    format: ArchiveFormat,
    password: Option<String>,
    purpose: ArchiveScanPurpose,
    input_seq: u64,
    cancel: Arc<AtomicBool>,
) -> mpsc::Receiver<ArchiveConvertMsg> {
    spawn_archive_scan_task(cancel, move |cancel| {
        let check_cancel = || {
            if cancel.load(Ordering::Relaxed) {
                Err(ConvertError::Cancelled)
            } else {
                Ok(())
            }
        };
        check_cancel()?;
        // Refuse header-confirmed subsequent volumes before content scan or cache adoption.
        // Encrypted headers may not expose a volume number: never infer it from the filename.
        if format == ArchiveFormat::Rar {
            match crate::rar_loader::volume_proof(&src) {
                Ok(crate::rar_loader::RarVolumeProof::Subsequent { first }) => {
                    check_cancel()?;
                    crate::logger::log(format!(
                        "archive_open: reject_subsequent_rar src={} first={}",
                        src.display(),
                        first.display(),
                    ));
                    return Ok(ArchiveScanOutcome::Rejected {
                        message: later_rar_volume_message(&first),
                    });
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
                Err(error) => return Err(ConvertError::Archive(error.to_string())),
            }
        }
        check_cancel()?;
        let source = src;
        let mut inspected_summary = None;
        if let ArchiveScanPurpose::Open {
            cache_db,
            visibility,
        } = purpose
        {
            if format == ArchiveFormat::Rar && password.is_none() {
                match crate::rar_loader::inspect_for_direct_read_cancelable_traced(
                    &source,
                    cancel,
                    crate::rar_loader::RarInspectionOrigin::ExplicitOpen,
                    input_seq,
                ) {
                    Ok(inspection) => {
                        check_cancel()?;
                        if inspection.decision == crate::rar_loader::RarDirectReadDecision::Direct {
                            return Ok(ArchiveScanOutcome::Direct { source });
                        }
                        inspected_summary = Some(inspection.summary);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                        return Err(ConvertError::Cancelled);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
                    Err(error) => return Err(ConvertError::Archive(error.to_string())),
                }
            }
            check_cancel()?;
            // Resolve every open's cache on this worker, including internal-book aliases.
            // RAR volume validation and direct-read selection above retain precedence.
            // Keep the DB's actual saved ZIP path without source substitution.
            if let Some(db) = cache_db
                && let Ok(meta) = std::fs::metadata(&source)
                && let Some(path) = db.lookup_with_visibility(
                    &source,
                    crate::ui_helpers::mtime_secs(&meta),
                    meta.len() as i64,
                    &visibility,
                )
            {
                check_cancel()?;
                return Ok(ArchiveScanOutcome::CachedZip { source, path });
            }
        }
        let summary = match inspected_summary {
            Some(summary) => summary,
            None => {
                scan_summary_with_password_cancelable(&source, format, password.as_deref(), cancel)?
            }
        };
        check_cancel()?;
        if format == ArchiveFormat::Rar
            && password.is_some()
            && summary.image_count == 0
            && summary.nested_archive_count == 0
        {
            crate::logger::log(format!(
                "archive_open: rar_scan_no_images_after_password src={} images=0 nested=0",
                source.display(),
            ));
            return Ok(ArchiveScanOutcome::Rejected {
                message: RAR_NO_IMAGES_MESSAGE.to_string(),
            });
        }
        Ok(ArchiveScanOutcome::NeedsConversion { source, summary })
    })
}

fn spawn_archive_scan_task<F>(cancel: Arc<AtomicBool>, task: F) -> mpsc::Receiver<ArchiveConvertMsg>
where
    F: FnOnce(&AtomicBool) -> Result<ArchiveScanOutcome, ConvertError> + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = task(&cancel);
        let _ = tx.send(ArchiveConvertMsg::ScanDone(result));
    });
    rx
}

fn prepare_archive_password_retry(
    state: &mut ArchiveConvertState,
) -> Option<(ArchivePasswordResume, String)> {
    let password = state.password_input.trim().to_string();
    if password.is_empty() {
        return None;
    }
    let resume = match &state.phase {
        ArchiveConvertPhase::PasswordRequired { resume, .. } => *resume,
        _ => ArchivePasswordResume::Scan,
    };
    state.password = Some(password.clone());
    state.password_input.clear();
    Some((resume, password))
}

fn archive_convert_window_suppressed(
    phase: &ArchiveConvertPhase,
    suppress_confirm: bool,
    allow_direct_read: bool,
) -> bool {
    matches!(phase, ArchiveConvertPhase::WaitingForModal(_))
        || matches!(phase, ArchiveConvertPhase::CollectionBackingReady(backing) | ArchiveConvertPhase::OpeningCollection { backing, .. } if !backing.is_converted())
        || (suppress_confirm || allow_direct_read) && matches!(phase, ArchiveConvertPhase::Scanning)
}

fn sibling_zip_path(src: &std::path::Path) -> PathBuf {
    src.with_extension("zip")
}

// ──────────────────────────────────────────────────────────────────────
// App 側 API
// ──────────────────────────────────────────────────────────────────────

impl App {
    /// 有効なキャッシュがあれば ZIP パスを返す。無効 / 未変換なら None。
    pub(crate) fn try_archive_cache_lookup(&self, src: &std::path::Path) -> Option<PathBuf> {
        let db = self.archive_cache_db.as_ref()?;
        let meta = std::fs::metadata(src).ok()?;
        let mtime = crate::ui_helpers::mtime_secs(&meta);
        let size = meta.len() as i64;
        db.lookup_with_visibility(src, mtime, size, &self.settings.file_type_visibility)
    }

    /// 変換済みアーカイブを開く。`src` は元 (RAR/7z/LZH)、`cached_zip` は
    /// 変換済み ZIP のパス。キャッシュ ZIP を load_folder し、その後
    /// `archive_source_override` / `address` を元パスに書き戻す。
    ///
    /// Enter / ダブルクリックのキャッシュヒット経路で使う。変換直後の
    /// pending_nav 経路は `service_archive_convert` 内で直接処理する
    /// (そちらは `archive_convert` のライフサイクルと絡むため)。
    /// `auto_fullscreen` は **明示的なオープン** (グリッド Enter / ダブルクリック /
    /// ゲームパッド / 起動引数・SendTo × 設定 ON) のときだけ true。履歴の戻る/進む・アドレスバー経由の
    /// `load_folder_or_convert_archive` からは false で呼び、ZIP/PDF と挙動を揃える
    /// (ZIP/PDF も明示オープン時のみ自動フルスクリーン)。`load_folder(cache_zip)` →
    /// `load_zip_as_folder` が同フレームで `pending_auto_fs_open` を消化するので stale 化しない。
    pub(crate) fn open_archive_via_cache(
        &mut self,
        src: PathBuf,
        cached_zip: PathBuf,
        auto_fullscreen: bool,

        restore_intent: crate::app::StartupListIntent,
    ) -> bool {
        self.open_archive_via_cache_owned(
            src,
            cached_zip,
            auto_fullscreen,
            crate::app::OpenRequestOwner::Navigation,
            restore_intent,
        )
    }

    pub(crate) fn open_archive_via_cache_owned(
        &mut self,
        src: PathBuf,
        cached_zip: PathBuf,
        auto_fullscreen: bool,
        owner: crate::app::OpenRequestOwner,

        restore_intent: crate::app::StartupListIntent,
    ) -> bool {
        self.open_archive_via_cache_owned_with_root_grid_authority(
            src,
            cached_zip,
            auto_fullscreen,
            owner,
            restore_intent,
            None,
        )
    }

    pub(crate) fn open_archive_via_cache_with_root_grid_authority(
        &mut self,
        src: PathBuf,
        cached_zip: PathBuf,
        auto_fullscreen: bool,
        restore_intent: crate::app::StartupListIntent,
        authority: Option<Box<crate::app::archive_root_list_fallback::RootListAuthority>>,
    ) -> bool {
        self.open_archive_via_cache_owned_with_root_grid_authority(
            src,
            cached_zip,
            auto_fullscreen,
            crate::app::OpenRequestOwner::Navigation,
            restore_intent,
            authority,
        )
    }

    fn open_archive_via_cache_owned_with_root_grid_authority(
        &mut self,
        src: PathBuf,
        cached_zip: PathBuf,
        auto_fullscreen: bool,
        owner: crate::app::OpenRequestOwner,
        restore_intent: crate::app::StartupListIntent,
        authority: Option<Box<crate::app::archive_root_list_fallback::RootListAuthority>>,
    ) -> bool {
        if let crate::app::OpenRequestOwner::DetachedGridArchive(detached_owner) = &owner {
            crate::logger::log(format!(
                "[detached-grid-archive] reject main cache navigation id={} source={} cache={}",
                detached_owner.request_id,
                src.display(),
                cached_zip.display()
            ));
            return false;
        }
        if let crate::app::OpenRequestOwner::Bookmark(bookmark_owner) = &owner
            && !self.bookmark_open_owner_is_current(bookmark_owner)
        {
            return false;
        }
        if matches!(
            &owner,
            crate::app::OpenRequestOwner::MainGridArchive(intent)
                if matches!(intent.smart_folder_owner, crate::app::SmartGridArchiveOwner::Transition(_))
        ) {
            return self.supply_smart_archive_load_alias(&cached_zip, &owner);
        }
        if auto_fullscreen {
            self.pending_auto_fs_open = true;
        }
        let transition_owner = owner.clone();
        // load_folder(cache_zip) は load_folder_with_scan のクリアで履歴 / ブックマーク一覧の
        // 戻り先予約を落とす (cache_zip != 元アーカイブのため)。元アーカイブから開いた
        // viewer なら、override と同じく予約も元パスへ復元する。
        let restore_reading_history = self
            .reading_history_return_from
            .as_ref()
            .filter(|from| crate::folder_tree::path_eq(&from.container, &src))
            .cloned();
        let restore_bookmark_view = self
            .bookmark_view_state
            .as_ref()
            .filter(|state| {
                state
                    .target()
                    .is_some_and(|target| target.matches_loaded_container(&src))
            })
            .cloned();
        self.transition_favorite_view_for_path(Some(&src));
        let load_accepted = self.load_folder_with_scan_owned_and_root_grid_authority(
            cached_zip.clone(),
            None,
            owner,
            crate::app::StartupListIntent::InternalHydration(Box::new(restore_intent.clone())),
            authority,
            crate::app::PhysicalSourceKind::ContainerFile,
        );
        if !load_accepted {
            self.abort_smart_archive_open_for_owner(&transition_owner);
            let current = self.effective_folder();
            self.transition_favorite_view_for_path(current.as_deref());
            return false;
        }
        // load が ★固定 (snapshot lock) の範囲外ガード等でブロックされると current_folder は
        // 変わらない (load_zip_as_folder が current_folder = cache_zip を同期セットする前に
        // return するため)。その場合は override / address / recent を更新しない
        // (current_folder は元の場所のまま override だけ範囲外アーカイブを指す不整合を防ぐ、
        // Codex P1)。戻り値でブロックを呼び出し側にも伝える。
        if !self
            .current_folder
            .as_ref()
            .is_some_and(|cur| crate::folder_tree::path_eq(cur, &cached_zip))
        {
            let current = self.effective_folder();
            self.transition_favorite_view_for_path(current.as_deref());
            return false;
        }
        self.address = src.to_string_lossy().to_string();
        // 検索 (Ctrl+G / Ctrl+S) 中は recent_folders を一切変更しない
        // (remember_recent_folder 自体もガード済みだが、retain も検索中は走らせない)。
        if !(self.global_search.active || self.favsearch.active) {
            self.forget_recent_folder(&cached_zip);
            self.remember_recent_folder(&src);
        }
        self.update_active_quick_folder_target(&src);
        if let Some(return_to) = restore_reading_history {
            self.reading_history_return_from = Some(return_to);
        }
        if let Some(state) = restore_bookmark_view {
            self.bookmark_view_state = Some(state);
        }
        self.archive_source_override = Some(src.clone());
        self.transition_favorite_view_for_path(Some(&src));
        self.commit_main_grid_archive_transition(&transition_owner);
        self.finish_converted_archive_list_open(&cached_zip, restore_intent);
        true
    }

    /// Cache hydration materializes the original ZIP prefix but cannot commit before the
    /// logical source and surface owner are installed.
    /// Move the original intent into the already-owned enumeration, or finish its synchronous
    /// adoption after the source-facing tail. No independent pending restore state is created.
    fn finish_converted_archive_list_open(
        &mut self,
        cached_zip: &std::path::Path,
        restore_intent: crate::app::StartupListIntent,
    ) {
        if let Some(pending) = self.zip_enumerate_pending.as_mut()
            && crate::folder_tree::path_eq(&pending.zip_path, cached_zip)
        {
            pending.presentation =
                crate::app::ZipEnumerationPresentation::Existing(restore_intent.for_book());
        } else if self
            .current_folder
            .as_ref()
            .is_some_and(|current| crate::folder_tree::path_eq(current, cached_zip))
            && self
                .zip_nav
                .as_ref()
                .is_some_and(|nav| crate::folder_tree::path_eq(&nav.tree.zip_path, cached_zip))
        {
            // A synchronous enumerate error installs an empty failure surface without a ZIP
            // navigation tree. Only a proven materialization may finish a semantic adoption.
            self.finish_main_list_open(restore_intent.for_book());
        }
    }

    /// Complete only the source-facing half of a Smart Folder archive open. The common visible
    /// install already set `current_folder` to the cache ZIP and the logical source override;
    /// this request carries the effects that the async early return deliberately deferred.
    pub(crate) fn commit_smart_folder_archive_source(
        &mut self,
        commit: crate::app::SmartFolderArchiveCommit,
    ) {
        if !self
            .current_folder
            .as_ref()
            .is_some_and(|current| crate::folder_tree::path_eq(current, &commit.cache_path))
            || !self
                .archive_source_override
                .as_ref()
                .is_some_and(|source| crate::folder_tree::path_eq(source, &commit.source_path))
        {
            return;
        }
        let source = commit.source_path;
        self.address = source.to_string_lossy().to_string();
        if !(self.global_search.active || self.favsearch.active) {
            self.forget_recent_folder(&commit.cache_path);
            self.remember_recent_folder(&source);
        }
        self.update_active_quick_folder_target(&source);
        if let Some(return_to) = commit.restore_reading_history {
            self.reading_history_return_from = Some(return_to);
        }
        if let Some(state) = commit.restore_bookmark_view {
            self.bookmark_view_state = Some(state);
        }
        self.commit_main_grid_archive_transition(&commit.owner);
    }

    /// 変換ダイアログを開始する (スキャン fase から)。
    /// 既に別のダイアログが動作中なら無視 (二重起動防止)。
    pub(crate) fn request_archive_convert(
        &mut self,
        src: PathBuf,
        format: ArchiveFormat,
        auto_fullscreen: bool,
        restore_intent: crate::app::StartupListIntent,
    ) -> bool {
        // The only caller offers conversion after a ZIP owner has already loaded its list.
        // This scan continues that owner, unlike request_archive_convert_owned below.
        self.request_archive_open_with_completion(
            src,
            format,
            auto_fullscreen,
            ArchiveConvertCompletionPolicy::Navigation(self.archive_convert_context_id()),
            restore_intent,
        )
    }

    pub(crate) fn request_archive_convert_owned(
        &mut self,
        src: PathBuf,
        format: ArchiveFormat,
        auto_fullscreen: bool,
        owner: crate::app::OpenRequestOwner,
        restore_intent: crate::app::StartupListIntent,
    ) -> bool {
        if self.settings.archive_file_handling_ignores_convertible() {
            return false;
        }
        if self.archive_convert.is_some() || self.batch_convert.is_some() {
            return false;
        }
        let Some(context) = self.archive_convert_context_for_open_owner(&owner) else {
            return false;
        };
        let completion = match owner {
            crate::app::OpenRequestOwner::Navigation => {
                ArchiveConvertCompletionPolicy::Navigation(context)
            }
            crate::app::OpenRequestOwner::CollectionGridPhysical(_) => {
                debug_assert!(
                    false,
                    "convertible collection items use MainGridArchive owner"
                );
                ArchiveConvertCompletionPolicy::Navigation(self.archive_convert_context_id())
            }
            crate::app::OpenRequestOwner::RatingPhysical(_) => {
                debug_assert!(false, "convertible Rating items use MainGridArchive owner");
                ArchiveConvertCompletionPolicy::Navigation(self.archive_convert_context_id())
            }
            crate::app::OpenRequestOwner::QuickFolderSwitch(_) => {
                debug_assert!(false, "quick-folder switch preflights convertible archives");
                ArchiveConvertCompletionPolicy::Navigation(self.archive_convert_context_id())
            }
            crate::app::OpenRequestOwner::MainGridArchive(intent) => {
                ArchiveConvertCompletionPolicy::MainGridArchive(context, intent)
            }
            crate::app::OpenRequestOwner::Bookmark(owner) => {
                ArchiveConvertCompletionPolicy::Bookmark(context, owner)
            }
            crate::app::OpenRequestOwner::DetachedGridArchive(owner) => {
                ArchiveConvertCompletionPolicy::DetachedGridArchive(context, owner)
            }
        };
        #[cfg(all(windows, feature = "test-script"))]
        let count_intent = completion
            .starts_new_folder_load_owner()
            .then(|| restore_intent.clone());
        let started = self.request_archive_open_with_completion(
            src,
            format,
            auto_fullscreen,
            completion,
            restore_intent,
        );
        #[cfg(all(windows, feature = "test-script"))]
        if started && let Some(intent) = count_intent {
            self.test_script_record_folder_load_owner(&intent);
        }
        started
    }

    pub(crate) fn request_archive_open_with_completion(
        &mut self,
        src: PathBuf,
        format: ArchiveFormat,
        auto_fullscreen: bool,
        completion: ArchiveConvertCompletionPolicy,
        restore_intent: crate::app::StartupListIntent,
    ) -> bool {
        if self.settings.archive_file_handling_ignores_convertible() {
            return false;
        }
        if self.archive_convert.is_some() || self.batch_convert.is_some() {
            return false;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let rx = spawn_archive_scan(
            src.clone(),
            format,
            None,
            ArchiveScanPurpose::Open {
                cache_db: self.archive_cache_db.clone(),
                visibility: self.settings.file_type_visibility.clone(),
            },
            self.input_seq,
            Arc::clone(&cancel),
        );
        let suppress_confirm = self.settings.archive_convert_suppresses_confirm();
        self.archive_convert = Some(Box::new(ArchiveConvertState {
            src_path: src,
            input_seq: self.input_seq,
            format,
            password: None,
            password_input: String::new(),
            phase: ArchiveConvertPhase::Scanning,
            cancel,
            rx,
            pending_nav: None,
            pending_direct_nav: None,
            allow_direct_read: format == ArchiveFormat::Rar,
            completion,
            pending_sibling_output: None,
            restore_intent,
            auto_fullscreen,
            deferred_fullscreen: None,
            suppress_confirm,
            suppress_confirm_next_time: false,
        }));
        self.retire_archive_competing_dfs();
        self.defer_archive_visible_phase_if_needed();
        true
    }

    /// Probe a RAR on the scan worker and open it directly when eligible.
    /// Header-resolved sources share the worker-owned Direct / cache / conversion decision.
    pub(crate) fn request_rar_open_owned(
        &mut self,
        src: PathBuf,
        auto_fullscreen: bool,
        owner: crate::app::OpenRequestOwner,
        restore_intent: crate::app::StartupListIntent,
    ) -> bool {
        self.request_archive_convert_owned(
            src,
            ArchiveFormat::Rar,
            auto_fullscreen,
            owner,
            restore_intent,
        )
    }

    pub(crate) fn request_explicit_zip_convert(
        &mut self,
        src: PathBuf,
        format: ArchiveFormat,
    ) -> bool {
        if self.archive_convert.is_some() || format == ArchiveFormat::Zip {
            return false;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let rx = spawn_archive_scan(
            src.clone(),
            format,
            None,
            ArchiveScanPurpose::SiblingZip,
            self.input_seq,
            Arc::clone(&cancel),
        );
        self.archive_convert = Some(Box::new(ArchiveConvertState {
            src_path: src,
            input_seq: self.input_seq,
            format,
            password: None,
            password_input: String::new(),
            phase: ArchiveConvertPhase::Scanning,
            cancel,
            rx,
            pending_nav: None,
            pending_direct_nav: None,
            allow_direct_read: false,
            completion: ArchiveConvertCompletionPolicy::SiblingZip(
                self.archive_convert_context_id(),
            ),
            restore_intent: crate::app::StartupListIntent::PreservePresentation,
            pending_sibling_output: None,
            auto_fullscreen: false,
            deferred_fullscreen: None,
            suppress_confirm: false,
            suppress_confirm_next_time: false,
        }));
        self.retire_archive_competing_dfs();
        self.defer_archive_visible_phase_if_needed();
        true
    }

    fn defer_archive_visible_phase_if_needed(&mut self) {
        if !self.archive_convert_dialog_visible() || self.archive_convert_may_promote_for_owner() {
            return;
        }
        if let Some(state) = self.archive_convert.as_mut() {
            let phase = std::mem::replace(&mut state.phase, ArchiveConvertPhase::Scanning);
            state.phase = ArchiveConvertPhase::WaitingForModal(Box::new(phase));
        }
    }

    fn promote_archive_convert_modal(&mut self) -> bool {
        if !self.archive_convert_may_promote() {
            return false;
        }
        let Some(state) = self.archive_convert.as_mut() else {
            return false;
        };
        let phase = std::mem::replace(&mut state.phase, ArchiveConvertPhase::Scanning);
        let promoted = matches!(phase, ArchiveConvertPhase::WaitingForModal(_));
        state.phase = match phase {
            ArchiveConvertPhase::WaitingForModal(next) => *next,
            other => other,
        };
        let auto_convert =
            state.suppress_confirm && matches!(state.phase, ArchiveConvertPhase::Confirm { .. });
        let response_wait = matches!(
            state.phase,
            ArchiveConvertPhase::PasswordRequired { .. } | ArchiveConvertPhase::Error { .. }
        ) || !state.suppress_confirm
            && matches!(state.phase, ArchiveConvertPhase::Confirm { .. });
        if promoted && response_wait {
            self.clear_archive_convert_deferred_fullscreen();
        }
        if auto_convert {
            self.start_archive_convert();
        }
        promoted && response_wait
    }

    /// 背面入力を止める実ダイアログが現在表示されるか。
    ///
    /// 確認なし変換の走査中は state 自体は存在するが Window は描画しないため、
    /// `archive_convert.is_some()` だけで判定すると変換中の一覧操作まで塞いでしまう。
    pub(crate) fn archive_convert_dialog_visible(&self) -> bool {
        self.archive_convert.as_ref().is_some_and(|state| {
            !archive_convert_window_suppressed(
                &state.phase,
                state.suppress_confirm,
                state.allow_direct_read,
            )
        })
    }

    /// Resume retained viewer deadlines through the next ROOT service/render pass,
    /// including when a late UI response releases admission after viewer rendering.
    fn wake_root_after_archive_modal_release(
        &self,
        was_visible: bool,
        ctx: Option<&egui::Context>,
    ) {
        if !was_visible || self.archive_convert_dialog_visible() {
            return;
        }
        let Some(ctx) = ctx.or(self.edit_preview_repaint_ctx.as_ref()) else {
            return;
        };
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    pub(crate) fn clear_archive_convert_deferred_fullscreen(&mut self) {
        let Some(context) = self
            .archive_convert
            .as_ref()
            .map(|state| state.completion.context())
        else {
            return;
        };
        let _ = self.with_archive_convert_context(context, |app| {
            app.clear_archive_convert_deferred_fullscreen_in_context();
        });
    }

    fn clear_archive_convert_deferred_fullscreen_in_context(&mut self) {
        let retired_collection_lock = self.archive_convert.as_mut().is_some_and(|state| {
            let response_wait = matches!(
                state.phase,
                ArchiveConvertPhase::PasswordRequired { .. } | ArchiveConvertPhase::Error { .. }
            ) || !state.suppress_confirm
                && matches!(state.phase, ArchiveConvertPhase::Confirm { .. });
            if response_wait
                && let ArchiveConvertCompletionPolicy::CollectionNavigation(owner) =
                    &mut state.completion
            {
                owner.retire_fullscreen_reopen()
            } else {
                false
            }
        });
        let had_deferred = self
            .archive_convert
            .as_mut()
            .and_then(|state| {
                // Requested display is owned by this accepted open, including while its
                // response-waiting dialog is visible. Ordinary traversal still retires its
                // optional fullscreen reopen on the existing confirmation boundary.
                if state
                    .deferred_fullscreen
                    .as_ref()
                    .is_some_and(|deferred| deferred.reopen.viewer_adoption.requests_viewer())
                {
                    None
                } else {
                    state.deferred_fullscreen.take()
                }
            })
            .is_some();
        if had_deferred || retired_collection_lock {
            self.release_fs_nav_lock();
        }
    }

    pub(crate) fn archive_convert_owns_bookmark_request(
        &self,
        request_id: crate::bookmark_browser::BookmarkOpenRequestId,
    ) -> bool {
        self.archive_convert
            .as_ref()
            .and_then(|state| state.completion.bookmark_owner())
            .is_some_and(|owner| owner.request_id == request_id)
    }

    pub(crate) fn cancel_archive_convert_for_bookmark_request(
        &mut self,
        request_id: crate::bookmark_browser::BookmarkOpenRequestId,
    ) -> bool {
        if !self.archive_convert_owns_bookmark_request(request_id) {
            return false;
        }
        self.finish_archive_convert_terminal("archive_bookmark_cancelled", false, None)
            .is_some()
    }

    /// Cancel only the conversion/probe whose typed completion owns this detached loading
    /// session.  A sibling detached reader (or a later request reusing neither lease nor owner)
    /// is left untouched.
    #[cfg(windows)]
    pub(crate) fn cancel_archive_convert_for_detached_loading_lease(
        &mut self,
        lease: crate::app::DetachedSessionLease,
        reason: &'static str,
    ) -> bool {
        let bookmark = self
            .archive_convert
            .as_ref()
            .and_then(|state| state.completion.bookmark_owner())
            .filter(|owner| owner.detached_lease == Some(lease))
            .map(|owner| owner.request_id);
        if let Some(id) = bookmark {
            return self.cancel_archive_convert_for_bookmark_request(id);
        }
        let owns = self
            .archive_convert
            .as_ref()
            .and_then(|state| state.completion.detached_grid_archive_owner())
            .is_some_and(|owner| owner.lease == lease);
        owns && self.cancel_archive_convert_for_navigation(reason)
    }

    /// A new navigation owns the visible context and supersedes any archive dialog/worker.
    /// Same-folder refreshes are not navigation and intentionally keep the dialog alive.
    pub(crate) fn cancel_archive_convert_for_navigation_to(
        &mut self,
        path: &std::path::Path,
        reason: &'static str,
    ) -> bool {
        if self.archive_convert_dialog_visible()
            || self.archive_convert.is_none()
            || self
                .current_folder
                .as_ref()
                .is_some_and(|current| crate::folder_tree::path_eq(current, path))
        {
            return false;
        }
        self.cancel_archive_convert_for_navigation(reason)
    }

    pub(crate) fn cancel_archive_convert_for_navigation(&mut self, reason: &'static str) -> bool {
        self.finish_archive_convert_terminal(reason, false, None)
            .is_some()
    }

    /// Ending a viewer presentation retires only its automatic reopen authority.
    /// The owning context can still adopt the archive as a list; context/window
    /// retirement uses `cancel_archive_convert_for_context` instead.
    pub(crate) fn retire_archive_convert_viewer_reopen_for_context(
        &mut self,
        context: crate::app::ViewerContextId,
    ) {
        let Some(state) = self
            .archive_convert
            .as_mut()
            .filter(|state| state.completion.context() == context)
        else {
            return;
        };
        if state
            .deferred_fullscreen
            .as_ref()
            .is_some_and(|deferred| deferred.owner_context == context)
        {
            state.deferred_fullscreen = None;
        }
        if let ArchiveConvertCompletionPolicy::CollectionNavigation(owner) = &mut state.completion {
            owner.retire_fullscreen_reopen();
        }
        // The viewer-close sequence owns its lock/holdover terminal. In particular,
        // retiring an at-rest presentation must not release the mounted sibling's.
    }

    pub(crate) fn cancel_archive_convert_for_context(
        &mut self,
        context: crate::app::ViewerContextId,
        reason: &'static str,
    ) {
        if self
            .archive_convert
            .as_ref()
            .is_some_and(|state| state.completion.context() == context)
        {
            self.finish_archive_convert_terminal(reason, false, None);
        }
    }

    /// Sole state-taking boundary. Every terminal is dispatched inside its owning context;
    /// callers consuming a successful backing retain the same request and reopen authority.
    fn finish_archive_convert_terminal(
        &mut self,
        reason: &'static str,
        success: bool,
        ctx: Option<&egui::Context>,
    ) -> Option<Box<ArchiveConvertState>> {
        let was_visible = self.archive_convert_dialog_visible();
        let mut state = self.archive_convert.take()?;
        state.cancel.store(true, Ordering::Relaxed);
        self.wake_root_after_archive_modal_release(was_visible, ctx);
        if success {
            return Some(state);
        }
        let context = state.completion.context();
        crate::logger::log(format!(
            "archive transition terminal reason={reason} source={}",
            state.src_path.display()
        ));
        let _ = self.with_archive_convert_context(context, |app| {
            if let Some(ctx) = ctx {
                if let Some(adoption) = app.archive_conversion_viewer_adoption(
                    &state.completion,
                    state
                        .deferred_fullscreen
                        .as_ref()
                        .map(|deferred| deferred.reopen.viewer_adoption),
                ) {
                    #[cfg(windows)]
                    if matches!(state.phase, ArchiveConvertPhase::Error { .. }) {
                        app.foreground_external_view_error_terminal(adoption, ctx);
                    } else {
                        app.foreground_external_view_terminal(adoption, ctx);
                    }
                    #[cfg(not(windows))]
                    let _ = (adoption, ctx);
                }
            }
            if let ArchiveConvertCompletionPolicy::StagedHistory(_, id) = &state.completion {
                app.abort_staged_history_archive_conversion(*id);
            }
            if let ArchiveConvertCompletionPolicy::CollectionNavigation(owner) = &state.completion {
                owner.cancel(app);
            }
            if let Some(owner) = state.completion.open_owner() {
                app.abort_smart_archive_open_for_owner(&owner);
            }
            if let Some(owner) = state.completion.bookmark_owner() {
                app.cancel_bookmark_open_request(owner.request_id, reason);
            }
            if let Some(owner) = state.completion.detached_grid_archive_owner() {
                app.cancel_detached_grid_archive_open_owner(owner, reason);
            }
            if state.deferred_fullscreen.take().is_some() {
                app.release_fs_nav_lock();
            }
        });
        Some(state)
    }

    /// Remote acquisition retires requests that can later navigate a local viewer. A sibling
    /// ZIP conversion only writes its output and does not own a local open.
    pub(crate) fn cancel_archive_view_open_for_remote_session(&mut self) -> bool {
        if !self
            .archive_convert
            .as_ref()
            .is_some_and(|state| !state.completion.is_sibling_zip())
        {
            return false;
        }
        self.cancel_archive_convert_for_navigation("remote_session_acquired")
    }

    pub(crate) fn cancel_detached_grid_archive_open_for_replacement(
        &mut self,
        reason: &'static str,
    ) -> bool {
        if !self
            .archive_convert
            .as_ref()
            .is_some_and(|state| state.completion.detached_grid_archive_owner().is_some())
        {
            return false;
        }
        self.cancel_archive_convert_for_navigation(reason)
    }

    fn discard_stale_archive_bookmark_request(&mut self) -> bool {
        let owner = self
            .archive_convert
            .as_ref()
            .and_then(|state| state.completion.bookmark_owner())
            .cloned();
        let Some(owner) = owner else {
            return false;
        };
        if self.bookmark_open_owner_is_current(&owner) {
            return false;
        }
        self.cancel_bookmark_open_request(owner.request_id, "archive_owner_stale")
    }

    fn discard_stale_main_grid_archive_request(&mut self) -> bool {
        let owner = self
            .archive_convert
            .as_ref()
            .and_then(|state| state.completion.open_owner());
        let Some(owner @ crate::app::OpenRequestOwner::MainGridArchive(_)) = owner else {
            return false;
        };
        if self.main_grid_archive_transition_is_current(&owner) {
            return false;
        }
        self.cancel_archive_convert_for_navigation("main_grid_archive_owner_stale")
    }

    /// ROOT の service 段で毎フレーム一度だけ、結果回収と採用を行う。
    pub(crate) fn service_archive_convert(&mut self, ctx: &egui::Context) -> bool {
        let Some(context) = self
            .archive_convert
            .as_ref()
            .map(|state| state.completion.context())
        else {
            return false;
        };
        self.with_archive_convert_context(context, |app| {
            app.service_archive_convert_in_context(ctx)
        })
        .unwrap_or_else(|| {
            self.finish_archive_convert_terminal("archive_owner_context_closed", false, None);
            false
        })
    }

    fn service_archive_convert_in_context(&mut self, ctx: &egui::Context) -> bool {
        let was_error = self
            .archive_convert
            .as_ref()
            .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::Error { .. }));
        let response_wait_entered = self.service_archive_convert_owner(ctx);
        // One service boundary includes scan/conversion messages, automatic startup,
        // and the final cache check. Report a new error once, after owner validation.
        response_wait_entered || (!was_error && self.archive_external_error_waiting())
    }

    fn archive_external_error_waiting(&self) -> bool {
        self.archive_convert.as_ref().is_some_and(|state| {
            matches!(state.phase, ArchiveConvertPhase::Error { .. })
                && self
                    .archive_conversion_viewer_adoption(
                        &state.completion,
                        state
                            .deferred_fullscreen
                            .as_ref()
                            .map(|deferred| deferred.reopen.viewer_adoption),
                    )
                    .is_some_and(crate::app::ViewerOpenAdoption::requests_viewer)
        })
    }

    fn service_collection_archive_backing(&mut self, ctx: &egui::Context) -> bool {
        use crate::app::collection_navigation::{
            PhysicalHistoryPreflightPayload, PhysicalHistoryPreflightPoll,
        };
        if !self.archive_convert.as_ref().is_some_and(|state| {
            matches!(
                state.completion,
                ArchiveConvertCompletionPolicy::CollectionNavigation(_)
            )
        }) {
            return false;
        }
        if self.activation_open_resolve_holds_prior_completion()
            || self
                .archive_convert
                .as_ref()
                .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::WaitingForModal(_)))
        {
            return true;
        }
        let ready = self.archive_convert.as_ref().is_some_and(|state| {
            matches!(state.phase, ArchiveConvertPhase::CollectionBackingReady(_))
        });
        if ready {
            let state = self.archive_convert.as_mut().unwrap();
            let ArchiveConvertPhase::CollectionBackingReady(backing) =
                std::mem::replace(&mut state.phase, ArchiveConvertPhase::Scanning)
            else {
                unreachable!()
            };
            match self.start_collection_archive_backing_preflight(backing.path().clone()) {
                Ok(preflight) => {
                    self.archive_convert.as_mut().unwrap().phase =
                        ArchiveConvertPhase::OpeningCollection { backing, preflight }
                }
                Err(error) => {
                    self.archive_convert.as_mut().unwrap().phase =
                        ArchiveConvertPhase::Error { message: error };
                    self.defer_archive_visible_phase_if_needed();
                    if self.archive_convert_dialog_visible() {
                        self.clear_archive_convert_deferred_fullscreen();
                    }
                    return true;
                }
            }
        }
        let result = match self.archive_convert.as_mut().map(|state| &mut state.phase) {
            Some(ArchiveConvertPhase::OpeningCollection { preflight, backing }) => {
                Some((preflight.poll(), backing.path().clone()))
            }
            _ => None,
        };
        let Some((result, backing)) = result else {
            return false;
        };
        match result {
            PhysicalHistoryPreflightPoll::Pending => ctx.request_repaint(),
            PhysicalHistoryPreflightPoll::Failed(error) => {
                self.archive_convert.as_mut().unwrap().phase =
                    ArchiveConvertPhase::Error { message: error };
                self.defer_archive_visible_phase_if_needed();
                if self.archive_convert_dialog_visible() {
                    self.clear_archive_convert_deferred_fullscreen();
                }
            }
            PhysicalHistoryPreflightPoll::Ready(payload) => {
                let (payload, backing) = match payload {
                    PhysicalHistoryPreflightPayload::ZipCached {
                        enumeration,
                        backing_path,
                    } => (
                        PhysicalHistoryPreflightPayload::Zip(enumeration),
                        backing_path,
                    ),
                    payload => (payload, backing),
                };
                let mut state = self
                    .finish_archive_convert_terminal("collection_archive_ready", true, Some(ctx))
                    .unwrap();
                let completion = ArchiveConvertCompletionPolicy::take_from(&mut state);
                if let ArchiveConvertCompletionPolicy::CollectionNavigation(owner) = completion {
                    self.adopt_collection_archive_navigation(owner, backing, payload, ctx);
                }
            }
        }
        true
    }

    fn service_archive_convert_owner(&mut self, ctx: &egui::Context) -> bool {
        if self.remote_session_blocks_local_control()
            && self.cancel_archive_view_open_for_remote_session()
        {
            return false;
        }
        if self.discard_stale_staged_history_archive_conversion() {
            return false;
        }
        if self.discard_stale_main_grid_archive_request() {
            return false;
        }
        if self.discard_stale_archive_bookmark_request() {
            return false;
        }
        if self.archive_convert.is_some() && !self.archive_convert_owner_is_current() {
            self.finish_archive_convert_terminal("archive_owner_stale", false, Some(ctx));
            return false;
        }
        let promoted_response_wait = self.promote_archive_convert_modal();
        // 先にメッセージ処理 (ステート遷移)
        let response_wait_entered =
            self.poll_archive_convert_messages(ctx) || promoted_response_wait;
        let response_wait_entered = self.promote_archive_convert_modal() || response_wait_entered;
        if self.service_collection_archive_backing(ctx) {
            return response_wait_entered;
        }

        if self.discard_stale_main_grid_archive_request() {
            return false;
        }
        if self.discard_stale_archive_bookmark_request() {
            return false;
        }

        // Keep polling and rendering progress while a snapshot-gated Activation resolves, but
        // hold every completion payload in the typed archive state until admission decides
        // which owner may navigate the visible surface.
        let hold_navigation_completion = self.activation_open_resolve_holds_prior_completion();
        if !hold_navigation_completion
            && self
                .archive_convert
                .as_ref()
                .is_some_and(|state| state.pending_direct_nav.is_some())
        {
            let mut state = self
                .finish_archive_convert_terminal("archive_direct_ready", true, Some(ctx))
                .expect("direct archive navigation state must exist");
            let src = state
                .pending_direct_nav
                .take()
                .expect("direct archive path must exist");
            let input_seq = state.input_seq;
            let auto_fs = state.auto_fullscreen;
            let deferred = state.deferred_fullscreen.take();
            let mut completion = ArchiveConvertCompletionPolicy::take_from(&mut state);
            let restore_intent = state.restore_intent.clone();
            drop(state);
            if let ArchiveConvertCompletionPolicy::StagedHistory(_, request_id) = &completion {
                self.complete_staged_history_archive_conversion(*request_id, src);
                ctx.request_repaint();
                return response_wait_entered;
            }
            if crate::perf::is_enabled() {
                let archive_key = crate::path_key::normalize_keep_drive(&src);
                crate::perf::event(
                    "archive",
                    "pending_direct_nav_consume",
                    Some(&archive_key),
                    input_seq,
                    &[],
                );
            }
            if let ArchiveConvertCompletionPolicy::DetachedGridArchive(_, owner) = &mut completion {
                #[cfg(windows)]
                let outcome =
                    self.open_converted_grid_archive_in_detached_context(ctx, src.clone(), owner);
                #[cfg(not(windows))]
                let outcome = crate::app::DetachedGridArchiveOpenOutcome::Cancelled(
                    "archive_detached_not_supported",
                );
                if deferred.is_some() {
                    self.release_fs_nav_lock();
                }
                self.finish_detached_grid_archive_open(
                    owner,
                    outcome,
                    "archive_detached_direct_open_failed",
                );
                return response_wait_entered;
            }
            if let ArchiveConvertCompletionPolicy::Bookmark(_, owner) = &completion {
                if !self.bookmark_open_owner_is_current(owner) {
                    self.cancel_bookmark_open_request(
                        owner.request_id,
                        "archive_direct_completion_stale",
                    );
                    return response_wait_entered;
                }
                #[cfg(windows)]
                if let Some(opened) =
                    self.open_converted_bookmark_in_detached_context(ctx, src.clone(), owner)
                {
                    if !opened {
                        self.cancel_bookmark_open_request(
                            owner.request_id,
                            "archive_detached_direct_open_failed",
                        );
                        self.show_feedback_warning(
                            "ブックマーク先の本を別ウィンドウで開けませんでした".to_string(),
                        );
                    }
                    return response_wait_entered;
                }
            }
            let open_owner = completion.open_owner();
            if let Some(owner) = open_owner.as_ref()
                && !self.snapshot_scope_allows_open(&src, owner)
            {
                // The user may have replaced snapshot generation N while the hidden direct-read
                // probe was running. This is a stale asynchronous completion, not a current user
                // action, so discard it without surfacing the normal scope-refusal toast.
                crate::logger::log(format!(
                    "archive direct completion refused by current snapshot scope source={}",
                    src.display()
                ));
                if let ArchiveConvertCompletionPolicy::Bookmark(_, owner) = &completion {
                    self.cancel_bookmark_open_request(
                        owner.request_id,
                        "archive_direct_navigation_outside_snapshot_scope",
                    );
                }
                if deferred.is_some() {
                    self.release_fs_nav_lock();
                }
                return response_wait_entered;
            }
            if let Some(owner @ crate::app::OpenRequestOwner::MainGridArchive(intent)) =
                open_owner.as_ref()
                && matches!(
                    intent.smart_folder_owner,
                    crate::app::SmartGridArchiveOwner::Transition(_)
                )
            {
                let _ = self.supply_smart_archive_load_alias(&src, owner);
                return response_wait_entered;
            }
            if auto_fs {
                self.pending_auto_fs_open = true;
            }
            self.load_zip_as_folder_with_input_seq(
                src.clone(),
                input_seq,
                crate::app::StartupListIntent::InternalHydration(Box::new(restore_intent.clone())),
            );
            let loaded = self
                .current_folder
                .as_ref()
                .is_some_and(|current| crate::folder_tree::path_eq(current, &src));
            if open_owner.as_ref().is_some_and(|owner| {
                matches!(owner, crate::app::OpenRequestOwner::MainGridArchive(_))
            }) && !loaded
            {
                if deferred.is_some() {
                    self.release_fs_nav_lock();
                }
                return response_wait_entered;
            }
            if let ArchiveConvertCompletionPolicy::Bookmark(_, owner) = &completion {
                if loaded {
                    self.begin_bookmark_page_wait(owner);
                } else {
                    self.cancel_bookmark_open_request(
                        owner.request_id,
                        "archive_direct_navigation_blocked",
                    );
                    if deferred.is_some() {
                        self.release_fs_nav_lock();
                    }
                    return response_wait_entered;
                }
            }
            if loaded && let Some(owner) = open_owner.as_ref() {
                self.commit_main_grid_archive_transition(owner);
            }
            self.advance_drilled_current_path(&src);
            if self.favsearch.active {
                self.update_favsearch_address();
            }
            if self.tag_view.active {
                self.update_tag_view_address();
            }
            if loaded {
                self.finish_converted_archive_list_open(&src, restore_intent);
            }
            if let Some(deferred) = deferred {
                self.resume_archive_convert_viewer_after_load(ctx, deferred);
            }
            return response_wait_entered;
        }

        if !hold_navigation_completion
            && let Some(output) = self
                .archive_convert
                .as_mut()
                .and_then(|state| state.pending_sibling_output.take())
        {
            self.finish_archive_convert_terminal("archive_sibling_ready", true, Some(ctx));
            let output_name = output
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("ZIP")
                .to_string();
            self.show_feedback_toast(format!("ZIP を作成: {output_name}"));
            let parent = output.parent().map(std::path::Path::to_path_buf);
            if let Some(parent) = parent
                && self
                    .current_folder
                    .as_ref()
                    .is_some_and(|current| crate::folder_tree::path_eq(current, &parent))
            {
                self.select_after_load = Some(output_name.into());
                self.load_folder_with_scan_owned_and_root_grid_authority(
                    parent,
                    None,
                    crate::app::OpenRequestOwner::Navigation,
                    crate::app::StartupListIntent::PreservePresentation,
                    None,
                    crate::app::PhysicalSourceKind::Directory,
                );
            }
            return response_wait_entered;
        }

        // 変換完了後のナビゲーション処理 (別フィールドに移動して state を Drop)
        if !hold_navigation_completion
            && let Some(nav) = self
                .archive_convert
                .as_mut()
                .and_then(|s| s.pending_nav.take())
        {
            // ConvertDone 受信時に `exists()` は通過しているが、pending_nav 消費までの
            // 短い間隔で並行 maintenance (clear_all/delete_entry) が先に削除する順序レースが
            // 残るため、navigate 直前にもう一度確認する。消えていたらエラー表示に戻す。
            if !nav.exists() {
                if let Some(s) = self.archive_convert.as_mut() {
                    s.phase = ArchiveConvertPhase::Error {
                        message: "変換直後にキャッシュが削除されました。再度お試しください。"
                            .to_string(),
                    };
                }
                self.defer_archive_visible_phase_if_needed();
                if self.archive_convert_dialog_visible() {
                    self.clear_archive_convert_deferred_fullscreen();
                }
            } else {
                // 元 (RAR/7z/LZH) のパスを退避してから load_folder (キャッシュ ZIP) を実行、
                // その後 override に元パスを書き戻すことで、UI 表示は元ファイルの場所のままに保つ。
                let src = self.archive_convert.as_ref().map(|s| s.src_path.clone());
                // load_folder(cache_zip) で閲覧履歴の戻り先予約が落ちるので、元アーカイブと
                // 一致していたかを退避し、override 復元と同じく後で書き戻す。
                let restore_reading_history = match (&src, &self.reading_history_return_from) {
                    (Some(s), Some(from)) if crate::folder_tree::path_eq(&from.container, s) => {
                        Some(from.clone())
                    }
                    _ => None,
                };
                let restore_bookmark_view = src.as_ref().and_then(|source| {
                    self.bookmark_view_state
                        .as_ref()
                        .filter(|state| {
                            state
                                .target()
                                .is_some_and(|target| target.matches_loaded_container(source))
                        })
                        .cloned()
                });
                // 明示オープンからの変換 (state.auto_fullscreen=true) のときだけ、変換成功
                // 直後に 1 ページ目を自動フルスクリーン表示する (履歴/アドレスバー経由の
                // 変換は false なので発火しない)。
                let auto_fs = self
                    .archive_convert
                    .as_ref()
                    .map(|s| s.auto_fullscreen)
                    .unwrap_or(false);
                let mut state = self
                    .finish_archive_convert_terminal("archive_cache_ready", true, Some(ctx))
                    .expect("cached archive navigation state must exist");
                let mut completion = ArchiveConvertCompletionPolicy::take_from(&mut state);
                let restore_intent = state.restore_intent.clone();
                if let ArchiveConvertCompletionPolicy::Bookmark(_, owner) = &completion
                    && !self.bookmark_open_owner_is_current(owner)
                {
                    self.cancel_bookmark_open_request(
                        owner.request_id,
                        "archive_cache_completion_stale",
                    );
                    return response_wait_entered;
                }
                let deferred_fullscreen = state.deferred_fullscreen.take();
                drop(state);
                if let ArchiveConvertCompletionPolicy::StagedHistory(_, request_id) = &completion {
                    if let Some(source) = src {
                        let _ = source;
                        self.complete_staged_history_archive_conversion(*request_id, nav);
                        ctx.request_repaint();
                    }
                    return response_wait_entered;
                }
                if let ArchiveConvertCompletionPolicy::DetachedGridArchive(_, owner) =
                    &mut completion
                {
                    #[cfg(windows)]
                    let outcome = self.open_converted_grid_archive_in_detached_context(
                        ctx,
                        nav.clone(),
                        owner,
                    );
                    #[cfg(not(windows))]
                    let outcome = crate::app::DetachedGridArchiveOpenOutcome::Cancelled(
                        "archive_detached_not_supported",
                    );
                    if deferred_fullscreen.is_some() {
                        self.release_fs_nav_lock();
                    }
                    self.finish_detached_grid_archive_open(
                        owner,
                        outcome,
                        "archive_detached_converted_open_failed",
                    );
                    return response_wait_entered;
                }
                #[cfg(windows)]
                if let ArchiveConvertCompletionPolicy::Bookmark(_, owner) = &completion {
                    if let Some(opened) =
                        self.open_converted_bookmark_in_detached_context(ctx, nav.clone(), owner)
                    {
                        if deferred_fullscreen.is_some() {
                            self.release_fs_nav_lock();
                        }
                        if !opened {
                            self.cancel_bookmark_open_request(
                                owner.request_id,
                                "archive_detached_converted_open_failed",
                            );
                            self.show_feedback_warning(
                                "ブックマーク先の本を別ウィンドウで開けませんでした".to_string(),
                            );
                        }
                        return response_wait_entered;
                    }
                }
                // DetachedGridArchive is consumed above, and SiblingZip owns
                // `pending_sibling_output` rather than `pending_nav`. Keep this defensive guard
                // non-panicking so moving either earlier return cannot accidentally turn a
                // non-navigation completion into a UI-thread panic.
                let Some(open_owner) = completion.open_owner() else {
                    if deferred_fullscreen.is_some() {
                        self.release_fs_nav_lock();
                    }
                    match &completion {
                        ArchiveConvertCompletionPolicy::DetachedGridArchive(_, owner) => self
                            .cancel_detached_grid_archive_open_owner(
                                owner,
                                "archive_detached_pending_navigation_policy_rejected",
                            ),
                        ArchiveConvertCompletionPolicy::SiblingZip(_) => crate::logger::log(
                            "archive conversion: sibling completion rejected pending navigation"
                                .to_string(),
                        ),
                        ArchiveConvertCompletionPolicy::Navigation(_)
                        | ArchiveConvertCompletionPolicy::MainGridArchive(_, _)
                        | ArchiveConvertCompletionPolicy::Bookmark(_, _)
                        | ArchiveConvertCompletionPolicy::StagedHistory(_, _)
                        | ArchiveConvertCompletionPolicy::CollectionNavigation(_) => {}
                    }
                    return response_wait_entered;
                };
                if src.is_some()
                    && matches!(
                        &open_owner,
                        crate::app::OpenRequestOwner::MainGridArchive(intent)
                            if matches!(intent.smart_folder_owner, crate::app::SmartGridArchiveOwner::Transition(_))
                    )
                {
                    let _ = self.supply_smart_archive_load_alias(&nav, &open_owner);
                    return response_wait_entered;
                }
                if auto_fs {
                    self.pending_auto_fs_open = true;
                }
                if let Some(source) = src.as_deref() {
                    // cache ZIP は実装 alias。初回継承値も user-facing source へ入る直前の
                    // 有効状態から採る。
                    self.transition_favorite_view_for_path(Some(source));
                }
                let transition_owner = open_owner.clone();
                let load_accepted = self.load_folder_with_scan_owned_and_root_grid_authority(
                    nav.clone(),
                    None,
                    open_owner,
                    crate::app::StartupListIntent::InternalHydration(Box::new(
                        restore_intent.clone(),
                    )),
                    None,
                    crate::app::PhysicalSourceKind::ContainerFile,
                );
                if !load_accepted {
                    self.abort_smart_archive_open_for_owner(&transition_owner);
                }
                // load が ★固定 (snapshot lock) の範囲外ガード等でブロックされると
                // current_folder は変わらない。その場合は override / address / recent を
                // (override と current_folder の不整合・nav スタック残りを防ぐ、Codex P1/P2)。
                let loaded = load_accepted
                    && self
                        .current_folder
                        .as_ref()
                        .is_some_and(|cur| crate::folder_tree::path_eq(cur, &nav));
                if !loaded {
                    let current = self.effective_folder();
                    self.transition_favorite_view_for_path(current.as_deref());
                    if let ArchiveConvertCompletionPolicy::Bookmark(_, owner) = &completion {
                        self.cancel_bookmark_open_request(
                            owner.request_id,
                            "archive_cache_navigation_blocked",
                        );
                    }
                    if deferred_fullscreen.is_some() {
                        self.release_fs_nav_lock();
                    }
                    return response_wait_entered;
                }
                if let Some(src) = src {
                    self.address = src.to_string_lossy().to_string();
                    // 検索 (Ctrl+G / Ctrl+S) 中は recent_folders を一切変更しない。
                    if !(self.global_search.active || self.favsearch.active) {
                        self.forget_recent_folder(&nav);
                        self.remember_recent_folder(&src);
                    }
                    self.update_active_quick_folder_target(&src);
                    if let Some(return_to) = restore_reading_history {
                        self.reading_history_return_from = Some(return_to);
                    }
                    if let Some(state) = restore_bookmark_view {
                        self.bookmark_view_state = Some(state);
                    }
                    self.archive_source_override = Some(src.clone());
                    self.transition_favorite_view_for_path(Some(&src));
                }
                self.commit_main_grid_archive_transition(&transition_owner);
                self.finish_converted_archive_list_open(&nav, restore_intent);
                if let ArchiveConvertCompletionPolicy::Bookmark(_, owner) = &completion {
                    self.begin_bookmark_page_wait(owner);
                }
                if self.favsearch.active {
                    self.update_favsearch_address();
                }
                if let Some(deferred) = deferred_fullscreen {
                    self.resume_archive_convert_viewer_after_load(ctx, deferred);
                }
                return response_wait_entered;
            }
        }

        if let Some(state) = &self.archive_convert {
            // The native backdrop never calls the dialog renderer. Keep the existing
            // scan/convert polling cadence at the result owner instead of at the Window.
            let delay = match state.phase {
                ArchiveConvertPhase::Scanning
                | ArchiveConvertPhase::OpeningCollection { .. }
                | ArchiveConvertPhase::CollectionBackingReady(_) => Some(100),
                ArchiveConvertPhase::Converting { .. } => Some(80),
                _ => None,
            };
            if let Some(delay) = delay {
                ctx.request_repaint_after(std::time::Duration::from_millis(delay));
            }
        }
        response_wait_entered
    }

    /// 描画と利用者操作だけを担当する。worker の回収・採用はここでは行わない。
    pub(crate) fn show_archive_convert_dialog(&mut self, ctx: &egui::Context) {
        if Some(ctx.viewport_id()) != self.archive_convert_dialog_viewport()
            || !self.archive_convert_dialog_visible()
        {
            return;
        }
        let enter_pressed = self.dialog_enter_pressed(ctx);
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let Some(state) = self.archive_convert.as_mut() else {
            return;
        };
        let src_name = state
            .src_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let fmt_label = state.format.label();
        let dialog_pos = ctx.content_rect().min + egui::vec2(60.0, 40.0);
        let mut should_close = false;
        let mut start_convert = false;
        let mut cancel_convert = false;
        let mut apply_password = false;

        // ZIP (入れ子アーカイブ展開、v1.3.0) は「ZIP を ZIP に変換」だと意味が通らない
        // ので展開系の文言にする。
        let is_zip_expand = state.format == ArchiveFormat::Zip;
        let is_sibling_zip = state.completion.is_sibling_zip();
        let title = match &state.phase {
            ArchiveConvertPhase::WaitingForModal(_) => return,
            ArchiveConvertPhase::Scanning => format!("{fmt_label} を読み込み中..."),
            ArchiveConvertPhase::OpeningCollection { .. }
            | ArchiveConvertPhase::CollectionBackingReady(_) => {
                format!("{fmt_label} を読み込み中...")
            }
            ArchiveConvertPhase::PasswordRequired { .. } => {
                format!("{fmt_label} パスワード入力")
            }
            ArchiveConvertPhase::Confirm { .. } if is_zip_expand => {
                "ZIP 内のアーカイブを展開".to_string()
            }
            ArchiveConvertPhase::Confirm { .. } => {
                format!("{fmt_label} を ZIP に変換")
            }
            ArchiveConvertPhase::Converting { .. } if is_zip_expand => {
                "ZIP 内のアーカイブを展開中".to_string()
            }
            ArchiveConvertPhase::Converting { .. } => {
                format!("{fmt_label} を ZIP に変換中")
            }
            ArchiveConvertPhase::Error { .. } => "変換エラー".to_string(),
        };

        let mut open = true;
        let password_required =
            matches!(&state.phase, ArchiveConvertPhase::PasswordRequired { .. });
        let window = egui::Window::new(title)
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("archive_convert_dialog"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos(dialog_pos);
        let window = if password_required {
            window
        } else {
            window.default_height((ctx.content_rect().height() - 80.0).max(1.0))
        };
        window.show(ctx, |ui| {
                if password_required {
                    ui.set_min_width(420.0);
                } else {
                    ui.set_width(420.0_f32.min((ctx.content_rect().width() - 48.0).max(1.0)));
                }

                match &state.phase {
                    ArchiveConvertPhase::WaitingForModal(_) => unreachable!("hidden waiting phase"),
                    ArchiveConvertPhase::Scanning | ArchiveConvertPhase::OpeningCollection { .. } | ArchiveConvertPhase::CollectionBackingReady(_) => {
                        should_close = draw_archive_status_content(ui, &src_name, ArchiveStatus::Scanning);
                    }
                    ArchiveConvertPhase::PasswordRequired { message, .. } => {
                        ui.label(format!(
                            "この{fmt_label}ファイルを開くにはパスワードが必要です:"
                        ));
                        ui.label(
                            egui::RichText::new(src_name.as_str())
                                .size(12.0)
                                .color(ui.visuals().weak_text_color()),
                        );
                        ui.add_space(4.0);
                        let resp = crate::ime_focus::add_singleline_sensitive(
                            ui,
                            &mut state.password_input,
                            None,
                            |edit| {
                                edit.password(true)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("パスワード")
                            },
                        );
                        if !resp.has_focus() && !ui.memory(|m| m.focused().is_some()) {
                            resp.request_focus();
                        }
                        if enter_pressed && (resp.has_focus() || resp.lost_focus()) {
                            apply_password = true;
                        }
                        if let Some(message) = message {
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new(message.as_str())
                                    .color(crate::ui_helpers::ERROR_TEXT_COLOR)
                                    .size(crate::ui_helpers::ERROR_TEXT_SIZE),
                            );
                        }
                        ui.add_space(4.0);
                        let password_note = if is_sibling_zip {
                            "パスワードは保存しません。変換後の ZIP ファイルはパスワードなしで保存されます。"
                        } else {
                            "パスワードは保存しません。変換後の ZIP キャッシュはパスワードなしで保存され、キャッシュが残っている間は次回以降そのまま開けます。"
                        };
                        ui.label(egui::RichText::new(password_note).small().weak());
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let can_apply = !state.password_input.trim().is_empty();
                            if ui
                                .add_enabled(can_apply, egui::Button::new("  OK  "))
                                .clicked()
                            {
                                apply_password = true;
                            }
                            if ui.button("キャンセル").clicked() {
                                should_close = true;
                            }
                        });
                    }
                    ArchiveConvertPhase::Confirm { summary } => {
                        let action = draw_archive_confirm_content(ui, &src_name, fmt_label,
                            is_sibling_zip, is_zip_expand, state.password.is_some(), summary,
                            &mut state.suppress_confirm_next_time);
                        start_convert = action.0;
                        should_close = action.1;
                    }
                    ArchiveConvertPhase::Converting { progress, .. } => {
                        let done = progress.files_done.load(Ordering::Relaxed);
                        let total = progress.files_total.load(Ordering::Relaxed).max(1);
                        let bytes = progress.bytes_written.load(Ordering::Relaxed);
                        cancel_convert = draw_archive_status_content(ui, &src_name,
                            ArchiveStatus::Converting { done, total, bytes });
                    }
                    ArchiveConvertPhase::Error { message } => {
                        should_close = draw_archive_status_content(ui, &src_name, ArchiveStatus::Error(message));
                    }
                }
            });

        if !open || escape_pressed {
            should_close = true;
        }

        if cancel_convert {
            if let Some(state) = self.archive_convert.as_ref() {
                state.cancel.store(true, Ordering::Relaxed);
            }
        }
        if start_convert {
            let suppress_next_time = self
                .archive_convert
                .as_ref()
                .is_some_and(|state| state.suppress_confirm_next_time);
            if suppress_next_time && !self.settings.archive_convert_suppresses_confirm() {
                self.settings
                    .set_archive_file_handling(crate::settings::ArchiveFileHandling::Convert);
                self.settings.save();
            }
            self.start_archive_convert();
        }
        if apply_password {
            self.apply_archive_password();
        }
        // Button/password startup can fail synchronously outside the ROOT service.
        if (start_convert || apply_password) && self.archive_external_error_waiting() {
            self.foreground_archive_convert_dialog(ctx);
        }
        if should_close {
            self.finish_archive_convert_terminal("archive_dialog_closed", false, Some(ctx));
        }
    }

    #[cfg(test)]
    pub(crate) fn service_and_show_archive_convert_for_test(&mut self, ctx: &egui::Context) {
        let response_wait_entered = self.service_archive_convert(ctx);
        self.prepare_archive_convert_dialog_presentation();
        if response_wait_entered {
            self.foreground_archive_convert_dialog(ctx);
        }
        self.show_archive_convert_dialog(ctx);
    }

    /// バックグラウンドメッセージを取り込んでフェーズ遷移させる。
    fn poll_archive_convert_messages(&mut self, ctx: &egui::Context) -> bool {
        let was_visible = self.archive_convert_dialog_visible();
        let Some(state) = self.archive_convert.as_mut() else {
            return false;
        };
        if matches!(state.phase, ArchiveConvertPhase::WaitingForModal(_)) {
            return false;
        }
        let mut response_wait_entered = false;
        let mut start_convert_after_poll = false;
        let mut clear_deferred_fullscreen = false;
        while let Ok(msg) = state.rx.try_recv() {
            match msg {
                ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::Rejected { message })) => {
                    state.allow_direct_read = false;
                    state.phase = ArchiveConvertPhase::Error { message };
                    clear_deferred_fullscreen = true;
                }
                ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::Direct { source })) => {
                    state.src_path = source;
                    if matches!(
                        state.completion,
                        ArchiveConvertCompletionPolicy::CollectionNavigation(_)
                    ) {
                        state.phase = ArchiveConvertPhase::CollectionBackingReady(
                            CollectionArchiveBacking::Direct(state.src_path.clone()),
                        );
                    } else {
                        state.pending_direct_nav = Some(state.src_path.clone());
                    }
                    if crate::perf::is_enabled() {
                        let archive_key = crate::path_key::normalize_keep_drive(&state.src_path);
                        crate::perf::event(
                            "archive",
                            "pending_direct_nav_publish",
                            Some(&archive_key),
                            state.input_seq,
                            &[],
                        );
                    }
                }
                ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::CachedZip { source, path })) => {
                    state.src_path = source;
                    state.allow_direct_read = false;
                    if matches!(
                        state.completion,
                        ArchiveConvertCompletionPolicy::CollectionNavigation(_)
                    ) {
                        state.phase = ArchiveConvertPhase::CollectionBackingReady(
                            CollectionArchiveBacking::Cached(path),
                        );
                    } else {
                        state.pending_nav = Some(path);
                    }
                }
                ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::NeedsConversion {
                    source,
                    summary,
                })) => {
                    state.src_path = source;
                    state.allow_direct_read = false;
                    // 直下画像 0 でも入れ子アーカイブがあれば変換対象 (展開で画像が出る)。
                    if summary.image_count == 0 && summary.nested_archive_count == 0 {
                        state.phase = ArchiveConvertPhase::Error {
                            message: "このアーカイブには画像ファイルが含まれていません。"
                                .to_string(),
                        };
                        clear_deferred_fullscreen = true;
                    } else if state.suppress_confirm {
                        state.phase = ArchiveConvertPhase::Confirm { summary };
                        start_convert_after_poll = true;
                    } else {
                        state.phase = ArchiveConvertPhase::Confirm { summary };
                        response_wait_entered = true;
                        clear_deferred_fullscreen = true;
                    }
                }
                ArchiveConvertMsg::ScanDone(Err(ConvertError::PasswordRequired)) => {
                    state.password = None;
                    state.password_input.clear();
                    state.phase = ArchiveConvertPhase::PasswordRequired {
                        message: None,
                        resume: ArchivePasswordResume::Scan,
                    };
                    response_wait_entered = true;
                    clear_deferred_fullscreen = true;
                }
                ArchiveConvertMsg::ScanDone(Err(ConvertError::BadPassword)) => {
                    state.password = None;
                    state.password_input.clear();
                    state.phase = ArchiveConvertPhase::PasswordRequired {
                        message: Some("パスワードが正しくありません".to_string()),
                        resume: ArchivePasswordResume::Scan,
                    };
                    response_wait_entered = true;
                    clear_deferred_fullscreen = true;
                }
                ArchiveConvertMsg::ScanDone(Err(ConvertError::Cancelled))
                | ArchiveConvertMsg::ConvertDone(Err(ConvertError::Cancelled))
                | ArchiveConvertMsg::SiblingConvertDone(Err(ConvertError::Cancelled)) => {
                    self.finish_archive_convert_terminal(
                        "archive_conversion_cancelled",
                        false,
                        Some(ctx),
                    );
                    return false;
                }

                ArchiveConvertMsg::ScanDone(Err(e)) => {
                    state.phase = ArchiveConvertPhase::Error {
                        message: format!("スキャン失敗: {e}"),
                    };
                    clear_deferred_fullscreen = true;
                }
                ArchiveConvertMsg::ConvertDone(Ok((_summary, cached_zip, _cached_size))) => {
                    // DB への record は worker 側で convert_lock を握ったまま済ませている
                    // (docs/async-architecture.md: maintenance と convert の直列化)。
                    // ただし convert worker が `ConvertDone` を送信してから guard を drop する
                    // までの間に、待機していた clear_all / delete_entry が動き出して、
                    // 今 record したばかりのエントリごと消す余地がある (convert_lock は
                    // 「変換と保守が同時に走らない」を保証するが、「変換完了 → 保守開始 →
                    // 保守完了 → UI 受信」の順序は許容される)。
                    // ここで navigation 直前に存在確認し、削除済みなら再変換を促す。
                    if cached_zip.exists() {
                        if matches!(
                            state.completion,
                            ArchiveConvertCompletionPolicy::CollectionNavigation(_)
                        ) {
                            state.phase = ArchiveConvertPhase::CollectionBackingReady(
                                CollectionArchiveBacking::Converted(cached_zip),
                            );
                        } else {
                            state.pending_nav = Some(cached_zip);
                        }
                    } else {
                        state.phase = ArchiveConvertPhase::Error {
                            message: "変換直後にキャッシュが削除されました。再度お試しください。"
                                .to_string(),
                        };
                        clear_deferred_fullscreen = true;
                    }
                }
                ArchiveConvertMsg::SiblingConvertDone(Ok((_summary, output, _size))) => {
                    state.pending_sibling_output = Some(output);
                }
                ArchiveConvertMsg::ConvertDone(Err(ConvertError::PasswordRequired))
                | ArchiveConvertMsg::SiblingConvertDone(Err(ConvertError::PasswordRequired)) => {
                    state.password = None;
                    state.password_input.clear();
                    state.phase = ArchiveConvertPhase::PasswordRequired {
                        message: None,
                        resume: ArchivePasswordResume::Convert,
                    };
                    response_wait_entered = true;
                    clear_deferred_fullscreen = true;
                }
                ArchiveConvertMsg::ConvertDone(Err(ConvertError::BadPassword))
                | ArchiveConvertMsg::SiblingConvertDone(Err(ConvertError::BadPassword)) => {
                    state.password = None;
                    state.password_input.clear();
                    state.phase = ArchiveConvertPhase::PasswordRequired {
                        message: Some("パスワードが正しくありません".to_string()),
                        resume: ArchivePasswordResume::Convert,
                    };
                    response_wait_entered = true;
                    clear_deferred_fullscreen = true;
                }
                ArchiveConvertMsg::ConvertDone(Err(e))
                | ArchiveConvertMsg::SiblingConvertDone(Err(e)) => {
                    state.phase = ArchiveConvertPhase::Error {
                        message: match e {
                            ConvertError::Archive(message) => format!("変換失敗: {message}"),
                            error => format!("変換失敗: {error}"),
                        },
                    };
                    clear_deferred_fullscreen = true;
                }
            }
        }
        self.defer_archive_visible_phase_if_needed();
        let waiting = self
            .archive_convert
            .as_ref()
            .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::WaitingForModal(_)));
        if clear_deferred_fullscreen && !waiting {
            self.clear_archive_convert_deferred_fullscreen();
        }
        if start_convert_after_poll && !waiting && self.archive_convert.is_some() {
            self.start_archive_convert();
        }
        // Readable Collection payloads and deferred modal promotion can release
        // admission while retaining this same accepted archive owner.
        self.wake_root_after_archive_modal_release(was_visible, Some(ctx));
        response_wait_entered && !waiting
    }

    fn apply_archive_password(&mut self) {
        let was_visible = self.archive_convert_dialog_visible();
        let Some((resume, password, src, format)) =
            self.archive_convert.as_mut().and_then(|state| {
                let (resume, password) = prepare_archive_password_retry(state)?;
                Some((resume, password, state.src_path.clone(), state.format))
            })
        else {
            return;
        };

        match resume {
            ArchivePasswordResume::Scan => {
                if let Some(state) = self.archive_convert.as_mut() {
                    state.rx = spawn_archive_scan(
                        src,
                        format,
                        Some(password),
                        if state.completion.is_sibling_zip() {
                            ArchiveScanPurpose::SiblingZip
                        } else {
                            ArchiveScanPurpose::Open {
                                cache_db: self.archive_cache_db.clone(),
                                visibility: self.settings.file_type_visibility.clone(),
                            }
                        },
                        state.input_seq,
                        Arc::clone(&state.cancel),
                    );
                    state.allow_direct_read = false;
                    state.phase = ArchiveConvertPhase::Scanning;
                }
            }
            ArchivePasswordResume::Convert => {
                self.start_archive_convert();
            }
        }
        // A suppressed-confirm retry returns from the visible password prompt to
        // hidden Scanning. This is another release even though the owner survives.
        self.wake_root_after_archive_modal_release(was_visible, None);
    }

    /// Confirm 段階で「変換して開く」が押されたときの遷移。
    #[cfg(test)]
    pub(crate) fn confirm_archive_convert_for_test(&mut self) {
        assert!(
            self.archive_convert
                .as_ref()
                .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::Confirm { .. }))
        );
        self.start_archive_convert();
    }

    fn start_archive_convert(&mut self) {
        if self
            .archive_convert
            .as_ref()
            .is_some_and(|state| state.completion.is_sibling_zip())
        {
            self.start_sibling_zip_convert();
            return;
        }
        let activity = self.idle_file_activity();
        let Some(state) = self.archive_convert.as_mut() else {
            return;
        };
        // キャッシュ DB が初期化できていないと書き込み先を確定できない
        let Some(db) = self.archive_cache_db.clone() else {
            state.phase = ArchiveConvertPhase::Error {
                message: "キャッシュ DB の初期化に失敗しています。".to_string(),
            };
            self.clear_archive_convert_deferred_fullscreen();
            return;
        };
        let dst = match db.reserve_cache_zip_path(&state.src_path) {
            Ok(p) => p,
            Err(e) => {
                state.phase = ArchiveConvertPhase::Error {
                    message: format!("出力先の作成に失敗: {e}"),
                };
                self.clear_archive_convert_deferred_fullscreen();
                return;
            }
        };
        let progress = Arc::new(ArchiveConvertProgressShared::new());
        let (tx, rx) = mpsc::channel();
        let src = state.src_path.clone();
        let format = state.format;
        let password = state.password.clone();
        let cancel_worker = Arc::clone(&state.cancel);
        let progress_worker = progress.clone();
        let db_worker = Arc::clone(&db);
        let archive_cache_max_bytes = self.settings.archive_cache_max_bytes;
        thread::spawn(move || {
            let _activity = activity;
            // 変換と保守 (clear_all / delete_entry) を直列化する。guard は worker thread
            // スコープを抜けるまで保持され、その間は maintenance がブロックされる。
            // MutexGuard は !Send なのでここで取り、同 thread 内の record() まで持ち越す。
            let _convert_guard = db_worker.begin_convert();

            let cb = |p: ConvertProgress| {
                progress_worker
                    .files_done
                    .store(p.files_done as u64, Ordering::Relaxed);
                progress_worker
                    .files_total
                    .store(p.files_total as u64, Ordering::Relaxed);
                progress_worker
                    .bytes_written
                    .store(p.bytes_written, Ordering::Relaxed);
            };
            let result = convert_to_zip_with_password(
                &src,
                &dst,
                format,
                password.as_deref(),
                &cancel_worker,
                Some(&cb),
                ConvertOptions::default(), // 閲覧キャッシュは従来どおり寛容・上書き可
            );
            let msg = match result {
                Ok(summary) => {
                    let cached_size = std::fs::metadata(&dst).map(|m| m.len() as i64).unwrap_or(0);
                    // ここで record。convert_guard 保持中なので maintenance と排他。
                    if let Ok(meta) = std::fs::metadata(&src) {
                        let src_mtime = crate::ui_helpers::mtime_secs(&meta);
                        let src_size = meta.len() as i64;
                        let record_result = db_worker.record(
                            &src,
                            src_mtime,
                            src_size,
                            format,
                            &dst,
                            cached_size,
                            summary.image_count,
                            password.is_some(),
                        );
                        match record_result {
                            Ok(()) => {
                                if archive_cache_max_bytes > 0 {
                                    match db_worker
                                        .prune_to_size_limit_locked(archive_cache_max_bytes, &src)
                                    {
                                        Ok(removed) if removed > 0 => {
                                            crate::logger::log(format!(
                                                "archive_cache: pruned {removed} entries to stay under {} bytes",
                                                archive_cache_max_bytes
                                            ));
                                        }
                                        Ok(_) => {}
                                        Err(e) => crate::logger::log(format!(
                                            "archive_cache: prune_to_size_limit failed: {e}"
                                        )),
                                    }
                                }
                            }
                            Err(e) => crate::logger::log(format!(
                                "archive_cache: record failed after convert: {e}"
                            )),
                        }
                    }
                    ArchiveConvertMsg::ConvertDone(Ok((summary, dst, cached_size)))
                }
                Err(e) => ArchiveConvertMsg::ConvertDone(Err(e)),
            };
            // guard を先に drop する: 待機中の maintenance を走らせてから `ConvertDone` を
            // 送るため、UI 側の `exists()` チェックは「maintenance 完了後」の状態を見ることに
            // なる。guard 保持のまま send してしまうと、UI が先に `exists()` を評価して
            // pending_nav を立て、その後で maintenance が走って同 ZIP を削除する race が残る。
            drop(_convert_guard);
            let _ = tx.send(msg);
        });
        state.phase = ArchiveConvertPhase::Converting { progress };
        state.rx = rx;
    }

    fn start_sibling_zip_convert(&mut self) {
        let activity = self.idle_file_activity();
        let Some(state) = self.archive_convert.as_mut() else {
            return;
        };
        let dst = sibling_zip_path(&state.src_path);
        let progress = Arc::new(ArchiveConvertProgressShared::new());
        let (tx, rx) = mpsc::channel();
        let src = state.src_path.clone();
        let format = state.format;
        let password = state.password.clone();
        let cancel_worker = Arc::clone(&state.cancel);
        let progress_worker = Arc::clone(&progress);
        thread::spawn(move || {
            let _activity = activity;
            let cb = |p: ConvertProgress| {
                progress_worker
                    .files_done
                    .store(p.files_done as u64, Ordering::Relaxed);
                progress_worker
                    .files_total
                    .store(p.files_total as u64, Ordering::Relaxed);
                progress_worker
                    .bytes_written
                    .store(p.bytes_written, Ordering::Relaxed);
            };
            let result = convert_to_zip_with_password(
                &src,
                &dst,
                format,
                password.as_deref(),
                &cancel_worker,
                Some(&cb),
                ConvertOptions {
                    no_clobber: true,
                    verify: true,
                },
            )
            .map(|summary| {
                let size = std::fs::metadata(&dst).map_or(0, |meta| meta.len() as i64);
                (summary, dst, size)
            });
            let _ = tx.send(ArchiveConvertMsg::SiblingConvertDone(result));
        });
        state.phase = ArchiveConvertPhase::Converting { progress };
        state.rx = rx;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_scan_test_zip(path: &std::path::Path) {
        use std::io::Write as _;

        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("page-001.jpg", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"image").unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn non_rar_open_scan_reuses_cache_before_scanning_source() {
        let guard = crate::data_dir::TestDataDirGuard::new();
        let db = Arc::new(ArchiveCacheDb::open().unwrap());
        for (extension, format) in [
            ("7z", ArchiveFormat::SevenZ),
            ("lzh", ArchiveFormat::Lzh),
            ("zip", ArchiveFormat::Zip),
        ] {
            let source = guard.path().join(format!("source.{extension}"));
            let cached = guard.path().join(format!("cached-{extension}.zip"));
            // Deliberately unreadable as an archive: a content scan would fail rather than
            // return the saved backing. Only the source metadata should be needed here.
            std::fs::write(&source, b"invalid archive content").unwrap();
            write_scan_test_zip(&cached);
            let metadata = std::fs::metadata(&source).unwrap();
            db.record(
                &source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                format,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                1,
                false,
            )
            .unwrap();

            let rx = spawn_archive_scan(
                source.clone(),
                format,
                None,
                ArchiveScanPurpose::Open {
                    cache_db: Some(Arc::clone(&db)),
                    visibility: crate::file_type_visibility::FileTypeVisibility::default(),
                },
                0,
                Arc::new(AtomicBool::new(false)),
            );
            assert!(matches!(
                rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
                ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::CachedZip {
                    source: actual_source,
                    path,
                })) if actual_source == source && path == cached
            ));
        }
    }

    #[test]
    fn non_rar_open_scan_legacy_cache_requires_origins_for_nested_exclusions() {
        use crate::file_type_visibility::{FileTypeCategory, FileTypeVisibility};

        let guard = crate::data_dir::TestDataDirGuard::new();
        let db = Arc::new(ArchiveCacheDb::open().unwrap());
        let source = guard.path().join("source.zip");
        let cached = guard.path().join("cached.zip");
        write_scan_test_zip(&source);
        write_scan_test_zip(&cached);
        let metadata = std::fs::metadata(&source).unwrap();
        db.record(
            &source,
            crate::ui_helpers::mtime_secs(&metadata),
            metadata.len() as i64,
            ArchiveFormat::Zip,
            &cached,
            std::fs::metadata(&cached).unwrap().len() as i64,
            1,
            false,
        )
        .unwrap();
        rusqlite::Connection::open(crate::archive_cache::db_path())
            .unwrap()
            .execute(
                "UPDATE converted_archives SET origin_manifest_version=0",
                [],
            )
            .unwrap();

        for requires_origins in [false, true, false] {
            let mut visibility = FileTypeVisibility::default();
            if requires_origins {
                visibility.excluded_categories.insert(FileTypeCategory::Zip);
            }
            let rx = spawn_archive_scan(
                source.clone(),
                ArchiveFormat::Zip,
                None,
                ArchiveScanPurpose::Open {
                    cache_db: Some(Arc::clone(&db)),
                    visibility,
                },
                0,
                Arc::new(AtomicBool::new(false)),
            );
            let message = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            if requires_origins {
                assert!(matches!(
                    message,
                    ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::NeedsConversion {
                        source: actual_source,
                        summary,
                    })) if actual_source == source && summary.image_count == 1
                ));
            } else {
                assert!(matches!(
                    message,
                    ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::CachedZip {
                        source: actual_source,
                        path,
                    })) if actual_source == source && path == cached
                ));
            }
        }
        assert!(cached.exists());
        assert_eq!(db.list_all().unwrap().len(), 1);
    }

    #[test]
    fn cancelled_scan_worker_stops_and_followup_scan_completes() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("scan.zip");
        write_scan_test_zip(&source);

        let cancelled = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let started_worker = Arc::clone(&started);
        let stopped_worker = Arc::clone(&stopped);
        let cancelled_rx = spawn_archive_scan_task(Arc::clone(&cancelled), move |cancel| {
            started_worker.store(true, Ordering::Relaxed);
            while !cancel.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            stopped_worker.store(true, Ordering::Relaxed);
            Err(ConvertError::Cancelled)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !started.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(started.load(Ordering::Relaxed));
        cancelled.store(true, Ordering::Relaxed);
        assert!(matches!(
            cancelled_rx.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(ArchiveConvertMsg::ScanDone(Err(ConvertError::Cancelled)))
        ));
        assert!(stopped.load(Ordering::Relaxed));

        let followup = Arc::new(AtomicBool::new(false));
        let followup_rx = spawn_archive_scan(
            source,
            ArchiveFormat::Zip,
            None,
            ArchiveScanPurpose::SiblingZip,
            0,
            followup,
        );
        match followup_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("follow-up scan result")
        {
            ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::NeedsConversion {
                summary,
                ..
            })) => {
                assert_eq!(summary.image_count, 1);
            }
            _ => panic!("follow-up scan should complete normally"),
        }
    }

    fn state_for_password_resume(resume: ArchivePasswordResume) -> ArchiveConvertState {
        let (_tx, rx) = mpsc::channel();
        ArchiveConvertState {
            src_path: PathBuf::from(r"C:\tmp\locked.rar"),
            input_seq: 0,
            format: ArchiveFormat::Rar,
            password: None,
            password_input: "  mivtest2026  ".to_string(),
            phase: ArchiveConvertPhase::PasswordRequired {
                message: None,
                resume,
            },
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
            pending_nav: None,
            pending_direct_nav: None,
            allow_direct_read: false,
            completion: ArchiveConvertCompletionPolicy::Navigation(
                crate::app::ViewerContextId::for_test(0),
            ),
            restore_intent: crate::app::StartupListIntent::PageContinuation,
            pending_sibling_output: None,
            auto_fullscreen: false,
            deferred_fullscreen: None,
            suppress_confirm: false,
            suppress_confirm_next_time: false,
        }
    }

    impl App {
        pub(crate) fn origin1345_install_pending_conversion_for_test(
            &mut self,
            intent: crate::app::StartupListIntent,
        ) {
            let mut state = state_for_password_resume(ArchivePasswordResume::Convert);
            state.completion =
                ArchiveConvertCompletionPolicy::Navigation(self.archive_convert_context_id());
            state.restore_intent = intent;
            self.archive_convert = Some(Box::new(state));
        }
    }

    #[test]
    fn help_refuses_hidden_rar_probe_and_preserves_password_owner() {
        for (direct, suppressed) in [(true, false), (false, true)] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let owner = app.archive_convert_context_id();
            let mut state = state_for_password_resume(ArchivePasswordResume::Scan);
            state.completion = ArchiveConvertCompletionPolicy::Navigation(owner);
            state.allow_direct_read = direct;
            state.suppress_confirm = suppressed;
            state.phase = ArchiveConvertPhase::Scanning;
            let cancel = state.cancel.clone();
            let (tx, rx) = mpsc::channel();
            state.rx = rx;
            app.archive_convert = Some(Box::new(state));
            assert!(!app.archive_convert_dialog_visible());
            assert_eq!(format!("{:?}", app.help_ask_block(&ctx)), "Some(Opening)");
            app.open_help_ask(&ctx);
            assert!(app.help_ask.is_none());
            assert!(!cancel.load(Ordering::Acquire));
            assert!(
                tx.send(ArchiveConvertMsg::ScanDone(Err(
                    ConvertError::PasswordRequired
                )))
                .is_ok()
            );
            app.poll_archive_convert_messages(&ctx);
            let state = app.archive_convert.as_ref().unwrap();
            assert_eq!(state.completion.context(), owner);
            assert!(matches!(
                state.phase,
                ArchiveConvertPhase::PasswordRequired {
                    resume: ArchivePasswordResume::Scan,
                    ..
                }
            ));
            assert!(!cancel.load(Ordering::Acquire));
            app.poll_archive_convert_messages(&ctx);
            assert!(matches!(
                app.archive_convert.as_ref().unwrap().phase,
                ArchiveConvertPhase::PasswordRequired { .. }
            ));
        }
    }

    #[test]
    fn section1078_viewer_reopen_retirement_keeps_archive_worker_and_accepted_state() {
        for (phase, suppress_confirm) in [
            (ArchiveConvertPhase::Scanning, true),
            (ArchiveConvertPhase::Scanning, false),
            (
                ArchiveConvertPhase::WaitingForModal(Box::new(ArchiveConvertPhase::Confirm {
                    summary: ArchiveImageSummary {
                        image_count: 1,
                        total_uncompressed_bytes: 1,
                        nested_archive_count: 0,
                    },
                })),
                true,
            ),
            (
                ArchiveConvertPhase::Confirm {
                    summary: ArchiveImageSummary {
                        image_count: 1,
                        total_uncompressed_bytes: 1,
                        nested_archive_count: 0,
                    },
                },
                true,
            ),
            (
                ArchiveConvertPhase::PasswordRequired {
                    message: None,
                    resume: ArchivePasswordResume::Scan,
                },
                true,
            ),
            (
                ArchiveConvertPhase::Converting {
                    progress: Arc::new(ArchiveConvertProgressShared::new()),
                },
                true,
            ),
            (
                ArchiveConvertPhase::Error {
                    message: "scan failed".into(),
                },
                true,
            ),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let owner = app.archive_convert_context_id();
            let sibling = crate::app::ViewerContextId::for_test(1078);
            let mut state = state_for_password_resume(ArchivePasswordResume::Scan);
            state.completion = ArchiveConvertCompletionPolicy::Navigation(owner);
            state.phase = phase;
            state.suppress_confirm = true;
            state.input_seq = 1078;
            let cancel = Arc::clone(&state.cancel);
            let (tx, rx) = mpsc::channel();
            state.rx = rx;
            app.archive_convert = Some(Box::new(state));
            assert!(app.attach_archive_convert_deferred_fullscreen(
                false,
                false,
                crate::app::HistoryTrigger::UserChosen,
            ));
            app.archive_convert.as_mut().unwrap().suppress_confirm = suppress_confirm;
            let source = app.archive_convert.as_ref().unwrap().src_path.clone();
            let phase = std::mem::discriminant(&app.archive_convert.as_ref().unwrap().phase);

            app.retire_archive_convert_viewer_reopen_for_context(sibling);
            assert!(
                app.archive_convert
                    .as_ref()
                    .unwrap()
                    .deferred_fullscreen
                    .is_some()
            );
            assert!(!cancel.load(Ordering::Relaxed));

            app.retire_archive_convert_viewer_reopen_for_context(owner);
            app.retire_archive_convert_viewer_reopen_for_context(owner);
            let state = app
                .archive_convert
                .as_ref()
                .expect("archive list open survives");
            assert!(state.deferred_fullscreen.is_none());
            assert!(!cancel.load(Ordering::Relaxed));
            assert!(Arc::ptr_eq(&state.cancel, &cancel));
            assert_eq!(state.completion.context(), owner);
            assert_eq!(state.input_seq, 1078);
            assert_eq!(state.src_path, source);
            assert_eq!(std::mem::discriminant(&state.phase), phase);
            tx.send(ArchiveConvertMsg::ScanDone(Ok(
                ArchiveScanOutcome::Direct {
                    source: source.clone(),
                },
            )))
            .expect("viewer close must retain the original worker receiver");
            assert!(matches!(
                state.rx.try_recv(),
                Ok(ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::Direct {
                    source: received,
                }))) if received == source
            ));
            app.cancel_archive_convert_for_context(sibling, "sibling_context_retired");
            assert!(app.archive_convert.is_some());
            assert!(!cancel.load(Ordering::Relaxed));
            app.cancel_archive_convert_for_context(owner, "owner_context_retired");
            assert!(app.archive_convert.is_none());
            assert!(cancel.load(Ordering::Relaxed));
            assert!(
                tx.send(ArchiveConvertMsg::ScanDone(Err(ConvertError::Cancelled)))
                    .is_err()
            );
        }
    }

    #[test]
    fn section1078_archive_modal_release_wakes_root_once_without_child_polling() {
        for transition in ["success", "cancel", "service", "password", "retained"] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let child = egui::ViewportId::from_hash_of("archive-suspended-viewer");
            let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
            let observed = Arc::clone(&requests);
            ctx.set_repaint_observer(move |info| {
                observed
                    .lock()
                    .unwrap()
                    .push((info.viewport_id, info.delay));
            });
            let mut input = egui::RawInput::default();
            input.viewports.insert(
                child,
                egui::ViewportInfo {
                    parent: Some(egui::ViewportId::ROOT),
                    ..Default::default()
                },
            );
            ctx.begin_pass(input);
            if transition == "retained" {
                // An accepted candidate prevents a newly received Confirm from
                // promoting. Its completion remains owned in WaitingForModal.
                let folder = app.tmp.path().join("prior-candidate");
                std::fs::create_dir(&folder).unwrap();
                app.current_folder = Some(folder.clone());
                app.start_folder_nav(folder, true, crate::app::FolderNavMode::Grid);
                assert!(app.folder_nav_in_flight());
            }
            app.edit_preview_repaint_ctx = Some(ctx.clone());
            let mut state = state_for_password_resume(ArchivePasswordResume::Scan);
            state.src_path = app.tmp.path().join("password-fixture.rar");
            state.completion =
                ArchiveConvertCompletionPolicy::Navigation(app.archive_convert_context_id());
            state.suppress_confirm = transition != "retained";
            let (tx, rx) = mpsc::channel();
            state.rx = rx;
            app.archive_convert = Some(Box::new(state));
            assert!(app.archive_convert_dialog_visible());
            requests.lock().unwrap().clear();
            match transition {
                "success" => {
                    let _ = app.finish_archive_convert_terminal("test_ready", true, Some(&ctx));
                }
                "cancel" => {
                    assert!(app.cancel_archive_convert_for_navigation("test_cancel"));
                }
                "service" => {
                    tx.send(ArchiveConvertMsg::ScanDone(Err(ConvertError::Cancelled)))
                        .unwrap();
                    app.service_archive_convert(&ctx);
                }
                "password" => app.apply_archive_password(),
                "retained" => {
                    tx.send(ArchiveConvertMsg::ScanDone(Ok(
                        ArchiveScanOutcome::NeedsConversion {
                            source: app.tmp.path().join("converted.7z"),
                            summary: ArchiveImageSummary {
                                image_count: 1,
                                total_uncompressed_bytes: 1,
                                nested_archive_count: 0,
                            },
                        },
                    )))
                    .unwrap();
                    app.service_archive_convert(&ctx);
                    assert!(matches!(
                        app.archive_convert.as_ref().unwrap().phase,
                        ArchiveConvertPhase::WaitingForModal(_)
                    ));
                }
                _ => unreachable!(),
            }
            assert!(!app.archive_convert_dialog_visible(), "{transition}");
            let wakes = requests.lock().unwrap().clone();
            assert_eq!(
                wakes
                    .iter()
                    .filter(|(id, delay)| *id == egui::ViewportId::ROOT && delay.is_zero())
                    .count(),
                1,
                "{transition}: {wakes:?}"
            );
            assert!(
                wakes.iter().all(|(id, _)| *id != child),
                "{transition}: {wakes:?}"
            );
            requests.lock().unwrap().clear();
            // Repeated hidden cancellation/service creates no further resume wake.
            app.cancel_archive_convert_for_navigation("test_hidden_cleanup");
            app.service_archive_convert(&ctx);
            assert!(requests.lock().unwrap().is_empty(), "{transition}");
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn prepare_password_retry_keeps_scan_resume() {
        let mut state = state_for_password_resume(ArchivePasswordResume::Scan);
        let (resume, password) = prepare_archive_password_retry(&mut state).unwrap();

        assert_eq!(resume, ArchivePasswordResume::Scan);
        assert_eq!(password, "mivtest2026");
        assert_eq!(state.password.as_deref(), Some("mivtest2026"));
        assert!(state.password_input.is_empty());
        assert_eq!(
            state.restore_intent,
            crate::app::StartupListIntent::PageContinuation
        );
    }

    #[test]
    fn prepare_password_retry_keeps_convert_resume() {
        let mut state = state_for_password_resume(ArchivePasswordResume::Convert);
        state.restore_intent = crate::app::StartupListIntent::RestoreList {
            origin_page: None,
            target: crate::settings::StartupListTarget::PhysicalList {
                logical_path: state.src_path.clone(),
                zip_prefix: Some("chapter/".into()),
            },
            cursor: Some(crate::settings::ListCursorHint {
                name: "003.jpg".into(),
                rows_above: Some(2),
            }),
        };
        let restore_intent = state.restore_intent.clone();
        let (resume, password) = prepare_archive_password_retry(&mut state).unwrap();

        assert_eq!(resume, ArchivePasswordResume::Convert);
        assert_eq!(password, "mivtest2026");
        assert_eq!(state.password.as_deref(), Some("mivtest2026"));
        assert!(state.password_input.is_empty());
        assert_eq!(state.restore_intent, restore_intent);
    }

    #[test]
    fn converted_archive_hands_intent_to_existing_enumeration_without_committing() {
        let mut app = crate::app::setup_app_for_test();
        let before = app.settings.startup_list_restore.clone();
        let cached = PathBuf::from("C:/cache/converted.zip");
        let (_tx, rx) = mpsc::channel();
        app.zip_enumerate_pending = Some(Box::new(crate::app::ZipEnumeratePending {
            auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
            zip_path: cached.clone(),
            presentation: crate::app::ZipEnumerationPresentation::Existing(
                crate::app::StartupListIntent::InternalInstall,
            ),
            input_seq: 7,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        }));
        let intent = crate::app::StartupListIntent::RestoreList {
            origin_page: None,
            target: crate::settings::StartupListTarget::PhysicalList {
                logical_path: PathBuf::from("C:/books/source.rar"),
                zip_prefix: Some("chapter/".into()),
            },
            cursor: None,
        };
        app.finish_converted_archive_list_open(&cached, intent.clone());
        assert_eq!(
            app.zip_enumerate_pending.as_ref().unwrap().presentation,
            crate::app::ZipEnumerationPresentation::Existing(intent)
        );
        assert_eq!(app.settings.startup_list_restore, before);
    }

    #[test]
    fn synchronous_archive_hydration_materializes_restored_prefix_before_source_commit() {
        use crate::app::StartupListIntent;
        use crate::settings::{ListCursorHint, StartupListRestore, StartupListTarget};

        for cached in [true, false] {
            let mut app = crate::app::setup_app_for_test();
            let tmp = tempfile::tempdir().unwrap();
            let source = tmp.path().join("source.rar");
            let backing = if cached {
                tmp.path().join("cache.zip")
            } else {
                source.clone()
            };
            let before = app.settings.startup_list_restore.clone();
            let target = StartupListTarget::PhysicalList {
                logical_path: source.clone(),
                zip_prefix: Some("chapter/".into()),
            };
            let cursor = ListCursorHint {
                name: "003.jpg".into(),
                rows_above: Some(0),
            };
            let intent = StartupListIntent::RestoreList {
                origin_page: None,
                target: target.clone(),
                cursor: Some(cursor.clone()),
            };
            let enumeration = crate::zip_loader::ZipEnumeration {
                entries: ["cover.jpg", "chapter/001.jpg", "chapter/003.jpg"]
                    .into_iter()
                    .map(|entry_name| crate::zip_loader::ZipImageEntry {
                        entry_name: entry_name.into(),
                        uncompressed_size: 1,
                        mtime: 0,
                        container_ancestry: Vec::new(),
                    })
                    .collect(),
                has_foreign_archives: false,
                legacy_renames: Vec::new(),
            };

            // Prepared enumeration exercises the production synchronous finalize path without
            // spawning a RAR/ZIP scanner or relying on a rare OS thread-spawn failure.
            let enumeration = crate::zip_loader::PreparedZipEnumeration::prepare(
                backing.clone(),
                enumeration,
                app.settings.file_type_visibility.clone(),
            );
            app.load_zip_as_folder_prepared(
                backing.clone(),
                enumeration,
                StartupListIntent::InternalHydration(Box::new(intent.clone())),
            );
            assert!(app.zip_enumerate_pending.is_none());
            assert_eq!(
                app.zip_nav.as_ref().unwrap().current(),
                &["chapter".to_string()]
            );
            assert_eq!(
                app.items.iter().map(|item| item.name()).collect::<Vec<_>>(),
                ["001.jpg", "003.jpg"]
            );
            assert_eq!(
                app.settings.startup_list_restore, before,
                "hydration must not commit the backing alias"
            );

            if cached {
                app.archive_source_override = Some(source.clone());
            }
            app.finish_converted_archive_list_open(&backing, intent);
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.effective_folder().as_ref(), Some(&source));
            assert_eq!(app.selected, Some(1));
            assert_eq!(
                app.settings.startup_list_restore,
                Some(StartupListRestore::V1 {
                    target,
                    cursor: Some(cursor)
                })
            );
        }
    }

    #[test]
    fn converted_archive_failed_materialization_keeps_restore_record() {
        let mut app = crate::app::setup_app_for_test();
        let before = app.settings.startup_list_restore.clone();
        let cached = PathBuf::from("C:/cache/converted.zip");
        app.current_folder = Some(cached.clone());
        app.archive_source_override = Some(PathBuf::from("C:/books/source.rar"));
        app.zip_nav = None;
        app.finish_converted_archive_list_open(
            &cached,
            crate::app::StartupListIntent::ExplicitList,
        );
        assert_eq!(app.settings.startup_list_restore, before);
    }

    #[test]
    fn suppress_confirm_hides_only_scanning_phase() {
        assert!(archive_convert_window_suppressed(
            &ArchiveConvertPhase::Scanning,
            true,
            false
        ));
        assert!(!archive_convert_window_suppressed(
            &ArchiveConvertPhase::Converting {
                progress: Arc::new(ArchiveConvertProgressShared::new()),
            },
            true,
            false
        ));
        assert!(!archive_convert_window_suppressed(
            &ArchiveConvertPhase::PasswordRequired {
                message: None,
                resume: ArchivePasswordResume::Scan,
            },
            true,
            false
        ));
        assert!(!archive_convert_window_suppressed(
            &ArchiveConvertPhase::Error {
                message: "failed".to_string(),
            },
            true,
            false
        ));
        assert!(!archive_convert_window_suppressed(
            &ArchiveConvertPhase::Scanning,
            false,
            false
        ));
        assert!(archive_convert_window_suppressed(
            &ArchiveConvertPhase::Scanning,
            false,
            true
        ));
    }

    #[test]
    fn explicit_conversion_uses_same_folder_and_basename() {
        assert_eq!(
            sibling_zip_path(std::path::Path::new(r"C:\books\Comic.CBR")),
            PathBuf::from(r"C:\books\Comic.zip")
        );
        assert_eq!(
            sibling_zip_path(std::path::Path::new(r"C:\books\set.7z")),
            PathBuf::from(r"C:\books\set.zip")
        );
    }
}

// Drawing only: no archive I/O, cancellation, navigation or worker ownership.
fn draw_archive_confirm_content(
    ui: &mut egui::Ui,
    src_name: &str,
    fmt_label: &str,
    is_sibling_zip: bool,
    is_zip_expand: bool,
    password_present: bool,
    summary: &crate::archive_converter::ArchiveImageSummary,
    suppress_confirm_next_time: &mut bool,
) -> (bool, bool) {
    let convertible = summary.image_count > 0 || summary.nested_archive_count > 0;
    let action = if is_sibling_zip {
        "ZIP ファイルに変換"
    } else {
        "変換して開く"
    };
    let footer = super::startup_dialog_footer_height(ui, &[action, "キャンセル"], 12.0);
    super::startup_dialog_scroll_body(ui, "archive_confirm_body", footer, |ui| {
        if is_sibling_zip {
            ui.label(format!(
                "{fmt_label} を同じフォルダの同名 ZIP ファイルに変換します。"
            ));
            ui.label("元ファイルはそのまま残ります。");
        } else if is_zip_expand {
            ui.label(
                "この ZIP には RAR / 7z / LZH などのアーカイブが\
                                 入れ子になっています。",
            );
            ui.label(
                "中身の画像も表示できるように、入れ子を展開した\
                                 閲覧用キャッシュを作成します。",
            );
        } else {
            ui.label(format!(
                "{fmt_label} を ZIP に変換して閲覧できるようにします。"
            ));
        }
        if !is_sibling_zip {
            ui.label(
                "元ファイルはそのまま残り、変換したファイルが\
                                 キャッシュとして作成されます。",
            );
            ui.label("キャッシュ管理メニューから削除することができます。");
        }
        if password_present {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "この変換キャッシュはパスワードなしの ZIP として保存されます。",
                )
                .color(ui.visuals().warn_fg_color),
            );
        }
        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(format!("ファイル: {src_name}"))
                .size(12.0)
                .color(ui.visuals().weak_text_color()),
        );
        let mut info = format!(
            "画像ファイル数: {} / 変換後 ZIP の目安: 約 {}",
            summary.image_count,
            crate::ui_helpers::format_bytes(summary.total_uncompressed_bytes)
        );
        if summary.nested_archive_count > 0 {
            info.push_str(&format!(
                " / 入れ子アーカイブ: {} 個 (変換時に展開され、画像数が増えます)",
                summary.nested_archive_count
            ));
        }
        ui.label(
            egui::RichText::new(info)
                .size(12.0)
                .color(ui.visuals().weak_text_color()),
        );
        ui.add_space(10.0);
        if !is_sibling_zip {
            ui.checkbox(suppress_confirm_next_time, "次回から表示しない");
            ui.add_space(6.0);
        }

        if !convertible {
            ui.label(
                egui::RichText::new("このアーカイブには画像ファイルが含まれていません。")
                    .color(ui.visuals().error_fg_color),
            );
        }
    });
    ui.add_space(6.0);
    ui.separator();
    let mut start = false;
    let mut close = false;
    ui.horizontal_wrapped(|ui| {
        let label = if is_sibling_zip {
            "ZIP ファイルに変換"
        } else {
            "変換して開く"
        };
        start = ui
            .add_enabled(convertible, egui::Button::new(label))
            .clicked();
        close = ui.button("キャンセル").clicked();
    });
    (start, close)
}

enum ArchiveStatus<'a> {
    Scanning,
    Converting { done: u64, total: u64, bytes: u64 },
    Error(&'a str),
}

fn draw_archive_status_content(
    ui: &mut egui::Ui,
    src_name: &str,
    status: ArchiveStatus<'_>,
) -> bool {
    let failed = matches!(status, ArchiveStatus::Error(_));
    let footer = super::startup_dialog_footer_height(
        ui,
        &[if failed {
            "閉じる"
        } else {
            "キャンセル"
        }],
        12.0,
    );
    super::startup_dialog_scroll_body(ui, "archive_status_body", footer, |ui| {
        ui.label(format!("入力: {src_name}"));
        ui.add_space(6.0);
        match status {
            ArchiveStatus::Scanning => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("画像エントリを列挙しています…");
                });
            }
            ArchiveStatus::Converting { done, total, bytes } => {
                ui.add(
                    egui::ProgressBar::new((done as f32 / total as f32).clamp(0.0, 1.0))
                        .show_percentage(),
                );
                ui.add_space(4.0);
                ui.label(format!(
                    "{} / {} ファイル ({})",
                    done,
                    total,
                    crate::ui_helpers::format_bytes(bytes)
                ));
            }
            ArchiveStatus::Error(message) => {
                ui.label(egui::RichText::new(message).color(ui.visuals().error_fg_color));
            }
        }
    });
    ui.add_space(6.0);
    ui.separator();
    ui.button(if failed {
        "閉じる"
    } else {
        "キャンセル"
    })
    .clicked()
}

pub(super) fn draw_archive_startup_snapshot_fixture(ctx: &egui::Context, kind: &str) {
    let source = format!("{}.7z", "長い書庫のファイル名".repeat(80));
    let title = match kind {
        "archive_scanning" => "7z を読み込み中...",
        "archive_converting" => "7z を ZIP に変換中",
        "archive_error"
        | "archive_publish_error"
        | "archive_later_volume_error"
        | "archive_no_images_error" => "変換エラー",
        _ => "7z を ZIP に変換",
    };
    egui::Window::new(title).drag_area(egui::WindowDrag::Anywhere)
        .id(egui::Id::unique("archive_convert_dialog"))
        .open(&mut true)
        .resizable(false)
        .collapsible(false)
        .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
        .default_height((ctx.content_rect().height() - 80.0).max(1.0))
        .show(ctx, |ui| {
            ui.set_width(420.0_f32.min((ctx.content_rect().width() - 48.0).max(1.0)));
            match kind {
                "archive_confirm" | "archive_empty" | "archive_sibling" => {
                    let summary = crate::archive_converter::ArchiveImageSummary {
                        image_count: if kind == "archive_empty" { 0 } else { 40 },
                        total_uncompressed_bytes: 10_000_000,
                        nested_archive_count: 0,
                    };
                    draw_archive_confirm_content(
                        ui,
                        &source,
                        "7z",
                        kind == "archive_sibling",
                        false,
                        false,
                        &summary,
                        &mut false,
                    );
                }
                "archive_scanning" => {
                    draw_archive_status_content(ui, &source, ArchiveStatus::Scanning);
                }
                "archive_converting" => {
                    draw_archive_status_content(
                        ui,
                        &source,
                        ArchiveStatus::Converting {
                            done: 10,
                            total: 40,
                            bytes: 2_000_000,
                        },
                    );
                }
                "archive_later_volume_error" => {
                    draw_archive_status_content(
                        ui,
                        "分割RAR本.part2.rar",
                        ArchiveStatus::Error(&later_rar_volume_message(std::path::Path::new("分割RAR本.part1.rar"))),
                    );
                }
                "archive_no_images_error" => {
                    draw_archive_status_content(ui, "分割RAR本.part2.rar", ArchiveStatus::Error(RAR_NO_IMAGES_MESSAGE));
                }
                "archive_publish_error" => {
                    draw_archive_status_content(ui, "分割RAR本.part1.rar", ArchiveStatus::Error("変換失敗: 変換したZIPを保存できませんでした。保存先が使用中か、読み取り専用か、書き込みが許可されていません。"));
                }
                "archive_error" => {
                    draw_archive_status_content(
                        ui,
                        &source,
                        ArchiveStatus::Error(&"書庫の読み込みエラー。".repeat(160)),
                    );
                }
                _ => unreachable!(),
            }
        });
}
