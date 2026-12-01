//! Pure operations for the five content-category filter buttons.

pub(crate) const CATEGORY_LABELS: [&str; 5] =
    ["未判定", "全年齢", "やや注意", "成人向け寄り", "成人向け"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CategoryFilterOp {
    Toggle,
    Solo,
    SoloWithUnclassified,
    Threshold,
    AllOn,
}

/// Matches the existing rating buttons, including a second modified click
/// restoring all buckets and Ctrl+Shift on bucket zero acting like Ctrl.
pub(crate) fn category_filter_op_for_click(
    filter: &[bool; 5],
    idx: usize,
    ctrl: bool,
    shift: bool,
) -> CategoryFilterOp {
    if ctrl && shift && idx >= 1 {
        if (0..5).all(|i| filter[i] == (i == 0 || i == idx)) {
            CategoryFilterOp::AllOn
        } else {
            CategoryFilterOp::SoloWithUnclassified
        }
    } else if ctrl {
        if (0..5).all(|i| filter[i] == (i == idx)) {
            CategoryFilterOp::AllOn
        } else {
            CategoryFilterOp::Solo
        }
    } else if shift {
        if (0..5).all(|i| filter[i] == (i >= idx)) {
            CategoryFilterOp::AllOn
        } else {
            CategoryFilterOp::Threshold
        }
    } else {
        CategoryFilterOp::Toggle
    }
}

pub(crate) fn apply_category_filter_op(filter: &mut [bool; 5], op: CategoryFilterOp, idx: usize) {
    match op {
        CategoryFilterOp::Toggle => filter[idx] = !filter[idx],
        CategoryFilterOp::Solo => {
            for (i, enabled) in filter.iter_mut().enumerate() {
                *enabled = i == idx;
            }
        }
        CategoryFilterOp::SoloWithUnclassified => {
            for (i, enabled) in filter.iter_mut().enumerate() {
                *enabled = i == 0 || i == idx;
            }
        }
        CategoryFilterOp::Threshold => {
            for (i, enabled) in filter.iter_mut().enumerate() {
                *enabled = i >= idx;
            }
        }
        CategoryFilterOp::AllOn => *filter = crate::settings::default_content_category_filter(),
    }
}

/// A present record always belongs to buckets 1..=4. Equal scores favor the
/// higher category; bucket zero is reserved for an absent record.
pub(crate) fn category_bucket(ratings: &crate::auto_tags::AutoTagRatings) -> usize {
    let scores = [
        ratings.general,
        ratings.sensitive,
        ratings.questionable,
        ratings.explicit,
    ];
    let mut highest = 0;
    for i in 1..scores.len() {
        if scores[i] >= scores[highest] {
            highest = i;
        }
    }
    highest + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(filter: &mut [bool; 5], idx: usize, ctrl: bool, shift: bool) {
        let op = category_filter_op_for_click(filter, idx, ctrl, shift);
        apply_category_filter_op(filter, op, idx);
    }

    #[test]
    fn category_click_modifier_table_matches_rating_buttons() {
        let all_on = [true; 5];
        for (ctrl, shift, expected) in [
            (false, false, CategoryFilterOp::Toggle),
            (true, false, CategoryFilterOp::Solo),
            (false, true, CategoryFilterOp::Threshold),
            (true, true, CategoryFilterOp::SoloWithUnclassified),
        ] {
            assert_eq!(
                category_filter_op_for_click(&all_on, 3, ctrl, shift),
                expected
            );
        }
        assert_eq!(
            category_filter_op_for_click(&all_on, 0, true, true),
            CategoryFilterOp::Solo
        );
    }

    #[test]
    fn category_click_all_states_follow_rating_bool_operation_table() {
        for mask in 0..32 {
            let initial = std::array::from_fn(|i| mask & (1 << i) != 0);
            for idx in 0..5 {
                for (ctrl, shift) in [(false, false), (true, false), (false, true), (true, true)] {
                    let expected = if !ctrl && !shift {
                        let mut toggled = initial;
                        toggled[idx] = !toggled[idx];
                        toggled
                    } else {
                        let selected = std::array::from_fn(|i| {
                            if ctrl && shift && idx > 0 {
                                i == 0 || i == idx
                            } else if ctrl {
                                i == idx
                            } else {
                                i >= idx
                            }
                        });
                        if initial == selected {
                            [true; 5]
                        } else {
                            selected
                        }
                    };
                    let mut actual = initial;
                    click(&mut actual, idx, ctrl, shift);
                    assert_eq!(
                        actual, expected,
                        "mask={mask}, idx={idx}, ctrl={ctrl}, shift={shift}"
                    );
                }
            }
        }
    }

    #[test]
    fn category_modified_click_twice_restores_all_and_plain_click_only_toggles_target() {
        for idx in 0..5 {
            for (ctrl, shift) in [(true, false), (false, true), (true, true)] {
                let mut filter = [true; 5];
                click(&mut filter, idx, ctrl, shift);
                click(&mut filter, idx, ctrl, shift);
                assert_eq!(filter, [true; 5]);
            }
        }
        let mut filter = [false, false, false, true, true];
        click(&mut filter, 1, false, false);
        assert_eq!(filter, [false, true, false, true, true]);
        click(&mut filter, 1, false, false);
        assert_eq!(filter, [false, false, false, true, true]);
    }

    #[test]
    fn category_menu_operations_set_exact_buckets() {
        for (op, expected) in [
            (CategoryFilterOp::Toggle, [false, false, false, true, false]),
            (CategoryFilterOp::Solo, [false, false, false, true, false]),
            (
                CategoryFilterOp::SoloWithUnclassified,
                [true, false, false, true, false],
            ),
            (
                CategoryFilterOp::Threshold,
                [false, false, false, true, true],
            ),
            (CategoryFilterOp::AllOn, [true; 5]),
        ] {
            let mut filter = [false; 5];
            apply_category_filter_op(&mut filter, op, 3);
            assert_eq!(filter, expected);
        }
        let mut filter = [false; 5];
        apply_category_filter_op(&mut filter, CategoryFilterOp::Threshold, 0);
        assert_eq!(filter, [true; 5]);
    }

    #[test]
    fn category_bucket_uses_highest_score_and_higher_category_on_ties() {
        for (scores, expected) in [
            ([0.9, 0.2, 0.3, 0.4], 1),
            ([0.1, 0.9, 0.3, 0.4], 2),
            ([0.1, 0.2, 0.9, 0.4], 3),
            ([0.1, 0.2, 0.3, 0.9], 4),
            ([0.9, 0.9, 0.2, 0.3], 2),
            ([0.9, 0.2, 0.9, 0.3], 3),
            ([0.9, 0.2, 0.3, 0.9], 4),
            ([0.0; 4], 4),
        ] {
            let ratings = crate::auto_tags::AutoTagRatings {
                general: scores[0],
                sensitive: scores[1],
                questionable: scores[2],
                explicit: scores[3],
            };
            assert_eq!(category_bucket(&ratings), expected);
        }
    }
}
