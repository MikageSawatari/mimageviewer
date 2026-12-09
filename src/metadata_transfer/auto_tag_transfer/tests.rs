use super::*;

fn fixture() -> PortableAutoTags {
    PortableAutoTags {
        item: Some(PortableAutoTagItem {
            run_id: 17,
            model_id: "saved-model".into(),
            vocab_version: "saved-vocab".into(),
            score_floor: 0.2,
            mtime: Some(123),
            size: Some(456),
            cover_ref: Some("cover.jpg".into()),
            rotation: Some(90),
            rating_general: 0.1,
            rating_sensitive: 0.2,
            rating_questionable: 0.3,
            rating_explicit: 0.4,
            created_at: 789,
        }),
        // Low-confidence and hidden terms are deliberately retained by export.
        tags: vec![
            PortableAutoTag {
                tag: "blue_sky".into(),
                category: "general".into(),
                score: 0.21,
            },
            PortableAutoTag {
                tag: "long_hair".into(),
                category: "character".into(),
                score: 0.8,
            },
        ],
        hidden: vec![PortableHiddenTag {
            tag: "long_hair".into(),
            hidden_at: 800,
        }],
    }
}

struct Setup {
    _temp: tempfile::TempDir,
    root: PathBuf,
    source: PathBuf,
    destination: PathBuf,
    key: String,
}

impl Setup {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("images");
        let source = temp.path().join("source");
        let destination = temp.path().join("destination");
        fs::create_dir_all(&root).unwrap();
        let image = root.join("image.png");
        fs::write(&image, b"same image bytes").unwrap();
        ensure_database_schemas(&source).unwrap();
        ensure_database_schemas(&destination).unwrap();
        Self {
            _temp: temp,
            root,
            source,
            destination,
            key: crate::path_key::normalize_keep_drive(&image),
        }
    }
    fn save(&self, dir: &Path, value: Option<&PortableAutoTags>) {
        let conn = open_import_connection(dir).unwrap();
        apply(&conn, &self.key, value).unwrap();
    }
    fn value(&self) -> Option<PortableAutoTags> {
        read(
            &Connection::open(self.destination.join("tags.db")).unwrap(),
            "main",
            &self.key,
        )
        .unwrap()
    }
    fn export(&self) -> ExportSummary {
        export_at(
            &self.source,
            &self.root,
            false,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()
    }
    fn import(&self) -> ImportSummary {
        import_at(
            &self.destination,
            &self.root,
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap()
    }
    fn manifest(&self, mutate: impl FnOnce(&mut BundleManifest)) {
        let mut manifest = read_bundle_manifest(&self.root, &AtomicBool::new(false)).unwrap();
        mutate(&mut manifest);
        fs::write(
            self.root
                .join(SIDECAR_FILENAME)
                .join(BUNDLE_MANIFEST_FILENAME),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    }
    fn rewrite(&self, version: u32, mut mutate: impl FnMut(&mut PortableEntry)) {
        let manifest = read_bundle_manifest(&self.root, &AtomicBool::new(false)).unwrap();
        let shards = bundle_generation_dir(&self.root.join(SIDECAR_FILENAME), &manifest.generation)
            .join(SHARDS_DIRNAME);
        for shard in fs::read_dir(shards).unwrap() {
            let path = shard.unwrap().path();
            let text = fs::read_to_string(&path).unwrap();
            let mut lines = text.lines();
            let mut header: ShardHeader = serde_json::from_str(lines.next().unwrap()).unwrap();
            header.version = version;
            let mut result = serde_json::to_string(&header).unwrap() + "\n";
            for line in lines {
                let mut entry: PortableEntry = serde_json::from_str(line).unwrap();
                mutate(&mut entry);
                result += &(serde_json::to_string(&entry).unwrap() + "\n");
            }
            fs::write(path, result).unwrap();
        }
    }
}

#[test]
fn auto_tag_transfer_v15_raw_roundtrip_signature_and_noop() {
    let setup = Setup::new();
    let value = fixture();
    setup.save(&setup.source, Some(&value));
    assert_eq!(setup.export().auto_tags, 1);
    let manifest = read_bundle_manifest(&setup.root, &AtomicBool::new(false)).unwrap();
    assert_eq!(manifest.version, AUTO_TAG_FORMAT_VERSION);
    assert!(manifest.sections.auto_tags);
    let result = setup.import();
    assert_eq!(result.failed_entries, 0);
    assert!(result.changed.auto_tags);
    assert_eq!(result.committed.auto_tags, 1);
    assert!(result.committed.store_mutations.auto_tag_display_stale());
    assert!(!result.committed.store_mutations.derived_text_changed());
    assert_eq!(setup.value(), Some(value));
    let result = setup.import();
    assert_eq!(result.committed.auto_tags, 0);
    assert!(!result.committed.store_mutations.auto_tag_display_stale());
}

#[test]
fn auto_tag_transfer_preserves_f64_and_remaps_database_local_terms() {
    let setup = Setup::new();
    let mut value = fixture();
    value.tags[0].score = 0.80000002;
    value.tags[1].score = 0.8;
    // Give the destination different term IDs, including the same name in another category.
    let mut other = fixture();
    other.tags = vec![PortableAutoTag {
        tag: "blue_sky".into(),
        category: "copyright".into(),
        score: 0.5,
    }];
    let conn = open_import_connection(&setup.destination).unwrap();
    apply(&conn, "c:/outside/image.png", Some(&other)).unwrap();
    drop(conn);
    setup.save(&setup.source, Some(&value));
    setup.export();
    assert_eq!(setup.import().committed.auto_tags, 1);
    let actual = setup.value().unwrap();
    assert_eq!(actual, value);
    assert_eq!(actual.tags[0].score.to_bits(), 0.80000002_f64.to_bits());
    assert_eq!(setup.import().committed.auto_tags, 0);
    let conn = Connection::open(setup.destination.join("tags.db")).unwrap();
    let unrelated = read(&conn, "main", "c:/outside/image.png").unwrap();
    assert_eq!(unrelated, Some(other));
}

#[test]
fn auto_tag_transfer_orphan_terms_are_normalized_before_change_detection() {
    for keep_hidden in [false, true] {
        let setup = Setup::new();
        setup.export();
        let mut orphan = fixture();
        orphan.item = None;
        if !keep_hidden {
            orphan.hidden.clear();
        }
        setup.rewrite(AUTO_TAG_FORMAT_VERSION, |entry| {
            if entry.path == "image.png" {
                entry.auto_tags = Some(Some(orphan.clone()));
            }
        });
        let first = setup.import();
        assert_eq!(first.failed_entries, 0);
        assert_eq!(first.committed.auto_tags, usize::from(keep_hidden));
        let mut expected = orphan;
        expected.tags.clear();
        assert_eq!(setup.value(), keep_hidden.then_some(expected));
        let before_second = setup.value();
        let second = setup.import();
        assert_eq!(second.failed_entries, 0);
        assert_eq!(second.committed.auto_tags, 0);
        assert!(!second.committed.store_mutations.auto_tag_display_stale());
        assert_eq!(setup.value(), before_second);
        // `changed` describes sections present in the bundle, not actual writes.
        assert!(second.changed.auto_tags);
    }
}

#[test]
fn auto_tag_transfer_missing_null_value_and_section_defaults() {
    let setup = Setup::new();
    setup.export();
    let mut image = None;
    visit_bundle_entries(
        &setup.root,
        &read_bundle_manifest(&setup.root, &AtomicBool::new(false)).unwrap(),
        &AtomicBool::new(false),
        |entry, _, _| {
            if entry.path == "image.png" {
                image = Some(entry.clone());
            }
            Ok(())
        },
    )
    .unwrap();
    let entry = image.unwrap();
    let mut wire = serde_json::to_value(&entry).unwrap();
    assert_eq!(wire.get("auto_tags"), Some(&serde_json::Value::Null));
    wire.as_object_mut().unwrap().remove("auto_tags");
    let missing: PortableEntry = serde_json::from_value(wire.clone()).unwrap();
    assert!(missing.auto_tags.is_none());
    assert!(
        serde_json::to_value(missing)
            .unwrap()
            .get("auto_tags")
            .is_none()
    );
    wire["auto_tags"] = serde_json::Value::Null;
    assert_eq!(
        serde_json::from_value::<PortableEntry>(wire.clone())
            .unwrap()
            .auto_tags,
        Some(None)
    );
    wire["auto_tags"] = serde_json::to_value(fixture()).unwrap();
    assert_eq!(
        serde_json::from_value::<PortableEntry>(wire)
            .unwrap()
            .auto_tags,
        Some(Some(fixture()))
    );
    let mut sections = serde_json::to_value(ManifestSections::default()).unwrap();
    assert!(sections["auto_tags"].as_bool().unwrap());
    sections.as_object_mut().unwrap().remove("auto_tags");
    assert!(
        !serde_json::from_value::<ManifestSections>(sections)
            .unwrap()
            .auto_tags
    );

    setup.save(&setup.destination, Some(&fixture()));
    setup.rewrite(FORMAT_VERSION, |entry| entry.auto_tags = None);
    assert_eq!(setup.import().committed.auto_tags, 0);
    assert_eq!(setup.value(), Some(fixture()));
    setup.rewrite(FORMAT_VERSION, |entry| entry.auto_tags = Some(None));
    assert_eq!(setup.import().committed.auto_tags, 1);
    assert_eq!(setup.value(), None);
    setup.rewrite(FORMAT_VERSION, |entry| {
        if entry.path == "image.png" {
            entry.auto_tags = Some(Some(fixture()));
        }
    });
    assert_eq!(setup.import().committed.auto_tags, 1);
    assert_eq!(setup.value(), Some(fixture()));
}

#[test]
fn auto_tag_transfer_v14_and_disabled_or_missing_section_preserve_hidden() {
    for mode in ["v14", "false", "missing"] {
        let setup = Setup::new();
        setup.export(); // empty source exports explicit null
        setup.save(&setup.destination, Some(&fixture()));
        match mode {
            "v14" => {
                setup.rewrite(TRANSCRIPT_FORMAT_VERSION, |_| {});
                setup.manifest(|manifest| manifest.version = TRANSCRIPT_FORMAT_VERSION);
            }
            "false" => setup.manifest(|manifest| manifest.sections.auto_tags = false),
            "missing" => {
                let path = setup
                    .root
                    .join(SIDECAR_FILENAME)
                    .join(BUNDLE_MANIFEST_FILENAME);
                let mut wire: serde_json::Value =
                    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                wire["sections"]
                    .as_object_mut()
                    .unwrap()
                    .remove("auto_tags");
                fs::write(path, serde_json::to_vec(&wire).unwrap()).unwrap();
            }
            _ => unreachable!(),
        }
        let result = setup.import();
        assert_eq!(result.failed_entries, 0, "{mode}");
        assert!(!result.changed.auto_tags, "{mode}");
        assert_eq!(result.committed.auto_tags, 0, "{mode}");
        assert_eq!(setup.value(), Some(fixture()), "{mode}");
    }
}

#[test]
fn auto_tag_transfer_hidden_only_nullable_record_and_unlisted_scope_roundtrip() {
    let setup = Setup::new();
    let hidden = PortableAutoTags {
        item: None,
        tags: vec![],
        hidden: fixture().hidden,
    };
    setup.save(&setup.source, Some(&hidden));
    let conn = open_import_connection(&setup.source).unwrap();
    apply(&conn, "c:/outside/image.png", Some(&fixture())).unwrap();
    drop(conn);
    assert_eq!(setup.export().auto_tags, 1);
    assert_eq!(setup.import().committed.auto_tags, 1);
    assert_eq!(setup.value(), Some(hidden));
    let mut nullable = fixture();
    let item = nullable.item.as_mut().unwrap();
    item.mtime = None;
    item.size = None;
    item.cover_ref = None;
    item.rotation = None;
    setup.save(&setup.source, Some(&nullable));
    setup.export();
    setup.import();
    assert_eq!(setup.value(), Some(nullable));
    assert!(
        read(
            &Connection::open(setup.destination.join("tags.db")).unwrap(),
            "main",
            "c:/outside/image.png"
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn auto_tag_transfer_auto_only_publishes_separate_epoch_and_store_effect() {
    let _scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let setup = Setup::new();
    setup.save(&setup.source, Some(&fixture()));
    setup.export();
    setup.manifest(|manifest| {
        let mut sections = serde_json::to_value(manifest.sections).unwrap();
        for (name, value) in sections.as_object_mut().unwrap() {
            *value = serde_json::Value::Bool(name == "auto_tags");
        }
        manifest.sections = serde_json::from_value(sections).unwrap();
    });
    let manual = crate::tags_db::TAG_WRITES.sample();
    let page = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
    let rating = crate::rating_db::RATING_WRITES.sample();
    let auto = crate::auto_tags::AUTO_TAG_WRITES.sample();
    let result = setup.import();
    assert_eq!(result.committed.auto_tags, 1);
    assert!(result.committed.store_mutations.auto_tag_display_stale());
    assert_eq!(crate::tags_db::TAG_WRITES.sample(), manual);
    assert_eq!(
        crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample(),
        page
    );
    assert_eq!(crate::rating_db::RATING_WRITES.sample(), rating);
    let after = crate::auto_tags::AUTO_TAG_WRITES.sample();
    assert_eq!(after.active_writers, 0);
    assert!(after.completed_writes > auto.completed_writes);
    assert!(
        ImportChangedSections {
            auto_tags: true,
            ..Default::default()
        }
        .store_mutations()
        .auto_tag_display_stale()
    );
}

#[test]
fn auto_tag_transfer_item_rollback_preserves_all_three_tables_and_no_effect() {
    let setup = Setup::new();
    setup.save(&setup.source, Some(&fixture()));
    let mut previous = fixture();
    previous.item.as_mut().unwrap().model_id = "keep".into();
    previous.tags[0].tag = "before_sky".into();
    setup.save(&setup.destination, Some(&previous));
    Connection::open(setup.destination.join("tags.db")).unwrap().execute_batch(
        "CREATE TRIGGER reject_auto_hidden BEFORE INSERT ON auto_tag_hidden BEGIN SELECT RAISE(ABORT,'test'); END;"
    ).unwrap();
    setup.export();
    let result = setup.import();
    assert_eq!(result.failed_entries, 1);
    assert_eq!(result.committed.auto_tags, 0);
    assert!(!result.committed.store_mutations.auto_tag_display_stale());
    assert_eq!(setup.value(), Some(previous));
    let conn = Connection::open(setup.destination.join("tags.db")).unwrap();
    let imported_terms: usize = conn
        .query_row(
            "SELECT COUNT(*) FROM auto_tag_terms WHERE tag='blue_sky'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        imported_terms, 0,
        "failed item rolls back newly allocated terms too"
    );
}

#[test]
fn auto_tag_transfer_partial_schema_does_not_replace_previous_bundle() {
    let setup = Setup::new();
    setup.save(&setup.source, Some(&fixture()));
    setup.export();
    let before = read_bundle_manifest(&setup.root, &AtomicBool::new(false)).unwrap();
    Connection::open(setup.source.join("tags.db"))
        .unwrap()
        .execute_batch("DROP TABLE auto_tag_terms;")
        .unwrap();
    assert!(
        export_at(
            &setup.source,
            &setup.root,
            false,
            &AtomicBool::new(false),
            |_| {},
        )
        .is_err()
    );
    let after = read_bundle_manifest(&setup.root, &AtomicBool::new(false)).unwrap();
    assert_eq!(before.generation, after.generation);
}

#[test]
fn auto_tag_transfer_rejects_bad_scores_categories_duplicates_and_future_version() {
    for bad in [f64::NAN, -0.1, 1.1, f64::INFINITY] {
        let mut value = fixture();
        value.tags[0].score = bad;
        assert!(validate(&value).is_err());
        let mut value = fixture();
        value.item.as_mut().unwrap().rating_explicit = bad;
        assert!(validate(&value).is_err());
    }
    let mut value = fixture();
    value.tags[0].category = "artist".into();
    assert!(validate(&value).is_err());
    let mut value = fixture();
    value.tags.push(value.tags[0].clone());
    assert!(validate(&value).is_err());
    let mut value = fixture();
    value.hidden.push(value.hidden[0].clone());
    assert!(validate(&value).is_err());
    let setup = Setup::new();
    setup.export();
    setup.manifest(|manifest| manifest.version = FORMAT_VERSION + 1);
    assert!(read_bundle_manifest(&setup.root, &AtomicBool::new(false)).is_err());
}
