//! Rename flow for real filesystem items selected from the grid.

use std::path::PathBuf;
use std::sync::mpsc;

use eframe::egui;

use crate::app::App;
use crate::native_name_dialog::{NameInputRequest, NamePromptOutcome};

pub(crate) type RenameResult = crate::shell_file_ops::ShellRenameResult;
pub(crate) type RenameReceiver = mpsc::Receiver<RenameResult>;
#[cfg(test)]
thread_local! {
    pub(crate) static RENAME_SHELL_STARTER: std::cell::RefCell<Option<Box<dyn Fn(Option<isize>, PathBuf, String) -> RenameReceiver>>> = const { std::cell::RefCell::new(None) };
}

fn start_shell_rename(
    owner: Option<isize>,
    target: PathBuf,
    name: String,
    activity: crate::idle_prepare::owner::IdleActivity,
) -> RenameReceiver {
    #[cfg(test)]
    if let Some(rx) = RENAME_SHELL_STARTER.with(|starter| {
        starter
            .borrow()
            .as_ref()
            .map(|starter| starter(owner, target.clone(), name.clone()))
    }) {
        return rx;
    }
    crate::shell_file_ops::rename_item_async_with_activity(owner, target, name, activity)
}
pub(crate) enum RenamePhase {
    WaitingForMigration {
        owner: Option<isize>,
        target: PathBuf,
        name: String,
    },
    Parking(crate::app::rename_stale_destination::ParkingPending),
    Shell {
        rx: RenameReceiver,
        parents: Vec<PathBuf>,
    },
}

impl From<RenameReceiver> for RenamePhase {
    fn from(rx: RenameReceiver) -> Self {
        Self::Shell {
            rx,
            parents: Vec::new(),
        }
    }
}

pub(crate) struct RenamePending {
    pub(crate) source_path: PathBuf,
    pub(crate) destination_path: PathBuf,
    pub(crate) rx: RenamePhase,
    pub(crate) collection_scope: crate::collection_store::CollectionSourceMigrationScope,
}

const DIALOG_TITLE: &str = "名前の変更";

impl App {
    /// グリッドのキー操作から、単一の実ファイル / 実フォルダだけを名前変更へ渡す。
    pub(crate) fn request_grid_rename_dialog(&mut self) {
        if self.checked.len() > 1 {
            self.show_feedback_warning("名前の変更は 1 項目ずつ行ってください".to_owned());
            return;
        }
        let target_index = self.checked.iter().next().copied().or(self.selected);
        let Some((target, target_is_file)) = target_index
            .and_then(|index| self.items.get(index))
            .and_then(|item| {
                item.drag_source_path().map(|path| {
                    (
                        PathBuf::from(path),
                        !matches!(item, crate::grid_item::GridItem::Folder(_)),
                    )
                })
            })
        else {
            self.show_feedback_warning("この項目は名前を変更できません".to_owned());
            return;
        };
        self.request_rename_dialog(target, target_is_file);
    }

    pub(crate) fn request_rename_dialog(&mut self, target: PathBuf, target_is_file: bool) {
        if self.book_append_blocks_folder_rename(&target, target_is_file) {
            self.clear_rename_dialog_state();
            self.show_feedback_warning("製本処理中です".to_owned());
            return;
        }
        if let Some(reason) = crate::grid_item::structural_file_operation_path_refusal(&target) {
            self.show_feedback_warning(reason.message("名前の変更"));
            return;
        }
        if self.rename_pending.is_some() {
            self.show_feedback_warning("名前の変更が完了するまでお待ちください".to_owned());
            return;
        }
        let Some(_name) = target.file_name().and_then(|name| name.to_str()) else {
            self.show_feedback_warning("この項目は名前を変更できません".to_owned());
            return;
        };
        // The request producer already owns the typed GridItem. Capture that kind here instead of
        // probing the filesystem on the UI thread; a missing file is still Exact, never Tree.
        self.rename_target_is_file = target_is_file;
        self.rename_target = Some(target);
        self.show_rename_dialog = true;
    }

    pub(crate) fn show_rename_dialog_window(&mut self, ctx: &egui::Context) {
        if !self.show_rename_dialog {
            return;
        }
        let Some(target) = self.rename_target.clone() else {
            self.clear_rename_dialog_state();
            return;
        };
        let Some(old_name) = target
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            self.clear_rename_dialog_state();
            return;
        };

        let owner = self.main_hwnd;
        let target_is_file = self.rename_target_is_file;
        let caption = format!("対象: {}", target.display());
        let mut input = old_name.clone();
        // This flag is a queued request, not a flag that remains true while the
        // native dialog is open. DialogBoxIndirectParamW owns that modal span.
        self.show_rename_dialog = false;

        loop {
            let select_utf16 = target_is_file.then(|| (0, rename_stem_utf16_len(&input)));
            let request = NameInputRequest {
                owner,
                title: DIALOG_TITLE,
                caption: &caption,
                initial: &input,
                select_utf16,
            };
            let entered = match crate::native_name_dialog::prompt_name(&request) {
                NamePromptOutcome::Accepted(entered) => entered,
                NamePromptOutcome::Cancelled => {
                    self.clear_rename_dialog_state();
                    return;
                }
                NamePromptOutcome::Failed => {
                    self.clear_rename_dialog_state();
                    self.show_feedback_warning("名前の変更画面を開けませんでした".to_owned());
                    return;
                }
            };
            let name = match validate_rename_item_name(&entered) {
                Ok(name) => name,
                Err(message) => {
                    crate::native_name_dialog::show_warning(owner, DIALOG_TITLE, &message);
                    input = entered;
                    continue;
                }
            };
            if name == old_name {
                self.clear_rename_dialog_state();
                return;
            }
            if target_is_file && rename_extension_changed(&old_name, &name) {
                let message = extension_change_confirmation_message(&old_name, &name);
                if !crate::native_name_dialog::confirm_warning(owner, DIALOG_TITLE, &message) {
                    input = name;
                    continue;
                }
            }

            self.start_rename_item_after_confirmation(ctx, owner, target, name, target_is_file);
            return;
        }
    }

    /// The last boundary before the Shell worker can rename a real item.
    pub(crate) fn start_rename_item_after_confirmation(
        &mut self,
        ctx: &egui::Context,
        owner: Option<isize>,
        target: PathBuf,
        name: String,
        target_is_file: bool,
    ) {
        if self.book_append_blocks_folder_rename(&target, target_is_file) {
            self.clear_rename_dialog_state();
            self.show_feedback_warning("製本処理中です".to_owned());
            return;
        }
        if !self.admit_rename_migration_source_change(ctx) {
            self.clear_rename_dialog_state();
            return;
        }
        if !self.admit_book_append_followup_mutation() {
            self.clear_rename_dialog_state();
            return;
        }
        let collection_scope = if target_is_file {
            crate::collection_store::CollectionSourceMigrationScope::Exact
        } else {
            crate::collection_store::CollectionSourceMigrationScope::Tree
        };
        self.clear_rename_dialog_state();
        self.rename_pending = Some(RenamePending {
            source_path: target.clone(),
            destination_path: target.with_file_name(&name),
            rx: if !target_is_file
                && self.folder_rename_migration_overlaps(&target.with_file_name(&name))
            {
                self.show_feedback_toast("前の名前変更の反映を待っています".into());
                RenamePhase::WaitingForMigration {
                    owner,
                    target,
                    name,
                }
            } else {
                match self.start_stale_destination_parking_in_range(
                    ctx,
                    owner,
                    target,
                    name,
                    if target_is_file {
                        crate::rename_key_migration::StaleDestinationRange::File
                    } else {
                        crate::rename_key_migration::StaleDestinationRange::Folder
                    },
                ) {
                    Ok(pending) => RenamePhase::Parking(pending),
                    Err(message) => {
                        self.report_rename_worker_warning(&message);
                        return;
                    }
                }
            },
            collection_scope,
        });
        ctx.request_repaint();
    }

    pub(crate) fn poll_rename_pending(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.rename_pending.take() else {
            return;
        };
        let (rx, parents) = match pending.rx {
            RenamePhase::WaitingForMigration {
                owner,
                target,
                name,
            } => {
                let phase = if self.folder_rename_migration_overlaps(&pending.destination_path) {
                    RenamePhase::WaitingForMigration {
                        owner,
                        target,
                        name,
                    }
                } else {
                    match self.start_stale_destination_parking_in_range(
                        ctx,
                        owner,
                        target,
                        name,
                        crate::rename_key_migration::StaleDestinationRange::Folder,
                    ) {
                        Ok(parking) => RenamePhase::Parking(parking),
                        Err(message) => {
                            self.report_rename_worker_warning(&message);
                            return;
                        }
                    }
                };
                self.rename_pending = Some(RenamePending {
                    rx: phase,
                    ..pending
                });
                ctx.request_repaint();
                return;
            }
            RenamePhase::Parking(parking) => {
                match parking.rx.try_recv() {
                    Ok(result) => {
                        if result.report.migration.panicked {
                            self.report_rename_worker_warning(
                                "名前変更の準備 worker が終了しました",
                            );
                            return;
                        }
                        if !crate::rename_key_migration::same_metadata_key(
                            &parking.target,
                            &parking.destination,
                        ) {
                            self.adopt_stale_destination_parking(&parking.destination, result);
                        }
                        self.rename_pending = Some(RenamePending {
                            source_path: pending.source_path,
                            destination_path: pending.destination_path,
                            rx: RenamePhase::Shell {
                                rx: start_shell_rename(
                                    parking.owner,
                                    parking.target,
                                    parking.name,
                                    self.idle_file_activity(),
                                ),
                                parents: parking.parents,
                            },
                            collection_scope: pending.collection_scope,
                        });
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        self.rename_pending = Some(RenamePending {
                            source_path: pending.source_path,
                            destination_path: pending.destination_path,
                            rx: RenamePhase::Parking(parking),
                            collection_scope: pending.collection_scope,
                        });
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.report_rename_worker_warning("名前変更の準備 worker が終了しました");
                    }
                }
                ctx.request_repaint();
                return;
            }
            RenamePhase::Shell { rx, parents } => (rx, parents),
        };
        match rx.try_recv() {
            Ok(Ok(outcome)) => {
                self.clear_rename_dialog_state();
                if let Some(notice) = outcome.operation.notice(true) {
                    if outcome.operation.classification()
                        == crate::shell_file_ops::ShellOperationClassification::Interrupted
                    {
                        self.show_feedback_toast(notice);
                    } else {
                        self.report_rename_worker_warning(&notice);
                    }
                    return;
                }
                self.adopt_folder_order_rename(vec![crate::folder_order::FolderOrderRename::new(
                    &outcome.target,
                    &outcome.new_path,
                    if pending.collection_scope
                        == crate::collection_store::CollectionSourceMigrationScope::Tree
                    {
                        crate::folder_order::RenameScope::Tree
                    } else {
                        crate::folder_order::RenameScope::Exact
                    },
                )]);
                // Keep all post-rename cleanup unchanged: each path-keyed
                // subsystem must observe the same old -> new transition.
                self.release_viewer_surfaces_for_removed_paths(
                    ctx,
                    std::slice::from_ref(&outcome.target),
                    "rename_old_path",
                );
                self.migrate_video_resume_positions_for_renamed_path(
                    &outcome.target,
                    &outcome.new_path,
                );
                self.rewrite_page_edit_presence_for_rename(&outcome.target, &outcome.new_path);
                let cache_pairs = crate::rename_key_migration::converted_archive_cache_pairs(
                    &self.rename_migration_data_dir(),
                    &outcome.target,
                    &outcome.new_path,
                    pending.collection_scope
                        == crate::collection_store::CollectionSourceMigrationScope::Tree,
                    &outcome.converted_archive_rels,
                );
                let mut undo_moves = vec![crate::undo_stack::UndoPathMove {
                    from: outcome.target.clone(),
                    to: outcome.new_path.clone(),
                }];
                undo_moves.extend(cache_pairs.iter().map(|(from, to)| {
                    crate::undo_stack::UndoPathMove {
                        from: from.clone(),
                        to: to.clone(),
                    }
                }));
                self.apply_undo_path_moves(&undo_moves);
                self.rewrite_converted_archive_presence(&cache_pairs);
                self.remove_paths_from_smart_folder_snapshots(std::slice::from_ref(
                    &outcome.target,
                ));
                self.spawn_rename_key_migration_with_memory_adoption(
                    outcome.target.clone(),
                    outcome.new_path.clone(),
                    pending.collection_scope,
                    outcome.converted_archive_rels,
                    true,
                    outcome.origin_destination_was_absent,
                );
                let current_matches_parent = outcome.target.parent().is_some_and(|parent| {
                    self.current_folder
                        .as_ref()
                        .is_some_and(|current| crate::folder_tree::path_eq(current, parent))
                });
                if current_matches_parent {
                    self.select_after_load = outcome
                        .new_path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_owned)
                        .map(crate::app::AfterLoadSelection::Name);
                    self.pending_reload = true;
                }
                self.show_feedback_toast(rename_success_message(&outcome.new_path));
                if outcome.converted_archive_enumeration_incomplete {
                    self.show_feedback_warning("一部の設定を引き継げませんでした".to_owned());
                }
            }
            Ok(Err(message)) => {
                self.clear_rename_dialog_state();
                self.report_rename_worker_warning(&message);
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.rename_pending = Some(RenamePending {
                    source_path: pending.source_path,
                    destination_path: pending.destination_path,
                    rx: RenamePhase::Shell { rx, parents },
                    collection_scope: pending.collection_scope,
                });
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.clear_rename_dialog_state();
                self.report_rename_worker_warning("名前変更 worker が終了しました");
            }
        }
    }

    fn report_rename_worker_warning(&mut self, message: &str) {
        #[cfg(not(test))]
        crate::native_name_dialog::show_warning(self.main_hwnd, DIALOG_TITLE, message);
        #[cfg(test)]
        self.show_feedback_warning(message.to_owned());
    }

    fn clear_rename_dialog_state(&mut self) {
        self.show_rename_dialog = false;
        self.rename_target = None;
        self.rename_target_is_file = false;
    }
}

/// UTF-16 code units in the stem before the final extension.
/// Extensionless names and dotfiles select the whole name.
fn rename_success_message(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    format!("名前を変更: {name}")
}

fn rename_stem_utf16_len(name: &str) -> usize {
    let Some(extension) = final_extension(name) else {
        return name.encode_utf16().count();
    };
    name[..name.len() - extension.len() - 1]
        .encode_utf16()
        .count()
}

fn final_extension(name: &str) -> Option<&str> {
    std::path::Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
}

fn rename_extension_changed(old_name: &str, new_name: &str) -> bool {
    match (final_extension(old_name), final_extension(new_name)) {
        (Some(old), Some(new)) => !old.eq_ignore_ascii_case(new),
        (None, None) => false,
        _ => true,
    }
}

fn extension_change_confirmation_message(old_name: &str, new_name: &str) -> String {
    let display = |extension: Option<&str>| match extension {
        Some(extension) => format!("\".{extension}\""),
        None => "\"(なし)\"".to_owned(),
    };
    format!(
        "拡張子が {} から {} に変わります。ファイルが開けなくなる可能性があります。変更しますか?",
        display(final_extension(old_name)),
        display(final_extension(new_name))
    )
}

fn validate_rename_item_name(input: &str) -> Result<String, String> {
    let name = input.trim();
    if name.is_empty() {
        return Err("名前を入力してください".to_owned());
    }
    if name == "." || name == ".." {
        return Err("この名前は使えません".to_owned());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("末尾がピリオドまたは空白の名前は使えません".to_owned());
    }
    if name.chars().any(|character| {
        character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
    }) {
        return Err("名前に使えない文字が含まれています".to_owned());
    }
    if is_reserved_windows_device_name(name) {
        return Err("Windows の予約名は使えません".to_owned());
    }
    Ok(name.to_owned())
}

fn is_reserved_windows_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches_reserved_numbered_device(&stem, "COM")
        || matches_reserved_numbered_device(&stem, "LPT")
}

fn matches_reserved_numbered_device(stem: &str, prefix: &str) -> bool {
    let Some(rest) = stem.strip_prefix(prefix) else {
        return false;
    };
    rest.len() == 1 && matches!(rest.as_bytes()[0], b'1'..=b'9')
}

#[cfg(test)]
mod tests {
    use super::{rename_extension_changed, rename_stem_utf16_len, validate_rename_item_name};

    use super::{PathBuf, mpsc};

    fn origin1345_hold_append(
        app: &mut crate::app::App,
        origin: crate::books::BookAppendOrigin,
        target: PathBuf,
        copy_source_books: Vec<PathBuf>,
    ) -> mpsc::Sender<Result<crate::books::BookOpResult, String>> {
        let (tx, rx) = mpsc::channel();
        app.book_op_pending = Some(crate::books::BookOpPending {
            shelf_scope: None,
            rx,
            intent: crate::books::BookOpIntent::Append {
                origin,
                operation_id: 1,
                source_context: app.projected_viewer_context_id_for_test(),
                accepted_revision: app.book_append_undo_revision,
                target_folder: target,
                copy_source_books,
                skipped_containers: 0,
                observations: Default::default(),
            },
        });
        tx
    }

    #[test]
    fn origin1345_append_rejects_book_folder_rename_before_prompt_and_shell() {
        use crate::books::BookAppendOrigin;
        for origin in [BookAppendOrigin::User, BookAppendOrigin::Export] {
            for kind in ["destination", "shelf", "ancestor", "copy-source", "case"] {
                for confirmed in [false, true] {
                    let mut app = crate::app::setup_app_for_test();
                    let parent = app.tmp.path().join("library");
                    let shelf = parent.join("books");
                    let destination = shelf.join("A");
                    let copy_source = shelf.join("source");
                    let target = match kind {
                        "destination" => destination.clone(),
                        "shelf" => shelf,
                        "ancestor" => parent,
                        "copy-source" => copy_source.clone(),
                        _ => PathBuf::from(destination.to_string_lossy().to_uppercase()),
                    };
                    let _worker =
                        origin1345_hold_append(&mut app, origin, destination, vec![copy_source]);
                    let revision = app.book_append_undo_revision;
                    app.show_rename_dialog = true;
                    app.rename_target = Some(target.clone());
                    app.rename_target_is_file = true;
                    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
                    let observed = calls.clone();
                    super::RENAME_SHELL_STARTER.with(|hook| {
                        *hook.borrow_mut() = Some(Box::new(move |_, _, _| {
                            observed.set(observed.get() + 1);
                            mpsc::channel().1
                        }));
                    });
                    if confirmed {
                        app.start_rename_item_after_confirmation(
                            &eframe::egui::Context::default(),
                            None,
                            target,
                            "renamed".into(),
                            false,
                        );
                    } else {
                        app.request_rename_dialog(target, false);
                    }
                    super::RENAME_SHELL_STARTER.with(|hook| *hook.borrow_mut() = None);
                    assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "製本処理中です");
                    assert!(!app.show_rename_dialog);
                    assert!(app.rename_target.is_none());
                    assert!(!app.rename_target_is_file);
                    assert!(app.rename_pending.is_none());
                    assert_eq!(calls.get(), 0);
                    assert_eq!(app.book_append_undo_revision, revision);
                }
            }
        }
    }

    #[test]
    fn origin1345_rename_prompt_keeps_unrelated_books_pages_and_list_available() {
        struct ResetShell;
        impl Drop for ResetShell {
            fn drop(&mut self) {
                super::RENAME_SHELL_STARTER.with(|hook| *hook.borrow_mut() = None);
            }
        }
        for operation in ["append", "list", "completed"] {
            for kind in ["other", "page", "outside", "prefix", "destination"] {
                for confirmed in [false, true] {
                    let mut app = crate::app::setup_app_for_test();
                    let shelf = app.tmp.path().join("books");
                    let destination = shelf.join("A");
                    let (target, file) = match kind {
                        "other" => (shelf.join("B"), false),
                        "page" => (destination.join("0001.jpg"), true),
                        "outside" => (app.tmp.path().join("outside"), false),
                        "prefix" => (shelf.join("AB"), false),
                        _ => (destination.clone(), false),
                    };
                    let _worker = origin1345_hold_append(
                        &mut app,
                        crate::books::BookAppendOrigin::User,
                        destination,
                        Vec::new(),
                    );
                    if operation == "list" {
                        app.book_op_pending.as_mut().unwrap().intent =
                            crate::books::BookOpIntent::List { navigation: None };
                    } else if operation == "completed" {
                        app.book_op_pending = None;
                    } else if kind == "destination" {
                        continue;
                    }
                    app.request_rename_dialog(target.clone(), file);
                    assert!(app.show_rename_dialog, "{operation}/{kind}");
                    assert_eq!(app.rename_target, Some(target.clone()));
                    assert_eq!(app.rename_target_is_file, file);
                    assert!(app.fs_feedback_toast.is_none());
                    if confirmed {
                        app.rename_migration_journal_admission =
                            crate::app::RenameMigrationJournalAdmission::Durable;
                        let started = std::rc::Rc::new(std::cell::Cell::new(false));
                        let observed = started.clone();
                        super::RENAME_SHELL_STARTER.with(|hook| {
                            *hook.borrow_mut() = Some(Box::new(move |_, _, _| {
                                observed.set(true);
                                mpsc::channel().1
                            }));
                        });
                        let _reset = ResetShell;
                        let ctx = eframe::egui::Context::default();
                        app.start_rename_item_after_confirmation(
                            &ctx,
                            None,
                            target.clone(),
                            "renamed".into(),
                            file,
                        );
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(15);
                        while !started.get() {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "{operation}/{kind}: Shell not started"
                            );
                            app.poll_rename_pending(&ctx);
                            std::thread::yield_now();
                        }
                        let pending = app.rename_pending.as_ref().unwrap();
                        assert!(matches!(&pending.rx, super::RenamePhase::Shell { .. }));
                        assert_eq!(pending.source_path, target);
                        assert_eq!(pending.destination_path, target.with_file_name("renamed"));
                    }
                }
            }
        }
    }

    #[test]
    fn origin1345_rename_paths_survive_parking_and_shell_pending_polls() {
        let mut app = crate::app::setup_app_for_test();
        let source = app.tmp.path().join("old");
        let destination = app.tmp.path().join("new");
        let (_parking_tx, parking_rx) = mpsc::channel();
        app.rename_pending = Some(super::RenamePending {
            source_path: source.clone(),
            destination_path: destination.clone(),
            collection_scope: crate::collection_store::CollectionSourceMigrationScope::Tree,
            rx: super::RenamePhase::Parking(crate::app::rename_stale_destination::ParkingPending {
                rx: parking_rx,
                owner: None,
                target: source.clone(),
                destination: destination.clone(),
                name: "new".into(),
                parents: Vec::new(),
            }),
        });
        let ctx = eframe::egui::Context::default();
        app.poll_rename_pending(&ctx);
        let pending = app.rename_pending.as_ref().unwrap();
        assert_eq!(pending.source_path, source);
        assert_eq!(pending.destination_path, destination);
        let (_shell_tx, shell_rx) = mpsc::channel();
        app.rename_pending.as_mut().unwrap().rx = super::RenamePhase::Shell {
            rx: shell_rx,
            parents: Vec::new(),
        };
        app.poll_rename_pending(&ctx);
        let pending = app.rename_pending.as_ref().unwrap();
        assert_eq!(pending.source_path, source);
        assert_eq!(pending.destination_path, destination);
    }

    #[test]
    fn notification_rename_success_uses_complete_filename_without_parent_path() {
        let path =
            std::path::PathBuf::from(r"C:\長い親フォルダ\さらに長い場所\日本語の新しい画像名.jpg");
        assert_eq!(
            super::rename_success_message(&path),
            "名前を変更: 日本語の新しい画像名.jpg"
        );
        let name = format!("{}.png", "長い名前".repeat(35));
        assert_eq!(
            super::rename_success_message(&std::path::PathBuf::from(r"C:\folder").join(&name)),
            format!("名前を変更: {name}")
        );
    }

    #[test]
    fn rename_stem_utf16_len_handles_extensions_dotfiles_and_unicode() {
        assert_eq!(
            rename_stem_utf16_len("a.tar.gz"),
            "a.tar".encode_utf16().count()
        );
        assert_eq!(
            rename_stem_utf16_len("README"),
            "README".encode_utf16().count()
        );
        assert_eq!(
            rename_stem_utf16_len(".gitignore"),
            ".gitignore".encode_utf16().count()
        );
        assert_eq!(
            rename_stem_utf16_len("日本語画像.jpg"),
            "日本語画像".encode_utf16().count()
        );
        assert_eq!(rename_stem_utf16_len("🎬movie.mp4"), 7);
    }

    #[test]
    fn rename_extension_changed_compares_final_extension_case_insensitively() {
        assert!(!rename_extension_changed("photo.JPG", "renamed.jpg"));
        assert!(!rename_extension_changed("README", "RENAMED"));
        assert!(!rename_extension_changed(".gitignore", ".ignore"));
        assert!(rename_extension_changed("a.tar.gz", "a.tar.zip"));
        assert!(rename_extension_changed("movie.mp4", "movie"));
        assert!(rename_extension_changed("README", "README.txt"));
    }

    #[test]
    fn validate_rename_item_name_accepts_normal_names() {
        assert_eq!(
            validate_rename_item_name("  新しいフォルダー  ").unwrap(),
            "新しいフォルダー"
        );
        assert_eq!(
            validate_rename_item_name("image 01.jpg").unwrap(),
            "image 01.jpg"
        );
    }

    #[test]
    fn validate_rename_item_name_rejects_invalid_names() {
        assert!(validate_rename_item_name(r"a\b").is_err());
        assert!(validate_rename_item_name("a/b").is_err());
        assert!(validate_rename_item_name("CON").is_err());
        assert!(validate_rename_item_name("lpt9.txt").is_err());
        assert!(validate_rename_item_name("name.").is_err());
    }
}
