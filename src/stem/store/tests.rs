use super::*;
use crate::stem::test_support;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn answer<T>(rx: mpsc::Receiver<T>) -> T {
    rx.recv_timeout(Duration::from_secs(30)).unwrap()
}
fn source(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, b"synthetic source").unwrap();
    path
}
fn key(
    store: &mut StemStore,
    path: &Path,
    stream: usize,
    mode: StemMode,
    version: &str,
) -> StemKey {
    answer(store.capture_key(path.to_owned(), stream, mode, version.to_owned())).unwrap()
}
fn same(a: &StemData, b: &StemData) {
    assert_eq!(a.mode, b.mode);
    assert_eq!(a.origin_secs.to_bits(), b.origin_secs.to_bits());
    assert_eq!(a.frames_48k, b.frames_48k);
    assert_eq!(a.parts.len(), b.parts.len());
    for (a, b) in a.parts.iter().zip(&b.parts) {
        assert_eq!(a.packet_lengths, b.packet_lengths);
        assert_eq!(a.data, b.data);
    }
}

#[test]
fn stem_1406_store_roundtrip_seven_keys_and_lazy_worker() {
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), "source");
    let wakes = Arc::new(AtomicUsize::new(0));
    let wake = wakes.clone();
    let mut store = StemStore::new(dir.path().to_owned(), move || {
        wake.fetch_add(1, Ordering::SeqCst);
    });
    assert!(!dir.path().join("stem_cache.db").exists());
    let k = key(&mut store, &source, 2, StemMode::Vocals, "v1");
    assert_eq!(k.path_key, crate::path_key::normalize_keep_drive(&source));
    let data = test_support::data(StemMode::Vocals, 2001, -0.37);
    assert_eq!(
        answer(store.save(k.clone(), source.clone(), data.clone(), None)),
        SaveOutcome::Saved
    );
    same(&data, &answer(store.lookup(k.clone())).unwrap());
    // Each field independently changes both the hash and the cache lookup.
    let variants = [
        StemKey {
            path_key: "other".into(),
            ..k.clone()
        },
        StemKey {
            mtime: k.mtime + 1,
            ..k.clone()
        },
        StemKey {
            source_size: k.source_size + 1,
            ..k.clone()
        },
        StemKey {
            stream_index: 3,
            ..k.clone()
        },
        StemKey {
            mode: StemMode::Four,
            ..k.clone()
        },
        StemKey {
            model_version: "v2".into(),
            ..k.clone()
        },
        StemKey {
            format_version: FORMAT_VERSION + 1,
            ..k.clone()
        },
    ];
    for different in variants {
        assert_ne!(different.id(), k.id());
        assert!(answer(store.lookup(different)).is_none());
    }
    assert_eq!(
        answer(store.total()),
        Some(StemCacheTotal {
            bytes: encoded_size(&data).unwrap(),
            songs: 1
        })
    );
    drop(store);
    assert_eq!(wakes.load(Ordering::SeqCst), 11);
    let mut reopened = StemStore::new(dir.path().to_owned(), || {});
    same(&data, &answer(reopened.lookup(k)).unwrap());
}

#[test]
fn stem_1406_empty_requests_never_create_cache_and_total_counts_sources() {
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), "song");
    let mut store = StemStore::new(dir.path().to_owned(), || {});
    let vocal = key(&mut store, &source, 0, StemMode::Vocals, "v1");
    let four = key(&mut store, &source, 0, StemMode::Four, "v1");
    assert!(answer(store.list()).unwrap().is_empty());
    assert_eq!(answer(store.total()), Some(StemCacheTotal::default()));
    assert!(answer(store.lookup(vocal.clone())).is_none());
    assert_eq!(answer(store.delete(vec![vocal.id()])), Some(0));
    assert_eq!(answer(store.delete_all()), Some(0));
    assert!(!dir.path().join("stem_cache.db").exists());
    assert!(!dir.path().join("stem_cache").exists());

    let first = test_support::data(StemMode::Vocals, 1001, 0.0);
    let second = test_support::data(StemMode::Four, 1001, 0.0);
    assert_eq!(
        answer(store.save(vocal.clone(), source.clone(), first.clone(), Some(1))),
        SaveOutcome::TooLarge
    );
    assert!(!dir.path().join("stem_cache.db").exists());
    assert!(!dir.path().join("stem_cache").exists());
    assert_eq!(
        answer(store.save(vocal.clone(), source.clone(), first.clone(), None)),
        SaveOutcome::Saved
    );
    assert_eq!(
        answer(store.save(four.clone(), source.clone(), second.clone(), None)),
        SaveOutcome::Saved
    );
    assert!(dir.path().join("stem_cache.db").is_file());
    assert!(dir.path().join("stem_cache").is_dir());
    assert_eq!(
        answer(store.total()),
        Some(StemCacheTotal {
            bytes: encoded_size(&first).unwrap() + encoded_size(&second).unwrap(),
            songs: 1,
        })
    );
    assert_eq!(answer(store.delete(vec![vocal.id()])), Some(1));
    assert!(answer(store.lookup(four)).is_some());
    assert_eq!(fs::read(source).unwrap(), b"synthetic source");
}

#[test]
fn stem_1406_store_rejects_corrupt_files_before_payload_allocation() {
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), "source");
    let mut store = StemStore::new(dir.path().to_owned(), || {});
    let k = key(&mut store, &source, 0, StemMode::Vocals, "v1");
    let data = test_support::data(StemMode::Vocals, 2001, 0.0);
    assert_eq!(
        answer(store.save(k.clone(), source, data, None)),
        SaveOutcome::Saved
    );
    let payload = dir
        .path()
        .join("stem_cache")
        .join(format!("{}.stem", k.id()));
    let original = fs::read(&payload).unwrap();
    let mut corruptions = vec![
        original[..original.len() - 1].to_vec(),
        original[..10].to_vec(),
    ];
    for (offset, bytes) in [
        (0, vec![0]),
        (8, 99u32.to_le_bytes().to_vec()),
        (12, f64::NAN.to_le_bytes().to_vec()),
        (20, u64::MAX.to_le_bytes().to_vec()),
        (20, (MAX_FRAMES as u64).to_le_bytes().to_vec()),
        (28, u32::MAX.to_le_bytes().to_vec()),
        (32, 0u16.to_le_bytes().to_vec()),
        (32, u16::MAX.to_le_bytes().to_vec()),
    ] {
        let mut bad = original.clone();
        bad[offset..offset + bytes.len()].copy_from_slice(&bytes);
        corruptions.push(bad);
    }
    let mut extra = original.clone();
    extra.push(0);
    corruptions.push(extra);
    for bad in corruptions {
        fs::write(&payload, bad).unwrap();
        assert!(answer(store.lookup(k.clone())).is_none());
    }
    fs::write(payload, original).unwrap();
    assert!(answer(store.lookup(k)).is_some());
}

#[test]
fn stem_1406_store_source_change_and_stale_versions() {
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), "source");
    let mut store = StemStore::new(dir.path().to_owned(), || {});
    let data = test_support::data(StemMode::Vocals, 1234, 0.0);
    let original = key(&mut store, &source, 0, StemMode::Vocals, "v1");
    fs::write(&source, b"size changed while separating").unwrap();
    assert_eq!(
        answer(store.save(original.clone(), source.clone(), data.clone(), None)),
        SaveOutcome::SourceChanged
    );
    assert!(answer(store.lookup(original)).is_none());
    let a = key(&mut store, &source, 0, StemMode::Vocals, "v1");
    assert_eq!(
        answer(store.save(a.clone(), source.clone(), data.clone(), None)),
        SaveOutcome::Saved
    );
    let info = fs::metadata(&source).unwrap();
    File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(info.modified().unwrap() - Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        answer(store.save(a.clone(), source.clone(), data.clone(), None)),
        SaveOutcome::SourceChanged
    );
    let b = key(&mut store, &source, 0, StemMode::Vocals, "v1");
    assert_eq!(
        answer(store.save(b.clone(), source.clone(), data.clone(), None)),
        SaveOutcome::Saved
    );
    let root = dir.path().join("stem_cache");
    assert!(!root.join(format!("{}.stem", a.id())).exists());
    let c = key(&mut store, &source, 0, StemMode::Vocals, "v2");
    assert_eq!(
        answer(store.save(c.clone(), source.clone(), data.clone(), None)),
        SaveOutcome::Saved
    );
    assert!(!root.join(format!("{}.stem", b.id())).exists());
    let other_track = key(&mut store, &source, 1, StemMode::Vocals, "v2");
    assert_eq!(
        answer(store.save(other_track.clone(), source.clone(), data, None)),
        SaveOutcome::Saved
    );
    let four = key(&mut store, &source, 0, StemMode::Four, "v2");
    assert_eq!(
        answer(store.save(
            four.clone(),
            source,
            test_support::data(StemMode::Four, 1234, 0.0),
            None
        )),
        SaveOutcome::Saved
    );
    for k in [c, other_track, four] {
        assert!(answer(store.lookup(k)).is_some());
    }
    assert_eq!(answer(store.list()).unwrap().len(), 3);
}

#[test]
fn stem_1406_store_lru_limit_and_only_ledger_owned_deletions() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = StemStore::new(dir.path().to_owned(), || {});
    let data = test_support::data(StemMode::Vocals, 2048, 0.0);
    let size = encoded_size(&data).unwrap();
    let a = source(dir.path(), "a");
    let b = source(dir.path(), "b");
    let c = source(dir.path(), "c");
    let d = source(dir.path(), "d");
    let ka = key(&mut store, &a, 0, StemMode::Vocals, "v1");
    let kb = key(&mut store, &b, 0, StemMode::Vocals, "v1");
    let kc = key(&mut store, &c, 0, StemMode::Vocals, "v1");
    let kd = key(&mut store, &d, 0, StemMode::Vocals, "v1");
    for (key, path) in [(&ka, &a), (&kb, &b)] {
        assert_eq!(
            answer(store.save(key.clone(), path.clone(), data.clone(), None)),
            SaveOutcome::Saved
        );
    }
    let held = answer(store.lookup(ka.clone())).unwrap(); // A is now newer than B.
    assert_eq!(
        answer(store.save(kc.clone(), c.clone(), data.clone(), Some(size * 2))),
        SaveOutcome::Saved
    );
    assert!(answer(store.lookup(kb.clone())).is_none());
    assert!(
        !dir.path()
            .join("stem_cache")
            .join(format!("{}.stem", kb.id()))
            .exists()
    );
    assert!(answer(store.lookup(kc.clone())).is_some());
    assert!(answer(store.lookup(ka.clone())).is_some());
    assert_eq!(
        answer(store.save(kd.clone(), d, data.clone(), Some(size - 1))),
        SaveOutcome::TooLarge
    );
    assert!(answer(store.lookup(kd)).is_none());
    let root = dir.path().join("stem_cache");
    let unrelated = "f".repeat(64);
    fs::write(root.join(format!("{unrelated}.stem")), b"unrelated").unwrap();
    fs::create_dir(root.join("unrelated_dir")).unwrap();
    assert_eq!(
        answer(store.delete(vec![unrelated.clone(), "../source".into()])),
        Some(0)
    );
    fs::remove_file(a).unwrap();
    assert!(
        answer(store.list())
            .unwrap()
            .iter()
            .any(|row| row.id == ka.id() && row.source.ends_with("a"))
    );
    assert_eq!(answer(store.delete(vec![ka.id()])), Some(1));
    same(&data, &held); // Deleting a playing entry does not invalidate its Arc.
    assert_eq!(answer(store.delete(vec![kc.id()])), Some(1));
    assert_eq!(answer(store.total()), Some(StemCacheTotal::default()));
    let e = source(dir.path(), "e");
    let ke = key(&mut store, &e, 0, StemMode::Vocals, "v1");
    assert_eq!(answer(store.save(ke, e, data, None)), SaveOutcome::Saved);
    assert_eq!(answer(store.delete_all()), Some(1));
    assert!(root.join(format!("{unrelated}.stem")).exists());
    assert!(root.join("unrelated_dir").is_dir());
}

#[test]
fn stem_1406_store_drop_drains_accepted_save() {
    let dir = tempfile::tempdir().unwrap();
    let source = source(dir.path(), "source");
    let mut store = StemStore::new(dir.path().to_owned(), || {});
    let k = key(&mut store, &source, 0, StemMode::Vocals, "v1");
    let reply = store.save(
        k.clone(),
        source,
        test_support::data(StemMode::Vocals, 1234, 0.0),
        None,
    );
    drop(store);
    assert_eq!(answer(reply), SaveOutcome::Saved);
    let mut reopened = StemStore::new(dir.path().to_owned(), || {});
    assert!(answer(reopened.lookup(k)).is_some());
}

#[test]
fn stem_1406_store_unavailable_ledger_still_replies_and_checks_source() {
    let dir = tempfile::tempdir().unwrap();
    // Make the DB path a directory inside disposable test data.
    fs::create_dir(dir.path().join("stem_cache.db")).unwrap();
    let source = source(dir.path(), "source");
    let mut store = StemStore::new(dir.path().to_owned(), || {});
    let k = key(&mut store, &source, 0, StemMode::Vocals, "v1");
    let data = test_support::data(StemMode::Vocals, 1001, 0.0);
    assert!(answer(store.lookup(k.clone())).is_none());
    assert_eq!(
        answer(store.save(k.clone(), source.clone(), data.clone(), None)),
        SaveOutcome::Unavailable
    );
    fs::write(&source, b"changed in the meantime").unwrap();
    assert_eq!(
        answer(store.save(k, source, data, None)),
        SaveOutcome::SourceChanged
    );
    assert!(answer(store.total()).is_none());
}
