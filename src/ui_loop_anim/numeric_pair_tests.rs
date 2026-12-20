use super::*;
use egui_kittest::kittest::{NodeT, Queryable};
use local_adjust_core::{LocalMask, PairEndpoint, RadialGradientMask, RangeMask};

#[derive(Clone, Copy)]
enum Case {
    X,
    Y,
    Luma,
}
impl Case {
    fn mask(self, lower: f32, upper: f32) -> AnimMask {
        AnimMask {
            source: match self {
                Self::Luma => LocalMask::LumaRange(RangeMask {
                    min: lower,
                    max: upper,
                    ..Default::default()
                }),
                _ => LocalMask::RadialGradient(RadialGradientMask {
                    initialized: true,
                    inner_radius: lower,
                    inner_radius_y: lower,
                    outer_radius: upper,
                    outer_radius_y: upper,
                    ..Default::default()
                }),
            },
            ..Default::default()
        }
    }
    fn pair(self, mask: &AnimMask) -> (f32, f32) {
        match &mask.source {
            LocalMask::LumaRange(p) => (p.min, p.max),
            LocalMask::RadialGradient(p) => match self {
                Self::X => (p.inner_radius, p.outer_radius),
                _ => (p.inner_radius_y, p.outer_radius_y),
            },
            _ => unreachable!(),
        }
    }
    fn label(self, lower: bool) -> &'static str {
        match (self, lower) {
            (Self::X, true) => "内側の横半径",
            (Self::X, false) => "外側の横半径",
            (Self::Y, true) => "内側の縦半径",
            (Self::Y, false) => "外側の縦半径",
            (Self::Luma, true) => "明るさの下限",
            (Self::Luma, false) => "明るさの上限",
        }
    }
    fn range(self, sibling: f32, lower: bool) -> Option<std::ops::RangeInclusive<f32>> {
        let endpoint = if lower {
            PairEndpoint::Lower
        } else {
            PairEndpoint::Upper
        };
        unit_mask_edit_range(match self {
            Self::Luma => local_adjust_core::luma_range_edit_range(sibling, endpoint),
            _ => local_adjust_core::radial_mask_edit_range(sibling, endpoint),
        })
    }
}

#[test]
fn loop_anim_numeric_pair_1031_actual_editors_preserve_text_and_sibling() {
    for case in [Case::X, Case::Y, Case::Luma] {
        for lower in [false, true] {
            for initial in [(0.1, 0.2), (0.3, 0.9)] {
                let mut h = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(700., 1600.))
                    .build_ui_state(
                        |ui, state: &mut (AnimMask, bool)| {
                            state.1 = mask_controls(ui, &mut state.0, [64, 48]);
                            let _ = ui.button("Outside");
                        },
                        (case.mask(initial.0, initial.1), false),
                    );
                h.run_steps(3);
                let label = case.label(lower);
                h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
                    .click();
                h.run_steps(2);
                h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                h.run_steps(1);
                let mut text = String::new();
                for ch in "0.25".chars() {
                    text.push(ch);
                    h.event(egui::Event::Text(ch.to_string()));
                    h.run_steps(2);
                    let node = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label);
                    assert!(node.is_focused());
                    assert_eq!(node.accesskit_node().value(), Some(text.clone()));
                    let sibling = if lower { initial.1 } else { initial.0 };
                    let range = case.range(sibling, lower).unwrap();
                    let expected = text
                        .parse::<f32>()
                        .unwrap()
                        .clamp(*range.start(), *range.end());
                    assert_eq!(
                        case.pair(&h.state().0),
                        if lower {
                            (expected, sibling)
                        } else {
                            (sibling, expected)
                        }
                    );
                }
                let before = h.state().0.clone();
                h.get_by_label("Outside").click();
                h.run_steps(3);
                assert_eq!(h.state().0, before);
            }
        }
    }
}

#[test]
fn loop_anim_numeric_pair_1031_idle_and_empty_ranges_do_not_write_imported_pairs() {
    for case in [Case::X, Case::Y, Case::Luma] {
        for (lower, upper) in [(0.8, 0.2), (2., -1.)] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700., 1600.))
                .build_ui_state(
                    |ui, state: &mut (AnimMask, bool)| {
                        state.1 = mask_controls(ui, &mut state.0, [64, 48]);
                    },
                    (case.mask(lower, upper), false),
                );
            let before = h.state().0.clone();
            h.run_steps(4);
            assert_eq!(h.state().0, before);
            assert!(!h.state().1);
            if lower == 2. {
                for lower in [false, true] {
                    let (target_node, target_tree) = h
                        .get_by_role_and_label(egui::accesskit::Role::SpinButton, case.label(lower))
                        .accesskit_node()
                        .locate();
                    h.event(egui::Event::AccessKitActionRequest(
                        egui::accesskit::ActionRequest {
                            action: egui::accesskit::Action::SetValue,
                            target_tree,
                            target_node,
                            data: Some(egui::accesskit::ActionData::NumericValue(0.25)),
                        },
                    ));
                    h.run_steps(2);
                    assert_eq!(h.state().0, before);
                    assert!(!h.state().1);
                }
            }
        }
    }
}
