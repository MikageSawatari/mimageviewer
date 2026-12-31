//! §1.1330 stage A: unreadable saved edits must never become empty working data.
//! These assertions describe the fix; the corresponding product changes are separate.

use super::tests::phase_c_support::{AppTestEnv, setup_app};
use super::*;
use crate::comic_db::{ComicDb, DOC_VERSION};
use crate::conceal_db::ConcealDb;
use crate::mask_db::{MaskDb, Shape, ShapeOp, compress_mask, shapes_to_json};

pub(super) fn fixture(ctx: &egui::Context) -> AppTestEnv {
    let mut env = setup_app();
    let folder = env.tmp.path().join("unreadable-edit-1330");
    std::fs::create_dir_all(&folder).unwrap();
    for idx in 0..2 {
        let path = folder.join(format!("{idx}.png"));
        image::RgbaImage::from_pixel(4, 6, image::Rgba([80, 90, 100, 255]))
            .save(&path)
            .unwrap();
        env.items.push(GridItem::Image(path));
        env.thumbnails.push(ThumbnailState::Pending);
        let pixels = Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::WHITE));
        env.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex: ctx.load_texture(
                    format!("unreadable-edit-{idx}"),
                    pixels.clone(),
                    Default::default(),
                ),
                pixels,
                source_dims: Some([4, 6]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
    }
    env.image_metas = vec![None; 2];
    env.visible_indices = vec![0, 1];
    env.current_folder = Some(folder);
    env.fullscreen_idx = Some(0);
    env.spread_mode = crate::settings::SpreadMode::Single;
    // Explicit paths as well as setup_app's scoped data-dir override keep every DB disposable.
    env.comic_db = Some(ComicDb::open_at(&env.tmp.path().join("comic.db")).unwrap());
    env.mask_db = Some(MaskDb::open_at(&env.tmp.path().join("mask.db")).unwrap());
    env.conceal_db = Some(ConcealDb::open_at(&env.tmp.path().join("conceal.db")).unwrap());
    env
}

pub(super) fn objects() -> Vec<comic_core::AnnotationObject> {
    vec![comic_core::AnnotationObject::new_text(
        1,
        (1.0, 2.0),
        comic_core::TextBlock {
            text: "saved annotation 1330".into(),
            ..Default::default()
        },
    )]
}

pub(super) fn shapes() -> Vec<Shape> {
    vec![Shape::Rect {
        op: ShapeOp::Add,
        center: (2.0, 3.0),
        half_w: 1.0,
        half_h: 1.0,
        rotation_rad: 0.0,
    }]
}

fn assert_text_rejected(version: u32, json: &str, display_first: bool) {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set_raw(&key, version, json)
        .unwrap();
    let before = env.comic_db.as_ref().unwrap().get_raw(&key).unwrap();
    if display_first {
        env.ensure_comic_doc_loaded(&key);
    }
    env.enter_text_mode(0);
    let opened = env.text_mode;
    env.reset_text_mode();
    assert_eq!(
        env.comic_db.as_ref().unwrap().get_raw(&key),
        Some(before),
        "opening/closing must preserve the original row"
    );
    assert!(!opened, "unreadable annotations must reject entry");
    assert!(!env.text_mode);
}

#[test]
fn unreadable_edit_record_1330_text_corrupt_json() {
    assert_text_rejected(DOC_VERSION, "{ broken annotation JSON", false);
}

#[test]
fn unreadable_edit_record_1330_text_unsupported_version() {
    // Valid nonempty JSON isolates version validation from JSON decoding and empty-row deletion.
    assert_text_rejected(
        DOC_VERSION + 1,
        &serde_json::to_string(&objects()).unwrap(),
        false,
    );
}

#[test]
fn unreadable_edit_record_1330_text_display_cache_does_not_authorize_editing() {
    assert_text_rejected(DOC_VERSION, "{ broken annotation JSON", true);
}

#[test]
fn unreadable_edit_record_1330_text_spread_switch_preserves_current_target() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let current = env.page_path_key(0).unwrap();
    let target = env.page_path_key(1).unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&current, &objects())
        .unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set_raw(&target, DOC_VERSION, "{ broken target")
        .unwrap();
    let before = env.comic_db.as_ref().unwrap().get_raw(&target).unwrap();
    env.enter_text_mode(0);
    assert!(env.text_mode, "the readable current page must enter first");
    env.text_spread_ctx = Some(PageEditSpreadPivot {
        saved_mode: crate::settings::SpreadMode::Rtl,
        pair: (0, 1),
        navigation_anchor_idx: 0,
    });
    let current_objects = env.comic_docs[&current].clone();
    env.switch_text_target_in_spread(1);
    assert_eq!(
        env.comic_db.as_ref().unwrap().get_raw(&target),
        Some(before)
    );
    assert_eq!(
        env.fullscreen_idx,
        Some(0),
        "failed entry must not move the current page"
    );
    assert!(env.text_mode);
    assert_eq!(env.comic_docs[&current], current_objects);
    let pivot = env
        .text_spread_ctx
        .as_ref()
        .expect("keep spread return context");
    assert_eq!(pivot.pair, (0, 1));
    assert_eq!(pivot.saved_mode, crate::settings::SpreadMode::Rtl);
    assert_eq!(env.spread_mode, crate::settings::SpreadMode::Single);
}

#[test]
fn unreadable_edit_record_1330_text_missing_working_key_does_not_delete_row() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&key, &objects())
        .unwrap();
    let before = env.comic_db.as_ref().unwrap().get_raw(&key).unwrap();
    env.enter_text_mode(0);
    assert!(env.text_mode);
    env.comic_docs.clear();
    env.commit_text_page();
    assert_eq!(env.comic_db.as_ref().unwrap().get_raw(&key), Some(before));
}

// Read raw SQL columns because ConcealRawEntry's fields are private to conceal_db,
// and MaskDb has no get_raw. Compare bytes, dimensions and JSON without decoding.
pub(super) type MaskRow = (Vec<u8>, i64, i64, Option<String>);

pub(super) fn mask_row(env: &AppTestEnv, conceal: bool, key: &str) -> Option<MaskRow> {
    use rusqlite::OptionalExtension as _;
    let (file, query) = if conceal {
        (
            "conceal.db",
            "SELECT bitmap_data, bitmap_w, bitmap_h, shapes FROM conceal_entries WHERE page_path = ?1",
        )
    } else {
        (
            "mask.db",
            "SELECT mask_data, width, height, vectors FROM masks WHERE path = ?1",
        )
    };
    let conn = rusqlite::Connection::open(env.tmp.path().join(file)).unwrap();
    conn.query_row(query, [key], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .optional()
    .unwrap()
}

fn seed_bad_mask(env: &AppTestEnv, conceal: bool, corrupt_shapes: bool) -> String {
    let key = env.page_path_key(0).unwrap();
    let blob = if corrupt_shapes {
        compress_mask(&[false; 24])
    } else {
        vec![0xff, 0xff, 0xff]
    };
    let json = if corrupt_shapes {
        "{ broken shapes"
    } else {
        "[]"
    };
    if conceal {
        env.conceal_db
            .as_ref()
            .unwrap()
            .set_raw(&key, &blob, Some(json), 4, 6)
            .unwrap();
    } else {
        env.mask_db
            .as_ref()
            .unwrap()
            .set_raw(&key, &blob, Some(json), 4, 6)
            .unwrap();
    }
    key
}

fn assert_erase_rejected(corrupt_shapes: bool) {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = seed_bad_mask(&env, false, corrupt_shapes);
    let before = mask_row(&env, false, &key).unwrap();
    env.enter_erase_mode(0);
    assert_eq!(mask_row(&env, false, &key), Some(before));
    assert!(!env.erase_mode, "unreadable saved mask must reject entry");
}

#[test]
fn unreadable_edit_record_1330_erase_corrupt_blob() {
    assert_erase_rejected(false);
}

#[test]
fn unreadable_edit_record_1330_erase_corrupt_shapes_json() {
    assert_erase_rejected(true);
}

// Execute the real worker synchronously, then deliver its result through the real
// pending/poll route. No timing dependency, UI loop or background worker is needed.
pub(super) fn materialize_conceal_and_poll(env: &mut AppTestEnv, ctx: &egui::Context) -> bool {
    let request = EditMaterializeRequest {
        items_generation: env.items_generation,
        input_seq: env.input_seq,
        kind: EditMaterializeKind::Conceal {
            key: env.current_edit_result_key(0),
            purpose: ConcealMaterializePurpose::EnterMode {
                requested_fs_idx: 0,
            },
        },
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let source = env
        .current_raw_source_pixels(0)
        .expect("fixture has original pixels");
    let result = run_conceal_materialize(
        request,
        source,
        "fs",
        ConcealMaterializeMask::Database {
            path: env.tmp.path().join("conceal.db"),
            page_key: env.page_path_key(0).unwrap(),
        },
        None,
        cancel.clone(),
    );
    let returned_enter = matches!(
        &result,
        EditMaterializeResult::Ready {
            payload: EditMaterializePayload::ConcealEnter { .. },
            ..
        }
    );
    let (tx, rx) = mpsc::channel();
    env.local_adjust_pending.insert(
        0,
        LocalAdjustRenderPending {
            request,
            cancel,
            rx,
            ready: None,
        },
    );
    tx.send(result)
        .unwrap_or_else(|_| panic!("materialize receiver must be live"));
    env.poll_local_adjust_render(ctx);
    assert!(
        env.local_adjust_pending.is_empty(),
        "poll must consume the result"
    );
    returned_enter
}

fn assert_conceal_rejected(corrupt_shapes: bool) {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = seed_bad_mask(&env, true, corrupt_shapes);
    let before = mask_row(&env, true, &key).unwrap();
    let returned_enter = materialize_conceal_and_poll(&mut env, &ctx);
    let opened = env.conceal_mode;
    env.reset_conceal_mode();
    assert_eq!(
        mask_row(&env, true, &key),
        Some(before),
        "failed materialization must preserve the row even after reset"
    );
    assert!(
        !returned_enter,
        "unreadable mask must not return ConcealEnter"
    );
    assert!(!opened, "poll must not open conceal mode");
    assert!(!env.conceal_mode);
}

#[test]
fn unreadable_edit_record_1330_conceal_corrupt_blob() {
    assert_conceal_rejected(false);
}

#[test]
fn unreadable_edit_record_1330_conceal_corrupt_shapes_json() {
    assert_conceal_rejected(true);
}

#[test]
fn unreadable_edit_record_1330_text_absent_row_opens() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    assert!(env.comic_db.as_ref().unwrap().get_raw(&key).is_none());
    env.enter_text_mode(0);
    assert!(env.text_mode);
    assert!(env.comic_docs[&key].is_empty());
    env.reset_text_mode();
    assert!(!env.text_mode);
    assert!(env.comic_db.as_ref().unwrap().get_raw(&key).is_none());
}

#[test]
fn unreadable_edit_record_1330_text_readable_row_survives_close() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&key, &objects())
        .unwrap();
    let before = env.comic_db.as_ref().unwrap().get_raw(&key).unwrap();
    env.enter_text_mode(0);
    assert!(env.text_mode);
    assert_eq!(env.comic_docs[&key], objects());
    env.reset_text_mode();
    assert!(!env.text_mode);
    assert_eq!(env.comic_db.as_ref().unwrap().get_raw(&key), Some(before));
}

fn mask_control(conceal: bool, saved: bool) {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    let mut bitmap = vec![false; 24];
    bitmap[0] = saved;
    let vectors = if saved { shapes() } else { Vec::new() };
    if saved {
        let blob = compress_mask(&bitmap);
        let json = shapes_to_json(&vectors);
        if conceal {
            env.conceal_db
                .as_ref()
                .unwrap()
                .set_raw(&key, &blob, json.as_deref(), 4, 6)
                .unwrap();
        } else {
            env.mask_db
                .as_ref()
                .unwrap()
                .set_raw(&key, &blob, json.as_deref(), 4, 6)
                .unwrap();
        }
    }
    let before = mask_row(&env, conceal, &key);
    assert_eq!(before.is_some(), saved);
    if conceal {
        assert!(materialize_conceal_and_poll(&mut env, &ctx));
        assert!(env.conceal_mode);
        assert_eq!(env.conceal_mask.as_ref(), Some(&bitmap));
        assert_eq!(env.conceal_shapes, vectors);
        env.reset_conceal_mode();
        assert!(!env.conceal_mode);
    } else {
        env.enter_erase_mode(0);
        assert!(env.erase_mode);
        assert_eq!(env.erase_mask.as_ref(), Some(&bitmap));
        assert_eq!(env.erase_shapes, vectors);
        env.reset_erase_mode();
        assert!(!env.erase_mode);
    }
    assert_eq!(mask_row(&env, conceal, &key), before);
}

#[test]
fn unreadable_edit_record_1330_erase_absent_row_opens() {
    mask_control(false, false);
}

#[test]
fn unreadable_edit_record_1330_erase_readable_row_survives_close() {
    mask_control(false, true);
}

#[test]
fn unreadable_edit_record_1330_conceal_absent_row_opens() {
    mask_control(true, false);
}

#[test]
fn unreadable_edit_record_1330_conceal_readable_row_survives_close() {
    mask_control(true, true);
}

#[test]
fn unreadable_edit_record_1330_text_preserves_nonempty_memory_after_failed_save() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&key, &objects())
        .unwrap();
    let mut newer = objects();
    newer[0].id = 99;
    env.comic_docs.insert(key.clone(), newer.clone());
    env.enter_text_mode(0);
    assert!(env.text_mode);
    assert_eq!(env.comic_docs[&key], newer);
}

#[test]
fn unreadable_edit_record_1330_text_display_empty_cache_reloads_readable_row() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&key, &objects())
        .unwrap();
    env.comic_docs.insert(key.clone(), Vec::new());
    env.enter_text_mode(0);
    assert!(env.text_mode);
    assert_eq!(env.comic_docs[&key], objects());
}

#[test]
fn unreadable_edit_record_1330_conceal_display_keeps_reset_key_and_does_not_restart() {
    for corrupt_shapes in [false, true] {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let page_key = seed_bad_mask(&env, true, corrupt_shapes);
        let before = mask_row(&env, true, &page_key);
        env.conceal_pages.insert(0);
        env.conceal_page_keys.insert(page_key.clone());
        let request = EditMaterializeRequest {
            items_generation: env.items_generation,
            input_seq: env.input_seq,
            kind: EditMaterializeKind::Conceal {
                key: env.current_edit_result_key(0),
                purpose: ConcealMaterializePurpose::Display,
            },
        };
        let source = env.current_raw_source_pixels(0).unwrap();
        let result = run_conceal_materialize(
            request,
            source.clone(),
            "fs",
            ConcealMaterializeMask::Database {
                path: env.tmp.path().join("conceal.db"),
                page_key: page_key.clone(),
            },
            None,
            Arc::new(AtomicBool::new(false)),
        );
        if corrupt_shapes {
            assert!(matches!(
                &result,
                EditMaterializeResult::Ready {
                    payload: EditMaterializePayload::ConcealDisplayEmpty {
                        edit_error: Some(_),
                        ..
                    },
                    ..
                }
            ));
        } else {
            assert!(matches!(
                &result,
                EditMaterializeResult::UnreadableConceal { .. }
            ));
        }
        env.apply_edit_materialize_result(&ctx, 0, result, request);
        assert!(!env.conceal_mode);
        assert!(!env.conceal_pages.contains(&0));
        assert!(env.conceal_page_keys.contains(&page_key));
        let key = env.current_edit_result_key(0);
        assert!(Arc::ptr_eq(&env.edit_result_cache[&key].pixels, &source));
        env.maybe_start_conceal_materialize(0, ConcealMaterializePurpose::Display);
        assert!(env.local_adjust_pending.is_empty());
        assert_eq!(mask_row(&env, true, &page_key), before);
    }
}

#[test]
fn unreadable_edit_record_1330_strict_erase_read_preserves_rescaling() {
    let ctx = egui::Context::default();
    let env = fixture(&ctx);
    let key = env.page_path_key(0).unwrap();
    let mut bitmap = vec![false; 24];
    bitmap[0] = true;
    let db = env.mask_db.as_ref().unwrap();
    db.set(&key, &bitmap, &shapes(), 4, 6).unwrap();
    assert_eq!(
        db.get_full_strict_rescaled(&key, 8, 18).unwrap(),
        db.get_full(&key, 8, 18)
    );
}

#[test]
fn unreadable_edit_record_1330_conceal_tolerant_display_rejects_joined_switch() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let key = seed_bad_mask(&env, true, true);
    env.conceal_db
        .as_ref()
        .unwrap()
        .set_raw(&key, &compress_mask(&[true; 24]), Some("{broken"), 4, 6)
        .unwrap();
    env.conceal_pages.insert(0);
    env.conceal_page_keys.insert(key.clone());
    let request = EditMaterializeRequest {
        items_generation: env.items_generation,
        input_seq: env.input_seq,
        kind: EditMaterializeKind::Conceal {
            key: env.current_edit_result_key(0),
            purpose: ConcealMaterializePurpose::Display,
        },
    };
    let source = env.current_raw_source_pixels(0).unwrap();
    let preset = crate::conceal::ConcealPreset {
        conceal_type: crate::conceal::ConcealType::BlackFill,
        ..Default::default()
    };
    let result = run_conceal_materialize(
        request,
        source,
        "fs",
        ConcealMaterializeMask::Database {
            path: env.tmp.path().join("conceal.db"),
            page_key: key.clone(),
        },
        Some(preset),
        Arc::new(AtomicBool::new(false)),
    );
    match &result {
        EditMaterializeResult::Ready {
            payload:
                EditMaterializePayload::ConcealDisplayReady {
                    image,
                    edit_error: Some(_),
                    ..
                },
            ..
        } => assert!(image.pixels().iter().all(|p| *p == egui::Color32::BLACK)),
        _ => panic!("readable bitmap must remain concealed"),
    }
    env.fullscreen_idx = Some(1);
    env.conceal_mode = true;
    env.conceal_mask = Some(vec![false; 24]);
    env.conceal_mask_size = [4, 6];
    env.conceal_spread_ctx = Some(PageEditSpreadPivot {
        saved_mode: crate::settings::SpreadMode::Rtl,
        pair: (0, 1),
        navigation_anchor_idx: 0,
    });
    let switch = env
        .page_edit_target_switch_request(PageEditTargetSwitchTool::Conceal, 0)
        .unwrap();
    let (tx, rx) = mpsc::channel();
    env.local_adjust_pending.insert(
        0,
        LocalAdjustRenderPending {
            request,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
            ready: None,
        },
    );
    env.maybe_start_conceal_materialize(0, ConcealMaterializePurpose::Switch { request: switch });
    assert!(matches!(
        env.local_adjust_pending[&0].request.kind,
        EditMaterializeKind::Conceal {
            purpose: ConcealMaterializePurpose::ResumeAfterDisplaySwitch { .. },
            ..
        }
    ));
    tx.send(result).unwrap_or_else(|_| panic!("live receiver"));
    env.poll_local_adjust_render(&ctx);
    assert!(env.conceal_mode);
    assert_eq!(env.fullscreen_idx, Some(1));
    assert_eq!(env.conceal_mask.as_ref(), Some(&vec![false; 24]));
    assert!(env.local_adjust_pending.is_empty());
    assert!(env.conceal_page_keys.contains(&key));
}

#[test]
fn unreadable_edit_record_1330_erase_empty_corrupt_shapes_display_keeps_key_sync_and_worker() {
    use crate::ui_erase::*;
    for worker in [false, true] {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let key = seed_bad_mask(&env, false, true);
        let before = mask_row(&env, false, &key);
        env.mask_pages.insert(0);
        env.mask_page_keys.insert(key.clone());
        if worker {
            let result = read_saved_erase_mask(env.mask_db.as_ref().unwrap(), &key, 4, 6)
                .unwrap()
                .unwrap_err();
            assert!(matches!(result, EraseInpaintResult::MaskUnreadable));
            let (tx, rx) = mpsc::channel();
            let (_progress_tx, progress_rx) = mpsc::channel();
            let pending = EraseInpaintPending {
                display_basis: crate::material_display_basis::MaterialDisplayBasis::unavailable(
                    crate::material_display_basis::MaterialBasisUnavailable::ProducerUnavailable,
                ),
                idx: 0,
                items_generation: env.items_generation,
                path_key: Some(key.clone()),
                rx,
                progress_rx,
                progress: EraseInpaintProgress::Preparing,
                cancel: Arc::new(AtomicBool::new(false)),
                started_at: std::time::Instant::now(),
                input_generation: 0,
                mask_generation: 0,
                purpose: EraseInpaintPurpose::Commit { origin: "test" },
            };
            env.erase_inpaint_pending.insert(
                EraseInpaintPendingKey {
                    idx: 0,
                    kind: EraseInpaintKind::Commit,
                },
                pending,
            );
            tx.send(result).unwrap();
            env.poll_erase_inpaint(&ctx);
        } else {
            env.ensure_erase_result_texture(&ctx, 0);
        }
        assert!(!env.mask_pages.contains(&0));
        assert!(env.mask_page_keys.contains(&key));
        assert_eq!(mask_row(&env, false, &key), before);
    }
}

#[test]
fn unreadable_edit_record_1330_erase_switch_rejection_keeps_draft_and_preloaded_entry_does_not_read()
 {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    env.enter_erase_mode(0);
    assert!(env.erase_mode);
    env.erase_mask = Some(vec![true; 24]);
    env.erase_spread_ctx = Some(PageEditSpreadPivot {
        saved_mode: crate::settings::SpreadMode::Rtl,
        pair: (0, 1),
        navigation_anchor_idx: 0,
    });
    let target = env.page_path_key(1).unwrap();
    env.mask_db
        .as_ref()
        .unwrap()
        .set_raw(&target, &[255], Some("{broken"), 4, 6)
        .unwrap();
    env.switch_erase_target_in_spread(&ctx, 1);
    assert_eq!(env.fullscreen_idx, Some(0));
    assert_eq!(env.erase_mask.as_ref(), Some(&vec![true; 24]));
    assert!(env.erase_mode);
    // Admission has already read these values. A later DB failure must not be read again.
    env.fullscreen_idx = Some(1);
    env.enter_erase_mode_with_loaded(1, Some((vec![false; 24], shapes(), [4, 6])));
    assert!(env.erase_mode);
    assert_eq!(env.erase_shapes, shapes());
    assert_eq!(env.erase_mask.as_ref(), Some(&vec![false; 24]));
}

#[test]
fn unreadable_edit_record_1330_text_switch_uses_admitted_value_once() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    let current = env.page_path_key(0).unwrap();
    let target = env.page_path_key(1).unwrap();
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&current, &objects())
        .unwrap();
    let mut target_objects = objects();
    target_objects[0].id = 42;
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&target, &target_objects)
        .unwrap();
    env.enter_text_mode(0);
    env.text_selected = Some(1);
    let conn = rusqlite::Connection::open(env.tmp.path().join("comic.db")).unwrap();
    conn.execute_batch(&format!("CREATE TRIGGER fail_second_read AFTER UPDATE ON comic_entries WHEN NEW.page_path = '{}' BEGIN UPDATE comic_entries SET doc_json = '{{broken' WHERE page_path = '{}'; END;", current.replace("'", "''"), target.replace("'", "''"))).unwrap();
    env.switch_text_target_in_spread(1);
    assert_eq!(env.fullscreen_idx, Some(1));
    assert!(env.text_mode);
    assert_eq!(env.text_selected, None);
    assert_eq!(env.comic_docs[&target], target_objects);
}

#[test]
fn unreadable_edit_record_1330_conceal_rejection_requests_one_repaint() {
    use std::sync::atomic::AtomicUsize;
    for route in 0..4 {
        let ctx = egui::Context::default();
        let mut env = fixture(&ctx);
        let purpose = if route == 0 {
            ConcealMaterializePurpose::EnterMode {
                requested_fs_idx: 0,
            }
        } else {
            env.fullscreen_idx = Some(1);
            env.conceal_mode = true;
            env.conceal_mask = Some(vec![false; 24]);
            env.conceal_mask_size = [4, 6];
            env.conceal_spread_ctx = Some(PageEditSpreadPivot {
                saved_mode: crate::settings::SpreadMode::Rtl,
                pair: (0, 1),
                navigation_anchor_idx: 0,
            });
            let request = env
                .page_edit_target_switch_request(PageEditTargetSwitchTool::Conceal, 0)
                .unwrap();
            if route == 1 {
                ConcealMaterializePurpose::Switch { request }
            } else {
                ConcealMaterializePurpose::ResumeAfterDisplaySwitch { request }
            }
        };
        let request = EditMaterializeRequest {
            items_generation: env.items_generation,
            input_seq: env.input_seq,
            kind: EditMaterializeKind::Conceal {
                key: env.current_edit_result_key(0),
                purpose,
            },
        };
        let source = env.current_raw_source_pixels(0).unwrap();
        let result = if route == 3 {
            EditMaterializeResult::Ready {
                request,
                payload: EditMaterializePayload::ConcealDisplayEmpty {
                    source,
                    source_kind: "fs",
                    edit_error: Some("broken shapes JSON".into()),
                },
            }
        } else {
            EditMaterializeResult::UnreadableConceal {
                request,
                source,
                error: "unreadable saved mask".into(),
            }
        };
        // Drain only egui's initial frame requests; no worker or timed wait is involved.
        for _ in 0..8 {
            if !ctx.has_requested_repaint() {
                break;
            }
            ctx.run_pass(Default::default(), |_| {})
                .drop_without_applying_deltas();
        }
        assert!(!ctx.has_requested_repaint());
        let repaints = Arc::new(AtomicUsize::new(0));
        let observed = repaints.clone();
        ctx.set_request_repaint_callback(move |_| {
            observed.fetch_add(1, Ordering::Relaxed);
        });
        let applied = env.apply_edit_materialize_result(&ctx, 0, result, request);
        assert_eq!(applied, route == 3, "keep display-adoption semantics");
        assert!(ctx.has_requested_repaint(), "route={route}");
        assert_eq!(repaints.load(Ordering::Relaxed), 1, "route={route}");
        assert_eq!(env.conceal_mode, route != 0);
        assert_eq!(env.fullscreen_idx, Some(if route == 0 { 0 } else { 1 }));
    }
}

#[test]
fn unreadable_edit_record_1330_same_page_spread_switch_commits_before_reentry() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    env.items[1] = env.items[0].clone();
    let key = env.page_path_key(0).unwrap();
    assert_eq!(env.page_path_key(1).as_ref(), Some(&key));
    env.comic_db
        .as_ref()
        .unwrap()
        .set(&key, &objects())
        .unwrap();
    env.enter_text_mode(0);
    assert!(env.text_mode);
    // Deleting the last annotation is still waiting for its debounced save.
    env.comic_docs.get_mut(&key).unwrap().clear();
    env.switch_text_target_in_spread(1);
    assert_eq!(env.fullscreen_idx, Some(1));
    assert!(env.text_mode);
    assert!(env.comic_docs[&key].is_empty());
    assert!(env.comic_db.as_ref().unwrap().get_raw(&key).is_none());
}

// A second fixture in the same test would wait for the lock its first one still holds.
#[test]
fn unreadable_edit_record_1330_same_page_erase_switch_drops_the_uncommitted_draft() {
    let ctx = egui::Context::default();
    let mut env = fixture(&ctx);
    env.items[1] = env.items[0].clone();
    env.mask_db
        .as_ref()
        .unwrap()
        .set(&key_of(&env), &[true; 24], &[], 4, 6)
        .unwrap();
    env.enter_erase_mode(0);
    assert!(env.erase_mode);
    env.erase_spread_ctx = Some(PageEditSpreadPivot {
        saved_mode: crate::settings::SpreadMode::Rtl,
        pair: (0, 1),
        navigation_anchor_idx: 0,
    });
    // An empty composite is not committed, so its draft must not reach the other side.
    env.erase_mask = Some(vec![false; 24]);
    env.erase_shapes.clear();
    env.switch_erase_target_in_spread(&ctx, 1);
    assert_eq!(env.fullscreen_idx, Some(1));
    assert!(env.erase_mode);
    assert_eq!(env.erase_mask.as_ref(), Some(&vec![true; 24]));
}

fn key_of(app: &App) -> String {
    app.page_path_key(0).unwrap()
}
