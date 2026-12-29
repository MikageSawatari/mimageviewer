//! Stage 2: fixed snapshots and connected, inert worker receivers.
use super::*;
use egui::accesskit::Role;
use std::sync::{Arc, atomic::AtomicBool, mpsc};

pub(super) fn live<T: Send + 'static>(ctx: &egui::Context, key: &'static str) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    // Keep the sender alive without a thread: polling always returns Empty.
    ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique(key), Arc::new(std::sync::Mutex::new(tx)))
    });
    rx
}
pub(super) fn case(
    name: &'static str,
    marker: &'static str,
    area: fn() -> egui::Id,
    open: fn(&mut App, &egui::Context),
    choices: Vec<Choice>,
) -> Case {
    Case {
        exercise: None,
        watch_parent: false,
        expect_visible: None,
        declaration_errors: Vec::new(),
        origin: name,
        opening_group: name,
        screen_exceptions: Vec::new(),
        row_families: Vec::new(),
        visible_rows: None,
        combo_displays: Vec::new(),
        execution: None,
        before_frame: None,
        ordered_choices: false,
        position_checks: true,
        position_owner: None,
        position_budget: None,
        representative: None,
        name,
        reason: Some(name),
        marker,
        area,
        open,
        ready: |_| true,
        choices,
        phases: vec![],
    }
}
fn request() -> crate::edit_bundle::EditBundlePasteRequest {
    crate::edit_bundle::EditBundlePasteRequest {
        target_idx: 0,
        target_key: "dialog-target.png".into(),
        target_label: "検証対象".into(),
        target_size: [100, 100],
        items_generation: 0,
        sidecar_coords: None,
    }
}
pub(super) fn phase(
    name: &'static str,
    marker: &'static str,
    apply: fn(&mut App, &egui::Context),
    anchors: Vec<Anchor>,
) -> Phase {
    Phase {
        condition: None,
        name,
        marker,
        apply,
        anchors,
        allow_width: None,
        exercise_choices: false,
        idle_frames: 60,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
    }
}

fn open_book_video_append(app: &mut App, ctx: &egui::Context, long_name: bool) {
    let data_dir = crate::data_dir::get();
    let root = data_dir.join("dialog-stability-video-books");
    assert!(!root.exists(), "the disposable bookshelf must not exist");
    assert!(app.book_op_pending.is_none());
    assert!(
        app.items.is_empty(),
        "the harness starts with an empty grid"
    );
    app.settings.book_root = Some(root.clone());
    app.items = vec![crate::grid_item::GridItem::Video(
        data_dir.join("dialog-stability-not-statted.mp4"),
    )];
    // ui_main.rs:21920 indexes thumbnails with items; Failed never queues a decode.
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Failed];
    app.image_metas = vec![Some((0, 1_000_000_001))];
    app.visible_indices = vec![0];
    app.checked.clear();
    app.selected = Some(0);
    app.rebuild_details_order();
    let book_name = if long_name {
        "長い本の名前".repeat(100)
    } else {
        "旅行の写真".to_owned()
    };
    // ui_fullscreen.rs:66524: Grid Video becomes a raw File source without stat/decode.
    // ui_fullscreen.rs:66020: cached bytes above 1 GB store confirmation and return before append.
    app.add_grid_selection_to_named_book(ctx, book_name.clone());
    let request = app
        .book_video_append_confirmation
        .as_ref()
        .expect("the real grid entry must stop at confirmation");
    assert_eq!(request.book_name, book_name);
    assert_eq!(
        (request.video_count, request.video_bytes),
        (1, 1_000_000_001)
    );
    assert!(app.book_op_pending.is_none(), "no book worker may start");
    assert!(
        !root.exists(),
        "opening confirmation must not create a book"
    );
    // The request owns every value the modal draws. Leaving the row in the grid would start the
    // details-metadata worker (app/metadata_ops.rs probe_media_details), which opens the missing
    // file with FFmpeg while the dialog is being measured. Return to the harness's empty grid.
    app.items.clear();
    app.thumbnails.clear();
    app.image_metas.clear();
    app.visible_indices.clear();
    app.selected = None;
    app.rebuild_details_order();
}

fn book_video_append_case(name: &'static str, open: fn(&mut App, &egui::Context)) -> Case {
    let mut confirmation = case(
        name,
        "動画を本へ追加",
        || egui::Id::unique("book_video_append_confirm"),
        open,
        vec![
            // ui_dialogs/book_video_append.rs:76 / ui_fullscreen.rs:66048: accept starts append/copy.
            Choice::skip(
                Role::Button,
                "追加",
                "Starts a real book append/copy worker",
            ),
            // ui_dialogs/book_video_append.rs:74 / ui_fullscreen.rs:66044: cancel drops this measured modal.
            Choice::skip(
                Role::Button,
                "キャンセル",
                "Closes the confirmation being measured",
            ),
        ],
    );
    confirmation.reason = Some("book_video_append_confirm");
    confirmation.ready = |app| {
        assert!(app.book_op_pending.is_none(), "no book worker may start");
        app.book_video_append_confirmation.is_some()
    };
    confirmation
}

pub(super) fn cases() -> Vec<Case> {
    let mut cache = case(
        "cache_creator",
        "キャッシュを作成するお気に入りを選んでください：",
        || window("キャッシュ作成"),
        |app, _| {
            app.settings.favorites.clear();
            app.cc.checked.clear();
            app.cc.show = true;
        },
        vec![
            // cache_creator.rs:94: changes only an in-memory setting; Start/save is never clicked.
            Choice::click(Role::CheckBox, "ZIP ファイルの中身もキャッシュ"),
            // cache_creator.rs:98: changes only an in-memory setting; no PDF decoder is started.
            Choice::click(Role::CheckBox, "PDF ファイルの中身もキャッシュ"),
        ],
    );
    cache.phases = vec![
        phase(
            "waiting",
            "準備しています…",
            |app, _| {
                app.cc.running = true;
                app.cc
                    .preparing
                    .store(true, std::sync::atomic::Ordering::Release);
                app.cc
                    .counting
                    .store(true, std::sync::atomic::Ordering::Release);
            },
            vec![Anchor::None(
                "Start is replaced by Cancel while waiting for quiet",
            )],
        ),
        phase(
            "counting",
            "フォルダを列挙中…",
            |app, _| {
                app.cc
                    .preparing
                    .store(false, std::sync::atomic::Ordering::Release);
                app.cc.running = true;
                app.cc
                    .counting
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            },
            vec![Anchor::Widget(Role::Button, "  キャンセル  ")],
        ),
        phase(
            "running",
            "フォルダ: 0 / 12",
            |app, _| {
                app.cc
                    .counting
                    .store(false, std::sync::atomic::Ordering::Relaxed);
                app.cc.total.store(12, std::sync::atomic::Ordering::Relaxed);
            },
            vec![Anchor::Widget(Role::Button, "  キャンセル  ")],
        ),
        phase(
            "done",
            "12 フォルダの処理が完了しました。",
            |app, _| {
                app.cc.done.store(12, std::sync::atomic::Ordering::Relaxed);
                app.cc
                    .finished
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            },
            vec![Anchor::None("Completion replaces cancellation with Close")],
        ),
    ];
    let mut out = vec![
        cache,
        case(
            "rotation_reset_confirm",
            "この操作は元に戻せません。",
            || window("回転情報のリセット"),
            |app, _| {
                app.rotation_db = None;
                app.show_rotation_reset_confirm = true;
            },
            vec![],
        ),
        case(
            "reading_history_clear_confirm",
            "閲覧履歴をすべてクリアしますか？",
            || egui::Id::unique("reading_history_clear_confirm"),
            |app, _| app.show_reading_history_clear_confirm = true,
            vec![],
        ),
        book_video_append_case("book_video_append_confirm", |app, ctx| {
            open_book_video_append(app, ctx, false)
        }),
        book_video_append_case("book_video_append_confirm_long_name", |app, ctx| {
            open_book_video_append(app, ctx, true)
        }),
        case(
            "pdf_password",
            "このPDFファイルを開くにはパスワードが必要です:",
            || window("PDF パスワード入力"),
            |app, _| {
                app.pdf_password_request =
                    Some(PdfPasswordRequest::legacy(display_path("dialog.pdf")))
            },
            vec![
                // pdf_password.rs:77: changes the prompt's save preference only; OK/DPAPI is never invoked.
                Choice::click(Role::CheckBox, "パスワードを保存する (DPAPI 暗号化)"),
            ],
        ),
        case(
            "update",
            "リリースページを開く",
            || window("バージョン情報"),
            |app, _| {
                app.show_update_dialog = true;
                app.update_info = None;
                app.update_check_error = Some("固定の検証エラー".into());
            },
            vec![],
        ),
        case(
            "tray_enabled_notice",
            // tray_integration.rs::show_tray_enabled_notice_dialog has only the "OK" button.
            "OK",
            || window("タスクトレイ常駐を有効にしました"),
            |app, _| app.show_tray_enabled_notice = true,
            vec![],
        ),
        case(
            "favorite_default_clear_confirm",
            "このお気に入りの標準設定が削除されます",
            || egui::Id::unique("favorite_default_clear_confirm_modal"),
            |app, _| {
                app.favorite_default_clear_confirm = Some(FavoriteDefaultClearConfirm {
                    targets: vec![crate::app::FavoriteDefaultClearTarget {
                        id: uuid::Uuid::nil(),
                        name: "検証用".into(),
                        path: display_path("favorite"),
                    }],
                    disappearing_count: 1,
                    focus_transferred: false,
                })
            },
            vec![
                Choice::skip(
                    Role::Button,
                    "OK",
                    "Would apply standard removal; keyboard activation is tested in the dedicated harness",
                ),
                Choice::skip(
                    Role::Button,
                    "キャンセル",
                    "Would close the confirmation; keyboard cancellation is tested in the dedicated harness",
                ),
            ],
        ),
        case(
            "edit_bundle_paste_pending",
            "上書きして貼り付け",
            || egui::Id::unique("edit_bundle_paste_confirm"),
            |app, _| app.edit_bundle_paste_pending = Some(request()),
            vec![],
        ),
        case(
            "edit_bundle_apply_pending",
            "編集内容を変換して貼り付けています…",
            || egui::Id::unique("edit_bundle_paste_progress"),
            |app, ctx| {
                app.edit_bundle_apply_pending = Some(crate::edit_bundle::EditBundleApplyPending {
                    request: request(),
                    source_label: "検証元".into(),
                    rx: live(ctx, "late_edit_apply"),
                })
            },
            vec![],
        ),
        case(
            "delete_pending",
            "削除中",
            || egui::Id::unique("delete_progress_modal"),
            |app, ctx| {
                app.delete_pending = Some(crate::delete_worker::DeletePending {
                    cancel: Arc::new(AtomicBool::new(false)),
                    rx: live(ctx, "late_delete"),
                    total: 12,
                    succeeded: vec![],
                    failed: vec![],
                    purged_pdf_password_paths: vec![],
                    purge_deferred: false,
                    source_scopes: vec![],
                })
            },
            vec![],
        ),
        case(
            "batch_convert",
            "ZIP に変換中",
            || egui::Id::unique("batch_convert_progress_modal"),
            |app, ctx| {
                app.batch_convert = Some(crate::ui_dialogs::batch_convert::BatchConvertPending {
                    rx: live(ctx, "late_batch"),
                    cancel: Arc::new(AtomicBool::new(false)),
                    total: 12,
                    current_name: "検証用.rar".into(),
                    converted: vec![],
                    failed: vec![],
                    skipped_existing: vec![],
                    skipped_collision: vec![],
                })
            },
            vec![],
        ),
        case(
            "export_pending",
            "準備中",
            || window("エクスポート進行状況"),
            |app, ctx| {
                app.export_pending = Some(crate::export_dialog::ExportPending {
                    origin: crate::export_dialog::ExportOrigin::Single,
                    cancel: Arc::new(AtomicBool::new(false)),
                    rx: live(ctx, "late_export"),
                    total: 12,
                    done: 0,
                    last_message: "準備中".into(),
                    successes: vec![],
                    errors: vec![],
                    skipped: vec![],
                    thumbnail_notices: vec![],
                    end: None,
                    cancel_requested: false,
                })
            },
            vec![],
        ),
        case(
            "subfolder_expansion_pending",
            "サブフォルダを走査中...",
            || egui::Id::unique("subfolder_expansion_scan_modal"),
            |app, ctx| {
                app.subfolder_expansion_pending =
                    Some(Box::new(subfolder_expansion::SubfolderExpansionPending {
                        navigation: None,
                        root: display_path("subfolder-source"),
                        roots: vec![display_path("subfolder-source")],
                        cancel: Arc::new(AtomicBool::new(false)),
                        rx: live(ctx, "late_subfolder_scan"),
                    }))
            },
            vec![],
        ),
        case(
            "subfolder_expansion_install_pending",
            "サブ展開の表示を準備中...",
            || egui::Id::unique("subfolder_expansion_install_modal"),
            |app, ctx| {
                app.subfolder_expansion_install_pending = Some(Box::new(
                    subfolder_expansion::SubfolderExpansionInstallPending {
                        navigation: None,
                        cancel: Arc::new(AtomicBool::new(false)),
                        rx: live(ctx, "late_subfolder_install"),
                        progress: subfolder_expansion::SubfolderExpansionPrepareProgress {
                            phase: subfolder_expansion::SubfolderExpansionPreparePhase::Sorting,
                            completed: 0,
                            total: 1200,
                        },
                    },
                ))
            },
            vec![],
        ),
        case(
            "subfolder_expansion_confirm_pending",
            "大量の項目をサブ展開",
            || egui::Id::unique("subfolder_expansion_confirm"),
            |app, _| {
                app.subfolder_expansion_confirm_pending = Some(Box::new(
                    subfolder_expansion::SubfolderExpansionConfirmPending {
                        navigation: None,
                        snapshot: subfolder_expansion::SubfolderExpansionSnapshot {
                            file_type_visibility: Default::default(),
                            root: display_path("subfolder-source"),
                            roots: vec![display_path("subfolder-source")],
                            scan_filter: Default::default(),
                            entries: Arc::new(vec![]),
                            video_thumb_overrides: Default::default(),
                            diag: Default::default(),
                            stack_rating_source: Default::default(),
                            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                                crate::settings::SortOrder::FileName,
                            ),
                        },
                        show_toast: false,
                    },
                ))
            },
            vec![],
        ),
        case(
            "editing_addon_install",
            "ダウンロード",
            // editing_addon.rs::editing_addon_window supplies this explicit ID.
            || egui::Id::unique("editing_addon_dialog"),
            |app, _| {
                app.editing_addon_install_state =
                    Some(crate::ui_dialogs::editing_addon::EditingAddonInstallState::new())
            },
            vec![],
        ),
        case(
            "omitted_entries",
            "ファイル名",
            || egui::Id::unique("omitted_entries_dialog"),
            |app, _| {
                let folder = crate::data_dir::get();
                app.current_folder = Some(folder.clone());
                let mut omitted = folder_scan::OmittedFolderEntries::default();
                for i in 0..120 {
                    omitted.record(
                        folder_scan::OmittedReason::Unsupported,
                        format!("検証用{i:03}.txt"),
                    );
                }
                app.normal_folder_omitted_entries = Some(NormalFolderOmittedEntries {
                    folder: folder.clone(),
                    omitted,
                });
                app.omitted_entries_dialog_folder = Some(folder);
            },
            vec![],
        ),
    ];
    out.extend(super::cases_stage2_late_more::cases());
    out
}

pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    ("cache_creator", &["cache_creator"]),
    ("rotation_reset_confirm", &["rotation_reset_confirm"]),
    (
        "reading_history_clear_confirm",
        &["reading_history_clear_confirm"],
    ),
    (
        "book_video_append_confirm",
        &[
            "book_video_append_confirm",
            "book_video_append_confirm_long_name",
        ],
    ),
    ("pdf_password", &["pdf_password"]),
    ("update", &["update"]),
    ("tray_enabled_notice", &["tray_enabled_notice"]),
    (
        "favorite_default_clear_confirm",
        &["favorite_default_clear_confirm"],
    ),
    ("edit_bundle_paste_pending", &["edit_bundle_paste_pending"]),
    ("edit_bundle_apply_pending", &["edit_bundle_apply_pending"]),
    ("delete_pending", &["delete_pending"]),
    ("batch_convert", &["batch_convert"]),
    ("export_pending", &["export_pending"]),
    (
        "subfolder_expansion_pending",
        &["subfolder_expansion_pending"],
    ),
    (
        "subfolder_expansion_confirm_pending",
        &["subfolder_expansion_confirm_pending"],
    ),
    (
        "subfolder_expansion_install_pending",
        &["subfolder_expansion_install_pending"],
    ),
    ("editing_addon_install", &["editing_addon_install"]),
    ("omitted_entries", &["omitted_entries"]),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];

macro_rules! tests { ($($name:ident),* $(,)?) => { $(#[test] fn $name() { super::run(stringify!($name).strip_prefix("dialog_stability_").unwrap()); })* }; }
tests! { dialog_stability_cache_creator, dialog_stability_rotation_reset_confirm,
dialog_stability_reading_history_clear_confirm,

dialog_stability_book_video_append_confirm, dialog_stability_book_video_append_confirm_long_name,

dialog_stability_pdf_password, dialog_stability_update,
dialog_stability_tray_enabled_notice, dialog_stability_favorite_default_clear_confirm,
dialog_stability_edit_bundle_paste_pending, dialog_stability_edit_bundle_apply_pending,
dialog_stability_delete_pending, dialog_stability_batch_convert, dialog_stability_export_pending,
dialog_stability_subfolder_expansion_pending, dialog_stability_subfolder_expansion_confirm_pending,
dialog_stability_subfolder_expansion_install_pending, dialog_stability_editing_addon_install,
dialog_stability_omitted_entries }
