use super::*;
use crate::app::tests::phase_c_support::setup_app;
use crate::ui_dialogs::rename_item::RenamePending;

#[test]
fn rename1227_file_resume_family_preserves_old_directory_children() {
    let root = Path::new("C:/books/a.zip");
    for key in ["D:/books/a.zip", "D:/books/a.zip::page.jpg"] {
        assert!(
            crate::book_resume_key::BookResumeKey::legacy(Path::new(key)).matches_file_family(root)
        );
    }
    for key in ["D:/books/a.zip/child.jpg", "D:/books/a.zip.bak"] {
        assert!(
            !crate::book_resume_key::BookResumeKey::legacy(Path::new(key))
                .matches_file_family(root)
        );
    }
}

#[test]
fn rename1227_extension_too_long_to_park_leaves_stores_untouched() {
    let data = tempfile::tempdir().unwrap();
    let destination = data.path().join(format!("a.{}", "x".repeat(250)));
    let report = rename_key_migration::park_stale_destination_with_probes_at(
        data.path(),
        Path::new("source.jpg"),
        &destination,
        "20261223-120000",
        false,
        true,
        false,
        false,
        |_| Ok(false),
        |_| panic!("must not enumerate"),
        |_| panic!("must not probe drives"),
    );
    assert_eq!(report.scope, StaleDestinationScope::None);
    assert_eq!(report.migration.rows, 0);
    assert_eq!(report.migration.errors.len(), 1);
    assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
}

#[derive(Clone, Copy)]
enum StaleMediaValue {
    Resume,
    Watched,
    AudioTrack,
}

fn stale_audio_track() -> crate::video::SavedAudioTrackChoice {
    crate::video::SavedAudioTrackChoice {
        stream_index: 3,
        codec: "flac".to_owned(),
        language: Some("jpn".to_owned()),
        channels: Some(2),
        title: Some("previous file".to_owned()),
    }
}

fn rename_media_only_destination_through_ui(stale: StaleMediaValue) {
    use crate::settings::VideoResumePosition::Media;
    use crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER;

    struct ResetShell;
    impl Drop for ResetShell {
        fn drop(&mut self) {
            RENAME_SHELL_STARTER.with(|hook| *hook.borrow_mut() = None);
        }
    }

    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let source = data.join("source.mp4");
    let destination = data.join("destination.mp4");
    let source_key = crate::path_key::normalize_keep_drive(&source);
    let destination_key = crate::path_key::normalize_keep_drive(&destination);
    std::fs::write(&source, b"source file").unwrap();
    env.settings.video_resume_positions.clear();
    env.settings.video_watched_to_end.clear();
    env.settings.video_audio_track_choices.clear();
    env.settings
        .video_resume_positions
        .insert(source_key.clone(), Media(42.25));
    let source_audio = crate::video::SavedAudioTrackChoice {
        stream_index: 7,
        codec: "aac".to_owned(),
        language: Some("eng".to_owned()),
        channels: Some(6),
        title: Some("source file".to_owned()),
    };
    env.settings
        .video_audio_track_choices
        .insert(source_key.clone(), source_audio.clone());
    match stale {
        StaleMediaValue::Resume => {
            env.settings
                .video_resume_positions
                .insert(destination_key.clone(), Media(12.5));
        }
        StaleMediaValue::Watched => {
            env.settings
                .video_watched_to_end
                .insert(destination_key.clone());
        }
        StaleMediaValue::AudioTrack => {
            env.settings
                .video_audio_track_choices
                .insert(destination_key.clone(), stale_audio_track());
        }
    }
    let db = crate::settings_db::SettingsDb::open(&data).unwrap();
    db.save_full(&env.settings).unwrap();
    let before = db.load_into_settings().unwrap();
    assert_eq!(
        before.video_resume_positions,
        env.settings.video_resume_positions
    );
    assert_eq!(
        before.video_watched_to_end,
        env.settings.video_watched_to_end
    );
    assert_eq!(
        before.video_audio_track_choices,
        env.settings.video_audio_track_choices
    );
    // The worker must still consume old source DB rows even if memory has already
    // changed. The later full save must reconcile DB state to the current memory.
    if matches!(stale, StaleMediaValue::Watched) {
        let conn = rusqlite::Connection::open(data.join("settings.db")).unwrap();
        conn.execute(
            "UPDATE video_watched_to_end SET updated_at=123 WHERE path_normalized=?1",
            [&destination_key],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO video_watched_to_end (path_normalized, updated_at) VALUES (?1, 321)",
            [&source_key],
        )
        .unwrap();
    }

    env.rename_migration_data_dir_override = Some(data.clone());
    env.rename_migration_journal_admission = super::super::RenameMigrationJournalAdmission::Durable;
    let expected_source = source.clone();
    let expected_destination = destination.clone();
    RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, target, name| {
            assert_eq!(target, expected_source);
            let new_path = target.with_file_name(name);
            assert_eq!(new_path, expected_destination);
            std::fs::rename(&target, &new_path).unwrap();
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
                origin_destination_was_absent: false,
                target,
                new_path,
                operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(
                    0,
                    Ok(false),
                    0,
                ),
                converted_archive_rels: Vec::new(),
                converted_archive_enumeration_incomplete: false,
            }))
            .unwrap();
            rx
        }));
    });
    let _reset = ResetShell;
    let ctx = eframe::egui::Context::default();
    let parking = env
        .start_stale_destination_parking(&ctx, None, source.clone(), "destination.mp4".to_owned())
        .unwrap();
    env.rename_pending = Some(RenamePending {
        source_path: parking.target.clone(),
        destination_path: parking.destination.clone(),
        rx: RenamePhase::Parking(parking),
        collection_scope: crate::collection_store::CollectionSourceMigrationScope::Exact,
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while matches!(
        env.rename_pending.as_ref().map(|pending| &pending.rx),
        Some(RenamePhase::Parking(_))
    ) {
        assert!(
            std::time::Instant::now() < deadline,
            "parking worker did not finish"
        );
        env.poll_rename_pending(&ctx);
        std::thread::yield_now();
    }
    assert!(matches!(
        env.rename_pending.as_ref().map(|pending| &pending.rx),
        Some(RenamePhase::Shell { .. })
    ));
    // Discard destination media values before adopting Shell success.
    assert_eq!(
        env.settings.video_resume_positions.get(&source_key),
        Some(&Media(42.25))
    );
    assert_eq!(
        env.settings.video_audio_track_choices.get(&source_key),
        Some(&source_audio)
    );
    assert!(
        !env.settings
            .video_resume_positions
            .contains_key(&destination_key)
    );
    assert!(!env.settings.video_watched_to_end.contains(&destination_key));
    assert!(
        !env.settings
            .video_audio_track_choices
            .contains_key(&destination_key)
    );
    env.poll_rename_pending(&ctx);
    assert!(env.rename_pending.is_none());
    assert_eq!(std::fs::read(&destination).unwrap(), b"source file");
    assert!(!source.exists());

    env.flush_rename_migration_journal().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while env.rename_migration_in_flight.is_some() || !env.rename_migration_queue.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "migration did not finish"
        );
        env.poll_rename_migration_pending(&ctx);
        std::thread::yield_now();
    }
    assert!(env.rename_migration_boot_retry.is_empty());
    let expected_resume =
        std::collections::HashMap::from([(destination_key.clone(), Media(42.25))]);
    let expected_audio = std::collections::HashMap::from([(destination_key.clone(), source_audio)]);
    assert_eq!(env.settings.video_resume_positions, expected_resume);
    assert!(env.settings.video_watched_to_end.is_empty());
    assert_eq!(env.settings.video_audio_track_choices, expected_audio);
    if matches!(stale, StaleMediaValue::Watched) {
        let conn = rusqlite::Connection::open(data.join("settings.db")).unwrap();
        let source_watched_rows: usize = conn
            .query_row(
                "SELECT COUNT(*) FROM video_watched_to_end WHERE path_normalized=?1",
                [&source_key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(source_watched_rows, 0);
        let destination_updated_at: i64 = conn
            .query_row(
                "SELECT updated_at FROM video_watched_to_end WHERE path_normalized=?1",
                [&destination_key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(destination_updated_at, 123);
    }
    db.save_full(&env.settings).unwrap();
    let saved = db.load_into_settings().unwrap();
    assert_eq!(saved.video_resume_positions, expected_resume);
    assert!(saved.video_watched_to_end.is_empty());
    assert_eq!(saved.video_audio_track_choices, expected_audio);
    assert!(!saved.video_resume_positions.contains_key(&source_key));
}

#[test]
fn rename1227_destination_resume_only_is_discarded_before_source_resume_moves() {
    rename_media_only_destination_through_ui(StaleMediaValue::Resume);
}

#[test]
fn rename1227_destination_watched_only_is_discarded_before_source_resume_moves() {
    rename_media_only_destination_through_ui(StaleMediaValue::Watched);
}

#[test]
fn rename1227_destination_audio_choice_only_is_discarded_before_source_resume_moves() {
    rename_media_only_destination_through_ui(StaleMediaValue::AudioTrack);
}

#[test]
fn rename1227_keep_drive_only_still_discards_all_destination_media_memory() {
    use crate::settings::VideoResumePosition::Media;

    let mut env = setup_app();
    let source = env.tmp.path().join("source.mp4");
    let destination = env.tmp.path().join("destination.mp4");
    let source_key = crate::path_key::normalize_keep_drive(&source);
    let destination_key = crate::path_key::normalize_keep_drive(&destination);
    env.settings
        .video_resume_positions
        .insert(source_key.clone(), Media(42.25));
    env.settings
        .video_resume_positions
        .insert(destination_key.clone(), Media(12.5));
    env.settings
        .video_watched_to_end
        .insert(destination_key.clone());
    env.settings
        .video_audio_track_choices
        .insert(destination_key.clone(), stale_audio_track());
    env.adopt_stale_destination_parking(
        &destination,
        result(&destination, StaleDestinationScope::KeepDriveOnly),
    );
    assert_eq!(
        env.settings.video_resume_positions.get(&source_key),
        Some(&Media(42.25))
    );
    assert!(
        !env.settings
            .video_resume_positions
            .contains_key(&destination_key)
    );
    assert!(!env.settings.video_watched_to_end.contains(&destination_key));
    assert!(
        !env.settings
            .video_audio_track_choices
            .contains_key(&destination_key)
    );
}

#[test]
fn rename1227_queued_name_reuse_never_merges_source_backup_into_reused_destination() {
    let mut env = setup_app();
    env.settings.sidecar_backup_enabled = true;
    let parent = env.tmp.path().to_path_buf();
    let mut sidecar = crate::sidecar::SidecarFile::new(parent.clone());
    for name in ["a.jpg", "b.jpg", "d.jpg", "e.jpg"] {
        sidecar.set_tags(name, [name]);
    }
    env.sidecars.insert(parent.clone(), sidecar);
    // A->B parks old B. B->C and D->B leave no B backup to move. E->A
    // parks A's still-retained source backup, never renaming it to B or C.
    let mut parked_names = Vec::new();
    for (name, scope) in [
        ("b.jpg", StaleDestinationScope::All),
        ("c.jpg", StaleDestinationScope::None),
        ("b.jpg", StaleDestinationScope::None),
        ("a.jpg", StaleDestinationScope::None),
    ] {
        let destination = parent.join(name);
        let mut parked = result(&destination, scope);
        parked
            .sidecar_pairs
            .push((destination.clone(), parked.report.parked_path.clone()));
        parked_names.push(
            parked
                .report
                .parked_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_lowercase(),
        );
        env.adopt_stale_destination_parking(&destination, parked);
    }
    crate::sidecar::wait_for_pending_writes();
    let reloaded = crate::sidecar::SidecarFile::load(&parent);
    let items = reloaded.items();
    for name in ["a.jpg", "b.jpg", "c.jpg"] {
        assert!(!items.contains_key(name));
    }
    assert_eq!(
        items[&parked_names[0]].tags,
        Some(vec!["#b.jpg".to_owned()])
    );
    assert_eq!(
        items[&parked_names[3]].tags,
        Some(vec!["#a.jpg".to_owned()])
    );
    assert_eq!(items["d.jpg"].tags, Some(vec!["#d.jpg".to_owned()]));
    assert_eq!(items["e.jpg"].tags, Some(vec!["#e.jpg".to_owned()]));
}

fn parking_pending(
    target: PathBuf,
    destination: PathBuf,
) -> (RenamePending, mpsc::Sender<ParkingResult>) {
    let (tx, rx) = mpsc::channel();
    let parents = destination
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    let name = destination
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    (
        RenamePending {
            source_path: target.clone(),
            destination_path: destination.clone(),
            rx: RenamePhase::Parking(ParkingPending {
                rx,
                owner: None,
                target,
                destination,
                name,
                parents,
            }),
            collection_scope: crate::collection_store::CollectionSourceMigrationScope::Exact,
        },
        tx,
    )
}

fn result(destination: &Path, scope: StaleDestinationScope) -> ParkingResult {
    ParkingResult {
        report: StaleDestinationReport {
            range: StaleDestinationRange::File,
            migration: rename_key_migration::RenameMigrationReport {
                rows: 0,
                errors: Vec::new(),
                converted_cache_pairs: Vec::new(),
                store_mutations: Default::default(),
                panicked: false,
            },
            scope,
            parked_path: rename_key_migration::stale_destination_parked_path(
                destination,
                "20261223-120000",
            ),
            cache_pairs: Vec::new(),
        },
        sidecars: Vec::new(),
        sidecar_pairs: Vec::new(),
    }
}

#[test]
fn rename1227_pending_source_boundary_strips_drive_and_respects_delimiters() {
    let source = Path::new("C:/books/old.zip");
    for destination in [
        "D:/books/old.zip",
        "D:/books/old.zip::01.jpg",
        "D:/books/old.zip/child",
    ] {
        assert!(source_covers_destination(source, Path::new(destination)));
    }
    for destination in [
        "D:/books/old.zip.bak",
        "D:/books/old.zip2",
        "D:/other/old.zip",
    ] {
        assert!(!source_covers_destination(source, Path::new(destination)));
    }
}

#[test]
fn rename1227_parking_disconnect_clears_pending_without_starting_shell() {
    let mut env = setup_app();
    let target = env.tmp.path().join("source.jpg");
    let destination = env.tmp.path().join("destination.jpg");
    std::fs::write(&target, b"source").unwrap();
    let (pending, tx) = parking_pending(target.clone(), destination.clone());
    env.rename_pending = Some(pending);
    drop(tx);
    env.poll_rename_pending(&eframe::egui::Context::default());
    assert!(env.rename_pending.is_none());
    assert_eq!(std::fs::read(target).unwrap(), b"source");
    assert!(!destination.exists());
}

#[test]
fn rename1227_parking_panic_report_clears_pending_and_preserves_source() {
    let mut env = setup_app();
    let target = env.tmp.path().join("source.jpg");
    let destination = env.tmp.path().join("destination.jpg");
    std::fs::write(&target, b"source").unwrap();
    let (pending, tx) = parking_pending(target.clone(), destination.clone());
    env.rename_pending = Some(pending);
    let mut report = result(&destination, StaleDestinationScope::None);
    report.report.migration.panicked = true;
    assert!(tx.send(report).is_ok());
    env.poll_rename_pending(&eframe::egui::Context::default());
    assert!(env.rename_pending.is_none());
    assert_eq!(std::fs::read(target).unwrap(), b"source");
    assert!(!destination.exists());
}

#[test]
fn rename1227_list_switch_retains_only_pending_parent_sidecars_in_both_phases() {
    let mut env = setup_app();
    let parent = env.tmp.path().join("parent");
    let other = env.tmp.path().join("other");
    let (pending, _tx) = parking_pending(parent.join("source.jpg"), parent.join("destination.jpg"));
    env.rename_pending = Some(pending);
    for phase in 0..2 {
        env.sidecars.insert(
            parent.clone(),
            crate::sidecar::SidecarFile::new(parent.clone()),
        );
        env.sidecars.insert(
            other.clone(),
            crate::sidecar::SidecarFile::new(other.clone()),
        );
        env.retain_rename_sidecars();
        assert!(env.sidecars.contains_key(&parent));
        assert!(!env.sidecars.contains_key(&other));
        if phase == 0 {
            let (_shell_tx, shell_rx) = mpsc::channel();
            env.rename_pending = Some(RenamePending {
                source_path: parent.join("source.jpg"),
                destination_path: parent.join("destination.jpg"),
                rx: RenamePhase::Shell {
                    rx: shell_rx,
                    parents: vec![parent.clone()],
                },
                collection_scope: crate::collection_store::CollectionSourceMigrationScope::Exact,
            });
        }
    }
}

#[test]
fn rename1227_shell_starts_only_after_parking_and_failure_keeps_source_values() {
    use crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER;
    use std::cell::Cell;
    use std::rc::Rc;

    struct ResetShell;
    impl Drop for ResetShell {
        fn drop(&mut self) {
            RENAME_SHELL_STARTER.with(|hook| *hook.borrow_mut() = None);
        }
    }

    let mut env = setup_app();
    let target = env.tmp.path().join("source.jpg");
    let destination = env.tmp.path().join("destination.jpg");
    std::fs::write(&target, b"source").unwrap();
    env.settings.sidecar_backup_enabled = true;
    let mut sidecar = crate::sidecar::SidecarFile::new(env.tmp.path().to_path_buf());
    sidecar.set_tags("source.jpg", ["source"]);
    sidecar.set_tags("destination.jpg", ["previous"]);
    let parent = env.tmp.path().to_path_buf();
    env.sidecars.insert(parent.clone(), sidecar);
    let calls = Rc::new(Cell::new(0));
    let observed = Rc::clone(&calls);
    let expected_target = target.clone();
    RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, path, name| {
            assert_eq!(path, expected_target);
            assert_eq!(name, "destination.jpg");
            observed.set(observed.get() + 1);
            let (tx, rx) = mpsc::channel();
            tx.send(Err("injected Shell failure".to_owned())).unwrap();
            rx
        }));
    });
    let _reset = ResetShell;
    let (pending, tx) = parking_pending(target.clone(), destination.clone());
    env.rename_pending = Some(pending);
    let ctx = eframe::egui::Context::default();
    env.poll_rename_pending(&ctx);
    assert_eq!(calls.get(), 0);
    assert!(matches!(
        env.rename_pending.as_ref().map(|value| &value.rx),
        Some(RenamePhase::Parking(_))
    ));

    let mut parked = result(&destination, StaleDestinationScope::All);
    parked
        .sidecar_pairs
        .push((destination.clone(), parked.report.parked_path.clone()));
    let parked_name = parked
        .report
        .parked_path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_lowercase();
    assert!(tx.send(parked).is_ok());
    env.poll_rename_pending(&ctx);
    assert_eq!(calls.get(), 1);
    assert!(matches!(
        env.rename_pending.as_ref().map(|value| &value.rx),
        Some(RenamePhase::Shell { .. })
    ));
    env.poll_rename_pending(&ctx);
    assert!(env.rename_pending.is_none());
    assert_eq!(std::fs::read(target).unwrap(), b"source");
    assert!(!destination.exists());
    let items = env.sidecars.get(&parent).unwrap().items();
    assert_eq!(
        items.get("source.jpg").unwrap().tags.as_ref().unwrap(),
        &vec!["#source".to_owned()]
    );
    assert!(!items.contains_key("destination.jpg"));
    assert_eq!(
        items.get(&parked_name).unwrap().tags.as_ref().unwrap(),
        &vec!["#previous".to_owned()]
    );
}

#[test]
fn rename1227_clean_sidecar_aliases_rename_memory_without_rewriting_saved_backup() {
    let mut env = setup_app();
    env.settings.sidecar_backup_enabled = true;
    let parent = env.tmp.path().join("Parent");
    let alias = env.tmp.path().join("parent");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::create_dir_all(&alias).unwrap();
    let mut exact = crate::sidecar::SidecarFile::new(parent.clone());
    exact.set_adjust(
        "destination.jpg",
        crate::adjustment::AdjustParams {
            brightness: 11.0,
            ..Default::default()
        },
    );
    assert!(exact.flush_blocking());
    let mut latest = crate::sidecar::SidecarFile::new(alias.clone());
    latest.set_adjust(
        "destination.jpg",
        crate::adjustment::AdjustParams {
            brightness: 11.0,
            ..Default::default()
        },
    );
    latest.set_adjust(
        "unrelated.jpg",
        crate::adjustment::AdjustParams {
            brightness: 37.0,
            ..Default::default()
        },
    );
    assert!(latest.flush_blocking());
    let exact_file = parent.join("mimageviewer.dat");
    let alias_file = alias.join("mimageviewer.dat");
    let before = std::fs::read(&alias_file).unwrap();
    // On case-sensitive test filesystems, mirror the same saved file into both
    // spellings. The exact owner's older in-memory snapshot stays unchanged.
    std::fs::write(&exact_file, &before).unwrap();
    assert!(!exact.is_dirty());
    assert!(!latest.is_dirty());
    assert!(!exact.items().contains_key("unrelated.jpg"));
    env.sidecars.insert(parent.clone(), exact);
    env.sidecars.insert(alias.clone(), latest);
    let destination = parent.join("destination.jpg");
    let mut parked = result(&destination, StaleDestinationScope::All);
    let parked_name = parked
        .report
        .parked_path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_lowercase();
    parked
        .sidecar_pairs
        .push((destination.clone(), parked.report.parked_path.clone()));
    env.adopt_stale_destination_parking(&destination, parked);
    crate::sidecar::wait_for_pending_writes();
    assert_eq!(std::fs::read(&exact_file).unwrap(), before);
    assert_eq!(std::fs::read(&alias_file).unwrap(), before);
    for folder in [&parent, &alias] {
        let memory = &env.sidecars[folder];
        assert!(!memory.is_dirty());
        assert!(!memory.items().contains_key("destination.jpg"));
        assert_eq!(
            memory.items()[&parked_name]
                .adjust
                .as_ref()
                .unwrap()
                .brightness,
            11.0
        );
        let reloaded = crate::sidecar::SidecarFile::load(folder);
        assert_eq!(
            reloaded.items()["unrelated.jpg"]
                .adjust
                .as_ref()
                .unwrap()
                .brightness,
            37.0
        );
        assert!(reloaded.items().contains_key("destination.jpg"));
        assert!(!reloaded.items().contains_key(&parked_name));
    }
}

#[test]
fn rename1227_sidecar_adoption_prefers_loaded_values_and_flushes_existing_dirty_alias() {
    let mut env = setup_app();
    env.settings.sidecar_backup_enabled = true;
    let parent = env.tmp.path().join("Parent");
    let alias = env.tmp.path().join("parent");
    let alias_without_root = env.tmp.path().join("PARENT");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::create_dir_all(&alias).unwrap();
    std::fs::create_dir_all(&alias_without_root).unwrap();
    let destination = parent.join("destination.jpg");
    let mut exact = crate::sidecar::SidecarFile::new(parent.clone());
    exact.set_tags("destination.jpg", ["loaded"]);
    exact.set_tags("during.jpg", ["during"]);
    assert!(exact.flush_blocking());
    let mut other = crate::sidecar::SidecarFile::new(alias.clone());
    other.set_tags("destination.jpg", ["alias"]);
    assert!(other.flush_blocking());
    env.sidecars.insert(parent.clone(), exact);
    env.sidecars.insert(alias.clone(), other);
    let mut third = crate::sidecar::SidecarFile::new(alias_without_root.clone());
    third.set_tags("destination.jpg", ["loaded"]);
    third.set_tags("during.jpg", ["during"]);
    third.set_tags("unrelated.jpg", ["third"]);
    env.sidecars.insert(alias_without_root.clone(), third);
    let mut worker = crate::sidecar::SidecarFile::new(parent.clone());
    worker.set_tags("destination.jpg", ["worker"]);
    let mut parked = result(&destination, StaleDestinationScope::All);
    parked.sidecars.push(worker);
    parked
        .sidecar_pairs
        .push((destination.clone(), parked.report.parked_path.clone()));
    let parked_name = parked
        .report
        .parked_path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_lowercase();
    env.adopt_stale_destination_parking(&destination, parked);

    let exact = env.sidecars.get(&parent).unwrap();
    let other = env.sidecars.get(&alias).unwrap();
    assert_eq!(
        exact
            .items()
            .get(&parked_name)
            .unwrap()
            .tags
            .as_ref()
            .unwrap(),
        &vec!["#loaded".to_owned()]
    );
    assert_eq!(
        other
            .items()
            .get(&parked_name)
            .unwrap()
            .tags
            .as_ref()
            .unwrap(),
        &vec!["#alias".to_owned()]
    );
    assert_eq!(
        exact
            .items()
            .get("during.jpg")
            .unwrap()
            .tags
            .as_ref()
            .unwrap(),
        &vec!["#during".to_owned()]
    );
    assert!(!exact.items().contains_key("destination.jpg"));
    assert!(!other.items().contains_key("destination.jpg"));
    assert!(!other.is_dirty());
    let third = env.sidecars.get(&alias_without_root).unwrap();
    assert!(!third.is_dirty());
    assert_eq!(
        third.items()["unrelated.jpg"].tags,
        Some(vec!["#third".to_owned()])
    );
    crate::sidecar::wait_for_pending_writes();
    let reloaded = crate::sidecar::SidecarFile::load(&alias_without_root);
    assert_eq!(
        reloaded
            .items()
            .get(&parked_name)
            .unwrap()
            .tags
            .as_ref()
            .unwrap(),
        &vec!["#loaded".to_owned()]
    );
    assert_eq!(
        reloaded.items()["unrelated.jpg"].tags,
        Some(vec!["#third".to_owned()])
    );
}

#[test]
fn rename1227_backup_off_keeps_loaded_sidecar_bytes_and_rows_unchanged() {
    let mut env = setup_app();
    env.settings.sidecar_backup_enabled = false;
    env.settings.tag_sidecar_backup_enabled = false;
    let parent = env.tmp.path().to_path_buf();
    let destination = parent.join("destination.jpg");
    let mut sidecar = crate::sidecar::SidecarFile::new(parent.clone());
    sidecar.set_tags("destination.jpg", ["kept"]);
    assert!(sidecar.flush_blocking());
    let path = parent.join("mimageviewer.dat");
    let before = std::fs::read(&path).unwrap();
    env.sidecars.insert(parent.clone(), sidecar);
    let parked = result(&destination, StaleDestinationScope::All);
    env.adopt_stale_destination_parking(&destination, parked);
    let sidecar = env.sidecars.get(&parent).unwrap();
    assert_eq!(
        sidecar
            .items()
            .get("destination.jpg")
            .unwrap()
            .tags
            .as_ref()
            .unwrap(),
        &vec!["#kept".to_owned()]
    );
    assert!(!sidecar.is_dirty());
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn rename1227_pending_db_sources_in_queue_flight_and_boot_skip_parking() {
    for state in 0..4 {
        let mut env = setup_app();
        let parent = env.tmp.path().to_path_buf();
        let target = parent.join("source.jpg");
        let destination = parent.join("destination.jpg");
        let destination_key = crate::tags_db::item_key_for_path(&destination);
        env.tags_db
            .as_mut()
            .unwrap()
            .set_item_tags(&destination_key, ["previous"], crate::tags_db::source::EDIT)
            .unwrap();
        let mut source = destination.to_string_lossy().replace('\\', "/");
        if source.as_bytes().get(1) == Some(&b':') {
            let other_drive = if source.starts_with("C:") { "D" } else { "C" };
            source.replace_range(..1, other_drive);
        }
        let mut job = rename_key_migration::PathMigrationJob::shell_rename(
            PathBuf::from(source),
            parent.join("next.jpg"),
            false,
        );
        let (_migration_tx, migration_rx) = mpsc::channel();
        match state {
            0 => env.rename_migration_queue.push_back(job),
            1 => {
                env.rename_migration_in_flight = Some(RenameMigrationInFlight::Generic {
                    job,
                    rx: migration_rx,
                })
            }
            2 => env.rename_migration_boot_retry.push(job),
            _ => {
                job.generic_pending = false;
                env.rename_migration_boot_retry.push(job);
            }
        }
        let pending = env
            .start_stale_destination_parking(
                &eframe::egui::Context::default(),
                None,
                target,
                "destination.jpg".into(),
            )
            .unwrap();
        let parked = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .unwrap();
        assert_eq!(
            parked.report.scope,
            if state < 3 {
                StaleDestinationScope::None
            } else {
                StaleDestinationScope::All
            },
        );
        let mut values = env
            .tags_db
            .as_ref()
            .unwrap()
            .get_many_display_tags(&[destination_key.clone()]);
        assert_eq!(
            values.remove(&destination_key).unwrap_or_default(),
            if state < 3 {
                vec!["#previous".to_owned()]
            } else {
                Vec::new()
            },
        );
    }
}

// ---- 1.1369: stale rows of a moved item meet the next item renamed to its name ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Moved1369 {
    /// A book folder on the shelf, moved out of the shelf.
    ShelfBook,
    /// An ordinary folder outside the shelf.
    PlainFolder,
    /// One image file (already covered by the parking stage of 1.1227).
    ImageFile,
}

/// A folder open owns the list until its edit records are read; organize and F2 refuse until then.
fn settle_folder_open_1369(app: &mut App, ctx: &eframe::egui::Context) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while app.sidecar_restore_active() {
        assert!(
            std::time::Instant::now() < deadline,
            "the folder open did not finish"
        );
        app.poll_sidecar_restore(ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// The product route: organize (move) -> its completion -> F2 -> Shell success -> migration.
/// Only the two Shell calls are replaced, by `std::fs::rename` inside the temporary folder.
fn rename_after_organize_keeps_the_renamed_items_records(case: Moved1369) {
    use crate::settings::VideoResumePosition::Media;
    use crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER;

    struct ResetShell;
    impl Drop for ResetShell {
        fn drop(&mut self) {
            RENAME_SHELL_STARTER.with(|hook| *hook.borrow_mut() = None);
        }
    }
    let _reset = ResetShell;

    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    env.indexer_init.mark_unavailable_if_not_ready();
    env.main_hwnd = Some(1);
    let data = env.tmp.path().to_path_buf();
    let shelf = data.join("shelf1369");
    let plain = data.join("plain1369");
    let outside = data.join("outside1369");
    for folder in [&shelf, &plain, &outside] {
        std::fs::create_dir(folder).unwrap();
    }
    env.settings.book_root = Some(shelf.clone());
    env.settings.file_organize_destinations = vec![crate::settings::FileOrganizeDestination {
        name: "outside".into(),
        path: outside.clone(),
    }];
    let parent = if case == Moved1369::ShelfBook {
        shelf.clone()
    } else {
        plain.clone()
    };
    let is_file = case == Moved1369::ImageFile;
    let (name_a, name_b) = if is_file {
        ("a.png", "b.png")
    } else {
        ("Book A", "Book B")
    };
    let (path_a, path_b) = (parent.join(name_a), parent.join(name_b));
    // (relative page, what A has, what B has)
    let pages: &[(&str, bool, bool)] = if is_file {
        &[("", true, true)]
    } else {
        &[
            ("001.png", true, true),
            ("002.png", true, false),
            ("003.png", false, true),
        ]
    };
    let page_path = |item: &Path, page: &str| {
        if page.is_empty() {
            item.to_path_buf()
        } else {
            item.join(page)
        }
    };
    let image = |shade: u8| {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(8, 8, image::Luma([shade])))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    };
    for (item, shade) in [(&path_a, 40u8), (&path_b, 200u8)] {
        if !is_file {
            std::fs::create_dir(item).unwrap();
        }
        for (page, _, _) in pages {
            std::fs::write(page_path(item, page), image(shade)).unwrap();
        }
    }

    const A_STARS: u8 = 1;
    const B_STARS: u8 = 5;
    let brightness = |value: f32| crate::adjustment::AdjustParams {
        brightness: value,
        ..Default::default()
    };
    for (page, a_has, b_has) in pages {
        for (item, has, stars, light, tag, seconds) in [
            (&path_a, *a_has, A_STARS, 11.0, "tag-a", 11.0),
            (&path_b, *b_has, B_STARS, 22.0, "tag-b", 22.0),
        ] {
            if !has {
                continue;
            }
            let key = crate::adjustment_db::normalize_path(&page_path(item, page));
            env.rating_db.as_ref().unwrap().set(&key, stars).unwrap();
            env.adjustment_db
                .as_ref()
                .unwrap()
                .set_page_params(&key, &brightness(light))
                .unwrap();
            env.tags_db
                .as_mut()
                .unwrap()
                .set_item_tags(&key, [tag], "user")
                .unwrap();
            env.settings
                .video_resume_positions
                .insert(key, Media(seconds));
        }
    }
    env.rename_migration_data_dir_override = Some(data.clone());
    env.rename_migration_journal_admission = super::super::RenameMigrationJournalAdmission::Durable;

    let ctx = eframe::egui::Context::default();
    let index_of = |env: &App, path: &Path| {
        env.items
            .iter()
            .position(|item| item.drag_source_path().is_some_and(|found| found == path))
            .unwrap_or_else(|| panic!("{} is not listed", path.display()))
    };

    // 1. Organize: move A out.
    env.load_folder(parent.clone());
    settle_folder_open_1369(&mut env, &ctx);
    let row_a = index_of(&env, &path_a);
    env.request_file_organize_dialog(Some(row_a));
    let moved_a = outside.join(name_a);
    env.submit_file_organize_with(
        &ctx,
        0,
        crate::shell_file_ops::ShellTransferOperation::Move,
        App::book_root_path,
        |_, request, _| {
            assert_eq!(request.sources, vec![path_a.clone()]);
            assert_eq!(request.destination, outside);
            std::fs::rename(&path_a, &moved_a).unwrap();
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(
                crate::shell_file_ops::ShellTransferOutcome::test_outcome(0, Ok(false), 0),
            ))
            .unwrap();
            rx
        },
    );
    env.poll_file_organize(&ctx);
    assert!(
        moved_a.exists() && !path_a.exists(),
        "A must have moved: {:?} {:?} {:?}",
        env.modal_dialog_block_reason(),
        env.feedback_toasts_for_test,
        env.fs_feedback_toast.as_ref().map(|toast| &toast.0)
    );
    assert!(
        matches!(
            env.file_organize_request,
            crate::ui_dialogs::file_organize::FileOrganizeRequest::Hidden
        ),
        "the move must have been adopted"
    );

    // 2. F2: B takes the name A.
    settle_folder_open_1369(&mut env, &ctx);
    env.load_folder(parent.clone());
    settle_folder_open_1369(&mut env, &ctx);
    let row_b = index_of(&env, &path_b);
    env.selected = Some(row_b);
    env.request_grid_rename_dialog();
    assert_eq!(env.rename_target.as_deref(), Some(path_b.as_path()));
    assert_eq!(env.rename_target_is_file, is_file);
    RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, target, name| {
            let new_path = target.with_file_name(name);
            std::fs::rename(&target, &new_path).unwrap();
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
                target,
                new_path,
                operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(
                    0,
                    Ok(false),
                    0,
                ),
                origin_destination_was_absent: true,
                converted_archive_rels: Vec::new(),
                converted_archive_enumeration_incomplete: false,
            }))
            .unwrap();
            rx
        }));
    });
    env.start_rename_item_after_confirmation(
        &ctx,
        None,
        path_b.clone(),
        name_a.to_owned(),
        is_file,
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while env.rename_pending.is_some()
        || env.rename_migration_in_flight.is_some()
        || !env.rename_migration_queue.is_empty()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the rename and its migration did not finish"
        );
        env.poll_sidecar_restore(&ctx);
        env.poll_rename_pending(&ctx);
        env.poll_rename_migration_pending(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(env.rename_migration_boot_retry.is_empty());
    assert!(path_a.exists() && !path_b.exists(), "B must be named A now");

    // 3. The item now named A is the old B: only B's records may be on it.
    env.load_folder(if is_file {
        parent.clone()
    } else {
        path_a.clone()
    });
    settle_folder_open_1369(&mut env, &ctx);
    let mut wrong = Vec::new();
    for (page, a_has, b_has) in pages {
        let path = page_path(&path_a, page);
        let key = crate::adjustment_db::normalize_path(&path);
        let row = index_of(&env, &path);
        let got = (
            env.get_rating(row),
            env.adjustment_db
                .as_ref()
                .unwrap()
                .get_page_params(&key)
                .map(|params| params.brightness),
            env.tags_db
                .as_ref()
                .unwrap()
                .get_item_tags(&key)
                .into_iter()
                .map(|tag| tag.tag)
                .collect::<Vec<_>>(),
            env.settings.video_resume_positions.get(&key).cloned(),
        );
        let expected = if *b_has {
            (
                B_STARS,
                Some(22.0),
                vec!["tag-b".to_owned()],
                Some(Media(22.0)),
            )
        } else {
            (0, None, Vec::new(), None)
        };
        if got != expected {
            wrong.push(format!(
                "page {page:?} (A had records: {a_has}, B had records: {b_has}): got {got:?}, expected {expected:?}"
            ));
        }
        // B's own value must not be gone from every place either.
        let old_key = crate::adjustment_db::normalize_path(&page_path(&path_b, page));
        assert_eq!(
            env.rating_db.as_ref().unwrap().get(&old_key),
            0,
            "the source key is always emptied"
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn rename_1369_shelf_book_after_the_old_book_was_organized_away() {
    rename_after_organize_keeps_the_renamed_items_records(Moved1369::ShelfBook);
}

#[test]
fn rename_1369_plain_folder_after_the_old_folder_was_organized_away() {
    rename_after_organize_keeps_the_renamed_items_records(Moved1369::PlainFolder);
}

/// Control: 1.1227 already parks the stale rows for one file.
#[test]
fn rename_1369_control_single_image_is_already_protected() {
    rename_after_organize_keeps_the_renamed_items_records(Moved1369::ImageFile);
}

struct Folder1246ShellReset;
impl Drop for Folder1246ShellReset {
    fn drop(&mut self) {
        crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER.with(|hook| *hook.borrow_mut() = None);
    }
}
fn folder1246_fake_shell(
    calls: std::rc::Rc<std::cell::Cell<usize>>,
    success: bool,
) -> Folder1246ShellReset {
    crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, target, name| {
            calls.set(calls.get() + 1);
            let (tx, rx) = mpsc::channel();
            if success {
                let new_path = target.with_file_name(name);
                assert!(
                    target.starts_with(std::env::temp_dir())
                        || target.to_string_lossy().contains(".tmp")
                );
                std::fs::rename(&target, &new_path).unwrap();
                tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
                    target,
                    new_path,
                    operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(
                        0,
                        Ok(false),
                        0,
                    ),
                    converted_archive_rels: Vec::new(),
                    converted_archive_enumeration_incomplete: false,
                    origin_destination_was_absent: true,
                }))
                .unwrap();
            } else {
                tx.send(Err("injected Shell failure".into())).unwrap();
            }
            rx
        }))
    });
    Folder1246ShellReset
}
fn folder1246_finish(app: &mut App, ctx: &eframe::egui::Context) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while app.rename_pending.is_some()
        || app.rename_migration_in_flight.is_some()
        || !app.rename_migration_queue.is_empty()
    {
        assert!(std::time::Instant::now() < deadline);
        let front = app.foreground_viewer_context_id().unwrap();
        app.with_owner_viewer_context(front, |app| {
            app.poll_rename_pending(ctx);
            app.poll_rename_migration_pending(ctx);
        })
        .unwrap();
        std::thread::yield_now();
    }
}
#[test]
fn folder1246_waits_for_overlapping_generic_jobs_but_not_boot_retry_or_collections() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for state in 0..5 {
        for mapping in 0..6 {
            let mut env = setup_app();
            let root = env.tmp.path().to_path_buf();
            env.rename_migration_journal_admission =
                crate::app::RenameMigrationJournalAdmission::Durable;
            let a = root.join("A");
            let b = root.join("B");
            let c = root.join("C");
            std::fs::create_dir(&b).unwrap();
            let (old, new) = match mapping {
                0 => (a.clone(), c.clone()),
                1 => (c.clone(), a.clone()),
                2 => (a.join("x"), a.join("y")),
                3 => {
                    let mut drive = crate::path_key::normalize_keep_drive(&a);
                    if drive.as_bytes().get(1) == Some(&b':') {
                        let letter = if drive.starts_with('c') { "d" } else { "c" };
                        drive.replace_range(..1, letter);
                    }
                    (PathBuf::from(drive), c.clone())
                }
                4 => (root.clone(), root.with_file_name("OTHERCASE")),
                _ => (root.join("A2"), c.clone()),
            };
            let mut job = rename_key_migration::PathMigrationJob::shell_rename(old, new, true);
            let (_sender, rx) = mpsc::channel();
            match state {
                0 => env.rename_migration_queue.push_back(job),
                1 => {
                    env.rename_migration_in_flight =
                        Some(RenameMigrationInFlight::Generic { job, rx })
                }
                2 => env.rename_migration_boot_retry.push(job),
                3 => {
                    job.generic_pending = false;
                    env.rename_migration_queue.push_back(job);
                }
                _ => {
                    job.generic_pending = false;
                    let (_tx, rx) = crossbeam_channel::unbounded();
                    env.rename_migration_in_flight =
                        Some(RenameMigrationInFlight::Collection { job, rx });
                }
            }
            let calls = std::rc::Rc::new(std::cell::Cell::new(0));
            let _hook = folder1246_fake_shell(calls.clone(), false);
            let ctx = eframe::egui::Context::default();
            let front = env.foreground_viewer_context_id().unwrap();
            env.with_owner_viewer_context(front, |app| {
                app.start_rename_item_after_confirmation(&ctx, None, b.clone(), "A".into(), false)
            })
            .unwrap();
            let waiting = state <= 1 && mapping < 5;
            assert_eq!(
                matches!(
                    env.rename_pending.as_ref().unwrap().rx,
                    RenamePhase::WaitingForMigration { .. }
                ),
                waiting,
                "{state}/{mapping}"
            );
            if waiting {
                for _ in 0..3 {
                    env.poll_rename_pending(&ctx);
                    assert_eq!(calls.get(), 0);
                }
                // Deliberately keep the existing migration uncompleted; shutting down must drop the request.
                env.rename_pending = None;
                assert!(b.exists());
                assert!(!a.exists());
            } else {
                env.rename_migration_queue.clear();
                env.rename_migration_in_flight = None;
                folder1246_finish(&mut env, &ctx);
                assert_eq!(calls.get(), 1);
            }
        }
    }
}
#[test]
fn folder1246_waiting_exit_preserves_rows_and_reloaded_journal_can_finish_then_rename() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    env.rename_migration_journal_admission = crate::app::RenameMigrationJournalAdmission::Durable;
    let a = data.join("A");
    let b = data.join("B");
    let c = data.join("C");
    std::fs::create_dir(&b).unwrap();
    for (root, value) in [(&a, "A"), (&b, "B")] {
        env.tags_db
            .as_mut()
            .unwrap()
            .set_item_tags(
                &crate::tags_db::item_key_for_path(&root.join("page.jpg")),
                [value],
                crate::tags_db::source::EDIT,
            )
            .unwrap();
        crate::book_page_origin::OriginWriter::new(&data)
            .prepare_destination(
                &root.join("page.jpg"),
                crate::book_page_origin::BookPageOrigin::Recorded(
                    crate::book_page_origin::PageOrigin::File(data.join(value)),
                ),
            )
            .unwrap();
    }
    let job = rename_key_migration::PathMigrationJob::shell_rename(a.clone(), c.clone(), true);
    rename_key_migration::journal_save(&data, std::slice::from_ref(&job)).unwrap();
    env.rename_migration_queue.push_back(job);
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let _hook = folder1246_fake_shell(calls.clone(), true);
    let ctx = eframe::egui::Context::default();
    let front = env.foreground_viewer_context_id().unwrap();
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, b.clone(), "A".into(), false)
    })
    .unwrap();
    assert!(matches!(
        env.rename_pending.as_ref().unwrap().rx,
        RenamePhase::WaitingForMigration { .. }
    ));
    env.poll_rename_pending(&ctx);
    env.rename_pending = None;
    assert_eq!(calls.get(), 0);
    assert!(b.exists());
    for (root, value) in [(&a, "A"), (&b, "B")] {
        assert_eq!(
            env.tags_db
                .as_ref()
                .unwrap()
                .get_item_tags(&crate::tags_db::item_key_for_path(&root.join("page.jpg")))[0]
                .tag,
            value
        );
        assert_eq!(
            crate::book_page_origin::read(&data, &root.join("page.jpg")).unwrap(),
            Some(crate::book_page_origin::PageOrigin::File(data.join(value)))
        );
    }
    let jobs = rename_key_migration::journal_load(&data).unwrap();
    assert_eq!(jobs.len(), 1);
    let report = rename_key_migration::run_at_with_shape(&data, &a, &c, true);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    env.rename_migration_queue.clear();
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, b.clone(), "A".into(), false)
    })
    .unwrap();
    folder1246_finish(&mut env, &ctx);
    assert_eq!(calls.get(), 1);
    assert!(a.exists());
    assert!(!b.exists());
    for (root, value) in [(&c, "A"), (&a, "B")] {
        assert_eq!(
            env.tags_db
                .as_ref()
                .unwrap()
                .get_item_tags(&crate::tags_db::item_key_for_path(&root.join("page.jpg")))[0]
                .tag,
            value
        );
        assert_eq!(
            crate::book_page_origin::read(&data, &root.join("page.jpg")).unwrap(),
            Some(crate::book_page_origin::PageOrigin::File(data.join(value)))
        );
    }
}
#[test]
fn folder1246_adoption_discards_old_child_sidecars_and_media_but_keeps_parent_backup() {
    let mut env = setup_app();
    let root = env.tmp.path().to_path_buf();
    let a = root.join("A");
    let child = a.join("child");
    let mut parent = crate::sidecar::SidecarFile::new(root.clone());
    parent.set_tags("a", ["old-folder"]);
    env.sidecars.insert(root.clone(), parent);
    for folder in [&a, &child] {
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_tags("page.jpg", ["must-not-write-new-owner"]);
        env.sidecars.insert(folder.clone(), sidecar);
    }
    let key = crate::path_key::normalize_keep_drive(&child.join("video.mp4"));
    env.settings.video_watched_to_end.insert(key.clone());
    env.settings.video_resume_positions.insert(
        key.clone(),
        crate::settings::VideoResumePosition::Media(12.0),
    );
    let mut parked = result(&a, StaleDestinationScope::All);
    parked.report.range = StaleDestinationRange::Folder;
    parked.report.parked_path = rename_key_migration::stale_destination_parked_path_in_range(
        &a,
        "20261228-213045",
        StaleDestinationRange::Folder,
    );
    parked
        .sidecar_pairs
        .push((a.clone(), parked.report.parked_path.clone()));
    env.adopt_stale_destination_parking(&a, parked);
    assert!(!env.sidecars.contains_key(&a));
    assert!(!env.sidecars.contains_key(&child));
    assert!(env.sidecars.contains_key(&root));
    let parent_items = env.sidecars[&root].items();
    assert_eq!(parent_items.len(), 1);
    assert!(!parent_items.contains_key("a"));
    assert_eq!(
        parent_items["a (前の項目 20261228-213045)"].tags,
        Some(vec!["#old-folder".into()])
    );
    assert!(!env.settings.video_watched_to_end.contains(&key));
    assert!(!env.settings.video_resume_positions.contains_key(&key));
}

fn folder1246_record_page(app: &mut App, data: &Path, page: &Path, value: f32, label: &str) {
    app.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(
            &crate::adjustment_db::normalize_path(page),
            &crate::adjustment::AdjustParams {
                brightness: value,
                ..Default::default()
            },
        )
        .unwrap();
    crate::book_page_origin::OriginWriter::new(data)
        .prepare_destination(
            page,
            crate::book_page_origin::BookPageOrigin::Recorded(
                crate::book_page_origin::PageOrigin::File(data.join(label)),
            ),
        )
        .unwrap();
}
#[test]
fn folder1246_overlapping_sequences_wait_then_preserve_adjustments_and_origins() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for case in 0..6 {
        if case == 3 && !cfg!(windows) {
            continue;
        }
        let mut env = setup_app();
        let data = env.tmp.path().to_path_buf();
        env.rename_migration_journal_admission =
            crate::app::RenameMigrationJournalAdmission::Durable;
        let base = if case == 5 {
            data.join("Q")
        } else if case == 4 {
            data.join("parent")
        } else {
            data.clone()
        };
        let a = base.join("A");
        let b = base.join("B");
        let c = base.join("C");
        std::fs::create_dir_all(&b).unwrap();
        let (old, new, prior, source_b, parked_expected) = match case {
            0 => (
                a.clone(),
                c.clone(),
                a.join("p.jpg"),
                b.join("p.jpg"),
                false,
            ),
            1 => (c.clone(), a.clone(), c.join("p.jpg"), b.join("p.jpg"), true),
            2 => (
                a.join("x"),
                a.join("y"),
                a.join("x/p.jpg"),
                b.join("p.jpg"),
                true,
            ),
            3 => {
                let mut foreign = crate::path_key::normalize_keep_drive(&a);
                if foreign.as_bytes().get(1) == Some(&b':') {
                    let letter = if foreign.starts_with('c') { "d" } else { "c" };
                    foreign.replace_range(..1, letter);
                }
                let old = PathBuf::from(foreign);
                let new = old.with_file_name("C");
                (old.clone(), new, old.join("p.jpg"), b.join("p.jpg"), true)
            }
            4 => (
                data.join("Parent"),
                base.clone(),
                data.join("Parent/A/p.jpg"),
                data.join("Parent/B/p.jpg"),
                true,
            ),
            _ => (
                data.join("P"),
                base.clone(),
                data.join("P/A/p.jpg"),
                data.join("P/B/p.jpg"),
                true,
            ),
        };
        folder1246_record_page(&mut env, &data, &prior, 11.0, "prior");
        folder1246_record_page(&mut env, &data, &source_b, 22.0, "B-origin");
        if case == 3 {
            folder1246_record_page(&mut env, &data, &a.join("p.jpg"), 33.0, "local-prior");
        }
        let job =
            rename_key_migration::PathMigrationJob::shell_rename(old.clone(), new.clone(), true);
        env.rename_migration_queue.push_back(job);
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let _hook = folder1246_fake_shell(calls.clone(), true);
        let ctx = eframe::egui::Context::default();
        let front = env.foreground_viewer_context_id().unwrap();
        env.with_owner_viewer_context(front, |app| {
            app.start_rename_item_after_confirmation(&ctx, None, b.clone(), "A".into(), false)
        })
        .unwrap();
        assert!(
            matches!(
                env.rename_pending.as_ref().unwrap().rx,
                RenamePhase::WaitingForMigration { .. }
            ),
            "{case}"
        );
        env.poll_rename_pending(&ctx);
        assert_eq!(calls.get(), 0);
        let first = rename_key_migration::run_at_with_shape(&data, &old, &new, true);
        assert!(first.errors.is_empty(), "{case}: {:?}", first.errors);
        env.rename_migration_queue.clear();
        folder1246_finish(&mut env, &ctx);
        assert_eq!(calls.get(), 1);
        let current = a.join("p.jpg");
        assert_eq!(
            env.adjustment_db
                .as_ref()
                .unwrap()
                .get_page_params(&crate::adjustment_db::normalize_path(&current))
                .unwrap()
                .brightness,
            22.0
        );
        assert_eq!(
            crate::book_page_origin::read(&data, &current).unwrap(),
            Some(crate::book_page_origin::PageOrigin::File(
                data.join("B-origin")
            ))
        );
        let db = rusqlite::Connection::open(data.join("adjustment.db")).unwrap();
        let keys = db
            .prepare("SELECT page_path FROM page_params")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let marked = keys
            .iter()
            .filter(|key| key.contains(" (前の項目 "))
            .collect::<Vec<_>>();
        assert_eq!(!marked.is_empty(), parked_expected, "{case}");
        for key in &marked {
            let value = env
                .adjustment_db
                .as_ref()
                .unwrap()
                .get_page_params(key)
                .unwrap()
                .brightness;
            assert_eq!(value, if case == 3 { 33.0 } else { 11.0 });
            assert!(
                crate::book_page_origin::read(&data, Path::new(key))
                    .unwrap()
                    .is_some()
            );
        }
        let rows: usize = rusqlite::Connection::open(data.join("book_page_origin.db"))
            .unwrap()
            .query_row("SELECT COUNT(*) FROM book_page_origins", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            rows,
            if case == 3 { 3 } else { 2 },
            "origins cannot disappear, case {case}"
        );
    }
}
#[test]
fn folder1246_waiting_does_not_stop_fifo_migration_after_book_writer_finishes() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let a = data.join("A");
    let b = data.join("B");
    let c = data.join("C");
    std::fs::create_dir(&b).unwrap();
    env.rename_migration_journal_admission = crate::app::RenameMigrationJournalAdmission::Durable;
    folder1246_record_page(&mut env, &data, &a.join("p.jpg"), 11.0, "A-origin");
    folder1246_record_page(&mut env, &data, &b.join("p.jpg"), 22.0, "B-origin");
    env.rename_migration_queue
        .push_back(rename_key_migration::PathMigrationJob::shell_rename(
            a.clone(),
            c.clone(),
            true,
        ));
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let _hook = folder1246_fake_shell(calls.clone(), true);
    let ctx = eframe::egui::Context::default();
    let front = env.foreground_viewer_context_id().unwrap();
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, b, "A".into(), false)
    })
    .unwrap();

    env.settings.book_root = Some(data.clone());
    let scope = env.shelf_scope();
    let page = crate::books::BookAppendPage {
        source: crate::books::BookPageSource::File {
            src: data.join("not-read.jpg"),
            original_name: "not-read.jpg".into(),
        },
        origin: crate::book_page_origin::BookPageOrigin::None,
    };
    env.with_owner_viewer_context(front, |app| {
        assert!(!app.start_book_append_to_named_with_scope(&ctx, scope, "A".into(), vec![page], 0))
    })
    .unwrap();
    assert!(env.book_op_pending.is_none());
    let (_tx, rx) = mpsc::channel();
    env.book_op_pending = Some(crate::books::BookOpPending {
        rx,
        intent: crate::books::BookOpIntent::SourceMutation,
        shelf_scope: None,
    });
    env.try_start_next_rename_migration();
    assert!(env.rename_migration_in_flight.is_none());
    assert_eq!(calls.get(), 0);
    env.book_op_pending = None;
    env.try_start_next_rename_migration();
    assert!(matches!(
        env.rename_migration_in_flight,
        Some(RenameMigrationInFlight::Generic { .. })
    ));
    folder1246_finish(&mut env, &ctx);
    assert_eq!(calls.get(), 1);
    assert_eq!(
        crate::book_page_origin::read(&data, &c.join("p.jpg")).unwrap(),
        Some(crate::book_page_origin::PageOrigin::File(
            data.join("A-origin")
        ))
    );
    assert_eq!(
        crate::book_page_origin::read(&data, &a.join("p.jpg")).unwrap(),
        Some(crate::book_page_origin::PageOrigin::File(
            data.join("B-origin")
        ))
    );
}

#[test]
fn folder1246_book_result_adopts_preparation_before_video_moves_even_after_fs_failure() {
    for success in [false, true] {
        let mut env = setup_app();
        let root = env.tmp.path().to_path_buf();
        let a = root.join("A");
        let b = root.join("B");
        let ap = a.join("v.mp4");
        let bp = b.join("v.mp4");
        let ak = crate::path_key::normalize_keep_drive(&ap);
        let bk = crate::path_key::normalize_keep_drive(&bp);
        env.settings.video_resume_positions.insert(
            ak.clone(),
            crate::settings::VideoResumePosition::Media(11.0),
        );
        env.settings.video_resume_positions.insert(
            bk.clone(),
            crate::settings::VideoResumePosition::Media(22.0),
        );
        let memory = env.stale_destination_memory_has_rows(&a, StaleDestinationRange::Folder);
        let parking = park_book_destination_at(&root, &b, &a, false, Default::default(), memory);
        assert_eq!(parking.report.scope, StaleDestinationScope::All);
        let output = if success {
            crate::books::BookOpResult::Renamed {
                old_name: "B".into(),
                new_name: "A".into(),
                source_folder: b.clone(),
                target_folder: a.clone(),
                edit_moves: Vec::new(),
                video_moves: vec![crate::books::BookPathMapping { from: bp, to: ap }],
                bookmark_migration_journal_id: None,
                metadata: Default::default(),
                parking: Some(Box::new(parking)),
            }
        } else {
            crate::books::BookOpResult::RenamePreparationFailed {
                destination: a,
                parking: Box::new(parking),
                error: "injected FS failure".into(),
            }
        };
        let tx = env.hold_book_structure_for_test();
        tx.send(Ok(output)).unwrap();
        env.poll_book_structural_op(&eframe::egui::Context::default());
        assert_eq!(
            env.settings.video_resume_positions.get(&ak),
            if success {
                Some(&crate::settings::VideoResumePosition::Media(22.0))
            } else {
                None
            }
        );
        assert_eq!(
            env.settings.video_resume_positions.get(&bk),
            if success {
                None
            } else {
                Some(&crate::settings::VideoResumePosition::Media(22.0))
            }
        );
    }
}

#[test]
fn folder1246_swap_names_waits_for_prior_metadata_and_keeps_both_owners() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let x = data.join("X");
    let y = data.join("Y");
    let t = data.join("T");
    std::fs::create_dir(&x).unwrap();
    std::fs::create_dir(&y).unwrap();
    env.rename_migration_journal_admission = crate::app::RenameMigrationJournalAdmission::Durable;
    folder1246_record_page(&mut env, &data, &x.join("p.jpg"), 11.0, "X-origin");
    folder1246_record_page(&mut env, &data, &y.join("p.jpg"), 22.0, "Y-origin");
    let mut blocker = rename_key_migration::PathMigrationJob::shell_rename(
        data.join("unrelated"),
        data.join("unrelated2"),
        false,
    );
    blocker.generic_pending = false;
    let (_hold, rx) = crossbeam_channel::unbounded();
    env.rename_migration_in_flight = Some(RenameMigrationInFlight::Collection { job: blocker, rx });
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let _hook = folder1246_fake_shell(calls.clone(), true);
    let ctx = eframe::egui::Context::default();
    let front = env.foreground_viewer_context_id().unwrap();
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, x.clone(), "T".into(), false)
    })
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while env.rename_pending.is_some() {
        assert!(std::time::Instant::now() < deadline);
        env.poll_rename_pending(&ctx);
        std::thread::yield_now();
    }
    assert_eq!(calls.get(), 1);
    assert!(!env.rename_migration_queue.is_empty());
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, y.clone(), "X".into(), false)
    })
    .unwrap();
    assert!(matches!(
        env.rename_pending.as_ref().unwrap().rx,
        RenamePhase::WaitingForMigration { .. }
    ));
    assert_eq!(calls.get(), 1);
    env.rename_migration_in_flight = None;
    while env.rename_pending.is_some() {
        assert!(std::time::Instant::now() < deadline);
        env.poll_rename_pending(&ctx);
        env.poll_rename_migration_pending(&ctx);
        std::thread::yield_now();
    }
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, t, "Y".into(), false)
    })
    .unwrap();
    folder1246_finish(&mut env, &ctx);
    assert_eq!(calls.get(), 3);
    for (root, value, label) in [(&x, 22.0, "Y-origin"), (&y, 11.0, "X-origin")] {
        assert_eq!(
            env.adjustment_db
                .as_ref()
                .unwrap()
                .get_page_params(&crate::adjustment_db::normalize_path(&root.join("p.jpg")))
                .unwrap()
                .brightness,
            value
        );
        assert_eq!(
            crate::book_page_origin::read(&data, &root.join("p.jpg")).unwrap(),
            Some(crate::book_page_origin::PageOrigin::File(data.join(label)))
        );
    }
    let rows: usize = rusqlite::Connection::open(data.join("book_page_origin.db"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM book_page_origins", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
}
#[test]
fn folder1246_shell_waits_for_parking_and_enumerates_new_archives_once_after_fs_rename() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let a = data.join("A");
    let b = data.join("B");
    std::fs::create_dir(&b).unwrap();
    env.rename_migration_journal_admission = crate::app::RenameMigrationJournalAdmission::Durable;
    folder1246_record_page(&mut env, &data, &a.join("old.jpg"), 11.0, "old-origin");
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let enum_calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let observed = calls.clone();
    let observed_enum = enum_calls.clone();
    let db_path = data.join("adjustment.db");
    let expected_key = crate::adjustment_db::normalize_path(&a.join("old.jpg"));
    let _reset = Folder1246ShellReset;
    crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, target, name| {
            observed.set(observed.get() + 1);
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            let old: usize = conn
                .query_row(
                    "SELECT COUNT(*) FROM page_params WHERE page_path=?1",
                    [&expected_key],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(old, 0, "parking commits before Shell");
            let new_path = target.with_file_name(name);
            std::fs::rename(&target, &new_path).unwrap();
            assert!(new_path.join("late.rar").exists());
            observed_enum.set(observed_enum.get() + 1);
            let enumeration = rename_key_migration::collect_converted_archive_rels(&new_path);
            assert_eq!(
                enumeration.converted_archive_rels,
                vec![PathBuf::from("late.rar")]
            );
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
                target,
                new_path,
                operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(
                    0,
                    Ok(false),
                    0,
                ),
                converted_archive_rels: enumeration.converted_archive_rels,
                converted_archive_enumeration_incomplete: enumeration.incomplete,
                origin_destination_was_absent: true,
            }))
            .unwrap();
            rx
        }))
    });
    let ctx = eframe::egui::Context::default();
    let front = env.foreground_viewer_context_id().unwrap();
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, b.clone(), "A".into(), false)
    })
    .unwrap();
    assert!(matches!(
        env.rename_pending.as_ref().unwrap().rx,
        RenamePhase::Parking(_)
    ));
    assert_eq!(calls.get(), 0);
    assert_eq!(enum_calls.get(), 0);
    std::fs::write(b.join("late.rar"), b"late archive").unwrap();
    folder1246_finish(&mut env, &ctx);
    assert_eq!(calls.get(), 1);
    assert_eq!(enum_calls.get(), 1);
}

#[test]
fn folder1246_waiting_save_and_cleanup_barriers_release_without_a_rename_deadlock() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for cleanup in [false, true] {
        let mut env = setup_app();
        let data = env.tmp.path().to_path_buf();
        let a = data.join("A");
        let b = data.join("B");
        let c = data.join("C");
        std::fs::create_dir(&b).unwrap();
        env.rename_migration_journal_admission =
            crate::app::RenameMigrationJournalAdmission::Durable;
        folder1246_record_page(&mut env, &data, &a.join("p.jpg"), 11.0, "A-origin");
        folder1246_record_page(&mut env, &data, &b.join("p.jpg"), 22.0, "B-origin");
        env.rename_migration_queue
            .push_back(rename_key_migration::PathMigrationJob::shell_rename(
                a.clone(),
                c.clone(),
                true,
            ));
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let _hook = folder1246_fake_shell(calls.clone(), true);
        let ctx = eframe::egui::Context::default();
        let front = env.foreground_viewer_context_id().unwrap();
        env.with_owner_viewer_context(front, |app| {
            app.start_rename_item_after_confirmation(&ctx, None, b, "A".into(), false)
        })
        .unwrap();
        let driver = if cleanup {
            env.metadata_cleanup_pending = Some(crate::metadata_cleanup::spawn_scan(
                data.clone(),
                data.join("books"),
            ));
            None
        } else {
            let (handle, driver) = crate::tag_write_worker::TagWriteHandle::controlled_for_test();
            handle.submit(crate::tag_write_worker::TagWriteJob {
                path: data.join("unrelated.jpg"),
                kind: crate::tag_write_worker::TagJobKind::Add("pending".into()),
                tag_sidecar: None,
                tx_id: 0,
            });
            env.tag_write_handle = Some(handle);
            Some(driver)
        };
        env.try_start_next_rename_migration();
        assert!(env.rename_migration_in_flight.is_none());
        env.poll_rename_pending(&ctx);
        assert_eq!(calls.get(), 0);
        if cleanup {
            env.metadata_cleanup_pending
                .as_ref()
                .unwrap()
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            env.metadata_cleanup_pending = None;
        } else {
            let driver = driver.unwrap();
            driver.recv_job();
            driver.finish_job();
            env.tag_write_handle
                .as_ref()
                .unwrap()
                .reset_counters_if_idle();
        }
        env.try_start_next_rename_migration();
        assert!(matches!(
            env.rename_migration_in_flight,
            Some(RenameMigrationInFlight::Generic { .. })
        ));
        folder1246_finish(&mut env, &ctx);
        assert_eq!(calls.get(), 1);
        assert!(
            crate::book_page_origin::read(&data, &a.join("p.jpg"))
                .unwrap()
                .is_some()
        );
        assert!(
            crate::book_page_origin::read(&data, &c.join("p.jpg"))
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn folder1246_loaded_old_child_sidecar_is_retired_even_with_backup_off_and_no_database_rows() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let root = env.tmp.path().to_path_buf();
    let a = root.join("A");
    let b = root.join("B");
    env.settings.sidecar_backup_enabled = false;
    env.settings.tag_sidecar_backup_enabled = false;
    let mut sidecar = crate::sidecar::SidecarFile::new(a.clone());
    sidecar.set_tags("p.jpg", ["old-owner"]);
    env.sidecars.insert(a.clone(), sidecar);
    let pending = env
        .start_stale_destination_parking_in_range(
            &eframe::egui::Context::default(),
            None,
            b,
            "A".into(),
            StaleDestinationRange::Folder,
        )
        .unwrap();
    let parking = pending
        .rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap();
    assert_eq!(parking.report.scope, StaleDestinationScope::All);
    assert_eq!(parking.report.migration.rows, 0);
    assert!(parking.sidecar_pairs.is_empty());
    env.adopt_stale_destination_parking(&a, parking);
    assert!(!env.sidecars.contains_key(&a));
    assert!(
        !a.exists(),
        "the old owner must not flush into the replacement folder"
    );
}

#[test]
fn folder1246_clean_and_dirty_sidecar_owners_obey_scope_without_extra_parent_probes() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for state in 0..3 {
        for exists in [false, true] {
            for range in [StaleDestinationRange::Folder, StaleDestinationRange::File] {
                let mut env = setup_app();
                let root = env.tmp.path().to_path_buf();
                let a = root.join("A");
                let b = root.join("B");
                std::fs::create_dir(&a).unwrap();
                env.settings.sidecar_backup_enabled = false;
                env.settings.tag_sidecar_backup_enabled = false;
                let mut owner = crate::sidecar::SidecarFile::new(a.clone());
                if state > 0 {
                    owner.set_tags("p.jpg", ["old"]);
                }
                if state == 1 {
                    assert!(owner.flush_blocking());
                }
                env.sidecars.insert(a.clone(), owner);
                if !exists {
                    std::fs::rename(&a, root.join("outside")).unwrap();
                }
                let memory = env.stale_destination_memory_has_rows(&a, range);
                assert_eq!(memory, state == 2 && range == StaleDestinationRange::Folder);
                let probes = std::cell::Cell::new(0);
                let report = rename_key_migration::park_stale_destination_in_range_with_probes_at(
                    &root,
                    &b,
                    &a,
                    "20261228-213045",
                    range,
                    None,
                    false,
                    false,
                    false,
                    memory,
                    |_| Ok(exists),
                    |_| {
                        probes.set(probes.get() + 1);
                        Ok(false)
                    },
                    |_| panic!("no shared rows"),
                );
                let parked = state == 2 && !exists && range == StaleDestinationRange::Folder;
                assert_eq!(
                    report.scope,
                    if parked {
                        StaleDestinationScope::All
                    } else {
                        StaleDestinationScope::None
                    }
                );
                assert_eq!(report.migration.rows, 0);
                assert_eq!(probes.get(), usize::from(parked));
                env.adopt_stale_destination_parking(
                    &a,
                    ParkingResult {
                        report,
                        sidecars: Vec::new(),
                        sidecar_pairs: Vec::new(),
                    },
                );
                assert_eq!(
                    env.sidecars.contains_key(&a),
                    range == StaleDestinationRange::File || (state == 2 && exists)
                );
            }
        }
    }
}
#[test]
fn folder1246_same_key_does_not_retire_clean_or_dirty_owners() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for dirty in [false, true] {
        let mut env = setup_app();
        let root = env.tmp.path().to_path_buf();
        let a = root.join("A");
        let mut owner = crate::sidecar::SidecarFile::new(a.clone());
        if dirty {
            owner.set_tags("p.jpg", ["old"]);
        }
        env.sidecars.insert(a.clone(), owner);
        env.rename_migration_journal_admission =
            crate::app::RenameMigrationJournalAdmission::Durable;
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let _hook = folder1246_fake_shell(calls, false);
        let ctx = eframe::egui::Context::default();
        let front = env.foreground_viewer_context_id().unwrap();
        env.with_owner_viewer_context(front, |app| {
            app.start_rename_item_after_confirmation(&ctx, None, a, "a".into(), false)
        })
        .unwrap();
        folder1246_finish(&mut env, &ctx);
        assert_eq!(env.sidecars.len(), 1);
        assert_eq!(env.sidecars.values().next().unwrap().is_dirty(), dirty);
    }
}
#[test]
fn folder1246_retiring_empty_owner_prevents_overwriting_the_incoming_sidecar() {
    let mut env = setup_app();
    let root = env.tmp.path().to_path_buf();
    let a = root.join("A");
    let b = root.join("B");
    std::fs::create_dir(&b).unwrap();
    let mut incoming = crate::sidecar::SidecarFile::new(b.clone());
    incoming.set_tags("inherited.jpg", ["incoming"]);
    assert!(incoming.flush_blocking());
    env.sidecars
        .insert(a.clone(), crate::sidecar::SidecarFile::new(a.clone()));
    let mut parking = result(&a, StaleDestinationScope::None);
    parking.report.range = StaleDestinationRange::Folder;
    env.adopt_stale_destination_parking(&a, parking);
    std::fs::rename(&b, &a).unwrap();
    let owner = env
        .sidecars
        .entry(a.clone())
        .or_insert_with(|| crate::sidecar::SidecarFile::load(&a));
    owner.set_tags("new.jpg", ["new"]);
    assert!(owner.flush_blocking());
    let disk = crate::sidecar::SidecarFile::load(&a);
    assert_eq!(
        disk.items()["inherited.jpg"].tags,
        Some(vec!["#incoming".into()])
    );
    assert_eq!(disk.items()["new.jpg"].tags, Some(vec!["#new".into()]));
}

#[test]
fn folder1246_delayed_first_migration_finishes_before_shell_and_later_rar_edit_wins() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let a = data.join("A");
    let b = data.join("B");
    let c = data.join("C");
    std::fs::create_dir(&b).unwrap();
    env.rename_migration_journal_admission = crate::app::RenameMigrationJournalAdmission::Durable;
    let page = |root: &Path| {
        PathBuf::from(format!(
            "{}::p.jpg",
            crate::archive_cache::cache_zip_path_for_data_dir(&data, &root.join("x.rar")).display()
        ))
    };
    for (root, value) in [(&a, 11.0), (&b, 22.0)] {
        env.adjustment_db
            .as_ref()
            .unwrap()
            .set_page_params(
                &crate::adjustment_db::normalize_path(&page(root)),
                &crate::adjustment::AdjustParams {
                    brightness: value,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let mut first =
        rename_key_migration::PathMigrationJob::shell_rename(a.clone(), c.clone(), true);
    first.converted_archive_rels = vec![PathBuf::from("x.rar")];
    env.rename_migration_queue.push_back(first);
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let observed = calls.clone();
    let _reset = Folder1246ShellReset;
    crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, target, name| {
            observed.set(observed.get() + 1);
            let new_path = target.with_file_name(name);
            std::fs::rename(&target, &new_path).unwrap();
            let (tx, rx) = mpsc::channel();
            tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
                target,
                new_path,
                operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(
                    0,
                    Ok(false),
                    0,
                ),
                converted_archive_rels: vec![PathBuf::from("x.rar")],
                converted_archive_enumeration_incomplete: false,
                origin_destination_was_absent: true,
            }))
            .unwrap();
            rx
        }))
    });
    let ctx = eframe::egui::Context::default();
    let front = env.foreground_viewer_context_id().unwrap();
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, b.clone(), "A".into(), false)
    })
    .unwrap();
    for _ in 0..3 {
        env.poll_rename_pending(&ctx);
        assert_eq!(calls.get(), 0);
    }
    let first = rename_key_migration::run_at_with_converted_archives(
        &data,
        &a,
        &c,
        true,
        &[PathBuf::from("x.rar")],
    );
    assert!(first.errors.is_empty());
    env.rename_migration_queue.clear();
    let mut block = rename_key_migration::PathMigrationJob::shell_rename(
        data.join("unused"),
        data.join("unused2"),
        false,
    );
    block.generic_pending = false;
    let (_hold, rx) = crossbeam_channel::unbounded();
    env.rename_migration_in_flight = Some(RenameMigrationInFlight::Collection { job: block, rx });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while env.rename_pending.is_some() {
        assert!(std::time::Instant::now() < deadline);
        env.poll_rename_pending(&ctx);
        std::thread::yield_now();
    }
    assert_eq!(calls.get(), 1);
    env.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(
            &crate::adjustment_db::normalize_path(&page(&a)),
            &crate::adjustment::AdjustParams {
                brightness: 33.0,
                ..Default::default()
            },
        )
        .unwrap();
    env.rename_migration_in_flight = None;
    folder1246_finish(&mut env, &ctx);
    assert_eq!(
        env.adjustment_db
            .as_ref()
            .unwrap()
            .get_page_params(&crate::adjustment_db::normalize_path(&page(&a)))
            .unwrap()
            .brightness,
        33.0
    );
    assert_eq!(
        env.adjustment_db
            .as_ref()
            .unwrap()
            .get_page_params(&crate::adjustment_db::normalize_path(&page(&c)))
            .unwrap()
            .brightness,
        11.0
    );
}

/// The book manager entry itself must park the old book: calling the store function
/// directly would still pass if the entry stopped parking.
#[test]
fn folder1246_book_manager_entry_parks_the_old_book_before_renaming() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let books = data.join("books");
    let a = books.join("A");
    let b = books.join("B");
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(b.join("p.jpg"), b"B").unwrap();
    env.settings.book_root = Some(books.clone());
    folder1246_record_page(&mut env, &data, &a.join("p.jpg"), 11.0, "A-origin");
    folder1246_record_page(&mut env, &data, &b.join("p.jpg"), 22.0, "B-origin");
    let ctx = eframe::egui::Context::default();
    env.start_book_rename(&ctx, "B".into(), "A".into());
    assert!(
        env.book_structural_op.is_some(),
        "book rename was not admitted"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while env.book_structural_op.is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "book rename did not finish"
        );
        env.poll_book_bookmarks();
        env.poll_book_structural_op(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(a.join("p.jpg").exists());
    assert!(!b.exists());
    let rows = |file: &str, sql: &str| {
        let db = rusqlite::Connection::open(data.join(file)).unwrap();
        let mut statement = db.prepare(sql).unwrap();
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    let is_parked = |key: &str| key.contains("/a (前の項目 ") && key.ends_with("/p.jpg");
    let params = rows(
        "adjustment.db",
        "SELECT page_path, params_json FROM page_params",
    );
    assert_eq!(params.len(), 2, "{params:?}");
    for (key, _) in &params {
        let value = env
            .adjustment_db
            .as_ref()
            .unwrap()
            .get_page_params(key)
            .unwrap()
            .brightness;
        let new_page = key == &crate::adjustment_db::normalize_path(&a.join("p.jpg"));
        assert!(new_page || is_parked(key), "{key}");
        assert_eq!(value, if new_page { 22.0 } else { 11.0 }, "{key}");
    }
    let origins = rows(
        "book_page_origin.db",
        "SELECT page_key, container FROM book_page_origins",
    );
    assert_eq!(origins.len(), 2, "{origins:?}");
    for (key, _) in &origins {
        let new_page = key == &crate::path_key::normalize_keep_drive(&a.join("p.jpg"));
        assert!(new_page || is_parked(key), "{key}");
        assert_eq!(
            crate::book_page_origin::read(&data, Path::new(key)).unwrap(),
            Some(crate::book_page_origin::PageOrigin::File(
                data.join(if new_page { "B-origin" } else { "A-origin" })
            )),
            "{key}"
        );
    }
}

#[test]
fn rename1381_book_manager_entry_adopts_cache_and_keeps_root_services() {
    use crate::book_composition::{
        BookComposition, BookCompositionService, CompositionPageRef, PageDomain, ReadingDirection,
    };
    use crate::book_scope::BookScopeKey;
    use crate::spread_shift::{ShiftOperation, SpreadShiftPageRef, SpreadShiftService};
    use crate::undo_stack::{TagChange, UndoEntry};
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let books = data.join("books");
    let old = books.join("Old");
    let new = books.join("New");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("p.jpg"), b"page").unwrap();
    std::fs::write(old.join("book.rar"), b"rar fixture").unwrap();
    let cache = |root: &Path| {
        crate::archive_cache::cache_zip_path_for_data_dir(&data, &root.join("book.rar"))
    };
    let old_cache = cache(&old);
    let new_cache = cache(&new);
    let old_key = crate::adjustment_db::zip_entry_key(&old_cache, "p.jpg");
    let new_key = crate::adjustment_db::zip_entry_key(&new_cache, "p.jpg");
    let marked_relative = Path::new("removed (前の項目 20261228-213045)/book.rar");
    let marked_source = old.join(marked_relative);
    let marked_cache = |root: &Path| {
        crate::archive_cache::cache_zip_path_for_data_dir(&data, &root.join(marked_relative))
    };
    let old_marked_key = crate::adjustment_db::zip_entry_key(&marked_cache(&old), "p.jpg");
    let new_marked_key = crate::adjustment_db::zip_entry_key(&marked_cache(&new), "p.jpg");
    crate::content_identity::open_ledger_connection_at(&data.join("content_identity.db"))
        .unwrap()
        .execute(
            "INSERT INTO edit_origin(file_key,size,head_hash,hashed_mtime,kind,last_edit_at) VALUES (?1,0,'',0,'convertible',0)",
            [crate::path_key::normalize_keep_drive(&marked_source)],
        ).unwrap();
    env.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(
            &old_key,
            &crate::adjustment::AdjustParams {
                brightness: 23.0,
                ..Default::default()
            },
        )
        .unwrap();
    env.adjusted_page_keys.insert(old_key.clone());
    env.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(
            &old_marked_key,
            &crate::adjustment::AdjustParams {
                brightness: 31.0,
                ..Default::default()
            },
        )
        .unwrap();
    env.adjusted_page_keys.insert(old_marked_key.clone());
    env.rating_db.as_ref().unwrap().set(&old_key, 4).unwrap();
    for key in [&old_key, &old_marked_key] {
        let angle = crate::rotation_db::Rotation::Cw90;
        env.rotation_db
            .as_ref()
            .unwrap()
            .set_key(key, angle)
            .unwrap();
        env.rotation_page_keys.insert(key.clone(), angle);
    }
    env.rating_session_writes.insert(
        old_key.clone(),
        crate::app::RatingSessionWrite {
            generation: 1,
            stars: 4,
            explicit_user: true,
        },
    );
    env.meta_undo.push(UndoEntry::Tag {
        changes: [&old_key, &old_marked_key]
            .into_iter()
            .map(|key| TagChange {
                path: PathBuf::from(key),
                tag_sidecar: None,
                before: vec![],
                after: vec!["#tag".into()],
            })
            .collect(),
        summary: "tag".into(),
    });
    let (shift, shift_owner) = SpreadShiftService::spawn_at(data.clone(), None).unwrap();
    let (composition, composition_owner) =
        BookCompositionService::spawn_at(data.clone(), None).unwrap();
    let root_domain = PageDomain::ImageFolder;
    let cache_domain = PageDomain::ArchiveLevel {
        prefix: String::new(),
    };
    let root_ref = CompositionPageRef::RelativePath {
        path: "p.jpg".into(),
    };
    let cache_ref = CompositionPageRef::ArchiveEntry {
        entry_name: "p.jpg".into(),
    };
    let root_anchor = SpreadShiftPageRef::RelativePath("p.jpg".into());
    let cache_anchor = SpreadShiftPageRef::ArchiveEntry("p.jpg".into());
    let timeout = std::time::Duration::from_secs(10);
    for (path, domain, page, anchor) in [
        (&old, &root_domain, &root_ref, &root_anchor),
        (&old_cache, &cache_domain, &cache_ref, &cache_anchor),
    ] {
        let scope = BookScopeKey::folder(path).unwrap();
        let reply = composition
            .save(
                scope.clone(),
                domain.clone(),
                BookComposition::new(ReadingDirection::Rtl, vec![page.clone()]),
            )
            .recv_timeout(timeout)
            .unwrap();
        assert!(reply.status.is_ok(), "{:?}", reply.status);
        let sequence = shift
            .set_shift(
                scope.clone(),
                anchor.clone(),
                ShiftOperation {
                    context_id: crate::app::ViewerContextId::for_test(1),
                    items_generation: 1,
                    operation_sequence: 1,
                },
            )
            .unwrap();
        let reply = shift
            .read_after(scope, sequence)
            .recv_timeout(timeout)
            .unwrap();
        assert_eq!(reply.row, Some(anchor.clone()));
    }
    env.spread_shift_service = Some(shift.clone());
    env.book_composition_service = Some(composition.clone());
    let bookmarks_path = data.join("book_bookmarks.db");
    crate::book_bookmarks::ensure_schema_at(&bookmarks_path).unwrap();
    let bookmarks = rusqlite::Connection::open(&bookmarks_path).unwrap();
    for (path, kind, page_kind, title) in [
        (&old, "compiled_book", "relative_path", "root"),
        (&old_cache, "zip", "archive_entry", "cache"),
    ] {
        bookmarks.execute("INSERT INTO book_bookmarks(container_key,container_path,container_kind,page_kind,page_value,page_key,page_index_hint,created_at_ms,title) VALUES (?1,?2,?3,?4,'p.jpg','p.jpg',0,1,?5)", rusqlite::params![crate::book_bookmarks::container_key(path),path.to_string_lossy(),kind,page_kind,title]).unwrap();
    }
    let history_db =
        crate::reading_history_db::ReadingHistoryDb::open_at(data.join("reading_history.db"))
            .unwrap();
    history_db
        .upsert(
            crate::reading_history_db::ReadingHistoryEntry::new(
                old_cache.clone(),
                crate::reading_history_db::ReadingHistoryKind::Zip,
                None,
                "cache-history".into(),
                Some(1),
                Some(2),
            ),
            100,
        )
        .unwrap();
    let ctx = eframe::egui::Context::default();
    env.start_book_rename(&ctx, "Old".into(), "New".into());
    assert!(env.book_structural_op.is_some());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while env.book_structural_op.is_some() || !env.book_bookmark_pending_requests.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "rename or bookmark adoption stalled: op={} bookmarks={:?} spread_shift={} writers={}",
            env.book_structural_op.is_some(),
            env.book_bookmark_pending_requests,
            shift.is_busy(),
            env.rename_migration_writers_busy(),
        );
        // A frame takes the spread-shift save replies before it polls the book
        // operation; without that the rename waits for its own preparation.
        env.poll_spread_shift_service();
        env.poll_book_bookmarks();
        env.poll_book_structural_op(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(new.join("book.rar").is_file() && !old.exists());
    let adjustment = env.adjustment_db.as_ref().unwrap();
    assert!(adjustment.get_page_params(&old_key).is_none());
    assert_eq!(
        adjustment.get_page_params(&new_key).unwrap().brightness,
        23.0
    );
    assert!(!env.adjusted_page_keys.contains(&old_key));
    assert!(env.adjusted_page_keys.contains(&new_key));
    assert!(!env.adjusted_page_keys.contains(&old_marked_key));
    assert!(env.adjusted_page_keys.contains(&new_marked_key));
    assert!(adjustment.get_page_params(&old_marked_key).is_none());
    assert_eq!(
        adjustment
            .get_page_params(&new_marked_key)
            .unwrap()
            .brightness,
        31.0
    );
    assert!(!env.rating_session_writes.contains_key(&old_key));
    assert_eq!(env.rating_session_value_for_key(&new_key), Some(4));
    assert_eq!(env.rating_db.as_ref().unwrap().get(&new_key), 4);
    assert_eq!(env.rating_db.as_ref().unwrap().get(&old_key), 0);
    for (from, to) in [(&old_key, &new_key), (&old_marked_key, &new_marked_key)] {
        assert!(!env.rotation_page_keys.contains_key(from));
        assert_eq!(
            env.rotation_page_keys.get(to),
            Some(&crate::rotation_db::Rotation::Cw90)
        );
        let rotations = env.rotation_db.as_ref().unwrap();
        assert!(rotations.get_key(from).is_none());
        assert_eq!(
            rotations.get_key(to),
            Some(crate::rotation_db::Rotation::Cw90)
        );
    }
    let Some(UndoEntry::Tag { changes, .. }) = env.meta_undo.peek_undo() else {
        panic!("undo")
    };
    assert_eq!(
        crate::adjustment_db::normalize_path(&changes[0].path),
        new_key
    );
    assert_eq!(
        crate::adjustment_db::normalize_path(&changes[1].path),
        new_marked_key
    );
    // FIFO reads fence both service-owned root updates before inspecting SQLite.
    for (path, domain, page, anchor) in [
        (&new, &root_domain, &root_ref, &root_anchor),
        (&new_cache, &cache_domain, &cache_ref, &cache_anchor),
    ] {
        let scope = BookScopeKey::folder(path).unwrap();
        let reply = composition
            .prepare(scope.clone(), domain.clone())
            .recv_timeout(timeout)
            .unwrap();
        let _ = reply.status.unwrap().unwrap();
        let reply = shift
            .read_after(scope, shift.watermarks().admitted)
            .recv_timeout(timeout)
            .unwrap();
        assert_eq!(reply.row, Some(anchor.clone()));
        let key = crate::path_key::normalize_keep_drive(path);
        let comps = rusqlite::Connection::open(data.join("book_composition.db")).unwrap();
        let rows = crate::book_composition::store::load_rows(&comps).unwrap();
        assert_eq!(rows[&key].composition.page_order, vec![page.clone()]);
        let shifts = rusqlite::Connection::open(data.join("spread_shift.db")).unwrap();
        let wire: String = shifts
            .query_row(
                "SELECT anchor_ref FROM spread_shifts WHERE path=?1",
                [&key],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<SpreadShiftPageRef>(&wire).unwrap(),
            *anchor
        );
        let title: String = bookmarks
            .query_row(
                "SELECT title FROM book_bookmarks WHERE container_key=?1 AND page_value='p.jpg'",
                [&key],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(title, if path == &new { "root" } else { "cache" });
    }
    let history = rusqlite::Connection::open(data.join("reading_history.db")).unwrap();
    let stored: String = history
        .query_row(
            "SELECT path FROM reading_history WHERE key=?1",
            [crate::path_key::normalize_keep_drive(&new_cache)],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(PathBuf::from(stored), new_cache);
    for path in [&old, &old_cache] {
        let key = crate::path_key::normalize_keep_drive(path);
        let comps = rusqlite::Connection::open(data.join("book_composition.db")).unwrap();
        assert!(
            !crate::book_composition::store::load_rows(&comps)
                .unwrap()
                .contains_key(&key)
        );
        let shifts = rusqlite::Connection::open(data.join("spread_shift.db")).unwrap();
        assert_eq!(
            shifts
                .query_row(
                    "SELECT COUNT(*) FROM spread_shifts WHERE path=?1",
                    [&key],
                    |r| r.get::<_, usize>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            bookmarks
                .query_row(
                    "SELECT COUNT(*) FROM book_bookmarks WHERE container_key=?1",
                    [&key],
                    |r| r.get::<_, usize>(0)
                )
                .unwrap(),
            0
        );
    }
    composition_owner.shutdown_and_join();
    shift_owner.shutdown_and_join();
}

#[test]
#[cfg(windows)]
fn rename1381_book_manager_preserves_parked_cache_reader_edits_and_pending_reconcile() {
    use crate::app::page_edit_snapshot::{
        PageEditSnapshot, PageKeyOrder, ReconcilePending, ReconcileStatus,
    };
    use crate::rename_key_migration::resume_identity_tests::archive_pages;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let books = data.join("books");
    let old = books.join("Old");
    let new = books.join("New");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("book.rar"), b"rar fixture").unwrap();
    let cache = |root: &Path| {
        crate::archive_cache::cache_zip_path_for_data_dir(&data, &root.join("book.rar"))
    };
    let old_cache = cache(&old);
    let new_cache = cache(&new);
    let old_key = crate::adjustment_db::zip_entry_key(&old_cache, "02.jpg");
    let new_key = crate::adjustment_db::zip_entry_key(&new_cache, "02.jpg");
    let params = crate::adjustment::AdjustParams {
        brightness: 29.0,
        ..Default::default()
    };
    env.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(&old_key, &params)
        .unwrap();
    let stamp = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
    let items = archive_pages(&old_cache, &[]);
    let order = Arc::new(PageKeyOrder::from_items(&items).unwrap());
    let cancel = Arc::new(AtomicBool::new(false));
    let (_prepare_tx, prepare_rx) = std::sync::mpsc::channel();
    let ctx = eframe::egui::Context::default();
    let window = env.push_window_context_for_test(&ctx, 1381001, |owner| {
        owner.current_folder = Some(old_cache.clone());
        owner.items = items;
        owner.thumbnails = (0..owner.items.len())
            .map(|_| crate::app::ThumbnailState::Pending)
            .collect();
        owner.adjustment_page_params.insert(2, params.clone());
        owner.mask_pages.insert(2);
        owner.page_edit_snapshot = Some(Box::new(PageEditSnapshot {
            adjustment: [(old_key.clone(), params.clone())].into_iter().collect(),
            mask: [old_key.clone()].into_iter().collect(),
            order: Arc::clone(&order),
            stamp: Some(stamp),
            ..Default::default()
        }));
        owner.page_edit_reconcile_pending = Some(ReconcileStatus::Running(ReconcilePending {
            context_id: owner.virtual_list_context_id(),
            items_generation: owner.items_generation,
            page_edit_revision: owner.page_edit_revision,
            order: Some(Arc::clone(&order)),
            cancel: Arc::clone(&cancel),
            receiver: prepare_rx,
            started_stamp: stamp,
            retry_attempt: 1,
        }));
    });
    let (generation, revision) = env
        .with_viewer_context_state(window, |owner| {
            (owner.items_generation, owner.page_edit_revision)
        })
        .unwrap();
    // A later normal remount/frame may reconcile the old path by design (§3.10).
    assert!(
        crate::page_edit_write_epoch::PAGE_EDIT_WRITES
            .repaint_context()
            .is_none()
    );
    let completion = crate::books::rename_book_at(&data, &books, "Old", "New").unwrap();
    let crate::books::BookOpResult::Renamed { metadata, .. } = &completion else {
        panic!("rename")
    };
    assert!(metadata.errors.is_empty(), "{:?}", metadata.errors);
    let tx = env.hold_book_structure_for_test();
    tx.send(Ok(completion)).unwrap();
    // Do not run a later reconciliation frame. This tests terminal adoption itself.
    env.poll_book_structural_op(&ctx);
    assert!(env.book_structural_op.is_none());
    assert!(
        env.adjustment_db
            .as_ref()
            .unwrap()
            .get_page_params(&old_key)
            .is_none()
    );
    assert_eq!(
        env.adjustment_db
            .as_ref()
            .unwrap()
            .get_page_params(&new_key)
            .unwrap()
            .brightness,
        29.0
    );
    env.with_viewer_context_state(window, |owner| {
        assert_eq!(owner.current_folder.as_ref(), Some(&old_cache));
        assert_eq!(owner.items_generation, generation);
        assert_eq!(owner.page_edit_revision, revision);
        assert_eq!(owner.page_path_key(2).as_deref(), Some(old_key.as_str()));
        assert_eq!(owner.adjustment_page_params[&2].brightness, 29.0);
        assert!(owner.mask_pages.contains(&2));
        let snapshot = owner.page_edit_snapshot.as_ref().unwrap();
        assert!(Arc::ptr_eq(&snapshot.order, &order));
        assert_eq!(snapshot.stamp, Some(stamp));
        assert_eq!(snapshot.adjustment[&old_key].brightness, 29.0);
        assert!(snapshot.mask.contains(&old_key));
        let Some(ReconcileStatus::Running(pending)) = owner.page_edit_reconcile_pending.as_ref()
        else {
            panic!("reader pending reconcile was replaced")
        };
        assert!(Arc::ptr_eq(&pending.cancel, &cancel));
        assert!(Arc::ptr_eq(pending.order.as_ref().unwrap(), &order));
        assert_eq!(pending.context_id, window);
        assert_eq!(pending.items_generation, generation);
        assert_eq!(pending.page_edit_revision, revision);
        assert_eq!(pending.started_stamp, stamp);
        assert_eq!(pending.retry_attempt, 1);
    })
    .unwrap();
    assert!(!cancel.load(Ordering::Relaxed));
}

/// Timing for `docs/rename-stale-folder-plan.md` section 6. Run by hand:
/// `cargo nextest run -p mimageviewer --lib --run-ignored only --no-capture -E 'test(measure_folder1246)'`
fn measure_folder1246(label: &str, pages: usize, archives: usize, thumbs: usize, stale: bool) {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut env = setup_app();
    let data = env.tmp.path().to_path_buf();
    let (a, b) = (data.join("A"), data.join("B"));
    std::fs::create_dir(&b).unwrap();
    env.settings.sidecar_backup_enabled = true;
    env.settings.tag_sidecar_backup_enabled = true;
    env.rename_migration_journal_admission = crate::app::RenameMigrationJournalAdmission::Durable;
    drop(crate::tags_db::TagsDb::open_at(&data.join("tags.db")).unwrap());

    let archive_name = |i: usize| format!("x{i:05}.{}", if i % 2 == 0 { "rar" } else { "zip" });
    for i in 0..archives {
        std::fs::write(b.join(archive_name(i)), b"archive").unwrap();
    }
    let params = serde_json::to_string(&crate::adjustment::AdjustParams {
        brightness: 12.0,
        ..Default::default()
    })
    .unwrap();
    let mut rows = 0usize;
    for root in [Some(&b), stale.then_some(&a)].into_iter().flatten() {
        let mut keys = (0..pages)
            .map(|i| root.join(format!("p{i:05}.jpg")).display().to_string())
            .collect::<Vec<_>>();
        for i in 0..archives {
            let archive = root.join(archive_name(i));
            let container = if i % 2 == 0 {
                crate::archive_cache::cache_zip_path_for_data_dir(&data, &archive)
            } else {
                archive
            };
            keys.push(format!("{}::p.jpg", container.display()));
        }
        let keys = keys
            .iter()
            .map(|key| crate::adjustment_db::normalize_path(Path::new(key)))
            .collect::<Vec<_>>();
        for (file, sql) in [
            ("rating.db", "INSERT INTO ratings(path,stars) VALUES(?1,3)"),
            (
                "adjustment.db",
                "INSERT INTO page_params(page_path,params_json) VALUES(?1,?2)",
            ),
            (
                "tags.db",
                "INSERT INTO item_tags(item_key,tag,tag_key,applied_at) VALUES(?1,'t','t',1)",
            ),
        ] {
            let mut conn = rusqlite::Connection::open(data.join(file)).unwrap();
            let tx = conn.transaction().unwrap();
            {
                let mut statement = tx.prepare(sql).unwrap();
                for key in &keys {
                    rows += if file == "adjustment.db" {
                        statement.execute([key, &params]).unwrap()
                    } else {
                        statement.execute([key]).unwrap()
                    };
                }
            }
            tx.commit().unwrap();
        }
        let catalog =
            crate::catalog::CatalogDb::open(&crate::catalog::default_cache_dir(), root).unwrap();
        for i in 0..thumbs {
            catalog
                .save_thumb_bytes(
                    &format!("p{i:05}.jpg"),
                    1,
                    1,
                    Some((100, 100)),
                    &[7u8; 20_000],
                    &crate::cover_identity::CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
        }
    }

    // B and the old A both have a saved backup file; then A is moved away.
    if archives > 0 {
        for root in [Some(&b), stale.then_some(&a)].into_iter().flatten() {
            let mut sidecar = crate::sidecar::SidecarFile::new(root.clone());
            for i in 0..archives {
                sidecar.set_tags(&archive_name(i), ["t"]);
            }
            std::fs::create_dir_all(root).unwrap();
            assert!(sidecar.flush_blocking());
            env.sidecars.insert(root.clone(), sidecar);
        }
        if stale {
            std::fs::rename(&a, data.join("moved")).unwrap();
        }
    }

    let shell_at = std::rc::Rc::new(std::cell::Cell::new(None));
    let enumerated = std::sync::Arc::new(std::sync::Mutex::new(None));
    let (at, found) = (shell_at.clone(), enumerated.clone());
    let _reset = Folder1246ShellReset;
    crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, target, name| {
            at.set(Some(std::time::Instant::now()));
            let (tx, rx) = mpsc::channel();
            let found = found.clone();
            std::thread::spawn(move || {
                let new_path = target.with_file_name(name);
                std::fs::rename(&target, &new_path).unwrap();
                let started = std::time::Instant::now();
                let enumeration = rename_key_migration::collect_converted_archive_rels(&new_path);
                *found.lock().unwrap() =
                    Some((started.elapsed(), enumeration.converted_archive_rels.len()));
                let _ = tx.send(Ok(crate::shell_file_ops::ShellRenameOutcome {
                    target,
                    new_path,
                    operation: crate::shell_file_ops::ShellTransferOutcome::test_outcome(
                        0,
                        Ok(false),
                        0,
                    ),
                    converted_archive_rels: enumeration.converted_archive_rels,
                    converted_archive_enumeration_incomplete: enumeration.incomplete,
                    origin_destination_was_absent: true,
                }));
            });
            rx
        }))
    });
    let ctx = eframe::egui::Context::default();
    let front = env.foreground_viewer_context_id().unwrap();
    let started = std::time::Instant::now();
    env.with_owner_viewer_context(front, |app| {
        app.start_rename_item_after_confirmation(&ctx, None, b.clone(), "A".into(), false)
    })
    .unwrap();
    let start_call = started.elapsed();
    let (mut ui_rename, mut ui_migration) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
    while env.rename_pending.is_some()
        || env.rename_migration_in_flight.is_some()
        || !env.rename_migration_queue.is_empty()
    {
        assert!(started.elapsed() < std::time::Duration::from_secs(300));
        env.with_owner_viewer_context(front, |app| {
            let poll = std::time::Instant::now();
            app.poll_rename_pending(&ctx);
            ui_rename = ui_rename.max(poll.elapsed());
            let poll = std::time::Instant::now();
            app.poll_rename_migration_pending(&ctx);
            ui_migration = ui_migration.max(poll.elapsed());
        })
        .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let total = started.elapsed();
    println!(
        "MEASURE {label}: rows={rows} before_shell={:?} total={total:?} enumerate={:?} ui_start={start_call:?} ui_poll_rename_max={ui_rename:?} ui_poll_migration_max={ui_migration:?}",
        shell_at.get().unwrap().duration_since(started),
        enumerated.lock().unwrap(),
    );
    // The measured run must really have moved B and set A aside.
    let conn = rusqlite::Connection::open(data.join("rating.db")).unwrap();
    let count = |like: &str| -> usize {
        conn.query_row(
            "SELECT COUNT(*) FROM ratings WHERE path LIKE ?1",
            [like],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(a.join("mimageviewer.dat").is_file(), archives > 0);
    assert_eq!(count("%/a/p%.jpg"), pages);
    assert_eq!(count("%/b/p%.jpg"), 0);
    assert_eq!(
        count("%/a (前の項目 %)/p%.jpg"),
        if stale { pages } else { 0 }
    );
}

#[test]
#[ignore]
fn measure_folder1246_ten_thousand_pages_with_stale_rows() {
    measure_folder1246("(a) 10000 pages x2, 1000 thumbs", 10_000, 0, 1_000, true);
}

#[test]
#[ignore]
fn measure_folder1246_two_thousand_archives_without_stale_rows() {
    measure_folder1246("(b) 2000 archives, no stale rows", 0, 2_000, 0, false);
}

#[test]
#[ignore]
fn measure_folder1246_two_thousand_archives_with_stale_rows() {
    measure_folder1246(
        "(c) 2000 archives, stale rows, backup on",
        0,
        2_000,
        0,
        true,
    );
}
