//! SQLite DB の世代バックアップ (`<db>.bak1` .. `<db>.bak{generations}`) 共有実装。
//!
//! settings.db・collection.db (10 世代) と tags.db (2 世代) が同じアルゴリズムを使う。**順序が
//! crash 安全性の核心** (T42 / Codex P2 / 2026-05-16):
//!
//! 1. まず snapshot を temp 名 (`<db>.bak.tmp-snapshot`) に書き出す。
//!    失敗してもまだ既存世代は元の状態で保たれる。
//! 2. temp snapshot が手に入ってから bak10 削除 + bak1..bak9 → bak2..bak10 rotate。
//! 3. temp snapshot を bak1 に rename (失敗時は temp が残るので手動復旧可能)。
//! 4. 成功後、bak1..bak{generations} がすべてそろっている時だけ、余りを MAX_GENERATIONS まで削除する。
//!    先に減らすと、置けなかった時に控えを失うので、手順 4 まで減らさない。
//!
//! これで「rotate 完了 + snapshot 失敗」でチェーンに穴が空く事故を構造的に防ぐ。
//! **このフローを変更するときは各 DB に同時に効くことを意識すること** (旧実装は
//! 2 ファイルにコピーされており、T42 級の修正が片方に入らないリスクがあった)。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const MAX_GENERATIONS: usize = 10;

/// 世代バックアップを 1 回実行する。
///
/// - `db_file_name`: `tags.db` のような bak 接頭辞になるファイル名。
/// - `generations`: 保持する世代数 (1..=MAX_GENERATIONS)。
/// - `log`: 進捗/失敗のログ出力先 (settings.db は diag ログ併用のため注入式)。
/// - `snapshot_to`: `VACUUM INTO` 相当を行うクロージャ (各 DB の接続型に依存しない)。
///
/// 個別世代の rename 失敗は abort せずログのみ (世代を 1 つスキップしても次回
/// rotate で復帰する)。snapshot 失敗・bak1 への最終 rename 失敗は `Err` を返す。
pub fn rotate_generation_backups(
    data_dir: &Path,
    db_file_name: &str,
    generations: usize,
    log: &dyn Fn(&mimageviewer_safe_log::SafeText),
    snapshot_to: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    rotate_generation_backups_with_snapshot(data_dir, db_file_name, generations, log, snapshot_to)
}

fn rotate_generation_backups_with_snapshot(
    data_dir: &Path,
    db_file_name: &str,
    generations: usize,
    log: &dyn Fn(&mimageviewer_safe_log::SafeText),
    snapshot_to: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let bak = |n: usize| data_dir.join(format!("{db_file_name}.bak{n}"));
    let snapshot_tmp = data_dir.join(format!("{db_file_name}.bak.tmp-snapshot"));
    // 前回 crash で残った snapshot_tmp は消す
    let _ = std::fs::remove_file(&snapshot_tmp);

    // 1. temp_snapshot。ここで失敗したらまだ既存世代は無事。
    snapshot_to(&snapshot_tmp)?;

    // 2. 保持数によらず bak10 を削除 → bak9 → bak10, ..., bak1 → bak2。
    let _ = std::fs::remove_file(bak(MAX_GENERATIONS));
    for n in (1..MAX_GENERATIONS).rev() {
        let src = bak(n);
        let dst = bak(n + 1);
        if src.exists()
            && let Err(e) = std::fs::rename(&src, &dst)
        {
            log(&crate::safe_format!(
                "rotate_backups rename bak{n} -> bak{} {} -> {} failed: {e}",
                n + 1,
                src.display(),
                dst.display()
            ));
        }
    }

    // 3. temp snapshot を bak1 へ。前段 rename で bak1 は空のはずだが、残っている
    //    場合は事前 remove (rename の安全性確保)。失敗時は temp が残り手動復旧可能。
    let bak1 = bak(1);
    if bak1.exists()
        && let Err(e) = std::fs::remove_file(&bak1)
    {
        log(&crate::safe_format!(
            "rotate_backups: residual bak1 remove failed: {e}"
        ));
        return Err(format!("bak1 residual cannot be removed: {e}"));
    }
    if let Err(e) = std::fs::rename(&snapshot_tmp, &bak1) {
        log(&crate::safe_format!(
            "rotate_backups: rename {} -> {} failed: {e}",
            snapshot_tmp.display(),
            bak1.display()
        ));
        return Err(format!("snapshot tmp rename to bak1 failed: {e}"));
    }
    log(&crate::safe_format!(
        "rotate_backups: snapshot -> {}",
        bak1.display()
    ));
    // 4. 新しい bak1 ができて、保持する世代がそろってから余りを削除する。
    // 途中の失敗で穴が空いている時は、余りが唯一の古い控えなので残す。
    if (1..=generations).all(|n| bak(n).is_file()) {
        for n in (generations + 1)..=MAX_GENERATIONS {
            let path = bak(n);
            if let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log(&crate::safe_format!(
                    "rotate_backups: remove bak{n} {} failed: {error}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

/// 固定済みの読み取り transaction を短命 worker へ渡す。JoinHandle は保持しない。
/// `finished` は成功・失敗・unwind とも全接続を手放した後に呼ぶ。
pub(crate) fn spawn_snapshot_backup(
    source: rusqlite::Connection,
    path: PathBuf,
    db_file_name: &'static str,
    generations: usize,
    finished: impl FnOnce() + Send + 'static,
    #[cfg(test)] hooks: SnapshotBackupTestHooks,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(format!("{db_file_name}-backup"))
        .spawn(move || {
            let _finished = SnapshotBackupFinished(Some(finished));
            // capture のままだと closure 環境の drop は guard より後になる。
            // source を guard より後に宣言したローカルへ move することで、unwind でも
            // source（および深いスコープの Backup / 写し先接続）が先に drop される。
            let source = source;
            lower_backup_thread_priority();
            let started = std::time::Instant::now();
            let key = path.to_string_lossy();
            crate::log!("db_backup: start path={key}");
            crate::perf_event!("db_backup", "start", optional_key = Some(&key), seq = 0);
            #[cfg(test)]
            if let Some(before_copy) = hooks.before_copy {
                before_copy();
            }
            let mut bytes = 0;
            let result = rotate_generation_backups_with_snapshot(
                path.parent().expect("backup path has a parent"),
                db_file_name,
                generations,
                &|msg| crate::log!("db_backup: {msg}"),
                |tmp| {
                    // 前回の中断で残った journal も、新しい接続を開く前に取り除く。
                    remove_snapshot_sidecars(tmp);
                    let result = copy_pinned_snapshot(
                        source,
                        tmp,
                        #[cfg(test)]
                        hooks.step_result,
                    );
                    match result {
                        Ok(copied) => {
                            bytes = copied;
                            Ok(())
                        }
                        Err(error) => {
                            let _ = std::fs::remove_file(tmp);
                            remove_snapshot_sidecars(tmp);
                            Err(error)
                        }
                    }
                },
            );
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let outcome = if result.is_ok() { "ok" } else { "failed" };
            crate::log!(
                "db_backup: end path={key} ms={ms:.3} bytes={} result={result:?}",
                mimageviewer_safe_log::RoundedBytes::new(bytes)
            );
            if crate::perf::is_enabled() {
                crate::perf_event!(
                    "db_backup",
                    "end",
                    optional_key = Some(&key),
                    seq = 0,
                    {
                        "ms": ms,
                        "bytes": mimageviewer_safe_log::RoundedBytes::new(bytes),
                        "outcome": outcome,
                    },
                );
            }
        })
        .map(|_| ())
}

struct SnapshotBackupFinished<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for SnapshotBackupFinished<F> {
    fn drop(&mut self) {
        if let Some(finished) = self.0.take() {
            finished();
        }
    }
}

fn lower_backup_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        if SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL).is_err() {
            crate::log!("db_backup: SetThreadPriority(BelowNormal) failed");
        }
    }
}

fn remove_snapshot_sidecars(tmp: &Path) {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = tmp.as_os_str().to_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(name));
    }
}

fn close_backup_connection(conn: rusqlite::Connection) -> Result<(), String> {
    conn.close().map_err(|(conn, error)| {
        // close の失敗時も所有する接続をここで drop し、registry に持ち越さない。
        drop(conn);
        error.to_string()
    })
}

fn copy_pinned_snapshot(
    source: rusqlite::Connection,
    tmp: &Path,
    #[cfg(test)] step_result: Option<rusqlite::backup::StepResult>,
) -> Result<u64, String> {
    use rusqlite::backup::{Backup, StepResult};

    // 通常 DB の pragma を適用しない、新しい既定 journal の接続。
    // 古い temp の削除が失敗した場合も、既存 DB を写し先として再利用しない。
    let destination = (|| {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(tmp)
            .map_err(|e| e.to_string())?;
        drop(file);
        rusqlite::Connection::open(tmp).map_err(|e| e.to_string())
    })();
    let copied = match destination {
        Ok(mut destination) => {
            let step = (|| {
                let backup = Backup::new(&source, &mut destination).map_err(|e| e.to_string())?;
                #[cfg(test)]
                let result = match step_result {
                    Some(result) => Ok(result),
                    None => backup.step(-1),
                };
                #[cfg(not(test))]
                let result = backup.step(-1);
                let result = result.map_err(|e| e.to_string())?;
                if result != StepResult::Done {
                    return Err(format!("backup step did not complete: {result:?}"));
                }
                // Backup を必ず destination.close() より先に drop する。
                Ok(())
            })();
            let closed = close_backup_connection(destination);
            step.and(closed)
        }
        Err(error) => Err(error),
    };
    // 失敗時も順序は同じ。コピー結果の判定後、全接続を手放してから呼出元へ返す。
    let committed = source.execute_batch("COMMIT").map_err(|e| e.to_string());
    let closed = close_backup_connection(source);
    copied.and(committed).and(closed)?;
    std::fs::metadata(tmp)
        .map(|meta| meta.len())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct SnapshotBackupTestHooks {
    pub before_copy: Option<Box<dyn FnOnce() + Send>>,
    pub step_result: Option<rusqlite::backup::StepResult>,
}

#[cfg(test)]
#[path = "db_backup_snapshot_tests.rs"]
mod snapshot_tests;

/// 版が変わるたび / 隔離が起きるたびに増えるバックアップの保持世代数。
///
/// 世代 bak はローテーションと成功後の整理で保持数を制限するが、`preupgrade-v*` と隔離した
/// `.corrupted-*` には **消す仕組みが無かった**。実機で `settings.db*` が 124 ファイル
/// 2,980 MB になっているのを観測した (2026-08-29、backlog §1.0c)。内訳は
/// `preupgrade-v*` 36 個 (1,053 MB) と隔離 22 個 (775 MB)。mIV は現在 46 版あるので、
/// 初期から使い続けている利用者は版の数だけ持つ。**量ではなく上限が無いことが問題**
/// なので、作る側で上限を持たせる。
pub const RETAINED_UNROTATED_BACKUPS: usize = 3;

/// 同じ世代に属するバックアップファイルの集まり。
///
/// 隔離は `settings.db{,-wal,-shm}.corrupted-<suffix>` の 3 ファイルで 1 世代。
/// **1 ファイルだけ消すと WAL の無い main が残る** ので、必ずセット単位で扱う。
#[derive(Debug, Clone)]
pub struct BackupGroup {
    pub key: String,
    /// セット内でいちばん新しい更新時刻。読めなければ `None`。
    pub modified: Option<SystemTime>,
    pub files: Vec<PathBuf>,
}

/// `data_dir` 直下から、`group_of` が同じキーを返すファイルを世代ごとに集める。
pub fn collect_backup_groups(
    data_dir: &Path,
    log: &dyn Fn(&mimageviewer_safe_log::SafeText),
    group_of: &dyn Fn(&str) -> Option<String>,
) -> Vec<BackupGroup> {
    let entries = match std::fs::read_dir(data_dir) {
        Ok(entries) => entries,
        Err(e) => {
            log(&crate::safe_format!(
                "backup prune: cannot read {}: {e}",
                data_dir.display()
            ));
            return Vec::new();
        }
    };
    let mut by_key: BTreeMap<String, BackupGroup> = BTreeMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(key) = group_of(&name) else {
            continue;
        };
        let modified = entry.metadata().and_then(|meta| meta.modified()).ok();
        let group = by_key.entry(key.clone()).or_insert_with(|| BackupGroup {
            key,
            modified: None,
            files: Vec::new(),
        });
        group.files.push(entry.path());
        group.modified = match (group.modified, modified) {
            (Some(current), Some(next)) => Some(current.max(next)),
            (current, next) => current.or(next),
        };
    }
    by_key.into_values().collect()
}

/// 消す世代のキーを決める。**副作用は持たない。**
///
/// 新しい順に `keep` 個を残し、それ以外を返す。`modified` が読めなかったものは
/// **最新として扱って残す** — 日付が分からないものを消すより、上限を一時的に超えるほうが
/// 安全側。同時刻はキーの降順で決める (決定的にするためだけの規則)。
pub fn backup_groups_to_drop(groups: &[BackupGroup], keep: usize) -> Vec<String> {
    let mut ordered = groups.iter().collect::<Vec<_>>();
    ordered.sort_by(|a, b| match (a.modified, b.modified) {
        (Some(x), Some(y)) => y.cmp(&x).then_with(|| b.key.cmp(&a.key)),
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, None) => b.key.cmp(&a.key),
    });
    ordered
        .into_iter()
        .skip(keep)
        .map(|group| group.key.clone())
        .collect()
}

/// 指定したキーの世代を、**セットごと**削除する。戻り値は消えたファイル数。
pub fn remove_backup_groups(
    groups: &[BackupGroup],
    drop_keys: &[String],
    log: &dyn Fn(&mimageviewer_safe_log::SafeText),
) -> usize {
    let mut removed = 0usize;
    for group in groups.iter().filter(|group| drop_keys.contains(&group.key)) {
        for path in &group.files {
            match std::fs::remove_file(path) {
                Ok(()) => {
                    log(&crate::safe_format!(
                        "backup prune: removed {}",
                        path.display()
                    ));
                    removed += 1;
                }
                Err(e) => log(&crate::safe_format!(
                    "backup prune: cannot remove {}: {e}",
                    path.display()
                )),
            }
        }
    }
    removed
}

/// 新しい順に `keep` 世代だけ残して、残りをセットごと削除する。
///
/// **新しいバックアップが手に入ってから呼ぶこと。** 先に消すと、失敗したときに
/// 安全網が 1 世代ぶん減った状態で残る。
pub fn prune_backup_groups(
    data_dir: &Path,
    keep: usize,
    log: &dyn Fn(&mimageviewer_safe_log::SafeText),
    group_of: &dyn Fn(&str) -> Option<String>,
) -> usize {
    let groups = collect_backup_groups(data_dir, log, group_of);
    if groups.len() <= keep {
        return 0;
    }
    let drop_keys = backup_groups_to_drop(&groups, keep);
    remove_backup_groups(&groups, &drop_keys, log)
}

/// `<db_file_name>.preupgrade-v<label>` の世代キー。1 ファイルで 1 世代。
pub fn preupgrade_group_of(db_file_name: &str, name: &str) -> Option<String> {
    let prefix = format!("{db_file_name}.preupgrade-v");
    name.strip_prefix(&prefix)
        .filter(|label| !label.is_empty())
        .map(|label| label.to_string())
}

/// `<db_file_name>{,-wal,-shm}.corrupted-<suffix>` の世代キー。3 ファイルで 1 世代。
pub fn quarantine_group_of(db_file_name: &str, name: &str) -> Option<String> {
    let (head, suffix) = name.split_once(".corrupted-")?;
    if suffix.is_empty() {
        return None;
    }
    let matches_family = head == db_file_name
        || head == format!("{db_file_name}-wal")
        || head == format!("{db_file_name}-shm");
    matches_family.then(|| suffix.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn group(key: &str, secs: Option<u64>, files: &[&str]) -> BackupGroup {
        BackupGroup {
            key: key.to_string(),
            modified: secs.map(|s| SystemTime::UNIX_EPOCH + Duration::from_secs(s)),
            files: files.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn the_newest_generations_are_the_ones_kept() {
        let groups = vec![
            group("old", Some(100), &[]),
            group("newest", Some(400), &[]),
            group("middle", Some(300), &[]),
            group("oldest", Some(10), &[]),
        ];
        assert_eq!(
            backup_groups_to_drop(&groups, 2),
            vec!["old".to_string(), "oldest".to_string()]
        );
    }

    #[test]
    fn keeping_more_than_exist_drops_nothing() {
        let groups = vec![group("a", Some(1), &[]), group("b", Some(2), &[])];
        assert!(backup_groups_to_drop(&groups, 5).is_empty());
    }

    /// 日付が読めなかったものは消さない。**消すのは取り返しがつかない**ので、
    /// 上限を一時的に超えるほうを選ぶ。
    #[test]
    fn a_generation_with_no_date_is_kept() {
        let groups = vec![
            group("dated_new", Some(500), &[]),
            group("undated", None, &[]),
            group("dated_old", Some(100), &[]),
        ];
        assert_eq!(
            backup_groups_to_drop(&groups, 2),
            vec!["dated_old".to_string()]
        );
    }

    #[test]
    fn preupgrade_keys_are_one_file_each_and_ignore_everything_else() {
        assert_eq!(
            preupgrade_group_of("settings.db", "settings.db.preupgrade-v3.2.0"),
            Some("3.2.0".to_string())
        );
        assert_eq!(preupgrade_group_of("settings.db", "settings.db"), None);
        assert_eq!(preupgrade_group_of("settings.db", "settings.db.bak1"), None);
        assert_eq!(
            preupgrade_group_of("settings.db", "settings.db.preupgrade-v"),
            None
        );
        assert_eq!(
            preupgrade_group_of("settings.db", "tags.db.preupgrade-v3.2.0"),
            None
        );
    }

    /// 隔離は main / -wal / -shm の 3 ファイルで 1 世代。**同じ suffix に畳めないと
    /// 片方だけ消えて**、WAL の無い main が残る (quarantine の rollback が防いでいる形)。
    #[test]
    fn a_quarantine_set_is_one_generation() {
        for name in [
            "settings.db.corrupted-1756400000-0",
            "settings.db-wal.corrupted-1756400000-0",
            "settings.db-shm.corrupted-1756400000-0",
        ] {
            assert_eq!(
                quarantine_group_of("settings.db", name),
                Some("1756400000-0".to_string()),
                "{name}"
            );
        }
        assert_eq!(
            quarantine_group_of("settings.db", "settings.db.corrupted-"),
            None
        );
        assert_eq!(quarantine_group_of("settings.db", "settings.db"), None);
        assert_eq!(
            quarantine_group_of("settings.db", "tags.db.corrupted-1756400000-0"),
            None
        );
    }

    /// 集める側: 隔離の 3 ファイルが 1 世代に畳まれ、本体や bak は拾わない。
    #[test]
    fn collecting_folds_a_quarantine_set_and_ignores_the_live_database() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "settings.db",
            "settings.db-wal",
            "settings.db.bak1",
            "settings.db.corrupted-10-0",
            "settings.db-wal.corrupted-10-0",
            "settings.db-shm.corrupted-10-0",
            "settings.db.corrupted-20-0",
        ] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let groups = collect_backup_groups(root, &|_| {}, &|name| {
            quarantine_group_of("settings.db", name)
        });
        let mut keys = groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>();
        keys.sort_unstable();
        assert_eq!(keys, vec!["10-0", "20-0"]);
        let first = groups.iter().find(|g| g.key == "10-0").unwrap();
        assert_eq!(first.files.len(), 3, "3 ファイルで 1 世代のはず");
    }

    /// 消す側: 指定した世代のファイルだけが消え、他は残る。
    #[test]
    fn removing_takes_the_whole_set_and_leaves_everything_else_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "settings.db",
            "settings.db.bak1",
            "settings.db.corrupted-10-0",
            "settings.db-wal.corrupted-10-0",
            "settings.db-shm.corrupted-10-0",
            "settings.db.corrupted-20-0",
        ] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let groups = collect_backup_groups(root, &|_| {}, &|name| {
            quarantine_group_of("settings.db", name)
        });
        let removed = remove_backup_groups(&groups, &["10-0".to_string()], &|_| {});
        assert_eq!(removed, 3);
        for name in [
            "settings.db",
            "settings.db.bak1",
            "settings.db.corrupted-20-0",
        ] {
            assert!(root.join(name).exists(), "消してはいけない: {name}");
        }
        for name in [
            "settings.db.corrupted-10-0",
            "settings.db-wal.corrupted-10-0",
            "settings.db-shm.corrupted-10-0",
        ] {
            assert!(!root.join(name).exists(), "消えていない: {name}");
        }
    }
}
