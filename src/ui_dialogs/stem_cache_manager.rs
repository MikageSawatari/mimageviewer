//! Management of separated audio. Source existence checks never run on StemStore.
use crate::app::App;
use crate::stem::StemMode;
use crate::stem::store::{StemCacheRow, StemCacheTotal, StemStore};
use eframe::egui;
use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

#[derive(Default)]
enum Usage {
    #[default]
    Idle,
    Loading(Receiver<Option<StemCacheTotal>>),
    Ready(StemCacheTotal),
    Failed,
}

#[derive(Clone, Copy, Default)]
pub(crate) enum UsageView {
    #[default]
    Loading,
    Ready(StemCacheTotal),
    Failed,
}

enum SourceCheck {
    Checking(Receiver<Option<(String, bool)>>),
    Done,
    Failed,
}

struct Rows {
    entries: Vec<StemCacheRow>,
    total: StemCacheTotal,
    selected: HashSet<String>,
    missing: HashSet<String>,
    check: SourceCheck,
}

impl Rows {
    fn new(entries: Vec<StemCacheRow>, ctx: &egui::Context) -> Self {
        let bytes = entries.iter().map(|row| row.bytes).sum();
        let songs = entries
            .iter()
            .map(|row| &row.key.path_key)
            .collect::<HashSet<_>>()
            .len();
        let sources: Vec<_> = entries
            .iter()
            .map(|row| (row.id.clone(), row.source.clone()))
            .collect();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        let check = if sources.is_empty() {
            SourceCheck::Done
        } else {
            match std::thread::Builder::new()
                .name("stem-cache-source-check".into())
                .spawn(move || {
                    for (id, path) in sources {
                        let missing =
                            source_is_missing(&path, |path| path.metadata().map(|m| m.is_file()));
                        if tx.send(Some((id, missing))).is_err() {
                            return;
                        }
                        repaint.request_repaint();
                    }
                    let _ = tx.send(None);
                    repaint.request_repaint();
                }) {
                Ok(_) => SourceCheck::Checking(rx),
                Err(_) => {
                    log::warn!("[stem-cache] cannot start source check");
                    SourceCheck::Failed
                }
            }
        };
        Self {
            entries,
            total: StemCacheTotal { bytes, songs },
            selected: HashSet::new(),
            missing: HashSet::new(),
            check,
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let SourceCheck::Checking(rx) = &self.check else {
            return;
        };
        for _ in 0..256 {
            match rx.try_recv() {
                Ok(Some((id, missing))) => {
                    if missing {
                        self.missing.insert(id);
                    }
                }
                Err(TryRecvError::Empty) => return,
                Ok(None) => {
                    self.check = SourceCheck::Done;
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    log::warn!("[stem-cache] source check stopped");
                    self.check = SourceCheck::Failed;
                    return;
                }
            }
        }
        ctx.request_repaint();
    }

    fn missing_ids(&self) -> Vec<String> {
        if matches!(self.check, SourceCheck::Done) {
            self.missing.iter().cloned().collect()
        } else {
            Vec::new()
        }
    }
}

enum Deletion {
    Missing(Vec<String>),
    All,
}

#[derive(Default)]
enum Manager {
    #[default]
    Closed,
    Loading(Receiver<Option<Vec<StemCacheRow>>>),
    List(Rows),
    Confirm(Rows, Deletion),
    Deleting(Receiver<Option<usize>>),
    Failed,
}

#[derive(Default)]
pub(crate) struct StemCacheUi {
    usage: Usage,
    manager: Manager,
    #[cfg(test)]
    fixed_usage: Option<StemCacheTotal>,
}

impl StemCacheUi {
    #[cfg(test)]
    pub(crate) fn dialog_stability_prepare_usage(&mut self) {
        self.fixed_usage = Some(StemCacheTotal::default());
    }
    pub(crate) fn is_open(&self) -> bool {
        !matches!(self.manager, Manager::Closed)
    }

    fn open(&mut self, store: &mut StemStore) {
        if !self.is_open() {
            self.manager = Manager::Loading(store.list());
        }
    }

    #[cfg(test)]
    pub(crate) fn dialog_stability_prepare(&mut self, confirm: bool) {
        let rows = Rows {
            entries: Vec::new(),
            total: StemCacheTotal::default(),
            selected: HashSet::new(),
            missing: HashSet::new(),
            check: SourceCheck::Done,
        };
        self.manager = if confirm {
            Manager::Confirm(rows, Deletion::All)
        } else {
            Manager::List(rows)
        };
    }

    fn apply_action(&mut self, store: &mut StemStore, action: Action) {
        self.manager = match (std::mem::take(&mut self.manager), action) {
            (_, Action::Close) => {
                self.usage = Usage::Idle;
                Manager::Closed
            }
            (Manager::List(rows), Action::Selected) => {
                Manager::Deleting(store.delete(rows.selected.into_iter().collect()))
            }
            (Manager::List(rows), Action::Missing) => {
                let ids = rows.missing_ids();
                if ids.is_empty() {
                    Manager::List(rows)
                } else {
                    Manager::Confirm(rows, Deletion::Missing(ids))
                }
            }
            (Manager::List(rows), Action::All) => Manager::Confirm(rows, Deletion::All),
            (Manager::Confirm(_, Deletion::Missing(ids)), Action::Confirm) => {
                Manager::Deleting(store.delete(ids))
            }
            (Manager::Confirm(_, Deletion::All), Action::Confirm) => {
                Manager::Deleting(store.delete_all())
            }
            (Manager::Confirm(rows, _), Action::Cancel) => Manager::List(rows),
            (state, _) => state,
        };
    }

    fn poll(&mut self, store: &mut StemStore, ctx: &egui::Context) {
        if let Usage::Loading(rx) = &self.usage {
            match rx.try_recv() {
                Ok(Some(total)) => self.usage = Usage::Ready(total),
                Ok(None) | Err(TryRecvError::Disconnected) => self.usage = Usage::Failed,
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        match &mut self.manager {
            Manager::Loading(rx) => match rx.try_recv() {
                Ok(Some(entries)) => self.manager = Manager::List(Rows::new(entries, ctx)),
                Ok(None) | Err(TryRecvError::Disconnected) => self.manager = Manager::Failed,
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            },
            Manager::Deleting(rx) => match rx.try_recv() {
                Ok(Some(_)) => {
                    self.usage = Usage::Idle;
                    self.manager = Manager::Loading(store.list());
                    ctx.request_repaint();
                }
                Ok(None) | Err(TryRecvError::Disconnected) => {
                    self.usage = Usage::Idle;
                    self.manager = Manager::Failed;
                }
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            },
            Manager::List(rows) | Manager::Confirm(rows, _) => rows.poll(ctx),
            _ => {}
        }
    }
}

impl App {
    pub(crate) fn open_stem_cache_manager(&mut self) {
        self.stem_cache_ui.open(&mut self.stem_store);
    }

    pub(crate) fn refresh_stem_cache_preferences(&mut self) {
        let Some(state) = self.pref_state.as_mut() else {
            return;
        };
        if state.selected != super::preferences::PreferencesPage::Cache {
            self.stem_cache_ui.usage = Usage::Idle;
            return;
        }
        #[cfg(test)]
        if let Some(total) = self.stem_cache_ui.fixed_usage {
            state.stem_usage = UsageView::Ready(total);
            return;
        }
        if matches!(self.stem_cache_ui.usage, Usage::Idle) {
            self.stem_cache_ui.usage = Usage::Loading(self.stem_store.total());
        }
        state.stem_usage = match self.stem_cache_ui.usage {
            Usage::Ready(total) => UsageView::Ready(total),
            Usage::Failed => UsageView::Failed,
            _ => UsageView::Loading,
        };
    }

    pub(crate) fn process_stem_cache_preferences_requests(&mut self) {
        if self
            .pref_state
            .as_mut()
            .is_some_and(|state| std::mem::take(&mut state.stem_cache_manager_requested))
        {
            self.open_stem_cache_manager();
        }
    }

    pub(crate) fn poll_stem_cache_ui(&mut self, ctx: &egui::Context) {
        if !self.show_preferences {
            self.stem_cache_ui.usage = Usage::Idle;
        }
        self.stem_cache_ui.poll(&mut self.stem_store, ctx);
    }

    pub(crate) fn show_stem_cache_manager_dialog(&mut self, ctx: &egui::Context) {
        if !self.stem_cache_ui.is_open() {
            return;
        }
        let escape = self.dialog_escape_pressed(ctx);
        if escape {
            App::consume_dialog_key(ctx, egui::Key::Escape);
        }
        let limit = self
            .pref_state
            .as_ref()
            .map_or(self.settings.stem_cache_max_bytes, |state| {
                state.settings.stem_cache_max_bytes
            });
        let action = draw_manager(ctx, &mut self.stem_cache_ui.manager, limit, escape);
        self.stem_cache_ui
            .apply_action(&mut self.stem_store, action);
        if self.stem_cache_ui.is_open() {
            // In particular, receive replies even in an otherwise idle Preferences frame.
            if matches!(
                self.stem_cache_ui.manager,
                Manager::Loading(_) | Manager::Deleting(_)
            ) {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }
}

fn format_mb(bytes: u64) -> String {
    format!("{} MB", crate::ui_helpers::format_count(bytes / 1_000_000))
}

fn usage_text(total: StemCacheTotal) -> String {
    format!(
        "{} ({} 曲)",
        format_mb(total.bytes),
        crate::ui_helpers::format_count(total.songs as u64)
    )
}

pub(super) fn draw_preferences(ui: &mut egui::Ui, limit: &mut u64, usage: UsageView) -> bool {
    ui.strong("分けた音");
    ui.label("分けた音を残しておき、次に同じ曲を開いた時は、待たずに再生します。");
    let mut enabled = *limit != 0;
    if ui.checkbox(&mut enabled, "容量上限を有効にする").changed() {
        *limit = if enabled {
            crate::settings::DEFAULT_STEM_CACHE_MAX_BYTES
        } else {
            0
        };
    }
    if enabled {
        let mut mb = limit.div_ceil(1_000_000).max(1);
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("上限:");
            if ui
                .add(
                    egui::DragValue::new(&mut mb)
                        .range(
                            (crate::settings_transfer::stage1::ARCHIVE_CACHE_MIN_BYTES / 1_000_000)
                                ..=(crate::settings_transfer::stage1::ARCHIVE_CACHE_MAX_BYTES
                                    / 1_000_000),
                        )
                        .speed(100.0)
                        .suffix(" MB"),
                )
                .labelled_by(label.id)
                .changed()
            {
                *limit = mb * 1_000_000;
            }
            ui.label(
                egui::RichText::new(format!(
                    "(4 パートで約 {} 曲、歌だけで約 {} 曲。4 分の曲の目安)",
                    crate::ui_helpers::format_count(*limit / 19_200_000),
                    crate::ui_helpers::format_count(*limit / 9_600_000)
                ))
                .small()
                .weak(),
            );
        });
    } else {
        ui.label("現在の上限: 無制限");
    }
    ui.label(match usage {
        UsageView::Loading => "現在の使用量: 確認中...".into(),
        UsageView::Ready(total) => format!("現在の使用量: {}", usage_text(total)),
        UsageView::Failed => "現在の使用量: キャッシュを確認できません".into(),
    });
    ui.label(
        egui::RichText::new(
            "上限を超えたら、最後に使った日が古い曲から消します。元のファイルは変わりません。",
        )
        .small()
        .weak(),
    );
    ui.button("管理…").clicked()
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Action {
    #[default]
    None,
    Close,
    Selected,
    Missing,
    All,
    Confirm,
    Cancel,
}

fn draw_manager(ctx: &egui::Context, state: &mut Manager, limit: u64, escape: bool) -> Action {
    let mut open = true;
    let mut action = Action::None;
    let safe = ctx.content_rect().shrink(16.0);
    let confirming = matches!(state, Manager::Confirm(_, _));

    egui::Window::new("分けた音のキャッシュ管理")
        .id(egui::Id::new("stem_cache_manager"))
        .order(egui::Order::Foreground)
        .open(&mut open)
        .close_button_enabled(!confirming)
        .movable(!confirming)
        .resizable(!confirming)
        .collapsible(false)
        .default_pos(safe.min + egui::vec2(20.0, 20.0))
        .default_size(egui::vec2(740.0, 460.0).min(safe.size()))
        .max_size(safe.size())
        .constrain_to(safe)
        .show(ctx, |ui| {
            if confirming {
                super::modal_backdrop::disable_without_fade(ui);
            }
            {
                match state {
                    Manager::List(rows) | Manager::Confirm(rows, _) => {
                        action = draw_rows(ui, rows, limit)
                    }
                    Manager::Loading(_) => {
                        ui.label("読み込み中...");
                    }
                    Manager::Deleting(_) => {
                        ui.label("削除中...");
                    }
                    Manager::Failed => {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            "キャッシュの操作に失敗しました",
                        );
                    }
                    Manager::Closed => {}
                }
                if !matches!(state, Manager::List(_) | Manager::Confirm(_, _))
                    && ui.button("閉じる").clicked()
                {
                    action = Action::Close;
                }
            }
        });
    if let Manager::Confirm(_, deletion) = state {
        super::steady_modal::steady_modal(ctx, egui::Id::new("stem_cache_delete_confirm")).show(ctx, |ui| {
                ui.heading("キャッシュを削除");
                match deletion {
                    Deletion::Missing(ids) => {
                        ui.label(format!("元のファイルが無い {} 件を削除しますか？", ids.len()));
                        ui.label("外したドライブや接続されていないネットワーク上のファイルの分は残ります。");
                    }
                    Deletion::All => { ui.label("分けた音のキャッシュをすべて削除しますか？"); }
                }
                ui.label("元のファイルと鳴っている音は変わりません。");
                ui.horizontal(|ui| {
                    if ui.button("削除する").clicked() { action = Action::Confirm; }
                    if ui.button("キャンセル").clicked() { action = Action::Cancel; }
                });
            });
        if escape {
            action = Action::Cancel;
        }
    } else if !open || escape {
        action = Action::Close;
    }
    action
}

/// Only a source that is known to be gone counts: its drive or share answers and
/// the file is not there. A removed drive also reports "not found", so ask for
/// the root as well. Everything that could not be checked keeps its parts.
fn source_is_missing(path: &Path, is_file: impl Fn(&Path) -> std::io::Result<bool>) -> bool {
    match is_file(path) {
        Ok(is_file) => !is_file,
        // ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND. ErrorKind::NotFound also
        // covers a network path that does not answer.
        Err(error) if matches!(error.raw_os_error(), Some(2 | 3)) => path
            .ancestors()
            .last()
            .is_some_and(|root| root.has_root() && is_file(root).is_ok()),
        Err(_) => false,
    }
}

/// One left-aligned cell; the header and the rows share the widths.
fn cell(ui: &mut egui::Ui, width: f32, text: impl Into<egui::WidgetText>) -> egui::Response {
    let size = egui::vec2(width, 24.0);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_size(size);
            ui.add(egui::Label::new(text).truncate())
        },
    )
    .inner
}

fn draw_rows(ui: &mut egui::Ui, rows: &mut Rows, limit: u64) -> Action {
    ui.label(format!(
        "使用量: {} / 上限 {}",
        usage_text(rows.total),
        if limit == 0 {
            "無制限".into()
        } else {
            format_mb(limit)
        }
    ));
    match rows.check {
        SourceCheck::Checking(_) => {
            ui.label("元のファイルを確認中...");
        }
        SourceCheck::Failed => {
            ui.label("元のファイルを確認できません");
        }
        SourceCheck::Done => {}
    }
    let footer = super::measured_footer::MeasuredFooter::new(ui, |ui| draw_rows_footer(ui, rows));
    ui.style_mut().spacing.scroll =
        super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
    let scroll = ui.spacing().scroll;
    let scroll_width = scroll.bar_width + scroll.bar_inner_margin + scroll.bar_outer_margin;
    let name_width =
        (ui.available_width() - 294.0 - 4.0 * ui.spacing().item_spacing.x - scroll_width).max(40.0);
    let widths = [22.0, name_width, 72.0, 90.0, 110.0];
    ui.horizontal(|ui| {
        for (label, width) in ["", "元のファイル", "種類", "大きさ", "最後に使った日"]
            .into_iter()
            .zip(widths)
        {
            cell(ui, width, egui::RichText::new(label).strong());
        }
    });
    let height = footer.body_height_at_least(ui, 20.0);
    egui::ScrollArea::vertical()
        .max_height(height)
        .auto_shrink([false, false])
        .show_rows(ui, 24.0, rows.entries.len(), |ui, range| {
            for index in range {
                let row = &rows.entries[index];
                ui.push_id(&row.id, |ui| {
                    ui.horizontal(|ui| {
                        let mut selected = rows.selected.contains(&row.id);
                        let check =
                            ui.add_sized([widths[0], 24.0], egui::Checkbox::new(&mut selected, ""));
                        if check.changed() {
                            if selected {
                                rows.selected.insert(row.id.clone());
                            } else {
                                rows.selected.remove(&row.id);
                            }
                        }
                        let name = row.source.file_name().unwrap_or_default().to_string_lossy();
                        let text = if rows.missing.contains(&row.id) {
                            format!("(見つかりません) {name}")
                        } else {
                            name.into_owned()
                        };
                        let name = cell(ui, widths[1], text)
                            .on_hover_text(row.source.display().to_string());
                        check.labelled_by(name.id);
                        cell(
                            ui,
                            widths[2],
                            match row.key.mode {
                                StemMode::Vocals => "歌だけ",
                                StemMode::Four => "4 パート",
                            },
                        );
                        cell(ui, widths[3], format!("{:.1} MB", row.bytes as f64 / 1e6));
                        let timestamp =
                            crate::app::format_details_timestamp(row.last_used_at / 1000, false);
                        cell(
                            ui,
                            widths[4],
                            timestamp.split(' ').next().unwrap_or_default(),
                        );
                    });
                });
            }
        });
    super::measured_footer::MeasuredFooter::record_body_end(ui);
    footer.show(ui, |ui| draw_rows_footer(ui, rows))
}

fn draw_rows_footer(ui: &mut egui::Ui, rows: &Rows) -> Action {
    let mut action = Action::None;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !rows.selected.is_empty(),
                egui::Button::new("選んだものを削除"),
            )
            .clicked()
        {
            action = Action::Selected;
        }
        if ui
            .add_enabled(
                matches!(rows.check, SourceCheck::Done) && !rows.missing.is_empty(),
                egui::Button::new("元のファイルが無いものを削除"),
            )
            .clicked()
        {
            action = Action::Missing;
        }
        if ui
            .add_enabled(!rows.entries.is_empty(), egui::Button::new("すべて削除"))
            .clicked()
        {
            action = Action::All;
        }
        if ui.button("閉じる").clicked() {
            action = Action::Close;
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os_theme::ResolvedTheme;
    use crate::stem::store::{SaveOutcome, StemKey};
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::path::PathBuf;

    fn receive<T>(rx: Receiver<T>) -> T {
        rx.recv_timeout(Duration::from_secs(30)).unwrap()
    }

    fn store_row(store: &mut StemStore, path: &Path, mode: StemMode) -> String {
        let key = receive(store.capture_key(path.to_owned(), 0, mode, "fixture".into())).unwrap();
        let id = key.id();
        assert_eq!(
            receive(store.save(
                key,
                path.to_owned(),
                crate::stem::test_support::data(mode, 1001, 0.0),
                None
            )),
            SaveOutcome::Saved
        );
        id
    }

    fn wait_for_check(rows: &mut Rows, ctx: &egui::Context) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while matches!(rows.check, SourceCheck::Checking(_)) {
            rows.poll(ctx);
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(matches!(rows.check, SourceCheck::Done));
    }

    #[test]
    fn stem_1406_manager_deletes_selected_and_only_prechecked_missing_ids() {
        let temp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut store = StemStore::new(temp.path().to_owned(), || {});
        let original = temp.path().join("track.flac");
        let missing = temp.path().join("absent.flac");
        std::fs::write(&original, b"source").unwrap();
        std::fs::write(&missing, b"second").unwrap();
        let first = store_row(&mut store, &original, StemMode::Vocals);
        let keep = store_row(&mut store, &original, StemMode::Four);
        let absent = store_row(&mut store, &missing, StemMode::Vocals);
        std::fs::remove_file(&missing).unwrap();
        let mut rows = Rows::new(receive(store.list()).unwrap(), &ctx);
        rows.selected.insert(first.clone());
        let mut manager = StemCacheUi {
            manager: Manager::List(rows),
            ..Default::default()
        };
        manager.apply_action(&mut store, Action::Selected);
        let Manager::Deleting(rx) = std::mem::take(&mut manager.manager) else {
            panic!("delete expected")
        };
        assert_eq!(receive(rx), Some(1));
        let mut rows = Rows::new(receive(store.list()).unwrap(), &ctx);
        wait_for_check(&mut rows, &ctx);
        assert_eq!(rows.missing_ids(), vec![absent.clone()]);
        manager.manager = Manager::List(rows);
        manager.apply_action(&mut store, Action::Missing);
        // Change availability after the scan. Confirm must pass the frozen ids.
        std::fs::write(&missing, b"back").unwrap();
        std::fs::remove_file(&original).unwrap();
        manager.apply_action(&mut store, Action::Confirm);
        let Manager::Deleting(rx) = std::mem::take(&mut manager.manager) else {
            panic!("delete expected")
        };
        assert_eq!(receive(rx), Some(1));
        let remaining = receive(store.list()).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, keep);
        assert_eq!(std::fs::read(&missing).unwrap(), b"back");
    }

    #[test]
    fn stem_1406_manager_keeps_the_parts_of_a_source_it_cannot_check() {
        use std::io::Error;
        const NOT_FOUND: i32 = 2;
        const PATH_NOT_FOUND: i32 = 3;
        for (file, source, root) in [
            ("D:/music/a.flac", "D:/music/a.flac", "D:/"),
            (
                r"\\nas\music\a.flac",
                r"\\nas\music\a.flac",
                r"\\nas\music\",
            ),
        ] {
            let path = Path::new(file);
            let check = |source_error: Option<i32>, root_error: Option<i32>| {
                source_is_missing(path, |asked| {
                    let error = if asked == Path::new(source) {
                        source_error
                    } else {
                        assert_eq!(asked, Path::new(root));
                        root_error
                    };
                    match error {
                        Some(code) => Err(Error::from_raw_os_error(code)),
                        None => Ok(asked == Path::new(source)),
                    }
                })
            };
            assert!(!check(None, None));
            assert!(check(Some(NOT_FOUND), None));
            assert!(check(Some(PATH_NOT_FOUND), None));
            // The drive or the share is away: 3 for the drive root, 53 and 67
            // for the network, 21 for a drive that is not ready.
            for root_error in [PATH_NOT_FOUND, 21, 53, 67] {
                assert!(!check(Some(PATH_NOT_FOUND), Some(root_error)));
            }
            // Access denied, not ready, no network path, sharing, timeout.
            for error in [5, 21, 32, 53, 59, 64, 67, 121, 1326] {
                assert!(!check(Some(error), None), "{error}");
            }
        }
        // A folder at the place of the file: the file itself is gone.
        assert!(source_is_missing(Path::new("D:/music/a.flac"), |_| Ok(
            false
        )));
    }

    #[test]
    fn stem_1406_manager_reopen_drops_old_list_and_source_check_replies() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = StemStore::new(temp.path().to_owned(), || {});
        let (tx, rx) = mpsc::channel();
        let mut manager = StemCacheUi {
            manager: Manager::Loading(rx),
            ..Default::default()
        };
        manager.apply_action(&mut store, Action::Close);
        assert!(tx.send(Some(vec![])).is_err());

        let (tx, rx) = mpsc::channel();
        manager.manager = Manager::List(Rows {
            entries: Vec::new(),
            total: StemCacheTotal::default(),
            selected: HashSet::new(),
            missing: HashSet::new(),
            check: SourceCheck::Checking(rx),
        });
        manager.apply_action(&mut store, Action::Missing);
        assert!(matches!(manager.manager, Manager::List(_)));
        manager.apply_action(&mut store, Action::Close);
        manager.open(&mut store);
        assert!(tx.send(Some(("old".into(), false))).is_err());
        let Manager::Loading(rx) = std::mem::take(&mut manager.manager) else {
            panic!("reload expected")
        };
        assert!(receive(rx).unwrap().is_empty());
        assert!(!temp.path().join("stem_cache.db").exists());
    }

    #[test]
    fn stem_1406_settings_menu_opens_same_manager() {
        use crate::keymap::{MenuCommandId, TopMenuId};
        let app = crate::app::setup_app_for_test();
        let commands: Vec<_> = crate::keymap::menu_commands_for_parent(TopMenuId::Settings)
            .map(|spec| spec.id)
            .collect();
        assert!(commands.windows(2).any(|pair| pair
            == [
                MenuCommandId::SettingsArchiveCache,
                MenuCommandId::SettingsStemCache
            ]));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1600.0, 700.0))
            .build_ui_state(
                |ui, app| {
                    app.note_main_chrome_pointer_block_transition(ui.ctx());
                    app.render_menubar(ui);
                    app.show_stem_cache_manager_dialog(ui.ctx());
                },
                app,
            );
        harness.run_steps(3);
        harness
            .get_all_by_label(TopMenuId::Settings.label())
            .next()
            .unwrap()
            .click();
        harness.run_steps(3);
        harness.get_by_label("分けた音のキャッシュ管理").click();
        harness.run_steps(3);
        assert!(harness.state().stem_cache_ui.is_open());
        assert!(harness.state().common_modal_dialog_open());
        assert!(harness.get_by_label("閉じる").rect().bottom() <= 700.0);
    }

    fn sample_row(
        id: &str,
        name: &str,
        mode: StemMode,
        bytes: u64,
        last_used_at: i64,
    ) -> StemCacheRow {
        StemCacheRow {
            id: id.into(),
            source: PathBuf::from("C:/disposable/songs").join(name),
            bytes,
            created_at: last_used_at,
            last_used_at,
            key: StemKey {
                path_key: name.into(),
                mtime: 0,
                source_size: 0,
                stream_index: 0,
                mode,
                model_version: "fixture".into(),
                format_version: 1,
            },
        }
    }

    #[test]
    fn stem_1406_cache_preferences_snapshot() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (theme, suffix) in [
            (ResolvedTheme::Dark, "dark"),
            (ResolvedTheme::Light, "light"),
        ] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    |ui, limit| {
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        ui.heading("キャッシュ");
                        draw_preferences(
                            ui,
                            limit,
                            UsageView::Ready(StemCacheTotal {
                                bytes: 1_284_000_000,
                                songs: 71,
                            }),
                        );
                    },
                    crate::settings::DEFAULT_STEM_CACHE_MAX_BYTES,
                );
            harness.run_steps(3);
            assert!(harness.get_by_label("管理…").rect().bottom() <= 614.0);
            harness.snapshot(format!("stem_1406_cache_preferences_{suffix}"));
            snapshots.extend(harness.take_snapshot_results());
        }
        snapshots.unwrap();
    }

    #[test]
    fn stem_1406_manager_snapshot() {
        let mut snapshots = egui_kittest::SnapshotResults::default();
        for (theme, suffix) in [
            (ResolvedTheme::Dark, "dark"),
            (ResolvedTheme::Light, "light"),
        ] {
            let state = Manager::List(Rows {
                entries: vec![
                    sample_row(
                        "a",
                        "live-2024.mp4",
                        StemMode::Four,
                        21_400_000,
                        1_798_600_000_000,
                    ),
                    sample_row(
                        "b",
                        "track 07.flac",
                        StemMode::Four,
                        19_800_000,
                        1_798_500_000_000,
                    ),
                    sample_row(
                        "c",
                        "track 07.flac",
                        StemMode::Vocals,
                        10_100_000,
                        1_798_000_000_000,
                    ),
                    sample_row(
                        "d",
                        "demo.m4a",
                        StemMode::Vocals,
                        8_700_000,
                        1_794_000_000_000,
                    ),
                ],
                total: StemCacheTotal {
                    bytes: 60_000_000,
                    songs: 3,
                },
                selected: HashSet::new(),
                missing: HashSet::from(["d".into()]),
                check: SourceCheck::Done,
            });
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui_state(
                    |ui, state| {
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        draw_manager(
                            ui.ctx(),
                            state,
                            crate::settings::DEFAULT_STEM_CACHE_MAX_BYTES,
                            false,
                        );
                    },
                    state,
                );
            harness.run_steps(3);
            for label in [
                "選んだものを削除",
                "元のファイルが無いものを削除",
                "すべて削除",
                "閉じる",
            ] {
                assert!(harness.get_by_label(label).rect().bottom() <= 614.0);
            }
            harness.snapshot(format!("stem_1406_cache_manager_{suffix}"));
            snapshots.extend(harness.take_snapshot_results());
        }
        snapshots.unwrap();
    }
}
