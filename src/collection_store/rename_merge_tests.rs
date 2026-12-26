use std::path::PathBuf;

use super::db::CollectionStoreDb;
use super::tests::{open_db, registration};
use super::*;
use CollectionMigrationOrigin::{CurrentRename, Replay};
use CollectionResolvedKind::{Folder, Image, Unresolved};
use CollectionSourceMigrationScope::{Exact, Tree};

fn replay_batch(mappings: &[(&str, &str)]) -> CollectionSourceMigrationBatch {
    CollectionSourceMigrationBatch::from_trusted_paths(
        mappings.iter().map(|(old, new)| (*old, *new, Exact)),
        Replay,
    )
    .unwrap()
}

#[test]
fn rename_merge_1228_new_moving_registration_without_overlap_still_moves() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(&mut db, "Delayed insert", &[(r"C:\B.jpg", Image)]);
    let conn = rusqlite::Connection::open(temp.path().join("collection.db")).unwrap();
    conn.execute("UPDATE collection_entries SET created_at_ms = 200", [])
        .unwrap();
    drop(conn);
    let outcome = db
        .migrate_source_batch(
            CollectionSourceMigrationBatch::from_trusted_paths(
                [(r"C:\B.jpg", r"C:\A.jpg", Exact)],
                CurrentRename { renamed_at_ms: 150 },
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(outcome.updated_entries, 1);
    assert_eq!(outcome.merged_entries, 0);
    assert_eq!(outcome.kept_entries, 0);
    let after = db.snapshot(before.collection_id()).unwrap();
    assert_eq!(after.revision(), before.revision() + 1);
    assert_entries(&after, &[(before.entries[0].id, r"C:\A.jpg", Image)]);
}

#[test]
fn rename_merge_1228_new_unchanged_mapping_match_prevents_merge_globally() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let overlap = seed(
        &mut db,
        "Overlap",
        &[(r"C:\A.jpg", Unresolved), (r"C:\B.jpg", Image)],
    );
    let other = seed(&mut db, "Unchanged match", &[(r"C:\D.jpg", Image)]);
    let overlap = db.snapshot(overlap.collection_id()).unwrap();
    let conn = rusqlite::Connection::open(temp.path().join("collection.db")).unwrap();
    conn.execute("UPDATE collection_entries SET created_at_ms = 100", [])
        .unwrap();
    conn.execute(
        "UPDATE collection_entries SET created_at_ms = 200 WHERE id = ?1",
        [other.entries[0].id.to_string()],
    )
    .unwrap();
    drop(conn);
    let outcome = db
        .migrate_source_batch(
            CollectionSourceMigrationBatch::from_trusted_paths(
                [
                    (r"C:\B.jpg", r"C:\A.jpg", Exact),
                    (r"C:\D.jpg", r"C:\D.jpg", Exact),
                ],
                CurrentRename { renamed_at_ms: 150 },
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(outcome.kept_entries, 1);
    assert_eq!(outcome.updated_entries, 0);
    assert_eq!(outcome.merged_entries, 0);
    assert!(outcome.affected.is_empty());
    assert_eq!(db.snapshot(overlap.collection_id()).unwrap(), overlap);
    assert_eq!(db.snapshot(other.collection_id()).unwrap(), other);
}

#[test]
fn rename_merge_1228_replay_without_overlap_moves_swap_and_shift() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Replay without overlap",
        &[
            (r"C:\1.jpg", Image),
            (r"C:\2.jpg", Image),
            (r"C:\4.jpg", Image),
            (r"C:\5.jpg", Image),
        ],
    );
    let outcome = db
        .migrate_source_batch(replay_batch(&[
            (r"C:\1.jpg", r"C:\2.jpg"),
            (r"C:\2.jpg", r"C:\1.jpg"),
            (r"C:\4.jpg", r"C:\3.jpg"),
            (r"C:\5.jpg", r"C:\4.jpg"),
        ]))
        .unwrap();
    assert_eq!(outcome.updated_entries, 4);
    assert_eq!(outcome.kept_entries, 0);
    assert_eq!(outcome.merged_entries, 0);
    let after = db.snapshot(before.collection_id()).unwrap();
    assert_eq!(after.revision(), before.revision() + 1);
    assert_entries(
        &after,
        &[
            (before.entries[0].id, r"C:\2.jpg", Image),
            (before.entries[1].id, r"C:\1.jpg", Image),
            (before.entries[2].id, r"C:\3.jpg", Image),
            (before.entries[3].id, r"C:\4.jpg", Image),
        ],
    );
}

#[test]
fn rename_merge_1228_overlap_with_new_moving_entry_preserves_all_collections() {
    for created_at in [149_i64, 150, 151] {
        let temp = tempfile::tempdir().unwrap();
        let mut db = open_db(&temp);
        let before = seed(
            &mut db,
            "Time boundary",
            &[(r"C:\A.jpg", Unresolved), (r"C:\B.jpg", Image)],
        );
        let other = seed(&mut db, "Other", &[(r"C:\B.jpg", Image)]);
        let before = db.snapshot(before.collection_id()).unwrap();
        let conn = rusqlite::Connection::open(temp.path().join("collection.db")).unwrap();
        conn.execute("UPDATE collection_entries SET created_at_ms = 100", [])
            .unwrap();
        conn.execute(
            "UPDATE collection_entries SET created_at_ms = ?1 WHERE id = ?2",
            rusqlite::params![created_at, before.entries[1].id.to_string()],
        )
        .unwrap();
        drop(conn);
        let outcome = db
            .migrate_source_batch(
                CollectionSourceMigrationBatch::from_trusted_paths(
                    [(r"C:\B.jpg", r"C:\A.jpg", Exact)],
                    CurrentRename { renamed_at_ms: 150 },
                )
                .unwrap(),
            )
            .unwrap();
        let after = db.snapshot(before.collection_id()).unwrap();
        if created_at > 150 {
            assert_eq!(outcome.kept_entries, 2);
            assert_eq!(db.snapshot(other.collection_id()).unwrap(), other);
            assert_eq!(after, before);
            assert_eq!(outcome.updated_entries, 0);
            assert_eq!(outcome.merged_entries, 0);
        } else {
            assert_eq!(outcome.kept_entries, 0);
            assert_eq!(outcome.updated_entries, 2);
            assert_eq!(outcome.merged_entries, 1);
            assert_eq!(after.revision(), before.revision() + 1);
            assert_entries(&after, &[(before.entries[1].id, r"C:\A.jpg", Image)]);
        }
    }
}

#[test]
fn rename_merge_1228_new_destination_registration_preserves_all_collections() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let initial = seed(&mut db, "New destination", &[(r"C:\B.jpg", Image)]);
    let before = db
        .add_batch(
            initial.collection_id(),
            initial.revision(),
            vec![registration(r"C:\A.jpg", Unresolved)],
        )
        .unwrap()
        .snapshot;
    let other = seed(&mut db, "Other", &[(r"C:\B.jpg", Image)]);
    let before = db.snapshot(before.collection_id()).unwrap();
    let conn = rusqlite::Connection::open(temp.path().join("collection.db")).unwrap();
    conn.execute("UPDATE collection_entries SET created_at_ms = 100", [])
        .unwrap();
    conn.execute(
        "UPDATE collection_entries SET created_at_ms = 200 WHERE id = ?1",
        [before.entries[1].id.to_string()],
    )
    .unwrap();
    drop(conn);
    let outcome = db
        .migrate_source_batch(
            CollectionSourceMigrationBatch::from_trusted_paths(
                [(r"C:\B.jpg", r"C:\A.jpg", Exact)],
                CurrentRename { renamed_at_ms: 150 },
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(outcome.updated_entries, 0);
    assert_eq!(outcome.merged_entries, 0);
    assert_eq!(outcome.kept_entries, 2);
    assert!(outcome.affected.is_empty());
    assert_eq!(db.snapshot(before.collection_id()).unwrap(), before);
    assert_eq!(db.snapshot(other.collection_id()).unwrap(), other);
}

#[test]
fn rename_merge_1228_replay_overlap_preserves_every_collection() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let overlap = seed(
        &mut db,
        "Overlap",
        &[(r"C:\1.jpg", Image), (r"C:\2.jpg", Image)],
    );
    let other = seed(&mut db, "Other", &[(r"C:\2.jpg", Image)]);
    let overlap = db.snapshot(overlap.collection_id()).unwrap();
    let outcome = db
        .migrate_source_batch(replay_batch(&[(r"C:\2.jpg", r"C:\1.jpg")]))
        .unwrap();
    assert_eq!(outcome.updated_entries, 0);
    assert_eq!(outcome.kept_entries, 2);
    assert_eq!(outcome.merged_entries, 0);
    assert!(outcome.affected.is_empty());
    assert_eq!(db.snapshot(overlap.collection_id()).unwrap(), overlap);
    assert_eq!(db.snapshot(other.collection_id()).unwrap(), other);
}

#[test]
fn rename_merge_1228_replay_overlap_preserves_shift_chain() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Chain",
        &[
            (r"C:\1.jpg", Image),
            (r"C:\2.jpg", Image),
            (r"C:\3.jpg", Image),
        ],
    );
    let outcome = db
        .migrate_source_batch(replay_batch(&[
            (r"C:\2.jpg", r"C:\1.jpg"),
            (r"C:\3.jpg", r"C:\2.jpg"),
        ]))
        .unwrap();
    assert_eq!(outcome.kept_entries, 2);
    assert_eq!(outcome.updated_entries, 0);
    assert_eq!(outcome.merged_entries, 0);
    assert!(outcome.affected.is_empty());
    assert_eq!(db.snapshot(before.collection_id()).unwrap(), before);
}

#[test]
fn rename_merge_1228_replay_of_committed_shift_does_not_change_registrations() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Replay",
        &[
            (r"C:\1.jpg", Unresolved),
            (r"C:\2.jpg", Image),
            (r"C:\3.jpg", Image),
        ],
    );
    let mut batch = replay_batch(&[(r"C:\2.jpg", r"C:\1.jpg"), (r"C:\3.jpg", r"C:\2.jpg")]);
    batch.origin = CurrentRename {
        renamed_at_ms: i64::MAX,
    };
    db.migrate_source_batch(batch.clone()).unwrap();
    let committed = db.snapshot(before.collection_id()).unwrap();
    batch.origin = Replay;
    let outcome = db.migrate_source_batch(batch).unwrap();
    assert_eq!(outcome.kept_entries, 1);
    assert_eq!(outcome.updated_entries, 0);
    assert_eq!(outcome.merged_entries, 0);
    assert_eq!(db.snapshot(before.collection_id()).unwrap(), committed);
}

#[test]
fn rename_merge_1228_replay_overlap_preserves_cycles_and_chain() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Mixed",
        &[
            (r"C:\1.jpg", Image),
            (r"C:\2.jpg", Image),
            (r"C:\3.jpg", Image),
            (r"C:\4.jpg", Image),
            (r"C:\5.jpg", Image),
        ],
    );
    let outcome = db
        .migrate_source_batch(replay_batch(&[
            (r"C:\1.jpg", r"C:\2.jpg"),
            (r"C:\2.jpg", r"C:\1.jpg"),
            (r"C:\4.jpg", r"C:\3.jpg"),
            (r"C:\5.jpg", r"C:\4.jpg"),
        ]))
        .unwrap();
    assert_eq!(outcome.updated_entries, 0);
    assert_eq!(outcome.kept_entries, 4);
    assert_eq!(outcome.merged_entries, 0);
    assert!(outcome.affected.is_empty());
    assert_eq!(db.snapshot(before.collection_id()).unwrap(), before);
}

fn seed(
    db: &mut CollectionStoreDb,
    name: &str,
    sources: &[(&str, CollectionResolvedKind)],
) -> CollectionSnapshot {
    let created = db.create_collection(name).unwrap();
    db.add_batch(
        created.collection_id(),
        created.revision(),
        sources
            .iter()
            .map(|(path, kind)| registration(path, *kind))
            .collect(),
    )
    .unwrap()
    .snapshot
}

fn assert_entries(
    snapshot: &CollectionSnapshot,
    expected: &[(CollectionEntryId, &str, CollectionResolvedKind)],
) {
    assert_eq!(snapshot.entries.len(), expected.len());
    for (position, (entry, (id, path, kind))) in snapshot.entries.iter().zip(expected).enumerate() {
        assert_eq!(entry.id, *id);
        assert_eq!(entry.source_path, PathBuf::from(*path));
        assert_eq!(entry.source_key, registration(path, *kind).source_key);
        assert_eq!(entry.resolved_kind, *kind);
        assert_eq!(entry.manual_position, position as u64);
    }
}

#[test]
fn rename_merge_1228_exact_preserves_moving_identity_and_relative_order() {
    // Exercise both encounter orders of the moving row and the stale destination.
    for moving_first in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let mut db = open_db(&temp);
        let sources = if moving_first {
            vec![
                (r"C:\002.jpg", Image),
                (r"C:\A.jpg", Image),
                (r"C:\001.jpg", Unresolved),
                (r"C:\003.jpg", Image),
            ]
        } else {
            vec![
                (r"C:\001.jpg", Unresolved),
                (r"C:\A.jpg", Image),
                (r"C:\002.jpg", Image),
                (r"C:\003.jpg", Image),
            ]
        };
        let first = seed(&mut db, "Overlap", &sources);
        let second = seed(&mut db, "Moving only", &[(r"C:\002.jpg", Image)]);
        let unrelated = seed(&mut db, "Unrelated", &[(r"C:\other.jpg", Image)]);
        let catalog_before = db.catalog().unwrap();
        let outcome = db
            .migrate_source_batch(
                CollectionSourceMigrationBatch::from_trusted_paths(
                    [(r"C:\002.jpg", r"C:\001.jpg", Exact)],
                    crate::collection_store::CollectionMigrationOrigin::CurrentRename {
                        renamed_at_ms: i64::MAX,
                    },
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(outcome.updated_entries, 2);
        assert_eq!(outcome.merged_entries, 1);
        assert_eq!(outcome.kept_entries, 0);
        assert_eq!(outcome.affected.len(), 2);
        assert_eq!(
            outcome.catalog_revision,
            catalog_before.catalog_revision + 1
        );
        let after = db.snapshot(first.collection_id()).unwrap();
        assert_eq!(after.revision(), first.revision() + 1);
        let moving = if moving_first { 0 } else { 2 };
        let expected = if moving_first {
            vec![
                (first.entries[moving].id, r"C:\001.jpg", Image),
                (first.entries[1].id, r"C:\A.jpg", Image),
                (first.entries[3].id, r"C:\003.jpg", Image),
            ]
        } else {
            vec![
                (first.entries[1].id, r"C:\A.jpg", Image),
                (first.entries[moving].id, r"C:\001.jpg", Image),
                (first.entries[3].id, r"C:\003.jpg", Image),
            ]
        };
        assert_entries(&after, &expected);
        let second_after = db.snapshot(second.collection_id()).unwrap();
        assert_eq!(second_after.revision(), second.revision() + 1);
        assert_entries(
            &second_after,
            &[(second.entries[0].id, r"C:\001.jpg", Image)],
        );
        let untouched = db.snapshot(unrelated.collection_id()).unwrap();
        assert_eq!(untouched.definition, unrelated.definition);
        assert_eq!(untouched.entries, unrelated.entries);
    }
}

#[test]
fn rename_merge_1228_exact_merges_in_two_collections_at_once() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let first = seed(
        &mut db,
        "First",
        &[(r"C:\001.jpg", Unresolved), (r"C:\002.jpg", Image)],
    );
    let second = seed(
        &mut db,
        "Second",
        &[(r"C:\002.jpg", Image), (r"C:\001.jpg", Unresolved)],
    );
    let outcome = db
        .migrate_sources(
            CollectionSourceMigration::from_trusted_paths(r"C:\002.jpg", r"C:\001.jpg", Exact)
                .unwrap(),
            crate::collection_store::CollectionMigrationOrigin::CurrentRename {
                renamed_at_ms: i64::MAX,
            },
        )
        .unwrap();
    assert_eq!(outcome.updated_entries, 2);
    assert_eq!(outcome.merged_entries, 2);
    assert_eq!(outcome.kept_entries, 0);
    assert_eq!(outcome.affected.len(), 2);
    for (before, moving) in [(&first, 1), (&second, 0)] {
        let after = db.snapshot(before.collection_id()).unwrap();
        assert_eq!(after.revision(), before.revision() + 1);
        assert_entries(&after, &[(before.entries[moving].id, r"C:\001.jpg", Image)]);
    }
}

#[test]
fn rename_merge_1228_tree_merges_root_and_child_but_keeps_unmatched_destination() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Tree",
        &[
            (r"C:\A", Folder),
            (r"C:\A\x.jpg", Unresolved),
            (r"C:\A\y.jpg", Image),
            (r"C:\B", Folder),
            (r"C:\B\x.jpg", Image),
            (r"C:\B\z.jpg", Image),
        ],
    );
    let outcome = db
        .migrate_sources(
            CollectionSourceMigration::from_trusted_paths(r"C:\B", r"C:\A", Tree).unwrap(),
            crate::collection_store::CollectionMigrationOrigin::CurrentRename {
                renamed_at_ms: i64::MAX,
            },
        )
        .unwrap();
    assert_eq!(outcome.updated_entries, 3);
    assert_eq!(outcome.merged_entries, 2);
    let after = db.snapshot(before.collection_id()).unwrap();
    assert_eq!(after.revision(), before.revision() + 1);
    assert_entries(
        &after,
        &[
            (before.entries[2].id, r"C:\A\y.jpg", Image),
            (before.entries[3].id, r"C:\A", Folder),
            (before.entries[4].id, r"C:\A\x.jpg", Image),
            (before.entries[5].id, r"C:\A\z.jpg", Image),
        ],
    );
}

#[test]
fn rename_merge_1228_book_page_shift_uses_original_sources_in_one_batch() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Pages",
        &[
            (r"C:\Book\0001.jpg", Unresolved),
            (r"C:\Book\0002.jpg", Image),
            (r"C:\Book\0003.jpg", Image),
        ],
    );
    let outcome = db
        .migrate_source_batch(
            CollectionSourceMigrationBatch::from_trusted_paths(
                [
                    (r"C:\Book\0002.jpg", r"C:\Book\0001.jpg", Exact),
                    (r"C:\Book\0003.jpg", r"C:\Book\0002.jpg", Exact),
                ],
                crate::collection_store::CollectionMigrationOrigin::CurrentRename {
                    renamed_at_ms: i64::MAX,
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(outcome.updated_entries, 2);
    assert_eq!(outcome.merged_entries, 1);
    let after = db.snapshot(before.collection_id()).unwrap();
    assert_eq!(after.revision(), before.revision() + 1);
    assert_entries(
        &after,
        &[
            (before.entries[1].id, r"C:\Book\0001.jpg", Image),
            (before.entries[2].id, r"C:\Book\0002.jpg", Image),
        ],
    );
}

#[test]
fn rename_merge_1228_swap_and_stale_destination_merge_share_one_batch() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Mixed",
        &[
            (r"C:\1.jpg", Image),
            (r"C:\2.jpg", Image),
            (r"C:\3.jpg", Image),
            (r"C:\4.jpg", Unresolved),
        ],
    );
    let outcome = db
        .migrate_source_batch(
            CollectionSourceMigrationBatch::from_trusted_paths(
                [
                    (r"C:\1.jpg", r"C:\2.jpg", Exact),
                    (r"C:\2.jpg", r"C:\1.jpg", Exact),
                    (r"C:\3.jpg", r"C:\4.jpg", Exact),
                ],
                crate::collection_store::CollectionMigrationOrigin::CurrentRename {
                    renamed_at_ms: i64::MAX,
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(outcome.updated_entries, 3);
    assert_eq!(outcome.merged_entries, 1);
    let after = db.snapshot(before.collection_id()).unwrap();
    assert_eq!(after.revision(), before.revision() + 1);
    assert_entries(
        &after,
        &[
            (before.entries[0].id, r"C:\2.jpg", Image),
            (before.entries[1].id, r"C:\1.jpg", Image),
            (before.entries[2].id, r"C:\4.jpg", Image),
        ],
    );
}

#[test]
fn rename_merge_1228_duplicate_moving_sources_leave_all_collections_unchanged() {
    for collision in [
        CurrentRename {
            renamed_at_ms: i64::MAX,
        },
        Replay,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let mut db = open_db(&temp);
        let first = seed(&mut db, "Nonoverlapping", &[(r"C:\1.jpg", Image)]);
        let second = seed(
            &mut db,
            "Moving collision",
            &[(r"C:\1.jpg", Image), (r"C:\2.jpg", Image)],
        );
        let unrelated = seed(&mut db, "Unrelated", &[(r"C:\other.jpg", Image)]);
        let before = [first, second, unrelated].map(|s| db.snapshot(s.collection_id()).unwrap());
        let catalog_before = db.catalog().unwrap();
        let result = db.migrate_source_batch(
            CollectionSourceMigrationBatch::from_trusted_paths(
                [
                    (r"C:\1.jpg", r"C:\same.jpg", Exact),
                    (r"C:\2.jpg", r"C:\same.jpg", Exact),
                ],
                collision,
            )
            .unwrap(),
        );
        assert!(matches!(
            result,
            Err(CollectionStoreError::DuplicateSource(_))
        ));
        assert_eq!(db.catalog().unwrap(), catalog_before);
        for snapshot in before {
            assert_eq!(db.snapshot(snapshot.collection_id()).unwrap(), snapshot);
        }
    }
}

#[test]
fn rename_merge_1228_unchanged_mapping_match_is_still_a_moving_source() {
    let temp = tempfile::tempdir().unwrap();
    let mut db = open_db(&temp);
    let before = seed(
        &mut db,
        "Unchanged match",
        &[(r"C:\1.jpg", Image), (r"C:\2.jpg", Image)],
    );
    let catalog_before = db.catalog().unwrap();
    let result = db.migrate_source_batch(
        CollectionSourceMigrationBatch::from_trusted_paths(
            [
                (r"C:\1.jpg", r"C:\1.jpg", Exact),
                (r"C:\2.jpg", r"C:\1.jpg", Exact),
            ],
            crate::collection_store::CollectionMigrationOrigin::CurrentRename {
                renamed_at_ms: i64::MAX,
            },
        )
        .unwrap(),
    );
    assert!(matches!(
        result,
        Err(CollectionStoreError::DuplicateSource(_))
    ));
    assert_eq!(db.snapshot(before.collection_id()).unwrap(), before);
    assert_eq!(db.catalog().unwrap(), catalog_before);

    let outcome = db
        .migrate_sources(
            CollectionSourceMigration::from_trusted_paths(r"C:\1.jpg", r"C:\1.jpg", Exact).unwrap(),
            crate::collection_store::CollectionMigrationOrigin::CurrentRename {
                renamed_at_ms: i64::MAX,
            },
        )
        .unwrap();
    assert_eq!(outcome.updated_entries, 0);
    assert_eq!(outcome.merged_entries, 0);
    assert!(outcome.affected.is_empty());
    assert_eq!(outcome.catalog_revision, catalog_before.catalog_revision);
    assert_eq!(db.snapshot(before.collection_id()).unwrap(), before);
}
