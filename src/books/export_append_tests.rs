use super::*;

#[test]
fn exported_file_cancellation_before_and_after_final_rename() {
    for boundary in [
        AppendPageBoundary::BeforeFileCreate,
        AppendPageBoundary::AfterFileCreate,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.gif");
        fs::write(&source, b"encoded").unwrap();
        let cancel = AtomicBool::new(false);
        let root = temp.path().join("books");
        fs::create_dir_all(root.join("out")).unwrap();
        let result = append_pages_controlled(
            temp.path().join("data"),
            root.clone(),
            "out".into(),
            pages_without_origin(vec![BookPageSource::File {
                src: source,
                original_name: "export.gif".into(),
            }]),
            Default::default(),
            None,
            |at, _| {
                if at == boundary {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            Some(&cancel),
        );
        let final_path = book_folder(&root, "out").join("0001_export.gif");
        if boundary == AppendPageBoundary::BeforeFileCreate {
            assert_eq!(result.unwrap_err(), EXPORT_APPEND_CANCELLED);
            assert!(!final_path.exists());
        } else {
            assert!(matches!(result.unwrap(), BookOpResult::Append(_)));
            assert_eq!(fs::read(final_path).unwrap(), b"encoded");
        }
        assert!(
            fs::read_dir(book_folder(&root, "out"))
                .unwrap()
                .all(|entry| !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".miv-book-op-"))
        );
    }
}

#[test]
fn exported_file_does_not_recreate_book_removed_before_copy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("books");
    let folder = root.join("out");
    fs::create_dir_all(&folder).unwrap();
    let source = temp.path().join("source.gif");
    fs::write(&source, b"encoded").unwrap();
    let result = append_pages_controlled(
        temp.path().join("data"),
        root.clone(),
        "out".into(),
        pages_without_origin(vec![BookPageSource::File {
            src: source.clone(),
            original_name: "export.gif".into(),
        }]),
        Default::default(),
        None,
        |at, _| {
            if at == AppendPageBoundary::BeforeFileCreate {
                fs::remove_dir(&folder).unwrap();
            }
        },
        Some(&AtomicBool::new(false)),
    );
    assert!(result.is_err());
    assert!(!folder.exists());
    assert_eq!(fs::read(source).unwrap(), b"encoded");
}

#[test]
fn exported_file_checks_cancellation_after_copy_and_flush_before_publish() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.gif");
    let dest = temp.path().join("0001_export.gif");
    fs::write(&source, b"encoded").unwrap();
    let copied = std::cell::Cell::new(false);
    let result = copy_file_snapshot_controlled(
        &source,
        &dest,
        |input, output| {
            let bytes = std::io::copy(input, output)?;
            copied.set(true);
            Ok(bytes)
        },
        &|| {
            assert!(copied.get());
            assert!(!dest.exists());
            Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                EXPORT_APPEND_CANCELLED,
            ))
        },
    );
    assert!(result.is_err());
    assert!(!dest.exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}
