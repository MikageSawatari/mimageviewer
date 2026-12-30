use super::{widgets::*, *};
use crate::idle_prepare::{
    db::Counts,
    decision::{AppReason, Kind, KindState, PreparationProblem, Remaining, WaitReason},
    inventory::ListState,
    owner::Status,
    review::Progress,
    thumbnails::SettingsSnapshot,
    ui_query,
};
use crate::settings::{IDLE_PREPARE_MIN_FREE_GB, IDLE_PREPARE_QUIET_MINUTES, IdlePrepareRange};
use std::{collections::BTreeMap, path::Path, sync::mpsc};
use uuid::Uuid;

/// The count and the estimate share a row with a control when the width allows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct IdleRows {
    pub switch: egui::Rect,
    pub count: egui::Rect,
    pub tag_switch: egui::Rect,
    pub tag_count: egui::Rect,
    pub caption_switch: egui::Rect,
    pub caption_count: egui::Rect,
    pub range: egui::Rect,
    pub estimate: egui::Rect,
}

pub(super) struct IdleView {
    pub status: Status,
    pub progress: BTreeMap<Kind, Progress>,
    pub lists: BTreeMap<Uuid, ListState>,
    pub kinds: Vec<KindState>,
    pub model_index_present: Option<bool>,
    pub caption_model_index_present: Option<bool>,
}

const MODEL_MISSING: &str = "AI タグのモデルがありません";
const MODEL_HELP: &str =
    "AI タグのモデルがありません。「空き時間の用意」タブから環境設定を開いて取得できます";
const CAPTION_MODEL_HELP: &str =
    "AI 説明文のモデルがありません。「空き時間の用意」タブから環境設定を開いて取得できます";

impl IdleView {
    pub(super) fn read(
        app: &App,
        model_index_present: Option<bool>,
        caption_model_index_present: Option<bool>,
    ) -> Self {
        let lists: BTreeMap<_, _> = app
            .settings
            .favorites
            .iter()
            .map(|f| (f.id, app.idle_list_state(&f.path)))
            .collect();
        let (status, kinds) = app.idle_prepare.owner.status_and_kinds();
        let progress = Kind::PRIORITY
            .iter()
            .map(|&kind| {
                let mut progress = app.idle_prepare.progress_for(kind).unwrap_or_default();
                progress
                    .counts
                    .retain(|id, _| lists.get(id) != Some(&ListState::Building));
                (kind, progress)
            })
            .collect();
        Self {
            status,
            progress,
            lists,
            kinds,
            model_index_present,
            caption_model_index_present,
        }
    }

    pub(super) fn model_missing(&self) -> bool {
        self.kind_model_missing(Kind::AutoTag)
    }

    pub(super) fn kind_model_missing(&self, kind: Kind) -> bool {
        let present = match kind {
            Kind::Thumbnail => return false,
            Kind::AutoTag => self.model_index_present,
            Kind::Caption => self.caption_model_index_present,
        };
        present == Some(false)
            || self.kinds.iter().any(|k| {
                k.kind == kind
                    && k.remaining == Remaining::Unavailable(PreparationProblem::ModelMissing)
            })
    }

    pub(super) fn gpu_ineligible(&self, kind: Kind) -> bool {
        self.kinds.iter().any(|k| {
            k.kind == kind
                && k.remaining == Remaining::Unavailable(PreparationProblem::GpuIneligible)
        })
    }

    fn list(&self, id: Uuid) -> ListState {
        self.lists.get(&id).copied().unwrap_or_default()
    }

    fn counts(&self, kind: Kind, ids: &[Uuid]) -> Option<(u64, u64)> {
        ids.iter().try_fold((0, 0), |(done, total), id| {
            let Counts {
                completed, target, ..
            } = self.progress.get(&kind)?.counts.get(id)?;
            Some((done + *completed as u64, total + *target as u64))
        })
    }

    pub(super) fn presentation(&self, kind: Kind, id: Uuid, enabled: bool) -> IndexPresentation {
        let mark = if !enabled {
            Mark::Off
        } else if self.kind_model_missing(kind)
            || self.gpu_ineligible(kind)
            || self
                .kinds
                .iter()
                .any(|k| k.kind == kind && matches!(k.remaining, Remaining::Failed(_)))
        {
            Mark::Failed
        } else if self
            .progress
            .get(&kind)
            .and_then(|p| p.counts.get(&id))
            .is_some_and(|c| c.completed == c.target)
        {
            Mark::On
        } else if matches!(self.status, Status::Running(active) | Status::Stopping(active) if active == kind)
            || self.list(id) == ListState::Building
        {
            Mark::Working
        } else {
            Mark::On
        };
        IndexPresentation {
            mark,
            text: if enabled {
                self.row_counts(kind, &[id])
            } else {
                String::new()
            },
        }
    }

    fn row_counts(&self, kind: Kind, enabled: &[Uuid]) -> String {
        if !enabled.is_empty() && self.kind_model_missing(kind) {
            return "モデルがありません".into();
        }
        if !enabled.is_empty() && self.gpu_ineligible(kind) {
            return "使える GPU がありません".into();
        }
        self.favorite_counts(kind, enabled)
    }

    fn favorite_counts(&self, kind: Kind, enabled: &[Uuid]) -> String {
        if enabled.is_empty() {
            return String::new();
        }
        if let Some((done, total)) = self.counts(kind, enabled) {
            if (kind == Kind::Caption && self.kind_model_missing(kind))
                || self
                    .progress
                    .get(&kind)
                    .is_some_and(|p| p.unknown_completed)
            {
                format!("対象 {} 枚", format_count(total))
            } else {
                format!("{} / {} 枚", format_count(done), format_count(total))
            }
        } else if enabled
            .iter()
            .any(|id| self.list(*id) == ListState::Building)
        {
            "ファイルの一覧を作っています".into()
        } else {
            "空き時間に数えます".into()
        }
    }
}

pub(super) fn status_text(status: &Status) -> String {
    match status {
        Status::NotStarted => "まだ開始していません".into(),
        Status::Ready => "準備しています".into(),
        Status::Running(Kind::Thumbnail) => "サムネイルを用意しています".into(),
        Status::Stopping(Kind::Thumbnail | Kind::AutoTag) => {
            "現在の画像が終わるまで待っています".into()
        }
        Status::Stopping(Kind::Caption) => "AI 説明文の作成を止めています".into(),
        Status::Running(Kind::Caption) => "AI 説明文を作成しています".into(),
        Status::Running(Kind::AutoTag) => "AI タグを付けています".into(),
        Status::Stopped => "終了しました".into(),
        Status::Waiting {
            reason,
            until: _until,
        } => match reason {
            WaitReason::Disabled => "空き時間の用意はオフです".into(),
            WaitReason::NoTarget => "用意するお気に入りがありません".into(),
            WaitReason::Held => "ほかの作業が終わるまで待っています".into(),
            WaitReason::App(reason) => match reason {
                AppReason::Playback => "動画・音声の再生が終わるまで待っています",
                AppReason::Slideshow => "スライドショーが終わるまで待っています",
                AppReason::FileOperation => "ファイルの操作が終わるまで待っています",
                AppReason::VisibleLoading => "表示中の画像の読み込みが終わるまで待っています",
                AppReason::Transcription => "文字起こしが終わるまで待っています",
                AppReason::LocalAi => "AI の処理が終わるまで待っています",
            }
            .into(),
            WaitReason::InTray => "常駐中のため待っています".into(),
            WaitReason::NotIdle => "操作がなくなるまで待っています".into(),
            WaitReason::Battery => "電源につながるまで待っています".into(),
            WaitReason::LowSpace(drive) => {
                format!("空き容量が不足しています ({})", drive.display())
            }
            WaitReason::MissingDrive(drive)
            | WaitReason::SourceDriveMissing {
                kind: Kind::Thumbnail | Kind::AutoTag | Kind::Caption,
                drive,
            } => format!("ドライブが見つかるまで待っています ({})", drive.display()),
            WaitReason::GpuMeasuring => "GPU の状態を確認しています".into(),
            WaitReason::GpuBusy => "ほかのアプリの GPU 使用が終わるまで待っています".into(),
            WaitReason::GpuMemory => "GPU メモリが空くまで待っています".into(),
            WaitReason::Unavailable {
                reason: PreparationProblem::GpuIneligible,
                ..
            } => "AI 説明文に使える GPU がありません".into(),
            WaitReason::Unavailable {
                kind: Kind::Caption,
                reason: PreparationProblem::ModelMissing,
            } => "AI 説明文のモデルがありません".into(),
            WaitReason::Unavailable {
                kind: Kind::Thumbnail | Kind::AutoTag,
                reason: PreparationProblem::ModelMissing,
            } => "AI タグのモデルがありません".into(),
            WaitReason::GpuUnavailable => "GPU の状態を確認できません".into(),
            WaitReason::NoRemaining => "用意する画像はありません".into(),
            WaitReason::Failed {
                kind: Kind::Thumbnail | Kind::AutoTag | Kind::Caption,
                failure: _failure,
            } => "続けられないので止めました。次に起動したときにやり直します".into(),
        },
    }
}

pub(super) fn draw_global(
    ui: &mut egui::Ui,
    app: &mut App,
    data: &IdleView,
    changes: &mut Vec<FavoriteChangeRequest>,
) -> Option<Kind> {
    let mut dirty = false;
    let mut open_preferences = None;
    heading(ui, "空き時間の用意");
    let _scroll = egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("idle_prepare_global")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let settings: &mut crate::settings::Settings = &mut app.settings;
            dirty |= global_switch(ui, "空き時間に用意する", &mut settings.idle_prepare_enabled);
            note(
                ui,
                "オフにすると、お気に入りごとの設定を残したまま、すべて止まります。",
            );
            let row = fixed_row(ui, 26.0);
            let status = if data.status == Status::Stopped && data.kinds.iter().any(|kind| matches!(kind.remaining, Remaining::Failed(_))) {
                "続けられないので止めました。次に起動したときにやり直します".into()
            } else { status_text(&data.status) };
            text(ui, row, &status).on_hover_text(status);
            heading(ui, "いつ用意するか");
            dirty |= global_choices(
                ui,
                "操作がなくなってから",
                &mut settings.idle_prepare_quiet_minutes,
                IDLE_PREPARE_QUIET_MINUTES,
                "分",
            );
            dirty |= global_switch(
                ui,
                "常駐中も用意する",
                &mut settings.idle_prepare_while_minimized,
            );
            dirty |= global_switch(
                ui,
                "バッテリーでも用意する",
                &mut settings.idle_prepare_on_battery,
            );
            let row = fixed_row(ui, 24.0);
            if let Some(value) = draw_switch_with_extra(
                ui, row, "GPU の空きを待つ", settings.idle_prepare_wait_for_gpu as usize, 1,
                "ほかのアプリの GPU 使用率が高い間と、GPU で動画を再生している間は、AI タグや AI 説明文を作りません",
                global_extra(row),
            ) {
                settings.idle_prepare_wait_for_gpu = value;
                dirty = true;
            }
            dirty |= global_choices(
                ui,
                "空き容量の下限",
                &mut settings.idle_prepare_min_free_gb,
                IDLE_PREPARE_MIN_FREE_GB,
                "GB",
            );
            note(
                ui,
                &format!(
                    "ドライブの空きが {} GB を下回ったら、空き時間の用意をすべて止めます。",
                    settings.idle_prepare_min_free_gb
                ),
            );
            heading(ui, "進み具合");
            note(
                ui,
                "更新日時の新しい画像から順に用意します。どのお気に入りで用意するかは「お気に入りごとの設定」で決めます。",
            );
            for &kind in Kind::PRIORITY {
                let ids: Vec<_> = settings.favorites.iter().filter(|f| favorite_enabled(f, kind)).map(|f| f.id).collect();
                if draw_global_progress(ui, data, kind, &ids) { open_preferences = Some(kind); }
            }
            let skipped = data.progress.get(&Kind::Thumbnail).map_or(0, |p| p.skipped);
            let row = fixed_row(ui, 27.0);
            text(
                ui,
                slot(row, 0.0, 230.0),
                format!(
                    "作れなかった画像: {} 枚",
                    format_count(skipped as u64)
                ),
            );
            if button_at(
                ui,
                slot(row, 234.0, 110.0),
                "idle_retry",
                skipped != 0,
                "もう一度試す",
            )
            .clicked()
            {
                app.idle_prepare.retry_skipped();
                app.show_feedback_toast("もう一度試す操作を受け付けました".into());
            }
        });
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("idle_global_scroll"),
            (_scroll.content_size.y, _scroll.inner_rect.height()),
        )
    });
    if dirty {
        changes.push(FavoriteChangeRequest {
            targets: vec![],
            change: FavoriteChange::IdleSettingsChanged,
        });
    }
    open_preferences
}

fn favorite_enabled(favorite: &crate::settings::FavoriteEntry, kind: Kind) -> bool {
    match kind {
        Kind::Thumbnail => favorite.auto_index_thumbs,
        Kind::AutoTag => favorite.idle_prepare_auto_tags,
        Kind::Caption => favorite.idle_prepare_captions,
    }
}

fn draw_global_progress(ui: &mut egui::Ui, data: &IdleView, kind: Kind, ids: &[Uuid]) -> bool {
    let title = match kind {
        Kind::Thumbnail => "サムネイル",
        Kind::Caption => "AI 説明文",
        Kind::AutoTag => "AI タグ",
    };
    let missing = !ids.is_empty() && data.kind_model_missing(kind);
    let ineligible = !ids.is_empty() && data.gpu_ineligible(kind);
    let counts = if ids.is_empty() {
        "対象なし".into()
    } else {
        data.favorite_counts(kind, ids)
    };
    let row = fixed_row(ui, 24.0);
    let compact = row.width() < 650.0;
    let left = if compact { row } else { slot(row, 0.0, 300.0) };
    let label = format!("{title}: {counts}");
    text(ui, left, &label).on_hover_text(label);
    let detail = if compact {
        fixed_row(ui, 24.0)
    } else {
        slot(row, 304.0, row.width() - 304.0)
    };
    if missing {
        let button_width = 130.0;
        // Keep the button next to the reason it answers.
        let button_x = (detail.width() - button_width).clamp(0.0, 170.0);
        text(
            ui,
            slot(detail, 0.0, button_x - 4.0),
            egui::RichText::new(if kind == Kind::Caption {
                "モデルがありません"
            } else {
                MODEL_MISSING
            })
            .size(DETAIL_TEXT),
        )
        .on_hover_text(if kind == Kind::Caption {
            CAPTION_MODEL_HELP
        } else {
            MODEL_HELP
        });
        return button_at(
            ui,
            slot(detail, button_x, button_width),
            if kind == Kind::Caption {
                "idle_caption_preferences"
            } else {
                "idle_tagger_preferences"
            },
            true,
            "環境設定を開く",
        )
        .clicked();
    }
    if ineligible {
        text(
            ui,
            detail,
            egui::RichText::new("使える GPU がありません").size(DETAIL_TEXT),
        );
        return false;
    }
    let mut parts = Vec::new();
    if !ids.is_empty()
        && !data
            .progress
            .get(&kind)
            .is_some_and(|p| p.unknown_completed)
        && let Some((done, total)) = data.counts(kind, ids)
    {
        let remaining = total.saturating_sub(done);
        if let Some(ms) = data.progress.get(&kind).and_then(|p| p.mean_ms) {
            let minutes = (remaining as f64 * ms / 60000.0).ceil() as u64;
            parts.push(format!("残り 約 {}", minutes_text(minutes)));
        }
        if kind == Kind::Thumbnail {
            parts.push(format!("増える容量 約 {}", size_text(remaining)));
        }
    }
    let details = parts.join(" ・ ");
    text(
        ui,
        detail,
        egui::RichText::new(&details).size(DETAIL_TEXT).weak(),
    )
    .on_hover_text(details);
    false
}

fn note(ui: &mut egui::Ui, value: &str) {
    let row = fixed_row(ui, 19.0);
    text(ui, row, egui::RichText::new(value).size(DETAIL_TEXT).weak()).on_hover_text(value);
}

/// Extra title width, shared by all rows so their values line up.
fn global_extra(row: egui::Rect) -> f32 {
    (row.width() - SWITCH_WIDTH).clamp(0.0, 110.0)
}

fn global_choices<T: Copy + PartialEq + std::fmt::Display>(
    ui: &mut egui::Ui,
    title: &str,
    value: &mut T,
    choices: impl IntoIterator<Item = T>,
    unit: &str,
) -> bool {
    let row = fixed_row(ui, 24.0);
    let left = 122.0 + global_extra(row);
    text(ui, slot(row, 0.0, left), title);
    let mut dirty = false;
    child(ui, slot(row, left, row.width() - left), title).horizontal(|ui| {
        for choice in choices {
            dirty |= ui
                .selectable_value(value, choice, format!("{choice} {unit}"))
                .changed();
        }
    });
    dirty
}

fn global_switch(ui: &mut egui::Ui, title: &str, value: &mut bool) -> bool {
    let row = fixed_row(ui, 24.0);
    let extra = global_extra(row);
    if let Some(new) = draw_switch_with_extra(ui, row, title, *value as usize, 1, title, extra) {
        *value = new;
        true
    } else {
        false
    }
}

fn size_text(count: u64) -> String {
    let mb = count as f64 * 30_000.0 / 1_000_000.0;
    if mb < 1000.0 {
        format!("{:.0} MB", mb.ceil())
    } else {
        format!("{:.1} GB", mb / 1000.0)
    }
}

fn minutes_text(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} 分"),
        (hours, 0) => format!("{hours} 時間"),
        (hours, minutes) => format!("{hours} 時間 {minutes} 分"),
    }
}

const RANGES: [(IdlePrepareRange, &str); 5] = [
    (IdlePrepareRange::All, "すべて"),
    (IdlePrepareRange::Year, "1 年以内"),
    (IdlePrepareRange::Days90, "90 日以内"),
    (IdlePrepareRange::Days30, "30 日以内"),
    (IdlePrepareRange::Days7, "7 日以内"),
];

#[derive(Debug)]
struct EstimateKey {
    snapshot: SettingsSnapshot,
    selected: Vec<(Uuid, ListState)>,
}
impl EstimateKey {
    fn matches(
        &self,
        settings: &crate::settings::Settings,
        selected: &[(Uuid, ListState)],
    ) -> bool {
        if self.selected.as_slice() != selected {
            return false;
        }
        let mut count = 0;
        for f in &settings.favorites {
            if !f.auto_index_thumbs && !selected.iter().any(|(id, _)| *id == f.id) {
                continue;
            }
            count += 1;
            if !self
                .snapshot
                .targets
                .iter()
                .any(|t| t.id == f.id && t.root == f.path && t.range == f.idle_prepare_range)
            {
                return false;
            }
        }
        count == self.snapshot.targets.len()
    }
}
type EstimateResult = Option<BTreeMap<Uuid, u64>>;
#[derive(Debug, Default)]
pub(super) struct Estimate {
    key: Option<EstimateKey>,
    generation: u64,
    pending: Option<(
        u64,
        mpsc::Receiver<EstimateResult>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    )>,
    result: Option<EstimateResult>,
}
impl Drop for Estimate {
    fn drop(&mut self) {
        if let Some((_, _, stop)) = &self.pending {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}
impl Estimate {
    #[cfg(test)]
    pub(super) fn seed(
        &mut self,
        snapshot: SettingsSnapshot,
        selected: Vec<(Uuid, ListState)>,
        counts: BTreeMap<Uuid, u64>,
    ) {
        self.key = Some(EstimateKey { snapshot, selected });
        self.result = Some(Some(counts));
    }
    fn update(
        &mut self,
        settings: &crate::settings::Settings,
        selected: Vec<(Uuid, ListState)>,
        missing_on: bool,
    ) -> String {
        if !self
            .key
            .as_ref()
            .is_some_and(|key| key.matches(settings, &selected))
        {
            let ids: Vec<_> = selected.iter().map(|(id, _)| *id).collect();
            self.key = Some(EstimateKey {
                snapshot: SettingsSnapshot::with_enabled(settings, Path::new(""), &ids),
                selected,
            });
            self.generation += 1;
            self.result = None;
            if let Some((_, _, stop)) = &self.pending {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let key = self.key.as_ref().unwrap();
        if let Some((old, rx, _)) = self.pending.as_ref() {
            match rx.try_recv() {
                Ok(result) => {
                    if *old == self.generation {
                        self.result = Some(result);
                    }
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    if *old == self.generation {
                        self.result = Some(None);
                    }
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if key
            .selected
            .iter()
            .any(|(_, state)| *state == ListState::Building)
        {
            return "一覧ができたら枚数を数えます".into();
        }
        if key
            .selected
            .iter()
            .any(|(_, state)| *state == ListState::Missing)
        {
            return if missing_on {
                "空き時間に数えます"
            } else {
                "オンにすると枚数を数えます"
            }
            .into();
        }
        if let Some(result) = &self.result {
            return result.as_ref().map_or_else(
                || "枚数を数えられませんでした".into(),
                |counts| {
                    let count = key
                        .selected
                        .iter()
                        .map(|(id, _)| counts.get(id).copied().unwrap_or(0))
                        .sum();
                    format!("サムネイルを全部作ると約 {}", size_text(count))
                },
            );
        }
        if self.pending.is_none() {
            let (tx, rx) = mpsc::channel();
            let data = crate::data_dir::get();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let worker_stop = stop.clone();
            let snapshot = key.snapshot.clone();
            let started = std::thread::Builder::new()
                .name("idle-estimate".into())
                .spawn(move || {
                    let result = ui_query::estimates(&data, &snapshot, || {
                        worker_stop.load(std::sync::atomic::Ordering::Relaxed)
                    })
                    .map_err(|e| crate::logger::log(format!("idle estimate: {e:?}")))
                    .ok();
                    let _ = tx.send(result);
                });
            if started.is_ok() {
                self.pending = Some((self.generation, rx, stop));
            } else {
                crate::logger::log("idle estimate: could not start reader");
                self.result = Some(None);
            }
        }
        "枚数を数えています".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::idle_prepare::decision::Failure;

    #[test]
    fn idle_status_text_covers_every_wait_reason() {
        let kind = Kind::Thumbnail;
        let drive = std::path::PathBuf::from("Q:/fiction");
        for (status, expected) in [
            (Status::NotStarted, "まだ開始していません"),
            (Status::Ready, "準備しています"),
            (Status::Running(kind), "サムネイルを用意しています"),
            (Status::Stopping(kind), "現在の画像が終わるまで待っています"),
            (Status::Running(Kind::Caption), "AI 説明文を作成しています"),
            (
                Status::Stopping(Kind::Caption),
                "AI 説明文の作成を止めています",
            ),
            (Status::Stopped, "終了しました"),
        ] {
            assert_eq!(status_text(&status), expected);
        }
        for (reason, expected) in [
            (WaitReason::Disabled, "空き時間の用意はオフです"),
            (WaitReason::NoTarget, "用意するお気に入りがありません"),
            (WaitReason::Held, "ほかの作業が終わるまで待っています"),
            (
                WaitReason::App(AppReason::Playback),
                "動画・音声の再生が終わるまで待っています",
            ),
            (
                WaitReason::App(AppReason::Slideshow),
                "スライドショーが終わるまで待っています",
            ),
            (
                WaitReason::App(AppReason::FileOperation),
                "ファイルの操作が終わるまで待っています",
            ),
            (
                WaitReason::App(AppReason::VisibleLoading),
                "表示中の画像の読み込みが終わるまで待っています",
            ),
            (
                WaitReason::App(AppReason::Transcription),
                "文字起こしが終わるまで待っています",
            ),
            (
                WaitReason::App(AppReason::LocalAi),
                "AI の処理が終わるまで待っています",
            ),
            (WaitReason::InTray, "常駐中のため待っています"),
            (WaitReason::NotIdle, "操作がなくなるまで待っています"),
            (WaitReason::Battery, "電源につながるまで待っています"),
            (
                WaitReason::LowSpace(drive.clone()),
                "空き容量が不足しています",
            ),
            (
                WaitReason::MissingDrive(drive.clone()),
                "ドライブが見つかるまで待っています",
            ),
            (
                WaitReason::SourceDriveMissing { kind, drive },
                "ドライブが見つかるまで待っています",
            ),
            (
                WaitReason::Unavailable {
                    kind: Kind::AutoTag,
                    reason: PreparationProblem::ModelMissing,
                },
                "AI タグのモデルがありません",
            ),
            (
                WaitReason::Unavailable {
                    kind: Kind::Caption,
                    reason: PreparationProblem::ModelMissing,
                },
                "AI 説明文のモデルがありません",
            ),
            (
                WaitReason::Unavailable {
                    kind: Kind::Caption,
                    reason: PreparationProblem::GpuIneligible,
                },
                "AI 説明文に使える GPU がありません",
            ),
            (WaitReason::NoRemaining, "用意する画像はありません"),
            (
                WaitReason::Failed {
                    kind,
                    failure: Failure::Work("fictional error".into()),
                },
                "続けられないので止めました。次に起動したときにやり直します",
            ),
        ] {
            let text = status_text(&Status::Waiting {
                reason,
                until: None,
            });
            assert!(text.starts_with(expected));
            assert!(!text.contains("fictional error"));
        }
    }

    #[test]
    fn idle_estimates_use_readable_units() {
        assert_eq!(size_text(0), "0 MB");
        assert_eq!(size_text(1), "1 MB");
        assert_eq!(size_text(15_310), "460 MB");
        assert_eq!(size_text(340_000), "10.2 GB");
        assert_eq!(minutes_text(8), "8 分");
        assert_eq!(minutes_text(120), "2 時間");
        assert_eq!(minutes_text(190), "3 時間 10 分");
    }

    #[test]
    fn idle_favorite_counts_only_show_complete_selection() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut view = IdleView {
            status: Status::Ready,
            progress: BTreeMap::from([(Kind::Thumbnail, Progress::default())]),
            kinds: vec![],
            model_index_present: Some(true),
            caption_model_index_present: Some(true),
            lists: BTreeMap::from([(a, ListState::Ready), (b, ListState::Building)]),
        };
        view.progress
            .get_mut(&Kind::Thumbnail)
            .unwrap()
            .counts
            .insert(
                a,
                Counts {
                    target: 15310,
                    completed: 12300,
                    counted_at_ms: 0,
                },
            );
        assert_eq!(
            view.favorite_counts(Kind::Thumbnail, &[a]),
            "12,300 / 15,310 枚"
        );
        assert_eq!(
            view.favorite_counts(Kind::Thumbnail, &[a, b]),
            "ファイルの一覧を作っています"
        );
        view.lists.insert(b, ListState::Ready);
        assert_eq!(
            view.favorite_counts(Kind::Thumbnail, &[a, b]),
            "空き時間に数えます"
        );
        view.progress
            .get_mut(&Kind::Thumbnail)
            .unwrap()
            .counts
            .insert(
                b,
                Counts {
                    target: 2,
                    completed: 1,
                    counted_at_ms: 0,
                },
            );
        assert_eq!(
            view.favorite_counts(Kind::Thumbnail, &[a, b]),
            "12,301 / 15,312 枚"
        );
        assert_eq!(view.favorite_counts(Kind::Thumbnail, &[]), "");
    }

    #[test]
    fn idle_estimate_discards_response_after_selection_change() {
        let settings = crate::settings::Settings::default();
        let snapshot = SettingsSnapshot::from_settings(&settings, Path::new(""));
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut estimate = Estimate::default();
        estimate.seed(
            snapshot.clone(),
            vec![(a, ListState::Ready)],
            BTreeMap::from([(a, 100)]),
        );
        let (tx, rx) = mpsc::channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        estimate.pending = Some((estimate.generation, rx, stop.clone()));
        tx.send(Some(BTreeMap::from([(a, 100)]))).unwrap();
        assert_eq!(
            estimate.update(&settings, vec![(b, ListState::Building)], false),
            "一覧ができたら枚数を数えます"
        );
        assert!(estimate.result.is_none());
        assert!(stop.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn idle_caption_model_and_gpu_reasons_do_not_affect_other_kinds() {
        let id = Uuid::from_u128(1);
        let mut view = IdleView {
            status: Status::Running(Kind::Thumbnail),
            progress: BTreeMap::from([(
                Kind::Caption,
                Progress {
                    counts: BTreeMap::from([(
                        id,
                        Counts {
                            target: 12,
                            completed: 2,
                            counted_at_ms: 0,
                        },
                    )]),
                    ..Default::default()
                },
            )]),
            lists: BTreeMap::from([(id, ListState::Ready)]),
            kinds: vec![KindState {
                kind: Kind::Caption,
                has_target: true,
                remaining: Remaining::Yes,
            }],
            model_index_present: Some(true),
            caption_model_index_present: None,
        };
        assert_eq!(view.presentation(Kind::Caption, id, true).mark, Mark::On);
        view.caption_model_index_present = Some(false);
        assert_eq!(view.favorite_counts(Kind::Caption, &[id]), "対象 12 枚");
        assert_eq!(
            view.presentation(Kind::Caption, id, true).mark,
            Mark::Failed
        );
        view.caption_model_index_present = Some(true);
        view.kinds[0].remaining = Remaining::Unavailable(PreparationProblem::GpuIneligible);
        assert_eq!(
            view.row_counts(Kind::Caption, &[id]),
            "使える GPU がありません"
        );
        assert_eq!(
            view.presentation(Kind::Caption, id, true).mark,
            Mark::Failed
        );
        assert_eq!(view.presentation(Kind::Caption, id, false).mark, Mark::Off);
        assert_eq!(
            view.presentation(Kind::Thumbnail, id, true).mark,
            Mark::Working
        );
    }

    #[test]
    fn idle_kind_marks_keep_failed_and_missing_separate_from_running() {
        let id = Uuid::from_u128(1);
        let mut view = IdleView {
            status: Status::Running(Kind::Thumbnail),
            progress: BTreeMap::new(),
            lists: BTreeMap::from([(id, ListState::Ready)]),
            kinds: vec![KindState {
                kind: Kind::AutoTag,
                has_target: true,
                remaining: Remaining::Yes,
            }],
            model_index_present: Some(true),
            caption_model_index_present: Some(true),
        };
        assert_eq!(
            view.presentation(Kind::Thumbnail, id, true).mark,
            Mark::Working
        );
        assert_eq!(view.presentation(Kind::AutoTag, id, true).mark, Mark::On);
        for remaining in [
            Remaining::Failed(Failure::Work("fictional".into())),
            Remaining::Unavailable(PreparationProblem::ModelMissing),
        ] {
            view.kinds[0].remaining = remaining;
            assert_eq!(
                view.presentation(Kind::Thumbnail, id, true).mark,
                Mark::Working
            );
            assert_eq!(
                view.presentation(Kind::AutoTag, id, true).mark,
                Mark::Failed
            );
            assert_eq!(view.presentation(Kind::AutoTag, id, false).mark, Mark::Off);
        }
        assert_eq!(view.row_counts(Kind::AutoTag, &[id]), "モデルがありません");
        view.kinds[0].remaining = Remaining::Yes;
        view.model_index_present = None;
        assert_eq!(view.presentation(Kind::AutoTag, id, true).mark, Mark::On);
        view.model_index_present = Some(false);
        assert_eq!(
            view.presentation(Kind::AutoTag, id, true).mark,
            Mark::Failed
        );
        assert_eq!(
            view.presentation(Kind::Thumbnail, id, true).mark,
            Mark::Working
        );
    }
}

pub(super) fn draw_favorite(
    ui: &mut egui::Ui,
    app: &mut App,
    data: &IdleView,
    targets: &[Uuid],
    rows: IdleRows,
    changes: &mut Vec<FavoriteChangeRequest>,
) {
    let IdleRows {
        switch,
        count,
        tag_switch,
        tag_count,
        caption_switch,
        caption_count,
        range,
        estimate,
    } = rows;
    let selected: Vec<_> = app
        .settings
        .favorites
        .iter()
        .filter(|f| targets.contains(&f.id))
        .collect();
    for (kind, title, help, switch, count) in [
        (
            Kind::Thumbnail,
            "サムネイル",
            "空き時間にサムネイルを用意します",
            switch,
            count,
        ),
        (
            Kind::AutoTag,
            "AI タグ",
            "空き時間に AI タグを付けます",
            tag_switch,
            tag_count,
        ),
        (
            Kind::Caption,
            "AI 説明文",
            "空き時間に AI 説明文を作成します",
            caption_switch,
            caption_count,
        ),
    ] {
        let enabled: Vec<_> = selected
            .iter()
            .filter(|f| favorite_enabled(f, kind))
            .map(|f| f.id)
            .collect();
        if let Some(value) = draw_switch(ui, switch, title, enabled.len(), targets.len(), help) {
            changes.push(FavoriteChangeRequest {
                targets: targets.to_vec(),
                change: match kind {
                    Kind::Thumbnail => FavoriteChange::IdleThumbnail(value),
                    Kind::AutoTag => FavoriteChange::IdleAutoTag(value),
                    Kind::Caption => FavoriteChange::IdleCaption(value),
                },
            });
        }
        let counts = data.row_counts(kind, &enabled);
        text_right(ui, count, egui::RichText::new(&counts).size(DETAIL_TEXT)).on_hover_text(
            if !enabled.is_empty() && data.kind_model_missing(kind) {
                match kind {
                    Kind::AutoTag => MODEL_HELP,
                    Kind::Caption => CAPTION_MODEL_HELP,
                    Kind::Thumbnail => &counts,
                }
            } else {
                &counts
            },
        );
    }
    let enabled: Vec<_> = selected
        .iter()
        .filter(|f| f.auto_index_thumbs || f.idle_prepare_auto_tags || f.idle_prepare_captions)
        .map(|f| f.id)
        .collect();
    let first = selected.first().map(|f| f.idle_prepare_range);
    let initial = first.filter(|v| selected.iter().all(|f| f.idle_prepare_range == *v));
    let mut value = initial;
    let label = text(ui, slot(range, 0.0, 146.0), "用意する範囲");
    let mut combo_ui = child(ui, slot(range, 149.0, range.width() - 149.0), "idle_range");
    if enabled.is_empty() {
        combo_ui.disable();
    }
    let combo = egui::ComboBox::from_id_salt("idle_range")
        .width((range.width() - 155.0).clamp(1.0, 230.0))
        .selected_text(
            initial
                .and_then(|v| RANGES.iter().find(|(r, _)| *r == v).map(|(_, s)| *s))
                .unwrap_or("(混在)"),
        )
        .show_ui(&mut combo_ui, |ui| {
            for (choice, label) in RANGES {
                ui.selectable_value(&mut value, Some(choice), label);
            }
        });
    combo.response.labelled_by(label.id);
    if combo.inner.is_some() {
        crate::wheel_input::consume_popup_wheel_input(ui.ctx());
    }
    if let Some(value) = value.filter(|v| Some(*v) != initial) {
        changes.push(FavoriteChangeRequest {
            targets: targets.to_vec(),
            change: FavoriteChange::IdleRange(value),
        });
    }
    let states = selected.iter().map(|f| (f.id, data.list(f.id))).collect();
    let missing_on = enabled
        .iter()
        .any(|id| data.list(*id) == ListState::Missing);
    let estimate_text = if value != initial {
        "枚数を数えています".into()
    } else {
        app.favorites_editor_state
            .estimate
            .update(&app.settings, states, missing_on)
    };
    text_right(
        ui,
        estimate,
        egui::RichText::new(&estimate_text).size(DETAIL_TEXT).weak(),
    )
    .on_hover_text(&estimate_text);
}
