//! Real-file fixtures feed the same completion handler used by the book worker.
use super::*;
use crate::books::{BookOpIntent, BookOpResult, BookPathMapping, BookStoreSummary};

fn mapping(from: &Path, to: &Path) -> BookPathMapping {
    BookPathMapping {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
    }
}

fn key(path: &Path) -> String {
    crate::adjustment_db::normalize_path(path)
}

fn seed(app: &mut App, path: &Path, position: f64, watched: bool, track: usize) {
    let key = key(path);
    app.settings.video_resume_positions.insert(
        key.clone(),
        crate::settings::VideoResumePosition::Media(position),
    );
    if watched {
        app.settings.video_watched_to_end.insert(key.clone());
    }
    app.settings.video_audio_track_choices.insert(
        key,
        crate::video::SavedAudioTrackChoice {
            stream_index: track,
            codec: "aac".into(),
            language: None,
            channels: Some(2),
            title: None,
        },
    );
}

fn position(app: &App, path: &Path) -> Option<f64> {
    app.settings
        .video_resume_positions
        .get(&key(path))
        .map(|value| *value.stored_secs())
}

fn complete(app: &mut App, result: BookOpResult) {
    assert!(!app.complete_book_op_result(
        &egui::Context::default(),
        Ok(result),
        &BookOpIntent::SourceMutation,
        None,
    ));
}

#[test]
fn book_video_completion_reorder_swaps_all_memory_without_mixing_images_or_unchanged_video() {
    let mut app = setup_app_for_test();
    let folder = app.tmp.path().join("mixed-book");
    std::fs::create_dir(&folder).unwrap();
    let a = folder.join("0001_a.mp4");
    let b = folder.join("0002_b.mp4");
    let image = folder.join("0003_image.jpg");
    let image_to = folder.join("0004_image.jpg");
    let unchanged = folder.join("0005_still.mkv");
    for path in [&a, &b, &image, &unchanged] {
        std::fs::write(path, path.file_name().unwrap().to_string_lossy().as_bytes()).unwrap();
    }
    seed(&mut app, &a, 11.0, true, 1);
    seed(&mut app, &b, 22.0, false, 2);
    seed(&mut app, &image, 33.0, true, 3);
    seed(&mut app, &unchanged, 44.0, true, 4);
    #[cfg(windows)]
    for path in [&a, &b, &image, &unchanged] {
        app.video_resume_thumb_last_request.insert(key(path), 10);
    }
    let staging = folder.join("swap.tmp");
    std::fs::rename(&a, &staging).unwrap();
    std::fs::rename(&b, &a).unwrap();
    std::fs::rename(&staging, &b).unwrap();
    std::fs::rename(&image, &image_to).unwrap();
    complete(
        &mut app,
        BookOpResult::Reordered {
            folder,
            count: 4,
            hidden_pages: 0,
            edit_moves: vec![
                mapping(&a, &b),
                mapping(&b, &a),
                mapping(&image, &image_to),
                mapping(&unchanged, &unchanged),
            ],
            bookmark_migration_journal_id: None,
            metadata: BookStoreSummary::default(),
        },
    );
    assert_eq!(position(&app, &a), Some(22.0));
    assert_eq!(position(&app, &b), Some(11.0));
    assert!(!app.settings.video_watched_to_end.contains(&key(&a)));
    assert!(app.settings.video_watched_to_end.contains(&key(&b)));
    assert_eq!(
        app.settings.video_audio_track_choices[&key(&a)].stream_index,
        2
    );
    assert_eq!(
        app.settings.video_audio_track_choices[&key(&b)].stream_index,
        1
    );
    assert_eq!(position(&app, &image), Some(33.0));
    assert_eq!(position(&app, &image_to), None);
    assert_eq!(position(&app, &unchanged), Some(44.0));
    #[cfg(windows)]
    {
        assert!(!app.video_resume_thumb_last_request.contains_key(&key(&a)));
        assert!(!app.video_resume_thumb_last_request.contains_key(&key(&b)));
        assert!(
            app.video_resume_thumb_last_request
                .contains_key(&key(&image))
        );
        assert!(
            app.video_resume_thumb_last_request
                .contains_key(&key(&unchanged))
        );
    }
}

#[test]
fn book_video_completion_move_clears_stale_destination_and_copy_starts_empty() {
    for kind in [
        crate::books::BookTransferKind::Move,
        crate::books::BookTransferKind::Copy,
    ] {
        let mut app = setup_app_for_test();
        let source_folder = app.tmp.path().join("source");
        let target_folder = app.tmp.path().join("target");
        std::fs::create_dir(&source_folder).unwrap();
        std::fs::create_dir(&target_folder).unwrap();
        let source = source_folder.join("0001_page.mp4");
        let target = target_folder.join("0001_page.mp4");
        std::fs::write(&source, b"video page").unwrap();
        seed(&mut app, &source, 12.0, true, 1);
        seed(&mut app, &target, 99.0, true, 9);
        let (edit_moves, edit_copies) = match kind {
            crate::books::BookTransferKind::Move => {
                std::fs::rename(&source, &target).unwrap();
                (vec![mapping(&source, &target)], vec![])
            }
            crate::books::BookTransferKind::Copy => {
                std::fs::copy(&source, &target).unwrap();
                (vec![], vec![mapping(&source, &target)])
            }
        };
        complete(
            &mut app,
            BookOpResult::Transfer(crate::books::BookTransferSummary {
                source_folder,
                target_book_name: "target".into(),
                target_folder,
                pages: 1,
                hidden_pages: 0,
                kind,
                source_entries: vec![],
                edit_moves,
                edit_copies,
                bookmark_migration_journal_id: None,
                metadata: BookStoreSummary::default(),
            }),
        );
        if kind == crate::books::BookTransferKind::Move {
            assert_eq!(position(&app, &source), None);
            assert_eq!(position(&app, &target), Some(12.0));
            assert_eq!(
                app.settings.video_audio_track_choices[&key(&target)].stream_index,
                1
            );
        } else {
            assert_eq!(position(&app, &source), Some(12.0));
            assert_eq!(position(&app, &target), None);
            assert!(
                !app.settings
                    .video_audio_track_choices
                    .contains_key(&key(&target))
            );
            assert!(!app.settings.video_watched_to_end.contains(&key(&target)));
        }
    }
}

#[test]
fn book_video_completion_rename_uses_worker_video_children() {
    let mut app = setup_app_for_test();
    let old_root = app.tmp.path().join("old-book");
    let new_root = app.tmp.path().join("new-book");
    std::fs::create_dir(&old_root).unwrap();
    let old_video = old_root.join("0001_clip.mp4");
    let new_video = new_root.join("0001_clip.mp4");
    let old_image = old_root.join("0002_still.jpg");
    std::fs::write(&old_video, b"video").unwrap();
    std::fs::write(&old_image, b"image").unwrap();
    seed(&mut app, &old_video, 18.0, true, 2);
    seed(&mut app, &old_image, 20.0, true, 3);
    std::fs::rename(&old_root, &new_root).unwrap();
    complete(
        &mut app,
        BookOpResult::Renamed {
            parking: None,
            old_name: "old-book".into(),
            new_name: "new-book".into(),
            source_folder: old_root.clone(),
            target_folder: new_root.clone(),
            edit_moves: vec![mapping(&old_root, &new_root)],
            video_moves: vec![mapping(&old_video, &new_video)],
            bookmark_migration_journal_id: None,
            metadata: BookStoreSummary::default(),
        },
    );
    assert_eq!(position(&app, &old_video), None);
    assert_eq!(position(&app, &new_video), Some(18.0));
    assert!(app.settings.video_watched_to_end.contains(&key(&new_video)));
    assert_eq!(
        app.settings.video_audio_track_choices[&key(&new_video)].stream_index,
        2
    );
    assert_eq!(position(&app, &old_image), Some(20.0));
}

#[test]
fn book_video_completion_delete_and_undo_purge_successful_paths_only() {
    for undo in [false, true] {
        let mut app = setup_app_for_test();
        let folder = app.tmp.path().join("delete-book");
        let neighbor = app.tmp.path().join("delete-book-neighbor.mp4");
        std::fs::create_dir(&folder).unwrap();
        let video = folder.join("0001_clip.mp4");
        std::fs::write(&video, b"video").unwrap();
        seed(&mut app, &video, 18.0, true, 2);
        seed(&mut app, &neighbor, 24.0, true, 3);
        std::fs::remove_file(&video).unwrap();
        let result = if undo {
            BookOpResult::UndoAppend(crate::book_append_undo::BookAppendUndoResult {
                book_name: "delete-book".into(),
                folder,
                succeeded: vec![video.clone()],
                failed: vec![],
                purge_errors: vec![],
                store_mutations: Default::default(),
            })
        } else {
            std::fs::remove_dir(&folder).unwrap();
            BookOpResult::Deleted {
                name: "delete-book".into(),
                path: folder,
                video_paths: vec![video.clone()],
                purge_deferred: false,
                purged_pdf_password_paths: Vec::new(),
                metadata: BookStoreSummary::default(),
            }
        };
        complete(&mut app, result);
        assert_eq!(position(&app, &video), None);
        assert!(!app.settings.video_watched_to_end.contains(&key(&video)));
        assert!(
            !app.settings
                .video_audio_track_choices
                .contains_key(&key(&video))
        );
        assert_eq!(position(&app, &neighbor), Some(24.0));
    }
}

#[cfg(windows)]
#[test]
fn book_video_completion_closes_only_changed_video_parked_contexts() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let folder = app.tmp.path().join("parked-book");
    std::fs::create_dir(&folder).unwrap();
    let video = folder.join("0001_video.mp4");
    let video_to = folder.join("0004_video.mp4");
    let unchanged = folder.join("0002_unchanged.mp4");
    let image = folder.join("0003_image.jpg");
    let image_to = folder.join("0005_image.jpg");
    app.settings.detached_viewer_enabled = true;
    for (id, path, item) in [
        (61, &video, GridItem::Video(video.clone())),
        (62, &unchanged, GridItem::Video(unchanged.clone())),
        (63, &image, GridItem::Image(image.clone())),
    ] {
        std::fs::write(path, b"parked page").unwrap();
        let texture = ctx.load_texture(
            format!("book-video-parked-{id}"),
            egui::ColorImage::new([1, 1], vec![egui::Color32::BLACK]),
            egui::TextureOptions::LINEAR,
        );
        app.detached_image_windows
            .push(DetachedImageWindowSnapshot {
                mirror_x: false,
                id,
                display: crate::gpu_lanczos::FullscreenPaintResource::direct(texture).into(),
                title: "parked page".into(),
                location_display: String::new(),
                location_full_path: String::new(),
                image_dims: None,
                rotation: crate::rotation_db::Rotation::None,
                zoom_pan: None,
                automatic_initial_view: None,
                free_rotation: 0.0,
                image_rect_norm: egui::Rect::from_min_max(
                    egui::pos2(0.0, 0.0),
                    egui::pos2(1.0, 1.0),
                ),
                image_content_bbox: None,
                image_underlay: DetachedImageWindowUnderlay::Solid(egui::Color32::BLACK),
                frozen_continuous_pages: Vec::new(),
                reopen_descriptor: None,
                reopen_sync_stamp: None,
                reopen_collection_root: None,
                activation_ready_frame: 0,
                activation_armed: true,
                focused_last_frame: false,
                initial_placement_applied: true,
            });
        app.build_window_context_for_test(id, move |context| {
            context.items = vec![item];
            context.fullscreen_idx = Some(0);
            context.viewer_presentation = ViewerPresentation::DetachedWindow;
            context.detached_viewer_independent_active = true;
            context.set_detached_window_binding_for_test(Some(id));
        });
        app.transition_detached_window_state(id, DetachedWindowState::ParkedLive, "test_setup");
    }
    std::fs::rename(&video, &video_to).unwrap();
    std::fs::rename(&image, &image_to).unwrap();
    complete(
        &mut app,
        BookOpResult::Reordered {
            folder,
            count: 3,
            hidden_pages: 0,
            // The planner treats a case alias of an unchanged parent as no rename.
            edit_moves: vec![
                mapping(&video, &video_to),
                mapping(
                    &PathBuf::from(unchanged.to_string_lossy().to_uppercase()),
                    &unchanged,
                ),
                mapping(&image, &image_to),
            ],
            bookmark_migration_journal_id: None,
            metadata: BookStoreSummary::default(),
        },
    );
    assert!(app.detached_window_manager.runtime(61).is_none());
    assert_eq!(
        app.detached_image_windows
            .iter()
            .map(|window| window.id)
            .collect::<Vec<_>>(),
        [62, 63],
    );
    assert!(app.locate_window_context(62).is_some());
    assert!(app.locate_window_context(63).is_some());
}

#[test]
fn book_video_completion_empty_source_replaces_stale_destination_memory() {
    let mut positions = HashMap::from([("destination".to_owned(), 99)]);
    remap_book_video_memory(&mut positions, &[("source".into(), "destination".into())]);
    assert!(positions.is_empty());
}

#[cfg(windows)]
#[test]
fn book_video_completion_delete_and_undo_preserve_image_viewers() {
    for undo in [false, true] {
        for (mixed, active_video) in [(false, false), (true, false), (true, true)] {
            let mut app = setup_app_for_test();
            let ctx = egui::Context::default();
            let folder = app.tmp.path().join("viewer-book");
            std::fs::create_dir(&folder).unwrap();
            let image = folder.join("0001_image.jpg");
            let video = folder.join("0002_video.mp4");
            std::fs::write(&image, b"image").unwrap();
            let mut removed = vec![image.clone()];
            let mut video_paths = Vec::new();
            if mixed {
                std::fs::write(&video, b"video").unwrap();
                removed.push(video.clone());
                video_paths.push(video.clone());
            }
            app.settings.detached_viewer_enabled = true;
            let active_item = if active_video {
                GridItem::Video(video.clone())
            } else {
                GridItem::Image(image.clone())
            };
            let source = if active_video {
                DetachedSource::Video
            } else {
                DetachedSource::Image
            };
            let active = app.build_active_context_for_test(Some(81), source, |viewer| {
                viewer.items = vec![active_item];
                viewer.fullscreen_idx = Some(0);
                viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
                viewer.detached_viewer_independent_active = true;
            });
            let parked_image = app.push_window_context_for_test(&ctx, 82, |viewer| {
                viewer.items = vec![GridItem::Image(image.clone())];
                viewer.fullscreen_idx = Some(0);
                viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
                viewer.detached_viewer_independent_active = true;
            });
            if mixed {
                app.push_window_context_for_test(&ctx, 83, |viewer| {
                    viewer.items = vec![GridItem::Video(video.clone())];
                    viewer.fullscreen_idx = Some(0);
                    viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
                    viewer.detached_viewer_independent_active = true;
                });
                app.transition_detached_window_state(
                    83,
                    DetachedWindowState::ParkedLive,
                    "test_setup",
                );
            }
            for path in &removed {
                std::fs::remove_file(path).unwrap();
            }
            let result = if undo {
                BookOpResult::UndoAppend(crate::book_append_undo::BookAppendUndoResult {
                    book_name: "viewer-book".into(),
                    folder,
                    succeeded: removed,
                    failed: vec![],
                    purge_errors: vec![],
                    store_mutations: Default::default(),
                })
            } else {
                std::fs::remove_dir(&folder).unwrap();
                BookOpResult::Deleted {
                    name: "viewer-book".into(),
                    path: folder,
                    video_paths,
                    purge_deferred: false,
                    purged_pdf_password_paths: Vec::new(),
                    metadata: BookStoreSummary::default(),
                }
            };
            complete(&mut app, result);
            assert_eq!(
                app.active_viewer_context_id(),
                (!active_video).then_some(active),
                "undo={undo}, mixed={mixed}, active_video={active_video}",
            );
            assert_eq!(
                app.locate_window_context(82).map(|(id, _)| id),
                Some(parked_image),
            );
            assert_eq!(
                app.detached_image_windows
                    .iter()
                    .map(|window| window.id)
                    .collect::<Vec<_>>(),
                [82],
                "undo={undo}, mixed={mixed}, active_video={active_video}",
            );
            assert!(app.locate_window_context(83).is_none());
        }
    }
}

#[test]
fn book_video_completion_case_only_book_rename_retains_playback_memory() {
    let mut app = setup_app_for_test();
    let old_root = app.tmp.path().join("case-book");
    let new_root = app.tmp.path().join("CASE-BOOK");
    std::fs::create_dir(&old_root).unwrap();
    let old_video = old_root.join("0001_clip.mp4");
    let new_video = new_root.join("0001_clip.mp4");
    std::fs::write(&old_video, b"video").unwrap();
    seed(&mut app, &old_video, 18.0, true, 2);
    assert_eq!(key(&old_video), key(&new_video));
    #[cfg(windows)]
    app.video_resume_thumb_last_request
        .insert(key(&old_video), 10);
    std::fs::rename(&old_root, &new_root).unwrap();
    complete(
        &mut app,
        BookOpResult::Renamed {
            parking: None,
            old_name: "case-book".into(),
            new_name: "CASE-BOOK".into(),
            source_folder: old_root.clone(),
            target_folder: new_root.clone(),
            edit_moves: vec![mapping(&old_root, &new_root)],
            video_moves: vec![mapping(&old_video, &new_video)],
            bookmark_migration_journal_id: None,
            metadata: BookStoreSummary::default(),
        },
    );
    assert_eq!(position(&app, &new_video), Some(18.0));
    assert!(app.settings.video_watched_to_end.contains(&key(&new_video)));
    assert_eq!(
        app.settings.video_audio_track_choices[&key(&new_video)].stream_index,
        2,
    );
    #[cfg(windows)]
    assert_eq!(
        app.video_resume_thumb_last_request.get(&key(&new_video)),
        Some(&10),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppendCompletionKind {
    User,
    LoopAnim,
    Flipbook,
}

/// Exercise raw-file Append and both export envelopes with stale state left by
/// an externally removed page. All files and the configured shelf are disposable.
fn append_reused_video_memory_fixture(kind: AppendCompletionKind) {
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("append-books");
    let folder = root.join("target");
    let other_folder = root.join("other");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&other_folder).unwrap();
    app.settings.book_root = Some(root.clone());
    app.book_shelf.snapshot = Some(crate::book_order::read_snapshot(&root).unwrap());

    let existing = folder.join("0001_existing.mp4");
    let replaced = folder.join("0002_clip.mp4");
    let other = other_folder.join("0002_clip.mp4");
    let source = app.tmp.path().join("clip.mp4");
    for path in [&existing, &replaced, &other, &source] {
        std::fs::write(path, b"video").unwrap();
        seed(&mut app, path, 23.0, true, 3);
    }
    // External removal leaves the in-memory records, then Append reuses the name.
    std::fs::remove_file(&replaced).unwrap();
    std::fs::write(&source, b"different new video").unwrap();
    let target = app.reserve_book_export("target".into()).unwrap();
    if kind == AppendCompletionKind::User {
        let BookOpIntent::Append { origin, .. } = &mut app.book_op_pending.as_mut().unwrap().intent
        else {
            panic!("Append reservation expected");
        };
        *origin = crate::books::BookAppendOrigin::User;
    }
    let result = if kind != AppendCompletionKind::User {
        let summary = crate::books::append_exported_file(
            crate::data_dir::get(),
            root,
            "target".into(),
            source.clone(),
            "clip.mp4".into(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(summary.created_videos.len(), 1);
        assert_eq!(summary.created_videos[0].to, replaced);
        assert!(summary.edit_copies.is_empty());
        assert!(summary.semantic_copies.is_empty());
        if kind == AppendCompletionKind::Flipbook {
            let (applied, _rx) = mpsc::channel();
            BookOpResult::FlipbookExport {
                append: Some(Box::new(summary)),
                outcome: crate::flipbook::export_worker::FlipbookExportOutcome::Published(
                    crate::depth_export::DepthExportSummary {
                        output: replaced.clone(),
                        bytes: Some(5),
                        skipped: false,
                    },
                ),
                applied,
            }
        } else {
            let (applied, _rx) = mpsc::channel();
            BookOpResult::LoopAnimExport {
                append: Some(Box::new(summary)),
                outcome: crate::loop_anim::export::LoopAnimExportOutcome::Published {
                    path: replaced.clone(),
                    bytes: Some(5),
                    recipe: crate::loop_anim::export::RecipeSave::Saved {
                        effects: Default::default(),
                    },
                },
                applied,
            }
        }
    } else {
        let second_source = app.tmp.path().join("tail.mkv");
        let second_target = folder.join("0003_tail.mkv");
        std::fs::write(&second_source, b"second video").unwrap();
        seed(&mut app, &second_target, 45.0, true, 4);
        let result = crate::books::append_pages_at(
            crate::data_dir::get(),
            root,
            "target".into(),
            vec![
                crate::books::BookPageSource::File {
                    src: source.clone(),
                    original_name: "clip.mp4".into(),
                },
                crate::books::BookPageSource::File {
                    src: second_source,
                    original_name: "tail.mkv".into(),
                },
            ],
        )
        .unwrap();
        let BookOpResult::Append(summary) = &result else {
            panic!("Append result expected");
        };
        assert_eq!(summary.created_videos.len(), 2);
        assert_eq!(summary.created_videos[0].to, replaced);
        assert_eq!(summary.created_videos[1].to, second_target);
        assert!(summary.edit_copies.is_empty());
        assert!(summary.semantic_copies.is_empty());
        result
    };
    target.tx.send(Ok(result)).unwrap();
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.book_op_pending.is_some() {
        app.poll_book_op_pending(&ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let mut cleared = vec![replaced.clone()];
    if kind == AppendCompletionKind::User {
        cleared.push(folder.join("0003_tail.mkv"));
    }
    for path in cleared {
        assert!(path.is_file());
        assert_eq!(position(&app, &path), None);
        assert!(!app.settings.video_watched_to_end.contains(&key(&path)));
        assert!(
            !app.settings
                .video_audio_track_choices
                .contains_key(&key(&path))
        );
    }
    for path in [&existing, &other, &source] {
        assert_eq!(position(&app, path), Some(23.0));
        assert!(app.settings.video_watched_to_end.contains(&key(path)));
        assert_eq!(
            app.settings.video_audio_track_choices[&key(path)].stream_index,
            3
        );
    }
}

#[test]
fn book_video_completion_append_clears_reused_names_and_preserves_other_book() {
    append_reused_video_memory_fixture(AppendCompletionKind::User);
}

#[test]
fn book_video_completion_loop_anim_export_clears_reused_names_and_preserves_other_book() {
    append_reused_video_memory_fixture(AppendCompletionKind::LoopAnim);
}

#[test]
fn book_video_completion_flipbook_export_clears_reused_names_and_preserves_other_book() {
    append_reused_video_memory_fixture(AppendCompletionKind::Flipbook);
}
