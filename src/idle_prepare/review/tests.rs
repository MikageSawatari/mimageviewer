use super::*;
use crate::catalog::{CatalogDb, db_path_for};
use crate::cover_auto_material::AutoMaterial;
use crate::cover_identity::CoverIdentity;
use crate::file_list_db::{FileListDb, ListFile, put_file};
use crate::fts_index::IndexKind;
use crate::idle_prepare::thumbnails::Stamps;
use crate::idle_prepare::{db::SkipReason, decision::Power, inventory::Scope};
use crate::path_key::ExistingPathCasingCache;
use crate::settings::{FavoriteEntry, IdlePrepareRange, Settings};
use crate::thumb_loader::CacheThumbnailError;
use std::collections::{BTreeSet, HashMap};

type ThumbCandidate = Candidate<crate::catalog::CatalogAdmission>;

const NOW: i64 = 1_800_000_000;
const KIND: Kind = Kind::Thumbnail;

struct FakeConditions(i64);
impl Conditions for FakeConditions {
    fn last_input_elapsed(&self) -> Option<Duration> {
        None
    }
    fn power(&self) -> Power {
        Power::Ac
    }
    fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
        Ok(u64::MAX)
    }
    fn wall_ms(&self) -> i64 {
        self.0 * 1000
    }
}

fn favorite(path: &Path, id: u128, range: IdlePrepareRange) -> FavoriteEntry {
    let mut f = FavoriteEntry::new("fictional favorite".into(), path.to_owned());
    f.id = Uuid::from_u128(id);
    f.auto_index_thumbs = true;
    f.idle_prepare_range = range;
    f
}

fn make_work(
    data: &Path,
    favorites: Vec<FavoriteEntry>,
    inventory: InventoryChanges,
    request: RequestRecheck,
) -> PrepareWork {
    make_work_with_io(
        data,
        favorites,
        inventory,
        request,
        Arc::new(GlobalIoSemaphore::new(1)),
    )
}

fn make_work_with_io(
    data: &Path,
    favorites: Vec<FavoriteEntry>,
    inventory: InventoryChanges,
    request: RequestRecheck,
    io: Arc<GlobalIoSemaphore>,
) -> PrepareWork {
    let settings = Settings {
        favorites,
        ..Settings::default()
    };
    let snapshot = SettingsSnapshot::from_settings(&settings, &data.join("books"));
    let changes = inventory.clone();
    PrepareWork::new(
        data.to_owned(),
        data.join("cache"),
        SharedSettings::new(snapshot),
        inventory,
        request,
        Arc::new(move |path| {
            let (_, full_pending) =
                changes.list_state_and_full(Some(&root_key(path)), std::iter::empty());
            (ListState::Ready, full_pending)
        }),
        Box::new(FakeConditions(NOW)),
        io,
        Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
        crate::ai::runtime::AiRuntimeInitOwner::new(),
    )
}

struct Fixture {
    root: PathBuf,
    list: FileListDb,
    db: IdlePrepareDb,
    work: PrepareWork,
    requests: Arc<Mutex<Vec<PathBuf>>>,
    dir: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("fictional-source");
        let list = FileListDb::open_at(&dir.path().join("file_list.db")).unwrap();
        let db = IdlePrepareDb::open(dir.path()).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        let work = make_work(
            dir.path(),
            vec![favorite(&root, 1, IdlePrepareRange::All)],
            InventoryChanges::default(),
            Arc::new(move |path| {
                log.lock().unwrap().push(path);
                true
            }),
        );
        Self {
            dir,
            root,
            list,
            db,
            work,
            requests,
        }
    }

    fn put(&self, path: &Path, time: i64, size: i64, known: bool) {
        self.list
            .upsert_file(&list_file(path, time, size, known))
            .unwrap();
    }

    fn image(&self, name: &str, valid: bool) -> PathBuf {
        std::fs::create_dir_all(&self.root).unwrap();
        let path = self.root.join(name);
        if valid {
            image::RgbImage::from_pixel(16, 12, image::Rgb([80, 100, 170]))
                .save(&path)
                .unwrap();
        } else {
            std::fs::write(&path, b"fictional broken raster").unwrap();
        }
        let (stamp, mtime) = metadata_stamp(&path).unwrap();
        let mut row = list_file(&path, mtime, stamp.body_size, true);
        row.body_mtime_ms = Some(stamp.body_mtime_ms);
        self.list.upsert_file(&row).unwrap();
        path
    }

    fn reset(&mut self) {
        self.work.reset_plan(KindSet::all(), &mut self.db).unwrap();
    }
    fn step(&mut self) -> Search<ThumbCandidate> {
        map_search(
            self.work.find_step(KIND, &mut self.db).unwrap(),
            |candidate| match candidate {
                PrepareCandidate::Thumbnail(candidate) => candidate,
                PrepareCandidate::AutoTag(_) | PrepareCandidate::Caption(_) => {
                    panic!("thumbnail candidate expected")
                }
            },
        )
    }
    fn next(&mut self) -> Search<ThumbCandidate> {
        for _ in 0..100 {
            let result = self.step();
            if !matches!(result, Search::More) {
                return result;
            }
        }
        panic!("review did not reach a candidate or exhaustion")
    }
    fn candidate(&mut self) -> ThumbCandidate {
        match self.next() {
            Search::Found(c) => c,
            other => panic!("expected candidate: {other:?}"),
        }
    }
    fn create(&mut self, candidate: ThumbCandidate) -> Result<CreateOutcome, Failure> {
        let result = self.work.create(
            KIND,
            PrepareCandidate::Thumbnail(candidate),
            &Admission::for_test(),
            &mut self.db,
        )?;
        if let CreateOutcome::Unreadable(stamp) = &result {
            self.db.skip(KIND, stamp, SkipReason::UnreadableImage)?;
        }
        Ok(result)
    }
    fn notice(&self, path: &Path, scope: Scope) {
        let mut changes = Changes::default();
        changes.record(root_key(path), scope);
        self.work.context.inventory.publish(changes);
    }
    fn counts(&self) -> Option<Counts> {
        self.db.counts(Uuid::from_u128(1), KIND).unwrap()
    }
    fn assert_marker_empty(&self) {
        let c = rusqlite::Connection::open_with_flags(
            self.dir.path().join("idle_prepare.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM reading", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}

fn list_file(path: &Path, time: i64, size: i64, known: bool) -> ListFile {
    ListFile {
        path: root_key(path),
        real_path: known.then(|| path.to_string_lossy().into_owned()),
        kind: IndexKind::Image,
        sig_mtime: time,
        sig_size: size,
        body_mtime_ms: known.then_some(time * 1000 + 17),
        body_size: known.then_some(size),
    }
}

fn save_stamp(catalog: &CatalogDb, name: &str, time: i64, size: i64, bytes: &[u8]) {
    catalog
        .save_with_layout_dims(
            name,
            time,
            size,
            16,
            12,
            Some((16, 12)),
            None,
            bytes,
            &CoverIdentity::Unrotatable,
            AutoMaterial::NotAutomatic,
        )
        .unwrap();
}

#[test]
fn auto_tag_reset_preserves_thumbnail_counts_and_build_position() {
    let mut f = Fixture::new();
    let a = f.root.join("a");
    let b = f.root.join("b");
    f.put(&a.join("fiction-a.png"), NOW, 21, true);
    f.put(&b.join("fiction-b.png"), NOW, 22, true);
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &a).unwrap();
    save_stamp(&catalog, "fiction-a.png", NOW, 21, b"fixture");
    drop(catalog);
    let mut settings = (*f.work.context.shared_settings.latest()).clone();
    settings.auto_tag_targets = settings.targets.clone();
    f.work.context.shared_settings.replace(settings);
    f.reset();
    assert!(matches!(
        f.work.find_step(Kind::AutoTag, &mut f.db).unwrap(),
        Search::More
    ));
    assert!(matches!(
        f.work.find_step(Kind::AutoTag, &mut f.db).unwrap(),
        Search::More
    ));
    assert!(matches!(&f.work.auto_tags.stage, Stage::Counting(plan) if plan.cursor > 0));
    let candidate = f.candidate();
    assert_eq!(candidate.row.key, root_key(&b.join("fiction-b.png")));
    let count = f.counts().unwrap();
    assert_eq!((count.target, count.completed), (2, 1));
    let Stage::Building(plan) = &f.work.review.stage else {
        panic!("building expected");
    };
    let cursor = plan.cursor;
    let rows: Vec<_> = plan.page.iter().map(|row| row.row.key.clone()).collect();
    assert!(plan.page.iter().any(|row| row.check.is_some()));
    let opens = f.work.review.backend.catalog_opens;
    f.work.discard_checks();
    f.work
        .reset_plan(KindSet::one(Kind::AutoTag), &mut f.db)
        .unwrap();
    let Stage::Building(plan) = &f.work.review.stage else {
        panic!("thumbnail build position lost");
    };
    assert_eq!(plan.cursor, cursor);
    assert_eq!(
        plan.page
            .iter()
            .map(|row| row.row.key.clone())
            .collect::<Vec<_>>(),
        rows
    );
    assert!(plan.page.iter().all(|row| row.check.is_none()));
    assert_eq!(f.counts(), Some(count));
    assert_eq!(
        f.work.progress().snapshot(Kind::Thumbnail).unwrap().counts[&Uuid::from_u128(1)],
        count
    );
    assert_eq!(f.work.review.backend.catalog_opens, opens);
    assert!(
        matches!(&f.work.auto_tags.stage, Stage::Counting(plan) if plan.cursor == 0 && plan.pending.is_empty() && !plan.end)
    );
    assert_eq!(f.candidate().row.key, candidate.row.key);
}

#[test]
fn thumbnail_settings_reset_preserves_auto_tag_counts_and_build_position() {
    let mut f = Fixture::new();
    for folder in ["a", "b"] {
        f.put(&f.root.join(folder).join("fiction.png"), NOW, 21, true);
    }
    let mut settings = (*f.work.context.shared_settings.latest()).clone();
    settings.auto_tag_targets = settings.targets.clone();
    f.work.context.shared_settings.replace(settings);
    f.reset();
    let mut found = false;
    for _ in 0..20 {
        match f.work.find_step(Kind::AutoTag, &mut f.db).unwrap() {
            Search::Found(_) => {
                found = true;
                break;
            }
            Search::More => {}
            other => panic!("expected candidate: {other:?}"),
        }
    }
    assert!(found);
    let id = Uuid::from_u128(1);
    let count = f.work.progress().snapshot(Kind::AutoTag).unwrap().counts[&id];
    assert_eq!((count.target, count.completed), (2, 0));
    let Stage::Building(plan) = &f.work.auto_tags.stage else {
        panic!("building expected")
    };
    let cursor = plan.cursor;
    let rows: Vec<_> = plan.page.iter().map(|row| row.row.key.clone()).collect();
    let mut settings = (*f.work.context.shared_settings.latest()).clone();
    settings.targets[0].range = IdlePrepareRange::Days7;
    f.work.context.shared_settings.replace(settings);
    f.work.discard_checks();
    f.work
        .reset_plan(KindSet::one(Kind::Thumbnail), &mut f.db)
        .unwrap();
    assert!(
        matches!(&f.work.review.stage, Stage::Counting(plan) if plan.cursor == 0 && plan.pending.is_empty())
    );
    let Stage::Building(plan) = &f.work.auto_tags.stage else {
        panic!("AI build position lost")
    };
    assert_eq!(plan.cursor, cursor);
    assert_eq!(
        plan.page
            .iter()
            .map(|row| row.row.key.clone())
            .collect::<Vec<_>>(),
        rows
    );
    assert!(plan.page.iter().all(|row| row.check.is_none()));
    assert_eq!(
        f.work.progress().snapshot(Kind::AutoTag).unwrap().counts[&id],
        count
    );
    assert_eq!(f.db.counts(id, Kind::AutoTag).unwrap(), Some(count));
}

#[test]
fn auto_tag_reset_preserves_thumbnail_counting_cursor_and_finished_snapshot() {
    let mut f = Fixture::new();
    for folder in ["a", "b"] {
        let dir = f.root.join(folder);
        f.put(&dir.join("fiction.png"), NOW, 21, true);
        let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &dir).unwrap();
        save_stamp(&catalog, "fiction.png", NOW, 21, b"fixture");
    }
    f.reset();
    assert!(matches!(f.step(), Search::More)); // folder page
    assert!(matches!(f.step(), Search::More)); // first catalog
    let Stage::Counting(plan) = &f.work.review.stage else {
        panic!("counting expected");
    };
    let cursor = plan.cursor;
    let pending = plan.pending.clone();
    let counts = f.work.review.folder_counts.clone();
    let opens = f.work.review.backend.catalog_opens;
    assert_eq!(opens, 1);
    f.work.discard_checks();
    f.work
        .reset_plan(KindSet::one(Kind::AutoTag), &mut f.db)
        .unwrap();
    let Stage::Counting(plan) = &f.work.review.stage else {
        panic!("counting position lost");
    };
    assert_eq!(plan.cursor, cursor);
    assert_eq!(plan.pending, pending);
    assert_eq!(f.work.review.folder_counts, counts);
    assert_eq!(f.work.review.backend.catalog_opens, opens);
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.work.review.backend.catalog_opens, 2);
    let saved = f.counts().unwrap();
    assert_eq!((saved.target, saved.completed), (2, 2));
    f.work.discard_checks();
    f.work
        .reset_plan(KindSet::one(Kind::AutoTag), &mut f.db)
        .unwrap();
    assert!(matches!(f.work.review.stage, Stage::Done));
    assert_eq!(f.counts(), Some(saved));
    assert_eq!(
        f.work.progress().snapshot(Kind::Thumbnail).unwrap().counts[&Uuid::from_u128(1)],
        saved
    );
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.work.review.backend.catalog_opens, 2);
}

#[test]
fn counts_catalogs_without_source_io_and_only_publishes_complete_count() {
    let mut f = Fixture::new();
    let a = f.root.join("a");
    let b = f.root.join("b");
    f.put(&a.join("A.png"), NOW, 23, true);
    f.put(&a.join("b.png"), NOW, 24, true);
    f.put(&b.join("c.png"), NOW, 25, true);
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &a).unwrap();
    save_stamp(&catalog, "A.png", NOW, 23, b"fixture");
    save_stamp(&catalog, "b.png", NOW, 24, b"fixture");
    drop(catalog);
    assert!(!f.root.exists());
    f.reset();
    while matches!(f.work.review.stage, Stage::Counting(_)) {
        assert!(f.counts().is_none());
        assert!(matches!(f.step(), Search::More));
    }
    assert_eq!(f.work.review.backend.catalog_opens, 2);
    assert_eq!(f.work.source_reads(), 0);
    assert_eq!(f.counts().map(|c| (c.target, c.completed)), Some((3, 2)));
    assert_eq!(f.candidate().row.key, root_key(&b.join("c.png")));
    assert_eq!(f.work.source_reads(), 0);
}

#[test]
fn incomplete_inventory_counts_are_not_published_and_ready_recounts() {
    let mut f = Fixture::new();
    let other = f.dir.path().join("fictional-other");
    let one = Uuid::from_u128(1);
    let two = Uuid::from_u128(2);
    let settings = Settings {
        favorites: vec![
            favorite(&f.root, 1, IdlePrepareRange::All),
            favorite(&other, 2, IdlePrepareRange::All),
        ],
        ..Default::default()
    };
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(&settings, &f.root));
    let inventory = f.work.context.inventory.clone();
    let state = inventory.clone();
    f.work.context.list_state =
        Arc::new(move |path| state.list_state_and_full(Some(&root_key(path)), std::iter::empty()));
    inventory.set_list_state(&root_key(&f.root), ListState::Building);
    inventory.set_list_state(&root_key(&other), ListState::Ready);
    for root in [&f.root, &other] {
        f.put(&root.join("a.png"), NOW, 23, true);
        let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, root).unwrap();
        save_stamp(&catalog, "a.png", NOW, 23, b"fixture");
    }
    f.reset();
    let old = Counts {
        target: 99,
        completed: 99,
        counted_at_ms: 0,
    };
    f.db.save_counts(one, KIND, old).unwrap();
    f.db.save_counts(two, KIND, old).unwrap();
    f.work.load_bookkeeping(&mut f.db).unwrap();
    assert_eq!(f.db.counts(one, KIND).unwrap(), None);
    assert_eq!(
        f.work.review.progress.lock().unwrap().counts.get(&two),
        Some(&old)
    );
    assert!(matches!(f.next(), Search::Exhausted));
    assert!(f.counts().is_none());
    assert!(
        !f.work
            .review
            .progress
            .lock()
            .unwrap()
            .counts
            .contains_key(&one)
    );
    assert_eq!(f.db.counts(two, KIND).unwrap().unwrap().target, 1);
    f.put(&f.root.join("b.png"), NOW, 24, true);
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(&catalog, "b.png", NOW, 24, b"fixture");
    drop(catalog);
    inventory.set_list_state(&root_key(&f.root), ListState::Ready);
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().unwrap().target, 2);
    assert_eq!(
        f.work.review.progress.lock().unwrap().counts[&one].completed,
        2
    );
}

#[test]
fn unclassified_inventory_and_ready_notification_preserve_saved_counts() {
    let mut f = Fixture::new();
    let inventory = f.work.context.inventory.clone();
    let state = inventory.clone();
    f.work.context.list_state =
        Arc::new(move |path| state.list_state_and_full(Some(&root_key(path)), std::iter::empty()));
    f.reset();
    let old = Counts {
        target: 99,
        completed: 99,
        counted_at_ms: 0,
    };
    f.db.save_counts(Uuid::from_u128(1), KIND, old).unwrap();
    f.work.load_bookkeeping(&mut f.db).unwrap();
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts(), Some(old));
    inventory.set_list_state(&root_key(&f.root), ListState::Ready);
    assert!(matches!(f.step(), Search::More));
    assert_eq!(f.counts(), Some(old));
    assert_eq!(
        f.work.review.progress.lock().unwrap().counts[&Uuid::from_u128(1)],
        old
    );
}

#[test]
fn idle_build_creates_available_image_without_publishing_incomplete_count() {
    let mut f = Fixture::new();
    f.image("fiction.png", true);
    let inventory = f.work.context.inventory.clone();
    let state = inventory.clone();
    f.work.context.list_state =
        Arc::new(move |path| state.list_state_and_full(Some(&root_key(path)), std::iter::empty()));
    inventory.set_list_state(&root_key(&f.root), ListState::Building);
    f.reset();
    let candidate = f.candidate();
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::Created
    ));
    assert!(matches!(f.next(), Search::Exhausted));
    assert!(f.counts().is_none());
    assert!(f.work.review.progress.lock().unwrap().counts.is_empty());
    inventory.set_list_state(&root_key(&f.root), ListState::Ready);
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(
        f.counts().map(|count| (count.target, count.completed)),
        Some((1, 1))
    );
}

#[test]
fn idle_ready_during_count_publication_leaves_full_review_pending() {
    let mut f = Fixture::new();
    let inventory = f.work.context.inventory.clone();
    inventory.set_list_state(&root_key(&f.root), ListState::Building);
    f.put(&f.root.join("old.png"), NOW, 23, true);
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(&catalog, "old.png", NOW, 23, b"fixture");
    drop(catalog);
    f.reset();
    // Read the final folder page and the final folder before the writer
    // commits the additional row.
    assert!(matches!(f.step(), Search::More));
    assert!(matches!(f.step(), Search::More));
    assert!(
        matches!(&f.work.review.stage, Stage::Counting(plan) if plan.end && plan.pending.is_empty())
    );
    f.put(&f.root.join("new.png"), NOW, 24, true);
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(&catalog, "new.png", NOW, 24, b"fixture");
    drop(catalog);
    let state = inventory.clone();
    let once = Arc::new(std::sync::atomic::AtomicBool::new(false));
    f.work.context.list_state = Arc::new(move |path| {
        if !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
            // The writer finishes after merge_increases, before the count's
            // publication decision. Ready and Full must be seen together.
            state.set_list_state(&root_key(path), ListState::Ready);
        }
        state.list_state_and_full(Some(&root_key(path)), std::iter::empty())
    });
    assert!(matches!(f.step(), Search::Exhausted));
    assert!(f.counts().is_none());
    assert!(f.work.review.progress.lock().unwrap().counts.is_empty());
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().map(|c| (c.target, c.completed)), Some((2, 2)));
    let progress = f.work.review.progress.lock().unwrap();
    assert_eq!(progress.counts[&Uuid::from_u128(1)].target, 2);
}

#[test]
fn idle_ready_during_build_publication_leaves_full_review_pending() {
    let mut f = Fixture::new();
    let inventory = f.work.context.inventory.clone();
    let state = inventory.clone();
    f.work.context.list_state =
        Arc::new(move |path| state.list_state_and_full(Some(&root_key(path)), std::iter::empty()));
    inventory.set_list_state(&root_key(&f.root), ListState::Building);
    f.image("old.png", true);
    f.reset();
    let candidate = f.candidate();
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::Created
    ));
    assert!(
        matches!(&f.work.review.stage, Stage::Building(plan) if plan.end && plan.page.is_empty())
    );
    assert!(f.counts().is_none());
    let added = f.image("new.png", true);
    let (stamp, mtime) = metadata_stamp(&added).unwrap();
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(&catalog, "new.png", mtime, stamp.body_size, b"fixture");
    drop(catalog);
    let state = inventory.clone();
    let once = Arc::new(std::sync::atomic::AtomicBool::new(false));
    f.work.context.list_state = Arc::new(move |path| {
        if !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
            state.set_list_state(&root_key(path), ListState::Ready);
        }
        state.list_state_and_full(Some(&root_key(path)), std::iter::empty())
    });
    assert!(matches!(f.step(), Search::More));
    assert!(f.counts().is_none());
    assert!(f.work.review.progress.lock().unwrap().counts.is_empty());
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().map(|c| (c.target, c.completed)), Some((2, 2)));
    assert_eq!(
        f.work.review.progress.lock().unwrap().counts[&Uuid::from_u128(1)].target,
        2
    );
}

#[test]
fn pending_full_preserves_counts_in_record_completed_and_save_progress() {
    let mut f = Fixture::new();
    let inventory = f.work.context.inventory.clone();
    let state = inventory.clone();
    f.work.context.list_state =
        Arc::new(move |path| state.list_state_and_full(Some(&root_key(path)), std::iter::empty()));
    f.reset();
    let id = Uuid::from_u128(1);
    let previous = Counts {
        target: 2,
        completed: 0,
        counted_at_ms: 0,
    };
    f.db.save_counts(id, KIND, previous).unwrap();
    f.work
        .review
        .folder_counts
        .insert((root_key(&f.root), id), (2, 0));
    f.work
        .review
        .progress
        .lock()
        .unwrap()
        .counts
        .insert(id, previous);
    inventory.set_list_state(&root_key(&f.root), ListState::Ready);
    f.work.review.record_completed(
        &f.work.context,
        id,
        &root_key(&f.root),
        true,
        Duration::from_millis(10),
    );
    assert_eq!(f.work.review.progress.lock().unwrap().counts[&id], previous);
    assert!(f.work.review.progress.lock().unwrap().mean_ms.is_some());
    inventory.set_list_state(&root_key(&f.root), ListState::Building);
    f.work.review.counts_dirty.insert(id);
    f.work.review.save_progress(&f.work.context, &f.db).unwrap();
    assert_eq!(f.counts(), Some(previous));
    assert_eq!(f.work.review.progress.lock().unwrap().counts[&id], previous);
}

#[test]
fn newest_pages_ranges_nested_and_duplicate_roots() {
    let mut f = Fixture::new();
    let nested = f.root.join("inner");
    let settings = Settings {
        favorites: vec![
            favorite(&f.root, 5, IdlePrepareRange::All),
            favorite(&nested, 9, IdlePrepareRange::Year),
            favorite(&nested, 3, IdlePrepareRange::Days7),
        ],
        ..Settings::default()
    };
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(&settings, &f.root));
    for i in 0..513 {
        f.put(&f.root.join(format!("outer-{i:04}.png")), NOW, 1, true);
    }
    f.put(&nested.join("accept.png"), NOW - 7 * 86400, 1, true);
    f.put(&nested.join("old.png"), NOW - 7 * 86400 - 1, 1, true);
    f.put(&f.dir.path().join("off.png"), NOW, 1, true);
    let mut video = list_file(&f.root.join("video.mp4"), NOW, 1, true);
    video.kind = IndexKind::Video;
    f.list.upsert_file(&video).unwrap();
    let first = f
        .work
        .context
        .reader
        .newest_page(None, i64::MIN)
        .unwrap()
        .unwrap();
    let second = f
        .work
        .context
        .reader
        .newest_page(Some(first.last().unwrap().newest_cursor()), i64::MIN)
        .unwrap()
        .unwrap();
    assert_eq!(first.len(), 512);
    assert_eq!(second.len(), 4);
    assert!(
        first
            .windows(2)
            .all(|p| p[0].newest_cursor() > p[1].newest_cursor())
    );
    assert!(first.last().unwrap().newest_cursor() > second[0].newest_cursor());
    f.reset();
    let c = f.candidate();
    assert!(c.row.key.ends_with("outer-0512.png"));
    assert_eq!(c.favorite, Uuid::from_u128(5));
    let accept = f
        .work
        .context
        .reader
        .by_key(&root_key(&nested.join("accept.png")))
        .unwrap()
        .unwrap();
    assert_eq!(f.work.review.target_id(&accept), Some(Uuid::from_u128(3)));
    let old = f
        .work
        .context
        .reader
        .by_key(&root_key(&nested.join("old.png")))
        .unwrap()
        .unwrap();
    assert_eq!(f.work.review.target_id(&old), None);
    assert_eq!(
        f.db.counts(Uuid::from_u128(3), KIND)
            .unwrap()
            .unwrap()
            .target,
        1
    );
    assert_eq!(
        f.db.counts(Uuid::from_u128(5), KIND)
            .unwrap()
            .unwrap()
            .target,
        513
    );
}

#[test]
fn finite_ranges_stop_at_oldest_and_changed_scope_invalidates_counts() {
    let mut f = Fixture::new();
    let path = f.root.join("fiction.png");
    f.put(&path, NOW - 8 * 86400, 20, true);
    f.reset();
    let c = f.candidate();
    assert_eq!(f.counts().unwrap().target, 1);
    assert_eq!(c.row.key, root_key(&path));
    let settings = Settings {
        favorites: vec![favorite(&f.root, 1, IdlePrepareRange::Days7)],
        ..Settings::default()
    };
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(&settings, &f.root));
    f.reset();
    assert!(f.counts().is_none());
    assert!(f.work.review.progress.lock().unwrap().counts.is_empty());
    assert!(
        f.work
            .context
            .reader
            .newest_page(None, f.work.review.review_cutoff())
            .unwrap()
            .unwrap()
            .is_empty()
    );
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().unwrap().target, 0);
}

#[test]
fn review_range_starts_when_counting_first_begins_after_condition_wait() {
    let mut f = Fixture::new();
    let settings = Settings {
        favorites: vec![favorite(&f.root, 1, IdlePrepareRange::Days7)],
        ..Default::default()
    };
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(&settings, &f.root));
    f.put(&f.root.join("old.png"), NOW - 6 * 86400, 23, true);
    f.put(&f.root.join("recent.png"), NOW - 86400, 24, true);
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(&catalog, "recent.png", NOW - 86400, 24, b"fixture");
    drop(catalog);
    f.reset();
    f.work.context.conditions = Arc::new(FakeConditions(NOW + 2 * 86400));
    assert!(matches!(f.step(), Search::More));
    assert_eq!(f.work.review.review_at, (NOW + 2 * 86400) * 1000);
    // Further elapsed time within the same count must not move the cutoff.
    f.work.context.conditions = Arc::new(FakeConditions(NOW + 9 * 86400));
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().map(|c| (c.target, c.completed)), Some((1, 1)));
}

#[test]
fn signatures_exact_spelling_only_unknown_spelling_folds_and_legacy_catalog() {
    let f = Fixture::new();
    let path = f.root.join("a.png");
    f.put(&path, NOW, 41, true);
    let mut row = f
        .work
        .context
        .reader
        .by_key(&root_key(&path))
        .unwrap()
        .unwrap();
    let stamps = Stamps::new(HashMap::from([("A.png".into(), (NOW, 41))]), true);
    assert!(!stamps.matches(&row));
    row.real_name = Some("A.png".into());
    assert!(stamps.matches(&row));
    row.sig_mtime += 1; // sidecar newer, but known body matches
    assert!(stamps.matches(&row));
    row.body_mtime_ms = None;
    row.body_size = None;
    row.real_name = None;
    assert!(!stamps.matches(&row));
    row.sig_mtime = NOW;
    assert!(stamps.matches(&row));
    row.sig_size += 1;
    assert!(!stamps.matches(&row));
    let path = db_path_for(&f.work.review.backend.cache_dir, &f.root);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let legacy = rusqlite::Connection::open(&path).unwrap();
    legacy.execute_batch("CREATE TABLE thumbnails(filename TEXT PRIMARY KEY,mtime INTEGER,file_size INTEGER,width INTEGER,height INTEGER,thumb_data BLOB); INSERT INTO thumbnails VALUES('A.png',1800000000,41,1,1,X'01');").unwrap();
    drop(legacy);
    let db = CatalogDb::open_existing_read_only(&f.work.review.backend.cache_dir, &f.root)
        .unwrap()
        .unwrap();
    assert_eq!(db.thumbnail_stamp("A.png").unwrap(), Some((NOW, 41)));
    assert_eq!(db.thumbnail_stamp("a.png").unwrap(), None);
    assert_eq!(db.thumbnail_stamps(&[], true).unwrap().len(), 1);
}

#[test]
fn creates_ordinary_catalog_entry_and_counts_then_sleeps() {
    let mut f = Fixture::new();
    let path = f.image("FiCtIoN.png", true);
    f.reset();
    let c = f.candidate();
    assert_eq!(f.counts().unwrap().completed, 0);
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::Created));
    assert_eq!(f.counts().unwrap().completed, 0);
    assert_eq!(
        f.work.review.progress.lock().unwrap().counts[&Uuid::from_u128(1)].completed,
        1
    );
    assert!(f.work.review.progress.lock().unwrap().mean_ms.is_some());
    let catalog = CatalogDb::open_existing_read_only(&f.work.review.backend.cache_dir, &f.root)
        .unwrap()
        .unwrap();
    let entry = catalog.load_one("FiCtIoN.png").unwrap().unwrap();
    let (stamp, mtime) = metadata_stamp(&path).unwrap();
    assert_eq!((entry.mtime, entry.file_size), (mtime, stamp.body_size));
    assert!(image::load_from_memory(&entry.jpeg_data).is_ok());
    drop(catalog);
    // A body-recheck notification or our own observed update cannot cause a
    // second creation. Folder scope must also check an exact image key.
    f.notice(&path, Scope::Folder);
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().unwrap().completed, 1);
    assert_eq!(f.work.review.recent.len(), 1);
    f.assert_marker_empty();
}

#[test]
fn hold_discards_checks_and_last_signature_check_avoids_manual_duplicate() {
    let mut f = Fixture::new();
    let path = f.image("manual.png", true);
    f.reset();
    let c = f.candidate();
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    let (stamp, mtime) = metadata_stamp(&path).unwrap();
    crate::thumb_loader::build_and_save_one(
        &path,
        &catalog,
        mtime,
        stamp.body_size,
        128,
        80,
        &f.work.review.backend.raw,
        None,
    )
    .unwrap();
    drop(catalog);
    f.work.discard_checks();
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().unwrap().completed, 1);
    assert!(f.work.review.recent.is_empty());
    assert!(matches!(
        f.work
            .review
            .create_one(&f.work.context, &c, &Admission::for_test(), &mut f.db)
            .unwrap(),
        CreateOutcome::AlreadyExists
    ));
}

#[test]
fn unreadable_and_decoder_panic_are_skipped_without_leaving_marker() {
    for panic_in_decode in [false, true] {
        let mut f = Fixture::new();
        let path = f.image("broken.png", panic_in_decode);
        f.reset();
        let c = f.candidate();
        if panic_in_decode {
            f.work.review.backend.decode_hook =
                Some(Box::new(|_| panic!("fictional decoder failure")));
        }
        let (stamp, _) = metadata_stamp(&path).unwrap();
        assert!(matches!(f.create(c).unwrap(),CreateOutcome::Unreadable(s) if s==stamp));
        assert!(f.db.is_skipped(KIND, &stamp).unwrap());
        f.assert_marker_empty();
        f.reset();
        assert!(matches!(f.next(), Search::Exhausted));
    }
}

#[test]
fn migrated_sidecar_stamp_rechecks_actual_body_and_does_not_recreate() {
    let mut f = Fixture::new();
    let path = f.image("Migrated.png", true);
    let (stamp, mtime) = metadata_stamp(&path).unwrap();
    // Simulate migration from an item-index signature with a newer sidecar.
    f.put(&path, mtime + 10, stamp.body_size + 5, false);
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(
        &catalog,
        "Migrated.png",
        mtime,
        stamp.body_size,
        b"fictional cached image",
    );
    drop(catalog);
    let inbox = f.work.context.inventory.clone();
    let pending = Arc::new(Mutex::new(None));
    let request = pending.clone();
    f.work.review.backend.request_recheck = Arc::new(move |path| {
        if let Some(token) = inbox.begin_recheck(path) {
            *request.lock().unwrap() = Some(token);
            true
        } else {
            false
        }
    });
    f.reset();
    let c = f.candidate();
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::AlreadyExists));
    assert!(f.work.review.recent.is_empty());
    let mut corrected = list_file(&path, mtime + 10, stamp.body_size + 5, true);
    corrected.body_mtime_ms = Some(stamp.body_mtime_ms);
    corrected.body_size = Some(stamp.body_size);
    f.list.upsert_file(&corrected).unwrap();
    drop(pending.lock().unwrap().take().unwrap());
    f.notice(&path, Scope::File);
    assert!(matches!(f.next(), Search::Exhausted));
    assert!(f.work.review.recent.is_empty());
    assert!(f.work.context.inventory.begin_recheck(path).is_some());
    assert_eq!(f.counts().unwrap().completed, 1);
}

#[test]
fn migrated_sidecar_stamps_recheck_all_cached_images_in_one_folder() {
    let mut f = Fixture::new();
    std::fs::create_dir_all(&f.root).unwrap();
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    for name in ["one.png", "two.png", "three.png"] {
        let path = f.image(name, true);
        let (stamp, mtime) = metadata_stamp(&path).unwrap();
        // A migrated signature includes a newer sidecar instead of the body.
        let sidecar = f.root.join(format!("{name}.txt"));
        std::fs::write(&sidecar, b"notes").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(sidecar)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs((mtime + 10) as u64))
            .unwrap();
        f.put(&path, mtime + 10, stamp.body_size + 5, false);
        save_stamp(
            &catalog,
            name,
            mtime,
            stamp.body_size,
            b"fictional cached image",
        );
    }
    drop(catalog);
    let inbox = f.work.context.inventory.clone();
    let pending = Arc::new(Mutex::new(Vec::new()));
    let requests = pending.clone();
    f.work.review.backend.request_recheck = Arc::new(move |path| {
        if let Some(request) = inbox.begin_recheck(path) {
            requests.lock().unwrap().push(request);
            true
        } else {
            false
        }
    });
    f.reset();
    for _ in 0..3 {
        let candidate = f.candidate();
        assert!(matches!(
            f.create(candidate).unwrap(),
            CreateOutcome::AlreadyExists
        ));
    }
    // The place worker has not answered any of the three requests yet.
    let requests = std::mem::take(&mut *pending.lock().unwrap());
    assert_eq!(requests.len(), 3);
    crate::file_list_supervisor::tests::deliver_body_rechecks_for_test(
        &f.list,
        &f.root,
        requests,
        ReviewInventorySink(f.work.context.inventory.clone()),
    );
    let rows = f.list.directory_images(&f.root).unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert!(row.body_size.is_some());
        assert!(row.sig_mtime > row.body_mtime_ms.unwrap() / 1000);
    }
    assert!(matches!(f.next(), Search::Exhausted));
    assert_counts(&f, 1, (3, 3));
    f.reset();
    assert!(matches!(f.next(), Search::Exhausted));
    assert_counts(&f, 1, (3, 3));
}

#[test]
fn migrated_incremental_and_review_creation_reconcile_counts_after_body_recheck() {
    let mut f = Fixture::new();
    let a = f.image("a.png", true);
    let b = f.image("b.png", false);
    let (stamp, mtime) = metadata_stamp(&a).unwrap();
    let sidecar = f.root.join("a.png.txt");
    std::fs::write(&sidecar, b"notes").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(sidecar)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs((mtime + 10) as u64))
        .unwrap();
    f.put(&a, mtime + 10, stamp.body_size + 5, false);
    let (broken_stamp, _) = metadata_stamp(&b).unwrap();
    f.db.skip(KIND, &broken_stamp, SkipReason::UnreadableImage)
        .unwrap();

    let inbox = f.work.context.inventory.clone();
    // The old single-request slot would refuse a's request while b is pending.
    let pending = Arc::new(Mutex::new(vec![inbox.begin_recheck(b.clone()).unwrap()]));
    let requests = pending.clone();
    let attempts = f.requests.clone();
    f.work.review.backend.request_recheck = Arc::new(move |path| {
        attempts.lock().unwrap().push(path.clone());
        if let Some(request) = inbox.begin_recheck(path) {
            requests.lock().unwrap().push(request);
            true
        } else {
            false
        }
    });

    f.reset();
    for _ in 0..10 {
        if !matches!(f.work.review.stage, Stage::Counting(_)) {
            break;
        }
        assert!(matches!(f.step(), Search::More));
    }
    assert!(matches!(
        &f.work.review.stage,
        Stage::Building(plan) if plan.cursor.is_none() && plan.page.is_empty()
    ));
    assert_counts(&f, 1, (2, 0));

    // Deliver a's notice before the review reads its first creation page.
    f.notice(&a, Scope::File);
    let candidate = f.candidate();
    assert_eq!(candidate.source, Source::Incremental);
    assert_eq!(candidate.row.key, root_key(&a));
    assert!(candidate.row.body_stamp().is_none());
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::Created
    ));
    assert_counts(&f, 1, (2, 1));
    assert_eq!(pending.lock().unwrap().len(), 2);

    // No recheck has finished, so the review reads the old migrated signature
    // and encounters the same image again, even though the thumbnail exists.
    let candidate = f.candidate();
    assert_eq!(candidate.source, Source::Review);
    assert_eq!(candidate.row.key, root_key(&a));
    assert!(candidate.row.body_stamp().is_none());
    assert_eq!(candidate.row.sig_mtime, mtime + 10);
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::AlreadyExists
    ));
    assert_eq!(f.requests.lock().unwrap().len(), 2);

    let requests = std::mem::take(&mut *pending.lock().unwrap());
    assert_eq!(requests.len(), 2); // b and a, with a's duplicate coalesced
    assert_eq!(root_key(requests[0].path()), root_key(&b));
    assert_eq!(root_key(requests[1].path()), root_key(&a));
    crate::file_list_supervisor::tests::deliver_body_rechecks_for_test(
        &f.list,
        &f.root,
        requests,
        ReviewInventorySink(f.work.context.inventory.clone()),
    );
    let row = f
        .list
        .directory_images(&f.root)
        .unwrap()
        .into_iter()
        .find(|row| row.path == root_key(&a))
        .unwrap();
    assert_eq!(row.body_mtime_ms, Some(stamp.body_mtime_ms));
    assert_eq!(row.body_size, Some(stamp.body_size));
    assert!(f.db.is_skipped(KIND, &broken_stamp).unwrap());

    assert!(matches!(f.next(), Search::Exhausted));
    assert_counts(&f, 1, (2, 1));
}

#[test]
fn decode_change_does_not_skip_and_save_failure_stops_but_clear_cancels() {
    let mut f = Fixture::new();
    let path = f.image("changing.png", true);
    f.reset();
    let c = f.candidate();
    let (stamp, _) = metadata_stamp(&path).unwrap();
    f.work.review.backend.decode_hook = Some(Box::new(|path| {
        std::fs::write(path, b"changed during fictional decode").unwrap();
        panic!("decoder interrupted")
    }));
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::Cancelled));
    assert!(!f.db.is_skipped(KIND, &stamp).unwrap());
    assert_eq!(f.requests.lock().unwrap().len(), 1);
    f.assert_marker_empty();
    for clear in [false, true] {
        let mut f = Fixture::new();
        f.image("save.png", true);
        f.reset();
        let c = f.candidate();
        let cache = f.work.review.backend.cache_dir.clone();
        f.work.review.backend.save_hook = Some(Box::new(move |_, _| {
            if clear {
                crate::catalog::delete_all_cache(&cache);
            }
            Err(CacheThumbnailError::Save(rusqlite::Error::InvalidQuery))
        }));
        let result = f.create(c);
        if clear {
            assert!(matches!(result, Ok(CreateOutcome::Cancelled)));
        } else {
            assert!(matches!(result, Err(Failure::Work(_))));
        }
        f.assert_marker_empty();
    }
}

#[test]
fn changed_missing_and_disconnected_source_request_recheck_and_advance() {
    let mut f = Fixture::new();
    let path = f.image("changed.png", true);
    f.reset();
    let c = f.candidate();
    image::RgbImage::new(32, 32).save(&path).unwrap();
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::Created));
    assert_eq!(f.requests.lock().unwrap().len(), 1);
    let path = f.image("gone.png", true);
    f.notice(&path, Scope::File);
    let c = f.candidate();
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::Cancelled));
    assert_eq!(f.requests.lock().unwrap().len(), 2);
    let path = f.image("disconnected.png", true);
    f.notice(&path, Scope::File);
    let c = f.candidate();
    std::fs::remove_dir_all(&f.root).unwrap();
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::Cancelled));
    assert!(matches!(f.next(), Search::MissingDrive(_)));
    std::fs::create_dir(&f.root).unwrap();
    f.work.context.now += super::super::decision::CONDITION_INTERVAL;
    assert!(matches!(f.step(), Search::More));
    assert!(matches!(f.work.review.stage, Stage::Counting(_)));
}

#[test]
fn missing_or_unpublished_inventory_waits_without_writing_counts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("source");
    let mut db = IdlePrepareDb::open(dir.path()).unwrap();
    let mut work = make_work(
        dir.path(),
        vec![favorite(&root, 1, IdlePrepareRange::All)],
        InventoryChanges::default(),
        Arc::new(|_| false),
    );
    work.reset_plan(KindSet::all(), &mut db).unwrap();
    assert!(matches!(
        work.find_step(KIND, &mut db).unwrap(),
        Search::Exhausted
    ));
    assert!(!dir.path().join("file_list.db").exists());
    assert!(db.counts(Uuid::from_u128(1), KIND).unwrap().is_none());
    let unpublished = rusqlite::Connection::open(dir.path().join("file_list.db")).unwrap();
    drop(unpublished);
    work.context.inventory.full_review();
    assert!(matches!(
        work.find_step(KIND, &mut db).unwrap(),
        Search::Exhausted
    ));
    assert!(db.counts(Uuid::from_u128(1), KIND).unwrap().is_none());
    let list = FileListDb::open_at(&dir.path().join("file_list.db")).unwrap();
    list.upsert_file(&list_file(&root.join("new.png"), NOW, 1, true))
        .unwrap();
    work.context.inventory.full_review();
    assert!(matches!(
        work.find_step(KIND, &mut db).unwrap(),
        Search::More
    ));
}

#[test]
fn incremental_precedes_review_and_overflow_restarts() {
    let mut f = Fixture::new();
    f.image("old.png", true);
    f.reset();
    let review = f.candidate();
    let path = f.image("new.png", true);
    f.notice(&path, Scope::Folder);
    let new = f.candidate();
    assert_eq!(new.row.key, root_key(&path));
    assert_eq!(new.source, Source::Incremental);
    assert!(matches!(f.create(new).unwrap(), CreateOutcome::Created));
    assert_eq!(f.candidate().row.key, review.row.key);
    let mut changes = Changes::default();
    for i in 0..5001 {
        changes.record(format!("q:/fiction/{i}.png"), Scope::File);
    }
    f.work.context.inventory.publish(changes);
    assert!(matches!(f.step(), Search::More));
    assert!(matches!(f.work.review.stage, Stage::Counting(_)));
}

#[test]
fn idle_prepare_incremental_batch_yields_to_creation_despite_new_notices() {
    let mut f = Fixture::new();
    f.reset();
    assert!(matches!(f.next(), Search::Exhausted));
    let first = f.image("queued.png", true);
    f.notice(&first, Scope::File);
    assert!(matches!(f.step(), Search::More));
    let mut added = 0;
    let candidate = loop {
        assert!(added < 5, "notifications starved a counted candidate");
        let path = f.image(&format!("added-{added}.png"), true);
        f.notice(&path, Scope::File);
        added += 1;
        match f.step() {
            Search::More => {}
            Search::Found(candidate) => break candidate,
            other => panic!("unexpected review result: {other:?}"),
        }
    };
    assert_eq!(candidate.row.key, root_key(&first));
    // Leaving the candidate unconsumed (e.g. model missing) must not starve counts.
    assert!(matches!(f.step(), Search::More));
    assert_counts(&f, 1, (1 + added, 0));
    let path = f.image(&format!("added-{added}.png"), true);
    f.notice(&path, Scope::File);
    added += 1;
    let candidate = f.candidate();
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::Created
    ));
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1 + added, 1 + added));
}

#[test]
fn idle_prepare_incremental_batch_yields_to_review_when_no_incremental_candidate() {
    let mut f = Fixture::new();
    let first = f.image("review.png", true);
    f.reset();
    assert_eq!(f.candidate().row.key, root_key(&first));
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    for name in ["cached-one.png", "cached-two.png"] {
        let path = f.image(name, true);
        let (stamp, mtime) = metadata_stamp(&path).unwrap();
        save_stamp(
            &catalog,
            name,
            mtime,
            stamp.body_size,
            b"fictional cached image",
        );
        f.notice(&path, Scope::File);
        if name == "cached-one.png" {
            assert!(matches!(f.step(), Search::More));
        }
    }
    drop(catalog);
    let Search::Found(candidate) = f.step() else {
        panic!("new notifications starved the review candidate");
    };
    assert_eq!(candidate.row.key, root_key(&first));
    assert_eq!(candidate.source, Source::Review);
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::Created
    ));
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (3, 3));
}

#[test]
fn idle_prepare_batch_does_not_offer_review_candidate_invalidated_by_pending_notice() {
    let mut f = Fixture::new();
    let first = f.image("review.png", true);
    f.reset();
    assert_eq!(f.candidate().row.key, root_key(&first));
    let cached = f.image("cached.png", true);
    let (stamp, mtime) = metadata_stamp(&cached).unwrap();
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(
        &catalog,
        "cached.png",
        mtime,
        stamp.body_size,
        b"fictional cached image",
    );
    drop(catalog);
    f.notice(&cached, Scope::File);
    assert!(matches!(f.step(), Search::More));
    std::fs::remove_file(&first).unwrap();
    deliver(&f, std::slice::from_ref(&first));
    // The completed batch would otherwise hand out the stale review candidate.
    assert!(matches!(f.step(), Search::More));
    assert!(matches!(f.next(), Search::Exhausted));
    assert_counts(&f, 1, (1, 1));
}

#[test]
fn incremental_creation_updates_counts_before_and_after_create() {
    let mut f = Fixture::new();
    f.image("broken.png", false);
    f.reset();
    let old = f.candidate();
    assert!(matches!(
        f.create(old).unwrap(),
        CreateOutcome::Unreadable(_)
    ));
    assert!(matches!(f.next(), Search::Exhausted));
    let before = f.counts().unwrap();
    assert_eq!((before.completed, before.target), (0, 1));
    let path = f.image("new.png", true);
    f.notice(&path, Scope::File);
    let candidate = f.candidate();
    assert_eq!(candidate.source, Source::Incremental);
    assert_eq!(f.counts().map(|c| (c.target, c.completed)), Some((2, 0)));
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::Created
    ));
    assert!(matches!(f.next(), Search::Exhausted));
    assert_eq!(f.counts().map(|c| (c.target, c.completed)), Some((2, 1)));
    let progress = f.work.review.progress.lock().unwrap();
    assert_eq!(progress.counts[&Uuid::from_u128(1)], f.counts().unwrap());
    assert!(progress.mean_ms.is_some());
}

// Production place writer delivers committed changes through this sink.
struct ReviewInventorySink(InventoryChanges);
impl crate::file_list_supervisor::PlaceSink for ReviewInventorySink {
    fn event(&mut self, _: crate::file_list_supervisor::PlaceEvent) {}
    fn inventory_changed(&mut self, changes: Changes) {
        self.0.publish(changes);
    }
}

fn write_source(root: &Path, name: &str, valid: bool) -> PathBuf {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    if valid {
        image::RgbImage::from_pixel(16, 12, image::Rgb([80, 100, 170]))
            .save(&path)
            .unwrap();
    } else {
        std::fs::write(&path, b"fictional broken raster").unwrap();
    }
    path
}

fn deliver(f: &Fixture, paths: &[PathBuf]) {
    crate::file_list_supervisor::tests::deliver_changes_for_test(
        &f.list,
        &f.root,
        paths,
        ReviewInventorySink(f.work.context.inventory.clone()),
    );
}

fn assert_counts(f: &Fixture, id: u128, expected: (i64, i64)) {
    let id = Uuid::from_u128(id);
    let db = f.db.counts(id, KIND).unwrap().unwrap();
    let progress = f.work.progress().snapshot(KIND).unwrap();
    assert_eq!((db.target, db.completed), expected);
    assert_eq!(
        (progress.counts[&id].target, progress.counts[&id].completed),
        expected
    );
}

fn finish_thumbnails(f: &mut Fixture) {
    for _ in 0..100 {
        match f.next() {
            Search::Found(candidate) => {
                f.create(candidate).unwrap();
            }
            Search::Exhausted => return,
            other => panic!("unexpected review result: {other:?}"),
        }
    }
    panic!("review did not finish");
}

#[test]
fn idle_prepare_committed_add_remove_and_rename_update_counts() {
    let mut f = Fixture::new();
    let first = f.image("first.png", true);
    f.reset();
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1, 1));

    let next = write_source(&f.root, "next.png", true);
    deliver(&f, std::slice::from_ref(&next));
    let c = f.candidate();
    assert_eq!(c.row.key, root_key(&next));
    assert_counts(&f, 1, (2, 1));
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::Created));
    assert_eq!(
        f.work.progress().snapshot(KIND).unwrap().counts[&Uuid::from_u128(1)].completed,
        2
    );
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (2, 2));

    std::fs::remove_file(&first).unwrap();
    deliver(&f, &[first]);
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1, 1));

    let renamed = f.root.join("renamed.png");
    std::fs::rename(&next, &renamed).unwrap();
    deliver(&f, &[next, renamed]);
    let c = f.candidate();
    assert_counts(&f, 1, (1, 0));
    f.create(c).unwrap();
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1, 1));

    let one = write_source(&f.root, "discard/one.png", true);
    let two = write_source(&f.root, "discard/deep/two.png", true);
    deliver(&f, &[one, two]);
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (3, 3));
    let removed = f.root.join("discard");
    std::fs::remove_dir_all(&removed).unwrap();
    deliver(&f, &[removed]);
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1, 1));

    let old = f.root.join("old-folder");
    let new = f.root.join("new-folder");
    let child = write_source(&f.root, "old-folder/deep/child.png", true);
    deliver(&f, &[child]);
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (2, 2));
    std::fs::rename(&old, &new).unwrap();
    deliver(&f, &[old, new]);
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (2, 2));
}

#[test]
fn idle_prepare_changes_during_count_and_build_replace_folder_totals() {
    let mut f = Fixture::new();
    let removed = f.image("removed.png", true);
    let retained = f.image("retained.png", true);
    f.reset();
    assert!(matches!(f.step(), Search::More)); // folder page
    assert!(matches!(f.step(), Search::More)); // counted folder
    let added = write_source(&f.root, "added.png", true);
    let added_again = write_source(&f.root, "added-again.png", true);
    std::fs::remove_file(&removed).unwrap();
    let opens = f.work.review.backend.catalog_opens;
    deliver(&f, &[removed, added, added_again]);
    let first = f.candidate();
    assert_eq!(first.source, Source::Incremental);
    assert_counts(&f, 1, (3, 0));
    assert_eq!(f.work.review.backend.catalog_opens, opens + 1);
    f.create(first).unwrap();
    let second = f.candidate();
    assert_eq!(second.source, Source::Incremental);
    f.create(second).unwrap();
    let review = f.candidate();
    assert_eq!(review.source, Source::Review);
    assert_eq!(review.row.key, root_key(&retained));
    // Another change while the build has a checked page/candidate.
    let last = write_source(&f.root, "last.png", true);
    std::fs::remove_file(&retained).unwrap();
    deliver(&f, &[retained, last]);
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (3, 3));
}

#[test]
fn idle_prepare_incremental_unreadable_increases_only_target() {
    let mut f = Fixture::new();
    f.reset();
    finish_thumbnails(&mut f);
    let bad = write_source(&f.root, "broken.png", false);
    deliver(&f, &[bad]);
    let c = f.candidate();
    assert_counts(&f, 1, (1, 0));
    assert!(matches!(f.create(c).unwrap(), CreateOutcome::Unreadable(_)));
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1, 0));
}

#[test]
fn idle_prepare_incremental_ai_counts_and_unknown_caption_total() {
    let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut f = Fixture::new();
    let mut settings = (*f.work.context.shared_settings.latest()).clone();
    settings.auto_tag_targets = settings.targets.clone();
    settings.caption_targets = settings.targets.clone();
    f.work.context.shared_settings.replace(settings);
    let model = f.dir.path().join("fictional.onnx");
    f.work
        .auto_tags
        .backend
        .install_fake_model_for_test(move |_| Some(model.clone()));
    f.reset();
    let next = |f: &mut Fixture, kind| {
        for _ in 0..30 {
            match f.work.find_step(kind, &mut f.db).unwrap() {
                Search::More => {}
                result => return result,
            }
        }
        panic!("AI review did not settle");
    };
    for kind in [Kind::AutoTag, Kind::Caption] {
        assert!(matches!(next(&mut f, kind), Search::Exhausted));
    }
    let added = write_source(&f.root, "new.png", true);
    deliver(&f, &[added]);
    for kind in [Kind::AutoTag, Kind::Caption] {
        let Search::Found(candidate) = next(&mut f, kind) else {
            panic!("expected AI candidate")
        };
        let progress = f.work.progress().snapshot(kind).unwrap();
        let id = Uuid::from_u128(1);
        assert_eq!(
            (progress.counts[&id].target, progress.counts[&id].completed),
            (1, 0)
        );
        if kind == Kind::Caption {
            assert!(progress.unknown_completed);
            assert_eq!(f.db.counts(id, kind).unwrap(), None);
            f.work.captions.backend.install_fake(|_| {});
        } else {
            assert_eq!(f.db.counts(id, kind).unwrap(), Some(progress.counts[&id]));
        }
        assert!(matches!(
            f.work.prepare(kind, &Admission::for_test()).unwrap(),
            Preparation::Ready
        ));
        assert!(matches!(
            f.work
                .create(kind, candidate, &Admission::for_test(), &mut f.db)
                .unwrap(),
            CreateOutcome::Created
        ));
        f.work.release_resources().unwrap();
        assert!(matches!(next(&mut f, kind), Search::Exhausted));
        let progress = f.work.progress().snapshot(kind).unwrap();
        assert!(!progress.unknown_completed);
        assert_eq!(
            (progress.counts[&id].target, progress.counts[&id].completed),
            (1, 1)
        );
        assert_eq!(f.db.counts(id, kind).unwrap(), Some(progress.counts[&id]));
    }
    let removed = f.root.join("new.png");
    std::fs::remove_file(&removed).unwrap();
    deliver(&f, &[removed]);
    for kind in [Kind::AutoTag, Kind::Caption] {
        assert!(matches!(next(&mut f, kind), Search::Exhausted));
        let id = Uuid::from_u128(1);
        let progress = f.work.progress().snapshot(kind).unwrap();
        assert_eq!(
            (progress.counts[&id].target, progress.counts[&id].completed),
            (0, 0)
        );
        assert_eq!(f.db.counts(id, kind).unwrap(), Some(progress.counts[&id]));
    }
}

#[test]
fn idle_prepare_caption_missing_model_counts_later_arrivals_with_candidate_held() {
    let mut f = Fixture::new();
    enable_caption_only(&mut f);
    f.reset();
    let next = |f: &mut Fixture| {
        for _ in 0..30 {
            match f.work.find_step(Kind::Caption, &mut f.db).unwrap() {
                Search::More => {}
                result => return result,
            }
        }
        panic!("caption review did not settle");
    };
    assert!(matches!(next(&mut f), Search::Exhausted));
    for (name, total) in [("one.png", 1), ("two.png", 2)] {
        let path = write_source(&f.root, name, true);
        deliver(&f, &[path]);
        assert!(matches!(next(&mut f), Search::Found(_)));
        assert!(matches!(
            f.work
                .prepare(Kind::Caption, &Admission::for_test())
                .unwrap(),
            Preparation::Unavailable(_)
        ));
        let progress = f.work.progress().snapshot(Kind::Caption).unwrap();
        assert!(progress.unknown_completed);
        let id = Uuid::from_u128(1);
        assert_eq!(progress.counts[&id].target, total);
        assert_eq!(f.db.counts(id, Kind::Caption).unwrap(), None);
    }
}

#[test]
fn idle_prepare_other_changes_preserve_missing_and_building_favorite_counts() {
    let mut f = Fixture::new();
    let missing = f.root.join("missing");
    let building = f.root.join("building");
    let settings = Settings {
        favorites: vec![
            favorite(&f.root, 1, IdlePrepareRange::All),
            favorite(&missing, 2, IdlePrepareRange::All),
            favorite(&building, 3, IdlePrepareRange::All),
        ],
        ..Default::default()
    };
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(
            &settings,
            &f.dir.path().join("books"),
        ));
    f.put(&missing.join("photo.png"), NOW, 12, true);
    std::fs::create_dir_all(&building).unwrap();
    let built = f.image("building/photo.png", true);
    let (stamp, time) = metadata_stamp(&built).unwrap();
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &building).unwrap();
    save_stamp(&catalog, "photo.png", time, stamp.body_size, b"fixture");
    drop(catalog);
    let state_root = building.clone();
    f.work.context.list_state = Arc::new(move |path| {
        (
            if path == state_root {
                ListState::Building
            } else {
                ListState::Ready
            },
            false,
        )
    });
    f.reset();
    f.work.review.missing.insert(
        Uuid::from_u128(2),
        Missing {
            root: missing.clone(),
            retry_at: None,
        },
    );
    while matches!(f.work.review.stage, Stage::Counting(_)) {
        assert!(matches!(f.step(), Search::More));
    }
    assert_counts(&f, 2, (1, 0));
    assert_eq!(f.db.counts(Uuid::from_u128(3), KIND).unwrap(), None);
    let before = f.db.counts(Uuid::from_u128(2), KIND).unwrap();
    let added = write_source(&f.root, "new.png", true);
    deliver(&f, &[added]);
    let c = f.candidate();
    assert_eq!(c.favorite, Uuid::from_u128(1));
    f.create(c).unwrap();
    assert!(matches!(f.next(), Search::MissingDrive(_)));
    assert_eq!(f.db.counts(Uuid::from_u128(2), KIND).unwrap(), before);
    assert_eq!(
        f.work.progress().snapshot(KIND).unwrap().counts[&Uuid::from_u128(2)],
        before.unwrap()
    );
    assert_eq!(f.db.counts(Uuid::from_u128(3), KIND).unwrap(), None);
    assert!(
        !f.work
            .progress()
            .snapshot(KIND)
            .unwrap()
            .counts
            .contains_key(&Uuid::from_u128(3))
    );
}

#[test]
fn idle_prepare_build_end_recounts_manual_completion() {
    let mut f = Fixture::new();
    let other = f.image("other.png", true);
    let path = f.image("manual.png", true);
    let row = f
        .work
        .context
        .reader
        .by_key(&root_key(&path))
        .unwrap()
        .unwrap();
    f.db.skip(
        KIND,
        &Review::<Thumbnails>::stamp(&row).unwrap(),
        SkipReason::UnreadableImage,
    )
    .unwrap();
    // Give the skipped row the newer inventory signature so the build has already
    // passed it when the manual creator fills the catalog.
    let other_time = f
        .work
        .context
        .reader
        .by_key(&root_key(&other))
        .unwrap()
        .unwrap()
        .sig_mtime;
    let mut row = list_file(&path, other_time + 1, row.body_size.unwrap(), true);
    let (stamp, time) = metadata_stamp(&path).unwrap();
    row.body_mtime_ms = Some(stamp.body_mtime_ms);
    f.list.upsert_file(&row).unwrap();
    f.reset();
    let candidate = f.candidate();
    assert_eq!(candidate.row.key, root_key(&other));
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(&catalog, "manual.png", time, stamp.body_size, b"fixture");
    drop(catalog);
    f.work.discard_checks();
    let candidate = f.candidate();
    assert_eq!(candidate.row.key, root_key(&other));
    f.create(candidate).unwrap();
    assert!(matches!(f.next(), Search::Exhausted));
    assert_counts(&f, 1, (2, 2));
}

#[test]
fn idle_prepare_inventory_arrivals_survive_input_wait() {
    use crate::idle_prepare::owner::{Clock, IdlePrepareOwner, Status};
    use std::sync::atomic::{AtomicBool, Ordering};
    struct ActiveInput {
        active: AtomicBool,
        now: Instant,
    }
    impl Clock for ActiveInput {
        fn now(&self) -> Instant {
            self.now
        }
        fn wait_duration(&self, _: Instant, _: Instant) -> Duration {
            Duration::from_secs(3600)
        }
    }
    impl Conditions for ActiveInput {
        fn last_input_elapsed(&self) -> Option<Duration> {
            self.active
                .load(Ordering::Acquire)
                .then_some(Duration::ZERO)
        }
        fn power(&self) -> Power {
            Power::Ac
        }
        fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
        fn wall_ms(&self) -> i64 {
            NOW * 1000
        }
    }
    let mut f = Fixture::new();
    let old = f.image("old.png", true);
    let input = Arc::new(ActiveInput {
        active: AtomicBool::new(false),
        now: Instant::now(),
    });
    f.work.context.conditions = input.clone();
    let owner = IdlePrepareOwner::with_clock(
        Policy {
            enabled: true,
            ..Default::default()
        },
        &[KIND],
        input.clone(),
    );
    let inventory = f.work.context.inventory.clone();
    inventory.set_waker(Some(owner.inventory_waker()));
    let progress = f.work.progress();
    let data = f.dir.path().to_owned();
    drop(f.db);
    owner.start(f.work, data.clone()).unwrap();
    let exhausted = |status: &Status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::NoRemaining,
                ..
            }
        )
    };
    owner.wait_for_status_for_test(exhausted);
    let db = IdlePrepareDb::open(&data).unwrap();
    let id = Uuid::from_u128(1);
    let before = db.counts(id, KIND).unwrap().unwrap();
    assert_eq!((before.target, before.completed), (1, 1));
    input.active.store(true, Ordering::Release);
    let added = write_source(&f.root, "added.png", true);
    crate::file_list_supervisor::tests::deliver_changes_for_test(
        &f.list,
        &f.root,
        &[added],
        ReviewInventorySink(inventory.clone()),
    );
    owner.wait_for_status_for_test(|status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::NotIdle,
                ..
            }
        )
    });
    assert_eq!(db.counts(id, KIND).unwrap(), Some(before));
    assert_eq!(progress.snapshot(KIND).unwrap().counts[&id], before);
    // Another committed change while input still blocks work.
    let another = write_source(&f.root, "another.png", true);
    std::fs::remove_file(&old).unwrap();
    crate::file_list_supervisor::tests::deliver_changes_for_test(
        &f.list,
        &f.root,
        &[another, old],
        ReviewInventorySink(inventory.clone()),
    );
    assert_eq!(progress.snapshot(KIND).unwrap().counts[&id], before);
    input.active.store(false, Ordering::Release);
    owner.condition_waker()();
    owner.wait_for_status_for_test(|status| {
        exhausted(status) && progress.snapshot(KIND).unwrap().counts[&id].target == 2
    });
    let count = db.counts(id, KIND).unwrap().unwrap();
    assert_eq!((count.target, count.completed), (2, 2));
    assert_eq!(progress.snapshot(KIND).unwrap().counts[&id], count);
    owner.stop();
    owner.wait_for_status_for_test(|status| *status == Status::Stopped);
    inventory.set_waker(None);
}

#[test]
fn idle_prepare_partial_count_keeps_other_favorite_totals() {
    let mut f = Fixture::new();
    let other = f.root.join("inner");
    let settings = Settings {
        favorites: vec![
            favorite(&f.root, 1, IdlePrepareRange::All),
            favorite(&other, 2, IdlePrepareRange::All),
        ],
        ..Default::default()
    };
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(
            &settings,
            &f.dir.path().join("books"),
        ));
    f.image("outer.png", true);
    std::fs::create_dir_all(&other).unwrap();
    f.image("inner/one.png", true);
    f.reset();
    finish_thumbnails(&mut f);
    let previous = f.counts().unwrap();
    f.image("inner/two.png", true);
    f.work.review.missing.insert(
        Uuid::from_u128(2),
        Missing {
            root: other,
            retry_at: Some(f.work.context.now),
        },
    );
    assert!(matches!(f.step(), Search::More));
    assert_eq!(f.work.review.review_only, Some(Uuid::from_u128(2)));
    finish_thumbnails(&mut f);
    assert_counts(&f, 2, (2, 2));
    assert_eq!(f.counts(), Some(previous));
    assert_eq!(
        f.work.progress().snapshot(KIND).unwrap().counts[&Uuid::from_u128(1)],
        previous
    );
    let added = write_source(&f.root, "outer-two.png", true);
    deliver(&f, &[added]);
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (2, 2));
    assert_counts(&f, 2, (2, 2));
}

#[test]
fn idle_prepare_replaced_favorite_root_counts_both_favorites_in_one_folder() {
    let mut f = Fixture::new();
    let inner = f.root.join("album.png");
    std::fs::create_dir_all(&inner).unwrap();
    let settings = Settings {
        favorites: vec![
            favorite(&f.root, 1, IdlePrepareRange::All),
            favorite(&inner, 2, IdlePrepareRange::All),
        ],
        ..Default::default()
    };
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(
            &settings,
            &f.dir.path().join("books"),
        ));
    f.image("outer.png", true);
    f.image("album.png/inside.png", true);
    f.reset();
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1, 1));
    assert_counts(&f, 2, (1, 1));
    std::fs::remove_dir_all(&inner).unwrap();
    write_source(&f.root, "album.png", true);
    deliver(&f, &[inner]);
    let c = f.candidate();
    assert_eq!(c.favorite, Uuid::from_u128(2));
    assert_counts(&f, 1, (1, 1));
    assert_counts(&f, 2, (1, 0));
    f.create(c).unwrap();
    finish_thumbnails(&mut f);
    assert_counts(&f, 1, (1, 1));
    assert_counts(&f, 2, (1, 1));
    let folder = root_key(&f.root);
    assert_eq!(
        f.work.review.folder_counts[&(folder.clone(), Uuid::from_u128(1))],
        (1, 1)
    );
    assert_eq!(
        f.work.review.folder_counts[&(folder, Uuid::from_u128(2))],
        (1, 1)
    );
}

#[cfg(windows)]
#[test]
fn renamed_image_uses_current_catalog_spelling_and_requests_one_recheck() {
    let mut f = Fixture::new();
    let before = f.image("MixedPhoto.png", true);
    let after = f.root.join("MIXEDPHOTO.png");
    std::fs::rename(&before, &after).unwrap();
    let (stamp, mtime) = metadata_stamp(&after).unwrap();
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(
        &catalog,
        "MIXEDPHOTO.png",
        mtime,
        stamp.body_size,
        b"fixture",
    );
    drop(catalog);
    f.reset();
    let candidate = f.candidate();
    assert_eq!(candidate.row.real_name.as_deref(), Some("MixedPhoto.png"));
    f.work.review.backend.decode_hook = Some(Box::new(|_| {
        panic!("already cached under current spelling")
    }));
    f.work.review.backend.save_hook = Some(Box::new(|_, _| {
        panic!("must not overwrite current spelling")
    }));
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::AlreadyExists
    ));
    assert_eq!(
        f.requests.lock().unwrap().as_slice(),
        &[ExistingPathCasingCache::default().restore(&after).unwrap()]
    );
    assert!(f.work.review.recent.is_empty());
    f.assert_marker_empty();
}

#[test]
fn missing_image_is_rechecked_only_when_its_real_spelling_is_known() {
    for known in [false, true] {
        let mut f = Fixture::new();
        std::fs::create_dir_all(&f.root).unwrap();
        // A migrated row keeps only the comparison key. The inventory would
        // drop the row if that key's absence were reported to its writer.
        f.put(&f.root.join("Photo.png"), NOW, 23, known);
        f.reset();
        let candidate = f.candidate();
        assert_eq!(candidate.row.real_name.is_some(), known);
        assert!(matches!(
            f.create(candidate).unwrap(),
            CreateOutcome::Cancelled
        ));
        assert_eq!(f.requests.lock().unwrap().len(), usize::from(known));
        assert!(matches!(f.next(), Search::Exhausted));
    }
}

#[test]
fn inventory_real_folder_and_filename_are_used_for_metadata() {
    let mut f = Fixture::new();
    std::fs::create_dir_all(f.root.join("MixedFolder")).unwrap();
    let path = f.image("MixedFolder/MixedPhoto.png", true);
    f.reset();
    let candidate = f.candidate();
    assert_eq!(candidate.row.real_name.as_deref(), Some("MixedPhoto.png"));
    assert!(
        candidate
            .row
            .real_folder
            .as_ref()
            .unwrap()
            .ends_with("/MixedFolder")
    );
    assert_eq!(
        candidate
            .row
            .source_path()
            .to_string_lossy()
            .replace('\\', "/"),
        path.to_string_lossy().replace('\\', "/")
    );
    let expected = ExistingPathCasingCache::default()
        .restore(&path)
        .unwrap_or(path);
    f.work.review.backend.metadata_hook = Some(Box::new(move |observed| {
        assert_eq!(observed, expected.as_path())
    }));
    assert!(matches!(
        f.create(candidate).unwrap(),
        CreateOutcome::Created
    ));
    assert!(f.requests.lock().unwrap().is_empty());
}

#[test]
fn unreadable_catalog_is_local_to_its_folder_at_each_review_stage() {
    for mode in ["count", "build", "incremental", "before-create"] {
        let mut f = Fixture::new();
        if mode == "incremental" {
            f.reset();
            assert!(matches!(f.next(), Search::Exhausted));
        }
        let good = f.image("good.png", true);
        let (good_stamp, _) = metadata_stamp(&good).unwrap();
        let mut good_row = list_file(&good, NOW - 1, good_stamp.body_size, true);
        good_row.body_mtime_ms = Some(good_stamp.body_mtime_ms);
        f.list.upsert_file(&good_row).unwrap();
        let folder = f.root.join("fictional-bad-folder");
        std::fs::create_dir_all(&folder).unwrap();
        let bad = f.image("fictional-bad-folder/bad.png", true);
        let (stamp, _) = metadata_stamp(&bad).unwrap();
        let mut row = list_file(&bad, NOW, stamp.body_size, true);
        row.body_mtime_ms = Some(stamp.body_mtime_ms);
        f.list.upsert_file(&row).unwrap();
        let corrupt = db_path_for(&f.work.review.backend.cache_dir, &folder);
        let damage = || {
            std::fs::create_dir_all(corrupt.parent().unwrap()).unwrap();
            std::fs::write(&corrupt, b"fictional invalid SQLite catalog").unwrap();
        };
        match mode {
            "count" => {
                damage();
                f.reset();
            }
            "build" => {
                f.reset();
                while matches!(f.work.review.stage, Stage::Counting(_)) {
                    assert!(matches!(f.step(), Search::More));
                }
                damage();
            }
            "incremental" => {
                damage();
                f.notice(&bad, Scope::File);
                f.notice(&good, Scope::File);
            }
            "before-create" => {
                f.reset();
                let c = f.candidate();
                assert_eq!(c.row.key, root_key(&bad));
                damage();
                assert!(matches!(f.create(c).unwrap(), CreateOutcome::Cancelled));
            }
            _ => unreachable!(),
        }
        let c = f.candidate();
        assert_eq!(c.row.key, root_key(&good), "{mode}");
        assert!(matches!(f.create(c).unwrap(), CreateOutcome::Created));
        assert!(matches!(f.next(), Search::Exhausted), "{mode}");
        assert_eq!(f.work.review.backend.bad_catalogs.len(), 1);
        assert!(f.work.review.backend.bad_catalogs_reported);
        assert_eq!(
            std::fs::read(&corrupt).unwrap(),
            b"fictional invalid SQLite catalog"
        );
        assert_eq!(f.work.review.recent.len(), 1);
        if mode != "incremental" {
            assert_eq!(f.counts().map(|c| (c.target, c.completed)), Some((2, 1)));
        }
        f.assert_marker_empty();
    }
}

#[test]
fn corrupt_catalog_save_error_skips_folder_but_other_save_errors_still_stop() {
    for code in [
        rusqlite::ffi::SQLITE_CORRUPT,
        rusqlite::ffi::SQLITE_NOTADB,
        rusqlite::ffi::SQLITE_IOERR,
    ] {
        let mut f = Fixture::new();
        f.image("fictional-save.png", true);
        f.reset();
        let c = f.candidate();
        f.work.review.backend.save_hook = Some(Box::new(move |_, _| {
            Err(CacheThumbnailError::Save(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            )))
        }));
        let result = f.create(c);
        if code == rusqlite::ffi::SQLITE_IOERR {
            assert!(matches!(result, Err(Failure::Work(_))));
        } else {
            assert!(matches!(result, Ok(CreateOutcome::Cancelled)));
            assert!(matches!(f.next(), Search::Exhausted));
        }
        f.assert_marker_empty();
    }
}

const BENCH_MARKER: &str = "idle-prepare-fixture-v1.txt";

fn benchmark_folder(root: &Path, index: usize) -> PathBuf {
    root.join(format!("folder-{index:05}"))
}

fn benchmark_rows(index: usize) -> usize {
    match index % 100 {
        0..=69 => 20,
        70..=94 => 100,
        95..=98 => 300,
        _ => 1000,
    }
}

fn regular(path: &Path, directory: bool) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    assert!(
        !meta.file_type().is_symlink(),
        "fixture path is a link: {path:?}"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        assert_eq!(
            meta.file_attributes() & 0x400,
            0,
            "fixture path is a reparse point: {path:?}"
        );
    }
    assert!(
        if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        },
        "unexpected fixture path type: {path:?}"
    );
}

/// Validate every existing entry before opening any database. Only generated
/// catalogs, the explicit marker and SQLite's own sidecars are permitted.
fn validate_fixture(data: &Path, source: &Path, folders: usize) {
    let cache = data.join("cache");
    let mut expected = BTreeSet::new();
    for i in 0..folders {
        expected.insert(db_path_for(&cache, &benchmark_folder(source, i)));
    }
    let buckets = expected
        .iter()
        .map(|p| p.parent().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    for item in std::fs::read_dir(data).unwrap() {
        let path = item.unwrap().path();
        if path == cache {
            regular(&path, true);
            for bucket in std::fs::read_dir(&cache).unwrap() {
                let bucket = bucket.unwrap().path();
                assert!(
                    buckets.contains(&bucket),
                    "unexpected fixture directory {bucket:?}"
                );
                regular(&bucket, true);
                for item in std::fs::read_dir(&bucket).unwrap() {
                    let path = item.unwrap().path();
                    regular(&path, false);
                    if expected.contains(&path) {
                        seen.insert(path);
                    } else {
                        let name = path.to_string_lossy();
                        assert!(
                            ["-wal", "-shm", "-journal"].iter().any(|&suffix| name
                                .strip_suffix(suffix)
                                .is_some_and(|base| expected.contains(Path::new(base)))),
                            "unexpected fixture file {path:?}"
                        );
                    }
                }
            }
        } else {
            regular(&path, false);
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(
                [
                    BENCH_MARKER,
                    "file_list.db",
                    "file_list.db-wal",
                    "file_list.db-shm",
                    "file_list.db-journal"
                ]
                .contains(&name),
                "unexpected fixture file {path:?}"
            );
        }
    }
    assert_eq!(seen, expected, "fixture catalog set incomplete");
    regular(&data.join(BENCH_MARKER), false);
    regular(&data.join("file_list.db"), false);
    assert_eq!(
        std::fs::read_to_string(data.join(BENCH_MARKER)).unwrap(),
        format!("{folders}\n")
    );
}

#[test]
#[ignore = "explicit synthetic disk benchmark; create and measure in separate processes"]
fn idle_prepare_count_benchmark() {
    let input = PathBuf::from(
        std::env::var_os("MIV_IDLE_PREPARE_BENCH_DIR")
            .expect("explicit existing fixture directory required"),
    );
    let mode = std::env::var("MIV_IDLE_PREPARE_BENCH_MODE").expect("create or measure required");
    let folders = std::env::var("MIV_IDLE_PREPARE_BENCH_FOLDERS")
        .map_or(6900, |v| v.parse::<usize>().unwrap());
    assert!(folders > 0);
    let data = std::path::absolute(input).unwrap();
    regular(&data, true);
    let source = data.join("fictional-source"); // keys only; never create image files
    if mode == "create" {
        assert!(
            std::fs::read_dir(&data).unwrap().next().is_none(),
            "fixture directory must be empty"
        );
        let list = FileListDb::open_at(&data.join("file_list.db")).unwrap();
        let mut random = 0x1234_5678_9abc_def1_u64;
        let mut next_random = || {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random
        };
        for i in 0..folders {
            let folder = benchmark_folder(&source, i);
            let count = benchmark_rows(i);
            list.write(|tx| {
                for n in 0..count {
                    let path = folder.join(format!("image-{n:04}.png"));
                    put_file(tx, &list_file(&path, NOW, 12_345, true))?;
                }
                Ok(())
            })
            .unwrap();
            let catalog = CatalogDb::open(&data.join("cache"), &folder).unwrap();
            for n in 0..count {
                let length = 14 * 1024 + (next_random() as usize % (28 * 1024 + 1));
                let mut bytes = vec![0; length];
                for chunk in bytes.chunks_mut(8) {
                    chunk.copy_from_slice(&next_random().to_le_bytes()[..chunk.len()]);
                }
                save_stamp(&catalog, &format!("image-{n:04}.png"), NOW, 12_345, &bytes);
            }
        }
        drop(list);
        std::fs::write(data.join(BENCH_MARKER), format!("{folders}\n")).unwrap();
        return;
    }
    assert_eq!(mode, "measure");
    validate_fixture(&data, &source, folders);
    let mut work = make_work(
        &data,
        vec![favorite(&source, 1, IdlePrepareRange::All)],
        InventoryChanges::default(),
        Arc::new(|_| false),
    );
    // The generated dataset is read-only during measurement. Count writes
    // go to a disposable DB on the same drive, within the validated fixture.
    let bookkeeping = tempfile::tempdir_in(&data).unwrap();
    let mut db = IdlePrepareDb::open(bookkeeping.path()).unwrap();
    work.reset_plan(KindSet::all(), &mut db).unwrap();
    let started = Instant::now();
    let mut units = Vec::new();
    while matches!(work.review.stage, Stage::Counting(_)) {
        let unit = Instant::now();
        let result = work.find_step(KIND, &mut db).unwrap();
        assert!(matches!(result, Search::More | Search::Exhausted));
        units.push(unit.elapsed());
    }
    let elapsed = started.elapsed();
    units.sort_unstable();
    let middle = units.len() / 2;
    let median = if units.len() % 2 == 0 {
        units[middle - 1] + (units[middle] - units[middle - 1]) / 2
    } else {
        units[middle]
    };
    assert!(matches!(work.review.stage, Stage::Done));
    assert_eq!(work.review.backend.catalog_opens, folders);
    assert_eq!(work.source_reads(), 0);
    let count = db.counts(Uuid::from_u128(1), KIND).unwrap().unwrap();
    assert_eq!(count.completed, count.target);
    assert_eq!(
        count.target,
        (0..folders).map(benchmark_rows).sum::<usize>() as i64
    );
    println!(
        "count={elapsed:?}, catalog_opens={}, units={}, median={:?}, max={:?}",
        work.review.backend.catalog_opens,
        units.len(),
        median,
        units.last().unwrap()
    );
}

#[test]
fn deletion_admission_wins_over_decode_panic_and_corrupt_save() {
    for decode_panic in [true, false] {
        let mut f = Fixture::new();
        let path = f.image("fictional.png", true);
        f.reset();
        let candidate = f.candidate();
        let cache = f.work.review.backend.cache_dir.clone();
        if decode_panic {
            f.work.review.backend.decode_hook = Some(Box::new(move |_| {
                crate::catalog::delete_all_cache(&cache);
                panic!("fictional decode panic during clear");
            }));
        } else {
            f.work.review.backend.save_hook = Some(Box::new(move |_, _| {
                crate::catalog::delete_all_cache(&cache);
                Err(CacheThumbnailError::Save(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                    None,
                )))
            }));
        }
        let (stamp, _) = metadata_stamp(&path).unwrap();
        assert!(matches!(f.create(candidate), Ok(CreateOutcome::Cancelled)));
        assert!(!f.db.is_skipped(KIND, &stamp).unwrap());
        assert!(f.work.review.backend.bad_catalogs.is_empty());
        f.assert_marker_empty();
    }
}

#[test]
fn candidate_captured_before_completed_delete_cannot_adopt_new_epoch() {
    let mut f = Fixture::new();
    f.image("fictional.png", true);
    f.reset();
    let candidate = f.candidate();
    crate::catalog::delete_all_cache(&f.work.review.backend.cache_dir);
    assert!(matches!(f.create(candidate), Ok(CreateOutcome::Cancelled)));
    f.assert_marker_empty();
}

struct SecondBackend {
    complete: bool,
}
impl Backend for SecondBackend {
    type Admission = ();
    type Folder = ();
    fn targets<'a>(&self, settings: &'a SettingsSnapshot) -> &'a [Target] {
        &settings.targets
    }
    fn admission(&self) {}
    fn reset_review(&mut self) {}
    fn finish_review(&mut self) {}
    fn folder_failed(&self, _: &Path) -> bool {
        false
    }
    fn open_folder(&mut self, _: &Row, _: bool, _: &SettingsSnapshot) -> Result<Read<()>, Failure> {
        Ok(Read::Ready(()))
    }
    fn row_complete(&mut self, _: &mut (), _: &Row) -> Result<Read<bool>, Failure> {
        Ok(Read::Ready(self.complete))
    }
    fn check_rows(
        &mut self,
        rows: &[Row],
        _: &SettingsSnapshot,
    ) -> Result<Read<Vec<bool>>, Failure> {
        Ok(Read::Ready(vec![self.complete; rows.len()]))
    }
    fn create(
        &mut self,
        _: &Candidate<()>,
        _: Option<&Target>,
        _: &SharedSettings,
        _: &Admission,
        _: &Arc<dyn Conditions>,
        _: &mut IdlePrepareDb,
    ) -> Result<Creation, Failure> {
        Ok(Creation::Outcome(if self.complete {
            CreateOutcome::Created
        } else {
            CreateOutcome::Interrupted
        }))
    }
}

#[test]
fn interrupted_candidate_remains_in_review_and_incremental_work() {
    for source in [Source::Review, Source::Incremental] {
        let mut f = Fixture::new();
        let path = f.image("fictional.png", true);
        let context = &f.work.context;
        let mut review = Review::new(
            Kind::Thumbnail,
            SecondBackend { complete: false },
            context.shared_settings.latest(),
        );
        review
            .reset(context, context.shared_settings.latest(), &f.db)
            .unwrap();
        if source == Source::Incremental {
            review.stage = Stage::Done;
            review.pending.record(root_key(&path), Scope::File);
        }
        let next = |review: &mut Review<SecondBackend>, db: &mut IdlePrepareDb| {
            for _ in 0..20 {
                match review.find_step(context, db).unwrap() {
                    Search::Found(candidate) => return candidate,
                    Search::More => {}
                    other => panic!("expected candidate: {other:?}"),
                }
            }
            panic!("expected candidate");
        };
        let candidate = next(&mut review, &mut f.db);
        assert_eq!(candidate.source, source);
        assert_eq!(candidate.row.key, root_key(&path));
        assert!(matches!(
            review
                .create(context, candidate, &Admission::for_test(), &mut f.db)
                .unwrap(),
            CreateOutcome::Interrupted
        ));
        let again = next(&mut review, &mut f.db);
        assert_eq!(again.source, source);
        assert_eq!(again.row.key, root_key(&path));
        assert!(review.progress.lock().unwrap().mean_ms.is_none());
        assert_eq!(f.db.skipped_count().unwrap(), 0);
    }
}

#[test]
fn inventory_delivery_fans_out_paths_and_full_without_premature_counts() {
    let mut f = Fixture::new();
    let path = f.image("fictional.png", true);
    f.reset();
    let context = &mut f.work.context;
    let first = &mut f.work.review;
    let mut second = Review::new(
        Kind::AutoTag,
        SecondBackend { complete: false },
        context.shared_settings.latest(),
    );
    second
        .reset(context, context.shared_settings.latest(), &f.db)
        .unwrap();

    let key = root_key(&path);
    let mut changes = Changes::default();
    changes.record(key.clone(), Scope::File);
    context.inventory.publish(changes);
    distribute(
        &context.inventory,
        [&mut first.pending, &mut second.pending],
    );
    first.apply_changes(context, &f.db).unwrap();
    assert!(matches!(
        first.incremental_step(context, &f.db).unwrap(),
        Some(Search::More)
    ));
    assert_eq!(first.incremental.front().unwrap().row.key, key);
    assert!(context.inventory.take().is_empty());
    second.apply_changes(context, &f.db).unwrap();
    assert!(matches!(
        second.incremental_step(context, &f.db).unwrap(),
        Some(Search::More)
    ));
    assert_eq!(second.incremental.front().unwrap().row.key, key);
    // The initial notification now includes the existence check. Keep the row
    // incomplete until the delivery has been observed, then simulate its completion
    // before the Full review, which must still publish (1, 1).
    second.backend.complete = true;

    let id = Uuid::from_u128(1);
    let old = Counts {
        target: 99,
        completed: 98,
        counted_at_ms: 0,
    };
    f.db.save_counts(id, Kind::AutoTag, old).unwrap();
    second.progress.lock().unwrap().counts.insert(id, old);
    context.inventory.full_review();
    distribute(
        &context.inventory,
        [&mut first.pending, &mut second.pending],
    );
    first.apply_changes(context, &f.db).unwrap();
    assert!(context.inventory.take().is_empty());
    assert!(matches!(second.pending, Changes::Full));
    let partial = Counts {
        target: 3,
        completed: 2,
        counted_at_ms: 1,
    };
    for state in [ListState::Ready, ListState::Building] {
        context.list_state = Arc::new(move |_| (state, false));
        second.publish_counts(context, &f.db, id, partial).unwrap();
        second.record_completed(
            context,
            id,
            &root_key(&f.root),
            true,
            Duration::from_millis(1),
        );
        second.counts_dirty.insert(id);
        second.save_progress(context, &f.db).unwrap();
        assert_eq!(f.db.counts(id, Kind::AutoTag).unwrap(), Some(old));
        assert_eq!(second.progress.lock().unwrap().counts[&id], old);
    }
    context.list_state = Arc::new(|_| (ListState::Ready, false));
    let mut exhausted = false;
    for _ in 0..10 {
        if matches!(
            second.find_step(context, &mut f.db).unwrap(),
            Search::Exhausted
        ) {
            exhausted = true;
            break;
        }
    }
    assert!(exhausted);
    let new = f.db.counts(id, Kind::AutoTag).unwrap().unwrap();
    assert_eq!((new.target, new.completed), (1, 1));
    assert_eq!(second.progress.lock().unwrap().counts[&id], new);
}

#[test]
fn inventory_delivery_overflows_only_the_kind_that_has_not_consumed_paths() {
    let inventory = InventoryChanges::default();
    let mut first = Changes::default();
    let mut second = Changes::default();
    for batch in 0..2 {
        let mut changes = Changes::default();
        for i in 0..3000 {
            changes.record(format!("q:/fiction/{batch}/{i}.png"), Scope::File);
        }
        inventory.publish(changes);
        distribute(&inventory, [&mut first, &mut second]);
        assert!(matches!(std::mem::take(&mut first), Changes::Paths(paths) if paths.len() == 3000));
    }
    assert_eq!(second, Changes::Full);
}

#[test]
fn unreadable_auto_tag_store_stops_only_auto_tag_and_thumbnail_notifications_continue() {
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    use std::sync::mpsc;
    let mut f = Fixture::new();
    let old = f.image("old.png", true);
    let (stamp, time) = metadata_stamp(&old).unwrap();
    let catalog = CatalogDb::open(&f.work.review.backend.cache_dir, &f.root).unwrap();
    save_stamp(&catalog, "old.png", time, stamp.body_size, b"fixture");
    drop(catalog);
    let mut settings = (*f.work.context.shared_settings.latest()).clone();
    settings.auto_tag_targets = settings.targets.clone();
    f.work.context.shared_settings.replace(settings);
    std::fs::write(f.dir.path().join("tags.db"), b"fictional corrupted sqlite").unwrap();

    let (saved, created) = mpsc::channel();
    f.work.review.backend.save_hook = Some(Box::new(move |_, _| {
        saved.send(()).unwrap();
        Ok(())
    }));
    let owner = IdlePrepareOwner::new(
        Policy {
            enabled: true,
            wait_for_gpu: false,
            ..Default::default()
        },
        &[Kind::Thumbnail, Kind::AutoTag],
    );
    f.work.set_stopping(owner.stopping_flag());
    let inventory = f.work.context.inventory.clone();
    inventory.set_waker(Some(owner.inventory_waker()));
    drop(f.db);
    owner.start(f.work, f.dir.path().to_path_buf()).unwrap();
    let failed = |status: &Status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::Failed {
                    kind: Kind::AutoTag,
                    failure: Failure::Work(_)
                },
                ..
            }
        )
    };
    owner.wait_for_status_for_test(failed);

    let path = f.root.join("new.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([10, 20, 30]))
        .save(&path)
        .unwrap();
    let (stamp, time) = metadata_stamp(&path).unwrap();
    let mut row = list_file(&path, time, stamp.body_size, true);
    row.body_mtime_ms = Some(stamp.body_mtime_ms);
    f.list.upsert_file(&row).unwrap();
    let mut change = Changes::default();
    change.record(root_key(&path), Scope::File);
    inventory.publish(change);
    created.recv_timeout(Duration::from_secs(10)).unwrap();
    owner.wait_for_status_for_test(failed);
    owner.stop();
    inventory.set_waker(None);
}

#[test]
fn product_auto_tag_snapshot_counts_without_model_and_creates_after_reset() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut f = Fixture::new();
    f.image("fiction.png", true);
    let mut favorite = favorite(&f.root, 1, IdlePrepareRange::All);
    favorite.auto_index_thumbs = false;
    favorite.idle_prepare_auto_tags = true;
    let settings = Settings {
        favorites: vec![favorite],
        ..Default::default()
    };
    let snapshot = SettingsSnapshot::from_settings(&settings, &f.dir.path().join("books"));
    assert_eq!(snapshot.enabled_kinds(), &[Kind::AutoTag]);
    assert!(snapshot.caption_targets.is_empty());
    f.work.context.shared_settings.replace(snapshot);
    let available = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let (ready, probes) = (available.clone(), calls.clone());
    let model = f.dir.path().join("fictional.onnx");
    f.work
        .auto_tags
        .backend
        .install_fake_model_for_test(move |_| {
            probes.fetch_add(1, Ordering::SeqCst);
            ready.load(Ordering::Acquire).then(|| model.clone())
        });
    f.reset();
    let next = |f: &mut Fixture| {
        for _ in 0..20 {
            match f.work.find_step(Kind::AutoTag, &mut f.db).unwrap() {
                Search::Found(candidate) => return candidate,
                Search::More => {}
                other => panic!("expected AI candidate: {other:?}"),
            }
        }
        panic!("candidate expected");
    };
    let _candidate = next(&mut f);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let id = Uuid::from_u128(1);
    let count = f.work.progress().snapshot(Kind::AutoTag).unwrap().counts[&id];
    assert_eq!((count.target, count.completed), (1, 0));
    assert!(matches!(
        f.work
            .prepare(Kind::AutoTag, &Admission::for_test())
            .unwrap(),
        Preparation::Unavailable(crate::idle_prepare::decision::PreparationProblem::ModelMissing)
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.db.skipped_count().unwrap(), 0);

    available.store(true, Ordering::Release);
    // A rotation/tag edit or a full retry restarts the review without rereading the model.
    f.work
        .reset_plan(KindSet::one(Kind::AutoTag), &mut f.db)
        .unwrap();
    assert!(matches!(
        f.work
            .prepare(Kind::AutoTag, &Admission::for_test())
            .unwrap(),
        Preparation::Unavailable(_)
    ));
    f.work.reset_plan(KindSet::all(), &mut f.db).unwrap();
    assert!(matches!(
        f.work
            .prepare(Kind::AutoTag, &Admission::for_test())
            .unwrap(),
        Preparation::Unavailable(_)
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    f.work.discard_checks();
    f.work.forget_models(KindSet::one(Kind::AutoTag));
    f.work
        .reset_plan(KindSet::one(Kind::AutoTag), &mut f.db)
        .unwrap();
    let candidate = next(&mut f);
    assert_eq!(
        f.work
            .prepare(Kind::AutoTag, &Admission::for_test())
            .unwrap(),
        Preparation::Ready
    );
    assert!(matches!(
        f.work
            .create(Kind::AutoTag, candidate, &Admission::for_test(), &mut f.db)
            .unwrap(),
        CreateOutcome::Created
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        f.work.progress().snapshot(Kind::AutoTag).unwrap().counts[&id].completed,
        1
    );
    f.work.release_resources().unwrap();
    assert!(!f.dir.path().join("ai_caption.db").exists());
}

#[test]
fn model_missing_building_inventory_ready_notification_publishes_counts_without_gpu() {
    use crate::idle_prepare::gpu::{Counters, GpuGate, Sample};
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    struct NoGpu;
    impl Counters for NoGpu {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            panic!("model absent must precede GPU sampling")
        }
    }
    let mut f = Fixture::new();
    f.put(&f.root.join("fictional.png"), NOW, 42, true);
    let mut snapshot = (*f.work.context.shared_settings.latest()).clone();
    snapshot.auto_tag_targets = snapshot.targets.clone();
    snapshot.targets.clear();
    f.work.context.shared_settings.replace(snapshot);
    let inventory = f.work.context.inventory.clone();
    let changes = inventory.clone();
    f.work.context.list_state = Arc::new(move |path| {
        changes.list_state_and_full(Some(&root_key(path)), std::iter::empty())
    });
    let key = root_key(&f.root);
    inventory.set_list_state(&key, ListState::Building);
    f.work.gpu = GpuGate::new(Box::new(NoGpu));
    let progress = f.work.progress();
    let owner = IdlePrepareOwner::new(
        Policy {
            enabled: true,
            ..Default::default()
        },
        &[Kind::AutoTag],
    );
    f.work.set_stopping(owner.stopping_flag());
    inventory.set_waker(Some(owner.inventory_waker()));
    let data = f.dir.path().to_owned();
    drop(f.db);
    owner.start(f.work, data.clone()).unwrap();
    let missing = |status: &Status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::Unavailable {
                    kind: Kind::AutoTag,
                    reason: crate::idle_prepare::decision::PreparationProblem::ModelMissing
                },
                ..
            }
        )
    };
    owner.wait_for_status_for_test(missing);
    assert!(progress.snapshot(Kind::AutoTag).unwrap().counts.is_empty());
    let id = Uuid::from_u128(1);
    let db = IdlePrepareDb::open(&data).unwrap();
    assert_eq!(db.counts(id, Kind::AutoTag).unwrap(), None);
    let hold = owner.hold();
    // Ready and Full arrive through the same production notification path.
    inventory.set_list_state(&key, ListState::Ready);
    drop(hold);
    // The first wait may still be visible until the owner takes the notification.
    owner.wait_for_status_for_test(|status| {
        missing(status)
            && progress
                .snapshot(Kind::AutoTag)
                .unwrap()
                .counts
                .contains_key(&id)
    });
    let count = progress.snapshot(Kind::AutoTag).unwrap().counts[&id];
    assert_eq!((count.target, count.completed), (1, 0));
    assert_eq!(db.counts(id, Kind::AutoTag).unwrap(), Some(count));
    assert_eq!(db.skipped_count().unwrap(), 0);
    owner.stop();
    owner.wait_for_status_for_test(|status| *status == Status::Stopped);
    inventory.set_waker(None);
}

#[test]
fn auto_tag_counts_finish_with_busy_gpu_and_empty_review_never_samples() {
    use crate::idle_prepare::gpu::{Counters, GpuGate, Sample};
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct BusyGpu(Arc<AtomicUsize>);
    impl Counters for BusyGpu {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.0.fetch_add(1, Ordering::SeqCst);
            Sample::Valid {
                video_decode_busy: false,
                utilization: 99.0,
                memory: crate::idle_prepare::gpu::MemoryByKind::auto_tag(u64::MAX),
            }
        }
    }

    for has_image in [false, true] {
        let mut f = Fixture::new();
        let model = f.dir.path().join("fictional.onnx");
        f.work
            .auto_tags
            .backend
            .set_model_probe_for_test(move |_| Some(model.clone()));
        if has_image {
            f.put(&f.root.join("fictional.png"), NOW, 42, true);
        }
        let mut settings = (*f.work.context.shared_settings.latest()).clone();
        settings.auto_tag_targets = settings.targets.clone();
        f.work.context.shared_settings.replace(settings);
        let reads = Arc::new(AtomicUsize::new(0));
        f.work.gpu = GpuGate::new(Box::new(BusyGpu(reads.clone())));
        let progress = f.work.progress();
        let owner = IdlePrepareOwner::new(
            Policy {
                enabled: true,
                ..Default::default()
            },
            &[Kind::AutoTag],
        );
        f.work.set_stopping(owner.stopping_flag());
        drop(f.db);
        owner.start(f.work, f.dir.path().to_path_buf()).unwrap();
        let reason = if has_image {
            WaitReason::GpuBusy
        } else {
            WaitReason::NoRemaining
        };
        owner.wait_for_status_for_test(|status| {
            matches!(status, Status::Waiting { reason: current, .. } if current == &reason)
        });
        let counts = progress.snapshot(Kind::AutoTag).unwrap().counts[&Uuid::from_u128(1)];
        assert_eq!(counts.target, i64::from(has_image));
        assert_eq!(counts.completed, 0);
        assert_eq!(reads.load(Ordering::SeqCst), usize::from(has_image));
        owner.stop();
    }
}

fn enable_caption_only(f: &mut Fixture) {
    let mut target = favorite(&f.root, 1, IdlePrepareRange::All);
    target.auto_index_thumbs = false;
    target.idle_prepare_captions = true;
    let settings = Settings {
        favorites: vec![target],
        ..Default::default()
    };
    let snapshot = SettingsSnapshot::from_settings(&settings, &f.dir.path().join("books"));
    assert_eq!(snapshot.enabled_kinds(), &[Kind::Caption]);
    f.work.context.shared_settings.replace(snapshot);
}

#[test]
fn caption_hold_interrupts_each_stage_and_resumes_the_same_candidate() {
    use crate::ai_caption_db::CaptionDb;
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::channel;

    for stage in ["executable", "hello", "load", "decode", "reply"] {
        let mut f = Fixture::new();
        let path = f.image("fictional.png", true);
        enable_caption_only(&mut f);
        let (entered, at_stage) = channel();
        let (resume, continue_stage) = channel();
        let (process, process_rx) = channel();
        f.work.captions.backend.observe_process_for_test(process);
        let mut first = true;
        f.work.captions.backend.install_fake(move |current| {
            if first && current == stage {
                first = false;
                entered.send(()).unwrap();
                continue_stage
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
            }
        });
        let epoch = Arc::new(AtomicU64::new(0));
        f.work.set_derived_text_epoch(epoch.clone());
        let progress = f.work.progress();
        let owner = IdlePrepareOwner::new(
            Policy {
                enabled: true,
                wait_for_gpu: false,
                ..Default::default()
            },
            &[Kind::Caption],
        );
        let data = f.dir.path().to_owned();
        let saved = || {
            CaptionDb::open_read_only(data.join("ai_caption.db"))
                .unwrap()
                .and_then(|db| db.get(&path.to_string_lossy()).unwrap())
        };
        drop(f.db);
        owner.start(f.work, data.clone()).unwrap();
        at_stage.recv_timeout(Duration::from_secs(10)).unwrap();
        if stage == "reply" {
            let db = rusqlite::Connection::open_with_flags(
                data.join("idle_prepare.db"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            assert_eq!(
                db.query_row("SELECT count(*) FROM reading", [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        let hold = owner.hold();
        assert!(!hold.is_quiet());
        let (quiet, quiet_rx) = channel();
        hold.notify_when_quiet(move || quiet.send(()).unwrap());
        resume.send(()).unwrap();
        quiet_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if stage == "executable" {
            assert!(process_rx.try_recv().is_err());
        } else {
            use std::os::windows::io::AsRawHandle;
            use windows::Win32::{
                Foundation::{HANDLE, WAIT_OBJECT_0},
                System::Threading::WaitForSingleObject,
            };
            let process = process_rx.try_recv().unwrap();
            assert_eq!(
                unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) },
                WAIT_OBJECT_0
            );
        }
        assert!(saved().is_none(), "{stage}");
        assert_eq!(epoch.load(Ordering::Acquire), 0);
        drop(hold);
        owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::NoRemaining,
                    ..
                }
            )
        });
        assert!(saved().is_some(), "{stage}");
        assert_eq!(epoch.load(Ordering::Acquire), 1);
        let progress = progress.snapshot(Kind::Caption).unwrap();
        assert_eq!(progress.counts[&Uuid::from_u128(1)].completed, 1);
        assert!(!progress.unknown_completed);
        owner.stop();
        owner.wait_for_status_for_test(|status| *status == Status::Stopped);
    }
}

#[test]
fn caption_absent_model_counts_targets_without_opening_caption_db_or_gpu() {
    use crate::idle_prepare::decision::PreparationProblem;
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    struct NoGpu;
    impl super::super::gpu::Counters for NoGpu {
        fn sample(
            &mut self,
            _: Option<&crate::ai::vlm_worker::Adapter>,
        ) -> super::super::gpu::Sample {
            panic!("no GPU probe for an absent model");
        }
    }
    let mut f = Fixture::new();
    f.put(&f.root.join("fictional.png"), NOW, 12, true);
    enable_caption_only(&mut f);
    f.work.gpu = GpuGate::new(Box::new(NoGpu));
    let progress = f.work.progress();
    let owner = IdlePrepareOwner::new(
        Policy {
            enabled: true,
            ..Default::default()
        },
        &[Kind::Caption],
    );
    let data = f.dir.path().to_owned();
    drop(f.db);
    owner.start(f.work, data.clone()).unwrap();
    owner.wait_for_status_for_test(|status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::Unavailable {
                    kind: Kind::Caption,
                    reason: PreparationProblem::ModelMissing
                },
                ..
            }
        )
    });
    let progress = progress.snapshot(Kind::Caption).unwrap();
    assert!(progress.unknown_completed);
    assert_eq!(progress.counts[&Uuid::from_u128(1)].target, 1);
    assert!(!data.join("ai_caption.db").exists());
    owner.stop();
    owner.wait_for_status_for_test(|status| *status == Status::Stopped);
}

#[test]
fn caption_missing_model_finishes_pending_recounts_before_owner_sleeps() {
    use crate::idle_prepare::decision::{PreparationProblem, Remaining};
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct LimitedObservations(Arc<AtomicUsize>);
    impl Conditions for LimitedObservations {
        fn last_input_elapsed(&self) -> Option<Duration> {
            assert!(
                self.0.fetch_add(1, Ordering::SeqCst) < 64,
                "owner kept searching instead of sleeping"
            );
            None
        }
        fn power(&self) -> Power {
            Power::Ac
        }
        fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
        fn wall_ms(&self) -> i64 {
            NOW * 1000
        }
    }
    struct NoGpu;
    impl super::super::gpu::Counters for NoGpu {
        fn sample(
            &mut self,
            _: Option<&crate::ai::vlm_worker::Adapter>,
        ) -> super::super::gpu::Sample {
            panic!("no GPU probe for an absent model");
        }
    }

    for cached_missing in [false, true] {
        let mut f = Fixture::new();
        enable_caption_only(&mut f);
        if cached_missing {
            // First let the real owner discover that the model is missing.
            // The next notification then exercises the cached preparation result.
            f.put(&f.root.join("old.png"), NOW, 12, true);
        }
        f.work.gpu = GpuGate::new(Box::new(NoGpu));
        let observations = Arc::new(AtomicUsize::new(0));
        f.work.context.conditions = Arc::new(LimitedObservations(observations.clone()));
        let armed = Arc::new(AtomicBool::new(false));
        let pause = armed.clone();
        let (entered, recount_finished) = crossbeam_channel::bounded(1);
        let (release, resume) = crossbeam_channel::bounded(1);
        let inventory = f.work.context.inventory.clone();
        let changes = inventory.clone();
        f.work.context.list_state = Arc::new(move |path| {
            // publish_counts runs after the folder scan has released its reader.
            if pause.swap(false, Ordering::SeqCst) {
                entered.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            let (_, full) = changes.list_state_and_full(Some(&root_key(path)), std::iter::empty());
            (ListState::Ready, full)
        });
        let owner = IdlePrepareOwner::new(
            Policy {
                enabled: true,
                ..Default::default()
            },
            &[Kind::Caption],
        );
        f.work.set_stopping(owner.stopping_flag());
        inventory.set_waker(Some(owner.inventory_waker()));
        let progress = f.work.progress();
        let data = f.dir.path().to_owned();
        drop(f.db);
        owner.start(f.work, data.clone()).unwrap();
        let missing = |status: &Status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::Unavailable {
                        kind: Kind::Caption,
                        reason: PreparationProblem::ModelMissing
                    },
                    until: None,
                }
            )
        };
        owner.wait_for_status_for_test(|status| {
            if cached_missing {
                missing(status)
            } else {
                matches!(
                    status,
                    Status::Waiting {
                        reason: WaitReason::NoRemaining,
                        ..
                    }
                )
            }
        });

        let initial = if cached_missing { 1 } else { 0 };
        let id = Uuid::from_u128(1);
        assert_eq!(
            progress.snapshot(Kind::Caption).unwrap().counts[&id].target,
            initial
        );

        armed.store(true, Ordering::SeqCst);
        let a = f.root.join("a.png");
        f.list.upsert_file(&list_file(&a, NOW, 12, true)).unwrap();
        let mut notice = Changes::default();
        notice.record(root_key(&a), Scope::File);
        inventory.publish(notice);
        recount_finished
            .recv_timeout(Duration::from_secs(10))
            .unwrap();

        // A's folder has been counted. B arrives before its candidate is offered,
        // so the next Search distributes B but first returns A's retained candidate.
        let b = f.root.join("b.png");
        f.list.upsert_file(&list_file(&b, NOW, 12, true)).unwrap();
        let mut notice = Changes::default();
        notice.record(root_key(&b), Scope::File);
        inventory.publish(notice);
        release.send(()).unwrap();

        // No further wake: the worker must finish B before publishing the
        // terminal, untimed model-missing wait.
        owner.wait_for_status_for_test(missing);
        let caption = progress.snapshot(Kind::Caption).unwrap();
        assert_eq!(caption.counts[&id].target, initial + 2);
        assert_eq!(caption.counts[&id].completed, 0);
        assert!(caption.unknown_completed);
        let db = IdlePrepareDb::open(&data).unwrap();
        // Unknown completed counts are displayed in memory and are not persisted.
        assert_eq!(db.counts(id, Kind::Caption).unwrap(), None);
        let (_, kinds) = owner.status_and_kinds();
        assert_eq!(
            kinds
                .iter()
                .find(|kind| kind.kind == Kind::Caption)
                .unwrap()
                .remaining,
            Remaining::Unavailable(PreparationProblem::ModelMissing)
        );
        assert!(observations.load(Ordering::SeqCst) < 64);
        assert!(!data.join("ai_caption.db").exists());
        owner.stop();
        owner.wait_for_status_for_test(|status| *status == Status::Stopped);
        inventory.set_waker(None);
    }
}

#[test]
fn caption_writer_wait_is_interruptible_by_hold_or_input() {
    use crate::ai_caption_db::CaptionDb;
    use crate::idle_prepare::owner::{Clock, IdlePrepareOwner, Status};
    use std::sync::mpsc::channel;

    struct InputClock(Mutex<(Instant, Option<Instant>)>);
    impl Clock for InputClock {
        fn now(&self) -> Instant {
            self.0.lock().unwrap().0
        }
    }
    impl Conditions for InputClock {
        fn last_input_elapsed(&self) -> Option<Duration> {
            let state = self.0.lock().unwrap();
            state.1.map(|last| state.0.duration_since(last))
        }
        fn power(&self) -> Power {
            Power::Ac
        }
        fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
        fn wall_ms(&self) -> i64 {
            NOW * 1000
        }
    }

    for (input_only, writer_wait) in [(false, true), (true, true), (true, false)] {
        let mut f = Fixture::new();
        let path = f.image("fictional.png", true);
        enable_caption_only(&mut f);
        let clock = Arc::new(InputClock(Mutex::new((Instant::now(), None))));
        f.work.context.conditions = clock.clone();
        let (reply, reply_rx) = channel();
        let (resume, resume_rx) = channel();
        let (busy, busy_rx) = channel();
        let mut first = true;
        let input = clock.clone();
        let stage_to_block = if writer_wait { "reply" } else { "decode" };
        f.work.captions.backend.install_fake(move |stage| {
            if !writer_wait && stage == "reply" {
                assert!(
                    input
                        .last_input_elapsed()
                        .is_some_and(|elapsed| elapsed >= Duration::from_secs(180))
                );
            }
            if stage == stage_to_block && first {
                first = false;
                if writer_wait {
                    crate::ai_caption_db::notify_busy_for_test(busy.clone());
                }
                reply.send(()).unwrap();
                resume_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        });
        let owner = IdlePrepareOwner::with_clock(
            Policy {
                enabled: true,
                wait_for_gpu: false,
                ..Default::default()
            },
            &[Kind::Caption],
            clock.clone(),
        );
        let data = f.dir.path().to_owned();
        let db_path = data.join("ai_caption.db");
        drop(f.db);
        owner.start(f.work, data.clone()).unwrap();
        reply_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut writer = rusqlite::Connection::open(&db_path).unwrap();
        let tx = if writer_wait {
            Some(
                writer
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .unwrap(),
            )
        } else {
            None
        };
        if writer_wait {
            resume.send(()).unwrap();
            busy_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        let hold = if input_only {
            let mut state = clock.0.lock().unwrap();
            state.0 += Duration::from_secs(1);
            state.1 = Some(state.0);
            None
        } else {
            Some(owner.hold())
        };
        if !writer_wait {
            resume.send(()).unwrap();
        }
        owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::Held | WaitReason::NotIdle,
                    ..
                }
            )
        });
        assert!(
            CaptionDb::open_read_only(&db_path)
                .unwrap()
                .unwrap()
                .get(&path.to_string_lossy())
                .unwrap()
                .is_none()
        );
        if let Some(tx) = tx {
            tx.rollback().unwrap();
        }
        drop(hold);
        if input_only {
            clock.0.lock().unwrap().0 += Duration::from_secs(3600);
            owner.condition_waker()();
        }
        owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::NoRemaining,
                    ..
                }
            )
        });
        assert!(
            CaptionDb::open_read_only(&db_path)
                .unwrap()
                .unwrap()
                .get(&path.to_string_lossy())
                .unwrap()
                .is_some()
        );
        owner.stop();
        owner.wait_for_status_for_test(|status| *status == Status::Stopped);
    }
}

#[test]
fn product_caption_settings_create_disable_and_change_range() {
    let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut f = Fixture::new();
    let path = f.image("fiction.png", true);
    let (stamp, _) = metadata_stamp(&path).unwrap();
    let mut row = list_file(&path, NOW, stamp.body_size, true);
    row.body_mtime_ms = Some(stamp.body_mtime_ms);
    f.list.upsert_file(&row).unwrap();
    f.put(&f.root.join("old.png"), NOW - 90 * 86400, 10, true);
    let mut favorite = favorite(&f.root, 1, IdlePrepareRange::Days7);
    favorite.auto_index_thumbs = false;
    favorite.idle_prepare_captions = true;
    let mut settings = Settings {
        favorites: vec![favorite],
        ..Default::default()
    };
    let root = f.dir.path().join("books");
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(&settings, &root));
    f.work.captions.backend.install_fake(|_| {});
    let next = |f: &mut Fixture| {
        for _ in 0..100 {
            match f.work.find_step(Kind::Caption, &mut f.db).unwrap() {
                Search::More => {}
                result => return result,
            }
        }
        panic!("caption review did not finish")
    };
    f.reset();
    let Search::Found(candidate) = next(&mut f) else {
        panic!("recent image must be selected")
    };
    assert_eq!(
        f.work.progress().snapshot(Kind::Caption).unwrap().counts[&Uuid::from_u128(1)].target,
        1
    );
    assert!(matches!(
        f.work
            .create(Kind::Caption, candidate, &Admission::for_test(), &mut f.db)
            .unwrap(),
        CreateOutcome::Created
    ));
    f.work.release_resources().unwrap();
    assert!(matches!(next(&mut f), Search::Exhausted));
    settings.favorites[0].idle_prepare_range = IdlePrepareRange::All;
    f.work
        .context
        .shared_settings
        .replace(SettingsSnapshot::from_settings(&settings, &root));
    f.reset();
    assert!(matches!(next(&mut f), Search::Found(_)));
    assert_eq!(
        f.work.progress().snapshot(Kind::Caption).unwrap().counts[&Uuid::from_u128(1)].target,
        2
    );
    settings.favorites[0].idle_prepare_captions = false;
    let disabled = SettingsSnapshot::from_settings(&settings, &root);
    assert!(disabled.enabled_kinds().is_empty());
    f.work.context.shared_settings.replace(disabled);
    f.reset();
    assert!(matches!(next(&mut f), Search::Exhausted));
}

#[test]
fn caption_review_reuses_manual_signature_and_replaces_only_outdated_model() {
    use crate::ai_caption_db::{CaptionDb, CaptionResult, FileSignature, SaveRequest};
    let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut f = Fixture::new();
    let path = f.image("Fictional.PNG", true);
    enable_caption_only(&mut f);
    f.work.captions.backend.install_fake(|_| {});
    let db = CaptionDb::open_at(f.dir.path().join("ai_caption.db")).unwrap();
    let signature = FileSignature::from_metadata(&std::fs::metadata(&path).unwrap()).unwrap();
    let mut request = SaveRequest {
        item_path: path.clone(),
        signature_path: path.clone(),
        signature,
        rotation: crate::rotation_db::Rotation::None,
        cover_ref: String::new(),
        model_id: "fictional-model".into(),
        prompt_version: crate::ai::vlm_worker::PROMPT_VERSION,
        lang: "ja".into(),
        result: CaptionResult::Ok {
            caption: "fictional description".into(),
            text: String::new(),
            keywords: vec![],
        },
    };
    db.save(&request).unwrap();
    let original = db.get(&path.to_string_lossy()).unwrap().unwrap();
    let next = |f: &mut Fixture| {
        for _ in 0..100 {
            match f.work.find_step(Kind::Caption, &mut f.db).unwrap() {
                Search::More => {}
                result => return result,
            }
        }
        panic!("caption review did not finish");
    };
    f.reset();
    assert!(matches!(next(&mut f), Search::Exhausted));
    assert_eq!(
        db.get(&path.to_string_lossy()).unwrap().unwrap().rev,
        original.rev
    );
    // A migrated inventory row has only second precision.
    f.put(
        &path,
        signature.mtime_ms.div_euclid(1000),
        signature.size as i64,
        false,
    );
    f.reset();
    assert!(matches!(next(&mut f), Search::Exhausted));
    request.model_id = "fictional-old-model".into();
    db.save(&request).unwrap();
    f.reset();
    let Search::Found(candidate) = next(&mut f) else {
        panic!("old model must be replaced");
    };
    assert!(matches!(
        f.work
            .create(Kind::Caption, candidate, &Admission::for_test(), &mut f.db)
            .unwrap(),
        CreateOutcome::Created
    ));
    f.work.release_resources().unwrap();
    assert_eq!(
        db.get(&path.to_string_lossy()).unwrap().unwrap().model_id,
        "fictional-model"
    );
    // A review must not stat the image. Its inventory row and saved signature
    // still match even after the source disappears from the filesystem.
    std::fs::remove_file(&path).unwrap();
    f.reset();
    assert!(matches!(next(&mut f), Search::Exhausted));
    assert_eq!(
        f.work.progress().snapshot(Kind::Caption).unwrap().counts[&Uuid::from_u128(1)].completed,
        1
    );
}

#[test]
fn caption_failed_image_preserves_successful_old_model_row() {
    use crate::ai_caption_db::{CaptionDb, CaptionResult, FileSignature, SaveRequest};
    let _epochs = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for mode in [None, Some("image-failure-once"), Some("fatal")] {
        let mut f = Fixture::new();
        let path = f.image("fictional-broken.png", mode.is_some());
        enable_caption_only(&mut f);
        f.work.captions.backend.install_fake(|_| {});
        if let Some(mode) = mode {
            f.work.captions.backend.set_fake_mode(mode);
        }
        let db = CaptionDb::open_at(f.dir.path().join("ai_caption.db")).unwrap();
        let signature = FileSignature::from_metadata(&std::fs::metadata(&path).unwrap()).unwrap();
        db.save(&SaveRequest {
            item_path: path.clone(),
            signature_path: path.clone(),
            signature,
            rotation: crate::rotation_db::Rotation::None,
            cover_ref: String::new(),
            model_id: "fictional-old-model".into(),
            prompt_version: crate::ai::vlm_worker::PROMPT_VERSION,
            lang: "ja".into(),
            result: CaptionResult::Ok {
                caption: "fictional description".into(),
                text: String::new(),
                keywords: vec![],
            },
        })
        .unwrap();
        let original = db.get(&path.to_string_lossy()).unwrap().unwrap();
        f.reset();
        let candidate = loop {
            match f.work.find_step(Kind::Caption, &mut f.db).unwrap() {
                Search::Found(candidate) => break candidate,
                Search::More => {}
                other => panic!("expected outdated caption: {other:?}"),
            }
        };
        let result = f
            .work
            .create(Kind::Caption, candidate, &Admission::for_test(), &mut f.db);
        if mode == Some("fatal") {
            assert!(matches!(result, Err(Failure::Work(_))));
        } else {
            assert!(matches!(result, Ok(CreateOutcome::Unreadable(_))));
        }
        f.work.release_resources().unwrap();
        let saved = db.get(&path.to_string_lossy()).unwrap().unwrap();
        assert_eq!(saved.rev, original.rev);
        assert_eq!(saved.model_id, original.model_id);
        f.assert_marker_empty();
    }
}

#[test]
fn idle_prepare_all_kinds_cancel_io_wait_without_consuming_image() {
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    use crate::io_semaphore::IoPriority;
    use std::sync::mpsc::channel;
    for &kind in Kind::PRIORITY {
        let mut f = Fixture::new();
        let image = f.image("fiction.png", true);
        // A metadata read would request a recheck for this incomplete row.
        f.put(&image, NOW, 42, false);
        let mut target = favorite(&f.root, 1, IdlePrepareRange::All);
        target.auto_index_thumbs = kind == Kind::Thumbnail;
        target.idle_prepare_auto_tags = kind == Kind::AutoTag;
        target.idle_prepare_captions = kind == Kind::Caption;
        let io = Arc::new(GlobalIoSemaphore::new(1));
        let occupied = io.acquire(IoPriority::High);
        let data = f.dir.path().to_owned();
        let requests = f.requests.clone();
        let recorded = requests.clone();
        f.work = make_work_with_io(
            &data,
            vec![target],
            InventoryChanges::default(),
            Arc::new(move |path| {
                recorded.lock().unwrap().push(path);
                true
            }),
            io.clone(),
        );
        let model = data.join("fictional.onnx");
        f.work
            .auto_tags
            .backend
            .install_fake_model_for_test(move |_| Some(model.clone()));
        f.work.captions.backend.install_fake(|_| {});
        let progress = f.work.progress();
        let owner = IdlePrepareOwner::new(
            Policy {
                enabled: true,
                wait_for_gpu: false,
                ..Default::default()
            },
            &[kind],
        );
        f.work.set_stopping(owner.stopping_flag());
        drop(f.db);
        owner.start(f.work, data.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while io.waiting_for_test(IoPriority::Low) == 0 {
            assert!(Instant::now() < deadline, "IO wait missing for {kind:?}");
            std::thread::yield_now();
        }
        let hold = owner.hold();
        let (quiet, quiet_rx) = channel();
        hold.notify_when_quiet(move || quiet.send(()).unwrap());
        quiet_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(io.waiting_for_test(IoPriority::Low), 0);
        assert!(requests.lock().unwrap().is_empty());
        assert_eq!(
            progress.snapshot(kind).unwrap().counts[&Uuid::from_u128(1)].completed,
            0
        );
        assert!(!data.join("ai_caption.db").exists());
        drop(occupied);
        drop(hold);
        owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::NoRemaining,
                    ..
                }
            )
        });
        assert_eq!(
            progress.snapshot(kind).unwrap().counts[&Uuid::from_u128(1)].completed,
            1
        );
        owner.stop();
        owner.wait_for_status_for_test(|status| *status == Status::Stopped);
    }
}

#[test]
fn idle_prepare_caption_counts_finish_during_tag_gpu_wait() {
    use crate::idle_prepare::decision::Remaining;
    use crate::idle_prepare::gpu::{
        CounterFailure, Counters, FailureSite, GpuGate, MemoryByKind, Sample,
    };
    use crate::idle_prepare::owner::{IdlePrepareOwner, Status};
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Blocked {
        unavailable: bool,
        reads: Arc<AtomicUsize>,
    }
    impl Counters for Blocked {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            let reads = self.reads.fetch_add(1, Ordering::SeqCst);
            if self.unavailable {
                Sample::Unavailable(CounterFailure {
                    site: FailureSite::Collect,
                    code: 1,
                })
            } else {
                assert_eq!(reads, 0, "unexpected repeated sample");
                Sample::Valid {
                    utilization: 99.0,
                    video_decode_busy: false,
                    memory: MemoryByKind::auto_tag(u64::MAX).with_caption(u64::MAX),
                }
            }
        }
    }
    for (unavailable, missing) in [(false, false), (true, false), (false, true)] {
        let mut f = Fixture::new();
        f.put(&f.root.join("fictional.png"), NOW, 42, true);
        let mut snapshot = (*f.work.context.shared_settings.latest()).clone();
        snapshot.auto_tag_targets = snapshot.targets.clone();
        snapshot.caption_targets = snapshot.targets.clone();
        snapshot.targets.clear();
        f.work.context.shared_settings.replace(snapshot);
        let model = f.dir.path().join("fictional.onnx");
        f.work
            .auto_tags
            .backend
            .set_model_probe_for_test(move |_| Some(model.clone()));
        if !missing {
            f.work
                .captions
                .backend
                .install_fake(|_| panic!("no caption inference while GPU blocked"));
        }
        let reads = Arc::new(AtomicUsize::new(0));
        f.work.gpu = GpuGate::new(Box::new(Blocked {
            unavailable,
            reads: reads.clone(),
        }));
        let progress = f.work.progress();
        let owner = IdlePrepareOwner::new(
            Policy {
                enabled: true,
                ..Default::default()
            },
            &[Kind::AutoTag, Kind::Caption],
        );
        drop(f.db);
        owner.start(f.work, f.dir.path().to_path_buf()).unwrap();
        owner.wait_for_status_for_test(|status| match status {
            Status::Waiting { reason, .. } if unavailable => *reason == WaitReason::GpuMeasuring,
            Status::Waiting { reason, .. } => {
                matches!(reason, WaitReason::GpuBusy | WaitReason::GpuUnavailable)
            }
            _ => false,
        });
        let caption = progress.snapshot(Kind::Caption).unwrap();
        assert_eq!(caption.counts[&Uuid::from_u128(1)].target, 1);
        assert_eq!(caption.counts[&Uuid::from_u128(1)].completed, 0);
        assert_eq!(caption.unknown_completed, missing);
        let (_, kinds) = owner.status_and_kinds();
        assert_eq!(
            kinds
                .iter()
                .find(|kind| kind.kind == Kind::Caption)
                .unwrap()
                .remaining,
            if missing {
                Remaining::Unavailable(super::super::decision::PreparationProblem::ModelMissing)
            } else {
                Remaining::Yes
            }
        );
        if !unavailable {
            assert_eq!(reads.load(Ordering::SeqCst), 1);
        }
        owner.stop();
        owner.wait_for_status_for_test(|status| *status == Status::Stopped);
    }
}

#[test]
fn caption_input_during_gpu_sample_or_disk_observation_prevents_child_launch() {
    use crate::ai_caption_db::CaptionDb;
    use crate::idle_prepare::gpu::{Counters, GpuGate, MemoryByKind, Sample};
    use crate::idle_prepare::owner::{Clock, IdlePrepareOwner, Status};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;
    struct InputClock {
        times: Mutex<(Instant, Option<Instant>)>,
        disk_input: AtomicBool,
    }
    impl InputClock {
        fn input(&self) {
            let mut times = self.times.lock().unwrap();
            times.0 += Duration::from_secs(1);
            times.1 = Some(times.0);
        }
    }
    impl Clock for InputClock {
        fn now(&self) -> Instant {
            self.times.lock().unwrap().0
        }
        fn wait_duration(&self, _: Instant, _: Instant) -> Duration {
            Duration::from_secs(3600)
        }
    }
    impl Conditions for InputClock {
        fn last_input_elapsed(&self) -> Option<Duration> {
            let times = self.times.lock().unwrap();
            times.1.map(|last| times.0.duration_since(last))
        }
        fn power(&self) -> Power {
            Power::Ac
        }
        fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
            if self.disk_input.swap(false, Ordering::SeqCst) {
                self.input();
            }
            Ok(u64::MAX)
        }
        fn wall_ms(&self) -> i64 {
            NOW * 1000
        }
    }
    struct Low {
        clock: Arc<InputClock>,
        disk: bool,
        samples: usize,
    }
    impl Counters for Low {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            self.samples += 1;
            if self.samples == 2 && !self.disk {
                self.clock.input();
            }
            Sample::Valid {
                utilization: 0.0,
                video_decode_busy: false,
                memory: MemoryByKind::auto_tag(u64::MAX).with_caption(u64::MAX),
            }
        }
    }
    for disk in [false, true] {
        let mut f = Fixture::new();
        let path = f.image("fiction.png", true);
        enable_caption_only(&mut f);
        let clock = Arc::new(InputClock {
            times: Mutex::new((Instant::now(), None)),
            disk_input: AtomicBool::new(false),
        });
        f.work.context.conditions = clock.clone();
        f.work.gpu = GpuGate::new(Box::new(Low {
            clock: clock.clone(),
            disk,
            samples: 0,
        }));
        f.work.captions.backend.install_fake(|_| {});
        let (process, process_rx) = channel();
        f.work.captions.backend.observe_process_for_test(process);
        let owner = IdlePrepareOwner::with_clock(
            Policy {
                enabled: true,
                ..Default::default()
            },
            &[Kind::Caption],
            clock.clone(),
        );
        let data = f.dir.path().to_owned();
        let saved = || {
            CaptionDb::open_read_only(data.join("ai_caption.db"))
                .unwrap()
                .and_then(|db| db.get(&path.to_string_lossy()).unwrap())
        };
        let advance = |reason: WaitReason| {
            owner.wait_for_status_for_test(|status| matches!(status, Status::Waiting { reason: current, .. } if *current == reason));
            let Status::Waiting {
                until: Some(until), ..
            } = owner.status()
            else {
                panic!("expected deadline")
            };
            clock.times.lock().unwrap().0 = until;
            owner.condition_waker()();
        };
        drop(f.db);
        owner.start(f.work, data.clone()).unwrap();
        owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::GpuMeasuring,
                    ..
                }
            )
        });
        if disk {
            clock.disk_input.store(true, Ordering::SeqCst);
        }
        advance(WaitReason::GpuMeasuring);
        owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::NotIdle,
                    ..
                }
            )
        });
        assert!(process_rx.try_recv().is_err());
        assert!(saved().is_none());
        advance(WaitReason::NotIdle);
        advance(WaitReason::GpuMeasuring);
        owner.wait_for_status_for_test(|status| {
            matches!(
                status,
                Status::Waiting {
                    reason: WaitReason::NoRemaining,
                    ..
                }
            )
        });
        assert!(process_rx.try_recv().is_ok());
        assert!(saved().is_some());
        owner.stop();
        owner.wait_for_status_for_test(|status| *status == Status::Stopped);
    }
}

#[test]
fn caption_last_image_removed_during_decode_waits_for_missing_drive() {
    let mut f = Fixture::new();
    let path = f.image("fiction.png", true);
    let root = f.root.clone();
    enable_caption_only(&mut f);
    f.work.captions.backend.install_fake(move |stage| {
        if stage == "decode" {
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_dir(&root).unwrap();
        }
    });
    f.reset();
    let next = |f: &mut Fixture| {
        for _ in 0..100 {
            match f.work.find_step(Kind::Caption, &mut f.db).unwrap() {
                Search::More => {}
                result => return result,
            }
        }
        panic!("caption review did not complete")
    };
    let Search::Found(candidate) = next(&mut f) else {
        panic!("expected caption candidate")
    };
    assert!(matches!(
        f.work
            .create(Kind::Caption, candidate, &Admission::for_test(), &mut f.db)
            .unwrap(),
        CreateOutcome::Cancelled
    ));
    assert!(matches!(next(&mut f), Search::MissingDrive(root) if root == f.root));
    assert_eq!(f.db.skipped_count().unwrap(), 0);
}

#[test]
fn cpu_auto_tags_keep_the_caption_gpu_wait_without_sampling() {
    use crate::idle_prepare::gpu::{Counters, GpuGate, Sample};
    struct Unread;
    impl Counters for Unread {
        fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
            panic!("CPU auto tags must not sample the GPU")
        }
    }
    let mut f = Fixture::new();
    // The fake runtime reports the CPU backend.
    f.work
        .auto_tags
        .backend
        .install_fake_model_for_test(|_| None);
    f.work.gpu = GpuGate::new(Box::new(Unread));
    let now = Instant::now();
    let until = now + Duration::from_secs(5);
    let previous = GpuWait {
        common: Some((WaitReason::GpuBusy, until)),
        ..GpuWait::default()
    };
    let both = KindSet::one(Kind::AutoTag).union(KindSet::one(Kind::Caption));
    let wait = f
        .work
        .gpu_condition(now, Kind::AutoTag, None, both, &previous);
    assert_eq!(wait.for_kind(Kind::AutoTag), None);
    assert_eq!(
        wait.for_kind(Kind::Caption),
        Some((WaitReason::GpuBusy, until))
    );
}
