//! §1.1004: first decisions are faster; settled geometry keeps its existing gates.
use super::*;
use crate::auto_aspect::{AutoAspectListingKey, AutoAspectState};
use crate::auto_aspect_cache::AutoAspectCacheEntry;
use crate::settings::ThumbAspect;

fn fixture(total: usize) -> AppTestEnvForTest {
    let mut env = setup_app_for_test();
    let app = &mut env.app;
    app.settings.thumb_aspect_auto = true;
    // No persistent folder value participates in these state-transition tests.
    app.current_folder = None;
    app.items = (0..total)
        .map(|idx| GridItem::Image(env.tmp.path().join(format!("{idx}.png"))))
        .collect();
    app.image_metas = vec![Some((1, 2)); total];
    app.thumbnails = vec![ThumbnailState::Pending; total];
    app.last_input_at = None;
    app.reset_auto_aspect_with_seed(None);
    env
}

fn add_samples(app: &mut App, indices: std::ops::Range<usize>, ratio: f32) {
    app.auto_aspect
        .samples
        .extend(indices.map(|idx| (idx, ratio)));
}

fn loaded_thumbnail(ctx: &egui::Context) -> ThumbnailState {
    ThumbnailState::loaded_raster(
        ctx.load_texture(
            "auto-aspect-terminal",
            egui::ColorImage::filled([2, 3], egui::Color32::WHITE),
            Default::default(),
        ),
        crate::thumb_loader::ThumbLoadOrigin::FinalCache,
        false,
        3,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((2, 3)),
        None,
    )
}

fn finish_all_thumbnails(app: &mut App) {
    app.thumbnails
        .fill(loaded_thumbnail(&egui::Context::default()));
}

fn install_ordinary_listing(app: &mut App, folder: &Path) {
    app.start_loading_items(
        folder.to_path_buf(),
        (0..10)
            .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
            .collect(),
        vec![Some((1, 2)); 10],
        (0..10).map(|idx| format!("{idx}.png")).collect(),
        Vec::new(),
        None,
    );
    app.finish_page_identity_preparation_for_test();
}

fn age_streak(app: &mut App, age: Duration) {
    let (candidate, _, count) = app.auto_aspect.streak.expect("active candidate streak");
    app.auto_aspect.streak = Some((candidate, Instant::now() - age, count));
}

fn first_decision_by_samples(app: &mut App) {
    assert_eq!(crate::auto_aspect::min_samples_for(app.items.len()), 24);
    add_samples(app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    let (candidate, _, count) = app.auto_aspect.streak.unwrap();
    assert_eq!((candidate, count), (ThumbAspect::Portrait2x3, 24));

    add_samples(app, 24..26, 1.5);
    // Keep the duration branch below threshold while testing sample growth.
    age_streak(app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None, "+2 is insufficient");
    assert_eq!(app.auto_aspect.streak.unwrap().2, 24);

    add_samples(app, 26..28, 1.5);
    age_streak(app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_pre_generation_input_all_samples_decide_on_first_call() {
    let mut app = fixture(10);
    let input = Instant::now();
    app.last_input_at = Some(input);
    app.reset_auto_aspect_with_seed(None);
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);
    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_post_generation_input_keeps_idle_guard_before_streak() {
    let mut app = fixture(10);
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);
    let now = Instant::now();
    app.auto_aspect.generation_started_at = Some(now - Duration::from_millis(10));
    app.last_input_at = Some(now);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert!(app.auto_aspect.streak.is_none());

    app.auto_aspect.generation_started_at = Some(now - Duration::from_secs(2));
    app.last_input_at = Some(now - Duration::from_millis(510));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_input_at_generation_start_is_not_post_generation_input() {
    let mut app = fixture(10);
    app.last_input_at = app.auto_aspect.generation_started_at;
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);

    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_same_listing_reload_keeps_recent_input_but_new_listing_excludes_it() {
    for known_start in [false, true] {
        for navigate in [false, true] {
            let mut app = fixture(10);
            let first = app.tmp.path().join("first");
            let second = app.tmp.path().join("second");
            app.current_folder = Some(first.clone());
            app.reset_auto_aspect_with_seed(None);
            assert!(
                app.auto_aspect
                    .listing_key
                    .as_ref()
                    .unwrap()
                    .same_listing(&AutoAspectListingKey::Path(first))
            );
            let input = Instant::now();
            let old_start = known_start.then_some(input - Duration::from_secs(2));
            app.auto_aspect.generation_started_at = old_start;
            app.last_input_at = Some(input);
            add_samples(&mut app, 0..8, 1.5);
            app.auto_aspect.streak = Some((ThumbAspect::Portrait2x3, input, 8));

            if navigate {
                app.current_folder = Some(second);
            }
            app.reset_auto_aspect_with_seed(None);
            assert!(app.auto_aspect.samples.is_empty());
            assert!(app.auto_aspect.streak.is_none());
            assert_eq!(app.auto_aspect.current, None);
            assert_eq!(app.auto_aspect.switches_done, 0);
            if navigate {
                assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
            } else {
                assert_eq!(app.auto_aspect.generation_started_at, old_start);
            }
            add_samples(&mut app, 0..10, 1.5);
            finish_all_thumbnails(&mut app);
            app.maybe_apply_auto_aspect(false);

            let expected = navigate.then_some(ThumbAspect::Portrait2x3);
            assert_eq!(
                app.auto_aspect.current, expected,
                "navigate={navigate}, old_start={old_start:?}"
            );
            assert_eq!(app.auto_aspect.switches_done, u8::from(expected.is_some()));
            assert!(
                app.auto_aspect.streak.is_none(),
                "blocked input cannot start a streak"
            );
        }
    }
}

#[test]
fn auto_aspect_loading_items_preserves_reload_origin_and_renews_navigation_origin() {
    let mut app = fixture(10);
    let first = app.tmp.path().join("first");
    let second = app.tmp.path().join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.current_folder = Some(first.clone());
    app.reset_auto_aspect_with_seed(None);
    let old_start = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(old_start);
    app.last_input_at = Some(Instant::now());
    let install = |app: &mut App, folder: &Path| {
        app.start_loading_items(
            folder.to_path_buf(),
            (0..10)
                .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
                .collect(),
            vec![Some((1, 2)); 10],
            (0..10).map(|idx| format!("{idx}.png")).collect(),
            Vec::new(),
            None,
        );
        app.finish_page_identity_preparation_for_test();
    };

    // Exercise the real install -> hydration -> reset continuation, not just the reset helper.
    install(&mut app, &first);
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_start));
    // Keep this guard assertion independent of how long identity hydration took.
    app.last_input_at = Some(Instant::now());
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());

    let input = Instant::now();
    app.last_input_at = Some(input);
    install(&mut app, &second);
    assert_eq!(app.current_folder.as_deref(), Some(second.as_path()));
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_drive_list_between_visits_retires_the_old_listing_origin() {
    let mut app = fixture(10);
    let folder = app.tmp.path().join("revisited");
    std::fs::create_dir(&folder).unwrap();
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    install_ordinary_listing(&mut app, &folder);
    let key = AutoAspectListingKey::Path(folder.clone());
    assert!(
        app.auto_aspect
            .listing_key
            .as_ref()
            .unwrap()
            .same_listing(&key)
    );
    let old_started = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(old_started);

    app.install_drive_list(None, MainListInstallBoundary::UseInstallerBoundary);
    assert!(app.items_are_drive_list);
    assert!(
        app.auto_aspect.listing_key.is_none(),
        "drive install must retire the prior folder key"
    );
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_started));

    let input = Instant::now();
    app.last_input_at = Some(input);
    install_ordinary_listing(&mut app, &folder);
    assert!(
        app.auto_aspect
            .listing_key
            .as_ref()
            .unwrap()
            .same_listing(&key)
    );
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_drive_list_retires_collection_key_after_publishing_drive_surface() {
    use crate::app::top_level_grid_view::{CollectionGridIdentity, TopLevelGridSurface};
    let mut app = fixture(10);
    let id = crate::collection_store::CollectionId::new();
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity { collection_id: id }),
        None,
    );
    app.install_new_items(Vec::new(), Vec::new());
    app.reset_auto_aspect_with_seed(None);
    let root_key = AutoAspectListingKey::CollectionRoot(id);
    assert!(
        app.auto_aspect
            .listing_key
            .as_ref()
            .unwrap()
            .same_listing(&root_key)
    );
    let old_started = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(old_started);

    app.install_drive_list(None, MainListInstallBoundary::UseInstallerBoundary);
    assert!(app.items_are_drive_list);
    assert!(app.top_level_grid_view.collection_session().is_none());
    assert!(app.auto_aspect.listing_key.is_none());
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_started));

    let input = Instant::now();
    app.last_input_at = Some(input);
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity { collection_id: id }),
        None,
    );
    app.reset_auto_aspect_with_seed(None);
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
}

#[test]
fn auto_aspect_install_new_items_keeps_only_a_matching_key_without_resetting_decisions() {
    for destination in [Some("same"), Some("different"), None] {
        let mut app = fixture(10);
        let folder = app.tmp.path().join("same");
        app.current_folder = Some(folder.clone());
        app.reset_auto_aspect_with_seed(None);
        add_samples(&mut app, 0..8, 1.5);
        let now = Instant::now();
        app.auto_aspect.current = Some(ThumbAspect::Square);
        app.auto_aspect.cached_sample_gate = Some(10);
        app.auto_aspect.switches_done = 1;
        app.auto_aspect.last_switch_at = Some(now - Duration::from_secs(3));
        app.auto_aspect.streak = Some((ThumbAspect::Portrait2x3, now, 8));
        let previous = app.auto_aspect.clone();
        let generation = app.items_generation;
        app.current_folder = destination.map(|name| app.tmp.path().join(name));
        let items = app.items.clone();
        let metas = app.image_metas.clone();

        app.install_new_items(items, metas);

        assert_ne!(app.items_generation, generation);
        if destination == Some("same") {
            assert!(
                app.auto_aspect
                    .listing_key
                    .as_ref()
                    .unwrap()
                    .same_listing(&AutoAspectListingKey::Path(folder))
            );
        } else {
            assert!(app.auto_aspect.listing_key.is_none());
        }
        assert_eq!(
            app.auto_aspect.generation_started_at,
            previous.generation_started_at
        );
        assert_eq!(app.auto_aspect.items_generation, previous.items_generation);
        assert_eq!(app.auto_aspect.samples, previous.samples);
        assert_eq!(app.auto_aspect.current, previous.current);
        assert_eq!(
            app.auto_aspect.cached_sample_gate,
            previous.cached_sample_gate
        );
        assert_eq!(app.auto_aspect.switches_done, previous.switches_done);
        assert_eq!(app.auto_aspect.last_switch_at, previous.last_switch_at);
        assert_eq!(app.auto_aspect.streak, previous.streak);
    }
}

#[test]
fn auto_aspect_new_listing_resets_origin_regardless_of_location_update_order() {
    for update_before_install in [false, true] {
        let mut app = fixture(10);
        let first = app.tmp.path().join("before");
        let second = app.tmp.path().join("after");
        app.current_folder = Some(first);
        app.reset_auto_aspect_with_seed(None);
        app.auto_aspect.generation_started_at = Some(Instant::now() - Duration::from_secs(2));
        let input = Instant::now();
        app.last_input_at = Some(input);
        if update_before_install {
            app.current_folder = Some(second.clone());
        }
        app.install_new_items(
            vec![GridItem::Image(second.join("page.png"))],
            vec![Some((1, 2))],
        );
        assert_eq!(app.auto_aspect.listing_key.is_none(), update_before_install);
        app.current_folder = Some(second.clone());
        app.reset_auto_aspect_with_seed(None);
        assert!(
            app.auto_aspect
                .listing_key
                .as_ref()
                .unwrap()
                .same_listing(&AutoAspectListingKey::Path(second))
        );
        assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
        finish_all_thumbnails(&mut app);
        add_samples(&mut app, 0..1, 1.5);
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    }
}

#[test]
fn auto_aspect_snapshot_row_restore_retires_child_key_before_child_revisit() {
    let mut app = fixture(10);
    let origin = app.tmp.path().join("snapshot-origin");
    let child = app.tmp.path().join("child");
    std::fs::create_dir(&origin).unwrap();
    std::fs::create_dir(&child).unwrap();
    app.current_folder = Some(origin.clone());
    app.items = (0..10)
        .map(|idx| GridItem::Image(origin.join(format!("{idx}.png"))))
        .collect();
    app.items[0] = GridItem::Folder(child.clone());
    app.visible_indices = (0..10).collect();
    app.reset_auto_aspect_with_seed(None);
    app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
    assert!(app.is_snapshot_active());
    app.current_folder = Some(child.clone());
    app.reset_auto_aspect_with_seed(None);
    app.install_new_items(
        vec![GridItem::Image(child.join("page.png"))],
        vec![Some((1, 2))],
    );
    assert!(
        app.auto_aspect
            .listing_key
            .as_ref()
            .unwrap()
            .same_listing(&AutoAspectListingKey::Path(child.clone()))
    );
    let child_started = app.auto_aspect.generation_started_at;

    assert!(app.snapshot_return_to_list_view());
    assert_eq!(app.current_folder.as_deref(), Some(origin.as_path()));
    assert!(
        app.auto_aspect.listing_key.is_none(),
        "fixed-row restore does not carry AutoAspectState"
    );
    assert_eq!(app.auto_aspect.generation_started_at, child_started);

    let input = Instant::now();
    app.last_input_at = Some(input);
    app.current_folder = Some(child);
    app.reset_auto_aspect_with_seed(None);
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
}

#[test]
fn auto_aspect_archive_waiting_path_does_not_replace_parent_decision_identity() {
    // ZIP writes current_folder before enumeration. PDF/EPUB use the same final reset owner.
    for extension in ["zip", "pdf", "epub"] {
        let mut app = fixture(10);
        let parent = app.tmp.path().join("shelf");
        let archive = parent.join(format!("book.{extension}"));
        let parent_key = AutoAspectListingKey::Path(parent.clone());
        let archive_key = AutoAspectListingKey::Path(archive.clone());
        app.current_folder = Some(parent);
        app.reset_auto_aspect_with_seed(None);
        app.auto_aspect.generation_started_at = Some(Instant::now() - Duration::from_secs(2));
        let input = Instant::now();
        app.last_input_at = Some(input);

        // Simulate the waiting screen: no reset has happened yet, only the path changed.
        app.current_folder = Some(archive);
        assert!(
            app.auto_aspect
                .listing_key
                .as_ref()
                .unwrap()
                .same_listing(&parent_key)
        );
        assert!(
            app.auto_aspect_listing_key()
                .unwrap()
                .same_listing(&archive_key)
        );
        app.reset_auto_aspect_with_seed(None);
        assert!(
            app.auto_aspect
                .listing_key
                .as_ref()
                .unwrap()
                .same_listing(&archive_key)
        );
        assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
        finish_all_thumbnails(&mut app);
        add_samples(&mut app, 0..10, 1.5);
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert_eq!(app.auto_aspect.switches_done, 1);
    }
}

#[test]
fn auto_aspect_real_zip_open_keeps_parent_key_until_enumeration_then_starts_archive() {
    let mut app = fixture(10);
    let parent = app.tmp.path().to_path_buf();
    let archive = parent.join("aspect-book.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    for idx in 0..10 {
        zip.start_file(
            format!("page-{idx}.png"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        std::io::Write::write_all(&mut zip, b"enumeration fixture").unwrap();
    }
    zip.finish().unwrap();
    let parent_key = AutoAspectListingKey::Path(parent.clone());
    let archive_key = AutoAspectListingKey::Path(archive.clone());
    app.current_folder = Some(parent);
    app.reset_auto_aspect_with_seed(None);
    let old_started = Instant::now() - Duration::from_secs(2);
    app.auto_aspect.generation_started_at = Some(old_started);
    let input = Instant::now();
    app.last_input_at = Some(input);

    app.load_zip_as_folder(archive.clone(), StartupListIntent::ExplicitList);
    assert_eq!(app.current_folder.as_deref(), Some(archive.as_path()));
    assert!(
        app.auto_aspect
            .listing_key
            .as_ref()
            .unwrap()
            .same_listing(&parent_key)
    );
    assert_eq!(app.auto_aspect.generation_started_at, Some(old_started));
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_zip_enumerate();
        app.poll_sidecar_restore(&ctx);
        if app.zip_enumerate_pending.is_none() && !app.sidecar_restore_active() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "ZIP listing install did not settle"
        );
        std::thread::yield_now();
    }
    assert_eq!(app.items.len(), 10);
    assert!(
        app.items
            .iter()
            .all(|item| matches!(item, GridItem::ZipImage { .. }))
    );
    assert!(
        app.auto_aspect
            .listing_key
            .as_ref()
            .unwrap()
            .same_listing(&archive_key)
    );
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
    finish_all_thumbnails(&mut app);
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_unknown_listing_key_does_not_preserve_an_unrelated_origin() {
    let mut app = fixture(10);
    assert!(app.auto_aspect.listing_key.is_none());
    app.auto_aspect.generation_started_at = Some(Instant::now() - Duration::from_secs(2));
    let input = Instant::now();
    app.last_input_at = Some(input);
    app.reset_auto_aspect_with_seed(None);
    assert!(app.auto_aspect.listing_key.is_none());
    assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
}

#[test]
fn auto_aspect_listing_key_uses_logical_archive_override_and_synthetic_paths() {
    let mut app = fixture(10);
    let logical = app.tmp.path().join("book.epub");
    app.current_folder = Some(app.tmp.path().join("converted.zip"));
    app.archive_source_override = Some(logical.clone());
    app.reset_auto_aspect_with_seed(None);
    assert!(
        app.auto_aspect
            .listing_key
            .as_ref()
            .unwrap()
            .same_listing(&AutoAspectListingKey::Path(logical))
    );

    app.archive_source_override = None;
    app.current_folder = Some(crate::app::rating_view_synthetic_path());
    app.items_are_rating_view = true;
    app.reset_auto_aspect_with_seed(None);
    assert!(app.auto_aspect_cache_target_path().is_none());
    assert!(app.auto_aspect.listing_key.as_ref().unwrap().same_listing(
        &AutoAspectListingKey::Path(crate::app::rating_view_synthetic_path())
    ));
}

#[test]
fn auto_aspect_nonterminal_first_decision_uses_four_added_samples() {
    let mut app = fixture(100);
    first_decision_by_samples(&mut app);
}

#[test]
fn auto_aspect_nonterminal_first_decision_uses_200ms_without_new_samples() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_some());

    age_streak(&mut app, Duration::from_millis(210));
    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.samples.len(), 24);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_settled_decision_keeps_cooldown_750ms_eight_samples_and_two_switch_limit() {
    // Exercise both alternatives of the settled streak requirement.
    for use_duration in [false, true] {
        let mut app = fixture(100);
        first_decision_by_samples(&mut app);
        add_samples(&mut app, 28..60, 9.0 / 16.0);

        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert!(app.auto_aspect.streak.is_none(), "cooldown still blocks");

        app.auto_aspect.last_switch_at = Some(Instant::now() - Duration::from_millis(2010));
        app.maybe_apply_auto_aspect(false);
        let (candidate, _, count) = app.auto_aspect.streak.unwrap();
        assert_eq!((candidate, count), (ThumbAspect::Landscape16x9, 60));
        add_samples(&mut app, 60..64, 9.0 / 16.0);
        age_streak(&mut app, Duration::from_millis(300));
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
        assert_eq!(
            app.auto_aspect.switches_done, 1,
            "+4 and 300ms are insufficient"
        );

        if use_duration {
            age_streak(&mut app, Duration::from_millis(760));
        } else {
            add_samples(&mut app, 64..68, 9.0 / 16.0);
            age_streak(&mut app, Duration::ZERO);
        }
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Landscape16x9));
        assert_eq!(app.auto_aspect.switches_done, 2);
        assert!(app.auto_aspect.streak.is_none());

        app.auto_aspect.last_switch_at = Some(Instant::now() - Duration::from_secs(3));
        for ratio in app.auto_aspect.samples.values_mut() {
            *ratio = 1.5;
        }
        app.auto_aspect.streak = Some((
            ThumbAspect::Portrait2x3,
            Instant::now() - Duration::from_secs(1),
            24,
        ));
        // Even immediate cannot bypass the visible-switch budget.
        app.maybe_apply_auto_aspect(true);
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Landscape16x9));
        assert_eq!(app.auto_aspect.switches_done, 2);
    }
}

#[test]
fn auto_aspect_cached_restore_all_ready_still_needs_settled_streak() {
    let mut app = fixture(10);
    finish_all_thumbnails(&mut app);
    app.reset_auto_aspect_with_seed(Some(AutoAspectCacheEntry {
        aspect: ThumbAspect::Square,
        sample_count: 10,
        eligible_total: 10,
        updated_at: 0,
    }));
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert_eq!(app.auto_aspect.cached_sample_gate, Some(10));
    assert_eq!(app.auto_aspect.switches_done, 0);
    add_samples(&mut app, 0..9, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, Some(10));
    assert!(app.auto_aspect.streak.is_none());

    add_samples(&mut app, 9..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, None);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert!(
        app.auto_aspect.streak.is_some(),
        "all_ready does not bypass a restored decision"
    );

    age_streak(&mut app, Duration::from_millis(300));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    age_streak(&mut app, Duration::from_millis(760));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_cached_restore_nonterminal_still_needs_eight_added_samples() {
    let mut app = fixture(100);
    app.reset_auto_aspect_with_seed(Some(AutoAspectCacheEntry {
        aspect: ThumbAspect::Square,
        sample_count: 24,
        eligible_total: 100,
        updated_at: 0,
    }));
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.cached_sample_gate, None);
    assert_eq!(app.auto_aspect.streak.unwrap().2, 24);
    add_samples(&mut app, 24..28, 1.5);
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    add_samples(&mut app, 28..32, 1.5);
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_projected_collection_waits_for_streak_when_samples_exceed_denominator() {
    use crate::app::top_level_grid_view::{
        CollectionGridIdentity, CollectionGridInstalledPresentation, CollectionGridLoadState,
        TopLevelGridSurface,
    };
    use crate::collection_store::{
        CollectionEntryId, CollectionId, CollectionOrderMode, CollectionPreparedSnapshot,
        CollectionResolvedKind, CollectionSourcePath, CollectionSourcePreparation,
        PreparedCollectionEntry,
    };

    let mut app = fixture(14);
    for idx in 10..14 {
        app.items[idx] = GridItem::Audio(app.tmp.path().join(format!("{idx}.mp3")));
    }
    let collection_id = CollectionId::new();
    let entries = app
        .items
        .iter()
        .map(|item| {
            let path = item.drag_source_path().unwrap().to_path_buf();
            PreparedCollectionEntry {
                entry_id: CollectionEntryId::new(),
                source_key: CollectionSourcePath::from_trusted(path.clone())
                    .unwrap()
                    .key()
                    .clone(),
                source_path: path,
                availability: CollectionSourcePreparation::Available {
                    kind: if matches!(item, GridItem::Audio(_)) {
                        CollectionResolvedKind::Audio
                    } else {
                        CollectionResolvedKind::Image
                    },
                    mtime: 1,
                    file_size: Some(2),
                },
                item: item.clone(),
                display_meta: Some((1, 2)),
            }
        })
        .collect::<Vec<_>>();
    let prepared = CollectionPreparedSnapshot {
        collection_id,
        collection_revision: 1,
        collection_name: "Auto aspect".into(),
        order_mode: CollectionOrderMode::Manual,
        standard_sort: crate::settings::SortOrder::FileName,
        auto_aspect_eligible_total: 14,
        registered_total: 14,
        removable_missing: Arc::from([]),
        entries: Arc::from(entries),
    };
    // An exclusion unrelated to these rows still takes the real display-projection path.
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("unrelated".into());
    let prepared = crate::app::collection_grid::project_collection_display_snapshot(
        prepared,
        &app.settings.file_type_visibility,
    );
    assert_eq!(prepared.entries.len(), 14);
    assert_eq!(prepared.auto_aspect_eligible_total, 10);
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity { collection_id }),
        None,
    );
    let generation = app.items_generation;
    let session = app.top_level_grid_view.collection_session_mut().unwrap();
    session.accepted_revision = 1;
    session.wanted_revision = 1;
    session.installed_items_generation = Some(generation);
    session.load = CollectionGridLoadState::Ready(
        CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::new(prepared)),
    );
    assert_eq!(app.auto_aspect_eligible_total(), 10);
    let ctx = egui::Context::default();
    let loaded = loaded_thumbnail(&ctx);
    app.thumbnails[..10].fill(loaded.clone());
    add_samples(&mut app, 0..10, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(
        app.auto_aspect.current, None,
        "equal sample count is not all_ready"
    );
    assert_eq!(app.auto_aspect.streak.unwrap().2, 10);

    app.thumbnails[10..12].fill(loaded);
    add_samples(&mut app, 10..12, 1.5);
    age_streak(&mut app, Duration::ZERO);
    assert!(app.auto_aspect.samples.len() > app.auto_aspect_eligible_total());
    app.maybe_apply_auto_aspect(false);
    assert_eq!(
        app.auto_aspect.current, None,
        "extra audio samples are not all_ready"
    );
    assert_eq!(app.auto_aspect.streak.unwrap().2, 10);

    age_streak(&mut app, Duration::from_millis(210));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_terminal_thumbnails_allow_first_decision_with_failed_items() {
    let mut app = fixture(10);
    let ctx = egui::Context::default();
    let loaded = loaded_thumbnail(&ctx);
    app.thumbnails = vec![loaded; 10];
    app.thumbnails[8] = ThumbnailState::Failed;
    app.thumbnails[9] = ThumbnailState::Pending;
    add_samples(&mut app, 0..8, 1.5);
    assert_eq!(app.auto_aspect_eligible_total(), 10);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(
        app.auto_aspect.current, None,
        "one nonterminal item prevents all_ready"
    );
    assert!(app.auto_aspect.streak.is_some());

    app.thumbnails[9] = ThumbnailState::Failed;
    age_streak(&mut app, Duration::ZERO);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.samples.len(), 8);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_all_ready_keeps_minimum_sample_gate() {
    let mut app = fixture(10);
    app.thumbnails = vec![ThumbnailState::Failed; 10];
    add_samples(&mut app, 0..7, 1.5);

    app.maybe_apply_auto_aspect(false);

    assert_eq!(app.auto_aspect.current, None);
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_without_generation_reset_keeps_recent_input_guard() {
    let mut app = fixture(10);
    app.auto_aspect = AutoAspectState::default();
    assert_eq!(app.auto_aspect.generation_started_at, None);
    app.last_input_at = Some(Instant::now());
    add_samples(&mut app, 0..10, 1.5);
    finish_all_thumbnails(&mut app);

    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());

    app.last_input_at = Some(Instant::now() - Duration::from_millis(510));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
}

#[test]
fn auto_aspect_immediate_bypasses_post_generation_input_and_first_streak() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    let now = Instant::now();
    app.auto_aspect.generation_started_at = Some(now - Duration::from_millis(10));
    app.last_input_at = Some(now);

    app.maybe_apply_auto_aspect(true);

    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_first_streak_restarts_for_new_candidate_and_clears_on_hold() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.5);
    app.maybe_apply_auto_aspect(false);
    age_streak(&mut app, Duration::from_secs(1));
    // A new winner cannot reuse an old candidate's elapsed time or sample delta.
    add_samples(&mut app, 24..50, 9.0 / 16.0);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    let (candidate, _, count) = app.auto_aspect.streak.unwrap();
    assert_eq!((candidate, count), (ThumbAspect::Landscape16x9, 50));

    app.auto_aspect.samples.clear();
    add_samples(&mut app, 0..7, 1.5);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, None);
    assert!(app.auto_aspect.streak.is_none());
}

#[test]
fn auto_aspect_no_visible_change_confirmation_keeps_settled_streak_afterward() {
    let mut app = fixture(100);
    add_samples(&mut app, 0..24, 1.0);
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    assert_eq!(app.auto_aspect.switches_done, 0);
    assert_eq!(app.auto_aspect.last_switch_at, None);
    assert!(app.auto_aspect.streak.is_none());

    add_samples(&mut app, 24..50, 1.5);
    app.maybe_apply_auto_aspect(false);
    age_streak(&mut app, Duration::from_millis(300));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Square));
    age_streak(&mut app, Duration::from_millis(760));
    app.maybe_apply_auto_aspect(false);
    assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait2x3));
    assert_eq!(app.auto_aspect.switches_done, 1);
}

#[test]
fn auto_aspect_repaint_uses_first_streak_deadline_and_skips_pre_generation_input() {
    let mut app = fixture(100);
    let ctx = egui::Context::default();
    // Match the existing delayed-repaint tests: consume egui's startup repaints.
    for _ in 0..4 {
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |_| {}));
        output.drop_without_applying_deltas();
    }
    let now = Instant::now();
    app.last_input_at = Some(now - Duration::from_millis(10));
    app.auto_aspect.generation_started_at = Some(now);
    app.auto_aspect.streak = Some((ThumbAspect::Portrait2x3, now, 24));
    let output =
        crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.post_render_scroll_bookkeeping(ctx);
        }));
    let delay = output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .unwrap()
        .repaint_delay;
    assert!(
        delay > Duration::ZERO && delay <= Duration::from_millis(200),
        "delay={delay:?}"
    );
    output.drop_without_applying_deltas();

    // With no streak or cooldown, pre-generation input must not schedule a wake.
    let ctx = egui::Context::default();
    for _ in 0..4 {
        let output =
            crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |_| {}));
        output.drop_without_applying_deltas();
    }
    app.auto_aspect.streak = None;
    let output =
        crate::test_ui::headless_paint_output(ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.post_render_scroll_bookkeeping(ctx);
        }));
    assert_eq!(
        output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .unwrap()
            .repaint_delay,
        Duration::MAX
    );
    output.drop_without_applying_deltas();
}
