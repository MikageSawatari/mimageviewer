//! Audited, worker-free openings. Buttons without selection state are never activated.
use super::*;
use crate::ui_dialogs::preferences::{PreferencesPage, PreferencesState};
use egui::accesskit::Role;

fn label(text: String) -> &'static str {
    // Bounded fixture strings, never user data; Case retains static widget locators.
    Box::leak(text.into_boxed_str())
}

fn case(
    name: &'static str,
    marker: &'static str,
    area: fn() -> egui::Id,
    open: fn(&mut App, &egui::Context),
    choices: Vec<Choice>,
) -> Case {
    Case {
        exercise: None,

        expect_visible: None,
        declaration_errors: Vec::new(),
        origin: name,
        opening_group: name,
        screen_exceptions: Vec::new(),
        row_families: Vec::new(),
        visible_rows: None,
        combo_displays: Vec::new(),
        execution: None,
        before_frame: None,
        ordered_choices: false,
        position_checks: true,
        position_owner: None,
        position_budget: None,
        representative: None,
        name,
        reason: Some(name),
        area,
        marker,
        open,
        ready: |_| true,
        choices,
        phases: Vec::new(),
    }
}

fn theme_skips(system: &'static str, light: &'static str, dark: &'static str) -> Vec<Choice> {
    // first_setup.rs:103 / preferences/pages.rs:276: Light is fixed; System reads OS registry.
    [system, light, dark]
        .into_iter()
        .map(|text| {
            Choice::skip(
                Role::RadioButton,
                text,
                "Light is fixed; never select the OS theme",
            )
        })
        .collect()
}

fn ai_choices() -> Vec<Choice> {
    // first_setup.rs:114 / preferences/pages.rs:86: local draft only; no confirmation clicked.
    crate::settings::AiFeatureMode::all()
        .iter()
        .map(|&mode| {
            Choice::click(
                Role::RadioButton,
                label(crate::hq_model_addon::mode_choice_label(
                    mode,
                    crate::hq_model_addon::Admission::Missing,
                )),
            )
        })
        .collect()
}

fn preferences_open(app: &mut App, _: &egui::Context) {
    assert_eq!(
        app.hq_setup.admission(),
        crate::hq_model_addon::Admission::Missing
    );
    // preferences.rs:2603: commit-only constructor avoids display probes/font enumeration.
    app.pref_state = Some(Box::new(PreferencesState::for_trt_ui_test(&app.settings)));
    // Read-only Parallelism phase uses this fixed constructor value in its label.
    app.pref_state.as_mut().unwrap().auto_thread_count = 1;
    app.open_preferences_page(PreferencesPage::General);
}

fn preferences_choices() -> Vec<Choice> {
    let mut choices = theme_skips(
        "システムに合わせる (Windows のアプリ用色に追従)",
        "ライト (サムネイル白基調)",
        "ダーク (全体暗色)",
    );
    // preferences.rs:5485: custom category expansion selects another page; stage 2 audits those pages.
    for category in [
        "起動と連携",
        "表示",
        "パフォーマンス",
        "ライブラリ",
        "ファイル処理",
        "動画・音声",
        "拡張と診断",
    ] {
        for prefix in ["▶ ", "▼ "] {
            choices.push(Choice::skip(
                Role::Button,
                label(format!("{prefix}{category}")),
                "Category/page expansion is stage 2; Explorer integration must never render",
            ));
        }
    }
    // preferences.rs:5491: already-selected page has no state change; phases switch it directly.
    choices.push(Choice::skip(
        Role::Button,
        "全体設定",
        "Already selected; page changes use audited phases",
    ));
    // preferences.rs:4256,5530: Parallelism phase expands this category; pages are read-only phase coverage.
    for text in [
        "    並列読み込み",
        "    先読み",
        "    GPUメモリ",
        "    AI バックエンド",
        "    キャッシュ",
    ] {
        choices.push(Choice::skip(Role::Button, text,
            "Page selectors are measured in the audited read-only phase; do not enter unaudited pages"));
    }
    // pages.rs:7959..8060: these copied draft radios are visible during the
    // read-only Parallelism phase; interaction is covered by preferences_parallelism.
    for text in ["自動（CPUコア数の半分: 1 スレッド）", "手動"] {
        choices.push(Choice::skip(
            Role::RadioButton,
            text,
            "Read-only phase; choices are exercised by preferences_parallelism",
        ));
    }
    for &mode in crate::settings::MusicBassAnalysis::all() {
        choices.push(Choice::skip(
            Role::RadioButton,
            mode.label(),
            "Read-only phase; choices are exercised by preferences_parallelism",
        ));
    }
    // preferences/pages.rs:294: local draft radios; no Apply/OK is clicked.
    for value in [
        crate::settings::TextContrast::Standard,
        crate::settings::TextContrast::Strong,
    ] {
        choices.push(Choice::click(Role::RadioButton, value.label()));
    }
    // preferences/pages.rs:144: icon choice modifies the draft only, next-start effect.
    for color in crate::app_icon::AppIconColor::ALL {
        choices.push(Choice::click(Role::Button, color.display_name()));
    }
    // preferences/pages.rs:54: notification duration is local draft only.
    for value in [
        crate::settings::NotificationDuration::Short,
        crate::settings::NotificationDuration::Standard,
        crate::settings::NotificationDuration::Long,
    ] {
        let mut choice = Choice::click(Role::RadioButton, value.label());
        if value == crate::settings::NotificationDuration::Standard {
            choice.occurrence = 1; // TextContrast's identically named 標準 precedes this radio.
        }
        choices.push(choice);
    }
    // preferences/pages.rs:45: local draft checkbox; no close/reopen or commit.
    choices.push(Choice::click(
        Role::CheckBox,
        "環境設定を開き直したときに前回の位置を復元する",
    ));
    choices.extend(ai_choices());
    // preferences/pages.rs:393: viewer preferences remain in the uncommitted draft.
    for text in [
        "フル機能ウィンドウ（編集機能あり）",
        "複数ウィンドウ（編集機能なし）",
        "開いたとき、ページ一覧を表示",
        "開いたとき、ページを表示（1 ページ目・続きはライブラリ・履歴と復元から設定可能）",
    ] {
        choices.push(Choice::click(Role::RadioButton, text));
    }
    // preferences/pages.rs:443: draft only; never creates a native media window.
    choices.push(Choice::click(
        Role::CheckBox,
        "動画・音声は別ウィンドウで再生",
    ));
    // preferences/pages.rs:draw_image_folder_book_setting: same setting in both viewer branches.
    for occurrence in 0..2 {
        let mut choice = Choice::click(
            Role::CheckBox,
            "画像のみのフォルダは、PDF/ZIP のように本として扱う",
        );
        choice.occurrence = occurrence;
        choices.push(choice);
    }
    choices
}

fn preferences_invalid_destination(app: &mut App, ctx: &egui::Context) {
    let state = app.pref_state.as_mut().expect("preferences draft");
    let original = state.settings.file_organize_destinations.clone();
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("dialog_stability_original_destinations"),
            original,
        )
    });
    // settings.rs:validate_file_organize_destinations is lexical; no filesystem or commit.
    state.settings.file_organize_destinations = vec![crate::settings::FileOrganizeDestination {
        name: "検証用".into(),
        path: PathBuf::from("relative-destination"),
    }];
    assert!(
        crate::settings::validate_file_organize_destinations(
            &state.settings.file_organize_destinations
        )
        .is_err()
    );
}

fn preferences_restore_destinations(app: &mut App, ctx: &egui::Context) {
    let original = ctx.data_mut(|data| {
        let id = egui::Id::unique("dialog_stability_original_destinations");
        let original = data
            .get_temp::<Vec<crate::settings::FileOrganizeDestination>>(id)
            .expect("saved draft destinations");
        data.remove::<Vec<crate::settings::FileOrganizeDestination>>(id);
        original
    });
    // Restore only the draft field; never invoke OK, Cancel, save, or apply.
    app.pref_state
        .as_mut()
        .unwrap()
        .settings
        .file_organize_destinations = original;
    // The invalid-footer phase also surveys scroll positions. Reuse the normal
    // page-open path to restore General at scroll 0 before checking its marker.
    // preferences.rs:4398 consumes this request and resets restore_scroll_y.
    app.open_preferences_page(PreferencesPage::General);
}

pub(super) fn restored_preferences_footer(snapshot: &probe::Snapshot) -> bool {
    // preferences.rs footer: a successful lexical validation enables the real
    // OK Button and removes the validation Label, independently of General text.
    snapshot
        .widgets
        .iter()
        .chain(&snapshot.invisible)
        .any(|widget| widget.role == Role::Button && widget.text == "  OK  " && widget.enabled)
        && !snapshot
            .widgets
            .iter()
            .chain(&snapshot.invisible)
            .any(|widget| {
                widget.role == Role::Label && widget.text.starts_with("ファイル整理先 1:")
            })
}

fn preferences_destinations_restored(app: &App, snapshot: &probe::Snapshot) -> bool {
    app.pref_state.as_ref().is_some_and(|state| {
        crate::settings::validate_file_organize_destinations(
            &state.settings.file_organize_destinations,
        )
        .is_ok()
    }) && restored_preferences_footer(snapshot)
}

fn favorites_open(app: &mut App, ctx: &egui::Context) {
    // favorites_editor.rs:457..479: inert live receiver blocks refresh worker creation even after 5s.
    let (sender, receiver) = std::sync::mpsc::channel();
    app.favorites_index_refresh_rx = Some(receiver);
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("dialog_stability_favorites_sender"),
            sender,
        )
    });
    app.favorites_index_count_cache = Some((std::time::Instant::now(), Default::default()));
    app.favorites_index_size_cache = Some(Default::default());
    app.settings.favorites.clear();
    app.settings.minimize_to_tray_on_close = true;
    app.show_favorites_editor = true;
}

fn favorites_three_open(app: &mut App, ctx: &egui::Context) {
    favorites_open(app, ctx);
    for i in 1..=3 {
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(
                format!("A2 fixture {i}"),
                display_path(&format!("favorite-{i}")),
            ));
    }
}

fn smart_open(app: &mut App, _: &egui::Context) {
    // smart_folder_editor.rs:300: copies settings into an editor draft, no folder scan.
    let mut definition = crate::settings::SmartFolderDefinition::new("安定性テスト");
    definition.rules.push(crate::settings::SmartFolderRule::new(
        display_path("dialog-source"),
        false,
        Default::default(),
    ));
    app.settings.smart_folders = vec![definition];
    app.open_smart_folder_manager(None);
}

fn organize_open(app: &mut App, _: &egui::Context) {
    use crate::ui_dialogs::file_organize::{FileOrganizeRequest, FileOrganizeSelection};
    // file_organize.rs:554: fixed selection avoids the product request/transfer admission paths.
    app.file_organize_request = FileOrganizeRequest::Selecting(Box::new(FileOrganizeSelection {
        sources: vec![display_path("dialog-source.png")],
        destinations: vec![crate::settings::FileOrganizeDestination::from_path(
            display_path("dialog-destination"),
        )],
        focus: None,
    }));
}

fn metadata_open(app: &mut App, _: &egui::Context) {
    // metadata_transfer.rs:dialog_stability_export: no workers, file dialogs, or metadata reads.
    app.metadata_transfer = Some(Box::new(
        crate::ui_dialogs::metadata_transfer::MetadataTransferState::dialog_stability_export(
            display_path("dialog-source"),
            &app.settings,
        ),
    ));
}

fn fav_add_open(app: &mut App, _: &egui::Context) {
    // fav_add.rs:129: direct form state; commit_favorite_add is never called.
    app.fav_add_target = Some(display_path("dialog-favorite"));
    app.fav_add_name_input = "安定性テスト".into();
    app.fav_add_dialog.open();
}

pub(super) fn cases() -> Vec<Case> {
    let mut preferences = case(
        "preferences",
        "全体設定",
        || window("環境設定"),
        preferences_open,
        preferences_choices(),
    );
    // preferences/pages.rs:7959: Parallelism rendering is draft-only, no probes; never ExplorerIntegration.
    preferences.phases = vec![
        Phase {
            condition: None,
            idle_frames: 0,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
            name: "read-only parallelism page",
            allow_width: None,
            exercise_choices: false,
            marker: "PDF の同時処理数",
            apply: |app, _| app.open_preferences_page(PreferencesPage::Parallelism),
            anchors: vec![Anchor::Footer(Role::Button, "キャンセル")],
        },
        Phase {
            condition: None,
            idle_frames: 0,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
            name: "return to first page",
            allow_width: None,
            exercise_choices: false,
            marker: "文字のコントラスト",
            apply: |app, _| app.open_preferences_page(PreferencesPage::General),
            anchors: vec![Anchor::Footer(Role::Button, "キャンセル")],
        },
        Phase {
            condition: None,
            name: "invalid relative destination footer",
            marker: "ファイル整理先 1: フォルダの絶対パスを入力してください。",
            apply: preferences_invalid_destination,
            anchors: vec![
                Anchor::Widget(Role::Button, "  OK  "),
                Anchor::Widget(Role::Button, "キャンセル"),
            ],
            allow_width: None,
            exercise_choices: false,
            idle_frames: 60,
            expect_disabled: Some("  OK  "),
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
        },
        Phase {
            condition: Some(preferences_destinations_restored),
            name: "restore original destination draft",
            marker: "文字のコントラスト",
            apply: preferences_restore_destinations,
            anchors: vec![
                Anchor::Widget(Role::Button, "  OK  "),
                Anchor::Widget(Role::Button, "キャンセル"),
            ],
            allow_width: None,
            exercise_choices: false,
            idle_frames: 60,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
        },
    ];

    let favorites = case(
        "favorites_editor",
        "お気に入り",
        || window("お気に入り"),
        favorites_open,
        vec![
            Choice::skip(
                Role::Button,
                "お気に入りごとの設定",
                "Opening tab; dedicated A2 test checks return to this tab",
            ),
            Choice::click(Role::Button, "索引と常駐"),
            Choice::skip(Role::Button, "今すぐ確認", "Would start a live index check"),
            // favorites_editor.rs:681: enabling tray residency opens another dialog; do not toggle.
            Choice::skip(
                Role::CheckBox,
                "アプリを閉じる代わりに、タスクトレイに常駐する (タスクトレイアイコンから終了できます)",
                "Would open the tray-residency notice",
            ),
            Choice::skip(
                Role::CheckBox,
                "Windows の起動時に、トレイに常駐して始める",
                "Startup registration is covered by the injected registry tests",
            ),
            // favorites_editor.rs:697: changes live indexer scheduling/tray settings, not an isolated draft.
            Choice::skip(
                Role::CheckBox,
                "常駐中はインデックス更新を一時停止する (他アプリの I/O 負荷を抑えたいときに)",
                "Would change live indexer scheduling",
            ),
            // favorites_editor.rs:715 / ui_helpers.rs:523: saves temporary settings only; next-start effect.
            Choice::click(
                Role::CheckBox,
                crate::ui_helpers::OFFLINE_CHANGE_SCAN_SETTING_LABEL,
            ),
            Choice::click(Role::Button, "空き時間の用意"),
            Choice::skip(
                Role::Button,
                "空き時間に用意するをオン",
                "Dedicated B4 settings test",
            ),
            Choice::skip(
                Role::Button,
                "空き時間に用意するをオフ",
                "Dedicated B4 settings test",
            ),
            Choice::skip(
                Role::Button,
                "常駐中も用意するをオン",
                "Would change idle scheduling",
            ),
            Choice::skip(
                Role::Button,
                "常駐中も用意するをオフ",
                "Would change idle scheduling",
            ),
            Choice::skip(
                Role::Button,
                "バッテリーでも用意するをオン",
                "Would change idle scheduling",
            ),
            Choice::skip(
                Role::Button,
                "バッテリーでも用意するをオフ",
                "Would change idle scheduling",
            ),
            Choice::skip(
                Role::Button,
                "GPU の空きを待つをオン",
                "Dedicated C4 settings test",
            ),
            Choice::skip(
                Role::Button,
                "GPU の空きを待つをオフ",
                "Dedicated C4 settings test",
            ),
            Choice::skip(Role::Button, "1 分", "Would change idle scheduling"),
            Choice::skip(Role::Button, "3 分", "Would change idle scheduling"),
            Choice::skip(Role::Button, "10 分", "Would change idle scheduling"),
            Choice::skip(Role::Button, "30 分", "Would change idle scheduling"),
            Choice::skip(Role::Button, "5 GB", "Would change idle scheduling"),
            Choice::skip(Role::Button, "10 GB", "Would change idle scheduling"),
            Choice::skip(Role::Button, "20 GB", "Would change idle scheduling"),
            Choice::skip(Role::Button, "50 GB", "Would change idle scheduling"),
            Choice::skip(Role::Button, "100 GB", "Would change idle scheduling"),
            Choice::skip(Role::Button, "もう一度試す", "No skipped images in fixture"),
        ],
    );

    let mut favorites_three = case(
        "favorites_editor_three",
        "お気に入り",
        || window("お気に入り"),
        favorites_three_open,
        vec![
            Choice::skip(Role::Button, "お気に入りごとの設定", "Opening tab"),
            Choice::skip(
                Role::Button,
                "索引と常駐",
                "Covered by the empty-favorites case",
            ),
            Choice::skip(
                Role::Button,
                "空き時間の用意",
                "Covered by the empty-favorites case",
            ),
            Choice::skip(
                Role::Button,
                "↑",
                "Dedicated A2 selection and reorder harness",
            ),
            Choice::skip(Role::Button, "↓", "Would mutate the fixture ordering"),
            Choice::skip(Role::Button, "削除", "Would open delete confirmation"),
            Choice::skip(
                Role::Button,
                "すべて選ぶ",
                "Dedicated A2 multi-selection harness",
            ),
            Choice::skip(
                Role::Button,
                "コンテナ索引をオン",
                "Would start live indexing",
            ),
            Choice::skip(
                Role::Button,
                "コンテナ索引をオフ",
                "Would change live indexing",
            ),
            Choice::skip(
                Role::Button,
                "アイテム索引をオン",
                "Would start live indexing",
            ),
            Choice::skip(
                Role::Button,
                "アイテム索引をオフ",
                "Would change live indexing",
            ),
            Choice::skip(
                Role::Button,
                "別バージョン索引をオン",
                "Would start live indexing",
            ),
            Choice::skip(
                Role::Button,
                "別バージョン索引をオフ",
                "Would change live indexing",
            ),
            Choice::skip(
                Role::Button,
                "サムネを一括作成…",
                "Would open thumbnail creation",
            ),
            Choice::skip(
                Role::Button,
                "標準設定を分けるをオン",
                "Would save dedicated adjustment defaults",
            ),
            Choice::skip(
                Role::Button,
                "標準設定を分けるをオフ",
                "Would clear dedicated adjustment defaults",
            ),
            Choice::skip(Role::Button, "リセット", "Would clear saved view state"),
            Choice::skip(
                Role::ComboBox,
                "表紙の自動切り出し",
                "Dedicated A2 harness exercises the combo and reload",
            ),
            Choice::skip(
                Role::Button,
                "サムネイルをオン",
                "Dedicated B4 settings test",
            ),
            Choice::skip(
                Role::Button,
                "サムネイルをオフ",
                "Dedicated B4 settings test",
            ),
            Choice::skip(Role::Button, "AI タグをオン", "Dedicated C4 settings test"),
            Choice::skip(Role::Button, "AI タグをオフ", "Dedicated C4 settings test"),
            Choice::skip(Role::ComboBox, "用意する範囲", "Dedicated B4 range test"),
        ],
    );
    // Same dialog as the empty case, so the modal block reason is shared.
    favorites_three.reason = Some("favorites_editor");
    favorites_three.row_families.push(RowFamily {
        may_be_absent: false,
        role: Role::Button,
        prefix: "A2 fixture ",
        reason: "Row selection and UUID stability are exercised by the dedicated A2 harness",
    });

    let smart = case(
        "smart_folder_editor",
        "保存した表示条件",
        || window("スマートフォルダ"),
        smart_open,
        vec![
            // smart_folder_editor.rs:723: the single fixture row is already selected.
            Choice::skip(
                Role::Button,
                "安定性テスト",
                "Already selected; selecting it cannot change state",
            ),
            // smart_folder_editor.rs:781: grouping is an editor draft, no open/close/commit button clicked.
            Choice::combo("並び方", &["フォルダごとに並べる", "全体で並べる"]),
            // smart_folder_editor.rs:824,844: local rule draft only; no live smart folder exists.
            Choice::click(Role::CheckBox, "有効"),
            Choice::click(Role::CheckBox, "サブフォルダを含む"),
        ],
    );

    let mut subfolder_choices = vec![
        // subfolder_expansion.rs:303: draft choices saved only to the temporary settings profile.
        Choice::combo(
            "走査する階層:",
            &[
                "起点のみ",
                "1 階層",
                "2 階層",
                "3 階層",
                "4 階層",
                "5 階層",
                "10 階層",
                "無制限",
            ],
        ),
        // subfolder_expansion.rs:104: clears only local kind selection; selected-last traversal presses a kind first.
        Choice::click(Role::Button, "すべて"),
        // subfolder_expansion.rs:129..177: presets/range modify only temporary-profile filter settings.
        Choice::combo(
            "サイズ:",
            &[
                "すべて",
                "1MB未満",
                "1〜10MB",
                "10〜100MB",
                "100MB以上",
                "範囲指定",
            ],
        ),
        // subfolder_expansion.rs:187..261: 8 representative values include both custom paths, ending in range.
        // Range reads today's local calendar date (settings.rs:today_local); no OS setting or filesystem is changed.
        Choice::combo(
            "日付:",
            &[
                "すべて",
                "今日",
                "3日以内",
                "7日以内",
                "30日以内",
                "1年以内",
                "日数を指定",
                "期間を指定",
            ],
        ),
        // ui_main.rs:2444: optional bound toggles alter only the local filter; never trigger a scan.
        Choice::click(Role::CheckBox, "下限"),
        Choice::click(Role::CheckBox, "上限"),
        // ui_main.rs:2485..2498: all three units are pure value choices, no conversion/worker submission.
        Choice::combo("下限 サイズ単位", &["KB", "MB", "GB"]),
        Choice::combo("上限 サイズ単位", &["KB", "MB", "GB"]),
        // ui_main.rs:2377: date-bound toggles are local filter values; default reads local date only.
        Choice::click(Role::CheckBox, "開始"),
        Choice::click(Role::CheckBox, "終了"),
    ];
    // subfolder_expansion.rs:111: only local filter/settings updates; execute is never clicked.
    for kind in crate::app::SUBFOLDER_EXPANSION_FILTER_KINDS {
        subfolder_choices.push(Choice::click(Role::CheckBox, kind.label()));
    }
    let mut subfolder = case(
        "subfolder_expansion_dialog",
        "走査時の絞り込み",
        || egui::Id::unique("subfolder_expansion_dialog"),
        |app, _| app.show_subfolder_expansion_dialog = true,
        subfolder_choices,
    );
    // subfolder_expansion.rs:201-217 selects values whose settings.rs:1760-1762
    // labels differ from the popup commands. Use the same current-day recipe;
    // a run crossing local midnight must fail rather than accept another date.
    let today = crate::settings::FacetCalendarDate::today_local();
    subfolder.combo_displays = vec![
        // :203-206 resets a non-custom preset to 30; :231-243 alone draws this input.
        (
            "ComboBox:日付:#0",
            "日数を指定",
            ComboExpected::WithControl("30日以内", Role::SpinButton, "日付:"),
        ),
        (
            "ComboBox:日付:#0",
            "期間を指定",
            ComboExpected::Value(label(
                crate::settings::FacetDatePreset::Range {
                    start: Some(today),
                    end: Some(today),
                }
                .label(),
            )),
        ),
    ];

    let organize = case(
        "file_organize",
        "ファイル整理先",
        || egui::Id::unique("file_organize_modal"),
        organize_open,
        vec![
            // file_organize.rs:223: disclosure only displays fixed source-path strings.
            Choice::click(Role::DisclosureTriangle, "対象の一覧"),
            // file_organize.rs:350: selected Move/Copy buttons immediately submit real Shell work.
            Choice::skip(
                Role::Button,
                "移動",
                "Immediately submits a Shell move operation",
            ),
            Choice::skip(
                Role::Button,
                "コピー",
                "Immediately submits a Shell copy operation",
            ),
        ],
    );
    let tag = case(
        "tag_editor",
        "ピン留めタグの管理",
        || window("ピン留めタグの管理"),
        |app, _| {
            // tag_editor.rs:26: copies settings to draft; never apply/commit.
            app.settings.tags = vec![crate::settings::TagDef::new("安定性テスト".into())];
            app.open_tag_editor();
        },
        vec![
            // tag_editor.rs:119: one local draft checkbox, no tag database mutation.
            Choice::click(Role::CheckBox, "ピン留め"),
        ],
    );
    let mut metadata = case(
        "metadata_transfer",
        "メタ情報をエクスポート",
        || egui::Id::unique("metadata_transfer_modal"),
        metadata_open,
        vec![
            // metadata_transfer.rs:931: only temporary recursive preference save; no StartExport.
            Choice::click(Role::CheckBox, "サブフォルダも含める（再帰）"),
        ],
    );
    metadata.phases = vec![
        Phase {
            condition: None,
            idle_frames: 0,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
            allow_width: None,
            exercise_choices: false,
            name: "synthetic export running",
            marker: "準備中…",
            apply: |app, _| {
                // The test-only state has neither a worker nor a receiver. Polling
                // leaves Running intact; StartExport/Cancel are never clicked.
                app.metadata_transfer
                    .as_mut()
                    .unwrap()
                    .dialog_stability_running()
            },
            anchors: vec![Anchor::Row(Role::Button, "エクスポート", "キャンセル")],
        },
        Phase {
            condition: None,
            idle_frames: 0,
            expect_disabled: None,
            input: None,
            expect_visible: None,
            scroll_before: None,
            reveal: Vec::new(),
            allow_width: None,
            exercise_choices: false,
            name: "synthetic export result",
            marker: "固定のテスト結果",
            apply: |app, _| {
                app.metadata_transfer
                    .as_mut()
                    .unwrap()
                    .dialog_stability_result()
            },
            anchors: vec![
                Anchor::Row(Role::Button, "キャンセル", "閉じる"),
                // Keep the original options-to-result reference across Running.
                Anchor::Row(Role::Button, "エクスポート", "閉じる"),
            ],
        },
    ];
    // fav_add.rs:195..199 uses effective keymap labels, including default chords
    // when no overrides exist. Mirror its pure label formatting, not a no-key fixture.
    let keymap = crate::keymap::Keymap::default();
    let container_index_label = keymap
        .ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch)
        .map(|key| format!("コンテナ索引 (フォルダ・ZIP・PDF を {key} で名前検索)"))
        .unwrap_or_else(|| "コンテナ索引 (フォルダ・ZIP・PDF を名前検索)".to_owned());
    let item_index_label = keymap
        .ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch)
        .map(|key| {
            format!("アイテム索引 (画像・PDF・動画をファイル名 / タグ / EXIF 等で {key} 検索)")
        })
        .unwrap_or_else(|| {
            "アイテム索引 (画像・PDF・動画をファイル名 / タグ / EXIF 等で検索)".to_owned()
        });
    let fav_add = case(
        "fav_add",
        "次のフォルダをお気に入りに追加します:",
        || window("お気に入りに追加"),
        fav_add_open,
        vec![
            // fav_add.rs:221,225: only form booleans; Add (the indexing boundary) is never clicked.
            Choice::click(Role::CheckBox, label(container_index_label)),
            Choice::click(Role::CheckBox, label(item_index_label)),
            // fav_add.rs:201: the enabled fixture exposes this form flag; Add is never clicked.
            Choice::click(
                Role::CheckBox,
                "別バージョン索引 (表示中の画像と同じ絵の別バージョンを検索)",
            ),
        ],
    );
    let mut setup_choices = theme_skips("システムと同じ", "ライト", "ダーク");
    setup_choices.extend(ai_choices());
    // first_setup.rs:144..181: settings/form values only, Start (apply/download boundary) never clicked.
    for text in [
        "フル機能ウィンドウ（編集機能あり）",
        "複数ウィンドウ（編集機能なし）",
        "本はページ一覧を表示して開く",
        "本はページを表示して開く",
    ] {
        setup_choices.push(Choice::click(Role::RadioButton, text));
    }
    for occurrence in 0..2 {
        let mut choice = Choice::click(
            Role::CheckBox,
            "画像のみのフォルダは、PDF/ZIP のように本として扱う",
        );
        choice.occurrence = occurrence;
        setup_choices.push(choice);
    }
    let setup = case(
        "first_setup",
        "初回設定",
        || egui::Id::unique("first_setup_modal"),
        |app, _| {
            // app.rs:23886 / ui_dialogs/hq_model_addon.rs:29: fixture starts Missing, matching ai_choices labels.
            assert_eq!(
                app.hq_setup.admission(),
                crate::hq_model_addon::Admission::Missing
            );
            app.settings.ui_theme = crate::settings::UiTheme::Light;
            app.settings.first_setup_completed = false;
        },
        setup_choices,
    );
    vec![
        preferences,
        favorites,
        favorites_three,
        smart,
        subfolder,
        organize,
        tag,
        metadata,
        fav_add,
        setup,
    ]
}
