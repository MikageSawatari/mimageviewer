use super::{widgets::*, *};

pub(super) const INDEX_NAMES: [&str; 3] = ["コンテナ索引", "アイテム索引", "別バージョン索引"];
pub(super) const INDEX_HELP: [&str; 3] = [
    "フォルダ / ZIP / PDF を名前で横断検索\nオン (丸): Full 完了または確認省略後の監視\n作業中 (輪): 作成中\n失敗・未完了 (三角): 作成失敗・確認未完了・確認中止",
    "画像 / PDF / 動画をファイル名・タグ・EXIF・AI プロンプト等で横断検索\nオン (丸): Full 完了または確認省略後の監視\n作業中 (輪): スキャン中または準備中\n失敗・未完了 (三角): 作成失敗・確認未完了・確認中止",
    "表示中の画像と同じ絵の別バージョンを検索\nオン (丸): 初回作成完了 + ファイルの変更を追従\n作業中 (輪): バックグラウンドで画像を確認中\n失敗・未完了 (三角): 作成失敗・更新未完了・中断",
];

const HEADER: f32 = 46.0;

fn columns(rect: egui::Rect) -> Vec<egui::Rect> {
    let mark_width = (rect.width() / 8.0).min(46.0);
    let name_width = (rect.width() - 30.0 - (INDEX_NAMES.len() + 3) as f32 * mark_width).max(1.0);
    let mut cells = vec![slot(rect, 0.0, 30.0), slot(rect, 30.0, name_width)];
    for column in 0..INDEX_NAMES.len() + 3 {
        cells.push(slot(
            rect,
            30.0 + name_width + column as f32 * mark_width,
            mark_width,
        ));
    }
    cells
}

pub(super) fn draw_list(
    ui: &mut egui::Ui,
    app: &mut App,
    data: &EditorData,
    order: &[uuid::Uuid],
    swap: &mut Option<(usize, usize)>,
) {
    let width = ui.available_width();
    let height = ui.available_height();
    // Measure the same footer at this frame's actual width, before allocating the list.
    let measured_height = {
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("list_actions_measure")
                .max_rect(ui.available_rect_before_wrap())
                .layout(egui::Layout::top_down(egui::Align::Min))
                .invisible(),
        );
        // The measuring widgets occupy no interactive space in the real list.
        measure.set_clip_rect(egui::Rect::NOTHING);
        draw_footer(&mut measure, None, order.len(), false);
        measure.min_rect().height()
    };
    let ppp = ui.ctx().pixels_per_point();
    // Keep the established wide layout; reserve any additional wrapped rows.
    let footer_height = 64.0_f32.max((measured_height * ppp).ceil() / ppp);
    let spacing = 8.0_f32.max(2.0 * ui.spacing().item_spacing.y);
    let list_height = (height - HEADER - footer_height - spacing).max(1.0);
    // Header shares the list's reserved scrollbar width to align the columns.
    let scroll = ui.spacing().scroll;
    let header = fixed_row(ui, HEADER);
    let header = egui::Rect::from_min_max(
        header.min,
        header.max - egui::vec2(scroll.allocated_width(), 0.0),
    );
    let cells = columns(header);
    let group = egui::Rect::from_min_max(
        cells[2].min,
        egui::pos2(cells[4].right(), header.top() + 18.0),
    );
    paint_text(ui, group, "検索の索引", false, true);
    ui.painter().line_segment(
        [group.left_bottom(), group.right_bottom()],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    let idle_group = egui::Rect::from_min_max(
        cells[5].min,
        egui::pos2(cells[7].right(), header.top() + 18.0),
    );
    let full_title = "空き時間に用意";
    let title_width = ui
        .painter()
        .layout_no_wrap(
            full_title.into(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x;
    paint_text(
        ui,
        idle_group,
        if title_width <= idle_group.width() {
            full_title
        } else {
            "空き時間"
        },
        false,
        true,
    );
    ui.painter().line_segment(
        [idle_group.left_bottom(), idle_group.right_bottom()],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    for (i, label) in [
        "番号",
        "名前",
        "コンテナ",
        "アイテム",
        "別バージョン",
        "サムネイル",
        "AI タグ",
        "AI 説明文",
    ]
    .into_iter()
    .enumerate()
    {
        if i == 4 && !data.similar_enabled() {
            continue;
        }
        let rect = egui::Rect::from_min_max(cells[i].min + egui::vec2(0.0, 21.0), cells[i].max);
        if i >= 4 {
            let (first, second) = match i {
                4 => ("別", "バージョン"),
                5 => ("サム", "ネイル"),
                6 => ("AI", "タグ"),
                _ => ("AI", "説明文"),
            };
            let (top, bottom) = (
                egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.center().y)),
                egui::Rect::from_min_max(egui::pos2(rect.left(), rect.center().y), rect.max),
            );
            let mut top_ui = child(ui, top, ("header_top", i));
            top_ui.centered_and_justified(|ui| ui.label(egui::RichText::new(first).small()));
            let mut bottom_ui = child(ui, bottom, ("header_bottom", i));
            bottom_ui.centered_and_justified(|ui| {
                ui.add(egui::Label::new(egui::RichText::new(second).small()).truncate())
            });
        } else {
            let label = egui::RichText::new(label).small();
            if i == 1 {
                // The names below are left-aligned.
                text(ui, rect.shrink2(egui::vec2(3.0, 0.0)), label);
            } else {
                let mut label_ui = child(ui, rect, ("header", i));
                label_ui.centered_and_justified(|ui| ui.add(egui::Label::new(label).truncate()));
            }
        }
        let help = match i {
            0 => "操作カスタマイズの「お気に入り1を開く」などで使う順番です。",
            1 => "名前",
            5 => "空き時間にサムネイルを用意",
            6 => "空き時間に AI タグを付けます",
            7 => "空き時間に AI 説明文を作成します",
            _ => INDEX_HELP[i - 2],
        };
        ui.interact(
            rect,
            ui.scope_id().with(("column", i)),
            egui::Sense::hover(),
        )
        .on_hover_text(help);
    }
    ui.painter().line_segment(
        [header.left_bottom(), header.right_bottom()],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    let list_rect = fixed_row(ui, list_height);
    let mut list = child(ui, list_rect, "favorite_list");
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("favorite_rows")
        .auto_shrink([false, false])
        .max_height(list_height)
        .show(&mut list, |ui| {
            ui.set_width((width - scroll.allocated_width()).max(1.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            if order.is_empty() {
                ui.label("お気に入りはまだ登録されていません。");
                return;
            }
            for (index, favorite) in app.settings.favorites.iter().enumerate() {
                let id = favorite.id;
                let selected = app.favorites_editor_state.contains(id);
                let rect = fixed_row(ui, 27.0);
                let cells = columns(rect);
                let status = &data.rows[index];
                let mut description = format!("{}\n{}", favorite.name, favorite.path.display());
                let mut accessible = favorite.name.clone();
                for (name, presentation) in INDEX_NAMES.iter().zip(status.iter()) {
                    if let Some(p) = presentation {
                        let state = if p.text.is_empty() {
                            p.mark.text()
                        } else {
                            &p.text
                        };
                        description.push_str(&format!("\n{name}: {state}"));
                        accessible.push_str(&format!(" / {name}: {}", p.mark.text()));
                    }
                }
                use crate::idle_prepare::decision::Kind;
                let idle_marks = [
                    (
                        "サムネイル",
                        data.idle
                            .presentation(Kind::Thumbnail, id, favorite.auto_index_thumbs),
                    ),
                    (
                        "AI タグ",
                        data.idle
                            .presentation(Kind::AutoTag, id, favorite.idle_prepare_auto_tags),
                    ),
                    (
                        "AI 説明文",
                        data.idle
                            .presentation(Kind::Caption, id, favorite.idle_prepare_captions),
                    ),
                ];
                for (name, p) in &idle_marks {
                    let state = if p.text.is_empty() {
                        p.mark.text()
                    } else {
                        &p.text
                    };
                    description.push_str(&format!("\n{name}: {state}"));
                    accessible.push_str(&format!(" / {name}: {}", p.mark.text()));
                    if (*name == "AI タグ"
                        && favorite.idle_prepare_auto_tags
                        && data.idle.model_missing())
                        || (*name == "AI 説明文"
                            && favorite.idle_prepare_captions
                            && data.idle.kind_model_missing(Kind::Caption))
                    {
                        accessible.push_str(" (モデルがありません)");
                    }
                }
                let response = ui.interact(rect, ui.scope_id().with(id), egui::Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, selected, &accessible)
                });
                if selected {
                    ui.painter()
                        .rect_filled(rect, 0.0, ui.visuals().selection.bg_fill);
                    ui.painter().rect_filled(
                        slot(rect, 0.0, 4.0),
                        0.0,
                        ui.visuals().selection.stroke.color,
                    );
                } else if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
                } else if index % 2 == 1 {
                    ui.painter()
                        .rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
                }
                paint_text(ui, cells[0], &(index + 1).to_string(), selected, true);
                paint_text(
                    ui,
                    cells[1].shrink2(egui::vec2(3.0, 0.0)),
                    &favorite.name,
                    selected,
                    false,
                );
                for (cell, p) in cells[2..].iter().zip(status) {
                    if let Some(p) = p {
                        p.mark.paint(ui, cell.center());
                    }
                }
                for (i, (_, p)) in idle_marks.iter().enumerate() {
                    p.mark.paint(ui, cells[5 + i].center());
                }
                if response.clicked() {
                    let modifiers =
                        crate::ui_helpers::click_modifiers(&response, egui::PointerButton::Primary);
                    app.favorites_editor_state.click(
                        order,
                        id,
                        modifiers.ctrl || modifiers.command,
                        modifiers.shift,
                    );
                }
                response.on_hover_text(description);
            }
        });
    let footer_rect = fixed_row(ui, footer_height);
    let mut footer = child(ui, footer_rect, "list_actions");
    let targets = app.favorites_editor_state.targets(order);
    let index = if let [id] = targets.as_slice() {
        order.iter().position(|candidate| candidate == id)
    } else {
        None
    };
    let actions = draw_footer(&mut footer, index, order.len(), !targets.is_empty());
    if actions.swap.is_some() {
        *swap = actions.swap;
    }
    if actions.delete {
        app.favorite_delete_confirm = Some(targets);
    }
    if actions.select_all {
        app.favorites_editor_state.select_all(order);
    }
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("favorite_list_footer_bounds"),
            (ui.clip_rect(), list_rect, footer_rect, footer.min_rect()),
        );
    });
}

#[derive(Default)]
struct FooterActions {
    swap: Option<(usize, usize)>,
    delete: bool,
    select_all: bool,
}

fn draw_footer(
    footer: &mut egui::Ui,
    index: Option<usize>,
    count: usize,
    has_targets: bool,
) -> FooterActions {
    let mut actions = FooterActions::default();
    footer.separator();
    footer.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(index.is_some_and(|i| i > 0), egui::Button::new("↑"))
            .clicked()
        {
            if let Some(i) = index {
                actions.swap = Some((i - 1, i));
            }
        }
        if ui
            .add_enabled(index.is_some_and(|i| i + 1 < count), egui::Button::new("↓"))
            .clicked()
        {
            if let Some(i) = index {
                actions.swap = Some((i, i + 1));
            }
        }
        actions.delete = ui
            .add_enabled(has_targets, egui::Button::new("削除"))
            .clicked();
        actions.select_all = ui
            .add_enabled(count != 0, egui::Button::new("すべて選ぶ"))
            .clicked();
        ui.add(
            egui::Label::new(
                egui::RichText::new("Ctrl / Shift で複数選択")
                    .size(DETAIL_TEXT)
                    .weak(),
            )
            .wrap_mode(egui::TextWrapMode::Extend),
        );
    });
    #[cfg(test)]
    let mut legend = Vec::new();
    footer.horizontal_wrapped(|ui| {
        for mark in [Mark::On, Mark::Working, Mark::Failed, Mark::Off] {
            let label = egui::RichText::new(mark.text()).size(DETAIL_TEXT).weak();
            let galley = egui::WidgetText::from(label).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::FontSelection::Default,
            );
            let size = egui::vec2(
                12.0 + ui.spacing().item_spacing.x + galley.size().x,
                ui.spacing().interact_size.y.max(16.0).max(galley.size().y),
            );
            let group = ui.allocate_ui_with_layout(
                size,
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(12.0, 16.0), egui::Sense::hover());
                    mark.paint(ui, rect.center() - egui::vec2(0.0, TEXT_RISE));
                    let text = ui.add(egui::Label::new(galley));
                    (rect, text.rect)
                },
            );
            #[cfg(test)]
            legend.push((group.response.rect, group.inner.0, group.inner.1));
            #[cfg(not(test))]
            let _ = group;
        }
    });
    #[cfg(test)]
    if footer.is_visible() {
        footer.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique("favorite_list_legend"), legend);
        });
    }
    actions
}
