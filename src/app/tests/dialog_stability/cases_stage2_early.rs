//! Stage 2 early reasons; real App frames, inert audited state only.
use super::*;
use egui::accesskit::Role;
fn case(
    name: &'static str,
    reason: &'static str,
    area: fn() -> egui::Id,
    marker: &'static str,
    open: fn(&mut App, &egui::Context),
) -> Case {
    Case {
        exercise: None,

        expect_visible: None,
        declaration_errors: Vec::new(),
        origin: name,
        opening_group: name,
        screen_exceptions: Vec::new(),
        row_families: Vec::new(),
        visible_rows: None,
        combo_displays: Vec::new(),
        execution: None,
        name,
        reason: Some(reason),
        area,
        marker,
        open,
        ready: |_| true,
        choices: vec![],
        phases: vec![],
        before_frame: None,
        ordered_choices: false,
        position_checks: true,
        position_owner: None,
        position_budget: None,
        representative: None,
    }
}
fn hold<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, key: &str, value: T) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(key), value));
}
fn phase(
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
        exercise_choices: true,
        idle_frames: 60,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
    }
}
fn transcript_count(app: &mut App, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    hold(ctx, "ds_transcript_count", tx);
    app.transcript_delete =
        Some(crate::ui_dialogs::transcript_delete::TranscriptDeleteState::Counting { rx });
}
fn transcript_confirm(app: &mut App, _: &egui::Context) {
    app.transcript_delete = Some(
        crate::ui_dialogs::transcript_delete::TranscriptDeleteState::Confirm {
            keys: vec!["inert".into()],
            ok: 1,
            failed: 1,
        },
    );
}
fn transcript_deleting(app: &mut App, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    hold(ctx, "ds_transcript_delete", tx);
    app.transcript_delete =
        Some(crate::ui_dialogs::transcript_delete::TranscriptDeleteState::Deleting { rx });
}
fn auto_tag_count(app: &mut App, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    hold(ctx, "ds_tag_count", tx);
    app.auto_tag = Some(Box::new(crate::auto_tag_job::AutoTagActivity::Removing {
        hold: None,
        phase: crate::ui_dialogs::auto_tag_delete::AutoTagRemovalPhase::Counting { rx },
    }));
}
fn auto_tag_confirm(app: &mut App, _: &egui::Context) {
    app.auto_tag = Some(Box::new(crate::auto_tag_job::AutoTagActivity::Removing {
        hold: None,
        phase: crate::ui_dialogs::auto_tag_delete::AutoTagRemovalPhase::Confirm {
            keys: vec!["inert".into()],
            count: 2,
            recreate: false,
        },
    }));
}
fn auto_tag_deleting(app: &mut App, _: &egui::Context) {
    app.auto_tag = Some(Box::new(crate::auto_tag_job::AutoTagActivity::Removing {
        hold: None,
        phase: crate::ui_dialogs::auto_tag_delete::AutoTagRemovalPhase::Deleting,
    }));
}
fn seed_item(app: &mut App) {
    app.items = vec![crate::grid_item::GridItem::Image(display_path(
        "fixture.png",
    ))];
    // ui_main.rs:25710 indexes thumbnails alongside items. Failed is a fixed
    // display state, so this synthetic item never queues a nonexistent file.
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Failed];
    app.image_metas = vec![Some((2, 2))];
    app.visible_indices = vec![0];
    app.selected = Some(0);
    app.rebuild_details_order();
}
fn sidecar(app: &mut App, ctx: &egui::Context) {
    let _messages = app.activate_live_sidecar_restore_for_test(crate::data_dir::get());
    let tx = app
        .sidecar_restore
        .as_mut()
        .unwrap()
        .dialog_stability_fixture_hold();
    hold(ctx, "ds_sidecar", tx);
}
fn book_reorder(app: &mut App, _: &egui::Context) {
    app.settings.book_root = Some(crate::data_dir::get().join("books"));
    app.book_shelf.snapshot = Some(Default::default());
    app.book_reorder = Some(Box::new(BookReorderState {
        folder: crate::data_dir::get().join("books/fixture"),
        entries: vec![],
        selected: None,
        selected_keys: Default::default(),
        selection_anchor: None,
        dragging: None,
        drag_auto_scroll_enabled: false,
        scroll_offset_y: 0.0,
        thumb_textures: Default::default(),
        thumb_failed: Default::default(),
        thumb_pending_keys: Default::default(),
        thumb_upload_backlog: Default::default(),
        thumb_tx: None,
        thumb_rx: None,
        dirty: false,
        drag_insert_index: None,
        thumb_tile_px: 120.0,
        transfer_target_book: String::new(),
        error: None,
    }));
}
fn rename_recovery(app: &mut App, _: &egui::Context) {
    let error = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    app.rename_migration_journal_admission = RenameMigrationJournalAdmission::RecoveryFailed {
        error: crate::rename_key_migration::JournalLoadError::Parse {
            error,
            bytes: std::sync::Arc::from(&b"{"[..]),
        },
        prompt: RenameMigrationRecoveryPrompt::Shown,
        deferred_removed: vec![],
    };
}
fn rule(app: &mut App, _: &egui::Context) {
    let definition = crate::settings::SmartFolderDefinition::new("fixture");
    app.smart_folder_rule_draft = Some(
        crate::ui_dialogs::smart_folder_editor::SmartFolderRuleDraft {
            target_id: definition.id,
            sources: vec![display_path("dialog-source")],
            include_descendants: false,
            filter: Default::default(),
            ignored_conditions: vec![],
        },
    );
    app.settings.smart_folders = vec![definition];
}
fn board_ready(app: &mut App, _: &egui::Context) {
    app.ref_board_service
        .publish_for_test(crate::ref_board::service::RefBoardSnapshot {
            availability: crate::ref_board::service::Availability::Available,
            workspaces: vec![crate::ref_board::model::Workspace {
                id: crate::ref_board::model::WorkspaceId(1249),
                name: "fixture".into(),
                sort_order: 0,
                topmost: false,
            }],
            ..Default::default()
        });
}
pub(super) fn cases() -> Vec<Case> {
    let mut out = vec![];
    // transcript_delete.rs:195: fixed channels; Delete/Cancel never clicked.
    let mut transcript = case(
        "transcript_delete",
        "transcript_modal",
        || window("文字起こしの削除"),
        "文字起こしを数えています…",
        transcript_count,
    );
    transcript.phases = vec![
        phase(
            "Confirm",
            "文字起こしを 2 件削除します (うち作成に失敗した記録 1 件)。この操作は元に戻せません。",
            transcript_confirm,
            vec![Anchor::Footer(Role::Button, "キャンセル")],
        ),
        phase(
            "Deleting",
            "文字起こしを削除しています…",
            transcript_deleting,
            vec![
                Anchor::Widget(Role::Button, "削除"),
                Anchor::Widget(Role::Button, "キャンセル"),
            ],
        ),
    ];
    out.push(transcript);
    // auto_tag_delete.rs:274: no FIFO writer; action buttons untouched.
    let mut auto = case(
        "auto_tag_remove",
        "auto_tag_remove",
        || window("AI のタグを消す"),
        "AI のタグを数えています…",
        auto_tag_count,
    );
    auto.phases = vec![
        phase(
            "Confirm",
            "AI が付けたタグと内容の区分を 2 件から消します。この操作は元に戻せません。",
            auto_tag_confirm,
            vec![Anchor::Footer(Role::Button, "キャンセル")],
        ),
        phase(
            "Deleting",
            "AI のタグを消しています…",
            auto_tag_deleting,
            vec![
                Anchor::Widget(Role::Button, "消す"),
                Anchor::Widget(Role::Button, "キャンセル"),
            ],
        ),
    ];
    out.push(auto);
    // asr_addon.rs:238: constructor starts no scan/GPU probe; download actions untouched.
    out.push(case(
        "asr_setup",
        "transcript_modal",
        || egui::Id::unique("asr_model_dialog"),
        "取得するもの: whisper large-v3-turbo Q5_0 (約 574 MB)",
        |app, _| app.asr_setup.dialog_stability_fixture(0),
    ));
    out.push(case(
        "asr_unsupported",
        "transcript_modal",
        || egui::Id::unique("asr_model_dialog"),
        "この PC には文字起こしに使える Vulkan 対応 GPU がありません",
        |app, _| app.asr_setup.dialog_stability_fixture(1),
    ));
    // tagger_addon.rs:422: no scan/install/remove; action buttons untouched.
    out.push(case(
        "tagger_setup",
        "auto_tag_model",
        || egui::Id::unique("tagger_model_dialog"),
        "画像に AI でタグと内容の区分を付ける追加モデルを取得します。",
        |app, _| app.tagger_setup.dialog_stability_fixture(0),
    ));
    out.push(case(
        "tagger_remove_confirm",
        "auto_tag_model",
        || egui::Id::unique("tagger_model_dialog"),
        "AI タグ付けの追加モデルを削除しますか？",
        |app, _| app.tagger_setup.dialog_stability_fixture(1),
    ));
    // stats_dialog.rs:33: reads counters only; Reset/Close untouched.
    out.push(case(
        "stats",
        "stats",
        || window("統計"),
        "読み込み時間 (decode + display)",
        |app, _| app.show_stats_dialog = true,
    ));
    // smart_folder_editor.rs:419: name-only draft; Create/Cancel untouched.
    out.push(case(
        "smart_folder_create_name",
        "smart_folder_create_name",
        || window("新しいスマートフォルダ"),
        "名前:",
        |app, _| app.smart_folder_create_name = Some("fixture".into()),
    ));
    let mut draft = case(
        "smart_folder_rule_draft",
        "smart_folder_rule_draft",
        || window("現在のアイテム表示条件を追加"),
        "保存する条件",
        rule,
    );
    // smart_folder_editor.rs:514: edits copied include_descendants only, no commit.
    draft
        .choices
        .push(Choice::click(Role::CheckBox, "サブフォルダを含む"));
    out.push(draft);
    // open_folder.rs:19: flag only; Open/Cancel/picker untouched.
    out.push(case(
        "open_folder",
        "open_folder",
        || window("フォルダを開く"),
        "開きたいフォルダのパスを入力してください:",
        |app, _| app.open_folder_dialog.open(),
    ));
    // settings_incompatible.rs:35: synthetic boot source; Restore/Quit untouched.
    out.push(case(
        "settings_boot_incompatible",
        "settings_boot_problem_notice",
        || egui::Id::unique("settings_boot_problem_modal"),
        "設定を読み込めませんでした",
        |app, _| {
            app.settings_boot_problem_source =
                Some(crate::settings_db::BootSource::IncompatibleSettings);
            app.show_settings_boot_problem_notice = true;
        },
    ));
    out.push(case(
        "settings_boot_unreadable",
        "settings_boot_problem_notice",
        || egui::Id::unique("settings_boot_problem_modal"),
        "設定の読み込みに失敗しました",
        |app, _| {
            app.settings_boot_problem_source =
                Some(crate::settings_db::BootSource::FailedFallbackDefault);
            app.show_settings_boot_problem_notice = true;
        },
    ));
    // ui_dialogs/mod.rs:707: confirmation writes settings; buttons never clicked.
    out.push(case(
        "mouse_nav_migration_prompt",
        "mouse_nav_migration_prompt",
        || window("マウス戻る/進むボタン"),
        "マウスの戻る/進むボタンの標準動作を選んでください。",
        |app, _| app.show_mouse_nav_migration_prompt = true,
    ));
    // whats_new.rs:41: flag only; acknowledgment/links untouched.
    out.push(case(
        "whats_new",
        "whats_new",
        || window("重要な変更点"),
        "mImageViewer が新しくなりました。主な変更点です。",
        |app, _| app.show_whats_new = true,
    ));
    // network_data_dir_notice.rs:84: path displayed, never accessed.
    out.push(case(
        "network_data_dir_notice",
        "network_data_dir_notice",
        || window("データの保存先について"),
        "mImageViewer が使うデータの保存先がネットワーク上にあります。",
        |app, _| {
            app.network_data_dir_notice = Some(std::path::PathBuf::from(r"\\example.invalid\data"))
        },
    ));
    // context_shortcuts.rs:490: read-only help; no keys or edits sent.
    out.push(case(
        "context_shortcuts_help",
        "context_shortcuts_help",
        || window("ショートカット"),
        "ショートカット",
        |app, _| app.show_context_shortcuts_help = true,
    ));
    // ui_main.rs:16002: neither settings mutation button clicked.
    out.push(case(
        "toolbar_reset_confirm",
        "toolbar_reset_confirm",
        || window("ツールバーを既定に戻す"),
        "カスタマイズした内容は失われます。",
        |app, _| app.show_toolbar_reset_confirm = true,
    ));
    out.push(case(
        "origin1345_missing",
        "origin_missing",
        || egui::Id::unique("origin_missing"),
        "登録した元の項目が見つかりませんでした。名前の変更・移動・削除をした可能性があります。",
        |app, _| {
            use crate::ui_dialogs::origin_missing::*;
            app.origin_missing_prompt = Some(Box::new(OriginMissingPrompt {
                kind: OriginMissingKind::Collection,
                path: "C:/missing/original.jpg".into(),
                page: None,
                parent_exists: false,
            }));
        },
    ));
    // quick_folder_missing.rs:32: captures owner only; no folder switch dispatched.
    out.push(case(
        "quick_folder_missing",
        "quick_folder_missing",
        || egui::Id::unique("quick_folder_missing"),
        "キャンセルすると今の場所のままで、記憶した場所も残します。",
        |app, _| {
            app.prompt_quick_folder_missing(
                crate::settings::QuickFolderSlotId::A,
                "missing".into(),
                "parent".into(),
            )
        },
    ));
    // cache_manager.rs:35: flag bypasses scans; all deletion/cleanup buttons untouched.
    out.push(case(
        "cache_manager",
        "cache_manager",
        || window("サムネイルキャッシュ管理"),
        "画像の評価・補正・タグなどの孤児データを確認します。",
        |app, _| app.show_cache_manager = true,
    ));
    // ref_board.rs:232: direct state avoids starting native service.
    let mut manager = case(
        "ref_board_manager",
        "ref_board_manager",
        || egui::Id::unique("ref_board_manager"),
        "読み込み中…",
        |app, _| app.ref_board_manager = crate::ui_dialogs::ref_board::ManagerState::List,
    );
    // ref_board.rs:322: topmost sends a service mutation, so never toggle it.
    manager.choices.push(Choice::skip(
        Role::CheckBox,
        "常に手前",
        "Topmost dispatches SetTopmost to the board service",
    ));
    manager.phases = vec![
        phase(
            "Loaded",
            "fixture",
            board_ready,
            vec![Anchor::None(
                "Close follows each view's own body; list, name and delete are different views",
            )],
        ),
        phase(
            "Name",
            "新しい名前",
            |app, _| {
                app.ref_board_manager = crate::ui_dialogs::ref_board::ManagerState::Name {
                    workspace: Some(crate::ref_board::model::WorkspaceId(1249)),
                    text: "fixture".into(),
                    focus: false,
                }
            },
            vec![Anchor::None(
                "Close follows each view's own body; list, name and delete are different views",
            )],
        ),
        phase(
            "Delete",
            "このボードと、すべての付箋を削除しますか？",
            |app, _| {
                app.ref_board_manager = crate::ui_dialogs::ref_board::ManagerState::Delete(
                    crate::ref_board::model::WorkspaceId(1249),
                )
            },
            vec![Anchor::None(
                "Close follows each view's own body; list, name and delete are different views",
            )],
        ),
    ];
    out.push(manager);
    // archive_cache_manager.rs:52/88: empty fixed rows bypass loaders; delete/reload untouched.
    out.push(case(
        "archive_cache_manager",
        "archive_cache_manager",
        || window("変換済みアーカイブ管理"),
        "変換済みアーカイブ管理",
        |app, _| {
            app.show_archive_cache_manager = true;
            app.archive_cache_rows = Some(vec![]);
        },
    ));
    out.push(case(
        "stem_1406_cache_manager",
        "stem_cache_manager",
        || egui::Id::unique("stem_cache_manager"),
        "分けた音のキャッシュ管理",
        |app, _| app.stem_cache_ui.dialog_stability_prepare(false),
    ));
    out.push(case(
        "stem_1406_cache_confirm",
        "stem_cache_manager",
        || egui::Id::unique("stem_cache_delete_confirm"),
        "分けた音のキャッシュをすべて削除しますか？",
        |app, _| app.stem_cache_ui.dialog_stability_prepare(true),
    ));
    out.push(case(
        "stem_1406_model_confirm",
        "stem_model_setup",
        || egui::Id::unique(("stem_model_dialog", "stem-vocal")),
        "歌だけの追加モデル",
        |app, _| app.stem_setup.dialog_stability_confirm(),
    ));
    out.push(case(
        "epub_cache_manager",
        "epub_cache_manager",
        || window("EPUB 変換キャッシュ管理"),
        "EPUB 変換キャッシュ管理",
        |app, _| {
            app.show_epub_cache_manager = true;
            app.epub_cache_rows = Some(vec![]);
        },
    ));
    let mut cleanup = case(
        "metadata_cleanup",
        "metadata_cleanup",
        || window("メタデータを整理"),
        "整理対象はありません",
        |app, _| {
            app.show_metadata_cleanup = true;
            app.metadata_cleanup_scan = Some(Default::default());
        },
    );
    // metadata_cleanup.rs:350: local report flag only; scan/delete untouched.
    cleanup.choices.push(Choice::click(
        Role::CheckBox,
        "フォルダごと無くなった行も整理する",
    ));
    out.push(cleanup);
    // image_folder_zip_operation.rs:1051: retained channel/result; no output worker.
    out.push(case(
        "image_folder_zip",
        "image_folder_zip",
        || egui::Id::unique("image_folder_zip_modal"),
        "画像と作成先を確認しています。",
        |app, ctx| app.dialog_stability_image_folder_zip(ctx, false),
    ));
    out.push(case(
        "image_folder_zip_result",
        "image_folder_zip",
        || egui::Id::unique("image_folder_zip_modal"),
        "検査用の完了結果",
        |app, ctx| app.dialog_stability_image_folder_zip(ctx, true),
    ));
    // book_composition_editor.rs:825: blocked session, no source/result/thumbnail worker.
    out.push(case(
        "book_composition_editor",
        "book_composition_editor",
        || egui::Id::unique(("book-composition-editor", 1249_u64)),
        "本の構成を編集",
        |app, _| app.dialog_stability_composition_editor(),
    ));
    // cover_crop.rs:325: retained channel/error; no source read, crop apply or GPU resource.
    let mut crop = case(
        "cover_crop",
        "cover_crop",
        || egui::Id::unique("cover-crop-window"),
        "代表画像を読み込んでいます…",
        |app, ctx| {
            app.cover_crop_generation = 1249;
            app.cover_crop_dialog = Some(
                crate::ui_dialogs::cover_crop::CoverCropDialog::dialog_stability_fixture(
                    ctx, false,
                ),
            );
        },
    );
    crop.phases.push(phase(
        "Failed",
        "固定の検査エラー",
        |app, _| {
            app.cover_crop_dialog
                .as_mut()
                .unwrap()
                .dialog_stability_fail()
        },
        vec![
            Anchor::Widget(Role::Button, "  OK  "),
            Anchor::Widget(Role::Button, "キャンセル"),
        ],
    ));
    out.push(crop);
    // collections.rs:3870: inert state; no manager actions clicked.
    out.push(case(
        "collection_manager",
        "collection_manager",
        || egui::Id::unique("collection_manager"),
        "コレクションの管理",
        |app, _| app.dialog_stability_collection(0),
    ));
    // collections.rs:4457: synthetic name; no save/cancel.
    out.push(case(
        "collection_name",
        "collection_operation_modal",
        || egui::Id::unique("collection_name_modal"),
        "コレクションを作成",
        |app, _| app.dialog_stability_collection(1),
    ));
    // collections.rs:4492: synthetic ID; no delete/cancel.
    out.push(case(
        "collection_delete",
        "collection_operation_modal",
        || egui::Id::unique("collection_delete_modal"),
        "元のファイルやフォルダは削除しません。",
        |app, _| app.dialog_stability_collection(2),
    ));
    // collections.rs:5322: synthetic reference; no remove/cancel.
    out.push(case(
        "collection_remove",
        "collection_operation_modal",
        || egui::Id::unique("collection_remove_modal"),
        "元のファイルやフォルダは削除しません。",
        |app, _| app.dialog_stability_collection(3),
    ));
    // collections.rs:4730: fixed empty projection; no classification/thumbnail/save worker.
    out.push(case(
        "collection_reorder",
        "collection_reorder",
        || egui::Id::unique("collection_reorder_window"),
        "コレクション並べ替え: fixture",
        |app, _| app.dialog_stability_collection(4),
    ));
    // global_search_ui/everything/tests.rs:50: fake producer, never queries Everything.
    out.push(case(
        "everything_search",
        "everything_search",
        || egui::Id::unique("everything_search_progress"),
        "検索結果を準備しています…",
        |app, ctx| {
            let cancel = crate::global_search_ui::start_everything_for_test(app, ctx, "fixture");
            hold(ctx, "ds_everything", cancel);
        },
    ));
    // remote_ipc/ui.rs:4048: no service-control process or action button.
    out.push(case(
        "remote_connection",
        "remote_connection",
        || egui::Id::unique("remote_connection_dialog"),
        "リモート接続",
        |app, _| app.open_remote_connection_dialog(),
    ));
    // remote_ipc/ui.rs:3946: local in-memory session, no IPC server/connection.
    out.push(case(
        "remote_session",
        "remote_session",
        || egui::Id::unique("remote_session_modal"),
        "切断するとローカル操作へ戻ります。リモートは次の操作時に再接続できます。",
        |app, _| {
            let session = crate::remote_ipc::session::SessionHandle::new();
            session.acquire(mimageviewer_ipc::SessionAcquireRequest {
                client_id: "fixture".into(),
                peer: mimageviewer_ipc::SessionPeerInfo {
                    connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                    device_name: None,
                },
            });
            app.set_remote_session_handle(session);
        },
    ));
    // sidecar_restore.rs:24: held receive boundary, grace already elapsed.
    out.push(case(
        "sidecar_restore",
        "sidecar_restore",
        || App::sidecar_restore_modal_layer().id,
        "完了するまでこのままお待ちください。",
        sidecar,
    ));
    // tag_apply.rs:53: synthetic selected item; no submit/removal buttons clicked.
    out.push(case(
        "tag_apply",
        "tag_apply",
        || window("タグを付ける/外す"),
        "現在の選択タグ",
        |app, _| {
            seed_item(app);
            app.show_tag_apply = true;
        },
    ));
    // name_part.rs:335: name/owner snapshot only; search/copy/tag actions untouched.
    out.push(case(
        "name_part",
        "name_part",
        || egui::Id::unique("name_part_dialog"),
        "名前の一部を使う",
        |app, ctx| {
            seed_item(app);
            app.open_name_part_dialog(ctx, 0);
        },
    ));
    // ui_main.rs:13135: temporary root; manager commands untouched.
    out.push(case(
        "book_manager",
        "book_manager",
        || window("製本の管理"),
        "製本の管理",
        |app, _| {
            app.settings.book_root = Some(crate::data_dir::get().join("books"));
            app.book_shelf.snapshot = Some(Default::default());
            app.show_book_manager = true;
        },
    ));
    let mut reorder = case(
        "book_reorder",
        "book_reorder",
        || egui::Id::unique("book_reorder_window"),
        "選択 0 ページ",
        book_reorder,
    );
    // ui_main.rs:13532: empty temporary bookshelf has no alternate destination to select.
    reorder.choices.push(Choice::skip(
        Role::ComboBox,
        "移動先の本",
        "Empty temporary bookshelf has no destination",
    ));
    out.push(reorder);
    // agent_integration.rs:1201: synthetic confirmation/write channel; never writes a config.
    out.push(case(
        "agent_registration",
        "agent_registration",
        || egui::Id::unique("agent_registration_confirmation"),
        "AI アプリへの登録の確認",
        |app, ctx| app.dialog_stability_agent_registration(ctx, false),
    ));
    out.push(case(
        "agent_registration_writing",
        "agent_registration",
        || egui::Id::unique("agent_registration_confirmation"),
        "設定を書き換えています...",
        |app, ctx| app.dialog_stability_agent_registration(ctx, true),
    ));
    // external_tool.rs:3421: before_frame assembles fixed next-frame fixture, no launch path.
    let mut preparing = case(
        "external_tool_preparing",
        "external_tool_preparing",
        || egui::Id::unique("external_tool_preparing"),
        "外部ツール",
        |app, ctx| app.dialog_stability_external(ctx, 0),
    );
    preparing.before_frame = Some(|app, _| app.dialog_stability_hold_external_preparing());
    out.push(preparing);
    // external_tool.rs:3644: immutable synthetic confirmation; launch untouched.
    out.push(case(
        "external_tool_launch_confirmation",
        "external_tool_launch_confirmation",
        || egui::Id::unique("external_tool_launch_confirmation"),
        "複数の対象を外部ツールで開きますか？",
        |app, ctx| app.dialog_stability_external(ctx, 1),
    ));
    // external_tool.rs:3811: empty picker; no launch option can execute.
    out.push(case(
        "external_tool_picker",
        "external_tool_picker",
        || egui::Id::unique("external_tool_picker"),
        "外部ツールを選択",
        |app, ctx| app.dialog_stability_external(ctx, 2),
    ));
    // external_tool.rs:3722: both boundaries held; launch never authorized.
    out.push(case(
        "external_tool_materialize_progress",
        "external_tool_materialize_progress",
        || egui::Id::unique("external_tool_materialize_progress"),
        "外部ツールへ渡すファイルを準備中",
        |app, ctx| app.dialog_stability_external(ctx, 3),
    ));
    // rename_migration_recovery.rs:25: synthetic parse error; no journal read/retry/quarantine.
    out.push(case(
        "rename_migration_recovery",
        "rename_migration_recovery",
        || egui::Id::unique("rename_migration_recovery_dialog"),
        "名前変更の復旧記録",
        rename_recovery,
    ));
    // clipboard_capture.rs:261: display-only image/session; no fetch/save/network job.
    let mut clipboard = case(
        "clipboard_capture_selection",
        "clipboard_capture_selection",
        || egui::Id::unique("clipboard-capture-selection"),
        "出どころ: example.invalid",
        |app, ctx| app.dialog_stability_clipboard(ctx, false),
    );
    // clipboard_capture.rs:530: toggles local cell.selected only; Save untouched.
    clipboard
        .choices
        .push(Choice::click(Role::CheckBox, "1200 × 900"));
    // The choice above deselects the sole image. Restore the explicit one-image
    // premise before comparing the identical save label across Saving.
    clipboard.phases.push(phase(
        "one image selected",
        "選んだ 1 枚を保存",
        |app, ctx| app.dialog_stability_clipboard(ctx, false),
        vec![Anchor::Widget(Role::Button, "閉じる")],
    ));
    clipboard.phases.last_mut().unwrap().exercise_choices = false;
    let mut clipboard_saving = phase(
        "Saving",
        "保存中: 0 / 1 枚",
        |app, ctx| app.dialog_stability_clipboard(ctx, true),
        vec![
            Anchor::Widget(Role::Button, "選んだ 1 枚を保存"),
            Anchor::Widget(Role::Button, "閉じる"),
        ],
    );
    clipboard_saving.expect_disabled = Some("選んだ 1 枚を保存");
    clipboard_saving.condition = Some(|_, snapshot| {
        ["選んだ 1 枚を保存", "閉じる"].iter().all(|label| {
            snapshot.widgets.iter().any(|widget| {
                widget.role == Role::Button && widget.text == *label && !widget.enabled
            })
        })
    });
    clipboard.phases.push(clipboard_saving);
    out.push(clipboard);
    out.extend(extra_cases());
    out.extend(reasonless_cases());
    out.push(previous_run_case());
    out
}

fn extra_cases() -> Vec<Case> {
    let mut board = case(
        "ref_board_settings",
        "ref_board_settings",
        || window("付箋ボードの設定"),
        "付箋ボードの設定",
        |app, _| app.open_ref_board_settings(),
    );
    for row in [
        "メニュー",
        "付箋を出す / 隠す",
        "範囲を取り込む",
        "見るだけ / 動かせる",
        "前のボード",
        "次のボード",
    ] {
        let label = |suffix: &str| -> &'static str {
            Box::leak(format!("{row} {suffix}").into_boxed_str())
        };
        // ref_board_settings.rs:472: draft.enabled only; OK never clicked, no hotkey registration.
        board
            .choices
            .push(Choice::click(Role::CheckBox, label("有効")));
        for modifier in ["Ctrl", "Shift", "Alt"] {
            // ref_board_settings.rs:499,550: draft chord only; invalid combinations disabled by product.
            board
                .choices
                .push(Choice::click(Role::CheckBox, label(modifier)));
        }
        // ref_board_settings.rs:509: draft key only, no service call until OK.
        // ref_board/hotkey.rs:96 accepts unmodified F1; F1/F2 let
        // the remaining Alt checkbox be turned off after Ctrl and Shift.
        board
            .choices
            .push(Choice::combo(label("キー"), &["F1", "F2"]));
    }
    // ref_board_settings.rs:399: local appearance draft only, never published.
    board
        .choices
        .push(Choice::click(Role::CheckBox, "付箋に枠を表示する"));
    // ref_board_settings.rs:169: local history draft; no save/folder action clicked.
    board.choices.push(Choice::click(
        Role::CheckBox,
        "元ファイルのない画像 (貼り付け・範囲の取り込み) を履歴フォルダに保存する",
    ));
    let mut out = vec![board];
    // cache_manager.rs:161: confirmation only; Delete/Cancel untouched.
    out.push(case(
        "cache_manager_delete_confirm",
        "cache_manager",
        || window("キャッシュの全削除"),
        "キャッシュの全削除",
        |app, _| {
            app.show_cache_manager = true;
            app.cache_manager_confirm_delete_all = true;
        },
    ));
    // archive_cache_manager.rs:205: confirmation only; Delete/Cancel untouched.
    out.push(case(
        "archive_cache_delete_confirm",
        "archive_cache_manager",
        || window("アーカイブキャッシュの全削除"),
        "すべての変換済みアーカイブキャッシュを削除します。",
        |app, _| {
            app.show_archive_cache_manager = true;
            app.archive_cache_rows = Some(vec![]);
            app.archive_cache_confirm_delete_all = true;
        },
    ));
    // archive_cache_manager.rs:173: confirmation only; Delete/Cancel untouched.
    out.push(case(
        "epub_cache_delete_confirm",
        "epub_cache_manager",
        || window("EPUB の変換結果をすべて削除"),
        "元の EPUB は残ります。再度読むには変換が必要です。",
        |app, _| {
            app.show_epub_cache_manager = true;
            app.epub_cache_rows = Some(vec![]);
            app.epub_cache_confirm_delete_all = true;
        },
    ));
    // ui_main.rs:13183: parent temporary root; deletion never invoked.
    out.push(case(
        "book_manager_delete_confirm",
        "book_manager",
        || egui::Id::unique("book_manager_delete_confirm_modal"),
        "本を削除",
        |app, _| {
            app.settings.book_root = Some(crate::data_dir::get().join("books"));
            app.book_shelf.snapshot = Some(Default::default());
            app.show_book_manager = true;
            app.book_manager_delete_confirm = Some(crate::ui_main::BookManagerDeleteConfirm::new(
                &app.book_root_path(),
                "fixture".into(),
            ));
        },
    ));
    // favorites_editor.rs:1228: held refresh receiver, no scan/delete/index worker.
    out.push(case(
        "favorite_delete_confirm",
        "favorites_editor",
        || egui::Id::unique("favorite_delete_confirm_modal"),
        "お気に入りを削除",
        |app, ctx| {
            let (tx, rx) = std::sync::mpsc::channel();
            hold(ctx, "ds_favorites", tx);
            app.favorites_index_refresh_rx = Some(rx);
            app.favorites_index_count_cache = Some((std::time::Instant::now(), Default::default()));
            app.favorites_index_size_cache = Some(Default::default());
            let favorite =
                crate::settings::FavoriteEntry::new("fixture".into(), display_path("favorite"));
            app.favorite_delete_confirm = Some(vec![favorite.id]);
            app.settings.favorites = vec![favorite];
            app.show_favorites_editor = true;
        },
    ));
    // smart_folder_editor.rs:970: manager draft + synthetic definition; Delete/Cancel untouched.
    out.push(case(
        "smart_folder_delete_confirm",
        "smart_folder_editor",
        || egui::Id::unique("smart_folder_delete_confirm"),
        "スマートフォルダを削除",
        |app, _| {
            let definition = crate::settings::SmartFolderDefinition::new("fixture");
            let id = definition.id;
            app.settings.smart_folders = vec![definition];
            app.open_smart_folder_manager(Some(id));
            app.smart_folder_delete_confirm = Some(id);
        },
    ));
    // remote_ipc/ui.rs:4606: confirmation state, no secret rotation or service task.
    out.push(case(
        "remote_logout_all_confirm",
        "remote_connection",
        || egui::Id::unique("remote_logout_all_confirm"),
        "すべての端末をログアウト",
        |app, _| app.dialog_stability_remote_logout(),
    ));
    // collections.rs:4568: fixed empty import preview, no file read or registration.
    out.push(case(
        "collection_import_preview",
        "collection_operation_modal",
        || egui::Id::unique("collection_import_preview_modal"),
        "インポート内容の確認",
        |app, _| app.dialog_stability_collection_import(),
    ));
    // collections.rs:4168: retained snapshot channel; no actor/export/filesystem task.
    let mut status = case(
        "collection_operation_status",
        "collection_operation_modal",
        || egui::Id::unique("collection_detached_operation_status"),
        "コレクション",
        |app, ctx| app.dialog_stability_collection_status(ctx),
    );
    status.reason = None;
    out.push(status);
    // ui_composition_editor.rs:269: fixed display DTO child; never choose destructive action.
    out.push(case(
        "composition_remove_confirm",
        "book_composition_editor",
        || egui::Id::unique(("book-composition-editor", 1249_u64)).with("confirmation"),
        "構成を解除しますか",
        |app, _| app.dialog_stability_composition_confirmation(true),
    ));
    out.push(case(
        "composition_reload_confirm",
        "book_composition_editor",
        || egui::Id::unique(("book-composition-editor", 1249_u64)).with("confirmation"),
        "ページを読み直しますか",
        |app, _| app.dialog_stability_composition_confirmation(false),
    ));
    // agent_integration.rs:1159: direct failed detection prevents any filesystem scan.
    let mut agent = case(
        "agent_integration",
        "agent_registration",
        || egui::Id::unique("agent_integration_dialog"),
        "許可の範囲",
        |app, _| app.dialog_stability_agent_main(),
    );
    agent.reason = None;
    // agent_integration.rs:1018,draw_permission: changing the combo commits settings immediately.
    agent.choices.push(Choice::skip(
        Role::ComboBox,
        "許可の範囲",
        "Permission changes immediately commit settings and start the permission saver",
    ));
    for text in [
        "縮小画像を AI に見せる",
        "撮影位置 (GPS) を AI に見せる",
        "画像の横のファイル (JSON・TXT) の中身を AI に見せる",
        "AI 説明文を AI に見せる",
        "AI が付けたタグを AI に見せる",
        "文字起こしを AI に見せる",
        "今開いている場所を AI に見せる",
        "設定の確認と変更を AI に任せる",
    ] {
        // agent_integration.rs:531-570,1018: every exposure checkbox immediately commits settings.
        agent.choices.push(Choice::skip(
            Role::CheckBox,
            text,
            "Exposure checkbox immediately commits settings and starts the permission saver",
        ));
    }
    out.push(agent);
    out
}

pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    (
        "transcript_modal",
        &["transcript_delete", "asr_setup", "asr_unsupported"],
    ),
    ("auto_tag_remove", &["auto_tag_remove"]),
    ("auto_tag_model", &["tagger_setup", "tagger_remove_confirm"]),
    ("stats", &["stats"]),
    ("smart_folder_create_name", &["smart_folder_create_name"]),
    ("smart_folder_rule_draft", &["smart_folder_rule_draft"]),
    ("open_folder", &["open_folder"]),
    (
        "settings_boot_problem_notice",
        &["settings_boot_incompatible", "settings_boot_unreadable"],
    ),
    (
        "mouse_nav_migration_prompt",
        &["mouse_nav_migration_prompt"],
    ),
    ("whats_new", &["whats_new"]),
    ("network_data_dir_notice", &["network_data_dir_notice"]),
    ("context_shortcuts_help", &["context_shortcuts_help"]),
    ("toolbar_reset_confirm", &["toolbar_reset_confirm"]),
    ("quick_folder_missing", &["quick_folder_missing"]),
    ("origin_missing", &["origin1345_missing"]),
    (
        "cache_manager",
        &["cache_manager", "cache_manager_delete_confirm"],
    ),
    ("ref_board_manager", &["ref_board_manager"]),
    (
        "archive_cache_manager",
        &["archive_cache_manager", "archive_cache_delete_confirm"],
    ),
    (
        "epub_cache_manager",
        &["epub_cache_manager", "epub_cache_delete_confirm"],
    ),
    ("metadata_cleanup", &["metadata_cleanup"]),
    (
        "image_folder_zip",
        &["image_folder_zip", "image_folder_zip_result"],
    ),
    (
        "book_composition_editor",
        &[
            "book_composition_editor",
            "composition_remove_confirm",
            "composition_reload_confirm",
        ],
    ),
    ("cover_crop", &["cover_crop"]),
    ("collection_manager", &["collection_manager"]),
    (
        "collection_operation_modal",
        &[
            "collection_name",
            "collection_delete",
            "collection_remove",
            "collection_import_preview",
        ],
    ),
    ("collection_reorder", &["collection_reorder"]),
    ("everything_search", &["everything_search"]),
    (
        "remote_connection",
        &["remote_connection", "remote_logout_all_confirm"],
    ),
    ("remote_session", &["remote_session"]),
    ("sidecar_restore", &["sidecar_restore"]),
    ("tag_apply", &["tag_apply"]),
    ("name_part", &["name_part"]),
    (
        "book_manager",
        &["book_manager", "book_manager_delete_confirm"],
    ),
    ("book_reorder", &["book_reorder"]),
    (
        "agent_registration",
        &["agent_registration", "agent_registration_writing"],
    ),
    ("external_tool_preparing", &["external_tool_preparing"]),
    (
        "external_tool_launch_confirmation",
        &["external_tool_launch_confirmation"],
    ),
    ("external_tool_picker", &["external_tool_picker"]),
    (
        "external_tool_materialize_progress",
        &["external_tool_materialize_progress"],
    ),
    ("rename_migration_recovery", &["rename_migration_recovery"]),
    (
        "clipboard_capture_selection",
        &["clipboard_capture_selection"],
    ),
    ("ref_board_settings", &["ref_board_settings"]),
    ("favorites_editor", &["favorite_delete_confirm"]),
    ("smart_folder_editor", &["smart_folder_delete_confirm"]),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];

#[test]
fn dialog_stability_transcript_delete() {
    super::run("transcript_delete");
}

#[test]
fn dialog_stability_auto_tag_remove() {
    super::run("auto_tag_remove");
}

#[test]
fn dialog_stability_asr_setup() {
    super::run("asr_setup");
}

#[test]
fn dialog_stability_asr_unsupported() {
    super::run("asr_unsupported");
}

#[test]
fn dialog_stability_tagger_setup() {
    super::run("tagger_setup");
}

#[test]
fn dialog_stability_tagger_remove_confirm() {
    super::run("tagger_remove_confirm");
}

#[test]
fn dialog_stability_stats() {
    super::run("stats");
}

#[test]
fn dialog_stability_smart_folder_create_name() {
    super::run("smart_folder_create_name");
}

#[test]
fn dialog_stability_smart_folder_rule_draft() {
    super::run("smart_folder_rule_draft");
}

#[test]
fn dialog_stability_open_folder() {
    super::run("open_folder");
}

#[test]
fn dialog_stability_settings_boot_incompatible() {
    super::run("settings_boot_incompatible");
}

#[test]
fn dialog_stability_settings_boot_unreadable() {
    super::run("settings_boot_unreadable");
}

#[test]
fn dialog_stability_mouse_nav_migration_prompt() {
    super::run("mouse_nav_migration_prompt");
}

#[test]
fn dialog_stability_whats_new() {
    super::run("whats_new");
}

#[test]
fn dialog_stability_network_data_dir_notice() {
    super::run("network_data_dir_notice");
}

#[test]
fn dialog_stability_context_shortcuts_help() {
    super::run("context_shortcuts_help");
}

#[test]
fn dialog_stability_toolbar_reset_confirm() {
    super::run("toolbar_reset_confirm");
}

#[test]
fn dialog_stability_quick_folder_missing() {
    super::run("quick_folder_missing");
}

#[test]
fn dialog_stability_cache_manager() {
    super::run("cache_manager");
}

#[test]
fn dialog_stability_ref_board_manager() {
    super::run("ref_board_manager");
}

#[test]
fn dialog_stability_archive_cache_manager() {
    super::run("archive_cache_manager");
}

#[test]
fn dialog_stability_stem_1406_cache_manager() {
    super::run("stem_1406_cache_manager");
}

#[test]
fn dialog_stability_stem_1406_cache_confirm() {
    super::run("stem_1406_cache_confirm");
}

#[test]
fn dialog_stability_stem_1406_model_confirm() {
    super::run("stem_1406_model_confirm");
}

#[test]
fn dialog_stability_epub_cache_manager() {
    super::run("epub_cache_manager");
}

#[test]
fn dialog_stability_metadata_cleanup() {
    super::run("metadata_cleanup");
}

#[test]
fn dialog_stability_image_folder_zip() {
    super::run("image_folder_zip");
}

#[test]
fn dialog_stability_image_folder_zip_result() {
    super::run("image_folder_zip_result");
}

#[test]
fn dialog_stability_book_composition_editor() {
    super::run("book_composition_editor");
}

#[test]
fn dialog_stability_cover_crop() {
    super::run("cover_crop");
}

#[test]
fn dialog_stability_collection_manager() {
    super::run("collection_manager");
}

#[test]
fn dialog_stability_collection_name() {
    super::run("collection_name");
}

#[test]
fn dialog_stability_collection_delete() {
    super::run("collection_delete");
}

#[test]
fn dialog_stability_collection_remove() {
    super::run("collection_remove");
}

#[test]
fn dialog_stability_collection_reorder() {
    super::run("collection_reorder");
}

#[test]
fn dialog_stability_everything_search() {
    super::run("everything_search");
}

#[test]
fn dialog_stability_remote_connection() {
    super::run("remote_connection");
}

#[test]
fn dialog_stability_remote_session() {
    super::run("remote_session");
}

#[test]
fn dialog_stability_sidecar_restore() {
    super::run("sidecar_restore");
}

#[test]
fn dialog_stability_tag_apply() {
    super::run("tag_apply");
}

#[test]
fn dialog_stability_name_part() {
    super::run("name_part");
}

#[test]
fn dialog_stability_book_manager() {
    super::run("book_manager");
}

#[test]
fn dialog_stability_book_reorder() {
    super::run("book_reorder");
}

#[test]
fn dialog_stability_agent_registration() {
    super::run("agent_registration");
}

#[test]
fn dialog_stability_agent_registration_writing() {
    super::run("agent_registration_writing");
}

#[test]
fn dialog_stability_external_tool_preparing() {
    super::run("external_tool_preparing");
}

#[test]
fn dialog_stability_external_tool_launch_confirmation() {
    super::run("external_tool_launch_confirmation");
}

#[test]
fn dialog_stability_external_tool_picker() {
    super::run("external_tool_picker");
}

#[test]
fn dialog_stability_external_tool_materialize_progress() {
    super::run("external_tool_materialize_progress");
}

#[test]
fn dialog_stability_rename_migration_recovery() {
    super::run("rename_migration_recovery");
}

#[test]
fn dialog_stability_clipboard_capture_selection() {
    super::run("clipboard_capture_selection");
}

#[test]
fn dialog_stability_ref_board_settings() {
    super::run("ref_board_settings");
}

#[test]
fn dialog_stability_cache_manager_delete_confirm() {
    super::run("cache_manager_delete_confirm");
}

#[test]
fn dialog_stability_archive_cache_delete_confirm() {
    super::run("archive_cache_delete_confirm");
}

#[test]
fn dialog_stability_epub_cache_delete_confirm() {
    super::run("epub_cache_delete_confirm");
}

#[test]
fn dialog_stability_book_manager_delete_confirm() {
    super::run("book_manager_delete_confirm");
}

#[test]
fn dialog_stability_favorite_delete_confirm() {
    super::run("favorite_delete_confirm");
}

#[test]
fn dialog_stability_smart_folder_delete_confirm() {
    super::run("smart_folder_delete_confirm");
}

#[test]
fn dialog_stability_remote_logout_all_confirm() {
    super::run("remote_logout_all_confirm");
}

#[test]
fn dialog_stability_collection_import_preview() {
    super::run("collection_import_preview");
}

#[test]
fn dialog_stability_collection_operation_status() {
    super::run("collection_operation_status");
}

#[test]
fn dialog_stability_composition_remove_confirm() {
    super::run("composition_remove_confirm");
}

#[test]
fn dialog_stability_composition_reload_confirm() {
    super::run("composition_reload_confirm");
}

#[test]
fn dialog_stability_agent_integration() {
    super::run("agent_integration");
}

fn reasonless_cases() -> Vec<Case> {
    // auto_tag_job.rs:110: channel-only worker with one fixed in-flight item; no commands sent.
    let mut tags = case(
        "auto_tag_progress",
        "",
        || egui::Id::unique("auto_tag_job_progress"),
        "0 / 1 件",
        |app, ctx| app.dialog_stability_auto_tag_progress(ctx),
    );
    tags.reason = None;
    // auto_tag_job.rs:started_at is fixture time, reset before every frame to keep elapsed fixed.
    tags.before_frame = Some(|app, _| app.dialog_stability_auto_tag_clock());
    // caption_job.rs:580: channel-only worker, no model, file read or write.
    let mut caption = case(
        "caption_progress",
        "",
        || egui::Id::unique("caption_job_progress"),
        "0 / 1 件",
        |app, ctx| app.dialog_stability_caption_progress(ctx),
    );
    caption.reason = None;
    // caption_job.rs:started_at belongs to this fixture and does not control worker completion.
    caption.before_frame = Some(|app, _| app.dialog_stability_caption_clock());
    // transcript_job.rs:444: fixed current item, retained event sender; no ASR process.
    let mut transcript = case(
        "transcript_progress",
        "",
        // transcript_job.rs:464 has an explicit ID, independent of its title.
        || egui::Id::unique("transcript_job_progress"),
        "0 / 1 件",
        |app, ctx| app.dialog_stability_transcript_progress(ctx),
    );
    transcript.reason = None;
    // video_upscale.rs:325: empty queue, no registration or task execution.
    let mut tasks = case(
        "video_upscale_tasks",
        "",
        || egui::Id::unique("video_upscale_tasks_window"),
        "アップスケールタスクはありません。",
        |app, _| app.show_video_upscale_tasks = true,
    );
    tasks.reason = None;
    // trt_install.rs:341: fixed confirmation; Start/Cancel never clicked, no GPU probe/download.
    let mut trt = case(
        "trt_install",
        "",
        || egui::Id::unique("trt_install_dialog"),
        "TensorRT 高速化パックのインストール",
        |app, _| {
            app.trt_install_state = Some(
                crate::ui_dialogs::trt_install::TrtInstallState::dialog_stability_fixture(false),
            )
        },
    );
    trt.reason = None;
    trt.phases.push(phase(
        "Running",
        "取得するファイルを確認しています",
        |app, _| {
            app.trt_install_state = Some(
                crate::ui_dialogs::trt_install::TrtInstallState::dialog_stability_fixture(true),
            )
        },
        vec![Anchor::None(
            "Cancel follows the shorter running body; Start is gone",
        )],
    ));
    // vst3_manager.rs:115: existing disabled bridge displays guidance only; no plugin/process loaded.
    let mut vst = case(
        "vst3_manager",
        "",
        || egui::Id::unique("vst3-playback-panel"),
        "VST3",
        |app, _| app.show_vst3_manager = true,
    );
    vst.reason = None;
    vec![tags, caption, transcript, tasks, trt, vst]
}

#[test]
fn dialog_stability_auto_tag_progress() {
    super::run("auto_tag_progress");
}
#[test]
fn dialog_stability_caption_progress() {
    super::run("caption_progress");
}
#[test]
fn dialog_stability_transcript_progress() {
    super::run("transcript_progress");
}
#[test]
fn dialog_stability_video_upscale_tasks() {
    super::run("video_upscale_tasks");
}
#[test]
fn dialog_stability_trt_install() {
    super::run("trt_install");
}
#[test]
fn dialog_stability_vst3_manager() {
    super::run("vst3_manager");
}

fn previous_run_case() -> Case {
    // previous_run_notice.rs:49: immutable report only; no writer, device query or log reader.
    let mut notice = case(
        "previous_run_notice",
        "",
        || egui::Id::unique("previous_run_notice"),
        "前回の終了について",
        |app, _| {
            app.window_visible = true;
            app.previous_run_notice = crate::app::previous_run_notice::PreviousRunNotice::Visible(
                crate::previous_run_diagnostics::PreviousRunReport::from_sections(
                    "fixture summary".into(),
                    "fixture detail line\n".repeat(80),
                ),
            );
        },
    );
    notice.reason = None;
    // ui_previous_run_notice.rs:143: toggles local collapse memory; Copy/Close never clicked.
    notice
        .choices
        .push(Choice::click(Role::DisclosureTriangle, "詳細（報告用）"));
    notice
}
#[test]
fn dialog_stability_previous_run_notice() {
    super::run("previous_run_notice");
}

#[test]
fn dialog_stability_origin1345_missing() {
    super::run("origin1345_missing");
}
