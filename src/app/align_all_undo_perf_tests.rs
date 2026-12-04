//! §1.974 §6(12). This entire module also compiles on the pre-change master.
//!
//! Copy this file and add `#[cfg(test)] mod align_all_undo_perf_tests;` in app.rs
//! on master, then compare the four output rows from the identical test.
use super::*;
use crate::adjustment::AdjustParams;
use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
use std::time::Instant;

fn params(brightness: f32) -> AdjustParams {
    AdjustParams {
        brightness,
        ..Default::default()
    }
}

fn pages() -> AppTestEnv {
    let mut app = setup_app();
    let root = app.tmp.path().join("align-all-measurement");
    std::fs::create_dir_all(&root).unwrap();
    // These handlers use item identities; neither decoding nor metadata is involved.
    // The sidecar directory exists, but 5000 dummy image files are unnecessary.
    app.items = (0..5_000)
        .map(|idx| GridItem::Image(root.join(format!("p{idx:05}.jpg"))))
        .collect();
    app.current_folder = Some(root);
    app.thumbnails = vec![ThumbnailState::Pending; 5_000];
    app.image_metas = vec![None; 5_000];
    app.visible_indices = (0..5_000).collect();
    app.settings.sidecar_backup_enabled = true;
    app
}

#[test]
#[ignore = "measurement: compare identical 5000-page fixtures on master and this change"]
fn align_all_undo_974_12_cost_5000_pages_50_and_5000_rows() {
    for rows in [50, 5_000] {
        for apply in [false, true] {
            let mut app = pages();
            // Setup is untimed and uses one transaction. Fully projected state lets
            // baseline Undo/Redo perform equivalent useful work on both revisions.
            let mut db =
                rusqlite::Connection::open(crate::adjustment_db::AdjustmentDb::db_path()).unwrap();
            let tx = db.transaction().unwrap();
            let json = serde_json::to_string(&params(5.0)).unwrap();
            for idx in 0..rows {
                tx.execute(
                    "INSERT INTO page_params(page_path, params_json) VALUES (?1, ?2)",
                    rusqlite::params![app.page_path_key(idx).unwrap(), json],
                )
                .unwrap();
                app.adjustment_page_params.insert(idx, params(5.0));
            }
            tx.commit().unwrap();
            let start = Instant::now();
            // Semicolon-free closure bodies preserve either the old () return or
            // the new store-change result. No new API appears in this module.
            if apply {
                app.capture_adjust_full("align measurement".into(), |app| {
                    app.apply_params_to_all_pages(params(20.0))
                });
            } else {
                app.capture_adjust_full("align measurement".into(), |app| {
                    app.clear_all_page_params()
                });
            }
            let operation_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            app.apply_meta_undo();
            let undo_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            app.apply_meta_redo();
            let redo_ms = start.elapsed().as_secs_f64() * 1000.0;
            println!(
                "align_all_undo_974 pages=5000 rows={rows} operation={} operation_ms={operation_ms:.3} undo_ms={undo_ms:.3} redo_ms={redo_ms:.3}",
                if apply { "apply" } else { "clear" }
            );
        }
    }
}
