//! 画像補正パラメータ定義と CPU ベースの画像処理パイプライン。
//!
//! 処理順序:
//!   1. 自動補正モード解決 (ヒストグラム分析 → パラメータ上書き)
//!   2. レベル補正 (黒点・白点・中間点)
//!   3. 明るさ + コントラスト
//!   4. ガンマ
//!   5. 彩度
//!   6. 色温度

use serde::{Deserialize, Serialize};

/// ヒストグラムサンプリングの最大ピクセル数。
const HISTOGRAM_SAMPLE_LIMIT: usize = 1_000_000;

/// 自動補正モード。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoMode {
    /// ヒストグラム 0.5%/99.5% パーセンタイルで黒点・白点を自動設定
    Auto,
    /// グレースケール + 紙色→白 + 黒強化 + S 字カーブ
    MangaCleanup,
}

/// ポストフィルタ (レトロ系表示エフェクト)。
///
/// 色調補正の後段で CPU 処理として適用される。`None` = 標準表示 (拡大は Lanczos3)、
/// `Nearest` = CPU 変換はしないが NEAREST サンプラーで拡大する。
/// `UpscaleSharp`, `UpscaleAnime`, and `UpscalePixelArt` pass through the CPU stage and change
/// only display upscaling.
/// その他は CRT ブラウン管風 / 減色 / 複合プリセット。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PostFilter {
    /// フィルタ無し (標準の Lanczos3 拡大) = デフォルト
    #[default]
    #[serde(alias = "downscale2x", alias = "downscale4x")]
    None,
    /// 補間なし (NEAREST サンプラー、ピクセル転送のみ)
    Nearest,
    /// Sharp photo upscaling at paint time, with no CPU color transform.
    UpscaleSharp,
    /// Line-art and illustration upscaling at paint time, with no CPU color transform.
    UpscaleAnime,
    /// Pixel-art upscaling at paint time, with no CPU color transform.
    UpscalePixelArt,
    /// CRT シンプル: スキャンライン + シャドウマスク
    CrtSimple,
    /// CRT フル: CRT Simple + 樽型歪み + bloom
    CrtFull,
    /// CRT アーケード: 太スキャンライン + 高輝度
    CrtArcade,
    /// GameBoy 風 4 階調 (緑系)
    GameBoy,
    /// PC-98 アナログモード相当 (画像ごとに適応的に 16 色を選択)
    Pc98,
    /// ファミコン (NES) 固定 52 色パレット
    Famicom,
    /// MSX2+ SCREEN 8 (256 色固定 GRB 3:3:2)
    Msx2Plus,
    /// メガドライブ (9bit 色空間から 61 色適応)
    MegaDrive,
    /// ゲームギア (12bit 色空間から 32 色適応)
    GameGear,
    /// スーパーファミコン (15bit 色空間から 256 色適応)
    Sfc,
    /// 2 階調 Bayer ディザ
    Dither1bit,
    /// 複合: ファミコン減色 + CRT シンプル (非液晶機種の実機体験風)
    ComboFamicomCrt,
    /// 複合: PC-98 減色 + CRT シンプル
    ComboPc98Crt,
    /// 複合: MSX2+ 減色 + CRT シンプル
    ComboMsx2PlusCrt,
    /// 複合: メガドライブ減色 + CRT シンプル
    ComboMegaDriveCrt,
    /// 複合: スーパーファミコン減色 + CRT シンプル
    ComboSfcCrt,

    // ── カラーグレーディング (写真向け) ─────────────────────────────
    /// セピア (古写真風の暖色モノクロ)
    Sepia,
    /// モノクロ (ニュートラル BT.601 輝度)
    MonoNeutral,
    /// モノクロ (冷調、青み付き)
    MonoCool,
    /// モノクロ (暖調、茶み付き)
    MonoWarm,
    /// シネマ風 Teal & Orange (影=青緑、ハイライト=橙)
    TealOrange,
    /// Kodak Portra 風 (肌色の血色、落ち着いた彩度)
    KodakPortra,
    /// Fuji Velvia 風 (高彩度、緑・青強調)
    FujiVelvia,
    /// ブリーチバイパス (低彩度・高コントラスト、シネマ調)
    BleachBypass,
    /// クロスプロセス (影=青緑、ハイライト=黄、高彩度)
    CrossProcess,
    /// ビンテージ / 褪色 (低コントラスト + 紫シャドウ + 黄色ハイライト)
    Vintage,
    /// 暖色調 (全体に赤寄せ)
    WarmTone,
    /// 寒色調 (全体に青寄せ)
    CoolTone,

    // ── アナログ写真エフェクト ──────────────────────────────────────
    /// フィルムグレイン (粒状ノイズ)
    FilmGrain,
    /// ビネット (周辺減光)
    Vignette,
    /// ライトリーク (古いフィルムカメラ風の光漏れ)
    LightLeak,
    /// ソフトフォーカス (明部にじみのポートレート風)
    SoftFocus,

    // ── 絵画・描画風 ────────────────────────────────────────────────
    /// ハーフトーン (漫画風スクリーントーン、グレー + ドット)
    Halftone,
    /// オイルペイント風 (Kuwahara フィルタ)
    OilPaint,
    /// スケッチ風 (エッジ抽出 + グレー化)
    Sketch,

    // ── 漫画 疑似カラー (モノクロ原画の擬似着色) ──
    /// 疑似カラー・4色刷り風 (影=青 / 明部=橙のクアッドトーン)。
    /// マンガミーヤの GiCoCu 用 4color4.cur トーンカーブを LUT 化したもの。
    PseudoColor4,
    /// 疑似カラー・肌色 (中間〜明部を肌色寄りに着色)。
    /// マンガミーヤ系再現実装の c4.cur トーンカーブを LUT 化したもの。
    PseudoColorSkin,

    // ── 実用 ────────────────────────────────────────────────────────
    /// シャープ化 (アンシャープマスク)
    Sharpen,
}

pub(crate) struct PostFilterGroup {
    pub(crate) label: &'static str,
    pub(crate) filters: &'static [PostFilter],
}

const POST_FILTER_GROUP_BASIC: &[PostFilter] = &[
    PostFilter::None,
    PostFilter::Nearest,
    PostFilter::UpscaleSharp,
    PostFilter::UpscaleAnime,
    PostFilter::UpscalePixelArt,
];
const POST_FILTER_GROUP_CRT: &[PostFilter] = &[
    PostFilter::CrtSimple,
    PostFilter::CrtFull,
    PostFilter::CrtArcade,
];
const POST_FILTER_GROUP_RETRO: &[PostFilter] = &[
    PostFilter::Dither1bit,
    PostFilter::GameBoy,
    PostFilter::Pc98,
    PostFilter::GameGear,
    PostFilter::Famicom,
    PostFilter::MegaDrive,
    PostFilter::Msx2Plus,
    PostFilter::Sfc,
];
const POST_FILTER_GROUP_COMBO: &[PostFilter] = &[
    PostFilter::ComboFamicomCrt,
    PostFilter::ComboPc98Crt,
    PostFilter::ComboMsx2PlusCrt,
    PostFilter::ComboMegaDriveCrt,
    PostFilter::ComboSfcCrt,
];
const POST_FILTER_GROUP_MONO_TONE: &[PostFilter] = &[
    PostFilter::Sepia,
    PostFilter::MonoNeutral,
    PostFilter::MonoCool,
    PostFilter::MonoWarm,
    PostFilter::WarmTone,
    PostFilter::CoolTone,
];
const POST_FILTER_GROUP_FILM: &[PostFilter] = &[
    PostFilter::TealOrange,
    PostFilter::KodakPortra,
    PostFilter::FujiVelvia,
    PostFilter::BleachBypass,
    PostFilter::CrossProcess,
    PostFilter::Vintage,
];
const POST_FILTER_GROUP_ANALOG: &[PostFilter] = &[
    PostFilter::FilmGrain,
    PostFilter::Vignette,
    PostFilter::LightLeak,
    PostFilter::SoftFocus,
];
const POST_FILTER_GROUP_DRAWING: &[PostFilter] = &[
    PostFilter::Halftone,
    PostFilter::OilPaint,
    PostFilter::Sketch,
];
const POST_FILTER_GROUP_PSEUDO_COLOR: &[PostFilter] =
    &[PostFilter::PseudoColor4, PostFilter::PseudoColorSkin];
const POST_FILTER_GROUP_UTILITY: &[PostFilter] = &[PostFilter::Sharpen];

pub(crate) const POST_FILTER_GROUPS: &[PostFilterGroup] = &[
    PostFilterGroup {
        label: "基本",
        filters: POST_FILTER_GROUP_BASIC,
    },
    PostFilterGroup {
        label: "CRT",
        filters: POST_FILTER_GROUP_CRT,
    },
    PostFilterGroup {
        label: "レトロ機",
        filters: POST_FILTER_GROUP_RETRO,
    },
    PostFilterGroup {
        label: "CRT × レトロ機",
        filters: POST_FILTER_GROUP_COMBO,
    },
    PostFilterGroup {
        label: "モノ・トーン",
        filters: POST_FILTER_GROUP_MONO_TONE,
    },
    PostFilterGroup {
        label: "シネマ・フィルム",
        filters: POST_FILTER_GROUP_FILM,
    },
    PostFilterGroup {
        label: "アナログフィルム",
        filters: POST_FILTER_GROUP_ANALOG,
    },
    PostFilterGroup {
        label: "描画風",
        filters: POST_FILTER_GROUP_DRAWING,
    },
    PostFilterGroup {
        label: "カラー化（互換）",
        filters: POST_FILTER_GROUP_PSEUDO_COLOR,
    },
    PostFilterGroup {
        label: "実用",
        filters: POST_FILTER_GROUP_UTILITY,
    },
];

impl PostFilter {
    /// 全プリセットを UI 順で列挙する。
    /// - レトロ系: 減色は色数昇順、複合は機種順
    /// - 写真系: カラーグレーディング → アナログ → 描画風 → 実用 の順
    pub const ALL: &'static [Self] = &[
        // レトロ系
        Self::None,
        Self::Nearest,
        Self::UpscaleSharp,
        Self::UpscaleAnime,
        Self::UpscalePixelArt,
        Self::CrtSimple,
        Self::CrtFull,
        Self::CrtArcade,
        Self::Dither1bit,
        Self::GameBoy,
        Self::Pc98,
        Self::GameGear,
        Self::Famicom,
        Self::MegaDrive,
        Self::Msx2Plus,
        Self::Sfc,
        Self::ComboFamicomCrt,
        Self::ComboPc98Crt,
        Self::ComboMsx2PlusCrt,
        Self::ComboMegaDriveCrt,
        Self::ComboSfcCrt,
        // 写真系 カラーグレーディング
        Self::Sepia,
        Self::MonoNeutral,
        Self::MonoCool,
        Self::MonoWarm,
        Self::WarmTone,
        Self::CoolTone,
        Self::TealOrange,
        Self::KodakPortra,
        Self::FujiVelvia,
        Self::BleachBypass,
        Self::CrossProcess,
        Self::Vintage,
        // 写真系 アナログフィルム
        Self::FilmGrain,
        Self::Vignette,
        Self::LightLeak,
        Self::SoftFocus,
        // 絵画・描画風
        Self::Halftone,
        Self::OilPaint,
        Self::Sketch,
        // 実用
        Self::Sharpen,
    ];

    /// UI 表示用の日本語ラベル。
    pub fn display_label(self) -> &'static str {
        match self {
            Self::None => "標準（補間あり）",
            Self::Nearest => "ニアレスト（補間なし）",
            Self::UpscaleSharp => "シャープ拡大",
            Self::UpscaleAnime => "アニメ塗り拡大",
            Self::UpscalePixelArt => "ドット絵拡大",
            Self::CrtSimple => "CRT シンプル（控えめ）",
            Self::CrtFull => "CRT フル（歪み+強グロー）",
            Self::CrtArcade => "CRT アーケード（高コントラスト）",
            Self::GameBoy => "GameBoy（緑4階調）",
            Self::Pc98 => "PC-98（16色・適応）",
            Self::Famicom => "ファミコン（52色・固定）",
            Self::Msx2Plus => "MSX2+（256色・GRB）",
            Self::MegaDrive => "メガドライブ（61色・9bit）",
            Self::GameGear => "ゲームギア（32色・12bit）",
            Self::Sfc => "スーパーファミコン（256色・15bit）",
            Self::Dither1bit => "1bit ディザ",
            Self::ComboFamicomCrt => "CRT × ファミコン",
            Self::ComboPc98Crt => "CRT × PC-98",
            Self::ComboMsx2PlusCrt => "CRT × MSX2+",
            Self::ComboMegaDriveCrt => "CRT × メガドライブ",
            Self::ComboSfcCrt => "CRT × スーパーファミコン",
            Self::Sepia => "セピア",
            Self::MonoNeutral => "モノクロ（ニュートラル）",
            Self::MonoCool => "モノクロ（冷調）",
            Self::MonoWarm => "モノクロ（暖調）",
            Self::TealOrange => "Teal & Orange（シネマ調）",
            Self::KodakPortra => "Kodak Portra 風",
            Self::FujiVelvia => "Fuji Velvia 風",
            Self::BleachBypass => "ブリーチバイパス",
            Self::CrossProcess => "クロスプロセス",
            Self::Vintage => "ビンテージ / 褪色",
            Self::WarmTone => "暖色調",
            Self::CoolTone => "寒色調",
            Self::FilmGrain => "フィルムグレイン",
            Self::Vignette => "ビネット（周辺減光）",
            Self::LightLeak => "ライトリーク",
            Self::SoftFocus => "ソフトフォーカス",
            Self::Halftone => "ハーフトーン（漫画風）",
            Self::OilPaint => "オイルペイント風",
            Self::Sketch => "スケッチ風",
            Self::PseudoColor4 => "疑似カラー（4色刷り）",
            Self::PseudoColorSkin => "疑似カラー（肌色）",
            Self::Sharpen => "シャープ化",
        }
    }

    /// 画素を書き換えるか。`false` は本体の描画時にだけ効く (拡大方法の選択)。
    pub fn rewrites_pixels(self) -> bool {
        !matches!(
            self,
            Self::None
                | Self::Nearest
                | Self::UpscaleSharp
                | Self::UpscaleAnime
                | Self::UpscalePixelArt
        )
    }

    /// NEAREST サンプラーでテクスチャを作るべきか。
    /// `Nearest` プリセットのみ NEAREST を使う (ユーザーが「補間なし」を明示的に選んだ場合)。
    /// CRT はアナログ感を出すために LINEAR を使う (縮小時のモアレも防げる)。
    /// 減色系も LINEAR (画面スケールでディザドットを滑らかに表示)。
    pub fn needs_nearest_sampler(self) -> bool {
        matches!(self, Self::Nearest)
    }
}

/// AI アップスケールモデル UI メニューの項目一覧を返す。
///
/// ラジオボタン / キーサイクルの描画・遷移に使う (ラベル, モデルキー) の組。
/// 先頭 2 項目 (なし / 自動) は `ModelKind` に無い仮想エントリ。
/// それ以降は [`crate::ai::ModelKind::upscale_models`] から自動生成して
/// モデル定義側との二重管理を避ける。
pub fn upscale_menu_items() -> Vec<(&'static str, Option<&'static str>)> {
    let mut items: Vec<(&'static str, Option<&'static str>)> =
        vec![("なし", None), ("自動 (画像タイプ判別)", Some("auto"))];
    for kind in crate::ai::ModelKind::upscale_models() {
        items.push((kind.display_label(), Some(kind.as_str())));
    }
    items
}

/// Extra models can be selected and saved in Light mode, independently of execution.
pub fn upscale_model_selectable_in_mode(
    mode: crate::settings::AiFeatureMode,
    kind: impl Into<crate::ai::model_catalog::UpscaleModelRef>,
) -> bool {
    let kind = match kind.into() {
        crate::ai::model_catalog::UpscaleModelRef::Builtin(kind) => kind,
        crate::ai::model_catalog::UpscaleModelRef::User(_) => {
            return mode != crate::settings::AiFeatureMode::Disabled;
        }
    };
    mode.allows_upscale_model(kind)
        || (mode == crate::settings::AiFeatureMode::Light
            && crate::ai::model_catalog::builtin(kind).is_some_and(|entry| {
                matches!(
                    entry.location,
                    crate::ai::model_catalog::ModelLocation::HqPackExtra(_)
                )
            }))
}

/// Selection can be saved in Light mode; execution remains HighQuality-only.
pub fn upscale_model_mode_guidance(
    mode: crate::settings::AiFeatureMode,
    value: Option<&str>,
) -> Option<&'static str> {
    if matches!(
        crate::ai::model_catalog::UpscaleModelRef::from_saved(value?),
        Some(crate::ai::model_catalog::UpscaleModelRef::User(_))
    ) {
        return (mode == crate::settings::AiFeatureMode::Light)
            .then_some("このモデルは高画質モードで使えます");
    }
    let kind = crate::ai::ModelKind::from_str(value?)?;
    (upscale_model_selectable_in_mode(mode, kind) && !mode.allows_upscale_model(kind))
        .then_some("このモデルは高画質モードで使えます")
}

/// AI 無効時は「なし」だけ。旧5本のモード別の見え方は維持し、追加モデルは軽量でも出す。
pub fn upscale_menu_items_for_mode(
    mode: crate::settings::AiFeatureMode,
) -> Vec<(&'static str, Option<&'static str>)> {
    let mut items: Vec<(&'static str, Option<&'static str>)> = vec![("なし", None)];
    if matches!(mode, crate::settings::AiFeatureMode::Disabled) {
        return items;
    }
    items.push(("自動 (画像タイプ判別)", Some("auto")));
    for kind in crate::ai::ModelKind::upscale_models() {
        if upscale_model_selectable_in_mode(mode, *kind) {
            items.push((kind.display_label(), Some(kind.as_str())));
        }
    }
    items
}

/// アップスケールモデルキーから表示ラベルを取得する。
pub fn upscale_model_label(key: Option<&str>) -> &'static str {
    upscale_menu_items()
        .into_iter()
        .find(|(_, k)| *k == key)
        .map(|(label, _)| label)
        .unwrap_or("不明")
}

/// Shared dynamic table for panel, U/Shift+U, ring and Remote. Saved values
/// remain the released strings, while names belong to the current definitions.
pub fn upscale_menu_items_for_selection(
    mode: crate::settings::AiFeatureMode,
    slots: &crate::ai::upscale_slots::UpscaleSelectSlots,
) -> Vec<(String, Option<&'static str>)> {
    let mut items: Vec<_> = upscale_menu_items_for_mode(mode)
        .into_iter()
        .map(|(label, key)| (label.to_owned(), key))
        .collect();
    if mode != crate::settings::AiFeatureMode::Disabled {
        let used = slots.iter().enumerate().filter_map(|(index, slot)| {
            Some((
                slot.as_ref()?.label(index as u8 + 1),
                Some(crate::ai::upscale_slots::SELECT_SLOT_KEYS[index]),
            ))
        });
        items.splice(2..2, used);
    }
    items
}

pub fn upscale_selection_label(
    key: Option<&str>,
    slots: &crate::ai::upscale_slots::UpscaleSelectSlots,
) -> String {
    if let crate::ai::upscale_selection::UpscaleRequest::SelectSlot(number) =
        crate::ai::upscale_selection::UpscaleRequest::from_saved(key)
    {
        return slots[usize::from(number) - 1]
            .as_ref()
            .map_or_else(|| format!("選択 {number}"), |slot| slot.label(number));
    }
    upscale_model_label(key).to_owned()
}

/// User metadata is copied from the process owner at the same UI admission boundary.
pub fn upscale_menu_items_with_users(
    mode: crate::settings::AiFeatureMode,
    slots: &crate::ai::upscale_slots::UpscaleSelectSlots,
    users: &[(String, String, bool)],
) -> Vec<(String, Option<String>)> {
    let mut items: Vec<_> = upscale_menu_items_for_selection(mode, slots)
        .into_iter()
        .map(|(label, key)| (label, key.map(str::to_owned)))
        .collect();
    if mode != crate::settings::AiFeatureMode::Disabled {
        items.extend(
            users
                .iter()
                .map(|(key, label, _)| (label.clone(), Some(key.clone()))),
        );
    }
    items
}

pub fn upscale_selection_label_with_users(
    key: Option<&str>,
    slots: &crate::ai::upscale_slots::UpscaleSelectSlots,
    users: &[(String, String, bool)],
) -> String {
    if let Some(label) = users
        .iter()
        .find_map(|(id, label, _)| (Some(id.as_str()) == key).then_some(label))
    {
        return label.clone();
    }
    if key.is_some_and(|key| key.starts_with("user:")) {
        return "登録されていないモデル".to_owned();
    }
    upscale_selection_label(key, slots)
}

#[cfg(test)]
mod upscale_slot_menu_tests {
    use super::*;

    #[test]
    fn upscale_slot_menu_order_skips_empty_slots_and_keeps_released_models() {
        use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
        let slot = UpscaleSelectSlot {
            name: "写真".into(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 2048,
                at_least: None,
                below: None,
            },
        };
        let slots = [Some(slot.clone()), None, Some(slot), None, None];
        for mode in [
            crate::settings::AiFeatureMode::Light,
            crate::settings::AiFeatureMode::HighQuality,
        ] {
            let menu = upscale_menu_items_for_selection(mode, &slots);
            assert_eq!(menu[0].1, None);
            assert_eq!(menu[1].1, Some("auto"));
            assert_eq!(menu[2].1, Some("select:1"));
            assert_eq!(menu[3].1, Some("select:3"));
            assert!(menu[2].0.contains("写真"));
            assert_eq!(
                menu[4..].iter().map(|item| item.1).collect::<Vec<_>>(),
                upscale_menu_items_for_mode(mode)[2..]
                    .iter()
                    .map(|item| item.1)
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(
            upscale_menu_items_for_selection(crate::settings::AiFeatureMode::Disabled, &slots)
                .len(),
            1
        );
    }
}

/// ログ用の色調サマリ。`{:?}` は AI / カラー化 / ポストフィルタまで含んで長いので、
/// スコープ間の値の食い違いを追うのに要る色調 8 項目だけを 1 行に畳む。
pub fn color_log_summary(p: &AdjustParams) -> mimageviewer_safe_log::SafeText {
    crate::safe_format!(
        "b={:.1} c={:.1} g={:.2} s={:.1} t={:.1} lv={}..{}/{:.2}",
        p.brightness,
        p.contrast,
        p.gamma,
        p.saturation,
        p.temperature,
        p.black_point,
        p.white_point,
        p.midtone
    )
}

/// 画像補正パラメータ。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "AdjustParamsWire", into = "AdjustParamsWire")]
pub struct AdjustParams {
    pub brightness: f32,  // -100..+100
    pub contrast: f32,    // -100..+100
    pub gamma: f32,       // 0.2..5.0
    pub saturation: f32,  // -100..+100
    pub temperature: f32, // -100..+100
    pub black_point: u8,  // 0..255
    pub white_point: u8,  // 0..255
    pub midtone: f32,     // 0.1..10.0
    pub auto_mode: Option<AutoMode>,
    /// AI アップスケールモデル。None = off, Some("auto") = 自動判別
    pub upscale_model: Option<String>,
    /// MangaJaNai overlay. Unknown values are retained but do not enable it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manga_upscale: Option<String>,
    /// Monochrome admission tolerance, independent of colorize (1..=64).
    #[serde(default = "default_manga_mono_tolerance")]
    pub manga_mono_tolerance: u8,
    /// MangaJaNai input levels strength (0..=100); zero preserves RGB.
    #[serde(default = "default_manga_levels_strength")]
    pub manga_levels_strength: u8,
    /// AI デノイズモデル。None = off
    #[serde(default)]
    pub denoise_model: Option<String>,
    /// ポストフィルタ (レトロ系表示エフェクト)。デフォルト = None
    #[serde(default)]
    pub post_filter: PostFilter,
    /// デコード後の見た目に適用する Creative 3D LUT。入力色空間変換には使わない。
    /// サムネイルには反映せず、最終表示・コピー・書き出しの final pixels にだけ適用する。
    #[serde(default)]
    pub creative_lut: crate::creative_lut::CreativeLutSelection,
    /// モノクロ系画像の専用カラー化。最終 AI / スマートシャープ後、
    /// `post_filter` 前に適用する。サムネイルには反映しない。
    #[serde(default)]
    pub colorize: crate::colorize::ColorizeParams,
    /// 最終表示段スマートシャープの強度。0 = OFF, 1..=100。
    /// サムネイルには反映せず、フルスクリーン最終表示・コピー・書き出しの final pixels に
    /// だけ掛かる (docs/archive/editing/final-smart-sharpen-plan.md)。色調補正 → final AI の後、
    /// post_filter の前に適用される。
    ///
    /// AI アップスケールが実行された合成には**常に掛けない** (固定動作、設定なし)。
    /// アップスケールモデルの出力は既に輪郭強調済みのことが多く、二重シャープで
    /// 見た目が悪化しやすいため。判定は「設定が AI ON か」ではなく「この合成が実際に
    /// アップスケール出力 (サイズの変わった AI 結果) を採用したか」で行うので、
    /// デノイズのみ・サイズ上限スキップのページには通常どおり掛かる
    /// (`effective_smart_sharpen`)。当初はチェックボックスで切替可能にしていたが、
    /// 「強度 0 のとき意味を持たないフラグが個別設定として残る」問題が UX と両立
    /// できず、固定動作に変更した (2026-06-10 ユーザー判断)。
    #[serde(default)]
    pub smart_sharpen: u8,
}

impl Default for AdjustParams {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 0.0,
            gamma: 1.0,
            saturation: 0.0,
            temperature: 0.0,
            black_point: 0,
            white_point: 255,
            midtone: 1.0,
            auto_mode: None,
            upscale_model: None,
            manga_upscale: None,
            manga_mono_tolerance: default_manga_mono_tolerance(),
            manga_levels_strength: default_manga_levels_strength(),
            denoise_model: None,
            post_filter: PostFilter::None,
            creative_lut: crate::creative_lut::CreativeLutSelection::default(),
            colorize: crate::colorize::ColorizeParams::default(),
            smart_sharpen: 0,
        }
    }
}

/// `AdjustParams` の後方互換デコード用 wire 表現。
///
/// 旧 `post_filter = pseudo_color*` は新しいカラー化へ正規化する。旧設定の見た目を
/// 変えないため、移行時だけ適用対象を「すべての画像」にする。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct AdjustParamsWire {
    brightness: f32,
    contrast: f32,
    gamma: f32,
    saturation: f32,
    temperature: f32,
    black_point: u8,
    white_point: u8,
    midtone: f32,
    auto_mode: Option<AutoMode>,
    upscale_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    manga_upscale: Option<String>,
    #[serde(skip_serializing_if = "is_default_manga_mono_tolerance")]
    manga_mono_tolerance: u8,
    #[serde(skip_serializing_if = "is_default_manga_levels_strength")]
    manga_levels_strength: u8,
    denoise_model: Option<String>,
    post_filter: PostFilter,
    creative_lut: crate::creative_lut::CreativeLutSelection,
    colorize: crate::colorize::ColorizeParams,
    smart_sharpen: u8,
}

pub const fn default_manga_mono_tolerance() -> u8 {
    12
}

fn is_default_manga_mono_tolerance(value: &u8) -> bool {
    *value == default_manga_mono_tolerance()
}

pub const fn default_manga_levels_strength() -> u8 {
    100
}

fn is_default_manga_levels_strength(value: &u8) -> bool {
    *value == default_manga_levels_strength()
}

// Inactive manga settings must not turn an unchanged page into an override.
impl PartialEq for AdjustParams {
    fn eq(&self, other: &Self) -> bool {
        self.brightness == other.brightness
            && self.contrast == other.contrast
            && self.gamma == other.gamma
            && self.saturation == other.saturation
            && self.temperature == other.temperature
            && self.black_point == other.black_point
            && self.white_point == other.white_point
            && self.midtone == other.midtone
            && self.auto_mode == other.auto_mode
            && self.upscale_model == other.upscale_model
            && self.manga_upscale == other.manga_upscale
            && self.denoise_model == other.denoise_model
            && self.post_filter == other.post_filter
            && self.creative_lut == other.creative_lut
            && self.colorize == other.colorize
            && self.smart_sharpen == other.smart_sharpen
            && self.effective_manga_levels_strength() == other.effective_manga_levels_strength()
            && (self.manga_upscale.is_none()
                || self.manga_mono_tolerance == other.manga_mono_tolerance)
    }
}

impl From<AdjustParams> for AdjustParamsWire {
    fn from(params: AdjustParams) -> Self {
        let manga_levels_strength = params
            .effective_manga_levels_strength()
            .unwrap_or_else(default_manga_levels_strength);
        let manga_mono_tolerance = if params.manga_upscale.is_some() {
            params.manga_mono_tolerance.clamp(1, 64)
        } else {
            default_manga_mono_tolerance()
        };
        Self {
            brightness: params.brightness,
            contrast: params.contrast,
            gamma: params.gamma,
            saturation: params.saturation,
            temperature: params.temperature,
            black_point: params.black_point,
            white_point: params.white_point,
            midtone: params.midtone,
            auto_mode: params.auto_mode,
            upscale_model: params.upscale_model,
            manga_upscale: params.manga_upscale,
            denoise_model: params.denoise_model,
            post_filter: params.post_filter,
            creative_lut: params.creative_lut,
            colorize: params.colorize,
            smart_sharpen: params.smart_sharpen,
            // Keep the exact released JSON stream when no overlay is selected.
            manga_mono_tolerance,
            manga_levels_strength,
        }
    }
}

impl Default for AdjustParamsWire {
    fn default() -> Self {
        let params = AdjustParams::default();
        Self {
            brightness: params.brightness,
            contrast: params.contrast,
            gamma: params.gamma,
            saturation: params.saturation,
            temperature: params.temperature,
            black_point: params.black_point,
            white_point: params.white_point,
            midtone: params.midtone,
            auto_mode: params.auto_mode,
            upscale_model: params.upscale_model,
            manga_mono_tolerance: params.manga_mono_tolerance,
            manga_levels_strength: params.manga_levels_strength,
            manga_upscale: params.manga_upscale,
            denoise_model: params.denoise_model,
            post_filter: params.post_filter,
            creative_lut: params.creative_lut,
            colorize: params.colorize,
            smart_sharpen: params.smart_sharpen,
        }
    }
}

impl From<AdjustParamsWire> for AdjustParams {
    fn from(wire: AdjustParamsWire) -> Self {
        let mut colorize = wire.colorize;
        let post_filter = match wire.post_filter {
            PostFilter::PseudoColor4 => {
                if !colorize.is_enabled() {
                    colorize = crate::colorize::ColorizeParams::legacy_all_images(
                        crate::colorize::ColorizePalette::Legacy4Color,
                    );
                }
                PostFilter::None
            }
            PostFilter::PseudoColorSkin => {
                if !colorize.is_enabled() {
                    colorize = crate::colorize::ColorizeParams::legacy_all_images(
                        crate::colorize::ColorizePalette::LegacySkin,
                    );
                }
                PostFilter::None
            }
            other => other,
        };
        colorize.sanitize();
        let mut creative_lut = wire.creative_lut;
        creative_lut.sanitize();
        Self {
            brightness: wire.brightness,
            contrast: wire.contrast,
            gamma: wire.gamma,
            saturation: wire.saturation,
            temperature: wire.temperature,
            black_point: wire.black_point,
            white_point: wire.white_point,
            midtone: wire.midtone,
            auto_mode: wire.auto_mode,
            upscale_model: wire.upscale_model,
            manga_upscale: wire.manga_upscale,
            manga_mono_tolerance: wire.manga_mono_tolerance.clamp(1, 64),
            manga_levels_strength: wire.manga_levels_strength.min(100),
            denoise_model: wire.denoise_model,
            post_filter,
            creative_lut,
            colorize,
            smart_sharpen: wire.smart_sharpen.min(100),
        }
    }
}

impl AdjustParams {
    /// すべてのパラメータがデフォルト値 (無補正かつ post-filter / シャープ化無し) か。
    pub fn is_identity(&self) -> bool {
        self.is_color_identity()
            && self.post_filter == PostFilter::None
            && self.creative_lut.is_identity()
            && !self.colorize.is_enabled()
            && self.smart_sharpen == 0
    }

    /// 色調パラメータのみ無補正か (post-filter は問わない)。
    /// 消しゴム / 分析モードで post-filter をバイパスするときの早期 return 判定に使う。
    pub fn is_color_identity(&self) -> bool {
        self.brightness == 0.0
            && self.contrast == 0.0
            && self.gamma == 1.0
            && self.saturation == 0.0
            && self.temperature == 0.0
            && self.black_point == 0
            && self.white_point == 255
            && self.midtone == 1.0
            && self.auto_mode.is_none()
    }

    pub fn needs_upscale(&self) -> bool {
        self.upscale_model.is_some() || self.manga_overlay().is_some()
    }

    pub fn manga_overlay(&self) -> Option<crate::ai::upscale_selection::MangaOverlay> {
        self.manga_upscale
            .as_deref()
            .and_then(crate::ai::upscale_selection::MangaOverlay::parse)
    }
    /// Only Mono admission consumes this setting. Cache keys ignore dormant values.
    pub(crate) fn effective_manga_mono_tolerance(&self) -> Option<u8> {
        self.manga_overlay()
            .filter(|overlay| overlay.scope == crate::ai::upscale_selection::MangaScope::Mono)
            .map(|_| self.manga_mono_tolerance.clamp(1, 64))
    }

    /// Both valid overlay scopes consume levels; absent/unknown overlays leave it dormant.
    pub(crate) fn effective_manga_levels_strength(&self) -> Option<u8> {
        self.manga_overlay()
            .map(|_| self.manga_levels_strength.min(100))
    }

    pub(crate) fn output_cache_params(&self) -> std::borrow::Cow<'_, Self> {
        let tolerance = self
            .effective_manga_mono_tolerance()
            .unwrap_or_else(default_manga_mono_tolerance);
        let strength = self
            .effective_manga_levels_strength()
            .unwrap_or_else(default_manga_levels_strength);
        if tolerance == self.manga_mono_tolerance && strength == self.manga_levels_strength {
            std::borrow::Cow::Borrowed(self)
        } else {
            let mut params = self.clone();
            params.manga_mono_tolerance = tolerance;
            params.manga_levels_strength = strength;
            std::borrow::Cow::Owned(params)
        }
    }

    pub(crate) fn output_settings_eq(&self, other: &Self) -> bool {
        self.output_cache_params().as_ref() == other.output_cache_params().as_ref()
    }

    pub fn needs_denoise(&self) -> bool {
        self.denoise_model.is_some()
    }

    /// ページ個別設定として保存する価値がないか (= identity かつ AI も使わない)。
    /// true のときは DB から該当行を削除する / 個別設定を作らないで済む。
    pub fn is_removable(&self) -> bool {
        self.is_identity()
            && !self.needs_upscale()
            && !self.needs_denoise()
            && self.manga_upscale.is_none()
    }

    /// AI 設定 (upscale/denoise) が other と同じか。
    /// 色調パラメータのみ変わった場合に AI キャッシュを保持するための比較。
    pub fn ai_settings_eq(&self, other: &Self) -> bool {
        self.upscale_model == other.upscale_model
            && self.manga_upscale == other.manga_upscale
            && self.effective_manga_mono_tolerance() == other.effective_manga_mono_tolerance()
            && self.effective_manga_levels_strength() == other.effective_manga_levels_strength()
            && self.denoise_model == other.denoise_model
    }

    /// 色調設定 (サムネ補正に乗る brightness..midtone + auto_mode) が other と同じか。
    /// `thumb_adjust_tex` の無効化要否判定に使う。post_filter / smart_sharpen / AI は
    /// サムネに乗らないため比較対象外。
    pub fn color_settings_eq(&self, other: &Self) -> bool {
        self.brightness == other.brightness
            && self.contrast == other.contrast
            && self.gamma == other.gamma
            && self.saturation == other.saturation
            && self.temperature == other.temperature
            && self.black_point == other.black_point
            && self.white_point == other.white_point
            && self.midtone == other.midtone
            && self.auto_mode == other.auto_mode
    }

    /// other との差分が final 専用フィールド
    /// (`post_filter` / `creative_lut` / `colorize` / `smart_sharpen`)
    /// のみ (または差分なし) か。
    /// これらは final pipeline の final AI より後段にしか効かないので、変更時に
    /// final AI cache を保持したまま再合成だけで済ませられる
    /// (`App::clear_final_stage_only_caches`)。final 専用フィールドを増やしたら
    /// この probe にも追加すること。
    pub fn differs_only_in_final_stage(&self, other: &Self) -> bool {
        let mut probe = self.clone();
        probe.post_filter = other.post_filter;
        probe.creative_lut = other.creative_lut.clone();
        probe.colorize = other.colorize.clone();
        probe.smart_sharpen = other.smart_sharpen;
        probe.output_settings_eq(other)
    }

    /// other との差分が、AI 着色の推論入力 (色調補正より前の編集結果) より後段の項目
    /// (色調 + final 専用) だけか。推論をやり直さないので、着色済みの final composite を
    /// 推論結果の供給元として残せる。final AI の入力は色調を含むため、final AI の
    /// 保持には使わない (`differs_only_in_final_stage` を使う)。モデル・タグの一致は
    /// `AiColorizeConditions` が見る。ここに無い項目の差分は「残さない」になる。
    pub fn differs_only_after_colorize_input(&self, other: &Self) -> bool {
        let mut probe = self.clone();
        probe.brightness = other.brightness;
        probe.contrast = other.contrast;
        probe.gamma = other.gamma;
        probe.saturation = other.saturation;
        probe.temperature = other.temperature;
        probe.black_point = other.black_point;
        probe.white_point = other.white_point;
        probe.midtone = other.midtone;
        probe.auto_mode = other.auto_mode;
        probe.differs_only_in_final_stage(other)
    }

    /// 最終合成で実際に使うシャープ化強度を解決する。
    /// `output_is_ai_upscaled` = 合成ベースが AI アップスケール出力 (元よりサイズの
    /// 大きい AI 結果) のとき true。アップスケール出力には常に 0 (= スキップ、
    /// 固定動作)。デノイズのみ・サイズ上限スキップには通常どおり強度を返す。
    pub fn effective_smart_sharpen(&self, output_is_ai_upscaled: bool) -> u8 {
        if output_is_ai_upscaled {
            0
        } else {
            self.smart_sharpen
        }
    }

    pub fn upscale_request(&self) -> crate::ai::upscale_selection::UpscaleRequest {
        crate::ai::upscale_selection::UpscaleRequest::from_saved(self.upscale_model.as_deref())
    }

    pub fn denoise_model_kind(&self) -> Option<crate::ai::ModelKind> {
        self.denoise_model
            .as_deref()
            .and_then(crate::ai::ModelKind::from_str)
    }
}

/// 保存スロット (10 個)。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresetSlot {
    pub name: String,
    pub params: AdjustParams,
}

/// 保存スロット 10 個のコンテナ。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresetSlots {
    pub slots: [Option<PresetSlot>; 10],
}

impl Default for PresetSlots {
    fn default() -> Self {
        Self {
            slots: Default::default(),
        }
    }
}

/// スロットインデックス (0-9) → 表示用キーラベル ("1"-"9", "0")
pub fn slot_key_label(slot_idx: usize) -> mimageviewer_safe_log::SafeText {
    let number = if slot_idx == 9 { 0 } else { slot_idx + 1 };
    crate::safe_format!("{number}")
}

// ── 画像処理 ────────────────────────────────────────────────────

/// ピクセルの輝度 (ITU-R BT.601 整数近似)。
#[inline]
fn pixel_lum(c: &egui::Color32) -> u8 {
    ((c.r() as u32 * 77 + c.g() as u32 * 150 + c.b() as u32 * 29) >> 8) as u8
}

/// ピクセルの相対輝度 0..1 (ITU-R BT.601 厳密)。
/// 微細な閾値比較 (bloom, 1bit dither 等) で誤差を出したくないときに使う。
#[inline]
pub fn pixel_lum_f32(c: egui::Color32) -> f32 {
    (c.r() as f32 * 0.299 + c.g() as f32 * 0.587 + c.b() as f32 * 0.114) / 255.0
}

// ── 最終表示段スマートシャープ ─────────────────────────────────

/// 強度スライダー (0..=100) → `SmartSharpenParams` の補間アンカー。
/// (strength, amount, radius_px, edge_threshold, halo_suppression)。
/// strength 0 のアンカーは 1..25 の補間起点 (amount のみ 0 へ漸減) で、
/// strength == 0 自体は OFF (`smart_sharpen_params_for_strength` が None)。
/// 数値の出所は docs/archive/editing/final-smart-sharpen-plan.md の内部パラメータ案 (当初は
/// 30/60/100 に配置)。最大 100 が控えめだったため、未リリースのうちに
/// 旧アンカーを 25/50/75 へ詰めて 100 = 計算式上限 (amount 2.0 / 半径 3.0、
/// `apply_smart_sharpen_rgba` の clamp 値) まで拡張した (2026-06-10 ユーザー要望。
/// 0-255 案は「255 基準は画素値そのものを表す黒点/白点専用」のため不採用)。
/// ハロー抑制は高強度側でも高く保つ (緩めるとフチ浮きが復活してアンシャープ
/// マスクとの差別化が消えるため)。
const SMART_SHARPEN_ANCHORS: [(f32, f32, f32, f32, f32); 5] = [
    (0.0, 0.0, 0.80, 0.06, 0.45),
    (25.0, 0.40, 0.80, 0.06, 0.45),
    (50.0, 0.80, 1.20, 0.08, 0.60),
    (75.0, 1.25, 1.60, 0.11, 0.78),
    (100.0, 2.0, 3.0, 0.12, 0.80),
];

/// 1 本スライダーの強度 (0..=100) からスマートシャープの内部パラメータを生成する。
/// 0 は OFF (None)。アンカー間は線形補間。100 超は 100 として扱う。
pub fn smart_sharpen_params_for_strength(
    strength: u8,
) -> Option<local_adjust_core::SmartSharpenParams> {
    if strength == 0 {
        return None;
    }
    let s = strength.min(100) as f32;
    let mut lo = SMART_SHARPEN_ANCHORS[0];
    let mut hi = SMART_SHARPEN_ANCHORS[SMART_SHARPEN_ANCHORS.len() - 1];
    for pair in SMART_SHARPEN_ANCHORS.windows(2) {
        if s >= pair[0].0 && s <= pair[1].0 {
            lo = pair[0];
            hi = pair[1];
            break;
        }
    }
    let t = if hi.0 > lo.0 {
        (s - lo.0) / (hi.0 - lo.0)
    } else {
        0.0
    };
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    Some(local_adjust_core::SmartSharpenParams {
        amount: lerp(lo.1, hi.1),
        radius_px: lerp(lo.2, hi.2),
        edge_threshold: lerp(lo.3, hi.3),
        halo_suppression: lerp(lo.4, hi.4),
    })
}

/// 最終表示段スマートシャープを適用する。
///
/// final pipeline (色調補正 → final AI → **ここ** → post_filter) 専用で、
/// サムネイル経路 (`apply_adjustments_fast`) には乗せない。
/// premultiplied の `ColorImage` を unmultiplied RGBA に展開してから処理し、
/// alpha は不変のまま再 premultiply して戻す (= 透明部の hidden RGB を作らない)。
pub fn apply_final_smart_sharpen(src: &egui::ColorImage, strength: u8) -> egui::ColorImage {
    let Some(params) = smart_sharpen_params_for_strength(strength) else {
        return src.clone();
    };
    let [w, h] = src.resolution();
    if w == 0 || h == 0 {
        return src.clone();
    }
    let rgba = crate::capture::color_image_to_rgba(src);
    let sharpened = local_adjust_core::apply_smart_sharpen_rgba(&rgba, w, h, &params);
    egui::ColorImage::from_rgba_unmultiplied([w, h], &sharpened)
}

/// フルサイズ画像に全補正を適用する (テスト用)。
pub fn apply_adjustments(src: &egui::ColorImage, params: &AdjustParams) -> egui::ColorImage {
    apply_adjustments_fast(src, params)
}

/// 色調補正を適用する。
/// 可能な場合は u8→u8 LUT で f32 変換を省略し高速処理する。
pub fn apply_adjustments_fast(src: &egui::ColorImage, params: &AdjustParams) -> egui::ColorImage {
    let [w, h] = src.resolution();
    let effective = resolve_auto_mode(src, params);

    // 色温度ゼロなら u8 LUT 高速パス
    if effective.temperature == 0.0 {
        return apply_pipeline_u8_lut(src, &effective);
    }

    // 色温度ありは f32 パイプライン
    let mut buf = pixels_to_f32(src);
    apply_color_pipeline(&mut buf, &effective);
    f32_to_image(src, buf, w, h)
}

/// levels + gamma + brightness/contrast を統合した u8 LUT を生成する。
fn build_u8_lut(params: &AdjustParams) -> [u8; 256] {
    let bp = params.black_point as f32;
    let range = (params.white_point as f32 - bp).max(1.0);
    let inv_midtone = 1.0 / params.midtone;
    let inv_gamma = 1.0 / params.gamma;
    let bc_factor = (259.0 * (params.contrast + 255.0)) / (255.0 * (259.0 - params.contrast));
    let bright_add = params.brightness * 2.55;
    let needs_levels =
        params.black_point != 0 || params.white_point != 255 || params.midtone != 1.0;
    let needs_gamma = (params.gamma - 1.0).abs() >= 0.001;
    let needs_bc = params.brightness != 0.0 || params.contrast != 0.0;

    let mut lut = [0u8; 256];
    for i in 0..256 {
        let mut v = i as f32;
        if needs_levels {
            v = ((v - bp) / range).clamp(0.0, 1.0).powf(inv_midtone) * 255.0;
        }
        if needs_gamma {
            v = (v / 255.0).clamp(0.0, 1.0).powf(inv_gamma) * 255.0;
        }
        if needs_bc {
            v = bc_factor * (v - 128.0) + 128.0 + bright_add;
        }
        lut[i] = v.clamp(0.0, 255.0) as u8;
    }
    lut
}

/// u8→u8 LUT で全パイプラインを処理する高速パス。
fn apply_pipeline_u8_lut(src: &egui::ColorImage, params: &AdjustParams) -> egui::ColorImage {
    let [w, h] = src.resolution();
    let lut = build_u8_lut(params);
    let full_desat = params.saturation == -100.0;
    let has_sat = params.saturation != 0.0;
    let sat_factor = 1.0 + params.saturation / 100.0;

    let pixels: Vec<egui::Color32> = src
        .pixels()
        .iter()
        .map(|c| {
            // Color32 は premultiplied 格納。元のアルファを保持するため unmultiplied 経由で再構築する。
            let [_, _, _, a] = c.to_srgba_unmultiplied();
            let r = lut[c.r() as usize];
            let g = lut[c.g() as usize];
            let b = lut[c.b() as usize];

            let (nr, ng, nb) = if full_desat {
                let lum = pixel_lum(&egui::Color32::from_rgb(r, g, b));
                (lum, lum, lum)
            } else if has_sat {
                let (r01, g01, b01) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
                let max = r01.max(g01).max(b01);
                let min = r01.min(g01).min(b01);
                let lum = (max + min) * 0.5;
                if (max - min).abs() < 1e-6 {
                    (r, g, b)
                } else {
                    (
                        ((lum + (r01 - lum) * sat_factor) * 255.0).clamp(0.0, 255.0) as u8,
                        ((lum + (g01 - lum) * sat_factor) * 255.0).clamp(0.0, 255.0) as u8,
                        ((lum + (b01 - lum) * sat_factor) * 255.0).clamp(0.0, 255.0) as u8,
                    )
                }
            } else {
                (r, g, b)
            };
            egui::Color32::from_rgba_unmultiplied(nr, ng, nb, a)
        })
        .collect();

    egui::ColorImage::new([w, h], pixels)
}

fn pixels_to_f32(src: &egui::ColorImage) -> Vec<[f32; 3]> {
    src.pixels()
        .iter()
        .map(|c| [c.r() as f32, c.g() as f32, c.b() as f32])
        .collect()
}

fn f32_to_image(
    src: &egui::ColorImage,
    buf: Vec<[f32; 3]>,
    w: usize,
    h: usize,
) -> egui::ColorImage {
    let pixels = buf
        .iter()
        .zip(src.pixels().iter())
        .map(|([r, g, b], c)| {
            let [_, _, _, a] = c.to_srgba_unmultiplied();
            egui::Color32::from_rgba_unmultiplied(
                r.clamp(0.0, 255.0) as u8,
                g.clamp(0.0, 255.0) as u8,
                b.clamp(0.0, 255.0) as u8,
                a,
            )
        })
        .collect();
    egui::ColorImage::new([w, h], pixels)
}

/// f32 パイプライン (色温度ありの場合に使用)。
fn apply_color_pipeline(buf: &mut Vec<[f32; 3]>, params: &AdjustParams) {
    let needs_levels =
        params.black_point != 0 || params.white_point != 255 || params.midtone != 1.0;
    let needs_gamma = (params.gamma - 1.0).abs() >= 0.001;
    if needs_levels || needs_gamma {
        // levels + gamma を f32 LUT で処理
        let bp = params.black_point as f32;
        let range = (params.white_point as f32 - bp).max(1.0);
        let inv_midtone = 1.0 / params.midtone;
        let inv_gamma = 1.0 / params.gamma;
        let mut lut = [0.0_f32; 256];
        for i in 0..256 {
            let mut v = i as f32;
            if needs_levels {
                v = ((v - bp) / range).clamp(0.0, 1.0).powf(inv_midtone) * 255.0;
            }
            if needs_gamma {
                v = (v / 255.0).clamp(0.0, 1.0).powf(inv_gamma) * 255.0;
            }
            lut[i] = v;
        }
        for px in buf.iter_mut() {
            for ch in px.iter_mut() {
                *ch = lut[(*ch).clamp(0.0, 255.0) as u8 as usize];
            }
        }
    }
    apply_brightness_contrast(buf, params.brightness, params.contrast);
    if params.saturation == -100.0 {
        for px in buf.iter_mut() {
            let lum = px[0] * 0.299 + px[1] * 0.587 + px[2] * 0.114;
            *px = [lum, lum, lum];
        }
    } else if params.saturation != 0.0 {
        apply_saturation(buf, params.saturation);
    }
    apply_temperature(buf, params.temperature);
}

// ── 内部処理関数 ────────────────────────────────────────────────

/// 輝度ヒストグラムを構築する。大きな画像では LCG ランダムサンプリングで高速化。
/// 戻り値: (histogram[256], sample_count)
fn build_luma_histogram(pixels: &[egui::Color32]) -> ([u64; 256], u64) {
    let mut hist = [0u64; 256];
    let n = pixels.len();
    if n <= HISTOGRAM_SAMPLE_LIMIT {
        for c in pixels {
            hist[pixel_lum(c) as usize] += 1;
        }
        (hist, n as u64)
    } else {
        // LCG ランダムサンプリング (Vec 割り当てなし)
        let m = n as u64;
        let a: u64 = 6364136223846793005;
        let c: u64 = 1442695040888963407;
        let mut x: u64 = 42;
        let sample_count = HISTOGRAM_SAMPLE_LIMIT as u64;
        for _ in 0..sample_count {
            x = x.wrapping_mul(a).wrapping_add(c);
            let idx = (x % m) as usize;
            hist[pixel_lum(&pixels[idx]) as usize] += 1;
        }
        (hist, sample_count)
    }
}

fn resolve_auto_mode(src: &egui::ColorImage, params: &AdjustParams) -> AdjustParams {
    let mut p = params.clone();
    match p.auto_mode {
        None => {}
        Some(AutoMode::Auto) => {
            let (bp, wp) = compute_auto_levels(src, 0.005);
            p.black_point = bp;
            p.white_point = wp;
        }
        Some(AutoMode::MangaCleanup) => {
            p.saturation = -100.0;
            let (bp, wp) = compute_manga_levels(src);
            p.black_point = bp;
            p.white_point = wp;
            p.gamma = 0.85;
            p.contrast = p.contrast.max(15.0);
        }
    }
    p
}

fn compute_auto_levels(src: &egui::ColorImage, clip_ratio: f64) -> (u8, u8) {
    let (hist, sample_count) = build_luma_histogram(src.pixels());
    let total = sample_count as f64;
    let low_threshold = (total * clip_ratio) as u64;
    let high_threshold = (total * (1.0 - clip_ratio)) as u64;

    let mut cum = 0u64;
    let mut bp = 0u8;
    for (i, &count) in hist.iter().enumerate() {
        cum += count;
        if cum >= low_threshold {
            bp = i as u8;
            break;
        }
    }
    cum = 0;
    let mut wp = 255u8;
    for (i, &count) in hist.iter().enumerate() {
        cum += count;
        if cum >= high_threshold {
            wp = i as u8;
            break;
        }
    }
    (bp, wp.max(bp + 1))
}

fn compute_manga_levels(src: &egui::ColorImage) -> (u8, u8) {
    let (hist, _) = build_luma_histogram(src.pixels());

    let mut max_count = 0u64;
    let mut paper_lum = 240u8;
    for i in 180..256 {
        if hist[i] > max_count {
            max_count = hist[i];
            paper_lum = i as u8;
        }
    }
    let wp = paper_lum.saturating_sub(10);

    let mut max_dark = 0u64;
    let mut ink_lum = 20u8;
    for i in 0..80 {
        if hist[i] > max_dark {
            max_dark = hist[i];
            ink_lum = i as u8;
        }
    }
    let bp = ink_lum.saturating_add(5);
    (bp, wp.max(bp + 1))
}

fn apply_brightness_contrast(buf: &mut [[f32; 3]], brightness: f32, contrast: f32) {
    if brightness == 0.0 && contrast == 0.0 {
        return;
    }
    let factor = (259.0 * (contrast + 255.0)) / (255.0 * (259.0 - contrast));
    let bright_add = brightness * 2.55;
    for px in buf.iter_mut() {
        for ch in px.iter_mut() {
            *ch = factor * (*ch - 128.0) + 128.0 + bright_add;
        }
    }
}

fn apply_saturation(buf: &mut [[f32; 3]], saturation: f32) {
    if saturation == 0.0 {
        return;
    }
    let factor = 1.0 + saturation / 100.0;
    for px in buf.iter_mut() {
        let [r, g, b] = *px;
        let (r01, g01, b01) = (r / 255.0, g / 255.0, b / 255.0);
        let max = r01.max(g01).max(b01);
        let min = r01.min(g01).min(b01);
        if (max - min).abs() < 1e-6 {
            continue;
        }
        let lum = (max + min) * 0.5;
        px[0] = (lum + (r01 - lum) * factor) * 255.0;
        px[1] = (lum + (g01 - lum) * factor) * 255.0;
        px[2] = (lum + (b01 - lum) * factor) * 255.0;
    }
}

fn apply_temperature(buf: &mut [[f32; 3]], temperature: f32) {
    if temperature == 0.0 {
        return;
    }
    let shift = temperature * 0.5;
    for px in buf.iter_mut() {
        px[0] += shift;
        px[2] -= shift;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mangajanai_saved_json_without_overlay_is_unchanged_and_unknown_values_roundtrip() {
        let saved = r#"{"brightness":12.5,"contrast":-4.0,"gamma":1.2,"saturation":0.0,"temperature":0.0,"black_point":0,"white_point":255,"midtone":1.0,"auto_mode":null,"upscale_model":"auto","denoise_model":null}"#;
        let old: AdjustParams = serde_json::from_str(saved).unwrap();
        assert_eq!(
            old,
            AdjustParams {
                brightness: 12.5,
                contrast: -4.0,
                gamma: 1.2,
                upscale_model: Some("auto".into()),
                ..Default::default()
            }
        );
        assert_eq!(old.manga_upscale, None);
        let serialized = serde_json::to_value(&old).unwrap();
        assert!(serialized.get("manga_upscale").is_none());
        assert_eq!(
            serde_json::from_value::<AdjustParams>(serialized).unwrap(),
            old
        );
        for value in [
            "mono:auto",
            "mono:2x",
            "mono:4x",
            "all:auto",
            "all:2x",
            "all:4x",
            "future:8x",
        ] {
            let params = AdjustParams {
                manga_upscale: Some(value.into()),
                ..Default::default()
            };
            let loaded: AdjustParams =
                serde_json::from_str(&serde_json::to_string(&params).unwrap()).unwrap();
            assert_eq!(loaded, params);
            assert!(!loaded.is_removable());
            if value.starts_with("future") {
                assert!(loaded.manga_overlay().is_none());
                assert!(!loaded.needs_upscale());
            } else {
                assert_eq!(loaded.manga_overlay().unwrap().as_str(), value);
                assert!(loaded.needs_upscale());
            }
            assert!(!loaded.ai_settings_eq(&AdjustParams::default()));
        }
    }

    #[test]
    fn mangajanai_levels_json_defaults_clamps_and_omits_dormant_values() {
        for overlay in [None, Some("mono:2x"), Some("all:4x"), Some("future:8x")] {
            let base: AdjustParams = serde_json::from_value(serde_json::json!({
                "manga_upscale": overlay,
            }))
            .unwrap();
            assert_eq!(base.manga_levels_strength, 100);
            assert!(
                serde_json::to_value(&base)
                    .unwrap()
                    .get("manga_levels_strength")
                    .is_none()
            );
            let active = matches!(overlay, Some("mono:2x" | "all:4x"));
            for (input, expected) in [(0, 0), (1, 1), (50, 50), (100, 100), (255, 100)] {
                let params: AdjustParams = serde_json::from_value(serde_json::json!({
                    "manga_upscale": overlay, "manga_levels_strength": input,
                }))
                .unwrap();
                assert_eq!(params.manga_levels_strength, expected);
                let wire = serde_json::to_value(&params).unwrap();
                assert_eq!(
                    wire.get("manga_levels_strength").is_some(),
                    active && expected != 100
                );
                let loaded: AdjustParams = serde_json::from_value(wire).unwrap();
                assert_eq!(
                    loaded.manga_levels_strength,
                    if active { expected } else { 100 }
                );
                assert_eq!(params, loaded);
            }
        }
        let mut dormant = AdjustParams::default();
        dormant.manga_levels_strength = 0;
        assert!(dormant.is_removable());
        assert_eq!(
            serde_json::to_vec(&dormant).unwrap(),
            serde_json::to_vec(&AdjustParams::default()).unwrap()
        );
    }

    #[test]
    fn mangajanai_levels_affect_ai_comparison_and_cache_for_both_scopes() {
        for overlay in [None, Some("mono:2x"), Some("all:4x"), Some("future:8x")] {
            let before = AdjustParams {
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            let active = before.manga_overlay().is_some();
            for strength in [0, 1, 50, 99] {
                let after = AdjustParams {
                    manga_levels_strength: strength,
                    ..before.clone()
                };
                assert_eq!(before == after, !active);
                assert_eq!(before.ai_settings_eq(&after), !active);
                assert_eq!(before.output_settings_eq(&after), !active);
                assert_eq!(before.differs_only_in_final_stage(&after), !active);
                assert!(before.color_settings_eq(&after));
                assert_eq!(
                    serde_json::to_vec(before.output_cache_params().as_ref()).unwrap()
                        == serde_json::to_vec(after.output_cache_params().as_ref()).unwrap(),
                    !active
                );
            }
        }
    }

    #[test]
    fn mangajanai_tolerance_json_roundtrip_defaults_clamps_and_absent_overlay_compatibility() {
        let old: AdjustParams = serde_json::from_str(r#"{"manga_upscale":"mono:2x"}"#).unwrap();
        assert_eq!(old.manga_mono_tolerance, 12);
        for (input, expected) in [(0, 1), (1, 1), (28, 28), (64, 64), (255, 64)] {
            let value =
                serde_json::json!({"manga_upscale":"mono:2x", "manga_mono_tolerance": input});
            let params: AdjustParams = serde_json::from_value(value).unwrap();
            assert_eq!(params.manga_mono_tolerance, expected);
            let loaded: AdjustParams =
                serde_json::from_slice(&serde_json::to_vec(&params).unwrap()).unwrap();
            assert_eq!(loaded.manga_mono_tolerance, expected);
        }
        assert!(
            serde_json::to_value(&old)
                .unwrap()
                .get("manga_mono_tolerance")
                .is_none()
        );
        // Freeze the pre-change byte stream, including field order and float encoding.
        let legacy = concat!(
            r#"{"brightness":0.0,"contrast":0.0,"gamma":1.0,"saturation":0.0,"temperature":0.0,"black_point":0,"white_point":255,"midtone":1.0,"auto_mode":null,"upscale_model":null,"denoise_model":null,"post_filter":"none","creative_lut":{"id":null,"strength":1.0},"colorize":"#,
        );
        let base = AdjustParams::default();
        let baseline = serde_json::to_string(&base).unwrap();
        assert_eq!(
            baseline,
            [
                legacy,
                &serde_json::to_string(&base.colorize).unwrap(),
                r#","smart_sharpen":0}"#
            ]
            .concat()
        );
        for tolerance in [1, 12, 64] {
            let mut absent = base.clone();
            absent.manga_mono_tolerance = tolerance;
            assert_eq!(serde_json::to_string(&absent).unwrap(), baseline);
            assert_eq!(absent, base);
            assert!(absent.is_removable());
            assert!(absent.ai_settings_eq(&base));
        }
    }

    #[test]
    fn mangajanai_tolerance_affects_ai_settings_and_output_cache_only_for_mono() {
        for overlay in [None, Some("all:2x"), Some("mono:2x"), Some("future:8x")] {
            let mut before = AdjustParams {
                manga_upscale: overlay.map(str::to_owned),
                ..Default::default()
            };
            let mut after = before.clone();
            after.manga_mono_tolerance = 28;
            let mono = overlay == Some("mono:2x");
            assert_eq!(before.ai_settings_eq(&after), !mono);
            assert_eq!(before.output_settings_eq(&after), !mono);
            assert_eq!(before.differs_only_in_final_stage(&after), !mono);
            assert_eq!(
                serde_json::to_vec(before.output_cache_params().as_ref()).unwrap()
                    == serde_json::to_vec(after.output_cache_params().as_ref()).unwrap(),
                !mono,
            );
            before.manga_mono_tolerance = 28;
            assert!(before.ai_settings_eq(&after));
        }
    }

    use super::*;

    #[test]
    fn post_filter_groups_contain_every_variant_exactly_once() {
        let expected = PostFilter::ALL
            .iter()
            .copied()
            .chain([PostFilter::PseudoColor4, PostFilter::PseudoColorSkin]);
        let grouped_count: usize = POST_FILTER_GROUPS
            .iter()
            .map(|group| group.filters.len())
            .sum();
        assert_eq!(grouped_count, PostFilter::ALL.len() + 2);

        for filter in expected {
            let occurrences = POST_FILTER_GROUPS
                .iter()
                .flat_map(|group| group.filters.iter().copied())
                .filter(|&candidate| candidate == filter)
                .count();
            assert_eq!(occurrences, 1, "{filter:?}");
        }
    }

    #[test]
    fn pixel_art_upscale_does_not_rewrite_pixels() {
        assert!(!PostFilter::UpscalePixelArt.rewrites_pixels());
        assert!(!PostFilter::UpscalePixelArt.needs_nearest_sampler());
    }

    #[test]
    fn identity_params_no_change() {
        let params = AdjustParams::default();
        assert!(params.is_identity());
        let pixels = vec![
            egui::Color32::from_rgb(100, 150, 200),
            egui::Color32::from_rgb(50, 50, 50),
            egui::Color32::from_rgb(200, 200, 200),
            egui::Color32::from_rgb(0, 0, 0),
        ];
        let src = egui::ColorImage::new([2, 2], pixels.clone());
        let result = apply_adjustments(&src, &params);
        assert_eq!(result.pixels(), pixels);
    }

    #[test]
    fn brightness_increases() {
        let params = AdjustParams {
            brightness: 50.0,
            ..Default::default()
        };
        let src = egui::ColorImage::new([1, 1], vec![egui::Color32::from_rgb(100, 100, 100)]);
        let result = apply_adjustments(&src, &params);
        assert!(result.pixels()[0].r() > 100);
    }

    #[test]
    fn auto_level_sets_points() {
        let mut pixels = Vec::new();
        for _ in 0..100 {
            pixels.push(egui::Color32::from_rgb(50, 50, 50));
        }
        for _ in 0..800 {
            pixels.push(egui::Color32::from_rgb(128, 128, 128));
        }
        for _ in 0..100 {
            pixels.push(egui::Color32::from_rgb(230, 230, 230));
        }
        let src = egui::ColorImage::new([100, 10], pixels);
        let (bp, wp) = compute_auto_levels(&src, 0.05);
        assert!(bp >= 40);
        assert!(wp <= 240);
    }

    #[test]
    fn histogram_sampling_large_image() {
        let (hist, count) =
            build_luma_histogram(&vec![egui::Color32::from_rgb(128, 128, 128); 2_000_000]);
        assert_eq!(count, HISTOGRAM_SAMPLE_LIMIT as u64);
        assert!(hist[128] > 0);
    }

    #[test]
    fn ai_settings_eq_check() {
        let a = AdjustParams {
            brightness: 50.0,
            ..Default::default()
        };
        let b = AdjustParams {
            brightness: -20.0,
            ..Default::default()
        };
        assert!(a.ai_settings_eq(&b)); // 色調のみ異なる

        let c = AdjustParams {
            upscale_model: Some("auto".into()),
            ..Default::default()
        };
        assert!(!a.ai_settings_eq(&c)); // AI設定が異なる
    }

    #[test]
    fn slot_key_labels() {
        assert_eq!(slot_key_label(0).as_str(), "1");
        assert_eq!(slot_key_label(8).as_str(), "9");
        assert_eq!(slot_key_label(9).as_str(), "0");
    }

    #[test]
    fn smart_sharpen_breaks_identity_but_not_color_identity() {
        let params = AdjustParams {
            smart_sharpen: 60,
            ..Default::default()
        };
        // is_identity は false (final pipeline の再生成が要る)。
        assert!(!params.is_identity());
        assert!(!params.is_removable());
        // 色調は identity のまま (サムネ補正テクスチャは生成されない)。
        assert!(params.is_color_identity());
        // AI 設定比較には影響しない (final AI cache を無駄に落とさない)。
        assert!(params.ai_settings_eq(&AdjustParams::default()));
    }

    #[test]
    fn color_settings_eq_ignores_final_only_fields() {
        let base = AdjustParams::default();
        let mut sharpen = base.clone();
        sharpen.smart_sharpen = 60;
        let mut pf = base.clone();
        pf.post_filter = PostFilter::Sepia;
        let mut ai = base.clone();
        ai.upscale_model = Some("auto".into());
        let mut color = base.clone();
        color.brightness = 10.0;
        let mut auto = base.clone();
        auto.auto_mode = Some(AutoMode::Auto);
        // サムネに乗らない項目は等価扱い
        assert!(base.color_settings_eq(&sharpen));
        assert!(base.color_settings_eq(&pf));
        assert!(base.color_settings_eq(&ai));
        // 色調 / auto_mode の差分は検出される
        assert!(!base.color_settings_eq(&color));
        assert!(!base.color_settings_eq(&auto));
    }

    #[test]
    fn differs_only_in_final_stage_detection() {
        let base = AdjustParams::default();
        let mut sharpen = base.clone();
        sharpen.smart_sharpen = 60;
        assert!(base.differs_only_in_final_stage(&sharpen));
        // 差分なしも true (最も安い clear 経路に流れるだけで無害)
        assert!(base.differs_only_in_final_stage(&base));
        // post_filter のみ / post_filter + シャープ併用も final 専用の差分
        let mut pf_only = base.clone();
        pf_only.post_filter = PostFilter::Sepia;
        assert!(base.differs_only_in_final_stage(&pf_only));
        let mut pf_and_sharpen = sharpen.clone();
        pf_and_sharpen.post_filter = PostFilter::Sepia;
        assert!(base.differs_only_in_final_stage(&pf_and_sharpen));
        // 色調 / AI が混ざったら false
        let mut mixed = sharpen.clone();
        mixed.brightness = 5.0;
        assert!(!base.differs_only_in_final_stage(&mixed));
        let mut with_ai = pf_only.clone();
        with_ai.upscale_model = Some("auto".into());
        assert!(!base.differs_only_in_final_stage(&with_ai));
    }

    #[test]
    fn differs_only_after_colorize_input_accepts_tone_but_not_ai() {
        let base = AdjustParams::default();
        assert!(base.differs_only_after_colorize_input(&base));
        for change in [
            (|p| p.brightness = 5.0) as fn(&mut AdjustParams),
            |p| p.contrast = 5.0,
            |p| p.gamma = 1.5,
            |p| p.saturation = 5.0,
            |p| p.temperature = 5.0,
            |p| p.black_point = 5,
            |p| p.white_point = 250,
            |p| p.midtone = 1.5,
            |p| p.auto_mode = Some(AutoMode::Auto),
            |p| p.auto_mode = Some(AutoMode::MangaCleanup),
        ] {
            let mut tone = base.clone();
            change(&mut tone);
            assert!(!base.color_settings_eq(&tone));
            assert!(base.differs_only_after_colorize_input(&tone));
            assert!(!base.differs_only_in_final_stage(&tone));
            tone.colorize.ai_mix = 60;
            tone.smart_sharpen = 60;
            assert!(base.differs_only_after_colorize_input(&tone));
            tone.upscale_model = Some("auto".into());
            assert!(!base.differs_only_after_colorize_input(&tone));
        }
        let mut denoise = base.clone();
        denoise.denoise_model = Some("denoise".into());
        assert!(!base.differs_only_after_colorize_input(&denoise));
        let mut manga = base.clone();
        manga.manga_upscale = Some("manga".into());
        assert!(!base.differs_only_after_colorize_input(&manga));
    }

    #[test]
    fn legacy_pseudocolor_deserializes_as_dedicated_colorize() {
        let params: AdjustParams =
            serde_json::from_str(r#"{"post_filter":"pseudo_color4"}"#).unwrap();
        assert_eq!(params.post_filter, PostFilter::None);
        assert_eq!(
            params.colorize.mode,
            crate::colorize::ColorizeMode::AllImages
        );
        assert_eq!(
            params.colorize.palette,
            crate::colorize::ColorizePalette::Legacy4Color
        );

        let skin: AdjustParams =
            serde_json::from_str(r#"{"post_filter":"pseudo_color_skin"}"#).unwrap();
        assert_eq!(skin.post_filter, PostFilter::None);
        assert_eq!(
            skin.colorize.palette,
            crate::colorize::ColorizePalette::LegacySkin
        );
    }

    #[test]
    fn colorize_is_a_final_stage_only_difference() {
        let base = AdjustParams::default();
        let mut changed = base.clone();
        changed.colorize.mode = crate::colorize::ColorizeMode::MonochromeOnly;
        assert!(base.differs_only_in_final_stage(&changed));
        assert!(base.color_settings_eq(&changed));
        assert!(!changed.is_identity());
    }

    #[test]
    fn creative_lut_is_a_final_stage_only_difference() {
        let base = AdjustParams::default();
        let mut changed = base.clone();
        changed.creative_lut.id = Some(uuid::Uuid::from_u128(1));
        changed.creative_lut.strength = 0.75;
        assert!(base.differs_only_in_final_stage(&changed));
        assert!(base.color_settings_eq(&changed));
        assert!(!changed.is_identity());
    }

    #[test]
    fn effective_smart_sharpen_always_skips_upscaled_output() {
        // AI アップスケール出力には固定でスキップ (設定なし)。
        // 非 AI 合成 (デノイズのみ / サイズ上限スキップ含む) には強度どおり掛ける。
        let mut sharpen = AdjustParams::default();
        sharpen.smart_sharpen = 60;
        assert_eq!(sharpen.effective_smart_sharpen(true), 0);
        assert_eq!(sharpen.effective_smart_sharpen(false), 60);
        let off = AdjustParams::default();
        assert_eq!(off.effective_smart_sharpen(true), 0);
        assert_eq!(off.effective_smart_sharpen(false), 0);
    }

    #[test]
    fn smart_sharpen_fields_deserialize_with_defaults_when_missing() {
        // 旧形式 JSON (シャープ化フィールドなし) からの読み込みで strength=0 に
        // 解決されること (#[serde(default)] の回帰ガード)。
        let mut value = serde_json::to_value(AdjustParams::default()).unwrap();
        let obj = value.as_object_mut().unwrap();
        obj.remove("smart_sharpen");
        obj.remove("creative_lut");
        let loaded: AdjustParams = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(loaded.smart_sharpen, 0);
        assert!(loaded.creative_lut.is_identity());

        // 開発期に存在した撤去済みフィールド (smart_sharpen_skip_after_ai) が
        // 残っている JSON も無視して読めること (serde は未知フィールドを許容)。
        value.as_object_mut().unwrap().insert(
            "smart_sharpen_skip_after_ai".to_string(),
            serde_json::Value::Bool(false),
        );
        let loaded: AdjustParams = serde_json::from_value(value).unwrap();
        assert_eq!(loaded.smart_sharpen, 0);
    }

    #[test]
    fn retired_downscale_filters_deserialize_as_none() {
        for retired in ["downscale2x", "downscale4x"] {
            let json = format!("\"{retired}\"");
            let loaded: PostFilter = serde_json::from_str(&json).unwrap();
            assert_eq!(loaded, PostFilter::None);
        }
    }

    #[test]
    fn smart_sharpen_strength_mapping_anchors() {
        assert!(smart_sharpen_params_for_strength(0).is_none());

        let p25 = smart_sharpen_params_for_strength(25).unwrap();
        assert!((p25.amount - 0.40).abs() < 1e-5);
        assert!((p25.radius_px - 0.80).abs() < 1e-5);
        assert!((p25.edge_threshold - 0.06).abs() < 1e-5);
        assert!((p25.halo_suppression - 0.45).abs() < 1e-5);

        let p50 = smart_sharpen_params_for_strength(50).unwrap();
        assert!((p50.amount - 0.80).abs() < 1e-5);
        assert!((p50.radius_px - 1.20).abs() < 1e-5);

        let p75 = smart_sharpen_params_for_strength(75).unwrap();
        assert!((p75.amount - 1.25).abs() < 1e-5);
        assert!((p75.radius_px - 1.60).abs() < 1e-5);
        assert!((p75.edge_threshold - 0.11).abs() < 1e-5);
        assert!((p75.halo_suppression - 0.78).abs() < 1e-5);

        // 100 = 計算式上限 (apply_smart_sharpen_rgba の clamp 値と一致)
        let p100 = smart_sharpen_params_for_strength(100).unwrap();
        assert!((p100.amount - 2.0).abs() < 1e-5);
        assert!((p100.radius_px - 3.0).abs() < 1e-5);
        assert!((p100.edge_threshold - 0.12).abs() < 1e-5);
        assert!((p100.halo_suppression - 0.80).abs() < 1e-5);

        // 100 超の入力 (将来の互換用) は 100 と同じ。
        let p255 = smart_sharpen_params_for_strength(255).unwrap();
        assert_eq!(p255, p100);

        // アンカー間は単調増加 (中間値が区間内にある)。
        let p40 = smart_sharpen_params_for_strength(40).unwrap();
        assert!(p40.amount > p25.amount && p40.amount < p50.amount);
        let p85 = smart_sharpen_params_for_strength(85).unwrap();
        assert!(p85.amount > p75.amount && p85.amount < p100.amount);
    }

    #[test]
    fn apply_final_smart_sharpen_zero_is_passthrough() {
        let pixels = vec![
            egui::Color32::from_rgb(40, 40, 40),
            egui::Color32::from_rgb(40, 40, 40),
            egui::Color32::from_rgb(200, 200, 200),
            egui::Color32::from_rgb(200, 200, 200),
        ];
        let src = egui::ColorImage::new([4, 1], pixels.clone());
        let out = apply_final_smart_sharpen(&src, 0);
        assert_eq!(out.pixels(), pixels);
    }

    #[test]
    fn apply_final_smart_sharpen_keeps_transparency() {
        // 完全透明画素は premultiplied で RGB=0 のまま (hidden RGB を作らない)。
        // 不透明エッジは強調される。
        let pixels = vec![
            egui::Color32::TRANSPARENT,
            egui::Color32::from_rgb(40, 40, 40),
            egui::Color32::from_rgb(40, 40, 40),
            egui::Color32::from_rgb(220, 220, 220),
            egui::Color32::from_rgb(220, 220, 220),
        ];
        let src = egui::ColorImage::new([5, 1], pixels);
        let out = apply_final_smart_sharpen(&src, 100);
        let t = out.pixels()[0];
        assert_eq!(t.a(), 0);
        assert_eq!((t.r(), t.g(), t.b()), (0, 0, 0));
        // 強エッジ (idx 2/3 間) は暗側がより暗く、明側がより明るく。
        assert!(out.pixels()[2].r() <= 40);
        assert!(out.pixels()[3].r() >= 220);
        assert!(
            out.pixels()[2].r() < 40 || out.pixels()[3].r() > 220,
            "expected the strong edge to be emphasized"
        );
        // alpha は全画素で不変。
        for (i, px) in out.pixels().iter().enumerate() {
            assert_eq!(px.a(), src.pixels()[i].a(), "alpha changed at {i}");
        }
    }

    #[test]
    fn nomosuni_light_menu_preserves_released_visibility_and_saves_restricted_selection() {
        use crate::settings::AiFeatureMode;
        let keys: Vec<_> = upscale_menu_items_for_mode(AiFeatureMode::Light)
            .into_iter()
            .map(|(_, key)| key)
            .collect();
        assert!(keys.contains(&Some("nomosuni_2x")));
        assert_eq!(
            keys.into_iter()
                .filter(|key| *key != Some("nomosuni_2x"))
                .collect::<Vec<_>>(),
            vec![
                None,
                Some("auto"),
                Some("realcugan_4x"),
                Some("realesr_general_v3")
            ]
        );
        let kind = crate::ai::ModelKind::UpscaleNomosUni2x;
        assert!(upscale_model_selectable_in_mode(AiFeatureMode::Light, kind));
        assert!(!AiFeatureMode::Light.allows_upscale_model(kind));
        assert!(!upscale_model_selectable_in_mode(
            AiFeatureMode::Disabled,
            kind
        ));
        assert!(
            upscale_model_mode_guidance(AiFeatureMode::Light, Some(kind.as_str()))
                .unwrap()
                .contains("高画質モードで使えます")
        );
        for released in crate::ai::ModelKind::upscale_models()
            .iter()
            .filter(|&&model| model != kind)
        {
            assert_eq!(
                upscale_model_selectable_in_mode(AiFeatureMode::Light, *released),
                AiFeatureMode::Light.allows_upscale_model(*released)
            );
            assert_eq!(
                upscale_model_mode_guidance(AiFeatureMode::Light, Some(released.as_str())),
                None
            );
        }
    }

    #[test]
    fn upscale_menu_items_follow_ai_feature_mode() {
        use crate::settings::AiFeatureMode;

        let disabled = upscale_menu_items_for_mode(AiFeatureMode::Disabled);
        assert_eq!(disabled, vec![("なし", None)]);

        let light_keys: Vec<_> = upscale_menu_items_for_mode(AiFeatureMode::Light)
            .into_iter()
            .filter_map(|(_, key)| key)
            .collect();
        assert!(light_keys.contains(&"auto"));
        assert!(light_keys.contains(&"realesr_general_v3"));
        assert!(light_keys.contains(&"realcugan_4x"));
        assert!(!light_keys.contains(&"realesrgan_x4plus"));
        assert!(!light_keys.contains(&"realesrgan_anime6b"));

        assert_eq!(
            upscale_menu_items_for_mode(AiFeatureMode::HighQuality),
            upscale_menu_items()
        );
    }
}

#[cfg(test)]
mod sampling_quality_tests {
    use super::*;

    #[test]
    fn manga_levels_sampling_matches_full_scan() {
        let mut pixels = Vec::with_capacity(2_000_000);
        for i in 0..2_000_000u32 {
            let lum = if i % 5 == 0 { 20 } else { 240 };
            pixels.push(egui::Color32::from_rgb(lum, lum, lum));
        }
        let src = egui::ColorImage::new([2000, 1000], pixels);
        let (bp_sampled, wp_sampled) = compute_manga_levels(&src);
        // Full scan reference
        let mut hist_full = [0u64; 256];
        for c in src.pixels() {
            hist_full[pixel_lum(c) as usize] += 1;
        }
        let mut mc = 0u64;
        let mut pl = 240u8;
        for i in 180..256 {
            if hist_full[i] > mc {
                mc = hist_full[i];
                pl = i as u8;
            }
        }
        let wp_full = pl.saturating_sub(10);
        let mut md = 0u64;
        let mut il = 20u8;
        for i in 0..80 {
            if hist_full[i] > md {
                md = hist_full[i];
                il = i as u8;
            }
        }
        let bp_full = il.saturating_add(5);
        assert!((bp_sampled as i16 - bp_full as i16).unsigned_abs() <= 3);
        assert!((wp_sampled as i16 - wp_full as i16).unsigned_abs() <= 3);
    }
}
