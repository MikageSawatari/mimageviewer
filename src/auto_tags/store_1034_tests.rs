//! Fixed expectations for the shared borrowed visibility traversal (section 1.1034).
use super::*;
use rusqlite::params;

fn database() -> (tempfile::TempDir, crate::tags_db::TagsDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::tags_db::TagsDb::open_at(&dir.path().join("tags.db")).unwrap();
    (dir, db)
}

fn context() -> AutoTagReadContext {
    AutoTagReadContext::new(
        AutoTagReadPolicy::default(),
        Arc::new(
            TagDictionary::from_json(
                br#"{"format":1,"vocab":"test","entries":{"dictionary_hidden":{"hide":true}}}"#,
                None,
                0,
            )
            .unwrap(),
        ),
    )
}

fn term(conn: &Connection, id: u32, name: &str, category: &str) {
    conn.execute(
        "INSERT INTO auto_tag_terms(term_id,tag,category) VALUES(?1,?2,?3)",
        params![id, name, category],
    )
    .unwrap();
}

fn item(conn: &Connection, key: &str, created_at: i64, entries: &[(u32, f64)]) {
    conn.execute(
        "INSERT INTO auto_tag_items(item_key,run_id,model_id,vocab_version,score_floor,
         mtime,size,rotation,created_at,terms,
         rating_general,rating_sensitive,rating_questionable,rating_explicit)
         VALUES(?1,7,'model','vocab',0.2,101,202,90,?2,?3,0.1,0.2,0.3,0.4)",
        params![
            key,
            created_at,
            crate::auto_tag_store::encode_entries(entries.iter().copied())
        ],
    )
    .unwrap();
}

fn assert_names(conn: &Connection, ctx: &AutoTagReadContext, expected: &[&str]) {
    let all = read_filtered(conn, None, ctx).unwrap();
    let selected = read_filtered(conn, Some(&["item".into()]), ctx).unwrap();
    let bulk = read_items_bulk(conn, &["item".into()], ctx).unwrap();
    assert_eq!(bulk["item"].tags, all["item"].tags);
    assert_eq!(bulk["item"].ratings, all["item"].ratings);
    assert_eq!(all, selected);
    assert_eq!(
        all["item"]
            .tags
            .iter()
            .map(|tag| tag.tag.as_str())
            .collect::<Vec<_>>(),
        expected
    );
    let index = VisibleAutoTagIndex::build(conn, ctx, || false).unwrap();
    let counts = index.popular_tag_counts(100);
    assert_eq!(counts, popular_tag_counts(conn, ctx, 100).unwrap());
    let terms = expected
        .iter()
        .map(|name| ((*name).to_owned(), TermMatchKind::Exact))
        .collect::<Vec<_>>();
    assert_eq!(
        index.match_terms_with_kinds(&terms, || false).unwrap(),
        match_terms_with_kinds(conn, &terms, ctx).unwrap()
    );
}

#[test]
fn tag_index_1034_cutoff_keeps_exact_minimum_and_nonfinite_order() {
    let (_dir, db) = database();
    let conn = db.connection();
    let ctx = context();
    for (id, name) in [
        (1, "nan"),
        (2, "positive_inf"),
        (3, "at_minimum"),
        (4, "below"),
        (5, "negative_inf"),
    ] {
        term(conn, id, name, "general");
    }
    item(
        conn,
        "item",
        4,
        &[
            (1, f64::NAN),
            (2, f64::INFINITY),
            (3, 0.35),
            (4, 0.349),
            (5, f64::NEG_INFINITY),
        ],
    );
    assert_names(conn, &ctx, &["at_minimum"]);
}

#[test]
fn tag_index_1034_cutoff_keeps_exact_category_caps_and_tie_order() {
    let (_dir, db) = database();
    let conn = db.connection();
    let mut ctx = context();
    ctx.policy.caps = AutoTagCaps {
        general: 1,
        character: 1,
        copyright: 1,
    };
    for (id, name, cat) in [
        (1, "a", "general"),
        (2, "b", "general"),
        (3, "c", "character"),
        (4, "d", "copyright"),
        (5, "e", "copyright"),
    ] {
        term(conn, id, name, cat);
    }
    item(
        conn,
        "item",
        4,
        &[(1, 0.8), (2, 0.8), (3, 0.8), (4, 0.8), (5, 0.8)],
    );
    assert_names(conn, &ctx, &["a", "c", "d"]);
}

#[test]
fn tag_index_1034_same_english_name_counts_and_first_category_are_preserved() {
    let (_dir, db) = database();
    let conn = db.connection();
    let ctx = context();
    term(conn, 1, "shared", "character");
    term(conn, 2, "shared", "general");
    // Insert out of key order: first-seen means item-key scan order.
    item(conn, "b", 20, &[(2, 0.8)]);
    item(conn, "a", 10, &[(1, 0.9), (2, 0.8)]);
    let index = VisibleAutoTagIndex::build(conn, &ctx, || false).unwrap();
    let expected = vec![AutoTagCount {
        tag: "shared".into(),
        category: AutoTagCategory::Character,
        count: 3,
        last_created_at: 20,
    }];
    assert_eq!(index.popular_tag_counts(100), expected);
    assert_eq!(popular_tag_counts(conn, &ctx, 100).unwrap(), expected);
    let terms = vec![("shared".into(), TermMatchKind::Exact)];
    let matches = index.match_terms_with_kinds(&terms, || false).unwrap();
    assert_eq!(matches, match_terms_with_kinds(conn, &terms, &ctx).unwrap());
    assert_eq!(
        matches[0]
            .items
            .iter()
            .map(|item| item.item_key.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(index.benchmark_counts(), (2, 3, 1));
}

#[test]
fn tag_index_1034_dense_sparse_boundary_hidden_empty_and_present_are_equivalent() {
    let mut observed = Vec::new();
    for max_id in [65_544u32, 65_545u32] {
        // 2 terms * 4 + 65,536
        for hide_item in [false, true] {
            let (_dir, db) = database();
            let conn = db.connection();
            let ctx = context();
            term(conn, 1, "dictionary_hidden", "general");
            term(conn, max_id, "visible", "general");
            item(conn, "item", 4, &[(1, 0.9), (max_id, 0.8)]);
            if hide_item {
                conn.execute("INSERT INTO auto_tag_hidden(item_key,tag,hidden_at) VALUES('item','visible',5)", []).unwrap();
            }
            let table = TermTable::load(conn, &ctx).unwrap();
            assert_eq!(matches!(table, TermTable::Sparse(_)), max_id == 65_545);
            assert_names(conn, &ctx, if hide_item { &[] } else { &["visible"] });
            observed.push(
                VisibleAutoTagIndex::build(conn, &ctx, || false)
                    .unwrap()
                    .popular_tag_counts(100),
            );
        }
    }
    assert_eq!(observed[0], observed[2]);
    assert_eq!(observed[1], observed[3]);
}

#[test]
fn tag_index_1034_missing_id_after_threshold_or_caps_cutoff_remains_error() {
    for caps_cutoff in [false, true] {
        let (_dir, db) = database();
        let conn = db.connection();
        let mut ctx = context();
        if caps_cutoff {
            ctx.policy.caps = AutoTagCaps {
                general: 1,
                character: 0,
                copyright: 0,
            };
        }
        term(conn, 1, "visible", "general");
        item(
            conn,
            "item",
            4,
            &[(1, 0.9), (999, if caps_cutoff { 0.8 } else { 0.1 })],
        );
        assert!(read_filtered(conn, None, &ctx).is_err());
        assert!(read_items_bulk(conn, &["item".into()], &ctx).is_err());
        assert!(VisibleAutoTagIndex::build(conn, &ctx, || false).is_err());
    }
}

#[test]
fn tag_index_1034_cache_reports_build_then_reuse_and_old_api_remains_compatible() {
    let (_dir, db) = database();
    let conn = db.connection();
    let ctx = context();
    term(conn, 1, "visible", "general");
    item(conn, "item", 4, &[(1, 0.9)]);
    let mut cache = AutoTagIndexCache::default();
    let tx = conn.unchecked_transaction().unwrap();
    assert!(
        cache
            .get_or_build_with_status(&tx, &ctx, || false)
            .unwrap()
            .1
    );
    assert!(
        !cache
            .get_or_build_with_status(&tx, &ctx, || false)
            .unwrap()
            .1
    );
    assert_eq!(
        cache
            .get_or_build(&tx, &ctx, || false)
            .unwrap()
            .benchmark_counts(),
        (1, 1, 1)
    );
}

#[test]
fn tag_index_1034_borrowed_codec_preserves_bits_and_rejects_partial_entries() {
    let entries = [
        (7, f64::NAN),
        (9, f64::INFINITY),
        (11, f64::NEG_INFINITY),
        (12, 0.35),
    ];
    let blob = crate::auto_tag_store::encode_entries(entries);
    let borrowed = crate::auto_tag_store::borrow_entries(&blob)
        .unwrap()
        .collect::<Vec<_>>();
    let owned = crate::auto_tag_store::decode(&blob).unwrap();
    for (expected, (borrowed, owned)) in entries.iter().zip(borrowed.iter().zip(&owned)) {
        assert_eq!(expected.0, borrowed.0);
        assert_eq!(expected.1.to_bits(), borrowed.1.to_bits());
        assert_eq!(borrowed.1.to_bits(), owned.1.to_bits());
    }
    assert!(crate::auto_tag_store::borrow_entries(&blob[..blob.len() - 1]).is_err());
    assert!(crate::auto_tag_store::decode(&blob[..blob.len() - 1]).is_err());
}

#[test]
fn tag_index_1034_u32_item_count_and_key_byte_boundaries_are_checked() {
    let max = u32::MAX as usize;
    assert_eq!(checked_index_len(max - 1, 1, "items").unwrap(), u32::MAX);
    assert!(checked_index_len(max, 1, "items").is_err());
    assert_eq!(checked_index_len(max - 3, 3, "keys").unwrap(), u32::MAX);
    assert!(checked_index_len(max - 3, 4, "keys").is_err());
    assert!(checked_index_len(usize::MAX, 1, "keys").is_err());
}

#[test]
fn tag_index_1034_concatenated_keys_keep_empty_and_utf8_boundaries() {
    let (_dir, db) = database();
    let conn = db.connection();
    let ctx = context();
    term(conn, 1, "visible", "general");
    for key in ["", "ascii", "\u{65e5}\u{672c}\u{8a9e}"] {
        item(conn, key, 4, &[(1, 0.9)]);
    }
    let index = VisibleAutoTagIndex::build(conn, &ctx, || false).unwrap();
    let terms = vec![("visible".into(), TermMatchKind::Exact)];
    assert_eq!(
        index.match_terms_with_kinds(&terms, || false).unwrap(),
        match_terms_with_kinds(conn, &terms, &ctx).unwrap()
    );
    assert_eq!(index.item_key(0), "");
    assert_eq!(index.item_key(1), "ascii");
    assert_eq!(index.item_key(2), "\u{65e5}\u{672c}\u{8a9e}");
}
