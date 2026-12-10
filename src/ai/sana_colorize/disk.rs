//! Rebuildable lossless RGB cache. Every method doing I/O is worker-only.
//! All wrappers, including path-based maintenance, share one process I/O gate
//! for reads, writes and eviction. No viewer/context state is mutated here.
use super::AiColorizeResult;
use super::key::AiColorizeKey;
use image::ImageEncoder;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

pub const DISK_LIMIT_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SIDE: u32 = 1536;
// The application has one Sana disk cache. A common gate also covers maintenance
// wrappers without a path-alias registry or a new App/maintenance owner protocol.
static CACHE_IO: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub struct AiColorizeDiskCache {
    data_dir: PathBuf,
    io: &'static Mutex<()>,
}

impl AiColorizeDiskCache {
    /// No I/O; construction itself is safe on the UI thread.
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            io: &CACHE_IO,
        }
    }

    /// Worker-only. Missing/corrupt entries are cache misses, with corrupt data
    /// logged once per lookup; the next successful inference overwrites them.
    pub fn lookup(&self, key: AiColorizeKey) -> Option<AiColorizeResult> {
        let _guard = self.io.lock().unwrap_or_else(|e| e.into_inner());
        let operation = || -> io::Result<AiColorizeResult> {
            let root = self.checked_root(false)?;
            let path = cache_path(&root, key);
            check_directory(path.parent().expect("cache prefix"), false)?;
            let metadata = fs::symlink_metadata(&path)?;
            check_regular_file(&metadata)?;
            if metadata.len() > MAX_FILE_BYTES {
                return Err(invalid("oversized WebP"));
            }
            let mut bytes = Vec::with_capacity(metadata.len() as usize);
            fs::File::open(&path)?
                .take(MAX_FILE_BYTES + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_FILE_BYTES {
                return Err(invalid("oversized WebP"));
            }
            let mut reader = image::ImageReader::with_format(
                std::io::Cursor::new(bytes),
                image::ImageFormat::WebP,
            );
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_SIDE);
            limits.max_image_height = Some(MAX_SIDE);
            limits.max_alloc = Some(32 * 1024 * 1024);
            reader.limits(limits);
            let decoded = reader.decode().map_err(|e| invalid(e.to_string()))?;
            let w = decoded.width() as usize;
            let h = decoded.height() as usize;
            if !valid_dimensions(w, h) || decoded.color().has_alpha() {
                return Err(invalid("invalid cache RGB dimensions/alpha"));
            }
            Ok(AiColorizeResult {
                w,
                h,
                rgb: decoded.into_rgb8().into_raw(),
            })
        };
        match operation() {
            Ok(result) => Some(result),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    log_failure("read", key, &error);
                }
                None
            }
        }
    }

    /// Worker-only. Cache failures never fail the inference request.
    pub fn store(&self, key: AiColorizeKey, result: &AiColorizeResult) {
        let _guard = self.io.lock().unwrap_or_else(|e| e.into_inner());
        let operation = || -> io::Result<()> {
            if !valid_dimensions(result.w, result.h)
                || result
                    .w
                    .checked_mul(result.h)
                    .and_then(|n| n.checked_mul(3))
                    != Some(result.rgb.len())
            {
                return Err(invalid("invalid result RGB dimensions"));
            }
            let root = self.checked_root(true)?;
            let path = cache_path(&root, key);
            check_directory(path.parent().expect("cache prefix"), true)?;
            match fs::symlink_metadata(&path) {
                Ok(metadata) => check_regular_file(&metadata)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            let mut encoded = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut encoded)
                .write_image(
                    &result.rgb,
                    result.w as u32,
                    result.h as u32,
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| invalid(e.to_string()))?;
            fs::write(path, encoded)?;
            evict_to_limit(&root, DISK_LIMIT_BYTES)
        };
        if let Err(error) = operation() {
            log_failure("write", key, &error);
        }
    }

    fn checked_root(&self, create: bool) -> io::Result<PathBuf> {
        // Do not traverse a junction/symlink at any cache-owned path component.
        check_directory(&self.data_dir, create)?;
        let cache = self.data_dir.join("cache");
        check_directory(&cache, create)?;
        let root = cache.join("ai-colorize");
        check_directory(&root, create)?;
        Ok(root)
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn valid_dimensions(w: usize, h: usize) -> bool {
    w > 0 && h > 0 && w <= MAX_SIDE as usize && h <= MAX_SIDE as usize && w % 32 == 0 && h % 32 == 0
}

fn cache_path(root: &Path, key: AiColorizeKey) -> PathBuf {
    let hex = key.hex();
    root.join(&hex[..2]).join(format!("{hex}.webp"))
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn check_directory(path: &Path, create: bool) -> io::Result<()> {
    if create {
        match fs::create_dir(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        return Err(invalid("cache directory is not a regular directory"));
    }
    Ok(())
}

fn check_regular_file(metadata: &fs::Metadata) -> io::Result<()> {
    if metadata.is_file() && !is_reparse(metadata) {
        Ok(())
    } else {
        Err(invalid("cache entry is not a regular file"))
    }
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn evict_to_limit(root: &Path, limit: u64) -> io::Result<()> {
    evict_to_limit_observed(root, limit, |_, _| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvictionStage {
    ScanEntry,
    Recheck,
    Remove,
}

/// The no-op production visitor optimizes away; tests remove a file at an exact
/// filesystem boundary instead of racing a second thread or sleeping.
fn evict_to_limit_observed(
    root: &Path,
    limit: u64,
    mut visit: impl FnMut(EvictionStage, &Path),
) -> io::Result<()> {
    let mut files: Vec<(SystemTime, PathBuf, u64)> = Vec::new();
    let mut total = 0_u64;
    // Exactly two levels, both names validated. Never recurse into reparse
    // points or remove directories, unrelated files, or user-created content.
    for prefix in fs::read_dir(root)? {
        let prefix = match prefix {
            Ok(prefix) => prefix,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let prefix_name = prefix.file_name();
        let Some(prefix_name) = prefix_name.to_str().filter(|name| is_hex(name, 2)) else {
            continue;
        };
        let prefix_path = prefix.path();
        let metadata = match fs::symlink_metadata(&prefix_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !metadata.is_dir() || is_reparse(&metadata) {
            continue;
        }
        let entries = match fs::read_dir(&prefix_path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let name = entry.file_name();
            let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".webp")) else {
                continue;
            };
            if !is_hex(stem, 64) || !stem.starts_with(prefix_name) {
                continue;
            }
            let path = entry.path();
            visit(EvictionStage::ScanEntry, &path);
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if check_regular_file(&metadata).is_err() {
                continue;
            }
            total = total.saturating_add(metadata.len());
            files.push((metadata.modified()?, path, metadata.len()));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, path, size) in files {
        if total <= limit {
            break;
        }
        // Recheck before deletion as external cleanup may have run meanwhile.
        visit(EvictionStage::Recheck, &path);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                total = total.saturating_sub(size);
                continue;
            }
            Err(error) => return Err(error),
        };
        check_regular_file(&metadata)?;
        match check_directory(path.parent().expect("cache prefix"), false) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                total = total.saturating_sub(size);
                continue;
            }
            Err(error) => return Err(error),
        }
        visit(EvictionStage::Remove, &path);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        total = total.saturating_sub(size);
    }
    Ok(())
}

/// Worker-only hook for the existing "delete all caches" operation. Only
/// content-addressed WebP entries are deleted; no directory is removed.
pub(crate) fn clear_at_cache_dir(cache_dir: &Path) -> Result<(), String> {
    clear_at_cache_dir_observed(cache_dir, |_, _| {})
}

fn clear_at_cache_dir_observed(
    cache_dir: &Path,
    visit: impl FnMut(EvictionStage, &Path),
) -> Result<(), String> {
    let _guard = CACHE_IO.lock().unwrap_or_else(|e| e.into_inner());
    let root = cache_dir.join("ai-colorize");
    let clear = || -> io::Result<()> {
        // Only absence before the scan means an already empty cache. Never
        // turn a NotFound returned midway through traversal into global success.
        for directory in [cache_dir, root.as_path()] {
            match check_directory(directory, false) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error),
            }
        }
        evict_to_limit_observed(&root, 0, visit)
    };
    match clear() {
        Ok(()) => Ok(()),
        Err(error) => Err(format!("AI colorize cache deletion failed: {error}")),
    }
}

fn log_failure(operation: &str, key: AiColorizeKey, error: &io::Error) {
    // Error text can contain a supplied path; keep the diagnostic to one line.
    let detail = error.to_string().replace(['\r', '\n'], " ");
    crate::logger::log(format!(
        "[AI colorize] disk {operation} key={}: {detail}",
        key.hex()
    ));
}

#[cfg(test)]
mod sana_colorize_disk_tests {
    use super::*;

    fn result() -> AiColorizeResult {
        AiColorizeResult {
            w: 32,
            h: 32,
            rgb: (0..3072).map(|n| (n % 256) as u8).collect(),
        }
    }

    #[test]
    fn lossless_rgb_roundtrip_corruption_miss_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let cache = AiColorizeDiskCache::new(dir.path());
        let key = AiColorizeKey([1; 32]);
        let result = result();
        assert!(cache.lookup(key).is_none());
        cache.store(key, &result);
        let decoded = cache.lookup(key).unwrap();
        assert_eq!((decoded.w, decoded.h), (result.w, result.h));
        assert_eq!(decoded.rgb, result.rgb);
        let path = cache_path(&dir.path().join("cache/ai-colorize"), key);
        assert_eq!(path.parent().unwrap().file_name().unwrap(), "01");
        fs::write(&path, b"corrupt").unwrap();
        assert!(cache.lookup(key).is_none());
        cache.store(key, &result);
        assert_eq!(cache.lookup(key).unwrap().rgb, result.rgb);
    }

    #[test]
    fn eviction_is_oldest_mtime_first_and_ignores_unowned_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = AiColorizeDiskCache::new(dir.path());
        let root = cache.checked_root(true).unwrap();
        let a = AiColorizeKey([1; 32]);
        let b = AiColorizeKey([2; 32]);
        cache.store(a, &result());
        cache.store(b, &result());
        let pa = cache_path(&root, a);
        let pb = cache_path(&root, b);
        fs::File::options()
            .write(true)
            .open(&pa)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100)),
            )
            .unwrap();
        fs::File::options()
            .write(true)
            .open(&pb)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(200)),
            )
            .unwrap();
        let unrelated = root.join("notes.txt");
        fs::write(&unrelated, b"keep").unwrap();
        evict_to_limit(&root, fs::metadata(&pb).unwrap().len()).unwrap();
        assert!(!pa.exists());
        assert!(pb.exists());
        assert!(unrelated.exists());
        assert_eq!(DISK_LIMIT_BYTES, 1 << 30);
    }

    #[test]
    fn same_cache_serializes_concurrent_stores_and_lookups() {
        let dir = tempfile::tempdir().unwrap();
        let cache = std::sync::Arc::new(AiColorizeDiskCache::new(dir.path()));
        let key = AiColorizeKey([4; 32]);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                let cache = cache.clone();
                scope.spawn(move || {
                    cache.store(key, &result());
                    assert_eq!(cache.lookup(key).unwrap().rgb, result().rgb);
                });
            }
        });
    }

    #[test]
    fn delete_all_hook_removes_only_owned_webp_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = AiColorizeDiskCache::new(dir.path());
        let key = AiColorizeKey([5; 32]);
        cache.store(key, &result());
        let cache_dir = dir.path().join("cache");
        let note = cache_dir.join("ai-colorize/notes.txt");
        fs::write(&note, b"keep").unwrap();
        clear_at_cache_dir(&cache_dir).unwrap();
        assert!(cache.lookup(key).is_none());
        assert_eq!(fs::read(&note).unwrap(), b"keep");
        clear_at_cache_dir(&cache_dir).unwrap();
    }

    fn three_entries(cache: &AiColorizeDiskCache) -> (PathBuf, [PathBuf; 3], u64) {
        let root = cache.checked_root(true).unwrap();
        let paths = [1, 2, 3].map(|value| {
            let key = AiColorizeKey([value; 32]);
            cache.store(key, &result());
            let path = cache_path(&root, key);
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(
                    SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(u64::from(value) * 100),
                ))
                .unwrap();
            path
        });
        let keep_bytes = fs::metadata(&paths[2]).unwrap().len();
        (root, paths, keep_bytes)
    }

    #[test]
    fn clear_shares_store_io_gate_and_continues_after_a_file_disappears() {
        for stage in [
            EvictionStage::ScanEntry,
            EvictionStage::Recheck,
            EvictionStage::Remove,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let cache = AiColorizeDiskCache::new(dir.path());
            let (_, paths, _) = three_entries(&cache);
            let mut removed = false;
            clear_at_cache_dir_observed(&dir.path().join("cache"), |point, path| {
                // Deterministically prove that the actual maintenance traversal
                // holds the very same mutex acquired by store/lookup.
                assert!(matches!(
                    cache.io.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                if point == stage && path == paths[0].as_path() {
                    fs::remove_file(path).unwrap();
                    removed = true;
                }
            })
            .unwrap();
            assert!(removed, "missing-file seam was not reached: {stage:?}");
            assert!(
                paths.iter().all(|path| !path.exists()),
                "remaining cache entry after {stage:?}"
            );
        }
    }

    #[test]
    fn eviction_continues_and_accounts_for_a_disappeared_file() {
        for stage in [
            EvictionStage::ScanEntry,
            EvictionStage::Recheck,
            EvictionStage::Remove,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let cache = AiColorizeDiskCache::new(dir.path());
            let (root, paths, keep_bytes) = three_entries(&cache);
            let mut removed = false;
            evict_to_limit_observed(&root, keep_bytes, |point, path| {
                if point == stage && path == paths[0].as_path() {
                    fs::remove_file(path).unwrap();
                    removed = true;
                }
            })
            .unwrap();
            assert!(removed, "missing-file seam was not reached: {stage:?}");
            assert!(!paths[0].exists());
            assert!(
                !paths[1].exists(),
                "eviction stopped after a missing file: {stage:?}"
            );
            assert!(
                paths[2].exists(),
                "missing bytes were not subtracted: {stage:?}"
            );
        }
    }

    #[test]
    fn clear_only_treats_initially_missing_root_as_empty_and_reports_other_errors() {
        let dir = tempfile::tempdir().unwrap();
        let cache_dir = dir.path().join("cache");
        clear_at_cache_dir(&cache_dir).unwrap();
        fs::create_dir(&cache_dir).unwrap();
        clear_at_cache_dir(&cache_dir).unwrap();
        let cache = AiColorizeDiskCache::new(dir.path());
        let (_, paths, _) = three_entries(&cache);
        let error = clear_at_cache_dir_observed(&cache_dir, |point, path| {
            if point == EvictionStage::Recheck && path == paths[0].as_path() {
                fs::remove_file(path).unwrap();
                fs::create_dir(path).unwrap();
            }
        })
        .unwrap_err();
        assert!(error.contains("not a regular file"));
        assert!(paths[1].exists());
        assert!(paths[2].exists());
    }

    #[test]
    fn reject_wrong_model_dimensions_and_oversized_cache_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = AiColorizeDiskCache::new(dir.path());
        let key = AiColorizeKey([9; 32]);
        cache.store(key, &result());
        let path = cache_path(&dir.path().join("cache/ai-colorize"), key);
        let mut wrong = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut wrong)
            .write_image(
                &vec![1; 33 * 32 * 3],
                33,
                32,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        fs::write(&path, wrong).unwrap();
        assert!(cache.lookup(key).is_none());
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        assert!(cache.lookup(key).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn cache_rejects_symlink_prefix_and_never_evicts_its_target() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let cache = AiColorizeDiskCache::new(dir.path());
        let root = cache.checked_root(true).unwrap();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let key = AiColorizeKey([7; 32]);
        let external = outside.join(format!("{}.webp", key.hex()));
        fs::write(&external, b"keep").unwrap();
        symlink(&outside, root.join("07")).unwrap();
        assert!(cache.lookup(key).is_none());
        cache.store(key, &result());
        evict_to_limit(&root, 0).unwrap();
        assert_eq!(fs::read(external).unwrap(), b"keep");
    }
}
