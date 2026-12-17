use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn ask_ai_codex_settings_button_opens_once_on_worker_without_waiting() {
    use crate::external_links::{
        AiAppLink, ExternalOpenFailure, FailureSink, OpenTarget, TestOpenerGuard,
    };
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;
    let settings = Settings::default();
    let selection = PermissionSelection::from(&settings);
    let state = injected(&settings);
    let (tx, rx) = mpsc::channel();
    let sink = FailureSink {
        tx,
        ctx: egui::Context::default(),
    };
    let (called_tx, called_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let caller = std::thread::current().id();
    let _opener = TestOpenerGuard::install(move |target| {
        assert_ne!(caller, std::thread::current().id());
        assert!(matches!(
            target,
            OpenTarget::AiApp(AiAppLink::CodexSettings)
        ));
        called_tx.send(()).unwrap();
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        Err("codex://settings rejected".into())
    });
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1000.0, 600.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            move |ui, state| draw_app(ui, &selection, state, AppTarget::ChatGpt, Some(&sink)),
            state,
        );
    harness.run();
    harness.get_by_label("設定を開く").click();
    harness.run();
    called_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(called_rx.try_recv().is_err());
    release_tx.send(()).unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        ExternalOpenFailure::ChatGptApp
    );
}

fn painted_text(output: &egui::FullOutput) -> Vec<&egui::epaint::TextShape> {
    fn collect<'a>(shape: &'a egui::Shape, texts: &mut Vec<&'a egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, texts);
                }
            }
            egui::Shape::Text(text) => texts.push(text),
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, &mut texts);
    }
    texts
}

fn painted_rects(output: &egui::FullOutput) -> Vec<&egui::epaint::RectShape> {
    fn collect<'a>(shape: &'a egui::Shape, rects: &mut Vec<&'a egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, rects);
                }
            }
            egui::Shape::Rect(rect) => rects.push(rect),
            _ => {}
        }
    }
    let mut rects = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, &mut rects);
    }
    rects
}

#[test]
fn exposure_descriptions_are_left_aligned_without_justification_and_still_wrap() {
    for theme in [
        crate::os_theme::ResolvedTheme::Light,
        crate::os_theme::ResolvedTheme::Dark,
    ] {
        for width in [860.0, 400.0, 240.0] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::os_theme::apply_resolved(&ctx, theme);
            let settings = PermissionSelection {
                auto_tags: false,
                current_view: false,
                settings: false,

                level: AgentLevel::Organize,
                thumbnails: true,
                gps: true,
                sidecars: false,
                ai_captions: true,
                transcripts: true,
            };
            let mut bounds = egui::Rect::NOTHING;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 3000.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    bounds = ui.available_rect_before_wrap();
                    draw_exposure(ui, &settings);
                },
            );
            let texts = painted_text(&output);
            let headings = ["AI に見せるもの", "見せないもの", "AI に許す操作"].map(|title| {
                texts
                    .iter()
                    .find(|text| text.galley.job.text == title)
                    .unwrap()
            });
            for pair in headings.windows(2) {
                assert!(pair[0].pos.y < pair[1].pos.y, "sections must be vertical");
                assert!((pair[0].pos.x - pair[1].pos.x).abs() <= 1.0);
            }
            for text in &texts {
                let rect = text.visual_bounding_rect();
                assert!(
                    rect.left() >= bounds.left() - 1.0 && rect.right() <= bounds.right() + 1.0,
                    "text escaped width={width}: {} {rect:?} / {bounds:?}",
                    text.galley.job.text,
                );
            }
            let summary = exposure(settings);
            let lines: Vec<_> = summary
                .shown
                .iter()
                .chain(&summary.hidden)
                .chain(&summary.actions)
                .collect();
            assert_eq!(
                texts
                    .iter()
                    .filter(|text| text.galley.job.text == "・")
                    .count(),
                lines.len()
            );
            for line in lines {
                let text = texts
                    .iter()
                    .find(|text| text.galley.job.text == *line)
                    .unwrap();
                assert!(!text.galley.job.justify);
                assert_eq!(text.galley.job.halign, egui::Align::Min);
                for row in &text.galley.rows {
                    assert!(
                        row.pos.x.abs() <= 1.0,
                        "wrapped lines must keep their hanging indent"
                    );
                }
                let bullet = texts
                    .iter()
                    .find(|bullet| {
                        bullet.galley.job.text == "・" && (bullet.pos.y - text.pos.y).abs() <= 1.0
                    })
                    .expect("each item must start with a bullet");
                assert!(bullet.pos.x < text.pos.x);
                assert!((text.pos.x - headings[0].pos.x - bullet.galley.size().x).abs() <= 1.0);
            }
            let description = texts
                .iter()
                .find(|text| text.galley.job.text.contains("UserComment"))
                .unwrap();
            if width <= 400.0 {
                assert!(
                    description.galley.rows.len() > 1,
                    "description must still wrap"
                );
            }
            output.drop_without_applying_deltas();
        }
    }
}

#[test]
fn caption_and_transcript_descriptions_are_indented_wrapping_paragraphs() {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let mut bounds = egui::Rect::NOTHING;
    let mut normal_color = egui::Color32::PLACEHOLDER;
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 1000.0),
            )),
            ..Default::default()
        },
        |ui| {
            bounds = ui.available_rect_before_wrap();
            normal_color = ui.visuals().text_color();
            draw_images(
                ui,
                &mut PermissionSelection {
                    auto_tags: false,
                    current_view: false,
                    settings: false,

                    level: AgentLevel::ReadOnly,
                    thumbnails: false,
                    gps: false,
                    sidecars: false,
                    ai_captions: false,
                    transcripts: false,
                },
            );
        },
    );
    let texts = painted_text(&output);
    let sidecar_checkbox = texts
        .iter()
        .find(|text| text.galley.job.text == "画像の横のファイル (JSON・TXT) の中身を AI に見せる")
        .unwrap();
    let sidecar_description = texts
        .iter()
        .find(|text| {
            text.galley
                .job
                .text
                .starts_with("撮影位置などを含むことがあります。")
        })
        .unwrap();
    assert!(sidecar_description.galley.job.text.contains("設定とは別に"));
    assert!(sidecar_description.galley.rows.len() > 1);
    assert_eq!(sidecar_description.fallback_color, normal_color);
    assert!((sidecar_description.pos.x - sidecar_checkbox.pos.x).abs() <= 1.0);
    assert!(sidecar_description.pos.y > sidecar_checkbox.pos.y);
    let rect = sidecar_description.visual_bounding_rect();
    assert!(rect.left() >= bounds.left() && rect.right() <= bounds.right() + 1.0);
    let sentences = [
        "ON にすると、AI アプリが AI 説明文 (説明文・画像内の文字・検索語) で検索でき、内容も受け取ります。",
        "画像内の文字には、氏名・連絡先などが含まれる場合があります。",
        "OFF でも、名前での検索結果から、本に AI 説明文があることを推測できる場合があります。",
    ];
    let paragraphs: Vec<_> = texts
        .iter()
        .filter(|text| {
            sentences
                .iter()
                .any(|sentence| text.galley.job.text.contains(sentence))
        })
        .collect();
    assert_eq!(
        paragraphs.len(),
        1,
        "all three sentences must share one galley"
    );
    let paragraph = paragraphs[0];
    assert_eq!(paragraph.galley.job.text, sentences.concat());
    assert!(paragraph.galley.rows.len() > 1);
    assert_eq!(
        paragraph.fallback_color, normal_color,
        "privacy notice must use normal text color"
    );
    let checkbox = texts
        .iter()
        .find(|text| text.galley.job.text == "AI 説明文を AI に見せる")
        .unwrap();
    assert!(
        (paragraph.pos.x - checkbox.pos.x).abs() <= 1.0,
        "paragraph should align with checkbox text: {paragraph:?} / {checkbox:?}"
    );
    assert!(paragraph.pos.y > checkbox.pos.y);
    let rect = paragraph.visual_bounding_rect();
    assert!(rect.left() >= bounds.left() && rect.right() <= bounds.right() + 1.0);
    let transcript_checkbox = texts
        .iter()
        .find(|text| text.galley.job.text == "文字起こしを AI に見せる")
        .unwrap();
    let transcript_description = texts
        .iter()
        .find(|text| text.galley.job.text.contains("私的な会話や氏名"))
        .unwrap();
    assert!(transcript_checkbox.pos.y > paragraph.visual_bounding_rect().bottom());
    assert!(transcript_description.pos.y > transcript_checkbox.pos.y);
    assert!((transcript_description.pos.x - transcript_checkbox.pos.x).abs() <= 1.0);
    assert_eq!(transcript_description.fallback_color, normal_color);
    assert!(transcript_description.galley.rows.len() > 1);
    let rect = transcript_description.visual_bounding_rect();
    assert!(rect.left() >= bounds.left() && rect.right() <= bounds.right() + 1.0);
    output.drop_without_applying_deltas();
}

fn injected(_settings: &Settings) -> AgentIntegrationState {
    let env = backend::RegistrationEnvironment {
        local_app_data: None,
        app_data: None,
        user_profile: None,
        codex_home: None,
        launcher_exe: None,
        current_exe: PathBuf::from(r"C:\fixture\mimageviewer-core.exe"),
        data_dir: PathBuf::from(r"C:\fixture\data"),
        working_dir: PathBuf::from(r"C:\fixture"),
    };
    let command = backend::RegistrationCommand {
        command: r"C:\fixture\mimageviewer-mcp.exe".into(),
        args: vec!["--data-dir".into(), r"C:\fixture\data".into()],
    };
    let detection = backend::Detection {
        command: Ok(command.clone()),
        apps: [AppTarget::ClaudeDesktop, AppTarget::ChatGpt]
            .into_iter()
            .map(|target| backend::AppRegistration {
                target,
                state: RegistrationState::Registered,
                config_paths: vec![PathBuf::from(format!(
                    r"C:\fixture\{}\config",
                    target.name()
                ))],
                message: None,
                changes: {
                    let mut text = command.snippet(target);
                    if target == AppTarget::ClaudeDesktop {
                        // Existing registered JSON may need formatting on rewrite.
                        text = serde_json::from_str::<serde_json::Value>(&text)
                            .unwrap()
                            .to_string();
                    }
                    backend::RegistrationChanges::from_config(target, &text, Some(&command))
                        .unwrap()
                },
            })
            .collect(),
    };
    let mut state = AgentIntegrationState::new();
    state.detection = DetectionState::Ready(env.clone(), detection.clone());
    state.mock_backend = Some(MockBackend {
        env,
        detection,
        writes: 0,
        write_result: Ok("登録しました".into()),
    });
    state
}

#[test]
fn agent_exposure_guide_permissions_follow_checks_at_every_level() {
    for level in [
        AgentLevel::Disabled,
        AgentLevel::ReadOnly,
        AgentLevel::ReadAndOpen,
        AgentLevel::Organize,
    ] {
        for current_view in [false, true] {
            for settings in [false, true] {
                let mut selection = PermissionSelection::from(&Settings::default());
                selection.level = level;
                selection.current_view = current_view;
                selection.settings = settings;
                let result = exposure(selection);
                assert!(
                    result
                        .shown
                        .contains(&"使い方の説明 (マニュアルと同じ内容)")
                );
                assert!(result.hidden.iter().any(|line| line.contains("暗証番号")));
                if level == AgentLevel::Disabled {
                    assert_eq!(result.shown.len(), 1);
                    assert_eq!(result.actions, ["なし"]);
                    assert!(
                        result
                            .hidden
                            .iter()
                            .any(|line| line.contains("mIV の中の情報すべて"))
                    );
                    continue;
                }
                assert_eq!(
                    result.shown.contains(&"今開いている場所と表示中の項目"),
                    current_view
                );
                assert_eq!(
                    result.hidden.contains(&"今開いている場所と表示中の項目"),
                    !current_view
                );
                assert_eq!(
                    result
                        .hidden
                        .contains(&"環境設定の項目と値・操作カスタマイズの割り当て・スタック用・操作スクリプトの本文・mIV Sound の並びと設定値"),
                    !settings
                );
                assert_eq!(
                    result
                        .shown
                        .iter()
                        .any(|line| line.contains("外部ツールの実行ファイルと引数")),
                    settings
                );
                for prefix in [
                    "環境設定の変更",
                    "キー割り当て・リング・マウスボタン・ジェスチャーの変更",
                    "外部ツールの登録",
                    "スタック用・操作スクリプトの書き換え",
                    "mIV Sound の並びの変更とプリセットの保存",
                    "お気に入りへの登録",
                ] {
                    assert_eq!(
                        result.actions.iter().any(|line| line.starts_with(prefix)),
                        settings
                    );
                }
                assert!(
                    result.shown.iter().any(
                        |line| line.contains("許可の状態は渡しますが、AI からは変えられません")
                    )
                );
                assert_eq!(
                    result
                        .shown
                        .iter()
                        .any(|line| line.contains("スタック用・操作スクリプトの本文")),
                    settings
                );
                assert_eq!(
                    result
                        .shown
                        .iter()
                        .any(|line| line.contains("mIV Sound の並びと設定値")),
                    settings
                );
            }
        }
    }
}

#[test]
fn agent_operations_exposure_follows_settings_permission_and_keeps_remaining_limits() {
    for level in [
        AgentLevel::Disabled,
        AgentLevel::ReadOnly,
        AgentLevel::ReadAndOpen,
        AgentLevel::Organize,
    ] {
        for settings in [false, true] {
            let mut selection = PermissionSelection::from(&Settings::default());
            selection.level = level;
            selection.settings = settings;
            let result = exposure(selection);
            let enabled = settings && level != AgentLevel::Disabled;
            assert_eq!(
                result
                    .shown
                    .iter()
                    .any(|line| line.contains("操作カスタマイズの割り当て")),
                enabled
            );
            assert_eq!(
                result
                    .actions
                    .iter()
                    .any(|line| line.starts_with("キー割り当て・リング")),
                enabled
            );
            if level != AgentLevel::Disabled {
                let limits = result
                    .actions
                    .iter()
                    .find(|line| line.contains("まだ変えられません"))
                    .unwrap();
                assert!(limits.contains("ツールバー"));
                assert!(!limits.contains("キー割り当て"));
            }
        }
    }
}

#[test]
fn agent_guide_checkboxes_start_off_and_change_the_permission_selection() {
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(900.0, 1000.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(draw_images, PermissionSelection::from(&Settings::default()));
    harness.run();
    assert!(!harness.state().sidecars);
    assert!(!harness.state().current_view);
    assert!(!harness.state().settings);
    for label in [
        "画像の横のファイル (JSON・TXT) の中身を AI に見せる",
        "今開いている場所を AI に見せる",
        "設定の確認と変更を AI に任せる",
    ] {
        harness.get_by_label(label).click();
        harness.run();
    }
    assert!(harness.state().sidecars);
    assert!(!harness.state().gps);
    assert!(harness.state().current_view);
    assert!(harness.state().settings);
}

#[test]
fn agent_exposure_all_sixty_four_permission_combinations() {
    let mut count = 0;
    for level in [
        AgentLevel::Disabled,
        AgentLevel::ReadOnly,
        AgentLevel::ReadAndOpen,
        AgentLevel::Organize,
    ] {
        for thumbnails in [false, true] {
            for gps in [false, true] {
                for ai_captions in [false, true] {
                    for transcripts in [false, true] {
                        let result = exposure(PermissionSelection {
                            auto_tags: false,
                            current_view: false,
                            settings: false,

                            level,
                            thumbnails,
                            gps,
                            sidecars: false,
                            ai_captions,
                            transcripts,
                        });
                        let enabled = level != AgentLevel::Disabled;
                        assert_eq!(
                            result.shown.iter().any(|line| line.contains("絶対パス")),
                            enabled
                        );
                        assert_eq!(
                            result
                                .shown
                                .iter()
                                .any(|line| line.contains("縮小画像 (長辺 1568 まで")),
                            enabled && thumbnails
                        );
                        assert_eq!(result.shown.contains(&"撮影位置 (GPS)"), enabled && gps);
                        assert_eq!(
                            result
                                .shown
                                .iter()
                                .any(|line| line.starts_with("AI 説明文")),
                            enabled && ai_captions
                        );
                        assert_eq!(
                            result
                                .actions
                                .contains(&"mIV の画面で開く (表示が切り替わる)"),
                            level >= AgentLevel::ReadAndOpen
                        );
                        assert_eq!(
                            result.actions.contains(
                                &"タグ・★・コレクションの変更 (確認なし。1 回 500 件まで)"
                            ),
                            level == AgentLevel::Organize
                        );
                        assert!(result.hidden.contains(&"画像・動画・音声の元データ"));
                        assert!(result.hidden.contains(
                            &"PDF / ZIP の元のファイルのデータ (ページの縮小画像は上の設定の範囲で渡す)"
                        ));
                        assert_eq!(
                            result
                                .shown
                                .iter()
                                .any(|line| line
                                    .contains("mIV の状態 (許可の設定・検索の対象の場所")),
                            enabled
                        );
                        assert!(result.hidden.iter().any(|line| line.contains("パスワード")));
                        if enabled && !gps {
                            assert!(result.hidden.contains(&"撮影位置 (GPS)"));
                        }
                        if enabled && !ai_captions {
                            assert!(result.hidden.contains(&"AI 説明文"));
                        }
                        if enabled && ai_captions {
                            assert!(result.shown.iter().any(|line| {
                                line.contains("表紙に固定した本文のページ")
                                    && line.contains("ZIP の中の画像から読み取った文字")
                            }));
                        }
                        assert_eq!(
                            result
                                .shown
                                .iter()
                                .any(|line| line.starts_with("動画・音声の文字起こし")),
                            enabled && transcripts
                        );
                        if enabled && !transcripts {
                            assert!(result.hidden.contains(&"文字起こし"));
                        }
                        count += 1;
                    }
                }
            }
        }
    }
    assert_eq!(count, 64);
}

#[test]
fn agent_registration_instructions_show_confirmed_app_menu_paths() {
    for (target, instructions) in [
        (
            AppTarget::ClaudeDesktop,
            "Claude を終了 → 設定ファイルに追記 → Claude を起動。Claude が読む設定ファイルは、Claude の 設定 →「デスクトップアプリ」→「拡張機能」の「管理」→「ローカル MCP サーバー」の「設定を編集」で開けます。下のパスと違う場合は、そちらに書いてください。確認の画面が出たら「常に許可」を選んでください。",
        ),
        (
            AppTarget::ChatGpt,
            "設定 →「連携」→「プラグイン」の「MCP」のタブでサーバーを追加し (STDIO)、再起動してください。",
        ),
    ] {
        let settings = Settings::default();
        let selection = PermissionSelection::from(&settings);
        let state = injected(&settings);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(900.0, 1200.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, state| draw_app(ui, &selection, state, target, None),
                state,
            );
        harness.run_steps(5);
        assert!(harness.query_by_label(instructions).is_none());
        harness.get_by_label("手順を見る").click();
        harness.run_steps(5);
        assert_eq!(harness.state().instructions, Some(target));
        assert!(
            harness
                .ctx
                .content_rect()
                .contains_rect(harness.get_by_label(instructions).rect())
        );
        assert_eq!(harness.state().mock_backend.as_ref().unwrap().writes, 0);
        harness.get_by_label("手順を見る").click();
        harness.run_steps(3);
        assert!(harness.state().instructions.is_none());
        assert!(harness.query_by_label(instructions).is_none());
    }
}

#[test]
fn agent_registration_open_settings_feedback_uses_injected_opener() {
    let guidance = "設定が開いたら、左の「連携」→「プラグイン」→「MCP」のタブを選んでください";
    for succeeds in [false, true] {
        let settings = Settings::default();
        let selection = PermissionSelection::from(&settings);
        let mut state = injected(&settings);
        state.feedback = Some((AppTarget::ClaudeDesktop, Ok("previous feedback".into())));
        let mut calls = 0;
        open_codex_settings(&mut state, |target| {
            calls += 1;
            assert!(matches!(
                target,
                crate::external_links::OpenTarget::AiApp(
                    crate::external_links::AiAppLink::CodexSettings
                )
            ));
            if succeeds {
                Ok(())
            } else {
                Err("injected failure".into())
            }
        });
        assert_eq!(calls, 1);
        let expected = if succeeds {
            Ok(guidance.to_owned())
        } else {
            Err("設定を開けませんでした: injected failure".to_owned())
        };
        assert_eq!(state.feedback, Some((AppTarget::ChatGpt, expected.clone())));
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(900.0, 600.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, state| draw_app(ui, &selection, state, AppTarget::ChatGpt, None),
                state,
            );
        harness.run_steps(5);
        let message = match &expected {
            Ok(message) | Err(message) => message,
        };
        assert!(
            harness
                .ctx
                .content_rect()
                .contains_rect(harness.get_by_label(message).rect())
        );
        assert!(harness.query_by_label("previous feedback").is_none());
        assert_eq!(harness.state().mock_backend.as_ref().unwrap().writes, 0);
    }
}

#[test]
fn agent_registration_local_cache_guidance_is_visible_in_the_registered_row_without_writes() {
    let settings = Settings::default();
    let selection = PermissionSelection::from(&settings);
    let mut state = injected(&settings);
    let guidance = "Claude Desktop を更新した後で mIV の tool が出ない場合は、Claude を一度起動して終了してから「再確認」を押してください";
    if let DetectionState::Ready(_, detection) = &mut state.detection {
        detection.apps[0].message = Some(guidance.into());
    }
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(900.0, 600.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            move |ui, state| draw_app(ui, &selection, state, AppTarget::ClaudeDesktop, None),
            state,
        );
    harness.run_steps(5);
    let registered = harness.get_by_label("登録済み").rect();
    let notice = harness.get_by_label(guidance).rect();
    let register = harness.get_by_label("登録する").rect();
    assert!(registered.bottom() <= notice.top());
    assert!(notice.bottom() <= register.top());
    assert!(harness.ctx.content_rect().contains_rect(notice));
    assert!(harness.state().feedback.is_none());
    assert!(harness.state().instructions.is_none());
    assert_eq!(harness.state().mock_backend.as_ref().unwrap().writes, 0);
}

#[test]
fn agent_registration_single_owner_without_preferences_draft_gating() {
    for action in [Action::Register, Action::Remove] {
        let mut state = injected(&Settings::default());
        state.confirm(AppTarget::ClaudeDesktop, action, 0);
        assert!(matches!(state.operation,
            Some(RegistrationOperation::Confirming { ref request, .. })
                if request.target == AppTarget::ClaudeDesktop));
        state.confirm(AppTarget::ChatGpt, action, 0);
        assert!(matches!(state.operation,
            Some(RegistrationOperation::Confirming { ref request, .. })
                if request.target == AppTarget::ClaudeDesktop));
    }
}

#[test]
fn agent_registration_mock_completion_and_disconnection_release_single_owner() {
    let settings = Settings::default();
    let ctx = egui::Context::default();
    let mut state = injected(&settings);
    state.confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
    state.submit(&ctx);
    assert!(matches!(
        state.operation,
        Some(RegistrationOperation::Writing { .. })
    ));
    state.poll(&ctx);
    assert!(state.operation.is_none());
    assert!(state.feedback.as_ref().unwrap().1.is_ok());
    state.poll(&ctx); // Mock detection only, never personal settings.
    let (tx, rx) = mpsc::channel();
    drop(tx);
    state.operation = Some(RegistrationOperation::Writing {
        target: AppTarget::ClaudeDesktop,
        rx,
    });
    state.poll(&ctx);
    assert!(state.operation.is_none());
    assert!(
        state
            .feedback
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap_err()
            .contains("失敗")
    );
    let (tx, rx) = mpsc::channel();
    drop(tx);
    state.detection = DetectionState::Checking(rx);
    state.poll(&ctx);
    assert!(
        matches!(state.detection, DetectionState::Failed(ref error) if error == "確認に失敗しました")
    );
}

#[test]
fn agent_registration_remove_survives_missing_registration_executable() {
    let settings = Settings::default();
    let mut state = injected(&settings);
    if let DetectionState::Ready(_, detection) = &mut state.detection {
        detection.command = Err("exe missing".into());
    }
    state.confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
    assert!(state.operation.is_none());
    state.confirm(AppTarget::ClaudeDesktop, Action::Remove, 0);
    assert!(state.operation.is_some());
}

fn click_at(
    harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
    position: egui::Pos2,
) {
    harness.event(egui::Event::PointerMoved(position));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
    }
}

fn app_harness() -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    app_harness_at_size(egui::vec2(1093.0, 614.0))
}

fn app_harness_at_size(
    size: egui::Vec2,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    let mut app = crate::app::setup_app_for_test();
    app.open_agent_integration_dialog();
    let integration = injected(&app.settings);
    app.agent_integration_dialog = Some(Box::new(integration));
    crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(size)
        .build_ui_state(
            |root, app| {
                if root.button("メインのテスト操作").clicked() {
                    root.ctx().data_mut(|data| {
                        let id = egui::Id::unique("agent_test_main_clicks");
                        let count = data.get_temp::<usize>(id).unwrap_or(0);
                        data.insert_temp(id, count + 1);
                    });
                }
                app.update_ime_state(root.ctx());
                app.show_agent_integration_dialog(&root.ctx().clone());
                // Test-only overlay: keep a separate modal above registration.
                let overlay = egui::Id::unique("registration_test_overlay");
                if root
                    .ctx()
                    .data_mut(|data| data.get_temp::<bool>(overlay).unwrap_or(false))
                {
                    egui::Modal::new(overlay).show(root.ctx(), |ui| {
                        ui.label("other modal");
                    });
                    root.ctx()
                        .move_to_top(egui::LayerId::new(egui::Order::Foreground, overlay));
                }
            },
            app,
        )
}

fn mock_writes(harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>) -> usize {
    harness
        .state()
        .agent_integration_dialog
        .as_ref()
        .unwrap()
        .mock_backend
        .as_ref()
        .unwrap()
        .writes
}

fn assert_confirming(harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>) {
    assert!(matches!(
        harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .operation,
        Some(RegistrationOperation::Confirming { .. })
    ));
    assert_eq!(mock_writes(harness), 0);
}

/// Activate the real app row, rather than assigning a confirmation directly.
fn open_confirmation_with_enter(
    label: &str,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    let mut harness = app_harness();
    activate_confirmation_with_enter(&mut harness, label);
    harness
}

fn activate_confirmation_with_enter(
    harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
    label: &str,
) {
    harness.run_steps(5);
    let scroll = harness
        .state()
        .agent_integration_dialog
        .as_ref()
        .unwrap()
        .page_scroll
        .unwrap();
    harness.event(egui::Event::PointerMoved(scroll.inner.center()));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -100000.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(40);
    let button = harness.get_all_by_label(label).next().unwrap();
    assert!(
        scroll.inner.contains_rect(button.rect()),
        "real app-row button must be visible"
    );
    button.focus();
    harness.run_steps(2);
    assert!(harness.ctx.memory(|memory| memory.focused().is_some()));
    harness.key_press(egui::Key::Enter);
    harness.run_steps(3);
    assert_confirming(harness);
}

#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn begin_composition(harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>) {
    harness.event(egui::Event::Ime(egui::ImeEvent::Enabled));
    harness.event(egui::Event::Ime(egui::ImeEvent::Preedit {
        text: "変換中".into(),
        active_range_chars: None,
    }));
    harness.run_steps(1);
    assert!(harness.state().ime_input_active(&harness.ctx));
}

#[test]
fn agent_registration_real_row_enter_opens_confirmation_without_writing() {
    for label in ["登録する", "登録を外す"] {
        let harness = open_confirmation_with_enter(label);
        let operation = &harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .operation;
        assert!(
            matches!(operation, Some(RegistrationOperation::Confirming { request, .. })
            if request.target == AppTarget::ClaudeDesktop
                && request.action == if label == "登録する" { Action::Register } else { Action::Remove })
        );
    }
}

#[test]
fn agent_registration_confirmation_shows_worker_summary_and_path_without_config_details() {
    use backend::RegistrationChange::{Add, Remove, Replace, Unchanged};
    for target in [AppTarget::ClaudeDesktop, AppTarget::ChatGpt] {
        for (change, action, summary) in [
            (
                Add,
                Action::Register,
                "mIV の登録項目 (mimageviewer) を追加します。ほかの設定の値は変えません。",
            ),
            (
                Replace,
                Action::Register,
                "mIV の登録項目 (mimageviewer) を、今の mIV の場所に書き換えます。ほかの設定の値は変えません。",
            ),
            (
                Remove,
                Action::Remove,
                "mIV の登録項目 (mimageviewer) を削除します。ほかの設定の値は変えません。",
            ),
            (Unchanged, Action::Register, "登録内容の変更はありません。"),
        ] {
            let mut state = injected(&Settings::default());
            let DetectionState::Ready(_, detection) = &mut state.detection else {
                panic!("injected detection is ready");
            };
            let command = detection.command.as_ref().unwrap();
            let original = match change {
                Add => String::new(),
                Replace => backend::RegistrationCommand {
                    command: "old-secret-location".into(),
                    args: vec!["secret-config-value".into()],
                }
                .snippet(target),
                Remove | Unchanged => command.snippet(target),
            };
            let row = detection
                .apps
                .iter_mut()
                .find(|row| row.target == target)
                .unwrap();
            row.changes =
                backend::RegistrationChanges::from_config(target, &original, Some(command))
                    .unwrap();
            let path = row.config_paths[0].display().to_string();
            state.confirm(target, action, 0);
            assert!(
                matches!(&state.operation, Some(RegistrationOperation::Confirming { request, .. }) if request.change == change)
            );
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1093.0, 614.0))
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    |root, state| draw_registration_dialog(root.ctx(), state, false, false, false),
                    state,
                );
            harness.run_steps(5);
            let summary_rect = harness.get_by_label(summary).rect();
            let instruction = harness.get_by_label(match target {
                AppTarget::ClaudeDesktop => "Claude Desktop を終了してから進めてください。",
                AppTarget::ChatGpt => "ChatGPT (Codex) を終了してから進めてください。Codex CLI・IDE 拡張も同じ設定ファイルを使うので、使っている場合は終了してください。",
            }).rect();
            let path_rect = harness.get_by_label(&path).rect();
            let backup = harness
                .get_by_label(
                    "書き換え前の内容は、同じ場所に .mimageviewer.bak を付けた名前で残します。",
                )
                .rect();
            assert!(summary_rect.bottom() <= instruction.top());
            assert!(instruction.bottom() <= path_rect.top());
            assert!(path_rect.bottom() <= backup.top());
            assert_eq!(
                harness.get_all_by_label("コピー").count(),
                1,
                "only the path has a copy button"
            );
            for text in painted_text(harness.output()) {
                assert!(
                    ![
                        "mcpServers",
                        "mcp_servers",
                        "command",
                        "secret-config-value",
                        "old-secret-location"
                    ]
                    .iter()
                    .any(|fragment| text.galley.job.text.contains(fragment)),
                    "config contents must not be displayed: {}",
                    text.galley.job.text
                );
            }
            harness.get_by_label("コピー").click();
            harness.run_steps(1);
            assert!(harness.output().platform_output.commands.iter().any(
                |command| matches!(command, egui::OutputCommand::CopyText(text) if text == &path)
            ));
        }
    }
}

#[test]
fn agent_registration_focused_copy_enter_does_not_write() {
    let mut harness = open_confirmation_with_enter("登録する");
    harness.get_by_label("コピー").focus();
    harness.run_steps(2);
    harness.key_press(egui::Key::Enter);
    harness.run_steps(3);
    assert_confirming(&harness);
    // egui uses Escape to clear widget focus before drawing the dialog. It can
    // then cancel the confirmation, but must never invoke a write.
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert_eq!(mock_writes(&harness), 0);
    assert!(!harness.state().agent_registration_dialog_open());
    assert!(harness.state().agent_integration_dialog.is_some());
}

#[test]
fn agent_registration_focused_action_buttons_ignore_ime_keyboard_clicks() {
    for label in ["書き換える", "キャンセル"] {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let mut harness = open_confirmation_with_enter("登録する");
            // The parent has its own Cancel; choose the enabled foreground button.
            harness
                .get_all_by_label(label)
                .find(|node| !node.accesskit_node().is_disabled())
                .unwrap()
                .focus();
            harness.run_steps(2);
            begin_composition(&mut harness);
            harness.key_press(key);
            harness.run_steps(3);
            assert_confirming(&harness);
        }
    }
}

#[test]
fn agent_registration_pointer_and_unfocused_dialog_enter_write() {
    for (pointer, composing) in [(true, false), (true, true), (false, false)] {
        let mut harness = open_confirmation_with_enter("登録する");
        if composing {
            begin_composition(&mut harness);
        }
        if pointer {
            let position = harness.get_by_label("書き換える").rect().center();
            click_at(&mut harness, position);
        } else {
            harness.ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
            assert!(harness.ctx.memory(|memory| memory.focused().is_none()));
            harness.key_press(egui::Key::Enter);
        }
        harness.run_steps(3);
        assert_eq!(mock_writes(&harness), 1);
        assert!(
            harness
                .state()
                .agent_integration_dialog
                .as_ref()
                .unwrap()
                .feedback
                .as_ref()
                .unwrap()
                .1
                .is_ok()
        );
    }
}

#[test]
fn hidden_registration_ignores_raw_enter_escape_until_top_modal_again() {
    let mut harness = open_confirmation_with_enter("登録する");
    let overlay = egui::Id::unique("registration_test_overlay");
    harness.ctx.data_mut(|data| data.insert_temp(overlay, true));
    harness.run_steps(12);
    assert_eq!(
        harness.ctx.memory(|m| m.top_modal_layer()),
        Some(egui::LayerId::new(egui::Order::Foreground, overlay))
    );
    harness.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    for key in [egui::Key::Enter, egui::Key::Escape] {
        harness.key_press(key);
        harness.run_steps(3);
        assert_eq!(mock_writes(&harness), 0);
        assert_confirming(&harness);
    }
    harness
        .ctx
        .data_mut(|data| data.insert_temp(overlay, false));
    harness.run_steps(12);
    assert_eq!(
        harness.ctx.memory(|m| m.top_modal_layer()),
        Some(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("agent_registration_backdrop")
        ))
    );
    harness.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    harness.key_press(egui::Key::Enter);
    harness.run_steps(3);
    assert_eq!(mock_writes(&harness), 1);
}

#[test]
fn agent_registration_cancel_button_enter_and_unfocused_escape_only_dismiss() {
    for focused_cancel in [true, false] {
        let mut harness = open_confirmation_with_enter("登録する");
        if focused_cancel {
            harness
                .get_all_by_label("キャンセル")
                .find(|node| !node.accesskit_node().is_disabled())
                .unwrap()
                .focus();
            harness.run_steps(2);
            harness.key_press(egui::Key::Enter);
        } else {
            harness.ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
            harness.key_press(egui::Key::Escape);
        }
        harness.run_steps(3);
        assert_eq!(mock_writes(&harness), 0);
        assert!(!harness.state().agent_registration_dialog_open());
        assert!(harness.state().agent_integration_dialog.is_some());
    }
}

#[test]
fn agent_registration_modal_layer_backdrop_and_window_opacity_survive_writing_and_reopen() {
    for theme in [
        crate::os_theme::ResolvedTheme::Light,
        crate::os_theme::ResolvedTheme::Dark,
    ] {
        let mut harness = app_harness_at_size(egui::vec2(1600.0, 1600.0));
        crate::os_theme::apply_resolved(&harness.ctx, theme);
        harness.run_steps(20);
        let background = egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("agent_integration_dialog"),
        );
        let backdrop = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("agent_registration_backdrop"),
        );
        let confirmation = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("agent_registration_confirmation"),
        );
        let fill = egui::Frame::window(&harness.ctx.style_of(match theme {
            crate::os_theme::ResolvedTheme::Light => egui::Theme::Light,
            crate::os_theme::ResolvedTheme::Dark => egui::Theme::Dark,
        }))
        .fill;
        let registered_colors: Vec<_> = painted_text(harness.output())
            .iter()
            .filter(|text| text.galley.job.text == "登録済み")
            .map(|text| text.fallback_color)
            .collect();
        assert_eq!(registered_colors.len(), 2);
        let backdrop_color = egui::Modal::new(backdrop.id).backdrop_color;
        let (tx, rx) = mpsc::channel();
        let mut receiver = Some(rx);
        for writing in [false, true] {
            let state = harness
                .state_mut()
                .agent_integration_dialog
                .as_mut()
                .unwrap();
            if writing {
                state.operation = Some(RegistrationOperation::Writing {
                    target: AppTarget::ClaudeDesktop,
                    rx: receiver.take().unwrap(),
                });
            } else {
                state.confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
            }
            harness.run_steps(12);
            assert!(harness.state().common_modal_dialog_open());
            let layers: Vec<_> = harness.ctx.memory(|memory| memory.layer_ids().collect());
            let at = |layer| {
                layers
                    .iter()
                    .position(|candidate| *candidate == layer)
                    .unwrap()
            };
            assert!(at(background) < at(backdrop));
            assert_eq!(at(backdrop) + 1, at(confirmation));
            assert_eq!(
                harness.ctx.memory(|memory| memory.top_modal_layer()),
                Some(backdrop)
            );
            assert!(
                !harness
                    .ctx
                    .memory(|memory| memory.allows_interaction(background))
            );
            assert!(
                harness
                    .ctx
                    .memory(|memory| memory.allows_interaction(confirmation))
            );
            let rects = painted_rects(harness.output());
            assert!(
                rects
                    .iter()
                    .any(|rect| rect.rect == harness.ctx.content_rect()
                        && rect.fill == backdrop_color),
                "native Modal backdrop must cover the full viewport"
            );
            for layer in [background, confirmation] {
                let window = harness
                    .ctx
                    .memory(|memory| memory.area_rect(layer.id))
                    .unwrap();
                assert!(
                    rects
                        .iter()
                        .any(|rect| (rect.rect.left() - window.left()).abs() <= 1.0
                            && (rect.rect.width() - window.width()).abs() <= 1.0
                            && (rect.rect.height() - window.height()).abs() <= 1.0
                            && rect.fill == fill),
                    "Window frame must stay opaque: writing={writing}, window={window:?}"
                );
            }
            let colors: Vec<_> = painted_text(harness.output())
                .iter()
                .filter(|text| text.galley.job.text == "登録済み")
                .map(|text| text.fallback_color)
                .collect();
            assert_eq!(
                colors, registered_colors,
                "registration section must not be faded either"
            );
            for label in ["書き換える", "キャンセル"] {
                assert_eq!(
                    harness.get_by_label(label).accesskit_node().is_disabled(),
                    writing
                );
            }
            if writing {
                let window = harness
                    .ctx
                    .memory(|memory| memory.area_rect(confirmation.id))
                    .unwrap();
                let close = harness
                    .get_all_by_label("Close window")
                    .find(|node| window.contains_rect(node.rect()))
                    .unwrap();
                assert!(close.accesskit_node().is_disabled());
                let position = close.rect().center();
                click_at(&mut harness, position);
                for label in ["書き換える", "キャンセル"] {
                    let position = harness.get_by_label(label).rect().center();
                    click_at(&mut harness, position);
                }
                assert!(harness.state().agent_registration_dialog_open());
                assert_eq!(mock_writes(&harness), 0);
            }
        }
        tx.send(Err("injected failure".into())).unwrap();
        harness.run_steps(5);
        assert!(!harness.state().common_modal_dialog_open());
        harness
            .state_mut()
            .agent_integration_dialog
            .as_mut()
            .unwrap()
            .confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
        harness.run_steps(5);
        let layers: Vec<_> = harness.ctx.memory(|memory| memory.layer_ids().collect());
        assert_eq!(
            layers.iter().position(|layer| *layer == backdrop).unwrap() + 1,
            layers
                .iter()
                .position(|layer| *layer == confirmation)
                .unwrap()
        );
        harness.key_press(egui::Key::Escape);
        harness.run_steps(3);
        assert!(!harness.state().agent_registration_dialog_open());
        assert!(harness.state().agent_integration_dialog.is_some());
    }
}

#[test]
fn agent_registration_modal_rejects_accesskit_background_clicks_but_allows_confirmation() {
    let mut harness = app_harness_at_size(egui::vec2(1600.0, 1600.0));
    harness.run_steps(8);
    harness
        .state_mut()
        .agent_integration_dialog
        .as_mut()
        .unwrap()
        .mock_backend
        .as_mut()
        .unwrap()
        .detection
        .apps[0]
        .message = Some("再確認が動いた".into());
    harness
        .state_mut()
        .agent_integration_dialog
        .as_mut()
        .unwrap()
        .confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
    harness.run_steps(5);
    for label in [
        "縮小画像を AI に見せる",
        "閉じる",
        "メインのテスト操作",
        "再確認",
    ] {
        harness
            .get_all_by_label(label)
            .next()
            .unwrap()
            .click_accesskit();
        harness.run_steps(2);
        assert!(harness.state().agent_registration_dialog_open());
        assert!(!harness.state().settings.agent_show_thumbnails);
        assert!(harness.query_by_label("再確認が動いた").is_none());
        assert_eq!(
            harness
                .ctx
                .data(|data| data.get_temp::<usize>(egui::Id::unique("agent_test_main_clicks")))
                .unwrap_or(0),
            0
        );
    }
    harness.get_by_label("コピー").click_accesskit();
    harness.run_steps(1);
    assert!(
        harness
            .output()
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(_)))
    );
    harness.get_by_label("キャンセル").click_accesskit();
    harness.run_steps(3);
    assert!(!harness.state().agent_registration_dialog_open());
    assert!(harness.state().agent_integration_dialog.is_some());
}

#[test]
fn agent_registration_modal_rejects_accesskit_background_scrolls_but_allows_confirmation() {
    let mut harness = app_harness_at_size(egui::vec2(1093.0, 614.0));
    harness.run_steps(8);
    let state = harness
        .state_mut()
        .agent_integration_dialog
        .as_mut()
        .unwrap();
    if let DetectionState::Ready(_, detection) = &mut state.detection {
        detection.apps[0].config_paths = vec![PathBuf::from(format!(
            r"C:\{}\config.json",
            "長いフォルダ名\\".repeat(100)
        ))];
    }
    state.confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
    harness.run_steps(8);
    let background = harness
        .state()
        .agent_integration_dialog
        .as_ref()
        .unwrap()
        .page_scroll
        .unwrap();
    let confirmation = harness
        .state()
        .agent_integration_dialog
        .as_ref()
        .unwrap()
        .dialog_scroll
        .unwrap();
    confirmation.assert_height(
        crate::test_ui::scroll_layout::HeightExpectation::Scrolls,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    for (label, action) in [
        (
            "縮小画像を AI に見せる",
            egui::accesskit::Action::ScrollDown,
        ),
        ("再確認", egui::accesskit::Action::ScrollIntoView),
    ] {
        let (target_node, target_tree) = harness
            .get_all_by_label(label)
            .next()
            .unwrap()
            .accesskit_node()
            .locate();
        harness.event(egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                target_node,
                target_tree,
                action,
                data: None,
            },
        ));
        harness.run_steps(8);
        let state = harness.state().agent_integration_dialog.as_ref().unwrap();
        assert_eq!(state.page_scroll.unwrap().offset, background.offset);
        assert_eq!(state.dialog_scroll.unwrap().offset, confirmation.offset);
    }
    // The same accessibility actions must still scroll the active modal body.
    let backup = "書き換え前の内容は、同じ場所に .mimageviewer.bak を付けた名前で残します。";
    for action in [
        egui::accesskit::Action::ScrollDown,
        egui::accesskit::Action::ScrollIntoView,
    ] {
        let before = harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .dialog_scroll
            .unwrap()
            .offset;
        let (target_node, target_tree) = harness.get_by_label(backup).accesskit_node().locate();
        harness.event(egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                target_node,
                target_tree,
                action,
                data: None,
            },
        ));
        harness.run_steps(8);
        let state = harness.state().agent_integration_dialog.as_ref().unwrap();
        assert!(
            state.dialog_scroll.unwrap().offset.y > before.y,
            "{action:?}"
        );
        assert_eq!(state.page_scroll.unwrap().offset, background.offset);
    }
}

#[test]
fn agent_registration_modal_rejects_a_checkbox_release_captured_before_opening() {
    for modal in [false, true] {
        let mut harness = app_harness_at_size(egui::vec2(1600.0, 1600.0));
        assert!(harness.state().settings.save_checked());
        let read_saved =
            || crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
        let saved = read_saved();
        let before = harness.state().settings.agent_show_thumbnails;
        harness.run_steps(8);
        let checkbox = harness
            .get_by_label("縮小画像を AI に見せる")
            .rect()
            .center();
        harness.hover_at(checkbox);
        harness.run_steps(1);
        harness.drag_at(checkbox);
        harness.run_steps(1);
        assert!(harness.ctx.input(|input| input.pointer.primary_down()));
        if modal {
            // Open through the real registration button while the checkbox's
            // pointer capture remains held, then release after the modal shows.
            harness.get_all_by_label("登録する").next().unwrap().focus();
            harness.run_steps(1);
            harness.key_press(egui::Key::Enter);
            harness.run_steps(3);
            assert_confirming(&harness);
        }
        harness.drop_at(checkbox);
        harness.run_steps(3);
        assert_eq!(
            harness.state().settings.agent_show_thumbnails,
            if modal { before } else { !before }
        );
        if modal {
            assert_eq!(
                read_saved(),
                saved,
                "blocked release must not save permissions or advance their epoch"
            );
            harness.get_by_label("コピー").click();
            harness.run_steps(1);
            assert!(
                harness
                    .output()
                    .platform_output
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::OutputCommand::CopyText(_)))
            );
            harness.get_by_label("キャンセル").click();
            harness.run_steps(2);
            assert!(!harness.state().agent_registration_dialog_open());
            assert!(harness.state().agent_integration_dialog.is_some());
            assert_eq!(read_saved(), saved);
        } else {
            assert_ne!(
                read_saved(),
                saved,
                "positive control must exercise the real permission save path"
            );
        }
    }
}

#[test]
fn agent_registration_modal_stops_window_move_and_resize_captured_before_opening() {
    let window_id = egui::Id::unique("agent_integration_dialog");
    for resize in [false, true] {
        let mut harness = app_harness_at_size(egui::vec2(1600.0, 1600.0));
        harness.run_steps(8);
        let original = harness
            .ctx
            .memory(|memory| memory.area_rect(window_id))
            .unwrap();
        let (start, delta) = if resize {
            (
                egui::pos2(original.center().x, original.bottom() - 1.0),
                egui::vec2(0.0, -40.0),
            )
        } else {
            (
                egui::pos2(original.center().x, original.top() + 10.0),
                egui::vec2(35.0, 30.0),
            )
        };
        harness.hover_at(start);
        harness.run_steps(1);
        harness.drag_at(start);
        harness.run_steps(1);
        let held = start + delta;
        harness.hover_at(held);
        harness.run_steps(3);
        let dragged = harness
            .ctx
            .memory(|memory| memory.area_rect(window_id))
            .unwrap();
        assert_ne!(
            dragged, original,
            "fixture must begin a real window drag: resize={resize}"
        );
        harness
            .state_mut()
            .agent_integration_dialog
            .as_mut()
            .unwrap()
            .confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
        harness.run_steps(3);
        assert_confirming(&harness);
        let blocked = harness
            .ctx
            .memory(|memory| memory.area_rect(window_id))
            .unwrap();
        harness.hover_at(held + delta * 2.0);
        harness.run_steps(3);
        assert_eq!(
            harness
                .ctx
                .memory(|memory| memory.area_rect(window_id))
                .unwrap(),
            blocked,
            "held drag must stop: resize={resize}"
        );
        harness.drop_at(held + delta * 2.0);
        harness.run_steps(3);
        assert_eq!(
            harness
                .ctx
                .memory(|memory| memory.area_rect(window_id))
                .unwrap(),
            blocked,
            "release must not move or resize: resize={resize}"
        );
        harness.get_by_label("キャンセル").click();
        harness.run_steps(2);
        assert!(!harness.state().agent_registration_dialog_open());
        assert!(harness.state().agent_integration_dialog.is_some());
    }
}

#[test]
fn agent_registration_modal_tab_space_enter_cannot_activate_background_controls() {
    for key in [egui::Key::Space, egui::Key::Enter] {
        let mut harness = app_harness_at_size(egui::vec2(1600.0, 1600.0));
        harness.run_steps(8);
        harness
            .state_mut()
            .agent_integration_dialog
            .as_mut()
            .unwrap()
            .mock_backend
            .as_mut()
            .unwrap()
            .detection
            .apps[0]
            .message = Some("再確認が動いた".into());
        harness.get_by_label("縮小画像を AI に見せる").focus();
        harness.run_steps(1);
        harness
            .state_mut()
            .agent_integration_dialog
            .as_mut()
            .unwrap()
            .confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
        harness.run_steps(5);
        let foreground = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("agent_registration_confirmation"),
        );
        harness.key_press(egui::Key::Tab);
        harness.run_steps(2);
        let focus = harness
            .ctx
            .memory(|memory| memory.focused())
            .expect("Tab must enter the confirmation");
        assert_eq!(
            harness.ctx.read_response(focus).unwrap().layer_id,
            foreground
        );
        harness.key_press(key);
        harness.run_steps(4);
        assert!(harness.state().agent_integration_dialog.is_some());
        assert!(!harness.state().settings.agent_show_thumbnails);
        assert!(harness.query_by_label("再確認が動いた").is_none());
        assert_eq!(
            harness
                .ctx
                .data(|data| data.get_temp::<usize>(egui::Id::unique("agent_test_main_clicks")))
                .unwrap_or(0),
            0
        );
    }
}

#[test]
fn agent_registration_confirmation_and_writing_block_backdrop_settings_and_x() {
    let mut harness = app_harness_at_size(egui::vec2(1600.0, 1600.0));
    harness.run_steps(4);
    let thumbnail = harness
        .get_by_label("縮小画像を AI に見せる")
        .rect()
        .center();
    let close = harness.get_by_label("Close window").rect().center();
    let footer_close = harness.get_by_label("閉じる").rect().center();
    let main_button = harness.get_by_label("メインのテスト操作").rect().center();
    let recheck = harness
        .get_all_by_label("再確認")
        .next()
        .unwrap()
        .rect()
        .center();
    harness
        .state_mut()
        .agent_integration_dialog
        .as_mut()
        .unwrap()
        .mock_backend
        .as_mut()
        .unwrap()
        .detection
        .apps[0]
        .message = Some("再確認が動いた".into());
    harness
        .state_mut()
        .agent_integration_dialog
        .as_mut()
        .unwrap()
        .confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
    harness.run_steps(3);
    let modal_id = egui::Id::unique("agent_registration_confirmation");
    let modal = harness
        .ctx
        .memory(|memory| memory.area_rect(modal_id))
        .unwrap();
    let start = modal.min + egui::vec2(80.0, 12.0);
    let end = start + (egui::pos2(1000.0, 80.0) - modal.min);
    harness.hover_at(start);
    harness.run_steps(1);
    harness.drag_at(start);
    harness.run_steps(1);
    harness.hover_at(end);
    harness.run_steps(2);
    harness.drop_at(end);
    harness.run_steps(2);
    let (tx, rx) = mpsc::channel();
    let mut receiver = Some(rx);
    for writing in [false, true] {
        if writing {
            harness
                .state_mut()
                .agent_integration_dialog
                .as_mut()
                .unwrap()
                .operation = Some(RegistrationOperation::Writing {
                target: AppTarget::ClaudeDesktop,
                rx: receiver.take().unwrap(),
            });
        }
        harness.run_steps(2);
        let background = egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("agent_integration_dialog"),
        );
        assert!(
            !harness
                .ctx
                .memory(|memory| memory.allows_interaction(background))
        );
        assert!(
            !harness
                .ctx
                .memory(|memory| memory.allows_interaction(egui::LayerId::background()))
        );
        let foreground = harness
            .ctx
            .memory(|memory| memory.area_rect(modal_id))
            .unwrap();
        for position in [thumbnail, close, footer_close, main_button, recheck] {
            assert!(!foreground.contains(position), "backdrop must be uncovered");
            click_at(&mut harness, position);
            assert!(harness.state().agent_registration_dialog_open());
            assert!(!harness.state().settings.agent_show_thumbnails);
            assert!(harness.query_by_label("再確認が動いた").is_none());
            assert_eq!(
                harness
                    .ctx
                    .data(|data| data.get_temp::<usize>(egui::Id::unique("agent_test_main_clicks")))
                    .unwrap_or(0),
                0
            );
        }
        let scroll = harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .page_scroll
            .unwrap();
        let window = harness
            .ctx
            .memory(|memory| memory.area_rect(background.id))
            .unwrap();
        harness.event(egui::Event::PointerMoved(scroll.inner.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -1000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(12);
        assert_eq!(
            harness
                .state()
                .agent_integration_dialog
                .as_ref()
                .unwrap()
                .page_scroll
                .unwrap()
                .offset,
            scroll.offset
        );
        for (start, end) in [
            (
                window.min + egui::vec2(70.0, 12.0),
                window.min + egui::vec2(170.0, 62.0),
            ),
            (
                window.right_bottom() - egui::vec2(2.0, 2.0),
                window.right_bottom() - egui::vec2(80.0, 80.0),
            ),
        ] {
            harness.hover_at(start);
            harness.run_steps(1);
            harness.drag_at(start);
            harness.run_steps(1);
            harness.hover_at(end);
            harness.run_steps(2);
            harness.drop_at(end);
            harness.run_steps(2);
            assert_eq!(
                harness
                    .ctx
                    .memory(|memory| memory.area_rect(background.id))
                    .unwrap(),
                window
            );
        }
    }
    tx.send(Err("injected failure".into())).unwrap();
    harness.run_steps(4);
    assert!(!harness.state().agent_registration_dialog_open());
    assert!(harness.state().agent_integration_dialog.is_some());
}

#[test]
fn agent_integration_footer_close_stays_visible_after_scroll_and_preserves_saved_settings() {
    use crate::test_ui::scroll_layout::HeightExpectation;
    for size in [egui::vec2(1093.0, 614.0), egui::vec2(1366.0, 728.0)] {
        for scale in [1.0, 2.0] {
            let mut app = crate::app::setup_app_for_test();
            app.settings.agent_level = AgentLevel::Organize;
            app.settings.agent_show_thumbnails = true;
            app.settings.agent_show_gps = true;
            app.settings.agent_show_sidecars = true;
            app.settings.agent_show_ai_captions = true;
            app.settings.agent_show_transcripts = true;
            app.settings.agent_show_current_view = true;
            app.settings.agent_allow_settings = true;
            assert!(app.settings.save_checked());
            app.open_agent_integration_dialog();
            app.agent_integration_dialog = Some(Box::new(injected(&app.settings)));
            let read_saved = || {
                crate::settings_db::with_db_result(|db| {
                    Ok((
                        serde_json::to_value(db.load_into_settings()?).unwrap(),
                        db.load_agent_permission()?,
                    ))
                })
                .unwrap()
            };
            let saved_before = read_saved();
            let settings_before = serde_json::to_value(&app.settings).unwrap();
            let mut harness = crate::test_ui::builder()
                .with_size(size)
                .with_pixels_per_point(scale)
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    move |root, app| {
                        crate::test_ui::assert_logical_viewport(root.ctx(), size, scale);
                        app.show_agent_integration_dialog(&root.ctx().clone());
                    },
                    app,
                );
            harness.run_steps(8);
            crate::test_ui::assert_logical_viewport(&harness.ctx, size, scale);
            let read_scroll =
                |harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>| {
                    harness
                        .state()
                        .agent_integration_dialog
                        .as_ref()
                        .unwrap()
                        .page_scroll
                        .unwrap()
                };
            let before = read_scroll(&harness);
            let viewport = harness.ctx.content_rect();
            before.assert_height(
                HeightExpectation::Scrolls,
                viewport,
                harness.ctx.pixels_per_point(),
            );
            let footer = harness.get_by_label("閉じる").rect();
            let window = harness
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("agent_integration_dialog")))
                .unwrap();
            assert!(viewport.contains_rect(footer) && window.contains_rect(footer));
            assert!(
                footer.top() >= before.inner.bottom(),
                "footer must be outside the scroll body"
            );
            harness.event(egui::Event::PointerMoved(before.inner.center()));
            harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -100000.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            });
            harness.run_steps(40);
            let after = read_scroll(&harness);
            after.assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
            let close_button = harness.get_by_label("閉じる");
            assert!(!close_button.accesskit_node().is_disabled());
            assert_eq!(
                close_button.rect(),
                footer,
                "scrolling must not move the action row"
            );
            assert!(viewport.contains_rect(footer) && window.contains_rect(footer));
            assert!(footer.top() >= after.inner.bottom());
            click_at(&mut harness, footer.center());
            harness.run_steps(2);
            assert!(harness.state().agent_integration_dialog.is_none());
            assert_eq!(
                serde_json::to_value(&harness.state().settings).unwrap(),
                settings_before
            );
            assert_eq!(
                read_saved(),
                saved_before,
                "closing must preserve saved values and permission epoch"
            );
        }
    }
}

#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn agent_registration_confirmation_ime_enter_escape_and_cancel_return() {
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let mut harness = app_harness();
        harness.run_steps(3);
        harness
            .state_mut()
            .agent_integration_dialog
            .as_mut()
            .unwrap()
            .confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
        harness.run_steps(3);
        harness.input_mut().events.extend([
            egui::Event::Ime(egui::ImeEvent::Enabled),
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "編集中".into(),
                active_range_chars: None,
            }),
        ]);
        harness.run_steps(1);
        assert!(harness.state().ime_input_active(&harness.ctx));
        harness.key_press(key);
        harness.run_steps(2);
        assert!(matches!(
            harness
                .state()
                .agent_integration_dialog
                .as_ref()
                .unwrap()
                .operation,
            Some(RegistrationOperation::Confirming { .. })
        ));
        harness.event(egui::Event::Ime(egui::ImeEvent::Disabled));
        harness.run_steps(2);
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        assert!(!harness.state().agent_registration_dialog_open());
        assert!(harness.state().agent_integration_dialog.is_some());
    }
}

#[test]
fn acceptance_b_registration_geometry_is_stable_across_frames() {
    for scale in [1.0, 2.0] {
        let mut state = injected(&Settings::default());
        state.confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_pixels_per_point(scale)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |root, state| {
                    crate::test_ui::assert_logical_viewport(
                        root.ctx(),
                        egui::vec2(1093.0, 614.0),
                        scale,
                    );
                    draw_registration_dialog(root.ctx(), state, false, false, false);
                },
                state,
            );
        harness.run_steps(3);
        let initial = harness.get_by_label("書き換える").rect();
        let close = harness.get_by_label("Close window").rect();
        let window = harness
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("agent_registration_confirmation")))
            .expect("confirmation window");
        if scale == 1.0 {
            let scroll = harness.state().dialog_scroll.unwrap();
            scroll.assert_height(
                crate::test_ui::scroll_layout::HeightExpectation::Fits,
                harness.ctx.content_rect(),
                harness.ctx.pixels_per_point(),
            );
            assert!(
                window.height() < 300.0,
                "short summary must open at its natural height: {window:?}"
            );
        }
        for frame in 0..40 {
            harness.run_steps(1);
            assert_eq!(
                harness
                    .ctx
                    .memory(|memory| memory
                        .area_rect(egui::Id::unique("agent_registration_confirmation"))),
                Some(window)
            );
            assert_eq!(
                harness.get_by_label("書き換える").rect(),
                initial,
                "frame={frame} scale={scale}"
            );
            assert_eq!(harness.get_by_label("Close window").rect(), close);
            for label in ["書き換える", "キャンセル", "Close window"] {
                assert!(
                    harness
                        .ctx
                        .content_rect()
                        .contains_rect(harness.get_by_label(label).rect())
                );
            }
        }
    }
}

#[test]
fn agent_registration_long_confirmation_controls_and_scroll_small_200_percent() {
    use crate::test_ui::scroll_layout::HeightExpectation;
    for scale in [1.0, 2.0] {
        let settings = Settings::default();
        let mut state = injected(&settings);
        if let DetectionState::Ready(_, detection) = &mut state.detection {
            detection.apps[0].config_paths = vec![PathBuf::from(format!(
                r"C:\{}\config.json",
                "長いフォルダ名\\".repeat(100)
            ))];
        }
        state.confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_pixels_per_point(scale)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |root, state| {
                    crate::test_ui::assert_logical_viewport(
                        root.ctx(),
                        egui::vec2(1093.0, 614.0),
                        scale,
                    );
                    draw_registration_dialog(root.ctx(), state, false, false, false);
                },
                state,
            );
        harness.run_steps(8);
        for label in ["書き換える", "キャンセル", "Close window"] {
            assert!(
                harness
                    .ctx
                    .content_rect()
                    .contains_rect(harness.get_by_label(label).rect()),
                "{label} scale={scale}"
            );
        }
        let before = harness.state().dialog_scroll.unwrap();
        before.assert_height(
            HeightExpectation::Scrolls,
            harness.ctx.content_rect(),
            harness.ctx.pixels_per_point(),
        );
        harness.event(egui::Event::PointerMoved(before.inner.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -100000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(40);
        harness
            .state()
            .dialog_scroll
            .unwrap()
            .assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
        harness.get_by_label("キャンセル").click();
        harness.run_steps(2);
        assert!(harness.state().operation.is_none());
    }
}

#[test]
fn agent_registration_long_confirmation_vertical_resize_stays_shrunk() {
    use crate::test_ui::scroll_layout::HeightExpectation;
    for scale in [1.0, 2.0] {
        let mut state = injected(&Settings::default());
        if let DetectionState::Ready(_, detection) = &mut state.detection {
            detection.apps[0].config_paths = vec![PathBuf::from(format!(
                r"C:\{}\config.json",
                "長いフォルダ名\\".repeat(100)
            ))];
        }
        state.confirm(AppTarget::ClaudeDesktop, Action::Register, 0);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_pixels_per_point(scale)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |root, state| {
                    crate::test_ui::assert_logical_viewport(
                        root.ctx(),
                        egui::vec2(1093.0, 614.0),
                        scale,
                    );
                    draw_registration_dialog(root.ctx(), state, false, false, false);
                },
                state,
            );
        harness.run_steps(8);
        let window_rect = |harness: &egui_kittest::Harness<'_, AgentIntegrationState>| {
            harness
                .ctx
                .memory(|memory| {
                    memory.area_rect(egui::Id::unique("agent_registration_confirmation"))
                })
                .unwrap()
        };
        let original = window_rect(&harness);
        // Drag the bottom edge vertically, retaining the width and title position.
        let start = egui::pos2(original.center().x, original.bottom() - 1.0);
        let end = start - egui::vec2(0.0, original.height() * 0.3);
        harness.hover_at(start);
        harness.run_steps(1);
        harness.drag_at(start);
        harness.run_steps(1);
        harness.hover_at(end);
        harness.run_steps(2);
        harness.drop_at(end);
        harness.run_steps(2);
        let shrunk = window_rect(&harness);
        assert!(
            shrunk.height() < original.height() - 20.0,
            "resize must shrink the actual window: {original:?} -> {shrunk:?}"
        );
        let footer = harness.get_by_label("キャンセル").rect();
        for frame in 0..40 {
            harness.run_steps(1);
            assert_eq!(window_rect(&harness), shrunk, "frame={frame} scale={scale}");
            assert_eq!(harness.get_by_label("キャンセル").rect(), footer);
            for label in ["書き換える", "キャンセル", "Close window"] {
                let rect = harness.get_by_label(label).rect();
                assert!(
                    shrunk.contains_rect(rect) && harness.ctx.content_rect().contains_rect(rect)
                );
            }
        }
        harness.state().dialog_scroll.unwrap().assert_height(
            HeightExpectation::Scrolls,
            shrunk,
            harness.ctx.pixels_per_point(),
        );
        harness.get_by_label("キャンセル").click();
        harness.run_steps(2);
        assert!(harness.state().operation.is_none());
    }
}

#[test]
fn agent_integration_window_small_200_percent_controls_and_end_reachable() {
    use crate::test_ui::scroll_layout::HeightExpectation;
    for scale in [1.0, 2.0] {
        let mut app = crate::app::setup_app_for_test();
        app.open_agent_integration_dialog();
        let mut integration = injected(&app.settings);
        if let DetectionState::Ready(_, detection) = &mut integration.detection {
            for row in &mut detection.apps {
                row.message = Some(format!(
                    "確認に失敗しました: {}",
                    "非常に長いエラー文\\".repeat(60)
                ));
                row.config_paths = vec![PathBuf::from(format!(
                    r"C:\{}\config",
                    "長いフォルダ名\\".repeat(100)
                ))];
            }
        }
        integration.instructions = Some(AppTarget::ChatGpt);
        app.agent_integration_dialog = Some(Box::new(integration));
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_pixels_per_point(scale)
            .with_context_setup(|ctx| {
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .build_ui_state(
                move |root, app| {
                    crate::test_ui::assert_logical_viewport(
                        root.ctx(),
                        egui::vec2(1093.0, 614.0),
                        scale,
                    );
                    app.show_agent_integration_dialog(&root.ctx().clone());
                },
                app,
            );
        harness.run_steps(8);
        let viewport = harness.ctx.content_rect();
        assert!(viewport.contains_rect(harness.get_by_label("Close window").rect()));
        let before = harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .page_scroll
            .unwrap();
        let caption_permission = harness.get_by_label("AI 説明文を AI に見せる").rect();
        assert!(viewport.contains_rect(caption_permission));
        assert!(
            before.inner.contains_rect(caption_permission),
            "scale={scale}: caption permission {caption_permission:?} must be inside the page scroll {:?} (content {:?}, viewport {viewport:?})",
            before.inner,
            before.content
        );
        before.assert_height(
            HeightExpectation::Scrolls,
            viewport,
            harness.ctx.pixels_per_point(),
        );
        assert!(before.content.x <= before.inner.width() + 1.0);
        let transcript_permission = harness.get_by_label("文字起こしを AI に見せる").rect();
        harness.event(egui::Event::PointerMoved(before.inner.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(
                0.0,
                before.inner.center().y - transcript_permission.center().y,
            ),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(40);
        let transcript_permission = harness.get_by_label("文字起こしを AI に見せる").rect();
        assert!(viewport.contains_rect(transcript_permission));
        assert!(before.inner.contains_rect(transcript_permission));
        harness.event(egui::Event::PointerMoved(before.inner.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -100000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(40);
        harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .page_scroll
            .unwrap()
            .assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
        let last_copy = harness.get_all_by_label("コピー").last().unwrap().rect();
        assert!(viewport.contains_rect(last_copy));
        // The app controls precede the expanded instructions. With this long
        // path, those instructions alone exceed the viewport, so reaching their
        // last copy button puts the earlier controls above the scroll clip.
        // Navigate back with real wheel input and verify the control itself.
        let scroll = harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .page_scroll
            .unwrap();
        let settings_button = harness.get_by_label("設定を開く").rect();
        harness.event(egui::Event::PointerMoved(scroll.inner.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, scroll.inner.center().y - settings_button.center().y),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(40);
        let settings_button = harness.get_by_label("設定を開く").rect();
        let scroll = harness
            .state()
            .agent_integration_dialog
            .as_ref()
            .unwrap()
            .page_scroll
            .unwrap();
        assert!(
            viewport.contains_rect(settings_button) && scroll.inner.contains_rect(settings_button),
            "settings control must be reachable: scale={scale}, viewport={viewport:?}, scroll={scroll:?}, button={settings_button:?}"
        );
    }
}

#[test]
fn agent_recent_table_uses_page_width_and_natural_top_aligned_rows() {
    for width in [900.0, 360.0, 180.0] {
        let mut recent = vec![(
            "Claude Desktop".into(),
            "1.0".into(),
            "2026-11-01 12:34:56".into(),
        )];
        recent.extend((1..8).map(|_| {
            (
                "長".repeat(128),
                "v".repeat(64),
                "2026-11-01 12:34:56".into(),
            )
        }));
        let mut harness =
            crate::test_ui::builder()
                .with_size(egui::vec2(width, 3000.0))
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    |root,
                     (recent, measured): &mut (
                        Vec<(String, String, String)>,
                        Vec<[egui::Rect; 3]>,
                    )| {
                        *measured = draw_recent_table(root, recent);
                    },
                    (recent, Vec::new()),
                );
        harness.run_steps(5);
        let cells = &harness.state().1;
        assert_eq!(cells.len(), 8);
        let viewport = harness.ctx.content_rect();
        for (index, row) in cells.iter().enumerate() {
            let top = row[0].top();
            for cell in row {
                assert!(
                    (cell.top() - top).abs() <= 1.0,
                    "cells must be top aligned width={width}: {row:?}"
                );
                assert!(
                    cell.left() >= viewport.left() && cell.right() <= viewport.right(),
                    "column escaped page width={width}: {cell:?}"
                );
            }
            if index > 0 {
                let previous_bottom = cells[index - 1]
                    .iter()
                    .map(egui::Rect::bottom)
                    .fold(f32::NEG_INFINITY, f32::max);
                assert!(
                    (top - previous_bottom - 3.0).abs() <= 3.0,
                    "row adds blank height width={width}: previous={previous_bottom} next={top}"
                );
            }
        }
        if width == 900.0 {
            for cell in &cells[0] {
                assert!(
                    cell.height() < 24.0,
                    "normal name/date must fit a single natural line: {cell:?}"
                );
            }
            assert!(
                cells[0][2].width() > 100.0,
                "timestamp must remain readable"
            );
        }
    }
}

fn change_fixture(
    rows: usize,
) -> (
    AgentIntegrationState,
    crate::agent_ipc::changes::ChangeRecordId,
) {
    use crate::agent_ipc::changes::{
        ChangeController, ChangeCounts, ChangeRecord, ChangeRow, ChangeRowOutcome, ChangeRowResult,
    };
    let settings = Settings::default();
    let mut state = injected(&settings);
    let controller = ChangeController::new();
    let id = controller.publish(ChangeRecord {
        id: Default::default(),
        at: std::time::UNIX_EPOCH,
        client_name: "名乗った AI アプリの長い名前".repeat(10),
        tool: "add_to_collection".into(),
        collection: Some(crate::agent_ipc::changes::CollectionTarget {
            id: "collection-long-name".into(),
            name: "長いコレクション名".repeat(20),
        }),
        counts: ChangeCounts {
            changed: rows,
            ..Default::default()
        },
        summary: "非常に長いコレクション名への追加".repeat(12),
        rows: (0..rows)
            .map(|index| ChangeRow {
                item: format!(r"C:\写真\{}\項目{index}.jpg", "長いフォルダ名\\".repeat(12)),
                before: "未登録".repeat(15),
                after: "長いコレクション名".repeat(20),
                result: ChangeRowResult::Done(ChangeRowOutcome::Text(format!(
                    "変更しました {index}"
                ))),
            })
            .collect(),
        notice: String::new(),
    });
    state.changes = controller.records().lock().unwrap().entries().to_vec();
    (state, id)
}

#[test]
fn agent_changes_max_rows_long_text_small_200_percent_reaches_last_copy() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
    for scale in [1.0, 2.0] {
        let (state, id) = change_fixture(500);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_pixels_per_point(scale)
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |root, state| {
                    crate::test_ui::assert_logical_viewport(
                        root.ctx(),
                        egui::vec2(1093.0, 614.0),
                        scale,
                    );
                    root.spacing_mut().scroll = panel_scroll_style();
                    let output = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(root, |ui| {
                            egui::collapsing_header::CollapsingState::load_with_default_open(
                                ui.ctx(),
                                ui.make_persistent_id(("agent_change", id)),
                                true,
                            )
                            .store(ui.ctx());
                            draw_changes(ui, state);
                        });
                    root.ctx().data_mut(|data| {
                        data.insert_temp(
                            egui::Id::unique("changes_scroll"),
                            ScrollLayout::from_output(&output),
                        )
                    });
                },
                state,
            );
        harness.run_steps(8);
        let read = |harness: &egui_kittest::Harness<'_, AgentIntegrationState>| {
            harness.ctx.data(|data| {
                data.get_temp::<ScrollLayout>(egui::Id::unique("changes_scroll"))
                    .unwrap()
            })
        };
        let before = read(&harness);
        before.assert_height(
            HeightExpectation::Scrolls,
            harness.ctx.content_rect(),
            harness.ctx.pixels_per_point(),
        );
        assert!(
            before.content.x <= before.inner.width() + 1.0,
            "long text widened the page scale={scale}: {before:?}"
        );
        harness.event(egui::Event::PointerMoved(before.inner.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -1_000_000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        harness.run_steps(40);
        read(&harness).assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
        let viewport = harness.ctx.content_rect();
        let copies: Vec<_> = harness.get_all_by_label("コピー").collect();
        let last = copies.last().expect("500th row copy button");
        assert!(
            viewport.contains_rect(last.rect()),
            "last row copy not reachable scale={scale}"
        );
        last.click();
        harness.run_steps(1);
        assert!(harness.output().platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text.contains("項目499.jpg") && text.contains("前の値:") && text.contains("後の値:") && text.contains("結果: 変更しました 499"))
        }), "last row copy must contain its item, before, after and result");
    }
}

#[test]
fn agent_changes_copy_text_preserves_all_rows_and_results() {
    let (state, _) = change_fixture(2);
    let record = &state.changes[0];
    let copied = change_record_text(record);
    assert!(copied.contains("add_to_collection / 2 件"));
    for row in &record.rows {
        assert!(copied.contains(&change_row_text(row)));
    }
}

#[test]
fn agent_change_row_presentation_is_derived_from_typed_completion_state() {
    use crate::agent_ipc::changes::{ChangeRow, ChangeRowOutcome, ChangeRowResult};
    let mut row = ChangeRow {
        item: "page.png".into(),
        before: String::new(),
        after: String::new(),
        result: ChangeRowResult::Pending,
    };
    assert_eq!(
        change_row_text(&row),
        "項目: page.png\n前の値: 処理中\n後の値: 処理中\n結果: 処理中"
    );
    row.before = "#old".into();
    row.after = "#new".into();
    row.result = ChangeRowResult::Done(ChangeRowOutcome::Changed);
    assert_eq!(
        change_row_text(&row),
        "項目: page.png\n前の値: #old\n後の値: #new\n結果: 変更"
    );
    row.result = ChangeRowResult::Done(ChangeRowOutcome::Unchanged);
    assert!(change_row_text(&row).ends_with("結果: 変更なし"));
    row.result = ChangeRowResult::Failed("保存エラー".into());
    assert!(change_row_text(&row).ends_with("結果: 失敗: 保存エラー"));
    row.result = ChangeRowResult::Done(ChangeRowOutcome::Text("変更しました".into()));
    assert!(change_row_text(&row).ends_with("結果: 変更しました"));
}

#[test]
fn agent_changes_same_name_collections_show_and_copy_distinct_targets() {
    use crate::agent_ipc::changes::{ChangeController, CollectionTarget};
    let (mut state, _) = change_fixture(1);
    let controller = ChangeController::new();
    for id in ["collection-a", "collection-b"] {
        let mut record = (*state.changes[0]).clone();
        record.client_name = "fixture".into();
        record.summary = "追加".into();
        record.collection = Some(CollectionTarget {
            id: id.into(),
            name: "同じ名前".into(),
        });
        record.rows[0] = crate::agent_ipc::changes::ChangeRow {
            item: r"C:\写真\海.jpg".into(),
            before: "未登録".into(),
            after: "登録済み".into(),
            result: crate::agent_ipc::changes::ChangeRowResult::Done(
                crate::agent_ipc::changes::ChangeRowOutcome::Text("変更しました".into()),
            ),
        };
        controller.publish(record);
    }
    state.changes = controller.records().lock().unwrap().entries().to_vec();
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(900.0, 1000.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, state| {
                for record in &state.changes {
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        ui.make_persistent_id(("agent_change", record.id)),
                        true,
                    )
                    .store(ui.ctx());
                }
                draw_changes(ui, state);
            },
            state,
        );
    harness.run_steps(5);
    for (index, id) in ["collection-b", "collection-a"].into_iter().enumerate() {
        let target = format!("コレクション: 同じ名前\nコレクション ID: {id}");
        assert_eq!(harness.get_all_by_label(&target).count(), 1);
        let record = &harness.state().changes[index];
        assert!(change_record_text(record).contains(&target));
        assert!(change_row_copy_text(record, &record.rows[0]).contains(&target));
        for button in ["この変更をコピー", "コピー"] {
            harness.get_all_by_label(button).nth(index).unwrap().click();
            harness.run_steps(1);
            assert!(
                harness
                    .output()
                    .platform_output
                    .commands
                    .iter()
                    .any(|command| {
                        matches!(command, egui::OutputCommand::CopyText(text)
                    if text.contains(&target) && text.contains(r"C:\写真\海.jpg"))
                    }),
                "{button} must retain the target id and name: {id}"
            );
        }
    }
}

#[test]
fn agent_integration_is_nonmodal_until_registration_and_preserves_preferences_permissions() {
    let mut app = crate::app::setup_app_for_test();
    let mut edited = (*app.settings).clone();
    app.open_agent_integration_dialog();
    app.agent_integration_dialog = Some(Box::new(injected(&app.settings)));
    assert!(!app.agent_registration_dialog_open());
    app.settings.agent_level = AgentLevel::Organize;
    app.settings.agent_show_thumbnails = true;
    app.settings.agent_show_gps = true;
    app.settings.agent_show_sidecars = true;
    app.settings.agent_show_ai_captions = true;
    app.settings.agent_show_transcripts = true;
    crate::ui_dialogs::preferences::prepare_preferences_settings_for_commit(
        &mut edited,
        &mut app.app.settings,
    );
    assert_eq!(edited.agent_level, AgentLevel::Organize);
    assert!(
        edited.agent_show_thumbnails
            && edited.agent_show_gps
            && edited.agent_show_sidecars
            && edited.agent_show_ai_captions
            && edited.agent_show_transcripts
    );
    app.agent_integration_dialog.as_mut().unwrap().confirm(
        AppTarget::ClaudeDesktop,
        Action::Register,
        0,
    );
    assert!(app.agent_registration_dialog_open());
    assert!(app.common_modal_dialog_open());
}

#[test]
fn agent_integration_immediate_permissions_commit_snapshot_and_epoch() {
    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let read = || crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    let mut previous = read();
    let mut last_selection = PermissionSelection::from(&*app.settings);
    for selection in [
        PermissionSelection {
            auto_tags: false,
            current_view: false,
            settings: false,

            level: AgentLevel::Organize,
            thumbnails: false,
            gps: false,
            sidecars: false,
            ai_captions: false,
            transcripts: false,
        },
        PermissionSelection {
            auto_tags: false,
            current_view: false,
            settings: false,

            level: AgentLevel::Organize,
            thumbnails: true,
            gps: false,
            sidecars: false,
            ai_captions: false,
            transcripts: false,
        },
        PermissionSelection {
            auto_tags: false,
            current_view: false,
            settings: false,

            level: AgentLevel::Organize,
            thumbnails: true,
            gps: true,
            sidecars: false,
            ai_captions: false,
            transcripts: false,
        },
        PermissionSelection {
            auto_tags: false,
            current_view: false,
            settings: false,

            level: AgentLevel::Organize,
            thumbnails: true,
            gps: true,
            sidecars: false,
            ai_captions: true,
            transcripts: false,
        },
        PermissionSelection {
            auto_tags: false,
            current_view: false,
            settings: false,

            level: AgentLevel::Organize,
            thumbnails: true,
            gps: true,
            sidecars: false,
            ai_captions: true,
            transcripts: true,
        },
        PermissionSelection {
            auto_tags: false,
            current_view: false,
            settings: false,

            level: AgentLevel::Organize,
            thumbnails: true,
            gps: true,
            sidecars: false,
            ai_captions: true,
            transcripts: false,
        },
        PermissionSelection {
            auto_tags: false,
            current_view: false,
            settings: false,

            level: AgentLevel::ReadOnly,
            thumbnails: true,
            gps: true,
            sidecars: false,
            ai_captions: true,
            transcripts: false,
        },
    ] {
        app.commit_agent_permissions(&ctx, selection);
        assert_eq!(PermissionSelection::from(&*app.settings), selection);
        let current = read();
        assert_eq!(current.0.level, selection.level);
        assert_eq!(current.0.thumbnails, selection.thumbnails);
        assert_eq!(current.0.gps, selection.gps);
        assert_eq!(current.0.sidecars, selection.sidecars);
        assert_eq!(current.0.ai_captions, selection.ai_captions);
        assert_eq!(current.0.transcripts, selection.transcripts);
        assert_ne!(current.1, previous.1);
        previous = current;
        last_selection = selection;
    }
    app.flush_agent_permission_saver_for_test();
    let persisted = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(PermissionSelection::from(&persisted), last_selection);
    assert_eq!(read(), previous);
}

#[test]
fn agent_integration_guide_permissions_commit_and_survive_existing_control_edits() {
    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let mut selection = PermissionSelection::from(&*app.settings);
    selection.level = AgentLevel::ReadOnly;
    for (view, settings) in [(true, false), (true, true), (false, true), (false, false)] {
        let before = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
        selection.current_view = view;
        selection.settings = settings;
        app.commit_agent_permissions(&ctx, selection);
        assert_eq!(PermissionSelection::from(&*app.settings), selection);
        let saved = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
        assert_eq!(saved.0.current_view, view);
        assert_eq!(saved.0.settings, settings);
        assert_ne!(saved.1, before.1);
        app.flush_agent_permission_saver_for_test();
        let loaded = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
        assert_eq!(loaded.agent_show_current_view, view);
        assert_eq!(loaded.agent_allow_settings, settings);
        selection = PermissionSelection::from(&*app.settings);
        selection.thumbnails = !selection.thumbnails;
        app.commit_agent_permissions(&ctx, selection);
        assert_eq!(app.settings.agent_show_current_view, view);
        assert_eq!(app.settings.agent_allow_settings, settings);
    }
}

#[test]
fn agent_sidecar_permission_exposure_and_immediate_commit_are_independent_of_gps() {
    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let read = || crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    let mut selection = PermissionSelection::from(&*app.settings);
    selection.level = AgentLevel::ReadOnly;
    app.commit_agent_permissions(&ctx, selection);
    let mut previous = read();
    for allowed in [true, false] {
        selection.sidecars = allowed;
        app.commit_agent_permissions(&ctx, selection);
        assert_eq!(PermissionSelection::from(&*app.settings), selection);
        let current = read();
        assert_eq!(current.0.sidecars, allowed);
        assert!(!current.0.gps);
        assert_ne!(current.1, previous.1);
        app.flush_agent_permission_saver_for_test();
        assert_eq!(
            crate::settings_db::with_db_result(|db| db.load_into_settings())
                .unwrap()
                .agent_show_sidecars,
            allowed
        );
        let rows = exposure(selection);
        assert_eq!(
            rows.shown
                .iter()
                .any(|line| line.starts_with("画像の横のファイル")),
            allowed
        );
        assert_eq!(
            rows.hidden
                .contains(&"画像の横のファイル (JSON・TXT) の中身"),
            !allowed
        );
        previous = current;
    }
    selection.gps = true;
    assert!(
        !exposure(selection)
            .shown
            .iter()
            .any(|line| line.starts_with("画像の横のファイル"))
    );
    selection.level = AgentLevel::Disabled;
    selection.sidecars = true;
    assert!(
        !exposure(selection)
            .shown
            .iter()
            .any(|line| line.starts_with("画像の横のファイル"))
    );
}

#[test]
fn agent_integration_checkbox_save_failure_keeps_live_memory_and_notifies_user() {
    let mut harness = app_harness();
    assert!(harness.state().settings.save_checked());
    let read = || crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    let before = read();
    harness.run_steps(5);
    // AppTestEnv owns the test-global data-dir lock and resets suppression on drop.
    crate::settings_db::set_save_suppressed(true);
    harness.get_by_label("縮小画像を AI に見せる").click();
    harness.run_steps(3);
    assert!(harness.state().settings.agent_show_thumbnails);
    harness.state_mut().flush_agent_permission_saver_for_test();
    // The global accessor fails closed for reads too while suppression is set.
    // Re-enable only the test accessor after proving the failed worker save did not
    // clear suppression; no application save runs between this and the read.
    assert!(crate::settings_db::save_suppressed());
    crate::settings_db::set_save_suppressed(false);
    let live = read();
    assert!(live.0.thumbnails);
    assert_ne!(live.1, before.1);
    let persisted = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert!(!persisted.agent_show_thumbnails);
    assert!(
        harness
            .state()
            .fs_feedback_toast
            .as_ref()
            .unwrap()
            .0
            .contains("AI 連携の設定を保存できませんでした")
    );
    assert!(harness.state().agent_integration_dialog.is_some());
}

#[test]
fn agent_integration_checkbox_commits_without_preferences_or_ok() {
    let mut harness = app_harness();
    harness.run_steps(5);
    assert!(!harness.state().show_preferences);
    harness.get_by_label("縮小画像を AI に見せる").click();
    harness.run_steps(3);
    assert!(harness.state().settings.agent_show_thumbnails);
    let saved = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert!(saved.0.thumbnails);
    harness
        .get_by_label("撮影位置 (GPS) を AI に見せる")
        .click();
    harness.run_steps(3);
    assert!(harness.state().settings.agent_show_gps);
    let saved = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert!(saved.0.gps);
    let before_caption = saved;
    harness.get_by_label("AI 説明文を AI に見せる").click();
    harness.run_steps(3);
    assert!(harness.state().settings.agent_show_ai_captions);
    let saved = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert!(saved.0.ai_captions);
    assert_ne!(saved.1, before_caption.1);
    harness.get_by_label("AI 説明文を AI に見せる").click();
    harness.run_steps(3);
    assert!(!harness.state().settings.agent_show_ai_captions);
    let revoked = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert!(!revoked.0.ai_captions);
    assert_ne!(revoked.1, saved.1);
    let transcript_permission = harness.get_by_label("文字起こしを AI に見せる").rect();
    let scroll = harness
        .state()
        .agent_integration_dialog
        .as_ref()
        .unwrap()
        .page_scroll
        .unwrap();
    harness.event(egui::Event::PointerMoved(scroll.inner.center()));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(
            0.0,
            scroll.inner.center().y - transcript_permission.center().y,
        ),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(40);
    harness.get_by_label("文字起こしを AI に見せる").click();
    harness.run_steps(3);
    assert!(harness.state().settings.agent_show_transcripts);
    let saved = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert!(saved.0.transcripts);
    assert_ne!(saved.1, revoked.1);
    harness.get_by_label("文字起こしを AI に見せる").click();
    harness.run_steps(3);
    assert!(!harness.state().settings.agent_show_transcripts);
    let revoked = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert!(!revoked.0.transcripts);
    assert_ne!(revoked.1, saved.1);
    harness.state_mut().flush_agent_permission_saver_for_test();
    let persisted = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert!(persisted.agent_show_thumbnails && persisted.agent_show_gps);
    assert!(!persisted.agent_show_ai_captions && !persisted.agent_show_transcripts);
}

#[test]
fn agent_auto_tag_checkbox_commits_epoch_and_preferences_ok_preserves_revocation() {
    let mut harness = app_harness_at_size(egui::vec2(1093.0, 1000.0));
    harness.run_steps(5);
    let read = || crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    let before = read();
    harness
        .get_by_label("AI が付けたタグを AI に見せる")
        .click();
    harness.run_steps(3);
    let allowed = read();
    assert!(allowed.0.auto_tags && harness.state().settings.agent_show_auto_tags);
    assert_ne!(before.1, allowed.1);

    harness
        .state_mut()
        .open_preferences_page(crate::ui_dialogs::preferences::PreferencesPage::General);
    harness.state_mut().ensure_preferences_state_for_test();
    assert!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .agent_show_auto_tags
    );
    harness
        .get_by_label("AI が付けたタグを AI に見せる")
        .click();
    harness.run_steps(3);
    let revoked = read();
    assert!(!revoked.0.auto_tags);
    assert_ne!(allowed.1, revoked.1);
    let ctx = harness.ctx.clone();
    harness.state_mut().apply_preferences_dialog(&ctx);
    assert!(!harness.state().settings.agent_show_auto_tags);
    assert_eq!(read(), revoked);
    harness.state_mut().flush_agent_permission_saver_for_test();
    assert_eq!(read(), revoked);
}

#[test]
fn agent_auto_tag_exposure_follows_permission_and_keeps_modifications_manual() {
    for level in [
        AgentLevel::Disabled,
        AgentLevel::ReadOnly,
        AgentLevel::ReadAndOpen,
        AgentLevel::Organize,
    ] {
        for allowed in [false, true] {
            let mut selection = PermissionSelection::from(&Settings::default());
            selection.level = level;
            selection.auto_tags = allowed;
            let summary = exposure(selection);
            assert_eq!(
                summary
                    .shown
                    .iter()
                    .any(|line| line.starts_with("AI が付けたタグ")),
                level != AgentLevel::Disabled && allowed
            );
            if level != AgentLevel::Disabled {
                assert_eq!(summary.hidden.contains(&"AI が付けたタグ"), !allowed);
            }
            assert!(
                summary
                    .actions
                    .iter()
                    .all(|line| !line.contains("AI が付けたタグ"))
            );
        }
    }
}

#[test]
fn agent_permission_commit_takes_effect_in_memory_without_ui_thread_disk_write() {
    use std::time::Duration;

    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let ui_thread = std::thread::current().id();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let saver = AgentPermissionSaver::spawn_with_persist(
        &ctx,
        Box::new(move |snapshot, should_skip| {
            let _ = entered_tx.send(std::thread::current().id());
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5));
            crate::settings::save_agent_permission_worker(snapshot, || should_skip())
        }),
    )
    .unwrap();
    app.install_agent_permission_saver_for_test(saver);

    let before = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    let mut selection = PermissionSelection::from(&*app.settings);
    selection.level = AgentLevel::ReadAndOpen;
    selection.thumbnails = true;
    selection.sidecars = true;

    app.commit_agent_permissions(&ctx, selection);

    // Worker has started on a background thread and is still blocked before SQLite write.
    let worker_thread = entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(worker_thread, ui_thread);
    assert_eq!(PermissionSelection::from(&*app.settings), selection);

    // Next MCP request immediately sees the new permission and epoch in memory.
    let live = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert_eq!(live.0, PermissionSnapshot::from(selection));
    assert_ne!(live.1, before.1);

    // Disk DB has NOT been written yet by the UI thread.
    let disk_before_unblock =
        crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(disk_before_unblock.agent_level, AgentLevel::Disabled);
    assert!(!disk_before_unblock.agent_show_thumbnails);
    assert!(!disk_before_unblock.agent_show_sidecars);

    release_tx.send(()).unwrap();
    app.flush_agent_permission_saver_for_test();

    // After worker finishes, disk matches selection and epoch did not advance twice.
    let disk_after = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(PermissionSelection::from(&disk_after), selection);
    let after = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert_eq!(after, live);
    assert!(app.fs_feedback_toast.is_none());
}

#[test]
fn agent_permission_rapid_changes_coalesce_in_order_and_persist_latest_state() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let (first_started_tx, first_started_rx) = mpsc::channel();
    let (release_first_tx, release_first_rx) = mpsc::channel();
    let release_first_rx = Mutex::new(release_first_rx);
    let first_blocked = AtomicBool::new(true);
    let written = Arc::new(Mutex::new(Vec::new()));
    let written_worker = Arc::clone(&written);

    let saver = AgentPermissionSaver::spawn_with_persist(
        &ctx,
        Box::new(move |snapshot, should_skip| {
            if first_blocked.swap(false, Ordering::AcqRel) {
                let _ = first_started_tx.send(());
                let _ = release_first_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5));
            }
            if should_skip() {
                return Ok(());
            }
            written_worker.lock().unwrap().push(snapshot);
            crate::settings::save_agent_permission_worker(snapshot, || should_skip())
        }),
    )
    .unwrap();
    app.install_agent_permission_saver_for_test(saver);

    let mut p1 = PermissionSelection::from(&*app.settings);
    p1.level = AgentLevel::ReadOnly;
    let mut p2 = p1;
    p2.thumbnails = true;
    let mut p3 = p2;
    p3.gps = true;
    let mut p4 = p3;
    p4.level = AgentLevel::Organize;
    p4.thumbnails = false;
    p4.sidecars = true;

    app.commit_agent_permissions(&ctx, p1);
    first_started_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    let e1 = crate::settings_db::with_db_result(|db| db.load_agent_permission())
        .unwrap()
        .1;

    // Submit rapid consecutive changes while the first job is blocked.
    app.commit_agent_permissions(&ctx, p2);
    let e2 = crate::settings_db::with_db_result(|db| db.load_agent_permission())
        .unwrap()
        .1;
    app.commit_agent_permissions(&ctx, p3);
    let e3 = crate::settings_db::with_db_result(|db| db.load_agent_permission())
        .unwrap()
        .1;
    app.commit_agent_permissions(&ctx, p4);
    let live_p4 = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert_eq!(live_p4.0, PermissionSnapshot::from(p4));
    assert_ne!(e1, e2);
    assert_ne!(e2, e3);
    assert_ne!(e3, live_p4.1);

    release_first_tx.send(()).unwrap();
    app.flush_agent_permission_saver_for_test();

    // Stale p1 was skipped and intermediate p2/p3 coalesced into p4.
    assert_eq!(*written.lock().unwrap(), vec![PermissionSnapshot::from(p4)]);
    let persisted = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(PermissionSelection::from(&persisted), p4);
    let after_p4 = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert_eq!(after_p4, live_p4);

    // Rapid round-trip back to p4 still advances epoch even when disk value matches p4.
    app.commit_agent_permissions(&ctx, p1);
    app.commit_agent_permissions(&ctx, p4);
    let after_roundtrip =
        crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert_eq!(after_roundtrip.0, PermissionSnapshot::from(p4));
    assert_ne!(after_roundtrip.1, live_p4.1);
    app.flush_agent_permission_saver_for_test();
    let settled = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert_eq!(settled, after_roundtrip);
}

#[test]
fn agent_permission_save_failure_notifies_without_retry_or_rollback_after_dialog_close() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_worker = Arc::clone(&attempts);
    let saver = AgentPermissionSaver::spawn_with_persist(
        &ctx,
        Box::new(move |_snapshot, _should_skip| {
            attempts_worker.fetch_add(1, Ordering::AcqRel);
            Err("simulated disk full".into())
        }),
    )
    .unwrap();
    app.install_agent_permission_saver_for_test(saver);
    app.open_agent_integration_dialog();

    let mut selection = PermissionSelection::from(&*app.settings);
    selection.level = AgentLevel::ReadOnly;
    selection.thumbnails = true;
    app.commit_agent_permissions(&ctx, selection);
    // Close the dialog before the worker finishes: root poll still delivers the notice.
    app.agent_integration_dialog = None;

    app.flush_agent_permission_saver_for_test();
    assert_eq!(attempts.load(Ordering::Acquire), 1);
    assert_eq!(PermissionSelection::from(&*app.settings), selection);
    let live = crate::settings_db::with_db_result(|db| db.load_agent_permission()).unwrap();
    assert_eq!(live.0, PermissionSnapshot::from(selection));
    let persisted = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(persisted.agent_level, AgentLevel::Disabled);
    assert!(!persisted.agent_show_thumbnails);
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .unwrap()
            .0
            .contains("AI 連携の設定を保存できませんでした")
    );
}

#[test]
fn agent_permission_worker_disconnect_notifies_once_and_recovers_on_next_change() {
    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let saver = AgentPermissionSaver::spawn_with_persist(
        &ctx,
        Box::new(|_snapshot, _should_skip| panic!("simulated worker disconnect")),
    )
    .unwrap();
    app.install_agent_permission_saver_for_test(saver);

    let mut first = PermissionSelection::from(&*app.settings);
    first.level = AgentLevel::ReadOnly;
    app.commit_agent_permissions(&ctx, first);
    app.flush_agent_permission_saver_for_test();

    assert!(app.agent_permission_saver.is_none());
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .unwrap()
            .0
            .contains("AI 連携の設定を保存できませんでした")
    );

    // Next permission edit spawns a fresh worker and persists normally.
    app.fs_feedback_toast = None;
    let mut second = first;
    second.thumbnails = true;
    app.commit_agent_permissions(&ctx, second);
    app.flush_agent_permission_saver_for_test();

    assert!(app.agent_permission_saver.is_some());
    assert!(app.fs_feedback_toast.is_none());
    let persisted = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(PermissionSelection::from(&persisted), second);
}

#[test]
fn agent_permission_stale_failure_superseded_by_newer_success_suppresses_stale_warning() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let mut app = crate::app::setup_app_for_test();
    assert!(app.settings.save_checked());
    let ctx = egui::Context::default();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let fail_first = AtomicBool::new(true);

    let saver = AgentPermissionSaver::spawn_with_persist(
        &ctx,
        Box::new(move |snapshot, should_skip| {
            if fail_first.swap(false, Ordering::AcqRel) {
                let _ = started_tx.send(());
                let _ = release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5));
                return Err("stale write failure".into());
            }
            crate::settings::save_agent_permission_worker(snapshot, || should_skip())
        }),
    )
    .unwrap();
    app.install_agent_permission_saver_for_test(saver);

    let mut first = PermissionSelection::from(&*app.settings);
    first.level = AgentLevel::ReadOnly;
    app.commit_agent_permissions(&ctx, first);
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let mut second = first;
    second.gps = true;
    app.commit_agent_permissions(&ctx, second);
    release_tx.send(()).unwrap();
    app.flush_agent_permission_saver_for_test();

    assert!(app.fs_feedback_toast.is_none());
    let persisted = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(PermissionSelection::from(&persisted), second);
}
