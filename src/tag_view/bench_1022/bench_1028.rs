//! §1.1028: AI タグの新しい保存形式 (1 ファイル 1 行の「語の番号 + 点数」の列) の試作と計測 (ignored test)。
//!
//! アプリは起動しない。試作の変換・読み取り・保存はこのファイル内に残し、
//! 製品 API との比較には旧 DB を別に複製・製品変換した一時 DB を使う。
//! 旧形式の合成 DB は §1.1022 の `tag_search_1022_generate` で作ったものを**複製して**使う (元は書き換えない)。
//!
//! 変換 (旧形式の複製 → 旧形式の保存 → 変換 → checkpoint → VACUUM → 新形式の保存):
//!   MIV_1028_SRC=<旧形式 tags.db> MIV_1028_DIR=<作業 dir> MIV_1028_SCORE=f32|u8 [MIV_1028_OUT=<jsonl>]
//!     <lib test exe> tag_view::bench_1022::bench_1028::tag_store_1028_convert --exact --ignored --nocapture
//! 製品の起動変換 (一時コピーの時間と upgrade の時間を分け、進捗を 20 ms ごとに観測):
//!   MIV_1028_SRC=<旧形式の合成 tags.db> [MIV_1028_OUT=<jsonl、追記>]
//!   cargo nextest run -p mimageviewer --lib --cargo-profile dev-runtime --run-ignored only
//!     --no-capture -E 'test(=tag_view::bench_1022::bench_1028::tag_store_1028_product_upgrade)'
//! 索引・1 件の読み取り・量子化の同値 (変換後の DB と元の旧形式 DB を比べる):
//!   MIV_1028_SRC=<旧形式 tags.db> MIV_1028_DB=<変換後 tags.db> MIV_1028_SCORE=f32|u8 ...
//!     <lib test exe> tag_view::bench_1022::bench_1028::tag_store_1028_index --exact --ignored --nocapture
//!
//! 新形式 (試作):
//! - `auto_tag_terms(term_id INTEGER PRIMARY KEY, tag TEXT UNIQUE, category TEXT)`: 語の一覧。区分は 1 回だけ。
//! - `auto_tag_items` に `terms BLOB` を足す (1 ファイル 1 行。列は「語の番号 u32 LE + 点数」を、
//!   点数の降順 → 英語名の昇順に並べる)。点数は f32 LE (8 バイト / 語) か、u8 に量子化 (5 バイト / 語)。
//! - `auto_item_tags` は消す。`auto_tag_hidden` はそのまま。日本語名は DB に書かない。
//!
//! 比較案 (MIV_1028_METHOD=norm): 整数の番号で正規化した「ファイルの番号・語の番号・点数」の行
//! (`auto_tag_scores`、WITHOUT ROWID + 語の番号の索引)。索引と同値は `tag_store_1028_index_norm` で測る。

use super::{Meter, Report, env_usize, working_set_bytes};
use crate::auto_tags::{AUTO_TAG_SCORE_FLOOR, AutoTagCategory};
use crate::tag_dictionary::TagDictionary;
use crate::tags_db::normalize_tag_key;
use rusqlite::types::Value;
use rusqlite::{Connection, params, params_from_iter};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScoreFormat {
    F64,
    F32,
    U8,
}

impl ScoreFormat {
    fn from_env() -> Self {
        match std::env::var("MIV_1028_SCORE").as_deref() {
            Ok("u8") => Self::U8,
            Ok("f64") => Self::F64,
            Ok("f32") | Err(_) => Self::F32,
            Ok(other) => panic!("MIV_1028_SCORE={other} (f64・f32・u8)"),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::F64 => "f64",
            Self::F32 => "f32",
            Self::U8 => "u8",
        }
    }

    fn entry_len(self) -> usize {
        match self {
            Self::F64 => 12,
            Self::F32 => 8,
            Self::U8 => 5,
        }
    }

    /// The score a reader sees after one store round trip.
    fn round_trip(self, score: f64) -> f64 {
        match self {
            Self::F64 => score,
            Self::F32 => f64::from(score as f32),
            Self::U8 => f64::from(quantize_u8(score)) / 255.0,
        }
    }

    fn encode(self, out: &mut Vec<u8>, term_id: u32, score: f64) {
        out.extend_from_slice(&term_id.to_le_bytes());
        match self {
            Self::F64 => out.extend_from_slice(&score.to_le_bytes()),
            Self::F32 => out.extend_from_slice(&(score as f32).to_le_bytes()),
            Self::U8 => out.push(quantize_u8(score)),
        }
    }

    fn decode(self, blob: &[u8]) -> impl Iterator<Item = (u32, f64)> + '_ {
        assert_eq!(blob.len() % self.entry_len(), 0, "壊れた列");
        blob.chunks_exact(self.entry_len()).map(move |entry| {
            let id = u32::from_le_bytes(entry[0..4].try_into().unwrap());
            let score = match self {
                Self::F64 => f64::from_le_bytes(entry[4..12].try_into().unwrap()),
                Self::F32 => f64::from(f32::from_le_bytes(entry[4..8].try_into().unwrap())),
                Self::U8 => f64::from(entry[4]) / 255.0,
            };
            (id, score)
        })
    }
}

fn quantize_u8(score: f64) -> u8 {
    (score.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Canonical stored order: round-tripped score descending, then English tag ascending
/// (the read path's cap tiebreaker), so readers never sort.
fn encode_terms(format: ScoreFormat, entries: &mut [(u32, f64, &str)]) -> Vec<u8> {
    entries.sort_by(|a, b| {
        format
            .round_trip(b.1)
            .total_cmp(&format.round_trip(a.1))
            .then_with(|| a.2.cmp(b.2))
    });
    let mut blob = Vec::with_capacity(entries.len() * format.entry_len());
    for (id, score, _) in entries.iter() {
        format.encode(&mut blob, *id, *score);
    }
    blob
}

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name} を指定する")))
}

fn wal_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn new_report(label: String) -> Report {
    let out = std::env::var("MIV_1028_OUT").ok().map(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
    });
    Report {
        meter: Meter::start(),
        out,
        db: label,
    }
}

fn stat(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn record_size(report: &mut Report, label: &str, conn: &Connection, path: &Path) {
    let value = serde_json::json!({
        "db": report.db,
        "phase": "size",
        "label": label,
        "file_mb": (file_len(path) as f64 / 1_048_576.0 * 10.0).round() / 10.0,
        "wal_mb": (file_len(&wal_path(path)) as f64 / 1_048_576.0 * 10.0).round() / 10.0,
        "page_size": stat(conn, "PRAGMA page_size"),
        "page_count": stat(conn, "PRAGMA page_count"),
        "freelist_count": stat(conn, "PRAGMA freelist_count"),
    });
    report.record(value);
}

/// Same pragmas as `TagsDb::apply_pragmas`, without current schema initialization.
/// Prototype files can contain f32/u8 blobs rather than the product f64 codec.
fn open_plain(path: &Path) -> Connection {
    let conn = Connection::open(path).unwrap();
    let _: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA busy_timeout = 5000;",
    )
    .unwrap();
    conn
}

fn open_legacy_readonly(path: &Path) -> Connection {
    let conn =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA wal_autocheckpoint = 1000;
         PRAGMA busy_timeout = 5000;",
    )
    .unwrap();
    conn
}

#[test]
#[ignore = "1028 product startup upgrade timing: MIV_1028_SRC synthetic legacy tags.db only"]
fn tag_store_1028_product_upgrade() {
    let source = env_path("MIV_1028_SRC").canonicalize().unwrap();
    let source_bytes = std::fs::metadata(&source).unwrap().len();
    let wal_bytes = match std::fs::metadata(wal_path(&source)) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("cannot inspect the synthetic source WAL: {error}"),
    };
    assert_eq!(
        wal_bytes, 0,
        "checkpoint the synthetic source before copying it"
    );
    if let Ok(out) = std::env::var("MIV_1028_OUT") {
        assert_ne!(
            Path::new(&out).canonicalize().ok().as_ref(),
            Some(&source),
            "MIV_1028_OUT must not append to the source DB"
        );
    }
    let mut report = new_report("product-upgrade".to_owned());
    let destination = tempfile::tempdir().unwrap();
    let path = destination.path().join("tags.db");
    report.phase("copy", "synthetic source to temporary tags.db only", || {
        std::fs::copy(&source, &path).unwrap()
    });

    let progress = crate::auto_tag_upgrade::Progress::default();
    let (outcome, upgrade_return_ms, final_snapshot, samples) = std::thread::scope(|scope| {
        // Spawn before starting the clock; neither thread creation nor joining
        // the observer belongs to the product upgrade duration.
        let (start_tx, start_rx) = mpsc::channel::<Instant>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let progress = &progress;
        let observer = scope.spawn(move || {
            let started = start_rx.recv().unwrap();
            let mut samples = Vec::new();
            while let Err(mpsc::RecvTimeoutError::Timeout) =
                stop_rx.recv_timeout(Duration::from_millis(20))
            {
                let snapshot = progress.snapshot();
                samples.push((started.elapsed().as_millis(), snapshot));
            }
            samples
        });
        let started = Instant::now();
        start_tx.send(started).unwrap();
        // Direct isolated entry point: no app startup, native window, or
        // data-dir/profile resolution. Includes the product backup and VACUUM.
        let outcome = crate::auto_tag_upgrade::upgrade(destination.path(), None, progress);
        let upgrade_return_ms = started.elapsed().as_millis();
        let final_snapshot = progress.snapshot();
        stop_tx.send(()).unwrap();
        let samples = observer.join().unwrap();
        (outcome, upgrade_return_ms, final_snapshot, samples)
    });
    let mut milestones = [None; 5];
    // A timeout may race with return. Ignore samples taken after return and
    // include the final stable snapshot at the recorded return time instead.
    for (ms, (phase, completed, total)) in samples
        .into_iter()
        .filter(|(ms, _)| *ms <= upgrade_return_ms)
        .chain(std::iter::once((upgrade_return_ms, final_snapshot)))
    {
        let observed = [
            phase == 1,
            phase == 2,
            completed >= 1,
            total > 0 && completed == total,
            phase == 3,
        ];
        for (milestone, observed) in milestones.iter_mut().zip(observed) {
            if observed {
                milestone.get_or_insert(ms);
            }
        }
    }
    report.record(serde_json::json!({
        "db": report.db,
        "phase": "product_upgrade",
        "ms": upgrade_return_ms,
        "phase_1_ms": milestones[0],
        "phase_2_ms": milestones[1],
        "first_completed_ms": milestones[2],
        "all_completed_ms": milestones[3],
        "phase_3_ms": milestones[4],
        "upgrade_return_ms": upgrade_return_ms,
        "sample_interval_ms": 20,
        "timing_note": "first observed times, not exact transitions; null = unobserved; final snapshot at return included; scheduler delays may exceed 20 ms",
        "final_snapshot": final_snapshot,
        "outcome": format!("{outcome:?}"),
        "source_bytes": source_bytes,
        "after_bytes": std::fs::metadata(&path).unwrap().len(),
        "after_wal_bytes": file_len(&wal_path(&path)),
    }));
    assert_eq!(
        outcome.unwrap(),
        crate::auto_tag_upgrade::UpgradeOutcome::Converted
    );

    // Post-upgrade queries are outside the timed interval. In a synthetic
    // legacy-only fixture these match converted items/tags/terms in the log;
    // total_items also includes creation records without legacy tag rows.
    let conn =
        Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    report.record(serde_json::json!({
        "db": report.db,
        "phase": "product_upgrade_counts",
        "items": final_snapshot.1,
        "total_items": stat(&conn, "SELECT COUNT(*) FROM auto_tag_items"),
        "tag_rows": stat(&conn, "SELECT COALESCE(SUM(length(terms) / 12), 0) FROM auto_tag_items"),
        "terms": stat(&conn, "SELECT COUNT(*) FROM auto_tag_terms"),
    }));
    record_size(&mut report, "after_product_upgrade", &conn, &path);
}

const ITEM_COLUMNS: &str =
    "item_key, run_id, model_id, vocab_version, score_floor, mtime, size, cover_ref, rotation,
     rating_general, rating_sensitive, rating_questionable, rating_explicit, created_at";

/// One item's legacy rows, captured before conversion to replay saves in both formats.
struct SampleItem {
    item: Vec<Value>,
    tags: Vec<(String, String, f64)>,
}

fn sample_items(conn: &Connection, count: usize) -> Vec<SampleItem> {
    let keys: Vec<String> = conn
        .prepare("SELECT item_key FROM auto_tag_items ORDER BY item_key")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let step = (keys.len() / count.max(1)).max(1);
    let mut item_stmt = conn
        .prepare(&format!(
            "SELECT {ITEM_COLUMNS} FROM auto_tag_items WHERE item_key = ?1"
        ))
        .unwrap();
    let mut tag_stmt = conn
        .prepare("SELECT tag, category, score FROM auto_item_tags WHERE item_key = ?1")
        .unwrap();
    keys.iter()
        .step_by(step)
        .take(count)
        .map(|key| SampleItem {
            item: item_stmt
                .query_row([key], |row| {
                    (0..14).map(|i| row.get::<_, Value>(i)).collect()
                })
                .unwrap(),
            tags: tag_stmt
                .query_map([key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap(),
        })
        .collect()
}

/// `auto_tag_job_worker::save` の SQL をそのまま使う (1 件 1 transaction)。
fn legacy_saves(conn: &mut Connection, samples: &[SampleItem]) -> usize {
    for sample in samples {
        let tx = conn.transaction().unwrap();
        let key = &sample.item[0];
        tx.execute("DELETE FROM auto_item_tags WHERE item_key=?1", [key])
            .unwrap();
        for (tag, category, score) in &sample.tags {
            tx.execute(
                "INSERT INTO auto_item_tags(item_key,tag,category,score) VALUES(?1,?2,?3,?4)",
                params![key, tag, category, score],
            )
            .unwrap();
        }
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO auto_tag_items ({ITEM_COLUMNS})
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)"
            ),
            params_from_iter(sample.item.iter()),
        )
        .unwrap();
        tx.commit().unwrap();
    }
    samples.len()
}

/// New-format save: look up (or add) term numbers, encode one row, replace it. The
/// production writer could keep the term map in memory; this measures the SQL lookup.
fn new_saves(conn: &mut Connection, format: ScoreFormat, samples: &[SampleItem]) -> usize {
    for sample in samples {
        let tx = conn.transaction().unwrap();
        let mut entries = Vec::with_capacity(sample.tags.len());
        {
            let mut add = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO auto_tag_terms (tag, category) VALUES (?1, ?2)",
                )
                .unwrap();
            let mut find = tx
                .prepare_cached("SELECT term_id FROM auto_tag_terms WHERE tag = ?1")
                .unwrap();
            for (tag, category, score) in &sample.tags {
                add.execute(params![tag, category]).unwrap();
                let id: u32 = find.query_row([tag], |row| row.get(0)).unwrap();
                entries.push((id, *score, tag.as_str()));
            }
        }
        let blob = encode_terms(format, &mut entries);
        let values = sample
            .item
            .iter()
            .cloned()
            .chain(std::iter::once(Value::Blob(blob)));
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO auto_tag_items ({ITEM_COLUMNS}, terms)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)"
            ),
            params_from_iter(values),
        )
        .unwrap();
        tx.commit().unwrap();
    }
    samples.len()
}

#[derive(Default)]
struct ConvertStats {
    items: usize,
    entries: usize,
    terms: usize,
    blob_bytes: usize,
    below_floor: usize,
    category_conflicts: usize,
    read_encode_insert_ms: f64,
    insert_terms_ms: f64,
    drop_legacy_terms_ms: f64,
    swap_items_ms: f64,
    create_index_ms: f64,
    commit_ms: f64,
}

fn flush_item(
    insert: &mut rusqlite::Statement<'_>,
    format: ScoreFormat,
    item: &[Value],
    entries: &mut Vec<(u32, f64, String)>,
    stats: &mut ConvertStats,
    alter: bool,
) {
    let mut borrowed: Vec<(u32, f64, &str)> = entries
        .iter()
        .map(|(id, score, tag)| (*id, *score, tag.as_str()))
        .collect();
    let blob = encode_terms(format, &mut borrowed);
    stats.items += 1;
    stats.entries += entries.len();
    stats.blob_bytes += blob.len();
    if alter {
        insert.execute(params![item[0], blob]).unwrap();
    } else {
        insert
            .execute(params_from_iter(
                item.iter()
                    .cloned()
                    .chain(std::iter::once(Value::Blob(blob))),
            ))
            .unwrap();
    }
    entries.clear();
}

/// Whole conversion in one IMMEDIATE transaction: read legacy rows in item order,
/// assign term numbers on first appearance, write one row per item into a new table,
/// then drop the legacy terms table and swap the item table.
/// `alter`: add `terms` to the existing item table and update each row in place
/// (keeps rowids; the shape an old-version write-back would also use). Otherwise
/// write a new item table and swap it in.
fn convert(conn: &mut Connection, format: ScoreFormat, alter: bool) -> ConvertStats {
    let mut stats = ConvertStats::default();
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    tx.execute_batch(
        "CREATE TABLE auto_tag_terms (
            term_id INTEGER PRIMARY KEY,
            tag TEXT NOT NULL UNIQUE,
            category TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS auto_tag_items_new (
            item_key TEXT PRIMARY KEY,
            run_id INTEGER NOT NULL,
            model_id TEXT NOT NULL,
            vocab_version TEXT NOT NULL,
            score_floor REAL NOT NULL,
            mtime INTEGER,
            size INTEGER,
            cover_ref TEXT,
            rotation INTEGER,
            rating_general REAL NOT NULL,
            rating_sensitive REAL NOT NULL,
            rating_questionable REAL NOT NULL,
            rating_explicit REAL NOT NULL,
            created_at INTEGER NOT NULL,
            terms BLOB NOT NULL
         );",
    )
    .unwrap();
    if alter {
        tx.execute_batch(
            "DROP TABLE auto_tag_items_new;
             ALTER TABLE auto_tag_items ADD COLUMN terms BLOB NOT NULL DEFAULT x'';",
        )
        .unwrap();
    }
    let mut term_ids: HashMap<String, (u32, String)> = HashMap::new();
    let started = Instant::now();
    {
        let mut read = tx
            .prepare(
                "SELECT i.item_key, i.run_id, i.model_id, i.vocab_version, i.score_floor, i.mtime,
                        i.size, i.cover_ref, i.rotation, i.rating_general, i.rating_sensitive,
                        i.rating_questionable, i.rating_explicit, i.created_at,
                        t.tag, t.category, t.score
                 FROM auto_tag_items i LEFT JOIN auto_item_tags t ON t.item_key = i.item_key
                 ORDER BY i.item_key",
            )
            .unwrap();
        let mut insert = if alter {
            tx.prepare("UPDATE auto_tag_items SET terms = ?2 WHERE item_key = ?1")
                .unwrap()
        } else {
            tx.prepare(&format!(
                "INSERT INTO auto_tag_items_new ({ITEM_COLUMNS}, terms)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)"
            ))
            .unwrap()
        };
        let mut rows = read.query([]).unwrap();
        let mut current: Option<Vec<Value>> = None;
        let mut current_key = String::new();
        let mut entries: Vec<(u32, f64, String)> = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            let key = row.get_ref(0).unwrap().as_str().unwrap();
            if current.is_none() || key != current_key {
                current_key.clear();
                current_key.push_str(key);
                if let Some(item) = current.take() {
                    flush_item(&mut insert, format, &item, &mut entries, &mut stats, alter);
                }
                current = Some((0..14).map(|i| row.get::<_, Value>(i).unwrap()).collect());
            }
            let Some(tag) = row.get::<_, Option<String>>(14).unwrap() else {
                continue;
            };
            let category: String = row.get(15).unwrap();
            let score: f64 = row.get(16).unwrap();
            if score < AUTO_TAG_SCORE_FLOOR {
                stats.below_floor += 1;
            }
            let next = term_ids.len() as u32 + 1;
            let (id, known_category) = term_ids
                .entry(tag.clone())
                .or_insert_with(|| (next, category.clone()));
            if *known_category != category {
                stats.category_conflicts += 1;
            }
            entries.push((*id, score, tag));
        }
        if let Some(item) = current.take() {
            flush_item(&mut insert, format, &item, &mut entries, &mut stats, alter);
        }
    }
    stats.read_encode_insert_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    {
        let mut insert = tx
            .prepare("INSERT INTO auto_tag_terms (term_id, tag, category) VALUES (?1, ?2, ?3)")
            .unwrap();
        for (tag, (id, category)) in &term_ids {
            insert.execute(params![id, tag, category]).unwrap();
        }
    }
    stats.terms = term_ids.len();
    stats.insert_terms_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    tx.execute_batch("DROP TABLE auto_item_tags;").unwrap();
    stats.drop_legacy_terms_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    if !alter {
        tx.execute_batch(
            "DROP TABLE auto_tag_items;
             ALTER TABLE auto_tag_items_new RENAME TO auto_tag_items;",
        )
        .unwrap();
    }
    stats.swap_items_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    tx.commit().unwrap();
    stats.commit_ms = started.elapsed().as_secs_f64() * 1000.0;
    stats
}

#[test]
#[ignore = "§1.1028 計測用: 旧形式の複製を新形式へ変換して測る"]
fn tag_store_1028_convert() {
    let format = ScoreFormat::from_env();
    let src = env_path("MIV_1028_SRC");
    let dir = env_path("MIV_1028_DIR");
    std::fs::create_dir_all(&dir).unwrap();
    let method_env = std::env::var("MIV_1028_METHOD").unwrap_or_default();
    let alter = method_env == "alter";
    let norm = method_env == "norm";
    let method = if alter {
        "alter"
    } else if norm {
        "norm"
    } else {
        "rebuild"
    };
    let score_label = if norm { "f64" } else { format.name() };
    let backup = std::env::var("MIV_1028_BACKUP").as_deref() == Ok("1");
    let dest = dir.join(format!("tags-{score_label}-{method}.db"));
    assert!(!dest.exists(), "既存の {dest:?} は上書きしない");
    assert_eq!(file_len(&wal_path(&src)), 0, "元の WAL が空でない");
    let mut report = new_report(format!("convert-{score_label}-{method}"));
    report.phase("copy", "source copy (not part of conversion)", || {
        std::fs::copy(&src, &dest).unwrap()
    });
    let mut conn = open_plain(&dest);
    record_size(&mut report, "legacy", &conn, &dest);
    let counts = serde_json::json!({
        "db": report.db,
        "phase": "legacy_counts",
        "items": stat(&conn, "SELECT COUNT(*) FROM auto_tag_items"),
        "tag_rows": stat(&conn, "SELECT COUNT(*) FROM auto_item_tags"),
        "hidden_rows": stat(&conn, "SELECT COUNT(*) FROM auto_tag_hidden"),
    });
    report.record(counts);
    let saves = env_usize("MIV_1028_SAVES", 200);
    let samples = report.phase("sample", "items for save replay", || {
        sample_items(&conn, saves)
    });
    let tags_per_sample =
        samples.iter().map(|s| s.tags.len()).sum::<usize>() as f64 / samples.len() as f64;
    report.phase("save_legacy", &format!("{saves} items"), || {
        legacy_saves(&mut conn, &samples)
    });
    if backup {
        let target = dir.join("backup-legacy.db");
        let _ = std::fs::remove_file(&target);
        report.phase(
            "backup_legacy",
            "VACUUM INTO (tags.db.bak1 snapshot)",
            || {
                conn.execute("VACUUM INTO ?1", [target.to_str().unwrap()])
                    .unwrap()
            },
        );
        let value = serde_json::json!({"db": report.db, "phase": "backup_legacy_size",
            "mb": file_len(&target) / 1_048_576});
        report.record(value);
        std::fs::remove_file(&target).unwrap();
    }
    let stats = report.phase("convert", "one transaction", || {
        if norm {
            convert_norm(&mut conn)
        } else {
            convert(&mut conn, format, alter)
        }
    });
    let value = serde_json::json!({
        "db": report.db,
        "phase": "convert_detail",
        "items": stats.items,
        "entries": stats.entries,
        "terms": stats.terms,
        "blob_mb": (stats.blob_bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0,
        "below_floor": stats.below_floor,
        "category_conflicts": stats.category_conflicts,
        "read_encode_insert_ms": stats.read_encode_insert_ms.round(),
        "insert_terms_ms": stats.insert_terms_ms.round(),
        "drop_legacy_terms_ms": stats.drop_legacy_terms_ms.round(),
        "swap_items_ms": stats.swap_items_ms.round(),
        "create_index_ms": stats.create_index_ms.round(),
        "commit_ms": stats.commit_ms.round(),
        "tags_per_sample": tags_per_sample,
    });
    report.record(value);
    record_size(&mut report, "after_convert_before_checkpoint", &conn, &dest);
    report.phase("checkpoint", "TRUNCATE after convert", || {
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap()
    });
    record_size(&mut report, "after_convert", &conn, &dest);
    report.phase("save_new_before_vacuum", &format!("{saves} items"), || {
        if norm {
            norm_saves(&mut conn, &samples)
        } else {
            new_saves(&mut conn, format, &samples)
        }
    });
    report.phase("vacuum", "VACUUM", || {
        conn.execute_batch("VACUUM;").unwrap()
    });
    record_size(&mut report, "after_vacuum_before_checkpoint", &conn, &dest);
    report.phase("checkpoint", "TRUNCATE after VACUUM", || {
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap()
    });
    record_size(&mut report, "after_vacuum", &conn, &dest);
    if backup {
        let target = dir.join("backup-new.db");
        let _ = std::fs::remove_file(&target);
        report.phase("backup_new", "VACUUM INTO (tags.db.bak1 snapshot)", || {
            conn.execute("VACUUM INTO ?1", [target.to_str().unwrap()])
                .unwrap()
        });
        let value = serde_json::json!({"db": report.db, "phase": "backup_new_size",
            "mb": file_len(&target) / 1_048_576});
        report.record(value);
        std::fs::remove_file(&target).unwrap();
    }
    report.phase("save_new", &format!("{saves} items"), || {
        if norm {
            norm_saves(&mut conn, &samples)
        } else {
            new_saves(&mut conn, format, &samples)
        }
    });
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    let table_sizes: Vec<(String, i64)> = conn
        .prepare("SELECT name, SUM(pgsize) FROM dbstat GROUP BY name ORDER BY 2 DESC")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .unwrap_or_default();
    let value = serde_json::json!({
        "db": report.db,
        "phase": "table_sizes_mb",
        "tables": table_sizes
            .iter()
            .map(|(name, bytes)| (name.clone(), (*bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0))
            .collect::<Vec<_>>(),
    });
    report.record(value);
}

// ---------------------------------------------------------------------------
// 索引の組み立て・1 件の読み取り・同値の確認

#[derive(Clone, Copy, Debug)]
struct Policy {
    thresholds: [f64; 3],
    caps: [usize; 3],
}

impl Policy {
    /// Settings store thresholds as f32; `AutoTagReadPolicy::from_settings` widens them.
    fn uniform(threshold: f32, caps: [usize; 3]) -> Self {
        let value = f64::from(threshold).clamp(AUTO_TAG_SCORE_FLOOR, 0.95);
        Self {
            thresholds: [value; 3],
            caps,
        }
    }
}

/// Mirror of `auto_tags::accept_visible_tag` (the user-hidden dictionary flag is
/// precomputed per term).
fn accept(
    category: AutoTagCategory,
    score: f64,
    hidden: bool,
    user_hidden: bool,
    floor: f64,
    policy: &Policy,
    used: &mut [usize; 3],
) -> bool {
    let index = category.index();
    let floor = floor.max(AUTO_TAG_SCORE_FLOOR);
    if hidden
        || user_hidden
        || !score.is_finite()
        || score < policy.thresholds[index].max(floor)
        || used[index] >= policy.caps[index]
    {
        return false;
    }
    used[index] += 1;
    true
}

struct Terms {
    tags: Vec<String>,
    categories: Vec<AutoTagCategory>,
    user_hidden: Vec<bool>,
    by_name: HashMap<String, u32>,
}

fn load_terms(conn: &Connection, dictionary: &TagDictionary) -> Terms {
    let mut terms = Terms {
        tags: vec![String::new()],
        categories: vec![AutoTagCategory::General],
        user_hidden: vec![false],
        by_name: HashMap::new(),
    };
    let mut statement = conn
        .prepare("SELECT term_id, tag, category FROM auto_tag_terms ORDER BY term_id")
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let id: u32 = row.get(0).unwrap();
        let tag: String = row.get(1).unwrap();
        let category = AutoTagCategory::parse(&row.get::<_, String>(2).unwrap()).unwrap();
        let id = id as usize;
        if terms.tags.len() <= id {
            terms.tags.resize(id + 1, String::new());
            terms.categories.resize(id + 1, AutoTagCategory::General);
            terms.user_hidden.resize(id + 1, false);
        }
        terms.user_hidden[id] = dictionary.is_hidden_by_user(&tag);
        terms.categories[id] = category;
        terms.by_name.insert(tag.clone(), id as u32);
        terms.tags[id] = tag;
    }
    terms
}

fn load_hidden(conn: &Connection, terms: &Terms) -> HashMap<String, Vec<u32>> {
    let mut hidden: HashMap<String, Vec<u32>> = HashMap::new();
    let mut statement = conn
        .prepare("SELECT item_key, tag FROM auto_tag_hidden")
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let tag: String = row.get(1).unwrap();
        // A suppression of a term no item has cannot hide anything.
        if let Some(&id) = terms.by_name.get(&tag) {
            hidden.entry(row.get(0).unwrap()).or_default().push(id);
        }
    }
    hidden
}

struct ProtoItem {
    item_key: String,
    created_at: i64,
}

struct ProtoWord {
    english: String,
    japanese: Option<String>,
    items: Vec<u32>,
}

/// Same contents as `VisibleAutoTagIndex` (minus the unused per-item word list of
/// §1.1026-3): visible items, per-word postings, normalized names and popularity.
struct ProtoIndex {
    items: Vec<ProtoItem>,
    words: Vec<ProtoWord>,
    popular: Vec<(String, usize)>,
    visible: usize,
}

fn build_index(
    conn: &Connection,
    format: ScoreFormat,
    policy: &Policy,
    dictionary: &TagDictionary,
) -> ProtoIndex {
    let tx = conn.unchecked_transaction().unwrap();
    let terms = load_terms(&tx, dictionary);
    let hidden = load_hidden(&tx, &terms);
    let mut word_of_term: Vec<Option<u32>> = vec![None; terms.tags.len()];
    let mut index = ProtoIndex {
        items: Vec::new(),
        words: Vec::new(),
        popular: Vec::new(),
        visible: 0,
    };
    let mut statement = tx
        .prepare(
            "SELECT item_key, created_at, score_floor, terms FROM auto_tag_items ORDER BY item_key",
        )
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let key: String = row.get(0).unwrap();
        let created_at: i64 = row.get(1).unwrap();
        let floor: f64 = row.get(2).unwrap();
        let blob = row.get_ref(3).unwrap().as_blob().unwrap();
        let item_hidden = hidden.get(&key);
        let item_id = index.items.len() as u32;
        let mut used = [0usize; 3];
        for (id, score) in format.decode(blob) {
            let id = id as usize;
            let is_hidden = item_hidden.is_some_and(|ids| ids.contains(&(id as u32)));
            if !accept(
                terms.categories[id],
                score,
                is_hidden,
                terms.user_hidden[id],
                floor,
                policy,
                &mut used,
            ) {
                continue;
            }
            let word = *word_of_term[id].get_or_insert_with(|| {
                let tag = &terms.tags[id];
                index.words.push(ProtoWord {
                    english: normalize_tag_key(tag),
                    japanese: dictionary.japanese_name(tag).map(normalize_tag_key),
                    items: Vec::new(),
                });
                (index.words.len() - 1) as u32
            });
            index.words[word as usize].items.push(item_id);
            index.visible += 1;
        }
        index.items.push(ProtoItem {
            item_key: key,
            created_at,
        });
    }
    drop(rows);
    drop(statement);
    tx.commit().unwrap();
    let mut popular: Vec<(String, usize)> = word_of_term
        .iter()
        .enumerate()
        .filter_map(|(id, word)| {
            word.map(|w| (terms.tags[id].clone(), index.words[w as usize].items.len()))
        })
        .collect();
    popular.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    index.popular = popular;
    index
}

/// One item as the panel reads it (`read_item`): point query + decode + visibility.
fn read_one(
    conn: &Connection,
    format: ScoreFormat,
    key: &str,
    terms: &Terms,
    policy: &Policy,
) -> Vec<u32> {
    let mut item = conn
        .prepare_cached("SELECT score_floor, terms FROM auto_tag_items WHERE item_key = ?1")
        .unwrap();
    let mut hidden = conn
        .prepare_cached("SELECT tag FROM auto_tag_hidden WHERE item_key = ?1")
        .unwrap();
    let hidden_ids: Vec<u32> = hidden
        .query_map([key], |row| row.get::<_, String>(0))
        .unwrap()
        .filter_map(|tag| terms.by_name.get(&tag.unwrap()).copied())
        .collect();
    item.query_row([key], |row| {
        let floor: f64 = row.get(0)?;
        let blob = row.get_ref(1)?.as_blob().unwrap();
        let mut used = [0usize; 3];
        Ok(format
            .decode(blob)
            .filter(|(id, score)| {
                accept(
                    terms.categories[*id as usize],
                    *score,
                    hidden_ids.contains(id),
                    terms.user_hidden[*id as usize],
                    floor,
                    policy,
                    &mut used,
                )
            })
            .map(|(id, _)| id)
            .collect())
    })
    .unwrap()
}

/// One item as the adopted design reads it for the panel: point query, then each
/// term's name and category by primary key (no per-connection term cache), hidden
/// names, the dictionary flag, and owned tag strings. A partial comparison with
/// `read_item`: it does not build the record or the hidden timestamps.
fn read_one_db(
    conn: &Connection,
    format: ScoreFormat,
    key: &str,
    dictionary: &TagDictionary,
    policy: &Policy,
    early_stop: bool,
) -> Vec<(String, AutoTagCategory, f64)> {
    // One read snapshot for the whole item, like `auto_tags::read_item`.
    let tx = conn.unchecked_transaction().unwrap();
    let conn: &Connection = &tx;
    let (floor, blob): (f64, Vec<u8>) = conn
        .prepare_cached("SELECT score_floor, terms FROM auto_tag_items WHERE item_key = ?1")
        .unwrap()
        .query_row([key], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    let hidden: Vec<String> = conn
        .prepare_cached("SELECT tag FROM auto_tag_hidden WHERE item_key = ?1")
        .unwrap()
        .query_map([key], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut term = conn
        .prepare_cached("SELECT tag, category FROM auto_tag_terms WHERE term_id = ?1")
        .unwrap();
    let mut used = [0usize; 3];
    let mut visible = Vec::new();
    // Entries are stored score-descending, so once a score is below every
    // category's effective threshold no later entry can be accepted.
    let lowest = policy
        .thresholds
        .iter()
        .map(|threshold| threshold.max(floor.max(AUTO_TAG_SCORE_FLOOR)))
        .fold(f64::INFINITY, f64::min);
    for (id, score) in format.decode(&blob) {
        if early_stop && (score < lowest || (0..3).all(|i| used[i] >= policy.caps[i])) {
            break;
        }
        let (tag, category): (String, String) = term
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        let category = AutoTagCategory::parse(&category).unwrap();
        if accept(
            category,
            score,
            hidden.contains(&tag),
            dictionary.is_hidden_by_user(&tag),
            floor,
            policy,
            &mut used,
        ) {
            visible.push((tag, category, score));
        }
    }
    drop(term);
    tx.commit().unwrap();
    visible
}

/// Every item's stored entries, in stored order, for the equivalence sweep.
struct Stored {
    keys: Vec<String>,
    floors: Vec<f64>,
    entries: Vec<Vec<(u32, f64)>>,
}

fn load_new(conn: &Connection, format: ScoreFormat) -> Stored {
    let mut stored = Stored {
        keys: Vec::new(),
        floors: Vec::new(),
        entries: Vec::new(),
    };
    let mut statement = conn
        .prepare("SELECT item_key, score_floor, terms FROM auto_tag_items ORDER BY item_key")
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        stored.keys.push(row.get(0).unwrap());
        stored.floors.push(row.get(1).unwrap());
        stored.entries.push(
            format
                .decode(row.get_ref(2).unwrap().as_blob().unwrap())
                .collect(),
        );
    }
    stored
}

/// Legacy rows with raw f64 scores, mapped to the converted term numbers.
fn load_legacy(conn: &Connection, terms: &Terms) -> Stored {
    let mut stored = Stored {
        keys: Vec::new(),
        floors: Vec::new(),
        entries: Vec::new(),
    };
    let mut statement = conn
        .prepare(
            "SELECT i.item_key, i.score_floor, t.tag, t.score
             FROM auto_tag_items i LEFT JOIN auto_item_tags t ON t.item_key = i.item_key
             ORDER BY i.item_key",
        )
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let key: String = row.get(0).unwrap();
        if stored.keys.last() != Some(&key) {
            stored.keys.push(key);
            stored.floors.push(row.get(1).unwrap());
            stored.entries.push(Vec::new());
        }
        if let Some(tag) = row.get::<_, Option<String>>(2).unwrap() {
            let id = terms.by_name[&tag];
            stored
                .entries
                .last_mut()
                .unwrap()
                .push((id, row.get(3).unwrap()));
        }
    }
    stored
}

/// Visible term sequences under `policy`. Legacy entries are first mapped by
/// `transform` and sorted like the legacy SQL (score DESC, English tag ASC).
fn visible_lists(
    stored: &Stored,
    terms: &Terms,
    hidden: &HashMap<String, Vec<u32>>,
    policy: &Policy,
    transform: Option<&dyn Fn(f64) -> f64>,
) -> Vec<Vec<u32>> {
    stored
        .keys
        .iter()
        .zip(&stored.floors)
        .zip(&stored.entries)
        .map(|((key, floor), entries)| {
            let item_hidden = hidden.get(key);
            let mut entries = entries.clone();
            if let Some(transform) = transform {
                for entry in &mut entries {
                    entry.1 = transform(entry.1);
                }
                entries.sort_by(|a, b| {
                    b.1.total_cmp(&a.1)
                        .then_with(|| terms.tags[a.0 as usize].cmp(&terms.tags[b.0 as usize]))
                });
            }
            let mut used = [0usize; 3];
            entries
                .into_iter()
                .filter(|(id, score)| {
                    accept(
                        terms.categories[*id as usize],
                        *score,
                        item_hidden.is_some_and(|ids| ids.contains(id)),
                        terms.user_hidden[*id as usize],
                        *floor,
                        policy,
                        &mut used,
                    )
                })
                .map(|(id, _)| id)
                .collect()
        })
        .collect()
}

#[derive(Default, serde::Serialize)]
struct Diff {
    items_same: usize,
    items_order_only: usize,
    items_set_changed: usize,
    tags_added: usize,
    tags_removed: usize,
    popular20_same: bool,
}

fn diff(reference: &[Vec<u32>], candidate: &[Vec<u32>], terms: &Terms) -> Diff {
    assert_eq!(reference.len(), candidate.len());
    let mut result = Diff::default();
    let mut counts_ref: HashMap<u32, usize> = HashMap::new();
    let mut counts_new: HashMap<u32, usize> = HashMap::new();
    for (a, b) in reference.iter().zip(candidate) {
        for id in a {
            *counts_ref.entry(*id).or_default() += 1;
        }
        for id in b {
            *counts_new.entry(*id).or_default() += 1;
        }
        if a == b {
            result.items_same += 1;
            continue;
        }
        let set_a: HashSet<u32> = a.iter().copied().collect();
        let set_b: HashSet<u32> = b.iter().copied().collect();
        if set_a == set_b {
            result.items_order_only += 1;
        } else {
            result.items_set_changed += 1;
            result.tags_added += set_b.difference(&set_a).count();
            result.tags_removed += set_a.difference(&set_b).count();
        }
    }
    let top = |counts: &HashMap<u32, usize>| {
        let mut rows: Vec<(usize, &str)> = counts
            .iter()
            .map(|(id, count)| (*count, terms.tags[*id as usize].as_str()))
            .collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        rows.truncate(20);
        rows.into_iter()
            .map(|(c, t)| (c, t.to_owned()))
            .collect::<Vec<_>>()
    };
    result.popular20_same = top(&counts_ref) == top(&counts_new);
    result
}

#[test]
#[ignore = "§1.1028 計測用: 変換後の DB で索引・読み取りを測り、旧形式と表示を比べる"]
fn tag_store_1028_index() {
    let format = ScoreFormat::from_env();
    let legacy_path = env_path("MIV_1028_SRC");
    let new_path = env_path("MIV_1028_DB");
    let mut report = new_report(format!("index-{}", format.name()));
    let dictionary = Arc::new(TagDictionary::bundled(0));
    let default_policy = Policy::uniform(0.35, [20, 3, 2]);
    let production_dir = report.phase("production_fixture", "copy + product migration", || {
        super::production_copy(&legacy_path)
    });
    let production_conn = open_plain(&production_dir.path().join("tags.db"));
    let new_conn = open_plain(&new_path);
    // The original fixture is read-only; current APIs use the migrated copy.
    let legacy_conn = open_legacy_readonly(&legacy_path);

    // 1. 新形式から索引を組み立てる (2 回)。保持メモリは作業セットの差。
    for round in 1..=2 {
        let before = working_set_bytes();
        let index = report.phase("new_index_build", &format!("round{round}"), || {
            build_index(&new_conn, format, &default_policy, &dictionary)
        });
        let retained = working_set_bytes().saturating_sub(before);
        let estimate: usize = index
            .items
            .iter()
            .map(|item| item.item_key.capacity() + std::mem::size_of::<ProtoItem>())
            .sum::<usize>()
            + index
                .words
                .iter()
                .map(|word| {
                    word.english.capacity()
                        + word.japanese.as_ref().map_or(0, String::capacity)
                        + word.items.capacity() * 4
                        + std::mem::size_of::<ProtoWord>()
                })
                .sum::<usize>();
        let value = serde_json::json!({
            "db": report.db,
            "phase": "new_index_memory",
            "label": format!("round{round}"),
            "retained_ws_mb": retained / 1_048_576,
            "estimated_heap_mb": estimate / 1_048_576,
            "items": index.items.len(),
            "words": index.words.len(),
            "visible": index.visible,
            "top3": index.popular.iter().take(3).cloned().collect::<Vec<_>>(),
            "first_created_at": index.items.first().map(|item| item.created_at),
        });
        report.record(value);
    }

    // 2. Build the current product index on a separately migrated copy.
    let context = super::bench_context();
    report.phase(
        "production_index_build",
        "VisibleAutoTagIndex::build (f64)",
        || {
            crate::auto_tags::VisibleAutoTagIndex::build(&production_conn, &context, || false)
                .unwrap()
                .popular_tag_counts(3)
                .len()
        },
    );

    // 3. 1 件の読み取り (情報パネル相当) を 1,000 件。
    let terms = load_terms(&new_conn, &dictionary);
    let keys: Vec<String> = new_conn
        .prepare("SELECT item_key FROM auto_tag_items ORDER BY item_key")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let step = (keys.len() / 1000).max(1);
    let sample: Vec<&String> = keys.iter().step_by(step).take(1000).collect();
    report.phase("new_read_one", "1000 items", || {
        sample
            .iter()
            .map(|key| read_one(&new_conn, format, key, &terms, &default_policy).len())
            .sum::<usize>()
    });
    let mut counts = [0usize; 2];
    for (slot, early_stop) in [(0, false), (1, true)] {
        let label = if early_stop {
            "1000 items, names by term_id, stop below threshold"
        } else {
            "1000 items, names by term_id"
        };
        counts[slot] = report.phase("new_read_one_db", label, || {
            sample
                .iter()
                .map(|key| {
                    read_one_db(
                        &new_conn,
                        format,
                        key,
                        &dictionary,
                        &default_policy,
                        early_stop,
                    )
                    .len()
                })
                .sum::<usize>()
        });
    }
    assert_eq!(counts[0], counts[1], "打ち切りで見えるタグが変わった");
    report.phase("legacy_read_item", "1000 items", || {
        sample
            .iter()
            .map(|key| {
                legacy_read::read_item(&legacy_conn, key, &context)
                    .unwrap()
                    .map_or(0, |item| item.tags.len())
            })
            .sum::<usize>()
    });

    // 4. 表示の同値。比べ方は 3 通り:
    //    production: frozen legacy reader vs the legacy-row visibility mirror; also assert current API equality.
    //    current:    旧形式の生の値 (合成 DB は f64) と、新形式の値。
    //    tagger:     本物の AI タグ付けの値 (f32 を f64 に広げたもの) を模して、旧形式の値を f32 に丸めたものと、新形式の値。
    let hidden = load_hidden(&new_conn, &terms);
    let legacy_rows = load_legacy(&legacy_conn, &terms);
    let new_rows = load_new(&new_conn, format);
    assert_eq!(legacy_rows.keys, new_rows.keys);
    let not_f32 = legacy_rows
        .entries
        .iter()
        .flatten()
        .filter(|(_, score)| f64::from(*score as f32) != *score)
        .count();
    let entries_total: usize = legacy_rows.entries.iter().map(Vec::len).sum();
    let value = serde_json::json!({
        "db": report.db,
        "phase": "legacy_scores",
        "entries": entries_total,
        "not_exact_f32": not_f32,
    });
    report.record(value);

    let check_keys: Vec<String> = legacy_rows.keys.iter().step_by(50).cloned().collect();
    let production = legacy_read::read_items_bulk(&legacy_conn, &check_keys, &context).unwrap();
    let current_production =
        crate::auto_tags::read_items_bulk(&production_conn, &check_keys, &context).unwrap();
    assert_eq!(
        production, current_production,
        "product migration must preserve legacy summaries"
    );
    let identity = |score: f64| score;
    let mirrored = visible_lists(
        &legacy_rows,
        &terms,
        &hidden,
        &default_policy,
        Some(&identity),
    );
    let mut mismatched = 0usize;
    for (position, key) in legacy_rows.keys.iter().enumerate().step_by(50) {
        let expected: Vec<u32> = production
            .get(key)
            .map(|item| {
                item.tags
                    .iter()
                    .map(|tag| terms.by_name[&tag.tag])
                    .collect()
            })
            .unwrap_or_default();
        if expected != mirrored[position] {
            mismatched += 1;
        }
    }
    let value = serde_json::json!({
        "db": report.db,
        "phase": "mirror_check",
        "checked_items": check_keys.len(),
        "mismatched": mismatched,
    });
    report.record(value);
    assert_eq!(mismatched, 0, "判定の写しが read_items_bulk と食い違う");

    let to_f32 = |score: f64| f64::from(score as f32);
    let mut policies: Vec<(String, Policy)> = [
        0.2_f32, 0.25, 0.3, 0.35, 0.4, 0.45, 0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8, 0.85, 0.9, 0.95,
    ]
    .into_iter()
    .map(|t| (format!("t{t:.2}"), Policy::uniform(t, [20, 3, 2])))
    .collect();
    policies.push(("t0.35_caps5-1-1".into(), Policy::uniform(0.35, [5, 1, 1])));
    policies.push((
        "t0.35_caps100-10-10".into(),
        Policy::uniform(0.35, [100, 10, 10]),
    ));
    for (label, policy) in &policies {
        let candidate = visible_lists(&new_rows, &terms, &hidden, policy, None);
        let current = visible_lists(&legacy_rows, &terms, &hidden, policy, Some(&identity));
        let tagger = visible_lists(&legacy_rows, &terms, &hidden, policy, Some(&to_f32));
        let value = serde_json::json!({
            "db": report.db,
            "phase": "equivalence",
            "label": label,
            "vs_current": diff(&current, &candidate, &terms),
            "vs_tagger": diff(&tagger, &candidate, &terms),
        });
        report.record(value);
    }
}

// ---------------------------------------------------------------------------
// 比較案: SQLite のまま整数の番号で正規化する (2026-12-09 統括の依頼。DuckDB 併用の調査の勧め)
//
// - `auto_tag_files(file_id INTEGER PRIMARY KEY, item_key TEXT UNIQUE)`: ファイルの番号 (パスは 1 回だけ)。
// - `auto_tag_terms`: 列方式と同じ語の一覧。
// - `auto_tag_scores(file_id, term_id, score REAL, PRIMARY KEY (file_id, term_id)) WITHOUT ROWID`
//   + 索引 `auto_tag_scores_term(term_id)`。点数は今と同じ REAL (f64) なので丸めは無い。
// - `auto_tag_items` (作成記録) はそのまま。実装するなら `file_id` を作成記録の主キーに入れる形になるが、
//   計測では表を分け、dbstat の表ごとの大きさで `auto_tag_files` の分を見分ける。

fn convert_norm(conn: &mut Connection) -> ConvertStats {
    let mut stats = ConvertStats::default();
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    tx.execute_batch(
        "CREATE TABLE auto_tag_terms (
            term_id INTEGER PRIMARY KEY,
            tag TEXT NOT NULL UNIQUE,
            category TEXT NOT NULL
         );
         CREATE TABLE auto_tag_files (
            file_id INTEGER PRIMARY KEY,
            item_key TEXT NOT NULL UNIQUE
         );
         CREATE TABLE auto_tag_scores (
            file_id INTEGER NOT NULL,
            term_id INTEGER NOT NULL,
            score REAL NOT NULL,
            PRIMARY KEY (file_id, term_id)
         ) WITHOUT ROWID;",
    )
    .unwrap();
    let started = Instant::now();
    stats.items = tx
        .execute(
            "INSERT INTO auto_tag_files (item_key) SELECT item_key FROM auto_tag_items ORDER BY item_key",
            [],
        )
        .unwrap();
    let mut term_ids: HashMap<String, (u32, String)> = HashMap::new();
    {
        let mut read = tx
            .prepare(
                "SELECT f.file_id, t.tag, t.category, t.score
                 FROM auto_tag_files f JOIN auto_item_tags t ON t.item_key = f.item_key
                 ORDER BY f.file_id",
            )
            .unwrap();
        let mut insert = tx
            .prepare("INSERT INTO auto_tag_scores (file_id, term_id, score) VALUES (?1, ?2, ?3)")
            .unwrap();
        let mut rows = read.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let file_id: i64 = row.get(0).unwrap();
            let tag: String = row.get(1).unwrap();
            let category: String = row.get(2).unwrap();
            let score: f64 = row.get(3).unwrap();
            if score < AUTO_TAG_SCORE_FLOOR {
                stats.below_floor += 1;
            }
            let next = term_ids.len() as u32 + 1;
            let (id, known_category) = term_ids
                .entry(tag)
                .or_insert_with(|| (next, category.clone()));
            if *known_category != category {
                stats.category_conflicts += 1;
            }
            insert.execute(params![file_id, *id, score]).unwrap();
            stats.entries += 1;
        }
    }
    stats.read_encode_insert_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    {
        let mut insert = tx
            .prepare("INSERT INTO auto_tag_terms (term_id, tag, category) VALUES (?1, ?2, ?3)")
            .unwrap();
        for (tag, (id, category)) in &term_ids {
            insert.execute(params![id, tag, category]).unwrap();
        }
    }
    stats.terms = term_ids.len();
    stats.insert_terms_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    tx.execute_batch("CREATE INDEX auto_tag_scores_term ON auto_tag_scores (term_id);")
        .unwrap();
    stats.create_index_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    tx.execute_batch("DROP TABLE auto_item_tags;").unwrap();
    stats.drop_legacy_terms_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    tx.commit().unwrap();
    stats.commit_ms = started.elapsed().as_secs_f64() * 1000.0;
    stats
}

/// Normalized save: file number (add if new), delete the file's rows, one row per
/// term, replace the creation record. One transaction per item like the worker.
fn norm_saves(conn: &mut Connection, samples: &[SampleItem]) -> usize {
    for sample in samples {
        let tx = conn.transaction().unwrap();
        let key = &sample.item[0];
        tx.prepare_cached("INSERT OR IGNORE INTO auto_tag_files (item_key) VALUES (?1)")
            .unwrap()
            .execute([key])
            .unwrap();
        let file_id: i64 = tx
            .prepare_cached("SELECT file_id FROM auto_tag_files WHERE item_key = ?1")
            .unwrap()
            .query_row([key], |row| row.get(0))
            .unwrap();
        tx.prepare_cached("DELETE FROM auto_tag_scores WHERE file_id = ?1")
            .unwrap()
            .execute([file_id])
            .unwrap();
        {
            let mut add = tx
                .prepare_cached(
                    "INSERT OR IGNORE INTO auto_tag_terms (tag, category) VALUES (?1, ?2)",
                )
                .unwrap();
            let mut find = tx
                .prepare_cached("SELECT term_id FROM auto_tag_terms WHERE tag = ?1")
                .unwrap();
            let mut insert = tx
                .prepare_cached(
                    "INSERT INTO auto_tag_scores (file_id, term_id, score) VALUES (?1, ?2, ?3)",
                )
                .unwrap();
            for (tag, category, score) in &sample.tags {
                add.execute(params![tag, category]).unwrap();
                let id: u32 = find.query_row([tag], |row| row.get(0)).unwrap();
                insert.execute(params![file_id, id, score]).unwrap();
            }
        }
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO auto_tag_items ({ITEM_COLUMNS})
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)"
            ),
            params_from_iter(sample.item.iter()),
        )
        .unwrap();
        tx.commit().unwrap();
    }
    samples.len()
}

struct NormFile {
    file_id: i64,
    item_key: String,
    created_at: i64,
    floor: f64,
}

fn load_norm_files(conn: &Connection) -> Vec<NormFile> {
    conn.prepare(
        "SELECT f.file_id, i.item_key, i.created_at, i.score_floor
         FROM auto_tag_files f JOIN auto_tag_items i ON i.item_key = f.item_key
         ORDER BY f.file_id",
    )
    .unwrap()
    .query_map([], |row| {
        Ok(NormFile {
            file_id: row.get(0)?,
            item_key: row.get(1)?,
            created_at: row.get(2)?,
            floor: row.get(3)?,
        })
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// Every file's rows in the stored order of the legacy SQL (score DESC, English tag
/// ASC). The table is in (file_id, term_id) order, so each file is sorted here.
fn for_each_norm_file(
    conn: &Connection,
    files: &[NormFile],
    terms: &Terms,
    mut visit: impl FnMut(usize, &[(u32, f64)]),
) {
    let position: HashMap<i64, usize> = files
        .iter()
        .enumerate()
        .map(|(position, file)| (file.file_id, position))
        .collect();
    let mut groups: Vec<Vec<(u32, f64)>> = vec![Vec::new(); files.len()];
    let mut statement = conn
        .prepare("SELECT file_id, term_id, score FROM auto_tag_scores ORDER BY file_id, term_id")
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let file_id: i64 = row.get(0).unwrap();
        if let Some(&at) = position.get(&file_id) {
            groups[at].push((row.get(1).unwrap(), row.get(2).unwrap()));
        }
    }
    for (at, group) in groups.iter_mut().enumerate() {
        group.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| terms.tags[a.0 as usize].cmp(&terms.tags[b.0 as usize]))
        });
        visit(at, group);
    }
}

fn build_index_norm(conn: &Connection, policy: &Policy, dictionary: &TagDictionary) -> ProtoIndex {
    let tx = conn.unchecked_transaction().unwrap();
    let terms = load_terms(&tx, dictionary);
    let hidden = load_hidden(&tx, &terms);
    let files = load_norm_files(&tx);
    let mut word_of_term: Vec<Option<u32>> = vec![None; terms.tags.len()];
    let mut index = ProtoIndex {
        items: Vec::with_capacity(files.len()),
        words: Vec::new(),
        popular: Vec::new(),
        visible: 0,
    };
    for_each_norm_file(&tx, &files, &terms, |at, entries| {
        let file = &files[at];
        let item_hidden = hidden.get(&file.item_key);
        let mut used = [0usize; 3];
        for &(id, score) in entries {
            let id = id as usize;
            let is_hidden = item_hidden.is_some_and(|ids| ids.contains(&(id as u32)));
            if !accept(
                terms.categories[id],
                score,
                is_hidden,
                terms.user_hidden[id],
                file.floor,
                policy,
                &mut used,
            ) {
                continue;
            }
            let word = *word_of_term[id].get_or_insert_with(|| {
                let tag = &terms.tags[id];
                index.words.push(ProtoWord {
                    english: normalize_tag_key(tag),
                    japanese: dictionary.japanese_name(tag).map(normalize_tag_key),
                    items: Vec::new(),
                });
                (index.words.len() - 1) as u32
            });
            index.words[word as usize].items.push(at as u32);
            index.visible += 1;
        }
    });
    index.items = files
        .into_iter()
        .map(|file| ProtoItem {
            item_key: file.item_key,
            created_at: file.created_at,
        })
        .collect();
    tx.commit().unwrap();
    let mut popular: Vec<(String, usize)> = word_of_term
        .iter()
        .enumerate()
        .filter_map(|(id, word)| {
            word.map(|w| (terms.tags[id].clone(), index.words[w as usize].items.len()))
        })
        .collect();
    popular.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    index.popular = popular;
    index
}

fn read_one_norm(conn: &Connection, key: &str, terms: &Terms, policy: &Policy) -> Vec<u32> {
    let floor: f64 = conn
        .prepare_cached("SELECT score_floor FROM auto_tag_items WHERE item_key = ?1")
        .unwrap()
        .query_row([key], |row| row.get(0))
        .unwrap();
    let mut entries: Vec<(u32, f64)> = conn
        .prepare_cached(
            "SELECT s.term_id, s.score
             FROM auto_tag_files f JOIN auto_tag_scores s ON s.file_id = f.file_id
             WHERE f.item_key = ?1",
        )
        .unwrap()
        .query_map([key], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    entries.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| terms.tags[a.0 as usize].cmp(&terms.tags[b.0 as usize]))
    });
    let hidden_ids: Vec<u32> = conn
        .prepare_cached("SELECT tag FROM auto_tag_hidden WHERE item_key = ?1")
        .unwrap()
        .query_map([key], |row| row.get::<_, String>(0))
        .unwrap()
        .filter_map(|tag| terms.by_name.get(&tag.unwrap()).copied())
        .collect();
    let mut used = [0usize; 3];
    entries
        .into_iter()
        .filter(|(id, score)| {
            accept(
                terms.categories[*id as usize],
                *score,
                hidden_ids.contains(id),
                terms.user_hidden[*id as usize],
                floor,
                policy,
                &mut used,
            )
        })
        .map(|(id, _)| id)
        .collect()
}

#[test]
#[ignore = "§1.1028 計測用: 正規化案 (整数の行) の索引・読み取りを測り、旧形式と表示を比べる"]
fn tag_store_1028_index_norm() {
    let legacy_path = env_path("MIV_1028_SRC");
    let new_path = env_path("MIV_1028_DB");
    let mut report = new_report("index-norm".into());
    let dictionary = Arc::new(TagDictionary::bundled(0));
    let default_policy = Policy::uniform(0.35, [20, 3, 2]);
    let new_conn = open_plain(&new_path);
    let legacy_conn = open_legacy_readonly(&legacy_path);

    for round in 1..=2 {
        let before = working_set_bytes();
        let index = report.phase("norm_index_build", &format!("round{round}"), || {
            build_index_norm(&new_conn, &default_policy, &dictionary)
        });
        let retained = working_set_bytes().saturating_sub(before);
        let value = serde_json::json!({
            "db": report.db,
            "phase": "norm_index_memory",
            "label": format!("round{round}"),
            "retained_ws_mb": retained / 1_048_576,
            "items": index.items.len(),
            "words": index.words.len(),
            "visible": index.visible,
            "top3": index.popular.iter().take(3).cloned().collect::<Vec<_>>(),
        });
        report.record(value);
    }

    let terms = load_terms(&new_conn, &dictionary);
    let files = load_norm_files(&new_conn);
    let step = (files.len() / 1000).max(1);
    let sample: Vec<&str> = files
        .iter()
        .step_by(step)
        .take(1000)
        .map(|file| file.item_key.as_str())
        .collect();
    report.phase("norm_read_one", "1000 items", || {
        sample
            .iter()
            .map(|key| read_one_norm(&new_conn, key, &terms, &default_policy).len())
            .sum::<usize>()
    });

    // 語の索引で「その語を持つファイル」を引くだけの時間 (表示の判定の前の候補)。
    let mut popular_ids: Vec<(u32, usize)> = Vec::new();
    {
        let mut count = new_conn
            .prepare("SELECT term_id, COUNT(*) FROM auto_tag_scores GROUP BY term_id ORDER BY 2 DESC LIMIT 3")
            .unwrap();
        let mut rows = count.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            popular_ids.push((row.get(0).unwrap(), row.get::<_, i64>(1).unwrap() as usize));
        }
    }
    for (id, _) in &popular_ids {
        let tag = terms.tags[*id as usize].clone();
        report.phase("norm_term_lookup", &tag, || {
            new_conn
                .prepare_cached("SELECT file_id, score FROM auto_tag_scores WHERE term_id = ?1")
                .unwrap()
                .query_map([id], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?))
                })
                .unwrap()
                .count()
        });
    }

    // 表示の同値 (点数は REAL のままなので、旧形式の生の値と一致するはず)。
    let hidden = load_hidden(&new_conn, &terms);
    let legacy_rows = load_legacy(&legacy_conn, &terms);
    let mut norm_rows = Stored {
        keys: Vec::new(),
        floors: Vec::new(),
        entries: Vec::new(),
    };
    for_each_norm_file(&new_conn, &files, &terms, |at, entries| {
        norm_rows.keys.push(files[at].item_key.clone());
        norm_rows.floors.push(files[at].floor);
        norm_rows.entries.push(entries.to_vec());
    });
    assert_eq!(legacy_rows.keys, norm_rows.keys);
    let identity = |score: f64| score;
    for (label, policy) in [
        ("t0.35", default_policy),
        ("t0.50", Policy::uniform(0.5, [20, 3, 2])),
        ("t0.35_caps5-1-1", Policy::uniform(0.35, [5, 1, 1])),
    ] {
        let candidate = visible_lists(&norm_rows, &terms, &hidden, &policy, None);
        let current = visible_lists(&legacy_rows, &terms, &hidden, &policy, Some(&identity));
        let value = serde_json::json!({
            "db": report.db,
            "phase": "equivalence",
            "label": label,
            "vs_current": diff(&current, &candidate, &terms),
        });
        report.record(value);
    }
}

/// The listing's real 400-key read route, not the prototype's read-one loop.
/// Both readers see the same keys/settings and build full AutoItemSummary values.
/// Setup/upgrade and the equality check are outside the timed warm rounds.
#[test]
#[ignore = "1028 bulk performance: MIV_1028_SRC synthetic legacy tags.db only"]
fn tag_store_1028_bulk_read() {
    let source = env_path("MIV_1028_SRC");
    let mut report = new_report("bulk-production-f64-vs-legacy".to_owned());
    let production = report.phase("production_fixture", "copy + product migration", || {
        super::production_copy(&source)
    });
    let legacy_conn = open_legacy_readonly(&source);
    let production_conn = open_plain(&production.path().join("tags.db"));
    let context = super::bench_context();
    let all_keys: Vec<String> = legacy_conn
        .prepare("SELECT item_key FROM auto_tag_items ORDER BY item_key")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let count = env_usize("MIV_1028_BULK_ITEMS", 10_000).max(1);
    let stride = (all_keys.len() / count).max(1);
    let keys: Vec<String> = all_keys
        .iter()
        .step_by(stride)
        .take(count)
        .cloned()
        .collect();
    assert!(!keys.is_empty(), "the synthetic fixture must have items");
    let mut visible = 0usize;
    for batch in keys.chunks(400) {
        let before = legacy_read::read_items_bulk(&legacy_conn, batch, &context).unwrap();
        let after = crate::auto_tags::read_items_bulk(&production_conn, batch, &context).unwrap();
        assert_eq!(
            before, after,
            "full summary equality for each listing batch"
        );
        visible += after.values().map(|item| item.tags.len()).sum::<usize>();
    }
    report.record(serde_json::json!({
        "db": report.db,
        "phase": "bulk_equivalence",
        "items": keys.len(),
        "visible_tags": visible,
        "batch_size": 400,
        "legacy_reader": "frozen v5.16 SQL/materialization/snapshot; perf-only span omitted",
        "new_reader": "production auto_tags::read_items_bulk after production migration",
        "source_unchanged": true,
    }));
    // Alternate ordering after the equality pass has warmed both DBs. These are
    // warm repeated-read timings, not cold disk I/O or application UI latency.
    for round in 0..3 {
        for use_legacy in if round % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        } {
            let phase = if use_legacy {
                "legacy_read_items_bulk_400"
            } else {
                "production_read_items_bulk_400"
            };
            let tags = report.phase(phase, &format!("warm round{}", round + 1), || {
                keys.chunks(400)
                    .map(|batch| {
                        let items = if use_legacy {
                            legacy_read::read_items_bulk(&legacy_conn, batch, &context)
                        } else {
                            crate::auto_tags::read_items_bulk(&production_conn, batch, &context)
                        }
                        .unwrap();
                        items.values().map(|item| item.tags.len()).sum::<usize>()
                    })
                    .sum::<usize>()
            });
            assert_eq!(tags, visible);
        }
    }
}

// Frozen pre-1028 reader from 78c1225bc (v5.16). Keep the SQL, row materialization,
// chunk size and transaction boundary for old/new performance comparisons.
// Only private policy helpers are expressed through public fields, and the
// perf-only ReadSpan is omitted. This module never runs in the application.
mod legacy_read {
    use super::*;
    use crate::auto_tags::{
        AutoItem, AutoItemSummary, AutoTag, AutoTagHidden, AutoTagRatings, AutoTagReadContext,
        AutoTagRecord, read_snapshot,
    };

    fn threshold(context: &AutoTagReadContext, category: AutoTagCategory) -> f64 {
        let thresholds = context.policy.thresholds;
        let value = match category {
            AutoTagCategory::General => thresholds.general,
            AutoTagCategory::Character => thresholds.character,
            AutoTagCategory::Copyright => thresholds.copyright,
        };
        if value.is_finite() {
            value.clamp(AUTO_TAG_SCORE_FLOOR, 0.95)
        } else {
            0.35
        }
    }

    fn cap(context: &AutoTagReadContext, category: AutoTagCategory) -> usize {
        let caps = context.policy.caps;
        match category {
            AutoTagCategory::General => caps.general,
            AutoTagCategory::Character => caps.character,
            AutoTagCategory::Copyright => caps.copyright,
        }
    }

    pub fn read_item(
        conn: &Connection,
        item_key: &str,
        context: &AutoTagReadContext,
    ) -> rusqlite::Result<Option<AutoItem>> {
        if context.policy.ai_visible == Some(false) {
            return Ok(None);
        }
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
        if context.policy.ai_visible == Some(false) || keys.is_empty() {
            return Ok(HashMap::new());
        }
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

    // Unknown categories must survive the score pushdown so their existing read
    // error is preserved, even when hidden or below every display threshold.
    const FILTERED_TAG_JOINS: &str = "LEFT JOIN auto_item_tags t ON t.item_key = i.item_key
       AND (t.score >= ?1 OR t.category NOT IN ('general','character','copyright'))
     LEFT JOIN auto_tag_hidden h ON h.item_key = t.item_key AND h.tag = t.tag";

    fn minimum_threshold(context: &AutoTagReadContext) -> f64 {
        [
            AutoTagCategory::General,
            AutoTagCategory::Character,
            AutoTagCategory::Copyright,
        ]
        .into_iter()
        .map(|category| threshold(context, category))
        .fold(f64::INFINITY, f64::min)
    }

    fn parse_category(category: &str, column: usize) -> rusqlite::Result<AutoTagCategory> {
        AutoTagCategory::parse(category).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                column,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("unknown automatic tag category: {category}"),
                )),
            )
        })
    }

    /// The single visibility/cap boundary shared by full records and the compact
    /// index. Rows arrive in descending score, then ascending English-tag order.
    fn accept_visible_tag(
        tag: &str,
        category: AutoTagCategory,
        score: f64,
        hidden: Option<i64>,
        score_floor: f64,
        context: &AutoTagReadContext,
        used: &mut [usize; 3],
    ) -> bool {
        let floor = score_floor.max(AUTO_TAG_SCORE_FLOOR);
        if hidden.is_some()
            || context.dictionary.is_hidden_by_user(tag)
            || !score.is_finite()
            || score < threshold(context, category).max(floor)
            || used[category.index()] >= cap(context, category)
        {
            return false;
        }
        used[category.index()] += 1;
        true
    }

    /// Query matching and LIMIT follow visibility/caps, never changing cap membership.
    /// Persisted categories remain valid independently of the dictionary.
    fn read_filtered(
        conn: &Connection,
        keys: Option<&[String]>,
        context: &AutoTagReadContext,
    ) -> rusqlite::Result<HashMap<String, AutoItem>> {
        let mut sql = format!(
            "SELECT i.item_key, i.run_id, i.model_id, i.vocab_version, i.score_floor,
                i.mtime, i.size, i.cover_ref, i.rotation, i.created_at,
                i.rating_general, i.rating_sensitive, i.rating_questionable, i.rating_explicit,
                t.tag, t.category, t.score, h.hidden_at
         FROM auto_tag_items i {FILTERED_TAG_JOINS}",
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
        let parameters = std::iter::once(rusqlite::types::Value::Real(minimum_threshold(context)))
            .chain(
                keys.unwrap_or(&[])
                    .iter()
                    .cloned()
                    .map(rusqlite::types::Value::Text),
            );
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
            let category = parse_category(&row.get::<_, String>(15)?, 15)?;
            let score = row.get(16)?;
            if !accept_visible_tag(
                &tag,
                category,
                score,
                row.get(17)?,
                item.record.score_floor,
                context,
                &mut used,
            ) {
                continue;
            }
            item.tags.push(AutoTag {
                tag,
                category,
                score,
            });
        }
        Ok(items)
    }
}
