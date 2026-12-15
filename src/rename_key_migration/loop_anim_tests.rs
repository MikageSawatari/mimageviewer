use super::*;
use crate::image_combine::CombineSourceRef;
use crate::loop_anim::store;

#[test]
fn loop_anim_recipe_rename_collision_removes_old_row_and_invalidates_output_index() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let old = tmp.path().join("old.gif");
    let new = tmp.path().join("new.gif");
    let old_recipe = store::test_recipe(store::test_doc(&old));
    let mut destination = old_recipe.clone();
    destination.doc.period_s = 4.;
    store::save_recipe(&data, &old, &old_recipe).unwrap();
    store::save_recipe(&data, &new, &destination).unwrap();

    let report = run_at(&data, &old, &new);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(report.store_mutations.loop_anim_index_stale());
    assert!(store::read_recipe(&data, &old).unwrap().is_none());
    assert_eq!(store::read_recipe(&data, &new).unwrap(), Some(destination));
}

#[test]
fn loop_anim_stores_follow_file_archive_page_rename_purge_copy_and_effects() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    for kind in 0..3 {
        let old = tmp.path().join(format!(
            "old{kind}.{}",
            if kind == 2 { "pdf" } else { "zip" }
        ));
        let new = tmp.path().join(format!(
            "new{kind}.{}",
            if kind == 2 { "pdf" } else { "zip" }
        ));
        let source = match kind {
            0 => CombineSourceRef::File { path: old.clone() },
            1 => CombineSourceRef::ZipEntry {
                zip_path: old.clone(),
                entry_name: "a.png".into(),
            },
            _ => CombineSourceRef::PdfPage {
                pdf_path: old.clone(),
                page_num: 2,
            },
        };
        let next = match kind {
            0 => CombineSourceRef::File { path: new.clone() },
            1 => CombineSourceRef::ZipEntry {
                zip_path: new.clone(),
                entry_name: "a.png".into(),
            },
            _ => CombineSourceRef::PdfPage {
                pdf_path: new.clone(),
                page_num: 2,
            },
        };
        let mut doc = store::test_doc(&old);
        doc.source.source = source;
        let key = crate::ui_dialogs::image_combine::resolver::source_page_key(&doc.source.source);
        store::save_draft(&data, &key, &doc).unwrap();
        let recipe = store::test_recipe(doc.clone());
        store::save_recipe(&data, &old, &recipe).unwrap();
        let report = run_at(&data, &old, &new);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.store_mutations.loop_anim_index_stale());
        let mut source = doc.source.clone();
        source.source = next;
        let next_key = crate::ui_dialogs::image_combine::resolver::source_page_key(&source.source);
        assert!(
            store::read_draft(&data, &key, doc.source.clone())
                .unwrap()
                .is_none()
        );
        assert_eq!(
            store::read_draft(&data, &next_key, source.clone())
                .unwrap()
                .unwrap()
                .source,
            source
        );
        assert_eq!(
            store::read_recipe(&data, &new).unwrap().unwrap().doc.source,
            doc.source,
            "embedded recipe source paths must not migrate"
        );
        let copied = tmp.path().join(format!("copy{kind}.png"));
        let copied_report = copy_stores_at(&data, &[StoreCopyPathMapping::exact(&new, &copied)]);
        assert!(
            copied_report.errors.is_empty(),
            "{:?}",
            copied_report.errors
        );
        assert!(copied_report.store_mutations.loop_anim_index_stale());
        assert_eq!(store::read_recipe(&data, &copied).unwrap(), Some(recipe));
        let purge = purge_removed_scopes_at(
            &data,
            &[crate::delete_worker::DeleteSourceScope::Exact(new.clone())],
            if kind == 2 {
                std::slice::from_ref(&new)
            } else {
                &[]
            },
        );
        assert!(purge.errors.is_empty(), "{:?}", purge.errors);
        assert!(purge.store_mutations.loop_anim_index_stale());
        assert!(
            store::read_draft(&data, &next_key, source)
                .unwrap()
                .is_none()
        );
        assert!(store::read_recipe(&data, &new).unwrap().is_none());
    }
    let descriptors: Vec<_> = STORES
        .iter()
        .filter(|s| s.file == "loop_animation.db")
        .collect();
    assert_eq!(descriptors.len(), 2);
    let comic = STORES.iter().find(|s| s.file == "comic.db").unwrap();
    for descriptor in descriptors {
        assert_eq!(descriptor.book_policy, comic.book_policy);
        assert!(descriptor.copies_with_content_identity);
        assert!(descriptor.orphan_cleanup);
        let mut effect = StoreMutationEffects::default();
        effect.record_rows_changed(descriptor, 0);
        assert!(!effect.loop_anim_index_stale());
        let mut changed = StoreMutationEffects::default();
        changed.record_rows_changed(descriptor, 1);
        effect.merge(changed);
        assert_eq!(
            effect.loop_anim_index_stale(),
            descriptor.table == "loop_anim_recipes"
        );
    }
}
