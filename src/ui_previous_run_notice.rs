//! Modeless presentation of immutable, already formatted diagnostic reports.
//! The owner decides when to present each report and retains its closed state.

const COPY_LABEL: &str = "報告用の文をコピー";
const CLOSE_LABEL: &str = "閉じる";
const DETAILS_LABEL: &str = "詳細（報告用）";
use crate::previous_run_diagnostics::PreviousRunReport;

/// Returns true only when the user closes this notice. No I/O or live diagnostics
/// are performed here; copying requires an explicit click and uses the displayed text.
pub(crate) fn draw(ctx: &egui::Context, report: &PreviousRunReport) -> bool {
    draw_previous_notice(ctx, report).closed
}

pub(crate) fn draw_ai_failure(
    ctx: &egui::Context,
    report: Option<&crate::ai::failure_notice::AiFailureReport>,
) -> bool {
    report.is_some_and(|report| draw_ai_failure_notice(ctx, report).closed)
}

fn draw_previous_notice(ctx: &egui::Context, report: &PreviousRunReport) -> DrawResult {
    draw_notice(
        ctx,
        "前回の終了について",
        "previous_run",
        report.summary(),
        None,
        report.details(),
        report.body(),
    )
}

fn draw_ai_failure_notice(
    ctx: &egui::Context,
    report: &crate::ai::failure_notice::AiFailureReport,
) -> DrawResult {
    draw_notice(
        ctx,
        "AI 補正の結果について",
        "ai_failure",
        crate::ai::failure_notice::DESCRIPTION,
        Some(&crate::ai::failure_notice::CONTACTS),
        &report.body,
        &report.body,
    )
}

#[derive(Default)]
struct DrawResult {
    closed: bool,
    #[cfg(test)]
    body: Option<crate::test_ui::scroll_layout::ScrollLayout>,
    #[cfg(test)]
    controls: Vec<egui::Response>,
    #[cfg(test)]
    heading: Option<egui::Response>,
    #[cfg(test)]
    summary: Option<egui::Rect>,
    #[cfg(test)]
    contacts: Vec<egui::Response>,
    #[cfg(test)]
    contact_copies: Vec<egui::Response>,
    #[cfg(test)]
    labels: Vec<egui::Response>,
    #[cfg(test)]
    scroll: Option<crate::test_ui::scroll_layout::ScrollLayout>,
    #[cfg(test)]
    body_row_height: f32,
}

fn draw_notice(
    ctx: &egui::Context,
    title: &str,
    id: &str,
    description: &str,
    contacts: Option<&[(&str, &str); 2]>,
    details: &str,
    copy_text: &str,
) -> DrawResult {
    let viewport = ctx.content_rect();
    let size = egui::vec2(
        600.0_f32.min((viewport.width() - 40.0).max(1.0)),
        // Window sizes include its title and frame. Let a long report use the
        // available screen; ScrollArea still shrinks a short report naturally.
        (viewport.height() - 40.0).max(1.0),
    );
    let mut open = true;
    let mut result = DrawResult::default();
    egui::Window::new(title)
        .id(egui::Id::unique(format!("{id}_notice")))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .collapsible(false)
        .default_pos(viewport.min + egui::vec2(20.0, 20.0))
        .default_size(size)
        .max_size(size)
        .min_size(egui::vec2(1.0, 1.0))
        .show(ctx, |ui| {
            ui.spacing_mut().scroll.floating_allocated_width =
                ui.spacing().scroll.bar_inner_margin + ui.spacing().scroll.bar_width;
            // The required small-screen sizes fit both buttons in one row.
            // Measure the actual button font rather than assuming a line height.
            let action_height = [COPY_LABEL, CLOSE_LABEL]
                .into_iter()
                .map(|label| {
                    egui::WidgetText::from(label)
                        .into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button)
                        .size()
                        .y
                        + 2.0 * ui.spacing().button_padding.y
                })
                .fold(ui.spacing().interact_size.y, f32::max);
            let separator_height = 8.0;
            let footer_height =
                action_height + separator_height + 2.0 * ui.spacing().item_spacing.y;
            if let Some(contacts) = contacts {
                draw_ai_body(
                    ui,
                    id,
                    description,
                    contacts,
                    details,
                    footer_height,
                    &mut result,
                );
            } else {
                let summary = ui.add(egui::Label::new(description).wrap());
                #[cfg(test)]
                {
                    result.summary = Some(summary.rect);
                }
                #[cfg(not(test))]
                let _ = summary;
                let header = egui::CollapsingHeader::new(DETAILS_LABEL)
                    .id_salt(format!("{id}_details"))
                    .default_open(false)
                    .show(ui, |ui| {
                        let body_height = (ui.available_height() - footer_height)
                            .min(viewport.bottom() - 16.0 - ui.cursor().top() - footer_height)
                            .max(1.0);
                        let body = egui::ScrollArea::vertical()
                            .id_salt(format!("{id}_report_body"))
                            .max_height(body_height)
                            .min_scrolled_height(0.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.add(egui::Label::new(details).wrap());
                            });
                        #[cfg(test)]
                        {
                            result.body = Some(
                                crate::test_ui::scroll_layout::ScrollLayout::from_output(&body),
                            );
                        }
                        #[cfg(not(test))]
                        let _ = body;
                    });
                #[cfg(test)]
                {
                    result.heading = Some(header.header_response);
                }
                #[cfg(not(test))]
                let _ = header;
            }
            ui.add(egui::Separator::default().spacing(separator_height));
            ui.horizontal(|ui| {
                let copy = ui.button(COPY_LABEL);
                if copy.clicked() {
                    ctx.copy_text(copy_text.to_owned());
                }
                let close = ui.button(CLOSE_LABEL);
                result.closed = close.clicked();
                #[cfg(test)]
                {
                    result.controls = vec![copy, close];
                }
            });
        });
    result.closed |= !open;
    result
}

// This modeless notice does not own the list's Copy shortcut. Text selection
// stays disabled; each explicit copy button publishes only its own value.
fn draw_ai_body(
    ui: &mut egui::Ui,
    id: &str,
    description: &str,
    contacts: &[(&str, &str); 2],
    details: &str,
    footer_height: f32,
    result: &mut DrawResult,
) {
    #[cfg(test)]
    {
        result.body_row_height = ui.text_style_height(&egui::TextStyle::Body);
    }
    let body_height = (ui.available_height() - footer_height)
        .min(ui.ctx().content_rect().bottom() - 16.0 - ui.cursor().top() - footer_height)
        .max(1.0);
    let body = egui::ScrollArea::vertical()
        .id_salt(format!("{id}_report_body"))
        .max_height(body_height)
        .min_scrolled_height(0.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let summary = ui.add(egui::Label::new(description).wrap().selectable(false));
            let request = ui.add(
                egui::Label::new(crate::ai::failure_notice::REPORT_REQUEST)
                    .wrap()
                    .selectable(false),
            );
            #[cfg(test)]
            {
                result.summary = Some(summary.rect);
                result.labels.extend([summary, request]);
            }
            #[cfg(not(test))]
            let _ = (summary, request);
            for (name, value) in contacts {
                ui.horizontal(|ui| {
                    let contact =
                        ui.add(egui::Label::new(format!("{name}: {value}")).selectable(false));
                    let copy = ui.small_button("コピー");
                    if copy.clicked() {
                        ui.ctx().copy_text((*value).to_owned());
                    }
                    #[cfg(test)]
                    {
                        result.labels.push(contact.clone());
                        result.contacts.push(contact);
                        result.contact_copies.push(copy);
                    }
                    #[cfg(not(test))]
                    let _ = contact;
                });
            }
            let header = egui::CollapsingHeader::new(DETAILS_LABEL)
                .id_salt(format!("{id}_details"))
                .default_open(false)
                .show(ui, |ui| {
                    let label = ui.add(egui::Label::new(details).wrap().selectable(false));
                    #[cfg(test)]
                    result.labels.push(label);
                    #[cfg(not(test))]
                    let _ = label;
                });
            let expanded = header.body_returned.is_some();
            #[cfg(test)]
            {
                result.heading = Some(header.header_response);
            }
            #[cfg(not(test))]
            let _ = header;
            expanded
        });
    #[cfg(test)]
    {
        let layout = crate::test_ui::scroll_layout::ScrollLayout::from_output(&body);
        result.scroll = Some(layout);
        if body.inner {
            result.body = Some(layout);
        }
    }
    #[cfg(not(test))]
    let _ = (body, result);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os_theme::ResolvedTheme;
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
    use egui_kittest::{Harness, kittest::Queryable};

    const SUMMARY: &str = "前回の正常終了を確認できませんでした。\n原因は記録されていません。強制終了・電源断などでも、この表示になります。";
    const DETAILS: &str = "最終記録時刻: 2026-10-30 19:23:45 (UTC+09:00) / 終了との間隔不明\nmIV 4.10.0 / 記録ID core-1234-5678\n最終記録以降に状態が変わった可能性があります。\n";
    fn fixture_report(long: bool) -> PreviousRunReport {
        let summary = if long {
            crate::previous_run_diagnostics::test_support::checkpoint_report()
                .summary()
                .to_owned()
        } else {
            SUMMARY.to_owned()
        };
        PreviousRunReport::from_sections(summary, DETAILS.repeat(if long { 20 } else { 1 }))
    }

    #[derive(Default)]
    struct State {
        result: DrawResult,
        closed: bool,
        copied: Vec<String>,
        watched: Option<egui::Id>,
        title_close: Option<egui::Response>,
        opened_url: bool,
    }

    fn harness(
        size: egui::Vec2,
        scale: f32,
        theme: ResolvedTheme,
        long: bool,
    ) -> Harness<'static, State> {
        let report = fixture_report(long);
        harness_report(size, scale, theme, report)
    }

    fn harness_report(
        size: egui::Vec2,
        scale: f32,
        theme: ResolvedTheme,
        report: PreviousRunReport,
    ) -> Harness<'static, State> {
        harness_draw(size, scale, theme, move |ctx| {
            draw_previous_notice(ctx, &report)
        })
    }

    fn harness_draw(
        size: egui::Vec2,
        scale: f32,
        theme: ResolvedTheme,
        draw: impl Fn(&egui::Context) -> DrawResult + 'static,
    ) -> Harness<'static, State> {
        crate::test_ui::builder()
            .with_size(size / scale)
            .with_pixels_per_point(scale)
            .with_theme(match theme {
                ResolvedTheme::Light => egui::Theme::Light,
                ResolvedTheme::Dark => egui::Theme::Dark,
            })
            .with_context_setup(move |ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::os_theme::apply_resolved(ctx, theme);
            })
            .build_ui_state(
                move |ui, state: &mut State| {
                    let ctx = &ui.ctx().clone();
                    crate::test_ui::assert_logical_viewport(ctx, size / scale, scale);
                    crate::test_ui::full_viewport_ui(ui, |ui| {
                        egui::CentralPanel::default().show(ui, |_| {});
                    });
                    state.result = draw(ctx);
                    state.closed |= state.result.closed;
                    let copied = ctx.output_mut(|out| {
                        std::mem::take(&mut out.commands)
                            .into_iter()
                            .filter_map(|command| match command {
                                egui::OutputCommand::CopyText(text) => Some(text),
                                egui::OutputCommand::OpenUrl(_) => {
                                    state.opened_url = true;
                                    None
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                    });
                    state.copied.extend(copied);
                    state.title_close = state.watched.and_then(|id| ctx.read_response(id));
                },
                State::default(),
            )
    }

    fn watch_title_close(h: &mut Harness<'_, State>) {
        use egui_kittest::kittest::NodeT;
        let node = h.get_by_label("Close window");
        let id = (u128::from(node.accesskit_node().id()) >> 64) as u64;
        h.state_mut().watched = Some(unsafe { egui::Id::from_high_entropy_bits(id) });
        h.step();
    }

    fn click(h: &mut Harness<'_, State>, pos: egui::Pos2) {
        h.hover_at(pos);
        h.run();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
    }
    fn expand(h: &mut Harness<'_, State>) {
        if let Some(scroll) = h.state().result.scroll {
            let heading = h.state().result.heading.as_ref().unwrap().rect;
            if !scroll.inner.contains_rect(heading) {
                scroll_end(h, scroll);
            }
        }
        let pos = h.state().result.heading.as_ref().unwrap().rect.center();
        click(h, pos);
        h.run_steps(24);
        assert!(h.state().result.body.is_some());
    }

    fn scroll_end(h: &mut Harness<'_, State>, scroll: ScrollLayout) {
        h.hover_at(scroll.inner.center());
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -100_000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(24);
    }

    fn assert_no_late_copy_or_url(h: &Harness<'_, State>) {
        assert!(!h.output().platform_output.commands.iter().any(|command| {
            matches!(
                command,
                egui::OutputCommand::CopyText(_) | egui::OutputCommand::OpenUrl(_)
            )
        }));
    }

    fn ai_report() -> crate::ai::failure_notice::AiFailureReport {
        crate::ai::failure_notice::AiFailureReport {
            body: concat!(
                "mIV 6.6.0: AI 補正の結果が崩れている可能性\n",
                "GPU: NVIDIA GeForce RTX 4090 (ドライバ 32.0.16.2147) / DirectML / realesrgan_x4plus (4 倍)\n",
                "判定: 崩れ 48/48 タイル, cell 114.2, rough 56.8/5.1, nan 0\n",
                "---\n",
                "Windows 11 25H2 (26300.1234)\n",
                "この PC の GPU: NVIDIA GeForce RTX 4090 (32.0.16.2147) [DirectML の処理先], Intel(R) Graphics (32.0.101.7000)\n",
                "画像の大きさ: 1280x1810 / 疑い 48/48 タイル\n",
                "最初に疑いが出たタイル: DirectML (経路 dml) / セッション #3 run=41 / GPU の状態 S_OK\n",
                "起動からの時間: 2 時間 13 分 / 検出した時刻: 2026-12-23 21:04"
            )
            .to_owned(),
        }
    }

    fn ai_harness(scale: f32, theme: ResolvedTheme) -> Harness<'static, State> {
        let report = ai_report();
        harness_draw(egui::vec2(1093.0, 614.0), scale, theme, move |ctx| {
            draw_ai_failure_notice(ctx, &report)
        })
    }

    #[test]
    fn ai_1201_notice_small_viewport_expanded_controls_and_explicit_copy() {
        for scale in [1.0, 2.0] {
            for theme in [ResolvedTheme::Light, ResolvedTheme::Dark] {
                let mut h = ai_harness(scale, theme);
                h.run_steps(12);
                watch_title_close(&mut h);
                assert!(h.state().copied.is_empty());
                assert!(h.state().result.body.is_none());
                expand(&mut h);
                let viewport = h.ctx.content_rect();
                assert_eq!(h.state().result.contacts.len(), 2);
                let body = h.state().result.body.unwrap();
                assert!(viewport.contains_rect(body.inner));
                assert!(body.inner.height() >= 3.0 * h.state().result.body_row_height);
                for response in h
                    .state()
                    .result
                    .controls
                    .iter()
                    .chain(h.state().title_close.iter())
                {
                    assert!(viewport.contains_rect(response.rect), "{scale}/{theme:?}");
                    assert!(response.interact_rect.contains_rect(response.rect));
                }
                let copy = h.state().result.controls[0].rect.center();
                click(&mut h, copy);
                assert_eq!(h.state().copied, [ai_report().body]);
                let copied = &h.state().copied[0];
                assert!(!copied.contains(crate::ai::failure_notice::DESCRIPTION));
                assert!(!copied.contains(crate::ai::failure_notice::REPORT_REQUEST));
                for (_, value) in crate::ai::failure_notice::CONTACTS {
                    assert!(!copied.contains(value));
                }
                assert!(!h.state().opened_url);
                assert!(!h.state().closed);
                let close = h.state().result.controls[1].rect.center();
                click(&mut h, close);
                assert!(h.state().closed);

                let mut h = ai_harness(scale, theme);
                h.run_steps(12);
                watch_title_close(&mut h);
                let close = h.state().title_close.as_ref().unwrap().rect.center();
                click(&mut h, close);
                assert!(h.state().closed);
                assert!(h.state().copied.is_empty());
            }
        }
    }

    #[test]
    fn ai_1201_notice_no_report_does_not_draw_or_close() {
        let mut h = harness_draw(
            egui::vec2(1093.0, 614.0),
            1.0,
            ResolvedTheme::Light,
            |ctx| {
                assert!(!draw_ai_failure(ctx, None));
                DrawResult::default()
            },
        );
        h.run_steps(12);
        assert!(h.state().copied.is_empty());
        assert!(!h.state().closed);
        assert!(h.query_by_label(COPY_LABEL).is_none());
    }

    #[test]
    fn ai_1201_notice_contact_buttons_copy_value_once_without_opening_external_app() {
        for scale in [1.0, 2.0] {
            for (index, (_, value)) in crate::ai::failure_notice::CONTACTS.into_iter().enumerate() {
                let mut h = ai_harness(scale, ResolvedTheme::Light);
                h.run_steps(12);
                assert_eq!(h.state().result.contacts.len(), 2);
                let scroll = h.state().result.scroll.unwrap();
                if !scroll
                    .inner
                    .contains_rect(h.state().result.contact_copies[index].rect)
                {
                    scroll_end(&mut h, scroll);
                }
                let rect = h.state().result.contact_copies[index].rect;
                assert!(h.state().result.scroll.unwrap().inner.contains_rect(rect));
                click(&mut h, rect.center());
                assert_eq!(h.state().copied, [value]);
                assert_no_late_copy_or_url(&h);
                assert!(!h.state().opened_url);
                assert!(!h.state().closed);
            }
        }
    }

    #[test]
    fn ai_1201_notice_all_text_drag_and_copy_emits_no_text_or_url() {
        for scale in [1.0, 2.0] {
            // Description, reporting request, two contacts, expanded details.
            for index in 0..5 {
                let mut h = ai_harness(scale, ResolvedTheme::Light);
                h.run_steps(12);
                expand(&mut h);
                assert_eq!(h.state().result.labels.len(), 5);
                let scroll = h.state().result.scroll.unwrap();
                let label = h.state().result.labels[index].rect;
                h.hover_at(scroll.inner.center());
                h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, scroll.inner.center().y - label.center().y),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
                h.run_steps(24);
                let rect = h.state().result.labels[index]
                    .rect
                    .intersect(h.state().result.scroll.unwrap().inner);
                assert!(rect.is_positive(), "label {index} must be visible");
                let start = egui::pos2(rect.left() + 1.0, rect.center().y);
                let end = egui::pos2(rect.right() - 1.0, rect.center().y);
                h.hover_at(start);
                h.run();
                h.event(egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
                h.step();
                h.event(egui::Event::PointerMoved(end));
                h.step();
                h.event(egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                });
                h.step();
                h.event(egui::Event::Copy);
                h.step();
                // Selection commands are published at on_end_pass, after draw.
                assert_no_late_copy_or_url(&h);
                assert!(h.state().copied.is_empty());
                assert!(!h.state().opened_url);
                assert!(!h.state().closed);
            }
        }
    }

    #[test]
    fn ai_1201_notice_body_scroll_reaches_end_without_moving_actions() {
        for scale in [1.0, 2.0] {
            let mut report = ai_report();
            report.body = report.body.repeat(20);
            let mut h = harness_draw(
                egui::vec2(1093.0, 614.0),
                scale,
                ResolvedTheme::Dark,
                move |ctx| draw_ai_failure_notice(ctx, &report),
            );
            h.run_steps(12);
            expand(&mut h);
            let before = h.state().result.body.unwrap();
            before.assert_height(HeightExpectation::Scrolls, h.ctx.content_rect(), scale);
            assert!(before.inner.height() >= 3.0 * h.state().result.body_row_height);
            let controls: Vec<_> = h.state().result.controls.iter().map(|r| r.rect).collect();
            scroll_end(&mut h, before);
            h.state()
                .result
                .body
                .unwrap()
                .assert_scrolled_to_end(before, scale);
            assert_eq!(
                h.state()
                    .result
                    .controls
                    .iter()
                    .map(|r| r.rect)
                    .collect::<Vec<_>>(),
                controls
            );
            let details = h.state().result.labels.last().unwrap().rect;
            assert!(
                h.state()
                    .result
                    .body
                    .unwrap()
                    .inner
                    .expand(1.0 / scale)
                    .contains(details.right_bottom())
            );
            assert!(h.state().copied.is_empty());
            assert_no_late_copy_or_url(&h);
        }
    }

    #[test]
    fn ai_1201_notice_snapshot_small_light() {
        let mut h = ai_harness(1.0, ResolvedTheme::Light);
        h.run_steps(12);
        expand(&mut h);
        h.snapshot("ai_1201_notice_small_light");
    }

    #[test]
    fn ai_1201_notice_snapshot_small_200_dark() {
        let mut h = ai_harness(2.0, ResolvedTheme::Dark);
        h.run_steps(12);
        expand(&mut h);
        h.snapshot("ai_1201_notice_small_200_dark");
    }

    #[test]
    fn previous_run_notice_small_viewport_controls_and_explicit_copy() {
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(1366.0, 728.0)] {
            for scale in [1.0, 2.0] {
                for theme in [ResolvedTheme::Light, ResolvedTheme::Dark] {
                    let mut h = harness(size, scale, theme, true);
                    h.run_steps(12);
                    watch_title_close(&mut h);
                    assert!(h.state().copied.is_empty(), "presentation must not copy");
                    assert!(!h.state().closed);
                    let viewport = h.ctx.content_rect();
                    assert!((viewport.size() * scale - size).length() < 1.0);
                    let controls = &h.state().result.controls;
                    for response in controls.iter().chain(h.state().title_close.iter()) {
                        assert!(
                            viewport.contains_rect(response.rect),
                            "{size:?}/{scale}/{theme:?}: {:?}",
                            response.rect
                        );
                        assert!(response.interact_rect.contains_rect(response.rect));
                    }
                    assert!(h.state().result.body.is_none(), "details default collapsed");
                    assert!(viewport.contains_rect(h.state().result.summary.unwrap()));
                    assert!(
                        viewport.contains_rect(h.state().result.heading.as_ref().unwrap().rect)
                    );
                    let copy_pos = controls[0].rect.center();
                    click(&mut h, copy_pos);
                    assert_eq!(h.state().copied, [fixture_report(true).body()]);
                    assert!(!h.state().closed);
                    expand(&mut h);
                    let body = h.state().result.body.unwrap();
                    body.assert_height(HeightExpectation::Scrolls, viewport, scale);
                    // After the always-visible summary and header, details use
                    // the remaining height; the fixed actions must still fit.
                    assert!(body.inner.height() > 20.0);
                    assert!(viewport.contains_rect(body.inner));
                    for response in &h.state().result.controls {
                        assert!(viewport.contains_rect(response.rect));
                    }
                    let close_pos = h.state().result.controls[1].rect.center();
                    click(&mut h, close_pos);
                    assert!(h.state().closed, "fixed close receives pointer");
                    assert_eq!(h.state().copied.len(), 1);

                    // A fresh presentation also accepts the native-looking title ×.
                    let mut h = harness(size, scale, theme, false);
                    h.run_steps(12);
                    watch_title_close(&mut h);
                    let close_pos = h.state().title_close.as_ref().unwrap().rect.center();
                    click(&mut h, close_pos);
                    assert!(h.state().closed, "title close receives pointer");
                    assert!(h.state().copied.is_empty());
                }
            }
        }
    }

    #[test]
    fn previous_run_notice_body_scroll_reaches_end_without_moving_actions() {
        let mut h = harness(egui::vec2(1093.0, 614.0), 2.0, ResolvedTheme::Dark, true);
        h.run_steps(12);
        expand(&mut h);
        let before: ScrollLayout = h.state().result.body.unwrap();
        let summary = h.state().result.summary;
        let heading = h.state().result.heading.as_ref().unwrap().rect;
        before.assert_height(HeightExpectation::Scrolls, h.ctx.content_rect(), 2.0);
        let controls: Vec<_> = h.state().result.controls.iter().map(|r| r.rect).collect();
        h.hover_at(before.inner.center());
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -100_000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(24);
        h.state()
            .result
            .body
            .unwrap()
            .assert_scrolled_to_end(before, 2.0);
        assert_eq!(
            h.state()
                .result
                .controls
                .iter()
                .map(|r| r.rect)
                .collect::<Vec<_>>(),
            controls
        );
        assert!(h.state().copied.is_empty());
        assert_eq!(h.state().result.summary, summary);
        assert_eq!(h.state().result.heading.as_ref().unwrap().rect, heading);
    }

    #[test]
    fn previous_run_notice_short_body_fits() {
        let mut h = harness(egui::vec2(1366.0, 728.0), 1.0, ResolvedTheme::Light, false);
        h.run_steps(12);
        expand(&mut h);
        h.state().result.body.unwrap().assert_height(
            HeightExpectation::Fits,
            h.ctx.content_rect(),
            1.0,
        );
    }

    #[test]
    fn previous_run_notice_snapshot_small_light() {
        let mut h = harness(egui::vec2(1093.0, 614.0), 1.0, ResolvedTheme::Light, false);
        h.run_steps(12);
        h.snapshot("previous_run_notice_small_light");
    }

    #[test]
    fn previous_run_notice_snapshot_small_200_dark() {
        let mut h = harness(egui::vec2(1093.0, 614.0), 2.0, ResolvedTheme::Dark, true);
        h.run_steps(12);
        h.snapshot("previous_run_notice_small_200_dark");
    }
    #[test]
    fn previous_run_notice_snapshot_checkpoint_small_light() {
        let report = crate::previous_run_diagnostics::test_support::checkpoint_report();
        let mut h = harness_report(
            egui::vec2(1093.0, 614.0),
            1.0,
            ResolvedTheme::Light,
            report.clone(),
        );
        h.run_steps(12);
        expand(&mut h);
        let viewport = h.ctx.content_rect();
        for control in &h.state().result.controls {
            assert!(viewport.contains_rect(control.rect));
        }
        h.snapshot("previous_run_notice_checkpoint_small_light");
        let copy_pos = h.state().result.controls[0].rect.center();
        click(&mut h, copy_pos);
        assert_eq!(h.state().copied, [report.body()]);
    }

    #[test]
    fn previous_run_notice_snapshot_observations_small_light() {
        let report = crate::previous_run_diagnostics::test_support::stage_c_report();
        let mut h = harness_report(
            egui::vec2(1093.0, 614.0),
            1.0,
            ResolvedTheme::Light,
            report.clone(),
        );
        h.run_steps(12);
        for control in &h.state().result.controls {
            assert!(h.ctx.content_rect().contains_rect(control.rect));
        }
        h.snapshot("previous_run_notice_observations_small_light");
        let copy = h.state().result.controls[0].rect.center();
        click(&mut h, copy);
        assert_eq!(h.state().copied, [report.body()]);
    }
}
