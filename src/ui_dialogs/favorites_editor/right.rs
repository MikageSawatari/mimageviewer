use super::{
    list::{INDEX_HELP, INDEX_NAMES},
    widgets::*,
    *,
};

const ROW: f32 = 27.0;
// A heading (23) with space above it, so it reads with the rows below.
const SECTION: f32 = 31.0;
const RESET_WIDTH: f32 = 76.0;
const CACHE_WIDTH: f32 = 134.0;
// The range's label and combo. The estimate takes the rest of the row.
const RANGE_WIDTH: f32 = 290.0;
const CACHE_HELP: &str = "サムネイル一括作成ダイアログを開きます。お気に入り配下\n全画像のサムネを先回り生成してキャッシュに保存します\n今すぐまとめて作成したいときに使います。";

/// All rows are laid out before rendering any value-dependent content.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RightRows {
    head: egui::Rect,
    sub: egui::Rect,
    search: egui::Rect,
    indexes: [(egui::Rect, egui::Rect); 3],
    view_heading: egui::Rect,
    standard: egui::Rect,
    view: egui::Rect,
    pub(super) cover: egui::Rect,
    idle_heading: egui::Rect,
    cache: egui::Rect,
    idle: super::idle_tab::IdleRows,
}

impl RightRows {
    fn new(origin: egui::Pos2, width: f32, spacing: f32) -> Self {
        let compact = width < 480.0;
        let mut y = origin.y;
        let mut row = |height| {
            let rect =
                egui::Rect::from_min_size(egui::pos2(origin.x, y), egui::vec2(width, height));
            y += height + spacing;
            rect
        };
        let head = row(ROW);
        let sub = row(40.0);
        let search = row(SECTION);
        let indexes = std::array::from_fn(|_| {
            let rect = row(ROW);
            let details = if compact {
                row(19.0)
            } else {
                slot(rect, SWITCH_WIDTH, width - SWITCH_WIDTH)
            };
            (rect, details)
        });
        let idle_heading = row(SECTION);
        let cache = egui::Rect::from_min_max(
            egui::pos2(
                (idle_heading.right() - CACHE_WIDTH).max(idle_heading.left()),
                idle_heading.bottom() - ROW,
            ),
            idle_heading.max,
        );
        let switch = row(ROW);
        let count = if compact {
            row(19.0)
        } else {
            slot(switch, SWITCH_WIDTH, width - SWITCH_WIDTH)
        };
        let tag_switch = row(ROW);
        let tag_count = if compact {
            row(19.0)
        } else {
            slot(tag_switch, SWITCH_WIDTH, width - SWITCH_WIDTH)
        };
        let caption_switch = row(ROW);
        let caption_count = if compact {
            row(19.0)
        } else {
            slot(caption_switch, SWITCH_WIDTH, width - SWITCH_WIDTH)
        };
        let range = row(ROW);
        let (range, estimate) = if compact {
            (range, row(19.0))
        } else {
            (
                slot(range, 0.0, RANGE_WIDTH),
                slot(range, RANGE_WIDTH, width - RANGE_WIDTH),
            )
        };
        let idle = super::idle_tab::IdleRows {
            switch,
            count,
            tag_switch,
            tag_count,
            caption_switch,
            caption_count,
            range,
            estimate,
        };
        let view_heading = row(SECTION);
        let standard = row(ROW);
        let view = if compact {
            row(ROW)
        } else {
            slot(standard, SWITCH_WIDTH, width - SWITCH_WIDTH)
        };
        let cover = row(ROW);
        Self {
            head,
            sub,
            search,
            indexes,
            view_heading,
            standard,
            view,
            cover,
            idle_heading,
            cache,
            idle,
        }
    }
}

pub(super) fn draw_right(
    ui: &mut egui::Ui,
    app: &mut App,
    data: &EditorData,
    targets: &[uuid::Uuid],
    changes: &mut Vec<FavoriteChangeRequest>,
    dirty: &mut bool,
    open_cache: &mut bool,
) {
    let width = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(1.0);
    let height = ui.available_height();
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("favorite_settings")
        .auto_shrink([false, false])
        .max_height(height)
        .show(ui, |ui| {
            ui.set_width(width);
            let origin = ui.available_rect_before_wrap().min;
            let rows = RightRows::new(origin, width, ui.spacing().item_spacing.y);
            #[cfg(test)]
            ui.ctx().data_mut(|data| {
                data.insert_temp(egui::Id::unique("favorite_right_rows"), rows.clone())
            });
            if targets.is_empty() {
                app.favorites_editor_state.estimate = Default::default();
                fixed_row(ui, ROW);
                text(ui, rows.head, "お気に入りがありません");
                return;
            }
            fixed_row(ui, rows.cover.bottom() - origin.y);
            let single = if let [id] = targets {
                app.settings.favorites.iter().position(|f| f.id == *id)
            } else {
                None
            };
            draw_name(ui, app, targets, single, &rows, dirty);
            draw_indexes(ui, app, data, targets, single, &rows, changes);
            let mut idle_heading = section(rows.idle_heading);
            idle_heading.max.x = (rows.cache.left() - 8.0).max(idle_heading.left());
            heading_at(ui, idle_heading, "空き時間に用意");
            if button_at(ui, rows.cache, "cache_creator", true, "サムネを一括作成…")
                .on_hover_text(CACHE_HELP)
                .clicked()
            {
                *open_cache = true;
            }
            super::idle_tab::draw_favorite(ui, app, &data.idle, targets, rows.idle, changes);
            draw_display(ui, app, targets, &rows, changes);
        });
}

fn section(rect: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 23.0), rect.max)
}

fn draw_name(
    ui: &mut egui::Ui,
    app: &mut App,
    targets: &[uuid::Uuid],
    single: Option<usize>,
    rows: &RightRows,
    dirty: &mut bool,
) {
    let width = rows.head.width();
    if let Some(i) = single {
        let favorite = &mut app.settings.favorites[i];
        let label = text(ui, slot(rows.head, 0.0, 44.0), "名前");
        let mut input = child(
            ui,
            slot(rows.head, 48.0, width - 48.0),
            ("favorite_name", favorite.id),
        );
        let id = egui::Id::unique(("favorite_name", favorite.id));
        let response = crate::ime_focus::add_sized_singleline(
            &mut input,
            egui::vec2((width - 48.0).max(1.0), ROW - 2.0),
            &mut favorite.name,
            None,
            |edit| edit.id(id),
        )
        .labelled_by(label.id);
        *dirty |= response.changed();
        let path = favorite.path.to_string_lossy();
        text(ui, rows.sub, egui::RichText::new(path.as_ref()).weak()).on_hover_text(path.as_ref());
    } else {
        let names = app
            .settings
            .favorites
            .iter()
            .filter(|f| targets.contains(&f.id))
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        let total = targets.len();
        let summary = format!("{total} 件を選んでいます");
        let prefix_width = (ui
            .painter()
            .layout_no_wrap(
                summary.clone(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x
            + 10.0)
            .min(width);
        text(
            ui,
            slot(rows.head, 0.0, prefix_width),
            egui::RichText::new(summary).strong(),
        );
        text(
            ui,
            slot(rows.head, prefix_width, width - prefix_width),
            egui::RichText::new(&names).weak(),
        )
        .on_hover_text(&names);
        let explanation = format!(
            "変えた項目だけが {total} 件すべてに反映されます。名前は 1 件だけ選ぶと変えられます。"
        );
        child(ui, rows.sub, "selection_explanation")
            .add(
                egui::Label::new(egui::RichText::new(&explanation).weak().size(DETAIL_TEXT)).wrap(),
            )
            .on_hover_text(explanation);
    }
}

fn draw_indexes(
    ui: &mut egui::Ui,
    app: &App,
    data: &EditorData,
    targets: &[uuid::Uuid],
    single: Option<usize>,
    rows: &RightRows,
    changes: &mut Vec<FavoriteChangeRequest>,
) {
    heading_at(ui, section(rows.search), "検索の索引")
        .on_hover_text(indexing_description(app, data.similar_enabled()));
    let shortcuts = [
        app.keymap
            .ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch),
        app.keymap
            .ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch),
        None,
    ];
    for (i, (rect, details)) in rows.indexes.iter().copied().enumerate() {
        if i == 2 && !data.similar_enabled() {
            continue;
        }
        let on = app
            .settings
            .favorites
            .iter()
            .filter(|f| targets.contains(&f.id))
            .filter(|f| match i {
                0 => f.auto_index_structure,
                1 => f.auto_index_metadata,
                _ => f.auto_index_similar,
            })
            .count();
        if let Some(value) = draw_switch(ui, rect, INDEX_NAMES[i], on, targets.len(), INDEX_HELP[i])
        {
            let change = match i {
                0 => FavoriteChange::ContainerIndex(value),
                1 => FavoriteChange::ItemIndex(value),
                _ => FavoriteChange::SimilarIndex(value),
            };
            changes.push(FavoriteChangeRequest {
                targets: targets.to_vec(),
                change,
            });
        }
        let shortcut = shortcuts[i].as_deref().unwrap_or("");
        let shortcut_width = if shortcut.is_empty() {
            0.0
        } else {
            (ui.painter()
                .layout_no_wrap(
                    shortcut.to_owned(),
                    egui::FontId::proportional(DETAIL_TEXT),
                    ui.visuals().weak_text_color(),
                )
                .size()
                .x
                + 8.0)
                .min(details.width() * 0.55)
        };
        if !shortcut.is_empty() {
            text(
                ui,
                slot(details, 0.0, shortcut_width),
                egui::RichText::new(shortcut).size(DETAIL_TEXT).weak(),
            )
            .on_hover_text(shortcut);
        }
        if let Some(p) = single.and_then(|row| data.rows[row][i].as_ref()) {
            if !p.text.is_empty() {
                let label = egui::RichText::new(&p.text)
                    .size(DETAIL_TEXT)
                    .color(p.mark.color(ui));
                text_right(
                    ui,
                    slot(details, shortcut_width, details.width() - shortcut_width),
                    label,
                )
                .on_hover_text(&p.text);
            }
        }
    }
}

fn draw_display(
    ui: &mut egui::Ui,
    app: &App,
    targets: &[uuid::Uuid],
    rows: &RightRows,
    changes: &mut Vec<FavoriteChangeRequest>,
) {
    heading_at(ui, section(rows.view_heading), "表示");
    let on = targets
        .iter()
        .filter(|id| app.adjustment_favorite_params.contains_key(*id))
        .count();
    if let Some(value) = draw_switch(
        ui,
        rows.standard,
        "標準設定を分ける",
        on,
        targets.len(),
        "このお気に入り専用の標準設定を持たせます",
    ) {
        changes.push(FavoriteChangeRequest {
            targets: targets.to_vec(),
            change: FavoriteChange::SeparateStandard(value),
        });
    }
    let remembered = targets
        .iter()
        .filter(|id| app.favorite_view_states.contains_key(*id))
        .count();
    let view_label = if targets.len() == 1 {
        if remembered > 0 {
            "表示状態: 記憶あり".to_owned()
        } else {
            "表示状態: 未記憶".to_owned()
        }
    } else {
        format!("{remembered} 件が表示状態を記憶")
    };
    text_right(
        ui,
        slot(rows.view, 0.0, rows.view.width() - RESET_WIDTH - 6.0),
        egui::RichText::new(&view_label).size(DETAIL_TEXT).weak(),
    )
    .on_hover_text(format!(
        "このお気に入りに自動記憶した表示状態\n{view_label}"
    ));
    let reset = slot(rows.view, rows.view.width() - RESET_WIDTH, RESET_WIDTH);
    if button_at(ui, reset, "reset_view", remembered > 0, "リセット").clicked() {
        changes.push(FavoriteChangeRequest {
            targets: targets.to_vec(),
            change: FavoriteChange::ResetViewState,
        });
    }
    let cover = rows.cover;
    let label = text(ui, slot(cover, 0.0, 146.0), "表紙の自動切り出し")
        .on_hover_text("綴じ方向などは環境設定の値を使います");
    let mut values = app
        .settings
        .favorites
        .iter()
        .filter(|f| targets.contains(&f.id))
        .map(|f| f.cover_auto_crop);
    let first = values.next();
    let initial = first.filter(|first| values.all(|value| value == *first));
    let mut preference = initial;
    let global = app.settings.thumb_cover_auto_crop;
    let selected = initial
        .map(|value| favorite_cover_auto_crop_label(value, global))
        .unwrap_or_else(|| "(混在)".to_owned());
    let mut combo_ui = child(ui, slot(cover, 149.0, cover.width() - 149.0), "cover_combo");
    let combo = egui::ComboBox::from_id_salt("favorite_cover_auto_crop")
        .width((cover.width() - 155.0).clamp(1.0, 230.0))
        .truncate()
        .selected_text(&selected)
        .show_ui(&mut combo_ui, |ui| {
            for &choice in FavoriteCoverAutoCropPreference::all() {
                ui.selectable_value(
                    &mut preference,
                    Some(choice),
                    favorite_cover_auto_crop_label(choice, global),
                );
            }
        });
    combo
        .response
        .labelled_by(label.id)
        .on_hover_text(format!("{selected}\n綴じ方向などは環境設定の値を使います"));
    if combo.inner.is_some() {
        crate::wheel_input::consume_popup_wheel_input(ui.ctx());
    }
    if let Some(value) = preference.filter(|value| Some(*value) != initial) {
        changes.push(FavoriteChangeRequest {
            targets: targets.to_vec(),
            change: FavoriteChange::CoverAutoCrop(value),
        });
    }
}

fn indexing_description(app: &App, similar: bool) -> String {
    let container = app
        .keymap
        .ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch)
        .map(|key| format!(" ({key})"))
        .unwrap_or_default();
    let item = app
        .keymap
        .ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch)
        .map(|key| format!(" ({key})"))
        .unwrap_or_default();
    let similar = if similar {
        " と別バージョン検索"
    } else {
        ""
    };
    format!(
        "お気に入りは以下を索引化して、コンテナ検索{container} ・アイテム検索{item}{similar} ができます。オンにした項目はこの場で 1 回全走査し、以降はファイルの変更監視で自動更新します。起動時の確認は索引と常駐タブの設定で選べます。"
    )
}
