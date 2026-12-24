//! Headless tests of destination editing, modal input, and terminal outcomes.
use super::*;
use crate::flipbook::export_model::{ExportDestination, FlipbookOverwrite, FrameExportMetadata};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

struct Fixture {
    session: Option<Session>,
    options: ExportOptions,
    now: Instant,
    closes: Vec<Option<FlipbookCloseReason>>,
    passes: Vec<(u64, bool)>,
}

fn harness() -> Harness<'static, Fixture> {
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .build_ui_state(
            |ui, fixture: &mut Fixture| {
                let session = fixture.session.get_or_insert_with(|| {
                    let mut session = ready_session_for_test(ui.ctx(), 3, fixture.now);
                    open(&mut session, fixture.now);
                    session
                });
                fixture.closes.push(ui_flipbook(
                    ui.ctx(),
                    session,
                    fixture.now,
                    [0; 3],
                    0,
                    1,
                    &mut fixture.options,
                ));
                fixture
                    .passes
                    .push((ui.ctx().cumulative_frame_nr(), ui.ctx().will_discard()));
            },
            Fixture {
                session: None,
                options: ExportOptions::default(),
                now: Instant::now(),
                closes: Vec::new(),
                passes: Vec::new(),
            },
        );
    harness.run_steps(4);
    harness
}

fn operation<'a>(harness: &'a Harness<'_, Fixture>) -> &'a Operation {
    harness
        .state()
        .session
        .as_ref()
        .unwrap()
        .export
        .as_ref()
        .unwrap()
}

fn operation_mut<'a>(harness: &'a mut Harness<'_, Fixture>) -> &'a mut Operation {
    harness
        .state_mut()
        .session
        .as_mut()
        .unwrap()
        .export
        .as_mut()
        .unwrap()
}

fn click(harness: &mut Harness<'_, Fixture>, label: &str) {
    let pos = harness.get_by_label(label).rect().center();
    harness.hover_at(pos);
    harness.run_steps(2);
    harness.input_mut().events = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    harness.run_steps(2);
}

fn source() -> FrameExportMetadata {
    FrameExportMetadata {
        visible_source_path: PathBuf::from("originals").join("source.zip"),
        filename: "first-image".into(),
        dirname: "source".into(),
        source_ext: "png".into(),
    }
}

fn switch_format(harness: &mut Harness<'_, Fixture>, label: &str) {
    use crate::test_ui::scroll_layout::ScrollLayout;
    let layout = harness.ctx.data(|data| {
        data.get_temp::<ScrollLayout>(egui::Id::unique("flipbook_export_scroll_layout"))
            .unwrap()
    });
    let target = harness.get_by_label(label).rect();
    scroll_body(harness, layout.inner.center().y - target.center().y);
    let inner = harness.ctx.data(|data| {
        data.get_temp::<ScrollLayout>(egui::Id::unique("flipbook_export_scroll_layout"))
            .unwrap()
            .inner
    });
    assert!(inner.contains(harness.get_by_label(label).rect().center()));
    click(harness, label);
    scroll_body(harness, 20000.0);
}

fn scroll_body(harness: &mut Harness<'_, Fixture>, delta: f32) {
    use crate::test_ui::scroll_layout::ScrollLayout;
    let inner = harness.ctx.data(|data| {
        data.get_temp::<ScrollLayout>(egui::Id::unique("flipbook_export_scroll_layout"))
            .unwrap()
            .inner
    });
    harness.hover_at(inner.center());
    // A touch gesture applies the requested displacement without wheel smoothing.
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::Vec2::ZERO,
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Start,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, delta),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(12);
}

fn replace_template(harness: &mut Harness<'_, Fixture>, text: &str) {
    focus_template(harness);
    harness.input_mut().events = vec![
        egui::Event::Key {
            key: egui::Key::A,
            physical_key: Some(egui::Key::A),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        },
        egui::Event::Key {
            key: egui::Key::Backspace,
            physical_key: Some(egui::Key::Backspace),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::Text(text.to_owned()),
    ];
    harness.run_steps(3);
}

#[test]
fn flipbook_export_format_switch_preserves_templates_and_updates_field_example_and_validation() {
    let _input = crate::key_input::lock_test_input();
    let mut harness = harness();
    std::sync::Arc::make_mut(&mut harness.state_mut().session.as_mut().unwrap().specs)[0]
        .export
        .filename = "01".into();
    harness.run_steps(3);
    let field_value = |h: &Harness<'_, Fixture>| {
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
            .accesskit_node()
            .value()
            .unwrap()
    };
    assert_eq!(field_value(&harness), "<filename>_flipbook");
    harness.get_by_label("例: 01_flipbook.mp4");
    switch_format(&mut harness, "GIF");
    assert_eq!(harness.state().options.format, ExportFormat::Gif);
    assert_eq!(field_value(&harness), "<filename>_flipbook_gif");
    harness.get_by_label("例: 01_flipbook_gif.gif");

    replace_template(&mut harness, "gif_<filename>_<date>");
    let gif_example = format!(
        "例: {}.gif",
        harness.state().session.as_ref().unwrap().specs[0]
            .export
            .source_naming()
            .preview_stem("gif_<filename>_<date>")
    );
    harness.get_by_label(&gif_example);
    harness.get_by_label("<date> / <time> は書き出し時に決まります");
    switch_format(&mut harness, "MP4");
    assert_eq!(field_value(&harness), "<filename>_flipbook");
    harness.get_by_label("例: 01_flipbook.mp4");
    assert!(
        harness
            .query_by_label("<date> / <time> は書き出し時に決まります")
            .is_none()
    );
    replace_template(&mut harness, "");
    harness.get_by_label("ファイル名を入力してください");
    assert!(
        harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );

    switch_format(&mut harness, "GIF");
    assert_eq!(field_value(&harness), "gif_<filename>_<date>");
    harness.get_by_label(&gif_example);
    assert!(
        harness
            .query_by_label("ファイル名を入力してください")
            .is_none()
    );
    assert!(
        !harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );
    replace_template(&mut harness, "");
    harness.get_by_label("ファイル名を入力してください");
    assert!(
        harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );

    switch_format(&mut harness, "MP4");
    assert_eq!(field_value(&harness), "");
    harness.get_by_label("ファイル名を入力してください");
    replace_template(&mut harness, "mp4_<filename>");
    harness.get_by_label("例: mp4_01.mp4");
    assert!(
        !harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );
    switch_format(&mut harness, "GIF");
    assert_eq!(field_value(&harness), "");
    harness.get_by_label("ファイル名を入力してください");
    assert!(harness.state().closes.iter().all(Option::is_none));
}

#[test]
fn flipbook_export_template_undo_and_redo_are_isolated_per_format() {
    let _input = crate::key_input::lock_test_input();
    let mut harness = harness();
    replace_template(&mut harness, "edited_mp4_<filename>");
    assert_eq!(
        harness.state().options.mp4_template,
        "edited_mp4_<filename>"
    );
    switch_format(&mut harness, "GIF");
    focus_template(&mut harness);
    for key in [egui::Key::Z, egui::Key::Y] {
        template_command(&mut harness, key);
        assert_eq!(
            harness.state().options.gif_template,
            "<filename>_flipbook_gif"
        );
        assert_eq!(
            harness.state().options.mp4_template,
            "edited_mp4_<filename>"
        );
        assert_eq!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
                .accesskit_node()
                .value(),
            Some("<filename>_flipbook_gif".into())
        );
    }
    switch_format(&mut harness, "MP4");
    focus_template(&mut harness);
    template_command(&mut harness, egui::Key::Z);
    assert_eq!(harness.state().options.mp4_template, "<filename>_flipbook");
    assert_eq!(
        harness.state().options.gif_template,
        "<filename>_flipbook_gif"
    );
    template_command(&mut harness, egui::Key::Y);
    assert_eq!(
        harness.state().options.mp4_template,
        "edited_mp4_<filename>"
    );
    assert_eq!(
        harness.state().options.gif_template,
        "<filename>_flipbook_gif"
    );
}

fn template_command(harness: &mut Harness<'_, Fixture>, key: egui::Key) {
    harness.input_mut().events = [true, false]
        .into_iter()
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        })
        .collect();
    harness.run_steps(2);
}

#[test]
fn flipbook_export_format_switch_repaints_field_example_and_validation_in_one_output_frame() {
    use crate::test_ui::scroll_layout::ScrollLayout;
    let _input = crate::key_input::lock_test_input();
    let mut harness = harness();
    let mp4_template = "mp4_<filename>_<date>";
    harness.state_mut().options.mp4_template = mp4_template.into();
    harness.state_mut().options.gif_template.clear();
    harness.run_steps(3);
    let metadata = &harness.state().session.as_ref().unwrap().specs[0].export;
    let mp4_example = format!(
        "例: {}.mp4",
        metadata.source_naming().preview_stem(mp4_template)
    );
    let gif_example = format!("例: {}.gif", metadata.source_naming().preview_stem(""));
    harness.get_by_label(&mp4_example);
    harness.get_by_label("<date> / <time> は書き出し時に決まります");
    let inner = harness.ctx.data(|data| {
        data.get_temp::<ScrollLayout>(egui::Id::unique("flipbook_export_scroll_layout"))
            .unwrap()
            .inner
    });
    // Reveal the format row at the bottom while keeping the name field in view.
    let target = harness.get_by_label("GIF").rect();
    scroll_body(
        &mut harness,
        (inner.bottom() - target.bottom() - 4.0).min(0.0),
    );
    let pos = harness.get_by_label("GIF").rect().center();
    harness.hover_at(pos);
    harness.run_steps(2);
    harness.state_mut().passes.clear();
    harness.input_mut().events = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    harness.step(); // Exactly one output frame, including its discarded first pass.
    let passes = &harness.state().passes;
    assert_eq!(passes.len(), 2);
    assert_eq!(passes[0].0, passes[1].0);
    assert!(passes[0].1);
    assert!(!passes[1].1);
    assert_eq!(harness.state().options.format, ExportFormat::Gif);
    let field = harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名");
    assert_eq!(field.accesskit_node().value(), Some(String::new()));
    let inner = harness.ctx.data(|data| {
        data.get_temp::<ScrollLayout>(egui::Id::unique("flipbook_export_scroll_layout"))
            .unwrap()
            .inner
    });
    assert!(inner.contains_rect(field.rect()));
    assert!(inner.contains_rect(harness.get_by_label(&gif_example).rect()));
    assert!(harness.query_by_label(&mp4_example).is_none());
    assert!(
        harness
            .query_by_label("<date> / <time> は書き出し時に決まります")
            .is_none()
    );
    harness.get_by_label("ファイル名を入力してください");
    assert!(
        harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.state().closes.iter().all(Option::is_none));
}

#[test]
fn flipbook_export_gif_settings_small_screen_snapshot() {
    let mut harness = harness();
    crate::os_theme::apply_resolved(&harness.ctx, crate::os_theme::ResolvedTheme::Light);
    harness.state_mut().options.format = ExportFormat::Gif;
    harness.run_steps(4);
    harness.get_by_label("例: frame_0_flipbook_gif.gif");
    let bounds = harness.ctx.content_rect();
    for label in ["Close window", "書き出す", "キャンセル"] {
        assert!(bounds.contains_rect(harness.get_by_label(label).rect()));
    }
    harness.snapshot("flipbook_export_gif_settings_small_screen");
}

#[test]
fn flipbook_export_destination_rows_and_overwrite_descriptions_follow_image_export() {
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, options: &mut ExportOptions| {
                destination_ui::draw(ui, options, &mut None, &source(), &Default::default());
                ui.label("形式");
            },
            ExportOptions::default(),
        );
    harness.run_steps(3);
    let labels = [
        "出力先とファイル名",
        "フォルダ",
        "サブフォルダ (空なら元のフォルダの直下)",
        "ファイル名",
        "同じ名前があるとき",
        "形式",
    ];
    let centers: Vec<_> = labels
        .iter()
        .map(|label| {
            harness
                .get_all_by_label(label)
                .map(|node| node.rect().center().y)
                .reduce(f32::min)
                .unwrap()
        })
        .collect();
    assert!(centers.windows(2).all(|pair| pair[0] < pair[1]));
    let row =
        ["フォルダ", "元と同じフォルダ", "本"].map(|label| harness.get_by_label(label).rect());
    assert!(
        row.windows(2).all(|pair| pair[0].right() < pair[1].left()
            && (pair[0].center().y - pair[1].center().y).abs() <= 1.0),
        "the destination choices share one row: {row:?}"
    );
    harness.get_by_label("保存先: originals");
    harness.get_by_label("例: first-image_flipbook.mp4");
    for (label, policy, explanation) in [
        (
            "連番",
            FlipbookOverwrite::Rename,
            "同名のファイルは上書きせず、末尾に連番を付けます。",
        ),
        (
            "スキップ",
            FlipbookOverwrite::Skip,
            "既にあるファイルは読み込まずにスキップします。",
        ),
        (
            "上書き",
            FlipbookOverwrite::Replace,
            "上書きしたファイルは元に戻せません。今回の元ファイルは上書きしません。",
        ),
    ] {
        harness.get_by_label(label).click();
        harness.run_steps(2);
        assert_eq!(harness.state().overwrite, policy);
        harness.get_by_label(explanation);
    }
    harness.get_by_label("フォルダ").click();
    harness.run_steps(2);
    assert!(
        matches!(&harness.state().destination, ExportDestination::Folder { path } if path.as_os_str().is_empty())
    );
    assert!(harness.get_all_by_label("保存先").next().is_some());
    harness.get_by_label("変更...");
    assert!(harness.query_by_label("保存先: originals").is_none());
    harness.get_by_label("元と同じフォルダ").click();
    harness.run_steps(2);
    assert_eq!(harness.state().destination, ExportDestination::default());
}

#[test]
fn flipbook_export_destination_and_example_follow_first_retained_file_zip_and_pdf() {
    for (source, visible_path) in [
        (
            CompositeSource::File {
                path: PathBuf::from("images").join("second.png"),
            },
            PathBuf::from("images").join("second.png"),
        ),
        (
            CompositeSource::ZipEntry {
                zip_path: PathBuf::from("cache").join("converted.zip"),
                entry_name: "second.png".into(),
            },
            PathBuf::from("archives").join("original.rar"),
        ),
        (
            CompositeSource::PdfPage {
                pdf_path: PathBuf::from("cache").join("converted.pdf"),
                page_num: 1,
                password: None,
            },
            PathBuf::from("ebooks").join("original.epub"),
        ),
    ] {
        let mut harness = harness();
        *harness.state_mut().options.template_mut() =
            "<dirname>_<filename>_<ext>_<num>.<ext>".into();
        let metadata = FrameExportMetadata::new(
            &source,
            visible_path.clone(),
            "retained".into(),
            "book".into(),
        );
        let now = harness.state().now;
        let session = harness.state_mut().session.as_mut().unwrap();
        let mut specs = session.specs.to_vec();
        specs[1].source = source;
        specs[1].export = metadata.clone();
        session.specs = specs[1..].to_vec().into();
        session.frames.remove(0);
        session.export = None;
        open(session, now);
        harness.run_steps(3);
        harness.get_by_label(&format!(
            "保存先: {}",
            visible_path.parent().unwrap().display()
        ));
        harness.get_by_label(&format!(
            "例: {}.mp4",
            metadata
                .source_naming()
                .preview_stem(harness.state().options.template())
        ));
        assert!(harness.query_by_label("例: frame_0_flipbook.mp4").is_none());
    }
}

#[test]
fn flipbook_export_bookshelf_destination_is_rejected_until_an_outside_folder_is_selected() {
    let mut harness = harness();
    let session = harness.state_mut().session.as_mut().unwrap();
    std::sync::Arc::make_mut(&mut session.specs)[0]
        .export
        .visible_source_path = PathBuf::from("shelf/Books/book/0001.png");
    harness.run_steps(3);
    let error = "本に入れるときは『本』を選んでください";
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0));
    for label in [error, "書き出す", "キャンセル"] {
        assert!(bounds.contains_rect(harness.get_by_label(label).rect()));
    }
    assert!(
        harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );
    click(&mut harness, "書き出す");
    assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));

    click(&mut harness, "フォルダ");
    // Apply the folder dialog result through the production handler without rfd or I/O.
    let fixture = harness.state_mut();
    fixture
        .session
        .as_mut()
        .unwrap()
        .export
        .as_mut()
        .unwrap()
        .apply_folder_selection(&mut fixture.options, Some(PathBuf::from("exports")));
    harness.run_steps(3);
    assert!(harness.query_by_label(error).is_none());
    assert!(
        !harness
            .get_by_label("書き出す")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.state().closes.iter().all(Option::is_none));
}

#[test]
fn flipbook_export_bookshelf_validation_checks_both_destination_modes() {
    let source = FrameExportMetadata {
        visible_source_path: "shelf/Books/book/0001.png".into(),
        ..source()
    };
    let root = std::path::Path::new("shelf/Books");
    let mut options = ExportOptions::default();
    assert!(
        destination_ui::validation_error(&options, None, &source, root, &Default::default())
            .is_some()
    );
    options.destination = ExportDestination::SameAsSource {
        subfolder: "not-created-yet".into(),
    };
    assert!(
        destination_ui::validation_error(&options, None, &source, root, &Default::default())
            .is_some()
    );
    for directory in ["shelf/Books", "shelf/BOOKS/book/./pages"] {
        options.destination = ExportDestination::Folder {
            path: directory.into(),
        };
        assert!(
            destination_ui::validation_error(&options, None, &source, root, &Default::default())
                .is_some()
        );
    }
    options.destination = ExportDestination::Folder {
        path: "shelf/Books/../Books2".into(),
    };
    assert!(
        destination_ui::validation_error(&options, None, &source, root, &Default::default())
            .is_none()
    );
}

#[test]
fn flipbook_export_worker_request_captures_the_current_format_template() {
    let mut app = crate::app::setup_app_for_test();
    let directory = app.tmp.path().join("exports");
    std::fs::create_dir_all(&directory).unwrap();
    let mut owner = crate::depth_export::DepthExportProcessOwner::default();
    app.depth_export_workers = Some(owner.client());
    let ctx = egui::Context::default();
    for (format, filename) in [
        (ExportFormat::Mp4, "mp4_frame_0.mp4"),
        (ExportFormat::Gif, "gif_frame_0.gif"),
    ] {
        let expected = directory.join(filename);
        std::fs::write(&expected, b"existing destination").unwrap();
        app.settings.flipbook_export_options = Some(ExportOptions {
            format,
            mp4_template: "mp4_<filename>".into(),
            gif_template: "gif_<filename>".into(),
            destination: ExportDestination::Folder {
                path: directory.clone(),
            },
            overwrite: FlipbookOverwrite::Skip,
            ..Default::default()
        });
        let now = Instant::now();
        let mut session = ready_session_for_test(&ctx, 3, now);
        open(&mut session, now);
        session.export.as_mut().unwrap().phase = Phase::ChooseOutput;
        app.save_flipbook_export(&ctx, &mut session);
        let options = app.settings.flipbook_export_options.as_mut().unwrap();
        *options.template_mut() = "changed_after_start".into();
        let op = session.export.as_mut().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while matches!(op.phase, Phase::Running { .. }) {
            let _ = op.poll();
            assert!(Instant::now() < deadline, "export must finish");
            std::thread::park_timeout(Duration::from_millis(1));
        }
        let Phase::Finished(summary, destination) = &op.phase else {
            panic!("the current format's pre-existing destination must be skipped");
        };
        assert_eq!(summary.output, expected);
        assert!(summary.skipped);
        assert_eq!(*destination, CompletionDestination::Folder);
        assert_eq!(std::fs::read(&expected).unwrap(), b"existing destination");
    }
    owner.shutdown_and_join();
}

#[test]
fn flipbook_export_start_rejects_bookshelf_destination_before_spawning_a_worker() {
    let mut app = crate::app::setup_app_for_test();
    let root = app.tmp.path().join("Books");
    app.settings.book_root = Some(root.clone());
    app.settings.flipbook_export_options = Some(ExportOptions::default());
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut session = ready_session_for_test(&ctx, 3, now);
    session.books_root = root.clone();
    std::sync::Arc::make_mut(&mut session.specs)[0]
        .export
        .visible_source_path = root.join("book/0001.png");
    open(&mut session, now);
    session.export.as_mut().unwrap().phase = Phase::ChooseOutput;
    // Preflight must use the captured Session root, not resolve Settings again.
    let other_root = app.tmp.path().join("OtherBooks");
    app.settings.book_root = Some(other_root);
    app.save_flipbook_export(&ctx, &mut session);
    assert!(matches!(
        session.export.as_ref().unwrap().phase,
        Phase::Settings { error: None }
    ));
    assert!(
        !root.exists(),
        "invalid destination must not reach worker I/O"
    );
}

#[test]
fn flipbook_export_validation_disables_save_and_keeps_error_and_footer_visible() {
    let mut harness = harness();
    for (template, destination, error) in [
        (
            "  ",
            ExportDestination::default(),
            "ファイル名を入力してください",
        ),
        (
            "name",
            ExportDestination::Folder {
                path: PathBuf::new(),
            },
            "保存先フォルダを指定してください",
        ),
    ] {
        *harness.state_mut().options.template_mut() = template.into();
        harness.state_mut().options.destination = destination;
        harness.run_steps(3);
        assert!(
            harness
                .get_by_label("書き出す")
                .accesskit_node()
                .is_disabled()
        );
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0));
        for label in [error, "書き出す", "キャンセル"] {
            assert!(bounds.contains_rect(harness.get_by_label(label).rect()));
        }
        click(&mut harness, "書き出す");
        assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));
    }
}

#[test]
fn flipbook_export_small_screen_reaches_last_setting_without_moving_footer() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
    let mut harness = harness();
    let layout = |h: &Harness<'_, Fixture>| {
        h.ctx
            .data(|data| {
                data.get_temp::<ScrollLayout>(egui::Id::unique("flipbook_export_scroll_layout"))
            })
            .unwrap()
    };
    let before = layout(&harness);
    before.assert_height(
        HeightExpectation::Scrolls,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    let footer = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "書き出す")
        .rect();
    harness.hover_at(before.inner.center());
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -20000.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(12);
    layout(&harness).assert_scrolled_to_end(before, harness.ctx.pixels_per_point());
    assert_eq!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "書き出す")
            .rect(),
        footer
    );
    let last = harness
        .get_by_label(&operation(&harness).plan(&harness.state().options).summary())
        .rect();
    assert!(layout(&harness).inner.expand(1.0).contains_rect(last));
}

#[test]
fn flipbook_export_reopening_resets_only_transient_book_destination() {
    let mut harness = harness();
    harness.state_mut().options.destination = ExportDestination::Folder {
        path: "saved-output".into(),
    };
    harness.state_mut().options.mp4_template = "custom_mp4".into();
    harness.state_mut().options.gif_template = "custom_gif".into();
    let saved = serde_json::to_value(&harness.state().options).unwrap();
    operation_mut(&mut harness).book_name = Some("作品集".into());
    let now = harness.state().now;
    let session = harness.state_mut().session.as_mut().unwrap();
    session.export = None;
    open(session, now);
    assert_eq!(operation(&harness).book_name, None);
    assert_eq!(
        serde_json::to_value(&harness.state().options).unwrap(),
        saved
    );
}

#[test]
fn flipbook_export_folder_selection_updates_only_on_some_and_returns_to_settings() {
    let mut harness = harness();
    let mut options = ExportOptions::default();
    operation_mut(&mut harness).phase = Phase::ChooseFolder { error: None };
    operation_mut(&mut harness).apply_folder_selection(&mut options, None);
    assert_eq!(options.destination, ExportDestination::default());
    assert!(matches!(
        operation(&harness).phase,
        Phase::Settings { error: None }
    ));
    let selected = PathBuf::from("chosen").join("folder");
    operation_mut(&mut harness).phase = Phase::ChooseFolder { error: None };
    operation_mut(&mut harness).apply_folder_selection(&mut options, Some(selected.clone()));
    assert_eq!(
        options.destination,
        ExportDestination::Folder { path: selected }
    );
    assert!(matches!(
        operation(&harness).phase,
        Phase::Settings { error: None }
    ));
    let expected = options.destination.clone();
    operation_mut(&mut harness).apply_folder_selection(&mut options, None);
    assert_eq!(options.destination, expected);
    operation_mut(&mut harness).phase = Phase::ChooseFolder {
        error: Some("previous failure".into()),
    };
    operation_mut(&mut harness).apply_folder_selection(&mut options, None);
    assert!(
        matches!(&operation(&harness).phase, Phase::Settings { error: Some(error) } if error == "previous failure")
    );
    click(&mut harness, "フォルダ");
    click(&mut harness, "変更...");
    assert!(matches!(
        operation(&harness).phase,
        Phase::ChooseFolder { .. }
    ));
}

fn install_controlled_job(
    harness: &mut Harness<'_, Fixture>,
    stopping: bool,
) -> (
    std::sync::mpsc::Sender<DepthExportEvent>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let (job, events, cancel) = DepthExportJob::controlled_for_test();
    if stopping {
        job.cancel();
    }
    operation_mut(harness).phase = Phase::Running {
        job: job.into(),
        completed: 0,
        total: 480,
        stopping,
        started: Instant::now(),
    };
    (events, cancel)
}

#[test]
fn flipbook_export_running_window_close_cancels_and_keeps_the_modal() {
    let mut harness = harness();
    let (_events, cancel) = install_controlled_job(&mut harness, false);
    harness.run_steps(3);
    let before = harness
        .state()
        .session
        .as_ref()
        .unwrap()
        .step(harness.state().now);
    // Pointer presses on the playback controls cannot raise them or play.
    click(&mut harness, "再生");
    let session = harness.state().session.as_ref().unwrap();
    assert_eq!(session.step(harness.state().now), before);
    assert!(matches!(session.playback, FlipbookPlayback::Paused { .. }));
    click(&mut harness, "Close window");
    assert!(cancel.load(Ordering::Relaxed));
    assert!(matches!(
        operation(&harness).phase,
        Phase::Running { stopping: true, .. }
    ));
    harness.get_by_label("キャンセルしています…");
    harness.get_by_label("Close window");
    assert_eq!(
        harness.ctx.memory(|memory| memory.top_modal_layer()),
        Some(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("flipbook_export_dialog")
        ))
    );
    assert!(harness.state().closes.iter().all(Option::is_none));
}

#[test]
fn flipbook_export_terminal_failure_cancel_disconnect_and_start_failure_return_to_settings() {
    for terminal in 0..4 {
        let mut harness = harness();
        let (events, _) = install_controlled_job(&mut harness, false);
        let notice = match terminal {
            0 => {
                events
                    .send(DepthExportEvent::Finished(Err("decode failed".into())))
                    .unwrap();
                operation_mut(&mut harness).poll().unwrap()
            }
            1 => {
                events.send(DepthExportEvent::Cancelled).unwrap();
                operation_mut(&mut harness).poll().unwrap()
            }
            2 => {
                drop(events);
                operation_mut(&mut harness).poll().unwrap()
            }
            _ => {
                let error = operation_mut(&mut harness)
                    .accept_start_result(Err("worker unavailable".into()), 480, Instant::now())
                    .unwrap();
                assert_eq!(error, "worker unavailable");
                (format!("書き出せませんでした: {error}"), true)
            }
        };
        assert_eq!(notice.1, terminal != 1);
        match &operation(&harness).phase {
            Phase::Settings { error } => assert_eq!(error.is_some(), terminal != 1),
            _ => panic!("terminal outcome must restore editable settings"),
        }
        harness.run_steps(3);
        if terminal != 1 {
            harness.get_by_label(&notice.0);
        }
        assert!(
            !harness
                .get_by_label("書き出す")
                .accesskit_node()
                .is_disabled()
        );
        click(&mut harness, "書き出す");
        assert!(matches!(operation(&harness).phase, Phase::ChooseOutput));
        assert!(harness.query_by_label(&notice.0).is_none());
    }
}

#[test]
fn flipbook_export_cancel_then_success_uses_skipped_summary_for_notice_and_finished_view() {
    for skipped in [false, true] {
        let mut harness = harness();
        let (events, cancel) = install_controlled_job(&mut harness, true);
        assert!(cancel.load(Ordering::Relaxed));
        let summary = DepthExportSummary {
            output: "existing.mp4".into(),
            bytes: Some(900_000_000),
            skipped,
        };
        let plan_summary = operation(&harness).plan(&harness.state().options).summary();
        let warnings = operation(&harness)
            .plan(&harness.state().options)
            .warnings(summary.bytes);
        events
            .send(DepthExportEvent::Finished(Ok(summary)))
            .unwrap();
        let notice = operation_mut(&mut harness).poll().unwrap();
        assert!(!notice.1);
        assert_eq!(
            notice.0,
            if skipped {
                "同じ名前のファイルがあるため、書き出しませんでした: existing.mp4"
            } else {
                "保存しました: existing.mp4"
            }
        );
        assert!(
            matches!(&operation(&harness).phase, Phase::Finished(summary, _) if summary.skipped == skipped)
        );
        harness.run_steps(3);
        harness.get_by_label("existing.mp4");
        assert_eq!(harness.query_by_label("保存しました").is_some(), !skipped);
        assert_eq!(
            harness
                .query_by_label("同じ名前のファイルがあるため、書き出しませんでした")
                .is_some(),
            skipped
        );
        assert_eq!(harness.query_by_label("900.0 MB").is_some(), !skipped);
        assert_eq!(harness.query_by_label(&plan_summary).is_some(), !skipped);
        for warning in warnings {
            assert_eq!(harness.query_by_label(warning).is_some(), !skipped);
        }
    }
}

#[test]
fn flipbook_export_held_escape_repeats_keep_settings_after_cancellation() {
    let _input = crate::key_input::lock_test_input();
    #[cfg(windows)]
    let deliveries = [(true, false), (false, true), (true, true)];
    #[cfg(not(windows))]
    let deliveries = [(true, false)];
    for modifiers in [
        egui::Modifiers::NONE,
        egui::Modifiers::SHIFT,
        egui::Modifiers::CTRL,
        egui::Modifiers::ALT,
        egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        egui::Modifiers::ALT | egui::Modifiers::SHIFT,
        egui::Modifiers::CTRL | egui::Modifiers::ALT,
        egui::Modifiers::CTRL | egui::Modifiers::ALT | egui::Modifiers::SHIFT,
    ] {
        for (egui_delivery, native_delivery) in deliveries {
            let mut harness = harness();
            let (events, cancel) = install_controlled_job(&mut harness, false);
            harness.run_steps(2);
            let escape = |repeat| egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat,
                modifiers,
            };
            if egui_delivery {
                harness.input_mut().events = vec![escape(false)];
            }
            #[cfg(windows)]
            if native_delivery {
                native_key_with_modifiers_and_repeat(egui::Key::Escape, modifiers, false);
            }
            #[cfg(not(windows))]
            let _ = native_delivery;
            harness.step();
            assert!(cancel.load(Ordering::Relaxed));
            assert!(matches!(
                operation(&harness).phase,
                Phase::Running { stopping: true, .. }
            ));
            events.send(DepthExportEvent::Cancelled).unwrap();
            operation_mut(&mut harness).poll().unwrap();
            harness.step();
            assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));
            for _ in 0..3 {
                if egui_delivery {
                    harness.input_mut().events = vec![escape(true)];
                }
                #[cfg(windows)]
                if native_delivery {
                    native_key_with_modifiers_and_repeat(egui::Key::Escape, modifiers, true);
                }
                harness.step();
                assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));
                assert!(harness.state().closes.iter().all(Option::is_none));
                assert!(
                    !harness
                        .ctx
                        .input(|input| input.key_pressed(egui::Key::Escape))
                );
                #[cfg(windows)]
                assert!(!crate::key_input::pressed_key_down(
                    egui::ViewportId::ROOT,
                    |edge| edge.virtual_key == 0x1b
                ));
            }
        }
    }
}

#[cfg(windows)]
fn native_key(key: egui::Key) {
    native_key_with_modifiers(key, egui::Modifiers::NONE);
}

#[cfg(windows)]
fn native_key_with_modifiers(key: egui::Key, modifiers: egui::Modifiers) {
    native_key_with_modifiers_and_repeat(key, modifiers, false);
}

#[cfg(windows)]
fn native_key_with_modifiers_and_repeat(key: egui::Key, modifiers: egui::Modifiers, repeat: bool) {
    let virtual_key = crate::keymap::KeyName::from_egui(key).unwrap().to_vk();
    let edge = |extended| crate::key_input::KeyEdge {
        operation_id: crate::key_input::KeyOperationId::unassigned(),
        source_hwnd: 0,
        source_viewport: egui::ViewportId::ROOT,
        virtual_key,
        scan_code: 0,
        extended,
        pressed: true,
        repeat,
        ctrl: modifiers.ctrl,
        shift: modifiers.shift,
        alt: modifiers.alt,
    };
    let mut edges = vec![edge(false)];
    if key == egui::Key::Enter {
        edges.push(edge(true));
    }
    crate::key_input::set_test_routed_frame(edges);
}

fn press(harness: &mut Harness<'_, Fixture>, key: egui::Key, native: bool) {
    #[cfg(windows)]
    if native {
        native_key(key);
    }
    #[cfg(not(windows))]
    let _ = native;
    harness.key_press(key);
    harness.run_steps(2);
    #[cfg(windows)]
    crate::key_input::set_test_routed_frame(Vec::new());
}

fn focus_template(harness: &mut Harness<'_, Fixture>) {
    let id = template_field_id(harness.state().options.format);
    harness.ctx.memory_mut(|memory| memory.request_focus(id));
    harness.run_steps(2);
    assert!(harness.ctx.memory(|memory| memory.has_focus(id)));
}

#[test]
fn flipbook_export_window_context_popup_stays_above_window_and_accepts_selection() {
    let _input = crate::key_input::lock_test_input();
    let mut harness = harness();
    let field_id = template_field_id(harness.state().options.format);
    let pos = harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "ファイル名")
        .rect()
        .center();
    harness.hover_at(pos);
    harness.run_steps(2);
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.run_steps(3);
    let popup = egui::Popup::current_open_id_for(&harness.ctx, egui::ViewportId::ROOT)
        .expect("the export field must open its context popup");
    let selection = harness.get_by_label("すべて選択").rect().center();
    assert_eq!(
        harness.ctx.layer_id_at(selection),
        Some(egui::LayerId::new(egui::Order::Foreground, popup))
    );
    click(&mut harness, "すべて選択");
    assert!(!egui::Popup::is_any_open(&harness.ctx));
    let text = harness.state().options.template();
    let state = egui::TextEdit::load_state(&harness.ctx, field_id).unwrap();
    let range = state.cursor.char_range().unwrap().sorted_cursors();
    assert_eq!(range[0].index, egui::text::CharIndex(0));
    assert_eq!(range[1].index, egui::text::CharIndex(text.chars().count()));
    assert!(harness.ctx.memory(|memory| memory.has_focus(field_id)));
    assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));
    assert!(harness.state().closes.iter().all(Option::is_none));
}

#[test]
fn flipbook_export_focused_save_and_text_enter_never_start_export() {
    let _input = crate::key_input::lock_test_input();
    for native in [false, true] {
        for label in ["書き出す", "ファイル名"] {
            for modifiers in [
                egui::Modifiers::NONE,
                egui::Modifiers::SHIFT,
                egui::Modifiers::CTRL,
                egui::Modifiers::ALT,
            ] {
                let mut harness = harness();
                if label == "ファイル名" {
                    focus_template(&mut harness);
                } else {
                    harness.get_by_label(label).focus();
                    harness.run_steps(2);
                }
                #[cfg(windows)]
                if native {
                    native_key_with_modifiers(egui::Key::Enter, modifiers);
                }
                harness.input_mut().events = vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: Some(egui::Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers,
                }];
                harness.run_steps(2);
                #[cfg(windows)]
                crate::key_input::set_test_routed_frame(Vec::new());
                assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));
                assert!(harness.state().closes.iter().all(Option::is_none));
            }
        }
    }
}

#[test]
fn flipbook_export_template_editing_retains_navigation_space_and_backspace_with_native_twins() {
    let _input = crate::key_input::lock_test_input();
    for native in [false, true] {
        let mut harness = harness();
        *harness.state_mut().options.template_mut() = "abcd".into();
        harness.run_steps(2);
        focus_template(&mut harness);
        let before = harness
            .state()
            .session
            .as_ref()
            .unwrap()
            .step(harness.state().now);
        press(&mut harness, egui::Key::Home, native);
        #[cfg(windows)]
        if native {
            native_key(egui::Key::Space);
        }
        harness.key_press(egui::Key::Space);
        harness.event(egui::Event::Text(" ".into()));
        harness.run_steps(2);
        #[cfg(windows)]
        crate::key_input::set_test_routed_frame(Vec::new());
        assert_eq!(harness.state().options.template(), " abcd");
        press(&mut harness, egui::Key::ArrowRight, native);
        press(&mut harness, egui::Key::Backspace, native);
        assert_eq!(harness.state().options.template(), " bcd");
        press(&mut harness, egui::Key::End, native);
        press(&mut harness, egui::Key::ArrowLeft, native);
        harness.event(egui::Event::Text("Z".into()));
        harness.run_steps(2);
        assert_eq!(harness.state().options.template(), " bcZd");
        assert_eq!(
            harness
                .state()
                .session
                .as_ref()
                .unwrap()
                .step(harness.state().now),
            before
        );
        assert!(matches!(
            harness.state().session.as_ref().unwrap().playback,
            FlipbookPlayback::Paused { .. }
        ));
        assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));
        assert!(harness.state().closes.iter().all(Option::is_none));
    }
}

#[test]
fn flipbook_export_composing_escape_and_enter_preserve_settings_and_playback() {
    let _input = crate::key_input::lock_test_input();
    for native in [false, true] {
        for key in [egui::Key::Escape, egui::Key::Enter] {
            let mut harness = harness();
            focus_template(&mut harness);
            harness.event(egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "編集中".into(),
                active_range_chars: None,
            }));
            harness.run_steps(1);
            assert!(crate::ime_focus::ime_input_active(&harness.ctx));
            press(&mut harness, key, native);
            assert!(matches!(operation(&harness).phase, Phase::Settings { .. }));
            assert!(harness.state().closes.iter().all(Option::is_none));
            assert!(matches!(
                harness.state().session.as_ref().unwrap().playback,
                FlipbookPlayback::Paused { .. }
            ));
        }
    }
}
