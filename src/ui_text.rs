//! テキスト注釈 (comic) のフルスクリーン編集モード。
//!
//! 消しゴム ([`crate::ui_erase`]) / 隠蔽 ([`crate::ui_conceal`]) と同系列の「4 つ目の
//! 編集モード」。Ctrl+T で入退場する (D2、モード名「テキスト」)。注釈ロジック自体は
//! egui 非依存の `comic-core` に置き、本モジュールは mIV 側の UI / 入力 / 永続化配線
//! だけを担う。
//!
//! ## スコープ (Inc 3b/3c/3d + 基本 Inc 4 編集)
//!
//! - 入退場 (`enter_text_mode` / `reset_text_mode`): 見開き → Single ピボット、
//!   `comic_docs` (page_path_key 別の作業セット) のロード、退場時に comic.db + サイドカー
//!   へ保存。
//! - 座標逆写像 (`text_img_view` / `TextImgView`): 回転 (rotation_db 90°単位 + フリー回転) と
//!   zoom/pan を逆変換して、画面座標 ↔ canonical ソース画素座標を相互変換する (D8)。
//! - 選択 / ドラッグ移動 (`handle_text_canvas_input`): クリックでオブジェクト選択
//!   (当たり判定 = comic-core ジオメトリ `object_bounds`)、ドラッグで pivot を移動。
//! - パネル (`draw_text_panel`): オブジェクト追加 / 一覧 (選択・複製・削除・前後) /
//!   選択中オブジェクトの種別別インライン編集 (テキスト内容・サイズ・色・向き・袋文字・
//!   吹き出し形状・塗り・ウィンドウ枠 等)。IME 安全なテキスト入力。
//! - Undo/Redo (`do_comic_undo` / `do_comic_redo` / `commit_comic_undo_on_settle`、Inc 6):
//!   テキストモード中だけ効く Ctrl+Z / Ctrl+Y (Ctrl+Shift+Z) のエディタ専用
//!   スナップショットスタック (D7)。`meta_undo` (レーティング/タグ) とは別スタックで、
//!   `handle_text_keys` が先に key を consume するので干渉しない。編集が settle したら
//!   ベースラインとの差を 1 エントリに coalesce する (ラボ移植)。
//!
//! 変形ハンドル (四隅スケール / 回転ノブ / しっぽ) と Undo/Redo は Inc 6、スタンプ
//! ピッカー (絵文字アセット) は Inc 4c、プリセット / 追加ダイアログは Inc 5。

use crate::app::{App, TextDrag, TextDragKind, TextMarquee, TextSmartGuides};
use crate::comic_presets::{ShapeStylePreset, TextStylePreset, WindowStylePreset};
use crate::displayed_image_transform::DisplayedImageTransform;
use crate::keymap::{KeyAction, ModKind, modifier_held_via_os};
use crate::ui_erase::EditActionBodyOutcome;
use crate::ui_fullscreen::FsKeyAction;
use comic_core::{
    AnnotationKind, AnnotationObject, BubbleObject, BubbleShape, DecoKind, DecoPlacement,
    DecorationLayer, FillBlend, FillMode, FontSet, FrameStyle, IndicatorKind, InlineDir,
    MarkupRule, MessageWindowObject, NamePlateMode, Orientation, PortraitSide, Rgba, ShadowStyle,
    SizeMode, StampObject, StrokeStyle, Tail, TailKind, TextAlign, TextBackgroundStyle, TextBlock,
    TextEchoStyle, TextGlowStyle, TextShadowStyle, VAnchor, WindowPosition,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
enum TextCanvasPointerInput {
    Press(egui::Pos2),
    Held(Option<egui::Pos2>),
    Release(Option<egui::Pos2>),
    Hover(Option<egui::Pos2>),
}

/// パネル幅 (編集コントロールが入るので conceal より少し広い)。
// 0.37 の塗り色 + 不透明度の行は 268.21875pt。整数 pt の本文予算を
// 269pt に切り上げ、描画のはみ出しを許容誤差で隠さない。
const PANEL_W: f32 = 269.0;
/// ラベル・色ボタンと横並びにする Slider の幅。Area の auto-size が PANEL_W を
/// 超えて詳細パネル幅を変えないよう、横並び行だけ既定値より狭くする。
const DETAIL_ROW_SLIDER_W: f32 = 70.0;
const PANEL_MARGIN_X: f32 = 16.0;
const PANEL_MARGIN_Y: f32 = 60.0;
/// ハンドル (回転ノブ / 四隅 / しっぽ) の当たり判定半径 (画面 px)。ラボと同値。
const HANDLE_R: f32 = 7.0;
/// エディタ専用 Undo/Redo (Inc 6) の最大スタック深さ。ラボ (`UNDO_CAP`) と同値。
/// 超過時は最古エントリから捨てる。
const COMIC_UNDO_CAP: usize = 100;

/// Annotation colors are stored and rendered as ordinary RGBA. Additive alpha has no matching
/// compositing path here, so exposing egui's additive sentinel would only collapse `Color32`
/// alpha to zero and make the color appear impossible to restore.
fn annotation_color_edit_button(ui: &mut egui::Ui, color: &mut egui::Color32) -> egui::Response {
    egui::color_picker::color_edit_button_srgba(ui, color, egui::color_picker::Alpha::OnlyBlend)
}

fn text_floating_ui_blocks_canvas_input(
    ctx: &egui::Context,
    pointer_pos: Option<egui::Pos2>,
) -> bool {
    pointer_pos
        .and_then(|pos| ctx.layer_id_at(pos))
        .is_some_and(|layer| matches!(layer.order, egui::Order::Middle | egui::Order::Foreground))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TextAlignReference {
    #[default]
    Selection,
    Image,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TextDistributeMode {
    #[default]
    Centers,
    Gaps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextAlignOp {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextDistributeAxis {
    Horizontal,
    Vertical,
}

const ANNOTATION_DEFAULT_COLOR: Rgba = Rgba::new(242, 60, 60, 255);
pub(crate) const ANNOTATION_MARKER_DEFAULT_COLOR: Rgba = Rgba::new(255, 235, 59, 255);
const ANNOTATION_PALETTE: [(&str, Rgba); 6] = [
    ("赤", ANNOTATION_DEFAULT_COLOR),
    ("橙", Rgba::new(255, 149, 0, 255)),
    ("黄", Rgba::new(255, 235, 59, 255)),
    ("緑", Rgba::new(52, 199, 89, 255)),
    ("青", Rgba::new(0, 122, 255, 255)),
    ("ピンク", Rgba::new(255, 45, 85, 255)),
];

/// 「注釈追加」ダイアログのプリセット。後続 Stage の項目は `ALL` と builder へ追加する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnnotationPreset {
    Rect,
    RoundRect,
    Ellipse,
    Arrow,
    Marker,
    Underline,
    StepBadge,
    CursorArrowWhite,
    CursorArrowBlack,
    CursorHand,
    CursorIBeam,
    ClickRing,
}

impl Default for AnnotationPreset {
    fn default() -> Self {
        Self::Rect
    }
}

impl AnnotationPreset {
    const ALL: [Self; 7] = [
        Self::Rect,
        Self::RoundRect,
        Self::Ellipse,
        Self::Arrow,
        Self::Marker,
        Self::Underline,
        Self::StepBadge,
    ];

    const CURSORS: [Self; 5] = [
        Self::CursorArrowWhite,
        Self::CursorArrowBlack,
        Self::CursorHand,
        Self::CursorIBeam,
        Self::ClickRing,
    ];

    fn is_marker(self) -> bool {
        matches!(self, Self::Marker | Self::Underline)
    }

    fn cursor_key(self) -> Option<&'static str> {
        match self {
            Self::CursorArrowWhite => Some("miv:cursor-arrow-white"),
            Self::CursorArrowBlack => Some("miv:cursor-arrow-black"),
            Self::CursorHand => Some("miv:cursor-hand"),
            Self::CursorIBeam => Some("miv:cursor-ibeam"),
            Self::ClickRing => Some("miv:click-ring"),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rect => "枠 (長方形)",
            Self::RoundRect => "枠 (角丸)",
            Self::Ellipse => "枠 (楕円)",
            Self::Arrow => "矢印",
            Self::Marker => "蛍光マーカー",
            Self::Underline => "蛍光下線",
            Self::StepBadge => "番号バッジ",
            Self::CursorArrowWhite => "白矢印カーソル",
            Self::CursorArrowBlack => "黒矢印カーソル",
            Self::CursorHand => "指差しカーソル",
            Self::CursorIBeam => "I ビーム",
            Self::ClickRing => "クリックリング",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Rect => "miv:annot-rect",
            Self::RoundRect => "miv:annot-rect-round",
            Self::Ellipse => "miv:annot-ellipse",
            Self::Arrow => "miv:annot-arrow",
            Self::Marker => "miv:annot-marker",
            Self::Underline => "miv:annot-underline",
            Self::StepBadge => "miv:step-badge",
            Self::CursorArrowWhite
            | Self::CursorArrowBlack
            | Self::CursorHand
            | Self::CursorIBeam
            | Self::ClickRing => self.cursor_key().expect("cursor preset has a key"),
        }
    }
}

/// 注釈枠の線太さプリセット。実 px は画像長辺から追加時に計算する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnnotationStrokePreset {
    Thin,
    Standard,
    Thick,
    ExtraThick,
}

impl Default for AnnotationStrokePreset {
    fn default() -> Self {
        Self::Standard
    }
}

impl AnnotationStrokePreset {
    const ALL: [Self; 4] = [Self::Thin, Self::Standard, Self::Thick, Self::ExtraThick];

    fn label(self) -> &'static str {
        match self {
            Self::Thin => "細",
            Self::Standard => "標準",
            Self::Thick => "太",
            Self::ExtraThick => "極太",
        }
    }

    fn width_px(self, image_long: f32) -> f32 {
        let standard = (image_long * 0.0025).clamp(3.0, 12.0);
        standard
            * match self {
                Self::Thin => 0.6,
                Self::Standard => 1.0,
                Self::Thick => 1.8,
                Self::ExtraThick => 3.0,
            }
    }
}

fn build_annotation_bubble(
    preset: AnnotationPreset,
    color: Rgba,
    stroke_width: f32,
    image_size: (f32, f32),
    badge_number: u64,
    font_key: &str,
) -> BubbleObject {
    let (sw, sh) = image_size;
    if preset == AnnotationPreset::StepBadge {
        let radius = sw.max(sh) * 0.02;
        return BubbleObject {
            shape: BubbleShape::Ellipse {
                rx: radius,
                ry: radius,
                circle: true,
            },
            fill: Some(color),
            fill_opacity: 1.0,
            blend: FillBlend::Normal,
            outline: StrokeStyle {
                color: Rgba::WHITE,
                width_px: stroke_width,
            },
            tail: None,
            padding_px: 0.0,
            decorations: Vec::new(),
            text: TextBlock {
                text: badge_number.to_string(),
                font_key: font_key.to_string(),
                size_px: radius * 1.2,
                color: Rgba::WHITE,
                align: TextAlign::Center,
                v_center_ink: true,
                bold: true,
                ..TextBlock::default()
            },
            auto_size: false,
            merge_with_below: false,
            shape_preset_link: Some(preset.tag().to_string()),
        };
    }

    let frame_half_w = sw * 0.12;
    let frame_half_h = sh * 0.07;
    let frame_outline = StrokeStyle {
        color,
        width_px: stroke_width,
    };
    let (shape, fill, outline) = match preset {
        AnnotationPreset::Rect => (
            BubbleShape::RoundRect {
                half_w: frame_half_w,
                half_h: frame_half_h,
                corner_px: 0.0,
            },
            None,
            frame_outline,
        ),
        AnnotationPreset::RoundRect => (
            BubbleShape::RoundRect {
                half_w: frame_half_w,
                half_h: frame_half_h,
                corner_px: stroke_width * 2.0,
            },
            None,
            frame_outline,
        ),
        AnnotationPreset::Ellipse => (
            BubbleShape::Ellipse {
                rx: frame_half_w,
                ry: frame_half_h,
                circle: false,
            },
            None,
            frame_outline,
        ),
        AnnotationPreset::Arrow => (
            BubbleShape::Arrow {
                half_w: sw.max(sh) * 0.09,
                half_h: stroke_width * 3.0,
                dir_rad: 0.0,
                head_len_px: Some(stroke_width * 6.0),
                shaft_half_px: Some(stroke_width / 2.0),
            },
            Some(color),
            StrokeStyle {
                color,
                width_px: 0.0,
            },
        ),
        AnnotationPreset::Marker | AnnotationPreset::Underline => (
            BubbleShape::RoundRect {
                half_w: sw * 0.12,
                half_h: if preset == AnnotationPreset::Marker {
                    sh * 0.02
                } else {
                    stroke_width * 0.75
                },
                corner_px: stroke_width,
            },
            Some(color),
            StrokeStyle {
                color,
                width_px: 0.0,
            },
        ),
        AnnotationPreset::StepBadge => unreachable!(),
        AnnotationPreset::CursorArrowWhite
        | AnnotationPreset::CursorArrowBlack
        | AnnotationPreset::CursorHand
        | AnnotationPreset::CursorIBeam
        | AnnotationPreset::ClickRing => unreachable!("cursor presets build StampObject"),
    };
    BubbleObject {
        shape,
        fill,
        fill_opacity: if preset.is_marker() { 0.55 } else { 1.0 },
        blend: if preset.is_marker() {
            FillBlend::Multiply
        } else {
            FillBlend::Normal
        },
        outline,
        tail: None,
        padding_px: 0.0,
        decorations: Vec::new(),
        text: TextBlock {
            font_key: font_key.to_string(),
            align: TextAlign::Center,
            v_center_ink: matches!(
                preset,
                AnnotationPreset::Rect | AnnotationPreset::RoundRect | AnnotationPreset::Ellipse
            ),
            ..TextBlock::default()
        },
        auto_size: false,
        merge_with_below: false,
        shape_preset_link: Some(preset.tag().to_string()),
    }
}

fn build_annotation_cursor_stamp(
    preset: AnnotationPreset,
    image_size: (f32, f32),
) -> Option<StampObject> {
    let key = preset.cursor_key()?;
    let half = image_size.0.max(image_size.1) * 0.04;
    Some(StampObject {
        source: comic_core::StampSource::Emoji(key.to_string()),
        half_w: half,
        half_h: half,
        opacity: 1.0,
        ..StampObject::default()
    })
}

/// 右詳細パネルのカテゴリタブ。補正レイヤーの section-accent と同じく、各カテゴリに
/// アクセント色を割り当て、タブボタン + コンテンツ左端の色帯で「カラーの縦線での分類」を
/// 与える (ラボの `PropTab` 相当)。種別ごとに有効タブが異なる: テキスト=セリフのみ、
/// 吹き出し=セリフ/本体/しっぽ/飾り、ウィンドウ=セリフ/枠(本体)/部品。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextPropTab {
    /// セリフ (本文テキスト): 青。
    Serifu,
    /// 本体 (吹き出し形状・塗り / ウィンドウ枠): 緑。
    Body,
    /// しっぽ (吹き出しのしっぽ): 橙。
    Tail,
    /// 部品 (ウィンドウの名前プレート / 立ち絵枠 / 続き指標): 紫。
    Parts,
    /// 飾り (吹き出しの装飾レイヤー = きらきら / 花 / 泡): 桃。
    Deco,
}

impl TextPropTab {
    /// カテゴリのアクセント色 (タブボタンと左色帯で共有)。
    fn color(self) -> egui::Color32 {
        match self {
            TextPropTab::Serifu => egui::Color32::from_rgb(90, 170, 255), // 青
            TextPropTab::Body => egui::Color32::from_rgb(95, 208, 140),   // 緑
            TextPropTab::Tail => egui::Color32::from_rgb(255, 160, 60),   // 橙
            TextPropTab::Parts => egui::Color32::from_rgb(170, 140, 240), // 紫
            TextPropTab::Deco => egui::Color32::from_rgb(240, 130, 195),  // 桃
        }
    }

    fn label(self) -> &'static str {
        match self {
            TextPropTab::Serifu => "セリフ",
            TextPropTab::Body => "本体",
            TextPropTab::Tail => "しっぽ",
            TextPropTab::Parts => "部品",
            TextPropTab::Deco => "飾り",
        }
    }
}

/// 選択変更時だけ右詳細パネルの既定タブを選ぶ。
///
/// 本文が空の Bubble は形状編集が主目的なので「本体」、それ以外は従来どおり「セリフ」。
/// 選択解除時は現在タブを保ちつつ追跡側だけ `None` へ進めるため、ここでは上書きしない。
fn text_prop_tab_after_selection_change(
    previous_selection: Option<u64>,
    selection: Option<u64>,
    current_tab: TextPropTab,
    objects: &[AnnotationObject],
) -> TextPropTab {
    if selection == previous_selection {
        return current_tab;
    }
    let Some(id) = selection else {
        return current_tab;
    };
    match objects.iter().find(|object| object.id == id) {
        Some(AnnotationObject {
            kind: AnnotationKind::Bubble(bubble),
            ..
        }) if bubble.text.text.trim().is_empty() => TextPropTab::Body,
        _ => TextPropTab::Serifu,
    }
}

/// コンテンツを左端に細いアクセント色の縦帯付きフレームで囲む (補正レイヤーの
/// `draw_panel_section` / ラボの `draw_section_bar` と同流儀)。詳細タブを
/// カテゴリ色で分類するために使う。
fn draw_section_bar<R>(
    ui: &mut egui::Ui,
    color: egui::Color32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let response = egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 10,
            right: 2,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| add_contents(ui));
    let rect = response.response.rect;
    let line_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.top() + 4.0),
        egui::pos2(rect.left() + 3.0, rect.bottom() - 4.0),
    );
    ui.painter().rect_filled(line_rect, 1.5, color);
    ui.add_space(2.0);
    response.inner
}

/// 常時カテゴリ色を帯びる詳細タブボタン。選択 = フル彩度 + 黒文字 + 白枠、
/// 非選択 = 減光、無効 = さらに減光 + 非操作。クリックで true (無効時は常に false)。
fn prop_tab_button(
    ui: &mut egui::Ui,
    tab: TextPropTab,
    selected: bool,
    enabled: bool,
    label: &str,
) -> bool {
    let base = tab.color();
    let fill = if !enabled {
        base.gamma_multiply(0.12)
    } else if selected {
        base
    } else {
        base.gamma_multiply(0.40)
    };
    let text_col = if !enabled {
        egui::Color32::from_gray(110)
    } else if selected {
        egui::Color32::BLACK
    } else {
        egui::Color32::from_gray(235)
    };
    let mut btn = egui::Button::new(egui::RichText::new(label).color(text_col)).fill(fill);
    if selected && enabled {
        btn = btn.stroke(egui::Stroke::new(1.5, egui::Color32::WHITE));
    }
    ui.add_enabled(enabled, btn).clicked()
}

/// 選択枠の色 (環境依存グリフを使わない純描画)。
fn sel_color() -> egui::Color32 {
    egui::Color32::from_rgb(80, 180, 255)
}

// ── 座標変換 (回転 D8 対応) ──────────────────────────────────────────────

/// 表示中の画像レイアウト + 回転情報。画面座標 ↔ canonical ソース画素座標を相互変換する。
///
/// 表示テクスチャ (comic composite) は AI アップスケール後の解像度になりうるが、その
/// アスペクト比はソースと同じなので、**ソース寸法 `(sw, sh)` で fit を計算しても
/// 画面上の画像矩形 `img_rect` は一致する** (アップスケール係数は相殺される)。よって
/// 本 view はソース寸法だけで完結し、得られる画素は常に canonical ソース px になる。
pub(crate) struct TextImgView {
    transform: DisplayedImageTransform,
    #[cfg(test)]
    img_rect: egui::Rect,
    sw: f32,
    sh: f32,
    /// 画像 px → 画面 px の一様スケール (= fit * zoom)。回転ノブを画面上 28px 上に
    /// 置くための画像空間オフセット (`28 / scale`) 計算に使う。
    scale: f32,
}

impl TextImgView {
    /// 画面座標 → canonical ソース画素座標。
    pub(crate) fn screen_to_image(&self, p: egui::Pos2) -> (f32, f32) {
        let source = self.transform.screen_to_source_normalized(p);
        (source.x * self.sw, source.y * self.sh)
    }

    /// canonical ソース画素座標 → 画面座標。
    pub(crate) fn image_to_screen(&self, px: f32, py: f32) -> egui::Pos2 {
        self.transform
            .source_normalized_to_screen(egui::pos2(px / self.sw.max(1e-3), py / self.sh.max(1e-3)))
    }
}

// ── 当たり判定 (comic-core ジオメトリと一致) ──────────────────────────────

/// `p` を `pivot` まわりに `theta` (rad, 画像空間 CW) 回転する。
fn rotate_about(p: (f32, f32), pivot: (f32, f32), theta: f32) -> (f32, f32) {
    let (s, c) = theta.sin_cos();
    let rx = p.0 - pivot.0;
    let ry = p.1 - pivot.1;
    (pivot.0 + rx * c - ry * s, pivot.1 + rx * s + ry * c)
}

/// オブジェクトの canonical 空間 AABB (回転を内包した軸並行境界箱)。
/// ラボ `object_bounds` と同じ計算 (= 当たり判定が見た目と一致)。`fonts` が無ければ
/// pivot 周りの控えめな箱でフォールバックする。
fn object_bounds(o: &AnnotationObject, fonts: Option<&FontSet>) -> egui::Rect {
    object_bounds_impl(o, fonts, true, true)
}

/// 整列・均等配置用の本体境界。しっぽ、線幅、影などの効果・装飾を含めない。
fn object_alignment_bounds(o: &AnnotationObject, fonts: Option<&FontSet>) -> egui::Rect {
    object_bounds_impl(o, fonts, false, false)
}

fn object_bounds_impl(
    o: &AnnotationObject,
    fonts: Option<&FontSet>,
    include_tail: bool,
    include_effects: bool,
) -> egui::Rect {
    use comic_core::{bubble_geometry, effective_bubble_shape, effective_window_half_extents};
    let pivot = o.pivot;
    let rot = o.rotation_rad;
    let mut min = (f32::INFINITY, f32::INFINITY);
    let mut max = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut acc = |x: f32, y: f32| {
        min.0 = min.0.min(x);
        min.1 = min.1.min(y);
        max.0 = max.0.max(x);
        max.1 = max.1.max(y);
    };
    match &o.kind {
        AnnotationKind::Bubble(b) => {
            if let Some(fonts) = fonts {
                let eff = effective_bubble_shape(b, fonts);
                let tail = include_tail
                    .then_some(b.tail.as_ref())
                    .flatten()
                    .filter(|_| comic_core::shape_renders_tail(&eff));
                let geo = bubble_geometry(&eff, pivot, tail);
                for &(x, y) in &geo.outline {
                    let (px, py) = rotate_about((x, y), pivot, rot);
                    acc(px, py);
                }
                for &(cx, cy, r) in &geo.thought {
                    let (rcx, rcy) = rotate_about((cx, cy), pivot, rot);
                    acc(rcx - r, rcy - r);
                    acc(rcx + r, rcy + r);
                }
                if let Some(t) = tail {
                    // Use the drawn tip (kept outside the auto-sized outline), not
                    // the raw stored tip, so the AABB matches the visible spike.
                    let drawn_tip = comic_core::resolve_tail_tip(&eff, pivot, t);
                    let (px, py) = rotate_about(drawn_tip, pivot, rot);
                    acc(px, py);
                }
                let m = if include_effects {
                    b.outline.width_px.max(0.0) * 0.5 + 2.0
                } else {
                    0.0
                };
                if min.0 <= max.0 {
                    return egui::Rect::from_min_max(
                        egui::pos2(min.0 - m, min.1 - m),
                        egui::pos2(max.0 + m, max.1 + m),
                    );
                }
            }
            egui::Rect::from_center_size(egui::pos2(pivot.0, pivot.1), egui::vec2(80.0, 60.0))
        }
        AnnotationKind::Text(t) => {
            let (bw, bh) = fonts
                .and_then(|f| f.get(&t.font_key))
                .map(|font| {
                    let l = comic_core::layout_text(t, font);
                    (l.bounds.0.max(8.0), l.bounds.1.max(8.0))
                })
                .unwrap_or((100.0, 40.0));
            // テキストは pivot = 左上 (ラボ準拠)。回転は中心まわりで包む。
            let cx = pivot.0 + bw * 0.5;
            let cy = pivot.1 + bh * 0.5;
            for &(lx, ly) in &[
                (pivot.0, pivot.1),
                (pivot.0 + bw, pivot.1),
                (pivot.0 + bw, pivot.1 + bh),
                (pivot.0, pivot.1 + bh),
            ] {
                let (px, py) = rotate_about((lx, ly), (cx, cy), rot);
                acc(px, py);
            }
            egui::Rect::from_min_max(egui::pos2(min.0, min.1), egui::pos2(max.0, max.1))
        }
        AnnotationKind::MessageWindow(w) => {
            let (hw, hh) = fonts
                .map(|f| effective_window_half_extents(w, f))
                .unwrap_or((w.half_w, w.half_h));
            for &(lx, ly) in &[(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)] {
                let (px, py) = rotate_about((pivot.0 + lx, pivot.1 + ly), pivot, rot);
                acc(px, py);
            }
            let m = if include_effects {
                w.outline.width_px.max(0.0) * 0.5 + 2.0
            } else {
                0.0
            };
            egui::Rect::from_min_max(
                egui::pos2(min.0 - m, min.1 - m),
                egui::pos2(max.0 + m, max.1 + m),
            )
        }
        AnnotationKind::Stamp(s) => {
            let (hw, hh) = (s.half_w, s.half_h);
            for &(lx, ly) in &[(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)] {
                let (px, py) = rotate_about((pivot.0 + lx, pivot.1 + ly), pivot, rot);
                acc(px, py);
            }
            let m = if include_effects {
                s.outline.map(|o| o.width_px).unwrap_or(0.0).max(0.0) + 2.0
            } else {
                0.0
            };
            egui::Rect::from_min_max(
                egui::pos2(min.0 - m, min.1 - m),
                egui::pos2(max.0 + m, max.1 + m),
            )
        }
    }
}

/// 点 `(x,y)` が多角形 `poly` の内側か (ray-casting、even-odd)。頂点 3 未満は false。
fn point_in_polygon(p: (f32, f32), poly: &[(f32, f32)]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let (x, y) = p;
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        // 走査線 y と辺 (i,j) が交差し、交点が点より右にあれば反転。
        // (yi>y)!=(yj>y) の時点で yj!=yi が保証されるので除算は安全。
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn point_in_or_on_polygon(p: (f32, f32), poly: &[(f32, f32)]) -> bool {
    if point_in_polygon(p, poly) {
        return true;
    }
    poly.iter()
        .zip(poly.iter().cycle().skip(1))
        .take(poly.len())
        .any(|(&(ax, ay), &(bx, by))| {
            let ab = (bx - ax, by - ay);
            let ap = (p.0 - ax, p.1 - ay);
            let len_sq = ab.0 * ab.0 + ab.1 * ab.1;
            if len_sq <= f32::EPSILON {
                return ap.0 * ap.0 + ap.1 * ap.1 <= 1e-6;
            }
            let t = ((ap.0 * ab.0 + ap.1 * ab.1) / len_sq).clamp(0.0, 1.0);
            let dx = p.0 - (ax + ab.0 * t);
            let dy = p.1 - (ay + ab.1 * t);
            dx * dx + dy * dy <= 1e-4
        })
}

/// 点 `p`(canonical img px) がオブジェクト `o` の **実体**(実際に描画される不透明部分) 上にあるか。
/// AABB ではなく実形状/アルファで判定するので、透過部分や非矩形の隙間は素通りする。
/// - 吹き出し: 本体ポリゴン / 思考円 / しっぽ三角形のいずれか内側
/// - メッセージウィンドウ: 回転を戻した半幅半高の矩形内 (角丸は無視 = 実害なし)
/// - スタンプ: 画像 PNG のアルファ > 16
/// - テキスト: 回転を戻したテキスト矩形内 (字間の透明は無視 = 近似。テキストは巨大遮蔽になりにくい)
///
/// フォント未ロード / スタンプ画像未解決などジオメトリを取れない時は AABB 内なら true (退行防止)。
fn object_contains_point(
    o: &AnnotationObject,
    fonts: Option<&FontSet>,
    stamps: &comic_core::StampImages,
    p: (f32, f32),
) -> bool {
    use comic_core::{
        bubble_geometry, effective_bubble_shape, effective_window_half_extents, resolve_tail_base,
        resolve_tail_tip, shape_renders_tail, tessellate_tail,
    };
    // 安価な AABB で早期棄却。フォント無しはここで AABB 許容して終わる。
    if !object_bounds(o, fonts).contains(egui::pos2(p.0, p.1)) {
        return false;
    }
    match &o.kind {
        AnnotationKind::Bubble(b) => {
            let Some(fonts) = fonts else {
                return true;
            };
            // クリック点を pivot 周りに逆回転して、非回転空間のジオメトリと比較する。
            let lp = rotate_about(p, o.pivot, -o.rotation_rad);
            let eff = effective_bubble_shape(b, fonts);
            let tail = b.tail.as_ref().filter(|_| shape_renders_tail(&eff));
            let geo = bubble_geometry(&eff, o.pivot, tail);
            if geo.outline.is_empty() {
                // 「なし」(TextOnly) 等は本体ポリゴンが無い → AABB 内なら許容。
                return true;
            }
            if point_in_polygon(lp, &geo.outline) {
                return true;
            }
            for &(cx, cy, r) in &geo.thought {
                let (dx, dy) = (lp.0 - cx, lp.1 - cy);
                if dx * dx + dy * dy <= r * r {
                    return true;
                }
            }
            if let Some(t) = tail {
                let base = resolve_tail_base(&eff, o.pivot, t);
                let tip = resolve_tail_tip(&eff, o.pivot, t);
                let tri = tessellate_tail(base, tip, t.width_px.max(1.0));
                if point_in_polygon(lp, &tri) {
                    return true;
                }
            }
            false
        }
        AnnotationKind::MessageWindow(w) => {
            let Some(fonts) = fonts else {
                return true;
            };
            let lp = rotate_about(p, o.pivot, -o.rotation_rad);
            let (hw, hh) = effective_window_half_extents(w, fonts);
            let m = w.outline.width_px.max(0.0) * 0.5;
            (lp.0 - o.pivot.0).abs() <= hw + m && (lp.1 - o.pivot.1).abs() <= hh + m
        }
        AnnotationKind::Stamp(s) => {
            if s.half_w <= 0.0 || s.half_h <= 0.0 {
                return true;
            }
            let Some(img) = stamps.get(&o.id) else {
                return true; // 画像未解決 → AABB 許容
            };
            if img.w == 0 || img.h == 0 {
                return true;
            }
            let lp = rotate_about(p, o.pivot, -o.rotation_rad);
            // スタンプ画像は half_w/half_h のボックスへ引き伸ばし配置 (draw_stamp と同じ)。
            let u = (lp.0 - (o.pivot.0 - s.half_w)) / (2.0 * s.half_w);
            let v = (lp.1 - (o.pivot.1 - s.half_h)) / (2.0 * s.half_h);
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                return false;
            }
            let su = if s.flip_h { 1.0 - u } else { u };
            let sv = if s.flip_v { 1.0 - v } else { v };
            let px = ((su * img.w as f32).floor() as i32).clamp(0, img.w as i32 - 1) as usize;
            let py = ((sv * img.h as f32).floor() as i32).clamp(0, img.h as i32 - 1) as usize;
            img.pixels[(py * img.w + px) * 4 + 3] > 16
        }
        AnnotationKind::Text(t) => {
            let Some(fonts) = fonts else {
                return true;
            };
            // テキストは pivot=左上、回転は矩形中心まわり (object_bounds と同じ規約)。
            let (bw, bh) = fonts
                .get(&t.font_key)
                .map(|font| {
                    let l = comic_core::layout_text(t, font);
                    (l.bounds.0.max(8.0), l.bounds.1.max(8.0))
                })
                .unwrap_or((100.0, 40.0));
            let center = (o.pivot.0 + bw * 0.5, o.pivot.1 + bh * 0.5);
            let lp = rotate_about(p, center, -o.rotation_rad);
            lp.0 >= o.pivot.0
                && lp.0 <= o.pivot.0 + bw
                && lp.1 >= o.pivot.1
                && lp.1 <= o.pivot.1 + bh
        }
    }
}

/// AABB 当たり判定の透過考慮版。クリック点の **実体** に最も手前 (z 最大) で当たるオブジェクトの id。
/// 透過部分は素通りして奥のオブジェクトに当たる。クリック選択 / 非選択ドラッグの起点に使う。
fn hit_test_visible(
    objects: &[AnnotationObject],
    img_pt: (f32, f32),
    fonts: Option<&FontSet>,
    stamps: &comic_core::StampImages,
) -> Option<u64> {
    let mut order: Vec<usize> = (0..objects.len()).filter(|&i| objects[i].enabled).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(objects[i].z));
    for &i in &order {
        if object_contains_point(&objects[i], fonts, stamps, img_pt) {
            return Some(objects[i].id);
        }
    }
    None
}

/// オブジェクト全体 (pivot と吹き出しのしっぽ tip) を `(dx, dy)` 平行移動する。
fn translate_object(o: &mut AnnotationObject, dx: f32, dy: f32) {
    o.pivot.0 += dx;
    o.pivot.1 += dy;
    if let AnnotationKind::Bubble(b) = &mut o.kind {
        if let Some(t) = &mut b.tail {
            t.tip.0 += dx;
            t.tip.1 += dy;
        }
    }
}

fn set_window_position_free(o: &mut AnnotationObject) {
    if let AnnotationKind::MessageWindow(w) = &mut o.kind {
        w.position = WindowPosition::Free;
    }
}

fn normalize_text_selection(
    objects: &[AnnotationObject],
    selected_ids: &mut Vec<u64>,
    primary: &mut Option<u64>,
) {
    let existing: HashSet<u64> = objects.iter().map(|o| o.id).collect();
    let mut seen = HashSet::new();
    selected_ids.retain(|id| existing.contains(id) && seen.insert(*id));
    match *primary {
        Some(id) if existing.contains(&id) => {
            // 追加ダイアログ等の従来経路が主選択だけを更新した場合は単一選択へ同期する。
            if !selected_ids.contains(&id) {
                selected_ids.clear();
                selected_ids.push(id);
            }
        }
        _ => *primary = selected_ids.last().copied(),
    }
}

fn replace_text_selection(selected_ids: &mut Vec<u64>, primary: &mut Option<u64>, id: Option<u64>) {
    selected_ids.clear();
    if let Some(id) = id {
        selected_ids.push(id);
    }
    *primary = id;
}

fn add_text_selection(selected_ids: &mut Vec<u64>, primary: &mut Option<u64>, id: u64) {
    if let Some(pos) = selected_ids.iter().position(|candidate| *candidate == id) {
        selected_ids.remove(pos);
    }
    selected_ids.push(id);
    *primary = Some(id);
}

fn toggle_text_selection(selected_ids: &mut Vec<u64>, primary: &mut Option<u64>, id: u64) {
    if let Some(pos) = selected_ids.iter().position(|candidate| *candidate == id) {
        selected_ids.remove(pos);
        *primary = selected_ids.last().copied();
    } else {
        selected_ids.push(id);
        *primary = Some(id);
    }
}

fn selected_alignment_bounds(
    objects: &[AnnotationObject],
    selected_ids: &[u64],
    fonts: Option<&FontSet>,
) -> Option<egui::Rect> {
    let selected: HashSet<u64> = selected_ids.iter().copied().collect();
    objects
        .iter()
        .filter(|o| selected.contains(&o.id))
        .map(|o| object_alignment_bounds(o, fonts))
        .reduce(|a, b| a.union(b))
}

fn align_text_objects(
    objects: &mut [AnnotationObject],
    selected_ids: &[u64],
    fonts: Option<&FontSet>,
    canvas_size: (f32, f32),
    reference: TextAlignReference,
    op: TextAlignOp,
) -> bool {
    if selected_ids.len() < 2 {
        return false;
    }
    let Some(group) = selected_alignment_bounds(objects, selected_ids, fonts) else {
        return false;
    };
    let target = match (reference, op) {
        (TextAlignReference::Selection, TextAlignOp::Left) => group.min.x,
        (TextAlignReference::Selection, TextAlignOp::HCenter) => group.center().x,
        (TextAlignReference::Selection, TextAlignOp::Right) => group.max.x,
        (TextAlignReference::Selection, TextAlignOp::Top) => group.min.y,
        (TextAlignReference::Selection, TextAlignOp::VCenter) => group.center().y,
        (TextAlignReference::Selection, TextAlignOp::Bottom) => group.max.y,
        (TextAlignReference::Image, TextAlignOp::Left | TextAlignOp::Top) => 0.0,
        (TextAlignReference::Image, TextAlignOp::HCenter) => canvas_size.0 * 0.5,
        (TextAlignReference::Image, TextAlignOp::Right) => canvas_size.0,
        (TextAlignReference::Image, TextAlignOp::VCenter) => canvas_size.1 * 0.5,
        (TextAlignReference::Image, TextAlignOp::Bottom) => canvas_size.1,
    };
    let selected: HashSet<u64> = selected_ids.iter().copied().collect();
    let mut changed = false;
    for o in objects.iter_mut().filter(|o| selected.contains(&o.id)) {
        let bounds = object_alignment_bounds(o, fonts);
        let (dx, dy) = match op {
            TextAlignOp::Left => (target - bounds.min.x, 0.0),
            TextAlignOp::HCenter => (target - bounds.center().x, 0.0),
            TextAlignOp::Right => (target - bounds.max.x, 0.0),
            TextAlignOp::Top => (0.0, target - bounds.min.y),
            TextAlignOp::VCenter => (0.0, target - bounds.center().y),
            TextAlignOp::Bottom => (0.0, target - bounds.max.y),
        };
        if dx.abs() > f32::EPSILON || dy.abs() > f32::EPSILON {
            translate_object(o, dx, dy);
            set_window_position_free(o);
            changed = true;
        }
    }
    changed
}

fn distribute_text_objects(
    objects: &mut [AnnotationObject],
    selected_ids: &[u64],
    fonts: Option<&FontSet>,
    axis: TextDistributeAxis,
    mode: TextDistributeMode,
) -> bool {
    if selected_ids.len() < 3 {
        return false;
    }
    let selected: HashSet<u64> = selected_ids.iter().copied().collect();
    let mut entries: Vec<(u64, egui::Rect)> = objects
        .iter()
        .filter(|o| selected.contains(&o.id))
        .map(|o| (o.id, object_alignment_bounds(o, fonts)))
        .collect();
    // UI は事前に selection を正規化するが、この関数単体でも欠番 ID や
    // 重複 ID による unwrap / usize underflow を起こさないよう不変条件を閉じる。
    if entries.len() < 3 {
        return false;
    }
    entries.sort_by(|a, b| {
        let av = match axis {
            TextDistributeAxis::Horizontal => a.1.center().x,
            TextDistributeAxis::Vertical => a.1.center().y,
        };
        let bv = match axis {
            TextDistributeAxis::Horizontal => b.1.center().x,
            TextDistributeAxis::Vertical => b.1.center().y,
        };
        av.total_cmp(&bv).then_with(|| a.0.cmp(&b.0))
    });
    let mut offsets = HashMap::new();
    match mode {
        TextDistributeMode::Centers => {
            let first = match axis {
                TextDistributeAxis::Horizontal => entries.first().unwrap().1.center().x,
                TextDistributeAxis::Vertical => entries.first().unwrap().1.center().y,
            };
            let last = match axis {
                TextDistributeAxis::Horizontal => entries.last().unwrap().1.center().x,
                TextDistributeAxis::Vertical => entries.last().unwrap().1.center().y,
            };
            let step = (last - first) / (entries.len() - 1) as f32;
            for (position, (id, bounds)) in
                entries.iter().enumerate().skip(1).take(entries.len() - 2)
            {
                let current = match axis {
                    TextDistributeAxis::Horizontal => bounds.center().x,
                    TextDistributeAxis::Vertical => bounds.center().y,
                };
                offsets.insert(*id, first + step * position as f32 - current);
            }
        }
        TextDistributeMode::Gaps => {
            let span_start = match axis {
                TextDistributeAxis::Horizontal => entries.first().unwrap().1.min.x,
                TextDistributeAxis::Vertical => entries.first().unwrap().1.min.y,
            };
            let span_end = match axis {
                TextDistributeAxis::Horizontal => entries.last().unwrap().1.max.x,
                TextDistributeAxis::Vertical => entries.last().unwrap().1.max.y,
            };
            let total_size: f32 = entries
                .iter()
                .map(|(_, bounds)| match axis {
                    TextDistributeAxis::Horizontal => bounds.width(),
                    TextDistributeAxis::Vertical => bounds.height(),
                })
                .sum();
            let gap = (span_end - span_start - total_size) / (entries.len() - 1) as f32;
            let mut cursor = span_start;
            for (position, (id, bounds)) in entries.iter().enumerate() {
                let size = match axis {
                    TextDistributeAxis::Horizontal => bounds.width(),
                    TextDistributeAxis::Vertical => bounds.height(),
                };
                if position > 0 && position + 1 < entries.len() {
                    let current = match axis {
                        TextDistributeAxis::Horizontal => bounds.min.x,
                        TextDistributeAxis::Vertical => bounds.min.y,
                    };
                    offsets.insert(*id, cursor - current);
                }
                cursor += size + gap;
            }
        }
    }
    let mut changed = false;
    for o in objects {
        let Some(offset) = offsets.get(&o.id).copied() else {
            continue;
        };
        if offset.abs() <= f32::EPSILON {
            continue;
        }
        let (dx, dy) = match axis {
            TextDistributeAxis::Horizontal => (offset, 0.0),
            TextDistributeAxis::Vertical => (0.0, offset),
        };
        translate_object(o, dx, dy);
        set_window_position_free(o);
        changed = true;
    }
    changed
}

fn text_drag_snapping_enabled(setting_enabled: bool, alt_held: bool) -> bool {
    setting_enabled && !alt_held
}

fn move_text_selection_to_raw_delta_with_guides(
    objects: &mut [AnnotationObject],
    selected_ids: &[u64],
    raw_delta: (f32, f32),
    applied_delta: (f32, f32),
    fonts: Option<&FontSet>,
    threshold: f32,
    snapping_enabled: bool,
) -> (bool, TextSmartGuides) {
    let selected: HashSet<u64> = selected_ids.iter().copied().collect();
    if selected.is_empty() {
        return (false, TextSmartGuides::default());
    }

    // 現在の実配置 (前フレームの吸着補正込み) を、ドラッグ開始点からの raw delta が示す
    // 未吸着の論理位置へ戻す。補正を raw delta へフィードバックしないことが不変条件。
    let logical_dx = raw_delta.0 - applied_delta.0;
    let logical_dy = raw_delta.1 - applied_delta.1;
    let mut changed = logical_dx != 0.0 || logical_dy != 0.0;
    if changed {
        for o in objects.iter_mut().filter(|o| selected.contains(&o.id)) {
            translate_object(o, logical_dx, logical_dy);
            set_window_position_free(o);
        }
    }
    if !snapping_enabled {
        return (changed, TextSmartGuides::default());
    }
    let Some(group) = selected_alignment_bounds(objects, selected_ids, fonts) else {
        return (changed, TextSmartGuides::default());
    };
    let others: Vec<egui::Rect> = objects
        .iter()
        .filter(|o| !selected.contains(&o.id) && o.enabled)
        .map(|o| object_alignment_bounds(o, fonts))
        .collect();
    let mut guides = TextSmartGuides::default();
    let group_x = [group.min.x, group.center().x, group.max.x];
    let group_y = [group.min.y, group.center().y, group.max.y];
    let mut best_x: Option<(f32, f32)> = None;
    let mut best_y: Option<(f32, f32)> = None;
    for bounds in &others {
        for target in [bounds.min.x, bounds.center().x, bounds.max.x] {
            for source in group_x {
                let correction = target - source;
                if correction.abs() <= threshold
                    && best_x.is_none_or(|(best, _)| correction.abs() < best.abs())
                {
                    best_x = Some((correction, target));
                }
            }
        }
        for target in [bounds.min.y, bounds.center().y, bounds.max.y] {
            for source in group_y {
                let correction = target - source;
                if correction.abs() <= threshold
                    && best_y.is_none_or(|(best, _)| correction.abs() < best.abs())
                {
                    best_y = Some((correction, target));
                }
            }
        }
    }

    // 両側にオブジェクトがあるときは、左右 / 上下の隙間が等しくなる位置も候補にする。
    let left = others
        .iter()
        .filter(|b| b.max.x <= group.min.x)
        .max_by(|a, b| a.max.x.total_cmp(&b.max.x));
    let right = others
        .iter()
        .filter(|b| b.min.x >= group.max.x)
        .min_by(|a, b| a.min.x.total_cmp(&b.min.x));
    if let (Some(left), Some(right)) = (left, right) {
        let target_min = (left.max.x + right.min.x - group.width()) * 0.5;
        let correction = target_min - group.min.x;
        if correction.abs() <= threshold
            && best_x.is_none_or(|(best, _)| correction.abs() <= best.abs())
        {
            best_x = Some((correction, target_min));
            guides.equal_horizontal = Some((
                left.max.x,
                group.min.x + correction,
                group.max.x + correction,
                right.min.x,
            ));
        }
    }
    let above = others
        .iter()
        .filter(|b| b.max.y <= group.min.y)
        .max_by(|a, b| a.max.y.total_cmp(&b.max.y));
    let below = others
        .iter()
        .filter(|b| b.min.y >= group.max.y)
        .min_by(|a, b| a.min.y.total_cmp(&b.min.y));
    if let (Some(above), Some(below)) = (above, below) {
        let target_min = (above.max.y + below.min.y - group.height()) * 0.5;
        let correction = target_min - group.min.y;
        if correction.abs() <= threshold
            && best_y.is_none_or(|(best, _)| correction.abs() <= best.abs())
        {
            best_y = Some((correction, target_min));
            guides.equal_vertical = Some((
                above.max.y,
                group.min.y + correction,
                group.max.y + correction,
                below.min.y,
            ));
        }
    }

    let correction_x = best_x.map_or(0.0, |(correction, target)| {
        guides.vertical = Some(target);
        correction
    });
    let correction_y = best_y.map_or(0.0, |(correction, target)| {
        guides.horizontal = Some(target);
        correction
    });
    if correction_x != 0.0 || correction_y != 0.0 {
        for o in objects.iter_mut().filter(|o| selected.contains(&o.id)) {
            translate_object(o, correction_x, correction_y);
        }
        changed = true;
    }
    (changed, guides)
}

#[cfg(test)]
fn move_text_selection_with_guides(
    objects: &mut [AnnotationObject],
    selected_ids: &[u64],
    dx: f32,
    dy: f32,
    fonts: Option<&FontSet>,
    threshold: f32,
) -> (bool, TextSmartGuides) {
    if dx == 0.0 && dy == 0.0 {
        return (false, TextSmartGuides::default());
    }
    move_text_selection_to_raw_delta_with_guides(
        objects,
        selected_ids,
        (dx, dy),
        (0.0, 0.0),
        fonts,
        threshold,
        true,
    )
}

// ── 変形ハンドル (回転 / サイズ / しっぽ) ─ ラボ `*_handle_points` 等を移植 ─────

/// テキストのレイアウト寸法 (canonical px)。フォント未ロード時は控えめな既定。
/// ラボ `ComicLab::text_layout_size` と同式。
fn text_layout_size(t: &TextBlock, fonts: Option<&FontSet>) -> (f32, f32) {
    fonts
        .and_then(|f| f.get(&t.font_key))
        .map(|font| {
            let layout = comic_core::layout_text(t, font);
            (layout.bounds.0.max(8.0), layout.bounds.1.max(8.0))
        })
        .unwrap_or((100.0, 40.0))
}

/// オブジェクトの回転中心 (canonical px)。単独テキストは pivot をレイアウト左上に
/// 持つので中心を導出する。それ以外は pivot が視覚中心。ラボ `rotation_center` と同式。
fn rotation_center(o: &AnnotationObject, fonts: Option<&FontSet>) -> (f32, f32) {
    match &o.kind {
        AnnotationKind::Text(t) => {
            let (w, h) = text_layout_size(t, fonts);
            (o.pivot.0 + w * 0.5, o.pivot.1 + h * 0.5)
        }
        _ => o.pivot,
    }
}

/// オブジェクトの半径 (hw, hh) と回転中心 pivot を返す (ハンドル計算用)。
/// ラボ `*_handle_points` の前半と同じ寸法取り。
fn handle_half_extents(
    o: &AnnotationObject,
    fonts: Option<&FontSet>,
) -> Option<((f32, f32), (f32, f32))> {
    match &o.kind {
        AnnotationKind::Bubble(b) => {
            let fonts = fonts?;
            let (hw, hh) = match comic_core::effective_bubble_shape(b, fonts) {
                BubbleShape::Ellipse { rx, ry, .. } => (rx, ry),
                BubbleShape::RoundRect { half_w, half_h, .. } => (half_w, half_h),
                BubbleShape::Burst { rx, ry, .. } => (rx, ry),
                BubbleShape::Cloud { rx, ry, .. } => (rx, ry),
                BubbleShape::Polygon { rx, ry, .. } => (rx, ry),
                BubbleShape::Diamond { half_w, half_h } => (half_w, half_h),
                BubbleShape::Heart { rx, ry } => (rx, ry),
                BubbleShape::Arrow { half_w, half_h, .. } => (half_w, half_h),
                BubbleShape::Soft { half_w, half_h, .. } => (half_w, half_h),
                BubbleShape::MotionLines { rx, ry, .. } => (rx, ry),
                BubbleShape::SpeedLines { half_w, half_h, .. } => (half_w, half_h),
                BubbleShape::TextOnly { half_w, half_h } => (half_w, half_h),
                BubbleShape::Concentration { rx, ry, .. } => (rx, ry),
                BubbleShape::Strokes { half_w, half_h, .. } => (half_w, half_h),
                BubbleShape::DoubleStroke { half_w, half_h, .. } => (half_w, half_h),
            };
            Some(((hw, hh), o.pivot))
        }
        AnnotationKind::MessageWindow(w) => {
            let fonts = fonts?;
            let (hw, hh) = comic_core::effective_window_half_extents(w, fonts);
            Some(((hw, hh), o.pivot))
        }
        AnnotationKind::Stamp(s) => Some(((s.half_w, s.half_h), o.pivot)),
        AnnotationKind::Text(t) => {
            let (w, h) = text_layout_size(t, fonts);
            let (hw, hh) = (w * 0.5, h * 0.5);
            Some(((hw, hh), (o.pivot.0 + hw, o.pivot.1 + hh)))
        }
    }
}

/// 四隅 (TL,TR,BR,BL) と回転ノブの画像空間座標。`obj.rotation_rad` を反映する。
/// 回転ノブは上端からズーム非依存で `28px` 上 (`offset_img = 28 / scale`)。
/// ラボ `*_handle_points` と同式。
fn handle_points(
    o: &AnnotationObject,
    fonts: Option<&FontSet>,
    scale: f32,
) -> Option<([(f32, f32); 4], (f32, f32))> {
    let ((hw, hh), p) = handle_half_extents(o, fonts)?;
    let (sin, cos) = o.rotation_rad.sin_cos();
    let rot = |lx: f32, ly: f32| (p.0 + lx * cos - ly * sin, p.1 + lx * sin + ly * cos);
    let corners = [rot(-hw, -hh), rot(hw, -hh), rot(hw, hh), rot(-hw, hh)];
    let offset_img = 28.0 / scale.max(1e-3);
    let rot_handle = rot(0.0, -(hh + offset_img));
    Some((corners, rot_handle))
}

/// 吹き出しのしっぽハンドル (base, tip) の画像空間座標。回転を反映する。
/// しっぽを描かない形状 / しっぽ無しなら None。
fn tail_handle_points(
    o: &AnnotationObject,
    fonts: Option<&FontSet>,
) -> Option<((f32, f32), (f32, f32))> {
    let AnnotationKind::Bubble(b) = &o.kind else {
        return None;
    };
    let fonts = fonts?;
    let tail = b
        .tail
        .as_ref()
        .filter(|_| comic_core::shape_renders_tail(&b.shape))?;
    let eff = comic_core::effective_bubble_shape(b, fonts);
    let rot = o.rotation_rad;
    let base = rotate_about(
        comic_core::resolve_tail_base(&eff, o.pivot, tail),
        o.pivot,
        rot,
    );
    // Handle follows the drawn tip (kept outside the auto-sized outline), so the
    // grab point matches the visible spike even after the bubble auto-grows.
    let tip = rotate_about(
        comic_core::resolve_tail_tip(&eff, o.pivot, tail),
        o.pivot,
        rot,
    );
    Some((base, tip))
}

/// 吹き出し形状の半径を設定する (corner-resize 用)。ラボ `set_bubble_half_extents`。
fn set_bubble_half_extents(b: &mut BubbleObject, hw: f32, hh: f32) {
    match &mut b.shape {
        BubbleShape::Ellipse { rx, ry, .. }
        | BubbleShape::Burst { rx, ry, .. }
        | BubbleShape::Cloud { rx, ry, .. }
        | BubbleShape::Polygon { rx, ry, .. }
        | BubbleShape::Heart { rx, ry }
        | BubbleShape::MotionLines { rx, ry, .. }
        | BubbleShape::Concentration { rx, ry, .. } => {
            *rx = hw;
            *ry = hh;
        }
        BubbleShape::Arrow {
            half_w,
            half_h,
            head_len_px,
            shaft_half_px,
            ..
        } => {
            let length_scale = if *half_w > 0.0 { hw / *half_w } else { 1.0 };
            let cross_scale = if *half_h > 0.0 { hh / *half_h } else { 1.0 };
            if let Some(value) = head_len_px {
                *value *= length_scale;
            }
            if let Some(value) = shaft_half_px {
                *value *= cross_scale;
            }
            *half_w = hw;
            *half_h = hh;
        }
        BubbleShape::RoundRect { half_w, half_h, .. }
        | BubbleShape::SpeedLines { half_w, half_h, .. }
        | BubbleShape::Diamond { half_w, half_h }
        | BubbleShape::Soft { half_w, half_h, .. }
        | BubbleShape::TextOnly { half_w, half_h }
        | BubbleShape::Strokes { half_w, half_h, .. }
        | BubbleShape::DoubleStroke { half_w, half_h, .. } => {
            *half_w = hw;
            *half_h = hh;
        }
    }
}

/// `handle_points` の四隅生成順 (TL, TR, BR, BL) に対応する局所座標の符号。
fn corner_signs(corner_idx: usize) -> (f32, f32) {
    const SIGNS: [(f32, f32); 4] = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    SIGNS[corner_idx]
}

/// ドラッグ開始時の矩形と現在カーソルだけから四隅リサイズ結果を再計算する。
///
/// `symmetric` では開始時 pivot を固定する。反対角アンカーモードでは開始時の反対角を
/// 固定し、最小寸法のクランプ後に中心を求めるため、クランプ中もアンカーが動かない。
/// `preserve_aspect` では開始時 half extents に対する一様スケールを使い、両軸の最小寸法を
/// 満たす最小 scale でクランプする。
fn corner_resize_from_start(
    start_pivot: (f32, f32),
    hw0: f32,
    hh0: f32,
    rotation_rad: f32,
    corner_idx: usize,
    cursor_img: (f32, f32),
    symmetric: bool,
    preserve_aspect: bool,
    min_hw: f32,
    min_hh: f32,
) -> ((f32, f32), f32, f32) {
    let base_hw = hw0.max(1e-3);
    let base_hh = hh0.max(1e-3);
    let (sin, cos) = rotation_rad.sin_cos();
    let relx = cursor_img.0 - start_pivot.0;
    let rely = cursor_img.1 - start_pivot.1;
    let cursor_local = (relx * cos + rely * sin, -relx * sin + rely * cos);
    let (sx, sy) = corner_signs(corner_idx);

    if preserve_aspect {
        let (scale_x, scale_y, anchor_local) = if symmetric {
            (
                cursor_local.0.abs() / base_hw,
                cursor_local.1.abs() / base_hh,
                None,
            )
        } else {
            let anchor = (-sx * base_hw, -sy * base_hh);
            (
                (cursor_local.0 - anchor.0).abs() / (2.0 * base_hw),
                (cursor_local.1 - anchor.1).abs() / (2.0 * base_hh),
                Some(anchor),
            )
        };
        let min_scale = (min_hw / base_hw).max(min_hh / base_hh);
        let scale = scale_x.max(scale_y).max(min_scale);
        let new_hw = base_hw * scale;
        let new_hh = base_hh * scale;

        let Some(anchor_local) = anchor_local else {
            return (start_pivot, new_hw, new_hh);
        };
        let center_local = (anchor_local.0 + sx * new_hw, anchor_local.1 + sy * new_hh);
        let new_pivot = (
            start_pivot.0 + center_local.0 * cos - center_local.1 * sin,
            start_pivot.1 + center_local.0 * sin + center_local.1 * cos,
        );
        return (new_pivot, new_hw, new_hh);
    }

    if symmetric {
        return (
            start_pivot,
            cursor_local.0.abs().max(min_hw),
            cursor_local.1.abs().max(min_hh),
        );
    }

    let anchor_local = (-sx * base_hw, -sy * base_hh);
    let new_hw = ((cursor_local.0 - anchor_local.0).abs() * 0.5).max(min_hw);
    let new_hh = ((cursor_local.1 - anchor_local.1).abs() * 0.5).max(min_hh);
    let center_local = (anchor_local.0 + sx * new_hw, anchor_local.1 + sy * new_hh);
    let new_pivot = (
        start_pivot.0 + center_local.0 * cos - center_local.1 * sin,
        start_pivot.1 + center_local.0 * sin + center_local.1 * cos,
    );
    (new_pivot, new_hw, new_hh)
}

/// drag-start: 選択中オブジェクトのどのハンドルを掴んだかを判定する。
/// 優先順: しっぽ先端 → しっぽ根元 → 回転ノブ → 四隅。いずれも当たらなければ None
/// (呼び出し側で本体 hit-test → Move にフォールバックする)。ラボ `handle_canvas_input`
/// の drag_started 分岐と同じ優先順。
fn pick_handle(
    o: &AnnotationObject,
    ptr: egui::Pos2,
    view: &TextImgView,
    fonts: Option<&FontSet>,
) -> Option<TextDragKind> {
    let r = HANDLE_R + 4.0;
    if let Some((base, tip)) = tail_handle_points(o, fonts) {
        let tip_s = view.image_to_screen(tip.0, tip.1);
        if (tip_s - ptr).length() <= r {
            return Some(TextDragKind::TailTip);
        }
        let base_s = view.image_to_screen(base.0, base.1);
        if (base_s - ptr).length() <= r {
            return Some(TextDragKind::TailBase);
        }
    }
    if let Some((corners, roth)) = handle_points(o, fonts, view.scale) {
        let roth_s = view.image_to_screen(roth.0, roth.1);
        if (roth_s - ptr).length() <= r {
            return Some(TextDragKind::Rotate);
        }
        for (i, c) in corners.iter().enumerate() {
            let cs = view.image_to_screen(c.0, c.1);
            if (cs - ptr).length() <= r {
                return Some(TextDragKind::Corner(i));
            }
        }
    }
    None
}

/// drag-continue: ハンドル種別に応じて対象オブジェクトを変形する。`img` は現フレームの
/// ポインタ画像座標 (canonical px)。何か変化したら true。ラボ `handle_canvas_input` の
/// dragged 分岐と同じ数式。
fn apply_text_drag(
    objs: &mut [AnnotationObject],
    drag: &TextDrag,
    img: (f32, f32),
    fonts: Option<&FontSet>,
    symmetric_corner_resize: bool,
    preserve_aspect_corner_resize: bool,
) -> bool {
    // 借用衝突を避けるため、可変借用の前に不変参照から必要値を読む。
    let rot_center = objs
        .iter()
        .find(|o| o.id == drag.id)
        .map(|o| rotation_center(o, fonts));
    let text_resize = objs.iter().find(|o| o.id == drag.id).and_then(|o| {
        if let AnnotationKind::Text(t) = &o.kind {
            let (w, h) = text_layout_size(t, fonts);
            Some((w, h, (o.pivot.0 + w * 0.5, o.pivot.1 + h * 0.5)))
        } else {
            None
        }
    });

    let mut changed = false;
    // resize 後にテキストの pivot を中心固定で再計算するための予約 (借用解除後に行う)。
    let mut text_recenter: Option<(u64, (f32, f32))> = None;

    if let Some(o) = objs.iter_mut().find(|o| o.id == drag.id) {
        let id = o.id;
        let obj_rot = o.rotation_rad;
        match drag.kind {
            TextDragKind::Move => {
                let dx = img.0 - drag.last_img.0;
                let dy = img.1 - drag.last_img.1;
                if dx != 0.0 || dy != 0.0 {
                    translate_object(o, dx, dy);
                    // ウィンドウを手で動かしたら位置プリセットを解除する (= Free)。
                    // でないと `resolve_window_placement` が次の編集で元位置へ戻してしまう。
                    if let AnnotationKind::MessageWindow(w) = &mut o.kind {
                        w.position = WindowPosition::Free;
                    }
                    changed = true;
                }
            }
            TextDragKind::Rotate => {
                let c = rot_center.unwrap_or(o.pivot);
                let relx = img.0 - c.0;
                let rely = img.1 - c.1;
                // ハンドルは rotation 0 で局所 -Y (上) を指す。
                o.rotation_rad = rely.atan2(relx) + std::f32::consts::FRAC_PI_2;
                changed = true;
            }
            TextDragKind::Corner(corner_idx) => {
                match &mut o.kind {
                    AnnotationKind::Bubble(b) => {
                        let Some((hw0, hh0)) = drag.start_half_extents else {
                            return false;
                        };
                        let preserve_aspect = preserve_aspect_corner_resize
                            || b.shape_preset_link.as_deref() == Some("miv:step-badge")
                            || matches!(b.shape, BubbleShape::Ellipse { circle: true, .. });
                        let (pivot, hw, hh) = corner_resize_from_start(
                            drag.start_pivot,
                            hw0,
                            hh0,
                            drag.start_rotation_rad,
                            corner_idx,
                            img,
                            symmetric_corner_resize,
                            preserve_aspect,
                            10.0,
                            10.0,
                        );
                        o.pivot = pivot;
                        set_bubble_half_extents(b, hw, hh);
                        b.auto_size = false;
                        clear_shape_style_link(b);
                        changed = true;
                    }
                    AnnotationKind::MessageWindow(w) => {
                        let Some((hw0, hh0)) = drag.start_half_extents else {
                            return false;
                        };
                        let (pivot, hw, hh) = corner_resize_from_start(
                            drag.start_pivot,
                            hw0,
                            hh0,
                            drag.start_rotation_rad,
                            corner_idx,
                            img,
                            symmetric_corner_resize,
                            preserve_aspect_corner_resize,
                            20.0,
                            12.0,
                        );
                        o.pivot = pivot;
                        w.half_w = hw;
                        w.half_h = hh;
                        w.size_mode = SizeMode::Inset;
                        w.position = WindowPosition::Free;
                        w.style_preset_link = None;
                        changed = true;
                    }
                    AnnotationKind::Stamp(s) => {
                        let Some((hw0, hh0)) = drag.start_half_extents else {
                            return false;
                        };
                        let (pivot, hw, hh) = corner_resize_from_start(
                            drag.start_pivot,
                            hw0,
                            hh0,
                            drag.start_rotation_rad,
                            corner_idx,
                            img,
                            symmetric_corner_resize,
                            true,
                            8.0,
                            8.0,
                        );
                        o.pivot = pivot;
                        s.half_w = hw;
                        s.half_h = hh;
                        changed = true;
                    }
                    AnnotationKind::Text(t) => {
                        if let Some((w, h, center)) = text_resize {
                            // レイアウト中心まわりで逆回転 → 局所スケール係数 → size_px。
                            let local = rotate_about(img, center, -obj_rot);
                            let lx = local.0 - center.0;
                            let ly = local.1 - center.1;
                            let sx = lx.abs() / (w * 0.5).max(1.0);
                            let sy = ly.abs() / (h * 0.5).max(1.0);
                            let scale = sx.max(sy).clamp(0.12, 12.0);
                            let new_size = (t.size_px * scale).clamp(6.0, 240.0);
                            if (new_size - t.size_px).abs() > 0.01 {
                                t.size_px = new_size;
                                t.preset_link = None;
                                changed = true;
                            }
                            // resize 後は新レイアウト寸法で pivot を中心固定再計算する。
                            text_recenter = Some((id, center));
                        }
                    }
                }
            }
            TextDragKind::TailTip => {
                let local = rotate_about(img, o.pivot, -o.rotation_rad);
                if let AnnotationKind::Bubble(b) = &mut o.kind {
                    if let Some(tail) = &mut b.tail {
                        tail.tip = local;
                        changed = true;
                    }
                }
            }
            TextDragKind::TailBase => {
                let pivot = o.pivot;
                let local = rotate_about(img, pivot, -o.rotation_rad);
                if let (AnnotationKind::Bubble(b), Some(fonts)) = (&mut o.kind, fonts) {
                    if b.tail.is_some() {
                        let eff = comic_core::effective_bubble_shape(b, fonts);
                        let t = comic_core::nearest_base_t(&eff, pivot, local);
                        if let Some(tail) = &mut b.tail {
                            tail.base_auto = false;
                            tail.base_t = t;
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    // テキスト resize の pivot 再計算 (借用解除後)。
    if let Some((id, center)) = text_recenter {
        if let Some(o2) = objs.iter_mut().find(|o| o.id == id) {
            let size = if let AnnotationKind::Text(t) = &o2.kind {
                Some(text_layout_size(t, fonts))
            } else {
                None
            };
            if let Some((nw, nh)) = size {
                o2.pivot = (center.0 - nw * 0.5, center.1 - nh * 0.5);
            }
        }
    }

    changed
}

/// 新規オブジェクトに割り当てる id (既存最大 + 1)。
fn next_id(objs: &[AnnotationObject]) -> u64 {
    objs.iter().map(|o| o.id).max().unwrap_or(0) + 1
}

/// 同一画像内にある番号バッジ本文の最大整数 + 1。手編集された非整数本文は無視する。
fn next_step_badge_number(objs: &[AnnotationObject]) -> u64 {
    objs.iter()
        .filter_map(|o| match &o.kind {
            AnnotationKind::Bubble(b)
                if b.shape_preset_link.as_deref() == Some("miv:step-badge") =>
            {
                b.text.text.trim().parse::<u64>().ok()
            }
            _ => None,
        })
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

/// z を vec 順に正規化する (z == index)。bake は z 昇順で描くので vec 順 = 描画順。
fn normalize_z(objs: &mut [AnnotationObject]) {
    for (i, o) in objs.iter_mut().enumerate() {
        o.z = i as i32;
    }
}

/// `text` の char 範囲 `[start, end)` を `open` / `close` で囲み、新しいキャレット位置
/// (char index、close の直後) を返す (ラボ `insert_markers` 相当)。記号挿入ボタン用。
fn insert_markers(text: &mut String, start: usize, end: usize, open: char, close: char) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let start = start.min(n);
    let end = end.min(n).max(start);
    let mut out = String::with_capacity(text.len() + open.len_utf8() + close.len_utf8());
    out.extend(chars[..start].iter());
    out.push(open);
    out.extend(chars[start..end].iter());
    out.push(close);
    out.extend(chars[end..].iter());
    *text = out;
    start + 1 + (end - start)
}

/// 2 つの記法ルール列が open/close ペアとして等価か (dir は位置で固定なので無視)。
/// 記号セットコンボの現在選択判定に使う (ラボ `marker_pairs_eq` 相当)。
fn marker_pairs_eq(a: &[MarkupRule], b: &[MarkupRule]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.open == y.open && x.close == y.close)
}

fn kind_label(o: &AnnotationObject) -> &'static str {
    match &o.kind {
        AnnotationKind::Bubble(_) => "吹き出し",
        AnnotationKind::Text(_) => "テキスト",
        AnnotationKind::MessageWindow(_) => "ウィンドウ",
        AnnotationKind::Stamp(_) => "スタンプ",
    }
}

// ── Undo / Redo の純ロジック (Inc 6、テスト容易にするため App 非依存) ──────
//
// ラボ `commit_pending` / `do_undo` / `do_redo` の coalesce スタック操作を、
// `comic_docs[key]` の作業 Vec (`objects`) と 3 本のスタック / ベースラインだけを
// 受け取る自由関数に切り出したもの。App 側メソッドはこれを呼ぶだけの薄いファサード。

/// coalesce commit: `objects` がベースラインと異なれば旧ベースラインを undo へ積み、
/// redo をクリアし、ベースラインを `objects` へ更新する。`UNDO_CAP` 超過分は最古を捨てる。
fn comic_commit_pending(
    undo: &mut Vec<Vec<AnnotationObject>>,
    redo: &mut Vec<Vec<AnnotationObject>>,
    baseline: &mut Vec<AnnotationObject>,
    objects: &[AnnotationObject],
) {
    if objects != baseline.as_slice() {
        undo.push(std::mem::replace(baseline, objects.to_vec()));
        if undo.len() > COMIC_UNDO_CAP {
            undo.remove(0);
        }
        redo.clear();
    }
}

/// undo 1 段: まず未コミット編集を commit してから 1 つ戻す。戻せたら復元後の状態を
/// `Some` で返す (呼び出し側が `comic_docs` へ書き戻す)。スタック空なら `None`。
fn comic_undo_step(
    undo: &mut Vec<Vec<AnnotationObject>>,
    redo: &mut Vec<Vec<AnnotationObject>>,
    baseline: &mut Vec<AnnotationObject>,
    objects: &[AnnotationObject],
) -> Option<Vec<AnnotationObject>> {
    comic_commit_pending(undo, redo, baseline, objects);
    let prev = undo.pop()?;
    redo.push(objects.to_vec());
    *baseline = prev.clone();
    Some(prev)
}

/// redo 1 段: 1 つ進める (commit はしない、ラボ `do_redo` と同じ)。進めたら復元後の
/// 状態を `Some` で返す。スタック空なら `None`。
fn comic_redo_step(
    undo: &mut Vec<Vec<AnnotationObject>>,
    redo: &mut Vec<Vec<AnnotationObject>>,
    baseline: &mut Vec<AnnotationObject>,
    objects: &[AnnotationObject],
) -> Option<Vec<AnnotationObject>> {
    let next = redo.pop()?;
    undo.push(objects.to_vec());
    *baseline = next.clone();
    Some(next)
}

fn to_c32(c: Rgba) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}
fn from_c32(c: egui::Color32) -> Rgba {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Rgba::new(r, g, b, a)
}

/// App を借りない注釈ダイアログ本体。戻り値は (追加, キャンセル)。
fn annotation_dialog_contents_ui(
    ui: &mut egui::Ui,
    preset: &mut AnnotationPreset,
    shape_color: &mut Rgba,
    marker_color: &mut Rgba,
    stroke: &mut AnnotationStrokePreset,
    cursor_thumbs: &HashMap<String, egui::TextureHandle>,
    image_long: f32,
) -> (bool, bool) {
    ui.label(
        egui::RichText::new("種類と色、線太さを選んで追加します。")
            .size(12.0)
            .color(egui::Color32::from_gray(190)),
    );
    ui.add_space(6.0);
    ui.strong("プリセット");
    ui.horizontal_wrapped(|ui| {
        for candidate in AnnotationPreset::ALL {
            let selected = *preset == candidate;
            let mut button = egui::Button::new(candidate.label()).min_size(egui::vec2(116.0, 30.0));
            if selected {
                button = button
                    .fill(egui::Color32::from_rgb(58, 96, 150))
                    .stroke(egui::Stroke::new(1.5, egui::Color32::WHITE));
            }
            if ui.add(button).clicked() {
                *preset = candidate;
            }
        }
    });

    ui.add_space(8.0);
    ui.strong("カーソル");
    ui.horizontal_wrapped(|ui| {
        for candidate in AnnotationPreset::CURSORS {
            let key = candidate.cursor_key().expect("cursor preset has a key");
            let cache_key = format!("e:{key}");
            let selected = *preset == candidate;
            let mut button = if let Some(texture) = cursor_thumbs.get(&cache_key) {
                egui::Button::image(egui::load::SizedTexture::new(
                    texture.id(),
                    egui::vec2(42.0, 42.0),
                ))
                .min_size(egui::vec2(50.0, 50.0))
                .corner_radius(4.0)
            } else {
                egui::Button::new(candidate.label()).min_size(egui::vec2(92.0, 50.0))
            };
            if selected {
                button = button
                    .fill(egui::Color32::from_rgb(58, 96, 150))
                    .stroke(egui::Stroke::new(1.5, egui::Color32::WHITE));
            }
            if ui.add(button).on_hover_text(candidate.label()).clicked() {
                *preset = candidate;
            }
        }
    });

    ui.add_space(8.0);
    ui.strong("色");
    let color = if preset.is_marker() {
        marker_color
    } else {
        shape_color
    };
    ui.horizontal_wrapped(|ui| {
        for (label, candidate) in ANNOTATION_PALETTE {
            let c32 = to_c32(candidate);
            let text_color = if u16::from(c32.r()) + u16::from(c32.g()) + u16::from(c32.b()) < 330 {
                egui::Color32::WHITE
            } else {
                egui::Color32::BLACK
            };
            let mut button = egui::Button::new(egui::RichText::new(label).color(text_color))
                .fill(c32)
                .min_size(egui::vec2(48.0, 26.0));
            if *color == candidate {
                button = button.stroke(egui::Stroke::new(2.0, egui::Color32::WHITE));
            }
            if ui.add(button).clicked() {
                *color = candidate;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("カスタム:");
        let mut custom = to_c32(*color);
        if annotation_color_edit_button(ui, &mut custom).changed() {
            *color = from_c32(custom);
        }
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.strong("線太さ");
        for candidate in AnnotationStrokePreset::ALL {
            if ui
                .selectable_label(*stroke == candidate, candidate.label())
                .clicked()
            {
                *stroke = candidate;
            }
        }
        ui.label(format!("({:.1} px)", stroke.width_px(image_long)));
    });
    ui.add_space(10.0);
    ui.separator();
    let mut add_clicked = false;
    let mut cancel_clicked = false;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        add_clicked = ui
            .add_sized([88.0, 28.0], egui::Button::new("追加"))
            .clicked();
        cancel_clicked = ui
            .add_sized([88.0, 28.0], egui::Button::new("キャンセル"))
            .clicked();
    });
    (add_clicked, cancel_clicked)
}

impl App {
    // ── モード入退場 ────────────────────────────────────────────────

    /// テキスト編集モードに入る。見開き中は読む順の最初のページへ Single ピボットする
    /// (消しゴム / 隠蔽の enter と同じ作法)。`comic_docs` に作業セットをロードする。
    pub(crate) fn enter_text_mode(&mut self, fs_idx: usize) {
        self.enter_text_mode_with_loaded(fs_idx, None);
    }

    fn enter_text_mode_with_loaded(
        &mut self,
        fs_idx: usize,
        loaded: Option<(String, Vec<AnnotationObject>)>,
    ) {
        if !self.page_edit_tool_entry_allowed(crate::app::PageEditTool::Text)
            || !self.fullscreen_edit_mode_entry_allowed(fs_idx)
        {
            return;
        }
        let (target_idx, pivot) = self.plan_page_edit_pivot(fs_idx);
        if !self.raw_edit_target_entry_allowed(target_idx) {
            return;
        }

        let Some(key) = self.page_path_key(target_idx) else {
            return;
        };
        if let Some((loaded_key, objects)) = loaded {
            debug_assert_eq!(loaded_key, key);
            if self.comic_docs.get(&key).is_none_or(Vec::is_empty) {
                self.comic_docs.insert(key.clone(), objects);
            }
        } else if !self.load_comic_doc_for_edit(&key) {
            return;
        }
        self.cancel_prepared_edit_for_entry(target_idx);
        self.cancel_original_material_entry_intents(None);

        if let Some(pivot) = pivot {
            self.text_spread_ctx = Some(pivot);
            self.enter_page_edit_single_view(target_idx);
        }

        // ページに紐づく作業物は、どの経路で入ってきても入場時に捨てる。見開きの
        // 左右切り替えは退場を経由せずにページだけ変わるので、退場側だけで消していると
        // 前のページの下地・しっぽ・埋め込み worker がそのまま残る。
        if let Some(pending) = self.stamp_embed_pending.take() {
            pending
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.comic_preview_base = None;
        self.comic_tail_stash.clear();

        self.stop_projected_slideshow_playback();
        self.text_mode = true;
        self.text_selected = None;
        self.text_selected_ids.clear();
        self.text_list_selection_anchor = None;
        self.text_prop_tab_selection = None;
        self.text_drag = None;
        self.text_marquee = None;
        self.text_smart_guides = TextSmartGuides::default();
        self.text_dirty_at = None;
        self.text_add_bubble_dialog = false;
        self.text_add_annotation_dialog = false;
        self.text_add_window_dialog = false;
        self.text_add_onomatopoeia_dialog = false;
        self.text_font_dialog = false;
        self.text_font_dialog_target = None;
        // スタンプピッカーの差し替え対象は page-local id なので、モードをまたいで残すと
        // 別ページの同 id スタンプを誤って差し替える (Codex P2)。入場時に必ずクリアする。
        self.text_add_stamp_dialog = false;
        self.stamp_dialog_replace_target = None;
        self.clear_meta_undo();
        self.ensure_comic_doc_loaded(&key);
        // エディタ専用 undo を入場ページの現状態へリセット (D7、`meta_undo` とは別スタック)。
        self.reset_comic_history(&key);

        // テキスト編集はシステムフォントでも動くが、初回入場時に追加パック (オノマトペ
        // 向けフォント + 被写体分離モデル) の取得を案内する (spec §4.1)。未導入かつ
        // 未辞退のときだけ確認モーダルを開く。
        self.maybe_prompt_editing_addon();

        let obj_count = self.comic_docs.get(&key).map(Vec::len).unwrap_or(0);
        crate::logger::log(format!("text: enter mode, key={key}, objects={obj_count}"));
    }

    /// テキスト編集モードを抜ける。作業セットを comic.db + サイドカーへ保存してから
    /// 状態をクリアし、見開きから入っていた場合は spread を復元する。
    /// 見開きから入ったテキスト注釈で、編集対象を左右のもう一方へ移す。
    ///
    /// **退避 (`text_spread_ctx`) を消費しない。**退場処理を通すと退避が使い切られ、
    /// 抜けたときに見開きへ戻れなくなる (2026-08-26 の実機報告: 右ページを選んで抜けると
    /// 単ページのままになる)。消しゴムの [`Self::switch_erase_target_in_spread`] と同じ約束。
    pub(crate) fn switch_text_target_in_spread(&mut self, new_idx: usize) {
        if !self.raw_edit_target_entry_allowed(new_idx) {
            return;
        }
        self.cancel_prepared_edit_for_entry(new_idx);
        if self.fullscreen_idx == Some(new_idx) {
            return;
        }
        let Some(key) = self.page_path_key(new_idx) else {
            return;
        };
        if self.fullscreen_idx.and_then(|idx| self.page_path_key(idx)) == Some(key.clone()) {
            // Both sides are one page: commit its draft before anything rereads the row.
            self.commit_text_page();
            self.enter_page_edit_single_view(new_idx);
            self.enter_text_mode(new_idx);
            return;
        }
        if !self.load_comic_doc_for_edit(&key) {
            return;
        }
        self.ensure_comic_doc_loaded(&key);
        let loaded = self.comic_docs.get(&key).cloned().unwrap_or_default();
        self.commit_text_page();
        self.enter_page_edit_single_view(new_idx);
        // spread_mode は Single のままなので、enter 内のペア再判定は Single を返し、
        // 退避はそのまま残る。
        self.enter_text_mode_with_loaded(new_idx, Some((key, loaded)));
    }

    /// 現在ページの注釈を確定する。**モードは抜けないし、見開きの退避も触らない。**
    ///
    /// 見開きの左右切り替えは「ページだけ変わってツールは続く」ので、退場処理は使えない
    /// (退場は退避を使い切って見開きへ戻してしまい、抜けたときに戻る先が消える)。
    /// 消しゴムの `apply_inpaint_only` と同じ役割。
    pub(crate) fn commit_text_page(&mut self) {
        if !self.text_mode {
            return;
        }
        let Some(idx) = self.fullscreen_idx else {
            return;
        };
        let Some(key) = self.page_path_key(idx) else {
            return;
        };
        let Some(objs) = self.comic_docs.get(&key).cloned() else {
            return;
        };
        self.save_comic_objects(idx, &key, &objs);
    }

    /// Process exit needs a save only when the working document differs from disk.
    pub(crate) fn commit_text_page_for_exit(&mut self) -> bool {
        if !self.text_mode {
            return false;
        }
        let Some(key) = self.fullscreen_idx.and_then(|idx| self.page_path_key(idx)) else {
            return false;
        };
        let Some(objects) = self.comic_docs.get(&key) else {
            return false;
        };
        let unchanged = match self.comic_db.as_ref().map(|db| db.get_checked_strict(&key)) {
            Some(Ok(Some(saved))) => &saved == objects,
            Some(Ok(None)) => objects.is_empty(),
            _ => false,
        };
        if unchanged {
            return false;
        }
        self.commit_text_page();
        true
    }

    pub(crate) fn reset_text_mode(&mut self) {
        self.cancel_original_material_entry_intents(None);
        let was_text_mode = self.text_mode;
        self.commit_text_page();

        self.text_mode = false;
        self.text_selected = None;
        self.text_selected_ids.clear();
        self.text_list_selection_anchor = None;
        self.text_prop_tab_selection = None;
        self.text_drag = None;
        self.text_marquee = None;
        self.text_smart_guides = TextSmartGuides::default();
        self.text_dirty_at = None;
        self.text_add_bubble_dialog = false;
        self.text_add_annotation_dialog = false;
        self.text_add_window_dialog = false;
        self.text_add_onomatopoeia_dialog = false;
        self.text_font_dialog = false;
        self.text_font_dialog_target = None;
        // スタンプピッカーの差し替え対象を退場時にもクリア (Codex P2、enter 側と対)。
        self.text_add_stamp_dialog = false;
        self.stamp_dialog_replace_target = None;
        // 進行中のスタンプ埋め込み worker も退場時に cancel して破棄 (Codex P3: フルスクリーンを
        // 閉じると overlay の poll が走らず stale guard が遅延/喪失するため、ここで確実に止める)。
        if let Some(p) = self.stamp_embed_pending.take() {
            p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // プレビュー解像度の縮小 base を解放 (R2 perf)。退場後はフル解像度で焼き直すので不要。
        self.comic_preview_base = None;
        if was_text_mode {
            self.clear_meta_undo();
        }
        // エディタ専用 undo スタックも退場時にクリア (次回入場で再ベースライン化される)。
        self.comic_undo_stack.clear();
        self.comic_redo_stack.clear();
        self.comic_undo_baseline.clear();
        self.comic_undo_key = None;
        // しっぽ stash もクリア (ページ / モードをまたいで持ち越さない)。
        self.comic_tail_stash.clear();

        let pivot = self.text_spread_ctx.take();
        self.leave_page_edit_single_view(pivot);
        crate::logger::log("text: reset mode".to_string());
    }

    // ── Undo / Redo (Inc 6、エディタ専用スナップショットスタック、D7) ──────
    //
    // ラボ (`tools/comic_lab`) の coalesce 方式を移植: 編集が settle するたびに
    // ベースラインとの差分を 1 エントリにまとめて push する。`meta_undo`
    // (レーティング/タグ) とは完全に別スタックで、テキストモード中のみ動く。
    // 対象は現在ページの注釈 `comic_docs[key]` 全体。

    /// 注釈 undo/redo を現在ページ `key` の状態へリセットする (モード入場・ページ確定時)。
    /// ラボ `reset_history` 相当。
    fn reset_comic_history(&mut self, key: &str) {
        self.comic_undo_stack.clear();
        self.comic_redo_stack.clear();
        self.comic_undo_baseline = self.comic_docs.get(key).cloned().unwrap_or_default();
        self.comic_undo_key = Some(key.to_string());
    }

    /// coalesce した 1 エントリを commit する (busy 判定は呼び出し側)。ラボ
    /// `commit_pending` 相当。`comic_docs[key]` の作業 Vec を渡して純ロジックへ委譲。
    fn commit_comic_pending(&mut self, key: &str) {
        if let Some(objects) = self.comic_docs.get(key) {
            comic_commit_pending(
                &mut self.comic_undo_stack,
                &mut self.comic_redo_stack,
                &mut self.comic_undo_baseline,
                objects,
            );
        }
    }

    /// フレーム末で呼ぶ coalesce commit。drag 中 (ポインタ押下) や IME / テキストフィールド
    /// フォーカス中 (キーボード入力要求) は commit せず、操作が落ち着いてから 1 エントリに
    /// まとめる。ラボ `update` 末尾の `if !busy { commit_pending() }` 相当。
    pub(crate) fn commit_comic_undo_on_settle(&mut self, ctx: &egui::Context) {
        if !self.text_mode {
            return;
        }
        let Some(key) = self.fullscreen_idx.and_then(|i| self.page_path_key(i)) else {
            return;
        };
        // テキストモード中はページ固定だが、防御的にキー不一致を検出したら再ベースライン化して
        // cross-page の undo エントリができないようにする。
        if self.comic_undo_key.as_deref() != Some(key.as_str()) {
            self.reset_comic_history(&key);
            return;
        }
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if busy {
            return;
        }
        self.commit_comic_pending(&key);
    }

    /// Ctrl+Z。未コミットの編集をまず commit してから 1 つ戻す。ラボ `do_undo` 相当。
    fn do_comic_undo(&mut self) {
        let Some(key) = self.fullscreen_idx.and_then(|i| self.page_path_key(i)) else {
            return;
        };
        if self.comic_undo_key.as_deref() != Some(key.as_str()) {
            // 別ページ — 戻す履歴がない。現ページで再ベースライン化だけして抜ける。
            self.reset_comic_history(&key);
            return;
        }
        let cur = self.comic_docs.get(&key).cloned().unwrap_or_default();
        if (cur != self.comic_undo_baseline || !self.comic_undo_stack.is_empty())
            && !self.admit_book_append_followup_mutation()
        {
            return;
        }
        if let Some(prev) = comic_undo_step(
            &mut self.comic_undo_stack,
            &mut self.comic_redo_stack,
            &mut self.comic_undo_baseline,
            &cur,
        ) {
            self.comic_docs.insert(key.clone(), prev);
            self.after_comic_history_change(&key);
        }
    }

    /// Ctrl+Y / Ctrl+Shift+Z。ラボ `do_redo` 相当 (commit_pending は呼ばない)。
    fn do_comic_redo(&mut self) {
        let Some(key) = self.fullscreen_idx.and_then(|i| self.page_path_key(i)) else {
            return;
        };
        if self.comic_undo_key.as_deref() != Some(key.as_str()) {
            self.reset_comic_history(&key);
            return;
        }
        let cur = self.comic_docs.get(&key).cloned().unwrap_or_default();
        if !self.comic_redo_stack.is_empty() && !self.admit_book_append_followup_mutation() {
            return;
        }
        if let Some(next) = comic_redo_step(
            &mut self.comic_undo_stack,
            &mut self.comic_redo_stack,
            &mut self.comic_undo_baseline,
            &cur,
        ) {
            self.comic_docs.insert(key.clone(), next);
            self.after_comic_history_change(&key);
        }
    }

    /// undo/redo 後の後始末: 消えた選択を解除し、進行中ドラッグを破棄、再ベイクと
    /// 永続化 (デバウンス保存) を予約する。ラボ `after_history_change` 相当
    /// (mIV は tail_stash/deco_stash を持たないので保持処理は不要)。
    fn after_comic_history_change(&mut self, key: &str) {
        if let Some(sel) = self.text_selected {
            let exists = self
                .comic_docs
                .get(key)
                .is_some_and(|objs| objs.iter().any(|o| o.id == sel));
            if !exists {
                self.text_selected = None;
            }
        }
        if let Some(objs) = self.comic_docs.get(key) {
            normalize_text_selection(objs, &mut self.text_selected_ids, &mut self.text_selected);
        } else {
            self.text_selected_ids.clear();
            self.text_selected = None;
        }
        // 復元の途中で握っていたドラッグ状態は無効化する (古い id / 座標基準が残る事故防止)。
        self.text_drag = None;
        self.text_marquee = None;
        self.text_smart_guides = TextSmartGuides::default();
        // undo/redo で消えたオブジェクトのしっぽ stash を prune (stash の desync 防止、
        // ラボ `after_history_change` 相当)。
        if let Some(objs) = self.comic_docs.get(key) {
            self.comic_tail_stash
                .retain(|id, _| objs.iter().any(|o| o.id == *id));
        }
        // 再ベイク (comic_generation を進める) + 復元結果を comic.db + サイドカーへ
        // デバウンス保存に乗せる (退場時 reset_text_mode でも最終保存される)。
        self.mark_comic_dirty();
        self.text_dirty_at = Some(std::time::Instant::now());
    }

    // ── キー入力 ────────────────────────────────────────────────────

    /// Execute a resolved Press action. Input ownership and key consumption stay in the handler.
    pub(crate) fn apply_text_key_action(
        &mut self,
        _ctx: &egui::Context,
        _fs_idx: usize,
        action: KeyAction,
    ) -> EditActionBodyOutcome {
        match action {
            KeyAction::TextConfirm => {
                self.reset_text_mode();
                EditActionBodyOutcome::EndKeys
            }
            KeyAction::TextUndo => {
                self.do_comic_undo();
                EditActionBodyOutcome::EndKeys
            }
            KeyAction::TextRedo => {
                self.do_comic_redo();
                EditActionBodyOutcome::EndKeys
            }
            _ => EditActionBodyOutcome::NotForScreen,
        }
    }

    /// テキストモード中のキー処理。`ui_fullscreen` のキーハンドラ冒頭で
    /// `if self.text_mode { return self.handle_text_keys(...) }` として委譲される。
    ///
    /// IME 安全性: Escape は `dialog_escape_pressed` (IME 変換中は false) で判定し、
    /// テキストフィールドにフォーカスがある間は egui に委ねて (= モード退場しない) 変換
    /// 確定 / キャンセルを壊さない。Ctrl+T は修飾キー付きなので IME と衝突しない。
    pub(crate) fn handle_text_keys(&mut self, ctx: &egui::Context, _fs_idx: usize) -> FsKeyAction {
        if self.book_structural_op.is_some() {
            return Default::default();
        }
        let action = FsKeyAction::default();

        if !self.ime_input_active(ctx)
            && !ctx.egui_wants_keyboard_input()
            && self.consume_context_shortcuts_help_key(ctx)
        {
            self.show_context_shortcuts_help = true;
            return action;
        }

        // Ctrl+T: 再押下で退場。
        let ctrl_t = self.keymap.consume_action(ctx, KeyAction::TextConfirm);
        if ctrl_t {
            if self.apply_text_key_action(ctx, _fs_idx, KeyAction::TextConfirm)
                == EditActionBodyOutcome::EndKeys
            {
                return action;
            }
        }

        let editing_text = ctx.memory(|m| m.focused().is_some());

        // Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z: エディタ専用 Undo/Redo (D7)。
        // 旧 egui_wants_keyboard_input ガードの TextEdit 保護は共通 permit が所有する。
        // ROOT の modeless VST3 パネルで owner が Modal でも本文・数値の Undo を奪わず、
        // 通常のボタン・スライダー focus 中はフィールド外の編集を undo できる。
        // **メタ undo との非干渉**: テキストモード中は `handle_fs_key_input` がこの関数で
        // return するため、ここで消費しなかった key も含めて `handle_meta_undo_keys`
        // (レーティング/タグ undo) には決して到達しない。
        // consume 順は `handle_meta_undo_keys` と同じ: Ctrl+Shift+Z (redo) → Ctrl+Y (redo)
        // → Ctrl+Z (undo)。`Modifiers::CTRL` 指定の consume は Shift 併用 Z も拾うため
        // redo を先に握り、Ctrl+Shift+Z が undo 側へ流れないようにする。
        if let Some(permit) = self.edit_history_key_permit(ctx) {
            let redo = self.keymap.consume_edit_history_key(
                ctx,
                permit,
                crate::keymap::EditHistoryKey::Action(KeyAction::TextRedo),
            );
            let undo = self.keymap.consume_edit_history_key(
                ctx,
                permit,
                crate::keymap::EditHistoryKey::Action(KeyAction::TextUndo),
            );
            if undo {
                if self.apply_text_key_action(ctx, _fs_idx, KeyAction::TextUndo)
                    == EditActionBodyOutcome::EndKeys
                {
                    return action;
                }
            }
            if redo {
                if self.apply_text_key_action(ctx, _fs_idx, KeyAction::TextRedo)
                    == EditActionBodyOutcome::EndKeys
                {
                    return action;
                }
            }
        }

        // Delete / Backspace: 選択オブジェクトを削除 (テキストフィールド非フォーカス時のみ)。
        if !editing_text {
            let del = ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)
            });
            if del {
                self.delete_selected_text_object();
                return action;
            }
        }

        // Escape: フォーカス中はフィールド defocus を egui に委ねる (消費しない)。
        // 非フォーカス時のみ選択解除 → モード退場。
        let esc = self.dialog_escape_pressed(ctx);
        if esc && !editing_text {
            ctx.input_mut(|i| {
                let _ = i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            });
            if !self.text_selected_ids.is_empty() || self.text_selected.is_some() {
                self.text_selected = None;
                self.text_selected_ids.clear();
                self.text_list_selection_anchor = None;
                return action;
            }
            self.reset_text_mode();
            return action;
        }

        action
    }

    /// 選択中オブジェクトを削除して z を正規化、comic を再ベイク + 保存。
    fn delete_selected_text_object(&mut self) {
        if self.text_selected_ids.is_empty() {
            if let Some(id) = self.text_selected {
                self.text_selected_ids.push(id);
            }
        }
        if self.text_selected_ids.is_empty() {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            return;
        };
        let has_selected = self.comic_docs.get(&key).is_some_and(|objects| {
            objects
                .iter()
                .any(|object| self.text_selected_ids.contains(&object.id))
        });
        if !has_selected || !self.admit_book_append_followup_mutation() {
            return;
        }
        let Some(objs) = self.comic_docs.get_mut(&key) else {
            return;
        };
        let before = objs.len();
        let removed_ids: HashSet<u64> = self.text_selected_ids.iter().copied().collect();
        objs.retain(|o| !removed_ids.contains(&o.id));
        if objs.len() == before {
            return;
        }
        normalize_z(objs);
        let snapshot = objs.clone();
        self.text_selected = None;
        self.text_selected_ids.clear();
        self.text_list_selection_anchor = None;
        // 削除したオブジェクトのしっぽ stash も破棄 (orphan 防止)。
        self.comic_tail_stash
            .retain(|id, _| !removed_ids.contains(id));
        self.save_comic_objects(fs_idx, &key, &snapshot);
        self.text_dirty_at = None;
        self.mark_comic_dirty();
    }

    // ── 座標 view ────────────────────────────────────────────────────

    /// 現在表示中ページの座標 view を作る。ソース寸法が取れない (未ロード等) なら None。
    pub(crate) fn text_img_view(
        &mut self,
        idx: usize,
        transform: &DisplayedImageTransform,
    ) -> Option<TextImgView> {
        let (sw, sh) = self.source_dims_for_idx(idx)?;
        let scale = transform.screen_px_per_source_px(egui::vec2(sw, sh));
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        Some(TextImgView {
            transform: *transform,
            #[cfg(test)]
            img_rect: transform.full_image_rect,
            sw,
            sh,
            scale,
        })
    }

    // ── キャンバス入力 (選択 + ドラッグ移動) ─────────────────────────

    /// キャンバスのポインタ入力を処理する。`ui_fullscreen` の描画シーケンスから
    /// `draw_text_overlay` の前に毎フレーム呼ばれる。
    pub(crate) fn handle_text_canvas_input(
        &mut self,
        ctx: &egui::Context,
        transform: &DisplayedImageTransform,
        overflow_pointer_input: crate::ui_fullscreen::FsFrontPointerFrameInput,
    ) {
        let events = ctx.input(|input| input.pointer.button_events().collect::<Vec<_>>());
        for event in events {
            let sample = match event {
                egui::PointerButtonEvent::Pressed {
                    button: egui::PointerButton::Primary,
                    pos,
                } if !overflow_pointer_input.owns(egui::PointerButton::Primary) => {
                    TextCanvasPointerInput::Press(pos)
                }
                egui::PointerButtonEvent::Released {
                    button: egui::PointerButton::Primary,
                    pos,
                } if !overflow_pointer_input.owns(egui::PointerButton::Primary)
                    && !overflow_pointer_input.owns_release(egui::PointerButton::Primary) =>
                {
                    TextCanvasPointerInput::Release(pos)
                }
                _ => continue,
            };
            self.handle_text_canvas_pointer_sample(ctx, transform, sample);
        }
        let sample = ctx.input(|input| {
            if !overflow_pointer_input.owns(egui::PointerButton::Primary)
                && input.pointer.primary_down()
            {
                TextCanvasPointerInput::Held(input.pointer.interact_pos())
            } else {
                TextCanvasPointerInput::Hover(input.pointer.hover_pos())
            }
        });
        self.handle_text_canvas_pointer_sample(ctx, transform, sample);
    }

    fn handle_text_canvas_pointer_sample(
        &mut self,
        ctx: &egui::Context,
        transform: &DisplayedImageTransform,
        sample: TextCanvasPointerInput,
    ) {
        if self.book_structural_op.is_some() {
            return;
        }
        if self.book_append_undo_in_progress() {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            return;
        };
        let Some(view) = self.text_img_view(fs_idx, transform) else {
            return;
        };
        let fonts = self.ensure_comic_fonts();
        let level_permit = crate::keyboard_input::focused_key_state_permit(ctx);

        let (pressed, down, released, pos) = match sample {
            TextCanvasPointerInput::Press(pos) => (true, true, false, Some(pos)),
            TextCanvasPointerInput::Held(pos) => (false, true, false, pos),
            TextCanvasPointerInput::Release(pos) => (false, false, true, pos),
            TextCanvasPointerInput::Hover(pos) => (false, false, false, pos),
        };
        let release_pos = match sample {
            TextCanvasPointerInput::Release(pos) => pos,
            _ => None,
        };
        let pointer_over_floating_ui = text_floating_ui_blocks_canvas_input(ctx, pos);
        let space_pan_held = level_permit.is_some_and(|permit| {
            self.keymap
                .key_held_action(ctx, permit, KeyAction::TextSpacePan)
        });
        if self.text_drag.is_none()
            && self.handle_overlay_space_pan_drag(
                ctx,
                space_pan_held,
                crate::keyboard_input::focused_key_state_permit(ctx).is_some_and(|permit| {
                    self.keymap
                        .key_held_action(ctx, permit, KeyAction::TextScrubZoomHold)
                }),
                transform.viewport_rect.center(),
                !pointer_over_floating_ui,
                pressed,
                down,
                released,
                pos,
            )
        {
            return;
        }

        // クリック (press / release) 時だけ、透過考慮の当たり判定用にスタンプ画像を用意する。
        // ベイクと同じ build_stamp_images (comic_stamp_cache 経由) を使うので 2 回目以降は再デコード
        // なし。毎フレームではなくクリックイベント時のみ作るので負荷は小さい。
        let stamps = if pressed || released {
            let objs = self.comic_docs.get(&key).cloned().unwrap_or_default();
            self.build_stamp_images(&objs)
        } else {
            comic_core::StampImages::new()
        };

        if let Some(objects) = self.comic_docs.get(&key) {
            normalize_text_selection(
                objects,
                &mut self.text_selected_ids,
                &mut self.text_selected,
            );
        }

        if pressed {
            self.text_smart_guides = TextSmartGuides::default();
            if let Some(pos) = pos {
                if pointer_over_floating_ui {
                    return;
                }
                let img = view.screen_to_image(pos);
                let ctrl =
                    level_permit.is_some_and(|permit| modifier_held_via_os(permit, ModKind::Ctrl));
                let shift =
                    level_permit.is_some_and(|permit| modifier_held_via_os(permit, ModKind::Shift));
                // 変形ハンドルは単一選択時だけ有効。複数選択時はグループ移動を優先する。
                let handle = (self.text_selected_ids.len() == 1)
                    .then_some(self.text_selected)
                    .flatten()
                    .and_then(|sel| {
                        self.comic_docs
                            .get(&key)
                            .and_then(|objs| objs.iter().find(|o| o.id == sel))
                            .and_then(|o| pick_handle(o, pos, &view, fonts.as_deref()))
                    });
                let (drag_id, kind) = if let Some(kind) = handle {
                    (self.text_selected, Some(kind))
                } else {
                    let hit = self
                        .comic_docs
                        .get(&key)
                        .and_then(|objs| hit_test_visible(objs, img, fonts.as_deref(), &stamps));
                    // 選択済みオブジェクトの枠内なら、透明部でもそのグループを掴める。
                    let on_selected = self.comic_docs.get(&key).and_then(|objs| {
                        objs.iter()
                            .filter(|o| self.text_selected_ids.contains(&o.id))
                            .filter(|o| {
                                object_bounds(o, fonts.as_deref())
                                    .contains(egui::pos2(img.0, img.1))
                            })
                            .max_by_key(|o| o.z)
                            .map(|o| o.id)
                    });
                    if let Some(hit) = hit {
                        if ctrl {
                            toggle_text_selection(
                                &mut self.text_selected_ids,
                                &mut self.text_selected,
                                hit,
                            );
                        } else if shift {
                            add_text_selection(
                                &mut self.text_selected_ids,
                                &mut self.text_selected,
                                hit,
                            );
                        } else if !self.text_selected_ids.contains(&hit) && on_selected.is_none() {
                            replace_text_selection(
                                &mut self.text_selected_ids,
                                &mut self.text_selected,
                                Some(hit),
                            );
                        }
                        let target = if self.text_selected_ids.contains(&hit) {
                            Some(hit)
                        } else if !ctrl && !shift {
                            on_selected
                        } else {
                            None
                        };
                        (target, target.map(|_| TextDragKind::Move))
                    } else if let Some(selected) = on_selected.filter(|_| !ctrl && !shift) {
                        (Some(selected), Some(TextDragKind::Move))
                    } else {
                        if !ctrl && !shift {
                            replace_text_selection(
                                &mut self.text_selected_ids,
                                &mut self.text_selected,
                                None,
                            );
                        }
                        self.text_marquee = Some(TextMarquee {
                            start_screen: pos,
                            current_screen: pos,
                            additive: ctrl || shift,
                        });
                        (None, None)
                    }
                };
                self.text_drag = match (drag_id, kind) {
                    (Some(id), Some(kind)) => self
                        .comic_docs
                        .get(&key)
                        .and_then(|objs| objs.iter().find(|o| o.id == id))
                        .map(|o| TextDrag {
                            id,
                            kind,
                            start: pos,
                            start_pivot: o.pivot,
                            start_img: img,
                            start_half_extents: handle_half_extents(o, fonts.as_deref())
                                .map(|(half_extents, _)| half_extents),
                            start_rotation_rad: o.rotation_rad,
                            last_img: img,
                            armed: false,
                            moved: false,
                        }),
                    _ => None,
                };
            }
        } else if down {
            if let (Some(pos), Some(mut drag)) = (pos, self.text_drag) {
                const DRAG_ARM_PX: f32 = 4.0;
                if drag.armed || (pos - drag.start).length() >= DRAG_ARM_PX {
                    drag.armed = true;
                    let img = view.screen_to_image(pos);
                    let symmetric_corner_resize = level_permit
                        .is_some_and(|permit| modifier_held_via_os(permit, ModKind::Ctrl));
                    let preserve_aspect_corner_resize = level_permit
                        .is_some_and(|permit| modifier_held_via_os(permit, ModKind::Shift));
                    let snapping_enabled = text_drag_snapping_enabled(
                        self.settings.text_smart_snap_enabled,
                        level_permit
                            .is_some_and(|permit| modifier_held_via_os(permit, ModKind::Alt)),
                    );
                    let changed = if matches!(drag.kind, TextDragKind::Move) {
                        let (changed, guides) = self
                            .comic_docs
                            .get_mut(&key)
                            .map(|objs| {
                                let applied_delta = objs
                                    .iter()
                                    .find(|object| object.id == drag.id)
                                    .map(|object| {
                                        (
                                            object.pivot.0 - drag.start_pivot.0,
                                            object.pivot.1 - drag.start_pivot.1,
                                        )
                                    })
                                    .unwrap_or_default();
                                move_text_selection_to_raw_delta_with_guides(
                                    objs,
                                    &self.text_selected_ids,
                                    (img.0 - drag.start_img.0, img.1 - drag.start_img.1),
                                    applied_delta,
                                    fonts.as_deref(),
                                    6.0 / view.scale.max(1e-3),
                                    snapping_enabled,
                                )
                            })
                            .unwrap_or_default();
                        self.text_smart_guides = guides;
                        changed
                    } else {
                        self.text_smart_guides = TextSmartGuides::default();
                        self.comic_docs
                            .get_mut(&key)
                            .map(|objs| {
                                apply_text_drag(
                                    objs,
                                    &drag,
                                    img,
                                    fonts.as_deref(),
                                    symmetric_corner_resize,
                                    preserve_aspect_corner_resize,
                                )
                            })
                            .unwrap_or(false)
                    };
                    if changed {
                        // Geometry edits are non-reentrant, document-only calls.
                        // Expire in this call before bake/save publication, while
                        // a selection press or unchanged drag remains read-only.
                        self.invalidate_book_append_undo();
                        drag.moved = true;
                        self.mark_comic_dirty();
                    }
                    drag.last_img = img;
                }
                self.text_drag = Some(drag);
            } else if let (Some(pos), Some(mut marquee)) = (pos, self.text_marquee) {
                marquee.current_screen = pos;
                self.text_marquee = Some(marquee);
            }
        }

        if released {
            self.text_smart_guides = TextSmartGuides::default();
            if let Some(drag) = self.text_drag.take() {
                if drag.moved {
                    let objs = self.comic_docs.get(&key).cloned().unwrap_or_default();
                    self.save_comic_objects(fs_idx, &key, &objs);
                    self.text_dirty_at = None;
                } else if release_pos.is_some()
                    && matches!(drag.kind, TextDragKind::Move)
                    && !level_permit
                        .is_some_and(|permit| modifier_held_via_os(permit, ModKind::Ctrl))
                    && !level_permit
                        .is_some_and(|permit| modifier_held_via_os(permit, ModKind::Shift))
                {
                    let hit = self.comic_docs.get(&key).and_then(|objs| {
                        hit_test_visible(objs, drag.last_img, fonts.as_deref(), &stamps)
                    });
                    replace_text_selection(
                        &mut self.text_selected_ids,
                        &mut self.text_selected,
                        hit,
                    );
                }
            }
            if let Some(mut marquee) = self.text_marquee.take()
                && let Some(release_pos) = release_pos
            {
                marquee.current_screen = release_pos;
                let moved = (release_pos - marquee.start_screen).length() >= 4.0;
                if moved {
                    let screen_rect =
                        egui::Rect::from_two_pos(marquee.start_screen, marquee.current_screen);
                    let selection_polygon: Vec<(f32, f32)> = [
                        screen_rect.left_top(),
                        screen_rect.right_top(),
                        screen_rect.right_bottom(),
                        screen_rect.left_bottom(),
                    ]
                    .into_iter()
                    .map(|point| view.screen_to_image(point))
                    .collect();
                    let enclosed: Vec<u64> = self
                        .comic_docs
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .filter(|o| o.enabled)
                        .filter(|o| {
                            let bounds = object_alignment_bounds(o, fonts.as_deref());
                            [
                                (bounds.min.x, bounds.min.y),
                                (bounds.max.x, bounds.min.y),
                                (bounds.max.x, bounds.max.y),
                                (bounds.min.x, bounds.max.y),
                            ]
                            .into_iter()
                            .all(|corner| point_in_or_on_polygon(corner, &selection_polygon))
                        })
                        .map(|o| o.id)
                        .collect();
                    if !marquee.additive {
                        self.text_selected_ids.clear();
                    }
                    for id in enclosed {
                        add_text_selection(
                            &mut self.text_selected_ids,
                            &mut self.text_selected,
                            id,
                        );
                    }
                    self.text_selected = self.text_selected_ids.last().copied();
                }
            }
        }
    }

    // ── オーバーレイ描画 ──────────────────────────────────────────────

    /// テキストモードのパネル領域 (Area 内のクリック吸収 sink 用)。
    /// 左右パネルの本体 (スクロール領域) の高さ。`draw_text_panel` と左右 Area の sink 矩形
    /// (`text_panel_rect` / `text_detail_panel_rect`) で同じ値を共有する。
    fn text_panel_body_height(image_rect: egui::Rect) -> f32 {
        // body (一覧スクロール + 操作行) は利用可能高から chrome (ヘッダ / 追加行 /
        // セパレータ / popup 余白 ≈ 124px) を引いた分。画面が高いほど一覧も縦に伸ばし、
        // スクロールバーを出す前に余白を活用する (実機 FB)。rect は body + chrome なので
        // 画面内に収まる。上限は超大型ディスプレイ向けの安全弁。
        (image_rect.height() - PANEL_MARGIN_Y * 2.0 - 124.0).clamp(220.0, 1600.0)
    }

    pub(crate) fn text_panel_rect(&self, image_rect: egui::Rect) -> egui::Rect {
        let pos = egui::pos2(
            image_rect.min.x + PANEL_MARGIN_X,
            image_rect.min.y + PANEL_MARGIN_Y,
        );
        // 本体高 + chrome (ヘッダ + 追加行 + セパレータ 2 本 + popup 余白) を確保し、
        // 実際に見えているパネルより矩形が短くならないようにする (Codex P2: 下端の帯で
        // キャンバスクリックが貫通し選択解除/ドラッグが起きるのを防ぐ)。画面下端で打ち切る。
        let h = (Self::text_panel_body_height(image_rect) + 108.0)
            .min(image_rect.height() - PANEL_MARGIN_Y - 4.0)
            .max(120.0);
        egui::Rect::from_min_size(pos, egui::vec2(PANEL_W + 16.0, h))
    }

    /// 詳細設定 (選択オブジェクトの編集 UI) を載せる右パネルの矩形。補正レイヤーの
    /// ツールパネルと同様、画面右端に寄せる。`text_panel_rect` (左=一覧) と対になる。
    pub(crate) fn text_detail_panel_rect(&self, image_rect: egui::Rect) -> egui::Rect {
        let w = PANEL_W + 16.0;
        let x = (image_rect.max.x - w - PANEL_MARGIN_X).max(image_rect.min.x + PANEL_MARGIN_X);
        let pos = egui::pos2(x, image_rect.min.y + PANEL_MARGIN_Y);
        // 右は「詳細設定」見出し + セパレータ + popup 余白のみ (追加行が無い分 chrome 小)。
        let h = (Self::text_panel_body_height(image_rect) + 72.0)
            .min(image_rect.height() - PANEL_MARGIN_Y - 4.0)
            .max(120.0);
        egui::Rect::from_min_size(pos, egui::vec2(w, h))
    }

    /// テキストモードのオーバーレイ描画 (選択枠 + パネル)。
    pub(crate) fn draw_text_overlay(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        transform: &DisplayedImageTransform,
    ) {
        let image_rect = transform.viewport_rect;
        self.draw_text_selection(ui, transform);
        self.draw_text_panel(ctx, image_rect);
        // 追加ダイアログ (パネルが comic_docs を書き戻した後に描く)。
        // これらは暗フレームを使うため、タイトルバーを含めて共通の暗色 Window scope で描く。
        // scope は Light / Dark 両 Style を復元し、編集ダイアログの表示がメインテーマへ漏れる
        // 旧不具合を防ぐ。
        crate::os_theme::with_dark_context_style(ctx, || {
            self.draw_text_add_bubble_dialog(ctx);
            self.draw_text_add_annotation_dialog(ctx);
            self.draw_text_add_window_dialog(ctx);
            self.draw_text_add_stamp_dialog(ctx);
            self.draw_text_add_onomatopoeia_dialog(ctx);
            self.draw_text_font_dialog(ctx);
        });
        // フレーム末: 編集が settle (drag 終了 + フィールド非フォーカス) したら
        // coalesce した undo エントリを 1 つ commit する (Inc 6、ラボの frame-end
        // `commit_pending` 相当)。パネル / キャンバス / ダイアログの全編集が反映済みの
        // この時点で呼ぶ。
        self.commit_comic_undo_on_settle(ctx);
    }

    /// 選択中オブジェクトの変形ハンドルを画面に描く。回転を反映した境界四角形 +
    /// 回転ノブ (緑) + 四隅リサイズハンドル (白角) + 吹き出しのしっぽハンドル
    /// (cyan=根元 / 橙=先端)。ラボ `draw_selection_handles` と同じ見た目。
    fn draw_text_selection(&mut self, ui: &mut egui::Ui, transform: &DisplayedImageTransform) {
        let image_rect = transform.viewport_rect;
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            return;
        };
        let Some(view) = self.text_img_view(fs_idx, transform) else {
            return;
        };
        let fonts = self.ensure_comic_fonts();
        let painter = ui.painter().with_clip_rect(image_rect);
        let guide_color = egui::Color32::from_rgb(255, 80, 210);
        if let Some(x) = self.text_smart_guides.vertical {
            painter.line_segment(
                [
                    view.image_to_screen(x, 0.0),
                    view.image_to_screen(x, view.sh),
                ],
                egui::Stroke::new(1.2, guide_color),
            );
        }
        if let Some(y) = self.text_smart_guides.horizontal {
            painter.line_segment(
                [
                    view.image_to_screen(0.0, y),
                    view.image_to_screen(view.sw, y),
                ],
                egui::Stroke::new(1.2, guide_color),
            );
        }
        if let Some(marquee) = self.text_marquee {
            let rect = egui::Rect::from_two_pos(marquee.start_screen, marquee.current_screen);
            painter.rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.2, sel_color()),
                egui::StrokeKind::Inside,
            );
        }

        let mut selected_ids = self.text_selected_ids.clone();
        if selected_ids.is_empty() {
            if let Some(id) = self.text_selected {
                selected_ids.push(id);
            }
        }
        if let Some(group) = self
            .comic_docs
            .get(&key)
            .and_then(|objects| selected_alignment_bounds(objects, &selected_ids, fonts.as_deref()))
        {
            if let Some((left, group_left, group_right, right)) =
                self.text_smart_guides.equal_horizontal
            {
                let y = group.center().y;
                painter.line_segment(
                    [
                        view.image_to_screen(left, y),
                        view.image_to_screen(group_left, y),
                    ],
                    egui::Stroke::new(2.0, guide_color),
                );
                painter.line_segment(
                    [
                        view.image_to_screen(group_right, y),
                        view.image_to_screen(right, y),
                    ],
                    egui::Stroke::new(2.0, guide_color),
                );
            }
            if let Some((top, group_top, group_bottom, bottom)) =
                self.text_smart_guides.equal_vertical
            {
                let x = group.center().x;
                painter.line_segment(
                    [
                        view.image_to_screen(x, top),
                        view.image_to_screen(x, group_top),
                    ],
                    egui::Stroke::new(2.0, guide_color),
                );
                painter.line_segment(
                    [
                        view.image_to_screen(x, group_bottom),
                        view.image_to_screen(x, bottom),
                    ],
                    egui::Stroke::new(2.0, guide_color),
                );
            }
        }
        if selected_ids.len() > 1 {
            let selected: HashSet<u64> = selected_ids.iter().copied().collect();
            let objects: Vec<AnnotationObject> = self
                .comic_docs
                .get(&key)
                .into_iter()
                .flatten()
                .filter(|o| selected.contains(&o.id))
                .cloned()
                .collect();
            let draw_rect = |rect: egui::Rect, stroke: egui::Stroke| {
                let corners = [
                    (rect.min.x, rect.min.y),
                    (rect.max.x, rect.min.y),
                    (rect.max.x, rect.max.y),
                    (rect.min.x, rect.max.y),
                ];
                let points: Vec<egui::Pos2> = corners
                    .iter()
                    .map(|&(x, y)| view.image_to_screen(x, y))
                    .collect();
                for i in 0..4 {
                    painter.line_segment([points[i], points[(i + 1) % 4]], stroke);
                }
            };
            for object in &objects {
                draw_rect(
                    object_alignment_bounds(object, fonts.as_deref()),
                    egui::Stroke::new(1.2, sel_color()),
                );
            }
            if let Some(group) =
                selected_alignment_bounds(&objects, &selected_ids, fonts.as_deref())
            {
                draw_rect(
                    group,
                    egui::Stroke::new(1.8, egui::Color32::from_rgb(255, 205, 70)),
                );
            }
            return;
        }

        let Some(id) = selected_ids.last().copied() else {
            return;
        };
        let Some(o) = self
            .comic_docs
            .get(&key)
            .and_then(|objs| objs.iter().find(|o| o.id == id))
            .cloned()
        else {
            return;
        };
        let Some((corners, roth)) = handle_points(&o, fonts.as_deref(), view.scale) else {
            return;
        };
        let blue = sel_color();
        let cs: Vec<egui::Pos2> = corners
            .iter()
            .map(|c| view.image_to_screen(c.0, c.1))
            .collect();
        // 回転を反映した境界四角形。
        let stroke = egui::Stroke::new(1.5, blue);
        for i in 0..4 {
            painter.line_segment([cs[i], cs[(i + 1) % 4]], stroke);
        }
        // 回転ノブ: 上端中点から茎 + 緑の丸。
        let top_mid = egui::pos2((cs[0].x + cs[1].x) * 0.5, (cs[0].y + cs[1].y) * 0.5);
        let roth_s = view.image_to_screen(roth.0, roth.1);
        painter.line_segment([top_mid, roth_s], stroke);
        painter.circle_filled(roth_s, HANDLE_R, egui::Color32::from_rgb(120, 220, 120));
        painter.circle_stroke(
            roth_s,
            HANDLE_R,
            egui::Stroke::new(1.5, egui::Color32::BLACK),
        );
        // 四隅リサイズハンドル (白い小四角)。
        for c in &cs {
            let r = egui::Rect::from_center_size(*c, egui::vec2(HANDLE_R * 1.8, HANDLE_R * 1.8));
            painter.rect_filled(r, 1.0, egui::Color32::from_rgb(230, 230, 235));
            painter.rect_stroke(
                r,
                1.0,
                egui::Stroke::new(1.5, egui::Color32::BLACK),
                egui::StrokeKind::Outside,
            );
        }
        // 吹き出しのしっぽハンドル (cyan=根元 / 橙=先端)。
        if let Some((base, tip)) = tail_handle_points(&o, fonts.as_deref()) {
            let bp = view.image_to_screen(base.0, base.1);
            painter.circle_filled(bp, HANDLE_R, egui::Color32::from_rgb(80, 200, 220));
            painter.circle_stroke(bp, HANDLE_R, egui::Stroke::new(1.5, egui::Color32::BLACK));
            let tp = view.image_to_screen(tip.0, tip.1);
            painter.circle_filled(tp, HANDLE_R, egui::Color32::from_rgb(255, 160, 60));
            painter.circle_stroke(tp, HANDLE_R, egui::Stroke::new(1.5, egui::Color32::BLACK));
        }
    }

    /// テキストモードのパネル。`egui::Area` + `Frame::popup` + クリック吸収 sink。
    /// オブジェクト追加 / 一覧 / 選択中オブジェクトの種別別編集を表示する。
    fn draw_text_panel(&mut self, ctx: &egui::Context, image_rect: egui::Rect) {
        if !self.text_mode {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            return;
        };
        let (sw, sh) = self.source_dims_for_idx(fs_idx).unwrap_or((1000.0, 1000.0));
        // 見開きから入ったときのペア。倒した後の `resolve_spread_pair` は Single を返す。
        let spread_lr = self.page_edit_spread_pair();
        // クロージャから `self` を触れないので、押されたページを持ち帰って後で適用する。
        let mut switch_target_to: Option<usize> = None;
        let font_key = crate::comic_overlay::COMIC_FONT_KEY.to_string();

        let panel_pos = egui::pos2(
            image_rect.min.x + PANEL_MARGIN_X,
            image_rect.min.y + PANEL_MARGIN_Y,
        );
        let sink_rect = self.text_panel_rect(image_rect);
        let detail_rect = self.text_detail_panel_rect(image_rect);
        let body_height = Self::text_panel_body_height(image_rect);

        // プリセット (組み込み + ユーザー) を 1 度だけロードし、編集 UI 用にスナップショット
        // する (詳細パネル closure は self を借りないので、ローカルへ複製してから渡す)。
        self.ensure_comic_presets_loaded();
        let preset_text = self.comic_text_presets.clone();
        let preset_shape = self.comic_shape_presets.clone();
        let preset_window = self.comic_window_presets.clone();
        let mut preset_name_input = self.comic_preset_name_input.clone();
        let mut preset_reqs = PresetRequests::default();

        // 借用衝突を避けるため作業セットを一旦取り出し、ローカルだけを編集する。
        let mut objects = self.comic_docs.remove(&key).unwrap_or_default();
        let mut selected = self.text_selected;
        let mut selected_ids = self.text_selected_ids.clone();
        normalize_text_selection(&objects, &mut selected_ids, &mut selected);
        let mut selection_anchor = self.text_list_selection_anchor;
        if selection_anchor.is_none_or(|anchor| !selected_ids.contains(&anchor)) {
            selection_anchor = selected;
        }
        let mut align_reference = self.text_align_reference;
        let mut distribute_mode = self.text_distribute_mode;
        let mut prop_tab = self.text_prop_tab;
        let mut changed = false;
        let mut close = false;
        let mut open_bubble_dialog = false;
        let mut open_annotation_dialog = false;
        let mut open_window_dialog = false;
        let mut open_stamp_dialog = false;
        let mut open_stamp_replace = false;
        let mut open_onomatopoeia_dialog = false;
        let mut open_font_picker = false;
        // プレビュー解像度 (R2 perf): closure 内では self を借りない規約に従い、現在値を Copy で
        // 取り出し、変更要求はローカルに溜めて closure 後に適用する。
        let current_preview_scale = self.settings.text_preview_scale.clamp(1, 8);
        let mut preview_scale_req: Option<u32> = None;
        let initial_smart_snap_enabled = self.settings.text_smart_snap_enabled;
        let mut smart_snap_enabled = initial_smart_snap_enabled;
        let append_undo_pending =
            self.book_append_undo_in_progress() || self.book_structural_op.is_some();

        // ── 左パネル: ヘッダ + 追加 + オブジェクト一覧 (補正レイヤー風) ──
        let cvd_panel = egui::Area::new(egui::Id::unique("text_panel"))
            .fixed_pos(panel_pos)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
                if append_undo_pending {
                    ui.disable();
                }
                ui.interact(
                    sink_rect,
                    egui::Id::unique("text_panel_click_sink"),
                    egui::Sense::click_and_drag(),
                );
                egui::Frame::popup(ui.style())
                    .fill(egui::Color32::from_rgba_unmultiplied(20, 20, 20, 235))
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40),
                    ))
                    .corner_radius(6.0)
                    .show(ui, |ui| {
                        // フルスクリーンビューポートの visuals は明るい場合があり、暗い
                        // パネル背景に暗い文字が乗って読めなくなる。隠蔽 (conceal) パネルと
                        // 同様に暗テーマ + 白文字を明示する。
                        crate::os_theme::apply_dark_ui(ui);
                        ui.set_min_width(PANEL_W);
                        ui.set_max_width(PANEL_W);
                        ui.horizontal(|ui| {
                            ui.strong("テキスト注釈");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // 閉じる × ボタン。消しゴム / 隠蔽 / 補正レイヤーと同じ
                                    // draw_close_icon 様式に統一 (テキストボタンだと見た目が
                                    // 浮くため、実機 FB で指摘あり)。
                                    let (close_rect, close_resp) = ui.allocate_exact_size(
                                        egui::vec2(26.0, 22.0),
                                        egui::Sense::click(),
                                    );
                                    let close_bg = if close_resp.hovered() {
                                        egui::Color32::from_rgba_unmultiplied(220, 80, 80, 200)
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(80, 80, 80, 120)
                                    };
                                    ui.painter().rect_filled(close_rect, 4.0, close_bg);
                                    crate::ui_fullscreen::draw_icons::draw_close_icon(
                                        ui.painter(),
                                        close_rect.center(),
                                        8.0,
                                    );
                                    if close_resp.clicked() {
                                        close = true;
                                    }
                                    close_resp.on_hover_text(
                                        self.keymap
                                            .ui_chord_label(crate::keymap::KeyAction::TextConfirm)
                                            .map(|key| format!("閉じる (Esc / {key})"))
                                            .unwrap_or_else(|| "閉じる (Esc)".to_owned()),
                                    );
                                },
                            );
                        });
                        // 見開きから入っていると単ページへ倒してあるので、左右の
                        // 切り替えは退避したペアから出す。これが無いと片方のページしか
                        // 注釈できない (2026-08-26 の実機報告)。
                        if let Some((left, right)) = spread_lr {
                            ui.horizontal(|ui| {
                                let is_left = fs_idx == left;
                                if ui
                                    .add_enabled(
                                        self.raw_edit_target_gate(left),
                                        egui::Button::selectable(is_left, "左ページ"),
                                    )
                                    .clicked()
                                {
                                    switch_target_to = Some(left);
                                }
                                if ui
                                    .add_enabled(
                                        self.raw_edit_target_gate(right),
                                        egui::Button::selectable(!is_left, "右ページ"),
                                    )
                                    .clicked()
                                {
                                    switch_target_to = Some(right);
                                }
                            });
                        }
                        ui.separator();

                        // ── プレビュー解像度 (R2 perf) ──。編集中だけ表示を 1/N に下げて合成 +
                        // GPU upload を軽くし、ドラッグをスムーズにする。保存/コピー/比較/書き出しは
                        // フル解像度のまま。ツールを閉じると原寸に戻る (鮮明化)。
                        ui.horizontal(|ui| {
                            ui.label("プレビュー解像度:");
                            for (label, scale) in
                                [("原寸", 1u32), ("1/2", 2), ("1/4", 4), ("1/8", 8)]
                            {
                                if ui
                                    .selectable_label(current_preview_scale == scale, label)
                                    .clicked()
                                {
                                    preview_scale_req = Some(scale);
                                }
                            }
                        });
                        ui.label(
                            egui::RichText::new("※下げると操作がスムーズになります")
                                .small()
                                .weak(),
                        );
                        ui.separator();

                        // ── 追加 ── (ラボと同じく 1 行 1 ボタンの全幅レイアウト・同じ並び)。
                        let add_w = PANEL_W - 16.0;
                        if ui
                            .add_sized([add_w, 26.0], egui::Button::new("吹き出し追加"))
                            .clicked()
                        {
                            // 形状を選ぶダイアログを開く (ラボの「吹き出しを追加」相当)。
                            open_bubble_dialog = true;
                        }
                        ui.add_space(2.0);
                        if ui
                            .add_sized([add_w, 26.0], egui::Button::new("ウィンドウ追加"))
                            .clicked()
                        {
                            open_window_dialog = true;
                        }
                        ui.add_space(2.0);
                        if ui
                            .add_sized([add_w, 26.0], egui::Button::new("テキスト追加"))
                            .clicked()
                        {
                            let id = next_id(&objects);
                            let z = objects.len() as i32;
                            let tb = TextBlock {
                                text: "テキスト".to_string(),
                                size_px: (sh * 0.04).clamp(24.0, 96.0),
                                color: Rgba::BLACK,
                                outline: Some(StrokeStyle {
                                    color: Rgba::WHITE,
                                    width_px: 4.0,
                                }),
                                font_key: font_key.clone(),
                                ..TextBlock::default()
                            };
                            let mut o = AnnotationObject::new_text(id, (sw * 0.3, sh * 0.3), tb);
                            o.z = z;
                            objects.push(o);
                            replace_text_selection(&mut selected_ids, &mut selected, Some(id));
                            changed = true;
                        }
                        ui.add_space(2.0);
                        if ui
                            .add_sized([add_w, 26.0], egui::Button::new("オノマトペ追加"))
                            .clicked()
                        {
                            open_onomatopoeia_dialog = true;
                        }
                        ui.add_space(2.0);
                        if ui
                            .add_sized([add_w, 26.0], egui::Button::new("注釈追加"))
                            .clicked()
                        {
                            open_annotation_dialog = true;
                        }
                        ui.add_space(2.0);
                        if ui
                            .add_sized([add_w, 26.0], egui::Button::new("スタンプ追加"))
                            .clicked()
                        {
                            open_stamp_dialog = true;
                        }
                        ui.separator();

                        // 一覧 (ScrollArea) の直下に操作行 (↑↓複製削除) を置く。一覧は内容に
                        // 合わせて縦に縮み (auto_shrink 縦)、左パネルからあふれるときだけ
                        // スクロールする (ラボ準拠 / 実機 FB 2026-06-06)。
                        // スクロール上限は「現在のカーソル位置 → sink_rect 下端 − 操作行ぶん」
                        // で算出する。これにより操作行は必ず sink_rect (= パネル矩形) 内に
                        // 収まる。sink_rect の外に出ると handle_text_canvas_input が操作行の
                        // クリックを「パネル外＝キャンバス操作」と誤判定し、選択が解除されて
                        // 削除/複製/前後移動が無効化される (実機 FB)。追加ボタンを全幅縦に
                        // した分パネルが縦に伸び、旧 body_height ベースの固定高では操作行が
                        // 矩形外へはみ出していた。
                        const ACTIONS_RESERVE: f32 = 40.0;
                        let list_top = ui.cursor().top();
                        let list_max =
                            (sink_rect.bottom() - list_top - ACTIONS_RESERVE).clamp(80.0, 2000.0);
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .id_salt("text_panel_scroll")
                            .max_height(list_max)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                object_list_rows_ui(
                                    ui,
                                    &mut objects,
                                    &mut selected,
                                    &mut selected_ids,
                                    &mut selection_anchor,
                                    &mut changed,
                                    &mut smart_snap_enabled,
                                );
                            });
                        ui.separator();
                        object_list_actions_ui(
                            ui,
                            &mut objects,
                            &mut selected,
                            &mut selected_ids,
                            &mut changed,
                        );
                    });
            });
        crate::cvd_sim::exclude_indicator_left_panel(ctx, cvd_panel.response.rect);

        // 選択変更の既定タブ適用はここに集約する。一覧クリックは左パネル closure 内で
        // `selected` を更新するため、その完了後かつ右詳細パネル描画前なら同じフレームで反映できる。
        prop_tab = text_prop_tab_after_selection_change(
            self.text_prop_tab_selection,
            selected,
            prop_tab,
            &objects,
        );
        self.text_prop_tab_selection = selected;

        // ── 右パネル: 詳細設定 (選択オブジェクトの編集) ──
        // 選択が窓なら、本文が枠から溢れているかを fonts 込みで判定 (常時表示の本文欄を
        // 赤枠警告にする)。窓以外は計算しない (ensure_comic_fonts はロード済みなら Arc
        // clone を返すだけだが、無駄な呼び出しを避ける)。
        let window_overflow = {
            let sel_win = selected
                .and_then(|id| objects.iter().find(|o| o.id == id))
                .map(|o| matches!(o.kind, AnnotationKind::MessageWindow(_)))
                .unwrap_or(false);
            if sel_win {
                // 参照フォント (カスタム/pack) も含めてロードしてから判定する。base のみの
                // ensure_comic_fonts() だと未ロードフォントの窓で fallback metrics になり
                // overflow 警告がずれる (Codex P3)。warm なら cache 済み Arc を返すだけ。
                let fonts = self.ensure_comic_fonts_for(&objects);
                match (
                    fonts.as_deref(),
                    selected.and_then(|id| objects.iter().find(|o| o.id == id)),
                ) {
                    (Some(f), Some(o)) => matches!(
                        &o.kind,
                        AnnotationKind::MessageWindow(w)
                            if comic_core::message_window_overflows(w, f)
                    ),
                    _ => false,
                }
            } else {
                false
            }
        };
        // しっぽ stash は App 状態だが、closure は self を借りないので `objects` と同様に
        // 一旦ローカルへ取り出して &mut を渡し、closure 後に書き戻す。
        let mut tail_stash = std::mem::take(&mut self.comic_tail_stash);
        let cvd_panel = egui::Area::new(egui::Id::unique("text_detail_panel"))
            .fixed_pos(detail_rect.min)
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                if append_undo_pending {
                    ui.disable();
                }
                ui.interact(
                    detail_rect,
                    egui::Id::unique("text_detail_panel_click_sink"),
                    egui::Sense::click_and_drag(),
                );
                egui::Frame::popup(ui.style())
                    .fill(egui::Color32::from_rgba_unmultiplied(20, 20, 20, 235))
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 40),
                    ))
                    .corner_radius(6.0)
                    .show(ui, |ui| {
                        crate::os_theme::apply_dark_ui(ui);
                        ui.set_min_width(PANEL_W);
                        ui.set_max_width(PANEL_W);
                        ui.strong("詳細設定");
                        ui.separator();
                        ui.allocate_ui_with_layout(
                            egui::vec2(PANEL_W, body_height),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
                                    .id_salt("text_detail_scroll")
                                    .max_height(body_height)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        if selected_ids.len() >= 2 {
                                            let fonts = self.ensure_comic_fonts_for(&objects);
                                            alignment_controls_ui(
                                                ui,
                                                &mut objects,
                                                &selected_ids,
                                                fonts.as_deref(),
                                                (sw, sh),
                                                &mut align_reference,
                                                &mut distribute_mode,
                                                &mut changed,
                                            );
                                        } else if let Some(o) = selected
                                            .and_then(|id| objects.iter_mut().find(|o| o.id == id))
                                        {
                                            let mut pctx = PresetCtx {
                                                text: &preset_text,
                                                shape: &preset_shape,
                                                window: &preset_window,
                                                name_input: &mut preset_name_input,
                                                reqs: &mut preset_reqs,
                                            };
                                            edit_object_ui(
                                                ui,
                                                o,
                                                &mut prop_tab,
                                                &mut changed,
                                                &mut open_stamp_replace,
                                                &mut open_font_picker,
                                                &mut pctx,
                                                &mut tail_stash,
                                                window_overflow,
                                            );
                                        } else {
                                            ui.label(
                                                egui::RichText::new(
                                                    "左の一覧で選択 / キャンバスをクリックで選択\nドラッグで移動・ハンドルで変形",
                                                )
                                                .small()
                                                .color(egui::Color32::from_gray(170)),
                                            );
                                        }
                                    });
                            },
                        );
                    });
            });
        crate::cvd_sim::exclude_indicator_right_panel(ctx, cvd_panel.response.rect);
        // しっぽ stash を書き戻す (closure で更新された分を App 状態へ反映)。
        self.comic_tail_stash = tail_stash;
        // 一覧パネルの削除など (object_list_actions_ui は stash を知らない) で消えた
        // オブジェクトの stash を毎フレーム prune する。next_id = max+1 なので、消した
        // 最大 id を放置すると新規オブジェクトが同 id を再利用して別物のしっぽを復元して
        // しまう (Codex P2)。`objects` は書き戻し前の最新状態。
        self.comic_tail_stash
            .retain(|id, _| objects.iter().any(|o| o.id == *id));

        // 追加ボタンはダイアログを開く (実際の追加はダイアログ側)。
        if open_bubble_dialog {
            self.text_add_bubble_dialog = true;
        }
        if open_annotation_dialog {
            self.text_add_annotation_dialog = true;
        }
        if open_window_dialog {
            self.text_add_window_dialog = true;
        }
        if open_stamp_dialog {
            // 新規追加 (差し替え対象なし)。
            self.stamp_dialog_replace_target = None;
            self.text_add_stamp_dialog = true;
        }
        if open_stamp_replace {
            // 詳細パネルの「別のスタンプに変更」: 選択中スタンプを差し替え対象にする。
            self.stamp_dialog_replace_target = selected;
            self.text_add_stamp_dialog = true;
        }
        if open_onomatopoeia_dialog {
            self.text_add_onomatopoeia_dialog = true;
        }
        if open_font_picker {
            // 選択中テキストのフォントを見本から選ぶダイアログを開く。
            self.text_font_dialog_target = selected;
            self.text_font_dialog_filter.clear();
            if self.text_font_dialog_sample.is_empty() {
                self.text_font_dialog_sample = "あア永 Ag".to_string();
            }
            self.font_sample_cache.clear();
            self.text_font_dialog = true;
        }

        // プリセット要求の処理 (保存 / 更新 / 削除)。名前入力を書き戻し、操作が効いたら
        // changed を立てて下の保存 + 再ベイクに乗せる。
        self.comic_preset_name_input = preset_name_input;
        if let Some(target) = preset_reqs.save {
            if self.save_current_as_preset(&mut objects, selected, target) {
                changed = true;
            }
        }
        if let Some((target, id)) = preset_reqs.update {
            if self.update_user_preset(&mut objects, selected, target, &id) {
                changed = true;
            }
        }
        if let Some(id) = preset_reqs.delete {
            if self.delete_user_preset(&mut objects, &id) {
                changed = true;
            }
        }

        // 位置プリセット (上/中/下/中央) のウィンドウは pivot をソース寸法に対して解決する。
        // 何か編集された (changed) フレームだけ実行し、対象が非 Free のウィンドウのときに限る。
        // 解決は冪等なので、配置と無関係な編集で呼んでも同じ pivot になる (Free はドラッグで
        // 置いた位置を保持)。プリセット適用で位置が変わった直後にも効く。
        if changed {
            // The panel edits a local document removed from comic_docs. Admit
            // its first changed draft before publishing it back to the owner.
            self.invalidate_book_append_undo();
            if let Some(id) = selected {
                let is_positioned_window = objects.iter().any(|o| {
                    o.id == id
                        && matches!(
                            &o.kind,
                            AnnotationKind::MessageWindow(w) if w.position != WindowPosition::Free
                        )
                });
                if is_positioned_window {
                    let fonts = self.ensure_comic_fonts();
                    resolve_window_placement(&mut objects, id, sw, sh, fonts.as_deref());
                }
            }
        }

        // 書き戻し。編集中は毎フレーム DB へ書かず (Codex P2)、メモリ更新 + 再ベイクに留め、
        // 編集が止まってから (デバウンス) / 退場時に 1 度だけ comic.db + サイドカーへ保存する。
        self.text_selected = selected;
        self.text_selected_ids = selected_ids;
        self.text_list_selection_anchor = selection_anchor;
        self.text_align_reference = align_reference;
        self.text_distribute_mode = distribute_mode;
        self.text_prop_tab = prop_tab;
        const DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(700);
        let save_now = if changed {
            self.mark_comic_dirty();
            self.text_dirty_at = Some(std::time::Instant::now());
            false
        } else {
            self.text_dirty_at
                .map(|t| t.elapsed() >= DEBOUNCE)
                .unwrap_or(false)
        };
        if save_now {
            // save_comic_objects が comic_docs へも書き戻す。
            self.save_comic_objects(fs_idx, &key, &objects);
            self.text_dirty_at = None;
        } else {
            self.comic_docs.insert(key, objects);
        }
        // プレビュー解像度の変更を適用 (R2 perf)。次フレームの ensure_comic_composite_texture が
        // preview_scale 不一致で cache miss → 新倍率で焼き直す。設定は永続化する。
        if let Some(scale) = preview_scale_req {
            if self.settings.text_preview_scale != scale {
                self.settings.text_preview_scale = scale;
                self.settings.save();
                ctx.request_repaint();
            }
        }
        if smart_snap_enabled != initial_smart_snap_enabled {
            self.settings.text_smart_snap_enabled = smart_snap_enabled;
            self.settings.save();
        }
        if close {
            self.reset_text_mode();
        }
        // 左右ボタンで対象ページを切り替える。注釈はページごとなので、現在ページの
        // 作業セットを確定してから入り直す (消しゴムの `switch_erase_target_in_spread`
        // と同じ約束)。退避は触らないので、ボタンはトグルとして使い続けられる。
        if let Some(new_idx) = switch_target_to {
            self.switch_text_target_in_spread(new_idx);
        }
    }

    /// 「吹き出しを追加」形状ピッカー。形状プレビューのグリッドからクリックで追加する
    /// (ラボの「吹き出しを追加」ダイアログ相当)。
    fn draw_text_add_bubble_dialog(&mut self, ctx: &egui::Context) {
        if !self.text_add_bubble_dialog {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            self.text_add_bubble_dialog = false;
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            self.text_add_bubble_dialog = false;
            return;
        };
        let (sw, sh) = self.source_dims_for_idx(fs_idx).unwrap_or((1000.0, 1000.0));
        let font_key = crate::comic_overlay::COMIC_FONT_KEY.to_string();

        let mut open = true;
        let mut chosen: Option<BubblePreset> = None;
        let avail = ctx.content_rect();
        let default_w = (avail.width() - 24.0).clamp(360.0, 600.0);
        let default_h = (avail.height() - 120.0).clamp(240.0, 560.0);
        let frame = egui::Frame::window(ctx.global_style().as_ref())
            .fill(egui::Color32::from_rgba_unmultiplied(24, 24, 26, 248))
            .stroke(egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 70),
            ));
        egui::Window::new("吹き出しを追加")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("text_add_bubble_dialog"))
            .order(egui::Order::Foreground)
            .frame(frame)
            .collapsible(false)
            .resizable(true)
            .default_size([default_w, default_h])
            .default_pos(avail.center() - egui::vec2(default_w, default_h) * 0.5)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::os_theme::apply_dark_ui(ui);
                ui.label(
                    egui::RichText::new("形を選んでください。クリックで追加します。")
                        .size(12.0)
                        .color(egui::Color32::from_gray(190)),
                );
                ui.separator();
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let cols = ((ui.available_width() / (PRESET_CELL_W + 8.0)).floor()
                            as usize)
                            .max(1);
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                        for chunk in BubblePreset::ALL.chunks(cols) {
                            ui.horizontal_top(|ui| {
                                for &preset in chunk {
                                    if draw_bubble_preset_thumbnail(ui, preset) {
                                        chosen = Some(preset);
                                    }
                                }
                            });
                        }
                    });
            });

        self.text_add_bubble_dialog = open;
        if let Some(preset) = chosen {
            if !self.admit_book_append_followup_mutation() {
                return;
            }
            let mut objs = self.comic_docs.remove(&key).unwrap_or_default();
            let id = next_id(&objs);
            let z = objs.len() as i32;
            // 画像中心に、ソース寸法に合わせたサイズで配置 (build_bubble は auto_size=true
            // なのでセリフ文字数に合わせて自動でフィットする)。
            let pivot = (sw * 0.5, sh * 0.5);
            let mut b = preset.build_bubble(pivot, &font_key);
            // ソース解像度に合わせて文字サイズだけ調整 (既定 40px はラボ基準)。
            b.text.size_px = (sh * 0.035).clamp(24.0, 96.0);
            let mut o = AnnotationObject::new_bubble(id, pivot, b);
            o.z = z;
            objs.push(o);
            self.text_selected = Some(id);
            self.save_comic_objects(fs_idx, &key, &objs);
            self.text_dirty_at = None;
            self.mark_comic_dirty();
            self.text_add_bubble_dialog = false;
        }
    }

    /// 枠・番号バッジなど、スクリーンショット向け注釈プリセットの追加ダイアログ。
    fn draw_text_add_annotation_dialog(&mut self, ctx: &egui::Context) {
        if !self.text_add_annotation_dialog {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            self.text_add_annotation_dialog = false;
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            self.text_add_annotation_dialog = false;
            return;
        };
        let (sw, sh) = self.source_dims_for_idx(fs_idx).unwrap_or((1000.0, 1000.0));

        for cursor in AnnotationPreset::CURSORS {
            let source = comic_core::StampSource::Emoji(
                cursor
                    .cursor_key()
                    .expect("cursor preset has a key")
                    .to_string(),
            );
            self.ensure_stamp_thumb(ctx, &source);
        }
        let cursor_thumbs = self.stamp_thumb_cache.clone();

        // IME 変換中の Enter/Escape を奪わない。Window closure より前で必ず捕捉する。
        let enter_pressed = self.dialog_enter_pressed(ctx);
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let mut preset = self.text_annotation_preset;
        let mut shape_color = self.text_annotation_shape_color;
        let mut marker_color = self.text_annotation_marker_color;
        let mut stroke = self.text_annotation_stroke;
        let mut open = true;
        let mut add_requested = false;
        let mut cancel_requested = false;
        let avail = ctx.content_rect();
        let default_size = egui::vec2((avail.width() - 32.0).clamp(420.0, 600.0), 430.0);
        let frame = egui::Frame::window(ctx.global_style().as_ref())
            .fill(egui::Color32::from_rgba_unmultiplied(24, 24, 26, 248))
            .stroke(egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 70),
            ));
        egui::Window::new("注釈を追加")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("text_add_annotation_dialog"))
            .order(egui::Order::Foreground)
            .frame(frame)
            .collapsible(false)
            .resizable(false)
            .default_size(default_size)
            .default_pos(avail.center() - default_size * 0.5)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::os_theme::apply_dark_ui(ui);
                let (add_clicked, cancel_clicked) = annotation_dialog_contents_ui(
                    ui,
                    &mut preset,
                    &mut shape_color,
                    &mut marker_color,
                    &mut stroke,
                    &cursor_thumbs,
                    sw.max(sh),
                );
                add_requested |= add_clicked || enter_pressed;
                cancel_requested |= cancel_clicked || escape_pressed;
            });

        self.text_annotation_preset = preset;
        self.text_annotation_shape_color = shape_color;
        self.text_annotation_marker_color = marker_color;
        self.text_annotation_stroke = stroke;
        if cancel_requested {
            open = false;
        }
        self.text_add_annotation_dialog = open;
        if !add_requested || cancel_requested {
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }

        let mut objects = self.comic_docs.remove(&key).unwrap_or_default();
        let id = next_id(&objects);
        let z = objects.len() as i32;
        let pivot = (sw * 0.3, sh * 0.3);
        let badge_number = next_step_badge_number(&objects);
        let mut object = if let Some(stamp) = build_annotation_cursor_stamp(preset, (sw, sh)) {
            AnnotationObject::new_stamp(id, pivot, stamp)
        } else {
            let color = if preset.is_marker() {
                marker_color
            } else {
                shape_color
            };
            let bubble = build_annotation_bubble(
                preset,
                color,
                stroke.width_px(sw.max(sh)),
                (sw, sh),
                badge_number,
                crate::comic_overlay::COMIC_FONT_KEY,
            );
            AnnotationObject::new_bubble(id, pivot, bubble)
        };
        object.z = z;
        objects.push(object);
        self.comic_docs.insert(key, objects);
        self.text_selected = Some(id);
        // 「テキスト追加」と同じくメモリ更新 + debounce 保存へ載せる。フレーム末の
        // commit_comic_undo_on_settle がこの追加を 1 undo エントリとして確定する。
        self.text_dirty_at = Some(std::time::Instant::now());
        self.mark_comic_dirty();
        self.text_add_annotation_dialog = false;
    }

    /// 「ウィンドウを追加」スタイルピッカー。定義済みスタイルのボタンからクリックで追加する。
    fn draw_text_add_window_dialog(&mut self, ctx: &egui::Context) {
        if !self.text_add_window_dialog {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            self.text_add_window_dialog = false;
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            self.text_add_window_dialog = false;
            return;
        };
        let (sw, sh) = self.source_dims_for_idx(fs_idx).unwrap_or((1000.0, 1000.0));
        let font_key = crate::comic_overlay::COMIC_FONT_KEY.to_string();

        let mut open = true;
        let mut chosen: Option<usize> = None;
        let avail = ctx.content_rect();
        let default_w = (avail.width() - 24.0).clamp(320.0, 540.0);
        let default_h = (avail.height() - 120.0).clamp(220.0, 460.0);
        let frame = egui::Frame::window(ctx.global_style().as_ref())
            .fill(egui::Color32::from_rgba_unmultiplied(24, 24, 26, 248))
            .stroke(egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 70),
            ));
        egui::Window::new("メッセージウィンドウを追加")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("text_add_window_dialog"))
            .order(egui::Order::Foreground)
            .frame(frame)
            .collapsible(false)
            .resizable(true)
            .default_size([default_w, default_h])
            .default_pos(avail.center() - egui::vec2(default_w, default_h) * 0.5)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::os_theme::apply_dark_ui(ui);
                ui.label(
                    egui::RichText::new("デザインを選んでください。クリックで追加します。")
                        .size(12.0)
                        .color(egui::Color32::from_gray(190)),
                );
                ui.separator();
                egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let cols =
                            ((ui.available_width() / (WIN_CELL_W + 8.0)).floor() as usize).max(1);
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                        for chunk in (0..WIN_PRESETS.len()).collect::<Vec<_>>().chunks(cols) {
                            ui.horizontal_top(|ui| {
                                for &i in chunk {
                                    if draw_winpreset_thumbnail(ui, &WIN_PRESETS[i]) {
                                        chosen = Some(i);
                                    }
                                }
                            });
                        }
                    });
            });

        self.text_add_window_dialog = open;
        if let Some(i) = chosen {
            if !self.admit_book_append_followup_mutation() {
                return;
            }
            let p = &WIN_PRESETS[i];
            let mut objs = self.comic_docs.remove(&key).unwrap_or_default();
            let id = next_id(&objs);
            let z = objs.len() as i32;
            let mut w = MessageWindowObject {
                position: WindowPosition::Free,
                half_w: (sw * 0.4).max(120.0),
                half_h: (sh * 0.12).max(60.0),
                frame: p.frame,
                fill_mode: p.fill_mode,
                fill: p.fill,
                fill_opacity: p.fill_opacity,
                gradient_to: p.gradient_to,
                scrim_dense_side: p.scrim_dense_side,
                corner_px: p.corner_px,
                outline: StrokeStyle {
                    color: p.outline,
                    width_px: p.outline_w,
                },
                ..MessageWindowObject::default()
            };
            w.text.text = "本文".to_string();
            w.text.font_key = font_key.clone();
            w.text.size_px = (sh * 0.03).clamp(20.0, 64.0);
            w.text.color = p.text_color;
            // 名前プレートの本文も同じ既定フォントにしておく (ラボと同様。名前フォントを
            // 個別に変える UI は無いので、作成時に有効なフォントを焼き付ける)。
            w.name_plate.name.font_key = font_key.clone();
            let mut o = AnnotationObject::new_message_window(id, (sw * 0.5, sh * 0.8), w);
            o.z = z;
            objs.push(o);
            self.text_selected = Some(id);
            self.save_comic_objects(fs_idx, &key, &objs);
            self.text_dirty_at = None;
            self.mark_comic_dirty();
            self.text_add_window_dialog = false;
        }
    }

    /// オノマトペプリセットの `font_candidate` を実フォントキーへ解決する。列挙済みの
    /// `comic_available_fonts` から区切り無視の部分一致で探し、見つからなければ既定
    /// フォント ("ui") を返す (= 追加パック未導入時はシステム既定で焼かれる)。
    /// 呼び出し前に `ensure_comic_font_registry()` を済ませておくこと。
    fn resolve_onomatopoeia_font(&self, candidate: &str) -> String {
        self.comic_available_fonts
            .iter()
            .find(|a| crate::font_assets::font_name_matches_candidate(&a.key, candidate))
            .map(|a| a.key.clone())
            .unwrap_or_else(|| crate::comic_overlay::COMIC_FONT_KEY.to_string())
    }

    /// オノマトペプリセットを実フォントで comic-core ベイクし、ピッカー用プレビュー画像を
    /// 返す。回転は意図的に省く (字形を比べやすく)。既定フォントすら無ければ `None`。
    fn render_onomatopoeia_preview(
        &mut self,
        preset: OnomatopoeiaPreset,
        font_key: &str,
    ) -> Option<egui::ColorImage> {
        let mut block = preset.build_text(font_key);
        block.size_px = block.size_px.clamp(50.0, 92.0);
        // フォントをロード (参照フォントを含む FontSet を得る)。
        let probe = AnnotationObject::new_text(0, (0.0, 0.0), block.clone());
        let fonts = self.ensure_comic_fonts_for(std::slice::from_ref(&probe))?;
        let font = fonts.get(font_key)?;
        let layout = comic_core::layout_text(&block, font);
        let outline_pad = block.outline.map(|s| s.width_px).unwrap_or(0.0);
        let pad = (outline_pad + 12.0).ceil();
        let w = ((layout.bounds.0 + pad * 2.0).ceil() as usize).clamp(1, 1600);
        let h = ((layout.bounds.1 + pad * 2.0).ceil() as usize).clamp(1, 1200);
        let obj = AnnotationObject::new_text(0, (pad, pad), block);
        let overlay = comic_core::bake_overlay(&[obj], w, h, &fonts);
        Some(egui::ColorImage::from_rgba_unmultiplied(
            [overlay.w, overlay.h],
            &overlay.pixels,
        ))
    }

    /// オノマトペプリセットのサムネイルテクスチャを遅延構築 + キャッシュして返す。
    /// キーは `<label>|<text>|<解決フォント>`。呼び出し前に registry を ensure すること。
    fn onomatopoeia_thumb_texture(
        &mut self,
        ctx: &egui::Context,
        preset: OnomatopoeiaPreset,
    ) -> Option<egui::TextureHandle> {
        let font_key = self.resolve_onomatopoeia_font(preset.font_candidate);
        let cache_key = format!("{}|{}|{}", preset.label, preset.text, font_key);
        if let Some(tex) = self.onomatopoeia_thumb_cache.get(&cache_key) {
            return Some(tex.clone());
        }
        let img = self.render_onomatopoeia_preview(preset, &font_key)?;
        let tex_name = format!(
            "onomato_preview_{}",
            crate::font_assets::font_lookup_key(&cache_key)
        );
        let tex = ctx.load_texture(tex_name, img, egui::TextureOptions::LINEAR);
        self.onomatopoeia_thumb_cache.insert(cache_key, tex.clone());
        Some(tex)
    }

    /// 「オノマトペを追加」プリセットピッカー。実フォントで焼いたサムネイルのグリッドから
    /// クリックで標準テキストオブジェクトを追加する (ラボ準拠)。オノマトペは各プリセットが
    /// OFL フォントを指定する前提なので、追加パック未導入時は **追加自体をブロック** し
    /// (システム既定フォントへのフォールバックはしない)、注意書き + 入手ボタンを出す。
    /// 後からパックを導入して保存済みオノマトペの見た目が変わる事故を防ぐため (実機 FB)。
    fn draw_text_add_onomatopoeia_dialog(&mut self, ctx: &egui::Context) {
        if !self.text_add_onomatopoeia_dialog {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            self.text_add_onomatopoeia_dialog = false;
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            self.text_add_onomatopoeia_dialog = false;
            return;
        };
        let (sw, sh) = self.source_dims_for_idx(fs_idx).unwrap_or((1000.0, 1000.0));
        let pack_installed = crate::editing_addon::is_installed();

        // サムネイルは &mut self が要るので read-only クロージャの前に用意する
        // (スタンプピッカーと同じ流儀)。全プリセットのフォントを 1 回の FontSet 再構築で
        // まとめてロードしてから (= プリセットごとの再構築を避ける)、各サムネを焼く。
        self.ensure_comic_font_registry();
        let probe: Vec<AnnotationObject> = ONOMATOPOEIA_PRESETS
            .iter()
            .map(|p| {
                let fk = self.resolve_onomatopoeia_font(p.font_candidate);
                AnnotationObject::new_text(0, (0.0, 0.0), p.build_text(&fk))
            })
            .collect();
        let _ = self.ensure_comic_fonts_for(&probe);
        let mut cards: Vec<(OnomatopoeiaPreset, Option<egui::TextureHandle>)> =
            Vec::with_capacity(ONOMATOPOEIA_PRESETS.len());
        for &preset in ONOMATOPOEIA_PRESETS {
            let tex = self.onomatopoeia_thumb_texture(ctx, preset);
            cards.push((preset, tex));
        }

        let mut open = true;
        let mut chosen: Option<OnomatopoeiaPreset> = None;
        let mut request_pack = false;
        let avail = ctx.content_rect();
        let default_w = (avail.width() - 24.0).clamp(360.0, 860.0);
        let default_h = (avail.height() - 120.0).clamp(300.0, 660.0);
        let frame = egui::Frame::window(ctx.global_style().as_ref())
            .fill(egui::Color32::from_rgba_unmultiplied(24, 24, 26, 248))
            .stroke(egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 70),
            ));
        egui::Window::new("オノマトペを追加").drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("text_add_onomatopoeia_dialog"))
            .order(egui::Order::Foreground)
            .frame(frame)
            .collapsible(false)
            .resizable(true)
            .default_size([default_w, default_h])
            .default_pos(avail.center() - egui::vec2(default_w, default_h) * 0.5)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::os_theme::apply_dark_ui(ui);
                if !pack_installed {
                    ui.label(
                        egui::RichText::new(
                            "オノマトペ用の装飾フォントは編集用追加パックに含まれます。",
                        )
                        .size(12.0)
                        .color(egui::Color32::from_rgb(220, 180, 90)),
                    );
                    ui.label(
                        egui::RichText::new(
                            "未導入のため追加できません。下のボタンから追加パックを導入してください。",
                        )
                        .size(11.0)
                        .color(egui::Color32::from_gray(170)),
                    );
                    if ui.button("編集用追加パックを入手…").clicked() {
                        request_pack = true;
                    }
                    ui.separator();
                }
                ui.label(
                    egui::RichText::new(
                        "フォントごとのサンプルを選んでください。クリックで追加します。",
                    )
                    .size(11.0)
                    .color(egui::Color32::from_gray(180)),
                );
                ui.separator();
                egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // パック未導入時はカードを無効化して追加をブロックする (見本は見える
                        // が灰色 + 非クリック。OFL フォント前提なのでフォールバック追加しない)。
                        ui.add_enabled_ui(pack_installed, |ui| {
                            let cols = ((ui.available_width() / (ONOMATO_CELL_W + 10.0)).floor()
                                as usize)
                                .max(1);
                            ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                            for chunk in cards.chunks(cols) {
                                ui.horizontal_top(|ui| {
                                    for (preset, tex) in chunk {
                                        if draw_onomatopoeia_card(ui, *preset, tex.as_ref()) {
                                            chosen = Some(*preset);
                                        }
                                    }
                                });
                            }
                        });
                    });
            });

        self.text_add_onomatopoeia_dialog = open;
        if request_pack {
            // 明示クリックなのでこのセッションで辞退済みでも開く。
            self.editing_addon_declined_session = false;
            self.maybe_prompt_editing_addon();
        }
        // パック未導入時は追加をブロック (カード無効化に加えた防御。OFL フォント前提)。
        if let Some(preset) = chosen.filter(|_| pack_installed) {
            self.add_onomatopoeia_object(fs_idx, &key, preset, sw, sh);
            self.text_add_onomatopoeia_dialog = false;
        }
    }

    /// オノマトペプリセットを標準テキストオブジェクトとして画像中央へ追加し、永続化する。
    /// サイズはソース寸法に比例スケールし、回転はプリセット値を適用する。
    fn add_onomatopoeia_object(
        &mut self,
        fs_idx: usize,
        key: &str,
        preset: OnomatopoeiaPreset,
        sw: f32,
        sh: f32,
    ) {
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        self.ensure_comic_font_registry();
        let font_key = self.resolve_onomatopoeia_font(preset.font_candidate);
        let mut tb = preset.build_text(&font_key);
        // プリセットは ~760px 基準のラボ寸法。ソース解像度に比例させる (相対比は保つ)。
        let scale = (sh / 760.0).clamp(0.4, 12.0);
        tb.size_px = (preset.size_px * scale).clamp(20.0, sh * 0.45);
        // レイアウト寸法を測って画像中央へ寄せる (単独テキストの pivot は左上)。
        let probe = AnnotationObject::new_text(0, (0.0, 0.0), tb.clone());
        let fonts = self.ensure_comic_fonts_for(std::slice::from_ref(&probe));
        let (lw, lh) = text_layout_size(&tb, fonts.as_deref());
        let pivot = (sw * 0.5 - lw * 0.5, sh * 0.5 - lh * 0.5);

        let mut objs = self.comic_docs.remove(key).unwrap_or_default();
        let id = next_id(&objs);
        let z = objs.len() as i32;
        let mut o = AnnotationObject::new_text(id, pivot, tb);
        o.rotation_rad = preset.rotation_deg.to_radians();
        o.z = z;
        objs.push(o);
        self.text_selected = Some(id);
        self.save_comic_objects(fs_idx, key, &objs);
        self.text_dirty_at = None;
        self.mark_comic_dirty();
    }

    /// フォント `font_key` で見本テキストを 1 行ベイクして RGBA 画像にする。
    ///
    /// ピッカー専用に、共有 FontSet (`comic_fonts`) を**触らず**フォントを単発で
    /// read+parse して焼く。共有 FontSet を rebuild すると、一覧スクロールで新フォントを
    /// 見るたびに既ロード分まで再 read/再 parse され O(n^2) になる (Codex P2)。単発 parse
    /// なら 1 フォント = 1 read + 1 parse で、呼び出し側の 1 フレーム予算で律速できる。
    /// パス不明 / read / parse 失敗時は `None` (= カードに見本を出さない)。
    fn render_font_sample(
        &self,
        font_key: &str,
        sample: &str,
        px: f32,
    ) -> Option<egui::ColorImage> {
        let path = self.comic_font_paths.get(font_key)?;
        let bytes = std::fs::read(path).ok()?;
        let font = comic_core::LoadedFont::from_bytes(font_key.to_string(), bytes).ok()?;
        // 1 カードが巨大テクスチャを確保しないよう見本長を制限する (フィールドは編集可)。
        let sample: String = sample.chars().take(40).collect();
        let block = TextBlock {
            text: sample,
            font_key: font_key.to_string(),
            size_px: px,
            color: Rgba::BLACK,
            orientation: Orientation::Horizontal,
            ..TextBlock::default()
        };
        let layout = comic_core::layout_text(&block, &font);
        let pad = 6.0f32;
        let w = ((layout.bounds.0 + pad * 2.0).ceil() as usize).clamp(1, 2000);
        let h = ((layout.bounds.1 + pad * 2.0).ceil() as usize).clamp(1, 400);
        let mut set = comic_core::FontSet::new();
        set.insert(font);
        let obj = AnnotationObject::new_text(0, (pad, pad), block);
        let overlay = comic_core::bake_overlay(&[obj], w, h, &set);
        Some(egui::ColorImage::from_rgba_unmultiplied(
            [overlay.w, overlay.h],
            &overlay.pixels,
        ))
    }

    /// フォント見本テクスチャを遅延構築 + キャッシュして返す。キーは `(font_key, 見本)`。
    /// 描画失敗は `font_sample_failed` に記録して毎フレームの再試行を防ぐ (Codex P3)。
    fn font_sample_texture(
        &mut self,
        ctx: &egui::Context,
        font_key: &str,
    ) -> Option<egui::TextureHandle> {
        let sample = self.text_font_dialog_sample.clone();
        let cache_key = (font_key.to_string(), sample.clone());
        if let Some(tex) = self.font_sample_cache.get(&cache_key) {
            return Some(tex.clone());
        }
        if self.font_sample_failed.contains(font_key) {
            return None;
        }
        let Some(img) = self.render_font_sample(font_key, &sample, 30.0) else {
            self.font_sample_failed.insert(font_key.to_string());
            return None;
        };
        let tex_name = format!(
            "font_sample_{}_{}",
            crate::font_assets::font_lookup_key(font_key),
            crate::font_assets::font_lookup_key(&sample)
        );
        let tex = ctx.load_texture(tex_name, img, egui::TextureOptions::LINEAR);
        self.font_sample_cache.insert(cache_key, tex.clone());
        Some(tex)
    }

    /// フォント選択ダイアログの 1 カード (上に見本ストリップ、下にフォント名)。クリックで
    /// true。`allow_build` のときだけ見本テクスチャを焼く (1 フレーム予算)。
    fn draw_font_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        key: &str,
        selected: bool,
        allow_build: bool,
    ) -> bool {
        let (rect, resp) = allocate_font_card(ui);
        let hovered = resp.hovered();
        let painter = ui.painter_at(rect);
        let bg = if selected {
            egui::Color32::from_rgb(50, 70, 100)
        } else if hovered {
            egui::Color32::from_rgb(58, 58, 64)
        } else {
            egui::Color32::from_rgb(40, 40, 44)
        };
        painter.rect_filled(rect, 4.0, bg);
        painter.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(
                if selected { 2.0 } else { 1.0 },
                if selected || hovered {
                    egui::Color32::from_rgb(150, 195, 255)
                } else {
                    egui::Color32::from_gray(70)
                },
            ),
            egui::StrokeKind::Inside,
        );
        let pad = 6.0;
        let name_band = 22.0;
        let sample_h = (FONT_CARD_H - pad * 2.0 - name_band).max(8.0);
        let sample_area = egui::Rect::from_min_size(
            rect.min + egui::vec2(pad, pad),
            egui::vec2(FONT_CARD_W - pad * 2.0, sample_h),
        );
        // 黒文字の見本が読めるよう明るいストリップを敷く。
        painter.rect_filled(sample_area, 2.0, egui::Color32::from_gray(235));
        let tex = if allow_build {
            self.font_sample_texture(ctx, key)
        } else {
            self.font_sample_cache
                .get(&(key.to_string(), self.text_font_dialog_sample.clone()))
                .cloned()
        };
        if let Some(tex) = tex {
            let sz = tex.resolution_vec2();
            if sz.x > 0.0 && sz.y > 0.0 {
                let scale = (sample_area.width() / sz.x)
                    .min(sample_area.height() / sz.y)
                    .min(1.0);
                let draw = egui::vec2(sz.x * scale, sz.y * scale);
                let origin = sample_area.center() - draw * 0.5;
                painter.image(
                    tex.id(),
                    egui::Rect::from_min_size(origin, draw),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
        }
        painter.text(
            egui::pos2(rect.min.x + 8.0, rect.max.y - pad - name_band * 0.5),
            egui::Align2::LEFT_CENTER,
            key,
            egui::FontId::proportional(12.0),
            egui::Color32::WHITE,
        );
        resp.clicked()
    }

    /// フォント選択ダイアログ。見本テキスト + 絞り込み + カテゴリ (すべて/追加パック/
    /// ユーザー/システム) でフィルタした一覧を、可視行だけ実フォントで焼いて見せる
    /// (`show_rows` 仮想化 + 1 フレーム予算でカクつきを防ぐ)。選んだフォントを対象
    /// テキストの font_key に設定して再ベイクする。
    fn draw_text_font_dialog(&mut self, ctx: &egui::Context) {
        if !self.text_font_dialog {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            self.text_font_dialog = false;
            return;
        };
        let Some(target) = self.text_font_dialog_target else {
            self.text_font_dialog = false;
            return;
        };
        let Some(page_key) = self.page_path_key(fs_idx) else {
            self.text_font_dialog = false;
            return;
        };
        self.ensure_comic_font_registry();

        // 一覧スナップショット (フィルタ適用) と現在のフォントを closure 前に用意する。
        let filter_lc = self.text_font_dialog_filter.to_lowercase();
        let cat = self.text_font_dialog_category;
        let visible: Vec<String> = self
            .comic_available_fonts
            .iter()
            .filter(|a| {
                (filter_lc.is_empty() || a.key.to_lowercase().contains(&filter_lc))
                    && (cat.is_none() || cat == Some(a.category))
            })
            .map(|a| a.key.clone())
            .collect();
        let current_key = self
            .comic_docs
            .get(&page_key)
            .and_then(|objs| objs.iter().find(|o| o.id == target))
            .and_then(|o| o.text_block().map(|tb| tb.font_key.clone()))
            .unwrap_or_default();
        let pack_count = self
            .comic_available_fonts
            .iter()
            .filter(|a| a.category == crate::font_assets::FontCategory::Pack)
            .count();

        let mut open = true;
        let mut chosen: Option<String> = None;
        let mut pick_file = false;
        let avail = ctx.content_rect();
        let default_w = (avail.width() - 24.0).clamp(360.0, 760.0);
        let default_h = (avail.height() - 120.0).clamp(320.0, 600.0);
        let frame = egui::Frame::window(ctx.global_style().as_ref())
            .fill(egui::Color32::from_rgba_unmultiplied(24, 24, 26, 248))
            .stroke(egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 70),
            ));
        egui::Window::new("フォントを見本から選択")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("text_font_dialog"))
            .order(egui::Order::Foreground)
            .frame(frame)
            .collapsible(false)
            .resizable(true)
            .default_size([default_w, default_h])
            .default_pos(avail.center() - egui::vec2(default_w, default_h) * 0.5)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::os_theme::apply_dark_ui(ui);
                ui.horizontal(|ui| {
                    let sample_label = ui.label("見本");
                    if crate::ime_focus::add_singleline(
                        ui,
                        &mut self.text_font_dialog_sample,
                        None,
                        |edit| edit.desired_width(180.0),
                    )
                    .labelled_by(sample_label.id)
                    .changed()
                    {
                        self.font_sample_cache.clear();
                    }
                    ui.label("絞り込み");
                    crate::ime_focus::add_singleline(
                        ui,
                        &mut self.text_font_dialog_filter,
                        None,
                        |edit| edit.desired_width(140.0).hint_text("フォント名"),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("ファイルから追加…").clicked() {
                            pick_file = true;
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("種別");
                    ui.selectable_value(&mut self.text_font_dialog_category, None, "すべて");
                    ui.selectable_value(
                        &mut self.text_font_dialog_category,
                        Some(crate::font_assets::FontCategory::Pack),
                        format!("追加パック ({pack_count})"),
                    );
                    ui.selectable_value(
                        &mut self.text_font_dialog_category,
                        Some(crate::font_assets::FontCategory::User),
                        "ユーザー追加",
                    );
                    ui.selectable_value(
                        &mut self.text_font_dialog_category,
                        Some(crate::font_assets::FontCategory::System),
                        "システム",
                    );
                });
                ui.separator();

                let avail_w = ui.available_width();
                let cols = ((avail_w / (FONT_CARD_W + 8.0)).floor() as usize).max(1);
                let rows = visible.len().div_ceil(cols);
                // 1 フレームに新規ラスタライズするカード数を制限 (開封 / スクロールで
                // フォント parse + texture upload が UI を止めないよう、残りは次フレーム以降)。
                let mut build_budget = 4i32;
                let mut need_repaint = false;

                show_font_card_rows(ui, rows, |ui, row_range| {
                    for row in row_range {
                        ui.horizontal(|ui| {
                            for col in 0..cols {
                                let idx = row * cols + col;
                                let Some(key) = visible.get(idx) else {
                                    break;
                                };
                                let selected = key == &current_key;
                                // 構築済み (テクスチャ有) か失敗済みなら予算を消費しない。
                                let settled = self.font_sample_cache.contains_key(&(
                                    key.clone(),
                                    self.text_font_dialog_sample.clone(),
                                )) || self.font_sample_failed.contains(key);
                                let allow = settled || build_budget > 0;
                                if !settled && allow {
                                    build_budget -= 1;
                                }
                                if !settled && !allow {
                                    need_repaint = true;
                                }
                                if self.draw_font_card(ui, ctx, key, selected, allow) {
                                    chosen = Some(key.clone());
                                }
                            }
                        });
                    }
                    if need_repaint {
                        ui.ctx().request_repaint();
                    }
                });
            });

        self.text_font_dialog = open;
        if pick_file {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("フォント", &["ttf", "otf", "ttc"])
                .pick_file()
            {
                if let Some(label) = self.add_user_font_file(&path) {
                    chosen = Some(label);
                }
            }
        }
        if let Some(font_key) = chosen {
            let has_target = self.comic_docs.get(&page_key).is_some_and(|objects| {
                objects
                    .iter()
                    .any(|object| object.id == target && object.text_block().is_some())
            });
            if !has_target || !self.admit_book_append_followup_mutation() {
                return;
            }
            let mut objs = self.comic_docs.remove(&page_key).unwrap_or_default();
            if let Some(tb) = objs
                .iter_mut()
                .find(|o| o.id == target)
                .and_then(|o| o.text_block_mut())
            {
                tb.font_key = font_key.clone();
                tb.preset_link = None; // 個別編集なのでプリセットリンクを解除
            }
            let fonts = self.ensure_comic_fonts_for(&objs);
            // AutoFitText の位置プリセット窓は本文フォントの寸法で高さが決まるので、
            // フォント変更後は pivot を再アンカーする (Codex P2: フォントダイアログ経路は
            // draw_text_panel の changed 解決を通らないため、ここで明示的に解決する)。
            if let Some((sw, sh)) = self.source_dims_for_idx(fs_idx) {
                resolve_window_placement(&mut objs, target, sw, sh, fonts.as_deref());
            }
            self.save_comic_objects(fs_idx, &page_key, &objs);
            self.text_dirty_at = None;
            self.mark_comic_dirty();
            self.text_font_dialog = false;
        }
    }

    /// 選んだフォントファイルをユーザーフォントディレクトリへコピーし、レジストリを
    /// 再列挙して、その表示ラベル (= font_key) を返す。失敗時は `None`。
    fn add_user_font_file(&mut self, path: &std::path::Path) -> Option<String> {
        if !self.admit_book_append_followup_mutation() {
            return None;
        }
        let dir = crate::font_assets::user_fonts_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let file_name = path.file_name()?;
        let dest = dir.join(file_name);
        // 既に同名があればコピーを省く (上書きでロックを避ける)。
        if !dest.exists() && std::fs::copy(path, &dest).is_err() {
            return None;
        }
        // 再列挙してこのフォントを一覧に載せる。
        self.invalidate_comic_fonts(crate::app::comic_fonts::FontInvalidation::FontAdded);
        self.ensure_comic_font_registry();
        self.font_sample_cache.clear();
        self.font_sample_failed.clear();
        // コピー先パスから表示ラベルを導出 (font_assets と同じ規則: stem の _/- を空白に)。
        let stem = dest.file_stem().and_then(|s| s.to_str())?;
        let label = stem.replace(['_', '-'], " ").trim().to_string();
        if label.is_empty() { None } else { Some(label) }
    }

    /// 注釈スタイルプリセット (組み込み + ユーザー) を 1 度だけ組み立てる (Inc 5)。
    /// 組み込みは起動ごとに作り直し、ユーザー分は presets.json から読む。
    pub(crate) fn ensure_comic_presets_loaded(&mut self) {
        if self.comic_presets_loaded {
            return;
        }
        self.comic_presets_loaded = true;
        let font = crate::comic_overlay::COMIC_FONT_KEY;
        let user = crate::comic_presets::load_user_presets();
        let mut text = system_text_presets(font);
        text.extend(user.text);
        let mut shape = system_shape_presets();
        shape.extend(user.shape);
        let mut window = system_window_presets(font);
        window.extend(user.window);
        self.comic_text_presets = text;
        self.comic_shape_presets = shape;
        self.comic_window_presets = window;
    }

    /// 再利用されないユニークな `user:<prefix>-<uuid>` プリセット id を作る。
    ///
    /// UUIDv4 にすることで、プリセットを削除しても同じ id が再発行されない (壁時計に
    /// 依存しない)。インデックス再利用方式だと、削除した id が別ページ (comic.db に
    /// 保存済み) の旧リンクと衝突し、無関係なプリセットに点灯/再適用される (Codex P2/P3)。
    fn next_user_preset_id(&self, prefix: &str) -> String {
        format!("user:{prefix}-{}", uuid::Uuid::new_v4())
    }

    /// 選択オブジェクトの現在のスタイルを新規ユーザープリセットとして保存し、その
    /// プリセットへリンクする。名前は `comic_preset_name_input` (空なら "ユーザー")。
    fn save_current_as_preset(
        &mut self,
        objects: &mut [AnnotationObject],
        selected: Option<u64>,
        target: PresetTarget,
    ) -> bool {
        let Some(sel) = selected else {
            return false;
        };
        let Some(idx) = objects.iter().position(|o| o.id == sel) else {
            return false;
        };
        let name = {
            let n = self.comic_preset_name_input.trim();
            if n.is_empty() {
                "ユーザー".to_string()
            } else {
                n.to_string()
            }
        };
        // どのプリセットバーから要求されたか (target) で保存先の種別を決める。オブジェクト
        // 種別では判定しない (吹き出し/窓でセリフ + 本体/ウィンドウのバーが同時に出るため。
        // Codex P2)。テキストプリセットは TextBlock を持つ全種 (Text/Bubble/Window) で保存可。
        match target {
            PresetTarget::Text => {
                let id = self.next_user_preset_id("t");
                let Some(tb) = objects[idx].text_block() else {
                    return false;
                };
                if !self.admit_book_append_followup_mutation() {
                    return false;
                }
                let preset = TextStylePreset::from_text(id.clone(), name, tb);
                self.comic_text_presets.push(preset);
                if let Some(tbm) = objects[idx].text_block_mut() {
                    tbm.preset_link = Some(id);
                }
            }
            PresetTarget::Shape => {
                let AnnotationKind::Bubble(b) = &objects[idx].kind else {
                    return false;
                };
                if !self.admit_book_append_followup_mutation() {
                    return false;
                }
                let id = self.next_user_preset_id("s");
                let preset = ShapeStylePreset::from_bubble(id.clone(), name, b);
                self.comic_shape_presets.push(preset);
                if let AnnotationKind::Bubble(bb) = &mut objects[idx].kind {
                    if !is_annotation_shape_tag(bb.shape_preset_link.as_deref()) {
                        bb.shape_preset_link = Some(id);
                    }
                }
            }
            PresetTarget::Window => {
                let AnnotationKind::MessageWindow(w) = &objects[idx].kind else {
                    return false;
                };
                if !self.admit_book_append_followup_mutation() {
                    return false;
                }
                let id = self.next_user_preset_id("w");
                let preset = WindowStylePreset::from_window(id.clone(), name, w);
                self.comic_window_presets.push(preset);
                if let AnnotationKind::MessageWindow(ww) = &mut objects[idx].kind {
                    ww.style_preset_link = Some(id);
                }
            }
        }
        self.comic_preset_name_input.clear();
        self.save_comic_presets_to_disk();
        true
    }

    /// 既存ユーザープリセット `id` を選択オブジェクトの現在のスタイルで更新し、同じ
    /// プリセットにリンクした全オブジェクトへ再適用して同期する。
    fn update_user_preset(
        &mut self,
        objects: &mut [AnnotationObject],
        selected: Option<u64>,
        target: PresetTarget,
        id: &str,
    ) -> bool {
        if crate::comic_presets::is_system_preset(id) {
            return false;
        }
        let Some(sel) = selected else {
            return false;
        };
        let Some(idx) = objects.iter().position(|o| o.id == sel) else {
            return false;
        };
        // 更新先の種別は target で決める (オブジェクト種別ではない。Codex P2)。
        let valid_target = match target {
            PresetTarget::Text => {
                objects[idx].text_block().is_some()
                    && self.comic_text_presets.iter().any(|preset| preset.id == id)
            }
            PresetTarget::Shape => {
                matches!(objects[idx].kind, AnnotationKind::Bubble(_))
                    && self
                        .comic_shape_presets
                        .iter()
                        .any(|preset| preset.id == id)
            }
            PresetTarget::Window => {
                matches!(objects[idx].kind, AnnotationKind::MessageWindow(_))
                    && self
                        .comic_window_presets
                        .iter()
                        .any(|preset| preset.id == id)
            }
        };
        if !valid_target || !self.admit_book_append_followup_mutation() {
            return false;
        }
        let mut updated = false;
        match target {
            PresetTarget::Text => {
                if let Some(tb) = objects[idx].text_block() {
                    if let Some(p) = self.comic_text_presets.iter_mut().find(|p| p.id == id) {
                        let name = p.name.clone();
                        *p = TextStylePreset::from_text(id.to_string(), name, tb);
                        updated = true;
                    }
                }
            }
            PresetTarget::Shape => {
                if let AnnotationKind::Bubble(b) = &objects[idx].kind {
                    if let Some(p) = self.comic_shape_presets.iter_mut().find(|p| p.id == id) {
                        let name = p.name.clone();
                        *p = ShapeStylePreset::from_bubble(id.to_string(), name, b);
                        updated = true;
                    }
                }
            }
            PresetTarget::Window => {
                if let AnnotationKind::MessageWindow(w) = &objects[idx].kind {
                    if let Some(p) = self.comic_window_presets.iter_mut().find(|p| p.id == id) {
                        let name = p.name.clone();
                        *p = WindowStylePreset::from_window(id.to_string(), name, w);
                        updated = true;
                    }
                }
            }
        }
        if updated {
            self.reapply_preset_to_linked(objects, id);
            self.save_comic_presets_to_disk();
        }
        updated
    }

    /// 更新済みプリセット `id` を、それにリンクした全オブジェクト (更新元含む) へ再適用する。
    fn reapply_preset_to_linked(&self, objects: &mut [AnnotationObject], id: &str) {
        for o in objects.iter_mut() {
            let pivot = o.pivot;
            // テキストプリセットは全種の本文 TextBlock (Text / Bubble.text / Window.text) に
            // 反映する。常時表示セリフバーで吹き出し/窓にもテキストプリセットを当てられる
            // ようになったため、standalone Text だけ見ると取りこぼす (Codex P2)。
            // 窓の場合、再適用で本文スタイルが実際に変わったら、ウィンドウプリセットが捉える
            // 本文スタイルから乖離するのでウィンドウリンクも解除する (直接適用パスの
            // text_style_diverged 判定と同じ規約。Codex P2 3rd)。
            let mut window_text_changed = false;
            if let Some(tb) = o.text_block_mut() {
                if tb.preset_link.as_deref() == Some(id) {
                    if let Some(p) = self.comic_text_presets.iter().find(|p| p.id == id) {
                        let before = tb.clone();
                        p.apply_to(tb);
                        window_text_changed = text_style_diverged(&before, tb);
                    }
                }
            }
            // 本体 / ウィンドウプリセットは形状 / 枠リンクへ (テキストとは独立。id 接頭辞が
            // 違うので同一 id が両方に当たることはない)。
            match &mut o.kind {
                AnnotationKind::Bubble(b) if b.shape_preset_link.as_deref() == Some(id) => {
                    if let Some(p) = self.comic_shape_presets.iter().find(|p| p.id == id) {
                        p.apply_to(b, default_bubble_tail(pivot));
                    }
                }
                AnnotationKind::MessageWindow(w) if w.style_preset_link.as_deref() == Some(id) => {
                    if let Some(p) = self.comic_window_presets.iter().find(|p| p.id == id) {
                        p.apply_to(w);
                    }
                }
                AnnotationKind::MessageWindow(w) if window_text_changed => {
                    w.style_preset_link = None;
                }
                _ => {}
            }
        }
    }

    /// ユーザープリセット `id` を削除し、リンクしていたオブジェクトのリンクを外す。
    fn delete_user_preset(&mut self, objects: &mut [AnnotationObject], id: &str) -> bool {
        if crate::comic_presets::is_system_preset(id) {
            return false;
        }
        let exists = self.comic_text_presets.iter().any(|preset| preset.id == id)
            || self
                .comic_shape_presets
                .iter()
                .any(|preset| preset.id == id)
            || self
                .comic_window_presets
                .iter()
                .any(|preset| preset.id == id);
        if !exists || !self.admit_book_append_followup_mutation() {
            return false;
        }
        let before = self.comic_text_presets.len()
            + self.comic_shape_presets.len()
            + self.comic_window_presets.len();
        self.comic_text_presets.retain(|p| p.id != id);
        self.comic_shape_presets.retain(|p| p.id != id);
        self.comic_window_presets.retain(|p| p.id != id);
        let after = self.comic_text_presets.len()
            + self.comic_shape_presets.len()
            + self.comic_window_presets.len();
        if before == after {
            return false;
        }
        for o in objects.iter_mut() {
            // テキストプリセットリンクは全種の本文 TextBlock で解除 (Bubble.text / Window.text
            // も含む。常時表示セリフバーで当てられるため。Codex P2)。
            if let Some(tb) = o.text_block_mut() {
                if tb.preset_link.as_deref() == Some(id) {
                    tb.preset_link = None;
                }
            }
            match &mut o.kind {
                AnnotationKind::Bubble(b) if b.shape_preset_link.as_deref() == Some(id) => {
                    b.shape_preset_link = None;
                }
                AnnotationKind::MessageWindow(w) if w.style_preset_link.as_deref() == Some(id) => {
                    w.style_preset_link = None;
                }
                _ => {}
            }
        }
        self.save_comic_presets_to_disk();
        true
    }

    /// ユーザープリセットを presets.json に保存する (sys:* は除外される)。
    fn save_comic_presets_to_disk(&self) {
        crate::comic_presets::save_user_presets(
            &self.comic_text_presets,
            &self.comic_shape_presets,
            &self.comic_window_presets,
        );
    }

    /// スタンプピッカーのサムネイルテクスチャを (なければ) 用意する。デコードは
    /// `comic_stamp_cache` (ベイクと共有) 経由で 1 度だけ行い、44px に縮小して
    /// `stamp_thumb_cache` にアップロードする。
    fn ensure_stamp_thumb(&mut self, ctx: &egui::Context, source: &comic_core::StampSource) {
        let key = crate::comic_stamp::stamp_source_key(source);
        if self.stamp_thumb_cache.contains_key(&key) {
            return;
        }
        let full = self
            .comic_stamp_cache
            .entry(key.clone())
            .or_insert_with(|| {
                crate::comic_stamp::load_stamp_image(source).map(std::sync::Arc::new)
            })
            .clone();
        let Some(full) = full else {
            return;
        };
        let thumb = crate::comic_stamp::downscale_overlay(&full, 44);
        let color = egui::ColorImage::from_rgba_unmultiplied([thumb.w, thumb.h], &thumb.pixels);
        let tex = ctx.load_texture(
            format!("stamp_thumb_{key}"),
            color,
            egui::TextureOptions::LINEAR,
        );
        self.stamp_thumb_cache.insert(key, tex);
    }

    /// 絵文字スタンプピッカー (カテゴリタブ + 検索 + 最近使った行 + 絵文字グリッド +
    /// 「画像ファイルから追加」)。クリックで新規追加 or (差し替えモードなら) ソース差し替え。
    /// ラボ `draw_stamp_dialog` の本体移植。
    fn draw_text_add_stamp_dialog(&mut self, ctx: &egui::Context) {
        if !self.text_add_stamp_dialog {
            return;
        }
        let Some(fs_idx) = self.fullscreen_idx else {
            self.text_add_stamp_dialog = false;
            return;
        };
        let Some(key) = self.page_path_key(fs_idx) else {
            self.text_add_stamp_dialog = false;
            return;
        };
        let (sw, sh) = self.source_dims_for_idx(fs_idx).unwrap_or((1000.0, 1000.0));

        // 最近使ったスタンプを初回だけロード。
        if !self.recent_stamps_loaded {
            self.recent_stamps = crate::comic_stamp::load_recent_stamps();
            self.recent_stamps_loaded = true;
        }
        if !self.user_stamps_loaded {
            self.user_stamps = self
                .comic_user_stamp_db
                .as_ref()
                .map(|db| db.list_recent(crate::comic_user_stamps::USER_STAMP_PICKER_LIMIT))
                .unwrap_or_default();
            self.user_stamps_loaded = true;
        }

        let assets = crate::comic_stamp::emoji_assets_available();
        let filter = self.stamp_dialog_filter.to_lowercase();
        let cat = self.stamp_dialog_category;
        // 表示対象: 検索中はカテゴリを無視。
        let visible: Vec<(&'static str, &'static str)> = crate::comic_stamp::EMOJI_CATALOG
            .iter()
            .filter(|e| !e.name.is_empty())
            .filter(|e| {
                if filter.is_empty() {
                    e.category == cat
                } else {
                    e.name.to_lowercase().contains(&filter) || e.key.contains(&filter)
                }
            })
            .map(|e| (e.key, e.name))
            .collect();

        // サムネイルは &mut self が要るので read-only クロージャの前に用意しておく。
        // 初回デコードは UI スレッド同期 (Codex P2)。ただし (1) これはユーザーが明示的に
        // 開くモーダルで、スクロール等のホットパスではない、(2) 絵文字はカテゴリ単位で
        // 件数が bounded + resvg 512px と軽量 + デコード結果はキャッシュで 1 度きり、
        // (3) ユーザー画像は FILE_STAMP_MAX_PX で抑制済み、なので許容する。将来、開封時の
        // 引っかかりが問題になれば worker 化する (docs/ui-responsiveness.md §2 のテンプレ)。
        for (k, _) in &visible {
            if crate::comic_stamp::emoji_svg_bytes(k).is_some() {
                self.ensure_stamp_thumb(ctx, &comic_core::StampSource::Emoji((*k).to_string()));
            }
        }
        let recents = self.recent_stamps.clone();
        let user_stamps = self.user_stamps.clone();
        // 埋め込み画像サムネ (最近使った + ユーザー画像) は大きい (最大 FILE_STAMP_MAX_PX) ので、
        // 初回開封で全件 (最大数十枚) を一度にデコードするとモーダルがカクつく (Codex P2)。
        // 1 フレームあたり数件だけデコードし、未デコードはラベルボタンのまま次フレーム以降に
        // 回す (request_repaint で継続)。絵文字は軽量なので上の一括デコードのまま。
        const HEAVY_THUMB_PER_FRAME: usize = 2;
        let mut thumb_budget = HEAVY_THUMB_PER_FRAME;
        let mut more_thumbs = false;
        for s in recents.iter().chain(user_stamps.iter()) {
            let k = crate::comic_stamp::stamp_source_key(s);
            if self.stamp_thumb_cache.contains_key(&k) {
                continue;
            }
            if thumb_budget == 0 {
                more_thumbs = true;
                break;
            }
            self.ensure_stamp_thumb(ctx, s);
            thumb_budget -= 1;
        }
        if more_thumbs {
            ctx.request_repaint();
        }
        let thumbs = self.stamp_thumb_cache.clone();
        let replacing = self.stamp_dialog_replace_target.is_some();

        let mut open = true;
        let mut chosen: Option<comic_core::StampSource> = None;
        let mut pick_file = false;
        let mut filter_local = self.stamp_dialog_filter.clone();
        let mut cat_local = cat;

        let title = if replacing {
            "スタンプを変更"
        } else {
            "スタンプを追加"
        };
        let avail = ctx.content_rect();
        let default_w = (avail.width() - 24.0).clamp(360.0, 600.0);
        let default_h = (avail.height() - 120.0).clamp(280.0, 560.0);
        let frame = egui::Frame::window(ctx.global_style().as_ref())
            .fill(egui::Color32::from_rgba_unmultiplied(24, 24, 26, 248))
            .stroke(egui::Stroke::new(
                1.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 70),
            ));
        egui::Window::new(title).drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("text_add_stamp_dialog"))
            .order(egui::Order::Foreground)
            .frame(frame)
            .collapsible(false)
            .resizable(true)
            .default_size([default_w, default_h])
            .default_pos(avail.center() - egui::vec2(default_w, default_h) * 0.5)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::os_theme::apply_dark_ui(ui);
                ui.horizontal(|ui| {
                    if ui.button("画像ファイルから追加…").clicked() {
                        pick_file = true;
                    }
                    ui.separator();
                    ui.label("検索");
                    crate::ime_focus::add_singleline(
                        ui,
                        &mut filter_local,
                        None,
                        |edit| edit.hint_text("名前 / コード").desired_width(160.0),
                    );
                });

                // 履歴行。
                if !user_stamps.is_empty() {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("ユーザー画像").weak());
                    ui.horizontal_wrapped(|ui| {
                        for s in &user_stamps {
                            let k = crate::comic_stamp::stamp_source_key(s);
                            let label = crate::comic_stamp::stamp_label(s);
                            let resp = if let Some(tex) = thumbs.get(&k) {
                                ui.add(
                                    egui::Button::image(egui::load::SizedTexture::new(
                                        tex.id(),
                                        egui::vec2(34.0, 34.0),
                                    ))
                                    .corner_radius(4.0),
                                )
                            } else {
                                ui.button(&label)
                            };
                            if resp.on_hover_text(&label).clicked() {
                                chosen = Some(s.clone());
                            }
                        }
                    });
                    ui.separator();
                }

                if !recents.is_empty() {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("最近使った").weak());
                    ui.horizontal_wrapped(|ui| {
                        for s in &recents {
                            let k = crate::comic_stamp::stamp_source_key(s);
                            let label = crate::comic_stamp::stamp_label(s);
                            let resp = if let Some(tex) = thumbs.get(&k) {
                                ui.add(
                                    egui::Button::image(egui::load::SizedTexture::new(
                                        tex.id(),
                                        egui::vec2(34.0, 34.0),
                                    ))
                                    .corner_radius(4.0),
                                )
                            } else {
                                ui.button(&label)
                            };
                            if resp.on_hover_text(&label).clicked() {
                                chosen = Some(s.clone());
                            }
                        }
                    });
                    ui.separator();
                }

                // カテゴリタブ (検索中は隠す)。
                if filter_local.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for &c in crate::comic_stamp::EmojiCategory::all() {
                            ui.selectable_value(&mut cat_local, c, c.label());
                        }
                    });
                    ui.add_space(2.0);
                }

                if !assets && cat_local != crate::comic_stamp::EmojiCategory::Annotation {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 180, 90),
                        "絵文字アセット未配置: scripts/setup-twemoji.sh で取得 (画像ファイルからは追加できます)",
                    );
                }

                // 絵文字グリッド。
                egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (k, name) in &visible {
                                let src_key = format!("e:{k}");
                                let resp = if let Some(tex) = thumbs.get(&src_key) {
                                    ui.add(
                                        egui::Button::image(egui::load::SizedTexture::new(
                                            tex.id(),
                                            egui::vec2(40.0, 40.0),
                                        ))
                                        .corner_radius(4.0),
                                    )
                                } else {
                                    // アセット無し (or デコード失敗): コンパクトなテキストチップ。
                                    ui.add_sized(
                                        [44.0, 44.0],
                                        egui::Button::new(egui::RichText::new(*k).size(9.0).weak()),
                                    )
                                };
                                if resp.on_hover_text(*name).clicked() {
                                    chosen =
                                        Some(comic_core::StampSource::Emoji((*k).to_string()));
                                }
                            }
                        });
                    });
            });

        // 編集した検索文字列 / カテゴリを書き戻す。
        self.stamp_dialog_filter = filter_local;
        self.stamp_dialog_category = cat_local;
        self.text_add_stamp_dialog = open;

        if pick_file {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("画像", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                .pick_file()
            {
                // パス参照ではなく画像を縮小して注釈に埋め込む (フォルダ移動 / 別 PC /
                // 元削除でも欠落しない。Codex 監査 P1)。read→decode→縮小→PNG→base64 は
                // 大判画像で重い (R2-6) ので worker に逃がし、完了時に適用する。ダイアログは
                // 即閉じ、処理中は中央に「スタンプ読み込み中…」を出す (draw_stamp_embed_overlay)。
                self.start_stamp_embed(fs_idx, &key, (sw, sh), path);
                self.text_add_stamp_dialog = false;
            }
        }

        if let Some(src) = chosen {
            // 絵文字 / 最近使用 (= 即時・デコード不要) はそのまま同期適用。
            let replace_target = self.stamp_dialog_replace_target.take();
            self.apply_stamp_choice(fs_idx, &key, (sw, sh), src, replace_target);
            self.text_add_stamp_dialog = false;
        } else if !open {
            // × で閉じた: 差し替え対象もクリア。
            self.stamp_dialog_replace_target = None;
        }
    }

    /// ユーザー画像スタンプの埋め込みを worker で開始する (R2-6)。適用先 (fs_idx / key /
    /// 元寸法 / 差し替え対象) を捕捉し、完了時に `poll_stamp_embed` が `apply_stamp_choice`
    /// する。差し替え対象はここで take しておく (ダイアログを閉じても保持するため)。
    fn start_stamp_embed(
        &mut self,
        fs_idx: usize,
        key: &str,
        src_dims: (f32, f32),
        path: std::path::PathBuf,
    ) {
        use std::sync::atomic::AtomicBool;
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        // 既存の進行中 worker があれば破棄 (連打対策)。
        if let Some(prev) = self.stamp_embed_pending.take() {
            prev.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let replace_target = self.stamp_dialog_replace_target.take();
        let c = std::sync::Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("stamp-embed".into())
            .spawn(move || {
                if c.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                let result = crate::comic_stamp::embed_file_stamp(&path);
                let _ = tx.send(result);
            })
            .ok();
        self.stamp_embed_pending = Some(crate::app::StampEmbedPending {
            fs_idx,
            key: key.to_string(),
            src_dims,
            replace_target,
            rx,
            cancel,
        });
    }

    /// 埋め込み worker の完了をポーリングし、できていれば適用する (R2-6)。フルスクリーンの
    /// 描画 (`draw_stamp_embed_overlay`) から毎フレーム呼ばれる。ページ移動 / テキストモード
    /// 終了で stale 化したら cancel して破棄する。`true` を返すと「まだ処理中」(呼び出し側が
    /// 中央トースト + repaint を出す)。
    pub(crate) fn poll_stamp_embed(&mut self) -> bool {
        if self.stamp_embed_pending.is_none() {
            return false;
        }
        // stale guard: テキストモードを抜けた / 別ページに移った → cancel して破棄。
        let stale = {
            let p = self.stamp_embed_pending.as_ref().unwrap();
            !self.text_mode || self.fullscreen_idx != Some(p.fs_idx)
        };
        if stale {
            if let Some(p) = self.stamp_embed_pending.take() {
                p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            return false;
        }
        // 借用を閉じてから mutable 操作へ。
        let recv = self.stamp_embed_pending.as_ref().unwrap().rx.try_recv();
        match recv {
            Ok(result) => {
                let p = self.stamp_embed_pending.take().unwrap();
                match result {
                    Some(src) => {
                        self.apply_stamp_choice(
                            p.fs_idx,
                            &p.key,
                            p.src_dims,
                            src,
                            p.replace_target,
                        );
                    }
                    None => {
                        self.show_feedback_warning("画像を読み込めませんでした".to_string());
                    }
                }
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true, // まだ処理中
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.stamp_embed_pending = None;
                false
            }
        }
    }

    fn remember_user_stamp(&mut self, source: &comic_core::StampSource) {
        if !matches!(source, comic_core::StampSource::Embedded { .. }) {
            return;
        }
        let db_source = source.clone();
        // 使用時刻は **UI スレッドで採番** (= 操作順)。worker 内で取ると複数 worker の実行順に
        // なって最近順が乱れる (Codex P3)。busy_timeout も設定済みなので並行書き込みは待って
        // 直列化され取りこぼさない。
        let use_at = crate::comic_user_stamps::now_ms();
        let _ = std::thread::Builder::new()
            .name("user-stamp-history".into())
            .spawn(
                move || match crate::comic_user_stamps::ComicUserStampDb::open() {
                    Ok(db) => {
                        if let Err(e) = db.upsert_embedded(&db_source, use_at) {
                            crate::logger::log(format!(
                                "[comic] user stamp history save failed: {e}"
                            ));
                        }
                    }
                    Err(e) => {
                        crate::logger::log(format!("[comic] user stamp history open failed: {e}"));
                    }
                },
            );
        let key = crate::comic_stamp::stamp_source_key(source);
        self.user_stamps
            .retain(|s| crate::comic_stamp::stamp_source_key(s) != key);
        self.user_stamps.insert(0, source.clone());
        self.user_stamps
            .truncate(crate::comic_user_stamps::USER_STAMP_PICKER_LIMIT);
        self.user_stamps_loaded = true;
        // truncate で一覧から落ちた埋め込み画像のサムネ / フル画像キャッシュは、どこからも
        // 参照されなければ破棄する (セッションメモリの無制限増加を防ぐ、Codex P3)。
        self.prune_stamp_caches();
    }

    /// スタンプのサムネ (`stamp_thumb_cache`) / フル画像 (`comic_stamp_cache`) デコードキャッシュ
    /// から、もうどこからも参照されない **埋め込み画像 (`b:` キー)** のエントリを破棄する。
    /// 参照元 = 最近使った / ユーザー画像履歴 / 読み込み済み注釈ドキュメント中のスタンプ。
    /// 絵文字 (`e:`) / ファイル参照 (`f:`) キーは小さいので残す (再デコードは安いが頻度低)。
    fn prune_stamp_caches(&mut self) {
        use std::collections::HashSet;
        let mut live: HashSet<String> = HashSet::new();
        for s in self.recent_stamps.iter().chain(self.user_stamps.iter()) {
            live.insert(crate::comic_stamp::stamp_source_key(s));
        }
        for objs in self.comic_docs.values() {
            for o in objs {
                if let comic_core::AnnotationKind::Stamp(st) = &o.kind {
                    live.insert(crate::comic_stamp::stamp_source_key(&st.source));
                }
            }
        }
        let keep = |k: &String| !k.starts_with("b:") || live.contains(k);
        self.stamp_thumb_cache.retain(|k, _| keep(k));
        self.comic_stamp_cache.retain(|k, _| keep(k));
    }

    /// ピッカーで選んだスタンプソースを適用する。差し替え対象があれば既存スタンプの
    /// ソースを差し替え (ジオメトリ保持・アスペクト再フィット)、無ければ画像中心へ新規追加。
    /// MRU 更新 + comic.db 保存まで行う。
    fn apply_stamp_choice(
        &mut self,
        fs_idx: usize,
        key: &str,
        src_dims: (f32, f32),
        source: comic_core::StampSource,
        replace_target: Option<u64>,
    ) {
        if let Some(id) = replace_target
            && !self.comic_docs.get(key).is_some_and(|objects| {
                objects.iter().any(|object| {
                    object.id == id && matches!(object.kind, AnnotationKind::Stamp(_))
                })
            })
        {
            self.show_feedback_warning("差し替え対象のスタンプが見つかりませんでした".to_string());
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        // ソースをデコードしてアスペクト (w/h) を得る (キャッシュ経由)。
        let skey = crate::comic_stamp::stamp_source_key(&source);
        let aspect = {
            let entry = self.comic_stamp_cache.entry(skey).or_insert_with(|| {
                crate::comic_stamp::load_stamp_image(&source).map(std::sync::Arc::new)
            });
            match entry {
                Some(o) if o.w > 0 && o.h > 0 => o.w as f32 / o.h as f32,
                _ => 1.0,
            }
        }
        .max(1e-3);

        let mut objs = self.comic_docs.remove(key).unwrap_or_default();
        match replace_target {
            Some(id) => {
                // 既存スタンプのソース差し替え (長辺サイズ保持、短辺をアスペクト再フィット)。
                // 読み込み中に対象が削除された等で見つからない場合は、存在しない ID を選択して
                // 未変更のまま dirty/save するのを避け、注釈を戻して中断する (Codex P2)。
                let Some(obj) = objs.iter_mut().find(|o| o.id == id) else {
                    self.comic_docs.insert(key.to_string(), objs);
                    self.show_feedback_warning(
                        "差し替え対象のスタンプが見つかりませんでした".to_string(),
                    );
                    return;
                };
                if let AnnotationKind::Stamp(s) = &mut obj.kind {
                    let long = s.half_w.max(s.half_h);
                    if aspect >= 1.0 {
                        s.half_w = long;
                        s.half_h = (long / aspect).max(8.0);
                    } else {
                        s.half_h = long;
                        s.half_w = (long * aspect).max(8.0);
                    }
                    s.source = source.clone();
                }
                self.text_selected = Some(id);
            }
            None => {
                // 画像中心へ新規追加 (長辺 ~ ソース短辺の比率)。
                let (sw, sh) = src_dims;
                let long = (sw.min(sh) * 0.12).clamp(48.0, 800.0); // half-extent
                let (half_w, half_h) = if aspect >= 1.0 {
                    (long, (long / aspect).max(8.0))
                } else {
                    ((long * aspect).max(8.0), long)
                };
                let id = next_id(&objs);
                let z = objs.len() as i32;
                let stamp = StampObject {
                    source: source.clone(),
                    half_w,
                    half_h,
                    ..StampObject::default()
                };
                let mut o = AnnotationObject::new_stamp(id, (sw * 0.5, sh * 0.5), stamp);
                o.z = z;
                objs.push(o);
                self.text_selected = Some(id);
            }
        }
        // ユーザー画像履歴 + MRU 更新 + 永続化。
        self.remember_user_stamp(&source);
        crate::comic_stamp::push_recent_stamp(&mut self.recent_stamps, &source);
        crate::comic_stamp::save_recent_stamps(&self.recent_stamps);
        self.save_comic_objects(fs_idx, key, &objs);
        self.text_dirty_at = None;
        self.mark_comic_dirty();
    }
}

// ── 追加ダイアログ用ヘルパー ────────────────────────────────────────────

/// ウィンドウ追加ダイアログのスタイルプリセット。ラボ `system_window_presets` の
/// 見た目 (塗り・枠・角丸・本文色) を移植したもの。名前プレート / 立ち絵 / 指標などの
/// 詳細 (Inc 4d) はここでは持たず、追加後に詳細設定で付ける。
struct WinPreset {
    label: &'static str,
    frame: FrameStyle,
    fill_mode: FillMode,
    fill: Option<Rgba>,
    fill_opacity: f32,
    gradient_to: Option<Rgba>,
    scrim_dense_side: VAnchor,
    outline: Rgba,
    outline_w: f32,
    corner_px: f32,
    text_color: Rgba,
}

const WIN_PRESETS: &[WinPreset] = &[
    WinPreset {
        label: "DQ風 紺枠",
        frame: FrameStyle::DoubleLine,
        fill_mode: FillMode::Solid,
        fill: Some(Rgba::new(12, 18, 52, 255)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::WHITE,
        outline_w: 3.0,
        corner_px: 6.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "FF風 青グラデ",
        frame: FrameStyle::SolidRounded,
        fill_mode: FillMode::LinearGradient,
        fill: Some(Rgba::new(30, 60, 160, 255)),
        fill_opacity: 1.0,
        gradient_to: Some(Rgba::new(8, 16, 60, 255)),
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::WHITE,
        outline_w: 3.0,
        corner_px: 10.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "ツクール窓",
        frame: FrameStyle::SolidRounded,
        fill_mode: FillMode::Solid,
        fill: Some(Rgba::new(20, 24, 40, 235)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::new(120, 150, 220, 255),
        outline_w: 3.0,
        corner_px: 10.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "ツクール暗幕",
        frame: FrameStyle::None,
        fill_mode: FillMode::GradientScrim,
        fill: Some(Rgba::new(0, 0, 0, 255)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Bottom,
        outline: Rgba::WHITE,
        outline_w: 0.0,
        corner_px: 0.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "枠なし下部",
        frame: FrameStyle::None,
        fill_mode: FillMode::Translucent,
        fill: Some(Rgba::new(0, 0, 0, 140)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::WHITE,
        outline_w: 0.0,
        corner_px: 0.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "枠あり下部",
        frame: FrameStyle::SolidRounded,
        fill_mode: FillMode::Translucent,
        fill: Some(Rgba::new(20, 20, 28, 200)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::new(220, 220, 230, 255),
        outline_w: 2.0,
        corner_px: 18.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "ノベルADV",
        frame: FrameStyle::SolidRounded,
        fill_mode: FillMode::Translucent,
        fill: Some(Rgba::new(10, 12, 24, 190)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::new(180, 190, 210, 255),
        outline_w: 2.0,
        corner_px: 14.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "ノベルNVL",
        frame: FrameStyle::None,
        fill_mode: FillMode::Translucent,
        fill: Some(Rgba::new(0, 0, 0, 150)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::WHITE,
        outline_w: 0.0,
        corner_px: 0.0,
        text_color: Rgba::WHITE,
    },
    WinPreset {
        label: "ノベル白枠",
        frame: FrameStyle::SolidRounded,
        fill_mode: FillMode::Translucent,
        fill: Some(Rgba::new(250, 250, 250, 220)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::new(90, 90, 100, 255),
        outline_w: 2.0,
        corner_px: 16.0,
        text_color: Rgba::BLACK,
    },
    WinPreset {
        label: "コミックキャプション",
        frame: FrameStyle::SolidRounded,
        fill_mode: FillMode::Solid,
        fill: Some(Rgba::new(250, 245, 225, 255)),
        fill_opacity: 1.0,
        gradient_to: None,
        scrim_dense_side: VAnchor::Center,
        outline: Rgba::new(40, 40, 40, 255),
        outline_w: 2.0,
        corner_px: 0.0,
        text_color: Rgba::BLACK,
    },
];

/// ウィンドウプリセット 1 セルの幅。
const WIN_CELL_W: f32 = 116.0;

/// ウィンドウプリセットを `area` 内にプレビュー描画 (塗り + 枠 + 本文見立ての線)。
/// ラボ `paint_window_preview` の移植。グラデ / スクリム (濃淡側) / 角丸 / 本文色を反映。
fn paint_winpreset_preview(painter: &egui::Painter, area: egui::Rect, p: &WinPreset) {
    let to_c = |c: Rgba, a: u8| egui::Color32::from_rgba_unmultiplied(c.r, c.g, c.b, a);
    let corner = (p.corner_px * 0.2).clamp(0.0, 10.0);
    if let Some(fill) = p.fill {
        let a = (fill.a as f32 * p.fill_opacity).round().clamp(0.0, 255.0) as u8;
        match p.fill_mode {
            FillMode::None => {}
            FillMode::GradientScrim => match p.scrim_dense_side {
                VAnchor::Center => {
                    let third = area.height() / 3.0;
                    let m1 = area.top() + third;
                    let m2 = area.bottom() - third;
                    painter.rect_filled(
                        egui::Rect::from_min_max(area.min, egui::pos2(area.right(), m1)),
                        0.0,
                        to_c(fill, a / 5),
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(area.left(), m1),
                            egui::pos2(area.right(), m2),
                        ),
                        0.0,
                        to_c(fill, a),
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(area.left(), m2), area.max),
                        0.0,
                        to_c(fill, a / 5),
                    );
                }
                other => {
                    let (top_a, bot_a) = match other {
                        VAnchor::Top => (a, a / 5),
                        _ => (a / 5, a),
                    };
                    let mid = area.center().y;
                    painter.rect_filled(
                        egui::Rect::from_min_max(area.min, egui::pos2(area.right(), mid)),
                        0.0,
                        to_c(fill, top_a),
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(egui::pos2(area.left(), mid), area.max),
                        0.0,
                        to_c(fill, bot_a),
                    );
                }
            },
            FillMode::LinearGradient => {
                let to = p.gradient_to.unwrap_or(fill);
                let mid = area.center().y;
                painter.rect_filled(
                    egui::Rect::from_min_max(area.min, egui::pos2(area.right(), mid)),
                    corner,
                    to_c(fill, a),
                );
                painter.rect_filled(
                    egui::Rect::from_min_max(egui::pos2(area.left(), mid), area.max),
                    corner,
                    to_c(to, a),
                );
            }
            _ => {
                // Solid / Translucent。
                painter.rect_filled(area, corner, to_c(fill, a));
            }
        }
    }
    if !matches!(p.frame, FrameStyle::None) {
        let stroke = egui::Stroke::new(
            (p.outline_w * 0.4).clamp(1.0, 3.0),
            to_c(p.outline, p.outline.a),
        );
        painter.rect_stroke(area, corner, stroke, egui::StrokeKind::Inside);
        if matches!(p.frame, FrameStyle::DoubleLine) {
            painter.rect_stroke(
                area.shrink(3.0),
                (corner - 1.0).max(0.0),
                stroke,
                egui::StrokeKind::Inside,
            );
        }
    }
    // 本文見立ての線 2 本 (プリセットの本文色)。
    let line_col = to_c(p.text_color, 210);
    for i in 0..2 {
        let y = area.top() + area.height() * (0.45 + i as f32 * 0.22);
        painter.line_segment(
            [
                egui::pos2(area.left() + 8.0, y),
                egui::pos2(area.right() - 8.0 - i as f32 * 16.0, y),
            ],
            egui::Stroke::new(3.0, line_col),
        );
    }
}

/// ウィンドウプリセットのサムネイル 1 枚 (プレビュー + ラベル)。クリックで true。
fn draw_winpreset_thumbnail(ui: &mut egui::Ui, p: &WinPreset) -> bool {
    const PREVIEW_H: f32 = 60.0;
    ui.vertical(|ui| {
        ui.set_width(WIN_CELL_W);
        let (rect, r) =
            ui.allocate_exact_size(egui::vec2(WIN_CELL_W, PREVIEW_H), egui::Sense::click());
        let hovered = r.hovered();
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            4.0,
            if hovered {
                egui::Color32::from_rgb(70, 70, 74)
            } else {
                egui::Color32::from_rgb(46, 46, 50)
            },
        );
        painter.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(
                1.0,
                if hovered {
                    egui::Color32::from_rgb(150, 195, 255)
                } else {
                    egui::Color32::from_gray(70)
                },
            ),
            egui::StrokeKind::Inside,
        );
        paint_winpreset_preview(&painter, rect.shrink(7.0), p);
        ui.add(egui::Label::new(
            egui::RichText::new(p.label)
                .size(11.0)
                .color(egui::Color32::WHITE),
        ));
        r.clicked()
    })
    .inner
}

/// 吹き出しプリセット 1 セルの幅 (追加ダイアログのグリッド列)。ラボ `PRESET_CELL_W`。
const PRESET_CELL_W: f32 = 96.0;

/// 既定のしっぽ (下左 45°)。ラボ `default_bubble_tail` と同式。
fn default_bubble_tail(pivot: (f32, f32)) -> Tail {
    const TAIL_DIAG: f32 = 106.0;
    Tail {
        tip: (pivot.0 - TAIL_DIAG, pivot.1 + TAIL_DIAG),
        base_t: 0.25,
        base_auto: true,
        width_px: 32.0,
        kind: TailKind::Spike,
    }
}

/// 吹き出しプリセット = 形状 + しっぽ + 塗り + 縁取り + 文字スタイルの束。ラボ
/// `BubblePreset` を移植 (preset 永続化用の sys_slug は省略)。これにより追加ダイアログの
/// プレビューが「実際に焼かれる吹き出し」と一致する。
#[derive(Clone, Copy, PartialEq, Eq)]
enum BubblePreset {
    Normal,
    RoundRect,
    Narration,
    Thought,
    Shout,
    Whisper,
    Soft,
    Polygon,
    Diamond,
    Heart,
    Arrow,
    MotionLines,
    SpeedLines,
    Concentration,
    MindEllipse,
    Strokes,
    DoubleStroke,
    TextOnly,
}

impl BubblePreset {
    const ALL: &'static [BubblePreset] = &[
        BubblePreset::Normal,
        BubblePreset::RoundRect,
        BubblePreset::Soft,
        BubblePreset::Narration,
        BubblePreset::Thought,
        BubblePreset::MindEllipse,
        BubblePreset::Shout,
        BubblePreset::Whisper,
        BubblePreset::Concentration,
        BubblePreset::Polygon,
        BubblePreset::Diamond,
        BubblePreset::Heart,
        BubblePreset::Arrow,
        BubblePreset::MotionLines,
        BubblePreset::SpeedLines,
        BubblePreset::Strokes,
        BubblePreset::DoubleStroke,
        BubblePreset::TextOnly,
    ];

    fn label(self) -> &'static str {
        match self {
            BubblePreset::Normal => "通常",
            BubblePreset::RoundRect => "角丸",
            BubblePreset::Narration => "ナレーション",
            BubblePreset::Thought => "思考",
            BubblePreset::Shout => "叫び",
            BubblePreset::Whisper => "ささやき",
            BubblePreset::Soft => "やわらか",
            BubblePreset::Polygon => "多角形",
            BubblePreset::Diamond => "ダイヤ",
            BubblePreset::Heart => "ハート",
            BubblePreset::Arrow => "矢印",
            BubblePreset::MotionLines => "集中線",
            BubblePreset::SpeedLines => "流線",
            BubblePreset::Concentration => "意識",
            BubblePreset::MindEllipse => "思考(楕円)",
            BubblePreset::Strokes => "線",
            BubblePreset::DoubleStroke => "二重線",
            BubblePreset::TextOnly => "なし",
        }
    }

    fn shape(self) -> BubbleShape {
        match self {
            BubblePreset::Normal | BubblePreset::Whisper => BubbleShape::Ellipse {
                rx: 160.0,
                ry: 100.0,
                circle: false,
            },
            BubblePreset::RoundRect => BubbleShape::RoundRect {
                half_w: 160.0,
                half_h: 100.0,
                corner_px: 28.0,
            },
            BubblePreset::Narration => BubbleShape::RoundRect {
                half_w: 170.0,
                half_h: 90.0,
                corner_px: 0.0,
            },
            BubblePreset::Thought => BubbleShape::Cloud {
                rx: 170.0,
                ry: 115.0,
                lobes: 11,
                amp: 0.14,
                shape_seed: 0,
            },
            BubblePreset::Shout => BubbleShape::Burst {
                rx: 170.0,
                ry: 120.0,
                spikes: 20,
                jag: 0.55,
                shape_seed: 1,
            },
            BubblePreset::Soft => BubbleShape::Soft {
                half_w: 165.0,
                half_h: 105.0,
                corner_px: 38.0,
                shape_seed: 0,
            },
            BubblePreset::Polygon => BubbleShape::Polygon {
                rx: 155.0,
                ry: 125.0,
                sides: 6,
            },
            BubblePreset::Diamond => BubbleShape::Diamond {
                half_w: 160.0,
                half_h: 130.0,
            },
            BubblePreset::Heart => BubbleShape::Heart {
                rx: 150.0,
                ry: 140.0,
            },
            BubblePreset::Arrow => BubbleShape::Arrow {
                half_w: 150.0,
                half_h: 110.0,
                dir_rad: -std::f32::consts::FRAC_PI_2,
                head_len_px: None,
                shaft_half_px: None,
            },
            BubblePreset::MotionLines => BubbleShape::MotionLines {
                rx: 240.0,
                ry: 180.0,
                count: 72,
                shape_seed: 0,
            },
            BubblePreset::SpeedLines => BubbleShape::SpeedLines {
                half_w: 260.0,
                half_h: 170.0,
                dir_rad: 0.0,
                count: 48,
                shape_seed: 0,
            },
            BubblePreset::Concentration => BubbleShape::Concentration {
                rx: 180.0,
                ry: 120.0,
                shape_seed: 0,
            },
            BubblePreset::MindEllipse => BubbleShape::Ellipse {
                rx: 165.0,
                ry: 110.0,
                circle: false,
            },
            BubblePreset::Strokes => BubbleShape::Strokes {
                half_w: 165.0,
                half_h: 105.0,
                corner_px: 36.0,
                shape_seed: 0,
            },
            BubblePreset::DoubleStroke => BubbleShape::DoubleStroke {
                half_w: 165.0,
                half_h: 105.0,
                corner_px: 26.0,
                gap_px: 8.0,
            },
            BubblePreset::TextOnly => BubbleShape::TextOnly {
                half_w: 150.0,
                half_h: 95.0,
            },
        }
    }

    fn tail_kind(self) -> Option<TailKind> {
        match self {
            BubblePreset::Narration
            | BubblePreset::MotionLines
            | BubblePreset::SpeedLines
            | BubblePreset::Concentration
            | BubblePreset::TextOnly
            | BubblePreset::Arrow => None,
            BubblePreset::Thought | BubblePreset::MindEllipse => Some(TailKind::Thought),
            _ => Some(TailKind::Spike),
        }
    }

    fn text_outline(self) -> Option<StrokeStyle> {
        match self {
            BubblePreset::MotionLines | BubblePreset::SpeedLines => Some(StrokeStyle {
                color: Rgba::WHITE,
                width_px: 6.0,
            }),
            _ => None,
        }
    }

    fn outline_width(self) -> f32 {
        match self {
            BubblePreset::Shout => 5.0,
            BubblePreset::Whisper => 1.5,
            _ => 3.0,
        }
    }

    fn text_align(self) -> TextAlign {
        match self {
            BubblePreset::Narration => TextAlign::Start,
            _ => TextAlign::Center,
        }
    }

    fn text_color(self) -> Rgba {
        match self {
            BubblePreset::Whisper => Rgba::new(120, 120, 120, 255),
            _ => Rgba::BLACK,
        }
    }

    /// 新規吹き出しを構築 (縦書き + markup ON、ラボの追加既定に一致)。
    fn build_bubble(self, pivot: (f32, f32), font_key: &str) -> BubbleObject {
        let mut b = BubbleObject {
            shape: self.shape(),
            fill: Some(Rgba::WHITE),
            fill_opacity: 1.0,
            blend: FillBlend::Normal,
            outline: StrokeStyle {
                color: Rgba::BLACK,
                width_px: self.outline_width(),
            },
            tail: None,
            padding_px: 16.0,
            decorations: Vec::new(),
            text: TextBlock {
                text: "セリフ".to_string(),
                font_key: font_key.to_string(),
                size_px: 40.0,
                color: self.text_color(),
                align: self.text_align(),
                orientation: Orientation::Vertical,
                v_center_ink: true,
                markup_enabled: true,
                outline: self.text_outline(),
                ..TextBlock::default()
            },
            auto_size: true,
            merge_with_below: false,
            shape_preset_link: None,
        };
        if let Some(kind) = self.tail_kind() {
            let mut tail = default_bubble_tail(pivot);
            tail.kind = kind;
            b.tail = Some(tail);
        }
        b
    }
}

/// 吹き出しプリセットを `area` 内に縮小フィットで描く (塗り + 統合アウトライン +
/// しっぽ)。comic-core ジオメトリを使うので焼き上がりと一致。ラボ `paint_bubble_preview`。
fn paint_bubble_preview(painter: &egui::Painter, area: egui::Rect, preset: BubblePreset) {
    use egui::{Color32, Pos2};
    let pivot = (0.0f32, 0.0f32);
    let shape = preset.shape();

    // なし: 箱なし — テキスト見立ての線 2 本。
    if matches!(shape, BubbleShape::TextOnly { .. }) {
        let line_col = Color32::from_gray(210);
        for i in 0..2 {
            let y = area.top() + area.height() * (0.40 + i as f32 * 0.24);
            painter.line_segment(
                [
                    egui::pos2(area.left() + 10.0, y),
                    egui::pos2(area.right() - 10.0 - i as f32 * 14.0, y),
                ],
                egui::Stroke::new(3.0, line_col),
            );
        }
        return;
    }

    const CLEAR: f32 = 0.55; // comic_core::LINE_FIELD_CLEAR_RATIO 相当
    let line_col = Color32::from_gray(210);
    if matches!(shape, BubbleShape::MotionLines { .. }) {
        let (cx, cy) = (area.center().x, area.center().y);
        let (rx, ry) = (area.width() * 0.46, area.height() * 0.46);
        let n = 22;
        for i in 0..n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let (c, s) = (a.cos(), a.sin());
            painter.line_segment(
                [
                    egui::pos2(cx + rx * CLEAR * c, cy + ry * CLEAR * s),
                    egui::pos2(cx + rx * c, cy + ry * s),
                ],
                egui::Stroke::new(1.4, line_col),
            );
        }
        return;
    }
    if matches!(shape, BubbleShape::SpeedLines { .. }) {
        let (cx, cy) = (area.center().x, area.center().y);
        let (rx, ry) = (area.width() * 0.47, area.height() * 0.44);
        let n = 9;
        for i in 0..n {
            let f = i as f32 / (n as f32 - 1.0) * 2.0 - 1.0;
            let yoff = f * ry;
            let outer_k = 1.0 - (yoff / ry).powi(2);
            if outer_k <= 0.0 {
                continue;
            }
            let half = rx * outer_k.sqrt();
            let y = cy + yoff;
            let clear_k = (CLEAR * CLEAR) - (yoff / ry).powi(2);
            let gap = if clear_k > 0.0 {
                rx * clear_k.sqrt()
            } else {
                0.0
            };
            if gap > 0.0 {
                painter.line_segment(
                    [egui::pos2(cx - half, y), egui::pos2(cx - gap, y)],
                    egui::Stroke::new(1.4, line_col),
                );
                painter.line_segment(
                    [egui::pos2(cx + gap, y), egui::pos2(cx + half, y)],
                    egui::Stroke::new(1.4, line_col),
                );
            } else {
                painter.line_segment(
                    [egui::pos2(cx - half, y), egui::pos2(cx + half, y)],
                    egui::Stroke::new(1.4, line_col),
                );
            }
        }
        return;
    }
    if let BubbleShape::Concentration { .. } = shape {
        // 意識: the bake (raster::draw_concentration) is a feathered, wobbling
        // もやもや blob — opaque core fading to a hand-drawn wobbling rim, not a
        // clean ellipse. Mirror that here (concentric wobbly rings) so the card is
        // distinguishable from the plain ellipse presets.
        let c = area.center();
        let (rx, ry) = (area.width() * 0.44, area.height() * 0.44);
        let n = 56;
        let ring = |scale: f32| -> Vec<Pos2> {
            (0..n)
                .map(|i| {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    // Same rim-wobble harmonics as draw_concentration (3θ + 7θ).
                    let wob = 1.0 + 0.06 * (3.0 * a).sin() + 0.035 * (7.0 * a + 1.3).sin();
                    let r = scale * wob;
                    egui::pos2(c.x + rx * r * a.cos(), c.y + ry * r * a.sin())
                })
                .collect()
        };
        // Feathered fill: a fainter outer blob + a denser core.
        painter.add(egui::Shape::convex_polygon(
            ring(0.97),
            Color32::from_rgba_unmultiplied(255, 255, 255, 40),
            egui::Stroke::NONE,
        ));
        painter.add(egui::Shape::convex_polygon(
            ring(0.78),
            Color32::from_rgba_unmultiplied(255, 255, 255, 95),
            egui::Stroke::NONE,
        ));
        // Soft wobbling rim ring (the fuzzy edge).
        painter.add(egui::Shape::closed_line(
            ring(0.9),
            egui::Stroke::new(1.3, Color32::from_gray(185)),
        ));
        return;
    }

    let tail = preset.tail_kind().map(|kind| Tail {
        tip: (-70.0, 200.0),
        base_t: 0.30,
        base_auto: true,
        width_px: 60.0,
        kind,
    });
    let geo = comic_core::bubble_geometry(&shape, pivot, tail.as_ref());

    let mut min = (f32::INFINITY, f32::INFINITY);
    let mut max = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut grow = |x: f32, y: f32| {
        min.0 = min.0.min(x);
        min.1 = min.1.min(y);
        max.0 = max.0.max(x);
        max.1 = max.1.max(y);
    };
    for &(x, y) in &geo.outline {
        grow(x, y);
    }
    for &(cx, cy, r) in &geo.thought {
        grow(cx - r, cy - r);
        grow(cx + r, cy + r);
    }
    if !min.0.is_finite() {
        return;
    }
    let w = (max.0 - min.0).max(1.0);
    let h = (max.1 - min.1).max(1.0);
    let scale = (area.width() / w).min(area.height() / h);
    let cx = (min.0 + max.0) * 0.5;
    let cy = (min.1 + max.1) * 0.5;
    let map = |p: (f32, f32)| -> Pos2 {
        Pos2::new(
            area.center().x + (p.0 - cx) * scale,
            area.center().y + (p.1 - cy) * scale,
        )
    };

    let fill = Color32::WHITE;
    let stroke = egui::Stroke::new((preset.outline_width() * scale).max(1.0), Color32::BLACK);

    // 統合アウトラインを pivot からの三角形ファンで塗る (concave でも star-shaped)。
    let center = map(pivot);
    let outline: Vec<Pos2> = geo.outline.iter().map(|&p| map(p)).collect();
    if outline.len() >= 3 {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, fill);
        for &p in &outline {
            mesh.colored_vertex(p, fill);
        }
        let n = outline.len() as u32;
        for i in 0..n {
            let a = 1 + i;
            let b = 1 + (i + 1) % n;
            mesh.add_triangle(0, a, b);
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.add(egui::Shape::closed_line(outline, stroke));
    }
    // 二重線: 内側の同心リング。
    if let BubbleShape::DoubleStroke {
        half_w,
        half_h,
        corner_px,
        gap_px,
    } = shape
    {
        let g = gap_px.max(1.0);
        let inner_shape = BubbleShape::RoundRect {
            half_w: (half_w - g).max(1.0),
            half_h: (half_h - g).max(1.0),
            corner_px: (corner_px - g).max(0.0),
        };
        let inner: Vec<Pos2> = comic_core::tessellate_bubble(&inner_shape, pivot)
            .iter()
            .map(|&p| map(p))
            .collect();
        if inner.len() >= 3 {
            painter.add(egui::Shape::closed_line(inner, stroke));
        }
    }
    // 思考のしっぽ円 (塗り + 縁取り)。
    for &(tcx, tcy, r) in &geo.thought {
        let c = map((tcx, tcy));
        painter.circle(c, r * scale, fill, stroke);
    }
}

/// 吹き出しプリセットのサムネイル 1 枚 (描画プレビュー + ラベル)。クリックで true。
fn draw_bubble_preset_thumbnail(ui: &mut egui::Ui, preset: BubblePreset) -> bool {
    const PREVIEW_H: f32 = 64.0;
    ui.vertical(|ui| {
        ui.set_width(PRESET_CELL_W);
        let (rect, r) =
            ui.allocate_exact_size(egui::vec2(PRESET_CELL_W, PREVIEW_H), egui::Sense::click());
        let hovered = r.hovered();
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            4.0,
            if hovered {
                egui::Color32::from_rgb(60, 60, 64)
            } else {
                egui::Color32::from_rgb(40, 40, 44)
            },
        );
        painter.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(
                1.0,
                if hovered {
                    egui::Color32::from_rgb(150, 195, 255)
                } else {
                    egui::Color32::from_gray(70)
                },
            ),
            egui::StrokeKind::Inside,
        );
        paint_bubble_preview(&painter, rect.shrink(8.0), preset);
        ui.add(egui::Label::new(
            egui::RichText::new(preset.label())
                .size(11.0)
                .color(egui::Color32::WHITE),
        ));
        r.clicked()
    })
    .inner
}

// ── スタイルプリセットの組み込み生成 (Inc 5、ラボ system_*_presets 準拠) ──────
//
// データ構造と永続化は `crate::comic_presets`。組み込み (sys:*) の生成だけは
// BubblePreset / WIN_PRESETS に依存するのでここに置く。

/// 組み込みセリフ (テキスト) プリセット。縦書き + markup ON、既定フォント。
fn system_text_presets(font: &str) -> Vec<TextStylePreset> {
    let base = |id: &str, name: &str, color: Rgba, outline: Option<StrokeStyle>| TextStylePreset {
        id: id.to_string(),
        name: name.to_string(),
        font_key: font.to_string(),
        size_px: 40.0,
        color,
        orientation: Orientation::Vertical,
        align: TextAlign::Center,
        line_gap: 0.0,
        letter_gap: 0.0,
        outline,
        extra_outlines: Vec::new(),
        shadow: None,
        glow: None,
        background: None,
        echo: None,
        auto_tcy: true,
        markup_enabled: true,
        markup_rules: comic_core::default_markup_rules(),
        bold: false,
        italic: false,
    };
    let with_shadow = |mut p: TextStylePreset, shadow: TextShadowStyle| {
        p.shadow = Some(shadow);
        p
    };
    let with_glow = |mut p: TextStylePreset, glow: TextGlowStyle| {
        p.glow = Some(glow);
        p
    };
    let with_bg = |mut p: TextStylePreset, bg: TextBackgroundStyle| {
        p.background = Some(bg);
        p
    };
    let with_echo = |mut p: TextStylePreset, echo: TextEchoStyle| {
        p.echo = Some(echo);
        p
    };
    let with_extra_outline = |mut p: TextStylePreset, stroke: StrokeStyle| {
        p.extra_outlines.push(stroke);
        p
    };
    vec![
        base(
            "sys:text_white",
            "白フチ",
            Rgba::WHITE,
            Some(StrokeStyle {
                color: Rgba::BLACK,
                width_px: 4.0,
            }),
        ),
        base(
            "sys:text_black",
            "黒フチ",
            Rgba::BLACK,
            Some(StrokeStyle {
                color: Rgba::WHITE,
                width_px: 4.0,
            }),
        ),
        base("sys:text_plain", "フチなし黒", Rgba::BLACK, None),
        base(
            "sys:text_quiet",
            "小声グレー",
            Rgba::new(120, 120, 120, 255),
            None,
        ),
        with_shadow(
            base(
                "sys:text_caption",
                "字幕",
                Rgba::WHITE,
                Some(StrokeStyle {
                    color: Rgba::BLACK,
                    width_px: 3.0,
                }),
            ),
            TextShadowStyle {
                color: Rgba::new(0, 0, 0, 170),
                offset: (3.0, 3.0),
                blur_px: 5.0,
                spread_px: 1.0,
            },
        ),
        with_bg(
            base("sys:text_plate", "半透明帯", Rgba::WHITE, None),
            TextBackgroundStyle {
                fill: Rgba::new(0, 0, 0, 150),
                padding_px: 12.0,
                corner_px: 8.0,
            },
        ),
        {
            let mut p = base(
                "sys:text_hollow",
                "中抜き",
                Rgba::TRANSPARENT,
                Some(StrokeStyle {
                    color: Rgba::WHITE,
                    width_px: 4.0,
                }),
            );
            p.extra_outlines.push(StrokeStyle {
                color: Rgba::BLACK,
                width_px: 7.0,
            });
            p
        },
        with_glow(
            base(
                "sys:text_neon",
                "ネオン",
                Rgba::new(120, 245, 255, 255),
                Some(StrokeStyle {
                    color: Rgba::new(10, 40, 80, 255),
                    width_px: 2.0,
                }),
            ),
            TextGlowStyle {
                color: Rgba::new(60, 220, 255, 170),
                radius_px: 12.0,
                spread_px: 2.0,
            },
        ),
        with_echo(
            with_extra_outline(
                base("sys:text_echo", "Echo", Rgba::WHITE, None),
                StrokeStyle {
                    color: Rgba::BLACK,
                    width_px: 3.0,
                },
            ),
            TextEchoStyle {
                color: Rgba::new(40, 90, 210, 150),
                offset: (6.0, 5.0),
                count: 3,
            },
        ),
    ]
}

/// 組み込み本体 (吹き出し) プリセット。`BubblePreset` の各形から生成する。
fn system_shape_presets() -> Vec<ShapeStylePreset> {
    BubblePreset::ALL
        .iter()
        .enumerate()
        .map(|(i, p)| ShapeStylePreset {
            id: format!("sys:shape_{i}"),
            name: p.label().to_string(),
            shape: p.shape(),
            tail_kind: p.tail_kind(),
            fill: Some(Rgba::WHITE),
            fill_opacity: 1.0,
            outline: StrokeStyle {
                color: Rgba::BLACK,
                width_px: p.outline_width(),
            },
            padding_px: 16.0,
        })
        .collect()
}

/// 組み込みウィンドウプリセット。追加ダイアログと同じ `WIN_PRESETS` の見た目から生成する
/// (サイズ/位置は既定。適用後に利用者がリサイズできる)。
fn system_window_presets(font: &str) -> Vec<WindowStylePreset> {
    WIN_PRESETS
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut w = MessageWindowObject {
                position: WindowPosition::Free,
                frame: p.frame,
                fill_mode: p.fill_mode,
                fill: p.fill,
                fill_opacity: p.fill_opacity,
                gradient_to: p.gradient_to,
                scrim_dense_side: p.scrim_dense_side,
                corner_px: p.corner_px,
                outline: StrokeStyle {
                    color: p.outline,
                    width_px: p.outline_w,
                },
                ..MessageWindowObject::default()
            };
            w.text.color = p.text_color;
            w.text.font_key = font.to_string();
            w.name_plate.name.font_key = font.to_string();
            WindowStylePreset::from_window(format!("sys:win_{i}"), p.label.to_string(), &w)
        })
        .collect()
}

// ── オノマトペプリセット (Inc 4c、ラボ ONOMATOPOEIA_PRESETS 準拠) ───────────
//
// 各プリセットは装飾フォント (追加パック同梱の OFL フォント) を `font_candidate` で
// 指定し、`resolve_onomatopoeia_font` が実フォント名へ解決する。サイズはラボの ~760px
// 基準値で、追加時にソース解像度へ比例スケールする。

/// オノマトペ追加ピッカーの 1 セル幅 (実フォントサンプルを大きめに見せる)。
const ONOMATO_CELL_W: f32 = 184.0;

/// フォント選択ダイアログの 1 カード寸法 (見本ストリップ + フォント名)。
const FONT_CARD_W: f32 = 220.0;
const FONT_CARD_H: f32 = 70.0;

fn allocate_font_card(ui: &mut egui::Ui) -> (egui::Rect, egui::Response) {
    ui.allocate_exact_size(egui::vec2(FONT_CARD_W, FONT_CARD_H), egui::Sense::click())
}

fn show_font_card_rows<R>(
    ui: &mut egui::Ui,
    rows: usize,
    draw: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    // Each horizontal row allocates exactly FONT_CARD_H; show_rows adds
    // the parent's vertical item spacing once.
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .auto_shrink([false, false])
        .show_rows(ui, FONT_CARD_H, rows, draw)
}

#[derive(Clone, Copy)]
struct OnomatopoeiaPreset {
    label: &'static str,
    text: &'static str,
    font_candidate: &'static str,
    size_px: f32,
    color: Rgba,
    orientation: Orientation,
    letter_gap: f32,
    outline: Option<StrokeStyle>,
    rotation_deg: f32,
}

const ONOMATOPOEIA_PRESETS: &[OnomatopoeiaPreset] = &[
    OnomatopoeiaPreset {
        label: "Otomanopee One",
        text: "ドンッ",
        font_candidate: "Otomanopee One",
        size_px: 92.0,
        color: Rgba::BLACK,
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 8.0,
        }),
        rotation_deg: -8.0,
    },
    OnomatopoeiaPreset {
        label: "Dela Gothic One",
        text: "ガーン",
        font_candidate: "Dela Gothic One",
        size_px: 92.0,
        color: Rgba::new(44, 78, 190, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 7.0,
        }),
        rotation_deg: 5.0,
    },
    OnomatopoeiaPreset {
        label: "Reggae One",
        text: "ゴゴゴ",
        font_candidate: "Reggae One",
        size_px: 78.0,
        color: Rgba::new(42, 28, 72, 255),
        orientation: Orientation::Vertical,
        letter_gap: 2.0,
        outline: Some(StrokeStyle {
            color: Rgba::new(218, 196, 255, 255),
            width_px: 5.0,
        }),
        rotation_deg: 0.0,
    },
    OnomatopoeiaPreset {
        label: "RocknRoll One",
        text: "ザザッ",
        font_candidate: "RocknRoll One",
        size_px: 82.0,
        color: Rgba::WHITE,
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::BLACK,
            width_px: 7.0,
        }),
        rotation_deg: -10.0,
    },
    OnomatopoeiaPreset {
        label: "Rampart One",
        text: "バァン",
        font_candidate: "Rampart One",
        size_px: 88.0,
        color: Rgba::new(255, 216, 64, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::BLACK,
            width_px: 4.0,
        }),
        rotation_deg: 6.0,
    },
    OnomatopoeiaPreset {
        label: "Stick",
        text: "シュッ",
        font_candidate: "Stick",
        size_px: 84.0,
        color: Rgba::WHITE,
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::BLACK,
            width_px: 6.0,
        }),
        rotation_deg: -14.0,
    },
    OnomatopoeiaPreset {
        label: "Train One",
        text: "ビューン",
        font_candidate: "Train One",
        size_px: 78.0,
        color: Rgba::new(90, 230, 255, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::new(12, 40, 70, 255),
            width_px: 5.0,
        }),
        rotation_deg: -12.0,
    },
    OnomatopoeiaPreset {
        label: "DotGothic16",
        text: "ピコ",
        font_candidate: "DotGothic16",
        size_px: 64.0,
        color: Rgba::new(125, 255, 110, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::new(20, 55, 25, 255),
            width_px: 4.0,
        }),
        rotation_deg: 0.0,
    },
    OnomatopoeiaPreset {
        label: "Hachi Maru Pop",
        text: "わーい",
        font_candidate: "Hachi Maru Pop",
        size_px: 74.0,
        color: Rgba::new(255, 140, 45, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 6.0,
        }),
        rotation_deg: -4.0,
    },
    OnomatopoeiaPreset {
        label: "Darumadrop One",
        text: "ぽよん",
        font_candidate: "Darumadrop One",
        size_px: 78.0,
        color: Rgba::new(245, 70, 145, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 6.0,
        }),
        rotation_deg: 6.0,
    },
    OnomatopoeiaPreset {
        label: "Yusei Magic",
        text: "キラキラ",
        font_candidate: "Yusei Magic",
        size_px: 68.0,
        color: Rgba::new(255, 230, 72, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::new(92, 62, 0, 255),
            width_px: 5.0,
        }),
        rotation_deg: 4.0,
    },
    OnomatopoeiaPreset {
        label: "Klee One SemiBold",
        text: "しーん",
        font_candidate: "Klee One SemiBold",
        size_px: 58.0,
        color: Rgba::new(122, 126, 132, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 7.0,
        outline: None,
        rotation_deg: 0.0,
    },
    OnomatopoeiaPreset {
        label: "Kaisei Decol Bold",
        text: "ふわっ",
        font_candidate: "Kaisei Decol Bold",
        size_px: 64.0,
        color: Rgba::new(245, 220, 255, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::new(74, 40, 120, 255),
            width_px: 4.0,
        }),
        rotation_deg: -3.0,
    },
    OnomatopoeiaPreset {
        label: "Zen Kurenaido",
        text: "ひそ",
        font_candidate: "Zen Kurenaido",
        size_px: 50.0,
        color: Rgba::new(150, 150, 155, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 3.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 3.0,
        }),
        rotation_deg: 0.0,
    },
    OnomatopoeiaPreset {
        label: "Kaisei Tokumin ExtraBold",
        text: "ズシン",
        font_candidate: "Kaisei Tokumin ExtraBold",
        size_px: 86.0,
        color: Rgba::BLACK,
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 6.0,
        }),
        rotation_deg: 3.0,
    },
    OnomatopoeiaPreset {
        label: "Zen Maru Gothic Black",
        text: "ぷにっ",
        font_candidate: "Zen Maru Gothic Black",
        size_px: 76.0,
        color: Rgba::new(130, 235, 190, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::new(18, 76, 62, 255),
            width_px: 5.0,
        }),
        rotation_deg: -4.0,
    },
    OnomatopoeiaPreset {
        label: "M PLUS 1",
        text: "バシッ",
        font_candidate: "M PLUS 1",
        size_px: 82.0,
        color: Rgba::BLACK,
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 7.0,
        }),
        rotation_deg: -8.0,
    },
    OnomatopoeiaPreset {
        label: "Shippori Mincho Bold",
        text: "ぞくっ",
        font_candidate: "Shippori Mincho Bold",
        size_px: 70.0,
        color: Rgba::new(38, 48, 86, 255),
        orientation: Orientation::Horizontal,
        letter_gap: 0.0,
        outline: Some(StrokeStyle {
            color: Rgba::WHITE,
            width_px: 4.0,
        }),
        rotation_deg: -2.0,
    },
];

impl OnomatopoeiaPreset {
    /// プリセットから標準テキストブロックを作る (font_key は解決済みを渡す)。
    fn build_text(self, font_key: &str) -> TextBlock {
        TextBlock {
            text: self.text.to_string(),
            font_key: font_key.to_string(),
            size_px: self.size_px,
            color: self.color,
            orientation: self.orientation,
            align: TextAlign::Center,
            line_gap: 0.0,
            letter_gap: self.letter_gap,
            outline: self.outline,
            auto_tcy: false,
            ..TextBlock::default()
        }
    }
}

/// オノマトペサムネイルが焼けないとき (フォント未ロード等) の簡易プレビュー。egui の
/// proportional UI フォントで袋文字風に描く (実フォントの形は出ないがレイアウトは伝わる)。
fn paint_onomatopoeia_preview(
    painter: &egui::Painter,
    area: egui::Rect,
    preset: OnomatopoeiaPreset,
) {
    let fill = to_c32(preset.color);
    let outline = preset
        .outline
        .map(|s| to_c32(s.color))
        .unwrap_or(egui::Color32::from_black_alpha(0));
    let center = area.center();
    let font_size = if preset.text.chars().count() >= 4 {
        24.0
    } else {
        28.0
    };
    let font_id = egui::FontId::proportional(font_size);
    let text = preset.text;
    if preset.outline.is_some() {
        for (dx, dy) in [
            (-2.0, 0.0),
            (2.0, 0.0),
            (0.0, -2.0),
            (0.0, 2.0),
            (-1.5, -1.5),
            (1.5, -1.5),
            (-1.5, 1.5),
            (1.5, 1.5),
        ] {
            painter.text(
                center + egui::vec2(dx, dy),
                egui::Align2::CENTER_CENTER,
                text,
                font_id.clone(),
                outline,
            );
        }
    }
    painter.text(center, egui::Align2::CENTER_CENTER, text, font_id, fill);
}

/// オノマトペプリセットの 1 カード。上に実フォントで焼いたプレビュー (無ければ簡易
/// プレビュー)、下にフォント名ラベル。クリックで true。`tex` は呼び出し側で事前構築。
fn draw_onomatopoeia_card(
    ui: &mut egui::Ui,
    preset: OnomatopoeiaPreset,
    tex: Option<&egui::TextureHandle>,
) -> bool {
    const PREVIEW_H: f32 = 104.0;
    const LABEL_H: f32 = 30.0;
    const PAD: f32 = 7.0;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ONOMATO_CELL_W, PREVIEW_H + LABEL_H),
        egui::Sense::click(),
    );
    let hovered = resp.hovered();
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        4.0,
        if hovered {
            egui::Color32::from_rgb(66, 66, 70)
        } else {
            egui::Color32::from_rgb(42, 42, 46)
        },
    );
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(
            1.0,
            if hovered {
                egui::Color32::from_rgb(150, 195, 255)
            } else {
                egui::Color32::from_gray(70)
            },
        ),
        egui::StrokeKind::Inside,
    );
    let preview_area = egui::Rect::from_min_max(
        rect.min + egui::vec2(PAD, PAD),
        egui::pos2(rect.max.x - PAD, rect.min.y + PREVIEW_H - 5.0),
    );
    painter.rect_filled(preview_area, 3.0, egui::Color32::from_rgb(34, 34, 38));
    if let Some(tex) = tex {
        let sz = tex.resolution_vec2();
        if sz.x > 0.0 && sz.y > 0.0 {
            let scale = (preview_area.width() / sz.x)
                .min(preview_area.height() / sz.y)
                .min(1.45);
            let draw = egui::vec2(sz.x * scale, sz.y * scale);
            let origin = preview_area.center() - draw * 0.5;
            painter.image(
                tex.id(),
                egui::Rect::from_min_size(origin, draw),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
    } else {
        paint_onomatopoeia_preview(&painter, preview_area.shrink(6.0), preset);
    }
    let label_area = egui::Rect::from_min_max(
        egui::pos2(rect.min.x + 6.0, rect.max.y - LABEL_H),
        egui::pos2(rect.max.x - 6.0, rect.max.y - 3.0),
    );
    painter.text(
        label_area.center(),
        egui::Align2::CENTER_CENTER,
        preset.label,
        egui::FontId::proportional(11.0),
        egui::Color32::WHITE,
    );
    resp.clicked()
}

// ── パネル UI ヘルパー (self を借りない純 UI 関数) ──────────────────────

/// オブジェクト一覧の行部分 (選択ハイライト + 表示トグル)。補正レイヤーパネルと同じ見た目。
/// 共通操作行 (↑ ↓ 複製 削除) は `object_list_actions_ui` に分離し、ScrollArea の外へ
/// 固定表示する (一覧だけがスクロールし、操作ボタンは常に見える)。
/// 一覧カード用の 1 行ラベル先頭の本文抜粋 (最初の行を 12 文字で省略、ラボ `short` 相当)。
fn short_excerpt(s: &str) -> String {
    let line = s.lines().next().unwrap_or("");
    if line.chars().count() > 12 {
        let t: String = line.chars().take(12).collect();
        format!("{t}…")
    } else {
        line.to_string()
    }
}

/// オブジェクト一覧カードのラベル「種類: 本文抜粋」(ラボ `draw_object_list` 相当)。
fn object_list_label(o: &AnnotationObject) -> String {
    let annotation_kind = match &o.kind {
        AnnotationKind::Bubble(b) => match b.shape_preset_link.as_deref() {
            Some("miv:annot-rect" | "miv:annot-rect-round" | "miv:annot-ellipse") => Some("枠"),
            Some("miv:annot-arrow") => Some("矢印"),
            Some("miv:annot-marker" | "miv:annot-underline") => Some("マーカー"),
            Some("miv:step-badge") => Some("バッジ"),
            _ => None,
        },
        _ => None,
    };
    let detail = match &o.kind {
        AnnotationKind::Bubble(b) => short_excerpt(&b.text.text),
        AnnotationKind::Text(t) => short_excerpt(&t.text),
        AnnotationKind::MessageWindow(w) => short_excerpt(&w.text.text),
        AnnotationKind::Stamp(s) => crate::comic_stamp::stamp_label(&s.source).to_string(),
    };
    let kind = annotation_kind.unwrap_or_else(|| kind_label(o));
    if annotation_kind.is_some() && detail.is_empty() {
        kind.to_string()
    } else {
        format!("{kind}: {detail}")
    }
}

fn is_annotation_shape_tag(link: Option<&str>) -> bool {
    matches!(link, Some("miv:step-badge"))
        || link.is_some_and(|value| value.starts_with("miv:annot-"))
}

fn is_annotation_arrow_bubble(bubble: &BubbleObject) -> bool {
    bubble.shape_preset_link.as_deref() == Some("miv:annot-arrow")
        && matches!(bubble.shape, BubbleShape::Arrow { .. })
}

/// 注釈の種別識別タグは一覧ラベルと自動採番に使うため、個別編集後も保持する。
/// 通常の本体プリセットリンクだけを従来どおり解除する。
fn clear_shape_style_link(bubble: &mut BubbleObject) {
    if !is_annotation_shape_tag(bubble.shape_preset_link.as_deref()) {
        bubble.shape_preset_link = None;
    }
}

fn object_list_rows_ui(
    ui: &mut egui::Ui,
    objects: &mut Vec<AnnotationObject>,
    selected: &mut Option<u64>,
    selected_ids: &mut Vec<u64>,
    selection_anchor: &mut Option<u64>,
    changed: &mut bool,
    smart_snap_enabled: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("オブジェクト ({})", objects.len()))
                .strong()
                .color(egui::Color32::WHITE),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.checkbox(smart_snap_enabled, "吸着")
                .on_hover_text("移動中にほかの注釈の端・中央・等間隔位置へ吸着します");
        });
    });
    if objects.is_empty() {
        ui.label(
            egui::RichText::new("「追加」からテキスト・吹き出し・ウィンドウを作成してください。")
                .small()
                .color(egui::Color32::from_gray(175)),
        );
        return;
    }

    let row_w = PANEL_W - 12.0;
    let mut clicked: Option<(u64, egui::Modifiers)> = None;
    let mut toggle_enabled: Option<(usize, bool)> = None;
    // 配列の末尾ほど前面 (z 大)。前面のものを上に見せると直感的なので逆順で描く。
    for i in (0..objects.len()).rev() {
        let o = &objects[i];
        let id = o.id;
        let is_sel = selected_ids.contains(&id);
        let label = object_list_label(o);
        let text_color = if o.enabled {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_gray(140)
        };
        let frame = egui::Frame::new()
            .fill(if is_sel {
                egui::Color32::from_rgba_unmultiplied(58, 96, 150, 170)
            } else {
                egui::Color32::from_rgba_unmultiplied(52, 52, 54, 120)
            })
            .stroke(egui::Stroke::new(
                1.0,
                if is_sel {
                    egui::Color32::from_rgba_unmultiplied(150, 195, 255, 130)
                } else {
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 24)
                },
            ))
            .corner_radius(4.0)
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.set_min_width(row_w);
                let mut row_modifiers = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let mut enabled = o.enabled;
                    if ui
                        .checkbox(&mut enabled, "")
                        .on_hover_text("表示")
                        .changed()
                    {
                        toggle_enabled = Some((i, enabled));
                    }
                    let label_response = ui
                        .add(
                            egui::Label::new(egui::RichText::new(label).color(text_color))
                                .truncate()
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if label_response.clicked() {
                        row_modifiers = Some(crate::ui_helpers::click_modifiers(
                            &label_response,
                            egui::PointerButton::Primary,
                        ));
                    }
                    let spacer_w = ui.available_width().max(0.0);
                    if spacer_w > 4.0 {
                        let (_, r) = ui
                            .allocate_exact_size(egui::vec2(spacer_w, 18.0), egui::Sense::click());
                        let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if r.clicked() {
                            row_modifiers = Some(crate::ui_helpers::click_modifiers(
                                &r,
                                egui::PointerButton::Primary,
                            ));
                        }
                    }
                });
                row_modifiers
            });
        if let Some(modifiers) = frame.inner {
            clicked = Some((id, modifiers));
        }
    }
    if let Some((i, en)) = toggle_enabled {
        objects[i].enabled = en;
        *changed = true;
    }
    if let Some((id, modifiers)) = clicked {
        if modifiers.shift {
            let visual_order: Vec<u64> = objects.iter().rev().map(|o| o.id).collect();
            if let Some(anchor) = selection_anchor.and_then(|anchor| {
                visual_order
                    .iter()
                    .position(|candidate| *candidate == anchor)
            }) {
                if let Some(clicked) = visual_order.iter().position(|candidate| *candidate == id) {
                    let (start, end) = if anchor <= clicked {
                        (anchor, clicked)
                    } else {
                        (clicked, anchor)
                    };
                    for range_id in &visual_order[start..=end] {
                        add_text_selection(selected_ids, selected, *range_id);
                    }
                }
            } else {
                add_text_selection(selected_ids, selected, id);
                *selection_anchor = Some(id);
            }
        } else if modifiers.ctrl {
            toggle_text_selection(selected_ids, selected, id);
            *selection_anchor = Some(id);
        } else {
            replace_text_selection(selected_ids, selected, Some(id));
            *selection_anchor = Some(id);
        }
    }
}

/// 一覧の共通操作行 (↑ ↓ 複製 削除)。`object_list_rows_ui` の ScrollArea とは別に
/// パネル下部へ固定表示する (スクロールしても操作ボタンが常に見えるように)。
/// 操作は「選択中オブジェクト」に対して行う。
fn object_list_actions_ui(
    ui: &mut egui::Ui,
    objects: &mut Vec<AnnotationObject>,
    selected: &mut Option<u64>,
    selected_ids: &mut Vec<u64>,
    changed: &mut bool,
) {
    let row_w = PANEL_W - 12.0;
    // ── 共通操作行 (選択中オブジェクトに作用) ──
    let sel_idx = selected.and_then(|id| objects.iter().position(|o| o.id == id));
    ui.add_space(4.0);
    let mut move_up: Option<usize> = None;
    let mut move_down: Option<usize> = None;
    let mut duplicate: Option<usize> = None;
    let mut delete = false;
    ui.horizontal(|ui| {
        let gap = 4.0;
        ui.spacing_mut().item_spacing.x = gap;
        let unit_w = ((row_w - gap * 3.0) / 6.0).max(24.0);
        let small_btn = egui::vec2(unit_w, 22.0);
        let wide_btn = egui::vec2(unit_w * 2.0, 22.0);
        let can_front = sel_idx.is_some_and(|i| i + 1 < objects.len());
        let can_back = sel_idx.is_some_and(|i| i > 0);
        let has_sel = sel_idx.is_some();
        if ui
            .add_enabled(can_front, egui::Button::new("↑").min_size(small_btn))
            .on_hover_text("前面へ")
            .clicked()
        {
            move_up = sel_idx;
        }
        if ui
            .add_enabled(can_back, egui::Button::new("↓").min_size(small_btn))
            .on_hover_text("背面へ")
            .clicked()
        {
            move_down = sel_idx;
        }
        if ui
            .add_enabled(has_sel, egui::Button::new("複製").min_size(wide_btn))
            .clicked()
        {
            duplicate = sel_idx;
        }
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new("削除")
                    .min_size(wide_btn)
                    .fill(egui::Color32::from_rgb(120, 50, 50)),
            )
            .clicked()
        {
            delete = true;
        }
    });

    if let Some(i) = move_up {
        if i + 1 < objects.len() {
            objects.swap(i, i + 1);
            normalize_z(objects);
            *changed = true;
        }
    }
    if let Some(i) = move_down {
        if i > 0 {
            objects.swap(i, i - 1);
            normalize_z(objects);
            *changed = true;
        }
    }
    if let Some(i) = duplicate {
        if i < objects.len() {
            let mut dup = objects[i].clone();
            dup.id = next_id(objects);
            dup.pivot.0 += 24.0;
            dup.pivot.1 += 24.0;
            if let AnnotationKind::Bubble(b) = &mut dup.kind {
                if let Some(t) = &mut b.tail {
                    t.tip.0 += 24.0;
                    t.tip.1 += 24.0;
                }
            }
            *selected = Some(dup.id);
            selected_ids.clear();
            selected_ids.push(dup.id);
            objects.push(dup);
            normalize_z(objects);
            *changed = true;
        }
    }
    if delete {
        let removed: HashSet<u64> = selected_ids.iter().copied().collect();
        let before = objects.len();
        objects.retain(|o| !removed.contains(&o.id));
        if objects.len() != before {
            selected_ids.clear();
            *selected = None;
            normalize_z(objects);
            *changed = true;
        }
    }
}

fn alignment_controls_ui(
    ui: &mut egui::Ui,
    objects: &mut [AnnotationObject],
    selected_ids: &[u64],
    fonts: Option<&FontSet>,
    canvas_size: (f32, f32),
    reference: &mut TextAlignReference,
    distribute_mode: &mut TextDistributeMode,
    changed: &mut bool,
) {
    ui.strong(format!("{} 個を選択", selected_ids.len()));
    ui.label(
        egui::RichText::new("ドラッグでまとめて移動できます")
            .small()
            .color(egui::Color32::from_gray(175)),
    );
    ui.separator();
    ui.label("整列基準");
    ui.horizontal(|ui| {
        ui.selectable_value(reference, TextAlignReference::Selection, "選択範囲");
        ui.selectable_value(reference, TextAlignReference::Image, "画像");
    });
    ui.add_space(4.0);
    let mut run_align = None;
    ui.horizontal(|ui| {
        for (label, op, help) in [
            ("左", TextAlignOp::Left, "左端を揃える"),
            ("左右中央", TextAlignOp::HCenter, "左右中央を揃える"),
            ("右", TextAlignOp::Right, "右端を揃える"),
        ] {
            if ui.button(label).on_hover_text(help).clicked() {
                run_align = Some(op);
            }
        }
    });
    ui.horizontal(|ui| {
        for (label, op, help) in [
            ("上", TextAlignOp::Top, "上端を揃える"),
            ("上下中央", TextAlignOp::VCenter, "上下中央を揃える"),
            ("下", TextAlignOp::Bottom, "下端を揃える"),
        ] {
            if ui.button(label).on_hover_text(help).clicked() {
                run_align = Some(op);
            }
        }
    });
    if let Some(op) = run_align {
        *changed |= align_text_objects(objects, selected_ids, fonts, canvas_size, *reference, op);
    }

    ui.separator();
    ui.add_enabled_ui(selected_ids.len() >= 3, |ui| {
        ui.label("均等配置");
        ui.horizontal(|ui| {
            ui.selectable_value(distribute_mode, TextDistributeMode::Centers, "中心間隔");
            ui.selectable_value(distribute_mode, TextDistributeMode::Gaps, "端の隙間");
        });
        ui.horizontal(|ui| {
            if ui.button("横方向").clicked() {
                *changed |= distribute_text_objects(
                    objects,
                    selected_ids,
                    fonts,
                    TextDistributeAxis::Horizontal,
                    *distribute_mode,
                );
            }
            if ui.button("縦方向").clicked() {
                *changed |= distribute_text_objects(
                    objects,
                    selected_ids,
                    fonts,
                    TextDistributeAxis::Vertical,
                    *distribute_mode,
                );
            }
        });
        if selected_ids.len() < 3 {
            ui.label(
                egui::RichText::new("3 個以上を選択してください")
                    .small()
                    .color(egui::Color32::from_gray(150)),
            );
        }
    });
}

/// 選択中オブジェクトの種別別インライン編集。
/// 右詳細パネルの本体。選択オブジェクトを「カラーの縦線での分類」(カテゴリタブ +
/// 色帯) で編集する。`tab` はアプリ単位の選択状態で、オブジェクト種別に応じて
/// 有効タブへ正規化する。
/// 詳細パネルの中身。ラボ `draw_properties` と同じ **2 層構造**:
/// ①「常時表示エリア」(タブの上) = よく使う 本文テキスト + 記号挿入 / (吹) 自動サイズ /
/// プリセットバー (セリフ + 本体/ウィンドウ) / (吹) 構造トグル (結合・しっぽ) / (窓) 名前ヘッダ。
/// ②「詳細タブ」= 種別ごとの細かい設定。`window_overflow` は窓本文が枠から溢れているか
/// (呼び出し側が fonts 込みで判定して渡す。赤枠警告に使う)。
fn edit_object_ui(
    ui: &mut egui::Ui,
    o: &mut AnnotationObject,
    tab: &mut TextPropTab,
    changed: &mut bool,
    open_stamp_replace: &mut bool,
    open_font_picker: &mut bool,
    presets: &mut PresetCtx,
    tail_stash: &mut HashMap<u64, Tail>,
    window_overflow: bool,
) {
    ui.strong(kind_label(o));
    ui.separator();

    let is_multiply_bubble = matches!(
        &o.kind,
        AnnotationKind::Bubble(bubble) if bubble.blend == FillBlend::Multiply
    );
    let is_annotation_arrow = matches!(
        &o.kind,
        AnnotationKind::Bubble(bubble) if is_annotation_arrow_bubble(bubble)
    );
    let uses_dedicated_bubble_body = is_multiply_bubble || is_annotation_arrow;

    // 回転 (全種共通、タブの外)。mIV 独自 (ラボにはスライダーは無いがそのまま残す)。
    if !is_multiply_bubble {
        let mut deg = o.rotation_rad.to_degrees();
        if ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut deg, -180.0..=180.0)
                    .text("回転°")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed()
        {
            o.rotation_rad = deg.to_radians();
            *changed = true;
        }
    }
    let pivot = o.pivot;
    let obj_id = o.id;

    // スタンプは画像プロパティのみ (常時表示エリア / タブなし)。早期 return。
    if let AnnotationKind::Stamp(s) = &mut o.kind {
        stamp_ui(ui, s, changed, open_stamp_replace);
        return;
    }

    let is_bubble = matches!(o.kind, AnnotationKind::Bubble(_));
    let is_window = matches!(o.kind, AnnotationKind::MessageWindow(_));

    // 選択種別に合わせて現在タブを正規化 (持ち越しを補正)。
    if uses_dedicated_bubble_body {
        *tab = TextPropTab::Body;
    } else if !is_bubble && !is_window {
        *tab = TextPropTab::Serifu;
    } else if is_window && matches!(*tab, TextPropTab::Tail | TextPropTab::Deco) {
        *tab = TextPropTab::Body;
    } else if is_bubble && *tab == TextPropTab::Parts {
        *tab = TextPropTab::Body;
    }

    // ===== 常時表示エリア (タブの上) =====
    // (窓) 名前ヘッダ — 話者名は頻繁に変えるのでタブではなく上部に置く。名前の「スタイル」
    // (mode/色) 変更はウィンドウリンクを解除 (名前テキスト内容では解除しない = mIV 規約)。
    if is_window {
        if let AnnotationKind::MessageWindow(w) = &mut o.kind {
            let snap = w.clone();
            window_name_header_ui(ui, w, changed);
            if w.style_preset_link.is_some() && window_style_diverged(&snap, w) {
                w.style_preset_link = None;
            }
        }
    }

    // 本文テキスト欄 + (記法 ON 時) 記号挿入。窓が枠から溢れていれば赤枠 + 警告。
    // 本文内容の編集はプリセットリンクを解除しない (mIV 規約)。
    if uses_dedicated_bubble_body {
        // Marker and annotation-arrow objects intentionally expose no text editor.
    } else if is_window && window_overflow {
        ui.colored_label(
            egui::Color32::from_rgb(235, 100, 100),
            "(!) テキストが枠に収まっていません",
        );
        egui::Frame::new()
            .stroke(egui::Stroke::new(2.0, egui::Color32::from_rgb(220, 70, 70)))
            .inner_margin(3.0)
            .show(ui, |ui| {
                if let Some(tb) = o.text_block_mut() {
                    text_body_ui(ui, tb, changed, obj_id);
                }
            });
    } else if let Some(tb) = o.text_block_mut() {
        text_body_ui(ui, tb, changed, obj_id);
    }

    // (吹) 自動サイズ — 記号挿入のすぐ下 (頻繁に切り替えるので本体タブに埋めない)。
    if !uses_dedicated_bubble_body && let AnnotationKind::Bubble(b) = &mut o.kind {
        bubble_autosize_toggle_ui(ui, b, changed);
    }

    // プリセットバー (色帯): セリフ (常時) + 本体 (吹) / ウィンドウ (窓)。
    if !uses_dedicated_bubble_body {
        ui.add_space(4.0);
        // 窓に対しテキストプリセットを当てると本文スタイルが変わり、ウィンドウプリセットが捉える
        // 本文スタイルから乖離する → ウィンドウリンクを解除する (本文内容では解除しない規約と一貫。
        // Codex P2)。適用検出のため当てる前の本文スタイルを控える。
        let win_text_snap = match &o.kind {
            AnnotationKind::MessageWindow(w) => Some(w.text.clone()),
            _ => None,
        };
        draw_section_bar(ui, TextPropTab::Serifu.color(), |ui| {
            if let Some(tb) = o.text_block_mut() {
                text_preset_bar(ui, tb, presets, changed);
            }
        });
        if let (Some(snap), AnnotationKind::MessageWindow(w)) = (&win_text_snap, &mut o.kind) {
            if w.style_preset_link.is_some() && text_style_diverged(snap, &w.text) {
                w.style_preset_link = None;
            }
        }
        if let AnnotationKind::Bubble(b) = &mut o.kind {
            draw_section_bar(ui, TextPropTab::Body.color(), |ui| {
                shape_preset_bar(ui, b, pivot, presets, changed);
            });
        } else if let AnnotationKind::MessageWindow(w) = &mut o.kind {
            draw_section_bar(ui, TextPropTab::Body.color(), |ui| {
                window_preset_bar(ui, w, presets, changed);
            });
        }
    }

    // (吹) 構造トグル: 結合 / しっぽ表示。戻り値 = しっぽタブを有効化するか。
    let tail_enabled = match &mut o.kind {
        AnnotationKind::Bubble(b) if b.blend == FillBlend::Multiply => {
            if b.merge_with_below {
                b.merge_with_below = false;
                *changed = true;
            }
            false
        }
        AnnotationKind::Bubble(b) if is_annotation_arrow_bubble(b) => false,
        AnnotationKind::Bubble(b) => {
            bubble_struct_toggles_ui(ui, b, changed, obj_id, pivot, tail_stash)
        }
        _ => false,
    };
    // しっぽタブが無効なのに選択されていたら本体へ退避。
    if is_bubble && *tab == TextPropTab::Tail && !tail_enabled {
        *tab = TextPropTab::Body;
    }

    // ===== 詳細タブ =====
    ui.add_space(6.0);
    ui.separator();
    match &mut o.kind {
        AnnotationKind::Text(t) => {
            // テキストは セリフ のみ (タブ行なし)。スタイルを色帯で。
            draw_section_bar(ui, TextPropTab::Serifu.color(), |ui| {
                let snap = t.clone();
                text_block_ui(ui, t, changed, open_font_picker, false);
                // 個別スタイル編集でプリセットリンクを解除 (本文内容の編集では外さない)。
                if t.preset_link.is_some() && text_style_diverged(&snap, t) {
                    t.preset_link = None;
                }
            });
        }
        AnnotationKind::Bubble(b) => {
            if b.blend == FillBlend::Multiply {
                draw_section_bar(ui, TextPropTab::Body.color(), |ui| {
                    marker_bubble_body_ui(ui, b, changed);
                });
                return;
            }
            if is_annotation_arrow_bubble(b) {
                draw_section_bar(ui, TextPropTab::Body.color(), |ui| {
                    annotation_arrow_body_ui(ui, b, changed);
                });
                return;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                for t in [
                    TextPropTab::Serifu,
                    TextPropTab::Body,
                    TextPropTab::Tail,
                    TextPropTab::Deco,
                ] {
                    let enabled = match t {
                        TextPropTab::Tail => tail_enabled,
                        _ => true,
                    };
                    if prop_tab_button(ui, t, *tab == t, enabled, t.label()) {
                        *tab = t;
                    }
                }
            });
            ui.add_space(4.0);
            let cur = *tab;
            draw_section_bar(ui, cur.color(), |ui| match cur {
                TextPropTab::Serifu => {
                    let snap = b.text.clone();
                    text_block_ui(ui, &mut b.text, changed, open_font_picker, true);
                    if b.text.preset_link.is_some() && text_style_diverged(&snap, &b.text) {
                        b.text.preset_link = None;
                    }
                }
                TextPropTab::Tail => {
                    let snap = b.clone();
                    bubble_tail_ui(ui, b, changed);
                    // しっぽ種別はプリセット (tail_kind) に含まれる → 個別編集で link 解除。
                    if b.shape_preset_link.is_some() && shape_style_diverged(&snap, b) {
                        clear_shape_style_link(b);
                    }
                }
                TextPropTab::Deco => {
                    // 飾りは形状プリセットに含まれない (ラボと同じ)。link は切らない。
                    bubble_deco_ui(ui, b, changed);
                }
                // Body (+ Parts/正規化済みは Body に倒れる)。
                _ => {
                    let snap = b.clone();
                    bubble_body_ui(ui, b, changed);
                    if b.shape_preset_link.is_some() && shape_style_diverged(&snap, b) {
                        clear_shape_style_link(b);
                    }
                }
            });
        }
        AnnotationKind::MessageWindow(w) => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                for (t, lbl) in [
                    (TextPropTab::Serifu, "セリフ"),
                    (TextPropTab::Body, "枠"),
                    (TextPropTab::Parts, "部品"),
                ] {
                    if prop_tab_button(ui, t, *tab == t, true, lbl) {
                        *tab = t;
                    }
                }
            });
            ui.add_space(4.0);
            let cur = *tab;
            draw_section_bar(ui, cur.color(), |ui| match cur {
                TextPropTab::Serifu => {
                    // 本文スタイル編集でウィンドウリンクを解除 (本文内容では外さない)。
                    let snap = w.text.clone();
                    text_block_ui(ui, &mut w.text, changed, open_font_picker, false);
                    if w.style_preset_link.is_some() && text_style_diverged(&snap, &w.text) {
                        w.style_preset_link = None;
                    }
                }
                TextPropTab::Parts => {
                    // 名前プレート詳細 / 立ち絵枠 / 続き指標。個別編集でウィンドウリンク解除。
                    let snap = w.clone();
                    window_parts_ui(ui, w, changed);
                    if w.style_preset_link.is_some() && window_style_diverged(&snap, w) {
                        w.style_preset_link = None;
                    }
                }
                // 枠 (Body)。
                _ => {
                    let snap = w.clone();
                    window_body_ui(ui, w, changed);
                    if w.style_preset_link.is_some() && window_style_diverged(&snap, w) {
                        w.style_preset_link = None;
                    }
                }
            });
        }
        // スタンプは上で早期 return 済み。
        AnnotationKind::Stamp(_) => {}
    }
}

/// 常時表示: 本文テキスト欄 + (記法 ON 時) カーソル位置への記号挿入ボタン。記法トグルと
/// 記号セット選択は セリフ タブ側。本文内容の編集はプリセットリンクを切らない (mIV 規約)
/// ので、ここでは `changed` を立てるだけ (リンク解除は呼び出し側のスタイル差分判定に任せる)。
fn text_body_ui(ui: &mut egui::Ui, t: &mut TextBlock, changed: &mut bool, sel: u64) {
    // 安定 id を与えて記号挿入後にキャレットを復元できるようにする。
    let text_edit_id = egui::Id::unique(("comic_text_edit", sel));
    let te_out = egui::TextEdit::multiline(&mut t.text)
        .id(text_edit_id)
        .desired_rows(3)
        .desired_width(f32::INFINITY)
        .hint_text("テキスト")
        .show(ui);
    if te_out.response.changed() {
        *changed = true;
    }
    let text_sel: Option<(usize, usize)> = te_out
        .cursor_range
        .map(|r| (r.primary.index.0, r.secondary.index.0));
    // 記法 ON のとき、本文欄の直下に記号挿入ボタンを出す。選択範囲があればそれを囲み、
    // 無ければキャレット位置 (末尾) に空ペアを挿入する (ラボ `draw_text_body` 相当)。
    if t.markup_enabled {
        let rules = t.markup_rules.clone();
        ui.horizontal_wrapped(|ui| {
            ui.label("記号挿入:");
            for rule in &rules {
                let dir_label = match rule.dir {
                    InlineDir::TateChuYoko => "縦中横",
                    InlineDir::Sideways => "横倒し",
                    InlineDir::Upright => "正立",
                };
                if ui
                    .button(format!("{}{} {}", rule.open, rule.close, dir_label))
                    .clicked()
                {
                    let (a, b) = text_sel.unwrap_or_else(|| {
                        let n = t.text.chars().count();
                        (n, n)
                    });
                    let (s, e) = (a.min(b), a.max(b));
                    let caret = insert_markers(&mut t.text, s, e, rule.open, rule.close);
                    let ctx = ui.ctx();
                    if let Some(mut st) = egui::text_edit::TextEditState::load(ctx, text_edit_id) {
                        let cc = egui::text::CCursor::new(caret);
                        st.cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(cc)));
                        st.store(ctx, text_edit_id);
                    }
                    ctx.memory_mut(|m| m.request_focus(text_edit_id));
                    *changed = true;
                }
            }
        });
    }
}

/// 常時表示 (吹き出し): 自動サイズトグル。頻繁に切り替えるので本体タブではなく上部に置く
/// (ラボ `draw_bubble_autosize_toggle` 相当)。mIV はオフ時の形状凍結は行わない (現挙動維持)。
fn bubble_autosize_toggle_ui(ui: &mut egui::Ui, b: &mut BubbleObject, changed: &mut bool) {
    let mut auto = b.auto_size;
    if ui
        .checkbox(&mut auto, "吹き出し自動サイズ")
        .on_hover_text("文字に合わせて形状サイズを決める")
        .changed()
    {
        b.auto_size = auto;
        *changed = true;
    }
}

/// 常時表示 (吹き出し): 構造トグル = 結合 / しっぽ表示 (ラボ `draw_bubble_toggles` 相当)。
/// 戻り値はしっぽタブを有効化するか (= しっぽが存在し、かつ形状がしっぽを描く)。off→on は
/// stash から復元して位置を覚える。結合・しっぽともに非対応形状ではトグルを無効化する。
fn bubble_struct_toggles_ui(
    ui: &mut egui::Ui,
    b: &mut BubbleObject,
    changed: &mut bool,
    obj_id: u64,
    pivot: (f32, f32),
    tail_stash: &mut HashMap<u64, Tail>,
) -> bool {
    ui.add_space(2.0);
    // 結合 (「すぐ下」= z 順で直下の吹き出しと union)。**直下のみ**なのは意図的 — 間に別
    // オブジェクトが挟まる吹き出しまで飛ばして融合すると z 重なり順が壊れるため (comic-core
    // raster の merge グルーピングが連続 z だけを 1 ユニット化する仕様)。ラベルを「すぐ下の
    // 吹き出しと結合」にして利用者へ直下条件を伝える。塗りつぶせる本体を持つ形状のみ対応 —
    // ぼかし系 / 線描画系 / テキストのみ (意識 / 集中線 / 流線 / なし) は不可なのでトグルを
    // 無効化し、別形状で立った stale フラグをクリアする。
    let merge_supported = comic_core::shape_is_mergeable(&b.shape);
    if !merge_supported && b.merge_with_below {
        b.merge_with_below = false;
        *changed = true;
    }
    let merge_resp = ui.add_enabled(
        merge_supported,
        egui::Checkbox::new(&mut b.merge_with_below, "すぐ下の吹き出しと結合"),
    );
    if merge_supported && merge_resp.changed() {
        *changed = true;
    }
    if !merge_supported {
        merge_resp.on_disabled_hover_text("この形状は結合に対応していません");
    }

    // しっぽ表示 (off→on で stash 復元)。しっぽを描かない形状 (集中線 / 流線 / 意識 / なし)
    // ではトグルを無効化する (見えない選択可能なしっぽ形状を作らせない)。
    let tail_supported = comic_core::shape_renders_tail(&b.shape);
    let mut has_tail = b.tail.is_some();
    let tail_resp = ui.add_enabled(
        tail_supported,
        egui::Checkbox::new(&mut has_tail, "しっぽを表示"),
    );
    if tail_supported && tail_resp.changed() {
        if has_tail {
            b.tail = Some(
                tail_stash
                    .remove(&obj_id)
                    .unwrap_or_else(|| default_bubble_tail(pivot)),
            );
        } else if let Some(t) = b.tail.take() {
            tail_stash.insert(obj_id, t);
        }
        // しっぽ種別は形状プリセットに含まれる → 付与/除去で link 解除 (glow off)。
        clear_shape_style_link(b);
        *changed = true;
    }
    if !tail_supported {
        tail_resp.on_disabled_hover_text("この形状はしっぽに対応していません");
    }

    b.tail.is_some() && tail_supported
}

/// 常時表示 (ウィンドウ): 名前ヘッダ = 表示モード + 名前色 + 話者名。話者名は頻繁に変える
/// ので部品タブではなく上部に置く (ラボ `draw_window_name_header` 相当)。プレートの詳細
/// スタイル (サイズ / 塗り / 枠 / 角丸 / 余白 / オフセット) は 部品 タブ側 (`window_parts_ui`)。
fn window_name_header_ui(ui: &mut egui::Ui, w: &mut MessageWindowObject, changed: &mut bool) {
    ui.horizontal(|ui| {
        let combo_label = ui.label("名前");
        egui::ComboBox::from_id_salt("win_name_mode")
            .selected_text(name_plate_mode_label(w.name_plate.mode))
            .show_ui(ui, |ui| {
                for m in [
                    NamePlateMode::None,
                    NamePlateMode::Inline,
                    NamePlateMode::Boxed,
                    NamePlateMode::Above,
                ] {
                    if ui
                        .selectable_value(&mut w.name_plate.mode, m, name_plate_mode_label(m))
                        .changed()
                    {
                        *changed = true;
                    }
                }
            })
            .response
            .labelled_by(combo_label.id);
        if w.name_plate.mode != NamePlateMode::None {
            let mut col = to_c32(w.name_plate.name.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                w.name_plate.name.color = from_c32(col);
                *changed = true;
            }
        }
    });
    if w.name_plate.mode != NamePlateMode::None {
        *changed |=
            crate::ime_focus::add_singleline(ui, &mut w.name_plate.name.text, None, |edit| {
                edit.desired_width(f32::INFINITY).hint_text("話者名")
            })
            .changed();
    }
}

/// セリフプリセットが捉えるスタイル各フィールドのいずれかが変わったか (本文内容と
/// preset_link は無視)。個別編集でリンクを解除する判定に使う。
fn text_style_diverged(a: &TextBlock, b: &TextBlock) -> bool {
    a.font_key != b.font_key
        || a.size_px != b.size_px
        || a.color != b.color
        || a.orientation != b.orientation
        || a.align != b.align
        || a.line_gap != b.line_gap
        || a.letter_gap != b.letter_gap
        || a.outline != b.outline
        || a.extra_outlines != b.extra_outlines
        || a.shadow != b.shadow
        || a.glow != b.glow
        || a.background != b.background
        || a.echo != b.echo
        || a.auto_tcy != b.auto_tcy
        || a.markup_enabled != b.markup_enabled
        || a.markup_rules != b.markup_rules
        || a.bold != b.bold
        || a.italic != b.italic
}

/// 本体プリセット (ShapeStylePreset) が捉えるフィールドのいずれかが変わったか。しっぽの
/// 位置は対象外 (preset は tail_kind のみ)。
fn shape_style_diverged(a: &BubbleObject, b: &BubbleObject) -> bool {
    a.shape != b.shape
        || a.tail.map(|t| t.kind) != b.tail.map(|t| t.kind)
        || a.fill != b.fill
        || a.fill_opacity != b.fill_opacity
        || a.outline != b.outline
        || a.padding_px != b.padding_px
}

/// ウィンドウプリセットが適用する視覚フィールドのいずれかが変わったか。レイアウト
/// (size/position) は preset が適用しないので対象外。本文 TEXT も対象外 (別タブで編集)。
fn window_style_diverged(a: &MessageWindowObject, b: &MessageWindowObject) -> bool {
    a.corner_px != b.corner_px
        || a.fill_mode != b.fill_mode
        || a.fill != b.fill
        || a.fill_opacity != b.fill_opacity
        || a.gradient_to != b.gradient_to
        || a.scrim_dense_side != b.scrim_dense_side
        || a.frame != b.frame
        || a.outline != b.outline
        || a.frame_gap_px != b.frame_gap_px
        || a.shadow != b.shadow
        || a.padding != b.padding
        || a.v_anchor != b.v_anchor
        || a.wrap != b.wrap
        || a.indicator != b.indicator
        || a.indicator_auto != b.indicator_auto
        || a.portrait != b.portrait
        || name_plate_style_diverged(&a.name_plate, &b.name_plate)
}

/// 名前プレートの**装飾**差 (名前の TEXT 内容とフォントは比較から除外)。
///
/// 話者名そのもの (name.text) はインスタンス固有の内容であってプリセットが定義する
/// スタイルではないので、名前を打ち替えてもウィンドウリンクは切らない。これは mIV の
/// プリセット規約 (本文内容では link を切らない = `text_style_diverged` も `text` を無視) と
/// 一貫した挙動で、ラボ `draw_window_name_header` が名前編集でも link を切るのとは意図的に
/// 異なる (Codex P3。mIV 側の規約の方が一貫しているのでこちらを採用)。プレートの
/// スタイル (mode / 色 / 塗り / 枠 / 角丸 / 余白 / オフセット / サイズ) を変えれば
/// ちゃんと link は切れる。name.font_key は名前専用フォント UI を持たないので無視。
fn name_plate_style_diverged(a: &comic_core::NamePlate, b: &comic_core::NamePlate) -> bool {
    let mut an = a.clone();
    let mut bn = b.clone();
    an.name.text = String::new();
    bn.name.text = String::new();
    an.name.font_key = String::new();
    bn.name.font_key = String::new();
    an != bn
}

/// プリセットの保存/更新対象の種別 (= どのプリセットバーから要求されたか)。常時表示エリアで
/// セリフ + 本体/ウィンドウのバーが同時に出るようになったため、要求がどの種類のプリセットを
/// 対象とするかを明示しないと、オブジェクト種別で誤判定する (Codex P2: 吹き出しのセリフバーの
/// 「保存」が本体プリセットを保存してしまう問題)。
#[derive(Clone, Copy, PartialEq, Eq)]
enum PresetTarget {
    Text,
    Shape,
    Window,
}

/// プリセットバー周りの状態。詳細パネルの外 (draw_text_panel) で結果を処理する。
#[derive(Default)]
struct PresetRequests {
    /// 現在のスタイルを新規ユーザープリセットとして保存 (対象種別付き)。
    save: Option<PresetTarget>,
    /// (対象種別, id): この user プリセットを現在のスタイルで更新。
    update: Option<(PresetTarget, String)>,
    /// この user プリセット id を削除 (id ベースなので種別非依存)。
    delete: Option<String>,
}

/// 詳細パネルの編集 UI へ渡すプリセット文脈 (一覧スナップショット + 名前入力 + 要求)。
struct PresetCtx<'a> {
    text: &'a [TextStylePreset],
    shape: &'a [ShapeStylePreset],
    window: &'a [WindowStylePreset],
    name_input: &'a mut String,
    reqs: &'a mut PresetRequests,
}

/// 共通プリセットバー: 適用ボタン群 (リンク中は点灯) + user の × 削除 + 名前入力 +
/// 「現在を保存」/「更新」。適用された id を返し、保存/更新/削除は `reqs` に立てる。
fn preset_buttons_ui(
    ui: &mut egui::Ui,
    target: PresetTarget,
    entries: &[(String, String, bool)], // (id, name, is_system)
    linked: Option<&str>,
    name_input: &mut String,
    reqs: &mut PresetRequests,
) -> Option<String> {
    let mut applied: Option<String> = None;
    ui.horizontal_wrapped(|ui| {
        for (id, name, is_system) in entries {
            let is_linked = linked == Some(id.as_str());
            let mut btn = egui::Button::new(egui::RichText::new(name).size(12.0));
            if is_linked {
                btn = btn.fill(egui::Color32::from_rgb(50, 96, 140)); // リンク中は点灯
            }
            if ui.add(btn).clicked() {
                applied = Some(id.clone());
            }
            if !is_system && ui.small_button("×").on_hover_text("削除").clicked() {
                reqs.delete = Some(id.clone());
            }
        }
    });
    ui.horizontal(|ui| {
        crate::ime_focus::add_singleline(ui, name_input, None, |edit| {
            edit.hint_text("プリセット名").desired_width(110.0)
        });
        if ui.button("現在を保存").clicked() {
            reqs.save = Some(target);
        }
        if let Some(id) = linked {
            if !crate::comic_presets::is_system_preset(id) && ui.button("更新").clicked() {
                reqs.update = Some((target, id.to_string()));
            }
        }
    });
    applied
}

/// セリフ (テキスト) プリセットバー。クリックで `t` に適用 + リンク。
fn text_preset_bar(
    ui: &mut egui::Ui,
    t: &mut TextBlock,
    presets: &mut PresetCtx,
    changed: &mut bool,
) {
    ui.label(egui::RichText::new("セリフプリセット").strong());
    let entries: Vec<(String, String, bool)> = presets
        .text
        .iter()
        .map(|p| {
            (
                p.id.clone(),
                p.name.clone(),
                crate::comic_presets::is_system_preset(&p.id),
            )
        })
        .collect();
    let applied = preset_buttons_ui(
        ui,
        PresetTarget::Text,
        &entries,
        t.preset_link.as_deref(),
        presets.name_input,
        presets.reqs,
    );
    if let Some(id) = applied {
        if let Some(p) = presets.text.iter().find(|p| p.id == id) {
            p.apply_to(t);
            *changed = true;
        }
    }
    ui.separator();
}

/// 本体 (吹き出し) プリセットバー。クリックで `b` に適用 + リンク。
fn shape_preset_bar(
    ui: &mut egui::Ui,
    b: &mut BubbleObject,
    pivot: (f32, f32),
    presets: &mut PresetCtx,
    changed: &mut bool,
) {
    ui.label(egui::RichText::new("本体プリセット").strong());
    let entries: Vec<(String, String, bool)> = presets
        .shape
        .iter()
        .map(|p| {
            (
                p.id.clone(),
                p.name.clone(),
                crate::comic_presets::is_system_preset(&p.id),
            )
        })
        .collect();
    let applied = preset_buttons_ui(
        ui,
        PresetTarget::Shape,
        &entries,
        b.shape_preset_link.as_deref(),
        presets.name_input,
        presets.reqs,
    );
    if let Some(id) = applied {
        if let Some(p) = presets.shape.iter().find(|p| p.id == id) {
            let annotation_tag = b
                .shape_preset_link
                .as_deref()
                .filter(|link| is_annotation_shape_tag(Some(link)))
                .map(str::to_owned);
            p.apply_to(b, default_bubble_tail(pivot));
            if annotation_tag.is_some() {
                b.shape_preset_link = annotation_tag;
            }
            *changed = true;
        }
    }
    ui.separator();
}

/// ウィンドウプリセットバー。クリックで `w` に適用 + リンク。
fn window_preset_bar(
    ui: &mut egui::Ui,
    w: &mut MessageWindowObject,
    presets: &mut PresetCtx,
    changed: &mut bool,
) {
    ui.label(egui::RichText::new("ウィンドウプリセット").strong());
    let entries: Vec<(String, String, bool)> = presets
        .window
        .iter()
        .map(|p| {
            (
                p.id.clone(),
                p.name.clone(),
                crate::comic_presets::is_system_preset(&p.id),
            )
        })
        .collect();
    let applied = preset_buttons_ui(
        ui,
        PresetTarget::Window,
        &entries,
        w.style_preset_link.as_deref(),
        presets.name_input,
        presets.reqs,
    );
    if let Some(id) = applied {
        if let Some(p) = presets.window.iter().find(|p| p.id == id) {
            p.apply_to(w);
            *changed = true;
        }
    }
    ui.separator();
}

/// セリフ タブの中身: TextBlock の **スタイル** 編集 (フォント・サイズ・色・太字/斜体・
/// 向き・整列・袋文字・自動縦中横・記法・行間字間)。本文テキスト欄と記号挿入は常時表示の
/// `text_body_ui` 側へ分離した (ラボ `draw_text_font` + `draw_serifu_tab` 相当)。
fn text_block_ui(
    ui: &mut egui::Ui,
    t: &mut TextBlock,
    changed: &mut bool,
    open_font_picker: &mut bool,
    show_v_center_ink: bool,
) {
    // フォント選択 (現在のフォント名 + 選択ボタン)。ピッカーは別ダイアログで開く。
    ui.horizontal(|ui| {
        ui.label("フォント");
        let cur = if t.font_key.is_empty() || t.font_key == crate::comic_overlay::COMIC_FONT_KEY {
            "既定 (システム)".to_string()
        } else {
            t.font_key.clone()
        };
        if ui
            .button(egui::RichText::new(cur).size(12.0))
            .on_hover_text("フォントを見本から選択")
            .clicked()
        {
            *open_font_picker = true;
        }
    });
    if ui
        .add(
            crate::ui_helpers::PanelSlider::new(&mut t.size_px, 8.0..=400.0)
                .text("サイズ")
                .clamping(egui::SliderClamping::Edits),
        )
        .changed()
    {
        *changed = true;
    }
    ui.horizontal(|ui| {
        ui.label("色");
        let mut col = to_c32(t.color);
        if annotation_color_edit_button(ui, &mut col).changed() {
            t.color = from_c32(col);
            *changed = true;
        }
        let mut bold = t.bold;
        if ui.checkbox(&mut bold, "太").changed() {
            t.bold = bold;
            *changed = true;
        }
        let mut italic = t.italic;
        if ui.checkbox(&mut italic, "斜").changed() {
            t.italic = italic;
            *changed = true;
        }
    });
    ui.horizontal(|ui| {
        ui.label("向き");
        let mut o = t.orientation;
        if ui
            .selectable_label(o == Orientation::Horizontal, "横")
            .clicked()
        {
            o = Orientation::Horizontal;
        }
        if ui
            .selectable_label(o == Orientation::Vertical, "縦")
            .clicked()
        {
            o = Orientation::Vertical;
        }
        if o != t.orientation {
            t.orientation = o;
            *changed = true;
        }
        ui.separator();
        ui.label("整列");
        let mut a = t.align;
        for (val, lbl) in [
            (TextAlign::Start, "始"),
            (TextAlign::Center, "中"),
            (TextAlign::End, "終"),
        ] {
            if ui.selectable_label(a == val, lbl).clicked() {
                a = val;
            }
        }
        if a != t.align {
            t.align = a;
            *changed = true;
        }
    });
    if show_v_center_ink
        && ui
            .checkbox(&mut t.v_center_ink, "文字を上下中央に補正")
            .on_hover_text("文字の見た目に合わせて上下中央に配置します。オフは従来の配置です")
            .changed()
    {
        *changed = true;
    }
    // 袋文字。
    let mut has_outline = t.outline.is_some();
    if ui.checkbox(&mut has_outline, "袋文字").changed() {
        t.outline = if has_outline {
            Some(StrokeStyle {
                color: Rgba::WHITE,
                width_px: 4.0,
            })
        } else {
            None
        };
        *changed = true;
    }
    if let Some(o) = &mut t.outline {
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = DETAIL_ROW_SLIDER_W;
            ui.label("縁色");
            let mut col = to_c32(o.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                o.color = from_c32(col);
                *changed = true;
            }
            if ui
                .add(crate::ui_helpers::PanelSlider::new(&mut o.width_px, 0.0..=30.0).text("太さ"))
                .changed()
            {
                *changed = true;
            }
        });
    }
    text_effects_ui(ui, t, changed);
    let mut tcy = t.auto_tcy;
    if ui
        .checkbox(&mut tcy, "自動縦中横")
        .on_hover_text("縦書きで数字 2-3 桁や !? を横向きに組む")
        .changed()
    {
        t.auto_tcy = tcy;
        *changed = true;
    }
    // 記法 (記号で囲んで縦中横/横倒し)。トグル + 記号セット選択。挿入ボタンは本文欄の下。
    if ui
        .checkbox(&mut t.markup_enabled, "記法を使う (記号で縦中横/横倒し)")
        .changed()
    {
        *changed = true;
    }
    if t.markup_enabled {
        // 3 つの記号セット。先頭ペア=縦中横 / 2 番目=横倒し。現在値は open/close 一致で判定。
        let sets: [(&str, Vec<MarkupRule>); 3] = [
            ("[ ]  { }", comic_core::markup_rules_brackets()),
            ("〈 〉  《 》", comic_core::markup_rules_angle()),
            ("〚 〛  〘 〙", comic_core::markup_rules_white()),
        ];
        let cur_idx = sets
            .iter()
            .position(|(_, r)| marker_pairs_eq(&t.markup_rules, r));
        let cur_label = cur_idx.map(|i| sets[i].0).unwrap_or("カスタム");
        ui.horizontal(|ui| {
            let combo_label = ui.label("記号セット");
            egui::ComboBox::from_id_salt("marker_set_combo")
                .selected_text(cur_label)
                .show_ui(ui, |ui| {
                    for (i, (label, rules)) in sets.iter().enumerate() {
                        if ui.selectable_label(cur_idx == Some(i), *label).clicked() {
                            t.markup_rules = rules.clone();
                            *changed = true;
                        }
                    }
                })
                .response
                .labelled_by(combo_label.id);
        });
    }
    // 行間 / 字間。
    if ui
        .add(crate::ui_helpers::PanelSlider::new(&mut t.line_gap, -20.0..=80.0).text("行間"))
        .changed()
    {
        *changed = true;
    }
    if ui
        .add(crate::ui_helpers::PanelSlider::new(&mut t.letter_gap, -10.0..=60.0).text("字間"))
        .changed()
    {
        *changed = true;
    }
}

fn text_effects_ui(ui: &mut egui::Ui, t: &mut TextBlock, changed: &mut bool) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new("文字効果").strong());

    if !t.extra_outlines.is_empty() {
        let mut remove = None;
        for (i, outline) in t.extra_outlines.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = DETAIL_ROW_SLIDER_W;
                let outline_label = ui.label(format!("外フチ{}", i + 1));
                let mut col = to_c32(outline.color);
                if annotation_color_edit_button(ui, &mut col).changed() {
                    outline.color = from_c32(col);
                    *changed = true;
                }
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(&mut outline.width_px, 0.0..=48.0)
                            .id_salt(("text_extra_outline_width", i))
                            .text("太さ"),
                    )
                    .labelled_by(outline_label.id)
                    .changed();
                if ui.small_button("削除").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            t.extra_outlines.remove(i);
            *changed = true;
        }
    }
    if ui.button("外フチ追加").clicked() {
        let next_w = t.outline.map(|s| s.width_px).unwrap_or(3.0).max(
            t.extra_outlines
                .iter()
                .map(|s| s.width_px)
                .fold(0.0, f32::max),
        ) + 3.0;
        t.extra_outlines.push(StrokeStyle {
            color: Rgba::BLACK,
            width_px: next_w.min(48.0),
        });
        *changed = true;
    }

    let mut has_shadow = t.shadow.is_some();
    if ui.checkbox(&mut has_shadow, "影").changed() {
        t.shadow = if has_shadow {
            Some(TextShadowStyle::default())
        } else {
            None
        };
        *changed = true;
    }
    if let Some(sh) = &mut t.shadow {
        ui.horizontal(|ui| {
            ui.label("影色");
            let mut col = to_c32(sh.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                sh.color = from_c32(col);
                *changed = true;
            }
            ui.label("X");
            let response = ui.add(egui::DragValue::new(&mut sh.offset.0).speed(0.5));
            crate::ui_helpers::set_accessibility_label(&response, "影 X");
            *changed |= response.changed();
            ui.label("Y");
            let response = ui.add(egui::DragValue::new(&mut sh.offset.1).speed(0.5));
            crate::ui_helpers::set_accessibility_label(&response, "影 Y");
            *changed |= response.changed();
        });
        *changed |= ui
            .add(crate::ui_helpers::PanelSlider::new(&mut sh.blur_px, 0.0..=48.0).text("ぼかし"))
            .changed();
        let response = ui
            .add(crate::ui_helpers::PanelSlider::new(&mut sh.spread_px, 0.0..=24.0).text("広がり"));
        crate::ui_helpers::set_accessibility_label(&response, "影 広がり");
        *changed |= response.changed();
    }

    let mut has_glow = t.glow.is_some();
    if ui.checkbox(&mut has_glow, "発光").changed() {
        t.glow = if has_glow {
            Some(TextGlowStyle::default())
        } else {
            None
        };
        *changed = true;
    }
    if let Some(glow) = &mut t.glow {
        ui.horizontal(|ui| {
            ui.label("発光色");
            let mut col = to_c32(glow.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                glow.color = from_c32(col);
                *changed = true;
            }
        });
        *changed |= ui
            .add(crate::ui_helpers::PanelSlider::new(&mut glow.radius_px, 0.0..=64.0).text("半径"))
            .changed();
        let response = ui.add(
            crate::ui_helpers::PanelSlider::new(&mut glow.spread_px, 0.0..=32.0).text("広がり"),
        );
        crate::ui_helpers::set_accessibility_label(&response, "発光 広がり");
        *changed |= response.changed();
    }

    let mut has_bg = t.background.is_some();
    if ui.checkbox(&mut has_bg, "背景プレート").changed() {
        t.background = if has_bg {
            Some(TextBackgroundStyle::default())
        } else {
            None
        };
        *changed = true;
    }
    if let Some(bg) = &mut t.background {
        ui.horizontal(|ui| {
            ui.label("背景色");
            let mut col = to_c32(bg.fill);
            if annotation_color_edit_button(ui, &mut col).changed() {
                bg.fill = from_c32(col);
                *changed = true;
            }
        });
        *changed |= ui
            .add(crate::ui_helpers::PanelSlider::new(&mut bg.padding_px, 0.0..=80.0).text("余白"))
            .changed();
        *changed |= ui
            .add(crate::ui_helpers::PanelSlider::new(&mut bg.corner_px, 0.0..=80.0).text("角丸"))
            .changed();
    }

    let mut has_echo = t.echo.is_some();
    if ui.checkbox(&mut has_echo, "Echo").changed() {
        t.echo = if has_echo {
            Some(TextEchoStyle::default())
        } else {
            None
        };
        *changed = true;
    }
    if let Some(echo) = &mut t.echo {
        ui.horizontal(|ui| {
            ui.label("Echo色");
            let mut col = to_c32(echo.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                echo.color = from_c32(col);
                *changed = true;
            }
            let coordinate_label = ui.label("数");
            let mut count = echo.count as i32;
            if ui
                .add(egui::DragValue::new(&mut count).range(1..=12))
                .labelled_by(coordinate_label.id)
                .changed()
            {
                echo.count = count.clamp(1, 12) as u32;
                *changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("X");
            let response = ui.add(egui::DragValue::new(&mut echo.offset.0).speed(0.5));
            crate::ui_helpers::set_accessibility_label(&response, "Echo X");
            *changed |= response.changed();
            ui.label("Y");
            let response = ui.add(egui::DragValue::new(&mut echo.offset.1).speed(0.5));
            crate::ui_helpers::set_accessibility_label(&response, "Echo Y");
            *changed |= response.changed();
        });
    }
}

/// 形状の `seed` 表示 + 「再生成」ボタン (ラボ `tab_body` の seed 行)。クリックで seed を +1
/// して手続き的形状 (トゲ/こぶ/集中線/流線等) の乱数配置を振り直す。
fn shape_seed_row(ui: &mut egui::Ui, shape_seed: &mut u32, changed: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(format!("seed {shape_seed}"));
        if ui.button("再生成").clicked() {
            *shape_seed = shape_seed.wrapping_add(1);
            *changed = true;
        }
    });
}

/// Multiply marker editor: one object stays entirely in the multiply path, so
/// only the marker's geometry, color, and strength are user-editable.
fn marker_bubble_body_ui(ui: &mut egui::Ui, b: &mut BubbleObject, changed: &mut bool) {
    if let BubbleShape::RoundRect {
        half_w,
        half_h,
        corner_px,
    } = &mut b.shape
    {
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                    .text("半幅")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed();
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(half_h, 1.0..=800.0)
                    .text("半高")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed();
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(corner_px, 0.0..=200.0)
                    .text("角丸")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed();
    }
    if let Some(fill) = &mut b.fill {
        ui.horizontal(|ui| {
            ui.label("塗り色");
            let mut color = to_c32(*fill);
            if annotation_color_edit_button(ui, &mut color).changed() {
                *fill = from_c32(color);
                *changed = true;
            }
        });
    }
    if ui
        .add(crate::ui_helpers::PanelSlider::new(&mut b.fill_opacity, 0.0..=1.0).text("不透明度"))
        .changed()
    {
        *changed = true;
    }
}

/// 注釈プリセットの矢印専用エディタ。内部の half extent / half thickness は
/// 利用者向けには全長・全幅・線太さへ換算して表示する。
fn annotation_arrow_body_ui(ui: &mut egui::Ui, b: &mut BubbleObject, changed: &mut bool) {
    if let BubbleShape::Arrow {
        half_w,
        half_h,
        head_len_px,
        shaft_half_px,
        ..
    } = &mut b.shape
    {
        let mut full_length = *half_w * 2.0;
        if ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut full_length, 20.0..=2000.0)
                    .text("全長")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed()
        {
            *half_w = full_length * 0.5;
            *changed = true;
        }

        let mut shaft_width = shaft_half_px.unwrap_or(*half_h * 0.45) * 2.0;
        if ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut shaft_width, 1.0..=60.0)
                    .text("線太さ")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed()
        {
            *shaft_half_px = Some(shaft_width * 0.5);
            *changed = true;
        }

        let mut head_length = head_len_px.unwrap_or(*half_w * 0.9);
        if ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut head_length, 1.0..=2000.0)
                    .text("先端の長さ")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed()
        {
            *head_len_px = Some(head_length);
            *changed = true;
        }

        let mut head_width = *half_h * 2.0;
        if ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut head_width, 2.0..=1000.0)
                    .text("先端の幅")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed()
        {
            *half_h = head_width * 0.5;
            *changed = true;
        }
    }

    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = DETAIL_ROW_SLIDER_W;
        ui.label("塗り色");
        let mut color = to_c32(b.fill.unwrap_or(b.outline.color));
        if annotation_color_edit_button(ui, &mut color).changed() {
            b.fill = Some(from_c32(color));
            *changed = true;
        }
        if ui
            .add(crate::ui_helpers::PanelSlider::new(&mut b.fill_opacity, 0.0..=1.0).text("不透明"))
            .changed()
        {
            *changed = true;
        }
    });
}

/// 吹き出し「本体」タブ (形状・形状別パラメータ・塗り・輪郭・余白)。本文は セリフ タブ、
/// しっぽは しっぽ タブ、自動サイズ・結合は常時表示エリアへ分離している。形状別スライダーの
/// 個別編集は `b.shape` を変えるので、呼び出し側の `shape_style_diverged` 判定でプリセット
/// リンクが解除される (ラボ `tab_body` の match ブロック相当)。
fn bubble_body_ui(ui: &mut egui::Ui, b: &mut BubbleObject, changed: &mut bool) {
    // 形状コンボ。
    let cur = ShapeKind::from_shape(&b.shape);
    let (hw, hh) = shape_half(&b.shape);
    let mut next = cur;
    egui::ComboBox::from_label("形状")
        .selected_text(cur.label())
        .show_ui(ui, |ui| {
            for k in ShapeKind::ALL {
                ui.selectable_value(&mut next, k, k.label());
            }
        });
    if next != cur {
        b.shape = next.to_shape(hw, hh);
        clear_shape_style_link(b);
        *changed = true;
    }

    // 形状別パラメータの微調整。自動サイズ ON のときは寸法 (半幅/半高/rx/ry) を隠し、
    // 文字量から決める。形状固有のパラメータ (トゲ数・こぶ数・辺の数・線の本数・角丸・
    // 向き・線の間隔・seed) は自動サイズでも調整可能。
    let auto = b.auto_size;
    match &mut b.shape {
        BubbleShape::Ellipse { rx, ry, circle } => {
            if !auto {
                if *circle {
                    let mut radius = *rx;
                    if ui
                        .add(
                            crate::ui_helpers::PanelSlider::new(&mut radius, 20.0..=800.0)
                                .text("半径")
                                .clamping(egui::SliderClamping::Edits),
                        )
                        .changed()
                    {
                        *rx = radius;
                        *ry = radius;
                        *changed = true;
                    }
                } else {
                    *changed |= ui
                        .add(
                            crate::ui_helpers::PanelSlider::new(rx, 20.0..=800.0)
                                .text("rx")
                                .clamping(egui::SliderClamping::Edits),
                        )
                        .changed();
                    *changed |= ui
                        .add(
                            crate::ui_helpers::PanelSlider::new(ry, 20.0..=800.0)
                                .text("ry")
                                .clamping(egui::SliderClamping::Edits),
                        )
                        .changed();
                }
            }
        }
        BubbleShape::RoundRect {
            half_w,
            half_h,
            corner_px,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                            .text("半幅")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 20.0..=800.0)
                            .text("半高")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(corner_px, 0.0..=200.0).text("角丸"))
                .changed();
        }
        BubbleShape::Burst {
            rx,
            ry,
            spikes,
            jag,
            shape_seed,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(rx, 20.0..=800.0)
                            .text("rx")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(ry, 20.0..=800.0)
                            .text("ry")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(spikes, 5..=40).text("トゲ数"))
                .changed();
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(jag, 0.2..=0.9).text("トゲの深さ"))
                .changed();
            shape_seed_row(ui, shape_seed, changed);
        }
        BubbleShape::Cloud {
            rx,
            ry,
            lobes,
            amp,
            shape_seed,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(rx, 20.0..=800.0)
                            .text("rx")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(ry, 20.0..=800.0)
                            .text("ry")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(lobes, 5..=24).text("こぶ数"))
                .changed();
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(amp, 0.04..=0.4).text("こぶの深さ"))
                .changed();
            shape_seed_row(ui, shape_seed, changed);
        }
        BubbleShape::Polygon { rx, ry, sides } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(rx, 20.0..=800.0)
                            .text("rx")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(ry, 20.0..=800.0)
                            .text("ry")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(sides, 3..=12).text("辺の数"))
                .changed();
        }
        BubbleShape::Diamond { half_w, half_h } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                            .text("半幅")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 20.0..=800.0)
                            .text("半高")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
        }
        BubbleShape::Heart { rx, ry } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(rx, 20.0..=800.0)
                            .text("rx")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(ry, 20.0..=800.0)
                            .text("ry")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
        }
        BubbleShape::Arrow {
            half_w,
            half_h,
            dir_rad,
            ..
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                            .text("長さ半分")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 20.0..=800.0)
                            .text("幅半分")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            let mut deg = dir_rad.to_degrees();
            if ui
                .add(crate::ui_helpers::PanelSlider::new(&mut deg, -180.0..=180.0).text("向き(度)"))
                .changed()
            {
                *dir_rad = deg.to_radians();
                *changed = true;
            }
        }
        BubbleShape::Soft {
            half_w,
            half_h,
            corner_px,
            shape_seed,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                            .text("半幅")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 20.0..=800.0)
                            .text("半高")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(corner_px, 0.0..=200.0).text("角丸"))
                .changed();
            shape_seed_row(ui, shape_seed, changed);
        }
        BubbleShape::MotionLines {
            rx,
            ry,
            count,
            shape_seed,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(rx, 40.0..=1000.0)
                            .text("外半径rx")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(ry, 40.0..=1000.0)
                            .text("外半径ry")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(count, 8..=200).text("線の本数"))
                .changed();
            shape_seed_row(ui, shape_seed, changed);
        }
        BubbleShape::SpeedLines {
            half_w,
            half_h,
            dir_rad,
            count,
            shape_seed,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 40.0..=1000.0)
                            .text("半幅")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 40.0..=1000.0)
                            .text("半高")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(count, 8..=200).text("線の本数"))
                .changed();
            let mut deg = dir_rad.to_degrees();
            if ui
                .add(crate::ui_helpers::PanelSlider::new(&mut deg, -180.0..=180.0).text("向き(度)"))
                .changed()
            {
                *dir_rad = deg.to_radians();
                *changed = true;
            }
            shape_seed_row(ui, shape_seed, changed);
        }
        BubbleShape::TextOnly { half_w, half_h } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                            .text("半幅")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 20.0..=800.0)
                            .text("半高")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            ui.label(
                egui::RichText::new("枠なし・テキストのみ (塗り/枠は描画されません)")
                    .small()
                    .weak(),
            );
        }
        BubbleShape::Concentration { rx, ry, shape_seed } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(rx, 20.0..=800.0)
                            .text("rx")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(ry, 20.0..=800.0)
                            .text("ry")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            shape_seed_row(ui, shape_seed, changed);
        }
        BubbleShape::Strokes {
            half_w,
            half_h,
            corner_px,
            shape_seed,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                            .text("半幅")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 20.0..=800.0)
                            .text("半高")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(corner_px, 0.0..=200.0).text("角丸"))
                .changed();
            shape_seed_row(ui, shape_seed, changed);
        }
        BubbleShape::DoubleStroke {
            half_w,
            half_h,
            corner_px,
            gap_px,
        } => {
            if !auto {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_w, 20.0..=800.0)
                            .text("半幅")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(half_h, 20.0..=800.0)
                            .text("半高")
                            .clamping(egui::SliderClamping::Edits),
                    )
                    .changed();
            }
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(corner_px, 0.0..=200.0).text("角丸"))
                .changed();
            *changed |= ui
                .add(crate::ui_helpers::PanelSlider::new(gap_px, 2.0..=40.0).text("線の間隔"))
                .changed();
        }
    }
    if auto {
        ui.label(
            egui::RichText::new("サイズは文字量に合わせて自動調整 (オフで手動)")
                .small()
                .weak(),
        );
    }

    // 塗り。
    let mut has_fill = b.fill.is_some();
    if ui.checkbox(&mut has_fill, "塗り").changed() {
        b.fill = if has_fill { Some(Rgba::WHITE) } else { None };
        *changed = true;
    }
    if let Some(f) = &mut b.fill {
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = DETAIL_ROW_SLIDER_W;
            ui.label("塗り色");
            let mut col = to_c32(*f);
            if annotation_color_edit_button(ui, &mut col).changed() {
                *f = from_c32(col);
                *changed = true;
            }
            if ui
                .add(
                    crate::ui_helpers::PanelSlider::new(&mut b.fill_opacity, 0.0..=1.0)
                        .text("不透明"),
                )
                .changed()
            {
                *changed = true;
            }
        });
    }
    // 輪郭。
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = DETAIL_ROW_SLIDER_W;
        ui.label("線色");
        let mut col = to_c32(b.outline.color);
        if annotation_color_edit_button(ui, &mut col).changed() {
            b.outline.color = from_c32(col);
            *changed = true;
        }
        if ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut b.outline.width_px, 0.0..=30.0)
                    .text("線幅"),
            )
            .changed()
        {
            *changed = true;
        }
    });
    // 内側余白。(自動サイズ・結合トグルは常時表示エリアへ移動した。)
    if ui
        .add(crate::ui_helpers::PanelSlider::new(&mut b.padding_px, 0.0..=120.0).text("余白"))
        .changed()
    {
        *changed = true;
    }
}

/// 吹き出し「しっぽ」タブ (詳細): 種別 + 幅。表示 on/off は常時表示の構造トグル
/// (`bubble_struct_toggles_ui`) へ移動した。このタブはしっぽが存在するときだけ有効化される
/// ので通常 `b.tail` は Some だが、防御的に None ヒントも出す (ラボ `tab_tail` 相当)。
fn bubble_tail_ui(ui: &mut egui::Ui, b: &mut BubbleObject, changed: &mut bool) {
    let Some(t) = &mut b.tail else {
        ui.label(
            egui::RichText::new("「しっぽを表示」で会話/思考のしっぽを付けられます")
                .small()
                .color(egui::Color32::from_gray(160)),
        );
        return;
    };
    // 形式 (三角=会話 / 思考(丸))。
    ui.horizontal(|ui| {
        ui.label("形式");
        if ui
            .radio(matches!(t.kind, TailKind::Spike), "三角")
            .clicked()
        {
            t.kind = TailKind::Spike;
            *changed = true;
        }
        if ui
            .radio(matches!(t.kind, TailKind::Thought), "思考(丸)")
            .clicked()
        {
            t.kind = TailKind::Thought;
            *changed = true;
        }
    });
    // 先端 (tip) を画像座標で直接編集 (キャンバスのハンドルドラッグと等価)。
    ui.horizontal(|ui| {
        ui.label("先端");
        let response = ui.add(egui::DragValue::new(&mut t.tip.0).speed(1.0));
        crate::ui_helpers::set_accessibility_label(&response, "先端 X");
        *changed |= response.changed();
        let response = ui.add(egui::DragValue::new(&mut t.tip.1).speed(1.0));
        crate::ui_helpers::set_accessibility_label(&response, "先端 Y");
        *changed |= response.changed();
    });
    // 付け根の自動配置: 中心→先端のレイが輪郭を抜ける位置に根を付ける (対象を指す)。
    // オフにすると `base_t` で手動指定 (付け根ハンドルのドラッグでも切れる)。先端は固定。
    *changed |= ui
        .checkbox(&mut t.base_auto, "付け根を自動 (対象方向)")
        .changed();
    if !t.base_auto {
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut t.base_t, 0.0..=1.0)
                    .text("付け根位置")
                    .clamping(egui::SliderClamping::Edits),
            )
            .changed();
    }
    let w_label = if matches!(t.kind, TailKind::Thought) {
        "円の大きさ"
    } else {
        "付け根の太さ"
    };
    *changed |= ui
        .add(crate::ui_helpers::PanelSlider::new(&mut t.width_px, 4.0..=200.0).text(w_label))
        .changed();
}

/// ウィンドウの位置プリセット (`position`) + サイズモード (`size_mode`) を、ソース画像
/// 寸法 `(iw, ih)` に対して解決し、pivot (中心) と FullWidth の `half_w` を確定させる。
/// 作成時 / 位置・サイズ・余白の変更時に呼ぶ。`Free` 配置・非ウィンドウ・対象 id 不在は
/// no-op (ラボ `apply_window_placement` 相当)。`fonts` は AutoFitText の高さ算出に使う
/// (None のときは `half_h` で代替)。
fn resolve_window_placement(
    objs: &mut [AnnotationObject],
    id: u64,
    iw: f32,
    ih: f32,
    fonts: Option<&FontSet>,
) {
    let Some(idx) = objs.iter().position(|o| o.id == id) else {
        return;
    };
    let (pos, size_mode, margin) = match &objs[idx].kind {
        AnnotationKind::MessageWindow(w) => (w.position, w.size_mode, w.margin_px),
        _ => return,
    };
    // Free 配置は完全に手動 — ドラッグで置いた位置/幅をそのまま保つ。
    if matches!(pos, WindowPosition::Free) {
        return;
    }
    // 有効半高 (AutoFitText は本文から導出するので fonts が要る)。
    let hh = match &objs[idx].kind {
        AnnotationKind::MessageWindow(w) => match fonts {
            Some(f) => comic_core::effective_window_half_extents(w, f).1,
            None => w.half_h.max(1.0),
        },
        _ => return,
    };
    let (mut px, mut py) = objs[idx].pivot;
    if matches!(size_mode, SizeMode::FullWidth) {
        let new_hw = (iw * 0.5 - margin).max(40.0);
        px = iw * 0.5;
        if let AnnotationKind::MessageWindow(w) = &mut objs[idx].kind {
            w.half_w = new_hw;
        }
    }
    match pos {
        WindowPosition::Top => py = margin + hh,
        WindowPosition::Middle | WindowPosition::Center => py = ih * 0.5,
        WindowPosition::Bottom => py = ih - margin - hh,
        WindowPosition::Free => {}
    }
    objs[idx].pivot = (px, py);
}

/// メッセージウィンドウ「枠」タブ。位置 / サイズ / 角丸 / 背景 (塗り・グラデ・スクリム) /
/// 枠 (二重線・間隔) / 影 / テキスト配置 (縦位置・折り返し) / 余白。本文は セリフ タブ、
/// 名前/立ち絵/指標は 部品 タブへ分離 (ラボ `tab_window_body` 相当)。位置/サイズ/余白の
/// 変更後は呼び出し側 (`draw_text_panel`) が `resolve_window_placement` で pivot を再解決する。
fn window_body_ui(ui: &mut egui::Ui, w: &mut MessageWindowObject, changed: &mut bool) {
    // 位置プリセット。
    ui.horizontal_wrapped(|ui| {
        ui.label("位置");
        for (lbl, p) in [
            ("上", WindowPosition::Top),
            ("中", WindowPosition::Middle),
            ("下", WindowPosition::Bottom),
            ("中央", WindowPosition::Center),
            ("自由", WindowPosition::Free),
        ] {
            if ui.radio(w.position == p, lbl).clicked() {
                w.position = p;
                *changed = true;
            }
        }
    });
    // サイズモード。
    ui.horizontal_wrapped(|ui| {
        ui.label("サイズ");
        for (lbl, m) in [
            ("全幅", SizeMode::FullWidth),
            ("固定", SizeMode::Inset),
            ("文字に合わせ", SizeMode::AutoFitText),
        ] {
            if ui.radio(w.size_mode == m, lbl).clicked() {
                w.size_mode = m;
                *changed = true;
            }
        }
    });
    match w.size_mode {
        SizeMode::Inset => {
            *changed |= ui
                .add(
                    crate::ui_helpers::PanelSlider::new(&mut w.half_w, 40.0..=1200.0)
                        .text("半幅")
                        .clamping(egui::SliderClamping::Edits),
                )
                .changed();
            *changed |= ui
                .add(
                    crate::ui_helpers::PanelSlider::new(&mut w.half_h, 24.0..=800.0)
                        .text("半高")
                        .clamping(egui::SliderClamping::Edits),
                )
                .changed();
        }
        SizeMode::FullWidth => {
            *changed |= ui
                .add(
                    crate::ui_helpers::PanelSlider::new(&mut w.half_h, 24.0..=800.0)
                        .text("半高")
                        .clamping(egui::SliderClamping::Edits),
                )
                .changed();
            *changed |= ui
                .add(
                    crate::ui_helpers::PanelSlider::new(&mut w.margin_px, 0.0..=300.0)
                        .text("左右余白"),
                )
                .changed();
        }
        SizeMode::AutoFitText => {
            ui.label(
                egui::RichText::new("文字量に合わせて自動サイズ")
                    .small()
                    .weak(),
            );
        }
    }
    *changed |= ui
        .add(crate::ui_helpers::PanelSlider::new(&mut w.corner_px, 0.0..=80.0).text("角丸"))
        .changed();

    // 背景 (塗り)。
    ui.add_space(2.0);
    ui.label(egui::RichText::new("背景").strong());
    ui.horizontal_wrapped(|ui| {
        ui.label("種類");
        for (lbl, m) in [
            ("なし", FillMode::None),
            ("単色", FillMode::Solid),
            ("半透明", FillMode::Translucent),
            ("スクリム", FillMode::GradientScrim),
            ("グラデ", FillMode::LinearGradient),
        ] {
            if ui.radio(w.fill_mode == m, lbl).clicked() {
                w.fill_mode = m;
                *changed = true;
            }
        }
    });
    if w.fill_mode != FillMode::None {
        if w.fill.is_none() {
            w.fill = Some(Rgba::new(20, 24, 48, 235));
        }
        if let Some(c) = &mut w.fill {
            ui.horizontal(|ui| {
                ui.label("色");
                let mut col = to_c32(*c);
                if annotation_color_edit_button(ui, &mut col).changed() {
                    *c = from_c32(col);
                    *changed = true;
                }
            });
        }
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut w.fill_opacity, 0.0..=1.0)
                    .text("不透明度"),
            )
            .changed();
        if w.fill_mode == FillMode::GradientScrim {
            ui.horizontal_wrapped(|ui| {
                ui.label("濃い側");
                for (lbl, a) in [
                    ("上", VAnchor::Top),
                    ("中", VAnchor::Center),
                    ("下", VAnchor::Bottom),
                ] {
                    if ui.radio(w.scrim_dense_side == a, lbl).clicked() {
                        w.scrim_dense_side = a;
                        *changed = true;
                    }
                }
            });
        }
        if w.fill_mode == FillMode::LinearGradient {
            if w.gradient_to.is_none() {
                w.gradient_to = Some(Rgba::new(8, 12, 40, 255));
            }
            if let Some(c) = &mut w.gradient_to {
                ui.horizontal(|ui| {
                    ui.label("下端色");
                    let mut col = to_c32(*c);
                    if annotation_color_edit_button(ui, &mut col).changed() {
                        *c = from_c32(col);
                        *changed = true;
                    }
                });
            }
        }
    }

    // 枠 (フレーム)。
    ui.add_space(2.0);
    ui.label(egui::RichText::new("枠").strong());
    ui.horizontal_wrapped(|ui| {
        ui.label("種類");
        for (lbl, f) in [
            ("なし", FrameStyle::None),
            ("単線", FrameStyle::SolidRounded),
            ("二重線", FrameStyle::DoubleLine),
        ] {
            if ui.radio(w.frame == f, lbl).clicked() {
                w.frame = f;
                *changed = true;
            }
        }
    });
    if w.frame != FrameStyle::None {
        ui.horizontal(|ui| {
            ui.label("枠色");
            let mut col = to_c32(w.outline.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                w.outline.color = from_c32(col);
                *changed = true;
            }
        });
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut w.outline.width_px, 0.0..=12.0)
                    .text("枠太さ"),
            )
            .changed();
        if w.frame == FrameStyle::DoubleLine {
            *changed |= ui
                .add(
                    crate::ui_helpers::PanelSlider::new(&mut w.frame_gap_px, 2.0..=24.0)
                        .text("二重間隔"),
                )
                .changed();
        }
    }

    // 影 (ドロップシャドウ)。
    ui.add_space(2.0);
    let mut has_shadow = w.shadow.is_some();
    if ui.checkbox(&mut has_shadow, "影").changed() {
        w.shadow = if has_shadow {
            Some(ShadowStyle::default())
        } else {
            None
        };
        *changed = true;
    }
    if let Some(sh) = &mut w.shadow {
        ui.horizontal(|ui| {
            ui.label("影色");
            let mut col = to_c32(sh.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                sh.color = from_c32(col);
                *changed = true;
            }
            ui.label("X");
            let response = ui.add(egui::DragValue::new(&mut sh.offset.0).speed(0.5));
            crate::ui_helpers::set_accessibility_label(&response, "影 X");
            *changed |= response.changed();
            ui.label("Y");
            let response = ui.add(egui::DragValue::new(&mut sh.offset.1).speed(0.5));
            crate::ui_helpers::set_accessibility_label(&response, "影 Y");
            *changed |= response.changed();
        });
    }

    // テキスト配置 (縦位置 + 折り返し)。
    ui.add_space(2.0);
    ui.label(egui::RichText::new("テキスト配置").strong());
    ui.horizontal(|ui| {
        ui.label("縦位置");
        for (lbl, a) in [
            ("上", VAnchor::Top),
            ("中", VAnchor::Center),
            ("下", VAnchor::Bottom),
        ] {
            if ui.radio(w.v_anchor == a, lbl).clicked() {
                w.v_anchor = a;
                *changed = true;
            }
        }
    });
    *changed |= ui
        .checkbox(&mut w.wrap, "本文を折り返す (禁則処理)")
        .changed();

    // 余白 (per-side insets)。
    ui.add_space(2.0);
    ui.label("余白 (左/上/右/下)");
    ui.horizontal(|ui| {
        let response = ui.add(egui::DragValue::new(&mut w.padding.left).speed(1.0));
        crate::ui_helpers::set_accessibility_label(&response, "余白 左");
        *changed |= response.changed();
        let response = ui.add(egui::DragValue::new(&mut w.padding.top).speed(1.0));
        crate::ui_helpers::set_accessibility_label(&response, "余白 上");
        *changed |= response.changed();
        let response = ui.add(egui::DragValue::new(&mut w.padding.right).speed(1.0));
        crate::ui_helpers::set_accessibility_label(&response, "余白 右");
        *changed |= response.changed();
        let response = ui.add(egui::DragValue::new(&mut w.padding.bottom).speed(1.0));
        crate::ui_helpers::set_accessibility_label(&response, "余白 下");
        *changed |= response.changed();
    });
}

/// メッセージウィンドウ「部品」タブ。名前プレート (モード・名前・色 + 装飾) / 立ち絵枠
/// プレースホルダ / 続き指標。ラボ `draw_window_name_header` + `tab_window_parts` をまとめた。
fn window_parts_ui(ui: &mut egui::Ui, w: &mut MessageWindowObject, changed: &mut bool) {
    // ── 名前プレート (詳細スタイル。表示モード/名前色/話者名は常時表示の名前ヘッダ側) ──
    ui.label(egui::RichText::new("名前プレート").strong());
    if w.name_plate.mode == NamePlateMode::None {
        ui.label(
            egui::RichText::new("上部の「名前」で表示モードを選ぶと詳細スタイルが出ます")
                .small()
                .color(egui::Color32::from_gray(160)),
        );
    }
    if w.name_plate.mode != NamePlateMode::None {
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut w.name_plate.name.size_px, 8.0..=120.0)
                    .text("文字サイズ"),
            )
            .changed();
        if matches!(
            w.name_plate.mode,
            NamePlateMode::Boxed | NamePlateMode::Above
        ) {
            let mut has_fill = w.name_plate.fill.is_some();
            if ui.checkbox(&mut has_fill, "プレート塗り").changed() {
                w.name_plate.fill = if has_fill {
                    Some(Rgba::new(30, 32, 44, 255))
                } else {
                    None
                };
                *changed = true;
            }
            if let Some(c) = &mut w.name_plate.fill {
                ui.horizontal(|ui| {
                    ui.label("塗り色");
                    let mut col = to_c32(*c);
                    if annotation_color_edit_button(ui, &mut col).changed() {
                        *c = from_c32(col);
                        *changed = true;
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.label("枠色");
                let mut col = to_c32(w.name_plate.outline.color);
                if annotation_color_edit_button(ui, &mut col).changed() {
                    w.name_plate.outline.color = from_c32(col);
                    *changed = true;
                }
            });
            *changed |= ui
                .add(
                    crate::ui_helpers::PanelSlider::new(
                        &mut w.name_plate.outline.width_px,
                        0.0..=10.0,
                    )
                    .text("枠太さ"),
                )
                .changed();
            *changed |= ui
                .add(
                    crate::ui_helpers::PanelSlider::new(&mut w.name_plate.corner_px, 0.0..=40.0)
                        .text("角丸"),
                )
                .changed();
            let response = ui.add(
                crate::ui_helpers::PanelSlider::new(&mut w.name_plate.padding_px, 0.0..=40.0)
                    .text("余白"),
            );
            crate::ui_helpers::set_accessibility_label(&response, "名前プレート 余白");
            *changed |= response.changed();
        }
        ui.horizontal(|ui| {
            ui.label("位置 X/Y");
            let response = ui.add(egui::DragValue::new(&mut w.name_plate.offset.0).speed(1.0));
            crate::ui_helpers::set_accessibility_label(&response, "位置 X");
            *changed |= response.changed();
            let response = ui.add(egui::DragValue::new(&mut w.name_plate.offset.1).speed(1.0));
            crate::ui_helpers::set_accessibility_label(&response, "位置 Y");
            *changed |= response.changed();
        });
    }

    // ── 立ち絵枠 (プレースホルダ) ──
    ui.add_space(2.0);
    ui.label(egui::RichText::new("立ち絵枠 (プレースホルダ)").strong());
    ui.horizontal(|ui| {
        ui.label("配置");
        for (lbl, s) in [
            ("なし", PortraitSide::None),
            ("左", PortraitSide::Left),
            ("右", PortraitSide::Right),
        ] {
            if ui.radio(w.portrait.side == s, lbl).clicked() {
                w.portrait.side = s;
                *changed = true;
            }
        }
    });
    if w.portrait.side != PortraitSide::None {
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut w.portrait.width_px, 40.0..=600.0)
                    .text("幅"),
            )
            .changed();
        if w.portrait.fill.is_none() {
            w.portrait.fill = Some(Rgba::new(70, 74, 92, 255));
        }
        if let Some(c) = &mut w.portrait.fill {
            ui.horizontal(|ui| {
                ui.label("色");
                let mut col = to_c32(*c);
                if annotation_color_edit_button(ui, &mut col).changed() {
                    *c = from_c32(col);
                    *changed = true;
                }
            });
        }
        let response = ui.add(
            crate::ui_helpers::PanelSlider::new(&mut w.portrait.margin_px, 0.0..=60.0).text("余白"),
        );
        crate::ui_helpers::set_accessibility_label(&response, "立ち絵枠 余白");
        *changed |= response.changed();
    }

    // ── 続き指標 ──
    ui.add_space(2.0);
    ui.label(egui::RichText::new("続き指標").strong());
    ui.horizontal_wrapped(|ui| {
        for (lbl, k) in [
            ("なし", IndicatorKind::None),
            ("三角", IndicatorKind::Triangle),
            ("山", IndicatorKind::Chevron),
            ("菱", IndicatorKind::Diamond),
            ("点々", IndicatorKind::Dots),
        ] {
            if ui.radio(w.indicator == k, lbl).clicked() {
                w.indicator = k;
                *changed = true;
            }
        }
    });
    if w.indicator != IndicatorKind::None {
        // ゲーム風「まだ続きがある」挙動: 本文が枠から溢れた時だけ指標を出す。
        *changed |= ui
            .checkbox(&mut w.indicator_auto, "テキストが溢れた時だけ表示")
            .changed();
    }
}

fn name_plate_mode_label(m: NamePlateMode) -> &'static str {
    match m {
        NamePlateMode::None => "なし",
        NamePlateMode::Inline => "ラベル",
        NamePlateMode::Boxed => "枠付き",
        NamePlateMode::Above => "上に",
    }
}

/// 吹き出し「飾り」タブ。きらきら / 花 / 泡 の手続き的装飾レイヤーを追加・編集する
/// (ラボ `tab_deco` 相当)。装飾は形状プリセットに含まれないので link は切らない。
fn bubble_deco_ui(ui: &mut egui::Ui, b: &mut BubbleObject, changed: &mut bool) {
    if ui.button("装飾を追加").clicked() {
        let mut layer = DecorationLayer::default();
        // レイヤーごとに異なる seed を割り当てる。`place_decorations` は seed 決定的なので、
        // 同一 seed のレイヤーを重ねると全く同じ位置に乗り「1 つしか描かれていない」ように
        // 見える。max(既存)+1 で衝突を避ける。
        layer.seed = b
            .decorations
            .iter()
            .map(|l| l.seed)
            .max()
            .map(|m| m.wrapping_add(1))
            .unwrap_or(0);
        b.decorations.push(layer);
        *changed = true;
    }
    if b.decorations.is_empty() {
        ui.label(
            egui::RichText::new("「装飾を追加」できらきら/花/泡を縁取りに配置できます")
                .small()
                .color(egui::Color32::from_gray(160)),
        );
        return;
    }
    let mut remove_deco: Option<usize> = None;
    for (di, layer) in b.decorations.iter_mut().enumerate() {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(format!("装飾 {}", di + 1));
            if ui.small_button("×").clicked() {
                remove_deco = Some(di);
            }
        });
        ui.horizontal(|ui| {
            ui.label("種類");
            for (label, kind) in [
                ("きらきら", DecoKind::Sparkle),
                ("花", DecoKind::Flower),
                ("泡", DecoKind::Bubble),
            ] {
                if ui.radio(layer.kind == kind, label).clicked() {
                    layer.kind = kind;
                    *changed = true;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("配置");
            for (label, pl) in [
                ("輪郭上", DecoPlacement::Outline),
                ("外側", DecoPlacement::Outside),
                ("内側", DecoPlacement::Inside),
                ("しっぽ", DecoPlacement::Tail),
            ] {
                if ui.radio(layer.placement == pl, label).clicked() {
                    layer.placement = pl;
                    *changed = true;
                }
            }
        });
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut layer.density, 0.5..=12.0)
                    .id_salt(("bubble_decoration_density", di))
                    .text("密度"),
            )
            .changed();
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut layer.size_ratio, 0.04..=0.6)
                    .id_salt(("bubble_decoration_size_ratio", di))
                    .text("大きさ"),
            )
            .changed();
        ui.horizontal(|ui| {
            ui.label("色");
            let mut c = to_c32(layer.color);
            if annotation_color_edit_button(ui, &mut c).changed() {
                layer.color = from_c32(c);
                *changed = true;
            }
        });

        // 縁取り (0px = なし) + 縁取り色。
        *changed |= ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut layer.outline_width, 0.0..=10.0)
                    .id_salt(("bubble_decoration_outline_width", di))
                    .text("縁取り太さ"),
            )
            .changed();
        if layer.outline_width > 0.0 {
            ui.horizontal(|ui| {
                ui.label("縁取り色");
                let mut c = to_c32(layer.outline_color);
                if annotation_color_edit_button(ui, &mut c).changed() {
                    layer.outline_color = from_c32(c);
                    *changed = true;
                }
            });
        }

        // 種別固有の形状コントロール。
        match layer.kind {
            DecoKind::Sparkle => {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(&mut layer.points, 3..=12)
                            .id_salt(("bubble_decoration_points", di))
                            .text("とがり数"),
                    )
                    .changed();
            }
            DecoKind::Flower => {
                *changed |= ui
                    .add(
                        crate::ui_helpers::PanelSlider::new(&mut layer.petals, 3..=10)
                            .id_salt(("bubble_decoration_petals", di))
                            .text("花びら数"),
                    )
                    .changed();
                ui.horizontal(|ui| {
                    ui.label("中央色");
                    let mut c = to_c32(layer.center_color);
                    if annotation_color_edit_button(ui, &mut c).changed() {
                        layer.center_color = from_c32(c);
                        *changed = true;
                    }
                });
            }
            DecoKind::Bubble => {
                *changed |= ui
                    .checkbox(&mut layer.gradient, "半透明グラデ (泡)")
                    .changed();
            }
        }

        ui.horizontal(|ui| {
            ui.label(format!("seed {}", layer.seed));
            if ui.button("再生成").clicked() {
                layer.seed = layer.seed.wrapping_add(1);
                *changed = true;
            }
        });
    }
    if let Some(di) = remove_deco {
        b.decorations.remove(di);
        *changed = true;
    }
}

/// スタンプの編集 (画像 = 大きさ / 不透明度 / 反転 / ステッカー風縁取り + ソース差し替え)。
/// `open_stamp_replace` は「別のスタンプに変更」が押されたときに立て、呼び出し側が
/// 絵文字ピッカーを差し替えモードで開く (ラボ `draw_stamp_properties` 相当)。
fn stamp_ui(
    ui: &mut egui::Ui,
    s: &mut StampObject,
    changed: &mut bool,
    open_stamp_replace: &mut bool,
) {
    ui.label(format!(
        "画像: {}",
        crate::comic_stamp::stamp_label(&s.source)
    ));
    if ui.button("別のスタンプに変更…").clicked() {
        *open_stamp_replace = true;
    }
    ui.separator();

    // 大きさ (長辺 px、アスペクト保持)。
    let aspect = if s.half_h > 1e-3 {
        s.half_w / s.half_h
    } else {
        1.0
    };
    let mut long = s.half_w.max(s.half_h) * 2.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = DETAIL_ROW_SLIDER_W;
        let size_label = ui.label("大きさ");
        if ui
            .add(
                crate::ui_helpers::PanelSlider::new(&mut long, 16.0..=1600.0)
                    .suffix("px")
                    .clamping(egui::SliderClamping::Edits),
            )
            .labelled_by(size_label.id)
            .changed()
        {
            let half_long = (long * 0.5).max(8.0);
            if aspect >= 1.0 {
                s.half_w = half_long;
                s.half_h = (half_long / aspect).max(8.0);
            } else {
                s.half_h = half_long;
                s.half_w = (half_long * aspect).max(8.0);
            }
            *changed = true;
        }
    });
    if ui
        .add(crate::ui_helpers::PanelSlider::new(&mut s.opacity, 0.0..=1.0).text("不透明"))
        .changed()
    {
        *changed = true;
    }
    ui.horizontal(|ui| {
        let mut fh = s.flip_h;
        if ui.checkbox(&mut fh, "左右反転").changed() {
            s.flip_h = fh;
            *changed = true;
        }
        let mut fv = s.flip_v;
        if ui.checkbox(&mut fv, "上下反転").changed() {
            s.flip_v = fv;
            *changed = true;
        }
    });
    // ステッカー風縁取り (シルエットを膨張させて背面に敷く)。
    let mut has_outline = s.outline.is_some();
    if ui
        .checkbox(&mut has_outline, "縁取り (ステッカー風)")
        .changed()
    {
        s.outline = if has_outline {
            Some(StrokeStyle {
                color: Rgba::WHITE,
                width_px: 6.0,
            })
        } else {
            None
        };
        *changed = true;
    }
    if let Some(o) = &mut s.outline {
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = DETAIL_ROW_SLIDER_W;
            ui.label("縁色");
            let mut col = to_c32(o.color);
            if annotation_color_edit_button(ui, &mut col).changed() {
                o.color = from_c32(col);
                *changed = true;
            }
            if ui
                .add(crate::ui_helpers::PanelSlider::new(&mut o.width_px, 0.0..=40.0).text("太さ"))
                .changed()
            {
                *changed = true;
            }
        });
    }
}

// ── 吹き出し形状の種別 (コンボ用) ────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShapeKind {
    Ellipse,
    Circle,
    RoundRect,
    Burst,
    Cloud,
    Polygon,
    Diamond,
    Heart,
    Arrow,
    Soft,
    MotionLines,
    SpeedLines,
    Concentration,
    Strokes,
    DoubleStroke,
    TextOnly,
}

impl ShapeKind {
    const ALL: [ShapeKind; 16] = [
        ShapeKind::Ellipse,
        ShapeKind::Circle,
        ShapeKind::RoundRect,
        ShapeKind::Burst,
        ShapeKind::Cloud,
        ShapeKind::Polygon,
        ShapeKind::Diamond,
        ShapeKind::Heart,
        ShapeKind::Arrow,
        ShapeKind::Soft,
        ShapeKind::MotionLines,
        ShapeKind::SpeedLines,
        ShapeKind::Concentration,
        ShapeKind::Strokes,
        ShapeKind::DoubleStroke,
        ShapeKind::TextOnly,
    ];

    fn label(self) -> &'static str {
        match self {
            ShapeKind::Ellipse => "楕円",
            ShapeKind::Circle => "円",
            ShapeKind::RoundRect => "角丸四角",
            ShapeKind::Burst => "爆発",
            ShapeKind::Cloud => "雲(思考)",
            ShapeKind::Polygon => "多角形",
            ShapeKind::Diamond => "ダイヤ",
            ShapeKind::Heart => "ハート",
            ShapeKind::Arrow => "矢印",
            ShapeKind::Soft => "やわらか",
            ShapeKind::MotionLines => "集中線",
            ShapeKind::SpeedLines => "流線",
            ShapeKind::Concentration => "意識",
            ShapeKind::Strokes => "線",
            ShapeKind::DoubleStroke => "二重線",
            ShapeKind::TextOnly => "なし",
        }
    }

    fn from_shape(s: &BubbleShape) -> ShapeKind {
        match s {
            BubbleShape::Ellipse { circle: true, .. } => ShapeKind::Circle,
            BubbleShape::Ellipse { circle: false, .. } => ShapeKind::Ellipse,
            BubbleShape::RoundRect { .. } => ShapeKind::RoundRect,
            BubbleShape::Burst { .. } => ShapeKind::Burst,
            BubbleShape::Cloud { .. } => ShapeKind::Cloud,
            BubbleShape::Polygon { .. } => ShapeKind::Polygon,
            BubbleShape::Diamond { .. } => ShapeKind::Diamond,
            BubbleShape::Heart { .. } => ShapeKind::Heart,
            BubbleShape::Arrow { .. } => ShapeKind::Arrow,
            BubbleShape::Soft { .. } => ShapeKind::Soft,
            BubbleShape::MotionLines { .. } => ShapeKind::MotionLines,
            BubbleShape::SpeedLines { .. } => ShapeKind::SpeedLines,
            BubbleShape::Concentration { .. } => ShapeKind::Concentration,
            BubbleShape::Strokes { .. } => ShapeKind::Strokes,
            BubbleShape::DoubleStroke { .. } => ShapeKind::DoubleStroke,
            BubbleShape::TextOnly { .. } => ShapeKind::TextOnly,
        }
    }

    /// half 範囲 `(hw, hh)` を保ったまま当該形状を構築する (パラメータは既定値)。
    fn to_shape(self, hw: f32, hh: f32) -> BubbleShape {
        match self {
            ShapeKind::Ellipse => BubbleShape::Ellipse {
                rx: hw,
                ry: hh,
                circle: false,
            },
            ShapeKind::Circle => BubbleShape::Ellipse {
                rx: hw,
                ry: hw,
                circle: true,
            },
            ShapeKind::RoundRect => BubbleShape::RoundRect {
                half_w: hw,
                half_h: hh,
                corner_px: 28.0,
            },
            ShapeKind::Burst => BubbleShape::Burst {
                rx: hw,
                ry: hh,
                spikes: 16,
                jag: 0.55,
                shape_seed: 0,
            },
            ShapeKind::Cloud => BubbleShape::Cloud {
                rx: hw,
                ry: hh,
                lobes: 12,
                amp: 0.28,
                shape_seed: 0,
            },
            ShapeKind::Polygon => BubbleShape::Polygon {
                rx: hw,
                ry: hh,
                sides: 6,
            },
            ShapeKind::Diamond => BubbleShape::Diamond {
                half_w: hw,
                half_h: hh,
            },
            ShapeKind::Heart => BubbleShape::Heart { rx: hw, ry: hh },
            ShapeKind::Arrow => BubbleShape::Arrow {
                half_w: hw,
                half_h: hh,
                dir_rad: -std::f32::consts::FRAC_PI_2,
                head_len_px: None,
                shaft_half_px: None,
            },
            ShapeKind::Soft => BubbleShape::Soft {
                half_w: hw,
                half_h: hh,
                corner_px: 28.0,
                shape_seed: 0,
            },
            ShapeKind::MotionLines => BubbleShape::MotionLines {
                rx: hw,
                ry: hh,
                count: 64,
                shape_seed: 0,
            },
            ShapeKind::SpeedLines => BubbleShape::SpeedLines {
                half_w: hw,
                half_h: hh,
                dir_rad: 0.0,
                count: 64,
                shape_seed: 0,
            },
            ShapeKind::Concentration => BubbleShape::Concentration {
                rx: hw,
                ry: hh,
                shape_seed: 0,
            },
            ShapeKind::Strokes => BubbleShape::Strokes {
                half_w: hw,
                half_h: hh,
                corner_px: 28.0,
                shape_seed: 0,
            },
            ShapeKind::DoubleStroke => BubbleShape::DoubleStroke {
                half_w: hw,
                half_h: hh,
                corner_px: 28.0,
                gap_px: 8.0,
            },
            ShapeKind::TextOnly => BubbleShape::TextOnly {
                half_w: hw,
                half_h: hh,
            },
        }
    }
}

/// 形状の half 範囲 (comic-core 内部の `shape_half_extents` と同値)。
fn shape_half(shape: &BubbleShape) -> (f32, f32) {
    match *shape {
        BubbleShape::Ellipse { rx, ry, .. } => (rx, ry),
        BubbleShape::RoundRect { half_w, half_h, .. } => (half_w, half_h),
        BubbleShape::Burst { rx, ry, .. } => (rx, ry),
        BubbleShape::Cloud { rx, ry, .. } => (rx, ry),
        BubbleShape::Polygon { rx, ry, .. } => (rx, ry),
        BubbleShape::Diamond { half_w, half_h } => (half_w, half_h),
        BubbleShape::Heart { rx, ry } => (rx, ry),
        BubbleShape::Arrow { half_w, half_h, .. } => (half_w, half_h),
        BubbleShape::Soft { half_w, half_h, .. } => (half_w, half_h),
        BubbleShape::MotionLines { rx, ry, .. } => (rx, ry),
        BubbleShape::SpeedLines { half_w, half_h, .. } => (half_w, half_h),
        BubbleShape::TextOnly { half_w, half_h } => (half_w, half_h),
        BubbleShape::Concentration { rx, ry, .. } => (rx, ry),
        BubbleShape::Strokes { half_w, half_h, .. } => (half_w, half_h),
        BubbleShape::DoubleStroke { half_w, half_h, .. } => (half_w, half_h),
    }
}

#[cfg(test)]
mod panel_slider_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rotation_db::Rotation;

    #[test]
    fn text_undo_modeless_vst3_annotation_text_and_numeric_fields_keep_history_keys() {
        let _input = crate::key_input::lock_test_input();
        for numeric in [false, true] {
            for native in [false, true] {
                if native && !cfg!(windows) {
                    continue;
                }
                let ctx = egui::Context::default();
                let mut app = crate::app::setup_app_for_test();
                app.items = vec![crate::grid_item::GridItem::Image(
                    app.tmp.path().join("annotation.png"),
                )];
                app.fullscreen_idx = Some(0);
                app.text_mode = true;
                app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
                app.show_vst3_manager = true;
                let page = app.page_path_key(0).unwrap();
                let objects = vec![comic_core::AnnotationObject::new_text(
                    1,
                    (8.0, 8.0),
                    Default::default(),
                )];
                app.comic_undo_key = Some(page.clone());
                app.comic_undo_baseline = Vec::new();
                app.comic_docs.insert(page.clone(), objects.clone());
                let mut text = TextBlock {
                    text: "annotation body".into(),
                    ..Default::default()
                };
                let mut value = 0.5;
                let field_id = std::cell::Cell::new(egui::Id::NULL);
                let mut focus_request = true;
                let mut draw = |root: &mut egui::Ui| {
                    egui::CentralPanel::default().show(root, |ui| {
                        // Use the real annotation body renderer and a numeric
                        // control, neither requiring a helper TextInput claim.
                        let id = if numeric {
                            ui.add(egui::DragValue::new(&mut value)).id
                        } else {
                            text_body_ui(ui, &mut text, &mut false, 1);
                            egui::Id::unique(("comic_text_edit", 1_u64))
                        };
                        field_id.set(id);
                        if focus_request {
                            ui.ctx().memory_mut(|m| m.request_focus(id));
                            focus_request = false;
                        }
                    });
                };
                // A focused DragValue renders its internal TextEdit next pass.
                for _ in 0..2 {
                    ctx.run_ui(Default::default(), &mut draw)
                        .drop_without_applying_deltas();
                }
                for (key, modifiers) in [
                    (egui::Key::Z, egui::Modifiers::CTRL),
                    (egui::Key::Y, egui::Modifiers::CTRL),
                    (egui::Key::Z, egui::Modifiers::CTRL | egui::Modifiers::SHIFT),
                ] {
                    ctx.run_ui(
                        egui::RawInput {
                            focused: true,
                            events: vec![
                                egui::Event::ModifiersChanged(modifiers),
                                egui::Event::Key {
                                    key,
                                    physical_key: Some(key),
                                    pressed: true,
                                    repeat: false,
                                    modifiers,
                                },
                            ],
                            ..Default::default()
                        },
                        |root| {
                            let ctx = &root.ctx().clone();
                            #[cfg(windows)]
                            if native {
                                crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
                                    operation_id: crate::key_input::KeyOperationId::unassigned(),
                                    source_hwnd: 1,
                                    source_viewport: ctx.viewport_id(),
                                    virtual_key: if key == egui::Key::Z { 0x5A } else { 0x59 },
                                    scan_code: 0,
                                    extended: false,
                                    pressed: true,
                                    repeat: false,
                                    ctrl: true,
                                    shift: modifiers.shift,
                                    alt: false,
                                }]);
                            }
                            assert_eq!(ctx.memory(|m| m.focused()), Some(field_id.get()));
                            assert!(ctx.text_edit_focused());
                            assert_eq!(
                                app.keyboard_owner_for_pass(ctx),
                                crate::keyboard_input::KeyboardOwner::Modal
                            );
                            assert!(!app.any_modal_dialog_open_for_fullscreen_keys());
                            // Production order: dispatch before drawing the field.
                            app.handle_fs_key_input(ctx, 0, false);
                            assert!(
                                ctx.input(|i| i.key_pressed(key)),
                                "numeric={numeric}, native={native}"
                            );
                            #[cfg(windows)]
                            if native {
                                assert!(crate::key_input::pressed_key_down(
                                    ctx.viewport_id(),
                                    |_| true
                                ));
                            }
                            assert_eq!(app.comic_docs[&page], objects);
                            assert!(app.comic_undo_stack.is_empty());
                            assert!(app.comic_redo_stack.is_empty());
                            assert!(app.comic_undo_baseline.is_empty());
                            assert_eq!(app.meta_undo.undo_len(), 0);
                            assert_eq!(ctx.memory(|m| m.focused()), Some(field_id.get()));
                            draw(root);
                        },
                    )
                    .drop_without_applying_deltas();
                    #[cfg(windows)]
                    crate::key_input::clear_test_frame();
                }
            }
        }
    }

    fn assert_annotation_accessibility_controls(
        mut draw: impl FnMut(&mut egui::Ui),
        expected: &[(&str, egui::accesskit::Role, f64)],
    ) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 2000.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |ui| draw(ui)));
            },
        ));
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        for &(name, role, value) in expected {
            let matches: Vec<_> = nodes
                .iter()
                .filter(|(_, node)| node.label() == Some(name) && node.role() == role)
                .collect();
            assert_eq!(matches.len(), 1, "ambiguous or missing control: {name}");
            assert_eq!(matches[0].1.numeric_value(), Some(value), "{name}");
        }
    }

    #[test]
    fn annotation_coordinate_accessibility_names_distinguish_axes_and_sides() {
        use egui::accesskit::Role::SpinButton;

        let mut bubble = BubbleObject {
            tail: Some(default_bubble_tail((21.0, 34.0))),
            ..Default::default()
        };
        let tip = bubble.tail.as_ref().unwrap().tip;
        assert_annotation_accessibility_controls(
            |ui| bubble_tail_ui(ui, &mut bubble, &mut false),
            &[
                ("先端 X", SpinButton, tip.0 as f64),
                ("先端 Y", SpinButton, tip.1 as f64),
            ],
        );

        let mut window = MessageWindowObject::default();
        window.padding.left = 11.0;
        window.padding.top = 22.0;
        window.padding.right = 33.0;
        window.padding.bottom = 44.0;
        window.shadow = Some(ShadowStyle {
            offset: (7.0, 8.0),
            ..Default::default()
        });
        assert_annotation_accessibility_controls(
            |ui| window_body_ui(ui, &mut window, &mut false),
            &[
                ("影 X", SpinButton, 7.0),
                ("影 Y", SpinButton, 8.0),
                ("余白 左", SpinButton, 11.0),
                ("余白 上", SpinButton, 22.0),
                ("余白 右", SpinButton, 33.0),
                ("余白 下", SpinButton, 44.0),
            ],
        );

        window.name_plate.mode = NamePlateMode::Boxed;
        window.name_plate.offset = (15.0, -25.0);
        window.name_plate.padding_px = 12.0;
        window.portrait.side = PortraitSide::Left;
        window.portrait.margin_px = 18.0;
        assert_annotation_accessibility_controls(
            |ui| window_parts_ui(ui, &mut window, &mut false),
            &[
                ("位置 X", SpinButton, 15.0),
                ("位置 Y", SpinButton, -25.0),
                ("名前プレート 余白", egui::accesskit::Role::Slider, 12.0),
                ("立ち絵枠 余白", egui::accesskit::Role::Slider, 18.0),
            ],
        );
    }

    #[test]
    fn annotation_effect_accessibility_names_distinguish_shadow_glow_and_echo() {
        use egui::accesskit::Role::{Slider, SpinButton};

        let mut text = TextBlock {
            shadow: Some(TextShadowStyle {
                offset: (1.0, 2.0),
                spread_px: 3.0,
                ..Default::default()
            }),
            glow: Some(TextGlowStyle {
                spread_px: 4.0,
                ..Default::default()
            }),
            echo: Some(TextEchoStyle {
                offset: (5.0, 6.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_annotation_accessibility_controls(
            |ui| text_effects_ui(ui, &mut text, &mut false),
            &[
                ("影 X", SpinButton, 1.0),
                ("影 Y", SpinButton, 2.0),
                ("Echo X", SpinButton, 5.0),
                ("Echo Y", SpinButton, 6.0),
                ("影 広がり", Slider, 3.0),
                ("発光 広がり", Slider, 4.0),
            ],
        );
    }

    #[test]
    fn comic_noop_history_selection_and_presets_preserve_append_revision() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("comic-noop.png");
        app.items = vec![crate::grid_item::GridItem::Image(path)];
        app.fullscreen_idx = Some(0);
        let key = app.page_path_key(0).unwrap();
        app.comic_undo_key = Some(key.clone());
        app.comic_docs.insert(key, Vec::new());
        let revision = app.book_append_undo_revision;
        app.do_comic_undo();
        app.do_comic_redo();
        app.text_selected_ids = vec![999];
        app.delete_selected_text_object();
        assert!(!app.delete_user_preset(&mut [], "user:missing"));
        assert_eq!(app.book_append_undo_revision, revision);
    }

    #[test]
    fn accepted_comic_delete_retires_append_before_document_save() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("comic-delete.png");
        app.items = vec![crate::grid_item::GridItem::Image(path)];
        app.fullscreen_idx = Some(0);
        let key = app.page_path_key(0).unwrap();
        app.comic_docs.insert(
            key.clone(),
            vec![AnnotationObject::new_text(
                7,
                (10.0, 10.0),
                TextBlock::default(),
            )],
        );
        app.text_selected_ids = vec![7];
        let revision = app.book_append_undo_revision;
        app.delete_selected_text_object();
        assert!(app.book_append_undo_revision > revision);
        assert!(app.comic_docs[&key].is_empty());
    }

    #[test]
    fn calculated_font_card_rows_match_allocation_and_reach_end() {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
        for height in [220.0, 110.0] {
            let ctx = egui::Context::default();
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, height));
            let draw = |events| {
                let mut measured = None;
                let _ = ctx
                    .run_pass(
                        egui::RawInput {
                            screen_rect: Some(viewport),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            ctx.root_ui(|root_ui| {
                                egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                    root_ui,
                                    |ui| {
                                        let output = show_font_card_rows(ui, 3, |ui, rows| {
                                            for _ in rows {
                                                ui.horizontal(|ui| {
                                                    for _ in 0..2 {
                                                        allocate_font_card(ui);
                                                    }
                                                });
                                            }
                                        });
                                        measured = Some(ScrollLayout::from_output(&output));
                                    },
                                )
                            });
                        },
                    )
                    .drop_without_applying_deltas();
                measured.unwrap()
            };
            let mut before = draw(vec![]);
            for _ in 0..3 {
                before = draw(vec![]);
            }
            assert_eq!(
                before.content.y,
                3.0 * FONT_CARD_H + 2.0 * ctx.global_style().spacing.item_spacing.y
            );
            before.assert_height(
                if height > 200.0 {
                    HeightExpectation::Fits
                } else {
                    HeightExpectation::Scrolls
                },
                viewport,
                ctx.pixels_per_point(),
            );
            if height < 200.0 {
                let mut after = before;
                for frame in 0..40 {
                    after = draw(if frame == 0 {
                        vec![
                            egui::Event::PointerMoved(before.inner.center()),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, -4000.0),
                                modifiers: egui::Modifiers::NONE,
                                phase: egui::TouchPhase::Move,
                                source: egui::MouseWheelSource::Unknown,
                            },
                        ]
                    } else {
                        vec![]
                    });
                }
                after.assert_scrolled_to_end(before, ctx.pixels_per_point());
            }
        }
    }

    #[test]
    fn annotation_color_pickers_do_not_use_egui_additive_default() {
        let source = include_str!("ui_text.rs");
        let raw_ui_call = ["ui.", "color_edit_button_srgba("].concat();
        let explicit_picker_call = ["egui::color_picker::", "color_edit_button_srgba("].concat();

        assert!(
            !source.contains(&raw_ui_call),
            "annotation color pickers must use annotation_color_edit_button so egui cannot expose additive alpha"
        );
        assert_eq!(
            source.matches(&explicit_picker_call).count(),
            1,
            "the annotation color picker policy must remain centralized in one helper"
        );
        assert!(source.contains("egui::color_picker::Alpha::OnlyBlend"));
    }

    fn primary_press_input(pos: egui::Pos2) -> egui::RawInput {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            ..Default::default()
        };
        input.events.push(egui::Event::PointerMoved(pos));
        input.events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        input
    }

    #[test]
    fn floating_layer_outside_panel_blocks_text_canvas_click() {
        use std::cell::Cell;

        let pos = egui::pos2(450.0, 150.0);
        let panel_rect = egui::Rect::from_min_size(
            egui::pos2(PANEL_MARGIN_X, PANEL_MARGIN_Y),
            egui::vec2(PANEL_W + 16.0, 300.0),
        );
        assert!(!panel_rect.contains(pos));
        let blocked = Cell::new(false);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let mut priming_input = primary_press_input(pos);
            priming_input.events.truncate(1);
            let _ = ctx
                .run_pass(priming_input, |ctx| {
                    egui::Area::new(egui::Id::unique(0xC010_57u64))
                        .fixed_pos(egui::pos2(400.0, 100.0))
                        .order(egui::Order::Foreground)
                        .show(ctx, |ui| ui.set_min_size(egui::vec2(100.0, 100.0)));
                })
                .drop_without_applying_deltas();
        }
        let _ = ctx
            .run_pass(primary_press_input(pos), |ctx| {
                assert!(ctx.input(|input| input.pointer.primary_pressed()));
                blocked.set(text_floating_ui_blocks_canvas_input(
                    ctx,
                    ctx.input(|input| input.pointer.interact_pos()),
                ));
                egui::Area::new(egui::Id::unique(0xC010_57u64))
                    .fixed_pos(egui::pos2(400.0, 100.0))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| ui.set_min_size(egui::vec2(100.0, 100.0)));
            })
            .drop_without_applying_deltas();
        assert!(blocked.get());

        let unblocked = Cell::new(true);
        let ctx = egui::Context::default();
        let _ = ctx
            .run_pass(primary_press_input(pos), |ctx| {
                unblocked.set(text_floating_ui_blocks_canvas_input(
                    ctx,
                    ctx.input(|input| input.pointer.interact_pos()),
                ));
            })
            .drop_without_applying_deltas();
        assert!(!unblocked.get());
    }

    fn badge_object(id: u64, text: &str, tagged: bool) -> AnnotationObject {
        let mut bubble = build_annotation_bubble(
            AnnotationPreset::StepBadge,
            ANNOTATION_DEFAULT_COLOR,
            4.0,
            (1000.0, 500.0),
            1,
            "test",
        );
        bubble.text.text = text.to_string();
        if !tagged {
            bubble.shape_preset_link = None;
        }
        AnnotationObject::new_bubble(id, (100.0, 100.0), bubble)
    }

    fn bubble_object_with_text(id: u64, text: &str) -> AnnotationObject {
        let mut bubble = BubbleObject::default();
        bubble.text.text = text.to_string();
        AnnotationObject::new_bubble(id, (100.0, 100.0), bubble)
    }

    fn stamp_object(id: u64, pivot: (f32, f32), half_w: f32, half_h: f32) -> AnnotationObject {
        AnnotationObject::new_stamp(
            id,
            pivot,
            StampObject {
                half_w,
                half_h,
                ..StampObject::default()
            },
        )
    }

    #[test]
    fn align_selection_uses_body_bounds_and_only_moves_requested_axis() {
        let mut objects = vec![
            stamp_object(1, (20.0, 30.0), 10.0, 8.0),
            stamp_object(2, (70.0, 80.0), 20.0, 12.0),
        ];
        assert!(align_text_objects(
            &mut objects,
            &[1, 2],
            None,
            (200.0, 200.0),
            TextAlignReference::Selection,
            TextAlignOp::Left,
        ));
        assert_eq!(objects[0].pivot, (20.0, 30.0));
        assert_eq!(objects[1].pivot, (30.0, 80.0));
    }

    #[test]
    fn align_to_image_right_uses_canvas_edge() {
        let mut objects = vec![
            stamp_object(1, (20.0, 30.0), 10.0, 8.0),
            stamp_object(2, (70.0, 80.0), 20.0, 12.0),
        ];
        assert!(align_text_objects(
            &mut objects,
            &[1, 2],
            None,
            (200.0, 160.0),
            TextAlignReference::Image,
            TextAlignOp::Right,
        ));
        assert_eq!(objects[0].pivot.0, 190.0);
        assert_eq!(objects[1].pivot.0, 180.0);
    }

    #[test]
    fn distribute_centers_keeps_endpoints_fixed() {
        let mut objects = vec![
            stamp_object(1, (10.0, 20.0), 10.0, 5.0),
            stamp_object(2, (35.0, 20.0), 5.0, 5.0),
            stamp_object(3, (110.0, 20.0), 20.0, 5.0),
        ];
        assert!(distribute_text_objects(
            &mut objects,
            &[1, 2, 3],
            None,
            TextDistributeAxis::Horizontal,
            TextDistributeMode::Centers,
        ));
        assert_eq!(objects[0].pivot.0, 10.0);
        assert_eq!(objects[1].pivot.0, 60.0);
        assert_eq!(objects[2].pivot.0, 110.0);
    }

    #[test]
    fn distribute_gaps_accounts_for_different_object_sizes() {
        let mut objects = vec![
            stamp_object(1, (10.0, 20.0), 10.0, 5.0),
            stamp_object(2, (40.0, 20.0), 5.0, 5.0),
            stamp_object(3, (100.0, 20.0), 20.0, 5.0),
        ];
        assert!(distribute_text_objects(
            &mut objects,
            &[1, 2, 3],
            None,
            TextDistributeAxis::Horizontal,
            TextDistributeMode::Gaps,
        ));
        assert_eq!(objects[0].pivot.0, 10.0);
        assert_eq!(objects[1].pivot.0, 50.0);
        assert_eq!(objects[2].pivot.0, 100.0);
    }

    #[test]
    fn distribute_rejects_missing_or_duplicate_selection_ids() {
        let original = vec![
            stamp_object(1, (10.0, 20.0), 10.0, 5.0),
            stamp_object(2, (40.0, 20.0), 5.0, 5.0),
        ];
        for selected_ids in [[99, 98, 97], [1, 1, 1], [1, 2, 99]] {
            let mut objects = original.clone();
            assert!(!distribute_text_objects(
                &mut objects,
                &selected_ids,
                None,
                TextDistributeAxis::Horizontal,
                TextDistributeMode::Centers,
            ));
            assert_eq!(objects, original);
        }
    }

    #[test]
    fn group_move_snaps_selected_edge_to_neighbor() {
        let mut objects = vec![
            stamp_object(1, (10.0, 20.0), 5.0, 5.0),
            stamp_object(2, (50.0, 20.0), 5.0, 5.0),
        ];
        let (changed, guides) =
            move_text_selection_with_guides(&mut objects, &[1], 29.0, 0.0, None, 2.0);
        assert!(changed);
        assert_eq!(objects[0].pivot.0, 40.0);
        assert_eq!(guides.vertical, Some(45.0));
    }

    #[test]
    fn slow_group_drag_releases_snap_after_raw_delta_exceeds_threshold() {
        let mut objects = vec![
            stamp_object(1, (53.0, 20.0), 20.0, 5.0),
            stamp_object(2, (100.0, 20.0), 20.0, 5.0),
        ];

        let start_x = objects[0].pivot.0;
        for raw_x in 1..=14 {
            let applied_x = objects[0].pivot.0 - start_x;
            let _ = move_text_selection_to_raw_delta_with_guides(
                &mut objects,
                &[1],
                (raw_x as f32, 0.0),
                (applied_x, 0.0),
                None,
                6.0,
                true,
            );
        }

        assert_eq!(objects[0].pivot.0, 67.0);
    }

    fn assert_no_smart_guides(guides: TextSmartGuides) {
        assert!(guides.vertical.is_none());
        assert!(guides.horizontal.is_none());
        assert!(guides.equal_horizontal.is_none());
        assert!(guides.equal_vertical.is_none());
    }

    #[test]
    fn group_move_snap_setting_off_has_no_correction_or_guides() {
        let mut objects = vec![
            stamp_object(1, (53.0, 20.0), 20.0, 5.0),
            stamp_object(2, (100.0, 20.0), 20.0, 5.0),
        ];
        let (changed, guides) = move_text_selection_to_raw_delta_with_guides(
            &mut objects,
            &[1],
            (1.0, 0.0),
            (0.0, 0.0),
            None,
            6.0,
            text_drag_snapping_enabled(false, false),
        );
        assert!(changed);
        assert_eq!(objects[0].pivot.0, 54.0);
        assert_no_smart_guides(guides);
    }

    #[test]
    fn group_move_alt_override_has_no_correction_or_guides() {
        let mut objects = vec![
            stamp_object(1, (53.0, 20.0), 20.0, 5.0),
            stamp_object(2, (100.0, 20.0), 20.0, 5.0),
        ];
        let (changed, guides) = move_text_selection_to_raw_delta_with_guides(
            &mut objects,
            &[1],
            (1.0, 0.0),
            (0.0, 0.0),
            None,
            6.0,
            text_drag_snapping_enabled(true, true),
        );
        assert!(changed);
        assert_eq!(objects[0].pivot.0, 54.0);
        assert_no_smart_guides(guides);
    }

    #[test]
    fn group_move_releases_message_window_position_preset() {
        let window = MessageWindowObject {
            position: WindowPosition::Top,
            half_w: 20.0,
            half_h: 10.0,
            ..MessageWindowObject::default()
        };
        let mut objects = vec![AnnotationObject::new_message_window(
            1,
            (50.0, 20.0),
            window,
        )];
        let (changed, _) = move_text_selection_with_guides(&mut objects, &[1], 5.0, 7.0, None, 0.0);
        assert!(changed);
        assert_eq!(objects[0].pivot, (55.0, 27.0));
        let AnnotationKind::MessageWindow(window) = &objects[0].kind else {
            panic!("not a message window");
        };
        assert_eq!(window.position, WindowPosition::Free);
    }

    #[test]
    fn marquee_polygon_accepts_points_on_boundary() {
        let polygon = vec![(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)];
        assert!(point_in_or_on_polygon((0.0, 5.0), &polygon));
        assert!(point_in_or_on_polygon((10.0, 5.0), &polygon));
        assert!(!point_in_or_on_polygon((21.0, 5.0), &polygon));
    }

    #[test]
    fn normalize_selection_prunes_missing_ids_and_preserves_order() {
        let objects = vec![
            stamp_object(1, (0.0, 0.0), 5.0, 5.0),
            stamp_object(3, (0.0, 0.0), 5.0, 5.0),
        ];
        let mut selected_ids = vec![3, 2, 3, 1];
        let mut primary = Some(3);
        normalize_text_selection(&objects, &mut selected_ids, &mut primary);
        assert_eq!(selected_ids, vec![3, 1]);
        assert_eq!(primary, Some(3));
    }

    #[test]
    fn new_bubble_presets_enable_visual_vertical_centering() {
        for &preset in BubblePreset::ALL {
            let bubble = preset.build_bubble((500.0, 250.0), "test");
            assert!(
                bubble.text.v_center_ink,
                "{} should opt in to ink centering",
                preset.label()
            );
        }
    }

    #[test]
    fn annotation_frame_presets_enable_visual_vertical_centering() {
        for preset in [
            AnnotationPreset::Rect,
            AnnotationPreset::RoundRect,
            AnnotationPreset::Ellipse,
        ] {
            let frame = build_annotation_bubble(
                preset,
                ANNOTATION_DEFAULT_COLOR,
                4.0,
                (1000.0, 500.0),
                1,
                "test",
            );
            assert!(frame.text.v_center_ink, "{}", preset.label());
        }
    }

    #[test]
    fn text_style_divergence_ignores_visual_vertical_centering() {
        let legacy = TextBlock::default();
        let mut ink_centered = legacy.clone();
        ink_centered.v_center_ink = true;

        assert!(!text_style_diverged(&legacy, &ink_centered));
    }

    #[test]
    fn step_badge_number_uses_max_valid_integer_plus_one() {
        let objects = vec![
            badge_object(1, "2", true),
            badge_object(2, "A", true),
            badge_object(3, "7", true),
            badge_object(4, "99", false),
        ];
        assert_eq!(next_step_badge_number(&objects), 8);
    }

    #[test]
    fn step_badge_number_starts_at_one_when_no_valid_badges_exist() {
        assert_eq!(next_step_badge_number(&[]), 1);
        assert_eq!(next_step_badge_number(&[badge_object(1, "A", true)]), 1);
    }

    #[test]
    fn empty_bubble_selection_defaults_to_body_tab() {
        let objects = vec![bubble_object_with_text(1, " \n")];
        assert_eq!(
            text_prop_tab_after_selection_change(None, Some(1), TextPropTab::Serifu, &objects,),
            TextPropTab::Body
        );
    }

    #[test]
    fn nonempty_bubble_selection_defaults_to_serifu_tab() {
        let objects = vec![bubble_object_with_text(1, "本文")];
        assert_eq!(
            text_prop_tab_after_selection_change(None, Some(1), TextPropTab::Body, &objects),
            TextPropTab::Serifu
        );
    }

    #[test]
    fn unchanged_selection_preserves_user_selected_tab() {
        let objects = vec![bubble_object_with_text(1, "")];
        assert_eq!(
            text_prop_tab_after_selection_change(Some(1), Some(1), TextPropTab::Serifu, &objects,),
            TextPropTab::Serifu
        );
    }

    #[test]
    fn annotation_stroke_width_tracks_image_long_edge() {
        assert_eq!(AnnotationStrokePreset::Standard.width_px(800.0), 3.0);
        assert!((AnnotationStrokePreset::Standard.width_px(1920.0) - 4.8).abs() < 1e-5);
        assert_eq!(AnnotationStrokePreset::Standard.width_px(10_000.0), 12.0);
        assert!((AnnotationStrokePreset::Thin.width_px(1920.0) - 4.8 * 0.6).abs() < 1e-5);
        assert!((AnnotationStrokePreset::Thick.width_px(1920.0) - 4.8 * 1.8).abs() < 1e-5);
        assert!((AnnotationStrokePreset::ExtraThick.width_px(1920.0) - 4.8 * 3.0).abs() < 1e-5);
    }

    #[test]
    fn arrow_resize_scales_explicit_head_and_shaft_dimensions() {
        let mut bubble = BubbleObject {
            shape: BubbleShape::Arrow {
                half_w: 100.0,
                half_h: 20.0,
                dir_rad: 0.25,
                head_len_px: Some(30.0),
                shaft_half_px: Some(4.0),
            },
            ..BubbleObject::default()
        };

        set_bubble_half_extents(&mut bubble, 150.0, 10.0);

        assert_eq!(
            bubble.shape,
            BubbleShape::Arrow {
                half_w: 150.0,
                half_h: 10.0,
                dir_rad: 0.25,
                head_len_px: Some(45.0),
                shaft_half_px: Some(2.0),
            }
        );
    }

    #[test]
    fn arrow_resize_preserves_none_dimensions_and_other_shape_behavior() {
        let mut arrow = BubbleObject {
            shape: BubbleShape::Arrow {
                half_w: 80.0,
                half_h: 12.0,
                dir_rad: -0.5,
                head_len_px: None,
                shaft_half_px: None,
            },
            ..BubbleObject::default()
        };
        set_bubble_half_extents(&mut arrow, 40.0, 24.0);
        assert_eq!(
            arrow.shape,
            BubbleShape::Arrow {
                half_w: 40.0,
                half_h: 24.0,
                dir_rad: -0.5,
                head_len_px: None,
                shaft_half_px: None,
            }
        );

        let mut round_rect = BubbleObject {
            shape: BubbleShape::RoundRect {
                half_w: 80.0,
                half_h: 40.0,
                corner_px: 9.0,
            },
            ..BubbleObject::default()
        };
        set_bubble_half_extents(&mut round_rect, 55.0, 33.0);
        assert_eq!(
            round_rect.shape,
            BubbleShape::RoundRect {
                half_w: 55.0,
                half_h: 33.0,
                corner_px: 9.0,
            }
        );
    }

    #[test]
    fn arrow_resize_uses_unit_scale_for_non_positive_old_extents() {
        let mut bubble = BubbleObject {
            shape: BubbleShape::Arrow {
                half_w: 0.0,
                half_h: -1.0,
                dir_rad: 0.0,
                head_len_px: Some(12.0),
                shaft_half_px: Some(3.0),
            },
            ..BubbleObject::default()
        };

        set_bubble_half_extents(&mut bubble, 40.0, 20.0);

        assert_eq!(
            bubble.shape,
            BubbleShape::Arrow {
                half_w: 40.0,
                half_h: 20.0,
                dir_rad: 0.0,
                head_len_px: Some(12.0),
                shaft_half_px: Some(3.0),
            }
        );
    }

    #[test]
    fn shape_kind_ellipse_circle_mapping_uses_only_explicit_flag() {
        let equal_ellipse = BubbleShape::Ellipse {
            rx: 40.0,
            ry: 40.0,
            circle: false,
        };
        let flagged_circle = BubbleShape::Ellipse {
            rx: 40.0,
            ry: 20.0,
            circle: true,
        };

        assert_eq!(ShapeKind::from_shape(&equal_ellipse), ShapeKind::Ellipse);
        assert_eq!(ShapeKind::from_shape(&flagged_circle), ShapeKind::Circle);
        assert_eq!(
            ShapeKind::Circle.to_shape(40.0, 20.0),
            BubbleShape::Ellipse {
                rx: 40.0,
                ry: 40.0,
                circle: true,
            }
        );
        assert_eq!(
            ShapeKind::Ellipse.to_shape(40.0, 20.0),
            BubbleShape::Ellipse {
                rx: 40.0,
                ry: 20.0,
                circle: false,
            }
        );
    }

    #[test]
    fn annotation_presets_build_stage_one_models() {
        let round = build_annotation_bubble(
            AnnotationPreset::RoundRect,
            ANNOTATION_DEFAULT_COLOR,
            5.0,
            (1000.0, 500.0),
            1,
            "test",
        );
        assert_eq!(round.fill, None);
        assert_eq!(round.outline.color, ANNOTATION_DEFAULT_COLOR);
        assert_eq!(round.outline.width_px, 5.0);
        assert_eq!(
            round.shape_preset_link.as_deref(),
            Some("miv:annot-rect-round")
        );
        assert!(!round.auto_size);
        assert!(round.text.text.is_empty());
        assert_eq!(
            round.shape,
            BubbleShape::RoundRect {
                half_w: 120.0,
                half_h: 35.0,
                corner_px: 10.0,
            }
        );

        let badge = build_annotation_bubble(
            AnnotationPreset::StepBadge,
            ANNOTATION_DEFAULT_COLOR,
            5.0,
            (1000.0, 500.0),
            12,
            "test",
        );
        assert_eq!(
            badge.shape,
            BubbleShape::Ellipse {
                rx: 20.0,
                ry: 20.0,
                circle: true,
            }
        );
        assert_eq!(badge.fill, Some(ANNOTATION_DEFAULT_COLOR));
        assert_eq!(badge.fill_opacity, 1.0);
        assert_eq!(badge.outline.color, Rgba::WHITE);
        assert_eq!(badge.text.text, "12");
        assert_eq!(badge.text.size_px, 24.0);
        assert_eq!(badge.text.color, Rgba::WHITE);
        assert_eq!(badge.text.align, TextAlign::Center);
        assert!(badge.text.v_center_ink);
        assert!(badge.text.bold);
        assert_eq!(badge.shape_preset_link.as_deref(), Some("miv:step-badge"));
    }

    #[test]
    fn annotation_arrow_preset_builds_expected_model() {
        let color = Rgba::new(255, 149, 0, 255);
        let arrow = build_annotation_bubble(
            AnnotationPreset::Arrow,
            color,
            5.0,
            (1000.0, 500.0),
            1,
            "test",
        );
        assert_eq!(
            AnnotationPreset::ALL,
            [
                AnnotationPreset::Rect,
                AnnotationPreset::RoundRect,
                AnnotationPreset::Ellipse,
                AnnotationPreset::Arrow,
                AnnotationPreset::Marker,
                AnnotationPreset::Underline,
                AnnotationPreset::StepBadge,
            ]
        );
        assert_eq!(
            arrow.shape,
            BubbleShape::Arrow {
                half_w: 90.0,
                half_h: 15.0,
                dir_rad: 0.0,
                head_len_px: Some(30.0),
                shaft_half_px: Some(2.5),
            }
        );
        assert_eq!(arrow.fill, Some(color));
        assert_eq!(arrow.fill_opacity, 1.0);
        assert_eq!(arrow.outline.width_px, 0.0);
        assert!(arrow.text.text.is_empty());
        assert!(!arrow.auto_size);
        assert_eq!(arrow.shape_preset_link.as_deref(), Some("miv:annot-arrow"));
    }

    #[test]
    fn annotation_marker_presets_build_multiply_models() {
        let marker = build_annotation_bubble(
            AnnotationPreset::Marker,
            ANNOTATION_MARKER_DEFAULT_COLOR,
            5.0,
            (1000.0, 500.0),
            1,
            "test",
        );
        assert_eq!(
            marker.shape,
            BubbleShape::RoundRect {
                half_w: 120.0,
                half_h: 10.0,
                corner_px: 5.0,
            }
        );
        assert_eq!(marker.fill, Some(ANNOTATION_MARKER_DEFAULT_COLOR));
        assert_eq!(marker.fill_opacity, 0.55);
        assert_eq!(marker.blend, FillBlend::Multiply);
        assert_eq!(marker.outline.width_px, 0.0);
        assert!(marker.text.text.is_empty());
        assert!(!marker.auto_size);
        assert!(!marker.merge_with_below);
        assert_eq!(
            marker.shape_preset_link.as_deref(),
            Some("miv:annot-marker")
        );

        let underline = build_annotation_bubble(
            AnnotationPreset::Underline,
            ANNOTATION_MARKER_DEFAULT_COLOR,
            5.0,
            (1000.0, 500.0),
            1,
            "test",
        );
        assert_eq!(
            underline.shape,
            BubbleShape::RoundRect {
                half_w: 120.0,
                half_h: 3.75,
                corner_px: 5.0,
            }
        );
        assert_eq!(underline.blend, FillBlend::Multiply);
        assert_eq!(
            underline.shape_preset_link.as_deref(),
            Some("miv:annot-underline")
        );
    }

    #[test]
    fn annotation_cursor_preset_builds_stamp_model() {
        let stamp =
            build_annotation_cursor_stamp(AnnotationPreset::CursorArrowWhite, (1000.0, 600.0))
                .expect("cursor preset should build a stamp");
        assert_eq!(
            stamp.source,
            comic_core::StampSource::Emoji("miv:cursor-arrow-white".to_string())
        );
        assert_eq!((stamp.half_w, stamp.half_h), (40.0, 40.0));
        assert_eq!(stamp.opacity, 1.0);

        let object = AnnotationObject::new_stamp(1, (100.0, 100.0), stamp);
        assert_eq!(object_list_label(&object), "スタンプ: カーソル");
        let keys: Vec<_> = AnnotationPreset::CURSORS
            .iter()
            .map(|preset| preset.cursor_key().expect("cursor key"))
            .collect();
        assert_eq!(keys, crate::comic_stamp::ANNOTATION_STAMP_KEYS);
    }

    #[test]
    fn annotation_list_click_uses_release_modifiers_after_resync() {
        use egui_kittest::kittest::Queryable;
        use std::{cell::RefCell, rc::Rc};
        let selection = Rc::new(RefCell::new((Some(1), vec![1], Some(1))));
        let render = Rc::clone(&selection);
        let mut objects = vec![badge_object(1, "1", true), badge_object(2, "2", true)];
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(PANEL_W + 32.0, 500.0))
            .build_ui(move |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let mut selection = render.borrow_mut();
                    let (selected, selected_ids, anchor) = &mut *selection;
                    ui.ctx().input_mut(|i| i.modifiers = egui::Modifiers::NONE);
                    object_list_rows_ui(
                        ui,
                        &mut objects,
                        selected,
                        selected_ids,
                        anchor,
                        &mut false,
                        &mut false,
                    );
                });
            });
        harness.run();
        let pos = harness
            .get_by_label(&object_list_label(&badge_object(2, "2", true)))
            .rect()
            .center();
        harness.hover_at(pos);
        for pressed in [true, false] {
            harness.event_modifiers(
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::CTRL,
                },
                egui::Modifiers::CTRL,
            );
        }
        harness.run();
        assert_eq!(selection.borrow().1, vec![1, 2]);
        assert_eq!(selection.borrow().0, Some(2));
    }

    #[test]
    fn annotation_list_labels_use_preset_tags() {
        let frame = AnnotationObject::new_bubble(
            1,
            (100.0, 100.0),
            build_annotation_bubble(
                AnnotationPreset::Rect,
                ANNOTATION_DEFAULT_COLOR,
                4.0,
                (1000.0, 500.0),
                1,
                "test",
            ),
        );
        assert_eq!(object_list_label(&frame), "枠");
        assert_eq!(object_list_label(&badge_object(2, "3", true)), "バッジ: 3");
        assert_eq!(
            object_list_label(&badge_object(3, "3", false)),
            "吹き出し: 3"
        );
    }

    #[test]
    fn annotation_tags_survive_individual_shape_edits() {
        let mut annotation = build_annotation_bubble(
            AnnotationPreset::Rect,
            ANNOTATION_DEFAULT_COLOR,
            4.0,
            (1000.0, 500.0),
            1,
            "test",
        );
        clear_shape_style_link(&mut annotation);
        assert_eq!(
            annotation.shape_preset_link.as_deref(),
            Some("miv:annot-rect")
        );

        let mut regular = BubbleObject {
            shape_preset_link: Some("user:shape:1".to_string()),
            ..BubbleObject::default()
        };
        clear_shape_style_link(&mut regular);
        assert_eq!(regular.shape_preset_link, None);
    }

    #[test]
    fn empty_text_annotation_frame_layout_hit_test_and_bake_are_valid() {
        let bubble = build_annotation_bubble(
            AnnotationPreset::Rect,
            ANNOTATION_DEFAULT_COLOR,
            4.0,
            (400.0, 300.0),
            1,
            "test",
        );
        let fonts = FontSet::new();
        assert_eq!(
            comic_core::effective_bubble_shape(&bubble, &fonts),
            bubble.shape
        );
        let object = AnnotationObject::new_bubble(1, (160.0, 120.0), bubble);
        let stamps = comic_core::StampImages::new();
        assert_eq!(
            hit_test_visible(
                std::slice::from_ref(&object),
                (160.0, 120.0),
                Some(&fonts),
                &stamps
            ),
            Some(1)
        );
        assert_eq!(
            hit_test_visible(
                std::slice::from_ref(&object),
                (20.0, 20.0),
                Some(&fonts),
                &stamps
            ),
            None
        );
        let overlay = comic_core::bake_overlay(&[object], 400, 300, &fonts);
        assert!(
            overlay.pixels.chunks_exact(4).any(|pixel| pixel[3] > 0),
            "空テキストでも枠線はベイクされる"
        );
    }

    fn bubble_body_rendered_width(fill: Option<Rgba>, height: f32) -> f32 {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
        use egui_kittest::kittest::{NodeT, Queryable};
        use std::sync::{Arc, Mutex};

        let measured = Arc::new(Mutex::new(0.0));
        let measured_in_ui = Arc::clone(&measured);
        let layout = Arc::new(Mutex::new(None));
        let rendered_layout = Arc::clone(&layout);
        let mut fonts_ready = false;
        let mut bubble = BubbleObject {
            shape: BubbleShape::RoundRect {
                half_w: 120.0,
                half_h: 70.0,
                corner_px: 12.0,
            },
            fill,
            auto_size: false,
            ..BubbleObject::default()
        };
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(PANEL_W + 32.0, 720.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                egui::CentralPanel::default().show(root_ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(PANEL_W, height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(PANEL_W);
                            ui.set_max_width(PANEL_W);
                            let mut changed = false;
                            let output = egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .max_height(height)
                                .show(ui, |ui| {
                                    bubble_body_ui(ui, &mut bubble, &mut changed);
                                    *measured_in_ui.lock().expect("width capture") =
                                        ui.min_rect().width();
                                });
                            *rendered_layout.lock().unwrap() =
                                Some(ScrollLayout::from_output(&output));
                        },
                    );
                });
            });
        harness.run();
        let before = layout.lock().unwrap().unwrap();
        before.assert_height(
            if height > 600.0 {
                HeightExpectation::Fits
            } else {
                HeightExpectation::Scrolls
            },
            harness.ctx.content_rect(),
            harness.ctx.pixels_per_point(),
        );
        if height < 600.0 {
            harness.event(egui::Event::PointerMoved(before.inner.center()));
            harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -4000.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            });
            harness.run_steps(40);
            layout
                .lock()
                .unwrap()
                .unwrap()
                .assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
        }
        let last = harness.get_by_role_and_label(egui::accesskit::Role::Slider, "余白");
        let last_rect = last.rect();
        let last_id = unsafe {
            egui::Id::from_high_entropy_bits((u128::from(last.accesskit_node().id()) >> 64) as u64)
        };
        assert!(
            layout
                .lock()
                .unwrap()
                .unwrap()
                .inner
                .contains_rect(last_rect),
            "last slider clipped: {last_rect:?}"
        );
        harness.hover_at(last_rect.center());
        harness.run_steps(1);
        assert!(
            harness
                .ctx
                .read_response(last_id)
                .unwrap()
                .contains_pointer()
        );
        for slider in harness.get_all_by_role(egui::accesskit::Role::Slider) {
            let rect = slider.rect();
            assert!(
                rect.left() >= before.inner.left() && rect.right() <= before.inner.right(),
                "slider escaped body horizontally: {rect:?} {:?}",
                before.inner
            );
        }
        let dir = std::path::Path::new("target/egui037-stage4b-compare/current-materials");
        std::fs::create_dir_all(dir).unwrap();
        harness
            .render()
            .unwrap()
            .save(dir.join(match (fill.is_some(), height > 600.0) {
                (true, true) => "bubble-body-fill.png",
                (false, true) => "bubble-body-no-fill.png",
                (true, false) => "bubble-body-fill-short-at-end.png",
                (false, false) => "bubble-body-no-fill-short-at-end.png",
            }))
            .unwrap();
        let width = *measured.lock().expect("width result");
        assert!(width > 0.0, "bubble body was not rendered");
        width
    }

    #[test]
    fn bubble_body_stays_within_panel_width_with_fill_on_or_off() {
        for fill in [None, Some(Rgba::WHITE)] {
            for height in [680.0, 120.0] {
                let width = bubble_body_rendered_width(fill, height);
                assert!(
                    width <= PANEL_W,
                    "bubble body width {width} exceeded PANEL_W {PANEL_W} (fill={fill:?} height={height})"
                );
            }
        }
    }

    #[test]
    fn bubble_body_panel_frame_preserves_out_of_range_round_rect_half_width() {
        let bubble = BubbleObject {
            shape: BubbleShape::RoundRect {
                half_w: 950.0,
                half_h: 70.0,
                corner_px: 12.0,
            },
            auto_size: false,
            ..BubbleObject::default()
        };
        let harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(PANEL_W, 720.0))
            .build_ui_state(
                |ui, state: &mut (BubbleObject, bool)| {
                    let (bubble, rendered) = state;
                    if *rendered {
                        return;
                    }
                    let mut changed = false;
                    bubble_body_ui(ui, bubble, &mut changed);
                    *rendered = true;
                },
                (bubble, false),
            );

        let (bubble, rendered) = harness.state();
        assert!(*rendered);
        let BubbleShape::RoundRect { half_w, .. } = &bubble.shape else {
            panic!("not a round rect");
        };
        assert_eq!(*half_w, 950.0);
    }

    #[test]
    fn marker_body_panel_frame_preserves_out_of_range_half_width() {
        let marker = BubbleObject {
            shape: BubbleShape::RoundRect {
                half_w: 950.0,
                half_h: 24.0,
                corner_px: 12.0,
            },
            blend: FillBlend::Multiply,
            auto_size: false,
            ..BubbleObject::default()
        };
        let harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(PANEL_W, 360.0))
            .build_ui_state(
                |ui, state: &mut (BubbleObject, bool)| {
                    let (marker, rendered) = state;
                    if *rendered {
                        return;
                    }
                    let mut changed = false;
                    marker_bubble_body_ui(ui, marker, &mut changed);
                    *rendered = true;
                },
                (marker, false),
            );

        let (marker, rendered) = harness.state();
        assert!(*rendered);
        let BubbleShape::RoundRect { half_w, .. } = &marker.shape else {
            panic!("not a round rect marker");
        };
        assert_eq!(*half_w, 950.0);
    }

    #[test]
    fn annotation_arrow_panel_frame_preserves_out_of_range_half_width() {
        let arrow = BubbleObject {
            shape: BubbleShape::Arrow {
                half_w: 1200.0,
                half_h: 30.0,
                dir_rad: 0.0,
                head_len_px: Some(120.0),
                shaft_half_px: Some(3.0),
            },
            auto_size: false,
            ..BubbleObject::default()
        };
        let harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(PANEL_W, 420.0))
            .build_ui_state(
                |ui, state: &mut (BubbleObject, bool)| {
                    let (arrow, rendered) = state;
                    if *rendered {
                        return;
                    }
                    let mut changed = false;
                    annotation_arrow_body_ui(ui, arrow, &mut changed);
                    *rendered = true;
                },
                (arrow, false),
            );

        let (arrow, rendered) = harness.state();
        assert!(*rendered);
        let BubbleShape::Arrow { half_w, .. } = &arrow.shape else {
            panic!("not an annotation arrow");
        };
        assert_eq!(*half_w, 1200.0);
    }

    #[test]
    fn annotation_add_dialog_snapshot_dark() {
        let mut fonts_ready = false;
        let mut preset = AnnotationPreset::Rect;
        let mut shape_color = ANNOTATION_DEFAULT_COLOR;
        let mut marker_color = ANNOTATION_MARKER_DEFAULT_COLOR;
        let mut stroke = AnnotationStrokePreset::Standard;
        let mut cursor_thumbs = HashMap::new();
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(620.0, 460.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                if cursor_thumbs.is_empty() {
                    for key in crate::comic_stamp::ANNOTATION_STAMP_KEYS {
                        let source = comic_core::StampSource::Emoji(key.to_string());
                        let image = crate::comic_stamp::load_stamp_image(&source)
                            .expect("annotation cursor should decode");
                        let thumb = crate::comic_stamp::downscale_overlay(&image, 44);
                        let color = egui::ColorImage::from_rgba_unmultiplied(
                            [thumb.w, thumb.h],
                            &thumb.pixels,
                        );
                        let cache_key = crate::comic_stamp::stamp_source_key(&source);
                        let texture = ctx.load_texture(
                            format!("annotation_snapshot_{cache_key}"),
                            color,
                            egui::TextureOptions::LINEAR,
                        );
                        cursor_thumbs.insert(cache_key, texture);
                    }
                }
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let _ = annotation_dialog_contents_ui(
                            ui,
                            &mut preset,
                            &mut shape_color,
                            &mut marker_color,
                            &mut stroke,
                            &cursor_thumbs,
                            1920.0,
                        );
                    });
                });
            });
        harness.run();
        harness.snapshot("annotation_add_dialog_dark");
    }

    #[test]
    fn onomatopoeia_preset_builds_text_block_style() {
        let preset = ONOMATOPOEIA_PRESETS
            .iter()
            .find(|p| p.font_candidate == "Otomanopee One")
            .copied()
            .expect("Otomanopee preset exists");
        let tb = preset.build_text("OtomanopeeOne Regular");
        assert_eq!(tb.text, "ドンッ");
        assert_eq!(tb.font_key, "OtomanopeeOne Regular");
        assert_eq!(tb.align, TextAlign::Center);
        assert!(tb.outline.is_some());
        assert!(!tb.auto_tcy, "オノマトペは自動縦中横を無効にする");
        assert!(tb.size_px > 0.0);
    }

    #[test]
    fn onomatopoeia_presets_have_candidates() {
        assert!(!ONOMATOPOEIA_PRESETS.is_empty());
        for p in ONOMATOPOEIA_PRESETS {
            assert!(
                !p.font_candidate.is_empty(),
                "{} に候補フォント無し",
                p.label
            );
            assert!(!p.text.is_empty(), "{} にテキスト無し", p.label);
            // 候補は実フォント名 (ファイル名由来ラベル) に区切り無視で一致するはず。
            // 代表ケースをスポット検証する。
        }
        // 既知の対応関係 (pack ファイル名 → 候補)。
        assert!(crate::font_assets::font_name_matches_candidate(
            "MPLUS1 wght",
            "M PLUS 1"
        ));
        assert!(crate::font_assets::font_name_matches_candidate(
            "KleeOne SemiBold",
            "Klee One SemiBold"
        ));
    }

    #[test]
    fn uv_inverse_round_trips() {
        for rot in [
            Rotation::None,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ] {
            for &(s, t) in &[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.3, 0.7), (0.9, 0.2)] {
                let (u, v) = crate::displayed_image_transform::forward_uv(rot, s, t);
                let (s2, t2) = crate::displayed_image_transform::inverse_uv(rot, u, v);
                assert!(
                    (s - s2).abs() < 1e-5 && (t - t2).abs() < 1e-5,
                    "{rot:?}: ({s},{t}) -> ({s2},{t2})"
                );
            }
        }
    }

    fn make_view(rot: Rotation, free: f32) -> TextImgView {
        // source 400x300 を 800x800 の画面矩形へ fit。
        let (sw, sh) = (400.0_f32, 300.0_f32);
        let image_rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 800.0));
        let transform = DisplayedImageTransform::resolve(
            crate::displayed_image_transform::DisplayedImageTransformInput {
                mirror_x: false,
                pixel_fit: crate::displayed_image_transform::RectPixelFit::Texels,
                page_idx: 0,
                viewport_rect: image_rect,
                source_size: egui::vec2(sw, sh),
                texture_size: egui::vec2(sw, sh),
                rotation: rot,
                free_rotation_rad: free,
                content_bbox: None,
                fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                    crate::settings::FullscreenFitMode::Page,
                ),
                fit_scale_limits:
                    crate::displayed_image_transform::FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: crate::displayed_image_transform::ResolvedDisplayPlacement::Normal {
                    zoom_pan: None,
                },
            },
        )
        .unwrap();
        TextImgView {
            transform,
            img_rect: transform.full_image_rect,
            sw,
            sh,
            scale: transform.screen_px_per_source_px(egui::vec2(sw, sh)),
        }
    }

    #[test]
    fn realmachine55_positionless_release_retires_text_drag_without_click_selection() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![crate::grid_item::GridItem::Image(
            app.tmp.path().join("text.png"),
        )];
        app.image_metas = vec![Some((400, 300))];
        let generation = app.items_generation;
        app.page_dims_cache.record(
            generation,
            0,
            crate::page_dims::PagePixelDimensions::Canonical(
                crate::page_dims::CanonicalPageDimensions::new(400, 300),
            ),
        );
        app.fullscreen_idx = Some(0);
        let key = app.page_path_key(0).unwrap();
        app.comic_docs.insert(
            key,
            vec![
                AnnotationObject::new_text(1, (10.0, 10.0), Default::default()),
                AnnotationObject::new_text(2, (30.0, 30.0), Default::default()),
            ],
        );
        app.text_selected_ids = vec![1, 2];
        app.text_selected = Some(2);
        let view = make_view(Rotation::None, 0.0);
        assert!(app.text_img_view(0, &view.transform).is_some());
        let pos = egui::pos2(700.0, 600.0);
        ctx.run_pass(
            egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
        app.text_drag = Some(TextDrag {
            id: 1,
            kind: TextDragKind::Move,
            start: pos,
            start_pivot: (10.0, 10.0),
            start_img: (350.0, 250.0),
            start_half_extents: None,
            start_rotation_rad: 0.0,
            last_img: (350.0, 250.0),
            armed: false,
            moved: false,
        });
        ctx.run_pass(
            egui::RawInput {
                events: vec![egui::Event::PointerButtonReleased {
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                app.handle_text_canvas_input(ctx, &view.transform, Default::default());
            },
        )
        .drop_without_applying_deltas();
        assert!(app.text_drag.is_none());
        assert_eq!(app.text_selected_ids, vec![1, 2]);
        assert_eq!(app.text_selected, Some(2));
    }

    #[test]
    fn screen_image_round_trips_all_rotations() {
        for rot in [
            Rotation::None,
            Rotation::Cw90,
            Rotation::Cw180,
            Rotation::Cw270,
        ] {
            for free in [0.0_f32, 0.3, -0.7] {
                let v = make_view(rot, free);
                for &(px, py) in &[(0.0, 0.0), (400.0, 300.0), (123.0, 77.0), (399.0, 1.0)] {
                    let s = v.image_to_screen(px, py);
                    let (px2, py2) = v.screen_to_image(s);
                    assert!(
                        (px - px2).abs() < 1e-2 && (py - py2).abs() < 1e-2,
                        "{rot:?} free={free}: ({px},{py}) -> ({px2},{py2})"
                    );
                }
            }
        }
    }

    #[test]
    fn cw90_maps_source_topleft_to_screen_topright() {
        // Cw90: canonical (0,0) は画面上画像矩形の右上に来る
        // (draw_rotated_image_ex の UV [LT→(0,1) … RT→(0,0)] と一致)。
        let v = make_view(Rotation::Cw90, 0.0);
        let s = v.image_to_screen(0.0, 0.0);
        assert!((s.x - v.img_rect.right()).abs() < 1.0, "x={}", s.x);
        assert!((s.y - v.img_rect.top()).abs() < 1.0, "y={}", s.y);
    }

    #[test]
    fn hit_test_picks_topmost_then_misses() {
        let mk = |id: u64, z: i32, px: f32, py: f32| {
            let mut o = AnnotationObject::new_stamp(
                id,
                (px, py),
                StampObject {
                    half_w: 50.0,
                    half_h: 50.0,
                    ..StampObject::default()
                },
            );
            o.z = z;
            o
        };
        let objs = vec![mk(1, 0, 100.0, 100.0), mk(2, 1, 110.0, 110.0)];
        // フォント / スタンプ画像なし → AABB 判定 (旧 hit_test と同挙動)。
        let stamps = comic_core::StampImages::new();
        // 両方に入る点 → z 最大 (id 2)。
        assert_eq!(
            hit_test_visible(&objs, (105.0, 105.0), None, &stamps),
            Some(2)
        );
        // obj1 のみ。
        assert_eq!(
            hit_test_visible(&objs, (55.0, 55.0), None, &stamps),
            Some(1)
        );
        // どれにも当たらない。
        assert_eq!(hit_test_visible(&objs, (5.0, 5.0), None, &stamps), None);
    }

    #[test]
    fn hit_test_visible_falls_through_transparent_stamp() {
        // 同位置に重なる 2 つのスタンプ。手前 (id 2) は中央に透明の穴。
        // 透明部分のクリックは奥 (id 1) に当たる = 透過考慮の当たり判定。
        let mk = |id: u64, z: i32| {
            let mut o = AnnotationObject::new_stamp(
                id,
                (100.0, 100.0),
                StampObject {
                    half_w: 50.0,
                    half_h: 50.0,
                    ..StampObject::default()
                },
            );
            o.z = z;
            o
        };
        let solid = |hole: bool| {
            let mut img = comic_core::RgbaOverlay::new(10, 10);
            for i in 0..10 * 10 {
                img.pixels[i * 4 + 3] = 255;
            }
            if hole {
                for y in 4..7 {
                    for x in 4..7 {
                        img.pixels[(y * 10 + x) * 4 + 3] = 0;
                    }
                }
            }
            std::sync::Arc::new(img)
        };
        let objs = vec![mk(1, 0), mk(2, 1)];
        let mut stamps = comic_core::StampImages::new();
        stamps.insert(1, solid(false)); // 奥: 全面不透明
        stamps.insert(2, solid(true)); // 手前: 中央に透明の穴
        // 中央 (穴) → 手前を素通りして奥 (id 1)。
        assert_eq!(
            hit_test_visible(&objs, (100.0, 100.0), None, &stamps),
            Some(1)
        );
        // 中央から外れた不透明部分 → 手前 (id 2)。
        assert_eq!(
            hit_test_visible(&objs, (125.0, 125.0), None, &stamps),
            Some(2)
        );
        // どちらの AABB 外 → なし。
        assert_eq!(hit_test_visible(&objs, (5.0, 5.0), None, &stamps), None);
    }

    #[test]
    fn translate_moves_pivot_and_tail() {
        let mut o = AnnotationObject::new_bubble(
            1,
            (100.0, 100.0),
            BubbleObject {
                tail: Some(comic_core::Tail {
                    tip: (40.0, 200.0),
                    ..comic_core::Tail::default()
                }),
                ..BubbleObject::default()
            },
        );
        translate_object(&mut o, 10.0, -5.0);
        assert_eq!(o.pivot, (110.0, 95.0));
        if let AnnotationKind::Bubble(b) = &o.kind {
            assert_eq!(b.tail.as_ref().unwrap().tip, (50.0, 195.0));
        } else {
            panic!("not a bubble");
        }
    }

    fn stamp_obj(id: u64, pivot: (f32, f32), half_w: f32, half_h: f32) -> AnnotationObject {
        AnnotationObject::new_stamp(
            id,
            pivot,
            StampObject {
                half_w,
                half_h,
                ..StampObject::default()
            },
        )
    }

    fn local_to_image(pivot: (f32, f32), local: (f32, f32), rotation_rad: f32) -> (f32, f32) {
        let (sin, cos) = rotation_rad.sin_cos();
        (
            pivot.0 + local.0 * cos - local.1 * sin,
            pivot.1 + local.0 * sin + local.1 * cos,
        )
    }

    fn corner_image_point(
        pivot: (f32, f32),
        hw: f32,
        hh: f32,
        rotation_rad: f32,
        corner_idx: usize,
    ) -> (f32, f32) {
        let (sx, sy) = corner_signs(corner_idx);
        local_to_image(pivot, (sx * hw, sy * hh), rotation_rad)
    }

    fn assert_point_close(actual: (f32, f32), expected: (f32, f32)) {
        assert!((actual.0 - expected.0).abs() < 1e-4);
        assert!((actual.1 - expected.1).abs() < 1e-4);
    }

    #[test]
    fn corner_resize_anchor_keeps_opposite_corner_at_zero_rotation() {
        let start_pivot = (100.0, 80.0);
        let (hw0, hh0) = (40.0, 20.0);
        let corner_idx = 2;
        let old_anchor = corner_image_point(start_pivot, hw0, hh0, 0.0, 0);
        let cursor = local_to_image(start_pivot, (70.0, 50.0), 0.0);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            0.0,
            corner_idx,
            cursor,
            false,
            false,
            10.0,
            10.0,
        );

        assert_point_close(corner_image_point(pivot, hw, hh, 0.0, 0), old_anchor);
    }

    #[test]
    fn corner_resize_anchor_keeps_opposite_corner_at_thirty_degrees() {
        let rotation_rad = 30.0_f32.to_radians();
        let start_pivot = (100.0, 80.0);
        let (hw0, hh0) = (40.0, 20.0);
        let corner_idx = 1;
        let opposite_idx = 3;
        let old_anchor = corner_image_point(start_pivot, hw0, hh0, rotation_rad, opposite_idx);
        let cursor = local_to_image(start_pivot, (75.0, -45.0), rotation_rad);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            rotation_rad,
            corner_idx,
            cursor,
            false,
            false,
            10.0,
            10.0,
        );

        assert_point_close(
            corner_image_point(pivot, hw, hh, rotation_rad, opposite_idx),
            old_anchor,
        );
    }

    #[test]
    fn corner_resize_symmetric_keeps_pivot_and_uses_cursor_extents() {
        let rotation_rad = 30.0_f32.to_radians();
        let start_pivot = (120.0, 90.0);
        let cursor = local_to_image(start_pivot, (65.0, -25.0), rotation_rad);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            40.0,
            20.0,
            rotation_rad,
            1,
            cursor,
            true,
            false,
            10.0,
            10.0,
        );

        assert_eq!(pivot, start_pivot);
        assert!((hw - 65.0).abs() < 1e-4);
        assert!((hh - 25.0).abs() < 1e-4);
    }

    #[test]
    fn corner_resize_ctrl_toggle_recomputes_without_drift() {
        let start_pivot = (100.0, 80.0);
        let cursor = (180.0, 135.0);
        let anchored_before = corner_resize_from_start(
            start_pivot,
            40.0,
            20.0,
            0.0,
            2,
            cursor,
            false,
            false,
            10.0,
            10.0,
        );
        let symmetric = corner_resize_from_start(
            start_pivot,
            40.0,
            20.0,
            0.0,
            2,
            cursor,
            true,
            false,
            10.0,
            10.0,
        );
        let anchored_after = corner_resize_from_start(
            start_pivot,
            40.0,
            20.0,
            0.0,
            2,
            cursor,
            false,
            false,
            10.0,
            10.0,
        );

        assert_ne!(anchored_before, symmetric);
        assert_eq!(anchored_after, anchored_before);
    }

    #[test]
    fn corner_resize_clamp_keeps_opposite_corner() {
        let start_pivot = (100.0, 80.0);
        let (hw0, hh0) = (50.0, 30.0);
        let corner_idx = 2;
        let anchor = corner_image_point(start_pivot, hw0, hh0, 0.0, 0);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            0.0,
            corner_idx,
            anchor,
            false,
            false,
            20.0,
            12.0,
        );

        assert_eq!((hw, hh), (20.0, 12.0));
        assert_point_close(corner_image_point(pivot, hw, hh, 0.0, 0), anchor);
    }

    #[test]
    fn corner_resize_aspect_keeps_ratio_and_opposite_anchor() {
        let rotation_rad = 30.0_f32.to_radians();
        let start_pivot = (100.0, 80.0);
        let (hw0, hh0) = (40.0, 20.0);
        let corner_idx = 2;
        let opposite_idx = 0;
        let anchor = corner_image_point(start_pivot, hw0, hh0, rotation_rad, opposite_idx);
        let cursor = local_to_image(start_pivot, (80.0, 25.0), rotation_rad);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            rotation_rad,
            corner_idx,
            cursor,
            false,
            true,
            10.0,
            10.0,
        );

        assert!((hw / hh - hw0 / hh0).abs() < 1e-4);
        assert_point_close(
            corner_image_point(pivot, hw, hh, rotation_rad, opposite_idx),
            anchor,
        );
    }

    #[test]
    fn corner_resize_symmetric_aspect_keeps_ratio_and_pivot() {
        let rotation_rad = 30.0_f32.to_radians();
        let start_pivot = (120.0, 90.0);
        let (hw0, hh0) = (40.0, 20.0);
        let cursor = local_to_image(start_pivot, (55.0, -40.0), rotation_rad);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            rotation_rad,
            1,
            cursor,
            true,
            true,
            10.0,
            10.0,
        );

        assert_eq!(pivot, start_pivot);
        assert!((hw / hh - hw0 / hh0).abs() < 1e-4);
    }

    #[test]
    fn corner_resize_aspect_clamp_preserves_ratio() {
        let start_pivot = (100.0, 80.0);
        let (hw0, hh0) = (40.0, 20.0);
        let corner_idx = 2;
        let opposite_idx = 0;
        let anchor = corner_image_point(start_pivot, hw0, hh0, 0.0, opposite_idx);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            0.0,
            corner_idx,
            anchor,
            false,
            true,
            30.0,
            18.0,
        );

        assert_eq!((hw, hh), (36.0, 18.0));
        assert!((hw / hh - hw0 / hh0).abs() < 1e-4);
        assert_point_close(corner_image_point(pivot, hw, hh, 0.0, opposite_idx), anchor);
    }

    #[test]
    fn corner_resize_shift_toggle_recomputes_without_drift() {
        let start_pivot = (100.0, 80.0);
        let cursor = (180.0, 105.0);
        let free_before = corner_resize_from_start(
            start_pivot,
            40.0,
            20.0,
            0.0,
            2,
            cursor,
            false,
            false,
            10.0,
            10.0,
        );
        let proportional = corner_resize_from_start(
            start_pivot,
            40.0,
            20.0,
            0.0,
            2,
            cursor,
            false,
            true,
            10.0,
            10.0,
        );
        let free_after = corner_resize_from_start(
            start_pivot,
            40.0,
            20.0,
            0.0,
            2,
            cursor,
            false,
            false,
            10.0,
            10.0,
        );

        assert_ne!(free_before, proportional);
        assert_eq!(free_after, free_before);
    }

    #[test]
    fn stamp_corner_resize_preserves_aspect_and_anchor() {
        let start_pivot = (100.0, 80.0);
        let (hw0, hh0) = (40.0, 20.0);
        let corner_idx = 1;
        let opposite_idx = 3;
        let anchor = corner_image_point(start_pivot, hw0, hh0, 0.0, opposite_idx);
        let cursor = local_to_image(start_pivot, (80.0, -40.0), 0.0);

        let (pivot, hw, hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            0.0,
            corner_idx,
            cursor,
            false,
            true,
            8.0,
            8.0,
        );
        let (symmetric_pivot, symmetric_hw, symmetric_hh) = corner_resize_from_start(
            start_pivot,
            hw0,
            hh0,
            0.0,
            corner_idx,
            cursor,
            true,
            true,
            8.0,
            8.0,
        );

        assert!((hw / hh - hw0 / hh0).abs() < 1e-4);
        assert_point_close(corner_image_point(pivot, hw, hh, 0.0, opposite_idx), anchor);
        assert_eq!(symmetric_pivot, start_pivot);
        assert!((symmetric_hw / symmetric_hh - hw0 / hh0).abs() < 1e-4);
    }

    #[test]
    fn step_badge_corner_drag_preserves_aspect_without_shift() {
        let mut badge = badge_object(1, "7", true);
        if let AnnotationKind::Bubble(bubble) = &mut badge.kind {
            bubble.shape = BubbleShape::Ellipse {
                rx: 40.0,
                ry: 20.0,
                circle: false,
            };
        }
        let mut objects = vec![badge];
        let drag = TextDrag {
            id: 1,
            kind: TextDragKind::Corner(2),
            start: egui::pos2(0.0, 0.0),
            start_pivot: (100.0, 100.0),
            start_img: (0.0, 0.0),
            start_half_extents: Some((40.0, 20.0)),
            start_rotation_rad: 0.0,
            last_img: (0.0, 0.0),
            armed: true,
            moved: false,
        };

        assert!(apply_text_drag(
            &mut objects,
            &drag,
            (180.0, 105.0),
            None,
            false,
            false,
        ));

        let AnnotationKind::Bubble(bubble) = &objects[0].kind else {
            panic!("not a bubble");
        };
        let (hw, hh) = shape_half(&bubble.shape);
        assert!((hw / hh - 2.0).abs() < 1e-4);
        assert_eq!(bubble.shape_preset_link.as_deref(), Some("miv:step-badge"));
    }

    #[test]
    fn circle_bubble_corner_drag_preserves_equal_radii_without_shift() {
        let mut bubble = BubbleObject::default();
        bubble.shape = BubbleShape::Ellipse {
            rx: 40.0,
            ry: 40.0,
            circle: true,
        };
        bubble.shape_preset_link = None;
        let mut objects = vec![AnnotationObject::new_bubble(1, (100.0, 100.0), bubble)];
        let drag = TextDrag {
            id: 1,
            kind: TextDragKind::Corner(2),
            start: egui::pos2(0.0, 0.0),
            start_pivot: (100.0, 100.0),
            start_img: (0.0, 0.0),
            start_half_extents: Some((40.0, 40.0)),
            start_rotation_rad: 0.0,
            last_img: (0.0, 0.0),
            armed: true,
            moved: false,
        };

        assert!(apply_text_drag(
            &mut objects,
            &drag,
            (180.0, 105.0),
            None,
            false,
            false,
        ));

        let AnnotationKind::Bubble(bubble) = &objects[0].kind else {
            panic!("not a bubble");
        };
        let BubbleShape::Ellipse { rx, ry, circle } = bubble.shape else {
            panic!("not an ellipse");
        };
        assert!(circle);
        assert_eq!(rx, ry);
        assert_eq!(bubble.shape_preset_link, None);
    }

    #[test]
    fn rotate_drag_sets_rotation_about_center() {
        // フォント非依存のスタンプで回転ノブの数式を検証。
        let mut objs = vec![stamp_obj(1, (100.0, 100.0), 50.0, 30.0)];
        let drag = TextDrag {
            id: 1,
            kind: TextDragKind::Rotate,
            start: egui::pos2(0.0, 0.0),
            start_pivot: (100.0, 100.0),
            start_img: (0.0, 0.0),
            start_half_extents: Some((50.0, 30.0)),
            start_rotation_rad: 0.0,
            last_img: (0.0, 0.0),
            armed: true,
            moved: false,
        };
        // 中心の真右 → atan2(0,+) + π/2 = π/2。
        assert!(apply_text_drag(
            &mut objs,
            &drag,
            (200.0, 100.0),
            None,
            false,
            false,
        ));
        assert!((objs[0].rotation_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        // 中心の真上 (画面 y は下向き) → atan2(-1,0) + π/2 = 0。
        apply_text_drag(&mut objs, &drag, (100.0, 50.0), None, false, false);
        assert!(objs[0].rotation_rad.abs() < 1e-4);
    }

    #[test]
    fn corner_drag_resizes_stamp_aspect_preserving() {
        // アスペクト 2:1 のスタンプ。corner を (180,100) へ → lx=80, ly=0。
        let mut objs = vec![stamp_obj(1, (100.0, 100.0), 40.0, 20.0)];
        let drag = TextDrag {
            id: 1,
            kind: TextDragKind::Corner(2),
            start: egui::pos2(0.0, 0.0),
            start_pivot: (100.0, 100.0),
            start_img: (0.0, 0.0),
            start_half_extents: Some((40.0, 20.0)),
            start_rotation_rad: 0.0,
            last_img: (0.0, 0.0),
            armed: true,
            moved: false,
        };
        assert!(apply_text_drag(
            &mut objs,
            &drag,
            (180.0, 100.0),
            None,
            true,
            false,
        ));
        if let AnnotationKind::Stamp(s) = &objs[0].kind {
            assert!((s.half_w - 80.0).abs() < 1e-3, "half_w={}", s.half_w);
            // アスペクト 2:1 を保持。
            assert!((s.half_h - 40.0).abs() < 1e-3, "half_h={}", s.half_h);
        } else {
            panic!("not a stamp");
        }
    }

    #[test]
    fn pick_handle_finds_rotation_knob_then_misses() {
        let view = make_view(Rotation::None, 0.0); // scale = 2.0
        let obj = stamp_obj(1, (200.0, 150.0), 50.0, 30.0);
        let (_, roth) = handle_points(&obj, None, view.scale).expect("stamp has handles");
        let knob_screen = view.image_to_screen(roth.0, roth.1);
        assert_eq!(
            pick_handle(&obj, knob_screen, &view, None),
            Some(TextDragKind::Rotate)
        );
        // 遠い点はどのハンドルにも当たらない。
        assert_eq!(pick_handle(&obj, egui::pos2(0.0, 0.0), &view, None), None);
    }

    #[test]
    fn pick_handle_finds_corner() {
        let view = make_view(Rotation::None, 0.0);
        let obj = stamp_obj(1, (200.0, 150.0), 50.0, 30.0);
        let (corners, _) = handle_points(&obj, None, view.scale).expect("stamp has handles");
        // BR コーナー (index 2)。
        let br_screen = view.image_to_screen(corners[2].0, corners[2].1);
        assert_eq!(
            pick_handle(&obj, br_screen, &view, None),
            Some(TextDragKind::Corner(2))
        );
    }

    // ── Undo / Redo の純ロジック (Inc 6) ──────────────────────────────

    /// 1 オブジェクトの状態を作るヘルパー (id だけで区別できれば十分)。
    fn state(ids: &[u64]) -> Vec<AnnotationObject> {
        ids.iter()
            .map(|&id| stamp_obj(id, (0.0, 0.0), 10.0, 10.0))
            .collect()
    }

    #[test]
    fn commit_coalesces_only_on_change() {
        let mut undo = Vec::new();
        let mut redo = Vec::new();
        let mut base = state(&[1]);
        // 変化なし → push されない。
        comic_commit_pending(&mut undo, &mut redo, &mut base, &state(&[1]));
        assert!(undo.is_empty());
        // 変化あり → 旧ベースラインを 1 つだけ push、ベースライン更新。
        comic_commit_pending(&mut undo, &mut redo, &mut base, &state(&[1, 2]));
        assert_eq!(undo.len(), 1);
        assert_eq!(undo[0], state(&[1]));
        assert_eq!(base, state(&[1, 2]));
    }

    #[test]
    fn undo_then_redo_round_trips() {
        let mut undo = Vec::new();
        let mut redo = Vec::new();
        let mut base = state(&[1]);
        // [1] → [1,2] を commit。
        comic_commit_pending(&mut undo, &mut redo, &mut base, &state(&[1, 2]));
        // undo: 作業状態 [1,2] を渡すと [1] が返り、redo に [1,2] が積まれる。
        let after_undo = comic_undo_step(&mut undo, &mut redo, &mut base, &state(&[1, 2]));
        assert_eq!(after_undo, Some(state(&[1])));
        assert_eq!(base, state(&[1]));
        assert_eq!(redo.len(), 1);
        // redo: [1] を渡すと [1,2] が返り、元に戻る。
        let after_redo = comic_redo_step(&mut undo, &mut redo, &mut base, &state(&[1]));
        assert_eq!(after_redo, Some(state(&[1, 2])));
        assert_eq!(base, state(&[1, 2]));
        assert!(redo.is_empty());
    }

    #[test]
    fn undo_commits_pending_edit_first() {
        // ラボ do_undo と同じ: 未コミットの編集があるとき undo はまずそれを commit してから戻す。
        let mut undo = Vec::new();
        let mut redo = Vec::new();
        let mut base = state(&[1]); // ベースライン = [1]、作業状態 = [1,2] (未コミット)
        let after_undo = comic_undo_step(&mut undo, &mut redo, &mut base, &state(&[1, 2]));
        // 未コミット [1,2] が commit されてから戻るので、戻り先は [1]。
        assert_eq!(after_undo, Some(state(&[1])));
        // redo には未コミットだった [1,2] が積まれている。
        assert_eq!(redo, vec![state(&[1, 2])]);
    }

    #[test]
    fn new_edit_clears_redo() {
        let mut undo = Vec::new();
        let mut redo = Vec::new();
        let mut base = state(&[1]);
        comic_commit_pending(&mut undo, &mut redo, &mut base, &state(&[1, 2]));
        comic_undo_step(&mut undo, &mut redo, &mut base, &state(&[1, 2]));
        assert_eq!(redo.len(), 1);
        // undo 後に別の編集を commit すると redo は捨てられる (分岐した履歴)。
        comic_commit_pending(&mut undo, &mut redo, &mut base, &state(&[1, 3]));
        assert!(redo.is_empty());
        assert_eq!(base, state(&[1, 3]));
    }

    #[test]
    fn empty_stacks_are_noops() {
        let mut undo: Vec<Vec<AnnotationObject>> = Vec::new();
        let mut redo: Vec<Vec<AnnotationObject>> = Vec::new();
        let mut base = state(&[1]);
        // 何も積まれていなければ undo/redo は None で状態を変えない。
        assert_eq!(
            comic_undo_step(&mut undo, &mut redo, &mut base, &state(&[1])),
            None
        );
        assert_eq!(
            comic_redo_step(&mut undo, &mut redo, &mut base, &state(&[1])),
            None
        );
        assert_eq!(base, state(&[1]));
    }

    #[test]
    fn undo_stack_respects_cap() {
        let mut undo = Vec::new();
        let mut redo = Vec::new();
        let mut base = state(&[0]);
        // CAP + 5 回 commit して、最古が捨てられ深さが CAP で頭打ちになることを確認。
        for i in 1..=(COMIC_UNDO_CAP as u64 + 5) {
            comic_commit_pending(&mut undo, &mut redo, &mut base, &state(&[i]));
        }
        assert_eq!(undo.len(), COMIC_UNDO_CAP);
        // 先頭 (最古) は remove(0) されているので state(&[0]) ではない。
        assert_ne!(undo[0], state(&[0]));
    }

    // ── ウィンドウ配置解決 (Inc 4d) ──────────────────────────────────

    /// 指定 position / size_mode の窓を 1 個だけ持つ objs を作る。pivot は (0,0) 始点。
    fn window_objs(pos: WindowPosition, size_mode: SizeMode) -> Vec<AnnotationObject> {
        let w = MessageWindowObject {
            position: pos,
            size_mode,
            half_w: 100.0,
            half_h: 60.0,
            margin_px: 48.0,
            ..MessageWindowObject::default()
        };
        vec![AnnotationObject::new_message_window(1, (0.0, 0.0), w)]
    }

    #[test]
    fn placement_free_is_noop() {
        let mut objs = window_objs(WindowPosition::Free, SizeMode::Inset);
        objs[0].pivot = (123.0, 456.0);
        resolve_window_placement(&mut objs, 1, 2000.0, 1000.0, None);
        assert_eq!(objs[0].pivot, (123.0, 456.0), "Free はドラッグ位置を保持");
    }

    #[test]
    fn placement_top_and_bottom_use_margin_and_half_height() {
        // Inset (half_h=60, margin=48)。Top: py = margin + hh = 108。Bottom: ih - margin - hh。
        let mut objs = window_objs(WindowPosition::Top, SizeMode::Inset);
        resolve_window_placement(&mut objs, 1, 2000.0, 1000.0, None);
        assert!((objs[0].pivot.1 - (48.0 + 60.0)).abs() < 1e-3);

        let mut objs = window_objs(WindowPosition::Bottom, SizeMode::Inset);
        resolve_window_placement(&mut objs, 1, 2000.0, 1000.0, None);
        assert!((objs[0].pivot.1 - (1000.0 - 48.0 - 60.0)).abs() < 1e-3);
    }

    #[test]
    fn placement_center_and_middle_use_image_midline() {
        for pos in [WindowPosition::Center, WindowPosition::Middle] {
            let mut objs = window_objs(pos, SizeMode::Inset);
            resolve_window_placement(&mut objs, 1, 2000.0, 1000.0, None);
            assert!((objs[0].pivot.1 - 500.0).abs() < 1e-3, "{pos:?}");
        }
    }

    #[test]
    fn placement_fullwidth_recomputes_half_w_and_centers_x() {
        // FullWidth: half_w = iw/2 - margin、px = iw/2。
        let mut objs = window_objs(WindowPosition::Bottom, SizeMode::FullWidth);
        resolve_window_placement(&mut objs, 1, 2000.0, 1000.0, None);
        assert!((objs[0].pivot.0 - 1000.0).abs() < 1e-3, "px = iw/2");
        if let AnnotationKind::MessageWindow(w) = &objs[0].kind {
            assert!(
                (w.half_w - (1000.0 - 48.0)).abs() < 1e-3,
                "half_w = iw/2 - margin"
            );
        } else {
            panic!("window");
        }
    }

    // ── 記法の記号挿入 (Inc 4a 仕上げ) ────────────────────────────────

    #[test]
    fn insert_markers_wraps_selection() {
        // "あいうえお" の char[1..4)=「いうえ」を [ ] で囲む。
        let mut s = "あいうえお".to_string();
        let caret = insert_markers(&mut s, 1, 4, '[', ']');
        assert_eq!(s, "あ[いうえ]お");
        // caret = 囲んだ内容の直後・閉じ記号の手前 = start(1) + 1 + (end-start)(3) = 5。
        assert_eq!(caret, 5);
        assert_eq!(s.chars().nth(caret - 1), Some('え')); // 直前 = 内容末尾
        assert_eq!(s.chars().nth(caret), Some(']')); // 直後 = 閉じ記号
    }

    #[test]
    fn insert_markers_empty_selection_inserts_pair_at_caret() {
        let mut s = "ab".to_string();
        let caret = insert_markers(&mut s, 2, 2, '〈', '〉');
        assert_eq!(s, "ab〈〉");
        assert_eq!(caret, 3); // open と close の間
    }

    #[test]
    fn insert_markers_clamps_out_of_range() {
        let mut s = "x".to_string();
        // start/end が範囲外でも panic せず末尾にクランプ。
        let caret = insert_markers(&mut s, 99, 99, '{', '}');
        assert_eq!(s, "x{}");
        assert_eq!(caret, 2);
    }

    #[test]
    fn marker_pairs_eq_matches_same_set_ignores_dir() {
        let brackets = comic_core::markup_rules_brackets();
        let angle = comic_core::markup_rules_angle();
        assert!(marker_pairs_eq(
            &brackets,
            &comic_core::markup_rules_brackets()
        ));
        assert!(!marker_pairs_eq(&brackets, &angle));
        // 長さ違いは不一致。
        assert!(!marker_pairs_eq(&brackets, &brackets[..1]));
    }
}
