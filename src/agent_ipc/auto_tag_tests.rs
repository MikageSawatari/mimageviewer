//! MCP automatic-layer permission and provenance through the actual readers.
use super::tests::{Fixture, row};
use super::*;

fn context() -> crate::auto_tags::AutoTagReadContext {
    crate::auto_tags::AutoTagReadContext::new(
        crate::auto_tags::AutoTagReadPolicy::default(),
        Arc::new(crate::tag_dictionary::TagDictionary::from_json(
            br#"{"format":1,"vocab":"fixture","entries":{}}"#,
            Some(r#"{"format":1,"vocab":"fixture","entries":{"blue_sky":{"ja":"青空","cat":"general"}}}"#.as_bytes()),
            0,
        ).unwrap()),
    )
}

fn allow(allowed: bool) {
    crate::settings_db::with_db_result(|db| {
        let mut settings = db.load_into_settings()?;
        settings.agent_show_auto_tags = allowed;
        db.save_full(&settings)
    })
    .unwrap();
}

fn seed(f: &Fixture) -> (std::path::PathBuf, String) {
    let path = f._dir.path().join("auto-tags.png");
    image::RgbaImage::new(2, 3).save(&path).unwrap();
    let key = crate::tags_db::item_key_for_path(&path);
    let mut db = crate::tags_db::TagsDb::open().unwrap();
    db.set_item_tags(&key, ["manual"], crate::tags_db::source::EDIT)
        .unwrap();
    db.connection().execute(
        "INSERT INTO auto_tag_items (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
         VALUES (?1,7,'model','fixture',0.2,1,2,'',0,0.9,0.05,0.03,0.02,123)", [&key],
    ).unwrap();
    for (tag, category, score) in [
        ("blue_sky", "general", 0.9),
        ("hero", "character", 0.8),
        ("series", "copyright", 0.8),
        ("hidden", "general", 0.99),
    ] {
        db.connection()
            .execute(
                "INSERT INTO auto_item_tags (item_key,tag,category,score) VALUES (?1,?2,?3,?4)",
                rusqlite::params![key, tag, category, score],
            )
            .unwrap();
    }
    db.connection()
        .execute(
            "INSERT INTO auto_tag_hidden (item_key,tag,hidden_at) VALUES (?1,'hidden',124)",
            [&key],
        )
        .unwrap();
    f.handlers
        .readers
        .install_auto_tag_context(Some(Arc::new(context())));
    (path, key)
}

#[test]
fn mcp_auto_tags_permission_controls_lists_counts_matches_and_item_info() {
    let f = Fixture::new();
    let (path, _) = seed(&f);
    let c = f.connection();
    for allowed in [false, true, false] {
        allow(allowed);
        let Payload::Tags(tags) = f
            .call(
                &c,
                1,
                Command::ListTags {
                    choice: TagChoice::All,
                    limit: None,
                    cursor: None,
                },
            )
            .result
            .unwrap()
        else {
            panic!("tags");
        };
        assert!(
            tags.tags
                .iter()
                .any(|tag| row(tag).source == TagSource::Manual)
        );
        assert_eq!(
            tags.tags
                .iter()
                .filter(|tag| row(tag).source == TagSource::Ai)
                .count(),
            if allowed { 3 } else { 0 }
        );
        assert!(
            tags.tags
                .iter()
                .all(|tag| !row(tag).name.contains("hidden"))
        );
        for tag in ["blue_sky", "青空", "manual blue_sky"] {
            let Payload::Items(items) = f
                .call(
                    &c,
                    2,
                    Command::ItemsByTag {
                        tag: tag.into(),
                        kind: None,
                        limit: None,
                        cursor: None,
                    },
                )
                .result
                .unwrap()
            else {
                panic!("items");
            };
            assert_eq!(items.items.len(), usize::from(allowed), "{tag}");
            if allowed {
                let item = row(&items.items[0]);
                assert_eq!(item.matched_auto, Some(true));
                assert_eq!(item.matched_manual, Some(tag.starts_with("manual")));
            }
        }
        let Payload::Info(info) = f
            .call(
                &c,
                3,
                Command::GetItemInfo {
                    items: vec![ItemRef {
                        path: path.to_string_lossy().into_owned(),
                        subresource: None,
                    }],
                    limit: None,
                    cursor: None,
                },
            )
            .result
            .unwrap()
        else {
            panic!("info");
        };
        let item = row(&info.items[0]);
        if allowed {
            let AutoTagsField::Present(auto) = &item.auto_tags else {
                panic!("automatic tags");
            };
            assert_eq!(auto.general[0].tag, "blue_sky");
            assert!(auto.general[0].name.contains("青空"));
            assert_eq!(auto.character[0].tag, "hero");
            assert_eq!(auto.copyright[0].tag, "series");
            assert_eq!(auto.ratings.general, 0.9);
            assert_eq!(auto.stale, Some(true));
            assert!(!serde_json::to_string(auto).unwrap().contains("hidden"));
        } else {
            assert_eq!(item.auto_tags, AutoTagsField::NotPermitted);
            assert!(!serde_json::to_string(&info).unwrap().contains("blue_sky"));
        }
    }
}

#[test]
fn mcp_auto_tag_list_names_select_one_english_term_with_duplicate_japanese_labels() {
    let f = Fixture::new();
    let (blue_path, blue_key) = seed(&f);
    let sky_path = f._dir.path().join("sky.png");
    image::RgbaImage::new(2, 3).save(&sky_path).unwrap();
    let sky_key = crate::tags_db::item_key_for_path(&sky_path);
    let db = crate::tags_db::TagsDb::open().unwrap();
    db.connection()
        .execute(
            "DELETE FROM auto_item_tags WHERE item_key=?1 AND tag<>'blue_sky'",
            [&blue_key],
        )
        .unwrap();
    db.connection()
        .execute(
            "INSERT INTO auto_tag_items
             SELECT ?1,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
                    rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at
               FROM auto_tag_items WHERE item_key=?2",
            rusqlite::params![sky_key, blue_key],
        )
        .unwrap();
    db.connection()
        .execute(
            "INSERT INTO auto_item_tags VALUES (?1,'sky','general',0.9)",
            [&sky_key],
        )
        .unwrap();
    drop(db);

    let mut context = context();
    context.dictionary = Arc::new(crate::tag_dictionary::TagDictionary::from_json(
        br#"{"format":1,"vocab":"fixture","entries":{}}"#,
        Some(r#"{"format":1,"vocab":"fixture","entries":{"blue_sky":{"ja":"青空","cat":"general"},"sky":{"ja":"青空","cat":"general"}}}"#.as_bytes()),
        0,
    ).unwrap());
    context.name_mode = crate::settings::AutoTagNameMode::Japanese;
    assert_eq!(
        context
            .dictionary
            .display_name("blue_sky", context.name_mode),
        "青空"
    );
    assert_eq!(
        context.dictionary.display_name("sky", context.name_mode),
        "青空"
    );
    f.handlers
        .readers
        .install_auto_tag_context(Some(Arc::new(context)));
    allow(true);
    let c = f.connection();
    // Both Japanese aliases still work for a human-entered query. A listed
    // machine query, however, must select just its own English model term.
    let Payload::Items(japanese) = f
        .call(
            &c,
            1,
            Command::ItemsByTag {
                tag: "青空".into(),
                kind: None,
                limit: None,
                cursor: None,
            },
        )
        .result
        .unwrap()
    else {
        panic!("items");
    };
    assert_eq!(japanese.items.len(), 2);
    for choice in [TagChoice::All, TagChoice::Recent, TagChoice::Frequent] {
        let Payload::Tags(tags) = f
            .call(
                &c,
                2,
                Command::ListTags {
                    choice,
                    limit: None,
                    cursor: None,
                },
            )
            .result
            .unwrap()
        else {
            panic!("tags");
        };
        let ai: Vec<_> = tags
            .tags
            .iter()
            .map(row)
            .filter(|tag| tag.source == TagSource::Ai)
            .collect();
        assert_eq!(ai.len(), 2);
        for tag in ai {
            assert_eq!(tag.count, 1);
            let expected = match tag.name.as_str() {
                "blue_sky" => &blue_path,
                "sky" => &sky_path,
                other => panic!("expected an English query, got {other}"),
            };
            let Payload::Items(items) = f
                .call(
                    &c,
                    3,
                    Command::ItemsByTag {
                        tag: tag.name.clone(),
                        kind: None,
                        limit: None,
                        cursor: None,
                    },
                )
                .result
                .unwrap()
            else {
                panic!("items");
            };
            assert_eq!(items.items.len(), 1, "{}", tag.name);
            let item = row(&items.items[0]);
            assert!(crate::folder_tree::path_eq(
                std::path::Path::new(&item.path),
                expected
            ));
            assert_eq!(item.matched_auto, Some(true));
        }
    }
}

#[test]
fn mcp_auto_tags_remove_tags_prepares_only_the_manual_delta() {
    let f = Fixture::new();
    let (path, key) = seed(&f);
    let ctx = ReadContext::new(
        &f.handlers,
        permission().unwrap(),
        Arc::new(AtomicBool::new(false)),
    );
    let prepared = metadata_write::prepare(
        Command::RemoveTags {
            items: vec![ItemRef {
                path: path.to_string_lossy().into_owned(),
                subresource: None,
            }],
            tags: vec!["manual".into(), "blue_sky".into()],
        },
        &ctx,
        "fixture".into(),
    )
    .unwrap();
    let metadata_write::PreparedWrite::Tags(prepared) = prepared else {
        panic!("tags");
    };
    assert!(!prepared.add);
    let target = prepared.items[0].target.as_ref().unwrap();
    let handle = crate::tag_write_worker::TagWriteHandle::spawn();
    handle.submit(crate::tag_write_worker::TagWriteJob {
        path: target.path.clone(),
        tag_sidecar: target.tag_sidecar.clone(),
        tx_id: 0,
        kind: crate::tag_write_worker::TagJobKind::Delta {
            tags: prepared.tags,
            add: prepared.add,
            agent: None,
        },
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(result) = handle.try_recv_result() {
            assert!(result.result.is_ok());
            break;
        }
        assert!(
            Instant::now() < deadline,
            "manual delta worker did not finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let db = crate::tags_db::TagsDb::open().unwrap();
    assert!(db.display_tags_for_item(&key).is_empty());
    let auto = crate::auto_tags::read_item(db.connection(), &key, &context())
        .unwrap()
        .unwrap();
    assert!(auto.tags.iter().any(|tag| tag.tag == "blue_sky"));
    assert_eq!(auto.hidden_tags.len(), 1);
}
