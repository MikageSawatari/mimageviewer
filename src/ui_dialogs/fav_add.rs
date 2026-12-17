//! お気に入り追加ダイアログと、画面・AI が共有するお気に入りの確定処理。
//!
//! お気に入りに現在のフォルダを追加する際に、表示名を入力させるための
//! 小さなモーダルダイアログ。`App` の `fav_add_dialog` が開いているときだけ描画される。
//!
//! `update()` から `self.show_fav_add_dialog_window(ctx)` で呼ばれる。

#![allow(unused_imports)]

use std::path::PathBuf;

use eframe::egui;

use crate::app::App;
use crate::settings::{FavoriteAddError, MAX_FAVORITES};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FavoriteAddFlags {
    pub(crate) item_index: bool,
    pub(crate) container_index: bool,
    pub(crate) thumbs: bool,
    pub(crate) similar: bool,
}

impl App {
    /// Commit a favorite through the same path used by the add dialog.
    /// Physical-folder admission belongs to the caller; this does not inspect the target.
    pub(crate) fn commit_favorite_add(
        &mut self,
        name: String,
        target: PathBuf,
        flags: FavoriteAddFlags,
    ) -> Result<uuid::Uuid, FavoriteAddError> {
        let target = crate::path_key::normalize_input_path(&target);
        let name = name.trim().to_string();
        self.settings.try_add_favorite(name, target)?;
        // 追加した最後のエントリに自動インデックスフラグを反映
        let similar_feature_enabled = self.similar_feature_capability().is_enabled();
        let (newly_on_structure, newly_on_similar, fav_id, fav_path) =
            if let Some(last) = self.settings.favorites.last_mut() {
                last.auto_index_structure = flags.container_index;
                last.auto_index_metadata = flags.item_index;
                last.auto_index_thumbs = flags.thumbs;
                if similar_feature_enabled {
                    last.auto_index_similar = flags.similar;
                }
                (
                    last.auto_index_structure,
                    last.auto_index_similar,
                    last.id,
                    last.path.clone(),
                )
            } else {
                (false, false, uuid::Uuid::nil(), PathBuf::new())
            };
        self.settings.save();
        // The ordinary metadata watcher remains live while the optional similar
        // service is paused. Do not route the hidden saved flag through its
        // configure/purge path.
        if similar_feature_enabled {
            self.apply_favorite_similar_index_change(&fav_path, newly_on_similar);
        } else {
            self.sync_shared_favorite_indexers();
        }
        // 名前索引: 新規追加 + structure=true なら bulk を起動。
        // apply_favorite_name_index_change に一本化して、cancel/progress
        // 管理 (name_bulk_handles) も揃える。
        if newly_on_structure {
            self.apply_favorite_name_index_change(fav_id, &fav_path, true);
        }
        // cache_creator_checked は favorites と同じ長さを保つ
        self.cc.checked.resize(self.settings.favorites.len(), false);
        Ok(fav_id)
    }

    /// Apply only supplied index flags, in the favorites editor's commit order.
    pub(crate) fn commit_favorite_index_flags(
        &mut self,
        id: uuid::Uuid,
        item_index: Option<bool>,
        container_index: Option<bool>,
    ) -> bool {
        let Some(favorite) = self.settings.favorites.iter_mut().find(|fav| fav.id == id) else {
            return false;
        };
        let container_changed =
            container_index.is_some_and(|value| value != favorite.auto_index_structure);
        let item_changed = item_index.is_some_and(|value| value != favorite.auto_index_metadata);
        if !container_changed && !item_changed {
            return false;
        }
        if let Some(value) = container_index {
            favorite.auto_index_structure = value;
        }
        if let Some(value) = item_index {
            favorite.auto_index_metadata = value;
        }
        let path = favorite.path.clone();
        let container_on = favorite.auto_index_structure;
        let item_on = favorite.auto_index_metadata;
        // Helpers consume the complete updated settings snapshot, including both flags.
        if container_changed {
            self.apply_favorite_name_index_change(id, &path, container_on);
        }
        if item_changed {
            self.apply_favorite_meta_index_change(id, item_on);
        }
        self.settings.save();
        true
    }

    pub(crate) fn show_fav_add_dialog_window(&mut self, ctx: &egui::Context) {
        if !self.fav_add_dialog.is_open() {
            return;
        }

        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        let dialog_pos = ctx.content_rect().min + egui::vec2(80.0, 60.0);
        let enter_pressed = self.dialog_enter_pressed(ctx);
        let escape_pressed = self.dialog_escape_pressed(ctx);

        egui::Window::new("お気に入りに追加")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_pos(dialog_pos)
            .show(ctx, |ui| {
                ui.set_min_width(420.0);

                if let Some(ref target) = self.fav_add_target {
                    ui.label("次のフォルダをお気に入りに追加します:");
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(target.to_string_lossy())
                            .monospace()
                            .weak(),
                    );
                    ui.add_space(8.0);
                    let field_label = ui.label("表示名 (ツールバーやメニューに表示される名前):");
                    ui.add_space(2.0);

                    let mut output = crate::ime_focus::show_singleline(
                        ui,
                        &mut self.fav_add_name_input,
                        None,
                        |edit| edit.desired_width(f32::INFINITY),
                    );
                    output.response.response = output.response.response.labelled_by(field_label.id);
                    let can_focus = ctx.input(|i| i.focused)
                        && (output.response.has_focus() || ui.memory(|m| m.focused().is_none()));
                    crate::ime_focus::select_all_on_dialog_open(
                        &mut output,
                        &mut self.fav_add_dialog,
                        can_focus,
                    );
                    let resp = output.response;
                    if !resp.has_focus() && can_focus && !crate::ime_focus::ime_input_active(ctx) {
                        crate::ime_focus::request_singleline_focus(&resp);
                    }
                    // Enter で決定 (IME 変換中は dialog_enter_pressed が false を返す)
                    if resp.lost_focus() && enter_pressed {
                        apply = true;
                    }

                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "登録数: {} / {}",
                            self.settings.favorites.len(),
                            MAX_FAVORITES
                        ))
                        .weak(),
                    );
                    if let Some(error) = self.fav_add_error.as_deref() {
                        ui.add_space(4.0);
                        ui.colored_label(egui::Color32::from_rgb(220, 80, 80), error);
                    }

                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new(
                            "索引化 (あとで編集可能):\n\
                             チェックした項目はこの場で 1 回全走査し、以降は\n\
                             ファイルの変更監視で自動更新します。\n\
                             終了中の変更を起動時に確認するかは設定で選べます。",
                        )
                        .weak(),
                    );
                    ui.add_space(2.0);
                    ui.checkbox(
                        &mut self.fav_add_auto_index_structure,
                        self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalFavSearch).map(|key| format!("コンテナ索引 (フォルダ・ZIP・PDF を {key} で名前検索)")).unwrap_or_else(|| "コンテナ索引 (フォルダ・ZIP・PDF を名前検索)".to_owned()),
                    );
                    ui.checkbox(
                        &mut self.fav_add_auto_index_metadata,
                        self.keymap.ui_chord_label(crate::keymap::KeyAction::GlobalMetadataSearch).map(|key| format!("アイテム索引 (画像・PDF・動画をファイル名 / タグ / EXIF 等で {key} 検索)")).unwrap_or_else(|| "アイテム索引 (画像・PDF・動画をファイル名 / タグ / EXIF 等で検索)".to_owned()),
                    );
                    if favorite_add_similar_control_visible(self.similar_feature_capability()) {
                        ui.checkbox(
                            &mut self.fav_add_auto_index_similar,
                            "別バージョン索引 (表示中の画像と同じ絵の別バージョンを検索)",
                        );
                    }
                    // サムネイルは I/O が重い (GB 規模) ため自動化から外し、手動バルクのみ
                    // (「お気に入り」ダイアログからサムネ一括作成ボタンで起動)
                } else {
                    ui.label("追加対象のフォルダが不明です。");
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let can_apply =
                        self.fav_add_target.is_some() && !self.fav_add_name_input.trim().is_empty();
                    if ui
                        .add_enabled(can_apply, egui::Button::new("  追加  "))
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button("キャンセル").clicked() {
                        cancel = true;
                    }
                });
            });

        if apply {
            self.fav_add_error = None;
            if let Some(target) = self.fav_add_target.clone() {
                let flags = FavoriteAddFlags {
                    item_index: self.fav_add_auto_index_metadata,
                    container_index: self.fav_add_auto_index_structure,
                    thumbs: self.fav_add_auto_index_thumbs,
                    similar: self.fav_add_auto_index_similar,
                };
                match self.commit_favorite_add(self.fav_add_name_input.clone(), target, flags) {
                    Ok(_) => {
                        self.fav_add_dialog.close();
                        self.fav_add_name_input.clear();
                        self.fav_add_target = None;
                        self.fav_add_error = None;
                        // 次回デフォルト値は false リセット (design doc §8.2 の "環境設定のデフォルトから取る" は v1.x で検討)
                        self.fav_add_auto_index_structure = false;
                        self.fav_add_auto_index_metadata = false;
                        self.fav_add_auto_index_thumbs = false;
                        self.fav_add_auto_index_similar = false;
                    }
                    Err(FavoriteAddError::Duplicate) => {
                        self.fav_add_error =
                            Some("このフォルダはすでにお気に入りに登録されています。".to_string());
                    }
                    Err(FavoriteAddError::LimitReached { max }) => {
                        self.fav_add_error = Some(format!(
                            "お気に入りは最大 {max} 件まで登録できます。不要な項目を削除してから追加してください。"
                        ));
                    }
                }
            } else {
                self.fav_add_error = Some("追加対象のフォルダが不明です。".to_string());
            }
        } else if cancel || !open || escape_pressed {
            self.fav_add_dialog.close();
            self.fav_add_name_input.clear();
            self.fav_add_target = None;
            self.fav_add_error = None;
            self.fav_add_auto_index_structure = false;
            self.fav_add_auto_index_metadata = false;
            self.fav_add_auto_index_thumbs = false;
            self.fav_add_auto_index_similar = false;
        }
    }
}

fn favorite_add_similar_control_visible(
    capability: crate::similar_index::SimilarFeatureCapability,
) -> bool {
    capability.is_enabled()
}

#[cfg(test)]
mod similar_control_visibility_tests {
    use super::favorite_add_similar_control_visible;
    use crate::similar_index::SimilarFeatureCapability;

    #[test]
    fn similar_control_visibility_follows_the_shared_capability() {
        assert!(!favorite_add_similar_control_visible(
            SimilarFeatureCapability::Paused
        ));
        assert!(favorite_add_similar_control_visible(
            SimilarFeatureCapability::Enabled
        ));
        assert!(favorite_add_similar_control_visible(
            crate::similar_index::PRODUCT_SIMILAR_FEATURE_CAPABILITY
        ));
    }
}

#[cfg(test)]
mod favorite_commit_tests {
    use super::*;

    fn setup_app() -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        // State/commit coverage only: indexer integration has its own manager fixtures.
        // Keep these commits from starting scan workers or touching any physical root.
        app.name_index_manager = None;
        app.search_index_db = None;
        app.indexer_init = crate::app::IndexerInit::NotStarted;
        app.similar_index = None;
        app.settings.favorites.clear();
        app.cc.checked.clear();
        app
    }

    #[test]
    fn fav_add_commit_trims_normalizes_sets_flags_and_aligns_checked() {
        let mut app = setup_app();
        let first = app.tmp.path().join("first");
        app.settings
            .try_add_favorite("First".into(), first)
            .unwrap();
        app.cc.checked = vec![true];
        let target = PathBuf::from("c:/Pictures/Favorite");
        let id = app
            .commit_favorite_add(
                "  Favorite\t ".into(),
                target.clone(),
                FavoriteAddFlags {
                    item_index: true,
                    container_index: true,
                    thumbs: true,
                    similar: true,
                },
            )
            .unwrap();

        let favorite = app.settings.favorites.last().unwrap();
        assert_eq!(favorite.id, id);
        assert_ne!(id, uuid::Uuid::nil());
        assert_eq!(favorite.name, "Favorite");
        assert_eq!(
            favorite.path,
            crate::path_key::normalize_input_path(&target)
        );
        assert!(favorite.auto_index_metadata);
        assert!(favorite.auto_index_structure);
        assert!(favorite.auto_index_thumbs);
        assert!(
            !favorite.auto_index_similar,
            "paused service keeps its default flag"
        );
        assert_eq!(app.cc.checked, vec![true, false]);
        assert!(app.name_index_manager.is_none());
        assert!(app.similar_index.is_none());
    }

    #[test]
    fn fav_add_commit_duplicate_and_limit_leave_entries_and_checked_unchanged() {
        let mut app = setup_app();
        let target = app.tmp.path().join("favorite");
        app.commit_favorite_add("First".into(), target.clone(), FavoriteAddFlags::default())
            .unwrap();
        app.cc.checked[0] = true;
        let first_id = app.settings.favorites[0].id;
        assert_eq!(
            app.commit_favorite_add(
                "Duplicate".into(),
                target.clone(),
                FavoriteAddFlags::default()
            ),
            Err(FavoriteAddError::Duplicate)
        );
        assert_eq!(app.settings.favorites.len(), 1);
        assert_eq!(app.settings.favorites[0].id, first_id);
        assert_eq!(app.settings.favorites[0].name, "First");
        assert_eq!(app.cc.checked, vec![true]);

        for index in 1..MAX_FAVORITES {
            let path = app.tmp.path().join(format!("favorite-{index}"));
            app.settings
                .try_add_favorite(index.to_string(), path)
                .unwrap();
        }
        let checked_before = app.cc.checked.clone();
        let overflow = app.tmp.path().join("overflow");
        assert_eq!(
            app.commit_favorite_add("Overflow".into(), overflow, FavoriteAddFlags::default()),
            Err(FavoriteAddError::LimitReached { max: MAX_FAVORITES })
        );
        assert_eq!(app.settings.favorites.len(), MAX_FAVORITES);
        assert_eq!(app.cc.checked, checked_before);
        // Preserve Settings' duplicate-before-limit precedence.
        assert_eq!(
            app.commit_favorite_add("Duplicate".into(), target, FavoriteAddFlags::default()),
            Err(FavoriteAddError::Duplicate)
        );
    }

    #[test]
    fn fav_add_commit_preserves_legacy_empty_name_admission() {
        let mut app = setup_app();
        let target = app.tmp.path().join("empty-name");
        app.commit_favorite_add(" \t ".into(), target, FavoriteAddFlags::default())
            .unwrap();
        assert_eq!(app.settings.favorites[0].name, "");
    }

    #[test]
    fn fav_add_dialog_button_commits_and_resets_through_the_shared_path() {
        use egui_kittest::kittest::Queryable;
        let mut app = setup_app();
        let target = app.tmp.path().join("dialog-favorite");
        std::fs::create_dir(&target).unwrap();
        app.settings.book_root = Some(app.tmp.path().join("books"));
        app.fav_add_target = Some(target.clone());
        app.fav_add_name_input = "  Dialog Favorite  ".into();
        app.fav_add_auto_index_structure = true;
        app.fav_add_auto_index_metadata = true;
        app.fav_add_dialog.open();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(900.0, 700.0))
            .build_ui_state(
                |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.show_fav_add_dialog_window(ui.ctx())
                },
                app,
            );
        harness.run();
        harness.get_by_label("  追加  ").click();
        harness.run();
        let app = harness.state();
        let favorite = &app.settings.favorites[0];
        assert_eq!(favorite.name, "Dialog Favorite");
        assert_eq!(
            favorite.path,
            crate::path_key::normalize_input_path(&target)
        );
        assert!(favorite.auto_index_metadata && favorite.auto_index_structure);
        assert_eq!(app.cc.checked, [false]);
        assert!(!app.fav_add_dialog.is_open());
        assert!(app.fav_add_target.is_none());
        assert!(app.fav_add_name_input.is_empty());
        assert!(!app.fav_add_auto_index_metadata && !app.fav_add_auto_index_structure);
    }

    #[test]
    fn favorite_index_commit_changes_only_supplied_flags_and_preserves_other_state() {
        let mut app = setup_app();
        let target = app.tmp.path().join("favorite");
        let id = app
            .commit_favorite_add(
                "Favorite".into(),
                target.clone(),
                FavoriteAddFlags::default(),
            )
            .unwrap();
        app.settings.favorites[0].auto_index_thumbs = true;
        app.settings.favorites[0].auto_index_similar = true;
        app.cc.checked[0] = true;

        assert!(app.commit_favorite_index_flags(id, Some(true), Some(true)));
        assert!(app.commit_favorite_index_flags(id, Some(false), None));
        let favorite = &app.settings.favorites[0];
        assert_eq!(favorite.id, id);
        assert_eq!(favorite.name, "Favorite");
        assert_eq!(favorite.path, target);
        assert!(!favorite.auto_index_metadata);
        assert!(favorite.auto_index_structure);
        assert!(favorite.auto_index_thumbs);
        assert!(favorite.auto_index_similar);
        assert_eq!(app.cc.checked, vec![true]);
        assert!(!app.commit_favorite_index_flags(id, Some(false), Some(true)));
        assert!(!app.commit_favorite_index_flags(id, None, None));
        assert!(!app.commit_favorite_index_flags(uuid::Uuid::new_v4(), Some(true), Some(false)));
        assert!(app.commit_favorite_index_flags(id, None, Some(false)));
        assert!(!app.settings.favorites[0].auto_index_structure);
        assert!(app.settings.favorites[0].auto_index_similar);
        assert!(app.settings.favorites[0].auto_index_thumbs);
    }
}

#[cfg(test)]
mod select_all_on_open_tests {
    use super::*;
    use egui::text::{CCursor, CCursorRange};

    type Harness = egui_kittest::Harness<'static, crate::app::AppTestEnvForTest>;
    const INITIAL: &str = "日本語フォルダ";

    fn harness(text: &str) -> Harness {
        harness_with_other_field(text, false)
    }

    fn harness_with_other_field(text: &str, other_field: bool) -> Harness {
        let mut app = crate::app::setup_app_for_test();
        app.fav_add_target = Some(app.tmp.path().join("favorite"));
        app.fav_add_name_input = text.to_owned();
        app.fav_add_dialog.open();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .with_size(egui::vec2(1000.0, 760.0))
            .build_ui_state(
                move |ui, app: &mut crate::app::AppTestEnvForTest| {
                    app.update_ime_state(ui.ctx());
                    if other_field {
                        let label = ui.label("Other field");
                        crate::ime_focus::add_singleline(
                            ui,
                            &mut app.open_folder_input,
                            None,
                            |edit| edit.id(egui::Id::unique("section1037_other_field")),
                        )
                        .labelled_by(label.id);
                    }
                    app.show_fav_add_dialog_window(ui.ctx());
                },
                app,
            );
        harness.run();
        harness
    }

    fn field_id(harness: &Harness) -> egui::Id {
        harness
            .ctx
            .memory(|memory| memory.focused())
            .expect("dialog field has focus")
    }

    fn range(harness: &Harness, id: egui::Id) -> std::ops::Range<usize> {
        let range = egui::TextEdit::load_state(&harness.ctx, id)
            .unwrap()
            .cursor
            .char_range()
            .unwrap()
            .as_sorted_char_range();
        range.start.0..range.end.0
    }

    fn put_caret(harness: &Harness, id: egui::Id, index: usize) {
        let mut state = egui::TextEdit::load_state(&harness.ctx, id).unwrap();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(index))));
        state.store(&harness.ctx, id);
    }

    fn caret_position(h: &Harness, id: egui::Id, index: usize) -> egui::Pos2 {
        // Use the actual painted galley, including TextEdit's inset.
        let text = h
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == INITIAL => Some(text),
                _ => None,
            })
            .expect("dialog text is painted");
        let caret = text.galley.pos_from_cursor(CCursor::new(index));
        let pos = text.pos + caret.center().to_vec2();
        assert!(h.ctx.read_response(id).unwrap().rect.contains(pos));
        pos
    }

    fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn run_pointer_activation(other_field: bool, drag: bool) {
        let mut h = harness_with_other_field(INITIAL, other_field);
        let id = field_id(&h);
        h.state_mut().fav_add_dialog.close();
        if other_field {
            crate::ime_focus::request_singleline_focus_id(
                &h.ctx,
                egui::Id::unique("section1037_other_field"),
            );
        } else {
            h.input_mut().focused = false;
            h.input_mut().events = vec![egui::Event::WindowFocused(false)];
        }
        h.run();
        h.state_mut().fav_add_dialog.open();
        h.run();
        assert_eq!(
            h.state().fav_add_dialog,
            crate::ime_focus::TextInputDialogState::AwaitingFocus,
        );
        if other_field {
            assert_eq!(field_id(&h), egui::Id::unique("section1037_other_field"));
        }

        let start = caret_position(&h, id, 3);
        let end = caret_position(&h, id, if drag { 5 } else { 3 });
        h.input_mut().focused = true;
        h.input_mut().events = if other_field {
            Vec::new()
        } else {
            vec![egui::Event::WindowFocused(true)]
        };
        h.input_mut()
            .events
            .extend([egui::Event::PointerMoved(start), pointer(start, true)]);
        h.step();
        // Assert before release: TextEdit moves the caret on the press itself.
        assert!(h.ctx.input(|input| input.pointer.primary_down()));
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), 3..3);
        assert_eq!(
            h.state().fav_add_dialog,
            crate::ime_focus::TextInputDialogState::Open
        );
        if drag {
            h.input_mut().events = vec![egui::Event::PointerMoved(end)];
            h.step();
            assert_eq!(range(&h, id), 3..5);
        }
        h.input_mut().events = vec![pointer(end, false)];
        h.step();
        assert_eq!(range(&h, id), 3..if drag { 5 } else { 3 });
        h.input_mut().events = vec![egui::Event::Text("X".to_owned())];
        h.step();
        h.run();
        let expected: String = INITIAL
            .chars()
            .take(3)
            .chain("X".chars())
            .chain(INITIAL.chars().skip(if drag { 5 } else { 3 }))
            .collect();
        assert_eq!(h.state().fav_add_name_input, expected);
        assert_eq!(range(&h, id), 4..4);
    }

    #[test]
    fn fav_add_section1037_inactive_pointer_press_preserves_caret_and_inserts() {
        run_pointer_activation(false, false);
    }

    #[test]
    fn fav_add_section1037_pointer_click_immediate_arrow_keeps_focus_after_pass() {
        let mut h = harness_with_other_field(INITIAL, true);
        let id = field_id(&h);
        h.state_mut().fav_add_dialog.close();
        let other_id = egui::Id::unique("section1037_other_field");
        crate::ime_focus::request_singleline_focus_id(&h.ctx, other_id);
        h.run();
        h.state_mut().fav_add_dialog.open();
        h.run();
        assert_eq!(field_id(&h), other_id);
        assert_eq!(
            h.state().fav_add_dialog,
            crate::ime_focus::TextInputDialogState::AwaitingFocus
        );

        let pos = caret_position(&h, id, 3);
        // Both edges belong to one input frame; a separate release frame would
        // give TextEdit another pass to install its arrow filter and hide the bug.
        h.input_mut().events = vec![
            egui::Event::PointerMoved(pos),
            pointer(pos, true),
            pointer(pos, false),
        ];
        h.step();
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), 3..3);
        assert_eq!(
            h.state().fav_add_dialog,
            crate::ime_focus::TextInputDialogState::Open
        );

        // No idle/run/release frame between the click and this arrow.
        h.input_mut().events = vec![egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: Some(egui::Key::ArrowDown),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        h.step();
        // Inspect Memory after ctx.run_ui has finished, including end-pass.
        assert_eq!(field_id(&h), id);
        let end = INITIAL.chars().count(); // egui moves Down to the single row's end.
        assert_eq!(range(&h, id), end..end);
        assert_eq!(h.state().fav_add_name_input, INITIAL);

        h.input_mut().events = vec![egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: Some(egui::Key::ArrowDown),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        h.step();
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), end..end);
    }

    #[test]
    fn fav_add_section1037_other_field_pointer_press_preserves_caret_and_inserts() {
        run_pointer_activation(true, false);
    }

    #[test]
    fn fav_add_section1037_other_field_pointer_drag_preserves_selection() {
        run_pointer_activation(true, true);
    }

    #[test]
    fn fav_add_section1037_reopen_selects_all_retained_cursor_in_chars() {
        use egui_kittest::kittest::Queryable;
        // Exercise external close, Escape, cancel and the titlebar close button.
        for close in 0..4 {
            let mut h = harness(INITIAL);
            let id = field_id(&h);
            put_caret(&h, id, 3);
            match close {
                0 => h.state_mut().fav_add_dialog.close(),
                1 => {
                    h.input_mut().events = vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: Some(egui::Key::Escape),
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]
                }
                2 => h.get_by_label("キャンセル").click(),
                _ => h.get_by_label("Close window").click(),
            }
            h.run();
            assert!(!h.state().fav_add_dialog.is_open());
            // Closing the Window does not remove TextEditState from egui.
            assert_eq!(range(&h, id), 3..3);
            h.state_mut().fav_add_name_input = INITIAL.to_owned();
            let target = h.state().tmp.path().join("favorite");
            h.state_mut().fav_add_target = Some(target);
            h.state_mut().fav_add_dialog.open();
            h.run();
            assert_eq!(field_id(&h), id);
            assert_ne!(INITIAL.len(), INITIAL.chars().count());
            assert_eq!(range(&h, id), 0..INITIAL.chars().count());
        }
    }

    #[test]
    fn fav_add_section1037_typing_replaces_selected_default() {
        let mut h = harness(INITIAL);
        h.input_mut().events = vec![egui::Event::Text("置換".to_owned())];
        h.step();
        assert_eq!(h.state().fav_add_name_input, "置換");
    }

    #[test]
    fn fav_add_section1037_later_frames_preserve_moved_caret() {
        let mut h = harness(INITIAL);
        let id = field_id(&h);
        put_caret(&h, id, 3);
        h.step();
        assert_eq!(range(&h, id), 3..3);
        h.input_mut().events = vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: Some(egui::Key::ArrowLeft),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }];
        h.step();
        h.run();
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), 2..2);
    }

    #[test]
    fn fav_add_section1037_empty_default_has_zero_caret() {
        let h = harness("");
        assert_eq!(range(&h, field_id(&h)), 0..0);
    }

    #[test]
    fn fav_add_section1037_composition_preserves_range_without_late_selection() {
        let mut h = harness(INITIAL);
        let id = field_id(&h);
        put_caret(&h, id, 3);
        h.state_mut().fav_add_dialog.open();
        h.input_mut().events = vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "仮".to_owned(),
            active_range_chars: None,
        })];
        h.step();
        assert!(h.state().ime_input_active(&h.ctx));
        assert_eq!(range(&h, id), 3..4);
        assert_eq!(
            h.state().fav_add_dialog,
            crate::ime_focus::TextInputDialogState::Open
        );
        h.input_mut().events = vec![egui::Event::Ime(egui::ImeEvent::Commit("確定".to_owned()))];
        h.step();
        h.run();
        assert_eq!(range(&h, id), 5..5);
        let expected: String = INITIAL
            .chars()
            .take(3)
            .chain("確定".chars())
            .chain(INITIAL.chars().skip(3))
            .collect();
        assert_eq!(h.state().fav_add_name_input, expected);
    }

    #[test]
    fn fav_add_section1037_inactive_open_waits_for_window_focus_once() {
        let mut h = harness(INITIAL);
        let id = field_id(&h);
        put_caret(&h, id, 3);
        h.state_mut().fav_add_dialog.close();
        h.run();
        h.input_mut().focused = false;
        h.input_mut().events = vec![egui::Event::WindowFocused(false)];
        h.state_mut().fav_add_dialog.open();
        h.step();
        h.step();
        assert_eq!(
            h.state().fav_add_dialog,
            crate::ime_focus::TextInputDialogState::AwaitingFocus
        );
        assert_eq!(range(&h, id), 3..3);

        h.input_mut().focused = true;
        h.input_mut().events = vec![egui::Event::WindowFocused(true)];
        h.step();
        assert_eq!(field_id(&h), id);
        assert_eq!(range(&h, id), 0..INITIAL.chars().count());
        assert_eq!(
            h.state().fav_add_dialog,
            crate::ime_focus::TextInputDialogState::Open
        );
        put_caret(&h, id, 2);
        h.run();
        assert_eq!(range(&h, id), 2..2);
    }
}
