//! 現在コンテキストで使えるショートカット一覧の初期ダイアログ。
//!
//! keymap 化済みの操作は `CommandDisplayRow` から、固定扱いのナビゲーションは
//! コンテキスト別の補助行として表示する。

use crate::app::App;
use crate::grid_item::GridItem;
use crate::keymap::{
    CommandDisplayRow, CommandScope, FS_IMAGE_ACTIVE_SCOPES, FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
    FS_VIDEO_ACTIVE_SCOPES, GRID_ACTIVE_SCOPES, KeyAction,
};
use eframe::egui;

#[derive(Clone, Copy)]
struct FixedShortcutRow {
    keys: &'static str,
    description: &'static str,
}

const GRID_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "← / → / ↑ / ↓",
        description: "選択位置を移動する",
    },
    FixedShortcutRow {
        keys: "Shift+矢印",
        description: "移動元から移動先までをチェックする",
    },
];

const FS_IMAGE_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "フルスクリーンを閉じて一覧へ戻る",
    },
    FixedShortcutRow {
        keys: "← / → / Shift+↑ / Shift+↓",
        description: "前または次の項目へ移動する",
    },
    FixedShortcutRow {
        keys: "Ctrl+Alt+Shift+D",
        description: "画像パイプラインのデバッグ出力を保存する",
    },
    FixedShortcutRow {
        keys: "Ctrl+ホイール",
        description: "ズーム倍率を変更する",
    },
];

const FS_PAGE_OVERVIEW_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "ページ一覧を取消して元のページ表示に戻る",
    },
    FixedShortcutRow {
        keys: "← / → / ↑ / ↓",
        description: "描画されたセルの方向にカーソルを移動する",
    },
    FixedShortcutRow {
        keys: "マウスホイール",
        description: "ページ一覧を行単位でスクロールする",
    },
    FixedShortcutRow {
        keys: "Ctrl+ホイール",
        description: "この一覧の列数を変更する",
    },
    FixedShortcutRow {
        keys: "セルをクリック / タップ",
        description: "同じ画像ウィンドウで選んだページへ移動する",
    },
    FixedShortcutRow {
        keys: "パッド矢印 / A / B",
        description: "カーソル移動 / 選択確定 / 一覧取消",
    },
];

const FS_IMAGE_TOUCH_SHORTCUT_ROWS_LTR: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "中央をタップ",
        description: "上部バー、下部シークバー、左右のパネルハンドルを表示 / 非表示にする",
    },
    FixedShortcutRow {
        keys: "左をタップ",
        description: "前のページへ移動する",
    },
    FixedShortcutRow {
        keys: "右をタップ",
        description: "次のページへ移動する",
    },
    FixedShortcutRow {
        keys: "2 本指でピンチ / 移動",
        description: "画像をズーム / パンする",
    },
];

const FS_IMAGE_TOUCH_SHORTCUT_ROWS_RTL: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "中央をタップ",
        description: "上部バー、下部シークバー、左右のパネルハンドルを表示 / 非表示にする",
    },
    FixedShortcutRow {
        keys: "左をタップ",
        description: "次のページへ移動する",
    },
    FixedShortcutRow {
        keys: "右をタップ",
        description: "前のページへ移動する",
    },
    FixedShortcutRow {
        keys: "2 本指でピンチ / 移動",
        description: "画像をズーム / パンする",
    },
];

const FS_VIDEO_TOUCH_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "中央をタップ",
        description: "HUD を表示 / 非表示にする",
    },
    FixedShortcutRow {
        keys: "左をタップ",
        description: "5 秒戻る",
    },
    FixedShortcutRow {
        keys: "右をタップ",
        description: "5 秒進む",
    },
];

const FS_VIDEO_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "一覧へ戻る。タイルモード中は先にタイルモードを閉じる",
    },
    FixedShortcutRow {
        keys: "← / →",
        description: "5秒戻る / 進む。タイルモード中はタイルカーソルを移動する",
    },
    FixedShortcutRow {
        keys: "マウスホイール",
        description: "前または次の項目へ移動する",
    },
    FixedShortcutRow {
        keys: "Ctrl+ホイール",
        description: "タイルモード中はタイル列数を変更する",
    },
];

const ERASE_HELP_SCOPES: &[CommandScope] = &[CommandScope::Erase];
const CONCEAL_HELP_SCOPES: &[CommandScope] = &[CommandScope::Conceal];
const CROP_HELP_SCOPES: &[CommandScope] = &[CommandScope::Crop];
const SNS_SPLIT_HELP_SCOPES: &[CommandScope] = &[CommandScope::SnsSplit];
const LOCAL_ADJUST_HELP_SCOPES: &[CommandScope] = &[CommandScope::LocalAdjust];
const TEXT_HELP_SCOPES: &[CommandScope] = &[CommandScope::Text];

const ERASE_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "選択や多角形入力を解除する。解除対象がなければ補完を実行して終了する",
    },
    FixedShortcutRow {
        keys: "矢印 / Ctrl+矢印",
        description: "マスクまたは選択オブジェクトを 1px / 10px 移動する",
    },
    FixedShortcutRow {
        keys: "[ / ] / Ctrl+[ / Ctrl+]",
        description: "マスクまたは選択オブジェクトを 0.1度 / 1度 回転する",
    },
    FixedShortcutRow {
        keys: "マウスホイール / Ctrl+ホイール",
        description: "画像上ではズームする。パネル上ではスクロールまたはズームする",
    },
];

const CONCEAL_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "選択や多角形入力を解除する。解除対象がなければ隠蔽加工モードを終了する",
    },
    FixedShortcutRow {
        keys: "矢印 / Ctrl+矢印",
        description: "選択オブジェクト、またはオブジェクト全体を 1px / 10px 移動する",
    },
    FixedShortcutRow {
        keys: "マウスホイール / Ctrl+ホイール",
        description: "画像上ではズームする。パネル上ではスクロールまたはズームする",
    },
];

const CROP_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "ドラッグを取り消す。ドラッグ中でなければ切り取りモードを終了する",
    },
    FixedShortcutRow {
        keys: "ドラッグ",
        description: "切り取り範囲を作成、移動、またはリサイズする",
    },
    FixedShortcutRow {
        keys: "マウスホイール / Ctrl+ホイール",
        description: "画像上ではズームする。パネル上ではスクロールまたはズームする",
    },
];

const SNS_SPLIT_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "ドラッグを取り消す。ドラッグ中でなければSNS 分割モードを終了する",
    },
    FixedShortcutRow {
        keys: "ドラッグ",
        description: "分割枠グループを移動またはリサイズする",
    },
    FixedShortcutRow {
        keys: "マウスホイール / Ctrl+ホイール",
        description: "画像上ではズームする。パネル上ではスクロールまたはズームする",
    },
];

const LOCAL_ADJUST_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "編集中の図形操作を解除する。解除対象がなければ補正レイヤーパネルを閉じる",
    },
    FixedShortcutRow {
        keys: "Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z",
        description: "多角形入力中は頂点を戻す。それ以外は補正レイヤー操作を取り消し / やり直し",
    },
    FixedShortcutRow {
        keys: "矢印 / Ctrl+矢印",
        description: "選択中の図形マスクを 1px / 10px 移動する",
    },
    FixedShortcutRow {
        keys: "[ / ] / Ctrl+[ / Ctrl+]",
        description: "選択中の図形マスクを 0.1度 / 1度 回転する",
    },
    FixedShortcutRow {
        keys: "Shift+ハンドル / Alt+ハンドル",
        description: "角度や比率をスナップする、または中心固定で変形する",
    },
    FixedShortcutRow {
        keys: "ドラッグ",
        description: "画像上でマスク範囲を作成、選択、または編集する",
    },
    FixedShortcutRow {
        keys: "マウスホイール / Ctrl+ホイール",
        description: "画像上ではズームする。パネル上ではスクロールまたはズームする",
    },
];

const TEXT_FIXED_SHORTCUT_ROWS: &[FixedShortcutRow] = &[
    FixedShortcutRow {
        keys: "?",
        description: "このショートカット一覧を表示する",
    },
    FixedShortcutRow {
        keys: "Esc",
        description: "選択を解除する。未選択ならテキスト注釈モードを終了する",
    },
    FixedShortcutRow {
        keys: "Delete / Backspace",
        description: "選択中の注釈をまとめて削除する。本文の編集中はテキスト入力を優先する",
    },
    FixedShortcutRow {
        keys: "Ctrl / Shift+クリック",
        description: "注釈を複数選択する。一覧の Shift+クリックは範囲選択する",
    },
    FixedShortcutRow {
        keys: "ドラッグ",
        description: "選択注釈をまとめて移動する。空き領域では矩形選択、単一選択ではハンドル編集する",
    },
    FixedShortcutRow {
        keys: "マウスホイール / Ctrl+ホイール",
        description: "画像上ではズームする。パネル上ではスクロールまたはズームする",
    },
    FixedShortcutRow {
        keys: "中ボタン+上下ドラッグ",
        description: "ドラッグ開始位置を中心にズームする",
    },
];

const TEXT_SUPPLEMENTAL_ACTION_ROWS: &[(KeyAction, &str)] = &[(
    KeyAction::FsOriginalPreviewHold,
    "押している間だけテキスト注釈を外した元画像を表示する",
)];

#[derive(Clone, Copy)]
enum ShortcutHelpContext {
    Grid,
    FsImage,
    FsPageOverview,
    FsVideo,
    Erase,
    Conceal,
    Crop,
    SnsSplit,
    LocalAdjust,
    Text,
}

impl ShortcutHelpContext {
    fn title(self) -> &'static str {
        match self {
            Self::Grid => crate::keymap::OperationScreenId::Grid.label(),
            Self::FsImage => crate::keymap::OperationScreenId::Image.label(),
            Self::FsPageOverview => "本のページ一覧",
            Self::FsVideo => crate::keymap::OperationScreenId::Video.label(),
            Self::Erase => "消しゴムモード",
            Self::Conceal => "隠蔽加工モード",
            Self::Crop => "切り取りモード",
            Self::SnsSplit => "SNS 分割モード",
            Self::LocalAdjust => "補正レイヤー",
            Self::Text => "テキスト注釈モード",
        }
    }

    fn active_scopes(self) -> &'static [CommandScope] {
        match self {
            Self::Grid => GRID_ACTIVE_SCOPES,
            Self::FsImage => FS_IMAGE_ACTIVE_SCOPES,
            Self::FsPageOverview => FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
            Self::FsVideo => FS_VIDEO_ACTIVE_SCOPES,
            Self::Erase => ERASE_HELP_SCOPES,
            Self::Conceal => CONCEAL_HELP_SCOPES,
            Self::Crop => CROP_HELP_SCOPES,
            Self::SnsSplit => SNS_SPLIT_HELP_SCOPES,
            Self::LocalAdjust => LOCAL_ADJUST_HELP_SCOPES,
            Self::Text => TEXT_HELP_SCOPES,
        }
    }

    fn fixed_rows(self) -> &'static [FixedShortcutRow] {
        match self {
            Self::Grid => GRID_FIXED_SHORTCUT_ROWS,
            Self::FsImage => FS_IMAGE_FIXED_SHORTCUT_ROWS,
            Self::FsPageOverview => FS_PAGE_OVERVIEW_FIXED_SHORTCUT_ROWS,
            Self::FsVideo => FS_VIDEO_FIXED_SHORTCUT_ROWS,
            Self::Erase => ERASE_FIXED_SHORTCUT_ROWS,
            Self::Conceal => CONCEAL_FIXED_SHORTCUT_ROWS,
            Self::Crop => CROP_FIXED_SHORTCUT_ROWS,
            Self::SnsSplit => SNS_SPLIT_FIXED_SHORTCUT_ROWS,
            Self::LocalAdjust => LOCAL_ADJUST_FIXED_SHORTCUT_ROWS,
            Self::Text => TEXT_FIXED_SHORTCUT_ROWS,
        }
    }

    fn supplemental_action_rows(self) -> &'static [(KeyAction, &'static str)] {
        match self {
            Self::Text => TEXT_SUPPLEMENTAL_ACTION_ROWS,
            Self::Grid
            | Self::FsImage
            | Self::FsPageOverview
            | Self::FsVideo
            | Self::Erase
            | Self::Conceal
            | Self::Crop
            | Self::SnsSplit
            | Self::LocalAdjust => &[],
        }
    }

    fn touch_rows(
        self,
        still_image_rtl: bool,
        video_touch_available: bool,
    ) -> &'static [FixedShortcutRow] {
        match self {
            Self::FsImage if still_image_rtl => FS_IMAGE_TOUCH_SHORTCUT_ROWS_RTL,
            Self::FsImage => FS_IMAGE_TOUCH_SHORTCUT_ROWS_LTR,
            Self::FsVideo if video_touch_available => FS_VIDEO_TOUCH_SHORTCUT_ROWS,
            Self::Grid
            | Self::FsPageOverview
            | Self::FsVideo
            | Self::Erase
            | Self::Conceal
            | Self::Crop
            | Self::SnsSplit
            | Self::LocalAdjust
            | Self::Text => &[],
        }
    }

    fn includes_row(self, row: &CommandDisplayRow) -> bool {
        if row.spec.action.is_location_navigation_action() && row.shortcut_labels.is_empty() {
            return false;
        }
        match self {
            Self::Grid => true,
            Self::FsPageOverview => true,
            Self::FsImage => {
                row.spec.scope != CommandScope::Global
                    || row.spec.action == KeyAction::ToggleOtherMediaPlayback
                    || row.spec.action == KeyAction::ToggleDetachedViewerMode
                    || row.spec.action.is_location_navigation_action()
            }
            Self::FsVideo => video_help_includes_row(row),
            Self::Erase
            | Self::Conceal
            | Self::Crop
            | Self::SnsSplit
            | Self::LocalAdjust
            | Self::Text => true,
        }
    }
}

fn fs_image_input_fixed_rows(
    surface: bool,
    up_down: crate::settings::FullscreenUpDownKeyAction,
    wheel: crate::settings::FullscreenWheelAction,
) -> Vec<FixedShortcutRow> {
    let mut fixed_rows = FS_IMAGE_FIXED_SHORTCUT_ROWS.to_vec();
    fixed_rows.insert(
        3,
        FixedShortcutRow {
            keys: "↑ / ↓",
            description: if surface
                && up_down.normalized() == crate::settings::FullscreenUpDownKeyAction::InPageScroll
            {
                "ページ内を上下にスクロールする。端で止まり、ページは送らない"
            } else {
                "前または次の項目へ移動する（連結読みでは連結方向にスクロール）"
            },
        },
    );
    fixed_rows.insert(
        4,
        FixedShortcutRow {
            keys: "マウスホイール",
            description: match (surface, wheel.normalized()) {
                (true, crate::settings::FullscreenWheelAction::InPageScroll) =>
                    "ページ内をスクロールする（Shift・チルトは横）。Alt・シークバー上はページ送り",
                (true, crate::settings::FullscreenWheelAction::ScrollThenPageTurn) =>
                    "読み順にスクロールし、端でもう一度回すとページ送り。Alt・シークバー上はページ送り",
                (true, crate::settings::FullscreenWheelAction::Zoom) =>
                    "カーソル位置を基準にズームする。Shift は操作なし、Alt・シークバー上はページ送り",
                _ => "前または次の項目へ移動する（連結読みではスクロール）",
            },
        },
    );
    fixed_rows
}

impl App {
    fn fixed_help_row(
        &self,
        screen: crate::keymap::OperationScreenId,
        keys: &str,
        description: &str,
    ) -> Vec<(String, String)> {
        if screen == crate::keymap::OperationScreenId::PageOverview {
            self.keymap
                .arrow_help_rows_with(keys, description, |_, action| {
                    crate::keymap::page_overview_action_allowed(action)
                })
        } else {
            let route = self
                .fullscreen_idx
                .map(|idx| self.arrow_route(idx))
                .unwrap_or(crate::ui_fullscreen::arrow_owner::ArrowRoute::Image);
            self.arrow_help_for_viewer(keys, description, route)
        }
    }
}
impl App {
    pub(crate) fn grid_container_shortcut_available(&self, action: KeyAction) -> bool {
        let mode = match action {
            KeyAction::GridOpenSelectedAsPage => crate::app::GridContainerOpenMode::PageFullscreen,
            KeyAction::GridOpenSelectedAsList => crate::app::GridContainerOpenMode::PageList,
            _ => return true,
        };
        self.explicit_grid_container_open_disabled_reason(mode)
            .is_none()
    }

    pub(crate) fn show_context_shortcuts_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_context_shortcuts_help {
            return;
        }
        if !self.ime_input_active(ctx) && self.consume_context_shortcuts_help_key(ctx) {
            self.show_context_shortcuts_help = false;
            return;
        }

        let help_context = self.current_shortcut_help_context();
        let video_touch_available = self
            .fullscreen_idx
            .is_some_and(|fs_idx| matches!(self.items.get(fs_idx), Some(GridItem::Video(_))));

        let mut open = true;
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let dialog_pos = ctx.content_rect().min + egui::vec2(72.0, 52.0);
        let scroll_max_h = (ctx.content_rect().height() - 180.0).min(620.0).max(160.0);
        let style = ctx.global_style();
        let text_height = super::text_row_height(ctx, &egui::TextStyle::Body);
        let button_height = style
            .spacing
            .interact_size
            .y
            .max(text_height + 2.0 * style.spacing.button_padding.y);
        let footer_height = 8.0 + 6.0 + 4.0 + button_height + 3.0 * style.spacing.item_spacing.y;
        let initial_height = text_height
            + style.spacing.item_spacing.y
            + 6.0
            + scroll_max_h
            + footer_height
            + super::window_decoration_height(ctx);
        let rows = if matches!(help_context, ShortcutHelpContext::FsPageOverview) {
            self.keymap
                .command_display_rows_for_actions(&self.page_overview_executable_actions(), true)
        } else {
            self.keymap
                .command_display_rows_for_active_scopes(help_context.active_scopes(), false)
        }
        .into_iter()
        .filter(|row| {
            matches!(help_context, ShortcutHelpContext::FsPageOverview)
                || help_context.includes_row(row)
        })
        .filter(|row| self.grid_container_shortcut_available(row.spec.action))
        .collect::<Vec<_>>();
        let mut close_clicked = false;
        let fixed_rows = if matches!(help_context, ShortcutHelpContext::FsImage) {
            fs_image_input_fixed_rows(
                self.fs_in_page_scroll_surface(),
                self.settings.fullscreen_up_down_key_action,
                self.settings.fullscreen_wheel_action,
            )
        } else {
            help_context.fixed_rows().to_vec()
        };

        egui::Window::new("ショートカット")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_pos(dialog_pos)
            .min_width(520.0)
            .default_height(initial_height.min(ctx.content_rect().bottom() - dialog_pos.y))
            .show(ctx, |ui| {
                ui.label(format!("現在のコンテキスト: {}", help_context.title()));
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt("context_shortcuts_scroll")
                    .max_height(scroll_max_h.min((ui.available_height() - footer_height).max(1.0)))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for scope in help_context.active_scopes() {
                            draw_command_scope_rows(ui, *scope, &rows);
                        }
                        draw_supplemental_action_rows(
                            ui,
                            &self.keymap,
                            help_context.supplemental_action_rows(),
                        );
                        draw_touch_rows(
                            ui,
                            help_context.touch_rows(
                                self.input_advances_right_to_left(),
                                video_touch_available,
                            ),
                        );
                        draw_fixed_rows(
                            ui,
                            self,
                            &fixed_rows,
                            match help_context {
                                ShortcutHelpContext::FsImage => {
                                    Some(crate::keymap::OperationScreenId::Image)
                                }
                                ShortcutHelpContext::FsVideo => {
                                    Some(crate::keymap::OperationScreenId::Video)
                                }
                                ShortcutHelpContext::FsPageOverview => {
                                    Some(crate::keymap::OperationScreenId::PageOverview)
                                }
                                _ => None,
                            },
                        );
                    });

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);
                if ui.button("閉じる").clicked() {
                    close_clicked = true;
                }
            });

        if !open || close_clicked || escape_pressed {
            self.show_context_shortcuts_help = false;
        }
    }

    fn current_shortcut_help_context(&self) -> ShortcutHelpContext {
        if self.page_overview.session().is_some() {
            return ShortcutHelpContext::FsPageOverview;
        }
        if self.erase_mode {
            return ShortcutHelpContext::Erase;
        }
        if self.conceal_mode {
            return ShortcutHelpContext::Conceal;
        }
        if self.local_adjust_mode {
            return ShortcutHelpContext::LocalAdjust;
        }
        if self.text_mode {
            return ShortcutHelpContext::Text;
        }
        if self.export_crop_mode {
            return ShortcutHelpContext::Crop;
        }
        if self.sns_split.is_some() {
            return ShortcutHelpContext::SnsSplit;
        }
        if let Some(fs_idx) = self.fullscreen_idx
            && matches!(
                self.items.get(fs_idx),
                Some(GridItem::Video(_)) | Some(GridItem::Audio(_))
            )
        {
            // 音声 (映像なし動画) は動画スコープの Video* アクションを共有する。
            return ShortcutHelpContext::FsVideo;
        }
        if let Some(fs_idx) = self.fullscreen_idx
            && matches!(
                self.items.get(fs_idx),
                Some(GridItem::Image(_) | GridItem::ZipImage { .. } | GridItem::PdfPage { .. })
            )
            && !self.is_overlay_edit_mode_active()
        {
            return ShortcutHelpContext::FsImage;
        }
        ShortcutHelpContext::Grid
    }
}

fn video_help_includes_row(row: &CommandDisplayRow) -> bool {
    match row.spec.action {
        KeyAction::ToggleOtherMediaPlayback => true,
        KeyAction::ToggleDetachedViewerMode
        | KeyAction::FsToggleWindowMode
        | KeyAction::FsJumpFirst
        | KeyAction::FsJumpLast
        | KeyAction::FsCtrlNavPrev
        | KeyAction::FsCtrlNavNext
        | KeyAction::FsListOrderPrev
        | KeyAction::FsListOrderNext
        | KeyAction::FsSiblingPrev
        | KeyAction::FsSiblingNext => true,
        action if action.is_location_navigation_action() => !row.shortcut_labels.is_empty(),
        KeyAction::VideoCompareToggle
        | KeyAction::VideoCompareCycle
        | KeyAction::VideoCompareWipe
        | KeyAction::VideoCompareDiff => false,
        _ => matches!(row.spec.scope, CommandScope::Rating | CommandScope::FsVideo),
    }
}

fn draw_command_scope_rows(ui: &mut egui::Ui, scope: CommandScope, rows: &[CommandDisplayRow]) {
    if !rows
        .iter()
        .any(|row| row.spec.scope == scope && !row.shortcut_labels.is_empty())
    {
        return;
    }

    ui.add_space(6.0);
    ui.label(egui::RichText::new(scope.description()).strong());
    ui.add_space(2.0);
    egui::Grid::new(("context_shortcuts_scope", scope.ini_name()))
        .num_columns(2)
        .spacing([18.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            for row in rows
                .iter()
                .filter(|row| row.spec.scope == scope && !row.shortcut_labels.is_empty())
            {
                let shortcut = row.shortcut_labels.join(" / ");
                ui.monospace(shortcut);
                ui.label(row.spec.description());
                ui.end_row();
            }
        });
}

fn draw_fixed_rows(
    ui: &mut egui::Ui,
    app: &App,
    rows: &[FixedShortcutRow],
    screen: Option<crate::keymap::OperationScreenId>,
) {
    let keymap = &app.keymap;
    ui.add_space(10.0);
    ui.label(egui::RichText::new("固定キー").strong());
    ui.add_space(2.0);
    egui::Grid::new("context_shortcuts_fixed")
        .num_columns(2)
        .spacing([18.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            for row in rows {
                let keys = if row.keys == "?" {
                    keymap.context_shortcuts_help_label()
                } else {
                    row.keys.to_string()
                };
                let rows = screen
                    .map(|screen| app.fixed_help_row(screen, &keys, row.description))
                    .unwrap_or_else(|| vec![(keys, row.description.to_owned())]);
                for (keys, description) in rows {
                    ui.monospace(keys);
                    ui.label(description);
                    ui.end_row();
                }
            }
        });
}

fn draw_touch_rows(ui: &mut egui::Ui, rows: &[FixedShortcutRow]) {
    if rows.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.label(egui::RichText::new("タッチ操作").strong());
    ui.add_space(2.0);
    egui::Grid::new(("context_shortcuts_touch", rows.as_ptr() as usize))
        .num_columns(2)
        .spacing([18.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            for row in rows {
                ui.monospace(row.keys);
                ui.label(row.description);
                ui.end_row();
            }
        });
}

fn supplemental_action_shortcut_label(keymap: &crate::keymap::Keymap, action: KeyAction) -> String {
    let labels = keymap.chord_labels(action);
    if labels.is_empty() {
        "未設定".to_string()
    } else {
        labels.join(" / ")
    }
}

fn draw_supplemental_action_rows(
    ui: &mut egui::Ui,
    keymap: &crate::keymap::Keymap,
    rows: &[(KeyAction, &str)],
) {
    if rows.is_empty() {
        return;
    }
    ui.add_space(10.0);
    ui.label(egui::RichText::new("共通操作").strong());
    ui.add_space(2.0);
    egui::Grid::new(("context_shortcuts_supplemental", rows.as_ptr() as usize))
        .num_columns(2)
        .spacing([18.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            for (action, description) in rows {
                ui.monospace(supplemental_action_shortcut_label(keymap, *action));
                ui.label(*description);
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_media_shift_space_help_follows_yielding_defaults() {
        use super::*;
        for context in [
            ShortcutHelpContext::Grid,
            ShortcutHelpContext::FsImage,
            ShortcutHelpContext::FsVideo,
            ShortcutHelpContext::FsPageOverview,
        ] {
            let defaults = crate::keymap::Keymap::default();
            let rows =
                defaults.command_display_rows_for_active_scopes(context.active_scopes(), false);
            let row = rows
                .iter()
                .find(|r| r.spec.action == KeyAction::ToggleOtherMediaPlayback)
                .unwrap();
            assert!(context.includes_row(row));
            assert_eq!(row.shortcut_labels, vec!["Shift+Space"]);
            let yielded =
                crate::keymap::Keymap::from_ini_str("[Grid]\nGridToggleCheck = Shift+Space\n");
            assert!(
                !yielded
                    .command_display_rows_for_active_scopes(context.active_scopes(), false)
                    .iter()
                    .any(|r| r.spec.action == KeyAction::ToggleOtherMediaPlayback)
            );
        }
    }
    use super::{ShortcutHelpContext, supplemental_action_shortcut_label};
    use crate::keymap::{Chord, KeyAction, Keymap, KeymapSettings, ModKind};

    #[test]
    fn image_fixed_help_resolves_independent_settings_only_on_the_scroll_surface() {
        use crate::settings::{FullscreenUpDownKeyAction as Keys, FullscreenWheelAction as Wheel};
        for surface in [false, true] {
            for keys in [Keys::PageTurn, Keys::InPageScroll] {
                for wheel in [Wheel::PageTurn, Wheel::InPageScroll] {
                    let rows = super::fs_image_input_fixed_rows(surface, keys, wheel);
                    assert_eq!(
                        rows[3].description.starts_with("ページ内"),
                        surface && keys == Keys::InPageScroll
                    );
                    assert_eq!(
                        rows[4].description.starts_with("ページ内"),
                        surface && wheel == Wheel::InPageScroll
                    );
                    assert_eq!(rows[2].keys, super::FS_IMAGE_FIXED_SHORTCUT_ROWS[2].keys);
                }
            }
        }
    }

    #[test]
    fn image_help_shows_default_n_scroll_and_custom_cardinal_assignment() {
        let keymap = Keymap::from_ini_str("[FsImage]\nFsPageScrollRight = F24\n");
        let rows = keymap
            .command_display_rows_for_active_scopes(crate::keymap::FS_IMAGE_ACTIVE_SCOPES, false);
        for action in [
            KeyAction::FsPageNScrollNext,
            KeyAction::FsPageNScrollPrev,
            KeyAction::FsPageScrollRight,
        ] {
            assert!(
                rows.iter()
                    .any(|row| row.spec.action == action && !row.shortcut_labels.is_empty())
            );
        }
    }

    #[test]
    fn overview_help_uses_its_own_fixed_navigation_and_exact_executable_rows() {
        let context = ShortcutHelpContext::FsPageOverview;
        assert_eq!(context.title(), "本のページ一覧");
        assert!(
            context
                .fixed_rows()
                .iter()
                .any(|row| row.keys == "Esc" && row.description.contains("取消"))
        );
        assert!(context.touch_rows(false, false).is_empty());
        let actions = [
            KeyAction::FsPageOverviewToggle,
            KeyAction::FsPageOverviewConfirm,
            KeyAction::FsToggleWindowMode,
        ];
        let rows = Keymap::empty().command_display_rows_for_actions(&actions, true);
        assert_eq!(rows.len(), actions.len());
        assert!(rows.iter().all(|row| actions.contains(&row.spec.action)));
        assert!(
            rows.iter()
                .all(|row| !matches!(row.spec.action, KeyAction::FsClose | KeyAction::FsSlideshow))
        );
    }

    #[test]
    fn script_1040_last_book_help_appears_only_for_images_with_current_assignments() {
        let keymap =
            Keymap::from_ini_str("[FsImage]\nFsSiblingPrevLast = F16\nFsListOrderPrevLast = F17\n");
        let image_rows = keymap
            .command_display_rows_for_active_scopes(crate::keymap::FS_IMAGE_ACTIVE_SCOPES, false);
        for (action, label) in [
            (KeyAction::FsSiblingPrevLast, "F16"),
            (KeyAction::FsListOrderPrevLast, "F17"),
        ] {
            let row = image_rows
                .iter()
                .find(|row| row.spec.action == action)
                .unwrap();
            assert_eq!(row.shortcut_labels, vec![label.to_owned()]);
            assert!(!super::video_help_includes_row(row));
            for scopes in [
                crate::keymap::FS_VIDEO_ACTIVE_SCOPES,
                crate::keymap::FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
            ] {
                assert!(
                    !keymap
                        .command_display_rows_for_active_scopes(scopes, false)
                        .iter()
                        .any(|row| row.spec.action == action)
                );
            }
        }
    }

    #[test]
    fn video_help_includes_list_order_navigation_with_current_assignments() {
        let keymap =
            Keymap::from_ini_str("[FsCommon]\nFsListOrderPrev = F16\nFsListOrderNext = F17\n");
        let rows = keymap
            .command_display_rows_for_active_scopes(crate::keymap::FS_VIDEO_ACTIVE_SCOPES, false);
        for (action, label) in [
            (KeyAction::FsListOrderPrev, "F16"),
            (KeyAction::FsListOrderNext, "F17"),
        ] {
            let row = rows.iter().find(|row| row.spec.action == action).unwrap();
            assert!(super::video_help_includes_row(row));
            assert_eq!(row.shortcut_labels, vec![label.to_owned()]);
        }
    }

    #[test]
    fn original_preview_help_label_follows_assignment_and_disabled_state() {
        let action = KeyAction::FsOriginalPreviewHold;
        assert_eq!(
            supplemental_action_shortcut_label(&Keymap::empty(), action),
            "右Ctrl"
        );

        let mut settings = KeymapSettings::default();
        settings.set_override_chords(action, vec![Chord::modifier(ModKind::RightShift)]);
        assert_eq!(
            supplemental_action_shortcut_label(&Keymap::from_settings(&settings), action),
            "右Shift"
        );

        settings.disable_action(action);
        assert_eq!(
            supplemental_action_shortcut_label(&Keymap::from_settings(&settings), action),
            "未設定"
        );
    }

    #[test]
    fn local_adjust_delete_shape_help_follows_assignment_without_fixed_delete() {
        let context = ShortcutHelpContext::LocalAdjust;
        assert!(
            context
                .fixed_rows()
                .iter()
                .all(|row| { !row.keys.split(" / ").any(|key| key == "Delete") })
        );

        let action = KeyAction::LaDeleteShape;
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(action, vec![Chord::key(crate::keymap::KeyName::F24)]);
        for (keymap, expected_label) in [
            (Keymap::empty(), "Delete"),
            (Keymap::from_settings(&settings), "F24"),
        ] {
            let rows = keymap
                .command_display_rows_for_active_scopes(context.active_scopes(), false)
                .into_iter()
                .filter(|row| context.includes_row(row))
                .collect::<Vec<_>>();
            let delete_rows = rows
                .iter()
                .filter(|row| row.spec.action == action)
                .collect::<Vec<_>>();
            assert_eq!(delete_rows.len(), 1);
            assert_eq!(delete_rows[0].spec.scope, super::CommandScope::LocalAdjust);
            assert_eq!(
                delete_rows[0].shortcut_labels,
                vec![expected_label.to_owned()]
            );
            assert_eq!(
                rows.iter()
                    .flat_map(|row| &row.shortcut_labels)
                    .filter(|label| label.as_str() == "Delete")
                    .count(),
                usize::from(expected_label == "Delete")
            );
        }
    }

    #[test]
    fn touch_help_rows_resolve_still_image_page_sides_for_ltr_and_rtl() {
        let ltr_rows = ShortcutHelpContext::FsImage.touch_rows(false, false);
        assert_eq!(ltr_rows.len(), 4);
        assert!(ltr_rows.iter().any(|row| row.keys == "中央をタップ"));
        assert!(ltr_rows.iter().any(|row| {
            row.keys == "左をタップ" && row.description == "前のページへ移動する"
        }));
        assert!(ltr_rows.iter().any(|row| {
            row.keys == "右をタップ" && row.description == "次のページへ移動する"
        }));

        let rtl_rows = ShortcutHelpContext::FsImage.touch_rows(true, false);
        assert_eq!(rtl_rows.len(), 4);
        assert!(rtl_rows.iter().any(|row| {
            row.keys == "左をタップ" && row.description == "次のページへ移動する"
        }));
        assert!(rtl_rows.iter().any(|row| {
            row.keys == "右をタップ" && row.description == "前のページへ移動する"
        }));
    }

    #[test]
    fn touch_help_rows_cover_video_without_music() {
        assert!(
            ShortcutHelpContext::Grid
                .touch_rows(false, false)
                .is_empty()
        );
        let video_rows = ShortcutHelpContext::FsVideo.touch_rows(false, true);
        assert_eq!(video_rows.len(), 3);
        assert!(video_rows.iter().any(|row| row.keys == "中央をタップ"));
        assert!(video_rows.iter().any(|row| row.keys == "左をタップ"));
        assert!(video_rows.iter().any(|row| row.keys == "右をタップ"));
        assert!(
            ShortcutHelpContext::FsVideo
                .touch_rows(false, false)
                .is_empty()
        );
    }
}

#[cfg(all(test, windows))]
mod arrow_owner_1212_default_help_tests {
    use super::*;
    #[test]
    fn arrow_owner_1212_default_help_uses_pre_d1_arrow_text() {
        assert_eq!(
            (
                FS_IMAGE_FIXED_SHORTCUT_ROWS[2].keys,
                FS_IMAGE_FIXED_SHORTCUT_ROWS[2].description
            ),
            ("← / → / Shift+↑ / Shift+↓", "前または次の項目へ移動する")
        );
        assert_eq!(
            (
                FS_VIDEO_FIXED_SHORTCUT_ROWS[2].keys,
                FS_VIDEO_FIXED_SHORTCUT_ROWS[2].description
            ),
            (
                "← / →",
                "5秒戻る / 進む。タイルモード中はタイルカーソルを移動する"
            )
        );
        assert_eq!(
            (
                FS_PAGE_OVERVIEW_FIXED_SHORTCUT_ROWS[2].keys,
                FS_PAGE_OVERVIEW_FIXED_SHORTCUT_ROWS[2].description
            ),
            ("← / → / ↑ / ↓", "描画されたセルの方向にカーソルを移動する")
        );
        let rows = fs_image_input_fixed_rows(
            true,
            crate::settings::FullscreenUpDownKeyAction::InPageScroll,
            crate::settings::FullscreenWheelAction::PageTurn,
        );
        assert_eq!(
            rows[3].description,
            "ページ内を上下にスクロールする。端で止まり、ページは送らない"
        );
        let rows = fs_image_input_fixed_rows(
            false,
            crate::settings::FullscreenUpDownKeyAction::PageTurn,
            crate::settings::FullscreenWheelAction::PageTurn,
        );
        assert_eq!(
            rows[3].description,
            "前または次の項目へ移動する（連結読みでは連結方向にスクロール）"
        );
    }
    fn assert_default_heading(
        app: &App,
        ctx: &egui::Context,
        rows: &[FixedShortcutRow],
        screen: crate::keymap::OperationScreenId,
    ) {
        let output = crate::test_ui::run_1212_ui(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 800.),
                )),
                ..Default::default()
            },
            |ui| draw_fixed_rows(ui, app, rows, Some(screen)),
        );
        fn headings(shape: &egui::Shape, result: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        headings(shape, result);
                    }
                }
                egui::Shape::Text(text) if text.galley.job.text.starts_with("固定キー") => {
                    result.push(text.galley.job.text.clone())
                }
                _ => {}
            }
        }
        let mut labels = Vec::new();
        for shape in &output.shapes {
            headings(&shape.shape, &mut labels);
        }
        assert_eq!(labels, vec!["固定キー"]);
        output.drop_without_applying_deltas();
    }
    #[test]
    fn arrow_owner_1212_default_image_and_egui_video_fixed_rows_stay_grouped() {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(
            &ctx,
            KeyAction::HelpShowContextShortcuts,
        );
        app.keymap = crate::keymap::Keymap::default();
        assert_default_heading(
            &app,
            &ctx,
            &fs_image_input_fixed_rows(
                false,
                crate::settings::FullscreenUpDownKeyAction::PageTurn,
                crate::settings::FullscreenWheelAction::PageTurn,
            ),
            crate::keymap::OperationScreenId::Image,
        );
        for row in fs_image_input_fixed_rows(
            false,
            crate::settings::FullscreenUpDownKeyAction::PageTurn,
            crate::settings::FullscreenWheelAction::PageTurn,
        ) {
            assert_eq!(
                app.fixed_help_row(
                    crate::keymap::OperationScreenId::Image,
                    row.keys,
                    row.description
                ),
                vec![(row.keys.to_owned(), row.description.to_owned())]
            );
        }
        let path = app.tmp.path().join("default-help.mp4");
        app.items[1] = GridItem::Video(path.clone());
        app.rebuild_page_identities_for_test();
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        drop(player.take_native_output());
        app.fs_cache.insert(
            1,
            crate::fs_animation::FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        assert_eq!(
            app.arrow_route(1),
            crate::ui_fullscreen::arrow_owner::ArrowRoute::EguiVideo
        );
        for row in FS_VIDEO_FIXED_SHORTCUT_ROWS {
            assert_eq!(
                app.fixed_help_row(
                    crate::keymap::OperationScreenId::Video,
                    row.keys,
                    row.description
                ),
                vec![(row.keys.to_owned(), row.description.to_owned())]
            );
        }
        assert_default_heading(
            &app,
            &ctx,
            FS_VIDEO_FIXED_SHORTCUT_ROWS,
            crate::keymap::OperationScreenId::Video,
        );
    }
    #[test]
    fn arrow_owner_1212_help_uses_actual_image_state() {
        let ctx = egui::Context::default();
        let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(
            &ctx,
            KeyAction::HelpShowContextShortcuts,
        );
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nVideoPlayPause = Right\n[FsImage]\nFsContinuousScrollForward = Down\n",
        );
        assert_eq!(
            app.fixed_help_row(
                crate::keymap::OperationScreenId::Image,
                "\u{2190} / \u{2192}",
                "fixed"
            ),
            vec![("\u{2190} / \u{2192}".to_owned(), "fixed".to_owned())]
        );
        assert_eq!(
            app.fixed_help_row(
                crate::keymap::OperationScreenId::Image,
                "\u{2191} / \u{2193}",
                "fixed"
            ),
            vec![("\u{2191} / \u{2193}".to_owned(), "fixed".to_owned())]
        );
    }
    #[test]
    fn arrow_owner_1212_actual_help_rows_keep_overview_and_seek_assignments() {
        let _serial = crate::key_input::lock_test_input();
        for action in [
            KeyAction::FsPageOverviewToggle,
            KeyAction::FsSeekStripToggle,
        ] {
            let ctx = egui::Context::default();
            let mut app = crate::ui_fullscreen::assigned_image_action_tests::ready(&ctx, action);
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[{}]\n{} = Right\n",
                action.context().ini_name(),
                action.ini_name()
            ));
            app.show_context_shortcuts_help = true;
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 800.),
                    )),
                    ..Default::default()
                },
                |ctx| app.show_context_shortcuts_dialog(ctx),
            )
            .drop_without_applying_deltas();
            assert!(app.show_context_shortcuts_help && app.any_dialog_open());
            let row = &FS_IMAGE_FIXED_SHORTCUT_ROWS[2];
            let rows = app.fixed_help_row(
                crate::keymap::OperationScreenId::Image,
                row.keys,
                row.description,
            );
            assert!(
                rows.contains(&("\u{2192}".into(), action.description().into())),
                "{action:?}: {rows:?}"
            );
            assert!(
                rows.iter()
                    .all(|(keys, description)| !keys.contains('\u{2192}')
                        || description != row.description)
            );
            crate::key_input::clear_test_frame();
        }
    }
}
