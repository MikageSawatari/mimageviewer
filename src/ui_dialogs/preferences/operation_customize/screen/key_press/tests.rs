use super::*;
fn key(key: KeyName, modifiers: [bool; 3]) -> Press {
    Press {
        kind: Kind::Key(Ok(key)),
        modifiers,
    }
}
fn modifier_press(kind: ModKind, modifiers: [bool; 3]) -> Press {
    Press {
        kind: Kind::Modifier(kind),
        modifiers,
    }
}
fn cases() -> Vec<Vec<Press>> {
    let no = [false; 3];
    let ctrl = [true, false, false];
    let shift = [false, true, false];
    let both = [true, true, false];
    vec![
        vec![key(KeyName::F14, no)],
        vec![key(KeyName::F14, no), key(KeyName::Enter, no)],
        vec![key(KeyName::Enter, no)],
        vec![
            modifier_press(ModKind::Ctrl, ctrl),
            key(KeyName::Enter, ctrl),
        ],
        vec![
            modifier_press(ModKind::Shift, shift),
            key(KeyName::Delete, shift),
            key(KeyName::Enter, no),
        ],
        vec![key(KeyName::F14, no), key(KeyName::F15, no)],
        vec![modifier_press(ModKind::Ctrl, ctrl)],
        vec![modifier_press(ModKind::Ctrl, ctrl), key(KeyName::F5, ctrl)],
        vec![key(KeyName::F5, no), modifier_press(ModKind::Ctrl, ctrl)],
        vec![modifier_press(ModKind::RightCtrl, ctrl)],
        vec![
            modifier_press(ModKind::Ctrl, ctrl),
            modifier_press(ModKind::Shift, both),
        ],
        vec![Press {
            kind: Kind::Key(Err("対象外".into())),
            modifiers: no,
        }],
        vec![
            Press {
                kind: Kind::Key(Err("対象外".into())),
                modifiers: no,
            },
            key(KeyName::Enter, no),
        ],
        vec![],
        vec![key(KeyName::F14, no), key(KeyName::Esc, no)],
    ]
}
fn validated(action: KeyAction, key: KeyName, mods: [bool; 3]) -> Decision {
    let text = Chord::new(mods[0], mods[1], mods[2], key).display_name();
    match crate::keymap::parse_chord_for_action(action, &text) {
        Ok(_) => Decision::Select(text, mods),
        Err(error) => Decision::Reject(controls::key_input_error_message(&error).into(), mods),
    }
}
#[test]
fn operation_screen_recheck_press_decision_table_is_shared_by_all_key_window_uses() {
    let no = [false; 3];
    let ctrl = [true, false, false];
    let shift = [false, true, false];
    let both = [true, true, false];
    for (action, accepts_modifiers) in [
        (KeyAction::GridMinimizeWindow, true),
        (KeyAction::GridMinimizeWindow, false),
        (KeyAction::FsNavigatorHold, true),
        (KeyAction::FsZoomMode, false),
    ] {
        for selected in [false, true] {
            let expected = vec![
                validated(action, KeyName::F14, no),
                validated(action, KeyName::F14, no),
                if selected {
                    Decision::Accept
                } else {
                    validated(action, KeyName::Enter, no)
                },
                validated(action, KeyName::Enter, ctrl),
                validated(action, KeyName::Delete, shift),
                validated(action, KeyName::F14, no),
                if accepts_modifiers {
                    Decision::Select("Ctrl".into(), ctrl)
                } else {
                    Decision::None
                },
                validated(action, KeyName::F5, ctrl),
                validated(action, KeyName::F5, no),
                if accepts_modifiers {
                    Decision::Select(ModKind::RightCtrl.settings_name().into(), ctrl)
                } else {
                    Decision::None
                },
                if accepts_modifiers {
                    Decision::Select("Ctrl+Shift".into(), both)
                } else {
                    Decision::None
                },
                Decision::Reject("対象外".into(), no),
                Decision::Reject("対象外".into(), no),
                Decision::None,
                Decision::Cancel,
            ];
            for (presses, expected) in cases().into_iter().zip(expected) {
                assert_eq!(
                    decide(&presses, selected, accepts_modifiers, action),
                    expected,
                    "{action:?} {selected} {presses:?}"
                );
            }
        }
    }
}
fn egui_mods(m: [bool; 3]) -> egui::Modifiers {
    egui::Modifiers {
        ctrl: m[0],
        shift: m[1],
        alt: m[2],
        ..Default::default()
    }
}
fn events(presses: &[Press]) -> Vec<egui::Event> {
    presses
        .iter()
        .map(|p| match &p.kind {
            Kind::Modifier(_) => egui::Event::ModifiersChanged(egui_mods(p.modifiers)),
            Kind::Key(key) => egui::Event::Key {
                key: key
                    .as_ref()
                    .ok()
                    .and_then(|k| k.to_egui())
                    .unwrap_or(egui::Key::F35),
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui_mods(p.modifiers),
            },
        })
        .collect()
}
fn normalize(presses: &mut [Press]) {
    for p in presses {
        if let Kind::Key(Err(text)) = &mut p.kind {
            *text = "対象外".into();
        }
    }
}
#[test]
fn operation_screen_recheck_egui_press_table_ignores_repeat_and_release_edges() {
    for presses in cases() {
        // egui carries no right/left modifier identity. Native side names have their own test.
        if presses
            .iter()
            .any(|p| matches!(p.kind, Kind::Modifier(ModKind::RightCtrl)))
        {
            continue;
        }
        let mut events = events(&presses);
        events.extend([
            egui::Event::Key {
                key: egui::Key::F24,
                physical_key: None,
                pressed: true,
                repeat: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Key {
                key: egui::Key::F24,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let last = presses.last().map_or([false; 3], |p| p.modifiers);
        let mut held = [false; 3];
        let mut actual = egui_presses(&events, egui_mods(last), &mut held, true);
        normalize(&mut actual);
        for (action, allowed) in [
            (KeyAction::GridMinimizeWindow, true),
            (KeyAction::GridMinimizeWindow, false),
            (KeyAction::FsNavigatorHold, true),
            (KeyAction::FsZoomMode, false),
        ] {
            for selected in [false, true] {
                assert_eq!(
                    decide(&actual, selected, allowed, action),
                    decide(&presses, selected, allowed, action)
                );
            }
        }
        assert!(egui_presses(&[], egui_mods(last), &mut held, true).is_empty());
    }
}
#[cfg(windows)]
#[test]
fn operation_screen_recheck_native_and_egui_tables_have_the_same_decisions() {
    for presses in cases() {
        let edges: Vec<_> = presses
            .iter()
            .map(|p| {
                let vk = match &p.kind {
                    Kind::Key(Ok(k)) => k.to_vk(),
                    Kind::Key(Err(_)) => 0xFF,
                    Kind::Modifier(m) => match m {
                        ModKind::Ctrl => 0xA2,
                        ModKind::Shift => 0xA0,
                        ModKind::Alt => 0xA4,
                        ModKind::RightCtrl => 0xA3,
                        _ => unreachable!(),
                    },
                };
                crate::key_input::KeyEdge {
                    operation_id: crate::key_input::KeyOperationId::unassigned(),
                    source_hwnd: 1,
                    source_viewport: egui::ViewportId::ROOT,
                    virtual_key: vk,
                    scan_code: 0,
                    extended: false,
                    pressed: true,
                    repeat: false,
                    ctrl: p.modifiers[0],
                    shift: p.modifiers[1],
                    alt: p.modifiers[2],
                }
            })
            .collect();
        let mut noisy = edges.clone();
        if let Some(edge) = edges.first() {
            let mut repeat = *edge;
            repeat.repeat = true;
            noisy.push(repeat);
            let mut release = *edge;
            release.pressed = false;
            noisy.push(release);
        }
        let mut native = native_presses(&noisy);
        normalize(&mut native);
        for (action, allowed) in [
            (KeyAction::GridMinimizeWindow, true),
            (KeyAction::GridMinimizeWindow, false),
            (KeyAction::FsNavigatorHold, true),
            (KeyAction::FsZoomMode, false),
        ] {
            for selected in [false, true] {
                assert_eq!(
                    decide(&native, selected, allowed, action),
                    decide(&presses, selected, allowed, action)
                );
            }
        }
    }
}
#[test]
fn operation_screen_recheck_modifier_transition_frames_do_not_reselect_on_release() {
    let mut held = [false; 3];
    let action = KeyAction::GridMinimizeWindow;
    let first = vec![
        modifier_press(ModKind::Ctrl, [true, false, false]),
        modifier_press(ModKind::Shift, [true, true, false]),
        key(KeyName::F5, [true, true, false]),
    ];
    let first = egui_presses(
        &events(&first),
        egui_mods([true, true, false]),
        &mut held,
        true,
    );
    assert_eq!(
        decide(&first, false, true, action),
        validated(action, KeyName::F5, [true, true, false])
    );
    for mods in [[true, false, false], [false; 3]] {
        let events = [egui::Event::ModifiersChanged(egui_mods(mods))];
        let p = egui_presses(&events, egui_mods(mods), &mut held, true);
        assert_eq!(decide(&p, true, true, action), Decision::None);
    }
    let p = egui_presses(
        &[egui::Event::ModifiersChanged(egui::Modifiers::CTRL)],
        egui::Modifiers::CTRL,
        &mut held,
        true,
    );
    assert_eq!(
        decide(&p, true, true, action),
        Decision::Select("Ctrl".into(), [true, false, false])
    );
}

#[cfg(windows)]
#[test]
fn operation_screen_recheck_native_modifier_sides_follow_message_fields_and_altgr() {
    let edge = |virtual_key, scan_code, extended, mods: [bool; 3]| crate::key_input::KeyEdge {
        operation_id: crate::key_input::KeyOperationId::unassigned(),
        source_hwnd: 1,
        source_viewport: egui::ViewportId::ROOT,
        virtual_key,
        scan_code,
        extended,
        pressed: true,
        repeat: false,
        ctrl: mods[0],
        shift: mods[1],
        alt: mods[2],
    };
    for (vk, scan, extended, mods, kind, direct) in [
        (0x11, 0x1D, false, [true, false, false], ModKind::Ctrl, 0xA2),
        (
            0x11,
            0x1D,
            true,
            [true, false, false],
            ModKind::RightCtrl,
            0xA3,
        ),
        (
            0x10,
            0x2A,
            false,
            [false, true, false],
            ModKind::Shift,
            0xA0,
        ),
        (
            0x10,
            0x36,
            false,
            [false, true, false],
            ModKind::RightShift,
            0xA1,
        ),
        (0x12, 0x38, false, [false, false, true], ModKind::Alt, 0xA4),
        (
            0x12,
            0x38,
            true,
            [false, false, true],
            ModKind::RightAlt,
            0xA5,
        ),
    ] {
        for e in [edge(vk, scan, extended, mods), edge(direct, 0, false, mods)] {
            assert_eq!(modifier(&e), Some(kind));
            assert_eq!(
                decide(
                    &native_presses(&[e]),
                    false,
                    true,
                    KeyAction::GridMinimizeWindow
                ),
                Decision::Select(kind.settings_name().into(), mods)
            );
        }
    }
    let presses = native_presses(&[
        edge(0x11, 0x1D, false, [true, false, false]),
        edge(0x12, 0x38, true, [true, false, true]),
    ]);
    assert_eq!(
        decide(&presses, false, true, KeyAction::GridMinimizeWindow),
        Decision::Select("Ctrl+Alt".into(), [true, false, true])
    );
}
