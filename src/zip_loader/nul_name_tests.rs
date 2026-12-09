use super::test_support::{png, raw_store_zip};
use super::*;

fn assert_batch_reads_build_decoded_name_index_once(cp932: bool) {
    let dir = tempfile::tempdir().unwrap();
    let image = png(7, 5);
    let names: Vec<_> = (0..32)
        .map(|index| {
            if cp932 {
                format!("表紙/{index:03}.png")
            } else {
                format!("nested/{index:03}.png")
            }
        })
        .collect();
    let raw_names: Vec<_> = names
        .iter()
        .map(|name| {
            if cp932 {
                let (raw, _, errors) = encoding_rs::SHIFT_JIS.encode(name);
                assert!(!errors);
                raw.into_owned()
            } else {
                let mut raw = name.as_bytes().to_vec();
                raw.push(0);
                raw
            }
        })
        .collect();
    let entries: Vec<_> = raw_names
        .iter()
        .map(|name| (name.as_slice(), image.as_slice()))
        .collect();
    // Each API must be able to seed the shared index, then reuse it through
    // the other API and a second pass on the same batch handle.
    for prefix_first in [false, true] {
        let path = dir.path().join(format!("batch-{prefix_first}.zip"));
        std::fs::write(&path, raw_store_zip(&entries, !cp932)).unwrap();
        let mut batch = open_archive(&path).unwrap();
        let builds_before = DECODED_NAME_INDEX_BUILD_COUNT.with(|count| count.get());
        let decodes_before = ZIP_NAME_DECODE_COUNT.with(|count| count.get());
        for _ in 0..2 {
            for name in names.iter().rev() {
                if prefix_first {
                    assert_eq!(
                        read_entry_prefix_from_archive(&mut batch, name, 8).unwrap(),
                        image[..8]
                    );
                }
                assert_eq!(read_entry_from_archive(&mut batch, name).unwrap(), image);
                if !prefix_first {
                    assert_eq!(
                        read_entry_prefix_from_archive(&mut batch, name, 8).unwrap(),
                        image[..8]
                    );
                }
            }
        }
        // Counting both builds and actual decodes distinguishes one full scan
        // from the old keyless path (zero builds, a new linear scan per read).
        assert_eq!(
            DECODED_NAME_INDEX_BUILD_COUNT.with(|count| count.get()) - builds_before,
            1
        );
        assert_eq!(
            ZIP_NAME_DECODE_COUNT.with(|count| count.get()) - decodes_before,
            names.len()
        );
    }
}

#[test]
fn trailing_nul_batch_reads_build_decoded_name_index_once() {
    assert_batch_reads_build_decoded_name_index_once(false);
}

#[test]
fn cp932_batch_reads_build_decoded_name_index_once() {
    assert_batch_reads_build_decoded_name_index_once(true);
}

#[test]
fn trailing_nul_names_enumerate_read_and_materialize_without_legacy_renames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unifyzip.zip");
    let images = [png(7, 5), png(8, 6), png(9, 7)];
    let bytes = raw_store_zip(
        &[
            (b"001.png\0", &images[0]),
            ("表紙.png\0".as_bytes(), &images[1]),
            (b"nested/\0", b""),
            (b"nested/002.png\0", &images[2]),
            (b"\0\0", b""),
        ],
        true,
    );
    std::fs::write(&path, &bytes).unwrap();
    let enumeration = enumerate_image_entries_detailed(&path).unwrap();
    let names = ["001.png", "表紙.png", "nested/002.png"];
    assert_eq!(enumeration.entries.len(), 3);
    assert!(enumeration.legacy_renames.is_empty());
    assert_eq!(
        enumeration
            .entries
            .iter()
            .map(|entry| entry.entry_name.as_str())
            .collect::<Vec<_>>(),
        names
    );
    let mut raw = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    assert_eq!(raw.by_index_raw(2).unwrap().name_raw(), b"nested/\0");
    assert!(!raw.by_index_raw(2).unwrap().is_dir());
    assert!(!zip_name_is_file(&normalized_zip_entry_name(
        &raw.by_index_raw(2).unwrap()
    )));
    assert!(!zip_name_is_file(&normalized_zip_entry_name(
        &raw.by_index_raw(4).unwrap()
    )));

    let key = ArchiveCacheKey::from_path(&path).unwrap();
    let mut batch = open_archive(&path).unwrap();
    for (index, name) in names.iter().enumerate() {
        // Public reads own the captured outer key; repeat to use its cached map.
        for _ in 0..2 {
            assert_eq!(read_entry_bytes(&path, name).unwrap(), images[index]);
        }
        assert_eq!(
            read_entry_from_archive(&mut batch, name).unwrap(),
            images[index]
        );
        assert_eq!(
            read_entry_prefix_from_archive(&mut batch, name, 8).unwrap(),
            images[index][..8]
        );
        // No crate raw-name shortcut matches; the existing map holds original indices.
        assert!(raw.index_for_name(name).is_none());
        assert_eq!(
            resolve_entry_index(&mut raw, name, Some(key.clone()), None).unwrap(),
            [0, 1, 3][index]
        );
        assert_eq!(
            resolve_entry_index(&mut raw, name, None, None).unwrap(),
            [0, 1, 3][index]
        );
    }
    // Verify the map's contents directly; another parallel test may evict the
    // process-wide eight-archive cache at any time.
    let map = build_decoded_name_index_map(&mut raw, None).unwrap();
    assert_eq!(map.get("nested/002.png"), Some(&3));
    let tree = crate::zip_tree::ZipTree::build(path.clone(), enumeration.entries);
    assert!(tree.root.dirs.contains_key("nested"));
    let (items, _) = tree.materialize_level(&[], crate::settings::SortOrder::FileName);
    assert!(items.iter().any(|item| matches!(
        item,
        crate::grid_item::GridItem::ZipDir { dir_prefix, .. } if dir_prefix == "nested/"
    )));
    assert!(tree.all_cache_keys().iter().all(|key| !key.contains('\0')));
    assert_eq!(first_image_entry(&path, None).as_deref(), Some("001.png"));
    assert_eq!(
        read_first_image_bytes(&path).unwrap(),
        ("001.png".to_owned(), images[0].clone())
    );
    let prefixes = read_cover_auto_page_prefixes(&path, "001.png", None).unwrap();
    assert_eq!(prefixes.len(), 2);
    for (name, prefix) in prefixes {
        let index = names.iter().position(|expected| *expected == name).unwrap();
        assert_eq!(prefix.unwrap(), images[index]);
    }
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn trailing_nul_cp932_names_keep_only_encoding_legacy_renames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cp932-nul.zip");
    let image = png(7, 5);
    let name = "表紙/日本.png";
    let (encoded, _, errors) = encoding_rs::SHIFT_JIS.encode(name);
    assert!(!errors);
    let mut raw_name = encoded.into_owned();
    raw_name.extend_from_slice(b"\0\0");
    std::fs::write(&path, raw_store_zip(&[(&raw_name, &image)], false)).unwrap();
    let enumeration = enumerate_image_entries_detailed(&path).unwrap();
    assert_eq!(enumeration.entries[0].entry_name, name);
    assert_eq!(enumeration.legacy_renames.len(), 1);
    let (legacy, current) = &enumeration.legacy_renames[0];
    assert_ne!(legacy, current);
    assert_eq!(current, name);
    assert!(!legacy.contains('\0'));
    let mut batch = open_archive(&path).unwrap();
    assert_eq!(read_entry_from_archive(&mut batch, name).unwrap(), image);
    for _ in 0..2 {
        assert_eq!(read_entry_bytes(&path, name).unwrap(), image);
    }
    assert_eq!(first_image_entry(&path, None).as_deref(), Some(name));
}

#[test]
fn trailing_nul_nested_zip_and_cbz_names_resolve_at_both_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let image = png(7, 5);
    let cancel = Arc::new(AtomicBool::new(false));
    for extension in ["zip", "cbz"] {
        for outer_nul in [false, true] {
            let path = dir.path().join(format!("{extension}-{outer_nul}.zip"));
            let leaf = if outer_nul { "page.png" } else { "page.png\0" };
            let inner = raw_store_zip(&[(leaf.as_bytes(), &image)], true);
            let container = format!("inner.{extension}{}", if outer_nul { "\0" } else { "" });
            std::fs::write(
                &path,
                raw_store_zip(&[(container.as_bytes(), &inner)], true),
            )
            .unwrap();
            let name = format!("inner.{extension}/page.png");
            // Resolve the original container before enumeration warms nested bytes.
            assert_eq!(read_entry_bytes(&path, &name).unwrap(), image);
            let enumeration = enumerate_image_entries_detailed(&path).unwrap();
            assert_eq!(enumeration.entries.len(), 1);
            assert_eq!(enumeration.entries[0].entry_name, name);
            assert!(enumeration.legacy_renames.is_empty());
            assert_eq!(read_entry_bytes(&path, &name).unwrap(), image);
            assert_eq!(first_image_entry(&path, None).unwrap(), name);
            assert_eq!(
                read_first_image_bytes(&path).unwrap(),
                (name.clone(), image.clone())
            );
            let candidate = resolve_remote_image_candidate(&path, &name, &cancel).unwrap();
            assert_eq!(candidate.entry_name, name);
            let discovered = next_remote_image_candidate(&path, None, None, &cancel, None)
                .unwrap()
                .unwrap();
            assert_eq!(discovered.entry_name, name);
            assert_eq!(discovered.cursor, candidate.cursor);
            assert_eq!(
                read_remote_image_candidate_bytes_cancellable(&path, &candidate, &cancel).unwrap(),
                image
            );
        }
    }
}

#[test]
fn trailing_nul_remote_candidates_skip_directories_and_read_original_indices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("remote.zip");
    let image = png(7, 5);
    std::fs::write(
        &path,
        raw_store_zip(&[(b"nested/\0", b""), (b"nested/page.png\0", &image)], true),
    )
    .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    assert!(resolve_remote_image_candidate(&path, "nested/", &cancel).is_err());
    let candidate = next_remote_image_candidate(&path, None, None, &cancel, None)
        .unwrap()
        .unwrap();
    assert_eq!(candidate.entry_name, "nested/page.png");
    assert_eq!(candidate.cursor, RemoteArchiveCandidateCursor::Zip(vec![1]));
    assert_eq!(
        read_remote_image_candidate_bytes_cancellable(&path, &candidate, &cancel).unwrap(),
        image
    );
    assert!(
        next_remote_image_candidate(&path, None, Some(&candidate.cursor), &cancel, None)
            .unwrap()
            .is_none()
    );
}

#[test]
fn trailing_nul_rule_preserves_embedded_nul_and_all_decode_branches() {
    assert_eq!(decode_zip_entry_name(b"a\0b.png\0\0", "unused"), "a\0b.png");
    assert_eq!(decode_zip_entry_name(b"\0\0", "unused"), "");
    assert_eq!(decode_zip_entry_name(b"", "unused"), "");
    assert_eq!(
        decode_zip_entry_name(b"ordinary.png", "unused"),
        "ordinary.png"
    );
    // Invalid UTF-8 and invalid CP932 use the crate spelling, with the same rule.
    assert_eq!(
        decode_zip_entry_name(b"\x81", "fallback.png\0\0"),
        "fallback.png"
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("embedded.zip");
    let image = png(7, 5);
    std::fs::write(&path, raw_store_zip(&[(b"a\0b.png", &image)], true)).unwrap();
    let enumeration = enumerate_image_entries_detailed(&path).unwrap();
    assert_eq!(enumeration.entries[0].entry_name, "a\0b.png");
    assert!(enumeration.legacy_renames.is_empty());
    assert_eq!(read_entry_bytes(&path, "a\0b.png").unwrap(), image);
    assert!(read_entry_bytes(&path, "a").is_err());
}

#[test]
fn trailing_nul_collisions_reuse_existing_deterministic_name_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let exact_path = dir.path().join("exact.zip");
    let aliases_path = dir.path().join("aliases.zip");
    std::fs::write(
        &exact_path,
        raw_store_zip(&[(b"a.png", b"exact"), (b"a.png\0", b"alias")], true),
    )
    .unwrap();
    std::fs::write(
        &aliases_path,
        raw_store_zip(&[(b"a.png\0", b"first"), (b"a.png\0\0", b"last")], true),
    )
    .unwrap();
    for path in [&exact_path, &aliases_path] {
        let enumeration = enumerate_image_entries_detailed(path).unwrap();
        assert_eq!(enumeration.entries.len(), 2);
        assert!(
            enumeration
                .entries
                .iter()
                .all(|entry| entry.entry_name == "a.png")
        );
        assert!(enumeration.legacy_renames.is_empty());
        let mut batch = open_archive(path).unwrap();
        for _ in 0..2 {
            if path == &exact_path {
                // Raw exact match wins before either decoded-name lookup.
                assert_eq!(read_entry_bytes(path, "a.png").unwrap(), b"exact");
                assert_eq!(
                    read_entry_from_archive(&mut batch, "a.png").unwrap(),
                    b"exact"
                );
            } else {
                // Batch handles now share the last-wins map with individual reads.
                assert_eq!(read_entry_bytes(path, "a.png").unwrap(), b"last");
                assert_eq!(
                    read_entry_from_archive(&mut batch, "a.png").unwrap(),
                    b"last"
                );
                // Memory-only archives still use the existing first-wins scan.
                let mut keyless =
                    zip::ZipArchive::new(Cursor::new(std::fs::read(path).unwrap())).unwrap();
                assert_eq!(
                    read_by_name(&mut keyless, "a.png", None, None).unwrap(),
                    b"first"
                );
            }
        }
    }
}

#[test]
fn trailing_nul_compatibility_preserves_stored_deflate_and_backslash_names() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let image = png(7, 5);
    for method in [
        zip::CompressionMethod::Stored,
        zip::CompressionMethod::Deflated,
    ] {
        let path = dir.path().join(format!("{method:?}.zip"));
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default().compression_method(method);
        writer.add_directory("nested/", options).unwrap();
        writer
            .add_symlink("link.png", "nested/page.png", options)
            .unwrap();
        writer.start_file("nested\\page.png", options).unwrap();
        writer.write_all(&image).unwrap();
        writer.finish().unwrap();
        let enumeration = enumerate_image_entries_detailed(&path).unwrap();
        assert_eq!(enumeration.entries.len(), 1);
        assert_eq!(enumeration.entries[0].entry_name, "nested/page.png");
        assert!(enumeration.legacy_renames.is_empty());
        assert_eq!(read_entry_bytes(&path, "nested/page.png").unwrap(), image);
    }
}
