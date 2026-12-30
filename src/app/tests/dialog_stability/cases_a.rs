//! Audited, inert fixtures for the first group of real App dialog frames.
use super::*;
use egui::accesskit::Role;

fn case(
    name: &'static str,
    reason: &'static str,
    area: fn() -> egui::Id,
    marker: &'static str,
    open: fn(&mut App, &egui::Context),
    ready: fn(&App) -> bool,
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
        reason: Some(reason),
        area,
        marker,
        open,
        ready,
        choices: Vec::new(),
        phases: Vec::new(),
    }
}

fn choice(role: Role, text: &'static str, action: ChoiceAction) -> Choice {
    Choice {
        role,
        text,
        occurrence: 0,
        action,
    }
}

fn help_open(app: &mut App, ctx: &egui::Context) {
    // src/help_ask.rs:497 test_window builds channels only; open() would start a session.
    let (mut window, _commands, events, _lifetime) = crate::help_ask::test_window(None);
    window.phase = crate::help_ask::HelpAskPhase::Idle;
    window.mode = crate::help_ask::Mode::Chat;
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("dialog_stability_help_events"), events));
    app.help_ask = Some(window);
    // src/ui_dialogs/help_ask.rs:98,256,281: empty submit, close and external links are never pressed.
}

fn help_thinking(app: &mut App, _: &egui::Context) {
    app.help_ask.as_mut().unwrap().phase = crate::help_ask::HelpAskPhase::Working { request_id: 1 };
}

fn help_answer(app: &mut App, _: &egui::Context) {
    let window = app.help_ask.as_mut().unwrap();
    window.phase = crate::help_ask::HelpAskPhase::Idle;
    window.last_result = Some(crate::help_ask::HelpAskResult {
        answer: Some("検査用の回答です。マニュアルを参照してください。".into()),
        status: crate::help_ask::AnswerStatus::Answer,
        ..Default::default()
    });
}

fn restore_open(app: &mut App, long: bool) {
    use crate::ui_dialogs::content_restore::{ContentRestoreUiRow, ContentRestoreUiSource};
    // src/app/content_identity_restore.rs:287 / src/ui_dialogs/content_restore.rs:366: drawing
    // mutates UI rows only; restore/close handlers (which can save settings) are never invoked.
    let rows = (0..if long { 80 } else { 2 })
        .map(|index| ContentRestoreUiRow {
            file_name: if long {
                "復元候補.png"
            } else if index == 0 {
                "候補 A.png"
            } else {
                "候補 B.png"
            }
            .into(),
            selected: true,
            source_index: 0,
            sources: if long {
                vec![ContentRestoreUiSource {
                    path: "source.png".into(),
                    source_exists: true,
                }]
            } else {
                vec![
                    ContentRestoreUiSource {
                        path: "source-a.png".into(),
                        source_exists: true,
                    },
                    ContentRestoreUiSource {
                        path: "source-b.png".into(),
                        source_exists: true,
                    },
                ]
            },
        })
        .collect();
    app.content_restore_prompt = Some(
        crate::app::content_identity_restore::ContentRestorePrompt::dialog_stability_fixture(rows),
    );
}

fn folder_open(app: &mut App, ctx: &egui::Context) {
    // src/app/folder_targets.rs:246 request_folder_targets spawns traversal; bypass it.
    app.folder_target_request = Some(Box::new(
        crate::app::folder_targets::FolderTargetRequest::dialog_stability_fixture(ctx, false),
    ));
    // src/app/folder_targets.rs:344,456: Start dispatches AI work; all action buttons remain untouched.
}

fn folder_confirm(app: &mut App, ctx: &egui::Context) {
    app.folder_target_request = Some(Box::new(
        crate::app::folder_targets::FolderTargetRequest::dialog_stability_fixture(ctx, true),
    ));
}

fn caption_open(app: &mut App, ctx: &egui::Context) {
    use crate::ui_dialogs::caption_delete::CaptionDeleteState;
    // src/ui_dialogs/caption_delete.rs:100 request_delete_ai_captions starts DB work; bypass it.
    let (tx, rx) = std::sync::mpsc::channel();
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("dialog_stability_caption_count"), tx));
    app.caption_delete = Some(CaptionDeleteState::Counting { rx, hold: None });
    // src/ui_dialogs/caption_delete.rs:190,281: Delete starts a real write; no action button is clicked.
}

fn caption_confirm(app: &mut App, _: &egui::Context) {
    app.caption_delete = Some(
        crate::ui_dialogs::caption_delete::CaptionDeleteState::Confirm {
            hold: None,
            keys: vec!["dialog-stability-key".into()],
            ok: 1,
            failed: 0,
            recreate: false,
        },
    );
}

fn video_open(app: &mut App, ctx: &egui::Context) {
    // src/ui_dialogs/video_upscale.rs:105 starts preflight; constructing the state starts nothing.
    let (tx, rx) = std::sync::mpsc::channel();
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("dialog_stability_video_probe"), tx));
    app.video_upscale = Some(crate::ui_dialogs::video_upscale::VideoUpscaleState {
        source_path: "dialog-stability-video.mp4".into(),
        options: Default::default(),
        preflight: None,
        phase: crate::ui_dialogs::video_upscale::VideoUpscalePhase::Probing,
        rx,
    });
    // src/ui_dialogs/video_upscale.rs:281,505: registering can persist/start work; never click it.
}

fn video_configure(app: &mut App, _: &egui::Context) {
    use crate::video::upscale::job::{VideoInfo, VideoUpscalePreflight};
    let state = app.video_upscale.as_mut().unwrap();
    state.phase = crate::ui_dialogs::video_upscale::VideoUpscalePhase::Configure;
    state.preflight = Some(VideoUpscalePreflight {
        source_path: state.source_path.clone(),
        output_path: "dialog-stability-output.mp4".into(),
        sidecar_path: "dialog-stability-output.json".into(),
        info: VideoInfo {
            width: 320,
            height: 180,
            fps_num: 30,
            fps_den: 1,
            source_time_base: crate::video::upscale::manifest::TimeBase::new(1, 30),
            estimated_frames: Some(300),
            duration_secs: Some(10.0),
        },
        output_exists: false,
        work_dir_conflict: None,
    });
}

fn thumb_open(app: &mut App, _: &egui::Context) {
    // src/ui_dialogs/thumb_quality.rs:308 existing headless fixture: CPU image, no loader/texture.
    app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
    app.tq.show = true;
    app.tq.sample = Some(std::sync::Arc::new(image::DynamicImage::new_rgba8(16, 9)));
    app.tq.sample_display_name = Some("dialog-stability.png".into());
    app.tq.sample_original_size = 144;
    // src/ui_dialogs/thumb_quality.rs:136,150,973: sliders reencode on edit; they are not selection
    // controls and are never edited. Preview/Apply/Close buttons (126,158,793) are never pressed.
}

pub(super) fn cases() -> Vec<Case> {
    let mut help = case(
        "help_ask",
        "help_ask",
        || egui::Id::unique("help_ask_window"),
        "知りたいことを書いてください",
        help_open,
        |app| app.help_ask.is_some(),
    );
    help.phases = vec![
        Phase {
            condition: None,
            idle_frames: 0,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
            name: "Thinking",
            allow_width: None,
            exercise_choices: true,
            marker: "マニュアルから答えを作っています…",
            apply: help_thinking,
            anchors: vec![
                Anchor::Widget(Role::Label, "知りたいことを書いてください"),
                Anchor::Widget(Role::Button, "閉じる"),
            ],
        },
        Phase {
            condition: None,
            idle_frames: 0,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
            name: "Answer",
            allow_width: None,
            exercise_choices: true,
            marker: "検査用の回答です。マニュアルを参照してください。",
            apply: help_answer,
            anchors: vec![
                Anchor::Widget(Role::Label, "知りたいことを書いてください"),
                Anchor::Widget(Role::Button, "閉じる"),
            ],
        },
    ];

    let mut restore_long = case(
        "content_restore_overflow",
        "content_restore",
        || egui::Id::unique("content_restore_modal"),
        "編集内容の復元",
        |app, _| restore_open(app, true),
        |app| app.content_restore_prompt.is_some(),
    );
    // src/ui_dialogs/content_restore.rs:325: inert row checkbox, deliberately idle overflow case.
    restore_long.choices = (0..80)
        .map(|occurrence| Choice {
            role: Role::CheckBox,
            text: "復元候補.png",
            occurrence,
            action: ChoiceAction::Skip(
                "overflow idle case; row choices exercised in content_restore_choices",
            ),
        })
        .collect();
    // src/ui_dialogs/content_restore.rs:278: toggles prompt bool only, held idle in this case.
    restore_long.choices.push(choice(
        Role::CheckBox,
        "次から確認しない (環境設定で元に戻せます)",
        ChoiceAction::Skip(
            "overflow idle case; footer choice exercised in content_restore_choices",
        ),
    ));

    let mut restore_short = case(
        "content_restore_choices",
        "content_restore",
        || egui::Id::unique("content_restore_modal"),
        "編集内容の復元",
        |app, _| restore_open(app, false),
        |app| app.content_restore_prompt.is_some(),
    );
    restore_short.choices = vec![
        // src/ui_dialogs/content_restore.rs:325: writes only row.selected.
        choice(Role::CheckBox, "候補 A.png", ChoiceAction::Click),
        // src/ui_dialogs/content_restore.rs:325: writes only row.selected.
        choice(Role::CheckBox, "候補 B.png", ChoiceAction::Click),
        // src/ui_dialogs/content_restore.rs:278: writes only dont_ask_again; never close/restore.
        choice(
            Role::CheckBox,
            "次から確認しない (環境設定で元に戻せます)",
            ChoiceAction::Click,
        ),
        // src/ui_dialogs/content_restore.rs:339-354: popup writes only row.source_index.
        choice(
            Role::ComboBox,
            "(unnamed ComboBox)",
            ChoiceAction::Combo(&[
                "source-b.png (コピー元は残っています)",
                "source-a.png (コピー元は残っています)",
            ]),
        ),
        // src/ui_dialogs/content_restore.rs:339-354: second row has the same inert candidates.
        Choice {
            role: Role::ComboBox,
            text: "(unnamed ComboBox)",
            occurrence: 1,
            action: ChoiceAction::Combo(&[
                "source-b.png (コピー元は残っています)",
                "source-a.png (コピー元は残っています)",
            ]),
        },
    ];

    let mut folder = case(
        "folder_targets",
        "folder_targets",
        || egui::Id::unique("ai_folder_targets"),
        "フォルダの中を数えています",
        folder_open,
        |app| app.folder_target_request.is_some(),
    );
    folder.phases = vec![Phase {
        condition: None,
        idle_frames: 0,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
        allow_width: None,
        exercise_choices: true,
        name: "Confirm",
        marker: "既にタグがある画像は飛ばします。動画・音声は対象外です。",
        apply: folder_confirm,
        anchors: vec![Anchor::Row(Role::Button, "中止", "タグを付ける")],
    }];

    let mut caption = case(
        "caption_delete",
        "caption_delete",
        // caption_delete.rs:249 uses the Window title without an explicit ID.
        || window("AI 説明文の削除"),
        "AI 説明文を数えています…",
        caption_open,
        |app| app.caption_delete.is_some(),
    );
    caption.phases = vec![Phase {
        condition: None,
        idle_frames: 0,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
        allow_width: None,
        exercise_choices: true,
        name: "Confirm",
        marker: "AI 説明文を 1 件削除します。この操作は元に戻せません。",
        apply: caption_confirm,
        anchors: vec![Anchor::Footer(Role::Button, "キャンセル")],
    }];

    let mut video = case(
        "video_upscale",
        "video_upscale",
        || egui::Id::unique("video_upscale_register_dialog"),
        "動画情報を確認しています...",
        video_open,
        |app| app.video_upscale.is_some(),
    );
    video.phases = vec![Phase {
        condition: None,
        idle_frames: 0,
        expect_disabled: None,
        input: None,
        expect_visible: None,
        scroll_before: None,
        reveal: Vec::new(),
        allow_width: None,
        exercise_choices: true,
        name: "Configure",
        marker: "音声は最終出力時に元動画からコピーします。",
        apply: video_configure,
        anchors: vec![Anchor::Widget(
            Role::Label,
            "入力: dialog-stability-video.mp4",
        )],
    }];
    let mut video_choices = case(
        "video_upscale_choices",
        "video_upscale",
        || egui::Id::unique("video_upscale_register_dialog"),
        "音声は最終出力時に元動画からコピーします。",
        |app, ctx| {
            video_open(app, ctx);
            video_configure(app, ctx);
        },
        |app| app.video_upscale.is_some(),
    );
    let video_options = || {
        vec![
            // src/ui_dialogs/video_upscale.rs:1165: selection changes local scale, copied to state at 309.
            choice(Role::Button, "2x", ChoiceAction::Click),
            // src/ui_dialogs/video_upscale.rs:1166: selection changes local scale only.
            choice(Role::Button, "4x", ChoiceAction::Click),
            // src/ui_dialogs/video_upscale.rs:1168-1194: quality remains in modal state, no worker call.
            choice(
                Role::ComboBox,
                "圧縮率",
                ChoiceAction::Combo(&["1 最高品質", "2 高品質", "3 標準", "4 小さめ", "5 最小"]),
            ),
            // src/ui_dialogs/video_upscale.rs:1197,309: toggles modal option only; registration is not pressed.
            choice(
                Role::CheckBox,
                "既存の出力ファイルを上書き",
                ChoiceAction::Click,
            ),
        ]
    };
    video.choices = video_options();
    video_choices.choices = video_options();

    let thumb = case(
        "thumb_quality",
        "thumb_quality",
        // ui_dialogs/thumb_quality.rs:760-761 explicitly hashes this title string.
        || egui::Id::unique("サムネイル画質設定"),
        "サムネイル画質設定",
        thumb_open,
        |app| app.tq.show && app.tq.load_pending.is_none(),
    );
    vec![
        help,
        restore_long,
        restore_short,
        folder,
        caption,
        video,
        video_choices,
        thumb,
    ]
}
