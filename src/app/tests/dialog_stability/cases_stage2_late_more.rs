//! Additional worker-free stage 2 owners.
use super::cases_stage2_late::{case, live};
use super::*;
use egui::accesskit::Role;
use std::sync::{Arc, atomic::AtomicBool};

fn about_choices() -> Vec<Choice> {
    [
        "AI 説明文・文字起こしのライセンス・著作権表記 全文",
        "LibRaw ライセンス・著作権表記 全文",
        "zlib License 全文",
        "libjpeg-turbo ライセンス・著作権表記 全文",
        "libavif ライセンス・著作権表記 全文",
        "dav1d ライセンス・著作権表記 全文",
        "libyuv ライセンス・著作権表記 全文",
        "DirectML ライセンス 全文",
        "DirectML サードパーティの著作権表記 全文",
        "PDFium と内部部品のライセンス・著作権表記 全文",
        "Everything IPC 定義 (MIT) 全文",
        "EffeTune Note Spectrogram (HarmNet L) — MIT License 全文",
        "YuNet face detector — MIT License 全文",
        "egui MIT License 全文",
        "egui Apache License 2.0 全文",
        "Rust DEFLATE (MIT) licenses / copyright notices",
        "mIV Sound THIRD-PARTY-NOTICES 全文",
        "mIV Sound WebView THIRD-PARTY-NOTICES 全文",
        "mIV Sound DSP NOTICE 全文",
    ]
    .into_iter()
    .map(|title| {
        // about.rs:83/463: disclosure expands embedded license text; no hyperlink or external action is invoked.
        Choice::click(Role::DisclosureTriangle, title)
    })
    .collect()
}

pub(super) fn cases() -> Vec<Case> {
    let mut out = vec![
        case(
            "user_upscale_models",
            "検査中… (取消後は処理の終了を待つ場合があります)",
            || egui::Id::unique("user-upscale-dialog"),
            |app, _| app.dialog_stability_user_model(0),
            vec![],
        ),
        case(
            "folder_order_reset",
            "この操作は元に戻せません。",
            || egui::Id::unique("folder_order_reset_confirm"),
            |app, _| app.dialog_stability_folder_order_reset(),
            vec![],
        ),
        case(
            "vlm_model_setup",
            "ダウンロード",
            || egui::Id::unique("vlm_model_dialog"),
            |app, _| app.vlm_setup.set_confirmation_for_test(false),
            vec![],
        ),
        case(
            "depth_model_setup",
            "ダウンロード",
            || egui::Id::unique("depth_model_dialog"),
            |app, _| app.depth_setup.dialog_stability_confirm(),
            vec![],
        ),
        case(
            "mangajanai_model_setup",
            "ダウンロード",
            || egui::Id::unique("mangajanai_addon_dialog"),
            |app, _| app.mangajanai_setup.dialog_stability_confirm(),
            vec![],
        ),
        case(
            "ai_colorize_model_setup",
            "ダウンロード",
            || egui::Id::unique("sana_colorize_addon_dialog"),
            |app, _| app.sana_colorize_setup.dialog_stability_confirm(),
            vec![],
        ),
        case(
            "epub_batch_convert",
            "PDF ファイルに変換",
            || egui::Id::unique("epub_batch_convert"),
            |app, ctx| {
                app.epub_batch_convert = Some(crate::ui_dialogs::epub_batch_convert::EpubBatchPending::dialog_stability_running(ctx))
            },
            vec![],
        ),
        case(
            "about",
            "サードパーティ ライセンス",
            || window("バージョン情報"),
            |app, _| {
                app.editing_pack_about_loaded = true;
                app.editing_pack_about = None;
                app.show_about_dialog = true;
            },
            about_choices(),
        ),
        case(
            "archive_convert",
            "画像エントリを列挙しています…",
            || egui::Id::unique("archive_convert_dialog"),
            |app, ctx| {
                use crate::ui_dialogs::archive_convert::*;
                app.archive_convert = Some(Box::new(ArchiveConvertState {
                    src_path: crate::data_dir::get().join("検証用.7z"),
                    input_seq: 1,
                    format: crate::archive_converter::ArchiveFormat::SevenZ,
                    password: None,
                    password_input: String::new(),
                    phase: ArchiveConvertPhase::Scanning,
                    cancel: Arc::new(AtomicBool::new(false)),
                    rx: live(ctx, "late_archive"),
                    pending_nav: None,
                    pending_direct_nav: None,
                    allow_direct_read: false,
                    completion: ArchiveConvertCompletionPolicy::Navigation(
                        ViewerContextId::for_test(0),
                    ),
                    restore_intent: StartupListIntent::PageContinuation,
                    pending_sibling_output: None,
                    auto_fullscreen: false,
                    deferred_fullscreen: None,
                    suppress_confirm: false,
                    suppress_confirm_next_time: false,
                }));
            },
            vec![],
        ),
    ];
    for (name, kind, marker) in [
        ("user_upscale_rename", 1, "名前 (1〜64 文字):"),
        ("user_upscale_delete", 2, "削除する"),
    ] {
        let mut c = case(
            name,
            marker,
            || egui::Id::unique("user-upscale-dialog"),
            if kind == 1 {
                |app, _| app.dialog_stability_user_model(1)
            } else {
                |app, _| app.dialog_stability_user_model(2)
            },
            vec![],
        );
        // app.rs::modal_dialog_block_reason_filtered reports the visible preferences parent.
        c.reason = Some("preferences");
        out.push(c);
    }
    for c in out.iter_mut().filter(|c| c.name == "user_upscale_models") {
        // preferences.rs::show_preferences_dialog owns this child; the parent owns the overlay reason.
        c.reason = Some("preferences");
    }
    out.extend(super::cases_stage2_late_viewer::cases());
    out
}

pub(super) const COVERAGE: &[(&str, &[&str])] = &[
    ("folder_order_reset", &["folder_order_reset"]),
    ("vlm_model_setup", &["vlm_model_setup"]),
    ("depth_model_setup", &["depth_model_setup"]),
    ("mangajanai_model_setup", &["mangajanai_model_setup"]),
    ("ai_colorize_model_setup", &["ai_colorize_model_setup"]),
    ("epub_batch_convert", &["epub_batch_convert"]),
    ("about", &["about"]),
    ("archive_convert", &["archive_convert"]),
    (
        "user_upscale_models",
        &[
            "user_upscale_models",
            "user_upscale_rename",
            "user_upscale_delete",
        ],
    ),
];
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[];
macro_rules! tests { ($($name:ident),* $(,)?) => { $(#[test] fn $name() { super::run(stringify!($name).strip_prefix("dialog_stability_").unwrap()); })* }; }
tests! { dialog_stability_folder_order_reset, dialog_stability_vlm_model_setup, dialog_stability_depth_model_setup,
dialog_stability_mangajanai_model_setup, dialog_stability_ai_colorize_model_setup,
dialog_stability_epub_batch_convert, dialog_stability_about, dialog_stability_archive_convert,
dialog_stability_user_upscale_models, dialog_stability_user_upscale_rename, dialog_stability_user_upscale_delete }
