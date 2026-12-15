use super::*;
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

fn key(path: &str, face_index: u32, samples: &[char]) -> ColrCenterKey {
    ColrCenterKey {
        path: PathBuf::from(path),
        face_index,
        samples: samples.to_vec(),
    }
}

#[test]
fn colr_cache_keys_include_path_face_and_ordered_samples() {
    let cache = ColrCenterCache::default();
    let calls = AtomicUsize::new(0);
    let keys = [
        key("emoji.ttf", 0, &['🧠', '💗']),
        key("other.ttf", 0, &['🧠', '💗']),
        key("emoji.ttf", 1, &['🧠', '💗']),
        key("emoji.ttf", 0, &['🐾', '💗']),
        key("emoji.ttf", 0, &['💗', '🧠']),
    ];
    for (index, key) in keys.iter().enumerate() {
        let expected = (index + 1) as f32;
        let first = cache
            .get_or_measure(key.clone(), || {
                calls.fetch_add(1, Ordering::SeqCst);
                Some(HashMap::from([('💗', expected)]))
            })
            .unwrap();
        let second = cache
            .get_or_measure(key.clone(), || {
                panic!("a retained source key must not measure again")
            })
            .unwrap();
        assert_eq!(first[&'💗'], expected);
        assert!(Arc::ptr_eq(&first, &second));
    }
    assert_eq!(calls.load(Ordering::SeqCst), keys.len());
}

#[test]
fn colr_cache_retains_measurement_failure() {
    let cache = ColrCenterCache::default();
    let key = key("emoji.ttf", 0, &['💗']);
    let calls = AtomicUsize::new(0);
    assert!(
        cache
            .get_or_measure(key.clone(), || {
                calls.fetch_add(1, Ordering::SeqCst);
                None
            })
            .is_none()
    );
    assert!(
        cache
            .get_or_measure(key, || { panic!("a failed measurement must stay cached") })
            .is_none()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn concurrent_colr_requests_share_one_measurement() {
    const THREADS: usize = 8;
    let cache = Arc::new(ColrCenterCache::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let start = Arc::new(Barrier::new(THREADS));
    let workers = (0..THREADS)
        .map(|_| {
            let cache = Arc::clone(&cache);
            let calls = Arc::clone(&calls);
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                cache
                    .get_or_measure(key("emoji.ttf", 0, &['💗']), || {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some(HashMap::from([('💗', 0.25)]))
                    })
                    .unwrap()
            })
        })
        .collect::<Vec<_>>();
    let values = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(values.iter().all(|value| Arc::ptr_eq(value, &values[0])));
}
