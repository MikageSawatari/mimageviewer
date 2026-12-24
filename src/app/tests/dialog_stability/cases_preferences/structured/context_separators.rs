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
    // context_menu_model.rs:442/904: the actual builder consumes saved draft
    // order. Reverse peers so canonical First rows can acquire a prefix.
    // Fixed dynamic apps precede OpenWith's sole configurable item instead.
    for parent in [ContextMenuParentId::Root, ContextMenuParentId::SearchByName] {
        let mut items = layout.resolved_order(parent);
        items.reverse();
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
    ($($function:ident => $scenario:ident),* $(,)?) => {
        $(fn $function(app: &mut App, _: &egui::Context) {
            scene(app, ContextMenuPreviewScenario::$scenario);
        })*
    }
}
scenes! {
    folder => GridFolderBackground,
    history => GridZipReadingHistory,
    stack => GridStack,
    pdf => GridPdfPage,
    checked => GridCheckedRealFiles,
    collection => GridCollectionPlaceholder,
    video => FullscreenVideo,
    audio => GridAudio,
    dynamic => GridImageWithDynamicApps,
}
type Scene = (ContextMenuPreviewScenario, fn(&mut App, &egui::Context));
const CONTAINER_SCENES: &[Scene] = &[
    (ContextMenuPreviewScenario::GridFolderBackground, folder),
    (ContextMenuPreviewScenario::GridZipReadingHistory, history),
];
const STACK_SCENES: &[Scene] = &[(ContextMenuPreviewScenario::GridStack, stack)];
const SURFACE_SCENES: &[Scene] = &[
    (ContextMenuPreviewScenario::GridPdfPage, pdf),
    (ContextMenuPreviewScenario::GridCheckedRealFiles, checked),
    (
        ContextMenuPreviewScenario::GridCollectionPlaceholder,
        collection,
    ),
];
const FIRST_SCENES: &[Scene] = &[
    (ContextMenuPreviewScenario::FullscreenVideo, video),
    (ContextMenuPreviewScenario::GridAudio, audio),
    (
        ContextMenuPreviewScenario::GridImageWithDynamicApps,
        dynamic,
    ),
];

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
        .map(|(scenario, _)| context_menu_layout_preview(*scenario, &layout))
        .collect();
    assert!((1..=3).contains(&scenes.len()));
    // Two samples each require a popup-button press plus an item press.
    assert!(targets.len() * 4 <= 60);
    for &item in Item::ALL {
        let label = leak(format!("{}の前の区切り線", item.label()));
        if targets.contains(&item) {
            // Independent enum census: a declared scene must draw a real combo.
            assert!(
                previews.iter().any(|preview| matches!(
                    preview.state(item),
                    ContextMenuPreviewItemState::Available { .. }
                )),
                "no eligible separator fixture for {}",
                item.stable_name()
            );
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
    for &(scenario, apply) in scenes {
        case.phases.push(Phase {
            name: scenario.label(),
            // Title remains visible at every scroll offset. pages.rs:6115
            // supplies the exact scenario selector labels used for phase names.
            marker: "環境設定",
            apply,
            anchors: vec![Anchor::Footer("キャンセル")],
            exercise_choices: true,
            idle_frames: 0,
            expect_disabled: None,
        });
    }
    case
}

pub(super) fn cases() -> Vec<Case> {
    // A new/reclassified enum row cannot silently become an untested Skip.
    let mut canonical = ContextMenuLayoutSettings::default();
    canonical.show_all();
    let preview = context_menu_layout_preview(ContextMenuPreviewScenario::default(), &canonical);
    let targets: Vec<_> = CONTAINERS
        .iter()
        .chain(STACK)
        .chain(SURFACES)
        .chain(FIRST)
        .copied()
        .collect();
    assert_eq!(targets.len(), 20);
    for &item in Item::ALL {
        assert_eq!(
            targets.contains(&item),
            !matches!(
                preview.state(item),
                ContextMenuPreviewItemState::Available { .. }
            ),
            "canonical separator coverage changed for {}",
            item.stable_name()
        );
        assert_eq!(
            targets.iter().filter(|&&target| target == item).count(),
            usize::from(targets.contains(&item))
        );
    }
    let cases = vec![
        complement(
            "preferences_context_separators_containers",
            CONTAINERS,
            CONTAINER_SCENES,
        ),
        complement("preferences_context_separators_stack", STACK, STACK_SCENES),
        complement(
            "preferences_context_separators_surfaces",
            &SURFACES[..3],
            SURFACE_SCENES,
        ),
        complement(
            "preferences_context_separators_surfaces_part2",
            &SURFACES[3..],
            SURFACE_SCENES,
        ),
        complement(
            "preferences_context_separators_first",
            &FIRST[..3],
            FIRST_SCENES,
        ),
        complement(
            "preferences_context_separators_first_part2",
            &FIRST[3..],
            FIRST_SCENES,
        ),
    ];
    // Check the actual emitted actions as well as the enum census: splitting a
    // case must neither omit a target nor activate the same target in siblings.
    for &item in Item::ALL {
        let label = format!("{}の前の区切り線", item.label());
        let owners = cases
            .iter()
            .flat_map(|case| &case.choices)
            .filter(|choice| {
                choice.text == label && matches!(choice.action, ChoiceAction::Combo(_))
            })
            .count();
        assert_eq!(
            owners,
            usize::from(targets.contains(&item)),
            "separator owner changed for {}",
            item.stable_name()
        );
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
