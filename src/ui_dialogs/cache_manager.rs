//! `show_cache_manager_dialog` ダイアログの実装 (サムネイルキャッシュ専用)。
//!
//! `App` への impl 拡張として書かれており、フィールドアクセスは
//! `pub(crate)` 経由で行われる。`update()` から `self.show_cache_manager_dialog(ctx)` で呼ばれる。
//!
//! 変換済みアーカイブキャッシュの管理は [`archive_cache_manager`] ダイアログに分離している。

#![allow(unused_imports)]

use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    mpsc,
};

use eframe::egui;

use crate::app::App;
use crate::catalog;
use crate::folder_tree;
use crate::gpu_info;
use crate::grid_item::{GridItem, ThumbnailState};
use crate::settings;
use crate::stats;
use crate::thumb_loader::{
    CacheDecision, LoadRequest, ThumbMsg, build_and_save_one, compute_display_px,
};
use crate::ui_helpers::{
    draw_format_rows, draw_histogram, format_bytes, format_bytes_small, format_count,
    natural_sort_key, truncate_name,
};

const IDLE_RECREATE_WARNING: &str = "空き時間の用意がオンのお気に入りのサムネイルは、あとで自動的に作り直されます。作り直したくないときは、先に「お気に入り」で「サムネイル」をオフにしてください。";

#[derive(Default)]
pub(crate) struct CacheIdleWarnings {
    manager: Option<WarningQuery>,
    confirm: Option<WarningQuery>,
}

#[derive(Default)]
struct WarningQuery {
    /// Decided once on opening: where the notice may appear, so its space is
    /// kept while the list is read. No space is taken where it cannot appear.
    reserve: crate::idle_prepare::ui_query::DeleteMatches,
    result: crate::idle_prepare::ui_query::DeleteMatches,
    receiver: Option<mpsc::Receiver<crate::idle_prepare::ui_query::DeleteMatches>>,
}

impl WarningQuery {
    fn start(settings: &crate::settings::Settings, folder: Option<PathBuf>) -> Self {
        use crate::idle_prepare::{thumbnails::SettingsSnapshot, ui_query};
        if !settings.idle_prepare_enabled {
            return Self::default();
        }
        let snapshot = SettingsSnapshot::from_settings(settings, std::path::Path::new(""));
        if snapshot.targets.is_empty() {
            return Self::default();
        }
        let folder = folder.filter(|folder| {
            snapshot.covers(crate::idle_prepare::decision::Kind::Thumbnail, folder)
        });
        let reserve = ui_query::DeleteMatches {
            any: true,
            folder: folder.is_some(),
        };
        let data = crate::data_dir::get();
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("idle-delete-notice".into())
            .spawn(move || {
                let result =
                    ui_query::deletion_matches(&data, &snapshot, folder).unwrap_or_else(|error| {
                        crate::logger::log(format!("idle deletion notice: {error:?}"));
                        Default::default()
                    });
                let _ = tx.send(result);
            }) {
            Ok(_) => Self {
                reserve,
                receiver: Some(rx),
                ..Default::default()
            },
            Err(error) => {
                crate::logger::log(format!("idle deletion notice: {error}"));
                Self::default()
            }
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.receiver {
            match rx.try_recv() {
                Ok(result) => {
                    self.result = result;
                    self.receiver = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.receiver = None,
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_secs(1))
                }
            }
        }
    }

    fn draw_any(&self, ui: &mut egui::Ui) {
        draw_idle_warning(ui, self.reserve.any, self.result.any);
    }

    fn draw_folder(&self, ui: &mut egui::Ui) {
        draw_idle_warning(ui, self.reserve.folder, self.result.folder);
    }
}

fn draw_idle_warning(ui: &mut egui::Ui, reserve: bool, show: bool) {
    if reserve {
        ui.add_visible(
            show,
            egui::Label::new(egui::RichText::new(IDLE_RECREATE_WARNING).small()).wrap(),
        );
    }
}

#[cfg(test)]
#[test]
fn idle_cache_warning_takes_space_only_where_it_can_appear() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fiction");
    let mut favorite = crate::settings::FavoriteEntry::new("fiction".into(), root.clone());
    favorite.auto_index_thumbs = true;
    let mut settings = crate::settings::Settings {
        favorites: vec![favorite],
        ..Default::default()
    };
    let reserve = |settings: &crate::settings::Settings, folder: &std::path::Path| {
        let query = WarningQuery::start(settings, Some(folder.to_path_buf()));
        (query.reserve.any, query.reserve.folder)
    };
    assert_eq!(reserve(&settings, &root.join("inner")), (true, true));
    assert_eq!(reserve(&settings, &tmp.path().join("other")), (true, false));
    settings.favorites[0].auto_index_thumbs = false;
    assert_eq!(reserve(&settings, &root), (false, false));
    settings.favorites[0].auto_index_thumbs = true;
    settings.idle_prepare_enabled = false;
    assert_eq!(reserve(&settings, &root), (false, false));
}

#[cfg(test)]
#[test]
fn idle_cache_warning_reserves_same_geometry_before_result() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(420.0, 240.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, show: &mut bool| {
                ui.set_width(380.0);
                draw_idle_warning(ui, true, *show);
                let _ = ui.button("削除する");
            },
            false,
        );
    h.run_steps(3);
    let before = h.get_by_label("削除する").rect();
    *h.state_mut() = true;
    h.run_steps(3);
    assert_eq!(h.get_by_label("削除する").rect(), before);
}

impl App {
    pub(crate) fn show_cache_manager_dialog(&mut self, ctx: &egui::Context) {
        // ── キャッシュ管理ポップアップ ───────────────────────────────
        if self.show_cache_manager {
            if self.cache_idle_warnings.manager.is_none() {
                self.cache_idle_warnings.manager = Some(WarningQuery::start(
                    &self.settings,
                    self.current_folder.clone(),
                ));
            }
            self.cache_idle_warnings.manager.as_mut().unwrap().poll(ctx);
            let mut open = true;
            let escape_pressed = self.dialog_escape_pressed(ctx);
            let cache_dir = crate::catalog::default_cache_dir();
            let dialog_pos = ctx.content_rect().min + egui::vec2(60.0, 40.0);

            // 進行中は処理中ラベルを出し、ボタンを disable する。
            let busy = self.cache_maint_pending.is_some();

            egui::Window::new("サムネイルキャッシュ管理")
                .drag_area(egui::WindowDrag::Anywhere)
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_pos(dialog_pos)
                .show(ctx, |ui| {
                    ui.set_min_width(380.0);
                    if busy {
                        // 進行中は worker 完了を待ちたいので再描画要求する。
                        ctx.request_repaint();
                    }

                    // ── 統計表示 ──────────────────────────────────
                    draw_catalog_summary(ui, self.cache_manager_stats);
                    // 動画用の DB は別ファイル管理だが、削除操作 (フォルダ単位 /
                    // すべて) は静止画キャッシュと一括で走るので、サイズもこの
                    // ダイアログに表示する。タイルモードのサムネだけでなく、シーク
                    // ストリップのサムネ・再開プレビュー・粗い波形も同じ DB にある。
                    if let Some(tile_bytes) = self.cache_manager_tile_bytes {
                        let tile_str = if tile_bytes >= 1024 * 1024 * 1024 {
                            format!("{:.2} GB", tile_bytes as f64 / (1024.0 * 1024.0 * 1024.0))
                        } else if tile_bytes >= 1024 * 1024 {
                            format!("{:.1} MB", tile_bytes as f64 / (1024.0 * 1024.0))
                        } else if tile_bytes > 0 {
                            format!("{:.0} KB", tile_bytes as f64 / 1024.0)
                        } else {
                            "0 MB".to_string()
                        };
                        ui.label(format!("うち動画のサムネイル・波形: {tile_str}"));
                    }
                    if let Some(entries) = self.cache_manager_auto_aspect_entries {
                        ui.label(format!("比率自動判定キャッシュ: {entries} 件"));
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);

                    // ── 古いキャッシュの削除 ──────────────────────
                    if draw_old_cache_delete(ui, &mut self.cache_manager_days, busy) {
                        // Admission is invalidated in memory here; the maintenance
                        // worker drains and retires every catalog connection.
                        self.cache_maint_pending = Some(self.spawn_cache_maintenance(
                            crate::cache_maintenance::CacheMaintTask::DeleteOld {
                                days: self.cache_manager_days as u64,
                            },
                            cache_dir.clone(),
                        ));
                    }
                    if let Some(notice) = &self.cache_idle_warnings.manager {
                        notice.draw_any(ui);
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);

                    // ── 現在のフォルダのキャッシュを削除 ─────────
                    let has_folder = self.current_folder.is_some();
                    if draw_folder_cache_delete(ui, has_folder, busy) {
                        if let Some(folder) = self.current_folder.clone() {
                            let auto_aspect_folder = self.auto_aspect_cache_target_path();
                            // Connection retirement/close belongs to the worker.
                            self.cache_maint_pending = Some(self.spawn_cache_maintenance(
                                crate::cache_maintenance::CacheMaintTask::DeleteFolder {
                                    folder,
                                    auto_aspect_folder,
                                },
                                cache_dir.clone(),
                            ));
                        }
                    }
                    if let Some(notice) = &self.cache_idle_warnings.manager {
                        notice.draw_folder(ui);
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);

                    // ── すべて削除 ────────────────────────────────
                    let all_btn = egui::Button::new("  すべてのキャッシュを削除する  ");
                    if ui.add_enabled(!busy, all_btn).clicked() {
                        self.cache_manager_confirm_delete_all = true;
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.label("画像の評価・補正・タグなどの孤児データを確認します。");
                    if ui
                        .add_enabled(!busy, egui::Button::new("  メタデータを整理…  "))
                        .clicked()
                    {
                        self.metadata_cleanup_scan = None;
                        self.metadata_cleanup_result = None;
                        self.show_metadata_cleanup = true;
                        self.show_cache_manager = false;
                    }

                    // ── 処理中ラベル / 結果メッセージ ─────────────
                    if busy {
                        ui.add_space(8.0);
                        ui.label("処理中…");
                    } else if let Some(ref msg) = self.cache_manager_result {
                        ui.add_space(8.0);
                        ui.label(msg.as_str());
                    }
                });

            if !open || (escape_pressed && !self.cache_manager_confirm_delete_all) {
                self.show_cache_manager = false;
                self.cache_manager_confirm_delete_all = false;
            }
        }

        // ── 「すべて削除」確認ダイアログ（別ウィンドウ）────────────
        if self.cache_manager_confirm_delete_all {
            if self.cache_idle_warnings.confirm.is_none() {
                self.cache_idle_warnings.confirm = Some(WarningQuery::start(&self.settings, None));
            }
            self.cache_idle_warnings.confirm.as_mut().unwrap().poll(ctx);
            let mut confirm_open = true;
            let escape_pressed = self.dialog_escape_pressed(ctx);
            egui::Window::new("キャッシュの全削除")
                .drag_area(egui::WindowDrag::Anywhere)
                .open(&mut confirm_open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("すべてのサムネイルキャッシュを削除します。");
                    ui.label("(編集結果のプレビューキャッシュも一緒に削除されます)");
                    ui.label("(動画のサムネイル・波形のキャッシュも一緒に削除されます)");
                    ui.label("(比率自動判定キャッシュも一緒に削除されます)");
                    ui.label("この操作は元に戻せません。");
                    if let Some(notice) = &self.cache_idle_warnings.confirm {
                        notice.draw_any(ui);
                    }
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let busy = self.cache_maint_pending.is_some();
                        let del_btn = egui::Button::new("  削除する  ");
                        if ui.add_enabled(!busy, del_btn).clicked() {
                            let cache_dir = crate::catalog::default_cache_dir();
                            if let Some(service) = &self.edit_preview_cache {
                                service.clear();
                            }
                            // Connection retirement/close belongs to the worker.
                            self.cache_maint_pending = Some(self.spawn_cache_maintenance(
                                crate::cache_maintenance::CacheMaintTask::DeleteAll,
                                cache_dir,
                            ));
                            self.cache_manager_confirm_delete_all = false;
                        }
                        if ui.button("  キャンセル  ").clicked() || escape_pressed {
                            self.cache_manager_confirm_delete_all = false;
                        }
                    });
                });
            if !confirm_open {
                self.cache_manager_confirm_delete_all = false;
            }
        }
        if !self.show_cache_manager {
            self.cache_idle_warnings.manager = None;
        }
        if !self.cache_manager_confirm_delete_all {
            self.cache_idle_warnings.confirm = None;
        }
    }
}

fn draw_catalog_summary(ui: &mut egui::Ui, stats: Option<(usize, u64)>) {
    if let Some((catalogs, bytes)) = stats {
        let size_str = if bytes >= 1024 * 1024 * 1024 {
            format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
        } else {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        };
        ui.label(format!("キャッシュ: {catalogs} カタログ / {size_str}"));
    } else {
        ui.label("キャッシュ情報を取得中...");
    }
    ui.label(
        egui::RichText::new("通常フォルダとコレクションのキャッシュを含みます。")
            .small()
            .weak(),
    );
}

fn draw_old_cache_delete(ui: &mut egui::Ui, days: &mut u32, busy: bool) -> bool {
    ui.horizontal(|ui| {
        let mut days_str = days.to_string();
        let field_label = ui.label("削除対象: 最終更新から");
        let resp = ui
            .add(
                egui::TextEdit::singleline(&mut days_str)
                    .desired_width(48.0)
                    .align(egui::Align2::CENTER_TOP),
            )
            .labelled_by(field_label.id);
        if resp.changed() {
            if let Ok(v) = days_str.parse::<u32>() {
                if v > 0 {
                    *days = v;
                }
            }
        }
        ui.label("日以上経過したキャッシュ");
    });
    ui.add_space(4.0);
    let clicked = ui
        .add_enabled(
            !busy,
            egui::Button::new("  条件に一致するキャッシュを削除  "),
        )
        .clicked();
    ui.label(
        egui::RichText::new(
            "ボタンを押したときだけ削除します。\n日数を過ぎても自動では削除しません。",
        )
        .small()
        .weak(),
    );
    clicked
}

fn draw_folder_cache_delete(ui: &mut egui::Ui, has_folder: bool, busy: bool) -> bool {
    let clicked = ui
        .add_enabled(
            has_folder && !busy,
            egui::Button::new("  現在のフォルダのキャッシュを削除  "),
        )
        .clicked();
    if !has_folder {
        ui.label(
            egui::RichText::new("(フォルダを開いていないため無効)")
                .small()
                .weak(),
        );
    }
    clicked
}

#[doc(hidden)]
pub fn draw_cache_manager_snapshot_fixture(ui: &mut egui::Ui) {
    ui.heading("サムネイルキャッシュ管理");
    draw_catalog_summary(ui, Some((42, 128 * 1024 * 1024)));
    ui.separator();
    let mut days = 90;
    draw_old_cache_delete(ui, &mut days, false);
    ui.separator();
    ui.label("コレクションの一覧");
    draw_folder_cache_delete(ui, false, false);
    ui.separator();
    ui.label("元のフォルダ");
    draw_folder_cache_delete(ui, true, false);
}
