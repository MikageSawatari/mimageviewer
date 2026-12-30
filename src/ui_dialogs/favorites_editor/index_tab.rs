use super::{widgets::*, *};

const TRAY_HELP: &str = "アプリケーションを終了するとファイルの変更監視も停止します。終了する代わりにタスクトレイに常駐すると、起動がスムーズになります。";
const TRAY_LABEL: &str =
    "アプリを閉じる代わりに、タスクトレイに常駐する (タスクトレイアイコンから終了できます)";
const PAUSE_LABEL: &str =
    "常駐中はインデックス更新を一時停止する (他アプリの I/O 負荷を抑えたいときに)";
const PAUSE_HELP: &str = "ON にすると、ウィンドウを閉じてトレイに入った後は\n初回スキャンも notify-rs 経由の更新も行いません。\nウィンドウを開くと自動で再開し、溜まっていた変更を\n順次処理します。OFF でも常駐中は I/O 並列度が\n自動で 1 に絞られるので、他アプリへの影響は抑えられます。";
const ETA_HELP: &str = "進行中インデクサ全体の残り時間と処理速度。\n残り時間は最も時間がかかる索引のもの (並列実行)、速度は全索引の合計。";
const RECONCILE_HELP: &str = "起動直後に走る reconciliation の所要時間。\nTantivy writer 競合を避けるため同期実行。通常 < 100ms。";

const IO_PERMITS_HELP: &str =
    "環境設定「インデクサの速度プロファイル」で変更可。\n1=省電力 / 2=標準 / 4=高速";

pub(super) fn draw_index_tab(
    ui: &mut egui::Ui,
    app: &mut App,
    data: &EditorData,
    dirty: &mut bool,
) {
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("index_and_tray")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            draw_tray(ui, app, dirty);
            draw_startup(ui, app, data, dirty);
            draw_sizes(ui, app, data);
            draw_activity(ui, data);
        });
}

fn draw_tray(ui: &mut egui::Ui, app: &mut App, dirty: &mut bool) {
    heading(ui, "常駐");
    ui.label(egui::RichText::new(TRAY_HELP).size(DETAIL_TEXT).weak());
    let tray_before = app.settings.minimize_to_tray_on_close;
    if ui
        .checkbox(&mut app.settings.minimize_to_tray_on_close, TRAY_LABEL)
        .changed()
    {
        *dirty = true;
        if !tray_before && app.settings.minimize_to_tray_on_close {
            app.show_tray_enabled_notice = true;
        }
    }
    ui.indent("tray_pause", |ui| {
        use crate::startup_registration::Status;
        let status = app.startup_registration.status();
        let busy = app.startup_registration.busy();
        let mut checked = matches!(status, Status::On);
        let reason = match status {
            Status::Unavailable(reason) => Some(reason.clone()),
            _ if busy => Some("起動時の登録を確認・変更しています。".into()),
            _ if !app.settings.minimize_to_tray_on_close => Some("先にタスクトレイ常駐を ON にしてください。".into()),
            _ => None,
        };
        let mut help = "窓を出さずに始めます。トレイアイコンから開けます。\n常駐中はインデックス更新を一時停止する設定が ON の時は、窓を開くまで索引の更新が止まります。\nWindows の「スタートアップ アプリ」で OFF にすると、そちらの設定が優先されます。".to_owned();
        if matches!(status, Status::Other) {
            help.push_str("\n別の mIV が登録されています。ON にするとこの mIV に変更します。");
        }
        let response = ui.add_enabled(reason.is_none(), egui::Checkbox::new(&mut checked, "Windows の起動時に、トレイに常駐して始める"))
            .on_hover_text(help);
        let response = if let Some(reason) = reason { response.on_disabled_hover_text(reason) } else { response };
        if response.changed() {
            app.startup_registration.set(checked);
        }
        let pause =
            egui::Checkbox::new(&mut app.settings.pause_indexer_while_minimized, PAUSE_LABEL);
        if ui
            .add_enabled(app.settings.minimize_to_tray_on_close, pause)
            .on_hover_text(PAUSE_HELP)
            .changed()
        {
            *dirty = true;
        }
    });
}

fn draw_startup(ui: &mut egui::Ui, app: &mut App, data: &EditorData, dirty: &mut bool) {
    ui.add_space(8.0);
    heading(ui, "起動時の確認");
    ui.horizontal_wrapped(|ui| {
        let skip = &mut app.settings.skip_offline_change_scan;
        if crate::ui_helpers::draw_offline_change_scan_setting(ui, skip).changed() {
            *dirty = true;
        }
    });
    // The button has its own row; the explanation above can wrap to any length.
    let row = fixed_row(ui, 27.0);
    let mut diagnostics = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("startup_diag")
            .max_rect(row)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    diagnostics.set_clip_rect(row.intersect(ui.clip_rect()));
    if crate::ui_helpers::draw_index_full_check_button(&mut diagnostics).clicked() {
        app.request_index_full_check();
    }
    if let Some(diag) = data.startup_diag {
        diagnostics.add_space(12.0);
        for (value, help) in [
            (
                format!("起動時の整合性チェック: {} ms", diag.reconciliation_ms),
                RECONCILE_HELP,
            ),
            (format!("I/O 並列度: {}", diag.io_permits), IO_PERMITS_HELP),
        ] {
            diagnostics
                .weak(egui::RichText::new(value).size(DETAIL_TEXT))
                .on_hover_text(help);
        }
    }
}

fn draw_sizes(ui: &mut egui::Ui, app: &App, data: &EditorData) {
    ui.add_space(8.0);
    heading(ui, "検索の索引");
    let key = |action| {
        app.keymap
            .ui_chord_label(action)
            .map(|key| format!(" ({key})"))
            .unwrap_or_default()
    };
    let container_help = format!(
        "コンテナ索引のディスク使用量 (WAL/SHM 込み) と総件数。\n\
         お気に入り配下のフォルダ / ZIP / PDF を名前で横断検索{}。",
        key(crate::keymap::KeyAction::GlobalFavSearch)
    );
    let item_help = format!(
        "アイテム索引のディスク使用量 (WAL/SHM 込み)。\n\
         お気に入り配下の画像 / PDF / 動画を、\
         ファイル名・タグ・EXIF・AI プロンプト等で横断検索{}。",
        key(crate::keymap::KeyAction::GlobalMetadataSearch)
    );
    let item_size = format!(
        "{} + {}",
        format_bytes(data.sizes.fts_meta_db),
        format_bytes(data.sizes.fts_index_dir)
    );
    egui::Grid::new("index_sizes")
        .num_columns(3)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for (name, size, count, help) in [
                (
                    "コンテナ索引",
                    format_bytes(data.sizes.name_index_db),
                    data.name_total,
                    container_help,
                ),
                ("アイテム索引", item_size, data.meta_total, item_help),
            ] {
                ui.label(name);
                ui.label(size).on_hover_text(&help);
                ui.weak(format!("{} 件", format_count(count)))
                    .on_hover_text(&help);
                ui.end_row();
            }
        });
    if let (Some(summary), Some(progress)) = (&data.similar_summary, &data.similar_progress) {
        draw_similar_index_summary(ui, summary, progress);
    }
}

fn draw_activity(ui: &mut egui::Ui, data: &EditorData) {
    ui.add_space(8.0);
    heading(ui, "いまの作業");
    if let Some(eta) = &data.total_eta {
        ui.weak(eta).on_hover_text(ETA_HELP);
    }
    if data.reconciling || data.active.is_empty() {
        ui.weak(data.footer());
    }
    for (name, message) in &data.active {
        draw_background_indexer_activity_row(ui, name, message);
    }
    // The active row of the similar index is the last one, directly above its counts.
    if let Some(progress) = &data.similar_progress {
        draw_similar_index_current_failures(ui, progress);
    }
}
