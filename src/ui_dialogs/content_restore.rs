//! OS 側でコピー・移動された同一内容ファイルへ、既存の編集内容を複製する確認 UI。

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentRestoreUiSource {
    pub path: String,
    pub source_exists: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentRestoreUiRow {
    pub file_name: String,
    pub selected: bool,
    pub source_index: usize,
    pub sources: Vec<ContentRestoreUiSource>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentRestoreUiAction {
    Restore,
    Close,
}

const RESTORE_LIST_FALLBACK_MAX_HEIGHT: f32 = 360.0;

/// コピー元セレクタのボタンに出すパスの上限 (文字数)。
///
/// ボタンは折り返さないので、絶対パスをそのまま入れると**モーダルがウィンドウより
/// 広くなり、両端が画面外へ出る** (2026-08-26 の実機報告)。全文はホバーと候補一覧で見せる。
///
/// ⚠ 文字数を削るだけでは足りない。egui の `max_rect` は折り返す widget にしか効かず、
/// ComboBox のボタンは単体でそれを超えて広がる。**幅も明示する** ([`SOURCE_SELECTOR_MARGIN`])。
const SOURCE_BUTTON_MAX_CHARS: usize = 44;

/// コピー元セレクタ行の字下げ。どのファイルに対する選択かを見せる。
const SOURCE_SELECTOR_INDENT: f32 = 22.0;

/// セレクタの幅を、モーダルの内容幅からどれだけ狭めるか (字下げ + 縦スクロールバー分)。
const SOURCE_SELECTOR_MARGIN: f32 = SOURCE_SELECTOR_INDENT + 28.0;

pub fn set_all_restore_rows_selected(rows: &mut [ContentRestoreUiRow], selected: bool) {
    rows.iter_mut().for_each(|row| row.selected = selected);
}

fn relation_label(source_exists: bool) -> &'static str {
    if source_exists {
        "コピー元は残っています"
    } else {
        "移動"
    }
}

fn source_option_text(source: &ContentRestoreUiSource) -> String {
    format!("{} ({})", source.path, relation_label(source.source_exists))
}

/// 長すぎるテキストの**真ん中**を省く。
///
/// 末尾にファイル名、先頭にドライブが来るので、どちらも残す。省いた分は呼び出し側が
/// ホバーで全文を出して補う。
fn shorten_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 4 {
        return text.to_string();
    }
    // 末尾側を厚く残す。区別が付くのはファイル名であることが多い。
    let tail = (max_chars - 1) * 2 / 3;
    let head = max_chars - 1 - tail;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

fn single_source_row_text(row: &ContentRestoreUiRow) -> Option<String> {
    let [source] = row.sources.as_slice() else {
        return None;
    };
    Some(format!("← {}", source_option_text(source)))
}

fn multiple_source_warning_text(rows: &[ContentRestoreUiRow]) -> Option<String> {
    let count = rows.iter().filter(|row| row.sources.len() > 1).count();
    (count > 0)
        .then(|| format!("{count} 件、複数のコピー元があります。コピー元を選択してください。"))
}

pub(crate) fn resolve_content_restore_prompt_action(
    escape_pressed: bool,
    action: Option<ContentRestoreUiAction>,
) -> Option<crate::app::content_identity_restore::ContentRestorePromptAction> {
    let action = if escape_pressed {
        Some(ContentRestoreUiAction::Close)
    } else {
        action
    }?;
    Some(match action {
        ContentRestoreUiAction::Restore => {
            crate::app::content_identity_restore::ContentRestorePromptAction::Restore
        }
        ContentRestoreUiAction::Close => {
            crate::app::content_identity_restore::ContentRestorePromptAction::Close
        }
    })
}

pub fn render_content_restore_contents(
    ui: &mut egui::Ui,
    rows: &mut [ContentRestoreUiRow],
    dont_ask_again: &mut bool,
) -> Option<ContentRestoreUiAction> {
    render_content_restore_contents_with_list_height(ui, rows, dont_ask_again).0
}

pub fn render_content_restore_modal(
    ctx: &egui::Context,
    rows: &mut [ContentRestoreUiRow],
    dont_ask_again: &mut bool,
) -> Option<ContentRestoreUiAction> {
    let screen = ctx.content_rect();
    let modal_width = (screen.width() - 80.0).clamp(420.0, 780.0);
    // `egui::Modal` は `Area` を使うので縦にサイズを持てず、**中身の高さがそのまま窓の
    // 高さになる**。一覧の上限を `ui.available_height()` から決めていたため、
    // 「窓が中身に縮む → 次フレームの空きが減る → 一覧がさらに縮む」が毎フレーム回り、
    // 開いたまま眺めているだけで一覧が数行まで潰れていた (2026-08-28 の実機報告)。
    // 幅は最初から `content_rect` 由来で安定していたのに、高さだけ自分の中身を見ていた。
    //
    // 窓に確定した高さを持たせるとこのループは成立しない。`Window` なら利用者が
    // 掴んで広げられるという要望もそのまま満たせる。キーボードと一覧の入力は
    // `content_restore` が `modal_dialog_block_reason` に登録済みなので止まったままである。
    let default_height = (screen.height() - 160.0).clamp(320.0, 720.0);

    // `Modal` が描いていた暗幕とクリック吸収は自前で持つ。`Window` へ替えたのは
    // リサイズのためで、「背面は触れない」という合図と、背面ボタンへクリックが
    // 抜けない性質まで手放す意図はない (`modal_dialog_block_reason` はポインタ
    // ナビまでは止めない — backlog §1.134)。窓より 1 段下の order に置く。
    egui::Area::new(egui::Id::unique("content_restore_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .sense(egui::Sense::CLICK | egui::Sense::DRAG)
        .interactable(true)
        .show(ctx, |ui| {
            crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
            ui.set_min_size(screen.size());
            ui.painter()
                .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(100));
        });

    let mut result = None;
    egui::Window::new("編集内容の復元")
        .drag_area(egui::WindowDrag::Anywhere)
        .id(egui::Id::unique("content_restore_modal"))
        .order(egui::Order::Foreground)
        .resizable(true)
        .collapsible(false)
        .default_pos(screen.center() - egui::vec2(modal_width / 2.0, default_height / 2.0))
        .default_width(modal_width)
        .default_height(default_height)
        .min_width(420.0)
        .min_height(240.0)
        .max_size(screen.size())
        .constrain_to(screen)
        .show(ctx, |ui| {
            // 本文は右端まで使う一覧なので、floating bar の予約幅を確保しないと
            // バーが行のテキストへ重なる。アプリ共通 style は一覧の表示面積を優先して
            // 予約幅 0 なので、`favorites_editor` などと同じくここで局所適用する。
            ui.spacing_mut().scroll =
                super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
            // 上限は残す。中身が要求する幅で伸びるので、長いパスを持つ行があると
            // 利用者が広げていない限りウィンドウをはみ出す。
            ui.set_max_width(ui.available_width());
            result = render_content_restore_contents(ui, rows, dont_ask_again);
        });
    result
}

fn render_content_restore_contents_with_list_height(
    ui: &mut egui::Ui,
    rows: &mut [ContentRestoreUiRow],
    dont_ask_again: &mut bool,
) -> (Option<ContentRestoreUiAction>, f32) {
    ui.label(format!(
        "このフォルダに、以前編集したファイルと内容が同じファイルが {} 件あります。",
        rows.len()
    ));
    // Keep this list in step with what the restore copies (`rename_key_migration::STORES`).
    ui.label(
        "編集内容 (補正・消しゴム・モザイク・注釈・トリミング・回転・★・タグ・AI 説明文) と、\n\
         本の読書位置・見開き・本の構成・代表サムネを複製しますか?",
    );
    if let Some(warning) = multiple_source_warning_text(rows) {
        ui.label(egui::RichText::new(warning).color(ui.visuals().warn_fg_color));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("すべて選ぶ").clicked() {
            set_all_restore_rows_selected(rows, true);
        }
        if ui.button("すべて解除").clicked() {
            set_all_restore_rows_selected(rows, false);
        }
    });
    ui.add_space(4.0);

    // Measure the same footer at the current width/style, including wrapped text.
    // Invisible children are disabled and do not advance the parent's cursor.
    let footer_height = {
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("content_restore_footer_measure")
                .max_rect(ui.available_rect_before_wrap())
                .layout(egui::Layout::top_down(egui::Align::Min))
                .invisible(),
        );
        let mut measured_dont_ask_again = *dont_ask_again;
        let _ = render_restore_footer(&mut measure, &mut measured_dont_ask_again);
        measure.min_rect().height()
    };
    let spacing = ui.spacing().item_spacing.y;
    let list_min_height =
        64.0_f32.max(ui.spacing().scroll.handle_min_length + ui.spacing().interact_size.y.max(1.0));
    let available_height = ui.available_height();
    let list_max_height = if available_height.is_finite() {
        // Round down in physical pixels so ScrollArea rounding cannot reserve
        // part of the footer's measured space on the next Resize pass.
        let ppp = ui.ctx().pixels_per_point();
        ((available_height - spacing - footer_height) * ppp).floor() / ppp
    } else {
        RESTORE_LIST_FALLBACK_MAX_HEIGHT
    }
    .max(list_min_height);
    // ScrollArea の中では `available_width` が行の残りしか返さないので、セレクタの幅は
    // 外側の内容幅から決める。
    let selector_width = (ui.max_rect().width() - SOURCE_SELECTOR_MARGIN).max(200.0);
    let list_top = ui.cursor().top();
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("content_restore_candidate_list")
        .min_scrolled_height(list_min_height)
        .max_height(list_max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| render_restore_rows(ui, rows, selector_width));
    let list_height = (ui.cursor().top() - list_top).max(0.0);
    #[cfg(test)]
    let list_bottom = ui.cursor().top() - spacing;
    // Allocate only the footer's measured height. The list above may shrink,
    // allowing Window to shrink to the actual contents as well.
    let (_, footer_rect) = ui.allocate_space(egui::vec2(ui.available_width(), footer_height));
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("content_restore_footer")
            .max_rect(footer_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let action = render_restore_footer(&mut footer, dont_ask_again);
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("restore_list_rect"),
            egui::Rect::from_min_max(
                egui::pos2(footer_rect.left(), list_top),
                egui::pos2(footer_rect.right(), list_bottom),
            ),
        );
        data.insert_temp(egui::Id::unique("restore_footer_rect"), footer_rect);
        data.insert_temp(egui::Id::unique("restore_list_max_height"), list_max_height);
    });
    (action, list_height)
}

fn render_restore_footer(
    ui: &mut egui::Ui,
    dont_ask_again: &mut bool,
) -> Option<ContentRestoreUiAction> {
    ui.add_space(6.0);
    let checkbox = ui.checkbox(dont_ask_again, "次から確認しない (環境設定で元に戻せます)");
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::unique("restore_checkbox_rect"), checkbox.rect);
    });
    #[cfg(not(test))]
    let _ = checkbox;
    ui.add_space(8.0);
    let mut action = None;
    // 右下は `Window` のリサイズつまみが描かれる場所なので、その分だけ右を空けてから
    // ボタンを置く。空けないとつまみがボタンに重なり、掴もうとしてボタンを押す。
    let resize_corner = ui.visuals().resize_corner_size;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.add_space(resize_corner);
            let close = ui.button("閉じる");
            if close.clicked() {
                action = Some(ContentRestoreUiAction::Close);
            }
            let restore = ui.button("復元する");
            if restore.clicked() {
                action = Some(ContentRestoreUiAction::Restore);
            }
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique("restore_button_rects"),
                    [restore.rect, close.rect],
                );
            });
        },
    );
    action
}

fn render_restore_rows(ui: &mut egui::Ui, rows: &mut [ContentRestoreUiRow], selector_width: f32) {
    for (row_index, row) in rows.iter_mut().enumerate() {
        row.source_index = row.source_index.min(row.sources.len().saturating_sub(1));
        let Some(source) = row.sources.get(row.source_index) else {
            continue;
        };
        let selected_source_text = source_option_text(source);
        let source_count = row.sources.len();
        let single_source_text = single_source_row_text(row);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut row.selected, &row.file_name);
            match &single_source_text {
                // 単一候補は大多数を占めるため、A3b からの行表示を変えない。
                // 折り返す Label なので、長いパスでも幅を押し広げない。
                Some(single_source_text) => ui.label(single_source_text),
                None => ui.label(format!("← コピー元を選択 ({source_count} 件)")),
            };
        });
        if single_source_text.is_none() {
            // **セレクタは必ず自分の行に置く。**`horizontal_wrapped` は ComboBox の幅を
            // 事前に知らないので折り返しの判断ができず、同じ行に続けるとその分だけ
            // モーダルが横へ伸びる (2026-08-26 の実機報告)。
            ui.horizontal(|ui| {
                ui.add_space(SOURCE_SELECTOR_INDENT);
                egui::ComboBox::from_id_salt(("content_restore_source", row_index))
                    .selected_text(shorten_middle(
                        &selected_source_text,
                        SOURCE_BUTTON_MAX_CHARS,
                    ))
                    .width(selector_width)
                    .show_ui(ui, |ui| {
                        // 候補一覧は幅が決まっているので、こちらは全文を折り返して出す。
                        // 省略したままだと、真ん中だけが違う候補を見分けられない。
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        for (source_index, source) in row.sources.iter().enumerate() {
                            ui.selectable_value(
                                &mut row.source_index,
                                source_index,
                                source_option_text(source),
                            );
                        }
                    })
                    .response
                    .on_hover_text(&selected_source_text);
            });
        }
        ui.add_space(3.0);
    }
}

impl crate::app::App {
    pub(crate) fn show_content_restore_dialog(&mut self, ctx: &egui::Context) {
        if !self.content_restore_window_visible() {
            return;
        }
        // Modal::should_close は Escape を直接消費するため使わない。IME 変換中の Escape を
        // 奪わない共通 helper の結果を、mutable prompt borrow より先に確定する。
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let prompt = self
            .content_restore_prompt
            .as_mut()
            .expect("visibility predicate checked restore prompt");
        let action =
            render_content_restore_modal(ctx, &mut prompt.ui_rows, &mut prompt.dont_ask_again);
        if let Some(action) = resolve_content_restore_prompt_action(escape_pressed, action) {
            self.handle_content_restore_prompt_action(ctx, action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_too_long_for_the_button_keeps_both_ends() {
        let long = r"h:/home/mimageviewer_old/testimage/y/chatgpt image 2026-06-07 15_49_45 (2).png (コピー元は残っています)";
        let short = shorten_middle(long, SOURCE_BUTTON_MAX_CHARS);
        assert_eq!(short.chars().count(), SOURCE_BUTTON_MAX_CHARS);
        assert!(
            short.starts_with("h:/home"),
            "先頭のドライブは残す: {short}"
        );
        assert!(
            short.ends_with("(コピー元は残っています)"),
            "末尾の関係表示は残す: {short}"
        );
        assert!(short.contains('…'));
    }

    #[test]
    fn a_path_that_already_fits_is_left_exactly_as_it_is() {
        let short = r"D:\photo.jpg (移動)";
        assert_eq!(shorten_middle(short, SOURCE_BUTTON_MAX_CHARS), short);
    }

    #[test]
    fn shortening_counts_characters_not_bytes() {
        // 日本語を含むパスでバイト単位に数えると、途中で切って panic するか
        // 表示が想定より短くなる。
        let text = "ｈ:/画像/とてもながいフォルダ名/とてもながいファイル名.png (移動)";
        let short = shorten_middle(text, 20);
        assert_eq!(short.chars().count(), 20);
    }

    fn rows() -> Vec<ContentRestoreUiRow> {
        [true, false, true]
            .into_iter()
            .enumerate()
            .map(|(index, selected)| ContentRestoreUiRow {
                file_name: format!("{index}.png"),
                selected,
                source_index: 0,
                sources: vec![ContentRestoreUiSource {
                    path: format!("C:/source/{index}.png"),
                    source_exists: true,
                }],
            })
            .collect()
    }

    fn measured_list_height(row_count: usize, screen_height: f32) -> f32 {
        let ctx = egui::Context::default();
        let mut rows = (0..row_count)
            .map(|index| ContentRestoreUiRow {
                file_name: format!("file-{index}.png"),
                selected: true,
                source_index: 0,
                sources: vec![ContentRestoreUiSource {
                    path: format!("C:/source/file-{index}.png"),
                    source_exists: true,
                }],
            })
            .collect::<Vec<_>>();
        let mut dont_ask_again = false;
        let mut height = 0.0;
        for _ in 0..3 {
            let _ = ctx
                .run_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(860.0, screen_height),
                        )),
                        ..egui::RawInput::default()
                    },
                    |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().show(root_ui, |ui| {
                                ui.set_width(820.0);
                                height = render_content_restore_contents_with_list_height(
                                    ui,
                                    &mut rows,
                                    &mut dont_ask_again,
                                )
                                .1;
                            })
                        });
                    },
                )
                .drop_without_applying_deltas();
        }
        height
    }

    fn row_with_source_count(source_count: usize) -> ContentRestoreUiRow {
        ContentRestoreUiRow {
            file_name: "target.png".to_string(),
            selected: true,
            source_index: 0,
            sources: (0..source_count)
                .map(|index| ContentRestoreUiSource {
                    path: format!("C:/source/{index}.png"),
                    source_exists: index % 2 == 0,
                })
                .collect(),
        }
    }

    #[test]
    fn select_all_and_clear_all_cover_every_row() {
        let mut rows = rows();
        set_all_restore_rows_selected(&mut rows, true);
        assert!(rows.iter().all(|row| row.selected));

        set_all_restore_rows_selected(&mut rows, false);
        assert!(rows.iter().all(|row| !row.selected));
    }

    #[test]
    fn multiple_source_warning_is_hidden_for_the_single_source_case() {
        assert_eq!(multiple_source_warning_text(&rows()), None);
    }

    #[test]
    fn multiple_source_warning_counts_rows_instead_of_source_candidates() {
        assert_eq!(
            multiple_source_warning_text(&[
                row_with_source_count(1),
                row_with_source_count(4),
                row_with_source_count(1),
            ]),
            Some("1 件、複数のコピー元があります。コピー元を選択してください。".to_string())
        );
        assert_eq!(
            multiple_source_warning_text(&[
                row_with_source_count(2),
                row_with_source_count(5),
                row_with_source_count(3),
                row_with_source_count(1),
            ]),
            Some("3 件、複数のコピー元があります。コピー元を選択してください。".to_string())
        );
    }

    #[test]
    fn single_source_row_keeps_the_existing_text_and_has_no_selector_presentation() {
        let row = row_with_source_count(1);
        assert_eq!(
            single_source_row_text(&row).as_deref(),
            Some("← C:/source/0.png (コピー元は残っています)")
        );
        assert!(single_source_row_text(&row_with_source_count(2)).is_none());
    }

    #[test]
    fn escape_maps_to_close_and_overrides_a_restore_click() {
        assert_eq!(
            resolve_content_restore_prompt_action(true, None),
            Some(crate::app::content_identity_restore::ContentRestorePromptAction::Close)
        );
        assert_eq!(
            resolve_content_restore_prompt_action(true, Some(ContentRestoreUiAction::Restore)),
            Some(crate::app::content_identity_restore::ContentRestorePromptAction::Close)
        );
    }

    #[test]
    fn list_shrinks_to_short_content_and_grows_with_available_height() {
        let one = measured_list_height(1, 520.0);
        let three = measured_list_height(3, 520.0);
        let three_hundred = measured_list_height(300, 520.0);
        let three_hundred_tall = measured_list_height(300, 760.0);
        eprintln!(
            "content restore list heights: one={one}, three={three}, three_hundred={three_hundred}, three_hundred_tall={three_hundred_tall}"
        );

        assert!(
            one < 40.0,
            "1 row should not leave a fixed-height void: {one}"
        );
        assert!(
            three > one * 2.5 && three < 100.0,
            "3 rows should track their content height: {three}"
        );
        assert!(
            three_hundred > 300.0,
            "large sets should use the available window height: {three_hundred}"
        );
        assert!(
            three_hundred_tall > three_hundred + 150.0,
            "enlarging the window should enlarge the viewport: {three_hundred} -> {three_hundred_tall}"
        );
    }

    /// `measured_list_height` above runs the body inside a `CentralPanel`, where the available
    /// height is fixed by the panel. That is why it never saw the real defect: in the window the
    /// dialog actually uses, the container sized itself to its own content, so deriving the list
    /// height from `ui.available_height()` fed the result back into the next frame's input and the
    /// list collapsed a little on every frame until only a couple of rows were left.
    ///
    /// This runs the real entry point for several frames and watches the window instead.
    #[test]
    fn the_restore_window_does_not_shrink_while_it_is_just_sitting_there() {
        let ctx = egui::Context::default();
        let mut rows = (0..48)
            .map(|index| ContentRestoreUiRow {
                file_name: format!("target-{index}.png"),
                selected: true,
                source_index: 0,
                sources: vec![ContentRestoreUiSource {
                    path: format!("C:/source/file-{index}.png"),
                    source_exists: true,
                }],
            })
            .collect::<Vec<_>>();
        let mut dont_ask_again = false;
        let mut heights = Vec::new();
        for _ in 0..8 {
            let _ = ctx
                .run_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1280.0, 900.0),
                        )),
                        ..egui::RawInput::default()
                    },
                    |ctx| {
                        let _ = render_content_restore_modal(ctx, &mut rows, &mut dont_ask_again);
                    },
                )
                .drop_without_applying_deltas();
            if let Some(rect) =
                ctx.memory(|memory| memory.area_rect(egui::Id::unique("content_restore_modal")))
            {
                heights.push(rect.height());
            }
        }

        assert!(
            heights.len() >= 6,
            "the window must be laid out on every frame: {heights:?}"
        );
        // The first frame is still deciding; from the second onwards the height is the contract.
        let settled = heights[1];
        for (frame, height) in heights.iter().enumerate().skip(2) {
            assert!(
                *height >= settled - 1.0,
                "frame {frame} lost height with no input: {heights:?}"
            );
        }
        assert!(
            settled > 240.0,
            "a 48 row list should open at a usable height: {heights:?}"
        );
    }

    /// Exercise Window/Resize rather than a fixed CentralPanel: the old fixed
    /// footer allowance fed its rounding/wrapping error back into Resize on each
    /// pass. Pointer motion also causes the ordinary hover/repaint path to run.
    #[test]
    fn restore_footer_and_list_stay_disjoint_and_stable_across_widths_and_dpi() {
        let mut largest_full_list_footer_extent = 0.0_f32;
        for ppp in [1.0, 1.5, 2.0] {
            for screen_size in [egui::vec2(1280.0, 900.0), egui::vec2(540.0, 640.0)] {
                for (case, row_count, source_count) in
                    [("long", 160, 1), ("short", 2, 1), ("multi-source", 80, 3)]
                {
                    let harness = crate::test_ui::builder()
                        .with_size(screen_size)
                        .with_pixels_per_point(ppp)
                        .with_context_setup(|ctx| {
                            crate::ui_fonts::configure_fonts(ctx);
                            crate::os_theme::apply_resolved(
                                ctx,
                                crate::os_theme::ResolvedTheme::Light,
                            );
                        })
                        .build_ui(|_| {});
                    let ctx = harness.ctx.clone();
                    let mut rows = (0..row_count)
                        .map(|index| ContentRestoreUiRow {
                            file_name: format!("target-{index}.png"),
                            selected: true,
                            source_index: 0,
                            sources: (0..source_count)
                                .map(|source| ContentRestoreUiSource {
                                    path: format!(
                                        "C:/photos/a long source directory/another directory/{source}/file-{index}.png"
                                    ),
                                    source_exists: source % 2 == 0,
                                })
                                .collect(),
                        })
                        .collect::<Vec<_>>();
                    let mut dont_ask_again = false;
                    // Prove window stability before consulting any geometry
                    // probes. This phase depends only on existing Window state,
                    // so a baseline run can detect Resize drift before querying
                    // instrumentation added by the new layout.
                    let mut settled_window_height: Option<f32> = None;
                    for frame in 0..72 {
                        let _ = ctx
                            .run_pass(
                                egui::RawInput {
                                    viewports: [(
                                        egui::ViewportId::ROOT,
                                        egui::ViewportInfo {
                                            native_pixels_per_point: Some(ppp),
                                            ..Default::default()
                                        },
                                    )]
                                    .into_iter()
                                    .collect(),
                                    screen_rect: Some(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        screen_size,
                                    )),
                                    time: Some(frame as f64 / 60.0),
                                    events: vec![egui::Event::PointerMoved(egui::pos2(
                                        screen_size.x / 2.0 + (frame % 11) as f32,
                                        screen_size.y / 2.0 + (frame % 7) as f32,
                                    ))],
                                    ..Default::default()
                                },
                                |ctx| {
                                    assert_eq!(ctx.pixels_per_point(), ppp);
                                    let _ = render_content_restore_modal(
                                        ctx,
                                        &mut rows,
                                        &mut dont_ask_again,
                                    );
                                },
                            )
                            .drop_without_applying_deltas();
                        if frame >= 8 {
                            let height = ctx
                                .memory(|m| m.area_rect(egui::Id::unique("content_restore_modal")))
                                .expect("restore window must be present")
                                .height();
                            if let Some(settled) = settled_window_height {
                                assert!(
                                    height <= settled + 1.0,
                                    "old available_height - 64 layout feeds the footer-size error back into Window: {case}, ppp={ppp}, screen={screen_size:?}, frame={frame}, settled={settled}, height={height}"
                                );
                                assert!(
                                    height >= settled - 1.0,
                                    "window shrank: {case}, ppp={ppp}, screen={screen_size:?}, frame={frame}, settled={settled}, height={height}"
                                );
                            } else {
                                settled_window_height = Some(height);
                            }
                        }
                    }
                    let mut settled: Option<(f32, f32)> = None;
                    for frame in 0..72 {
                        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, screen_size);
                        let _ = ctx
                            .run_pass(
                                egui::RawInput {
                                    viewports: [(
                                        egui::ViewportId::ROOT,
                                        egui::ViewportInfo {
                                            native_pixels_per_point: Some(ppp),
                                            ..Default::default()
                                        },
                                    )]
                                    .into_iter()
                                    .collect(),
                                    screen_rect: Some(screen),
                                    time: Some((frame + 72) as f64 / 60.0),
                                    events: vec![egui::Event::PointerMoved(egui::pos2(
                                        screen.center().x + (frame % 11) as f32,
                                        screen.center().y + (frame % 7) as f32,
                                    ))],
                                    ..Default::default()
                                },
                                |ctx| {
                                    assert_eq!(ctx.pixels_per_point(), ppp);
                                    assert_eq!(
                                        render_content_restore_modal(
                                            ctx,
                                            &mut rows,
                                            &mut dont_ask_again,
                                        ),
                                        None,
                                    );
                                },
                            )
                            .drop_without_applying_deltas();
                        if frame < 8 {
                            continue;
                        }
                        let window = ctx
                            .memory(|m| m.area_rect(egui::Id::unique("content_restore_modal")))
                            .expect("restore window must be present");
                        let rect = |name| {
                            ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(name)))
                                .expect("actual widget geometry must be recorded")
                        };
                        let list = rect("restore_list_rect");
                        let footer = rect("restore_footer_rect");
                        let checkbox = rect("restore_checkbox_rect");
                        let buttons = ctx
                            .data(|d| {
                                d.get_temp::<[egui::Rect; 2]>(egui::Id::unique(
                                    "restore_button_rects",
                                ))
                            })
                            .expect("both footer buttons must be present");
                        let context = format!(
                            "{case}, ppp={ppp}, screen={screen_size:?}, frame={frame}, window={window:?}, list={list:?}, footer={footer:?}"
                        );
                        assert!(window.expand(1.0).contains_rect(footer), "{context}");
                        assert!(screen.expand(1.0).contains_rect(footer), "{context}");
                        assert!(list.bottom() <= footer.top() + 1.0, "{context}");
                        assert!(footer.expand(1.0).contains_rect(checkbox), "{context}");
                        for button in buttons {
                            assert!(footer.expand(1.0).contains_rect(button), "{context}");
                            assert!(checkbox.bottom() <= button.top(), "{context}");
                            let corner = ctx.global_style().visuals.resize_corner_size;
                            assert!(button.right() <= footer.right() - corner + 1.0, "{context}");
                        }
                        assert!(!buttons[0].intersects(buttons[1]), "{context}");
                        if let Some((window_height, list_height)) = settled {
                            assert!((window.height() - window_height).abs() <= 1.0, "{context}");
                            assert!((list.height() - list_height).abs() <= 1.0, "{context}");
                        } else {
                            settled = Some((window.height(), list.height()));
                        }
                        if case == "short" {
                            assert!(list.height() < 150.0, "short lists must shrink: {context}");
                            let spacing = ctx.global_style().spacing.item_spacing.y;
                            assert!(
                                footer.top() - list.bottom() <= spacing + 1.0,
                                "footer must follow the short list immediately: {context}"
                            );
                            let bottom_margin = egui::Frame::window(&ctx.global_style())
                                .total_margin()
                                .bottom;
                            assert!(
                                window.bottom() - footer.bottom() <= bottom_margin + 2.0 / ppp,
                                "short window must shrink to its footer plus frame margin: {context}"
                            );
                        } else {
                            assert!(
                                list.height() > 180.0,
                                "long lists must remain usable: {context}"
                            );
                            let limit = ctx
                                .data(|data| {
                                    data.get_temp::<f32>(egui::Id::unique(
                                        "restore_list_max_height",
                                    ))
                                })
                                .expect("actual list limit must be recorded");
                            assert!(
                                (list.height() - limit).abs() <= 1.0 / ppp,
                                "long list must fill its height limit: {context}, limit={limit}"
                            );
                            largest_full_list_footer_extent = largest_full_list_footer_extent
                                .max(footer.bottom() - list.bottom());
                        }
                    }
                    assert!(!dont_ask_again, "measurement must not change the setting");
                }
            }
        }
        assert!(
            largest_full_list_footer_extent > 64.0,
            "the full-list fixture must exceed the old 64pt reservation; largest footer.bottom - list.bottom={largest_full_list_footer_extent}pt"
        );
    }
}
