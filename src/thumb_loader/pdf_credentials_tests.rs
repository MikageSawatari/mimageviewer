#[cfg(windows)]
#[test]
fn pdf_credentials_neighbor_uses_saved_value_and_preserves_protected_meta() {
    use crate::pdf_passwords::{PdfCredential, PdfPasswordStore};
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("neighbor.pdf");
    std::fs::write(&path, b"fixture source").unwrap();
    let catalog = crate::catalog::CatalogDb::open(&temp.path().join("cache"), temp.path()).unwrap();
    let (mtime, size, _) = pdf_derived_stamp(&path).unwrap();
    let mut store = PdfPasswordStore::empty_for_test();
    store.set(&path, "neighbor-only");
    catalog.set_pdf_meta("neighbor.pdf", mtime, size, 0, true).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let observed = Arc::new(Mutex::new(Vec::new()));
    let scope = PdfRenderFixtureScope::install(PdfRenderFixture {
        result: Ok(crate::pdf_loader::RenderResult {
            image: image::DynamicImage::new_rgb8(12, 8),
            content_type: crate::pdf_loader::PdfPageContentType::Vector,
            page_count: 9,
            page_size_points: crate::pdf_loader::PdfPageSizePoints { width: 120.0, height: 80.0 },
        }),
        cancel_on_reply: None,
        observed_policy: Arc::new(Mutex::new(None)),
        observed_validity: None,
        observed_requests: Some(observed.clone()),
    });
    process_neighbor_prefetch(&path, &catalog, 64, 75, &cancel, &PdfCredential::None);
    assert!(observed.lock().unwrap().is_empty());
    let credential = store.saved_credential(&path);
    assert_eq!(store.decrypt_calls_for_test(), 0);
    process_neighbor_prefetch(&path, &catalog, 64, 75, &cancel, &credential);
    drop(scope);
    let requests = observed.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].password.as_deref() == Some("neighbor-only"));
    assert_eq!(store.decrypt_calls_for_test(), 1);
    assert_eq!(catalog.get_pdf_meta("neighbor.pdf", mtime, size).unwrap(), Some((9, true)));
    assert!(catalog.load_one("pdfthumb:neighbor.pdf").unwrap().is_some());
    drop(requests);
    process_neighbor_prefetch(&path, &catalog, 64, 75, &cancel, &credential);
    assert_eq!(store.decrypt_calls_for_test(), 1);
}

#[cfg(windows)]
#[test]
fn pdf_credentials_neighbor_bad_saved_value_keeps_existing_negative_cache() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("wrong.pdf");
    std::fs::write(&path, b"fixture source").unwrap();
    let catalog = crate::catalog::CatalogDb::open(&temp.path().join("cache"), temp.path()).unwrap();
    let (mtime, size, _) = pdf_derived_stamp(&path).unwrap();
    let mut store = crate::pdf_passwords::PdfPasswordStore::empty_for_test();
    store.set(&path, "wrong");
    catalog.set_pdf_meta("wrong.pdf", mtime, size, 0, true).unwrap();
    let _scope = PdfRenderFixtureScope::install(PdfRenderFixture {
        result: Err(std::io::Error::other("Password required")),
        cancel_on_reply: None,
        observed_policy: Arc::new(Mutex::new(None)),
        observed_validity: None,
        observed_requests: None,
    });
    process_neighbor_prefetch(&path, &catalog, 64, 75, &Arc::new(AtomicBool::new(false)), &store.saved_credential(&path));
    assert_eq!(store.decrypt_calls_for_test(), 1);
    assert_eq!(catalog.get_pdf_meta("wrong.pdf", mtime, size).unwrap(), Some((0, true)));
    assert!(catalog.load_one("pdfthumb:wrong.pdf").unwrap().is_none());
}
#[test]
fn pdf_credentials_neighbor_without_saved_value_records_unprotected_success() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("plain.pdf");
    std::fs::write(&path, b"fixture source").unwrap();
    let catalog = crate::catalog::CatalogDb::open(&temp.path().join("cache"), temp.path()).unwrap();
    let (mtime, size, _) = pdf_derived_stamp(&path).unwrap();
    let observed = Arc::new(Mutex::new(Vec::new()));
    let _scope = PdfRenderFixtureScope::install(PdfRenderFixture {
        result: Ok(crate::pdf_loader::RenderResult {
            image: image::DynamicImage::new_rgb8(12, 8),
            content_type: crate::pdf_loader::PdfPageContentType::Vector,
            page_count: 9,
            page_size_points: crate::pdf_loader::PdfPageSizePoints { width: 120.0, height: 80.0 },
        }),
        cancel_on_reply: None,
        observed_policy: Arc::new(Mutex::new(None)),
        observed_validity: None,
        observed_requests: Some(observed.clone()),
    });
    process_neighbor_prefetch(&path, &catalog, 64, 75, &Arc::new(AtomicBool::new(false)), &crate::pdf_passwords::PdfCredential::None);
    let requests = observed.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].password.is_none());
    assert_eq!(catalog.get_pdf_meta("plain.pdf", mtime, size).unwrap(), Some((9, false)));
    assert!(catalog.load_one("pdfthumb:plain.pdf").unwrap().is_some());
}

