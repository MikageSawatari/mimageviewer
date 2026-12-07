use super::*;
use crate::{
    catalog::{CatalogAccess, EmbeddedArtKind},
    settings::CachePolicy,
};
use std::cell::Cell;

struct Fixture {
    _temp: tempfile::TempDir,
    path: PathBuf,
    options: EpubCoverThumbnailOptions,
}
impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("book.epub");
        std::fs::write(&path, b"source").unwrap();
        let options = EpubCoverThumbnailOptions {
            thumb_px: 64,
            thumb_quality: 90.0,
            cache_dir: temp.path().join("cache"),
            cache_decision: CacheDecision {
                policy: CachePolicy::Always,
                threshold_ms: 0,
                size_threshold: u64::MAX,
                webp_always: false,
                pdf_always: false,
                zip_always: false,
                cache_book_cover_only: false,
            },
            io_sem: Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(1)),
        };
        Self {
            _temp: temp,
            path,
            options,
        }
    }
    fn admission(&self) -> CatalogAdmission {
        CatalogAccess::for_cache_dir(&self.options.cache_dir).admit()
    }
    fn run(
        &self,
        policy: LoadSourcePolicy,
        extract: &impl Fn() -> Result<Option<Vec<u8>>, EpubCoverThumbnailError>,
    ) -> Result<Option<EpubCoverThumbnailPixels>, EpubCoverThumbnailError> {
        generate_using(
            &self.path,
            &self.options,
            policy,
            self.admission(),
            32,
            &|| false,
            &|| stamp(&self.path),
            extract,
        )
    }
    fn cached(&self) -> AudioArtCached {
        let scope = AudioArtCatalogScope::new(self.path.parent().unwrap());
        crate::catalog::lookup_audio_art(
            &self.options.cache_dir,
            &scope,
            &scope.key_for_kind(&self.path, EmbeddedArtKind::EpubCoverV1),
            stamp(&self.path).unwrap(),
            self.admission(),
        )
        .unwrap()
    }
}
fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(120, 180)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}
#[test]
fn epub_cover_miss_extracts_and_saves_final_pixels() {
    let f = Fixture::new();
    let pixels = f
        .run(LoadSourcePolicy::CacheOrSource, &|| Ok(Some(png())))
        .unwrap()
        .unwrap();
    assert_eq!(pixels.source_dims, (120, 180));
    assert_eq!(pixels.origin, ThumbLoadOrigin::FinalCache);
    assert!(matches!(f.cached(), AudioArtCached::Pixels(_)));
}
#[test]
fn epub_cover_cache_hit_never_extracts_even_after_idle() {
    let f = Fixture::new();
    f.run(LoadSourcePolicy::CacheOrSource, &|| Ok(Some(png())))
        .unwrap();
    for _ in 0..2 {
        let pixels = f
            .run(LoadSourcePolicy::CacheOrSource, &|| {
                panic!("cache hit must not spawn")
            })
            .unwrap()
            .unwrap();
        assert_eq!(pixels.origin, ThumbLoadOrigin::FinalCache);
    }
}
#[test]
fn epub_cover_absence_hit_never_extracts() {
    let f = Fixture::new();
    assert!(
        f.run(LoadSourcePolicy::CacheOrSource, &|| Ok(None))
            .unwrap()
            .is_none()
    );
    assert!(matches!(f.cached(), AudioArtCached::NoArt));
    assert!(
        f.run(LoadSourcePolicy::CacheOrSource, &|| panic!(
            "absence hit must not spawn"
        ))
        .unwrap()
        .is_none()
    );
}
#[test]
fn epub_cover_cache_only_miss_never_extracts_or_creates_database() {
    let f = Fixture::new();
    assert!(
        f.run(LoadSourcePolicy::CacheOnly, &|| panic!(
            "CacheOnly must not spawn"
        ))
        .is_err()
    );
    assert!(!crate::catalog::db_path_for(&f.options.cache_dir, f.path.parent().unwrap()).exists());
}
#[test]
fn epub_cover_disabled_cache_does_not_save_pixels_or_absence() {
    let mut f = Fixture::new();
    f.options.cache_decision.policy = CachePolicy::Off;
    for picture in [Some(png()), None] {
        f.run(LoadSourcePolicy::CacheOrSource, &|| Ok(picture.clone()))
            .unwrap();
        assert!(matches!(f.cached(), AudioArtCached::Miss));
    }
}
#[test]
fn epub_cover_transient_failure_is_not_saved() {
    let f = Fixture::new();
    assert!(
        f.run(LoadSourcePolicy::CacheOrSource, &|| Err(Failed(
            "spawn failed".into()
        )))
        .is_err()
    );
    assert!(matches!(f.cached(), AudioArtCached::Miss));
    f.run(LoadSourcePolicy::CacheOrSource, &|| Ok(Some(png())))
        .unwrap();
    assert!(matches!(f.cached(), AudioArtCached::Pixels(_)));
}
#[test]
fn epub_cover_cancelled_extraction_is_not_saved() {
    let f = Fixture::new();
    assert!(matches!(
        f.run(LoadSourcePolicy::CacheOrSource, &|| Err(Canceled)),
        Err(Canceled)
    ));
    assert!(matches!(f.cached(), AudioArtCached::Miss));
}
#[test]
fn epub_cover_invalid_and_unsupported_pictures_save_absence() {
    for bytes in [b"not an image".to_vec(), b"GIF89a".to_vec()] {
        let f = Fixture::new();
        assert!(
            f.run(LoadSourcePolicy::CacheOrSource, &|| Ok(Some(bytes.clone())))
                .unwrap()
                .is_none()
        );
        assert!(matches!(f.cached(), AudioArtCached::NoArt));
    }
}
#[test]
fn epub_cover_source_change_during_generation_never_saves_or_displays() {
    let f = Fixture::new();
    for picture in [None, Some(png())] {
        let changed = Cell::new(false);
        let original = stamp(&f.path).unwrap();
        let result = generate_using(
            &f.path,
            &f.options,
            LoadSourcePolicy::CacheOrSource,
            f.admission(),
            32,
            &|| false,
            &|| {
                Ok(AudioArtSourceStamp {
                    mtime_secs: original.mtime_secs + i64::from(changed.get()),
                    ..original
                })
            },
            &|| {
                changed.set(true);
                Ok(picture.clone())
            },
        );
        assert!(matches!(result, Err(Failed(_))));
        assert!(matches!(f.cached(), AudioArtCached::Miss));
    }
}
#[test]
fn epub_cover_filetime_change_within_same_second_and_size_reextracts() {
    let f = Fixture::new();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&f.path)
        .unwrap();
    let base = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    file.set_times(std::fs::FileTimes::new().set_modified(base + Duration::from_millis(100)))
        .unwrap();
    let before = stamp(&f.path).unwrap();
    f.run(LoadSourcePolicy::CacheOrSource, &|| Ok(None))
        .unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(base + Duration::from_millis(200)))
        .unwrap();
    let after = stamp(&f.path).unwrap();
    assert_eq!(before.file_size, after.file_size);
    assert_ne!(before.mtime_secs, after.mtime_secs);
    assert_eq!(
        before.mtime_secs / 10_000_000,
        after.mtime_secs / 10_000_000
    );
    assert!(matches!(f.cached(), AudioArtCached::Miss));
    let calls = Cell::new(0);
    f.run(LoadSourcePolicy::CacheOrSource, &|| {
        calls.set(calls.get() + 1);
        Ok(Some(png()))
    })
    .unwrap();
    assert_eq!(calls.get(), 1);
}
#[test]
fn epub_cover_cache_hit_is_outside_io_permit() {
    let f = Fixture::new();
    f.run(LoadSourcePolicy::CacheOrSource, &|| Ok(Some(png())))
        .unwrap();
    let _held = f
        .options
        .io_sem
        .try_acquire(crate::io_semaphore::IoPriority::Normal)
        .unwrap();
    assert!(
        f.run(LoadSourcePolicy::CacheOnly, &|| panic!("cache hit"))
            .unwrap()
            .is_some()
    );
}
#[test]
fn epub_cover_out_of_range_after_permit_does_not_spawn() {
    let f = Fixture::new();
    let checks = Cell::new(0);
    let result = generate_using(
        &f.path,
        &f.options,
        LoadSourcePolicy::SourceOnly,
        f.admission(),
        32,
        &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 3
        },
        &|| stamp(&f.path),
        &|| panic!("out-of-range must not spawn"),
    );
    assert!(matches!(result, Err(Canceled)));
    assert_eq!(f.options.io_sem.stats().0, 1);
}
#[test]
fn epub_cover_cancel_while_waiting_for_io_permit_does_not_spawn() {
    let f = Fixture::new();
    let _held = f
        .options
        .io_sem
        .try_acquire(crate::io_semaphore::IoPriority::Normal)
        .unwrap();
    let checks = Cell::new(0);
    let result = generate_using(
        &f.path,
        &f.options,
        LoadSourcePolicy::SourceOnly,
        f.admission(),
        32,
        &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 2
        },
        &|| stamp(&f.path),
        &|| panic!("cancelled permit wait must not spawn"),
    );
    assert!(matches!(result, Err(Canceled)));
}
