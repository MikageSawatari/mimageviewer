//! Book exports reserve the existing Append owner before encoding starts.
use super::*;

pub(crate) const BOOK_EXPORT_SUCCESS_NOTICE: &str = "書き出して本に追加しました";

impl App {
    pub(crate) fn complete_flipbook_book_export(
        &mut self,
        outcome: crate::flipbook::export_worker::FlipbookExportOutcome,
        applied: mpsc::Sender<crate::flipbook::export_worker::FlipbookExportOutcome>,
        origin_recording_failed: bool,
    ) {
        use crate::flipbook::export_worker::FlipbookExportOutcome as Outcome;
        let (mut notice, failed) = match &outcome {
            Outcome::Published(_) => (BOOK_EXPORT_SUCCESS_NOTICE.to_owned(), false),
            Outcome::Cancelled => ("書き出しをキャンセルしました".into(), false),
            Outcome::Failed(reason) => (format!("書き出せませんでした: {reason}"), true),
        };
        if matches!(&outcome, Outcome::Published(_)) && origin_recording_failed {
            notice.push_str("\n元の場所を記録できませんでした");
        }
        if failed {
            self.show_feedback_error(notice.clone());
        } else {
            self.show_feedback_toast(notice.clone());
        }
        let _ = applied.send(outcome);
    }

    pub(crate) fn reserve_loop_anim_export_destination(
        &mut self,
        output: &crate::loop_anim::export::LoopAnimOutput,
    ) -> Result<Option<crate::book_export::BookExportTarget>, String> {
        match output {
            crate::loop_anim::export::LoopAnimOutput::New {
                naming:
                    crate::anim_export_ui::Naming {
                        destination: crate::anim_export_ui::Destination::Book { name },
                        ..
                    },
            } => self.reserve_book_export(name.clone()).map(Some),
            crate::loop_anim::export::LoopAnimOutput::ReplaceOrigin { .. }
            | crate::loop_anim::export::LoopAnimOutput::New { .. } => Ok(None),
        }
    }

    pub(crate) fn book_export_service_pending(&self) -> bool {
        self.book_op_pending.as_ref().is_some_and(|pending| {
            matches!(
                pending.intent,
                crate::books::BookOpIntent::Append {
                    origin: crate::books::BookAppendOrigin::Export,
                    ..
                }
            )
        })
    }

    pub(crate) fn book_export_choices(&self) -> crate::anim_export_ui::BookDestinationChoices {
        crate::anim_export_ui::BookDestinationChoices {
            names: if self.book_list_read_failed() {
                Err("本の一覧を読み込めませんでした")
            } else {
                self.book_shelf
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.rows.iter().map(|row| row.name.clone()).collect())
                    .ok_or("本の一覧を読み込んでいます")
            },
            selected: Some(self.active_book_name()),
        }
    }

    /// Current admission only; never retain these temporary reasons in the dialog.
    pub(crate) fn book_export_refusal(&self) -> Option<&'static str> {
        if self.book_op_pending.is_some()
            || self.book_video_append_confirmation.is_some()
            || self.book_structural_op.is_some()
        {
            return Some("製本処理中です");
        }
        if self.book_order_saving() {
            return Some("本の順序を保存中です");
        }
        if self.book_rename_reflection_pending() {
            return Some("名前変更の反映中です。完了後にやり直してください");
        }
        if self.remote_session_blocks_local_control() {
            return Some("mIV Remote の使用中は本を変更できません");
        }
        None
    }

    pub(crate) fn reserve_book_export(
        &mut self,
        name: String,
    ) -> Result<crate::book_export::BookExportTarget, String> {
        crate::books::validate_existing_book_name(&name)?;
        if let Some(reason) = self.book_export_refusal() {
            return Err(reason.into());
        }
        let row = self
            .book_shelf
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.rows.iter().find(|row| row.name == name))
            .ok_or("追加先の本がありません。本棚を確認してください")?;
        let scope = self.shelf_scope();
        let root = scope.root.clone();
        if !crate::folder_tree::path_eq(&row.path, &crate::books::book_folder(&root, &name)) {
            return Err(crate::books::UNMODIFIABLE_BOOK_NAME.into());
        }
        if !self.admit_book_append_followup_mutation() {
            // Admission already displayed its refusal.
            return Err(String::new());
        }
        self.book_append_operation_sequence =
            self.book_append_operation_sequence.wrapping_add(1).max(1);
        let (tx, rx) = mpsc::channel();
        self.book_op_pending = Some(crate::books::BookOpPending {
            rx,
            shelf_scope: Some(scope),
            intent: crate::books::BookOpIntent::Append {
                copy_source_books: Vec::new(),
                origin: crate::books::BookAppendOrigin::Export,
                operation_id: self.book_append_operation_sequence,
                source_context: self.projected_viewer_context_id(),
                accepted_revision: self.book_append_undo_revision,
                target_folder: crate::books::book_folder(&root, &name),
                skipped_containers: 0,
                observations: Default::default(),
            },
        });
        Ok(crate::book_export::BookExportTarget { root, name, tx })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_anim::export::{LoopAnimExportOutcome, RecipeSave};

    fn drain(app: &mut App, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.book_op_pending.is_some() {
            app.poll_book_op_pending(ctx);
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn book_export_origin_failure_notice_is_merged_once_for_both_export_owners() {
        for flipbook in [false, true] {
            for recipe_failed in [false, true] {
                if flipbook && recipe_failed {
                    continue;
                }
                let mut app = shelf();
                let root = app.book_root_path();
                let target = app.reserve_book_export("target".into()).unwrap();
                let temporary = app.tmp.path().join("encoded.gif");
                std::fs::write(&temporary, b"encoded").unwrap();
                let mut append = crate::books::append_exported_file(
                    crate::data_dir::get(),
                    root,
                    "target".into(),
                    temporary,
                    "animation.gif".into(),
                    &AtomicBool::new(false),
                )
                .unwrap();
                append.origin_recording_failed = true;
                let path = append.first_path.clone().unwrap();
                if flipbook {
                    let (applied, rx) = mpsc::channel();
                    target
                        .tx
                        .send(Ok(crate::books::BookOpResult::FlipbookExport {
                            append: Some(Box::new(append)),
                            outcome:
                                crate::flipbook::export_worker::FlipbookExportOutcome::Published(
                                    crate::depth_export::DepthExportSummary {
                                        output: path,
                                        bytes: Some(7),
                                        skipped: false,
                                    },
                                ),
                            applied,
                        }))
                        .unwrap();
                    drain(&mut app, &egui::Context::default());
                    assert!(rx.try_recv().is_ok());
                    assert!(rx.try_recv().is_err());
                } else {
                    let (applied, rx) = mpsc::channel();
                    let recipe = if recipe_failed {
                        RecipeSave::Failed {
                            reason: "test recipe failure".into(),
                        }
                    } else {
                        RecipeSave::Saved {
                            effects: Default::default(),
                        }
                    };
                    target
                        .tx
                        .send(Ok(crate::books::BookOpResult::LoopAnimExport {
                            append: Some(Box::new(append)),
                            outcome: LoopAnimExportOutcome::Published {
                                path,
                                recipe,
                                bytes: Some(7),
                            },
                            applied,
                        }))
                        .unwrap();
                    drain(&mut app, &egui::Context::default());
                    let LoopAnimExportOutcome::BookApplied { notice, .. } = rx.try_recv().unwrap()
                    else {
                        panic!("missing applied outcome");
                    };
                    assert_eq!(notice, app.fs_feedback_toast.as_ref().unwrap().0);
                    assert!(rx.try_recv().is_err());
                }
                let message = &app.fs_feedback_toast.as_ref().unwrap().0;
                assert_eq!(message.matches("元の場所を記録できませんでした").count(), 1);
                if recipe_failed {
                    assert!(message.contains("構成を保存できなかった"));
                } else {
                    assert!(message.starts_with(BOOK_EXPORT_SUCCESS_NOTICE));
                }
                app.fs_feedback_toast = None;
                app.poll_book_op_pending(&egui::Context::default());
                assert!(app.fs_feedback_toast.is_none());
            }
        }
    }

    #[test]
    fn export_rejects_a_snapshot_row_that_normalizes_to_another_book() {
        let mut app = shelf();
        let root = app.book_root_path();
        app.book_shelf
            .snapshot
            .as_mut()
            .unwrap()
            .rows
            .push(crate::books::BookInfo {
                name: ".旅行".into(),
                path: root.join(".旅行"),
                page_count: 0,
            });
        let revision = app.book_append_undo_revision;
        assert_eq!(
            app.reserve_book_export(".旅行".into()).err().unwrap(),
            crate::books::UNMODIFIABLE_BOOK_NAME
        );
        assert!(app.book_op_pending.is_none());
        assert_eq!(app.book_append_undo_revision, revision);
    }

    #[test]
    fn shelf_scope_rejects_an_unconfigured_test_root_on_the_calling_thread() {
        let mut app = shelf();
        app.settings.book_root = None;
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.shelf_scope())).is_err()
        );
    }

    #[test]
    fn export_append_clears_cached_edits_and_refreshes_after_modal_close() {
        let mut app = shelf();
        let root = app.book_root_path();
        let folder = root.join("target");
        app.current_folder = Some(folder.clone());
        let path = folder.join("0001_animation.gif");
        let key = crate::adjustment_db::normalize_path(&path);
        app.adjustment_db
            .as_ref()
            .unwrap()
            .set_page_params(&key, &crate::adjustment::AdjustParams::default())
            .unwrap();
        app.adjusted_page_keys.insert(key.clone());
        let target = app.reserve_book_export("target".into()).unwrap();
        let temporary = app.tmp.path().join("encoded.gif");
        std::fs::write(&temporary, b"encoded").unwrap();
        let summary = crate::books::append_exported_file(
            crate::data_dir::get(),
            root,
            "target".into(),
            temporary,
            "animation.gif".into(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(summary.metadata_copy.adjusted.contains(&key));
        app.loop_anim = Some(crate::ui_loop_anim::loop_anim_modal_for_test());
        let (applied, rx) = mpsc::channel();
        target
            .tx
            .send(Ok(crate::books::BookOpResult::LoopAnimExport {
                append: Some(Box::new(summary)),
                outcome: LoopAnimExportOutcome::Published {
                    path,
                    bytes: Some(7),
                    recipe: RecipeSave::Saved {
                        effects: Default::default(),
                    },
                },
                applied,
            }))
            .unwrap();
        let ctx = egui::Context::default();
        drain(&mut app, &ctx);
        assert!(matches!(
            rx.try_recv().unwrap(),
            LoopAnimExportOutcome::BookApplied { .. }
        ));
        assert!(!app.adjusted_page_keys.contains(&key));
        assert!(app.book_append_undo_receipt.is_none());
        assert!(app.folder_refresh_pending.is_some());
        assert!(app.book_op_pending.is_none());
        assert!(app.external_rescan_pending.is_none());
        app.consume_folder_refresh_pending(&ctx);
        assert!(app.folder_refresh_pending.is_some());
        assert!(app.external_rescan_pending.is_none());
        app.close_loop_anim(crate::ui_loop_anim::LoopAnimCloseReason::User);
        app.consume_folder_refresh_pending(&ctx);
        assert!(app.folder_refresh_pending.is_none());
        assert!(app.external_rescan_pending.is_some());
    }

    fn shelf() -> AppTestEnvForTest {
        let mut app = setup_app_for_test();
        let root = app.tmp.path().join("books");
        std::fs::create_dir_all(root.join("target")).unwrap();
        app.settings.book_root = Some(root.clone());
        app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());
        app
    }

    #[test]
    fn book_export_reserves_before_encode_rejects_competitors_and_ends_previous_undo() {
        let mut app = shelf();
        let root = app.book_root_path();
        let previous = root.join("previous");
        std::fs::create_dir_all(&previous).unwrap();
        let mut builder = crate::book_append_undo::AppendReceiptBuilder::begin(
            &root,
            &previous,
            "previous".into(),
        )
        .unwrap();
        let page = previous.join("0001_previous.jpg");
        std::fs::write(&page, b"previous page").unwrap();
        builder.record(&page).unwrap();
        app.book_append_undo_receipt = Some(crate::book_append_undo::BookAppendUndoReceipt {
            files: builder.finish().unwrap(),
            operation_id: 42,
            source_context: app.projected_viewer_context_id(),
            accepted_revision: app.book_append_undo_revision,
        });
        let revision = app.book_append_undo_revision;
        assert!(app.reserve_book_export("removed".into()).is_err());
        assert!(app.book_op_pending.is_none());
        assert_eq!(app.book_append_undo_revision, revision);
        let target = app.reserve_book_export("target".into()).unwrap();
        assert!(app.book_export_service_pending());
        assert!(app.book_append_undo_receipt.is_none());
        assert_eq!(app.book_append_undo_revision, revision.wrapping_add(1));
        assert_eq!(
            app.reserve_book_export("target".into()).err().unwrap(),
            "製本処理中です"
        );
        let ctx = egui::Context::default();
        app.start_book_create(&ctx, "other".into());
        assert!(app.book_export_service_pending());
        drop(target);
        app.poll_book_op_pending(&ctx);
        assert!(app.book_op_pending.is_none());
        assert!(app.fs_feedback_toast.as_ref().unwrap().0.contains("中断"));
    }

    #[test]
    fn ordinary_export_destinations_never_register_or_expire_book_undo() {
        let mut app = shelf();
        let revision = app.book_append_undo_revision;
        for destination in [
            crate::anim_export_ui::Destination::default(),
            crate::anim_export_ui::Destination::Folder {
                path: app.tmp.path().join("exports"),
            },
        ] {
            assert!(
                app.reserve_loop_anim_export_destination(
                    &crate::loop_anim::export::LoopAnimOutput::New {
                        naming: crate::anim_export_ui::Naming {
                            destination,
                            template: "out".into(),
                            overwrite: crate::export_batch::OverwritePolicy::Rename
                        }
                    }
                )
                .unwrap()
                .is_none()
            );
            assert!(app.book_op_pending.is_none());
            assert_eq!(app.book_append_undo_revision, revision);
        }
        let _target = app.reserve_book_export("target".into()).unwrap();
        let operation = app.book_append_operation_sequence;
        let original = app.tmp.path().join("original.gif");
        assert!(
            app.reserve_loop_anim_export_destination(
                &crate::loop_anim::export::LoopAnimOutput::ReplaceOrigin { path: original }
            )
            .unwrap()
            .is_none()
        );
        assert!(app.book_export_service_pending());
        assert_eq!(app.book_append_operation_sequence, operation);
    }

    #[test]
    fn book_export_owner_applies_final_path_shelf_delta_refresh_and_effects_once() {
        let mut app = shelf();
        let root = app.book_root_path();
        let folder = root.join("target");
        app.current_folder = Some(folder.clone());
        let target = app.reserve_book_export("target".into()).unwrap();
        // An external writer adds a page while encoding is held.
        std::fs::write(folder.join("0001_late.mp4"), b"late").unwrap();
        let temporary = app.tmp.path().join("encoded.mp4");
        std::fs::write(&temporary, b"encoded").unwrap();
        let append = crate::books::append_exported_file(
            crate::data_dir::get(),
            root,
            "target".into(),
            temporary,
            "animation.mp4".into(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let path = append.first_path.clone().unwrap();
        assert_eq!(path.file_name().unwrap(), "0002_animation.mp4");
        let mut effects = crate::rename_key_migration::StoreMutationEffects::default();
        effects.record_rows_changed(
            crate::rename_key_migration::STORES
                .iter()
                .find(|store| store.table == "loop_anim_recipes")
                .unwrap(),
            1,
        );
        let (applied, rx) = mpsc::channel();
        target
            .tx
            .send(Ok(crate::books::BookOpResult::LoopAnimExport {
                append: Some(Box::new(append)),
                outcome: LoopAnimExportOutcome::Published {
                    path: path.clone(),
                    bytes: Some(7),
                    recipe: RecipeSave::Saved { effects },
                },
                applied,
            }))
            .unwrap();
        app.loop_anim_index_stale = false;
        let ctx = egui::Context::default();
        app.loop_anim = Some(crate::ui_loop_anim::loop_anim_modal_for_test());
        drain(&mut app, &ctx);
        assert!(app.book_op_pending.is_none());
        assert!(app.book_append_undo_receipt.is_none());
        assert!(app.loop_anim_index_stale);
        assert!(app.external_rescan_pending.is_none());
        assert_eq!(app.folder_refresh_pending.as_ref().unwrap().folder, folder);
        assert_eq!(
            app.book_shelf.snapshot.as_ref().unwrap().rows[0].page_count,
            1
        );
        let LoopAnimExportOutcome::BookApplied {
            path: published,
            notice,
        } = rx.try_recv().unwrap()
        else {
            unreachable!()
        };
        assert_eq!(published, Some((path, Some(7))));
        assert_eq!(notice, BOOK_EXPORT_SUCCESS_NOTICE);
        let before = app.fs_feedback_toast.as_ref().unwrap().0.clone();
        app.fs_feedback_toast = None;
        app.loop_anim_index_stale = false;
        app.poll_book_op_pending(&ctx);
        assert!(app.fs_feedback_toast.is_none());
        assert!(!app.loop_anim_index_stale);
        assert_eq!(before, BOOK_EXPORT_SUCCESS_NOTICE);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn remote_acquisition_in_the_export_completion_frame_keeps_the_export_notice() {
        let service = include_str!("logic_service.rs");
        assert!(
            service.find("self.service_remote_session(ctx)").unwrap()
                < service
                    .find("if self.book_export_service_pending()")
                    .unwrap()
        );
        for book_ready_first in [false, true] {
            let mut app = shelf();
            let target = app.reserve_book_export("target".into()).unwrap();
            app.loop_anim = Some(crate::ui_loop_anim::loop_anim_modal_for_test());
            let handle = crate::remote_ipc::session::SessionHandle::new();
            app.set_remote_session_handle(handle.clone());
            let (applied, _rx) = mpsc::channel();
            let terminal = Ok(crate::books::BookOpResult::LoopAnimExport {
                append: None,
                outcome: LoopAnimExportOutcome::Published {
                    path: app.tmp.path().join("result.gif"),
                    bytes: Some(3),
                    recipe: RecipeSave::Failed {
                        reason: "fake recipe failure".into(),
                    },
                },
                applied,
            });
            let acquire = || {
                handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
                    client_id: "same-frame-export".into(),
                    peer: mimageviewer_ipc::SessionPeerInfo {
                        connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                        device_name: None,
                    },
                })
            };
            if book_ready_first {
                target.tx.send(terminal).unwrap();
                acquire();
            } else {
                acquire();
                target.tx.send(terminal).unwrap();
            }
            let ctx = egui::Context::default();
            app.service_remote_session(&ctx);
            app.poll_book_op_pending(&ctx);
            assert!(app.loop_anim.is_none());
            assert_eq!(
                app.fs_feedback_toast.as_ref().unwrap().0,
                "書き出しました。構成を保存できなかったため、このファイルからは開き直せません"
            );
        }
    }

    #[test]
    fn book_export_failure_is_applied_once_even_without_an_export_screen() {
        let mut app = shelf();
        let target = app.reserve_book_export("target".into()).unwrap();
        let (applied, rx) = mpsc::channel();
        target
            .tx
            .send(Ok(crate::books::BookOpResult::LoopAnimExport {
                append: None,
                outcome: LoopAnimExportOutcome::Failed(crate::depth_export::ExportFailure::Failed(
                    "fake encode failure".into(),
                )),
                applied,
            }))
            .unwrap();
        let ctx = egui::Context::default();
        app.poll_book_op_pending(&ctx);
        assert!(app.book_op_pending.is_none());
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            "fake encode failure"
        );
        let LoopAnimExportOutcome::BookApplied { path, notice } = rx.try_recv().unwrap() else {
            unreachable!()
        };
        assert!(path.is_none());
        assert_eq!(notice, "fake encode failure");
        app.fs_feedback_toast = None;
        app.apply_loop_anim_export_outcome(LoopAnimExportOutcome::BookApplied { path, notice });
        assert!(app.fs_feedback_toast.is_none());
    }

    #[test]
    fn book_export_reuses_confirmation_remote_and_rename_refusals_without_reserving() {
        let mut app = shelf();
        let source = app.tmp.path().join("large.mp4");
        std::fs::write(&source, b"video").unwrap();
        app.items = vec![GridItem::Video(source)];
        app.image_metas = vec![Some((0, 1_000_000_001))];
        app.selected = Some(0);
        app.add_grid_selection_to_named_book(&egui::Context::default(), "target".into());
        assert!(app.book_video_append_confirmation.is_some());
        assert_eq!(app.book_export_refusal(), Some("製本処理中です"));
        assert_eq!(
            app.reserve_book_export("target".into()).err().unwrap(),
            "製本処理中です"
        );
        assert!(app.book_op_pending.is_none());
        app.book_video_append_confirmation = None;
        assert!(app.book_export_refusal().is_none());
        let (tx, rx) = mpsc::channel();
        app.rename_pending = Some(crate::ui_dialogs::rename_item::RenamePending {
            source_path: app.tmp.path().join("before.jpg"),
            destination_path: app.tmp.path().join("after.jpg"),
            rx: rx.into(),
            collection_scope: crate::collection_store::CollectionSourceMigrationScope::Exact,
        });
        assert_eq!(
            app.reserve_book_export("target".into()).err().unwrap(),
            "名前変更の反映中です。完了後にやり直してください"
        );
        assert!(app.book_op_pending.is_none());
        drop(tx);
        app.rename_pending = None;
        assert!(app.book_export_refusal().is_none());
        let handle = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "book-export-test".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(
            app.reserve_book_export("target".into()).err().unwrap(),
            "mIV Remote の使用中は本を変更できません"
        );
        assert!(app.book_op_pending.is_none());
    }
}
