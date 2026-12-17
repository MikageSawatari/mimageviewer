//! Pure item menu projection. Checked/disabled presentation may be a snapshot;
//! every selected command is an intent, evaluated again at reducer adoption.
use super::*;
use crate::ref_board::{hotkey_runtime::MenuEntry, model::Workspace};

impl BoardState {
    pub(in crate::ref_board) fn item_menu_entries(
        &self,
        item: ItemId,
        workspaces: &[Workspace],
    ) -> Vec<MenuEntry> {
        if self.run != RunState::Running
            || !self.ready()
            || self.mode != OperationMode::Movable
            || matches!(self.modal, ModalState::Reject(_))
        {
            return Vec::new();
        }
        let Some(shown) = self.item(item) else {
            return Vec::new();
        };
        let editable = self.can_edit();
        let key = |key| Command::Key {
            item,
            key,
            modifiers: Modifiers::default(),
        };
        let leaf = |id, label: &str, checked, command| {
            MenuEntry::leaf(id, label, checked, editable.then_some(command))
        };
        let opacity = [1.0, 0.75, 0.5, 0.25]
            .into_iter()
            .enumerate()
            .map(|(index, opacity)| {
                leaf(
                    101 + index as u32,
                    &format!("{}%", (opacity * 100.0) as u32),
                    shown.view.opacity == opacity,
                    Command::SetOpacity { item, opacity },
                )
            })
            .collect();
        let mut marks_menu: Vec<_> = super::super::marks::TOOLS
            .into_iter()
            .enumerate()
            .map(|(i, tool)| {
                leaf(
                    201 + i as u32,
                    [
                        "丸で印を付ける",
                        "四角で印を付ける",
                        "文字を書く",
                        "消しゴム",
                    ][i],
                    false,
                    Command::MarkTool { item, tool },
                )
            })
            .collect();
        marks_menu.push(MenuEntry::separator());
        use crate::ref_board::marks::{COLORS, MarkStyleChoice, TEXT_SIZES, WIDTHS};
        marks_menu.push(MenuEntry::submenu(
            "色",
            COLORS
                .iter()
                .enumerate()
                .map(|(i, (value, label))| {
                    leaf(
                        211 + i as u32,
                        label,
                        self.mark_style.color == *value,
                        Command::SetMarkStyle(MarkStyleChoice::Color(i)),
                    )
                })
                .collect(),
        ));
        marks_menu.push(MenuEntry::submenu(
            "線の太さ",
            WIDTHS
                .iter()
                .enumerate()
                .map(|(i, (value, label))| {
                    leaf(
                        221 + i as u32,
                        label,
                        self.mark_style.width == *value,
                        Command::SetMarkStyle(MarkStyleChoice::Width(i)),
                    )
                })
                .collect(),
        ));
        marks_menu.push(MenuEntry::submenu(
            "文字の大きさ",
            TEXT_SIZES
                .iter()
                .enumerate()
                .map(|(i, (value, label))| {
                    leaf(
                        231 + i as u32,
                        label,
                        self.mark_style.text_size == *value,
                        Command::SetMarkStyle(MarkStyleChoice::TextSize(i)),
                    )
                })
                .collect(),
        ));
        marks_menu.push(MenuEntry::separator());
        marks_menu.push(MenuEntry::leaf(
            205,
            "最後の書き込みを消す",
            false,
            (editable && !shown.marks.is_empty()).then_some(Command::RemoveLastMark(item)),
        ));
        marks_menu.push(MenuEntry::leaf(
            206,
            "書き込みをすべて消す",
            false,
            (editable && !shown.marks.is_empty()).then_some(Command::ClearMarks(item)),
        ));
        let boards = workspaces
            .iter()
            .enumerate()
            .map(|(index, workspace)| {
                MenuEntry::leaf(
                    1000 + index as u32,
                    workspace.name.replace('&', "&&"),
                    self.display.selected() == Some(workspace.id),
                    Some(Command::Switch(workspace.id)),
                )
            })
            .collect();
        vec![
            MenuEntry::submenu("書き込み", marks_menu),
            leaf(1, "切り抜く (&C)", false, Command::StartCrop(item)),
            MenuEntry::leaf(
                2,
                "切り抜きを戻す",
                false,
                (editable && shown.view.crop != NormRect::default())
                    .then_some(Command::ResetCrop(item)),
            ),
            MenuEntry::separator(),
            leaf(3, "左へ回転", false, key(ItemKey::One)),
            leaf(4, "右へ回転", false, key(ItemKey::Two)),
            leaf(5, "左右反転", shown.view.flip_h, key(ItemKey::Three)),
            leaf(6, "上下反転", shown.view.flip_v, key(ItemKey::Four)),
            MenuEntry::submenu("不透明度", opacity),
            MenuEntry::separator(),
            leaf(
                13,
                if shown.memo.is_empty() {
                    "メモを書く…"
                } else {
                    "メモを編集…"
                },
                false,
                Command::EditMemo(item),
            ),
            MenuEntry::leaf(
                14,
                "メモを消す",
                false,
                (editable && !shown.memo.is_empty()).then_some(Command::ClearMemo(item)),
            ),
            leaf(7, "複製", false, Command::Duplicate(item)),
            MenuEntry::leaf(
                8,
                "コピー",
                false,
                (!matches!(self.gesture, Gesture::Cropping { .. }))
                    .then_some(Command::CopyItem(item)),
            ),
            leaf(9, "外す (&D)", false, Command::RemoveItem(item)),
            MenuEntry::separator(),
            leaf(
                10,
                "常に手前",
                self.display
                    .selected()
                    .is_some_and(|workspace| self.is_topmost(workspace)),
                Command::ToggleItemTopmost(item),
            ),
            MenuEntry::leaf(
                11,
                "見るだけにする (&M)",
                false,
                Some(Command::SetMode(OperationMode::ViewOnly)),
            ),
            MenuEntry::submenu("ボードの切り替え", boards),
            MenuEntry::leaf(12, "付箋ボードを隠す (&H)", false, Some(Command::Hide)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_board::hotkey_runtime::{MenuAction, menu_command};

    #[test]
    fn style_submenus_project_shared_options_checks_and_commands() {
        use crate::ref_board::marks::{COLORS, MarkStyleChoice, TEXT_SIZES, WIDTHS};
        let mut state = state();
        state.mark_style.color = COLORS[2].0;
        state.mark_style.width = WIDTHS[2].0;
        state.mark_style.text_size = TEXT_SIZES[0].0;
        let entries = state.item_menu_entries(ItemId(10), &[]);
        let MenuAction::Submenu(marks) = &entries[0].action else {
            panic!()
        };
        for (label, first, selected, choices) in [
            (
                "色",
                211,
                2,
                (0..COLORS.len())
                    .map(MarkStyleChoice::Color)
                    .collect::<Vec<_>>(),
            ),
            (
                "線の太さ",
                221,
                2,
                (0..WIDTHS.len()).map(MarkStyleChoice::Width).collect(),
            ),
            (
                "文字の大きさ",
                231,
                0,
                (0..TEXT_SIZES.len())
                    .map(MarkStyleChoice::TextSize)
                    .collect(),
            ),
        ] {
            let MenuAction::Submenu(children) =
                &marks.iter().find(|m| m.label == label).unwrap().action
            else {
                panic!()
            };
            for (i, choice) in choices.into_iter().enumerate() {
                assert_eq!(
                    menu_command(&entries, first + i as u32),
                    Some(Command::SetMarkStyle(choice))
                );
                assert_eq!(children[i].checked, i == selected);
            }
        }
        let stopped = state
            .reduce(Event::ChangesStopped)
            .state
            .item_menu_entries(ItemId(10), &[]);
        for id in [211, 212, 213, 214, 215, 216, 221, 222, 223, 231, 232, 233] {
            assert_eq!(menu_command(&stopped, id), None);
        }
    }

    fn state() -> BoardState {
        let mut state = BoardState::new(
            vec![WorkspaceId(1), WorkspaceId(2)],
            DisplayRestore::Stored(SavedDisplayState::Shown(WorkspaceId(1))),
            OperationMode::Movable,
        )
        .state;
        let RuntimeDisplayState::Shown {
            phase: ShownPhase::Loading(ticket),
            ..
        } = state.display()
        else {
            panic!("not loading")
        };
        let row = ItemRow {
            memo: String::new(),
            marks: Vec::new(),
            id: ItemId(10),
            workspace_id: WorkspaceId(1),
            image_hash: ImageHash([1; 32]),
            image_size: ImageSize {
                width: 80,
                height: 40,
            },
            placement: Placement {
                x: 100,
                y: 100,
                monitor_device: "primary".into(),
                monitor_work_rect: [0, 0, 1200, 900],
                ..Placement::default()
            },
            view: ItemView {
                crop: NormRect {
                    left: 0.25,
                    ..NormRect::default()
                },
                ..ItemView::default()
            },
            z: 1,
        };
        state = state
            .reduce(Event::Loaded {
                workspace: WorkspaceId(1),
                ticket,
                items: vec![row],
            })
            .state;
        state
    }

    #[test]
    fn item_menu_contains_only_latest_state_intents_and_resolves_submenu_leaves() {
        let state = state();
        let entries = state.item_menu_entries(ItemId(10), &[]);
        let key = |key| Command::Key {
            item: ItemId(10),
            key,
            modifiers: Modifiers::default(),
        };
        for (id, expected) in [
            (1, Command::StartCrop(ItemId(10))),
            (2, Command::ResetCrop(ItemId(10))),
            (3, key(ItemKey::One)),
            (4, key(ItemKey::Two)),
            (5, key(ItemKey::Three)),
            (6, key(ItemKey::Four)),
            (7, Command::Duplicate(ItemId(10))),
            (8, Command::CopyItem(ItemId(10))),
            (9, Command::RemoveItem(ItemId(10))),
            (10, Command::ToggleItemTopmost(ItemId(10))),
            (11, Command::SetMode(OperationMode::ViewOnly)),
            (12, Command::Hide),
            (13, Command::EditMemo(ItemId(10))),
            (
                101,
                Command::SetOpacity {
                    item: ItemId(10),
                    opacity: 1.0,
                },
            ),
            (
                102,
                Command::SetOpacity {
                    item: ItemId(10),
                    opacity: 0.75,
                },
            ),
            (
                103,
                Command::SetOpacity {
                    item: ItemId(10),
                    opacity: 0.5,
                },
            ),
            (
                104,
                Command::SetOpacity {
                    item: ItemId(10),
                    opacity: 0.25,
                },
            ),
        ] {
            assert_eq!(menu_command(&entries, id), Some(expected));
        }
        assert_eq!(menu_command(&entries, 0), None);
        assert_eq!(menu_command(&entries, 999), None);
        assert!(entries.iter().any(
            |entry| matches!(&entry.action, MenuAction::Submenu(children) if children.len() == 4)
        ));
    }

    #[test]
    fn item_menu_gates_mutations_but_preserves_copy_and_board_controls_after_changes_stop() {
        let state = state().reduce(Event::ChangesStopped).state;
        let entries = state.item_menu_entries(ItemId(10), &[]);
        for id in [1, 2, 3, 4, 5, 6, 7, 9, 10, 13, 14, 101, 102, 103, 104] {
            assert_eq!(menu_command(&entries, id), None);
        }
        assert_eq!(
            menu_command(&entries, 8),
            Some(Command::CopyItem(ItemId(10)))
        );
        assert_eq!(menu_command(&entries, 12), Some(Command::Hide));
        let state = state
            .reduce(Event::Command(Command::SetMode(OperationMode::ViewOnly)))
            .state;
        assert!(state.item_menu_entries(ItemId(10), &[]).is_empty());
        assert!(state.item_menu_entries(ItemId(999), &[]).is_empty());
    }

    #[test]
    fn item_menu_projects_checks_workspaces_and_crop_availability_without_baked_values() {
        let mut state = state();
        let workspaces = vec![
            Workspace {
                id: WorkspaceId(1),
                name: "a&b".into(),
                sort_order: 0,
                topmost: false,
            },
            Workspace {
                id: WorkspaceId(2),
                name: "other".into(),
                sort_order: 1,
                topmost: true,
            },
        ];
        state.set_workspace_properties(&workspaces);
        let entries = state.item_menu_entries(ItemId(10), &workspaces);
        assert!(!entries.iter().find(|entry| entry.id == 10).unwrap().checked);
        let boards = entries
            .iter()
            .find_map(|entry| match &entry.action {
                MenuAction::Submenu(children) if entry.label == "ボードの切り替え" => {
                    Some(children)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(boards[0].label, "a&&b");
        assert!(boards[0].checked);
        assert!(!boards[1].checked);
        assert_eq!(
            menu_command(&entries, 1001),
            Some(Command::Switch(WorkspaceId(2)))
        );
        let reset = state
            .reduce(Event::Command(Command::ResetCrop(ItemId(10))))
            .state;
        assert_eq!(
            menu_command(&reset.item_menu_entries(ItemId(10), &workspaces), 2),
            None
        );
        let cropping = reset
            .reduce(Event::Command(Command::StartCrop(ItemId(10))))
            .state;
        assert!(matches!(cropping.gesture(), Gesture::Cropping { .. }));
        let entries = cropping.item_menu_entries(ItemId(10), &workspaces);
        for id in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 101, 102, 103, 104] {
            assert_eq!(menu_command(&entries, id), None);
        }
        let hidden = cropping.reduce(Event::Command(Command::Hide)).state;
        assert!(hidden.item_menu_entries(ItemId(10), &workspaces).is_empty());
    }
}
