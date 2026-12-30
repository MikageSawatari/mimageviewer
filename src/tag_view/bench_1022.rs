//! §1.1022: 大量の AI タグでのタグ検索を、アプリを起動せずに測る道具 (ignored test)。
//!
//! Generation preserves the historical row schema via auto_tag_upgrade::legacy::init_schema.
//!   MIV_1022_DIR=<dir> MIV_1022_ITEMS=100000 MIV_1022_TAGS=90 MIV_1022_KEYLEN=100 MIV_1022_FILES=1
//!   cargo nextest run -p mimageviewer --lib --cargo-profile dev-runtime --run-ignored only
//!     --no-capture -E 'test(=tag_view::bench_1022::tag_search_1022_generate)'
//! 計測 (結果は標準出力と MIV_1022_OUT の JSON Lines):
//!   MIV_1022_DIR=<dir> [MIV_1022_OUT=<file>] [MIV_1022_BACKUP=1] [MIV_1022_SKIP_SLOW=1]
//!     ... -E 'test(=tag_view::bench_1022::tag_search_1022_measure)'
//! 索引・常駐 worker の計測 (旧経路を走らせず、同じ DB で比較できる):
//!     ... -E 'test(=tag_view::bench_1022::tag_search_1022_measure_indexed)'
//! メモリはプロセス全体の作業セット。保持量の差には SQLite・allocator の保持も含む。
//!
//! 合成 DB は repo の外に置く。生成は既存の `tags.db` があると止まる。

mod bench_1028;
mod bench_1034;

use super::*;
use crate::auto_tags::{AutoTagIndexCache, AutoTagReadContext, AutoTagReadPolicy, TermMatchKind};
use crate::tag_dictionary::TagDictionary;
use rusqlite::params;
use std::io::Write as _;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

const DICTIONARY_JSON: &[u8] = include_bytes!("../../assets/tagger/ja-dictionary.json");
const SAVE_TAG_SQL: &str =
    "INSERT INTO auto_item_tags(item_key,tag,category,score) VALUES(?1,?2,?3,?4)";
const SAVE_ITEM_SQL: &str = "INSERT OR REPLACE INTO auto_tag_items
        (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
         rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
         VALUES(?1,?2,?3,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)";
/// `auto_tags::read_filtered` の全件版と同じ SQL (SQLite 側だけの時間を分けて測る)。
const READ_FILTERED_SQL: &str =
    "SELECT i.item_key, i.run_id, i.model_id, i.vocab_version, i.score_floor,
                i.mtime, i.size, i.cover_ref, i.rotation, i.created_at,
                i.rating_general, i.rating_sensitive, i.rating_questionable, i.rating_explicit,
                t.tag, t.category, t.score, h.hidden_at
         FROM auto_tag_items i
         LEFT JOIN auto_item_tags t ON t.item_key = i.item_key
         LEFT JOIN auto_tag_hidden h ON h.item_key = t.item_key AND h.tag = t.tag";

const POPULAR_GENERAL: &[&str] = &[
    "1girl",
    "solo",
    "long_hair",
    "looking_at_viewer",
    "smile",
    "blush",
    "short_hair",
    "open_mouth",
    "bangs",
    "blue_eyes",
    "simple_background",
    "shirt",
    "white_background",
    "brown_hair",
    "black_hair",
    "hair_ornament",
    "red_eyes",
    "long_sleeves",
    "holding",
    "dress",
];

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

fn bench_dir() -> PathBuf {
    PathBuf::from(std::env::var("MIV_1022_DIR").expect("MIV_1022_DIR を指定する"))
}

/// Make the current API's input without changing the historical source DB.
/// The caller retains the TempDir until all benchmark readers/workers stop.
fn production_copy(source: &Path) -> tempfile::TempDir {
    let mut wal_name = source.as_os_str().to_os_string();
    wal_name.push("-wal");
    let wal = PathBuf::from(wal_name);
    let wal_size = match std::fs::metadata(&wal) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("cannot inspect the synthetic source WAL: {error}"),
    };
    assert_eq!(
        wal_size, 0,
        "checkpoint the synthetic source before copying it"
    );
    let destination = tempfile::tempdir().unwrap();
    std::fs::copy(source, destination.path().join("tags.db")).unwrap();
    crate::auto_tag_upgrade::upgrade(
        destination.path(),
        None,
        &crate::auto_tag_upgrade::Progress::default(),
    )
    .unwrap();
    destination
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

struct Zipf {
    cdf: Vec<f64>,
}

impl Zipf {
    fn new(n: usize, s: f64) -> Self {
        let mut total = 0.0;
        let mut cdf = Vec::with_capacity(n);
        for rank in 1..=n {
            total += 1.0 / (rank as f64).powf(s);
            cdf.push(total);
        }
        for value in &mut cdf {
            *value /= total;
        }
        Self { cdf }
    }
    fn pick(&self, rng: &mut Rng) -> usize {
        let u = rng.unit();
        self.cdf.partition_point(|&c| c < u).min(self.cdf.len() - 1)
    }
}

/// 同梱辞書の語を、カテゴリごとに「よく出る順」へ並べる (頭は固定、残りは決定的に混ぜる)。
fn vocabulary(rng: &mut Rng) -> [Vec<String>; 3] {
    let value: serde_json::Value = serde_json::from_slice(DICTIONARY_JSON).unwrap();
    let mut general = Vec::new();
    let mut character = Vec::new();
    let mut copyright = Vec::new();
    for (tag, entry) in value["entries"].as_object().unwrap() {
        match entry["cat"].as_str() {
            Some("general") => general.push(tag.clone()),
            Some("character") => character.push(tag.clone()),
            Some("copyright") => copyright.push(tag.clone()),
            _ => {}
        }
    }
    for list in [&mut general, &mut character, &mut copyright] {
        for i in (1..list.len()).rev() {
            let j = rng.below(i + 1);
            list.swap(i, j);
        }
    }
    let mut head: Vec<String> = POPULAR_GENERAL
        .iter()
        .filter(|tag| general.iter().any(|g| g == *tag))
        .map(|tag| tag.to_string())
        .collect();
    general.retain(|tag| !head.contains(tag));
    head.extend(general);
    [head, character, copyright]
}

fn item_path(root: &Path, index: usize, key_len: usize) -> PathBuf {
    let folder = index / 500;
    let base = format!("series_{folder:04}_");
    let file = format!("img_{index:07}.png");
    let fixed = crate::tags_db::item_key_for_path(root).len() + base.len() + file.len() + 2;
    let pad = "x".repeat(key_len.saturating_sub(fixed).max(1));
    root.join(format!("{base}{pad}")).join(file)
}

#[test]
#[ignore = "§1.1022 計測用: MIV_1022_DIR で合成 tags.db を作る"]
fn tag_search_1022_generate() {
    let dir = bench_dir();
    let items = env_usize("MIV_1022_ITEMS", 100_000);
    let tags_per_item = env_usize("MIV_1022_TAGS", 90);
    let key_len = env_usize("MIV_1022_KEYLEN", 100);
    let create_files = env_flag("MIV_1022_FILES");
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("tags.db");
    assert!(!db_path.exists(), "既存の {db_path:?} は上書きしない");
    let started = Instant::now();
    let mut conn = rusqlite::Connection::open(&db_path).unwrap();
    crate::auto_tag_upgrade::legacy::init_schema(&conn).unwrap();
    // Frozen manual-layer schema used by the 2026-12-08 fixture. Do not use
    // current TagsDb initialization, which creates the new terms column.
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = OFF; PRAGMA cache_size = -524288;
         CREATE TABLE item_tags (
            item_key TEXT NOT NULL, tag TEXT NOT NULL, tag_key TEXT NOT NULL,
            applied_at INTEGER NOT NULL, PRIMARY KEY(item_key, tag_key));
         CREATE INDEX idx_item_tags_tagkey ON item_tags(tag_key);
         CREATE TABLE tag_item_state (
            item_key TEXT PRIMARY KEY, decided_at INTEGER NOT NULL, source TEXT NOT NULL);
         CREATE TABLE tag_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE tag_sidecar_sync (
            folder_key TEXT PRIMARY KEY, sidecar_mtime INTEGER NOT NULL);",
    )
    .unwrap();
    let mut rng = Rng(0x1022);
    let [general, character, copyright] = vocabulary(&mut rng);
    let general_zipf = Zipf::new(general.len(), 1.05);
    let character_zipf = Zipf::new(character.len(), 0.9);
    let copyright_zipf = Zipf::new(copyright.len(), 0.9);
    let files_root = dir.join("files");
    let manual_names = ["お気に入り", "資料", "要確認", "long_hair", "旅行"];
    let base_time = 1_764_000_000_i64;
    let mut written_rows = 0usize;
    for chunk_start in (0..items).step_by(2_000) {
        let tx = conn.transaction().unwrap();
        {
            let mut tag_stmt = tx.prepare(SAVE_TAG_SQL).unwrap();
            let mut item_stmt = tx.prepare(SAVE_ITEM_SQL).unwrap();
            let mut hidden_stmt = tx
                .prepare("INSERT INTO auto_tag_hidden(item_key,tag,hidden_at) VALUES(?1,?2,?3)")
                .unwrap();
            let mut manual_stmt = tx
                .prepare(
                    "INSERT INTO item_tags (item_key, tag, tag_key, applied_at)
                     VALUES (?1, ?2, ?3, ?4)",
                )
                .unwrap();
            for index in chunk_start..(chunk_start + 2_000).min(items) {
                let path = item_path(&files_root, index, key_len);
                if create_files {
                    if index % 500 == 0 {
                        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                    }
                    std::fs::File::create(&path).unwrap();
                }
                let key = crate::tags_db::item_key_for_path(&path);
                let n_character = match rng.below(10) {
                    0..=3 => 0,
                    4..=8 => 1,
                    _ => 2,
                };
                let n_copyright = match rng.below(10) {
                    0..=4 => 0,
                    5..=8 => 1,
                    _ => 2,
                };
                let n_general = tags_per_item.saturating_sub(n_character + n_copyright);
                let mut chosen: Vec<(String, &str, f64)> = Vec::with_capacity(tags_per_item);
                let mut seen = std::collections::HashSet::new();
                let mut attempts = 0;
                while chosen.len() < n_general && attempts < n_general * 20 {
                    attempts += 1;
                    let tag = &general[general_zipf.pick(&mut rng)];
                    if seen.insert(tag.as_str()) {
                        let rank = chosen.len() as f64;
                        let jitter = 0.85 + 0.15 * rng.unit();
                        let score = 0.2 + 0.79 * (-rank / 12.0).exp() * jitter;
                        chosen.push((tag.clone(), "general", score));
                    }
                }
                for (count, list, zipf, category) in [
                    (n_character, &character, &character_zipf, "character"),
                    (n_copyright, &copyright, &copyright_zipf, "copyright"),
                ] {
                    for _ in 0..count {
                        let tag = &list[zipf.pick(&mut rng)];
                        if seen.insert(tag.as_str()) {
                            chosen.push((tag.clone(), category, 0.25 + 0.74 * rng.unit()));
                        }
                    }
                }
                for (tag, category, score) in &chosen {
                    tag_stmt
                        .execute(params![key, tag, category, score])
                        .unwrap();
                }
                written_rows += chosen.len();
                let created_at = base_time + (index / 5) as i64;
                item_stmt
                    .execute(params![
                        key,
                        1_i64,
                        crate::ai::auto_tag_job_worker::MODEL_ID,
                        crate::ai::auto_tag_job_worker::SCORE_FLOOR,
                        1_700_000_000_000_i64 + index as i64,
                        (200_000 + index) as i64,
                        Option::<String>::None,
                        0_i64,
                        rng.unit(),
                        rng.unit(),
                        rng.unit(),
                        rng.unit(),
                        created_at
                    ])
                    .unwrap();
                if index % 200 == 7 {
                    hidden_stmt
                        .execute(params![key, chosen[0].0, created_at + 10])
                        .unwrap();
                }
                if index % 33 == 5 {
                    let name = manual_names[index % manual_names.len()];
                    manual_stmt
                        .execute(params![
                            key,
                            name,
                            crate::tags_db::normalize_tag_key(name),
                            created_at + 20
                        ])
                        .unwrap();
                }
            }
        }
        tx.commit().unwrap();
        if chunk_start % 20_000 == 0 {
            println!(
                "[1022] generated {chunk_start}/{items} items ({:.1}s)",
                started.elapsed().as_secs_f64()
            );
        }
    }
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(conn);
    let size = std::fs::metadata(&db_path).unwrap().len();
    println!(
        "[1022] done items={items} rows={written_rows} size_mb={:.1} bytes_per_item={:.0} secs={:.1}",
        size as f64 / 1_048_576.0,
        size as f64 / items as f64,
        started.elapsed().as_secs_f64()
    );
}

/// プロセス全体の作業セットを 10ms ごとに見て、区間の最大を取る。
struct Meter {
    peak: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn working_set_bytes() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) != 0 {
            counters.WorkingSetSize as u64
        } else {
            0
        }
    }
}

fn process_cpu_ms() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    unsafe {
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [creation, exit, kernel, user] = &mut times;
        if GetProcessTimes(GetCurrentProcess(), creation, exit, kernel, user) == 0 {
            return 0.0;
        }
        let as_u64 =
            |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        (as_u64(kernel) + as_u64(user)) as f64 / 10_000.0
    }
}

impl Meter {
    fn start() -> Self {
        let peak = Arc::new(AtomicU64::new(working_set_bytes()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let peak = Arc::clone(&peak);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    peak.fetch_max(working_set_bytes(), Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(10));
                }
            })
        };
        Self {
            peak,
            stop,
            thread: Some(thread),
        }
    }
    fn reset(&self) {
        self.peak.store(working_set_bytes(), Ordering::Relaxed);
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Report {
    meter: Meter,
    out: Option<std::fs::File>,
    db: String,
}

impl Report {
    fn phase<T>(&mut self, phase: &str, label: &str, run: impl FnOnce() -> T) -> T {
        self.meter.reset();
        let before = working_set_bytes();
        let cpu = process_cpu_ms();
        let started = Instant::now();
        let value = run();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let cpu_ms = process_cpu_ms() - cpu;
        let peak = self
            .meter
            .peak
            .load(Ordering::Relaxed)
            .max(working_set_bytes());
        let after = working_set_bytes();
        self.record(serde_json::json!({
            "db": self.db,
            "phase": phase,
            "label": label,
            "ms": (ms * 10.0).round() / 10.0,
            "cpu_ms": cpu_ms.round(),
            "ws_before_mb": before / 1_048_576,
            "ws_peak_mb": peak / 1_048_576,
            "ws_after_mb": after / 1_048_576,
        }));
        value
    }
    fn record(&mut self, value: serde_json::Value) {
        println!("[1022] {value}");
        if let Some(out) = &mut self.out {
            writeln!(out, "{value}").unwrap();
        }
    }
}

fn bench_context() -> AutoTagReadContext {
    AutoTagReadContext::new(
        AutoTagReadPolicy::default(),
        Arc::new(TagDictionary::bundled(0)),
    )
}

/// `select_tag_view_matches_with_context` と同じ要求の並び。
fn term_requests(query: &str) -> Vec<(String, TermMatchKind)> {
    let mut requests = vec![(query.to_owned(), TermMatchKind::Exact)];
    for term in parse_tag_view_query_terms(query) {
        requests.push((term.clone(), TermMatchKind::Exact));
        requests.push((term, TermMatchKind::Prefix));
    }
    requests.push((query.to_owned(), TermMatchKind::Prefix));
    requests
}

/// 取り消しの後、worker の thread が終わる (送信側が落ちる) までを待つ。
fn wait_finished(pending: &TagViewPending, limit: Duration) -> (Duration, bool) {
    let started = Instant::now();
    loop {
        match pending.try_recv() {
            Err(mpsc::TryRecvError::Disconnected) => return (started.elapsed(), false),
            Ok(_) => return (started.elapsed(), true),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if started.elapsed() > limit {
            return (started.elapsed(), false);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

const QUERIES: &[&str] = &[
    "long_hair",
    "長い髪",
    "lon",
    "long_hair smile",
    "zzzz_nohit",
    "お気に入り",
];

#[test]
#[ignore = "§1.1022 計測用: MIV_1022_DIR の合成 tags.db で検索経路を測る"]
fn tag_search_1022_measure() {
    let dir = bench_dir();
    let db_path = dir.join("tags.db");
    assert!(db_path.exists(), "{db_path:?} が無い (先に generate)");
    let out = std::env::var("MIV_1022_OUT").ok().map(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
    });
    let skip_slow = env_flag("MIV_1022_SKIP_SLOW");
    let mut report = Report {
        meter: Meter::start(),
        out,
        db: dir.display().to_string(),
    };
    let size = std::fs::metadata(&db_path).unwrap().len();
    let context = report.phase("dictionary_bundled", "", bench_context);
    let production = report.phase("production_fixture", "copy + product migration", || {
        production_copy(&db_path)
    });
    let legacy_conn =
        rusqlite::Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let dir = production.path().to_path_buf();
    let db_path = dir.join("tags.db");
    let db = report.phase("open_at", "production clone", || {
        crate::tags_db::TagsDb::open_at(&db_path).unwrap()
    });
    let conn = db.connection();
    let stat = |sql: &str| -> i64 { legacy_conn.query_row(sql, [], |row| row.get(0)).unwrap() };
    let plan: Vec<String> = legacy_conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {READ_FILTERED_SQL} ORDER BY i.item_key, t.score DESC, t.tag ASC"
        ))
        .unwrap()
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    report.record(serde_json::json!({
        "db": report.db,
        "phase": "db_stats",
        "size_mb": size / 1_048_576,
        "items": stat("SELECT COUNT(*) FROM auto_tag_items"),
        "tag_rows": stat("SELECT COUNT(*) FROM auto_item_tags"),
        "distinct_tags": stat("SELECT COUNT(DISTINCT tag) FROM auto_item_tags"),
        "hidden_rows": stat("SELECT COUNT(*) FROM auto_tag_hidden"),
        "manual_rows": stat("SELECT COUNT(*) FROM item_tags"),
        "page_size": stat("PRAGMA page_size"),
        "page_count": stat("PRAGMA page_count"),
        "freelist_count": stat("PRAGMA freelist_count"),
        "cache_size": stat("PRAGMA cache_size"),
        "read_filtered_plan": plan,
    }));

    if !env_flag("MIV_1022_SKIP_EARLY") {
        for round in 1..=2 {
            let label = format!("round{round}");
            report.phase("tag_summaries", &label, || db.tag_summaries().len());
            report.phase("sql_read_filtered_rows", &label, || {
                let mut statement = legacy_conn
                    .prepare(&format!(
                        "{READ_FILTERED_SQL} ORDER BY i.item_key, t.score DESC, t.tag ASC"
                    ))
                    .unwrap();
                let mut rows = statement.query([]).unwrap();
                let mut count = 0usize;
                while let Some(row) = rows.next().unwrap() {
                    let _: String = row.get(0).unwrap();
                    let _: Option<String> = row.get(14).unwrap();
                    count += 1;
                }
                count
            });
            // 候補: しきい値未満の行は表示にも上限の消費にも関わらないので JOIN 条件で落とせる。
            report.phase("sql_score_pushdown_rows", &label, || {
                let sql = READ_FILTERED_SQL.replace(
                    "ON t.item_key = i.item_key",
                    "ON t.item_key = i.item_key AND t.score >= 0.35",
                );
                let mut statement = legacy_conn
                    .prepare(&format!(
                        "{sql} ORDER BY i.item_key, t.score DESC, t.tag ASC"
                    ))
                    .unwrap();
                let mut rows = statement.query([]).unwrap();
                let mut count = 0usize;
                while let Some(row) = rows.next().unwrap() {
                    let _: String = row.get(0).unwrap();
                    let _: Option<String> = row.get(14).unwrap();
                    count += 1;
                }
                count
            });
            report.phase(
                "sql_tag_index_candidates",
                &format!("{label} long_hair"),
                || {
                    legacy_conn
                        .query_row(
                            "SELECT COUNT(DISTINCT item_key) FROM auto_item_tags
                 WHERE tag = 'long_hair' AND score >= 0.35",
                            [],
                            |row| row.get::<_, i64>(0),
                        )
                        .unwrap()
                },
            );
            report.phase("sql_distinct_tags_skip_scan", &label, || {
                legacy_conn
                    .prepare(
                        "WITH RECURSIVE t(tag) AS (
                   SELECT MIN(tag) FROM auto_item_tags
                   UNION ALL
                   SELECT (SELECT MIN(tag) FROM auto_item_tags WHERE tag > t.tag)
                   FROM t WHERE t.tag IS NOT NULL)
                 SELECT COUNT(tag) FROM t",
                    )
                    .unwrap()
                    .query_row([], |row| row.get::<_, i64>(0))
                    .unwrap()
            });
            let popular = report.phase("popular_tag_counts", &label, || {
                crate::auto_tags::popular_tag_counts(conn, &context, TAG_VIEW_POPULAR_LIMIT)
                    .unwrap()
            });
            if round == 1 {
                let top: Vec<_> = popular
                    .iter()
                    .take(5)
                    .map(|c| format!("{}={}", c.tag, c.count))
                    .collect();
                report.record(
                    serde_json::json!({"db": report.db, "phase": "popular_top", "top": top}),
                );
            }
        }

        for prefix in ["l", "long_h", "長"] {
            report.phase("tag_counts_prefix_suggest", prefix, || {
                crate::auto_tags::tag_counts(conn, &context, Some(prefix), 200)
                    .unwrap()
                    .len()
            });
        }

        for query in QUERIES {
            let requests = term_requests(query);
            let matched = report.phase("match_terms_with_kinds", query, || {
                crate::auto_tags::match_terms_with_kinds(conn, &requests, &context)
                    .unwrap()
                    .iter()
                    .map(|t| t.items.len())
                    .collect::<Vec<_>>()
            });
            report.record(serde_json::json!({
                "db": report.db, "phase": "match_counts", "label": query, "per_request": matched,
            }));
            for sort in [TagViewSort::PathOrder, TagViewSort::AppliedAtDesc] {
                let label = format!("{query} {sort:?}");
                let rows = report.phase("select_tag_view_matches", &label, || {
                    select_tag_view_matches_with_context(
                        &db,
                        query,
                        sort,
                        TAG_VIEW_RESULT_LIMIT + 1,
                        Some(&context),
                    )
                    .len()
                });
                report.record(serde_json::json!({
                    "db": report.db, "phase": "select_rows", "label": label, "rows": rows,
                }));
            }
        }
    }
    let visibility = crate::file_type_visibility::FileTypeVisibility::default();
    for query in [
        "",
        "l",
        "long_hair",
        "長い髪",
        "長い",
        "long_hair smile",
        "zzzz_nohit",
    ] {
        let cancel = AtomicBool::new(false);
        let entries = report.phase("run_tag_view_search", query, || {
            let result = run_tag_view_search_with_visibility(
                &dir,
                query,
                TagViewKindFilter::All,
                TagViewSort::AppliedAtDesc,
                &visibility,
                &cancel,
                Some(&context),
            )
            .unwrap();
            (result.entries.len(), result.truncated)
        });
        report.record(serde_json::json!({
            "db": report.db, "phase": "run_entries", "label": query,
            "entries": entries.0, "truncated": entries.1,
        }));
    }

    let settings = crate::settings::Settings::default();
    let shared_context = Arc::new(context.clone());
    for delay_ms in [20u64, 300, 1500] {
        let label = format!("cancel_after_{delay_ms}ms");
        let (waited, delivered) = report.phase("cancel_latency", &label, || {
            let pending = spawn_tag_view_search(
                dir.clone(),
                "long_hair".into(),
                TagViewKindFilter::All,
                settings.clone(),
                Some(Arc::clone(&shared_context)),
            );
            std::thread::sleep(Duration::from_millis(delay_ms));
            pending.cancel();
            wait_finished(&pending, Duration::from_secs(600))
        });
        report.record(serde_json::json!({
            "db": report.db, "phase": "cancel_to_stop", "label": label,
            "ms": waited.as_millis() as u64, "delivered": delivered,
        }));
    }

    if !skip_slow {
        // 入力欄に 1 文字ずつ打つ (ui_main の query_changed → execute_tag_view と同じ: 前を取り消して新しく起動)。
        let typed = "long_hair";
        let (last_result_ms, all_stopped_ms, alive_peak) =
            report.phase("typing_burst", "long_hair@150ms", || {
                let mut pendings: Vec<TagViewPending> = Vec::new();
                let mut alive_peak = 0usize;
                let mut done = Vec::new();
                for end in 1..=typed.len() {
                    if let Some(previous) = pendings.last() {
                        previous.cancel();
                    }
                    pendings.push(spawn_tag_view_search(
                        dir.clone(),
                        typed[..end].to_string(),
                        TagViewKindFilter::All,
                        settings.clone(),
                        Some(Arc::clone(&shared_context)),
                    ));
                    done.push(false);
                    std::thread::sleep(Duration::from_millis(150));
                }
                let typed_at = Instant::now();
                let mut last_result = None;
                loop {
                    let mut alive = 0;
                    for (index, pending) in pendings.iter().enumerate() {
                        if done[index] {
                            continue;
                        }
                        match pending.try_recv() {
                            Ok(_) => {
                                done[index] = true;
                                if index + 1 == pendings.len() {
                                    last_result = Some(typed_at.elapsed());
                                }
                            }
                            Err(mpsc::TryRecvError::Disconnected) => done[index] = true,
                            Err(mpsc::TryRecvError::Empty) => alive += 1,
                        }
                    }
                    alive_peak = alive_peak.max(alive);
                    if alive == 0 || typed_at.elapsed() > Duration::from_secs(900) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                (
                    last_result.map(|d| d.as_millis() as u64),
                    typed_at.elapsed().as_millis() as u64,
                    alive_peak,
                )
            });
        report.record(serde_json::json!({
            "db": report.db, "phase": "typing_burst_detail",
            "last_result_after_last_key_ms": last_result_ms,
            "all_workers_stopped_after_last_key_ms": all_stopped_ms,
            "workers_alive_after_last_key": alive_peak,
        }));
    }

    if env_flag("MIV_1022_BACKUP") {
        let target = dir.join("backup-measure.db");
        let _ = std::fs::remove_file(&target);
        report.phase("backup_vacuum_into", "", || db.backup_to(&target).unwrap());
        let _ = std::fs::remove_file(&target);
    }
}

/// 計測が失敗して panic しても、接続を閉じてから呼び出し元へ戻る。
struct BenchService(TagViewSearchOwner);

impl BenchService {
    fn new() -> Self {
        let service = TagViewSearchService::new().expect("検索 service を起動");
        Self(TagViewSearchOwner::for_test(Ok(service)))
    }

    fn submit(
        &mut self,
        dir: &Path,
        query: &str,
        settings: &crate::settings::Settings,
        context: &Arc<AutoTagReadContext>,
    ) -> TagViewPending {
        self.0
            .submit(
                dir.to_owned(),
                query.to_owned(),
                TagViewKindFilter::All,
                settings.clone(),
                Some(Arc::clone(context)),
                Default::default(),
            )
            .expect("計測用要求の submit が成功")
    }
}

impl Drop for BenchService {
    fn drop(&mut self) {
        self.0.shutdown_all();
    }
}

/// 内側の Result も確認する。検索エラーを「結果が届いた」として成功時間に数えない。
fn wait_service_result(pending: &TagViewPending) -> PreparedTagViewResult {
    let started = Instant::now();
    loop {
        match pending.try_recv() {
            Ok(Ok(result)) => return result,
            Ok(Err(error)) => panic!("計測用検索が失敗: {error}"),
            Err(mpsc::TryRecvError::Disconnected) => panic!("現役の計測用要求が切断"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        assert!(
            started.elapsed() < Duration::from_secs(600),
            "検索が終わらない"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn record_retained_memory(report: &mut Report, label: &str, before: u64) {
    let current = working_set_bytes();
    report.record(serde_json::json!({
        "db": report.db,
        "phase": "retained_process_working_set",
        "label": label,
        "ws_before_bytes": before,
        "ws_current_bytes": current,
        "ws_delta_bytes": i128::from(current) - i128::from(before),
        "scope": "process including SQLite and allocator; result rows already dropped",
    }));
}

fn measure_service_cancel(
    report: &mut Report,
    service: &mut BenchService,
    dir: &Path,
    settings: &crate::settings::Settings,
    context: &Arc<AutoTagReadContext>,
    label: &str,
    delay_ms: u64,
) {
    let (waited, outcome) = report.phase("service_cancel_latency", label, || {
        let pending = service.submit(dir, "long_hair", settings, context);
        std::thread::sleep(Duration::from_millis(delay_ms));
        // 小さな DB では取消前に完了するので、それを取消の停止時間と混ぜない。
        match pending.try_recv() {
            Ok(Ok(_)) => return (Duration::ZERO, "completed_before_cancel"),
            Ok(Err(error)) => panic!("取消前の検索が失敗: {error}"),
            Err(mpsc::TryRecvError::Disconnected) => panic!("取消前の要求が切断"),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        pending.cancel();
        let cancelled_at = Instant::now();
        loop {
            match pending.try_recv() {
                Err(mpsc::TryRecvError::Disconnected) => {
                    return (cancelled_at.elapsed(), "cancelled_disconnected");
                }
                // cancel の直前に送信が済んだ場合は、完了との競合として記録する。
                Ok(Ok(_)) => return (cancelled_at.elapsed(), "completed_racing_cancel"),
                Ok(Err(error)) => panic!("取消要求が検索エラーを返した: {error}"),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            assert!(
                cancelled_at.elapsed() < Duration::from_secs(600),
                "取消後に要求が終わらない"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    report.record(serde_json::json!({
        "db": report.db,
        "phase": "service_cancel_to_stop",
        "label": label,
        "cancel_after_ms": delay_ms,
        "ms": waited.as_secs_f64() * 1000.0,
        "outcome": outcome,
        "boundary": "request sender dropped; service remains alive",
    }));
}

fn measure_service_typing(
    report: &mut Report,
    service: &mut BenchService,
    dir: &Path,
    settings: &crate::settings::Settings,
    context: &Arc<AutoTagReadContext>,
    label: &str,
) {
    let (last_result_ms, entries, truncated) = report.phase("service_typing_burst", label, || {
        let typed = "long_hair";
        let mut previous: Option<TagViewPending> = None;
        let mut last_key_at = Instant::now();
        for end in 1..=typed.len() {
            if let Some(pending) = previous.take() {
                pending.cancel();
            }
            // 最後の送信の直前を起点にする (最終文字後の 150ms は加えない)。
            last_key_at = Instant::now();
            previous = Some(service.submit(dir, &typed[..end], settings, context));
            if end < typed.len() {
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        let result = wait_service_result(previous.as_ref().unwrap());
        assert_eq!(result.query, typed);
        (
            last_key_at.elapsed().as_secs_f64() * 1000.0,
            result.rows.items.len(),
            result.truncated,
        )
    });
    report.record(serde_json::json!({
        "db": report.db,
        "phase": "service_typing_burst_detail",
        "label": label,
        "last_result_after_last_key_ms": last_result_ms,
        "entries": entries,
        "truncated": truncated,
        "interval_ms": 150,
    }));
}

#[test]
#[ignore = "§1.1022 計測用: 合成 tags.db の索引・常駐 worker をアプリ起動なしで測る"]
fn tag_search_1022_measure_indexed() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let dir = bench_dir();
    let db_path = dir.join("tags.db");
    assert!(db_path.exists(), "{db_path:?} が無い (先に generate)");
    let out = std::env::var("MIV_1022_OUT").ok().map(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
    });
    let mut report = Report {
        meter: Meter::start(),
        out,
        db: dir.display().to_string(),
    };
    let production = report.phase("production_fixture", "copy + product migration", || {
        production_copy(&db_path)
    });
    let dir = production.path().to_path_buf();
    let db_path = dir.join("tags.db");
    let context = report.phase("dictionary_bundled", "indexed", bench_context);
    let settings = crate::settings::Settings {
        tag_view_sort: TagViewSort::AppliedAtDesc,
        ..Default::default()
    };

    // 単体索引と service の保持を同時に測らない。cold は索引未構築を指し、OS cache ではない。
    {
        let db = crate::tags_db::TagsDb::open_at(&db_path).unwrap();
        let mut cache = AutoTagIndexCache::default();
        let before = working_set_bytes();
        report.phase("auto_tag_index_build", "cold_cache", || {
            let tx = db.connection().unchecked_transaction().unwrap();
            cache.get_or_build(&tx, &context, || false).unwrap();
            tx.commit().unwrap();
        });
        record_retained_memory(&mut report, "index_after_build", before);
        {
            let tx = db.connection().unchecked_transaction().unwrap();
            let index = cache.get_or_build(&tx, &context, || false).unwrap();
            report.phase("indexed_popular_tag_counts", "warm", || {
                index.popular_tag_counts(TAG_VIEW_POPULAR_LIMIT)
            });
            for query in QUERIES {
                let requests = term_requests(query);
                let counts = report.phase("indexed_match_terms_with_kinds", query, || {
                    index
                        .match_terms_with_kinds(&requests, || false)
                        .unwrap()
                        .iter()
                        .map(|term| term.items.len())
                        .collect::<Vec<_>>()
                });
                report.record(serde_json::json!({
                    "db": report.db,
                    "phase": "indexed_match_counts",
                    "label": query,
                    "per_request": counts,
                }));
            }
            tx.commit().unwrap();
        }
        for query in std::iter::once("").chain(QUERIES.iter().copied()) {
            let (entries, truncated) = report.phase("run_tag_view_search_indexed", query, || {
                let result = run_tag_view_search_indexed(
                    &db,
                    &mut cache,
                    query,
                    TagViewKindFilter::All,
                    &settings,
                    &|| false,
                    &|| false,
                    Some(&context),
                )
                .unwrap();
                (result.entries.len(), result.truncated)
            });
            report.record(serde_json::json!({
                "db": report.db,
                "phase": "indexed_run_entries",
                "label": query,
                "entries": entries,
                "truncated": truncated,
                "includes": "snapshot validation, matching, manual layer, classification",
            }));
        }
        record_retained_memory(&mut report, "index_after_warm_runs", before);
    }

    let context = Arc::new(context);
    {
        let before = working_set_bytes();
        let mut service = BenchService::new();
        for label in [
            "cold_first_open",
            "warm_research",
            "close_reopen_equivalent",
        ] {
            let (entries, truncated) = report.phase("service_search", label, || {
                let pending = service.submit(&dir, "long_hair", &settings, &context);
                let result = wait_service_result(&pending);
                (result.rows.items.len(), result.truncated)
                // pending と結果をここで drop。閉じても App 所有 service は生存する。
            });
            report.record(serde_json::json!({
                "db": report.db,
                "phase": "service_entries",
                "label": label,
                "entries": entries,
                "truncated": truncated,
                "includes": "classification, sidecar discovery, prepared rows",
            }));
            record_retained_memory(&mut report, label, before);
        }
        for delay_ms in [20, 300, 1500] {
            measure_service_cancel(
                &mut report,
                &mut service,
                &dir,
                &settings,
                &context,
                &format!("warm_cancel_after_{delay_ms}ms"),
                delay_ms,
            );
        }
        measure_service_typing(
            &mut report,
            &mut service,
            &dir,
            &settings,
            &context,
            "warm_long_hair@150ms",
        );
    }
    {
        let mut service = BenchService::new();
        measure_service_cancel(
            &mut report,
            &mut service,
            &dir,
            &settings,
            &context,
            "cold_cancel_after_20ms_build_continues",
            20,
        );
    }
    {
        let before = working_set_bytes();
        let mut service = BenchService::new();
        measure_service_typing(
            &mut report,
            &mut service,
            &dir,
            &settings,
            &context,
            "cold_long_hair@150ms",
        );
        record_retained_memory(&mut report, "cold_typing_service_retained", before);
    }
}
