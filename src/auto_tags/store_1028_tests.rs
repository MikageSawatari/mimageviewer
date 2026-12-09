//! Acceptance tests use frozen legacy rows as their independent visibility oracle.
use super::*;
use crate::auto_tag_upgrade::{Progress, legacy, upgrade};
use rusqlite::params;

fn context() -> AutoTagReadContext {
    let dictionary = r#"{"format":1,"vocab":"1028","entries":{
        "dictionary_hidden":{"hide":true},
        "long_hair":{"ja":"長い髪"},
        "flowing_hair":{"ja":"長い髪"},
        "short_hair":{"ja":"短い髪"}
    }}"#;
    AutoTagReadContext::new(
        AutoTagReadPolicy::default(),
        Arc::new(TagDictionary::from_json(dictionary.as_bytes(), None, 0).unwrap()),
    )
}

fn random(seed: &mut u64) -> usize {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    (*seed >> 32) as usize
}

fn hide(conn: &Connection, key: &str, tag: &str) {
    conn.execute(
        "INSERT INTO auto_tag_hidden(item_key,tag,hidden_at) VALUES(?1,?2,500)",
        params![key, tag],
    )
    .unwrap();
}

/// The legacy query's ordering and data, without the new codec or read boundary.
/// Unknown categories/orphan rows are intentionally excluded: §1028 explicitly
/// discards them during conversion, unlike normal released rows being compared.
fn legacy_items(conn: &Connection) -> BTreeMap<String, AutoItem> {
    let mut stmt = conn.prepare(
        "SELECT item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,
                rotation,created_at,rating_general,rating_sensitive,rating_questionable,rating_explicit
         FROM auto_tag_items ORDER BY item_key",
    ).unwrap();
    let mut result = BTreeMap::new();
    for row in stmt
        .query_map([], |row| {
            Ok(AutoItem {
                item_key: row.get(0)?,
                record: AutoTagRecord {
                    run_id: row.get(1)?,
                    model_id: row.get(2)?,
                    vocab_version: row.get(3)?,
                    score_floor: row.get(4)?,
                    mtime: row.get(5)?,
                    size: row.get(6)?,
                    cover_ref: row.get(7)?,
                    rotation: row.get(8)?,
                    created_at: row.get(9)?,
                },
                ratings: AutoTagRatings {
                    general: row.get(10)?,
                    sensitive: row.get(11)?,
                    questionable: row.get(12)?,
                    explicit: row.get(13)?,
                },
                tags: Vec::new(),
                hidden_tags: Vec::new(),
            })
        })
        .unwrap()
    {
        let mut item = row.unwrap();
        let mut tags = conn
            .prepare(
                "SELECT tag,category,score FROM auto_item_tags WHERE item_key=?1
             AND category IN ('general','character','copyright') ORDER BY score DESC,tag ASC",
            )
            .unwrap();
        item.tags = tags
            .query_map([&item.item_key], |row| {
                let category: String = row.get(1)?;
                Ok(AutoTag {
                    tag: row.get(0)?,
                    category: AutoTagCategory::parse(&category).unwrap(),
                    score: row.get(2)?,
                })
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut hidden = conn
            .prepare("SELECT tag,hidden_at FROM auto_tag_hidden WHERE item_key=?1 ORDER BY tag")
            .unwrap();
        item.hidden_tags = hidden
            .query_map([&item.item_key], |row| {
                Ok(AutoTagHidden {
                    tag: row.get(0)?,
                    hidden_at: row.get(1)?,
                })
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        result.insert(item.item_key.clone(), item);
    }
    result
}

fn oracle_visible(
    raw: &BTreeMap<String, AutoItem>,
    ctx: &AutoTagReadContext,
) -> BTreeMap<String, AutoItem> {
    raw.iter()
        .map(|(key, raw)| {
            let mut item = raw.clone();
            let mut used = [0usize; 3];
            item.tags.retain(|tag| {
                let (threshold, cap) = match tag.category {
                    AutoTagCategory::General => {
                        (ctx.policy.thresholds.general, ctx.policy.caps.general)
                    }
                    AutoTagCategory::Character => {
                        (ctx.policy.thresholds.character, ctx.policy.caps.character)
                    }
                    AutoTagCategory::Copyright => {
                        (ctx.policy.thresholds.copyright, ctx.policy.caps.copyright)
                    }
                };
                let threshold = if threshold.is_finite() {
                    threshold.clamp(0.2, 0.95)
                } else {
                    0.35
                };
                if !tag.score.is_finite()
                    || tag.score < threshold.max(raw.record.score_floor.max(0.2))
                    || raw.hidden_tags.iter().any(|hidden| hidden.tag == tag.tag)
                    || ctx.dictionary.is_hidden_by_user(&tag.tag)
                    || used[tag.category.index()] == cap
                {
                    return false;
                }
                used[tag.category.index()] += 1;
                true
            });
            (key.clone(), item)
        })
        .collect()
}

fn oracle_name_matches(
    tag: &str,
    term: &str,
    kind: TermMatchKind,
    ctx: &AutoTagReadContext,
) -> bool {
    std::iter::once(tag)
        .chain(ctx.dictionary.japanese_name(tag))
        .any(|name| {
            let name = normalize_tag_key(name);
            match kind {
                TermMatchKind::Exact => name == term,
                TermMatchKind::Prefix => name.starts_with(term),
            }
        })
}

fn oracle_matches(
    items: &BTreeMap<String, AutoItem>,
    terms: &[(String, TermMatchKind)],
    ctx: &AutoTagReadContext,
) -> Vec<TermMatches> {
    terms
        .iter()
        .map(|(term, kind)| {
            let term = normalize_tag_key(term);
            let matches = items
                .values()
                .filter(|item| {
                    !term.is_empty()
                        && item
                            .tags
                            .iter()
                            .any(|tag| oracle_name_matches(&tag.tag, &term, *kind, ctx))
                })
                .map(|item| AutoTagTermMatch {
                    item_key: item.item_key.clone(),
                    created_at: item.record.created_at,
                })
                .collect();
            TermMatches {
                term,
                kind: *kind,
                items: matches,
            }
        })
        .collect()
}

fn oracle_counts(
    items: &BTreeMap<String, AutoItem>,
    prefix: Option<&str>,
    ctx: &AutoTagReadContext,
) -> Vec<AutoTagCount> {
    let prefix = prefix.map(normalize_tag_key);
    let mut counts = BTreeMap::<String, AutoTagCount>::new();
    for item in items.values() {
        for tag in &item.tags {
            if prefix.as_ref().is_some_and(|prefix| {
                !oracle_name_matches(&tag.tag, prefix, TermMatchKind::Prefix, ctx)
            }) {
                continue;
            }
            let count = counts.entry(tag.tag.clone()).or_insert(AutoTagCount {
                tag: tag.tag.clone(),
                category: tag.category,
                count: 0,
                last_created_at: item.record.created_at,
            });
            count.count += 1;
            count.last_created_at = count.last_created_at.max(item.record.created_at);
        }
    }
    let mut counts: Vec<_> = counts.into_values().collect();
    counts.sort_by(|a, b| {
        b.last_created_at
            .cmp(&a.last_created_at)
            .then(a.tag.cmp(&b.tag))
    });
    counts
}

fn terms() -> Vec<(String, TermMatchKind)> {
    [
        " #ＬＯＮＧ＿ＨＡＩＲ ",
        "長い髪",
        "長い",
        "word_",
        "word_09",
        "shared_name",
        "dictionary_hidden",
        "",
        "missing",
    ]
    .into_iter()
    .flat_map(|term| {
        [TermMatchKind::Exact, TermMatchKind::Prefix].map(|kind| (term.to_owned(), kind))
    })
    .collect()
}

fn assert_consumers(
    conn: &Connection,
    expected: &BTreeMap<String, AutoItem>,
    ctx: &AutoTagReadContext,
) {
    let mut keys: Vec<_> = expected.keys().cloned().collect();
    keys.push("not-processed".into());
    keys.push(keys[0].clone());
    let bulk = read_items_bulk(conn, &keys, ctx).unwrap();
    assert_eq!(bulk.len(), expected.len());
    for (key, item) in expected {
        assert_eq!(
            read_item(conn, key, ctx).unwrap().as_ref(),
            Some(item),
            "{key}"
        );
        assert_eq!(
            bulk.get(key),
            Some(&AutoItemSummary {
                ratings: item.ratings,
                tags: item.tags.clone()
            })
        );
    }
    assert!(read_item(conn, "not-processed", ctx).unwrap().is_none());
    let terms = terms();
    let matches = oracle_matches(expected, &terms, ctx);
    assert_eq!(match_terms_with_kinds(conn, &terms, ctx).unwrap(), matches);
    let index = VisibleAutoTagIndex::build(conn, ctx, || false).unwrap();
    assert_eq!(
        index.items.len(),
        expected.len(),
        "empty records remain processed in the index"
    );
    assert_eq!(
        index.match_terms_with_kinds(&terms, || false).unwrap(),
        matches
    );
    let automatic_terms: Vec<_> = terms
        .chunks_exact(2)
        .map(|pair| pair[0].0.clone())
        .collect();
    let fallback: Vec<_> = matches
        .chunks_exact(2)
        .map(|pair| {
            if pair[0].items.is_empty() {
                pair[1].clone()
            } else {
                pair[0].clone()
            }
        })
        .collect();
    assert_eq!(match_terms(conn, &automatic_terms, ctx).unwrap(), fallback);
    let mut popular = oracle_counts(expected, None, ctx);
    popular.sort_by(|a, b| b.count.cmp(&a.count).then(a.tag.cmp(&b.tag)));
    for limit in [0, 1, 20, usize::MAX] {
        let wanted: Vec<_> = popular.iter().take(limit).cloned().collect();
        assert_eq!(popular_tag_counts(conn, ctx, limit).unwrap(), wanted);
        assert_eq!(index.popular_tag_counts(limit), wanted);
        for prefix in [
            None,
            Some("long_"),
            Some("長い"),
            Some("word_"),
            Some("missing"),
        ] {
            let counts: Vec<_> = oracle_counts(expected, prefix, ctx)
                .into_iter()
                .take(limit)
                .collect();
            assert_eq!(tag_counts(conn, ctx, prefix, limit).unwrap(), counts);
        }
    }
}

#[test]
fn tag_store_1028_migration_matches_legacy_visibility_for_every_consumer() {
    let dir = tempfile::tempdir().unwrap();
    let conn = Connection::open(dir.path().join("tags.db")).unwrap();
    legacy::init_schema(&conn).unwrap();
    let mut seed = 1028;
    for item_id in 0..24 {
        let key = format!("item-{item_id:03}");
        let mut tags = Vec::new();
        for word in 0..32 {
            let name = match word {
                0 => "dictionary_hidden".into(),
                1 => "long_hair".into(),
                2 => "flowing_hair".into(),
                3 => "short_hair".into(),
                _ => format!("word_{word:02}"),
            };
            let category = ["general", "character", "copyright"][word % 3];
            let score = f64::from([0.19f32, 0.2, 0.35, 0.6, 0.6, 0.8, 0.95][random(&mut seed) % 7]);
            tags.push((name, category, score));
        }
        let borrowed: Vec<_> = tags
            .iter()
            .map(|(tag, category, score)| (tag.as_str(), *category, *score))
            .collect();
        legacy::save(&conn, &key, &borrowed).unwrap();
        conn.execute(
            "UPDATE auto_tag_items SET created_at=?2,score_floor=?3 WHERE item_key=?1",
            params![key, item_id * 3, [0.2, 0.45, 0.7][item_id as usize % 3]],
        )
        .unwrap();
        for (tag, _, _) in &tags {
            if random(&mut seed) % 9 == 0 {
                hide(&conn, &key, tag);
            }
        }
        hide(&conn, &key, "no-longer-in-result");
    }
    legacy::save(&conn, "empty-record", &[]).unwrap();
    legacy::save(&conn, "filtered-empty", &[("low", "general", 0.1)]).unwrap();
    legacy::save(&conn, "category-a", &[("shared_name", "copyright", 0.9)]).unwrap();
    legacy::save(&conn, "category-z", &[("shared_name", "general", 0.9)]).unwrap();
    legacy::save(
        &conn,
        "ties",
        &[("z_tie", "general", 0.8), ("a_tie", "general", 0.8)],
    )
    .unwrap();
    // Intentionally discarded legacy anomalies never become visible records/terms.
    conn.execute_batch(
        "INSERT INTO auto_item_tags VALUES('orphan','orphan_word','general',0.9);
        INSERT INTO auto_item_tags VALUES('ties','unknown_word','artist',0.99);",
    )
    .unwrap();
    let raw = legacy_items(&conn);
    drop(conn);
    upgrade(dir.path(), Some("5.16.0"), &Progress::default()).unwrap();
    let conn = Connection::open(dir.path().join("tags.db")).unwrap();
    let discarded: usize = conn
        .query_row(
            "SELECT COUNT(*) FROM auto_tag_terms WHERE tag IN ('orphan_word','unknown_word')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(discarded, 0);
    assert!(read_item(&conn, "orphan", &context()).unwrap().is_none());
    let shared = AutoTagCount {
        tag: "shared_name".into(),
        category: AutoTagCategory::Copyright,
        count: 2,
        last_created_at: 987,
    };
    assert_eq!(
        tag_counts(&conn, &context(), Some("shared_name"), 20).unwrap(),
        vec![shared.clone()]
    );
    let index = VisibleAutoTagIndex::build(&conn, &context(), || false).unwrap();
    assert_eq!(
        index
            .popular_tag_counts(usize::MAX)
            .into_iter()
            .filter(|tag| tag.tag == "shared_name")
            .collect::<Vec<_>>(),
        vec![shared.clone()]
    );
    assert_eq!(
        popular_tag_counts(&conn, &context(), usize::MAX)
            .unwrap()
            .into_iter()
            .filter(|tag| tag.tag == "shared_name")
            .collect::<Vec<_>>(),
        vec![shared]
    );
    for thresholds in [
        AutoTagThresholds::default(),
        AutoTagThresholds {
            general: 0.6,
            character: 0.2,
            copyright: 0.9,
        },
        AutoTagThresholds {
            general: f64::NAN,
            character: f64::INFINITY,
            copyright: f64::NEG_INFINITY,
        },
    ] {
        for caps in [
            AutoTagCaps::default(),
            AutoTagCaps {
                general: 1,
                character: 0,
                copyright: 2,
            },
            AutoTagCaps {
                general: 0,
                character: 0,
                copyright: 0,
            },
        ] {
            let mut ctx = context();
            ctx.policy.thresholds = thresholds;
            ctx.policy.caps = caps;
            let expected = oracle_visible(&raw, &ctx);
            assert_consumers(&conn, &expected, &ctx);
            assert!(
                read_item(&conn, "empty-record", &ctx)
                    .unwrap()
                    .unwrap()
                    .tags
                    .is_empty()
            );
            if caps.general == 1 {
                assert_eq!(
                    read_item(&conn, "ties", &ctx).unwrap().unwrap().tags[0].tag,
                    "a_tie"
                );
            }
        }
    }
}

#[test]
fn tag_store_1028_cutoff_matches_full_scan_randomized_policy_matrix() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
    let conn = db.connection();
    let mut seed = 0xc07f_1028;
    let mut keys = Vec::new();
    for item_id in 0..16 {
        let key = format!("item-{item_id:03}");
        conn.execute("INSERT INTO auto_tag_items(item_key,run_id,model_id,vocab_version,score_floor,rotation,rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
            VALUES(?1,7,'model','vocab',?2,0,0.1,0.2,0.3,0.4,?3)", params![key, [0.1,0.2,0.5,0.8][item_id % 4], item_id]).unwrap();
        let mut tags = Vec::new();
        for word in 0..40 {
            let tag = match word {
                0 => "dictionary_hidden".into(),
                1 => "long_hair".into(),
                2 => "flowing_hair".into(),
                _ => format!("word_{word:02}"),
            };
            let category = [
                AutoTagCategory::General,
                AutoTagCategory::Character,
                AutoTagCategory::Copyright,
            ][word % 3];
            let score = [
                0.19,
                0.2,
                0.35,
                0.5,
                0.8,
                0.8,
                0.95,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ][random(&mut seed) % 9];
            if random(&mut seed) % 8 == 0 {
                hide(conn, &key, &tag);
            }
            tags.push(crate::auto_tag_store::StoredTag {
                tag,
                category,
                score,
            });
        }
        let blob = crate::auto_tag_store::encode(conn, "main", &tags).unwrap();
        conn.execute(
            "UPDATE auto_tag_items SET terms=?2 WHERE item_key=?1",
            params![key, blob],
        )
        .unwrap();
        // SQLite's old NOT NULL REAL could not contain NaN; a BLOB can.
        // It is invisible just like infinities, including when after a cutoff.
        if item_id == 0 {
            conn.execute(
                "INSERT INTO auto_tag_terms(tag,category) VALUES('nan_score','general')",
                [],
            )
            .unwrap();
            let id: u32 = conn
                .query_row(
                    "SELECT term_id FROM auto_tag_terms WHERE tag='nan_score'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let mut blob: Vec<u8> = conn
                .query_row(
                    "SELECT terms FROM auto_tag_items WHERE item_key=?1",
                    [&key],
                    |row| row.get(0),
                )
                .unwrap();
            blob.extend(crate::auto_tag_store::encode_entries([(id, f64::NAN)]));
            conn.execute(
                "UPDATE auto_tag_items SET terms=?2 WHERE item_key=?1",
                params![key, blob],
            )
            .unwrap();
        }
        keys.push(key);
    }
    let thresholds = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -1.0,
        0.2,
        0.35,
        0.5,
        0.8,
        0.95,
        2.0,
    ];
    for case in 0..160 {
        let mut ctx = context();
        ctx.policy.thresholds = AutoTagThresholds {
            general: thresholds[case % thresholds.len()],
            character: thresholds[random(&mut seed) % thresholds.len()],
            copyright: thresholds[random(&mut seed) % thresholds.len()],
        };
        ctx.policy.caps = AutoTagCaps {
            general: random(&mut seed) % 5,
            character: random(&mut seed) % 4,
            copyright: random(&mut seed) % 3,
        };
        if case % 10 == 0 {
            ctx.policy.caps = AutoTagCaps {
                general: 0,
                character: 0,
                copyright: 0,
            };
        }
        read_snapshot(conn, |conn| {
            let full = read_filtered(conn, None, &ctx)?;
            let cutoff = read_filtered(conn, Some(&keys), &ctx)?;
            assert_eq!(cutoff, full, "policy matrix case {case}");
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn tag_store_1028_corruption_propagates_through_all_read_consumers() {
    for corruption in ["length", "unknown-tail"] {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
        let conn = db.connection();
        conn.execute("INSERT INTO auto_tag_items(item_key,run_id,model_id,vocab_version,score_floor,rotation,rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
            VALUES('broken',7,'model','vocab',0.2,0,0,0,0,0,1)", []).unwrap();
        let mut blob = crate::auto_tag_store::encode(
            conn,
            "main",
            &[crate::auto_tag_store::StoredTag {
                tag: "visible".into(),
                category: AutoTagCategory::General,
                score: 0.9,
            }],
        )
        .unwrap();
        if corruption == "length" {
            blob.push(0);
        } else {
            blob.extend(crate::auto_tag_store::encode_entries([(u32::MAX, 0.01)]));
        }
        conn.execute(
            "UPDATE auto_tag_items SET terms=?1 WHERE item_key='broken'",
            [blob],
        )
        .unwrap();
        for all_caps_zero in [false, true] {
            let mut ctx = context();
            if all_caps_zero {
                ctx.policy.caps = AutoTagCaps {
                    general: 0,
                    character: 0,
                    copyright: 0,
                };
            }
            assert!(read_item(conn, "broken", &ctx).is_err(), "{corruption}");
            assert!(read_items_bulk(conn, &["broken".into()], &ctx).is_err());
            assert!(tag_counts(conn, &ctx, None, 20).is_err());
            assert!(tag_counts(conn, &ctx, Some("missing"), 20).is_err());
            assert!(popular_tag_counts(conn, &ctx, 20).is_err());
            assert!(match_terms(conn, &["visible".into()], &ctx).is_err());
            assert!(match_terms_with_kinds(conn, &terms(), &ctx).is_err());
            assert!(matches!(
                VisibleAutoTagIndex::build(conn, &ctx, || false),
                Err(AutoTagIndexError::Sql(_))
            ));
            // Permission denial remains an intentional no-SQL boundary even for corrupt data.
            let denied = ctx.for_mcp(false);
            assert!(read_item(conn, "broken", &denied).unwrap().is_none());
            assert!(
                read_items_bulk(conn, &["broken".into()], &denied)
                    .unwrap()
                    .is_empty()
            );
            assert!(tag_counts(conn, &denied, None, 20).unwrap().is_empty());
            assert!(popular_tag_counts(conn, &denied, 20).unwrap().is_empty());
            assert!(
                match_terms_with_kinds(conn, &terms(), &denied)
                    .unwrap()
                    .is_empty()
            );
            assert!(
                VisibleAutoTagIndex::build(conn, &denied, || false)
                    .unwrap()
                    .popular_tag_counts(20)
                    .is_empty()
            );
        }
    }
}
