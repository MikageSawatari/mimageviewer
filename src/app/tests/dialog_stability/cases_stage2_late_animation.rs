//! Child windows of the full-screen animation tools.
use super::cases_stage2_late::case;
use super::*;
use egui::accesskit::Role;

const BOOKS: [&str; 2] = ["検証の本A", "検証の本B"];

fn export(app: &mut App, ctx: &egui::Context, gif: bool) {
    // book_shelf.rs:182 / book_export.rs:55: a completed in-memory shelf snapshot
    // prevents ensure_book_list_loaded from starting a real directory-list worker.
    let root = crate::data_dir::get().join("books");
    app.settings.book_root = Some(root.clone());
    assert!(app.book_op_pending.is_none());
    let rows = BOOKS
        .iter()
        .map(|name| crate::books::BookInfo {
            name: (*name).into(),
            path: root.join(name),
            page_count: 0,
        })
        .collect::<Vec<_>>();
    // book_order.rs:109: existing conversion builds the snapshot/token without I/O.
    app.book_shelf.snapshot = Some(rows.into());
    app.dialog_stability_flipbook_export(ctx, gif);
}

pub(super) fn cases() -> Vec<Case> {
    let mut flipbook = case(
        "flipbook_export",
        "パラパラ再生の書き出し",
        || egui::Id::unique("flipbook_export_dialog"),
        |app, ctx| export(app, ctx, false),
        choices(false),
    );
    flipbook.reason = Some("flipbook");
    flipbook.ordered_choices = true;
    let mut gif = case(
        "flipbook_export_gif",
        "パラパラ再生の書き出し",
        || egui::Id::unique("flipbook_export_dialog"),
        |app, ctx| export(app, ctx, true),
        choices(true),
    );
    gif.reason = Some("flipbook");
    gif.ordered_choices = true;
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
        // anim_export_ui.rs:263-289/387-391: changes draft destination/overwrite values only; folder picker and Save are never pressed.
        out.push(Choice::click(Role::RadioButton, text));
    }
    for text in ["MP4", "GIF"] {
        // ui_flipbook/export.rs:578: format changes are measured by the MP4 case; GIF stays fixed while its sizes are exercised.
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
        // ui_flipbook/export.rs:589-596: MP4-only size values; the GIF fixture never renders these controls.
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
        // ui_flipbook/export.rs:589-596: all GIF sizes are exercised with format switching disabled in the separate GIF case.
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
        // ui_flipbook/export.rs:578/589-602: changes the in-memory format/dimensions/aspect; no encoding is started.
        out.push(Choice::click(Role::Button, text));
    }
    // anim_export_ui.rs:283 / destination_ui.rs:87: selecting Book changes only
    // the operation-local book name. Keep it last: it hides overwrite radios.
    out.push(Choice::click(Role::RadioButton, "本"));
    // anim_export_ui.rs:345: both fixed names are draft values; Save/ChooseFolder
    // are never clicked, so no encoder, append reservation, or filesystem write runs.
    out.push(Choice::combo("書き出し先の本", &[BOOKS[1], BOOKS[0]]));
    out
}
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
