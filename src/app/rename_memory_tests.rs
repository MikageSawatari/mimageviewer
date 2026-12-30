use super::*;
use crate::app::tests::phase_c_support::setup_app;
use crate::rename_key_migration::{PathMigrationJob, RenameMigrationReport};
use crate::settings::VideoResumePosition::Media;
use crate::ui_dialogs::rename_item::RenamePending;

fn audio(stream_index: usize) -> crate::video::SavedAudioTrackChoice {
    crate::video::SavedAudioTrackChoice {
        stream_index,
        codec: "aac".to_owned(),
        language: None,
        channels: Some(2),
        title: Some(format!("source {stream_index}")),
    }
}

fn adopt_shell_success(app: &mut App, old: &Path, new: &Path) {
    let (tx, rx) = mpsc::channel();
    app.rename_pending = Some(RenamePending {
        source_path: old.to_path_buf(),
        destination_path: new.to_path_buf(),
        rx: rx.into(),
        collection_scope: crate::collection_store::CollectionSourceMigrationScope::Exact,
    });
    tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
        origin_destination_was_absent: false,
        target: old.to_path_buf(),
        new_path: new.to_path_buf(),
        operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(0, Ok(false), 0),
        converted_archive_rels: Vec::new(),
        converted_archive_enumeration_incomplete: false,
    }))
    .unwrap();
    app.poll_rename_pending(&egui::Context::default());
    assert!(app.rename_pending.is_none());
}

fn adopt_migration_completion(app: &mut App, job: PathMigrationJob) {
    adopt_migration_completion_with_cache_pairs(app, job, Vec::new());
}

fn adopt_migration_completion_with_cache_pairs(
    app: &mut App,
    job: PathMigrationJob,
    pairs: Vec<(PathBuf, PathBuf)>,
) {
    let (tx, rx) = mpsc::channel();
    app.rename_migration_in_flight = Some(RenameMigrationInFlight::Generic { job, rx });
    assert!(
        tx.send(RenameMigrationReport {
            converted_cache_pairs: pairs,
            rows: 0,
            errors: Vec::new(),
            store_mutations: Default::default(),
            panicked: false,
        })
        .is_ok()
    );
    app.poll_rename_migration_pending(&egui::Context::default());
    // The collection-only tail is outside this memory adoption test.
    app.rename_migration_queue.clear();
    app.rename_migration_in_flight = None;
}

#[test]
fn rename1227_shell_swap_memory_is_not_replayed_by_three_later_completions() {
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.rename_migration_data_dir_override = Some(data.clone());
    app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Durable;
    let a = data.join("a.mp4");
    let b = data.join("b.mp4");
    let temporary = data.join("temporary.mp4");
    let ak = crate::adjustment_db::normalize_path(&a);
    let bk = crate::adjustment_db::normalize_path(&b);
    let tk = crate::adjustment_db::normalize_path(&temporary);
    app.settings.video_resume_positions.clear();
    app.settings.video_watched_to_end.clear();
    app.settings.video_audio_track_choices.clear();
    app.settings
        .video_resume_positions
        .insert(ak.clone(), Media(11.25));
    app.settings.video_watched_to_end.insert(bk.clone());
    app.settings
        .video_audio_track_choices
        .insert(ak.clone(), audio(1));
    app.settings
        .video_audio_track_choices
        .insert(bk.clone(), audio(2));
    app.adjusted_page_keys.insert(ak.clone());
    app.mask_page_keys.insert(bk.clone());

    // Keep all three jobs queued while the already-completed Shell results land.
    let (_hold_tx, hold_rx) = mpsc::channel();
    app.rename_migration_in_flight = Some(RenameMigrationInFlight::Generic {
        job: PathMigrationJob::shell_rename(data.join("hold-old"), data.join("hold-new"), false),
        rx: hold_rx,
    });
    adopt_shell_success(app, &a, &temporary);
    adopt_shell_success(app, &b, &a);
    adopt_shell_success(app, &temporary, &b);
    let jobs = std::mem::take(&mut app.rename_migration_queue);
    assert_eq!(jobs.len(), 3);
    assert!(jobs.iter().all(|job| job.shell_memory_adopted));
    app.rename_migration_in_flight = None;

    let assert_swap = |app: &App| {
        assert_eq!(
            app.settings.video_resume_positions,
            HashMap::from([(bk.clone(), Media(11.25))])
        );
        assert_eq!(
            app.settings.video_watched_to_end,
            HashSet::from([ak.clone()])
        );
        assert_eq!(
            app.settings.video_audio_track_choices,
            HashMap::from([(ak.clone(), audio(2)), (bk.clone(), audio(1))])
        );
        assert!(app.adjusted_page_keys.contains(&bk));
        assert!(!app.adjusted_page_keys.contains(&ak));
        assert!(app.mask_page_keys.contains(&ak));
        assert!(!app.mask_page_keys.contains(&bk));
        assert!(!app.adjusted_page_keys.contains(&tk));
        assert!(!app.mask_page_keys.contains(&tk));
    };
    assert_swap(app);
    for job in jobs {
        adopt_migration_completion(app, job);
        assert_swap(app);
    }
}

#[test]
fn rename1227_recovered_job_adopts_memory_after_nonpersistent_shell_flag_resets() {
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.rename_migration_data_dir_override = Some(data.clone());
    app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Durable;
    let old = data.join("old.mp4");
    let new = data.join("new.mp4");
    let old_key = crate::adjustment_db::normalize_path(&old);
    let new_key = crate::adjustment_db::normalize_path(&new);
    let mut job = PathMigrationJob::shell_rename(old, new, false);
    job.shell_memory_adopted = true;
    let bytes = serde_json::to_vec(&job).unwrap();
    let recovered: PathMigrationJob = serde_json::from_slice(&bytes).unwrap();
    assert!(!recovered.shell_memory_adopted);
    assert!(
        !String::from_utf8(bytes)
            .unwrap()
            .contains("shell_memory_adopted")
    );
    app.settings
        .video_resume_positions
        .insert(old_key.clone(), Media(19.5));
    app.settings
        .video_audio_track_choices
        .insert(old_key.clone(), audio(4));
    let watched_old = format!("{old_key}::watched");
    let watched_new = format!("{new_key}::watched");
    app.settings
        .video_watched_to_end
        .insert(watched_old.clone());
    app.adjusted_page_keys.insert(old_key.clone());
    adopt_migration_completion(app, recovered);
    assert_eq!(
        app.settings.video_resume_positions.get(&new_key),
        Some(&Media(19.5))
    );
    assert!(!app.settings.video_resume_positions.contains_key(&old_key));
    assert_eq!(
        app.settings.video_audio_track_choices.get(&new_key),
        Some(&audio(4))
    );
    assert!(
        !app.settings
            .video_audio_track_choices
            .contains_key(&old_key)
    );
    assert!(app.adjusted_page_keys.contains(&new_key));
    assert!(!app.adjusted_page_keys.contains(&old_key));
    assert!(app.settings.video_watched_to_end.contains(&watched_new));
    assert!(!app.settings.video_watched_to_end.contains(&watched_old));
}

#[test]
fn rename1227_keep_drive_only_retires_archive_last_resume_and_preserves_legacy() {
    use crate::book_resume_key::BookResumeKey;

    let mut env = setup_app();
    let destination = env.tmp.path().join("destination.zip");
    let legacy = BookResumeKey::legacy(&destination);
    env.last_book_resume = Some((legacy.clone(), 7, None, None));
    env.purge_shared_metadata_for_rename_destination(std::slice::from_ref(&destination), false);
    assert_eq!(
        env.last_book_resume.as_ref().map(|row| (&row.0, row.1)),
        Some((&legacy, 7))
    );
    let archive = BookResumeKey::archive(&destination, &["Chapter".to_owned()]).unwrap();
    env.last_book_resume = Some((archive, 9, None, None));
    env.purge_shared_metadata_for_rename_destination(std::slice::from_ref(&destination), false);
    assert!(env.last_book_resume.is_none());
}
#[test]
fn rename1227_rar_shell_swap_keeps_cache_presence_after_later_completions() {
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.rename_migration_data_dir_override = Some(data.clone());
    app.rename_migration_journal_admission = RenameMigrationJournalAdmission::Durable;
    let a = data.join("a.rar");
    let b = data.join("b.rar");
    let temporary = data.join("temporary.rar");
    let page = |path: &Path| {
        crate::adjustment_db::zip_entry_key(
            &crate::archive_cache::cache_zip_path_for_data_dir(&data, path),
            "page.jpg",
        )
    };
    let ak = page(&a);
    let bk = page(&b);
    let tk = page(&temporary);
    app.adjusted_page_keys.insert(ak.clone());
    app.mask_page_keys.insert(bk.clone());
    let (_hold_tx, hold_rx) = mpsc::channel();
    app.rename_migration_in_flight = Some(RenameMigrationInFlight::Generic {
        job: PathMigrationJob::shell_rename(data.join("hold-old"), data.join("hold-new"), false),
        rx: hold_rx,
    });
    adopt_shell_success(app, &a, &temporary);
    adopt_shell_success(app, &b, &a);
    adopt_shell_success(app, &temporary, &b);
    let jobs = std::mem::take(&mut app.rename_migration_queue);
    assert_eq!(jobs.len(), 3);
    app.rename_migration_in_flight = None;
    let assert_swapped = |app: &App| {
        assert!(app.adjusted_page_keys.contains(&bk));
        assert!(!app.adjusted_page_keys.contains(&ak));
        assert!(app.mask_page_keys.contains(&ak));
        assert!(!app.mask_page_keys.contains(&bk));
        assert!(!app.adjusted_page_keys.contains(&tk));
        assert!(!app.mask_page_keys.contains(&tk));
    };
    assert_swapped(app);
    for job in jobs {
        assert!(job.shell_memory_adopted);
        let mapping = &job.mappings[0];
        let pairs = crate::rename_key_migration::converted_archive_cache_pairs(
            &data,
            &mapping.old_path,
            &mapping.new_path,
            false,
            &[],
        );
        assert!(!pairs.is_empty());
        adopt_migration_completion_with_cache_pairs(app, job, pairs);
        assert_swapped(app);
    }
}

#[test]
fn rename1227_unadopted_rar_job_still_moves_cache_presence_at_completion() {
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    env.rename_migration_data_dir_override = Some(data.clone());
    env.rename_migration_journal_admission = RenameMigrationJournalAdmission::Durable;
    let old = data.join("old.rar");
    let new = data.join("new.rar");
    let pairs =
        crate::rename_key_migration::converted_archive_cache_pairs(&data, &old, &new, false, &[]);
    let old_page = crate::adjustment_db::zip_entry_key(&pairs[0].0, "page.jpg");
    let new_page = crate::adjustment_db::zip_entry_key(&pairs[0].1, "page.jpg");
    env.adjusted_page_keys.insert(old_page.clone());
    env.mask_page_keys.insert(old_page.clone());
    let job = PathMigrationJob::shell_rename(old, new, false);
    assert!(!job.shell_memory_adopted);
    adopt_migration_completion_with_cache_pairs(&mut env, job, pairs);
    assert!(!env.adjusted_page_keys.contains(&old_page));
    assert!(!env.mask_page_keys.contains(&old_page));
    assert!(env.adjusted_page_keys.contains(&new_page));
    assert!(env.mask_page_keys.contains(&new_page));
}
