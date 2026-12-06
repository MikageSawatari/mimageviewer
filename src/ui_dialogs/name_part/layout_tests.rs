use super::*;
use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

#[test]
fn name_part_tokenizer_covers_delimiters_duplicates_numbers_and_middle_dot() {
    let name = "【作者】（作品）［巻］＜章＞〈節〉《話》「日本」『語』{a}[b](c)<d>\u{3000}_--..,,;;++&&##==~~～～ 123 作者 A・B";
    let parts = name_parts(name);
    assert_eq!(
        parts.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        [
            "作者", "作品", "巻", "章", "節", "話", "日本", "語", "a", "b", "c", "d", "123", "A・B"
        ]
    );
    for part in parts {
        assert_eq!(char_slice(name, part.range), part.text);
    }
    for empty in ["", "　 _-.[ ]", "\t\r\n"] {
        assert!(name_parts(empty).is_empty());
    }
}

#[test]
fn name_part_unicode_ranges_are_char_based_and_preserve_first_occurrence() {
    let name = "[著者😀] 話📚 e\u{301} 著者😀 ０３";
    let parts = name_parts(name);
    assert_eq!(
        parts[0],
        NamePart {
            text: "著者😀".into(),
            range: (1, 4)
        }
    );
    assert_eq!(
        parts[1],
        NamePart {
            text: "話📚".into(),
            range: (6, 8)
        }
    );
    assert_eq!(parts.len(), 4);
    for part in parts {
        assert_eq!(char_slice(name, part.range), part.text);
    }
    assert_eq!(char_slice(name, (2, 4)), "者😀");
}

#[test]
fn name_part_word_row_is_hidden_only_for_one_whole_name_word() {
    for (name, visible) in [
        ("作者A", false),
        ("[作者A]", true),
        ("[作者A] 作者A", true),
        (" 作者A ", true),
        ("", false),
        ("---", false),
        ("第01話", false),
    ] {
        assert_eq!(has_parts_row(name, &name_parts(name)), visible, "{name}");
    }
    let name = (0..1200)
        .map(|i| format!("語{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(name_parts(&name).len(), 1200, "no token count limit");
}

struct LayoutState {
    name: String,
    parts: Vec<NamePart>,
    selection: (usize, usize),
    focus: Option<(usize, usize)>,
    open: bool,
    action: Option<Action>,
}

fn harness(name: String, scale: f32) -> Harness<'static, LayoutState> {
    let selection = (0, name.chars().count());
    let state = LayoutState {
        parts: name_parts(&name),
        name,
        selection,
        focus: Some(selection),
        open: true,
        action: None,
    };
    let mut ready = false;
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            move |ui, state: &mut LayoutState| {
                let ctx = ui.ctx();
                if !ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::settings::apply_ui_scale_factor(ctx, scale);
                    ready = true;
                    ctx.request_repaint();
                    return;
                }
                if state.open && state.action.is_none() {
                    let (open, action) = draw_name_part_window(
                        ctx,
                        &state.name,
                        &state.parts,
                        &[Ok(()); 3],
                        Ok(()),
                        &mut state.selection,
                        &mut state.focus,
                    );
                    state.open = open;
                    state.action = action;
                }
            },
            state,
        );
    h.run_steps(8);
    h
}

fn long_names() -> Vec<String> {
    vec![
        format!("[{}] 長い名前", "非常に長い日本語の語".repeat(100)),
        format!(
            "[作者] {}",
            (0..180)
                .map(|i| format!("シリーズ第{i:03}話"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "切れ目のない長い日本語の名前".repeat(150),
    ]
}

fn assert_fixed_controls(h: &Harness<'_, LayoutState>, scale: f32) {
    let screen = h.ctx.content_rect();
    assert!((screen.size() * scale - egui::vec2(1093.0, 614.0)).length() < 1.0);
    let field = h
        .ctx
        .read_response(NamePartDialog::input_id())
        .expect("name field");
    assert!(
        screen.contains_rect(field.rect),
        "name field: {:?}",
        field.rect
    );
    let preview = h.get_by_label_contains("選んだ文字:").rect();
    assert!(screen.contains_rect(preview), "selection: {preview:?}");
    for label in [
        "Everything で探す",
        "アイテム検索で探す",
        "この場所で絞り込む",
        "コピー",
        "タグに使う",
        "閉じる",
        "Close window",
    ] {
        let node = h.get_by_label(label);
        assert!(
            screen.contains_rect(node.rect()),
            "{scale}: {label}: {:?}",
            node.rect()
        );
    }
}

#[test]
fn name_part_small_screen_long_names_keep_every_control_visible_and_clickable() {
    for scale in [1.0, 2.0] {
        for name in long_names() {
            for (label, action) in [
                ("Everything で探す", Some(Action::Search(Kind::Everything))),
                ("アイテム検索で探す", Some(Action::Search(Kind::Metadata))),
                ("この場所で絞り込む", Some(Action::Search(Kind::Local))),
                ("コピー", Some(Action::Copy)),
                ("タグに使う", Some(Action::Tag)),
                ("閉じる", None),
                ("Close window", None),
            ] {
                let mut h = harness(name.clone(), scale);
                assert_fixed_controls(&h, scale);
                h.get_by_label(label).click();
                h.run_steps(2);
                assert_eq!(h.state().action, action, "{scale}: {label}");
                if action.is_none() {
                    assert!(!h.state().open, "{scale}: {label}");
                }
            }
        }
    }
}

fn words_geometry(h: &Harness<'_, LayoutState>) -> ScrollLayout {
    h.ctx
        .data(|data| data.get_temp(egui::Id::unique("name_part_words_geometry")))
        .expect("words scroll geometry")
}

#[test]
fn name_part_many_words_scroll_to_last_word_without_moving_fixed_controls() {
    for scale in [1.0, 2.0] {
        let name = long_names().remove(1);
        let mut h = harness(name, scale);
        assert_fixed_controls(&h, scale);
        let before = words_geometry(&h);
        before.assert_height(
            HeightExpectation::Scrolls,
            h.ctx.content_rect(),
            h.ctx.pixels_per_point(),
        );
        let copy_rect = h.get_by_label("コピー").rect();
        h.event(egui::Event::PointerMoved(before.inner.center()));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -100000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(16);
        let after = words_geometry(&h);
        after.assert_scrolled_to_end(before, h.ctx.pixels_per_point());
        assert_eq!(copy_rect, h.get_by_label("コピー").rect());
        let last = h.get_by_label("シリーズ第179話");
        assert!(
            after.inner.expand(1.0).contains_rect(last.rect()),
            "last word clipped"
        );
        last.click();
        h.run_steps(2);
        assert_eq!(
            char_slice(&h.state().name, h.state().selection),
            "シリーズ第179話"
        );
        h.get_by_label("コピー").click();
        h.run_steps(2);
        assert_eq!(h.state().action, Some(Action::Copy));
    }
}
