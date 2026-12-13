//! Shared Everything controls and progress drawing. Request ownership stays in App.

pub(crate) fn everything_search_menu_button(
    ui: &mut egui::Ui,
    label: &str,
    entry: super::EverythingSearchEntryAvailability,
) -> egui::Response {
    use crate::ui_helpers::HoverTipExt;
    everything_search_menu_button_with_hover(ui, label, entry, |response, reason| {
        response.hover_tip_disabled(reason)
    })
}

fn everything_search_menu_button_with_hover(
    ui: &mut egui::Ui,
    label: &str,
    entry: super::EverythingSearchEntryAvailability,
    hover: impl FnOnce(egui::Response, &'static str) -> egui::Response,
) -> egui::Response {
    let response = ui.add_enabled(entry.is_allowed(), egui::Button::new(label));
    match entry.reason_text() {
        Some(reason) => hover(response, reason),
        None => response,
    }
}

#[doc(hidden)]
/// `cursor_extent_physical` is the cursor's physical-pixel extent above/below its hotspot.
pub fn draw_everything_search_disabled_menu_snapshot_fixture(
    ui: &mut egui::Ui,
    cursor_extent_physical: (f32, f32),
) {
    everything_search_menu_button_with_hover(
        ui,
        "Everything ファイル名検索…  Ctrl+R",
        super::EverythingSearchEntryAvailability::LinkedViewer,
        |response, reason| {
            crate::ui_helpers::hover_tip_disabled_with_cursor_extent(
                response,
                reason,
                cursor_extent_physical,
            )
        },
    );
}

#[derive(Default)]
pub(super) struct EverythingControls {
    pub(super) send: bool,
    pub(super) close: bool,
    pub(super) has_focus: bool,
    pub(super) lost_focus: bool,
    pub(super) focus_requested: bool,
    pub(super) clear_interacting: bool,
    pub(super) delete_history: Option<String>,
    pub(super) draft_changed: bool,
}

pub(super) fn draw_everything_controls(
    ui: &mut egui::Ui,
    query: &mut String,
    focus_request: &mut bool,
    history: Option<&[String]>,
    availability: Result<(), &'static str>,
    focus_pending: bool,
) -> EverythingControls {
    let mut controls = EverythingControls::default();
    ui.horizontal_wrapped(|ui| {
        ui.label("Everything:");
        let button_width = |label: &str| {
            ui.fonts_mut(|fonts| {
                fonts
                    .layout_no_wrap(
                        label.into(),
                        egui::TextStyle::Button.resolve(ui.style()),
                        ui.visuals().text_color(),
                    )
                    .size()
                    .x
            }) + ui.spacing().button_padding.x * 2.0
        };
        let reserved =
            button_width("検索") + button_width("閉じる") + ui.spacing().item_spacing.x * 3.0;
        let width = (ui.available_width() - reserved).clamp(80.0, 420.0);
        // The caller latch requests opening focus; recovery retries belong to
        // the helper. Explicit requests preserve an active preedit selection.
        let select_query = *focus_request && !crate::ime_focus::ime_input_active(ui.ctx());
        let history_output = crate::ui_history_field::show_singleline(
            ui,
            query,
            Some(focus_request),
            crate::ui_pinned_search::PinnedSearchKind::Everything.temporary_id(),
            history.unwrap_or_default(),
            crate::ui_history_field::HistoryFieldOptions {
                visible: history.is_some(),
                availability,
                focus_pending,
                clear_input: true,
                ..Default::default()
            },
            |edit| {
                edit.id(crate::ui_pinned_search::PinnedSearchKind::Everything.temporary_id())
                    .hint_text("ファイル名・Everything 構文 (ext:jpg;png など)")
                    .desired_width(width)
            },
        );
        let mut output = history_output.text;
        controls.focus_requested = history_output.focus_requested;
        controls.clear_interacting = history_output.clear_interacting;
        controls.send = matches!(
            history_output.action,
            crate::ui_history_field::HistoryFieldAction::Submit
        );
        if select_query {
            let range = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(query.chars().count()),
            );
            output.state.cursor.set_char_range(Some(range));
            output.state.clone().store(ui.ctx(), output.response.id);
            output.cursor_range = Some(range);
            ui.ctx().request_repaint();
        }
        let menu_changed =
            crate::ui_helpers::singleline_text_edit_context_menu(ui, &mut output, query);
        controls.draft_changed = output.response.changed() || menu_changed;
        controls.has_focus = output.response.has_focus();
        let history_action = history_output.action;
        controls.lost_focus = !matches!(
            history_action,
            crate::ui_history_field::HistoryFieldAction::Pick(_)
                | crate::ui_history_field::HistoryFieldAction::Delete(_)
        ) && output.response.lost_focus();
        match history_action {
            crate::ui_history_field::HistoryFieldAction::Pick(index) => {
                if let Some(query_from_history) = history.and_then(|entries| entries.get(index)) {
                    *query = query_from_history.clone();
                    controls.send = true;
                }
            }
            crate::ui_history_field::HistoryFieldAction::Delete(index) => {
                controls.delete_history = history.and_then(|entries| entries.get(index)).cloned();
            }
            _ => {}
        }
        controls.send |= ui.button("検索").clicked();
        controls.send &= !controls.clear_interacting
            && !matches!(
                history_action,
                crate::ui_history_field::HistoryFieldAction::Delete(_)
            );
        controls.close = ui
            .small_button("閉じる")
            .on_hover_text("検索を閉じる")
            .clicked();
    });
    draw_everything_hint(ui);
    controls
}

pub(super) fn draw_everything_hint(ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new(
            "Everything クライアントの起動が必要です。先頭10,000件を取得し、フォルダと対応ファイルを表示します。",
        )
        .small()
        .color(ui.visuals().weak_text_color()),
    );
}

pub(super) struct EverythingStatus<'a> {
    pub(super) total: u32,
    pub(super) raw_returned: usize,
    pub(super) displayed: usize,
    pub(super) outside: usize,
    pub(super) duplicates: usize,
    pub(super) unreadable: usize,
    pub(super) limit_reached: bool,
    pub(super) query_changed: bool,
    pub(super) error: Option<&'a str>,
}

pub(super) fn draw_everything_status(ui: &mut egui::Ui, status: EverythingStatus<'_>) {
    use crate::ui_helpers::HoverTipExt;
    if let Some(error) = status.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    ui.label(format!(
        "全 {} 件 / 取得件数 {} 件 / 表示対象 {} 件 / 対象外 {} 件 / 読めなかった {} 件",
        status.total, status.raw_returned, status.displayed, status.outside, status.unreadable
    )).hover_tip(format!(
        "対象外は非対応・非表示の種類、安全でないパス、作業用・内部フォルダです。重複 {} 件は対象外に含めません。表示対象は★・タグなどで絞り込む前の件数です。",
        status.duplicates
    ));
    if status.displayed == 0 {
        if status.raw_returned == 0 {
            ui.label("検索条件に一致する項目がありません。");
        } else {
            ui.label("取得した結果に表示できる項目がありません。ファイル種類の設定や検索条件を確認してください。");
            if status.limit_reached {
                ui.label("フォルダや非対応ファイルも取得上限に含まれます。ext:jpg;png などで条件を絞って再検索してください。");
            }
        }
    }
    if status.limit_reached {
        ui.label("取得上限に達しました。必要なら検索条件を絞ってください。");
    }
    if status.query_changed {
        ui.label("表示中の結果には、新しい条件がまだ適用されていません。");
    }
}

/// Draw only: App handles IME-safe Escape and retires the request on cancellation.
pub(super) fn draw_everything_progress(ctx: &egui::Context) -> bool {
    let mut open = true;
    let mut cancel = false;
    let viewport = ctx.content_rect();
    egui::Window::new("Everything ファイル名検索")
        .drag_area(egui::WindowDrag::Anywhere)
        .id(egui::Id::unique("everything_search_progress"))
        .default_pos(viewport.min + egui::vec2(60.0, 40.0))
        .default_width(340.0_f32.min((viewport.width() - 80.0).max(160.0)))
        .max_width((viewport.width() - 32.0).max(160.0))
        .max_height((viewport.height() - 60.0).max(100.0))
        .open(&mut open)
        .resizable(false)
        .show(ctx, |ui| {
            let action_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
            egui::ScrollArea::vertical()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .auto_shrink([false, true])
                .max_height((ui.available_height() - action_height).max(20.0))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label("検索結果を準備しています…");
                    });
                    ui.label("検索・対応形式の確認・サムネイルの準備情報を取得中です。");
                });
            cancel = ui.button("取消").clicked();
        });
    !open || cancel
}

#[doc(hidden)]
pub fn draw_everything_search_snapshot_fixture(ui: &mut egui::Ui) {
    let mut query = String::from("旅行 日本語 ext:jpg;png;pdf");
    let mut focus_request = false;
    draw_everything_controls(ui, &mut query, &mut focus_request, Some(&[]), Ok(()), false);
    draw_everything_status(
        ui,
        EverythingStatus {
            total: 32_145,
            raw_returned: 10_000,
            displayed: 6_789,
            outside: 3_195,
            duplicates: 4,
            unreadable: 12,
            limit_reached: true,
            query_changed: true,
            error: Some(crate::everything_ipc::EverythingError::Busy.user_message()),
        },
    );
}

#[doc(hidden)]
pub fn draw_everything_progress_snapshot_fixture(ctx: &egui::Context) {
    draw_everything_progress(ctx);
}

#[cfg(test)]
mod tests {
    use egui_kittest::kittest::Queryable;

    #[test]
    fn section11074_everything_history_delete_returns_value_without_send_or_draft_edit() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .with_size(egui::vec2(700.0, 240.0))
            .build_ui_state(
                |ui, state: &mut (String, Option<String>, bool, bool, bool)| {
                    let controls = super::draw_everything_controls(
                        ui,
                        &mut state.0,
                        &mut state.4,
                        Some(&["first history".into(), "delete this value".into()]),
                        Ok(()),
                        false,
                    );
                    if controls.delete_history.is_some() {
                        state.1 = controls.delete_history;
                        assert!(!controls.lost_focus);
                    }
                    state.2 |= controls.send;
                    state.3 |= controls.draft_changed;
                },
                ("unchanged draft".to_owned(), None, false, false, true),
            );
        harness.run();
        harness.get_by_label("入力履歴").click();
        harness.run();
        let rect = harness
            .get_all_by_label("履歴から削除")
            .nth(1)
            .unwrap()
            .rect();
        harness.event(egui::Event::PointerMoved(rect.center()));
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        harness.run();
        assert_eq!(harness.state().0, "unchanged draft");
        assert_eq!(harness.state().1.as_deref(), Some("delete this value"));
        assert!(!harness.state().2);
        assert!(!harness.state().3);
        assert_eq!(harness.get_all_by_label("履歴から削除").count(), 2);
    }

    #[test]
    fn everything_status_reports_outside_separately_from_duplicates_and_uses_items() {
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(900.0, 400.0))
            .build_ui(move |ui| {
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ui.ctx());
                    fonts_ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                super::draw_everything_status(
                    ui,
                    super::EverythingStatus {
                        total: 30,
                        raw_returned: 20,
                        displayed: 0,
                        outside: 14,
                        duplicates: 2,
                        unreadable: 4,
                        limit_reached: false,
                        query_changed: false,
                        error: None,
                    },
                );
            });
        harness.run();
        harness.get_by_label(
            "全 30 件 / 取得件数 20 件 / 表示対象 0 件 / 対象外 14 件 / 読めなかった 4 件",
        );
        harness.get_by_label("取得した結果に表示できる項目がありません。ファイル種類の設定や検索条件を確認してください。");
    }

    #[test]
    fn everything_search_bar_not_responding_narrow_dark() {
        let mut fonts_ready = false;
        let size = egui::vec2(320.0, 400.0);
        let mut harness = crate::test_ui::builder()
            .with_size(size)
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let mut query = String::from("旅行 日本語 ext:jpg;png;pdf");
                        let mut focus = false;
                        super::draw_everything_controls(
                            ui,
                            &mut query,
                            &mut focus,
                            None,
                            Ok(()),
                            false,
                        );
                        // Production renders a failed search via the same error label.
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            crate::everything_ipc::EverythingError::NotResponding.user_message(),
                        );
                    });
                });
            });
        harness.run();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        for label in [
            "検索",
            "閉じる",
            "入力を消す",
            crate::everything_ipc::EverythingError::NotResponding.user_message(),
        ] {
            assert!(viewport.contains_rect(harness.get_by_label(label).rect()));
        }
        harness.snapshot("everything_search_bar_not_responding_narrow_dark");
    }

    #[test]
    fn everything_clear_edits_only_and_keeps_the_field_focused_with_batched_enter() {
        #[cfg(windows)]
        let _input = crate::key_input::lock_test_input();
        #[derive(Default)]
        struct State {
            query: String,
            focus: bool,
            sends: usize,
            closes: usize,
            focused: bool,
        }
        let mut h = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ime_focus::install_ime_input_policy(ctx);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .with_size(egui::vec2(640.0, 220.0))
            .build_ui_state(
                |ui, state: &mut State| {
                    let controls = super::draw_everything_controls(
                        ui,
                        &mut state.query,
                        &mut state.focus,
                        Some(&[]),
                        Ok(()),
                        false,
                    );
                    state.sends += usize::from(controls.send);
                    state.closes += usize::from(controls.close);
                    state.focused = ui.ctx().memory(|memory| {
                        memory.has_focus(
                            crate::ui_pinned_search::PinnedSearchKind::Everything.temporary_id(),
                        )
                    });
                },
                State {
                    query: "draft".into(),
                    focus: true,
                    ..Default::default()
                },
            );
        h.run_steps(3);
        let pos = h.get_by_label("入力を消す").rect().center();
        for pressed in [true, false] {
            h.key_press(egui::Key::Enter);
            h.input_mut().events.extend([
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            h.step();
        }
        h.run_steps(2);
        assert!(h.state().query.is_empty());
        assert!(h.state().focused);
        assert_eq!(h.state().sends, 0);
        assert_eq!(h.state().closes, 0);
        assert!(h.query_by_label("入力を消す").is_none());
        h.get_by_label("閉じる");
    }
}
