use super::*;
use crate::app::tests::phase_c_support::setup_app;
use crate::ui_dialogs::rename_item::RenamePending;

#[test]
fn book_origin1345_folder_cleanup_checks_all_pending_generic_sources() {
    // setup_app owns the process-wide data-dir lock and a disposable override.
    let mut env = setup_app();
    let destination = Path::new("C:/books/A");
    for state in 0..4 {
        for generic_pending in [true, false] {
            for (source, overlaps) in [
                ("c:\\BOOKS\\a", true),
                ("C:/books", true),
                ("C:/books/A/001.jpg", true),
                ("C:/books/Aardvark", false),
                ("C:/elsewhere/A", false),
                ("D:/books/A", false),
            ] {
                env.rename_migration_queue.clear();
                env.rename_migration_boot_retry.clear();
                env.rename_migration_in_flight = None;
                let mut job = rename_key_migration::PathMigrationJob::shell_rename(
                    PathBuf::from("C:/unrelated/source"),
                    destination.to_path_buf(),
                    true,
                );
                job.generic_pending = generic_pending;
                // The protected source need not be the first mapping; a pending
                // destination alone must never suppress stale cleanup.
                job.mappings
                    .push(rename_key_migration::PathMigrationMapping {
                        old_path: PathBuf::from(source),
                        new_path: PathBuf::from("C:/elsewhere/next"),
                        tree: true,
                    });
                match state {
                    0 => env.rename_migration_queue.push_back(job),
                    1 => {
                        let (_tx, rx) = mpsc::channel();
                        env.rename_migration_in_flight =
                            Some(RenameMigrationInFlight::Generic { job, rx });
                    }
                    2 => env.rename_migration_boot_retry.push(job),
                    _ => {
                        let (_tx, rx) = crossbeam_channel::unbounded();
                        env.rename_migration_in_flight =
                            Some(RenameMigrationInFlight::Collection { job, rx });
                    }
                }
                assert_eq!(
                    env.folder_origin_cleanup_has_pending_source(destination),
                    generic_pending && overlaps,
                    "state={state}, generic_pending={generic_pending}, source={source}"
                );
            }
        }
    }
}

#[test]
fn book_origin1345_folder_cleanup_finishes_before_shell_starts() {
    use crate::ui_dialogs::rename_item::RENAME_SHELL_STARTER;

    struct ResetShell;
    impl Drop for ResetShell {
        fn drop(&mut self) {
            RENAME_SHELL_STARTER.with(|hook| *hook.borrow_mut() = None);
        }
    }

    let mut env = setup_app();
    let source = env.tmp.path().join("B");
    let destination = env.tmp.path().join("A");
    std::fs::create_dir(&source).unwrap();
    let database = env.tmp.path().join("book_page_origin.db");
    let conn = rusqlite::Connection::open(&database).unwrap();
    conn.execute_batch(
        "CREATE TABLE book_page_origins (
            page_key TEXT PRIMARY KEY, container TEXT NOT NULL,
            kind TEXT NOT NULL, page TEXT
        );",
    )
    .unwrap();
    let stale_key = crate::adjustment_db::normalize_path(&destination.join("001.jpg"));
    let source_key = crate::adjustment_db::normalize_path(&source.join("001.jpg"));
    for (key, origin) in [(&stale_key, "old-A.jpg"), (&source_key, "B.jpg")] {
        conn.execute(
            "INSERT INTO book_page_origins VALUES (?1, ?2, 'file', NULL)",
            rusqlite::params![key, origin],
        )
        .unwrap();
    }
    drop(conn);
    let started = std::rc::Rc::new(std::cell::Cell::new(false));
    let shell_started = started.clone();
    RENAME_SHELL_STARTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_, _, _| {
            let conn = rusqlite::Connection::open(&database).unwrap();
            let rows = conn
                .prepare("SELECT page_key, container FROM book_page_origins ORDER BY page_key")
                .unwrap()
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert_eq!(rows, vec![(source_key.clone(), "B.jpg".to_owned())]);
            shell_started.set(true);
            let (_tx, rx) = mpsc::channel();
            rx
        }));
    });
    let _reset = ResetShell;
    env.rename_migration_journal_admission = super::super::RenameMigrationJournalAdmission::Durable;
    let ctx = eframe::egui::Context::default();
    env.start_rename_item_after_confirmation(&ctx, None, source, "A".to_owned(), false);
    assert!(!started.get());
    assert!(matches!(
        env.rename_pending.as_ref().map(|pending| &pending.rx),
        Some(RenamePhase::Parking(_))
    ));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !started.get() {
        assert!(
            std::time::Instant::now() < deadline,
            "cleanup did not finish"
        );
        env.poll_rename_pending(&ctx);
        std::thread::yield_now();
    }
    assert!(matches!(
        env.rename_pending.as_ref().map(|pending| &pending.rx),
        Some(RenamePhase::Shell { .. })
    ));
    env.rename_pending = None;
}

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
