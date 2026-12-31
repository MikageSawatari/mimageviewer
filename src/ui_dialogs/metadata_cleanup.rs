//! 明示操作の孤児メタデータ整理ダイアログ。

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::Ordering;

use eframe::egui;

use crate::app::App;
use crate::metadata_cleanup::{CleanupTask, WorkerResult};

impl App {
    pub(crate) fn poll_metadata_cleanup(&mut self, ctx: &egui::Context) {
        let message = self.metadata_cleanup_pending.as_ref().and_then(|pending| {
            match pending.rx.try_recv() {
                Ok(message) => Some(message),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(match pending.task {
                    CleanupTask::Scan => WorkerResult::Scan(crate::metadata_cleanup::ScanReport {
                        errors: vec!["整理スキャンが予期せず終了しました".into()],
                        ..Default::default()
                    }),
                    CleanupTask::Delete => {
                        WorkerResult::Delete(crate::metadata_cleanup::DeleteReport {
                            errors: vec!["整理処理が予期せず終了しました".into()],
                            store_mutations:
                                crate::rename_key_migration::StoreMutationEffects::
                                    for_content_identity_index_stale(),
                            ..Default::default()
                        })
                    }
                }),
            }
        });
        let Some(message) = message else {
            if self.metadata_cleanup_pending.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            return;
        };
        let pending = self.metadata_cleanup_pending.take().unwrap();
        let message = if matches!(&message, WorkerResult::Scan(_))
            && pending.cancel.load(Ordering::Acquire)
        {
            WorkerResult::ScanCanceled
        } else {
            message
        };
        let idle_hold = pending.idle_hold;
        match message {
            WorkerResult::Scan(mut report) => {
                self.metadata_cleanup_result = None;
                if self.show_metadata_cleanup
                    && (report.orphan_total() > 0 || report.missing_folder_total() > 0)
                {
                    report.idle_hold = idle_hold;
                }
                self.metadata_cleanup_scan = Some(report);
            }
            WorkerResult::ScanCanceled => {
                self.metadata_cleanup_scan = None;
                self.show_feedback_toast("メタデータ整理のスキャンを中止しました".into());
            }
            WorkerResult::Delete(report) => {
                self.apply_metadata_cleanup_result(&report);
                self.metadata_cleanup_scan = None;
                self.metadata_cleanup_result = Some(report);
                self.try_start_next_rename_migration();
            }
        }
    }

    pub(crate) fn apply_metadata_cleanup_result(
        &mut self,
        report: &crate::metadata_cleanup::DeleteReport,
    ) {
        self.apply_content_identity_store_mutations(report.store_mutations.clone());
        self.purge_loaded_sidecar_roots(&report.deleted_orphan_paths);
        self.reload_book_resume_meters();
        if report.deleted_keys.is_empty() {
            return;
        }
        let deleted = report
            .deleted_keys
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        self.settings
            .video_watched_to_end
            .retain(|key| !deleted.contains(key.as_str()));
        self.rating_cache.clear();
        self.container_rating_state = crate::app::container_rating::ContainerRatingState::Empty;
        self.invalidate_rating_counts_cache();
        self.folder_rating_counts.clear();
        self.folder_rating_counts_loaded = false;
        self.tags_cache
            .retain(|key, _| !deleted.contains(key.as_str()));
        self.rating_session_writes
            .retain(|key, _| !deleted.contains(key.as_str()));
        self.folder_pin_map
            .retain(|key, _| !deleted.contains(key.as_str()));
        self.rating_view_rows
            .retain(|row| !deleted.contains(row.key.as_str()));
        for keys in [
            &mut self.adjusted_page_keys,
            &mut self.local_adjust_page_keys,
            &mut self.mask_page_keys,
            &mut self.conceal_page_keys,
            &mut self.comic_page_keys,
            &mut self.export_crop_page_keys,
        ] {
            keys.retain(|key| !deleted.contains(key.as_str()));
        }
        let removed_rotations = self
            .rotation_page_keys
            .keys()
            .filter(|key| deleted.contains(key.as_str()))
            .map(|key| (key.clone(), crate::rotation_db::Rotation::None))
            .collect::<Vec<_>>();
        self.update_rotation_page_owner(removed_rotations);
        self.invalidate_tag_apply_suggestions();
        self.reload_open_metadata_views_after_cleanup();
    }

    fn metadata_cleanup_can_start(&mut self) -> bool {
        self.metadata_cleanup_pending.is_none()
            && self.book_structural_op.is_none()
            && self.delete_pending.is_none()
            && self.delete_purge_retry_pending.is_none()
            && self.rename_pending.is_none()
            && self.rename_migration_in_flight.is_none()
            && self.rename_migration_queue.is_empty()
            && self.rename_migration_boot_retry.is_empty()
            && !self.rename_migration_writers_busy()
    }

    fn start_metadata_cleanup_scan(&mut self) {
        if !self.metadata_cleanup_can_start() {
            self.show_feedback_warning("ファイル操作の完了後にもう一度実行してください".into());
            return;
        }
        self.metadata_cleanup_scan = None;
        self.metadata_cleanup_result = None;
        self.metadata_cleanup_pending = Some(crate::metadata_cleanup::spawn_scan_with_idle_hold(
            crate::data_dir::get(),
            self.book_root_path(),
            Some(std::sync::Arc::new(self.idle_prepare.owner.hold())),
        ));
    }

    fn start_metadata_cleanup_delete(&mut self) {
        if !self.metadata_cleanup_can_start() {
            self.show_feedback_warning(
                "メタデータ書き込みの完了後にもう一度実行してください".into(),
            );
            return;
        }
        let Some(scan) = self.metadata_cleanup_scan.as_ref() else {
            return;
        };
        if scan.selected_total() == 0 {
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            return;
        }
        let scan = self.metadata_cleanup_scan.take().unwrap();
        let keys = scan.candidate_keys().collect::<HashSet<_>>();
        self.invalidate_xmp_rating_reads(|key| keys.contains(key));
        self.metadata_cleanup_result = None;
        self.metadata_cleanup_pending = Some(crate::metadata_cleanup::spawn_delete(
            crate::data_dir::get(),
            self.book_root_path(),
            scan,
        ));
    }

    pub(crate) fn show_metadata_cleanup_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_metadata_cleanup {
            return;
        }
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let mut open = true;
        let mut start_scan = false;
        let mut start_delete = false;
        let mut cancel = false;
        let mut close = false;
        egui::Window::new("メタデータを整理")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .default_pos(ctx.content_rect().min + egui::vec2(60.0, 40.0))
            .default_width(520.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.label("存在しないファイルに残った評価・補正・タグなどを整理します。");
                ui.label("ドライブ・NAS・マウント先につながっていない場所の行は削除しません。");
                ui.label("フォルダごと無くなった行は、一覧で確かめてから選んで整理できます。");
                ui.add_space(8.0);
                if let Some(pending) = self.metadata_cleanup_pending.as_ref() {
                    let (processed, total, _, deleting) = pending.progress.snapshot();
                    ui.heading(if deleting {
                        "整理中…"
                    } else {
                        "スキャン中…"
                    });
                    ui.label(format!("{processed} / {total} 行"));
                    let ratio = if total == 0 {
                        0.0
                    } else {
                        (processed as f32 / total as f32).clamp(0.0, 1.0)
                    };
                    ui.add(egui::ProgressBar::new(ratio).show_percentage());
                    if pending.cancel.load(Ordering::Relaxed) {
                        ui.label("キャンセル中…");
                    } else if ui.button("キャンセル").clicked() {
                        cancel = true;
                    }
                    return;
                }

                if let Some(report) = self.metadata_cleanup_result.as_ref() {
                    if report.canceled {
                        ui.heading("整理を中止しました");
                    } else {
                        ui.heading(format!("{} 行を整理しました", report.deleted_total()));
                    }
                    for row in &report.deleted_by_store {
                        ui.label(format!("{}: {}", row.store, row.rows));
                    }
                    if !report.protected_after_scan.is_empty() {
                        ui.label("確認後に状態が変わった行は保護して残しました。");
                    }
                    for error in &report.errors {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }
                    ui.add_space(8.0);
                    if ui.button("閉じる").clicked() {
                        close = true;
                    }
                    return;
                }

                if let Some(report) = self.metadata_cleanup_scan.as_mut() {
                    let total = report.selected_total();
                    if total == 0 {
                        ui.heading("整理対象はありません");
                    } else {
                        ui.heading(format!("整理対象: 合計 {total} 行"));
                        let mut counts = BTreeMap::<&str, usize>::new();
                        for row in report.orphan_by_store.iter().chain(
                            report
                                .missing_folder_by_store
                                .iter()
                                .filter(|_| report.include_missing_folders),
                        ) {
                            *counts.entry(&row.store).or_default() += row.rows;
                        }
                        for (store, rows) in counts {
                            ui.label(format!("{store}: {rows}"));
                        }
                    }
                    draw_missing_folders(ui, report);
                    if report.protected_total() > 0 {
                        ui.add_space(6.0);
                        ui.label(format!(
                            "オフライン保護で残す行: {}",
                            report.protected_total()
                        ));
                    }
                    if !report.excluded.is_empty() {
                        ui.collapsing("整理対象外のストアと理由", |ui| {
                            for entry in &report.excluded {
                                ui.label(format!(
                                    "{} ({} 行): {}",
                                    entry.store, entry.rows, entry.reason
                                ));
                            }
                        });
                    }
                    for error in &report.errors {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(report.selected_total() > 0, egui::Button::new("整理する"))
                            .clicked()
                        {
                            start_delete = true;
                        }
                        if ui.button("再スキャン").clicked() {
                            start_scan = true;
                        }
                        if ui.button("閉じる").clicked() {
                            close = true;
                        }
                    });
                } else if ui.button("スキャンする").clicked() {
                    start_scan = true;
                }
            });

        if cancel {
            if let Some(pending) = self.metadata_cleanup_pending.as_mut() {
                pending.cancel();
                pending.idle_hold.take();
            }
        }
        if start_scan {
            self.start_metadata_cleanup_scan();
        }
        if start_delete {
            self.start_metadata_cleanup_delete();
        }
        if close || !open || escape_pressed {
            if let Some(pending) = self.metadata_cleanup_pending.as_ref() {
                pending.cancel();
            }
            if let Some(pending) = self.metadata_cleanup_pending.as_mut() {
                pending.idle_hold.take();
            }
            self.metadata_cleanup_scan = None;
            self.show_metadata_cleanup = false;
        }
    }
}

fn draw_missing_folders(ui: &mut egui::Ui, report: &mut crate::metadata_cleanup::ScanReport) {
    ui.add_space(6.0);
    ui.label(format!(
        "フォルダごと無くなった行: {} 行（{} フォルダ）",
        report.missing_folder_total(),
        report.missing_folders.len()
    ));
    if !report.missing_folders.is_empty() {
        ui.collapsing("フォルダの一覧", |ui| {
            ui.scope(|ui| {
                ui.spacing_mut().scroll =
                    super::non_overlapping_dialog_scroll_style(ui.spacing().scroll);
                egui::ScrollArea::vertical()
                    .id_salt("metadata_cleanup_missing_folders")
                    .auto_shrink([false, true])
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for row in report.missing_folders.iter().take(200) {
                            ui.add(
                                egui::Label::new(format!(
                                    "{} ({} 行)",
                                    crate::path_key::normalize_input_path(&row.group).display(),
                                    row.rows
                                ))
                                .wrap(),
                            );
                        }
                        if report.missing_folders.len() > 200 {
                            ui.label(format!(
                                "ほか {} フォルダ",
                                report.missing_folders.len() - 200
                            ));
                        }
                    });
            });
        });
    }
    ui.checkbox(
        &mut report.include_missing_folders,
        "フォルダごと無くなった行も整理する",
    );
    ui.add(
        egui::Label::new("別のドライブを同じドライブ文字でつないでいるときは選ばないでください。")
            .wrap(),
    );
}

#[cfg(test)]
mod watched_tests {
    use super::*;

    #[test]
    fn idle_prepare_cleanup_scan_waits_and_cancel_returns_hold() {
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = app.start_blocked_idle_prepare_for_test();
        let pending = crate::metadata_cleanup::spawn_scan_with_idle_hold(
            app.tmp.path().to_path_buf(),
            app.tmp.path().join("fictional-books"),
            Some(std::sync::Arc::new(app.idle_prepare.owner.hold())),
        );
        app.idle_prepare.owner.wait_for_hold_waiter_for_test();
        assert!(pending.rx.try_recv().is_err());
        pending.cancel();
        app.idle_prepare.stop();
        release.send(()).unwrap();
        assert!(matches!(
            pending
                .rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap(),
            WorkerResult::ScanCanceled
        ));
        drop(pending);
        app.idle_prepare.owner.wait_for_hold_count_for_test(0);
        exit.recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
    }

    fn missing_folder_report() -> crate::metadata_cleanup::ScanReport {
        crate::metadata_cleanup::ScanReport {
            missing_folder_by_store: vec![crate::metadata_cleanup::StoreCount {
                store: "補正".into(),
                rows: 40,
            }],
            missing_folders: vec![
                crate::metadata_cleanup::MissingFolderCount {
                    group: std::path::PathBuf::from("F:/TEST/AAA"),
                    rows: 32,
                },
                crate::metadata_cleanup::MissingFolderCount {
                    group: std::path::PathBuf::from(
                        "D:/work/old/長いフォルダ名/一覧で確かめるフォルダ/さらに長い名前のフォルダ/画像",
                    ),
                    rows: 6,
                },
                crate::metadata_cleanup::MissingFolderCount {
                    group: std::path::PathBuf::from("D:/work/other"),
                    rows: 2,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn metadata_cleanup_missing_folder_checkbox_selects_rows_and_rescan_defaults_to_off() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut app = crate::app::setup_app_for_test();
        app.show_metadata_cleanup = true;
        app.metadata_cleanup_scan = Some(missing_folder_report());
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(900.0, 650.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(|ui, app| app.show_metadata_cleanup_dialog(ui.ctx()), app);
        harness.run();
        harness.get_by_label("フォルダごと無くなった行: 40 行（3 フォルダ）");
        assert!(
            harness
                .get_by_label("整理する")
                .accesskit_node()
                .is_disabled()
        );
        harness
            .get_by_label("フォルダごと無くなった行も整理する")
            .click();
        harness.run();
        harness.get_by_label("整理対象: 合計 40 行");
        assert!(
            !harness
                .get_by_label("整理する")
                .accesskit_node()
                .is_disabled()
        );
        harness.state_mut().metadata_cleanup_scan = Some(missing_folder_report());
        harness.run();
        assert!(
            harness
                .get_by_label("整理する")
                .accesskit_node()
                .is_disabled()
        );
    }

    #[test]
    fn metadata_cleanup_rejects_scan_and_delete_during_book_structure() {
        let mut app = crate::app::setup_app_for_test();
        let _held = app.hold_book_structure_for_test();
        app.metadata_cleanup_scan = Some(missing_folder_report());
        app.metadata_cleanup_scan
            .as_mut()
            .unwrap()
            .include_missing_folders = true;
        assert!(!app.metadata_cleanup_can_start());
        app.start_metadata_cleanup_scan();
        assert!(app.metadata_cleanup_pending.is_none());
        assert!(app.metadata_cleanup_scan.is_some());
        app.start_metadata_cleanup_delete();
        assert!(app.metadata_cleanup_pending.is_none());
    }

    #[test]
    fn metadata_cleanup_sidecar_disk_and_loaded_memory_stay_purged_after_another_edit() {
        use std::time::Duration;
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("files");
        std::fs::create_dir(&folder).unwrap();
        let gone = folder.join("gone.jpg");
        std::fs::write(folder.join("kept.jpg"), b"existing").unwrap();
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_adjust("gone.jpg", crate::adjustment::AdjustParams::default());
        sidecar.set_adjust("kept.jpg", crate::adjustment::AdjustParams::default());
        assert!(sidecar.flush_blocking());
        app.sidecars
            .insert(folder.clone(), crate::sidecar::SidecarFile::load(&folder));
        // A later edit must survive adopting the worker's cleanup result.
        app.sidecars
            .get_mut(&folder)
            .unwrap()
            .set_tags("kept.jpg", ["未保存の変更"]);
        let db = crate::rating_db::RatingDb::open_at(app.tmp.path().join("rating.db")).unwrap();
        db.set(&crate::adjustment_db::normalize_path(&gone), 3)
            .unwrap();
        let books = app.tmp.path().join("books");
        let pending =
            crate::metadata_cleanup::spawn_scan(app.tmp.path().to_path_buf(), books.clone());
        let WorkerResult::Scan(scan) = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap()
        else {
            panic!("scan expected")
        };
        assert!(scan.errors.is_empty(), "{:?}", scan.errors);
        let pending =
            crate::metadata_cleanup::spawn_delete(app.tmp.path().to_path_buf(), books, scan);
        let WorkerResult::Delete(report) =
            pending.rx.recv_timeout(Duration::from_secs(30)).unwrap()
        else {
            panic!("delete expected")
        };
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.deleted_orphan_paths.len(), 1);
        assert!(
            !crate::sidecar::SidecarFile::load(&folder)
                .items()
                .contains_key("gone.jpg")
        );
        app.apply_metadata_cleanup_result(&report);
        let sidecar = app.sidecars.get_mut(&folder).unwrap();
        assert!(!sidecar.items().contains_key("gone.jpg"));
        assert!(sidecar.is_dirty());
        assert_eq!(
            sidecar.items()["kept.jpg"].tags.as_deref(),
            Some(&["#未保存の変更".to_string()][..])
        );
        sidecar.set_tags("kept.jpg", ["編集後"]);
        assert!(sidecar.flush_blocking());
        let loaded = crate::sidecar::SidecarFile::load(&folder);
        assert!(!loaded.items().contains_key("gone.jpg"));
        assert_eq!(
            loaded.items()["kept.jpg"].tags.as_deref(),
            Some(&["#編集後".to_string()][..])
        );
        assert!(loaded.items()["kept.jpg"].adjust.is_some());
    }

    #[cfg(windows)]
    #[test]
    fn metadata_cleanup_loaded_sidecar_matches_normalized_key_case() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("MixedCase");
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_adjust("gone.jpg", crate::adjustment::AdjustParams::default());
        app.sidecars.insert(folder.clone(), sidecar);
        app.apply_metadata_cleanup_result(&crate::metadata_cleanup::DeleteReport {
            deleted_orphan_paths: vec![std::path::PathBuf::from(
                crate::adjustment_db::normalize_path(&folder.join("Gone.JPG")),
            )],
            ..Default::default()
        });
        assert!(!app.sidecars[&folder].items().contains_key("gone.jpg"));
    }

    #[cfg(test)]
    mod gpu_tests {
        use super::*;
        use egui_kittest::kittest::Queryable;

        #[test]
        fn metadata_cleanup_missing_folder_snapshots() {
            let mut snapshots = egui_kittest::SnapshotResults::default();
            for (name, theme) in [
                (
                    "metadata_cleanup_missing_folders_light",
                    crate::os_theme::ResolvedTheme::Light,
                ),
                (
                    "metadata_cleanup_missing_folders_dark",
                    crate::os_theme::ResolvedTheme::Dark,
                ),
            ] {
                let mut harness = crate::test_ui::builder()
                    .with_size(egui::vec2(520.0, 350.0))
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .build_ui_state(
                        move |ui, report| {
                            crate::os_theme::apply_resolved(ui.ctx(), theme);
                            draw_missing_folders(ui, report);
                        },
                        missing_folder_report(),
                    );
                harness.run();
                harness.get_by_label("フォルダの一覧").click();
                harness.run();
                #[cfg(windows)]
                harness.get_by_label(r"F:\TEST\AAA (32 行)");
                harness.snapshot(name);
                snapshots.extend(harness.take_snapshot_results());
            }
            snapshots.unwrap();
        }
    }

    #[test]
    fn video_watched_to_end_cleanup_removes_only_committed_keys_and_does_not_resurrect_on_save() {
        let mut app = crate::app::setup_app_for_test();
        let deleted = crate::adjustment_db::normalize_path(&app.tmp.path().join("gone.mp4"));
        let kept = crate::adjustment_db::normalize_path(&app.tmp.path().join("gone.mp4-copy.flac"));
        app.settings.video_watched_to_end =
            std::collections::HashSet::from([deleted.clone(), kept.clone()]);
        app.apply_metadata_cleanup_result(&crate::metadata_cleanup::DeleteReport {
            deleted_keys: vec![deleted.clone()],
            ..Default::default()
        });
        assert_eq!(
            app.settings.video_watched_to_end,
            std::collections::HashSet::from([kept.clone()])
        );
        app.settings.save();
        let loaded = crate::settings_db::SettingsDb::open(app.tmp.path())
            .unwrap()
            .load_into_settings()
            .unwrap();
        assert_eq!(
            loaded.video_watched_to_end,
            std::collections::HashSet::from([kept])
        );
    }
}
