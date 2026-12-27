//! One modal owner captures the range; only the shared FIFO writer deletes it.
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui;

use crate::app::App;
use crate::auto_tag_job::AutoTagActivity;
use crate::feedback::FeedbackKind;
use crate::tags_db::TagsDb;

pub(crate) struct AutoTagRemovalCandidates {
    keys: Vec<String>,
    count: usize,
}

pub(crate) enum AutoTagRemovalPhase {
    Counting {
        rx: Receiver<Result<AutoTagRemovalCandidates, String>>,
    },
    Confirm {
        keys: Vec<String>,
        count: usize,
    },
    Deleting,
}

#[cfg(test)]
fn count_at(path: &std::path::Path, keys: Vec<String>) -> Result<AutoTagRemovalCandidates, String> {
    count_folders_at(path, keys, Vec::new())
}

fn count_folders_at(
    path: &std::path::Path,
    mut keys: Vec<String>,
    folders: Vec<String>,
) -> Result<AutoTagRemovalCandidates, String> {
    let count = if path.exists() {
        TagsDb::open_readonly(path)
            .and_then(|db| {
                if !folders.is_empty() {
                    keys = db.expand_auto_tag_folder_keys(&keys, &folders)?;
                }
                db.count_auto_tag_items(&keys)
            })
            .map_err(|error| error.to_string())?
    } else {
        0
    };
    Ok(AutoTagRemovalCandidates { keys, count })
}

impl App {
    fn auto_tag_removal_operation_disabled_reason(&self) -> Option<&'static str> {
        if self.remote_session_blocks_local_control() {
            return Some("リモート閲覧中は AI のタグを消せません");
        }
        if self.tagger_setup.blocks_auto_tag_deletion() {
            return Some("AI タグ付けのモデルの準備や操作を終えてから選んでください");
        }
        if self.main_chrome_pointer_blocked() {
            return Some("ほかの操作を終えてから AI のタグを消してください");
        }
        if self.metadata_import_dialog_open() {
            return Some("メタ情報の取り込みを終えてから選んでください");
        }
        match self.auto_tag.as_deref() {
            Some(AutoTagActivity::PreparingModel { .. }) => Some("AI タグ付けの準備中は消せません"),
            Some(AutoTagActivity::Running(_)) => Some("AI タグ付けの作成中は消せません"),
            Some(AutoTagActivity::Stopping(_)) => {
                Some("AI タグ付けを中止しています。終わってから選んでください")
            }
            Some(AutoTagActivity::Removing { .. }) => Some("AI のタグの消去を処理しています"),
            _ => None,
        }
    }

    pub(crate) fn auto_tag_removal_disabled_reason(
        &self,
        background: bool,
    ) -> Option<&'static str> {
        if self.remote_session_blocks_local_control() {
            return Some("リモート閲覧中は AI のタグを消せません");
        }
        if self.auto_tag_removal_dialog_visible() {
            return Some("AI のタグの消去を処理しています");
        }
        if let Some(reason) = self.auto_tag_removal_operation_disabled_reason() {
            return Some(reason);
        }
        if self.auto_tag_targets(background).paths.is_empty() {
            return Some("AI のタグを消す対象を選んでください");
        }
        None
    }

    pub(crate) fn request_remove_auto_tags(&mut self, ctx: &egui::Context, background: bool) {
        if let Some(reason) = self.auto_tag_removal_disabled_reason(background) {
            self.show_feedback_result(reason.into(), FeedbackKind::Info);
            return;
        }
        let targets = self.auto_tag_targets(background);
        let path = TagsDb::db_path();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name("auto-tag-delete-count".into())
            .spawn(move || {
                let started = std::time::Instant::now();
                let keys = targets
                    .paths
                    .iter()
                    .map(|target| crate::tags_db::item_key_for_path(target.path()))
                    .collect();
                let folders = targets
                    .paths
                    .iter()
                    .filter_map(|target| match target {
                        crate::ai::caption_job_worker::CaptionTarget::Book {
                            path,
                            kind: crate::app::book_cover::BookKind::Folder,
                        } => Some(crate::tags_db::item_key_for_path(path)),
                        _ => None,
                    })
                    .collect();
                let _ = tx.send(count_folders_at(&path, keys, folders));
                crate::perf::event(
                    "auto_tag",
                    "delete_count",
                    None,
                    0,
                    &[(
                        "ms",
                        serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                    )],
                );
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.auto_tag = Some(Box::new(AutoTagActivity::Removing {
                    phase: AutoTagRemovalPhase::Counting { rx },
                }))
            }
            Err(error) => self.auto_tag_removal_failed(error.to_string()),
        }
    }

    pub(crate) fn poll_auto_tag_removal(&mut self) {
        let Some(AutoTagActivity::Removing {
            phase: AutoTagRemovalPhase::Counting { rx },
        }) = self.auto_tag.as_deref()
        else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(candidates)) if candidates.count == 0 => {
                self.auto_tag = None;
                self.show_feedback_result(
                    "選んだ項目に AI のタグと内容の区分はありません".into(),
                    FeedbackKind::Info,
                );
            }
            Ok(Ok(AutoTagRemovalCandidates { keys, count })) => {
                self.auto_tag = Some(Box::new(AutoTagActivity::Removing {
                    phase: AutoTagRemovalPhase::Confirm { keys, count },
                }));
            }
            Ok(Err(error)) => self.auto_tag_removal_failed(error),
            Err(TryRecvError::Disconnected) => {
                self.auto_tag_removal_failed("count worker disconnected".into())
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn auto_tag_removal_failed(&mut self, error: String) {
        self.auto_tag = None;
        crate::logger::log(format!("[AUTO_TAG] removal failed: {error}"));
        self.show_feedback_result("AI のタグを消せませんでした".into(), FeedbackKind::Error);
    }

    pub(crate) fn finish_auto_tag_removal(&mut self, result: Result<usize, String>) {
        if !matches!(
            self.auto_tag.as_deref(),
            Some(AutoTagActivity::Removing {
                phase: AutoTagRemovalPhase::Deleting
            })
        ) {
            return;
        }
        self.auto_tag = None;
        match result {
            Ok(count) => self.show_feedback_result(
                format!("AI のタグと内容の区分を {count} 件から消しました"),
                FeedbackKind::Info,
            ),
            Err(error) => self.auto_tag_removal_failed(error),
        }
    }

    pub(crate) fn auto_tag_removal_dialog_visible(&self) -> bool {
        matches!(
            self.auto_tag.as_deref(),
            Some(AutoTagActivity::Removing { .. })
        )
    }

    fn confirm_auto_tag_removal(&mut self) {
        if !matches!(
            self.auto_tag.as_deref(),
            Some(AutoTagActivity::Removing {
                phase: AutoTagRemovalPhase::Confirm { .. }
            })
        ) {
            return;
        }
        let Some(activity) = self.auto_tag.take() else {
            return;
        };
        let AutoTagActivity::Removing {
            phase: AutoTagRemovalPhase::Confirm { keys, .. },
        } = *activity
        else {
            unreachable!()
        };
        // Temporarily retire only our modal before rechecking other admission gates.
        if let Some(reason) = self.auto_tag_removal_operation_disabled_reason() {
            self.show_feedback_result(reason.into(), FeedbackKind::Info);
            return;
        }
        if self.submit_auto_tag_removal(keys) {
            self.auto_tag = Some(Box::new(AutoTagActivity::Removing {
                phase: AutoTagRemovalPhase::Deleting,
            }));
        }
    }

    pub(crate) fn show_auto_tag_removal_dialog(&mut self, ctx: &egui::Context) {
        let deleting = matches!(
            self.auto_tag.as_deref(),
            Some(AutoTagActivity::Removing {
                phase: AutoTagRemovalPhase::Deleting
            })
        );
        let escape =
            !deleting && self.auto_tag_removal_dialog_visible() && self.dialog_escape_pressed(ctx);
        let Some(AutoTagActivity::Removing { phase }) = self.auto_tag.as_deref() else {
            return;
        };
        if escape {
            Self::consume_dialog_key(ctx, egui::Key::Escape);
        }
        match draw_auto_tag_removal_dialog(ctx, phase, escape) {
            ConfirmationAction::Remove => self.confirm_auto_tag_removal(),
            ConfirmationAction::Cancel => self.auto_tag = None,
            ConfirmationAction::None => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmationAction {
    None,
    Remove,
    Cancel,
}

fn auto_tag_removal_confirmation(count: usize) -> String {
    format!("AI が付けたタグと内容の区分を {count} 件から消します。この操作は元に戻せません。")
}

fn draw_auto_tag_removal_dialog(
    ctx: &egui::Context,
    phase: &AutoTagRemovalPhase,
    escape: bool,
) -> ConfirmationAction {
    let mut action = ConfirmationAction::None;
    let mut open = true;
    let window = egui::Window::new("AI のタグを消す")
        .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
        .default_width(380.0_f32.min((ctx.content_rect().width() - 100.0).max(180.0)))
        .collapsible(false)
        .resizable(false)
        // Removing the button while deleting would also change the title height.
        .open(&mut open)
        .close_button_enabled(!matches!(phase, AutoTagRemovalPhase::Deleting));
    window.show(ctx, |ui| {
        let confirmation = auto_tag_removal_confirmation(999999);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let height = ui
            .painter()
            .layout(
                confirmation,
                font,
                ui.visuals().text_color(),
                ui.available_width(),
            )
            .size()
            .y;
        let text = match phase {
            AutoTagRemovalPhase::Counting { .. } => "AI のタグを数えています…".into(),
            AutoTagRemovalPhase::Confirm { count, .. } => auto_tag_removal_confirmation(*count),
            AutoTagRemovalPhase::Deleting => "AI のタグを消しています…".into(),
        };
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
            ui.set_min_height(height);
            ui.label(text);
        });
        let confirming = matches!(phase, AutoTagRemovalPhase::Confirm { .. });
        let deleting = matches!(phase, AutoTagRemovalPhase::Deleting);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(confirming, egui::Button::new("消す"))
                .clicked_by(egui::PointerButton::Primary)
            {
                action = ConfirmationAction::Remove;
            }
            if ui
                .add_enabled(!deleting, egui::Button::new("キャンセル"))
                .clicked()
                || (!deleting && escape)
            {
                action = ConfirmationAction::Cancel;
            }
        });
    });
    if !open {
        action = ConfirmationAction::Cancel;
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppTestEnvForTest, setup_app_for_test};
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn counting_reserves_disabled_action_and_rejects_its_click() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, action| {
                    let next = draw_auto_tag_removal_dialog(
                        ui.ctx(),
                        &AutoTagRemovalPhase::Counting {
                            rx: mpsc::channel().1,
                        },
                        false,
                    );
                    if next != ConfirmationAction::None {
                        *action = next;
                    }
                },
                ConfirmationAction::None,
            );
        harness.run_steps(4);
        assert!(harness.get_by_label("消す").accesskit_node().is_disabled());
        harness.get_by_label("消す").click();
        harness.run_steps(2);
        assert!(*harness.state() == ConfirmationAction::None);
        harness.get_by_label("キャンセル").click();
        harness.run_steps(2);
        assert!(*harness.state() == ConfirmationAction::Cancel);
    }

    #[test]
    fn auto_tag_removal_folder_count_returns_actual_child_keys_for_fifo() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("tags.db");
        let db = TagsDb::open_at(&path).unwrap();
        for key in ["c:/a/one.png", "c:/a/sub/two.png", "c:/ab/keep.png"] {
            db.connection().execute("INSERT INTO auto_tag_items (item_key, run_id, model_id, vocab_version, score_floor, rating_general, rating_sensitive, rating_questionable, rating_explicit, created_at) VALUES (?1, 1, 'model', 'vocab', 0.2, 0.9, 0.1, 0, 0, 1)", [key]).unwrap();
        }
        let candidates = count_folders_at(
            &path,
            vec!["c:/a".into(), "c:/a/one.png".into()],
            vec!["c:/a".into()],
        )
        .unwrap();
        assert_eq!(candidates.count, 2);
        assert_eq!(
            candidates
                .keys
                .iter()
                .filter(|key| key.as_str() == "c:/a/one.png")
                .count(),
            1
        );
        assert!(candidates.keys.iter().any(|key| key == "c:/a/sub/two.png"));
        assert!(!candidates.keys.iter().any(|key| key == "c:/ab/keep.png"));
    }

    #[test]
    fn auto_tag_removal_count_includes_rating_only_and_deduplicates_keys() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("tags.db");
        let db = TagsDb::open_at(&path).unwrap();
        db.connection()
            .execute_batch(
                "INSERT INTO auto_tag_items
             (item_key, run_id, model_id, vocab_version, score_floor,
              rating_general, rating_sensitive, rating_questionable, rating_explicit, created_at)
             VALUES ('rating-only', 1, 'model', 'vocab', 0.2, 0.1, 0.2, 0.3, 0.4, 42);",
            )
            .unwrap();
        let keys = vec!["rating-only".into(), "missing".into(), "rating-only".into()];
        let candidates = count_at(&path, keys.clone()).unwrap();
        assert_eq!(candidates.count, 1);
        assert_eq!(
            candidates.keys, keys,
            "the full captured range is retained for all three tables"
        );
        assert_eq!(
            count_at(&temp.path().join("absent.db"), vec!["missing".into()])
                .unwrap()
                .count,
            0
        );
    }

    fn confirmation_env() -> AppTestEnvForTest {
        let mut env = setup_app_for_test();
        env.auto_tag = Some(Box::new(AutoTagActivity::Removing {
            phase: AutoTagRemovalPhase::Confirm {
                keys: vec!["one.png".into()],
                count: 1,
            },
        }));
        env
    }

    #[test]
    fn auto_tag_removal_confirmation_enter_never_confirms_and_escape_cancels() {
        let mut env = setup_app_for_test();
        let (counted, rx) = mpsc::channel();
        env.auto_tag = Some(Box::new(AutoTagActivity::Removing {
            phase: AutoTagRemovalPhase::Counting { rx },
        }));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(800.0, 500.0))
            .build_ui_state(
                |ui, env: &mut AppTestEnvForTest| {
                    env.poll_auto_tag_removal();
                    env.show_auto_tag_removal_dialog(ui.ctx());
                },
                env,
            );
        harness.run_steps(4);
        counted
            .send(Ok(AutoTagRemovalCandidates {
                keys: vec!["one.png".into()],
                count: 1,
            }))
            .unwrap();
        // Count adoption and an Enter intended for the previous UI share this frame.
        harness.key_press(egui::Key::Enter);
        harness.run_steps(4);
        harness.get_by_label("消す").focus();
        harness.run_steps(1);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        assert!(matches!(
            harness.state().auto_tag.as_deref(),
            Some(AutoTagActivity::Removing {
                phase: AutoTagRemovalPhase::Confirm { .. }
            })
        ));
        assert!(harness.state().tag_write_handle.is_none());
        assert!(harness.state().common_modal_dialog_open());
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        assert!(harness.state().auto_tag.is_none());
    }

    #[test]
    fn auto_tag_removal_deleting_is_modal_and_not_cancellable() {
        let mut env = setup_app_for_test();
        env.auto_tag = Some(Box::new(AutoTagActivity::Removing {
            phase: AutoTagRemovalPhase::Deleting,
        }));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(800.0, 500.0))
            .build_ui_state(
                |ui, env: &mut AppTestEnvForTest| env.show_auto_tag_removal_dialog(ui.ctx()),
                env,
            );
        harness.run_steps(4);
        harness.get_by_label("AI のタグを消しています…");
        for label in ["消す", "キャンセル", "Close window"] {
            assert!(
                harness.get_by_label(label).accesskit_node().is_disabled(),
                "{label}"
            );
            harness.get_by_label(label).click();
            harness.run_steps(2);
            assert!(harness.state().auto_tag_removal_dialog_visible(), "{label}");
        }
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        assert!(harness.state().auto_tag_removal_dialog_visible());
        assert!(harness.state().common_modal_dialog_open());
    }

    #[test]
    fn auto_tag_removal_count_zero_failure_cancel_and_terminal_release_single_owner() {
        let mut env = setup_app_for_test();
        let app: &mut App = &mut env;
        for result in [
            Ok(AutoTagRemovalCandidates {
                keys: vec!["none".into()],
                count: 0,
            }),
            Err("fixture DB error".into()),
        ] {
            let (tx, rx) = mpsc::channel();
            tx.send(result).unwrap();
            app.auto_tag = Some(Box::new(AutoTagActivity::Removing {
                phase: AutoTagRemovalPhase::Counting { rx },
            }));
            app.poll_auto_tag_removal();
            assert!(app.auto_tag.is_none());
            assert!(!app.auto_tag_blocks_import());
            assert!(app.tag_write_handle.is_none());
        }
        let (tx, rx) = mpsc::channel();
        app.auto_tag = Some(Box::new(AutoTagActivity::Removing {
            phase: AutoTagRemovalPhase::Counting { rx },
        }));
        app.auto_tag = None; // Window/Escape cancellation retires the sole receiver.
        assert!(
            tx.send(Ok(AutoTagRemovalCandidates {
                keys: vec![],
                count: 1
            }))
            .is_err()
        );
        app.poll_auto_tag_removal();
        assert!(app.auto_tag.is_none());
        app.auto_tag = Some(Box::new(AutoTagActivity::Removing {
            phase: AutoTagRemovalPhase::Deleting,
        }));
        assert!(
            app.request_auto_tags(vec!["one.png".into()].into())
                .is_err()
        );
        assert!(app.auto_tag_blocks_import());
        app.open_metadata_import_dialog();
        assert!(app.metadata_transfer.is_none());
        app.finish_auto_tag_removal(Ok(1));
        assert!(app.auto_tag.is_none());
        assert!(!app.auto_tag_blocks_import());
    }

    #[test]
    fn auto_tag_removal_cannot_start_during_preparation_or_metadata_import() {
        let mut env = setup_app_for_test();
        let folder = env.tmp.path().to_owned();
        let app: &mut App = &mut env;
        app.current_folder = Some(folder.clone());
        app.current_folder_last_mtime = Some(std::time::SystemTime::UNIX_EPOCH);
        assert!(
            app.request_auto_tags(vec!["one.png".into()].into())
                .unwrap()
        );
        assert!(
            app.auto_tag_removal_disabled_reason(false)
                .unwrap()
                .contains("準備")
        );
        app.auto_tag = None;
        app.open_metadata_import_dialog();
        assert!(app.metadata_import_dialog_open());
        assert!(app.auto_tag_removal_disabled_reason(false).is_some());
        app.request_remove_auto_tags(&egui::Context::default(), false);
        assert!(app.auto_tag.is_none());
    }

    #[test]
    fn auto_tag_removal_confirmation_submits_into_fifo_and_finishes_only_on_auto_result() {
        let mut env = confirmation_env();
        let app: &mut App = &mut env;
        let (handle, driver) = crate::tag_write_worker::TagWriteHandle::controlled_for_test();
        app.tag_write_handle = Some(handle);
        app.confirm_auto_tag_removal();
        assert!(matches!(
            app.auto_tag.as_deref(),
            Some(AutoTagActivity::Removing {
                phase: AutoTagRemovalPhase::Deleting
            })
        ));
        let job = driver.recv_job();
        assert!(
            matches!(job.kind, crate::tag_write_worker::TagJobKind::RemoveAutoRange { keys } if keys == ["one.png"])
        );
        assert_eq!(job.tx_id, 0);
        driver.publish_auto_result(crate::tag_write_worker::AutoTagWriteResult {
            changed_keys: vec!["one.png".into()],
            removal: true,
            result: Ok(1),
        });
        driver.finish_job();
        app.poll_tag_write_results();
        assert!(app.auto_tag.is_none());
        assert!(app.pending_tag_undos.is_empty());
        assert_eq!(app.meta_undo.undo_len(), 0);
    }
}
