//! バージョン情報ダイアログ。

use crate::app::App;
use eframe::egui;

const X_POST_INVITATION: &str = "使ってみた感想や便利な使い方を、ハッシュタグ #mImageViewer を付けて X に投稿してもらえると嬉しいです。";
const X_HASHTAG_URL: &str = "https://x.com/hashtag/mImageViewer";

const EGUI_LICENSE_MIT: &str = include_str!("../../vendor/egui-wgpu/LICENSE-MIT");
const EGUI_LICENSE_APACHE: &str = include_str!("../../vendor/egui-wgpu/LICENSE-APACHE");
const PDFIUM_LICENSE: &str = include_str!("../../PDFIUM-LICENSE.txt");
const LIBAVIF_LICENSE: &str = include_str!("../../LIBAVIF-LICENSE.txt");
const DAV1D_LICENSE: &str = include_str!("../../DAV1D-LICENSE.txt");
const LIBYUV_LICENSE: &str = include_str!("../../LIBYUV-LICENSE.txt");
const LIBRAW_LICENSE: &str = include_str!("../../LIBRAW-LICENSE.txt");
const ZLIB_LICENSE: &str = include_str!("../../ZLIB-LICENSE.txt");
const RUST_DEFLATE_NOTICES: &str = include_str!("../../RUST-DEFLATE-NOTICES.txt");
const EVERYTHING_IPC_NOTICE: &str = include_str!("../../EVERYTHING-IPC-NOTICE.txt");
const LIBJPEG_TURBO_LICENSE: &str = include_str!("../../LIBJPEG-TURBO-LICENSE.txt");
const VLM_WORKER_LICENSE: &str = include_str!("../../VLM-WORKER-LICENSE.txt");
const YUNET_LICENSE: &str = include_str!("../../YUNET-LICENSE.txt");
const AI_MODELS_LICENSE: &str = include_str!("../../AI-MODELS-LICENSE.txt");
const DIRECTML_LICENSE: &str = include_str!("../../vendor/ort/DirectML-LICENSE.txt");
const DIRECTML_NOTICES: &str = include_str!("../../vendor/ort/DirectML-ThirdPartyNotices.txt");
// HarmNet の推論と重みは core に埋め込むため、portable を含む全構成で表示する。
const HARMNET_NOTICE: (&str, &str, &str) = (
    "EffeTune Note Spectrogram (HarmNet L)",
    "MIT — © 2025-2026 Yoshiyuki Kobayashi",
    include_str!("../../third_party/effetune-harmnet/LICENSE"),
);
const IJG_ATTRIBUTION: &str =
    "This software is based in part on the work of the Independent JPEG Group.";
const FREETYPE_ATTRIBUTION: &str =
    "This software is based in part on the work of the FreeType Team.";

fn draw_miv_sound_credits(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("mIV Sound (MIT)").strong());
    for text in [
        "Copyright (c) 2026, Yoshiyuki Kobayashi",
        "Copyright (c) 2025-2026, Yoshiyuki Kobayashi",
        "Based on EffeTune / EffeTune Mixwright by Frieve",
    ] {
        ui.add(egui::Label::new(text).wrap());
    }
}

fn draw_ai_worker_credits(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("AI 説明文・文字起こし").strong());
    ui.label("llama.cpp / whisper.cpp / ggml (MIT) を使用しています。");
    draw_license_text(
        ui,
        "AI 説明文・文字起こしのライセンス・著作権表記 全文",
        "about_vlm_worker_license",
        VLM_WORKER_LICENSE,
    );
    ui.label("追加モデル: Qwen3.5-4B (Apache License 2.0)。モデルの LICENSE と NOTICE は環境設定の「AI 説明文」から保存先フォルダを開いて確認できます。");
    ui.label(r"追加モデル: Whisper large-v3-turbo (MIT) の派生物。whisper.cpp で ggml 形式へ変換し、Q5_0 に量子化しています。再学習は行っていません。モデルの LICENSE と NOTICE は、データフォルダ内の addons\asr\ に保存されます。");
}

fn draw_auto_tag_credits(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("AI タグ付け").strong());
    ui.label("追加モデル: KaraKaraWitch/haruka-tagger (Apache License 2.0)。");
    ui.label("土台のモデル: timm/eva02_base_patch14_448 (MIT)。");
    ui.label("モデルの LICENSE と NOTICE は、環境設定の「AI タグ付け」から保存先フォルダを開いて確認できます。");
}

fn draw_ai_colorize_credits(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("AI 着色").strong());
    ui.label("追加モデル: Sana Manga Coloring v1 (Apache License 2.0)。");
    ui.label(
        r"モデルの LICENSE と NOTICE は、データフォルダ内の addons\sana-colorize\ に保存されます。",
    );
    ui.label("追加モデル: Manga Light Colorizer V6 (CC BY-NC-SA 4.0、作者: sharky172)。");
    ui.label("本体には同梱せず、利用者の操作で mImageViewer の GitHub Releases から取得します。");
    ui.hyperlink_to(
        "入手元: Hugging Face sharky172/manga-light-colorizer",
        "https://huggingface.co/sharky172/manga-light-colorizer",
    );
    ui.label(
        r"モデルの LICENSE と NOTICE は、データフォルダ内の addons\light-v6-colorize\ に保存されます。",
    );
}

fn draw_license_text(ui: &mut egui::Ui, title: &str, id: &str, text: &str) {
    egui::CollapsingHeader::new(title)
        .id_salt(id)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .id_salt(format!("{id}_scroll"))
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(text).monospace().size(10.0)).wrap(),
                    );
                });
        });
}

/// The same bundled-version/source notice used by the dialog and headless snapshots.
#[doc(hidden)]
pub fn draw_raw_license_snapshot_fixture(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("LibRaw (CDDL-1.0)").strong());
    ui.label("本ソフトウェアは LibRaw を CDDL-1.0 で使用しています。");
    ui.label(format!("同梱バージョン: {}", env!("MIV_LIBRAW_BUILD_ID")));
    ui.hyperlink_to(
        "対応するソースコード",
        format!(
            "https://mikage.to/mimageviewer/libraw-{}-source.tar.gz",
            env!("MIV_LIBRAW_BUILD_ID")
        ),
    );
    ui.hyperlink_to("LibRaw プロジェクト", "https://www.libraw.org/");
    ui.add(egui::Label::new(IJG_ATTRIBUTION).wrap());
    ui.label("ライセンス全文と著作権表記は以下から確認できます。");
    draw_license_text(
        ui,
        "LibRaw ライセンス・著作権表記 全文",
        "about_libraw_license",
        LIBRAW_LICENSE,
    );
    draw_license_text(ui, "zlib License 全文", "about_zlib_license", ZLIB_LICENSE);
    draw_license_text(
        ui,
        "libjpeg-turbo ライセンス・著作権表記 全文",
        "about_libjpeg_turbo_license",
        LIBJPEG_TURBO_LICENSE,
    );
}

/// Bundled AVIF versions and full notices, shared by the dialog and headless UI tests.
#[doc(hidden)]
pub fn draw_avif_license_snapshot_fixture(ui: &mut egui::Ui) {
    ui.label(format!(
        "AVIF 同梱版: {}",
        crate::avif_decoder::BUILD_ID.trim()
    ));
    draw_license_text(
        ui,
        "libavif ライセンス・著作権表記 全文",
        "about_libavif_license",
        LIBAVIF_LICENSE,
    );
    draw_license_text(
        ui,
        "dav1d ライセンス・著作権表記 全文",
        "about_dav1d_license",
        DAV1D_LICENSE,
    );
    draw_license_text(
        ui,
        "libyuv ライセンス・著作権表記 全文",
        "about_libyuv_license",
        LIBYUV_LICENSE,
    );
}

// mIV Sound bundle / notices は portable を含む全構成で同梱する。
const EFFETUNE_NOTICES: &[(&str, &str, &str)] = &[
    (
        "mIV Sound THIRD-PARTY-NOTICES 全文",
        "Contents/Resources/THIRD-PARTY-NOTICES.txt",
        include_str!(concat!(
            env!("MIV_SOUND_NOTICES_DIR"),
            "/Contents/Resources/THIRD-PARTY-NOTICES.txt"
        )),
    ),
    (
        "mIV Sound WebView THIRD-PARTY-NOTICES 全文",
        "Contents/Resources/webview/THIRD-PARTY-NOTICES.txt",
        include_str!(concat!(
            env!("MIV_SOUND_NOTICES_DIR"),
            "/Contents/Resources/webview/THIRD-PARTY-NOTICES.txt"
        )),
    ),
    (
        "mIV Sound DSP NOTICE 全文",
        "Contents/Resources/webview/plugins/dsp/NOTICE.txt",
        include_str!(concat!(
            env!("MIV_SOUND_NOTICES_DIR"),
            "/Contents/Resources/webview/plugins/dsp/NOTICE.txt"
        )),
    ),
];

impl App {
    pub(crate) fn show_about_dialog_window(&mut self, ctx: &egui::Context) {
        if !self.show_about_dialog {
            return;
        }
        let mut open = true;
        let escape_pressed = self.dialog_escape_pressed(ctx);
        // 追加パックのライセンスサマリは closure の借用衝突を避けるため事前にキャプチャする。
        let pack_about = self.ensure_editing_pack_about();
        let dialog_pos = ctx.content_rect().min + egui::vec2(60.0, 40.0);
        egui::Window::new("バージョン情報")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .vscroll(true)
            .drag_to_scroll(egui::scroll_area::DragScroll::Always)
            .default_width(620.0)
            .max_height((ctx.content_rect().height() - 80.0).max(320.0))
            .default_pos(dialog_pos)
            .show(ctx, |ui| {
                #[cfg(test)]
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("about_outer_scroll_geometry"),
                        (ui.clip_rect(), ui.cursor().min.y),
                    )
                });
                ui.vertical_centered(|ui| {
                    ui.add_space(8.0);
                    ui.heading("mImageViewer");
                    ui.label(format!("v{}", env!("CARGO_PKG_VERSION")));
                    ui.add_space(8.0);
                    ui.label("© 2025 Mikage Sawatari");
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(X_POST_INVITATION).wrap());
                    ui.hyperlink_to("#mImageViewer の投稿を見る", X_HASHTAG_URL);
                });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(4.0);

                // サードパーティライセンス
                ui.label(egui::RichText::new("サードパーティ ライセンス").strong());
                ui.add_space(4.0);
                egui::Grid::new("third_party_licenses")
                    .num_columns(2)
                    .spacing([8.0, 2.0])
                    .show(ui, |ui| {
                        ui.label("ONNX Runtime");
                        ui.label("MIT — Microsoft");
                        ui.end_row();

                        ui.label("DirectML");
                        ui.label("Microsoft の再頒布ライセンス");
                        ui.end_row();

                        ui.label("FFmpeg");
                        ui.label("LGPLv3-or-later — FFmpeg project");
                        ui.end_row();

                        ui.label("PDFium");
                        ui.label("BSD-3-Clause — The PDFium Authors");
                        ui.end_row();

                        ui.label("AVIF (libavif / dav1d / libyuv)");
                        ui.label("BSD — AOMedia / VideoLAN / libyuv authors");
                        ui.end_row();
                        ui.label("LibRaw");
                        ui.label("CDDL-1.0 — LibRaw LLC");
                        ui.end_row();

                        ui.label("zlib 1.3.1");
                        ui.label("zlib — Jean-loup Gailly and Mark Adler");
                        ui.end_row();

                        ui.label("libjpeg-turbo");
                        ui.label("IJG / BSD-3-Clause / zlib");
                        ui.end_row();

                        ui.label("UnRAR");
                        ui.label("UnRAR license — Alexander Roshal / RARLAB");
                        ui.end_row();

                        ui.label(HARMNET_NOTICE.0);
                        ui.label(HARMNET_NOTICE.1);
                        ui.end_row();

                        {
                            ui.label("mIV Sound");
                            ui.label("MIT — Yoshiyuki Kobayashi");
                            ui.end_row();

                            ui.label("Steinberg VST3 SDK");
                            ui.label("MIT — Steinberg Media Technologies GmbH");
                            ui.end_row();
                        }

                        ui.label("eframe / egui");
                        ui.label("MIT OR Apache-2.0 — Emil Ernerfeldt and contributors");
                        ui.end_row();

                        ui.label("Real-ESRGAN");
                        ui.label("BSD-3-Clause — Copyright (c) 2021, Xintao Wang");
                        ui.end_row();

                        ui.label("Real-CUGAN");
                        ui.label("MIT — Copyright (c) 2022 bilibili (改変版)");
                        ui.end_row();

                        ui.label("NVIDIA Image Scaling");
                        ui.label("MIT — NVIDIA CORPORATION & AFFILIATES");
                        ui.end_row();

                        ui.label("Anime4K");
                        ui.label("MIT — bloc97");
                        ui.end_row();

                        // §1.931: Machado 2009 matrices taken from DaltonLens-Python,
                        // Brettel 1997 tritan values from libDaltonLens.
                        ui.label("DaltonLens-Python");
                        ui.label("MIT — DaltonLens");
                        ui.end_row();

                        ui.label("libDaltonLens");
                        ui.label("Unlicense (public domain)");
                        ui.end_row();

                        ui.label("4x-NMKD-Siax-200k (追加取得)");
                        ui.label("WTFPL — Nmkd");
                        ui.end_row();

                        ui.label("2xNomosUni_esrgan_multijpg (追加取得)");
                        ui.hyperlink_to("CC BY 4.0 — Philip Hofmann (Phhofm)", "https://creativecommons.org/licenses/by/4.0/");
                        ui.end_row();

                        ui.label("MI-GAN");
                        ui.label("MIT — Copyright (c) 2024 Picsart AI Research (PAIR) (改変版)");
                        ui.end_row();

                        ui.label("YuNet face detector");
                        ui.label("MIT License, Copyright (c) 2020 Shiqi Yu");
                        ui.end_row();

                        ui.label("1xDeJPG_realplksr_otf (追加取得)");
                        ui.label("CC-BY-4.0 — Phhofm");
                        ui.end_row();

                        ui.label("絵文字 (Twemoji)");
                        ui.label("CC-BY 4.0 — Twitter, Inc. and other contributors");
                        ui.end_row();
                    });

                {
                    ui.label("Real-ESRGAN x4plus・Anime 6B は高画質モードの追加モデルです。取得するモデルのライセンスと来歴は、モデルに付属する LICENSE・NOTICE に記載しています。");
                    ui.hyperlink_to("2xNomosUni の配布元 (Philip Hofmann / Phhofm)", "https://github.com/Phhofm/models/releases/tag/2xNomosUni_esrgan_multijpg");
                    ui.label("2xNomosUni は DirectML では作者が配布した ONNX を変換・変更せずに使い、TensorRT では mImageViewer が変換したエンジンを使います。追加の学習は行っていません。");
                    ui.add_space(8.0);
                    draw_miv_sound_credits(ui);
                }

                // FFmpeg は LGPL のライブラリを DLL として同梱・再配布しているので、
                // ライセンス名だけでなく「どのビルドか」と「対応ソースの入手先」を
                // アプリ内から辿れるようにする (docs/ffmpeg-lgpl-source-distribution.md
                // の Notice Template)。配布経路によっては (GitHub Releases など)
                // 製品ページを経由しないため、サイト側の記載だけでは導線が切れる。
                ui.add_space(8.0);
                ui.label(egui::RichText::new("FFmpeg (LGPLv3-or-later)").strong());
                ui.add_space(2.0);
                ui.label(
                    "本ソフトウェアは FFmpeg プロジェクトのライブラリを LGPLv3-or-later で\
                     使用しています。",
                );
                ui.label(format!("同梱バージョン: {}", env!("MIV_FFMPEG_BUILD_ID")));
                ui.hyperlink_to(
                    "対応するソースコード",
                    format!(
                        "https://mikage.to/mimageviewer/ffmpeg-{}-source.tar.gz",
                        env!("MIV_FFMPEG_BUILD_ID")
                    ),
                );
                ui.hyperlink_to("FFmpeg プロジェクト", "https://ffmpeg.org/");
                ui.hyperlink_to(
                    "LGPL-3.0 ライセンス全文",
                    "https://www.gnu.org/licenses/lgpl-3.0.html",
                );

                ui.add_space(8.0);
                ui.add(egui::Label::new(FREETYPE_ATTRIBUTION).wrap());
                draw_license_text(
                    ui,
                    "DirectML ライセンス 全文",
                    "about_directml_license",
                    DIRECTML_LICENSE,
                );
                draw_license_text(
                    ui,
                    "DirectML サードパーティの著作権表記 全文",
                    "about_directml_notices",
                    DIRECTML_NOTICES,
                );
                draw_license_text(
                    ui,
                    "PDFium と内部部品のライセンス・著作権表記 全文",
                    "about_pdfium_license",
                    PDFIUM_LICENSE,
                );
                draw_raw_license_snapshot_fixture(ui);
                ui.separator();
                draw_avif_license_snapshot_fixture(ui);
                ui.add_space(8.0);
                draw_ai_worker_credits(ui);
                ui.add_space(8.0);
                draw_auto_tag_credits(ui);
                ui.add_space(8.0);
                draw_ai_colorize_credits(ui);
                ui.add_space(8.0);
                ui.label(egui::RichText::new("3D 写真").strong());
                ui.label("追加モデル: Depth Anything 3 (DA3 Mono-Large、Apache-2.0) の派生物。重みと内部計算を fp16 化し、入力を 1 枚・504 × 504 px に固定しています。再学習は行っていません。");
                ui.label("モデルの LICENSE と NOTICE は、環境設定の「3D 写真の追加モデル」から保存先フォルダを開いて確認できます。");
                ui.add_space(8.0);
                ui.label(egui::RichText::new("任意で追加できる白黒漫画モデル").strong());
                crate::ui_mangajanai::draw_credits(ui);
                ui.label("モデルの LICENSE・LICENSE-1.0.0・NOTICE は、環境設定の「白黒漫画モデル」から保存先フォルダを開いて確認できます。");
                ui.add_space(8.0);
                ui.label(egui::RichText::new("標準モデル用の TensorRT パック").strong());
                ui.label("mImageViewer が標準モデルを TensorRT 用に変換したエンジンを含みます。追加の学習は行っていません。変換元の著作権とライセンスは各モデルの作者に帰属します。");
                ui.label("パックの保存先の NOTICE-models.txt に各モデルの帰属と変更内容、LICENSE-models.txt にライセンスの本文または参照先を記載しています。");
                ui.add_space(8.0);
                ui.label(egui::RichText::new("白黒漫画モデル用の TensorRT エンジン").strong());
                crate::ui_mangajanai::draw_trt_credits(ui);
                ui.label("エンジンの LICENSE・LICENSE-1.0.0・NOTICE も、環境設定の「白黒漫画モデル」から保存先フォルダを開いて確認できます。");

                draw_license_text(
                    ui,
                    "Everything IPC 定義 (MIT) 全文",
                    "about_everything_ipc_notice",
                    EVERYTHING_IPC_NOTICE,
                );
                draw_license_text(
                    ui,
                    &format!("{} — MIT License 全文", HARMNET_NOTICE.0),
                    "about_harmnet_license",
                    HARMNET_NOTICE.2,
                );
                draw_license_text(
                    ui,
                    "YuNet face detector — MIT License 全文",
                    "about_yunet_license",
                    YUNET_LICENSE,
                );
                draw_license_text(
                    ui,
                    "同梱の AI モデル (Real-ESRGAN / Real-CUGAN / MI-GAN) のライセンス・著作権表記 全文",
                    "about_ai_models_license",
                    AI_MODELS_LICENSE,
                );

                ui.add_space(6.0);
                draw_license_text(
                    ui,
                    "egui MIT License 全文",
                    "about_egui_mit_license",
                    EGUI_LICENSE_MIT,
                );
                draw_license_text(
                    ui,
                    "egui Apache License 2.0 全文",
                    "about_egui_apache_license",
                    EGUI_LICENSE_APACHE,
                );

                draw_license_text(
                    ui,
                    "Rust DEFLATE (MIT) licenses / copyright notices",
                    "about_rust_deflate_notices",
                    RUST_DEFLATE_NOTICES,
                );

                for &(title, relative_path, text) in EFFETUNE_NOTICES {
                    egui::CollapsingHeader::new(title)
                        .id_salt(("about_effetune_notice", relative_path))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .scroll_source(egui::scroll_area::ScrollSource {
                                    drag: egui::scroll_area::DragScroll::Always,
                                    ..Default::default()
                                })
                                .id_salt(("about_effetune_notice_scroll", relative_path))
                                .max_height(180.0)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(text).monospace().size(10.0),
                                        )
                                        .wrap(),
                                    );
                                });
                        });
                }

                // 編集用追加パック (導入済みのときだけ表示、spec §10)。
                if let Some(pack) = &pack_about {
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!("編集用追加パック (v{})", pack.version))
                            .strong(),
                    );
                    ui.add_space(4.0);
                    egui::Grid::new("editing_pack_licenses")
                        .num_columns(2)
                        .spacing([8.0, 2.0])
                        .show(ui, |ui| {
                            ui.label(format!("オノマトペ向けフォント ({}書体)", pack.font_count));
                            ui.label(format!("{} — Google Fonts 提供", pack.font_license));
                            ui.end_row();

                            ui.label(format!("被写体分離 ({})", pack.model_id));
                            ui.label(format!("{} — ZhengPeng7/BiRefNet", pack.model_license));
                            ui.end_row();
                        });
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new("各ライセンス全文は追加パック内に同梱されています。")
                            .size(10.0)
                            .color(ui.visuals().weak_text_color()),
                    );
                }

                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    if ui.button("閉じる").clicked() {
                        self.show_about_dialog = false;
                    }
                });
            });
        if !open || escape_pressed {
            self.show_about_dialog = false;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ai_colorize_about_credits_show_license_and_notice_location() {
        use egui_kittest::kittest::Queryable;
        let mut harness = crate::test_ui::builder()
            .with_size(eframe::egui::vec2(600.0, 340.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(super::draw_ai_colorize_credits);
        harness.run();
        harness.get_by_label("AI 着色");
        harness.get_by_label("追加モデル: Sana Manga Coloring v1 (Apache License 2.0)。");
        harness.get_by_label(r"モデルの LICENSE と NOTICE は、データフォルダ内の addons\sana-colorize\ に保存されます。");
        harness.get_by_label(
            "追加モデル: Manga Light Colorizer V6 (CC BY-NC-SA 4.0、作者: sharky172)。",
        );
        harness.get_by_label(
            "本体には同梱せず、利用者の操作で mImageViewer の GitHub Releases から取得します。",
        );
        harness.get_by_label("入手元: Hugging Face sharky172/manga-light-colorizer");
        harness.get_by_label(r"モデルの LICENSE と NOTICE は、データフォルダ内の addons\light-v6-colorize\ に保存されます。");
    }

    #[test]
    fn x_post_invitation_and_hashtag_url_match_approved_values() {
        assert_eq!(
            super::X_POST_INVITATION,
            "使ってみた感想や便利な使い方を、ハッシュタグ #mImageViewer を付けて X に投稿してもらえると嬉しいです。"
        );
        assert_eq!(super::X_HASHTAG_URL, "https://x.com/hashtag/mImageViewer");
    }

    mod gpu_tests {
        #[test]
        fn auto_tag_model_credits_snapshot_light_and_dark() {
            use egui_kittest::kittest::Queryable;
            let mut snapshots = egui_kittest::SnapshotResults::default();
            for (name, theme) in [
                (
                    "auto_tag_model_credits_light",
                    crate::os_theme::ResolvedTheme::Light,
                ),
                (
                    "auto_tag_model_credits_dark",
                    crate::os_theme::ResolvedTheme::Dark,
                ),
            ] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(eframe::egui::vec2(436.0, 180.0))
                    .build_ui(move |ui| {
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        super::super::draw_auto_tag_credits(ui);
                    });
                harness.run();
                harness.get_by_label("AI タグ付け");
                harness
                    .get_by_label("追加モデル: KaraKaraWitch/haruka-tagger (Apache License 2.0)。");
                harness.get_by_label("土台のモデル: timm/eva02_base_patch14_448 (MIT)。");
                harness.get_by_label("モデルの LICENSE と NOTICE は、環境設定の「AI タグ付け」から保存先フォルダを開いて確認できます。");
                harness.snapshot(name);
                snapshots.extend(harness.take_snapshot_results());
            }
            snapshots.unwrap();
        }
    }

    #[test]
    fn egui037_about_builtin_scrollarea_mouse_drag_changes_offset() {
        use eframe::egui;
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.show_about_dialog = true;
        let draw = |app: &mut crate::app::App, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 500.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| app.show_about_dialog_window(&ctx),
            )
            .drop_without_applying_deltas();
        };
        for _ in 0..4 {
            draw(&mut app, vec![]);
        }
        let geometry = || {
            ctx.data(|data| {
                data.get_temp::<(egui::Rect, f32)>(egui::Id::unique("about_outer_scroll_geometry"))
                    .unwrap()
            })
        };
        let (clip, before) = geometry();
        let start = egui::pos2(clip.right() - 28.0, clip.center().y);
        let end = start - egui::vec2(0.0, 75.0);
        draw(&mut app, vec![egui::Event::PointerMoved(start)]);
        draw(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        draw(&mut app, vec![egui::Event::PointerMoved(end)]);
        draw(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        draw(&mut app, vec![]);
        let (after_clip, after) = geometry();
        assert!(
            (after_clip.min - clip.min).length() < 1.0,
            "drag scroll must retain the Window position"
        );
        assert!(
            before - after > 20.0,
            "actual built-in ScrollArea offset must advance on mouse drag: before={before}, after={after}"
        );
    }

    use super::{
        DAV1D_LICENSE, EGUI_LICENSE_APACHE, EGUI_LICENSE_MIT, FREETYPE_ATTRIBUTION,
        IJG_ATTRIBUTION, LIBAVIF_LICENSE, LIBJPEG_TURBO_LICENSE, LIBRAW_LICENSE, LIBYUV_LICENSE,
        PDFIUM_LICENSE, ZLIB_LICENSE,
    };

    #[test]
    fn embedded_ai_model_licenses_and_package_entries_match() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let text = super::AI_MODELS_LICENSE;
        assert_eq!(
            text,
            std::fs::read_to_string(root.join("AI-MODELS-LICENSE.txt")).unwrap()
        );
        for copyright in [
            "Copyright (c) 2021, Xintao Wang",
            "Copyright (c) 2022 bilibili",
        ] {
            assert!(text.contains(copyright), "{copyright}");
        }
        let bsd = text.split_once("BSD 3-Clause License").unwrap().1;
        let bsd = format!(
            "BSD 3-Clause License{}",
            bsd.split("========================================================================")
                .next()
                .unwrap()
        );
        let upstream =
            std::fs::read_to_string(root.join("tools/hq_model/realesrgan-LICENSE.txt")).unwrap();
        assert_eq!(bsd.trim_end(), upstream.trim_end());
        let mit_body = concat!(
            "Permission is hereby granted, free of charge, to any person obtaining a copy\n",
            "of this software and associated documentation files (the \"Software\"), to deal\n",
            "in the Software without restriction, including without limitation the rights\n",
            "to use, copy, modify, merge, publish, distribute, sublicense, and/or sell\n",
            "copies of the Software, and to permit persons to whom the Software is\n",
            "furnished to do so, subject to the following conditions:\n\n",
            "The above copyright notice and this permission notice shall be included in all\n",
            "copies or substantial portions of the Software.\n\n",
            "THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR\n",
            "IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,\n",
            "FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE\n",
            "AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER\n",
            "LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,\n",
            "OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE\n",
            "SOFTWARE."
        );
        for copyright in [
            "Copyright (c) 2022 bilibili",
            "Copyright (c) 2024 Picsart AI Research (PAIR)",
        ] {
            let expected = format!("MIT License\n\n{copyright}\n\n{mit_body}");
            assert!(
                text.contains(&expected),
                "complete MIT text missing: {copyright}"
            );
        }

        let installer = std::fs::read_to_string(root.join("installer/mimageviewer.iss")).unwrap();
        let portable = std::fs::read_to_string(root.join("scripts/build-portable.ps1")).unwrap();
        let files = installer
            .split_once("[Files]")
            .unwrap()
            .1
            .split("\n[")
            .next()
            .unwrap();
        let copies = portable
            .split_once("$copies = @(")
            .unwrap()
            .1
            .split("\n)")
            .next()
            .unwrap();
        // Ignore PowerShell block comments as well as line comments. Only actual
        // Source / hashtable entries in the two package lists satisfy the check.
        let mut active_copies = String::new();
        let mut rest = copies;
        while let Some((active, comment)) = rest.split_once("<#") {
            active_copies.push_str(active);
            rest = comment.split_once("#>").unwrap().1;
        }
        active_copies.push_str(rest);
        for file in ["AI-MODELS-LICENSE.txt", "YUNET-LICENSE.txt"] {
            assert!(root.join(file).is_file(), "{file}");
            let source = format!("Source: \"..\\{file}\"");
            assert!(
                files.lines().any(|line| {
                    let mut fields = line.trim().split(';').map(str::trim);
                    fields.next() == Some(source.as_str())
                        && fields.any(|field| field == r#"DestDir: "{app}""#)
                }),
                "installer [Files] must carry {file}"
            );
            let copy = format!("@{{ src = '{file}'; dst = '{file}' }}");
            assert!(
                active_copies.lines().any(|line| line.trim() == copy),
                "portable $copies must carry {file}"
            );
        }
    }

    #[test]
    fn detect_yunet_license_matches_bundled_notice() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            super::YUNET_LICENSE,
            std::fs::read_to_string(root.join("YUNET-LICENSE.txt")).unwrap()
        );
        assert_eq!(
            super::YUNET_LICENSE,
            std::fs::read_to_string(root.join("vendor/models/face_detection_yunet_LICENSE.txt"))
                .unwrap()
        );
        assert!(super::YUNET_LICENSE.contains("MIT License"));
        assert!(super::YUNET_LICENSE.contains("Copyright (c) 2020 Shiqi Yu"));
    }

    #[test]
    fn embedded_raw_notices_equal_tracked_files_with_bsd_and_ijg_attribution() {
        for (file, embedded) in [
            ("LIBRAW-LICENSE.txt", LIBRAW_LICENSE),
            ("PDFIUM-LICENSE.txt", PDFIUM_LICENSE),
            ("LIBAVIF-LICENSE.txt", LIBAVIF_LICENSE),
            ("DAV1D-LICENSE.txt", DAV1D_LICENSE),
            ("LIBYUV-LICENSE.txt", LIBYUV_LICENSE),
            ("ZLIB-LICENSE.txt", ZLIB_LICENSE),
            ("LIBJPEG-TURBO-LICENSE.txt", LIBJPEG_TURBO_LICENSE),
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
            assert_eq!(embedded, std::fs::read_to_string(path).unwrap(), "{file}");
        }
        assert!(LIBRAW_LICENSE.contains("COMMON DEVELOPMENT AND DISTRIBUTION LICENSE"));
        assert!(LIBRAW_LICENSE.contains("DCB and FBDD are Copyright (C) 2010,  Jacek Gozdz"));
        assert!(LIBRAW_LICENSE.contains("Redistributions in binary form must reproduce the above"));
        assert!(LIBRAW_LICENSE.contains("THIS SOFTWARE IS PROVIDED BY ROLAND KARLSSON"));
        assert!(ZLIB_LICENSE.contains("1995-2022 Jean-loup Gailly and Mark Adler"));
        assert!(ZLIB_LICENSE.contains("This notice may not be removed or altered"));
        assert!(LIBJPEG_TURBO_LICENSE.contains(IJG_ATTRIBUTION));
        assert!(PDFIUM_LICENSE.contains(FREETYPE_ATTRIBUTION));
        assert!(LIBJPEG_TURBO_LICENSE.contains("Copyright (C)2009-2024 D. R. Commander."));
        assert!(LIBJPEG_TURBO_LICENSE.contains("Redistributions in binary form must reproduce"));
        assert!(LIBJPEG_TURBO_LICENSE.contains("LEGAL ISSUES"));
    }

    #[test]
    fn pdfium_notices_match_all_vendor_files_and_version() {
        // Keep the format in one place: generation and checking use the same script.
        let regenerate = "python scripts/generate-pdfium-license.py";
        let output = std::process::Command::new("python")
            .args(["scripts/generate-pdfium-license.py", "--check"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap_or_else(|error| {
                panic!("Cannot check PDFium notices: {error}; run {regenerate}")
            });
        assert!(
            output.status.success(),
            "PDFium notices are stale or could not be checked. Run {regenerate}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }

    #[test]
    fn egui_license_texts_are_embedded_with_attribution() {
        assert!(EGUI_LICENSE_MIT.contains("Copyright (c) 2018-2021 Emil Ernerfeldt"));
        assert!(EGUI_LICENSE_APACHE.contains("Apache License"));
        assert!(EGUI_LICENSE_APACHE.contains("Version 2.0, January 2004"));
    }

    #[test]
    fn ai_worker_credits_snapshot_light_and_dark() {
        use super::VLM_WORKER_LICENSE;
        use egui_kittest::kittest::Queryable;
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (name, theme) in [
            (
                "ai_worker_credits_light",
                crate::os_theme::ResolvedTheme::Light,
            ),
            (
                "ai_worker_credits_dark",
                crate::os_theme::ResolvedTheme::Dark,
            ),
        ] {
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(520.0, 300.0))
                .build_ui(move |ui| {
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ui.ctx());
                        fonts_ready = true;
                        ui.ctx().request_repaint();
                        return;
                    }
                    crate::os_theme::apply_resolved(ui.ctx(), theme);
                    super::draw_ai_worker_credits(ui);
                });
            harness.run();
            harness.get_by_label("AI 説明文・文字起こし");
            harness.get_by_label("llama.cpp / whisper.cpp / ggml (MIT) を使用しています。");
            harness.snapshot(name);
            snapshots.extend(harness.take_snapshot_results());
            // 同じ全文を開き、静的リンクした whisper.cpp の表記まで含むことを確認する。
            harness
                .get_by_label("AI 説明文・文字起こしのライセンス・著作権表記 全文")
                .click();
            harness.run();
            harness.get_by_label(VLM_WORKER_LICENSE);
            assert!(VLM_WORKER_LICENSE.contains("whisper.cpp source: v1.9.5"));
        }
        snapshots.unwrap();
    }

    #[test]
    fn miv_sound_credits_snapshot_light_and_narrow_dark() {
        use egui_kittest::kittest::Queryable;
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (name, theme, width) in [
            (
                "miv_sound_credits_light",
                crate::os_theme::ResolvedTheme::Light,
                480.0,
            ),
            (
                "miv_sound_credits_narrow_dark",
                crate::os_theme::ResolvedTheme::Dark,
                280.0,
            ),
        ] {
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(width, 180.0))
                .build_ui(move |ui| {
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ui.ctx());
                        fonts_ready = true;
                        ui.ctx().request_repaint();
                        return;
                    }
                    crate::os_theme::apply_resolved(ui.ctx(), theme);
                    super::draw_miv_sound_credits(ui);
                });
            harness.run();
            harness.get_by_label("Copyright (c) 2026, Yoshiyuki Kobayashi");
            harness.get_by_label("Copyright (c) 2025-2026, Yoshiyuki Kobayashi");
            harness.get_by_label("Based on EffeTune / EffeTune Mixwright by Frieve");
            harness.snapshot(name);
            snapshots.extend(harness.take_snapshot_results());
        }
    }

    // cfg を付けず、通常構成と portable 構成の両方で同じ登録・本文を検査する。
    #[test]
    fn harmnet_notice_is_registered_with_embedded_mit_license_in_every_build_flavor() {
        use super::HARMNET_NOTICE;
        assert_eq!(HARMNET_NOTICE.0, "EffeTune Note Spectrogram (HarmNet L)");
        assert!(HARMNET_NOTICE.1.contains("MIT"));
        let license = HARMNET_NOTICE.2;
        assert!(license.contains("Copyright (c) 2025-2026, Yoshiyuki Kobayashi"));
        assert!(license.contains("Permission is hereby granted, free of charge"));
        assert!(license.contains("THE SOFTWARE IS PROVIDED \"AS IS\""));
        let tracked = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("third_party/effetune-harmnet/LICENSE"),
        )
        .expect("HarmNet MIT license must be present");
        assert_eq!(license, tracked);
    }

    #[test]
    fn pdfium_and_harmnet_notices_are_drawn_and_can_be_opened_in_every_build_flavor() {
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.show_about_dialog = true;
        // Isolate the optional pack from the fixture; the dialog uses its normal
        // rendering path, including the notice grid and collapsing license text.
        app.editing_pack_about_loaded = true;
        app.editing_pack_about = None;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(eframe::egui::vec2(900.0, 2000.0))
            .build_ui_state(
                move |root_ui, app: &mut crate::app::AppTestEnvForTest| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    app.show_about_dialog_window(ctx);
                },
                app,
            );
        harness.run();
        harness.get_by_label("PDFium");
        harness.get_by_label("BSD-3-Clause — The PDFium Authors");
        harness.get_by_label("DirectML");
        harness.get_by_label("Microsoft の再頒布ライセンス");
        harness.get_by_label(FREETYPE_ATTRIBUTION);
        harness.get_by_label("EffeTune Note Spectrogram (HarmNet L)");
        for (title, license) in [
            ("DirectML ライセンス 全文", super::DIRECTML_LICENSE),
            (
                "DirectML サードパーティの著作権表記 全文",
                super::DIRECTML_NOTICES,
            ),
            (
                "PDFium と内部部品のライセンス・著作権表記 全文",
                PDFIUM_LICENSE,
            ),
            (
                "EffeTune Note Spectrogram (HarmNet L) — MIT License 全文",
                super::HARMNET_NOTICE.2,
            ),
            (
                "同梱の AI モデル (Real-ESRGAN / Real-CUGAN / MI-GAN) のライセンス・著作権表記 全文",
                super::AI_MODELS_LICENSE,
            ),
        ] {
            assert!(
                harness.query_by_label(license).is_none(),
                "the full text starts collapsed: {title}"
            );
            harness.get_by_label(title).click_accesskit();
            harness.run();
            harness.get_by_label(license);
            // Close it again so later notices stay in the visible dialog area.
            harness.get_by_label(title).click_accesskit();
            harness.run();
        }
    }

    #[test]
    fn effetune_notice_texts_include_attribution_and_match_vendor_when_present() {
        use super::EFFETUNE_NOTICES;
        let main_notice = EFFETUNE_NOTICES[0].2;
        assert!(main_notice.contains("Copyright (c) 2026, Yoshiyuki Kobayashi"));
        assert!(main_notice.contains("Copyright (c) 2025-2026, Yoshiyuki Kobayashi"));
        assert!(main_notice.contains("Steinberg Media Technologies GmbH"));
        assert!(main_notice.contains("MIT License"));
        assert!(EFFETUNE_NOTICES[2].2.contains("PFFFT"));
        assert!(
            EFFETUNE_NOTICES[2]
                .2
                .contains("fdlibm 5.3 (atan and atan2)")
        );
        assert!(
            EFFETUNE_NOTICES[2]
                .2
                .contains("Copyright (C) 1993 by Sun Microsystems, Inc.")
        );
        assert_eq!(EFFETUNE_NOTICES.len(), 3);
        let upstream = EFFETUNE_NOTICES[0].2;
        for attribution in [
            "lie v3.3.0",
            "Calvin Metcalf, Jordan Harband",
            "immediate v3.0.6",
            "Brian Cavalier",
            "setImmediate v1.0.5",
            "Donavon West, and Domenic Denicola",
            "pako v1.0.11 - zlib-derived code",
            "Jean-loup Gailly and Mark Adler",
            "Vitaly Puzrin and Andrey Tupitsin",
        ] {
            assert!(upstream.contains(attribution), "missing: {attribution}");
        }
        for &(_, relative_path, embedded) in EFFETUNE_NOTICES {
            let tracked = std::fs::read(
                std::path::Path::new(env!("MIV_SOUND_NOTICES_DIR")).join(relative_path),
            )
            .expect("Approved EffeTune notice must be present");
            assert_eq!(
                embedded.as_bytes(),
                tracked,
                "notice differs: {relative_path}"
            );
        }
        for attribution in ["Emscripten", "University of Illinois", "musl", "Node.js"] {
            assert!(
                EFFETUNE_NOTICES[2].2.contains(attribution),
                "missing: {attribution}"
            );
        }

        let vendor = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(crate::miv_sound_config::SOURCE_ROOT)
            .join(crate::miv_sound_config::BUNDLE_NAME);
        if !vendor.exists() {
            return;
        }
        let vendor_version = std::fs::read_to_string(vendor.parent().unwrap().join("VERSION"))
            .expect("EffeTune vendor VERSION must be present");
        assert_eq!(vendor_version.trim(), crate::miv_sound_config::VERSION);
        for &(_, relative_path, embedded) in EFFETUNE_NOTICES {
            let source = std::fs::read(vendor.join(relative_path))
                .expect("EffeTune vendor notice must be present");
            assert_eq!(
                embedded.as_bytes(),
                source,
                "notice differs: {relative_path}"
            );
        }
    }
}

// Source-backed inventory: the product currently has individual draw calls,
// not a shared license registry. Keep release code and draw order untouched.
#[cfg(test)]
impl App {
    pub(crate) fn dialog_stability_license_inventory() -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut errors = Vec::new();
        let Some((source, _)) = include_str!("about.rs").split_once("mod tests {") else {
            return (
                Vec::new(),
                Vec::new(),
                vec!["license inventory cannot locate the product/test source boundary".to_owned()],
            );
        };
        let mut all = Vec::new();
        for (offset, _) in source.match_indices("draw_license_text(") {
            if source[..offset].ends_with("fn ") {
                continue;
            }
            let args = &source[offset + "draw_license_text(".len()..];
            let Some((_, title)) = args.split_once(',') else {
                errors.push(format!(
                    "license call at byte {offset} has no ui argument separator"
                ));
                continue;
            };
            let title = title.trim_start();
            let name = if let Some(title) = title.strip_prefix('"') {
                let Some((title, _)) = title.split_once('"') else {
                    errors.push(format!(
                        "license call at byte {offset} has no closing title quote"
                    ));
                    continue;
                };
                title.to_owned()
            } else {
                if !title.starts_with("&format!(")
                    || !title
                        .split_once("),")
                        .is_some_and(|(expression, _)| expression.contains("HARMNET_NOTICE.0"))
                {
                    errors.push(format!(
                        "unhandled license title expression at byte {offset}"
                    ));
                    continue;
                }
                format!("{} — MIT License 全文", HARMNET_NOTICE.0)
            };
            if all.contains(&name) {
                errors.push(format!("duplicate license call {name}"));
            }
            all.push(name);
        }
        // show_about_dialog_window draws DirectML before the three credit helpers.
        if let Some(first) = all
            .iter()
            .position(|name| name == "DirectML ライセンス 全文")
        {
            let first = all.remove(first);
            all.insert(0, first);
        } else {
            errors.push("license inventory is missing DirectML first notice".to_owned());
        }
        all.extend(
            EFFETUNE_NOTICES
                .iter()
                .map(|(title, _, _)| title.to_string()),
        );
        let mut selected = Vec::new();
        if let (Some(first), Some(last)) = (all.first(), all.last()) {
            selected.extend([first.clone(), last.clone()]);
        } else {
            errors.push("license inventory has no first/last notice".to_owned());
        }
        if let Some(longest) = all.iter().max_by_key(|name| name.chars().count()) {
            selected.push(longest.clone());
        } else {
            errors.push("license inventory has no longest notice".to_owned());
        }
        // Common helper: long embedded notice and its nested scrolling; separate
        // EFFETUNE loop: tuple IDs instead of helper string IDs (about.rs:83/462).
        selected.push("PDFium と内部部品のライセンス・著作権表記 全文".to_owned());
        if let Some((title, _, _)) = EFFETUNE_NOTICES.first() {
            selected.push((*title).to_owned());
        } else {
            errors.push("license inventory has no EFFETUNE notice".to_owned());
        }
        selected.sort();
        selected.dedup();
        for name in &selected {
            if !all.contains(name) {
                errors.push(format!("selected license is missing from census: {name}"));
            }
        }
        (all, selected, errors)
    }
}
