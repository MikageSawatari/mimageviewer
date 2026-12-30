//! One modal request owns a read-only count and its exact creation targets.
use super::App;
use super::subfolder_expansion::{
    PROGRESS_INTERVAL, SubfolderExpansionEntryKind as Kind, SubfolderExpansionOptions,
    SubfolderExpansionScanFilter, classify_snapshot_directory,
};
use crate::ai::caption_job_worker::CaptionTarget;
use crate::app::book_cover::BookKind;
use crate::feedback::FeedbackKind;
use crate::ui_dialogs::caption_job::CaptionTargets;
use crate::ui_dialogs::steady_modal;
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FolderTargetPurpose {
    AutoTag,
    Caption,
}

#[derive(Clone, Debug, Default)]
struct FolderCountSummary {
    images: usize,
    books: usize,
    folders: usize,
    dirs: usize,
    unreadable: usize,
    current: Option<PathBuf>,
}

#[derive(Debug)]
enum FolderCountEvent {
    Progress(FolderCountSummary),
    Done(CaptionTargets, FolderCountSummary),
}

enum FolderTargetState {
    Counting {
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<FolderCountEvent>,
        progress: FolderCountSummary,
    },
    Confirm {
        targets: CaptionTargets,
        summary: FolderCountSummary,
    },
}

pub(crate) struct FolderTargetRequest {
    purpose: FolderTargetPurpose,
    image_folder_books: bool,
    state: FolderTargetState,
}

#[cfg(test)]
impl FolderTargetRequest {
    /// Synthetic modal states only: never starts traversal or an AI job.
    pub(crate) fn dialog_stability_fixture(ctx: &egui::Context, confirm: bool) -> Self {
        let summary = FolderCountSummary {
            images: 3,
            dirs: 2,
            ..Default::default()
        };
        let state = if confirm {
            FolderTargetState::Confirm {
                targets: vec![PathBuf::from("dialog-stability-image.png")].into(),
                summary,
            }
        } else {
            let (tx, rx) = mpsc::channel::<FolderCountEvent>();
            // Retain the idle sender for exactly this headless context's lifetime.
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::unique("dialog_stability_folder_count"), tx);
            });
            FolderTargetState::Counting {
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
                progress: summary,
            }
        };
        Self {
            purpose: FolderTargetPurpose::AutoTag,
            image_folder_books: false,
            state,
        }
    }
}

impl Drop for FolderTargetRequest {
    fn drop(&mut self) {
        if let FolderTargetState::Counting { cancel, .. } = &self.state {
            cancel.store(true, Ordering::Release);
        }
    }
}

fn has_folder(targets: &CaptionTargets) -> bool {
    targets.paths.iter().any(|target| {
        matches!(
            target,
            CaptionTarget::Book {
                kind: BookKind::Folder,
                ..
            }
        )
    })
}

/// The worker merges direct and recursive targets too: no large hash-table pass
/// or target-vector clone is left for the UI at completion.
fn count_targets(
    targets: CaptionTargets,
    options: SubfolderExpansionOptions,
    books_root: &Path,
    cancel: &AtomicBool,
    io_sem: Option<&crate::io_semaphore::GlobalIoSemaphore>,
    mut progress: impl FnMut(FolderCountSummary),
) -> (CaptionTargets, FolderCountSummary) {
    let started = Instant::now();
    let mut roots = Vec::new();
    let mut collected = CaptionTargets {
        unsupported: targets.unsupported,
        ..Default::default()
    };
    let mut seen = HashSet::new();
    let mut summary = FolderCountSummary::default();
    let counts = std::cell::Cell::new((0usize, 0usize, 0usize));
    let mut add = |target: CaptionTarget| {
        if seen.insert(crate::tags_db::item_key_for_path(target.path())) {
            let (mut images, mut books, mut folders) = counts.get();
            match &target {
                CaptionTarget::Image(_) => images += 1,
                CaptionTarget::Book {
                    kind: BookKind::Folder,
                    ..
                } => {
                    books += 1;
                    folders += 1;
                }
                CaptionTarget::Book { .. } => books += 1,
            }
            counts.set((images, books, folders));
            collected.paths.push(target);
        }
    };
    for target in targets.paths {
        match target {
            CaptionTarget::Book {
                path,
                kind: BookKind::Folder,
            } => roots.push(path),
            target => add(target),
        }
    }
    let last_progress = std::cell::Cell::new(Instant::now());
    // This modal foreground request must not wait for background-indexer idle.
    let diag = super::recursive_snapshot_scan::walk_snapshot_roots(
        &roots,
        crate::settings::SUBFOLDER_EXPANSION_MAX_DEPTH_DEFAULT,
        cancel,
        io_sem,
        |_, dir, entries, cancel| {
            let classified = classify_snapshot_directory(dir, entries, &options, 0, cancel);
            if crate::books::is_direct_book_folder(books_root, dir)
                || classified
                    .entries
                    .iter()
                    .any(|entry| entry.kind == Kind::Folder)
            {
                add(CaptionTarget::Book {
                    path: dir.to_owned(),
                    kind: BookKind::Folder,
                });
                return Vec::new();
            }
            for entry in classified.entries {
                let target = match entry.kind {
                    Kind::Image => CaptionTarget::Image(entry.path),
                    Kind::Zip => CaptionTarget::Book {
                        path: entry.path,
                        kind: BookKind::Zip,
                    },
                    Kind::Pdf => CaptionTarget::Book {
                        path: entry.path,
                        kind: BookKind::Pdf,
                    },
                    Kind::Folder | Kind::Video => continue,
                };
                add(target);
            }
            classified.subdirs
        },
        |diag, dir| {
            if dir.is_none() || last_progress.get().elapsed() >= PROGRESS_INTERVAL {
                let (images, books, folders) = counts.get();
                let mut p = FolderCountSummary {
                    images,
                    books,
                    folders,
                    ..Default::default()
                };
                p.dirs = diag.dirs_scanned;
                p.unreadable = diag.read_dir_errors;
                p.current = dir.map(Path::to_owned);
                progress(p);
                last_progress.set(Instant::now());
            }
        },
    );
    drop(add);
    for target in &collected.paths {
        match target {
            CaptionTarget::Image(_) => summary.images += 1,
            CaptionTarget::Book {
                kind: BookKind::Folder,
                ..
            } => {
                summary.books += 1;
                summary.folders += 1;
            }
            CaptionTarget::Book { .. } => summary.books += 1,
        }
    }
    summary.dirs = diag.dirs_scanned;
    summary.unreadable = diag.read_dir_errors;
    crate::perf::event(
        "auto_tag",
        "folder_count_done",
        None,
        0,
        &[
            (
                "ms",
                serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
            ),
            ("targets", serde_json::json!(collected.paths.len())),
        ],
    );
    (collected, summary)
}

impl App {
    pub(crate) fn request_folder_targets(
        &mut self,
        ctx: &egui::Context,
        background: bool,
        targets: CaptionTargets,
        purpose: FolderTargetPurpose,
    ) -> Result<(), CaptionTargets> {
        if background
            // This is the empty case of selection_target_indices(MainWindow),
            // without materializing/sorting the same large selection a second time.
            || (self.selected.is_none() && self.checked.is_empty())
            || !has_folder(&targets)
        {
            return Err(targets);
        }
        let mut options = SubfolderExpansionOptions::from(self.settings.as_ref());
        options.scan_filter = SubfolderExpansionScanFilter::default();
        let image_folder_books = self.settings.auto_fullscreen_image_folders_enabled();
        let books_root = self.settings.book_root.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let io_sem = self.content_identity_fallback_io_sem.clone();
        match std::thread::Builder::new()
            .name("ai-folder-count".into())
            .spawn(move || {
                let books_root = books_root.unwrap_or_else(crate::books::default_books_root);
                let (targets, summary) = count_targets(
                    targets,
                    options,
                    &books_root,
                    &worker_cancel,
                    Some(&io_sem),
                    |p| {
                        if tx.send(FolderCountEvent::Progress(p)).is_err() {
                            worker_cancel.store(true, Ordering::Release);
                        }
                        ctx.request_repaint();
                    },
                );
                if !worker_cancel.load(Ordering::Acquire) {
                    let _ = tx.send(FolderCountEvent::Done(targets, summary));
                    ctx.request_repaint();
                }
            }) {
            Ok(_) => {
                self.folder_target_request = Some(Box::new(FolderTargetRequest {
                    purpose,
                    image_folder_books,
                    state: FolderTargetState::Counting {
                        cancel,
                        rx,
                        progress: Default::default(),
                    },
                }))
            }
            Err(error) => self.folder_target_failed(error.to_string()),
        }
        Ok(())
    }

    fn folder_target_failed(&mut self, error: String) {
        self.cancel_folder_targets();
        crate::logger::log(format!("[AUTO_TAG] folder count: {error}"));
        self.show_feedback_result(
            "フォルダの中を数えられませんでした".into(),
            FeedbackKind::Error,
        );
    }

    pub(crate) fn cancel_folder_targets(&mut self) {
        self.folder_target_request = None;
    }

    pub(crate) fn poll_folder_targets(&mut self) {
        let Some(request) = self.folder_target_request.as_mut() else {
            return;
        };
        let FolderTargetState::Counting { rx, progress, .. } = &mut request.state else {
            return;
        };
        for _ in 0..64 {
            match rx.try_recv() {
                Ok(FolderCountEvent::Progress(p)) => *progress = p,
                Ok(FolderCountEvent::Done(targets, summary)) => {
                    request.state = FolderTargetState::Confirm { targets, summary };
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.folder_target_failed("count worker disconnected".into());
                    return;
                }
            }
        }
    }

    fn confirm_folder_targets(&mut self, ctx: &egui::Context) {
        let Some(mut request) = self.folder_target_request.take() else {
            return;
        };
        if let FolderTargetState::Confirm { targets, .. } = &mut request.state {
            let targets = std::mem::take(targets);
            match request.purpose {
                FolderTargetPurpose::AutoTag => self.request_auto_tags_for_targets(ctx, targets),
                FolderTargetPurpose::Caption => {
                    self.request_create_ai_captions_for_targets(ctx, targets)
                }
            }
        }
    }

    pub(crate) fn show_folder_target_dialog(&mut self, ctx: &egui::Context) {
        let escape = self.dialog_escape_pressed(ctx);
        let enter = self.dialog_enter_pressed(ctx);
        let Some(request) = self.folder_target_request.as_deref() else {
            return;
        };
        if escape {
            // The owner disappears on cancel. Keep later modeless windows in
            // this pass from receiving the same Escape after the modal is gone.
            Self::consume_dialog_key(ctx, egui::Key::Escape);
        }
        if enter {
            // Enter is intentionally rejected here, including on Start. It
            // must not turn into OK in preferences drawn later in this pass.
            Self::consume_dialog_key(ctx, egui::Key::Enter);
        }
        let appending = match request.purpose {
            FolderTargetPurpose::AutoTag => matches!(
                self.auto_tag.as_deref(),
                Some(crate::auto_tag_job::AutoTagActivity::Running(_))
            ),
            FolderTargetPurpose::Caption => self.caption_job.is_some(),
        };
        match draw_folder_targets(ctx, request, appending, escape, enter) {
            DialogAction::Cancel => self.cancel_folder_targets(),
            DialogAction::Start => self.confirm_folder_targets(ctx),
            DialogAction::None => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogAction {
    None,
    Cancel,
    Start,
}

fn target_count_label(images: usize, books: usize) -> String {
    match (images, books) {
        (0, 0) => String::new(),
        (images, 0) => format!("画像 {images} 枚"),
        (0, books) => format!("本 {books} 冊 (表紙だけ)"),
        (images, books) => format!("画像 {images} 枚、本 {books} 冊 (表紙だけ)"),
    }
}

fn draw_folder_confirmation(
    ui: &mut egui::Ui,
    summary: &FolderCountSummary,
    caption: bool,
    image_folder_books: bool,
    appending: bool,
) {
    if summary.images + summary.books == 0 {
        ui.label(if caption {
            "説明文を作る画像がありません"
        } else {
            "タグを付ける画像がありません"
        });
    } else {
        ui.label(format!(
            "{}{}",
            target_count_label(summary.images, summary.books),
            if caption {
                "に AI 説明文を作ります。"
            } else {
                "に AI でタグを付けます。"
            }
        ));
        if summary.folders != 0 {
            ui.label(format!("本と判定したフォルダ {} 個", summary.folders));
        }
        ui.label(if caption {
            "既に説明文がある画像は飛ばします。動画・音声は対象外です。"
        } else {
            "既にタグがある画像は飛ばします。動画・音声は対象外です。"
        });
        ui.label(format!("画像だけのフォルダは、設定『画像のみのフォルダは、PDF/ZIP のように本として扱う』が有効でオンなら本 (表紙だけ)、そうでなければ中の画像に付けます。今の設定: {}", if image_folder_books { "有効でオン" } else { "オフまたは無効" }));
        ui.label(format!(
            "作業は裏で進みます。進捗の窓は閉じても続き、ツールメニューの『{}』で開き直せます。",
            if caption {
                "AI 説明文の作成状況"
            } else {
                "AI のタグ付けの作成状況"
            }
        ));
        if caption {
            ui.label("1 件に数秒かかることがあり、件数が多いと数時間〜数日かかります。");
        }
        if appending {
            ui.label("作成中の作業の後ろに足します。");
        }
    }
    if summary.unreadable != 0 {
        ui.label(format!(
            "読めなかったフォルダ {} 個は数えていません。",
            summary.unreadable
        ));
    }
}

fn draw_folder_targets(
    ctx: &egui::Context,
    request: &FolderTargetRequest,
    appending: bool,
    escape: bool,
    enter: bool,
) -> DialogAction {
    let mut action = DialogAction::None;
    let caption = request.purpose == FolderTargetPurpose::Caption;
    let width = 500.0_f32.min((ctx.content_rect().width() - 48.0).max(180.0));
    steady_modal(ctx, egui::Id::unique("ai_folder_targets")).show(ctx, |ui| {
        ui.set_width(width);
        ui.heading(if caption {
            "AI 説明文を作る"
        } else {
            "AI でタグを付ける"
        });
        let height = (ctx.content_rect().height() - 118.0).max(40.0);
        egui::ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                // Measure the same confirmation renderer at the actual font and width.
                // Six digits reserve ordinary count growth without changing line count.
                let mut measure = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("confirmation_measure")
                        .max_rect(ui.available_rect_before_wrap())
                        .invisible()
                        .sizing_pass(),
                );
                draw_folder_confirmation(
                    &mut measure,
                    &FolderCountSummary {
                        images: 999999,
                        books: 999999,
                        folders: 999999,
                        unreadable: 999999,
                        ..Default::default()
                    },
                    caption,
                    request.image_folder_books,
                    appending,
                );
                let body_height = measure.min_size().y;
                ui.allocate_ui(egui::vec2(ui.available_width(), body_height), |ui| {
                    ui.set_min_height(body_height);
                    match &request.state {
                        FolderTargetState::Counting { progress, .. } => {
                            ui.label("フォルダの中を数えています");
                            ui.label(format!(
                                "画像 {} 枚、本 {} 冊 (表紙だけ)",
                                progress.images, progress.books
                            ));
                            ui.label(format!("走査したフォルダ {} 個", progress.dirs));
                            ui.add(
                                egui::Label::new(
                                    progress
                                        .current
                                        .as_deref()
                                        .unwrap_or(Path::new(""))
                                        .display()
                                        .to_string(),
                                )
                                .truncate(),
                            );
                        }
                        FolderTargetState::Confirm { summary, .. } => {
                            draw_folder_confirmation(
                                ui,
                                summary,
                                caption,
                                request.image_folder_books,
                                appending,
                            );
                        }
                    }
                });
            });
        ui.separator();
        ui.horizontal(|ui| match &request.state {
            FolderTargetState::Counting { .. } => {
                ui.add_enabled(
                    false,
                    egui::Button::new(if caption {
                        "説明文を作る"
                    } else {
                        "タグを付ける"
                    }),
                );
                if ui.button("キャンセル").clicked() {
                    action = DialogAction::Cancel;
                }
            }
            FolderTargetState::Confirm { targets, .. } if targets.paths.is_empty() => {
                ui.add_enabled(
                    false,
                    egui::Button::new(if caption {
                        "説明文を作る"
                    } else {
                        "タグを付ける"
                    }),
                );
                if ui.button("閉じる").clicked() {
                    action = DialogAction::Cancel;
                }
            }
            FolderTargetState::Confirm { .. } => {
                // Enter must never authorize a potentially multi-day operation,
                // including when traversal has focused the Start button.
                if ui
                    .button(if caption {
                        "説明文を作る"
                    } else {
                        "タグを付ける"
                    })
                    .clicked()
                    && !enter
                {
                    action = DialogAction::Start;
                }
                if ui.button("キャンセル").clicked() {
                    action = DialogAction::Cancel;
                }
            }
        });
    });
    if escape { DialogAction::Cancel } else { action }
}

pub(crate) fn remaining_time(
    elapsed: std::time::Duration,
    done: usize,
    total: usize,
) -> Option<String> {
    if done < 10 || done >= total {
        return None;
    }
    let seconds = elapsed.as_secs_f64() / done as f64 * (total - done) as f64;
    Some(if seconds >= 3600.0 {
        format!("残り約 {:.1} 時間", seconds / 3600.0)
    } else {
        format!("残り約 {} 分", (seconds / 60.0).ceil().max(1.0) as u64)
    })
}

#[cfg(test)]
mod tests;
