//! 設定 DB の手動復元 / 完全リセット支援。
//!
//! 「現在の設定 (= `settings.db` + WAL 適用後)」と世代バックアップ
//! (`settings.db.bak1` 〜 `settings.db.bak10`)、アップグレード前スナップショットを
//! 一覧化し、ユーザーが選んだ世代の内容で `settings.db` を入れ替える。
//!
//! 2026-05-17: cargo test で **本番 `%APPDATA%\mimageviewer\settings.db` を
//! defaults で踏み潰した事故** に端を発する、ユーザー向け復旧 UI のバックエンド。
//! UI 側 ([`crate::ui_dialogs::settings_restore`]) は復元後に
//! `ViewportCommand::Close` でアプリを終了する前提で組み立てる (= 復元直後に in-memory
//! settings が古いまま `save_full` が走ると、せっかく上書きした `settings.db` を
//! 二次的に踏み潰す事故が起きる)。本モジュールは worker 上で process-wide の
//! settings-family permit を取得し、全 `with_db` access と Remote の永続 reader が
//! 解放されたことを確認してから `GLOBAL_DB` とファイルを一体で切り替える。

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rusqlite::{Connection, OpenFlags};

// ──────────────────────────────────────────────────────────────────────
// 公開型
// ──────────────────────────────────────────────────────────────────────

/// バックアップの出どころを識別する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupSource {
    /// 稼働中の `settings.db` (= WAL を適用した有効な状態)
    Current,
    /// 世代バックアップ `settings.db.bak1` 〜 `settings.db.bak10`
    Bak(u8),
    /// バージョン跨ぎ前の `settings.db.preupgrade-v<version>`。
    /// String は data_dir の列挙で得た安全なファイル名 suffix のみを保持する。
    PreUpgrade(String),
}

impl BackupSource {
    /// 表示用ラベル。
    pub fn label(&self) -> String {
        match self {
            BackupSource::Current => "現在の設定".to_string(),
            BackupSource::Bak(n) => format!("バックアップ {n}"),
            BackupSource::PreUpgrade(version) => {
                format!("アップグレード前 (v{version})")
            }
        }
    }

    /// `<data_dir>` 直下のファイル名。
    pub fn filename(&self) -> String {
        match self {
            BackupSource::Current => "settings.db".to_string(),
            BackupSource::Bak(n) => format!("settings.db.bak{n}"),
            BackupSource::PreUpgrade(version) => {
                format!("settings.db.preupgrade-v{version}")
            }
        }
    }

    /// 「これは現状の settings.db そのもの」か。
    pub fn is_current(&self) -> bool {
        matches!(self, BackupSource::Current)
    }
}

/// 保存元バージョンと実行中バイナリの関係。
/// `RestoreCandidate` は最終的な deserialize 検証を復元直前にも行う。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupCompatibility {
    RestoreCandidate,
    NewerVersion,
    Unknown,
}

impl BackupCompatibility {
    pub fn can_attempt_restore(self) -> bool {
        self != Self::NewerVersion
    }
}

/// バックアップ 1 件のメタ情報。
#[derive(Debug, Clone)]
pub struct BackupSummary {
    pub source: BackupSource,
    pub mtime: Option<SystemTime>,
    pub size: u64,
    pub favorites: usize,
    pub tags: usize,
    pub video_resume: usize,
    pub vst3_plugins: usize,
    /// 当該 DB を最後に書いた mImageViewer のバージョン。
    /// `schema_meta.app_version` だけを正本とし、ファイル名に含まれる来歴とは混ぜない。
    pub content_app_version: Option<String>,
    /// content_app_version による事前判定。実データの最終検証は restore_from でも必ず行う。
    pub compatibility: BackupCompatibility,
    /// open / SELECT で出た非致命のエラー (= スキーマが古い / 表が無い等)。
    /// UI 側で「壊れている可能性」として表示する。
    pub partial_error: Option<String>,
}

/// `restore_from` の戻り値: 何を退避してどこに置いたか。
#[derive(Debug)]
pub struct RestoreReport {
    /// `before-restore-<ts>` 退避先パス一覧 (= ユーザーが手動で undo できる)。
    pub snapshot_paths: Vec<PathBuf>,
}

/// `full_reset` の戻り値。
#[derive(Debug)]
pub struct ResetReport {
    pub snapshot_paths: Vec<PathBuf>,
    pub deleted: Vec<PathBuf>,
}

/// 失敗時のエラー。
#[derive(Debug)]
pub enum RestoreError {
    Io(std::io::Error),
    /// バックアップ元ファイルが見つからない。
    SourceMissing(PathBuf),
    /// 復元元 bak を `SettingsDb::open` + `load_into_settings` で開き直したが
    /// 内容が壊れていて読めない (= スキーマ違反 / JSON 破損 / etc.)。
    /// 復元してもアプリが立ち上がらないので、`restore_from` の冒頭で弾く。
    ValidationFailed(String),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RestoreError::Io(e) => write!(f, "I/O エラー: {e}"),
            RestoreError::SourceMissing(p) => {
                write!(f, "復元元が見つかりません: {}", p.display())
            }
            RestoreError::ValidationFailed(msg) => {
                write!(f, "バックアップ内容を検証できませんでした: {msg}")
            }
        }
    }
}

impl std::error::Error for RestoreError {}

impl From<std::io::Error> for RestoreError {
    fn from(e: std::io::Error) -> Self {
        RestoreError::Io(e)
    }
}

/// 失敗の重大度。UI 側で「閉じる」 (= recoverable) と「アプリを終了して再起動」
/// (= terminal) のどちらに倒すかの分類に使う (Codex P2 / 2026-05-17 対応)。
///
/// - `Recoverable`: まだ何もファイルを触っていない or 触ったが完全に rollback 済み。
///   `SAVE_SUPPRESSED` も巻き戻しているので、ユーザーはダイアログを閉じてアプリを
///   続けて使える。
/// - `Terminal`: `set_global_db(None)` で SQLite ハンドルを落としたあと、または
///   `settings.db` 関連を変更した後の失敗。`SAVE_SUPPRESSED` は立ったままで、
///   in-memory `Settings` も disk と乖離している。続けて操作すると挙動が壊れるので、
///   アプリを **強制終了** して再起動を促す。
#[derive(Debug)]
pub enum RestoreFailure {
    Recoverable(RestoreError),
    Terminal(RestoreError),
}

impl RestoreFailure {
    pub fn error(&self) -> &RestoreError {
        match self {
            RestoreFailure::Recoverable(e) | RestoreFailure::Terminal(e) => e,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, RestoreFailure::Terminal(_))
    }
}

impl std::fmt::Display for RestoreFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error().fmt(f)
    }
}

impl std::error::Error for RestoreFailure {}

#[derive(Clone, Debug)]
pub(crate) enum SettingsFamilyAction {
    Restore(BackupSource),
    FullReset,
}

#[derive(Debug)]
pub(crate) enum SettingsFamilySuccess {
    Restore {
        source: BackupSource,
        report: RestoreReport,
    },
    FullReset(ResetReport),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReaderRelease {
    NotStarted,
    ConfirmedDropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MutationProof {
    NotEntered,
    RecoverableProven,
    MayHaveTouched,
}

#[derive(Clone)]
pub(crate) struct RemoteFavoritesRetry {
    control: crate::remote_ipc::RemoteSettingsReaderControl,
    generation: u64,
}

impl RemoteFavoritesRetry {
    pub(crate) fn retry(&self) -> Result<(), String> {
        self.control.retry_resume(self.generation)
    }
}

pub(crate) struct SettingsFamilyOperationResult {
    pub(crate) outcome: Result<SettingsFamilySuccess, RestoreFailure>,
    pub(crate) reader_release: ReaderRelease,
    pub(crate) mutation: MutationProof,
    pub(crate) remote_retry: Option<RemoteFavoritesRetry>,
    pub(crate) remote_resume_error: Option<String>,
}

pub(crate) enum SettingsFamilyOperationPoll {
    Running,
    Completed(SettingsFamilyOperationResult),
    WorkerFailed(String),
}

/// Owns the settings-family mutation worker until either a nonblocking UI poll observes that the
/// thread has finished or the process-exit boundary explicitly drains it. Receiving the result is
/// not itself proof that the worker returned, so the join handle remains part of this one owner.
pub(crate) struct SettingsFamilyOperationTask {
    receiver: std::sync::mpsc::Receiver<SettingsFamilyOperationResult>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SettingsFamilyOperationTask {
    #[cfg(test)]
    pub(crate) fn for_dialog_stability() -> (Self, std::sync::mpsc::Sender<()>) {
        let (release, parked) = std::sync::mpsc::channel();
        let (_result, receiver) = std::sync::mpsc::channel();
        // A pending task requires a live JoinHandle. This worker only owns a
        // channel wait; dropping the context's sender releases it without I/O.
        let handle = std::thread::spawn(move || {
            let _ = parked.recv();
        });
        (
            Self {
                receiver,
                handle: Some(handle),
            },
            release,
        )
    }

    #[cfg(test)]
    pub(crate) fn waiting_for_release_for_test(
        release: std::sync::mpsc::Receiver<()>,
        finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        let (tx, receiver) = std::sync::mpsc::sync_channel(1);
        let handle = std::thread::spawn(move || {
            release.recv().expect("test releases operation task");
            tx.send(SettingsFamilyOperationResult {
                outcome: Err(RestoreFailure::Recoverable(RestoreError::SourceMissing(
                    PathBuf::from("settings.db.bak1"),
                ))),
                reader_release: ReaderRelease::NotStarted,
                mutation: MutationProof::NotEntered,
                remote_retry: None,
                remote_resume_error: None,
            })
            .expect("test operation owner receives result");
            finished.store(true, std::sync::atomic::Ordering::Release);
        });
        Self {
            receiver,
            handle: Some(handle),
        }
    }

    pub(crate) fn poll_finished(&mut self) -> SettingsFamilyOperationPoll {
        let Some(handle) = self.handle.as_ref() else {
            return SettingsFamilyOperationPoll::WorkerFailed(
                "設定復旧 worker の所有権が失われました".to_owned(),
            );
        };
        if !handle.is_finished() {
            return SettingsFamilyOperationPoll::Running;
        }
        let handle = self.handle.take().expect("checked above");
        if handle.join().is_err() {
            crate::settings_db::set_save_suppressed(true);
            return SettingsFamilyOperationPoll::WorkerFailed(
                "設定復旧 worker が予期せず終了しました".to_owned(),
            );
        }
        match self.receiver.try_recv() {
            Ok(result) => SettingsFamilyOperationPoll::Completed(result),
            Err(error) => {
                crate::settings_db::set_save_suppressed(true);
                SettingsFamilyOperationPoll::WorkerFailed(format!(
                    "設定復旧 worker の結果を確認できませんでした: {error}"
                ))
            }
        }
    }

    pub(crate) fn finish_for_exit(mut self) -> Result<SettingsFamilyOperationResult, String> {
        let Some(handle) = self.handle.take() else {
            crate::settings_db::set_save_suppressed(true);
            return Err("設定復旧 worker の所有権が失われました".to_owned());
        };
        if handle.join().is_err() {
            crate::settings_db::set_save_suppressed(true);
            return Err("設定復旧 worker が終了処理中に予期せず終了しました".to_owned());
        }
        self.receiver.recv().map_err(|error| {
            crate::settings_db::set_save_suppressed(true);
            format!("設定復旧 worker の終了結果を確認できませんでした: {error}")
        })
    }
}

fn operation_error(message: impl Into<String>) -> RestoreError {
    RestoreError::ValidationFailed(message.into())
}

/// Start the complete settings-family ownership transition on a worker. The UI only polls the
/// returned channel; quiesce, SQLite checkpoint/replacement and persistent-reader reopen never
/// run on the UI thread.
#[cfg(test)]
pub(crate) fn start_settings_family_operation(
    data_dir: PathBuf,
    action: SettingsFamilyAction,
    remote_control: Option<crate::remote_ipc::RemoteSettingsReaderControl>,
    request_repaint: std::sync::Arc<dyn Fn() + Send + Sync + 'static>,
) -> Result<SettingsFamilyOperationTask, String> {
    start_settings_family_operation_with_activity(
        data_dir,
        action,
        remote_control,
        request_repaint,
        None,
    )
}

pub(crate) fn start_settings_family_operation_with_activity(
    data_dir: PathBuf,
    action: SettingsFamilyAction,
    remote_control: Option<crate::remote_ipc::RemoteSettingsReaderControl>,
    request_repaint: std::sync::Arc<dyn Fn() + Send + Sync + 'static>,
    activity: Option<crate::idle_prepare::owner::IdleActivity>,
) -> Result<SettingsFamilyOperationTask, String> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let handle = std::thread::Builder::new()
        .name("settings-family-mutation".to_owned())
        .spawn(move || {
            let result = run_settings_family_operation(&data_dir, action, remote_control);
            if result.outcome.is_ok()
                || result
                    .outcome
                    .as_ref()
                    .is_err_and(|failure| failure.is_terminal())
            {
                if let Some(activity) = &activity {
                    activity.stop_owner();
                }
            }
            let _ = tx.send(result);
            drop(activity);
            request_repaint();
        })
        .map_err(|error| format!("設定復旧 worker を開始できません: {error}"))?;
    Ok(SettingsFamilyOperationTask {
        receiver: rx,
        handle: Some(handle),
    })
}

fn run_settings_family_operation(
    data_dir: &Path,
    action: SettingsFamilyAction,
    remote_control: Option<crate::remote_ipc::RemoteSettingsReaderControl>,
) -> SettingsFamilyOperationResult {
    let permit = match crate::settings_db::quiesce_settings_family() {
        Ok(permit) => permit,
        Err(error) => {
            return SettingsFamilyOperationResult {
                outcome: Err(RestoreFailure::Recoverable(operation_error(format!(
                    "設定DBの排他的所有を開始できませんでした: {error}"
                )))),
                reader_release: ReaderRelease::NotStarted,
                mutation: MutationProof::NotEntered,
                remote_retry: None,
                remote_resume_error: None,
            };
        }
    };

    if let Some(control) = remote_control.as_ref()
        && let Err(error) = control.pause(&permit)
    {
        // The persistent reader's drop acknowledgement is unknown. Keep the family closed and
        // require restart; mutating or reopening ordinary access here would reintroduce the race.
        return SettingsFamilyOperationResult {
            outcome: Err(RestoreFailure::Terminal(operation_error(format!(
                "リモート設定readerの解放を確認できませんでした: {error}"
            )))),
            reader_release: ReaderRelease::NotStarted,
            mutation: MutationProof::NotEntered,
            remote_retry: None,
            remote_resume_error: None,
        };
    }
    let reader_release = ReaderRelease::ConfirmedDropped;

    let mutation_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match action {
        SettingsFamilyAction::Restore(source) => {
            restore_from_with_permit(data_dir, &source, &permit)
                .map(|report| SettingsFamilySuccess::Restore { source, report })
        }
        SettingsFamilyAction::FullReset => {
            full_reset_with_permit(data_dir, &permit).map(SettingsFamilySuccess::FullReset)
        }
    }));

    let outcome = match mutation_result {
        Ok(outcome) => outcome,
        Err(_) => {
            return SettingsFamilyOperationResult {
                outcome: Err(RestoreFailure::Terminal(operation_error(
                    "設定ファイルの変更中に予期しないエラーが発生しました",
                ))),
                reader_release,
                mutation: MutationProof::MayHaveTouched,
                remote_retry: None,
                remote_resume_error: None,
            };
        }
    };

    if !matches!(&outcome, Err(RestoreFailure::Recoverable(_))) {
        return SettingsFamilyOperationResult {
            outcome,
            reader_release,
            mutation: MutationProof::MayHaveTouched,
            remote_retry: None,
            remote_resume_error: None,
        };
    }

    let (remote_retry, remote_resume_error) = match remote_control {
        Some(control) => match control.resume_after_mutation(&permit) {
            Ok(()) => (None, None),
            Err(error) => (
                Some(RemoteFavoritesRetry {
                    control,
                    generation: permit.generation(),
                }),
                Some(error),
            ),
        },
        None => (None, None),
    };
    if let Err(error) = permit.resume_local() {
        return SettingsFamilyOperationResult {
            outcome: Err(RestoreFailure::Terminal(operation_error(format!(
                "設定DBの通常アクセスを再開できませんでした: {error}"
            )))),
            reader_release,
            mutation: MutationProof::MayHaveTouched,
            remote_retry: None,
            remote_resume_error,
        };
    }

    SettingsFamilyOperationResult {
        outcome,
        reader_release,
        mutation: MutationProof::RecoverableProven,
        remote_retry,
        remote_resume_error,
    }
}

// ──────────────────────────────────────────────────────────────────────
// 一覧
// ──────────────────────────────────────────────────────────────────────

/// `<data_dir>` 直下の現在 + bak1..bak10 + preupgrade snapshot を返す。
/// 存在しない世代はスキップ。各エントリのメタ情報読み取りに失敗しても、
/// `partial_error` を埋めて返す (= 行自体は表示する)。
pub fn list_backups(data_dir: &Path) -> Vec<BackupSummary> {
    let mut out = Vec::new();
    let current = data_dir.join("settings.db");
    if current.exists() {
        out.push(read_summary(BackupSource::Current, &current));
    }
    for n in 1..=10u8 {
        let path = data_dir.join(format!("settings.db.bak{n}"));
        if !path.exists() {
            continue;
        }
        out.push(read_summary(BackupSource::Bak(n), &path));
    }
    let mut preupgrade = std::fs::read_dir(data_dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let version = name.strip_prefix("settings.db.preupgrade-v")?;
            if version.is_empty() || !entry.path().is_file() {
                return None;
            }
            let modified = entry.metadata().and_then(|meta| meta.modified()).ok();
            Some((modified, version.to_string(), entry.path()))
        })
        .collect::<Vec<_>>();
    preupgrade.sort_by_key(|(modified, _, _)| std::cmp::Reverse(*modified));
    for (_, version, path) in preupgrade {
        out.push(read_summary(BackupSource::PreUpgrade(version), &path));
    }
    out
}

fn read_summary(source: BackupSource, path: &Path) -> BackupSummary {
    let (mut mtime, size) = match std::fs::metadata(path) {
        Ok(meta) => (meta.modified().ok(), meta.len()),
        Err(_) => (None, 0),
    };
    // Live settings may still be in WAL; backups use only their own file time.
    if source.is_current() {
        let mut wal = path.as_os_str().to_os_string();
        wal.push("-wal");
        let wal_mtime = std::fs::metadata(Path::new(&wal))
            .and_then(|meta| meta.modified())
            .ok();
        mtime = mtime.max(wal_mtime);
    }
    let mut summary = BackupSummary {
        source,
        mtime,
        size,
        favorites: 0,
        tags: 0,
        video_resume: 0,
        vst3_plugins: 0,
        content_app_version: None,
        compatibility: BackupCompatibility::Unknown,
        partial_error: None,
    };
    // sqlite を read-only で open。WAL siblings は無視 (bak には -wal が無いし、
    // 現在の settings.db は WAL 適用後の状態を取りたい = 通常 open でよい)。
    let conn_result = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY);
    let conn = match conn_result {
        Ok(c) => c,
        Err(e) => {
            summary.partial_error = Some(format!("DB を開けませんでした: {e}"));
            return summary;
        }
    };
    summary.favorites = count_table(&conn, "favorites").unwrap_or_else(|e| {
        summary
            .partial_error
            .get_or_insert_with(String::new)
            .push_str(&format!("favorites: {e}; "));
        0
    });
    summary.tags = count_table(&conn, "tags").unwrap_or_else(|e| {
        summary
            .partial_error
            .get_or_insert_with(String::new)
            .push_str(&format!("tags: {e}; "));
        0
    });
    summary.video_resume = count_table(&conn, "video_resume_positions").unwrap_or_else(|e| {
        summary
            .partial_error
            .get_or_insert_with(String::new)
            .push_str(&format!("video_resume_positions: {e}; "));
        0
    });
    summary.vst3_plugins = count_table(&conn, "vst3_plugins").unwrap_or_else(|e| {
        summary
            .partial_error
            .get_or_insert_with(String::new)
            .push_str(&format!("vst3_plugins: {e}; "));
        0
    });
    summary.content_app_version = conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = 'app_version'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok();
    // `BackupSource::PreUpgrade(version)` はファイル名由来の来歴表示だけを所有する。
    // 復元可否は、名前が unknown や別の有効 semver でも DB 内容の保存元版で判定する。
    summary.compatibility = backup_compatibility(summary.content_app_version.as_deref());
    summary
}

fn backup_compatibility(app_version: Option<&str>) -> BackupCompatibility {
    let Some(saved) = app_version else {
        return BackupCompatibility::Unknown;
    };
    let Ok(saved) = semver::Version::parse(saved.trim_start_matches('v')) else {
        return BackupCompatibility::Unknown;
    };
    let Ok(current) = semver::Version::parse(env!("CARGO_PKG_VERSION")) else {
        return BackupCompatibility::Unknown;
    };
    if saved > current {
        BackupCompatibility::NewerVersion
    } else {
        BackupCompatibility::RestoreCandidate
    }
}

fn count_table(conn: &Connection, table: &str) -> Result<usize, String> {
    // テーブル名は固定リテラル経由でのみ呼ぶ前提 (= SQL インジェクション余地なし)。
    let sql = format!("SELECT COUNT(*) FROM {table}");
    conn.query_row(&sql, [], |r| r.get::<_, i64>(0))
        .map(|n| n as usize)
        .map_err(|e| e.to_string())
}

// ──────────────────────────────────────────────────────────────────────
// 復元 / リセット
// ──────────────────────────────────────────────────────────────────────

/// `source` の内容で `<data_dir>/settings.db` を上書きする。WAL/SHM は削除。
///
/// 副作用 (成功時):
/// - 現状の家族 (`settings.db` / `-wal` / `-shm` / `bak1..bak10`) を
///   `<name>.before-restore-<unix秒>` に **コピー** して退避 (= rename ではない、
///   元ファイルは温存)。
/// - `GLOBAL_DB` の Arc を落とし、稼働中の SQLite ハンドルを閉じる (= 直後の
///   atomic rename が Windows でロックされないようにする)。
/// - `SAVE_SUPPRESSED = true` を立てて、以降の `with_db` 経由 save を全部止める。
///
/// 失敗の分類 (Codex P2 / 2026-05-17 対応):
/// - `RestoreFailure::Recoverable`: validate / snapshot 失敗 (= まだファイルを触って
///   いない)。`SAVE_SUPPRESSED` を復元開始時の状態へ戻し、settings.db も無傷。
///   通常起動からならアプリを使い続けられるが、設定ブート保護中なら抑止を維持する。
/// - `RestoreFailure::Terminal`: `set_global_db(None)` 後 (= 既に SQLite ハンドルを
///   落とした) の失敗。`SAVE_SUPPRESSED` は立ったまま、in-memory `Settings` も disk と
///   乖離する。続けて操作すると挙動が崩れるので、UI 側で **強制終了 + 再起動** を促す。
///
/// **削除順** (Codex P1 / 2026-05-17 対応): WAL/SHM を **先** に削除してから
/// `settings.db` を atomic rename で差し替える。逆順だと「新 main + 旧 WAL」の混合
/// 状態で失敗 return → アプリが続行 → 次回起動時に SQLite が salt mismatch で
/// confused になる可能性がある。WAL/SHM 削除が失敗した場合は **main 未変更** なので
/// 退路がある (= 次回起動で同じ settings.db を再 open するだけ)。
pub(crate) fn restore_from_with_permit(
    data_dir: &Path,
    source: &BackupSource,
    permit: &crate::settings_db::SettingsFamilyMutationPermit,
) -> Result<RestoreReport, RestoreFailure> {
    // 設定ブート保護モーダルから呼ばれた場合は既に true。Recoverable 失敗時に
    // false へ固定すると、読み込めなかった設定 DB に既定値を書き戻せる状態へ
    // 変わってしまうため、呼び出し時の状態を保存して戻す。
    let save_suppressed_before_restore = crate::settings_db::save_suppressed();

    // 1. 検証: 復元元が `SettingsDb::open + load_into_settings` まで通るか。
    //    壊れた bak (= sqlite として開けるが load 段階で Corrupted になる、e.g.
    //    settings_kv JSON 破損 / UUID 不正 / 必須テーブル欠落) を選んで「復元
    //    完了 → 次回起動で fail」 になるのを防ぐ。Codex P3 (2026-05-17) 対応。
    validate_backup(data_dir, source).map_err(RestoreFailure::Recoverable)?;

    // 2. ここから抑止フラグを立てる。以降の with_db 経由の save は全部止まる。
    crate::settings_db::set_save_suppressed(true);

    // 3. 現状家族を退避。ここで失敗したら settings.db は無傷なので
    //    suppress を復元開始時の状態へ戻して Recoverable で return。
    let ts = unix_seconds_now();
    let snapshot_paths = match snapshot_current_family(data_dir, ts) {
        Ok(s) => s,
        Err(e) => {
            crate::settings_db::set_save_suppressed(save_suppressed_before_restore);
            return Err(RestoreFailure::Recoverable(e));
        }
    };

    // 4. **bak 復元** のときだけ、稼働中の SQLite で `PRAGMA wal_checkpoint(TRUNCATE)`
    //    を走らせて WAL の全 frame を main に統合する。これで `settings.db` 自体が
    //    self-contained になり、後段の rename / WAL 削除が失敗しても「未 checkpoint の
    //    WAL データが消える」事故を避けられる (Codex P2 / 2026-05-17 対応)。
    //
    //    `Current` (= WAL 破棄が user 意図) では checkpoint しない (= 破棄したい
    //    WAL データを main に統合してしまうと操作意図に反する)。
    //
    //    **checkpoint 失敗は strict 扱い** (Codex P1 round 3 / 2026-05-17): busy 戻り値
    //    も検査して「実は何も checkpoint されていない」状態を弾く。失敗時は何もファイル
    //    を触っていないので suppress を復元開始時の状態へ戻して Recoverable で return する。
    //    (旧版は best-effort + log だったが、checkpoint 不完全のまま WAL を削除すると
    //    user の直近設定が永久に失われる。)
    if !source.is_current() {
        if let Err(e) = crate::settings_db::checkpoint_global_db_for_mutation(permit) {
            crate::settings_db::set_save_suppressed(save_suppressed_before_restore);
            return Err(RestoreFailure::Recoverable(RestoreError::ValidationFailed(
                format!("復元前の WAL チェックポイント (PRAGMA wal_checkpoint) に失敗: {e}"),
            )));
        }
    }

    // 5. GLOBAL_DB を None にして、最後の通常 SQLite handle を drop する。
    //    mutation permit は全 `with_db` closure の lease drain と Remote 永続 reader の
    //    drop ACK 後にだけここへ届くため、時間見積もりや rename retry を排他証明として
    //    使わない。
    if let Err(error) = crate::settings_db::take_global_db_for_mutation(data_dir, permit) {
        crate::settings_db::set_save_suppressed(save_suppressed_before_restore);
        return Err(RestoreFailure::Recoverable(RestoreError::ValidationFailed(
            format!("設定DBの排他的所有を確認できませんでした: {error}"),
        )));
    }

    // 6. **WAL/SHM を strict に削除** (Codex P1 round 3): 旧版は bak 復元時 best-effort
    //    だったが、`VACUUM INTO` で作った bak と旧 WAL の組み合わせでは salt mismatch
    //    が効かず、新 main + 旧 WAL の状態で SQLite が旧 WAL の行を **再適用** する
    //    ケースがある (= 復元が部分巻き戻る)。canonical 名から確実に外してから main
    //    rename に進む。
    //
    //    削除は SHM → WAL の順で行う。WAL は「未 checkpoint 分」を持つ本体なので
    //    最後に消し、途中失敗で Recoverable へ戻る場合に WAL 適用後の現行状態を残す。
    //    main は未変更なので失敗時は Recoverable: suppress を復元開始時の状態へ戻し、
    //    抑止されていなければ次回 with_db が lazy boot で同じ settings.db を再 open する
    //    (= checkpoint 済みなのでデータ無傷)。
    if let Err(e) = drop_wal_sidecars_strict(data_dir) {
        crate::settings_db::set_save_suppressed(save_suppressed_before_restore);
        return Err(RestoreFailure::Recoverable(e));
    }

    // 7. settings.db を atomic rename で差し替える (Current 選択時は no-op)。
    //    Current のときは「main を保ったまま WAL/SHM 破棄」が user 意図そのものなので、
    //    ここで何もせず success に倒す。
    //
    //    bak 復元の rename 失敗時: main 未変更 + checkpoint 済み + WAL/SHM 削除済み =
    //    user の元の設定は main にまるごと残っている状態。suppress を復元開始時の状態へ
    //    戻して Recoverable return する (抑止されていなければ次回 with_db lazy boot で
    //    main 再 open、データ無傷)。
    if !source.is_current() {
        let src_path = data_dir.join(source.filename());
        let main_path = data_dir.join("settings.db");
        if let Err(e) = replace_file_atomic_with_retry(&src_path, &main_path) {
            crate::settings_db::set_save_suppressed(save_suppressed_before_restore);
            return Err(RestoreFailure::Recoverable(e));
        }
    }

    Ok(RestoreReport { snapshot_paths })
}

/// 家族 (`settings.db` + `-wal` + `-shm` + `bak1..bak10`) をすべて削除する。
/// 削除前に同じ `before-restore-<ts>` パターンで退避 (= ユーザーが間違えて
/// 押した場合の救済材料を残す)。
///
/// **削除順** (Codex P1 / 2026-05-17 対応): `bak10..bak1` → `-shm` → `-wal` →
/// `settings.db` **最後**。途中失敗で settings.db が残れば次回起動が普通に通り、
/// ユーザーが再試行できる。逆順 (= main 最初) だと「main 不在 + family 残」状態で
/// 次回起動が `FailedFallbackDefault` (= 永久 save 抑止) に倒れる詰みパターンを作る。
///
/// 失敗の分類: `restore_from` と同じ。snapshot 前は `Recoverable`、`set_global_db(None)`
/// 後は `Terminal`。
///
/// 削除後、次回起動は `boot_settings_db_inner` で clean install 経路に入る。
pub(crate) fn full_reset_with_permit(
    data_dir: &Path,
    permit: &crate::settings_db::SettingsFamilyMutationPermit,
) -> Result<ResetReport, RestoreFailure> {
    // Worker-only: share the composition maintenance writer boundary.
    let _composition_lease = crate::book_composition::maintenance_at(data_dir)
        .map_err(|error| RestoreFailure::Recoverable(RestoreError::ValidationFailed(error)))?;
    let composition_path = data_dir.join("book_composition.db");
    let composition_connection =
        crate::book_composition::store::open_existing(&composition_path)
            .map_err(|error| RestoreFailure::Recoverable(RestoreError::ValidationFailed(error)))?;
    let save_suppressed_before_reset = crate::settings_db::save_suppressed();
    crate::settings_db::set_save_suppressed(true);

    let ts = unix_seconds_now();
    let mut snapshot_paths = match snapshot_current_family(data_dir, ts) {
        Ok(s) => s,
        Err(e) => {
            crate::settings_db::set_save_suppressed(save_suppressed_before_reset);
            return Err(RestoreFailure::Recoverable(e));
        }
    };

    if let Some(connection) = &composition_connection {
        let backup = data_dir.join(format!("book_composition.db.before-reset-{ts}"));
        if let Err(error) =
            connection.execute("VACUUM INTO ?1", [backup.to_string_lossy().as_ref()])
        {
            crate::settings_db::set_save_suppressed(save_suppressed_before_reset);
            return Err(RestoreFailure::Recoverable(RestoreError::ValidationFailed(
                error.to_string(),
            )));
        }
        snapshot_paths.push(backup);
    }

    // GLOBAL_DB を落として SQLite ハンドルを閉じる (= remove_file がロック失敗
    // するのを避ける)。⚠️ ここから先の失敗はすべて Terminal。
    if let Err(error) = crate::settings_db::take_global_db_for_mutation(data_dir, permit) {
        crate::settings_db::set_save_suppressed(save_suppressed_before_reset);
        return Err(RestoreFailure::Recoverable(RestoreError::ValidationFailed(
            format!("設定DBの排他的所有を確認できませんでした: {error}"),
        )));
    }

    if let Some(mut connection) = composition_connection {
        let transaction = connection.transaction().map_err(|error| {
            RestoreFailure::Terminal(RestoreError::ValidationFailed(error.to_string()))
        })?;
        transaction
            .execute("DELETE FROM book_compositions", [])
            .map_err(|error| {
                RestoreFailure::Terminal(RestoreError::ValidationFailed(error.to_string()))
            })?;
        transaction.commit().map_err(|error| {
            RestoreFailure::Terminal(RestoreError::ValidationFailed(error.to_string()))
        })?;
    }
    let mut deleted: Vec<PathBuf> = Vec::new();
    for name in family_deletion_order_main_last() {
        let p = data_dir.join(&name);
        let res = retry_io(
            10,
            std::time::Duration::from_millis(50),
            || match std::fs::remove_file(&p) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e),
            },
        );
        match res {
            Ok(true) => deleted.push(p),
            Ok(false) => {}
            Err(e) => return Err(RestoreFailure::Terminal(RestoreError::Io(e))),
        }
    }

    Ok(ResetReport {
        snapshot_paths,
        deleted,
    })
}

#[cfg(test)]
fn restore_from(data_dir: &Path, source: &BackupSource) -> Result<RestoreReport, RestoreFailure> {
    let permit = crate::settings_db::quiesce_settings_family().expect("test mutation permit");
    let result = restore_from_with_permit(data_dir, source, &permit);
    permit
        .resume_local()
        .expect("test restores settings-family access");
    result
}

#[cfg(test)]
fn full_reset(data_dir: &Path) -> Result<ResetReport, RestoreFailure> {
    let permit = crate::settings_db::quiesce_settings_family().expect("test mutation permit");
    let result = full_reset_with_permit(data_dir, &permit);
    permit
        .resume_local()
        .expect("test restores settings-family access");
    result
}

/// `full_reset` 用の削除順。`settings.db` を **最後** にして、途中失敗時の
/// 「main 不在 + family 残」を防ぐ (Codex P1 / 2026-05-17 対応)。
fn family_deletion_order_main_last() -> Vec<String> {
    let mut v: Vec<String> = (1..=10)
        .rev()
        .map(|n| format!("settings.db.bak{n}"))
        .collect();
    v.push("settings.db-shm".to_string());
    v.push("settings.db-wal".to_string());
    v.push("settings.db".to_string());
    v
}

// ──────────────────────────────────────────────────────────────────────
// 内部ヘルパ
// ──────────────────────────────────────────────────────────────────────

const OPERATION_IMPORT_BACKUP_LIMIT: usize = 10;

/// Extract only operation customization from an older generation.
///
/// `Current` must come from the live in-memory `Settings` so its WAL-backed
/// state cannot be missed. Older generations are copied to a private temporary
/// directory before `SettingsDb` opens them.
pub fn load_operation_customize(
    data_dir: &Path,
    source: &BackupSource,
) -> Result<crate::operation_customize_share::OperationCustomizeBundle, RestoreError> {
    if source.is_current() {
        return Err(RestoreError::ValidationFailed(
            "current operation customization must be read from live settings".to_string(),
        ));
    }
    let src = data_dir.join(source.filename());
    if !src.exists() {
        return Err(RestoreError::SourceMissing(src));
    }
    // 一意な scratch dir を tempfile で確保する (旧実装は `pid + nanos` の手組み名)。
    // ランダム suffix + RAII cleanup で、直列化された復元テスト群が同名 dir を再利用して
    // Windows の delete-pending / sharing violation race を踏むのを防ぐ。SettingsDb の
    // ハンドルは load_operation_customize_in_dir 内で drop されてから TempDir が drop
    // される (= handle クローズが temp 削除より先)。
    let tmp = tempfile::Builder::new()
        .prefix("mimageviewer-operation-import-")
        .tempdir()
        .map_err(RestoreError::Io)?;
    load_operation_customize_in_dir(tmp.path(), &src)
}

fn load_operation_customize_in_dir(
    tmp_base: &Path,
    src: &Path,
) -> Result<crate::operation_customize_share::OperationCustomizeBundle, RestoreError> {
    let settings = load_settings_copy_in_dir(tmp_base, src)?;
    Ok(
        crate::operation_customize_share::OperationCustomizeBundle::from_settings(&settings)
            .with_label("バックアップ"),
    )
}

/// Save the live operation customization immediately before a replace import.
/// Only the newest bounded set is retained.
pub fn backup_operation_customize_before_import(
    data_dir: &Path,
    bundle: &crate::operation_customize_share::OperationCustomizeBundle,
) -> Result<PathBuf, RestoreError> {
    std::fs::create_dir_all(data_dir)?;
    let timestamp = unix_seconds_now();
    let mut ordinal = 1u32;
    let path = loop {
        let suffix = if ordinal == 1 {
            String::new()
        } else {
            format!("-{ordinal}")
        };
        let candidate = data_dir.join(format!(
            "operation-customize.before-import-{timestamp}{suffix}.mivkeys.json"
        ));
        if !candidate.exists() {
            break candidate;
        }
        ordinal += 1;
    };
    let json = crate::operation_customize_share::to_json(bundle)
        .map_err(|error| RestoreError::ValidationFailed(error.to_string()))?;
    std::fs::write(&path, json)?;
    prune_operation_import_backups(data_dir)?;
    Ok(path)
}

fn prune_operation_import_backups(data_dir: &Path) -> Result<(), RestoreError> {
    let mut backups: Vec<_> = std::fs::read_dir(data_dir)?
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("operation-customize.before-import-")
                && name.ends_with(".mivkeys.json")
        })
        .collect();
    backups.sort_by_key(|entry| {
        std::cmp::Reverse(entry.metadata().and_then(|meta| meta.modified()).ok())
    });
    for entry in backups.into_iter().skip(OPERATION_IMPORT_BACKUP_LIMIT) {
        std::fs::remove_file(entry.path())?;
    }
    Ok(())
}

/// 選択した世代を temp dir に「settings.db」として展開し、`SettingsDb::open` +
/// `load_into_settings` まで通るか確認する。`Current` は実行中の DB 自身なので skip。
///
/// scratch dir は `tempfile` で一意名を確保する (`tempfile` は archive 変換で既に
/// production 依存に入っている)。旧実装は `pid + 秒` の手組み名だったため、同一秒に
/// 連続する復元呼び出し (= cargo test で直列化された復元テスト群) が同名 dir を
/// 再利用し、Windows の delete-pending / sharing violation race を誘発していた。
/// clean up は `TempDir` の Drop (= always-cleanup、失敗は無視) に任せる。
fn validate_backup(data_dir: &Path, source: &BackupSource) -> Result<(), RestoreError> {
    let src = data_dir.join(source.filename());
    if !src.exists() {
        return Err(RestoreError::SourceMissing(src));
    }
    if source.is_current() {
        // 実行中の `settings.db` は GLOBAL_DB で開かれているので、ここで
        // SettingsDb::open(tmp) しても自分自身の状態確認にならない。skip。
        return Ok(());
    }
    // SettingsDb ハンドルは validate_in_dir 内で drop されてから TempDir が drop される
    // (= handle クローズが temp 削除より先) 順序が保たれる。
    let tmp = tempfile::Builder::new()
        .prefix("mimageviewer-validate-")
        .tempdir()
        .map_err(RestoreError::Io)?;
    validate_in_dir(tmp.path(), &src)
}

fn validate_in_dir(tmp_base: &Path, src: &Path) -> Result<(), RestoreError> {
    load_settings_copy_in_dir(tmp_base, src).map(|_| ())
}

fn load_settings_copy_in_dir(
    tmp_base: &Path,
    src: &Path,
) -> Result<crate::settings::Settings, RestoreError> {
    let dst = tmp_base.join("settings.db");
    std::fs::copy(src, &dst).map_err(RestoreError::Io)?;
    match crate::settings_db::SettingsDb::open(tmp_base) {
        Ok(db) => db
            .load_into_settings()
            .map_err(|e| RestoreError::ValidationFailed(format!("読み込み失敗: {e}"))),
        Err(e) => Err(RestoreError::ValidationFailed(format!("open 失敗: {e}"))),
    }
}

fn snapshot_current_family(data_dir: &Path, ts: u64) -> Result<Vec<PathBuf>, RestoreError> {
    let mut out = Vec::new();
    for name in crate::settings_db::family_filenames() {
        let src = data_dir.join(&name);
        if !src.exists() {
            continue;
        }
        let dst = data_dir.join(format!("{}.before-restore-{}", name, ts));
        // 同一秒内の再復元で衝突するなら上書きする (= 古い退避は失っても致命ではない)。
        std::fs::copy(&src, &dst)?;
        out.push(dst);
    }
    Ok(out)
}

/// `src` の内容で `dst` を atomic に置換する。`copy → rename` パターン:
/// 1. `dst.restoring-tmp` に `src` を copy
/// 2. `dst.restoring-tmp` を `dst` に rename (Windows / Unix とも atomic)
///
/// SQLite ハンドルが直前まで `dst` を握っていた場合、稀に rename が短時間
/// ロック失敗する可能性があるので、50ms x 10 回まで retry する。
fn replace_file_atomic_with_retry(src: &Path, dst: &Path) -> Result<(), RestoreError> {
    let tmp = with_suffix(dst, ".restoring-tmp");
    if let Err(e) = std::fs::copy(src, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(RestoreError::Io(e));
    }
    let rename_result = retry_io(10, std::time::Duration::from_millis(50), || {
        std::fs::rename(&tmp, dst)
    });
    match rename_result {
        Ok(()) => Ok(()),
        Err(e) => {
            // rename 失敗 → tmp を掃除。`dst` は無傷 (rename は atomic)。
            let _ = std::fs::remove_file(&tmp);
            Err(RestoreError::Io(e))
        }
    }
}

/// WAL/SHM を retry 付きで削除する。NotFound は成功扱い。最後まで残ったら error。
///
/// 2026-05-17 Codex P1 round 3 対応: 旧版で bak 復元時に best-effort 削除に倒していた
/// 経路は廃止した。理由は、`VACUUM INTO` で作った bak と旧 WAL の組み合わせでは WAL
/// salt mismatch ガードが効かず、SQLite が旧 WAL の行を新 main に再適用しうるため。
/// canonical 名から確実に削除できたことを担保してから rename に進む。
fn drop_wal_sidecars_strict(data_dir: &Path) -> Result<(), RestoreError> {
    for name in sidecar_deletion_order_wal_last() {
        let p = data_dir.join(name);
        let result =
            retry_io(
                10,
                std::time::Duration::from_millis(50),
                || match std::fs::remove_file(&p) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e),
                },
            );
        if let Err(e) = result {
            return Err(RestoreError::Io(e));
        }
    }
    Ok(())
}

fn sidecar_deletion_order_wal_last() -> [&'static str; 2] {
    ["settings.db-shm", "settings.db-wal"]
}

fn retry_io<F, T>(
    max_attempts: usize,
    delay: std::time::Duration,
    mut op: F,
) -> Result<T, std::io::Error>
where
    F: FnMut() -> Result<T, std::io::Error>,
{
    debug_assert!(max_attempts > 0);
    let mut last_err: Option<std::io::Error> = None;
    for attempt in 0..max_attempts {
        if attempt > 0 {
            std::thread::sleep(delay);
        }
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.expect("max_attempts > 0 なので必ず 1 度は op が走る"))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn unix_seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ──────────────────────────────────────────────────────────────────────
// テスト
// ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_summary_time_includes_wal_but_backups_keep_their_own_time() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("settings.db");
        let wal = tmp.path().join("settings.db-wal");
        let base = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let later = base + std::time::Duration::from_secs(120);
        let file = std::fs::File::create(&db).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(base))
            .unwrap();
        drop(file);
        assert_eq!(read_summary(BackupSource::Current, &db).mtime, Some(base));
        let file = std::fs::File::create(&wal).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(later))
            .unwrap();
        assert_eq!(read_summary(BackupSource::Current, &db).mtime, Some(later));
        assert_eq!(read_summary(BackupSource::Bak(1), &db).mtime, Some(base));
        file.set_times(
            std::fs::FileTimes::new().set_modified(base - std::time::Duration::from_secs(120)),
        )
        .unwrap();
        assert_eq!(read_summary(BackupSource::Current, &db).mtime, Some(base));
    }

    use crate::settings::Settings;
    use crate::settings_db::{DataDirOverrideGuard, SettingsDb};

    /// 並列 `cargo test` のもとでは、AV / Windows Search インデクサ / 直前に閉じた
    /// SQLite ハンドルが settings.db 家族ファイルを一瞬ロックし、`restore_from` /
    /// `full_reset` の snapshot 前に起きた transient な `Recoverable(Io)` も同様に再試行
    /// できる。削除開始後の失敗は `Terminal` であり、部分削除済みの可能性があるため
    /// この helper では再試行しない。
    ///
    /// `Recoverable` は「まだファイルを変更していない = 安全に再試行できる」契約なので
    /// (`restore_from` の失敗は全て `Recoverable`。`full_reset` は削除前の snapshot 失敗のみ
    /// `Recoverable`)、テスト側では **transient な IO 失敗に限り** リトライしてロックが
    /// 解けるのを待つ。`Terminal` や `ValidationFailed` のような恒久エラーは即座に返し、
    /// 本物のバグを握り潰さない。
    fn retry_on_transient_lock<T>(
        mut op: impl FnMut() -> Result<T, RestoreFailure>,
    ) -> Result<T, RestoreFailure> {
        // 最大 40 回リトライ (× 50ms = 2s)。並列テストの transient lock は通常 1s 未満で解ける。
        let mut result = op();
        let mut retries = 0;
        while retries < 40 {
            match &result {
                Err(f) if !f.is_terminal() && matches!(f.error(), RestoreError::Io(_)) => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    result = op();
                    retries += 1;
                }
                _ => break,
            }
        }
        result
    }

    #[test]
    fn composition_full_reset_snapshots_and_clears_only_composition_records() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        std::fs::write(dir.join("settings.db"), b"main").unwrap();
        let path = dir.join("book_composition.db");
        crate::book_composition::initialize_database_at(&path).unwrap();
        let root = dir.join("original.pdf");
        let scope = crate::book_scope::BookScopeKey::document(&root).unwrap();
        let composition = crate::book_composition::fixtures::four_page_book(
            crate::book_composition::ReadingDirection::Ltr,
        );
        {
            let connection = Connection::open(&path).unwrap();
            crate::book_composition::store::replace_row_in(
                &connection,
                "book_compositions",
                &scope.storage_key(),
                &crate::book_composition::PageDomain::Document,
                &composition,
            )
            .unwrap();
        }
        std::fs::write(dir.join("spread_shift.db"), b"untouched").unwrap();
        std::fs::write(dir.join("mimageviewer.dat"), b"untouched backup").unwrap();
        let report = full_reset(dir).unwrap();
        let backup = report
            .snapshot_paths
            .iter()
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("book_composition.db.before-reset-")
            })
            .unwrap();
        let restored = Connection::open(backup).unwrap();
        let rows = crate::book_composition::store::load_rows(&restored).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[&scope.storage_key()].composition.page_order,
            composition.page_order
        );
        assert!(
            crate::book_composition::store::load_rows(&Connection::open(path).unwrap())
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            std::fs::read(dir.join("spread_shift.db")).unwrap(),
            b"untouched"
        );
        assert_eq!(
            std::fs::read(dir.join("mimageviewer.dat")).unwrap(),
            b"untouched backup"
        );
    }

    #[test]
    fn composition_full_reset_unknown_store_protects_settings_and_composition_bytes() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        std::fs::write(dir.join("settings.db"), b"settings-original").unwrap();
        let path = dir.join("book_composition.db");
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch("PRAGMA user_version=99;").unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            full_reset(dir),
            Err(RestoreFailure::Recoverable(_))
        ));
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert_eq!(
            std::fs::read(dir.join("settings.db")).unwrap(),
            b"settings-original"
        );
    }

    /// `list_backups` は存在する世代だけ返し、無い世代はスキップする。
    #[test]
    fn list_backups_skips_missing_generations() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // bak3 だけ用意 (= bak1/bak2 は無い)。
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
            db.backup_to(&dir.join("settings.db.bak3")).unwrap();
        }
        let summaries = list_backups(dir);
        // 「現在」 + bak3 = 2 件
        assert_eq!(summaries.len(), 2);
        assert!(matches!(summaries[0].source, BackupSource::Current));
        assert!(matches!(summaries[1].source, BackupSource::Bak(3)));
        assert_eq!(
            summaries[1].content_app_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(
            summaries[1].compatibility,
            BackupCompatibility::RestoreCandidate
        );
    }

    #[test]
    fn list_backups_includes_preupgrade_snapshot_with_saved_version() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
            db.backup_to(&dir.join("settings.db.preupgrade-v2.4.1"))
                .unwrap();
        }

        let summaries = list_backups(dir);
        let preupgrade = summaries
            .iter()
            .find(|summary| {
                matches!(
                    &summary.source,
                    BackupSource::PreUpgrade(version) if version == "2.4.1"
                )
            })
            .expect("preupgrade snapshot must be listed");
        assert_eq!(
            preupgrade.content_app_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(preupgrade.source.label(), "アップグレード前 (v2.4.1)");
    }

    #[test]
    fn list_backups_marks_newer_saved_version_unavailable() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        let conn = Connection::open(dir.join("settings.db.bak1")).unwrap();
        conn.execute(
            "UPDATE schema_meta SET value = '999.0.0' WHERE key = 'app_version'",
            [],
        )
        .unwrap();
        drop(conn);

        let summaries = list_backups(dir);
        let newer = summaries
            .iter()
            .find(|summary| summary.source == BackupSource::Bak(1))
            .unwrap();
        assert_eq!(newer.content_app_version.as_deref(), Some("999.0.0"));
        assert_eq!(newer.compatibility, BackupCompatibility::NewerVersion);
        assert!(!newer.compatibility.can_attempt_restore());
    }

    #[test]
    fn preupgrade_provenance_never_overrides_content_compatibility() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
            for provenance in ["unknown", "2.4.1"] {
                let path = dir.join(format!("settings.db.preupgrade-v{provenance}"));
                db.backup_to(&path).unwrap();
            }
        }
        for provenance in ["unknown", "2.4.1"] {
            let path = dir.join(format!("settings.db.preupgrade-v{provenance}"));
            let conn = Connection::open(&path).unwrap();
            conn.execute(
                "UPDATE schema_meta SET value = '999.0.0' WHERE key = 'app_version'",
                [],
            )
            .unwrap();
        }

        let summaries = list_backups(dir);
        for provenance in ["unknown", "2.4.1"] {
            let summary = summaries
                .iter()
                .find(|summary| {
                    matches!(
                        &summary.source,
                        BackupSource::PreUpgrade(value) if value == provenance
                    )
                })
                .unwrap();
            assert_eq!(summary.content_app_version.as_deref(), Some("999.0.0"));
            assert_eq!(summary.compatibility, BackupCompatibility::NewerVersion);
            assert_eq!(
                summary.source.label(),
                format!("アップグレード前 (v{provenance})")
            );
        }
    }

    /// `restore_from(Bak(n))` は `settings.db` を bak の内容で上書きし、
    /// 元の状態を `before-restore-<ts>` に退避する。
    #[test]
    fn restore_from_bak_swaps_main_and_snapshots_prev() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();

        // 「悪い state (= favorites 空)」を settings.db に書き、
        // 「良い state (= favorites 2 件)」を bak1 として保存する。
        let good_state = sample_settings();
        let bad_state = Settings::default();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&good_state).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
            db.save_full(&bad_state).unwrap();
        }
        // 復元実行
        let report = retry_on_transient_lock(|| restore_from(dir, &BackupSource::Bak(1))).unwrap();
        assert!(!report.snapshot_paths.is_empty(), "snapshot を取っている");
        assert!(
            report.snapshot_paths.iter().any(|p| p
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("settings.db.before-restore-")),
            "before-restore-<ts> が作られている"
        );

        // 復元直後に WAL/SHM は消えていること (= SettingsDb::open 前に確認しないと
        // 再 open で新しい WAL が作られてしまう)。
        assert!(!dir.join("settings.db-wal").exists());
        assert!(!dir.join("settings.db-shm").exists());

        // save 抑止が立っている。
        assert!(crate::settings_db::save_suppressed());

        // 復元後の settings.db は good_state を読み返せるはず。
        // 注: with_db は SaveSuppressed が立っているので SettingsDb::open で直接読む。
        let db = SettingsDb::open(dir).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.favorites.len(), good_state.favorites.len());
    }

    /// `full_reset` は家族を全削除し、退避を作る。
    #[test]
    fn full_reset_deletes_entire_family_and_snapshots() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // This test owns the family-file deletion/snapshot contract, not SQLite's
        // VACUUM INTO behavior (covered by SettingsDb tests). Plain closed files keep
        // it independent from AV/indexer locks on freshly-created SQLite snapshots
        // during parallel `cargo test` runs on Windows.
        std::fs::write(dir.join("settings.db"), b"main").unwrap();
        std::fs::write(dir.join("settings.db.bak1"), b"bak1").unwrap();
        std::fs::write(dir.join("settings.db.bak2"), b"bak2").unwrap();
        let report = retry_on_transient_lock(|| full_reset(dir)).unwrap();
        // 退避は最低でも main + bak1 + bak2 の 3 つ (WAL/SHM は有無依存)。
        assert!(report.snapshot_paths.len() >= 3);
        // 削除されたものに settings.db / bak1 / bak2 が含まれる。
        let deleted_names: Vec<String> = report
            .deleted
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(deleted_names.iter().any(|n| n == "settings.db"));
        assert!(deleted_names.iter().any(|n| n == "settings.db.bak1"));
        assert!(deleted_names.iter().any(|n| n == "settings.db.bak2"));

        // family 系ファイルは消えている (= 次回起動は clean install 経路)。
        assert!(!dir.join("settings.db").exists());
        assert!(!dir.join("settings.db.bak1").exists());
        assert!(!dir.join("settings.db.bak2").exists());

        // 退避ファイル (before-restore-*) は残っている。
        let entries: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
        let has_snapshot = entries
            .iter()
            .any(|e| e.file_name().to_string_lossy().contains(".before-restore-"));
        assert!(has_snapshot, "before-restore-* が残っているはず");
    }

    /// 2026-05-17 Codex P1 対応の回帰テスト: 稼働中の `GLOBAL_DB` (= SQLite ハンドル
    /// が settings.db を握っている) の状態で復元しても、ロックエラーで失敗せず
    /// settings.db が正しく差し替わること。
    #[test]
    fn restore_from_works_with_live_global_db_handle() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let good_state = sample_settings();
        let bad_state = Settings::default();
        // good_state を bak1 に取り、settings.db には bad_state を書いた状態を作る。
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&good_state).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
            db.save_full(&bad_state).unwrap();
        }
        // `boot_settings_db` で GLOBAL_DB を populate する (= 実アプリと同じ状態)。
        let outcome = crate::settings_db::boot_settings_db(dir);
        assert!(outcome.db.is_some(), "GLOBAL_DB に Arc がセットされる");
        assert_eq!(outcome.settings.favorites.len(), bad_state.favorites.len());
        // outcome 自体は drop するが、GLOBAL_DB が Arc を保持しているので
        // SQLite ハンドルは生きたまま。restore_from が `set_global_db(None)` で
        // 確実に閉じてからファイル操作する経路を踏む。
        drop(outcome);

        let report = retry_on_transient_lock(|| restore_from(dir, &BackupSource::Bak(1)))
            .expect("生きた GLOBAL_DB の状態でも復元は成功する");
        assert!(!report.snapshot_paths.is_empty());

        // WAL/SHM は確実に消えていること (Codex P1: "破棄できたことを保証")。
        assert!(!dir.join("settings.db-wal").exists());
        assert!(!dir.join("settings.db-shm").exists());

        // settings.db は good_state の内容になっている。
        let db = SettingsDb::open(dir).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.favorites.len(), good_state.favorites.len());
    }

    /// 2026-05-17 Codex P3 対応: 壊れた bak (= sqlite として開けるが
    /// load_into_settings で Corrupted になる) を選んだら、`ValidationFailed` で
    /// 失敗して settings.db は **無傷のまま**、save 抑止を呼び出し時から変えないこと。
    #[test]
    fn restore_from_corrupted_bak_fails_validation_and_preserves_state() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        // 正常な settings.db を用意。
        let original = sample_settings();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&original).unwrap();
            // WAL を main に統合して settings.db を self-contained にする。この経路の
            // restore_from(Bak) は validate 失敗で main を **書き換えない** ので、末尾の
            // 再 open は「setup で書いた main が close-on-drop の checkpoint で永続化された」
            // ことに依存する。並列テストの高負荷下では AV / インデクサが -wal / -shm を
            // 一瞬握って close 時 checkpoint が不完全になり、再 open が 0 favorites を
            // 読む race がある (2026-07-12 flake)。明示 checkpoint で決定的にする。
            db.checkpoint_truncate().unwrap();
        }
        // bak1 として「sqlite ヘッダではない」16 バイトを書く (= open 段階で Corrupted)。
        std::fs::write(dir.join("settings.db.bak1"), b"NOT A SQLITE DB!").unwrap();

        let save_suppressed_before_restore = crate::settings_db::save_suppressed();
        let failure = restore_from(dir, &BackupSource::Bak(1))
            .expect_err("壊れた bak は validate で弾かれる");
        // Recoverable で、内訳は ValidationFailed (= 何もファイルを触っていない失敗)。
        assert!(
            !failure.is_terminal(),
            "validate 失敗は Recoverable (= アプリ続行可) であるべき"
        );
        assert!(
            matches!(failure.error(), RestoreError::ValidationFailed(_)),
            "expected ValidationFailed, got: {failure:?}"
        );

        // settings.db は無傷で original を読み返せる。
        let db = SettingsDb::open(dir).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.favorites.len(), original.favorites.len());

        // 通常起動では save 抑止を新たに立てない。
        assert_eq!(
            crate::settings_db::save_suppressed(),
            save_suppressed_before_restore,
            "validate 失敗は呼び出し時の save 抑止状態を変えてはならない"
        );

        // 非互換 / 読み込み失敗のブート保護中から復元を試した場合は、失敗後も
        // 抑止を解除しない。既定設定が unreadable な DB を上書きするのを防ぐ。
        crate::settings_db::set_save_suppressed(true);
        let failure = restore_from(dir, &BackupSource::Bak(1))
            .expect_err("ブート保護中でも壊れた bak は validate で弾かれる");
        assert!(!failure.is_terminal());
        assert!(
            crate::settings_db::save_suppressed(),
            "ブート保護中の復元失敗で save 抑止を解除してはならない"
        );
    }

    /// 2026-05-17 Codex P2 対応: bak 復元の冒頭で `wal_checkpoint(TRUNCATE)` を走らせて
    /// `settings.db` を self-contained にする。これで rename 失敗時に「未 checkpoint の
    /// WAL データが消える」事故を避けられる。
    ///
    /// 直接テストできるのは「Bak 復元成功後に WAL が残っていない」+「復元後の main
    /// に最新データがある」の組合せで、checkpoint が走ったことの間接的な観測になる。
    #[test]
    fn restore_from_bak_checkpoints_wal_before_swap() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();

        // bak1 に "古い state" を用意。
        let old_state = {
            let mut s = Settings::default();
            s.add_favorite("old".into(), std::path::PathBuf::from(r"C:\old"));
            s
        };
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&old_state).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        // 実 app 状態を再現: boot で GLOBAL_DB を populate し、追加 save を走らせて
        // WAL に未 checkpoint frame を作る。
        let outcome = crate::settings_db::boot_settings_db(dir);
        assert!(outcome.db.is_some());
        // 何回か save を回す。これで WAL に frame が積まれる (sqlite のデフォルト
        // auto-checkpoint 閾値 = 1000 page / 約 4MB なので、数回の save では発火しない)。
        let mut newer = old_state.clone();
        for i in 0..5 {
            newer.add_favorite(format!("new{i}"), std::path::PathBuf::from("C:\\new"));
            crate::settings_db::with_db_result(|db| db.save_full(&newer)).unwrap();
        }
        // 本番では `GLOBAL_DB` が Arc の唯一の所有者なので、`outcome.db` の clone を
        // drop して同じ状況を作る。これを残すと `set_global_db(None)` が Arc を落とし
        // きれず、Windows で rename が PermissionDenied になる。
        drop(outcome);

        // 復元実行 (bak1 = 古い state へ戻す)。
        // 復元成功 = checkpoint も無事に走ったとみなす (= 失敗してもベストエフォートで
        // 続行するが、ここでは本番想定のスムーズな成功経路を見たい)。
        let report = retry_on_transient_lock(|| restore_from(dir, &BackupSource::Bak(1)))
            .expect("checkpoint + 復元は成功する");
        assert!(!report.snapshot_paths.is_empty());

        // 復元後の WAL は最終的に消える (bak 復元の best-effort delete 経路でも、
        // 同プロセス内ならハンドルが drop 済みで削除が通る前提)。
        assert!(!dir.join("settings.db-wal").exists());

        // 復元後の main = bak1 = old_state。
        let db = SettingsDb::open(dir).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.favorites.len(), old_state.favorites.len());
    }

    /// 2026-05-17 Codex P1 対応: `full_reset` の削除順は **main 最後**。
    /// 万一途中で失敗しても settings.db が残るので、次回起動が `FailedFallbackDefault`
    /// に倒れない (= 永久 save 抑止の詰みパターンを防ぐ)。
    #[test]
    fn full_reset_deletion_order_keeps_main_last() {
        let order = family_deletion_order_main_last();
        // 末尾は必ず settings.db。
        assert_eq!(order.last().map(String::as_str), Some("settings.db"));
        // main は 1 度だけ登場 (= 順序リストに重複なし)。
        let main_count = order.iter().filter(|n| n.as_str() == "settings.db").count();
        assert_eq!(main_count, 1);
        // bak10 は main より前。
        let bak10_idx = order.iter().position(|n| n == "settings.db.bak10").unwrap();
        let main_idx = order.iter().position(|n| n == "settings.db").unwrap();
        assert!(bak10_idx < main_idx, "bak10 は main より前に消す");
        // -wal / -shm も main より前。
        let wal_idx = order.iter().position(|n| n == "settings.db-wal").unwrap();
        let shm_idx = order.iter().position(|n| n == "settings.db-shm").unwrap();
        assert!(wal_idx < main_idx);
        assert!(shm_idx < main_idx);
    }

    /// Current 復元では WAL 破棄がデータ破棄そのものなので、WAL は最後に消す。
    /// SHM 削除で失敗した場合は WAL が残り、Recoverable として現行状態へ戻れる。
    #[test]
    fn sidecar_deletion_order_keeps_wal_last() {
        let order = sidecar_deletion_order_wal_last();
        assert_eq!(order, ["settings.db-shm", "settings.db-wal"]);
    }

    /// `current` を選んだケースでは bak の中身に依存しないので validate は skip。
    /// WAL/SHM の破棄だけ走り、settings.db は無傷で残る。
    #[test]
    fn restore_from_current_drops_wal_but_keeps_main() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let state = sample_settings();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&state).unwrap();
            // まず main へ checkpoint して「無傷であるべき good state」を self-contained に
            // 永続化する。これで末尾の再 open は close-on-drop の checkpoint 成否 (並列高負荷下で
            // AV / インデクサの -wal/-shm ロックにより不完全化しうる) に依存しなくなる。
            db.checkpoint_truncate().unwrap();
            // その後、何回か save を回して WAL に (Current 復元が破棄する) frame を積む。
            // main は既に durable なので、この WAL が checkpoint されなくても再 open は無事。
            for _ in 0..3 {
                db.save_full(&state).unwrap();
            }
        }
        // WAL がディスクに残るのは sqlite の checkpoint タイミング次第なので、
        // ここでは「WAL/SHM が消えていること」 + 「main が無傷」だけを確認する。
        let report = retry_on_transient_lock(|| restore_from(dir, &BackupSource::Current)).unwrap();
        assert!(!dir.join("settings.db-wal").exists());
        assert!(!dir.join("settings.db-shm").exists());
        let db = SettingsDb::open(dir).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.favorites.len(), state.favorites.len());
        let _ = report;
    }

    #[test]
    fn tools_menu_v411_generation_import_uses_shared_migration_without_changing_source() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let backup = dir.join("settings.db.bak1");
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }
        {
            let conn = rusqlite::Connection::open(dir.join("settings.db")).unwrap();
            conn.execute(
                "UPDATE settings_kv SET value = ?1 WHERE key = 'menu_layout'",
                [crate::keymap::V411_MENU_LAYOUT_FIXTURE],
            )
            .unwrap();
        }
        std::fs::copy(dir.join("settings.db"), &backup).unwrap();
        let before = std::fs::read(&backup).unwrap();
        let bundle = load_operation_customize(dir, &BackupSource::Bak(1)).unwrap();
        let expected: crate::keymap::MenuLayoutSettings =
            serde_json::from_str(crate::keymap::V411_MENU_LAYOUT_FIXTURE).unwrap();
        assert_eq!(bundle.menu_layout, expected);
        assert_eq!(std::fs::read(&backup).unwrap(), before);
    }

    #[test]
    fn load_operation_customize_extracts_three_fields_from_generation() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let mut expected = sample_settings();
        expected.keymap.overrides = vec![crate::keymap::KeyBindingOverride {
            action: "GridPin".to_string(),
            chords: vec!["Ctrl+P".to_string()],
        }];
        expected.ring_shortcuts.mouse_ring_help_visible = false;
        expected.menu_layout.hidden_commands = vec!["SettingsOperationCustomize".to_string()];
        expected.fullscreen_primary_click =
            crate::settings::FullscreenPrimaryClickMode::DoubleClickClose;
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&expected).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
            db.save_full(&Settings::default()).unwrap();
        }

        let bundle = load_operation_customize(dir, &BackupSource::Bak(1)).unwrap();
        assert_eq!(bundle.keymap, expected.keymap);
        assert_eq!(bundle.ring_shortcuts, expected.ring_shortcuts);
        assert_eq!(bundle.menu_layout, expected.menu_layout);
        assert_eq!(
            bundle.fullscreen_primary_click,
            expected.fullscreen_primary_click
        );
    }

    #[test]
    fn load_operation_customize_rejects_corrupted_generation_without_touching_main() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let expected = sample_settings();
        {
            let db = SettingsDb::create_new(dir).unwrap();
            db.save_full(&expected).unwrap();
            // WAL を main に統合して settings.db を self-contained にする。load_operation_customize
            // は main を **一切触らない** (壊れた bak を scratch dir に copy して検証するだけ) ので、
            // 末尾の再 open は setup の main 永続化に依存する。並列テストの高負荷下では
            // close-on-drop の checkpoint が AV / インデクサの -wal/-shm 一時ロックで不完全になり、
            // 再 open が 0 favorites を読む race がある (2026-07-12 flake)。明示 checkpoint で決定的にする。
            db.checkpoint_truncate().unwrap();
        }
        std::fs::write(dir.join("settings.db.bak1"), b"NOT A SQLITE DB!").unwrap();

        let error = load_operation_customize(dir, &BackupSource::Bak(1)).unwrap_err();
        assert!(matches!(error, RestoreError::ValidationFailed(_)));
        let db = SettingsDb::open(dir).unwrap();
        let loaded = db.load_into_settings().unwrap();
        assert_eq!(loaded.favorites.len(), expected.favorites.len());
    }

    #[test]
    fn before_import_backup_is_valid_bundle_and_retention_is_bounded() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let mut settings = sample_settings();
        settings.fullscreen_primary_click =
            crate::settings::FullscreenPrimaryClickMode::DoubleClickClose;
        let bundle =
            crate::operation_customize_share::OperationCustomizeBundle::from_settings(&settings);
        let first = backup_operation_customize_before_import(dir, &bundle).unwrap();
        let text = std::fs::read_to_string(first).unwrap();
        assert_eq!(
            crate::operation_customize_share::parse_json(&text)
                .unwrap()
                .bundle
                .keymap,
            bundle.keymap
        );
        assert_eq!(
            crate::operation_customize_share::parse_json(&text)
                .unwrap()
                .bundle
                .fullscreen_primary_click,
            bundle.fullscreen_primary_click
        );

        for _ in 0..OPERATION_IMPORT_BACKUP_LIMIT + 2 {
            backup_operation_customize_before_import(dir, &bundle).unwrap();
        }
        let count = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("operation-customize.before-import-")
            })
            .count();
        assert_eq!(count, OPERATION_IMPORT_BACKUP_LIMIT);
    }

    #[test]
    fn operation_recoverable_failure_reopens_process_settings_access() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let db = SettingsDb::create_new(dir).unwrap();
        db.save_full(&sample_settings()).unwrap();
        drop(db);

        let completed = run_settings_family_operation(
            dir,
            SettingsFamilyAction::Restore(BackupSource::Bak(1)),
            None,
        );
        assert!(matches!(
            completed.outcome,
            Err(RestoreFailure::Recoverable(_))
        ));
        assert_eq!(completed.reader_release, ReaderRelease::ConfirmedDropped);
        assert_eq!(completed.mutation, MutationProof::RecoverableProven);
        assert!(completed.remote_retry.is_none());
        crate::settings_db::with_db_result(|db| db.load_sort_order())
            .expect("ordinary settings access resumes after a recoverable result");
    }

    #[test]
    fn operation_start_returns_while_worker_waits_for_an_existing_reader() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let db = SettingsDb::create_new(dir).unwrap();
        db.save_full(&sample_settings()).unwrap();
        drop(db);
        let active = crate::settings_db::acquire_settings_family_read_lease().unwrap();
        let repainted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let repaint_flag = std::sync::Arc::clone(&repainted);

        let mut task = start_settings_family_operation(
            dir.to_path_buf(),
            SettingsFamilyAction::Restore(BackupSource::Bak(1)),
            None,
            std::sync::Arc::new(move || {
                repaint_flag.store(true, std::sync::atomic::Ordering::Release)
            }),
        )
        .expect("spawn mutation worker without waiting for the active read");
        assert!(matches!(
            task.poll_finished(),
            SettingsFamilyOperationPoll::Running
        ));
        drop(active);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let completed = loop {
            match task.poll_finished() {
                SettingsFamilyOperationPoll::Running => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::yield_now();
                }
                SettingsFamilyOperationPoll::Completed(completed) => break completed,
                SettingsFamilyOperationPoll::WorkerFailed(error) => {
                    panic!("worker failed: {error}")
                }
            }
        };
        assert!(matches!(
            completed.outcome,
            Err(RestoreFailure::Recoverable(_))
        ));
        assert!(repainted.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn operation_success_keeps_family_quiesced_for_required_application_exit() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let db = SettingsDb::create_new(dir).unwrap();
        db.save_full(&sample_settings()).unwrap();
        drop(db);

        let completed = run_settings_family_operation(dir, SettingsFamilyAction::FullReset, None);
        assert!(matches!(
            completed.outcome,
            Ok(SettingsFamilySuccess::FullReset(_))
        ));
        assert_eq!(completed.reader_release, ReaderRelease::ConfirmedDropped);
        assert_eq!(completed.mutation, MutationProof::MayHaveTouched);
        assert!(!dir.join("settings.db").exists());
        // Full reset also leaves save suppression enabled. Family admission nevertheless has
        // precedence, so the closed ownership boundary remains observable as typed Busy.
        assert!(matches!(
            crate::settings_db::acquire_settings_family_read_lease(),
            Err(crate::settings_db::SettingsDbError::SettingsFamilyQuiescing)
        ));
    }

    #[test]
    fn operation_restore_closes_real_remote_reader_before_replacing_settings_family() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let mut old = sample_settings();
        old.favorites.truncate(1);
        let mut current = sample_settings();
        current.add_favorite("current-only".into(), PathBuf::from(r"C:\current"));
        let db = std::sync::Arc::new(SettingsDb::create_new(dir).unwrap());
        db.save_full(&old).unwrap();
        db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        db.save_full(&current).unwrap();
        crate::settings_db::set_global_db(dir, Some(std::sync::Arc::clone(&db)));
        drop(db);
        let control = crate::remote_ipc::RemoteSettingsReaderControl::open_for_test(
            current.favorites.clone(),
        )
        .unwrap();

        let completed = run_settings_family_operation(
            dir,
            SettingsFamilyAction::Restore(BackupSource::Bak(1)),
            Some(control),
        );
        assert!(matches!(
            completed.outcome,
            Ok(SettingsFamilySuccess::Restore { .. })
        ));
        assert_eq!(completed.reader_release, ReaderRelease::ConfirmedDropped);
        assert_eq!(completed.mutation, MutationProof::MayHaveTouched);
        let restored = SettingsDb::open(dir).unwrap().load_into_settings().unwrap();
        assert_eq!(restored.favorites.len(), old.favorites.len());
        assert_eq!(restored.favorites[0].id, old.favorites[0].id);
        assert_eq!(restored.favorites[0].name, old.favorites[0].name);
        assert_eq!(restored.favorites[0].path, old.favorites[0].path);
    }

    #[test]
    fn operation_full_reset_closes_real_remote_reader_before_deleting_settings_family() {
        let guard = DataDirOverrideGuard::new();
        let dir = guard.path();
        let mut settings = sample_settings();
        settings.apply_default_spread_to_plain_folders = true;
        let db = std::sync::Arc::new(SettingsDb::create_new(dir).unwrap());
        db.save_full(&settings).unwrap();
        crate::settings_db::set_global_db(dir, Some(std::sync::Arc::clone(&db)));
        drop(db);
        let control = crate::remote_ipc::RemoteSettingsReaderControl::open_for_test(
            settings.favorites.clone(),
        )
        .unwrap();

        let completed =
            run_settings_family_operation(dir, SettingsFamilyAction::FullReset, Some(control));
        assert!(matches!(
            completed.outcome,
            Ok(SettingsFamilySuccess::FullReset(_))
        ));
        assert_eq!(completed.reader_release, ReaderRelease::ConfirmedDropped);
        assert_eq!(completed.mutation, MutationProof::MayHaveTouched);
        for name in family_deletion_order_main_last() {
            assert!(!dir.join(name).exists());
        }
        assert!(!Settings::load().apply_default_spread_to_plain_folders);
    }

    fn sample_settings() -> Settings {
        let mut s = Settings::default();
        s.add_favorite("a".into(), std::path::PathBuf::from(r"C:\a"));
        s.add_favorite("b".into(), std::path::PathBuf::from(r"C:\b"));
        s
    }
}

#[cfg(test)]
mod redesign_1319_tests {
    use super::*;
    #[test]
    fn redesign_1319_backup_extraction_and_import_backup_use_the_same_boundary() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        let dir = guard.path();
        let mut settings = crate::settings::Settings::default();
        let original = crate::ring_shortcut::redesign_1319_tests::legacy_fixture();
        settings.ring_shortcuts = original.clone();
        {
            let db = crate::settings_db::SettingsDb::create_new(dir).unwrap();
            db.save_full(&settings).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
        }
        let raw = load_operation_customize(dir, &BackupSource::Bak(1)).unwrap();
        let bundle = crate::ui_dialogs::settings_restore::normalize_operation_bundle(raw)
            .unwrap()
            .bundle;
        crate::ring_shortcut::redesign_1319_tests::assert_legacy_boundary(
            &original,
            &bundle.ring_shortcuts,
        );
        let raw_bundle =
            crate::operation_customize_share::OperationCustomizeBundle::from_settings(&settings);
        let backup = backup_operation_customize_before_import(dir, &raw_bundle).unwrap();
        let parsed =
            crate::operation_customize_share::parse_json(&std::fs::read_to_string(backup).unwrap())
                .unwrap();
        crate::ring_shortcut::redesign_1319_tests::assert_legacy_boundary(
            &original,
            &parsed.bundle.ring_shortcuts,
        );
    }
    #[test]
    fn redesign_1319_full_restore_is_normalized_on_the_real_settings_load() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        let dir = guard.path();
        let original = crate::ring_shortcut::redesign_1319_tests::legacy_fixture();
        let mut settings = crate::settings::Settings::default();
        settings.ring_shortcuts = original.clone();
        {
            let db = crate::settings_db::SettingsDb::create_new(dir).unwrap();
            db.save_full(&settings).unwrap();
            db.backup_to(&dir.join("settings.db.bak1")).unwrap();
            db.save_full(&crate::settings::Settings::default()).unwrap();
        }
        restore_from(dir, &BackupSource::Bak(1)).unwrap();
        let loaded = crate::settings::Settings::load();
        crate::ring_shortcut::redesign_1319_tests::assert_legacy_boundary(
            &original,
            &loaded.ring_shortcuts,
        );
    }
}

#[cfg(test)]
mod review_stage1_count_tests {
    use super::*;
    use crate::ring_shortcut::{
        MouseGestureBinding as Binding, MouseGestureDirection as D, RingActionId as A,
    };
    #[test]
    fn gesture_warning_counts_follow_destination_and_shape_in_files_and_backups() {
        let guard = crate::settings_db::DataDirOverrideGuard::new();
        for added in [false, true] {
            for bad in [
                Binding::new(vec![], A::CopyFiles),
                Binding::new(vec![D::Up], A::Unknown("future_action".into())),
                Binding::new(
                    vec![D::Up],
                    if added {
                        A::Key(crate::keymap::KeyAction::FsZoomMode)
                    } else {
                        A::VideoCapture
                    },
                ),
            ] {
                let dir = tempfile::tempdir_in(guard.path()).unwrap();
                let mut settings = crate::settings::Settings::default();
                let rows = vec![
                    bad,
                    Binding::new(
                        vec![D::Down],
                        if added {
                            A::Key(crate::keymap::KeyAction::EraseUndo)
                        } else {
                            A::CopyFiles
                        },
                    ),
                ];
                if added {
                    settings
                        .ring_shortcuts
                        .screens
                        .entry("erase".into())
                        .or_default()
                        .gestures = rows;
                } else {
                    settings.ring_shortcuts.mouse_gestures_grid.bindings = rows;
                }
                let original =
                    crate::operation_customize_share::OperationCustomizeBundle::from_settings(
                        &settings,
                    );
                let shared =
                    crate::ui_dialogs::settings_restore::normalize_operation_bundle(original)
                        .unwrap();
                assert_eq!(shared.ignored_items, 1, "added={added}");
                {
                    let db = crate::settings_db::SettingsDb::create_new(dir.path()).unwrap();
                    db.save_full(&settings).unwrap();
                    db.backup_to(&dir.path().join("settings.db.bak1")).unwrap();
                }
                let raw = load_operation_customize(dir.path(), &BackupSource::Bak(1)).unwrap();
                let backup =
                    crate::ui_dialogs::settings_restore::normalize_operation_bundle(raw).unwrap();
                assert_eq!(backup.ignored_items, shared.ignored_items);
                assert_eq!(backup.warnings, shared.warnings);
                assert_eq!(backup.bundle.ring_shortcuts, shared.bundle.ring_shortcuts);
            }
        }
    }
}
