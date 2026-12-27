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

fn start_shell_rename(owner: Option<isize>, target: PathBuf, name: String) -> RenameReceiver {
    #[cfg(test)]
    if let Some(rx) = RENAME_SHELL_STARTER.with(|starter| {
        starter
            .borrow()
            .as_ref()
            .map(|starter| starter(owner, target.clone(), name.clone()))
    }) {
        return rx;
    }
    crate::shell_file_ops::rename_item_async(owner, target, name)
}
pub(crate) enum RenamePhase {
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
            rx: if target_is_file {
                match self.start_stale_destination_parking(ctx, owner, target, name) {
                    Ok(pending) => RenamePhase::Parking(pending),
                    Err(message) => {
                        self.report_rename_worker_warning(&message);
                        return;
                    }
                }
            } else {
                start_shell_rename(owner, target, name).into()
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
            RenamePhase::Parking(parking) => {
                match parking.rx.try_recv() {
                    Ok(result) => {
                        if result.report.migration.panicked {
                            self.report_rename_worker_warning(
                                "名前変更の準備 worker が終了しました",
                            );
                            return;
                        }
                        self.adopt_stale_destination_parking(&parking.destination, result);
                        self.rename_pending = Some(RenamePending {
                            rx: RenamePhase::Shell {
                                rx: start_shell_rename(parking.owner, parking.target, parking.name),
                                parents: parking.parents,
                            },
                            collection_scope: pending.collection_scope,
                        });
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        self.rename_pending = Some(RenamePending {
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
