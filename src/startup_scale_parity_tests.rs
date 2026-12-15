//! Copy this file unchanged to the egui 0.37 tree (0736fb97f) and register it in
//! lib.rs with `#[cfg(all(test, windows))] mod startup_scale_parity_tests;`.
//! Keep the viewport/root helpers local: the comparison must not depend on the
//! egui 0.38 migration's changes to tests/support/ui_harness.rs.

mod gpu_tests {
    use egui_kittest::{Harness, kittest::NodeT, kittest::Queryable};
    use std::collections::{HashMap, HashSet};

    // The startup requirement is logical points. At DPI 1.5 the continuous
    // physical extent is 1639.5x921; kittest's wgpu.rs:175-178 (both versions)
    // rounds the framebuffer extent, producing 1640x921. Do not round the
    // logical request back from that integer pixel extent. DPI 2 gives 2186x1228.
    const LOGICAL_SIZE: egui::Vec2 = egui::vec2(1093.0, 614.0);

    #[derive(Clone, Copy, Debug)]
    enum Dialog {
        FirstSetup,
        WhatsNew,
        PreviousRunNotice,
        ContentRestorePrompt,
    }

    impl Dialog {
        fn buttons(self) -> &'static [&'static str] {
            match self {
                Self::FirstSetup => &["開始"],
                Self::WhatsNew => &["すべての変更を見る", "閉じる"],
                Self::PreviousRunNotice => &["報告用の文をコピー", "閉じる"],
                Self::ContentRestorePrompt => &["閉じる", "復元する"],
            }
        }

        fn has_title_close(self) -> bool {
            matches!(self, Self::WhatsNew | Self::PreviousRunNotice)
        }
    }

    #[derive(Default)]
    struct State {
        passes: usize,
        watched: Vec<egui::Id>,
        responses: HashMap<egui::Id, egui::Response>,
        clicked: HashSet<egui::Id>,
    }

    /// Assert on the initial drawing callback too. Native DPI is supplied by
    /// Harness's first RawInput, never user zoom.
    fn assert_viewport(ctx: &egui::Context, scale: f32) {
        assert_eq!(ctx.zoom_factor(), 1.0);
        assert_eq!(ctx.native_pixels_per_point(), Some(scale));
        assert_eq!(ctx.pixels_per_point(), scale);
        let viewport = ctx.content_rect();
        assert_eq!(viewport.min, egui::Pos2::ZERO);
        // Pristine egui 0.37 context.rs:3406-3407 and 0.38:3442-3443 use
        // InputState::content_rect().round_ui(). In both emath versions,
        // gui_rounding.rs:18,58-59,158-162 rounds endpoints to q=1/32pt.
        // With min=0 exact, each size component's maximum error is q/2;
        // the corresponding physical error is q/2 * scale. Vec2 Debug's
        // one decimal is display rounding, not a 0.1pt viewport quantum.
        for (actual, expected) in [
            (viewport.width(), LOGICAL_SIZE.x),
            (viewport.height(), LOGICAL_SIZE.y),
        ] {
            let arithmetic = 4.0 * f32::EPSILON * expected.abs().max(1.0);
            let budget = egui::emath::GUI_ROUNDING * 0.5 + arithmetic;
            assert!(
                (actual - expected).abs() <= budget,
                "logical viewport changed: {viewport:?}, requested {LOGICAL_SIZE:?}, native DPI {scale}, point budget={budget}"
            );
        }
    }

    /// A Context-root fixture owns the entire viewport. A nonallocating child
    /// avoids enlarging/painting the Harness wrapper's additional 8pt margin.
    fn viewport_ui(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui)) {
        let viewport = ui.ctx().content_rect();
        let mut root = ui.new_child(egui::UiBuilder::new().max_rect(viewport));
        root.set_clip_rect(viewport);
        draw(&mut root);
    }

    fn restore_rows() -> Vec<crate::ui_dialogs::content_restore::ContentRestoreUiRow> {
        use crate::ui_dialogs::content_restore::{ContentRestoreUiRow, ContentRestoreUiSource};

        vec![
            ContentRestoreUiRow {
                file_name: "IMG_0421.jpg".to_owned(),
                selected: true,
                source_index: 0,
                sources: vec![ContentRestoreUiSource {
                    path: r"D:\photo\2025\IMG_0421.jpg".to_owned(),
                    source_exists: false,
                }],
            },
            ContentRestoreUiRow {
                file_name: "chapter03.cbz".to_owned(),
                selected: true,
                source_index: 0,
                sources: vec![
                    ContentRestoreUiSource {
                        path: r"D:\manga\chapter03.cbz".to_owned(),
                        source_exists: true,
                    },
                    ContentRestoreUiSource {
                        path: r"E:\archive\chapter03.cbz".to_owned(),
                        source_exists: true,
                    },
                ],
            },
            ContentRestoreUiRow {
                file_name: "scan.pdf".to_owned(),
                selected: false,
                source_index: 0,
                sources: vec![ContentRestoreUiSource {
                    path: r"E:\old\scan.pdf".to_owned(),
                    source_exists: true,
                }],
            },
        ]
    }

    fn harness(dialog: Dialog, scale: f32) -> Harness<'static, State> {
        let mut rows = restore_rows();
        let mut dont_ask_again = false;
        let report = crate::previous_run_diagnostics::PreviousRunReport::from_sections(
            "前回の正常終了を確認できませんでした。\n原因は記録されていません。強制終了・電源断などでも、この表示になります。".to_owned(),
            "最終記録時刻: 2026-10-30 19:23:45 (UTC+09:00) / 終了との間隔不明\nmIV 4.10.0 / 記録ID core-1234-5678\n最終記録以降に状態が変わった可能性があります。\n".repeat(20),
        );
        // Retain the shared product DX12/Vulkan renderer policy in both trees.
        crate::test_ui::builder()
            .with_size(LOGICAL_SIZE)
            .with_pixels_per_point(scale)
            .with_theme(egui::Theme::Dark)
            .with_context_setup(|ctx| {
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .build_ui_state(
                move |ui, state: &mut State| {
                    let ctx = ui.ctx().clone();
                    assert_viewport(&ctx, scale);
                    state.passes += 1;
                    // 0.37 defaults to 3pt; 0.38's mIV theme restores that spacing.
                    assert_eq!(ctx.global_style().spacing.item_spacing.y, 3.0);
                    assert!(ctx.global_style().visuals.dark_mode);
                    viewport_ui(ui, |ui| {
                        let panel = egui::CentralPanel::default();
                        let panel = if matches!(dialog, Dialog::FirstSetup | Dialog::WhatsNew) {
                            panel.frame(egui::Frame::NONE)
                        } else {
                            panel
                        };
                        panel.show(ui, |ui| match dialog {
                            Dialog::FirstSetup | Dialog::WhatsNew => {
                                crate::ui_dialogs::draw_startup_dialog_snapshot_fixture(
                                    ui,
                                    if matches!(dialog, Dialog::FirstSetup) {
                                        "first_setup"
                                    } else {
                                        "whats_new"
                                    },
                                );
                            }
                            Dialog::PreviousRunNotice => {
                                let _ = crate::ui_previous_run_notice::draw(&ctx, &report);
                            }
                            Dialog::ContentRestorePrompt => {
                                ui.heading("画像一覧");
                                ui.label("モーダル表示中は背景の一覧を操作できません。");
                                let _ = crate::ui_dialogs::content_restore::render_content_restore_modal(
                                    &ctx,
                                    &mut rows,
                                    &mut dont_ask_again,
                                );
                            }
                        });
                    });
                    // Capture in the final drawing pass, rather than selecting a
                    // discarded pass's response after Context::run has finished.
                    state.responses.clear();
                    for &id in &state.watched {
                        if let Some(response) = ctx.read_response(id) {
                            if response.clicked() {
                                state.clicked.insert(id);
                            }
                            state.responses.insert(id, response);
                        }
                    }
                },
                State::default(),
            )
    }

    fn widget_id(node_id: impl Into<u128>) -> egui::Id {
        // Both trees use accesskit_consumer 0.39: the upper 64 bits hold the
        // original egui widget ID, and the lower bits hold the tree index.
        let local_id = (node_id.into() >> 64) as u64;
        unsafe { egui::Id::from_high_entropy_bits(local_id) }
    }

    fn snapshot(dialog: Dialog, scale: f32, name: &str) {
        let mut harness = harness(dialog, scale);
        harness.run_steps(12);
        assert!(harness.state().passes >= 13, "include the initial input");
        assert_viewport(&harness.ctx, scale);
        let viewport = harness.ctx.content_rect();
        let mut labels = dialog.buttons().to_vec();
        assert_eq!(
            harness.query_by_label("Close window").is_some(),
            dialog.has_title_close(),
            "{dialog:?}: title close control"
        );
        if dialog.has_title_close() {
            labels.push("Close window");
        }
        let controls: Vec<_> = labels
            .into_iter()
            .map(|label| {
                let node = harness.get_by_label(label);
                assert!(
                    viewport.contains_rect(node.rect()),
                    "{dialog:?}/{scale}/{label}: AccessKit rect {:?}",
                    node.rect()
                );
                (label, widget_id(node.accesskit_node().id()))
            })
            .collect();
        harness.state_mut().watched = controls.iter().map(|(_, id)| *id).collect();
        harness.run_steps(3);
        for &(label, id) in &controls {
            let response = &harness.state().responses[&id];
            assert!(response.enabled(), "{dialog:?}/{scale}/{label}");
            assert!(viewport.contains_rect(response.rect));
            assert!(response.interact_rect.contains_rect(response.rect));
            let pos = response.rect.center();
            harness.hover_at(pos);
            harness.run_steps(3);
            let response = &harness.state().responses[&id];
            assert!(
                response.contains_pointer() && response.hovered(),
                "{dialog:?}/{scale}/{label}: clipped or covered"
            );
            assert!(response.interact_rect.contains_rect(response.rect));
        }
        harness.hover_at(egui::Pos2::ZERO);
        harness.run_steps(3);
        harness.snapshot(name);
        // Pure fixtures discard actions: no settings save, URL open, worker,
        // file restore, or application exit. Copy only reaches Harness output.
        for (label, id) in controls {
            let pos = harness.state().responses[&id].rect.center();
            harness.hover_at(pos);
            harness.run_steps(3);
            for pressed in [true, false] {
                harness.event(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                harness.step();
            }
            assert!(
                harness.state().clicked.contains(&id),
                "{dialog:?}/{scale}/{label}: click did not reach control"
            );
        }
    }

    #[test]
    fn startup_scale_parity_startup_first_setup_ui150_dark() {
        snapshot(
            Dialog::FirstSetup,
            1.5,
            "startup_scale_parity_startup_first_setup_ui150_dark",
        );
    }

    #[test]
    fn startup_scale_parity_startup_first_setup_ui200_dark() {
        snapshot(
            Dialog::FirstSetup,
            2.0,
            "startup_scale_parity_startup_first_setup_ui200_dark",
        );
    }

    #[test]
    fn startup_scale_parity_startup_whats_new_ui150_dark() {
        snapshot(
            Dialog::WhatsNew,
            1.5,
            "startup_scale_parity_startup_whats_new_ui150_dark",
        );
    }

    #[test]
    fn startup_scale_parity_startup_whats_new_ui200_dark() {
        snapshot(
            Dialog::WhatsNew,
            2.0,
            "startup_scale_parity_startup_whats_new_ui200_dark",
        );
    }

    #[test]
    fn startup_scale_parity_previous_run_notice_ui150_dark() {
        snapshot(
            Dialog::PreviousRunNotice,
            1.5,
            "startup_scale_parity_previous_run_notice_ui150_dark",
        );
    }

    #[test]
    fn startup_scale_parity_previous_run_notice_ui200_dark() {
        snapshot(
            Dialog::PreviousRunNotice,
            2.0,
            "startup_scale_parity_previous_run_notice_ui200_dark",
        );
    }

    #[test]
    fn startup_scale_parity_content_restore_prompt_ui150_dark() {
        snapshot(
            Dialog::ContentRestorePrompt,
            1.5,
            "startup_scale_parity_content_restore_prompt_ui150_dark",
        );
    }

    #[test]
    fn startup_scale_parity_content_restore_prompt_ui200_dark() {
        snapshot(
            Dialog::ContentRestorePrompt,
            2.0,
            "startup_scale_parity_content_restore_prompt_ui200_dark",
        );
    }
}
