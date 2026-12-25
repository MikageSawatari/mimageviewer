//! Complement canonical GridImage rows with real eligible draft scenes.
use super::*;
use crate::context_menu_model::ContextMenuItemId as Item;

// context_menu_model.rs:1851-2409 capability predicates select these rows.
// Other separator combos retain their canonical page/partition coverage.
const CONTAINERS: &[Item] = &[
    Item::ConvertImageFolderToZip,
    Item::NewFolder,
    Item::Paste,
    Item::OpenContainerAsPage,
    Item::OpenContainerAsList,
    Item::JumpToBookFolder,
    Item::RemoveReadingHistory,
];
const STACK: &[Item] = &[Item::CopyRepresentativePath];
const SURFACES: &[Item] = &[
    Item::CopyPageName,
    Item::BulkPasteEditBundle,
    Item::Deselect,
    Item::JumpToFolder,
    Item::RemoveFromCollection,
    Item::RemoveMissingFromCollection,
];
const FIRST: &[Item] = &[
    Item::CutFiles,
    Item::OpenExternalToolSettings,
    Item::SearchByNameEverything,
    Item::ToggleDisplayMirror,
    Item::SetCurrentVideoFrameThumbnail,
    Item::CreateMusicVideo,
];

fn layout() -> ContextMenuLayoutSettings {
    let mut layout = ContextMenuLayoutSettings::default();
    layout.show_all();
    // input():727 always supplies an Explorer folder. Both builder branches
    // (1971/2333) emit that non-target; apply_context_menu_layout:1647 admits
    // it into the first configurable slot. No target can become Root's First.
    // Search's three static children are always emitted together (1531).
    // OpenWith retains its fixed dynamic app ahead of Settings (1491-1523).
    for (parent, first) in [
        (ContextMenuParentId::Root, Item::OpenFolderInExplorer),
        (
            ContextMenuParentId::SearchByName,
            Item::SearchByNameMetadata,
        ),
    ] {
        let mut items = layout.resolved_order(parent);
        items.retain(|item| *item != first);
        items.insert(0, first);
        layout.set_order(parent, &items);
    }
    layout
}
fn scene(app: &mut App, scenario: ContextMenuPreviewScenario) {
    preferences(app, PreferencesPage::ContextMenuLayout);
    let state = app.pref_state.as_mut().unwrap();
    state.context_menu_preview_scenario = scenario;
    state.settings.context_menu_layout = layout();
    for &parent in ContextMenuParentId::ALL {
        state.context_menu_expanded.insert(parent, true);
    }
}
fn initial(app: &mut App, _: &egui::Context) {
    preferences(app, PreferencesPage::ContextMenuLayout);
}
macro_rules! scenes {
    ($($function:ident, $condition:ident => $scenario:ident),* $(,)?) => {
        $(fn $function(app: &mut App, _: &egui::Context) {
            scene(app, ContextMenuPreviewScenario::$scenario);
        }
        fn $condition(app: &App, snapshot: &probe::Snapshot) -> bool {
            app.pref_state.as_ref().is_some_and(|state| state.context_menu_preview_scenario == ContextMenuPreviewScenario::$scenario)
                && snapshot.widgets.iter().chain(&snapshot.invisible).any(|widget| {
                    widget.role == Role::ComboBox && widget.text == "確認する表示場面"
                        && widget.value == ContextMenuPreviewScenario::$scenario.label()
                })
        })*
    }
}
scenes! {
    folder, folder_ready => GridFolderBackground,
    history, history_ready => GridZipReadingHistory,
    stack, stack_ready => GridStack,
    pdf, pdf_ready => GridPdfPage,
    checked, checked_ready => GridCheckedRealFiles,
    collection, collection_ready => GridCollectionPlaceholder,
    video, video_ready => FullscreenVideo,
    audio, audio_ready => GridAudio,
    dynamic, dynamic_ready => GridImageWithDynamicApps,
}
type Scene = (
    ContextMenuPreviewScenario,
    fn(&mut App, &egui::Context),
    fn(&App, &probe::Snapshot) -> bool,
);
const CONTAINER_SCENES: &[Scene] = &[
    (
        ContextMenuPreviewScenario::GridFolderBackground,
        folder,
        folder_ready,
    ),
    (
        ContextMenuPreviewScenario::GridZipReadingHistory,
        history,
        history_ready,
    ),
];
const STACK_SCENES: &[Scene] = &[(ContextMenuPreviewScenario::GridStack, stack, stack_ready)];
const SURFACE_SCENES: &[Scene] = &[
    (ContextMenuPreviewScenario::GridPdfPage, pdf, pdf_ready),
    (
        ContextMenuPreviewScenario::GridCheckedRealFiles,
        checked,
        checked_ready,
    ),
    (
        ContextMenuPreviewScenario::GridCollectionPlaceholder,
        collection,
        collection_ready,
    ),
];
const FIRST_SCENES: &[Scene] = &[
    (
        ContextMenuPreviewScenario::FullscreenVideo,
        video,
        video_ready,
    ),
    (ContextMenuPreviewScenario::GridAudio, audio, audio_ready),
    (
        ContextMenuPreviewScenario::GridImageWithDynamicApps,
        dynamic,
        dynamic_ready,
    ),
];

fn scene_diagnostics(items: &[Item]) -> String {
    let layout = layout();
    let previews: Vec<_> = CONTAINER_SCENES
        .iter()
        .chain(STACK_SCENES)
        .chain(SURFACE_SCENES)
        .chain(FIRST_SCENES)
        .map(|(scenario, _, _)| (*scenario, context_menu_layout_preview(*scenario, &layout)))
        .collect();
    items
        .iter()
        .map(|item| {
            let states = previews
                .iter()
                .map(|(scenario, preview)| format!("{scenario:?}={:?}", preview.state(*item)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{}: [{states}]", item.stable_name())
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn declaration_error(case: &mut Case, reason: String, items: &[Item]) {
    let items = if items.is_empty() { Item::ALL } else { items };
    case.declaration_errors.push(format!(
        "{reason}; target states: {}",
        scene_diagnostics(items)
    ));
}

fn complement(name: &'static str, targets: &[Item], scenes: &[Scene]) -> Case {
    let mut case = make(
        name,
        "preferences",
        || super::super::super::window("環境設定"),
        "環境設定",
        initial,
    );
    // Canonical page parts own idle/hover; keep all press and phase comparisons.
    case.position_checks = false;
    case.position_owner = Some("preferences_context_menu_layout");
    case.origin = "preferences_context_menu_layout";
    case.opening_group = "context_separators_initial";
    case.ordered_choices = true;
    case.choices = navigation();
    case.choices.push(Choice::skip(
        Role::ComboBox,
        "確認する表示場面",
        "Scenario selector has preferences_context_scenario coverage",
    ));
    for &parent in ContextMenuParentId::ALL {
        case.choices.push(Choice::skip(
            Role::DisclosureTriangle,
            parent.label(),
            "Expansion has preferences_context_expansion coverage",
        ));
    }
    let layout = layout();
    let previews: Vec<_> = scenes
        .iter()
        .map(|(scenario, _, _)| context_menu_layout_preview(*scenario, &layout))
        .collect();
    if !(1..=3).contains(&scenes.len()) {
        declaration_error(
            &mut case,
            format!("scene count {} is outside 1..=3", scenes.len()),
            targets,
        );
    }
    // Two samples each require a popup-button press plus an item press.
    if targets.is_empty() || targets.len() * 4 > 60 {
        declaration_error(
            &mut case,
            format!(
                "target count {} is empty or exceeds 60 presses",
                targets.len()
            ),
            targets,
        );
    }
    for &item in Item::ALL {
        let label = leak(format!("{}の前の区切り線", item.label()));
        if targets.contains(&item) {
            // Independent enum census: a declared scene must draw a real combo.
            if !previews.iter().any(|preview| {
                matches!(
                    preview.state(item),
                    ContextMenuPreviewItemState::Available { .. }
                )
            }) {
                declaration_error(
                    &mut case,
                    format!(
                        "no eligible separator fixture for {} in assigned scenes {:?}",
                        item.stable_name(),
                        scenes
                            .iter()
                            .map(|(scenario, _, _)| scenario)
                            .collect::<Vec<_>>()
                    ),
                    &[item],
                );
            }
            case.choices.push(Choice::combo(label, &["非表示", "表示"]));
        } else {
            case.choices.push(Choice::skip(
                Role::ComboBox,
                label,
                "Separator has canonical page or another context_separators companion coverage",
            ));
        }
        case.choices.push(Choice::skip(
            Role::CheckBox,
            item.label(),
            "Visibility retains canonical page coverage; leave this separator's row visible",
        ));
    }
    for &(scenario, apply, condition) in scenes {
        case.phases.push(Phase {
            condition: Some(condition),
            name: scenario.label(),
            // Title remains visible at every scroll offset. pages.rs:6115
            // supplies the exact scenario selector labels used for phase names.
            marker: "環境設定",
            apply,
            anchors: vec![Anchor::Footer(Role::Button, "キャンセル")],
            allow_width: None,
            exercise_choices: true,
            idle_frames: 0,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
        });
    }
    case
}

pub(super) fn cases() -> Vec<Case> {
    // A new/reclassified enum row cannot silently become an untested Skip.
    let mut canonical = ContextMenuLayoutSettings::default();
    canonical.show_all();
    let preview = context_menu_layout_preview(ContextMenuPreviewScenario::default(), &canonical);
    // Keep counts with their case owner, so a malformed global declaration only
    // marks the affected cases. get() also turns slice drift into diagnostics.
    let declarations: &[(&'static str, &[Item], &[Scene], usize)] = &[
        (
            "preferences_context_separators_containers",
            CONTAINERS,
            CONTAINER_SCENES,
            7,
        ),
        (
            "preferences_context_separators_stack",
            STACK,
            STACK_SCENES,
            1,
        ),
        (
            "preferences_context_separators_surfaces",
            SURFACES.get(..3).unwrap_or(&[]),
            SURFACE_SCENES,
            3,
        ),
        (
            "preferences_context_separators_surfaces_part2",
            SURFACES.get(3..).unwrap_or(&[]),
            SURFACE_SCENES,
            3,
        ),
        (
            "preferences_context_separators_first",
            FIRST.get(..3).unwrap_or(&[]),
            FIRST_SCENES,
            3,
        ),
        (
            "preferences_context_separators_first_part2",
            FIRST.get(3..).unwrap_or(&[]),
            FIRST_SCENES,
            3,
        ),
    ];
    let targets: Vec<_> = declarations
        .iter()
        .flat_map(|(_, targets, _, _)| targets.iter())
        .copied()
        .collect();
    let global_count = targets.len();
    let mut cases: Vec<_> = declarations
        .iter()
        .map(|(name, targets, scenes, _)| complement(name, targets, scenes))
        .collect();
    for (index, (_, targets, _, expected)) in declarations.iter().enumerate() {
        if targets.len() != *expected {
            declaration_error(
                &mut cases[index],
                format!(
                    "case target count {} != {expected}; global count {global_count}, audited 20",
                    targets.len()
                ),
                targets,
            );
        }
    }
    // Check the actual emitted actions as well as the enum census: splitting a
    // case must neither omit a target nor activate the same target in siblings.
    for &item in Item::ALL {
        let label = format!("{}の前の区切り線", item.label());
        let owners: Vec<_> = cases
            .iter()
            .enumerate()
            .flat_map(|(index, case)| {
                let count = case
                    .choices
                    .iter()
                    .filter(|choice| {
                        choice.text == label && matches!(choice.action, ChoiceAction::Combo(_))
                    })
                    .count();
                (0..count).map(move |_| index)
            })
            .collect();
        let declared = targets.iter().filter(|&&target| target == item).count();
        let expected = usize::from(!matches!(
            preview.state(item),
            ContextMenuPreviewItemState::Available { .. }
        ));
        if declared != expected || owners.len() != expected {
            let mut related: Vec<_> = declarations
                .iter()
                .enumerate()
                .filter_map(|(index, (_, items, _, _))| {
                    (items.contains(&item) || owners.contains(&index)).then_some(index)
                })
                .collect();
            // A missing owner belongs to the first case whose declared scenes
            // can actually render it, rather than failing unrelated cases.
            if related.is_empty() {
                let layout = layout();
                if let Some(index) = declarations.iter().position(|(_, _, scenes, _)| {
                    scenes.iter().any(|(scenario, _, _)| {
                        matches!(
                            context_menu_layout_preview(*scenario, &layout).state(item),
                            ContextMenuPreviewItemState::Available { .. }
                        )
                    })
                }) {
                    related.push(index);
                } else {
                    // No declared scene admits it: the first case owns the
                    // complement inventory and reports the missing scene recipe.
                    related.push(0);
                }
            }
            for index in related {
                declaration_error(
                    &mut cases[index],
                    format!(
                        "separator census/owner changed for {}: canonical={:?}, expected={expected}, declared={declared}, owners={owners:?}",
                        item.stable_name(),
                        preview.state(item)
                    ),
                    &[item],
                );
            }
        }
    }
    // The dedicated declaration test joins every failed case. Include later
    // targets too, so one failure never hides the remaining scene audit.
    for (index, case) in cases.iter_mut().enumerate() {
        if !case.declaration_errors.is_empty() {
            let targets = declarations[index].1;
            let targets = if targets.is_empty() {
                Item::ALL
            } else {
                targets
            };
            case.declaration_errors.push(format!(
                "{} complete assigned-target scene table: {}",
                case.name,
                scene_diagnostics(targets)
            ));
        }
    }
    cases
}
#[test]
fn dialog_stability_preferences_context_separators_containers() {
    super::super::super::run("preferences_context_separators_containers");
}
#[test]
fn dialog_stability_preferences_context_separators_stack() {
    super::super::super::run("preferences_context_separators_stack");
}
#[test]
fn dialog_stability_preferences_context_separators_surfaces() {
    super::super::super::run("preferences_context_separators_surfaces");
}
#[test]
fn dialog_stability_preferences_context_separators_surfaces_part2() {
    super::super::super::run("preferences_context_separators_surfaces_part2");
}
#[test]
fn dialog_stability_preferences_context_separators_first() {
    super::super::super::run("preferences_context_separators_first");
}
#[test]
fn dialog_stability_preferences_context_separators_first_part2() {
    super::super::super::run("preferences_context_separators_first_part2");
}
