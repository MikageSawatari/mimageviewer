//! 音楽ビデオエディタの共通ホストと開発用の診断。
//!
//! 正本: `docs/music-video-export-plan.md`。各 increment のブリーフは `docs/brief-musicvideo-*.md`。

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use musicvideo_core::Assets;

mod app;
mod decode;
mod export;
mod mp4;
mod persistence;
mod playback;
mod project;
mod project_file;
mod resource_blobs;
mod startup;

#[cfg(test)]
#[path = "../../../tests/support/gpu_test_group.rs"]
mod test_gpu_group;

/// 開発用 bin の入口。診断の本体とテストは共通ホストに置く。
pub fn run_dev() {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    if command.as_deref() == Some("--export-mp4") {
        if let Err(error) = mp4::run_dev_export(args) {
            eprintln!("MP4 の書き出しに失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--benchmark") {
        let frames = args
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(600);
        let Some(font) = project::load_default_font() else {
            eprintln!("ベンチマークに必要な Windows 日本語フォントが見つかりません");
            std::process::exit(1);
        };
        if let Err(error) = export::run_benchmark(frames, &font) {
            eprintln!("ベンチマークに失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--sample-frame") {
        let output = args
            .next()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target/musicvideo-p2a-sample.png"));
        let Some(font) = project::load_default_font() else {
            eprintln!("サンプル描画に必要な Windows 日本語フォントが見つかりません");
            std::process::exit(1);
        };
        if let Err(error) = export::render_sample_frame(&output, &font) {
            eprintln!("サンプル描画に失敗しました: {error}");
            std::process::exit(1);
        }
        println!("サンプル画像を書き出しました: {}", output.display());
        return;
    }
    if command.as_deref() == Some("--lyrics-sample") {
        let output = args
            .next()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target/musicvideo-lyrics-sample.png"));
        let Some(font) = project::load_default_font() else {
            eprintln!("歌詞サンプルに必要な Windows 日本語フォントが見つかりません");
            std::process::exit(1);
        };
        if let Err(error) = export::render_lyrics_sample(&output, &font) {
            eprintln!("歌詞サンプル描画に失敗しました: {error}");
            std::process::exit(1);
        }
        println!("歌詞サンプル画像を書き出しました: {}", output.display());
        return;
    }
    if command.as_deref() == Some("--preview-benchmark") {
        let frames = args
            .next()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(300);
        if let Err(error) = run_preview_benchmark(frames) {
            eprintln!("プレビューベンチマークに失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--keyboard-distribution") {
        if let Err(error) = export::run_keyboard_distribution() {
            eprintln!("鍵盤点灯分布の測定に失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--stationary-note-response") {
        if let Err(error) = export::run_stationary_note_response() {
            eprintln!("定常正弦波応答の測定に失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--kick-envelope-response") {
        if let Err(error) = export::run_kick_envelope_response() {
            eprintln!("キック追従特性の測定に失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--project-modulator-response") {
        let Some(path) = args.next().map(PathBuf::from) else {
            eprintln!("--project-modulator-response には project.mivmv.json のパスが必要です");
            std::process::exit(2);
        };
        if let Err(error) = export::run_project_modulator_response(&path) {
            eprintln!("実素材のモジュレータ測定に失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--project-text-drag-diagnostic") {
        let Some(path) = args.next().map(PathBuf::from) else {
            eprintln!("--project-text-drag-diagnostic には project.mivmv.json のパスが必要です");
            std::process::exit(2);
        };
        if let Err(error) = export::run_project_text_drag_diagnostic(&path) {
            eprintln!("実素材のテキスト診断に失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    if command.as_deref() == Some("--project-image-zoom-sample") {
        let Some(path) = args.next().map(PathBuf::from) else {
            eprintln!("--project-image-zoom-sample には project.mivmv.json のパスが必要です");
            std::process::exit(2);
        };
        let output = args
            .next()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target/musicvideo-image-zoom"));
        if let Err(error) = export::render_project_image_zoom_sample(&path, &output) {
            eprintln!("実素材の画像拡大サンプルに失敗しました: {error}");
            std::process::exit(1);
        }
        return;
    }
    run();
}

fn run_preview_benchmark(frames: usize) -> Result<(), String> {
    let (services, _worker_guard) = persistence::Persistence::start(None)
        .map_err(|error| format!("診断ワーカーを開始できません: {error}"))?;
    let font = project::load_default_font();
    let assets = project::create_assets(font.as_ref())?;
    assets.insert_image(
        musicvideo_core::ImageId::new(project::BACKGROUND_ID),
        project::synthetic_background(3000, 1687),
    );
    let options = eframe::NativeOptions {
        // Preserve the pre-0.38 timer dispatch order for native windows.
        dispatch_timers_before_paint: false,
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 820.0]),
        ..Default::default()
    };
    #[cfg(test)]
    crate::test_gpu_group::assert_gpu_test_group();
    eframe::run_native(
        "mIV 音楽ビデオ ラボ — プレビュー計測",
        options,
        Box::new(move |creation| {
            project::setup_egui(&creation.egui_ctx, font.as_ref());
            let mut app = app::MusicVideoLabApp::new_preview_benchmark(assets, frames)?;
            app.configure_startup(
                startup::StartupArgs::default(),
                Arc::new(startup::RuntimeAdmission::Ready { _lease: None }),
                Some(services),
                None,
                &creation.egui_ctx,
            );
            Ok(Box::new(app))
        }),
    )
    .map_err(|error| error.to_string())
}

/// 製品の入口。診断引数は開発用 bin だけが扱う。
pub fn run() {
    // run_gui reports failure before its writer's final drain.
    let _ = run_gui();
}

fn create_gui_assets(
    font: Option<&project::FontData>,
    diagnostics: Option<&std::sync::mpsc::Sender<persistence::Command>>,
) -> Arc<Assets> {
    project::create_assets(font).unwrap_or_else(|error| {
        persistence::log(
            diagnostics,
            mimageviewer_safe_log::safe_format!("フォントを読み込めません: {error}"),
        );
        Arc::new(Assets::default())
    })
}

fn report_gui_result(
    result: &eframe::Result,
    diagnostics: Option<&std::sync::mpsc::Sender<persistence::Command>>,
) {
    if let Err(error) = result {
        persistence::log(
            diagnostics,
            mimageviewer_safe_log::safe_format!("音楽ビデオエディタを起動できません: {error}"),
        );
    }
}

fn run_gui() -> eframe::Result {
    // Acquire before creating the native window or starting document work.
    let runtime = Arc::new(startup::RuntimeAdmission::acquire(
        mimageviewer::pin_companion_runtime,
    ));
    // The outer owner outlives run_native and the final persistence drain.
    let gui_runtime = Arc::clone(&runtime);
    let args = match std::env::current_dir() {
        Ok(cwd) => startup::parse_args(std::env::args_os().skip(1), &cwd),
        Err(error) => startup::StartupArgs {
            error: Some(format!("現在のフォルダーを取得できません: {error}")),
            ..Default::default()
        },
    };
    let services = persistence::Persistence::start(args.data_dir.clone());
    let (services, _worker_guard, service_error) = match services {
        Ok((services, guard)) => (Some(services), Some(guard), None),
        Err(error) => (
            None,
            None,
            Some(format!("診断ワーカーを開始できません: {error}")),
        ),
    };
    let previous_hook = std::panic::take_hook();
    let diagnostic_tx = services.as_ref().map(|p| p.tx.clone());
    if let Some(services) = &services {
        std::panic::set_hook(Box::new(persistence::panic_hook(services.tx.clone())));
        let _ = services.tx.send(persistence::Command::Log(
            mimageviewer_safe_log::safe_format!("音楽ビデオエディタを起動します"),
        ));
    }
    let font = project::load_default_font();
    let assets = create_gui_assets(font.as_ref(), diagnostic_tx.as_ref());
    let options = eframe::NativeOptions {
        // Preserve the pre-0.38 timer dispatch order for native windows.
        dispatch_timers_before_paint: false,
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 820.0]),
        ..Default::default()
    };
    #[cfg(test)]
    crate::test_gpu_group::assert_gpu_test_group();
    let result = eframe::run_native(
        "mIV 音楽ビデオ ラボ",
        options,
        Box::new(move |creation| {
            project::setup_egui(&creation.egui_ctx, font.as_ref());
            let mut app = app::MusicVideoLabApp::new(assets);
            app.configure_startup(
                args,
                gui_runtime,
                services,
                service_error,
                &creation.egui_ctx,
            );
            Ok(Box::new(app))
        }),
    );
    report_gui_result(&result, diagnostic_tx.as_ref());
    std::panic::set_hook(previous_hook);
    result
}
