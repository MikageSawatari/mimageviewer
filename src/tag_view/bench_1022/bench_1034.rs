//! §1.1034 A: measure the same product APIs before and after the index change.
//!
//! MIV_1034_DB=<checkpointed, new-format tags.db copy>
//! MIV_1034_OUT=<JSONL file, appended> MIV_1034_LABEL=before|after
//! MIV_1034_SCAN_FIRST=ordered|unordered|build (default: ordered)
//! MIV_1034_PERF=<optional dedicated perf JSONL path, separate from DB and OUT>
//! cargo nextest run -p mimageviewer --lib --cargo-profile dev-runtime
//!   --run-ignored only --no-capture
//!   -E 'test(=tag_view::bench_1022::bench_1034::tag_index_1034_build)'
//!
//! Three runs in one process; fresh connections/index/cache each run.
//! Each run: terms_load, the two scan4 phases (SCAN_FIRST first), scan15_decode, then
//! popular_tag_counts, visible_index_build, get_or_build_first/reused.
//! With SCAN_FIRST=build, visible_index_build runs first, before terms_load;
//! the rest follows ordered mode, without another visible_index_build that run.
//! Cold filesystem-cache conditions are prepared externally; no cache flushing.
//! For a cold build, prepare a fresh fixture externally and use SCAN_FIRST=build.
//! PERF enables product instrumentation only when explicitly set. After all runs,
//! the writer is drained and build events are paired in call order with direct
//! builds and get_or_build_first; a count mismatch fails the test. Their terms_ms,
//! hidden_ms, step_ms and ms are appended to OUT as *_breakdown phases.
//! Perf instrumentation reads the clock for every row: use PERF runs only for
//! breakdowns, never for before/after wall-clock comparisons. Without PERF,
//! instrumentation stays disabled and no breakdown rows are appended.
//! Connection open, dictionary parse, statistics and JSON output are not timed.
//! Timings include BEGIN/API/COMMIT, with a separate transaction for each API.
//! The two cache calls share one connection/cache, across the transaction end.
//! No migration, schema initialization, application startup or profile access.
//! Immutable readers ignore WAL: use a closed, checkpointed fixture/copy.
//! Working sets include SQLite/allocator retention; sampled peaks (10 ms) may
//! miss brief spikes. Process peak counters are lifetime high-water marks.
//! The scan has no index: estimated_heap_bytes is null; counts come from its
//! full popularity result and an untimed COUNT(*) (including zero-tag items).
//! SQL-only phases have null index statistics. rows counts vocabulary rows for
//! terms_load, item rows for scans; terms_bytes/elements count BLOB bytes/entries
//! (zero for terms_load, which has no BLOBs; null for product API phases).
//! Four-column scans infer elements from the new format's 12 bytes per entry;
//! scan15_decode counts decoded entries. Query plans are recorded on run 1,
//! outside timing, for each SQL scan.

use super::{Meter, process_cpu_ms, working_set_bytes};
use crate::auto_tags::{
    self, AutoTagIndexCache, AutoTagReadContext, AutoTagReadPolicy, VisibleAutoTagIndex,
};
use crate::settings::Settings;
use crate::tag_dictionary::TagDictionary;
use rusqlite::{Connection, OpenFlags};
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

const SCAN4_ORDERED: &str =
    "SELECT item_key,score_floor,created_at,terms FROM auto_tag_items ORDER BY item_key";
const SCAN4_UNORDERED: &str = "SELECT item_key,score_floor,created_at,terms FROM auto_tag_items";
const SCAN15_DECODE: &str =
    "SELECT item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,created_at,
            rating_general,rating_sensitive,rating_questionable,rating_explicit,terms
     FROM auto_tag_items ORDER BY item_key";

#[derive(Default)]
struct ScanStats {
    rows: usize,
    terms_bytes: usize,
    elements: usize,
}

impl ScanStats {
    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "items": null,
            "visible_terms": null,
            "words": null,
            "estimated_heap_bytes": null,
            "rows": self.rows,
            "terms_bytes": self.terms_bytes,
            "elements": self.elements,
        })
    }
}

fn scan4(conn: &Connection, sql: &str) -> rusqlite::Result<ScanStats> {
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut stats = ScanStats::default();
    while let Some(row) = rows.next()? {
        let metadata = (
            row.get::<_, String>(0)?,
            row.get::<_, f64>(1)?,
            row.get::<_, i64>(2)?,
        );
        let terms = row.get_ref(3)?.as_blob()?;
        stats.rows += 1;
        stats.terms_bytes += terms.len();
        stats.elements += terms.len() / 12;
        std::hint::black_box(metadata);
    }
    Ok(stats)
}

fn scan15_decode(conn: &Connection) -> rusqlite::Result<ScanStats> {
    let mut statement = conn.prepare(SCAN15_DECODE)?;
    let mut rows = statement.query([])?;
    let mut stats = ScanStats::default();
    while let Some(row) = rows.next()? {
        // Match visit_filtered's column types and owned metadata allocations.
        let item_key: String = row.get(0)?;
        let record = auto_tags::AutoTagRecord {
            run_id: row.get(1)?,
            model_id: row.get(2)?,
            vocab_version: row.get(3)?,
            score_floor: row.get(4)?,
            mtime: row.get(5)?,
            size: row.get(6)?,
            cover_ref: row.get(7)?,
            rotation: row.get(8)?,
            created_at: row.get(9)?,
        };
        let ratings = auto_tags::AutoTagRatings {
            general: row.get(10)?,
            sensitive: row.get(11)?,
            questionable: row.get(12)?,
            explicit: row.get(13)?,
        };
        let terms: Vec<u8> = row.get(14)?;
        let entries = crate::auto_tag_store::decode(&terms)?;
        stats.rows += 1;
        stats.terms_bytes += terms.len();
        stats.elements += entries.len();
        std::hint::black_box((item_key, record, ratings, terms, entries));
    }
    Ok(stats)
}

fn query_plan(conn: &Connection, sql: &str) -> Vec<String> {
    conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap()
        .query_map([], |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")))
}

fn open_readonly(uri: &url::Url) -> Connection {
    let conn = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .expect("open the immutable new-format fixture read-only");
    // Fail on an old schema; never initialize or upgrade the supplied file.
    conn.prepare("SELECT terms FROM auto_tag_items LIMIT 0")
        .unwrap();
    conn.prepare("SELECT term_id, tag, category FROM auto_tag_terms LIMIT 0")
        .unwrap();
    conn
}

fn checked_output_path(path: &Path, db: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap();
    let resolved = if absolute.exists() {
        absolute.canonicalize().unwrap()
    } else {
        absolute
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .join(absolute.file_name().expect("MIV_1034_OUT must be a file"))
    };
    for suffix in ["", "-wal", "-shm"] {
        let mut protected = db.as_os_str().to_owned();
        protected.push(suffix);
        let protected = PathBuf::from(protected);
        let protected = if protected.exists() {
            protected.canonicalize().unwrap()
        } else {
            protected
        };
        assert!(
            !resolved
                .to_string_lossy()
                .eq_ignore_ascii_case(&protected.to_string_lossy()),
            "MIV_1034_OUT must not be the source DB or its WAL/SHM"
        );
    }
    resolved
}

fn open_output(path: &Path, db: &Path) -> File {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(checked_output_path(path, db))
        .unwrap()
}

fn process_peak_working_set_bytes() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        assert_ne!(
            GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb),
            0,
            "GetProcessMemoryInfo failed"
        );
        counters.PeakWorkingSetSize as u64
    }
}

struct Measurement {
    started: Instant,
    cpu_before_ms: f64,
    ws_before_bytes: u64,
    process_peak_before_bytes: u64,
}

impl Measurement {
    fn start(meter: &Meter) -> Self {
        meter.reset();
        let ws_before_bytes = working_set_bytes();
        let process_peak_before_bytes = process_peak_working_set_bytes();
        let cpu_before_ms = process_cpu_ms();
        Self {
            started: Instant::now(),
            cpu_before_ms,
            ws_before_bytes,
            process_peak_before_bytes,
        }
    }

    fn finish(self, meter: &Meter) -> serde_json::Value {
        let ms = self.started.elapsed().as_secs_f64() * 1000.0;
        let cpu_ms = process_cpu_ms() - self.cpu_before_ms;
        let ws_after_bytes = working_set_bytes();
        let ws_peak_bytes = meter
            .peak
            .load(Ordering::Relaxed)
            .max(self.ws_before_bytes)
            .max(ws_after_bytes);
        serde_json::json!({
            "ms": ms,
            "cpu_ms": cpu_ms,
            "ws_before_bytes": self.ws_before_bytes,
            "ws_after_bytes": ws_after_bytes,
            "ws_delta_bytes": i128::from(ws_after_bytes) - i128::from(self.ws_before_bytes),
            "ws_peak_bytes": ws_peak_bytes,
            "process_peak_before_bytes": self.process_peak_before_bytes,
            "process_peak_after_bytes": process_peak_working_set_bytes(),
        })
    }
}

fn index_stats(index: &VisibleAutoTagIndex) -> serde_json::Value {
    let (items, visible_terms, words) = index.benchmark_counts();
    serde_json::json!({
        "items": items,
        "visible_terms": visible_terms,
        "words": words,
        "estimated_heap_bytes": index.estimated_heap_bytes(),
    })
}

fn measure_index_build(
    uri: &url::Url,
    context: &AutoTagReadContext,
    meter: &Meter,
) -> (serde_json::Value, serde_json::Value) {
    let mut conn = open_readonly(uri);
    let measurement = Measurement::start(meter);
    let tx = conn.transaction().unwrap();
    let index = VisibleAutoTagIndex::build(&tx, context, || false).unwrap();
    tx.commit().unwrap();
    let measurement = measurement.finish(meter);
    (measurement, index_stats(&index))
}

fn append_build_breakdowns(
    out: &mut File,
    label: &str,
    scan_first: &str,
    perf_path: &Path,
    builds: &[(&str, usize)],
) {
    assert!(crate::log_writer::shutdown_until(
        Instant::now() + std::time::Duration::from_secs(5)
    ));
    let contents = std::fs::read_to_string(perf_path).unwrap();
    let events: Vec<serde_json::Value> = contents
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| event["cat"] == "auto_tags" && event["kind"] == "visible_index_build")
        .collect();
    assert_eq!(
        events.len(),
        builds.len(),
        "visible_index_build event count must match all measured build calls"
    );
    for (event, &(phase, run)) in events.iter().zip(builds) {
        let mut breakdown = serde_json::Map::new();
        for key in ["terms_ms", "hidden_ms", "step_ms", "ms"] {
            let value = event
                .get(key)
                .unwrap_or_else(|| panic!("missing {key} in {event}"));
            assert!(
                value.as_f64().is_some_and(|ms| ms.is_finite() && ms >= 0.0),
                "invalid {key} in {event}"
            );
            breakdown.insert(key.into(), value.clone());
        }
        record(
            out,
            label,
            scan_first,
            &format!("{phase}_breakdown"),
            run,
            breakdown.into(),
            &serde_json::json!({}),
        );
    }
}

fn record(
    out: &mut File,
    label: &str,
    scan_first: &str,
    phase: &str,
    run: usize,
    mut measurement: serde_json::Value,
    stats: &serde_json::Value,
) {
    let fields = measurement.as_object_mut().unwrap();
    fields.insert("label".into(), label.into());
    fields.insert("scan_first".into(), scan_first.into());
    fields.insert("phase".into(), phase.into());
    fields.insert("run".into(), run.into());
    for key in ["rows", "terms_bytes", "elements"] {
        fields.insert(key.into(), serde_json::Value::Null);
    }
    fields.extend(stats.as_object().unwrap().clone());
    println!("[1034] {measurement}");
    writeln!(out, "{measurement}").unwrap();
    out.flush().unwrap();
}

#[test]
#[ignore = "§1.1034 benchmark: set MIV_1034_DB, MIV_1034_OUT, MIV_1034_LABEL"]
fn tag_index_1034_build() {
    let db = env_path("MIV_1034_DB").canonicalize().unwrap();
    assert!(db.is_file(), "MIV_1034_DB must be a tags.db file");
    let mut uri = url::Url::from_file_path(&db).expect("fixture must have a file URI");
    uri.set_query(Some("mode=ro&immutable=1"));
    let label = std::env::var("MIV_1034_LABEL").expect("set MIV_1034_LABEL");
    assert!(!label.is_empty(), "MIV_1034_LABEL must not be empty");
    let scan_first = std::env::var("MIV_1034_SCAN_FIRST").unwrap_or_else(|_| "ordered".into());
    let mut scans = [
        ("scan4_ordered", SCAN4_ORDERED),
        ("scan4_unordered", SCAN4_UNORDERED),
        ("scan15_decode", SCAN15_DECODE),
    ];
    match scan_first.as_str() {
        "ordered" | "build" => {}
        "unordered" => scans.swap(0, 1),
        other => panic!("MIV_1034_SCAN_FIRST={other}; expected ordered, unordered or build"),
    }
    let out_path = checked_output_path(&env_path("MIV_1034_OUT"), &db);
    let perf_path = std::env::var_os("MIV_1034_PERF")
        .map(|path| checked_output_path(&PathBuf::from(path), &db));
    if let Some(path) = &perf_path {
        assert!(
            !path
                .to_string_lossy()
                .eq_ignore_ascii_case(&out_path.to_string_lossy()),
            "MIV_1034_PERF must be separate from MIV_1034_OUT"
        );
        crate::perf::init_with_path(true, None, Some(path.clone()));
        assert!(
            crate::perf::is_enabled(),
            "MIV_1034_PERF could not be enabled"
        );
    }
    let mut out = open_output(&out_path, &db);
    let mut builds = Vec::new();

    for run in 1..=3 {
        let policy = AutoTagReadPolicy::from_settings(&Settings::default());
        let dictionary = Arc::new(TagDictionary::bundled(policy.settings_version));
        let context = AutoTagReadContext::new(policy, dictionary);
        let meter = Meter::start();

        if scan_first == "build" {
            if perf_path.is_some() {
                builds.push(("visible_index_build", run));
            }
            let (measurement, stats) = measure_index_build(&uri, &context, &meter);
            record(
                &mut out,
                &label,
                &scan_first,
                "visible_index_build",
                run,
                measurement,
                &stats,
            );
        }

        {
            let mut conn = open_readonly(&uri);
            let measurement = Measurement::start(&meter);
            let tx = conn.transaction().unwrap();
            let terms = crate::auto_tag_store::load_terms(&tx, "main").unwrap();
            tx.commit().unwrap();
            let measurement = measurement.finish(&meter);
            let stats = ScanStats {
                rows: terms.len(),
                ..ScanStats::default()
            };
            record(
                &mut out,
                &label,
                &scan_first,
                "terms_load",
                run,
                measurement,
                &stats.json(),
            );
        }

        for (phase, sql) in scans {
            let mut conn = open_readonly(&uri);
            let measurement = Measurement::start(&meter);
            let tx = conn.transaction().unwrap();
            let stats = if phase == "scan15_decode" {
                scan15_decode(&tx)
            } else {
                scan4(&tx, sql)
            }
            .unwrap();
            tx.commit().unwrap();
            let measurement = measurement.finish(&meter);
            let mut stats = stats.json();
            if run == 1 {
                stats["query_plan"] = serde_json::json!(query_plan(&conn, sql));
            }
            record(
                &mut out,
                &label,
                &scan_first,
                phase,
                run,
                measurement,
                &stats,
            );
        }

        {
            let mut conn = open_readonly(&uri);
            let items: usize = conn
                .query_row("SELECT COUNT(*) FROM auto_tag_items", [], |row| row.get(0))
                .unwrap();
            let measurement = Measurement::start(&meter);
            let tx = conn.transaction().unwrap();
            let counts = auto_tags::popular_tag_counts(&tx, &context, usize::MAX).unwrap();
            tx.commit().unwrap();
            let measurement = measurement.finish(&meter);
            let stats = serde_json::json!({
                "items": items,
                "visible_terms": counts.iter().map(|count| count.count).sum::<usize>(),
                "words": counts.len(),
                "estimated_heap_bytes": null,
            });
            record(
                &mut out,
                &label,
                &scan_first,
                "popular_tag_counts",
                run,
                measurement,
                &stats,
            );
        }

        if scan_first != "build" {
            if perf_path.is_some() {
                builds.push(("visible_index_build", run));
            }
            let (measurement, stats) = measure_index_build(&uri, &context, &meter);
            record(
                &mut out,
                &label,
                &scan_first,
                "visible_index_build",
                run,
                measurement,
                &stats,
            );
        }

        {
            let mut conn = open_readonly(&uri);
            let mut cache = AutoTagIndexCache::default();
            for phase in ["get_or_build_first", "get_or_build_reused"] {
                if perf_path.is_some() && phase == "get_or_build_first" {
                    builds.push((phase, run));
                }
                let measurement = Measurement::start(&meter);
                let tx = conn.transaction().unwrap();
                let index = cache.get_or_build(&tx, &context, || false).unwrap();
                tx.commit().unwrap();
                let measurement = measurement.finish(&meter);
                record(
                    &mut out,
                    &label,
                    &scan_first,
                    phase,
                    run,
                    measurement,
                    &index_stats(index),
                );
            }
        }
    }
    if let Some(path) = &perf_path {
        append_build_breakdowns(&mut out, &label, &scan_first, path, &builds);
    }
}
