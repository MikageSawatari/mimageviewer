//! 編集用追加パック (オノマトペ向けフォント + 被写体分離モデル) の
//! オンライン取得ダイアログ。
//!
//! 補正レイヤー / 吹き出し / テキスト / オノマトペ など追加ファイルを要する機能へ
//! 初めて入ったとき、未導入なら確認モーダルを出す ([`App::maybe_prompt_editing_addon`])。
//! TensorRT pack の [`crate::ui_dialogs::trt_install`] と同じ造り:
//!
//! 1. **Confirm**: 追加内容と容量目安 → [ダウンロード] で Running、[今はしない] で
//!    `declined_this_session` を立てて閉じる (= 同一セッションで再表示しない)。
//! 2. **Running**: 配布一覧取得 → zip DL → 検証 → 展開 → ファイル検証 → 配置 を
//!    プログレスバー + フェーズラベルで表示。途中 [キャンセル] でアボート。
//! 3. **Done**: 「追加されました」。フォント / モデルが利用可能になる。
//! 4. **Error**: 失敗理由 + [再試行] [閉じる]。
//!
//! ## アーキテクチャ
//!
//! - DL/展開本体は [`crate::editing_addon_download`] の worker thread。
//! - `App::editing_addon_install_state` が `Some` の間ダイアログ表示 + worker 動作。
//!   閉じる (Drop) と worker は cancel される。

use eframe::egui;

#[cfg(test)]
#[path = "../../tests/support/scroll_layout.rs"]
mod scroll_layout;

#[cfg(test)]
mod panel_overlap_tests;

use crate::app::App;
use crate::editing_addon_download::{InstallHandle, InstallProgress, start_install};

/// 確認モーダルに出すダウンロード容量の目安 (MB)。実値は IndexFetched で上書きされる。
/// フォント ~62 MiB + BiRefNet fp16 ~490 MiB ≒ 550 MB。
const APPROX_SIZE_MB: u64 = 550;

/// インストールダイアログのフェーズ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditingAddonPhase {
    /// 確認画面 (まだ DL 開始していない)。
    Confirm,
    /// worker thread 動作中。
    Running,
    /// 全完了 (active.json 更新済み)。
    Done,
    /// 致命的エラー。
    Error(String),
}

/// インストール状態。`App::editing_addon_install_state` に保持される。
pub struct EditingAddonInstallState {
    phase: EditingAddonPhase,
    handle: Option<InstallHandle>,
    /// 選定された pack version (IndexFetched で更新)。
    version: String,
    /// zip 合計バイト (進捗バー分母)。0 = 未取得。
    zip_bytes: u64,
    /// DL 済みバイト (Downloading の絶対値)。
    bytes_done: u64,
    /// 同梱フォント数 (IndexFetched、UI 表示)。
    font_count: u32,
    /// 被写体分離モデル名 (IndexFetched、UI 表示)。
    subject_model: String,
    /// 現在のサブフェーズ表示文。
    phase_label: String,
    /// 展開進捗。
    extract_done: usize,
    extract_total: usize,
    /// ファイル検証進捗。
    verify_done: usize,
    verify_total: usize,
    /// Done 遷移後、キャッシュ無効化 (フォント再読込) をまだ行っていなければ true。
    /// `take_reload` で 1 回だけ消費される。
    needs_reload: bool,
}

impl EditingAddonInstallState {
    pub(crate) fn modal_open(&self) -> bool {
        self.phase == EditingAddonPhase::Confirm
    }

    /// 新規インストールセッションを Confirm フェーズで開始。
    pub fn new() -> Self {
        Self {
            phase: EditingAddonPhase::Confirm,
            handle: None,
            version: String::new(),
            zip_bytes: 0,
            bytes_done: 0,
            font_count: 0,
            subject_model: String::new(),
            phase_label: String::new(),
            extract_done: 0,
            extract_total: 0,
            verify_done: 0,
            verify_total: 0,
            needs_reload: false,
        }
    }

    /// Done 遷移後に呼び、フォント再読込フラグを 1 回消費する。
    fn take_reload(&mut self) -> bool {
        let v = self.needs_reload;
        self.needs_reload = false;
        v
    }

    /// Confirm 画面で [ダウンロード] が押された時に呼ぶ。worker を spawn して Running へ。
    fn start(&mut self) {
        self.handle = Some(start_install());
        self.phase = EditingAddonPhase::Running;
        self.phase_label = "配布一覧を取得中...".to_string();
    }

    /// Running 中に [キャンセル] が押された時に worker へ通知する。
    /// dialog 自体は呼び出し側が state を drop して閉じる (Drop で worker 停止)。
    fn cancel(&self) {
        if let Some(h) = &self.handle {
            h.cancel();
        }
    }

    /// 1 フレーム分の進捗を吸い上げる。Running 中のみ呼ぶ。
    /// Returns: フェーズ遷移したか (Done / Error に至ったか)。
    fn pump_progress(&mut self) -> bool {
        let Some(handle) = self.handle.as_mut() else {
            return false;
        };
        let mut transitioned = false;
        for _ in 0..64 {
            match handle.poll() {
                Some(InstallProgress::FetchingIndex) => {
                    self.phase_label = "配布一覧を取得中...".to_string();
                }
                Some(InstallProgress::IndexFetched {
                    version,
                    zip_bytes,
                    font_count,
                    subject_model,
                }) => {
                    self.version = version;
                    self.zip_bytes = zip_bytes;
                    self.font_count = font_count;
                    self.subject_model = subject_model;
                    self.phase_label = "ダウンロード準備中...".to_string();
                }
                Some(InstallProgress::Downloading {
                    bytes_done,
                    bytes_total,
                }) => {
                    self.bytes_done = bytes_done;
                    if bytes_total > 0 {
                        self.zip_bytes = bytes_total;
                    }
                    self.phase_label = "ダウンロード中".to_string();
                }
                Some(InstallProgress::VerifyingZip) => {
                    self.bytes_done = self.zip_bytes;
                    self.phase_label = "ダウンロードファイルを検証中...".to_string();
                }
                Some(InstallProgress::Extracting { entry_index, total }) => {
                    self.extract_done = entry_index;
                    self.extract_total = total;
                    self.phase_label = "展開中...".to_string();
                }
                Some(InstallProgress::VerifyingFiles { file_index, total }) => {
                    self.verify_done = file_index;
                    self.verify_total = total;
                    self.phase_label = "ファイルを検証中...".to_string();
                }
                Some(InstallProgress::Installing) => {
                    self.phase_label = "配置中...".to_string();
                }
                Some(InstallProgress::Done { version }) => {
                    self.version = version;
                    self.phase = EditingAddonPhase::Done;
                    self.needs_reload = true;
                    transitioned = true;
                    break;
                }
                Some(InstallProgress::Cancelled) => {
                    // ユーザーキャンセル。worker は片付け済み。dialog を閉じるため
                    // Error 扱いにはせず、呼び出し側でクローズさせる。
                    self.phase = EditingAddonPhase::Error("キャンセルされました".to_string());
                    transitioned = true;
                    break;
                }
                Some(InstallProgress::Error { message }) => {
                    self.phase = EditingAddonPhase::Error(message);
                    transitioned = true;
                    break;
                }
                None => break,
            }
        }
        if !transitioned && handle.is_finished() && self.phase == EditingAddonPhase::Running {
            self.phase = EditingAddonPhase::Error(
                "ワーカーが想定外に終了しました。ログを確認してください。".to_string(),
            );
            transitioned = true;
        }
        transitioned
    }

    /// Confirm へ戻して再試行できる状態にリセットする。
    fn reset_to_confirm(&mut self) {
        self.phase = EditingAddonPhase::Confirm;
        self.handle = None;
        self.bytes_done = 0;
        self.zip_bytes = 0;
        self.extract_done = 0;
        self.extract_total = 0;
        self.verify_done = 0;
        self.verify_total = 0;
        self.phase_label.clear();
    }
}

impl Default for EditingAddonInstallState {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// 編集系機能の入口で呼ぶ。追加パックが未導入かつ未辞退 (このセッション) なら
    /// 確認ダイアログを開く。導入済み / 既に表示中 / 辞退済みなら何もしない。
    ///
    /// 追加ファイルが無くても基本 UI は使える (テキストはシステムフォントで動く) ので、
    /// この prompt は機能の利用を阻害しない。
    pub(crate) fn maybe_prompt_editing_addon(&mut self) {
        if self.editing_addon_install_state.is_some() {
            return; // 既に表示中
        }
        if self.editing_addon_declined_session {
            return; // このセッションで辞退済み
        }
        if crate::editing_addon::is_installed() {
            return; // 導入済み
        }
        self.editing_addon_install_state = Some(EditingAddonInstallState::new());
    }

    /// 編集用追加パックの導入完了直後に呼ばれ、フォント等のキャッシュを無効化する。
    /// 次回ベイク時に追加パックのフォントを含む FontSet が読み直される。
    fn on_editing_addon_installed(&mut self) {
        self.invalidate_comic_fonts(crate::app::comic_fonts::FontInvalidation::SourcesChanged);
        // フォントソースが変わったので見本 / オノマトペプレビュー + 焼き済み注釈
        // (comic_cache) も無効化する。bump しないと表示中ページが旧フォントのまま
        // 残る (Codex P2)。
        self.font_sample_cache.clear();
        self.font_sample_failed.clear();
        self.onomatopoeia_thumb_cache.clear();
        self.mark_comic_dirty();
        // フォントソースは全ページに影響するので、比較 (Wipe/Diff) のピン留め側を含む準備済み
        // ピクセルも無効化する (mark_comic_dirty は現在ページしか落とさない、Codex P2)。
        self.invalidate_all_compare_prepared();
        self.refresh_subject_matte_path();
        crate::logger::log(
            "[editing pack] install 完了、フォント / 被写体マットキャッシュを無効化".to_string(),
        );
    }

    /// インストールダイアログ本体。`update()` から毎フレーム呼ぶ。
    /// state が None のときは即 return。
    pub(crate) fn show_editing_addon_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.editing_addon_install_state.take() else {
            return;
        };

        if state.phase == EditingAddonPhase::Running {
            state.pump_progress();
        }

        if matches!(state.phase, EditingAddonPhase::Done) && state.take_reload() {
            self.on_editing_addon_installed();
        }

        let mut close_dialog = false;
        let mut decline = false;
        let mut retry_clicked = false;

        editing_addon_window(ctx).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            match &state.phase {
                EditingAddonPhase::Confirm => {
                    draw_confirm_phase(ui, &mut state, &mut decline);
                }
                EditingAddonPhase::Running => {
                    draw_running_phase(ui, &state, &mut close_dialog);
                }
                EditingAddonPhase::Done => {
                    draw_done_phase(ui, &state, &mut close_dialog);
                }
                EditingAddonPhase::Error(msg) => {
                    let msg = msg.clone();
                    draw_error_phase(ui, &msg, &mut close_dialog, &mut retry_clicked);
                }
            }
        });

        if retry_clicked {
            state.reset_to_confirm();
        }

        if decline {
            // 「今はしない」: このセッションでは二度と prompt しない。
            self.editing_addon_declined_session = true;
            // state を保持し直さない = drop = dialog 閉じる (worker は未起動)。
            return;
        }

        if close_dialog {
            state.cancel(); // worker へ通知 (Drop でも止まる)
        // state を drop = 閉じる
        } else {
            maintain_editing_addon_above_panels(ctx);
            self.editing_addon_install_state = Some(state);
            ctx.request_repaint();
        }
    }
}

fn editing_addon_window_id() -> egui::Id {
    egui::Id::unique("editing_addon_dialog")
}

/// Anticipate Area::touch this pass, which the shared helper cannot see yet.
/// Preserve visible foreground layers already above this window when raising it.
fn maintain_editing_addon_above_panels(ctx: &egui::Context) {
    let window = egui::LayerId::new(egui::Order::Foreground, editing_addon_window_id());
    let panels = [
        "text_panel",
        "text_detail_panel",
        "erase_tool_panel",
        "conceal_panel",
        "local_adjust_panel",
        "local_adjust_tool_panel",
        "export_crop_panel",
        "sns_split_panel",
        "view_trim_panel",
        "depth_parallax_panel",
        "text_add_onomatopoeia_dialog",
    ]
    .map(|name| egui::LayerId::new(egui::Order::Foreground, egui::Id::unique(name)));
    let pointer_layer = ctx
        .input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.interact_pos())
                .flatten()
        })
        .and_then(|pos| ctx.layer_id_at(pos));
    let interacted_panels: Vec<_> = panels
        .iter()
        .copied()
        .filter(|layer| {
            ctx.read_response(layer.id.with("move"))
                .is_some_and(|response| response.dragged() || response.clicked())
        })
        .collect();
    let (needs_raise, upper_layers) = ctx.memory(|memory| {
        let mut above_window = false;
        let mut needs_raise = false;
        let mut upper_layers = Vec::new();
        for layer in memory.layer_ids() {
            if layer == window {
                above_window = true;
                continue;
            }
            if layer.order != egui::Order::Foreground || !memory.areas().is_visible(&layer) {
                continue;
            }
            if panels.contains(&layer) {
                needs_raise |= above_window
                    || !memory.areas().visible_last_frame(&layer)
                    || pointer_layer == Some(layer)
                    || interacted_panels.contains(&layer);
            } else if above_window {
                upper_layers.push(layer);
            }
        }
        (needs_raise, upper_layers)
    });
    if needs_raise {
        ctx.move_to_top(window);
        // Equal rank is stably sorted: keep these layers above the window,
        // including popups and modals, while touched panels return below it.
        for layer in upper_layers {
            ctx.move_to_top(layer);
        }
        #[cfg(test)]
        ctx.data_mut(|data| {
            let key = egui::Id::unique("editing_addon_panel_raise_count");
            let count = data.get_temp::<usize>(key).unwrap_or_default();
            data.insert_temp(key, count + 1);
        });
    }
}

fn editing_addon_window(ctx: &egui::Context) -> egui::Window<'static> {
    let content = ctx.content_rect();
    let width = 560.0_f32.min((content.width() - 32.0).max(160.0));
    egui::Window::new("編集用追加ファイルのダウンロード")
        .drag_area(egui::WindowDrag::Anywhere)
        .id(editing_addon_window_id())
        .order(egui::Order::Foreground)
        .default_pos(content.min + egui::vec2(((content.width() - width) * 0.5).max(16.0), 16.0))
        .default_width(width)
        .max_height((content.height() - 64.0).max(120.0))
        .resizable(false)
        .collapsible(false)
}

fn draw_confirm_phase(
    ui: &mut egui::Ui,
    state: &mut EditingAddonInstallState,
    decline: &mut bool,
) -> egui::scroll_area::ScrollAreaOutput<()> {
    let separator_height = 6.0;
    let draw_footer = |ui: &mut egui::Ui| {
        let mut download = false;
        let mut skip = false;
        ui.add(egui::Separator::default().spacing(separator_height));
        ui.horizontal(|ui| {
            if ui.button("ダウンロード").clicked() {
                download = true;
            }
            if ui.button("今はしない").clicked() {
                skip = true;
            }
        });
        (download, skip)
    };
    let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
    let body_height = footer.body_height_at_least(ui, 20.0);
    ui.style_mut().spacing.scroll =
        super::non_overlapping_dialog_scroll_style(ui.style().spacing.scroll);
    let output = super::measured_footer::MeasuredFooter::observe(ui, |ui| {
        egui::ScrollArea::vertical()
            .max_height(body_height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.label("追加の編集用フォント・AI モデルをダウンロードしますか？");
                ui.add_space(2.0);
                ui.indent("editing_addon_summary", |ui| {
                    ui.label("• オノマトペ / テキスト向けの日本語フォント");
                    ui.label("• 被写体分離 (人物などの切り抜き) 用 AI モデル");
                    ui.label(format!("• ダウンロードサイズ: 約 {APPROX_SIZE_MB} MB"));
                });
                crate::ai::model_footprint::draw_addon(
                    ui,
                    crate::ai::model_footprint::AddonKind::Editing,
                );
                ui.add(egui::Separator::default().spacing(separator_height));
                ui.label(
                    "追加ファイルが無くても基本的なテキスト編集はシステムフォントで利用できます。\
             ダウンロードは中断・再開でき、後で環境設定からも導入できます。",
                );
            })
    });
    let (download, skip) = footer.show(ui, draw_footer);
    if download {
        state.start();
    }
    *decline |= skip;
    output
}

fn draw_running_phase(ui: &mut egui::Ui, state: &EditingAddonInstallState, close: &mut bool) {
    ui.label("編集用追加ファイルをダウンロードしています");

    let ratio = if state.zip_bytes > 0 {
        (state.bytes_done as f32 / state.zip_bytes as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let text = if state.zip_bytes > 0 {
        format!(
            "{:.1} / {:.1} MB ({:.0}%)",
            state.bytes_done as f64 / 1_000_000.0,
            state.zip_bytes as f64 / 1_000_000.0,
            ratio * 100.0
        )
    } else {
        state.phase_label.clone()
    };
    ui.add(
        egui::ProgressBar::new(ratio)
            .text(text)
            .desired_width(520.0),
    );

    ui.add_space(4.0);
    let mut detail = state.phase_label.clone();
    if state.extract_total > 0 && state.phase_label.starts_with("展開") {
        detail = format!(
            "展開中... ({} / {})",
            state.extract_done + 1,
            state.extract_total
        );
    } else if state.verify_total > 0 && state.phase_label.starts_with("ファイル") {
        detail = format!(
            "ファイルを検証中... ({} / {})",
            state.verify_done + 1,
            state.verify_total
        );
    }
    if !detail.is_empty() {
        ui.label(detail);
    }

    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("キャンセル").clicked() {
            *close = true;
        }
    });
}

fn draw_done_phase(ui: &mut egui::Ui, state: &EditingAddonInstallState, close: &mut bool) {
    ui.colored_label(
        egui::Color32::from_rgb(120, 200, 120),
        "✓ 編集用追加ファイルを導入しました",
    );
    ui.add_space(4.0);
    if state.font_count > 0 {
        ui.label(format!(
            "フォント {} 書体が利用可能になりました。",
            state.font_count
        ));
    } else {
        ui.label("フォントと被写体分離モデルが利用可能になりました。");
    }
    if !state.subject_model.is_empty() {
        ui.label(format!("被写体分離モデル: {}", state.subject_model));
    }
    ui.separator();
    if ui.button("閉じる").clicked() {
        *close = true;
    }
}

fn draw_error_phase(ui: &mut egui::Ui, message: &str, close: &mut bool, retry: &mut bool) {
    ui.colored_label(
        egui::Color32::from_rgb(220, 100, 100),
        "✗ ダウンロードに失敗しました",
    );
    ui.add_space(4.0);
    ui.label(message);
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("再試行").clicked() {
            *retry = true;
        }
        if ui.button("閉じる").clicked() {
            *close = true;
        }
    });
}

#[cfg(test)]
mod footprint_tests {
    use super::*;
    use crate::ai::model_footprint::{FootprintKey, assert_test_table_rendered};

    #[test]
    fn model_footprint_editing_addon_confirmation_reads_shared_table() {
        assert_test_table_rendered(
            FootprintKey::Model(crate::ai::ModelKind::InpaintMiGan),
            |ui| {
                let _ = draw_confirm_phase(ui, &mut EditingAddonInstallState::new(), &mut false);
            },
        );
    }

    #[test]
    fn model_footprint_editing_confirmation_keeps_actions_visible_on_small_viewports() {
        use egui_kittest::kittest::Queryable;
        for size in [egui::vec2(1093.0, 614.0), egui::vec2(546.5, 307.0)] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(size)
                .build_ui_state(
                    |root, (state, declined, layout)| {
                        editing_addon_window(root.ctx()).show(root.ctx(), |ui| {
                            ui.spacing_mut().item_spacing.y = 10.0;
                            *layout = Some(scroll_layout::ScrollLayout::from_output(
                                &draw_confirm_phase(ui, state, declined),
                            ));
                        });
                    },
                    (
                        EditingAddonInstallState::new(),
                        false,
                        None::<scroll_layout::ScrollLayout>,
                    ),
                );
            harness.run();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for label in ["ダウンロード", "今はしない"] {
                assert!(
                    screen.contains_rect(harness.get_by_label(label).rect()),
                    "{size:?}: {label}"
                );
            }
            if size.y < 400.0 {
                let before = harness.state().2.unwrap();
                before.assert_height(scroll_layout::HeightExpectation::Scrolls, screen, 1.0);
                harness
                    .input_mut()
                    .events
                    .push(egui::Event::PointerMoved(before.inner.center()));
                harness.input_mut().events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -3000.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
                harness.run_steps(30);
                harness
                    .state()
                    .2
                    .unwrap()
                    .assert_scrolled_to_end(before, 1.0);
            }
            // Declining is pure UI; never activate the network/download path.
            harness.get_by_label("今はしない").click();
            harness.run();
            assert!(harness.state().1);
            assert!(harness.state().0.handle.is_none());
        }
    }
}

#[cfg(test)]
mod confirmation_input_tests {
    use super::*;

    #[test]
    fn addon_confirmation_app_handler_phase_table() {
        for phase in [
            EditingAddonPhase::Confirm,
            EditingAddonPhase::Running,
            EditingAddonPhase::Done,
            EditingAddonPhase::Error("failure".into()),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let mut state = EditingAddonInstallState::new();
            state.phase = phase;
            let blocking = state.modal_open();
            app.editing_addon_install_state = Some(state);
            crate::ui_dialogs::preferences::addon_confirmation_test_support::assert_input_boundary(
                app,
                App::show_editing_addon_dialog,
                |app| {
                    app.editing_addon_install_state
                        .as_ref()
                        .is_some_and(|state| state.modal_open())
                },
                blocking,
            );
        }
    }
}

#[cfg(test)]
pub(super) fn draw_footer_regression_fixture(ctx: &egui::Context) {
    let _ = editing_addon_window(ctx).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;
        draw_confirm_phase(ui, &mut EditingAddonInstallState::new(), &mut false);
    });
}
