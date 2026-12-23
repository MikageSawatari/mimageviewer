//! Child windows of the full-screen animation tools.
use super::cases_stage2_late::case;
use super::*;
use egui::accesskit::Role;

pub(super) fn cases() -> Vec<Case> {
    let mut flipbook = case(
        "flipbook_export",
        "パラパラ再生の書き出し",
        || egui::Id::unique("flipbook_export_dialog"),
        |app, ctx| app.dialog_stability_flipbook_export(ctx, false),
        choices(false),
    );
    flipbook.reason = Some("flipbook");
    let mut gif = case(
        "flipbook_export_gif",
        "パラパラ再生の書き出し",
        || egui::Id::unique("flipbook_export_dialog"),
        |app, ctx| app.dialog_stability_flipbook_export(ctx, true),
        choices(true),
    );
    gif.reason = Some("flipbook");
    let mut draft = case(
        "loop_anim_draft_confirmation",
        "捨てて新しく始める",
        || egui::Id::unique("loop_anim_confirmation"),
        |app, _| app.dialog_stability_loop_draft(),
        vec![
            // ui_loop_anim.rs:4422/4429: accepting discards a draft and begins source loading; never submit it.
            Choice::skip(
                Role::Button,
                "捨てて新しく始める",
                "Would discard a draft and load the source",
            ),
        ],
    );
    draft.reason = Some("loop_anim");
    vec![flipbook, gif, draft]
}
fn choices(gif: bool) -> Vec<Choice> {
    let mut out = vec![];
    for text in ["フォルダ", "元と同じフォルダ", "連番", "スキップ", "上書き"]
    {
        // anim_export_ui.rs::draw_naming: changes draft destination/overwrite values only; folder picker and Save are never pressed.
        out.push(Choice::click(Role::RadioButton, text));
    }
    for text in ["MP4", "GIF"] {
        // ui_flipbook/export.rs:423: format changes are measured by the MP4 case; GIF stays fixed while its sizes are exercised.
        out.push(if gif {
            Choice::skip(
                Role::Button,
                text,
                "Keep GIF fixed; format switches are exercised by flipbook_export",
            )
        } else {
            Choice::click(Role::Button, text)
        });
    }
    for text in ["720 px", "1080 px", "1280 px", "1920 px"] {
        // ui_flipbook/export.rs:445: MP4-only size values; the GIF fixture never renders these controls.
        out.push(if gif {
            Choice::skip(
                Role::Button,
                text,
                "MP4-only size; exercised by flipbook_export",
            )
        } else {
            Choice::click(Role::Button, text)
        });
    }
    for text in ["320 px", "480 px", "640 px", "800 px"] {
        // ui_flipbook/export.rs:445: all GIF sizes are exercised with format switching disabled in the separate GIF case.
        out.push(if gif {
            Choice::click(Role::Button, text)
        } else {
            Choice::skip(
                Role::Button,
                text,
                "GIF sizes are exercised by flipbook_export_gif",
            )
        });
    }
    for text in ["先頭のコマに合わせる", "16:9", "9:16", "1:1", "4:5"] {
        // ui_flipbook/export.rs:423/445/451: changes the in-memory format/dimensions/aspect; no encoding is started.
        out.push(Choice::click(Role::Button, text));
    }
    out
}
pub(super) const COVERAGE: &[(&str, &[&str])] = &[];
// Construction inventory consumes these independently of the reason inventory (whose parents are NotWindow).
pub(super) const UNAVAILABLE: &[(&str, &str)] = &[
    (
        "loop_anim_export",
        "src/ui_loop_anim.rs:81 ExportDialog requires Editing; :120..126 requires Arc<LoopAnimGpuSet>/LoopAnimPreview; src/loop_anim/render.rs:242..249 stores concrete wgpu Texture/View resources and :253 requires Device/Queue",
    ),
    (
        "loop_anim_reset_confirmation",
        "src/ui_loop_anim.rs:80 ConfirmReset holds Editing; :120..126 requires GPU resources, src/loop_anim/render.rs:242..257 requires a real wgpu Device/Queue. The ChooseDraft confirmation is covered separately.",
    ),
];
#[test]
fn dialog_stability_flipbook_export() {
    super::run("flipbook_export");
}
#[test]
fn dialog_stability_flipbook_export_gif() {
    super::run("flipbook_export_gif");
}
#[test]
fn dialog_stability_loop_anim_draft_confirmation() {
    super::run("loop_anim_draft_confirmation");
}
