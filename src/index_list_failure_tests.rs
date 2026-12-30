// Included inside index_list_feed::tests.
#[test]
fn comparison_read_failures_report_only_index_owned_databases_once_for_every_reason() {
    for case in 0..4 {
        let reason = match case {
            0 => CompareReason::InitialSkipped,
            3 => CompareReason::FolderChanged,
            _ => CompareReason::OriginFinished(WalkOutcome::Complete),
        };
        for source in 0..4 {
            let t = tempfile::tempdir().unwrap();
            let root = t.path().join("photos");
            let book = root.join("book");
            std::fs::create_dir_all(&book).unwrap();
            let stores = crate::metadata_reconfiguration::tests::stores(t.path());
            let p = params(&root);
            let caption = stores
                .derived_text_paths
                .path(crate::derived_text::DerivedTextKind::Caption);
            crate::ai_caption_db::CaptionDb::open_at(caption).unwrap();
            stores
                .meta
                .upsert_meta_ok(
                    &crate::search_index_db::normalize_path(&book),
                    p.favorite_id,
                    &root,
                    crate::fts_index::IndexKind::Folder,
                    0,
                    0,
                )
                .unwrap();
            let mut session = IngestSession::new_with_derived_text_paths(
                p.favorite_id,
                root.clone(),
                &stores.meta,
                &stores.fts,
                stores.derived_text_paths.clone(),
            );
            let own = OwnedRange {
                root: root_key(&root),
                exclusions: vec![],
            };
            let path = if source == 0 {
                t.path().join("missing-parent/list.db")
            } else {
                t.path().join("list.db")
            };
            let mut cache = ListConnection::new(path);
            if source == 3 {
                std::fs::write(&cache.path, b"broken inventory fixture").unwrap();
            }
            if source == 1 {
                rusqlite::Connection::open(stores.meta.database_path().unwrap())
                    .unwrap()
                    .execute_batch("DROP TABLE files")
                    .unwrap();
            }
            if source == 2 {
                rusqlite::Connection::open(caption)
                    .unwrap()
                    .execute_batch("DROP TABLE captions")
                    .unwrap();
            }
            let changed = if case == 2 {
                OwnedRange {
                    root: root_key(&book),
                    exclusions: vec![],
                }
            } else {
                own.clone()
            };
            let request: Arc<dyn Fn(Command) + Send + Sync> = Arc::new(|_| {});
            let (outcome, _) = compare(
                &mut cache,
                &mut session,
                &p,
                &own,
                &changed,
                reason,
                &stores.writer,
                &stores.io,
                &AtomicBool::new(false),
                &Mutex::new(SupervisorStats::default()),
                &ProgressReporter::new(),
                &request,
            );
            assert_eq!(
                outcome,
                FullScanOutcome::Failed,
                "source={source}, reason={reason:?}"
            );
            let index_owned = matches!(source, 1 | 2);
            assert_eq!(stores.meta.tantivy_rebuild_pending().unwrap(), index_owned);
            let notices = stores.writer.test_take_failure_notifications();
            if index_owned {
                assert_eq!(notices, vec![crate::fts_integrity::UPDATE_FAILURE_NOTICE]);
                assert!(stores.reporter.take_file_list_notification().is_none());
            } else {
                assert!(notices.is_empty());
                assert_eq!(
                    stores.reporter.take_file_list_notification(),
                    Some(crate::fts_integrity::FILE_LIST_FAILURE_NOTICE)
                );
            }
            assert!(stores.reporter.take_file_list_notification().is_none());
            assert_eq!(cache.path.with_file_name("list.db.rebuild").exists(), source == 3);
        }
    }
}
