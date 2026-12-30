//! Main-listing automatic tags. The caller enforces the Main context boundary.
//!
//! A single lazy worker owns all database reads. Replacing the last request
//! drops its receiver, so an earlier request cannot publish into a newer list.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use crate::auto_tags::{AutoTagRatings, AutoTagReadContext};
use crate::tags_db::TagsDb;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ListingStamp {
    pub generation: u64,
    pub items_len: usize,
    pub settings_version: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ListingRow {
    pub ratings: AutoTagRatings,
    pub tags: BTreeSet<String>,
}

type Rows = HashMap<String, Option<ListingRow>>;
type ReadResult = Result<Rows, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RequestIdentity {
    number: u64,
    stamp: ListingStamp,
}

struct LastRequest {
    identity: RequestIdentity,
    // None means completed or failed to submit, never an automatic retry.
    response: Option<mpsc::Receiver<ReadResult>>,
    repaint_on_completion: Arc<AtomicBool>,
}

struct ListingTable {
    generation: u64,
    settings_version: u64,
    rows: Rows,
}

struct ReadRequest {
    path: PathBuf,
    keys: Arc<Vec<String>>,
    context: Arc<AutoTagReadContext>,
    settings_version: u64,
    response: mpsc::Sender<ReadResult>,
    repaint: egui::Context,
    repaint_on_completion: Arc<AtomicBool>,
}

#[derive(Default)]
pub(crate) struct AutoTagListing {
    worker: Option<mpsc::Sender<ReadRequest>>,
    next_request: u64,
    last_request: Option<LastRequest>,
    table: Option<ListingTable>,
}

impl AutoTagListing {
    pub(crate) fn requested_stamp(&self) -> Option<ListingStamp> {
        self.last_request.as_ref().map(|last| last.identity.stamp)
    }

    pub(crate) fn needs_request(&self, stamp: ListingStamp) -> bool {
        self.requested_stamp() != Some(stamp)
    }

    pub(crate) fn reading(&self, stamp: ListingStamp) -> bool {
        self.last_request
            .as_ref()
            .is_some_and(|last| last.identity.stamp == stamp && last.response.is_some())
    }

    /// Promote an in-flight quiet read when a manual change needs its completion.
    /// The caller does this before polling the response. If the worker has
    /// already checked the flag, its response is already available to that poll.
    pub(crate) fn wake_on_completion(&self, stamp: ListingStamp) {
        if let Some(last) = &self.last_request
            && last.identity.stamp == stamp
            && last.response.is_some()
        {
            last.repaint_on_completion.store(true, Ordering::SeqCst);
        }
    }

    /// Callers must not request a refresh while the same stamp is being read.
    /// A refresh retains known rows (including known missing records).
    pub(crate) fn request(
        &mut self,
        ctx: &egui::Context,
        db_path: PathBuf,
        stamp: ListingStamp,
        keys: Arc<Vec<String>>,
        context: Arc<AutoTagReadContext>,
        repaint_on_completion: bool,
    ) -> Result<(), String> {
        let response = self.begin_request(stamp);
        let wake = self
            .last_request
            .as_ref()
            .unwrap()
            .repaint_on_completion
            .clone();
        wake.store(repaint_on_completion, Ordering::SeqCst);
        if self.worker.is_none() {
            match spawn_worker(read_request, || {}) {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    return self.submission_failed(format!("auto_tag listing worker: {error}"));
                }
            }
        }
        let request = ReadRequest {
            path: db_path,
            keys,
            context,
            settings_version: stamp.settings_version,
            response,
            repaint: ctx.clone(),
            repaint_on_completion: wake,
        };
        if self.worker.as_ref().unwrap().send(request).is_err() {
            self.worker = None;
            return self.submission_failed("auto_tag listing worker disconnected".into());
        }
        Ok(())
    }

    fn begin_request(&mut self, stamp: ListingStamp) -> mpsc::Sender<ReadResult> {
        if self.table.as_ref().is_some_and(|table| {
            table.generation != stamp.generation || table.settings_version != stamp.settings_version
        }) {
            self.table = None;
        }
        self.next_request = self.next_request.wrapping_add(1);
        let (response, receiver) = mpsc::channel();
        self.last_request = Some(LastRequest {
            identity: RequestIdentity {
                number: self.next_request,
                stamp,
            },
            response: Some(receiver),
            repaint_on_completion: Arc::new(AtomicBool::new(false)),
        });
        response
    }

    fn submission_failed(&mut self, error: String) -> Result<(), String> {
        if let Some(last) = &mut self.last_request {
            last.response = None;
        }
        crate::logger::log(&error);
        Err(error)
    }

    /// Outer None is pending/unknown; Some(None) is a confirmed missing record.
    pub(crate) fn row(&self, generation: u64, key: &str) -> Option<&Option<ListingRow>> {
        self.table
            .as_ref()
            .filter(|table| table.generation == generation)?
            .rows
            .get(key)
    }

    /// Only the final request's receiver is retained. Its captured identity is
    /// checked against the current generation, item count and display version.
    /// The caller rebuilds visible indices once when the first return is true.
    pub(crate) fn poll(&mut self, current: ListingStamp) -> (bool, Option<String>) {
        let Some(last) = &mut self.last_request else {
            return (false, None);
        };
        let Some(receiver) = &last.response else {
            return (false, None);
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return (false, None),
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("auto_tag listing worker disconnected".into())
            }
        };
        last.response = None;
        if last.identity.number != self.next_request || last.identity.stamp != current {
            return (false, None);
        }
        match result {
            Ok(rows) => {
                let started = crate::perf::is_enabled().then(std::time::Instant::now);
                let row_count = rows.len();
                self.table = Some(ListingTable {
                    generation: current.generation,
                    settings_version: current.settings_version,
                    rows,
                });
                if let Some(started) = started {
                    crate::perf::event(
                        "auto_tag_listing",
                        "table_swap",
                        None,
                        self.next_request,
                        &[
                            ("rows", serde_json::Value::from(row_count)),
                            (
                                "elapsed_ms",
                                serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                            ),
                        ],
                    );
                }
                (true, None)
            }
            Err(error) => {
                crate::logger::log(&error);
                (false, Some(error))
            }
        }
    }

    /// End the listing/request lifetime without joining or restarting a worker.
    /// A later explicit request can reuse the same single reader thread.
    pub(crate) fn clear(&mut self) {
        self.last_request = None;
        self.table = None;
    }

    #[cfg(test)]
    pub(crate) fn request_number_for_test(&self) -> u64 {
        self.next_request
    }

    /// Hold submitted work without a thread or database I/O. Each call takes
    /// the next request's reply port, so tests can finish reads deterministically.
    #[cfg(test)]
    pub(crate) fn intercept_requests_for_test(
        &mut self,
    ) -> Box<dyn Fn() -> mpsc::Sender<ReadResult>> {
        let (sender, requests) = mpsc::channel::<ReadRequest>();
        self.worker = Some(sender);
        Box::new(move || {
            requests
                .try_recv()
                .expect("expected listing request")
                .response
        })
    }

    /// Exercise the real reader and completion publication, with channel hooks
    /// to control the start of a read and observe its completed notification.
    #[cfg(test)]
    pub(crate) fn run_worker_for_test(
        &mut self,
        mut before: impl FnMut() + Send + 'static,
        after: impl FnMut() + Send + 'static,
    ) {
        self.worker = Some(
            spawn_worker(
                move |request| {
                    before();
                    read_request(request)
                },
                after,
            )
            .unwrap(),
        );
    }

    #[cfg(test)]
    pub(crate) fn seed_for_test(&mut self, stamp: ListingStamp, rows: Rows) {
        let _ = self.begin_request(stamp);
        self.last_request.as_mut().unwrap().response = None;
        self.table = Some(ListingTable {
            generation: stamp.generation,
            settings_version: stamp.settings_version,
            rows,
        });
    }

    /// Superseding this test request disconnects its sender, just like a real
    /// worker's reply. Tests sending a stale result should ignore that error.
    #[cfg(test)]
    pub(crate) fn controlled_request_for_test(
        &mut self,
        stamp: ListingStamp,
    ) -> mpsc::Sender<ReadResult> {
        self.begin_request(stamp)
    }
}

fn spawn_worker(
    mut read: impl FnMut(&ReadRequest) -> ReadResult + Send + 'static,
    mut after_read: impl FnMut() + Send + 'static,
) -> std::io::Result<mpsc::Sender<ReadRequest>> {
    let (sender, requests) = mpsc::channel::<ReadRequest>();
    std::thread::Builder::new()
        .name("auto-tag-listing".into())
        .spawn(move || {
            while let Ok(mut request) = requests.recv() {
                // Only the newest queued listing can still have a receiver.
                while let Ok(newer) = requests.try_recv() {
                    request = newer;
                }
                let result = read(&request);
                let _ = request.response.send(result);
                // For ordinary reads, wake Main on success and failure even
                // if the request originated from another egui viewport.
                // Quiet reads leave the result for the next normal frame.
                if request.repaint_on_completion.load(Ordering::SeqCst) {
                    request.repaint.request_repaint_of(egui::ViewportId::ROOT);
                }
                after_read();
            }
        })?;
    Ok(sender)
}

fn read_request(request: &ReadRequest) -> ReadResult {
    if request.context.settings_version != request.settings_version {
        return Err("auto_tag listing display settings version mismatch".into());
    }
    read_rows(&request.path, &request.keys, &request.context)
}

/// Called exclusively by the reader worker. Opening a readonly connection and
/// checking for an absent database must never happen on the UI thread.
fn read_rows(path: &Path, keys: &[String], context: &AutoTagReadContext) -> ReadResult {
    let mut rows: Rows = keys.iter().cloned().map(|key| (key, None)).collect();
    match std::fs::metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(rows),
        Err(error) => return Err(format!("auto_tag listing database: {error}")),
        Ok(_) => {}
    }
    let database = TagsDb::open_readonly(path)
        .map_err(|error| format!("auto_tag listing database: {error}"))?;
    let found = crate::auto_tags::read_items_bulk(database.connection(), keys, context)
        .map_err(|error| format!("auto_tag listing read: {error}"))?;
    for (key, item) in found {
        rows.insert(
            key,
            Some(ListingRow {
                ratings: item.ratings,
                tags: item.tags.into_iter().map(|tag| tag.tag).collect(),
            }),
        );
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn stamp() -> ListingStamp {
        ListingStamp {
            generation: 10,
            items_len: 2,
            settings_version: 0,
        }
    }

    fn row() -> ListingRow {
        ListingRow {
            ratings: AutoTagRatings {
                general: 0.8,
                ..Default::default()
            },
            tags: BTreeSet::from(["long_hair".into()]),
        }
    }

    fn context() -> Arc<AutoTagReadContext> {
        Arc::new(AutoTagReadContext::new(
            crate::auto_tags::AutoTagReadPolicy::default(),
            Arc::new(
                crate::tag_dictionary::TagDictionary::from_json(
                    br#"{"format":1,"vocab":"test@1","entries":{}}"#,
                    None,
                    0,
                )
                .unwrap(),
            ),
        ))
    }

    #[test]
    fn pending_and_confirmed_missing_are_distinct() {
        let mut listing = AutoTagListing::default();
        assert!(listing.needs_request(stamp()));
        let reply = listing.controlled_request_for_test(stamp());
        assert!(!listing.needs_request(stamp()));
        assert_eq!(listing.row(10, "missing"), None);
        assert_eq!(listing.poll(stamp()), (false, None));
        reply
            .send(Ok(HashMap::from([("missing".into(), None)])))
            .unwrap();
        assert_eq!(listing.poll(stamp()), (true, None));
        assert_eq!(listing.row(10, "missing"), Some(&None));
        assert_eq!(listing.row(10, "not_requested"), None);
        assert_eq!(listing.poll(stamp()), (false, None));
    }

    #[test]
    fn refresh_and_growth_keep_both_existing_and_missing_rows() {
        let mut listing = AutoTagListing::default();
        listing.seed_for_test(
            stamp(),
            HashMap::from([("known".into(), Some(row())), ("missing".into(), None)]),
        );
        let _refresh = listing.controlled_request_for_test(stamp());
        assert_eq!(listing.row(10, "known"), Some(&Some(row())));
        assert_eq!(listing.row(10, "missing"), Some(&None));
        let grown = ListingStamp {
            items_len: 3,
            ..stamp()
        };
        assert!(listing.needs_request(grown));
        let reply = listing.controlled_request_for_test(grown);
        assert_eq!(listing.row(10, "known"), Some(&Some(row())));
        assert_eq!(listing.row(10, "missing"), Some(&None));
        assert_eq!(listing.row(10, "added"), None);
        reply
            .send(Ok(HashMap::from([
                ("known".into(), Some(row())),
                ("missing".into(), None),
                ("added".into(), None),
            ])))
            .unwrap();
        assert_eq!(listing.poll(grown), (true, None));
        assert_eq!(listing.row(10, "added"), Some(&None));
    }

    #[test]
    fn new_generation_or_display_version_drops_previous_table() {
        for changed in [
            ListingStamp {
                generation: 11,
                ..stamp()
            },
            ListingStamp {
                settings_version: 1,
                ..stamp()
            },
        ] {
            let mut listing = AutoTagListing::default();
            listing.seed_for_test(stamp(), HashMap::from([("known".into(), Some(row()))]));
            assert_eq!(listing.row(11, "known"), None);
            let _reply = listing.controlled_request_for_test(changed);
            assert_eq!(listing.row(10, "known"), None);
            assert_eq!(listing.row(changed.generation, "known"), None);
        }
    }

    #[test]
    fn stale_generation_item_count_and_settings_results_are_discarded() {
        for current in [
            ListingStamp {
                generation: 11,
                ..stamp()
            },
            ListingStamp {
                items_len: 3,
                ..stamp()
            },
            ListingStamp {
                settings_version: 1,
                ..stamp()
            },
        ] {
            let mut listing = AutoTagListing::default();
            let reply = listing.controlled_request_for_test(stamp());
            reply
                .send(Ok(HashMap::from([("old".into(), Some(row()))])))
                .unwrap();
            assert_eq!(listing.poll(current), (false, None));
            assert_eq!(listing.row(current.generation, "old"), None);
            assert!(listing.needs_request(current));
        }
    }

    #[test]
    fn newer_request_number_and_clear_end_previous_result_lifetime() {
        let mut listing = AutoTagListing::default();
        let old = listing.controlled_request_for_test(stamp());
        let current = listing.controlled_request_for_test(stamp());
        assert!(old.send(Ok(HashMap::new())).is_err());
        current
            .send(Ok(HashMap::from([("current".into(), Some(row()))])))
            .unwrap();
        assert_eq!(listing.poll(stamp()), (true, None));
        assert_eq!(listing.row(10, "current"), Some(&Some(row())));
        let reply = listing.controlled_request_for_test(stamp());
        listing.clear();
        assert!(reply.send(Ok(HashMap::new())).is_err());
        assert_eq!(listing.requested_stamp(), None);
        assert_eq!(listing.poll(stamp()), (false, None));
        assert_eq!(listing.row(10, "current"), None);
    }

    #[test]
    fn failure_keeps_previous_rows_warns_once_and_does_not_retry() {
        let mut listing = AutoTagListing::default();
        listing.seed_for_test(stamp(), HashMap::from([("known".into(), Some(row()))]));
        let reply = listing.controlled_request_for_test(stamp());
        reply.send(Err("read failed".into())).unwrap();
        assert_eq!(listing.poll(stamp()), (false, Some("read failed".into())));
        assert_eq!(listing.row(10, "known"), Some(&Some(row())));
        assert!(!listing.needs_request(stamp()));
        assert_eq!(listing.poll(stamp()), (false, None));
    }

    #[test]
    fn listing_refresh_1038_reading_tracks_receiver_and_stamp_lifetime() {
        let mut listing = AutoTagListing::default();
        assert!(!listing.reading(stamp()));
        let reply = listing.controlled_request_for_test(stamp());
        assert!(listing.reading(stamp()));
        assert!(!listing.reading(ListingStamp {
            items_len: 3,
            ..stamp()
        }));
        reply.send(Ok(HashMap::new())).unwrap();
        // A ready reply still owns its receiver until poll consumes it.
        assert!(listing.reading(stamp()));
        assert_eq!(listing.poll(stamp()), (true, None));
        assert!(!listing.reading(stamp()));
        let reply = listing.controlled_request_for_test(stamp());
        listing.clear();
        assert!(!listing.reading(stamp()));
        assert!(reply.send(Ok(HashMap::new())).is_err());
    }

    #[test]
    fn listing_refresh_1038_changed_stamp_supersedes_inflight_read() {
        for current in [
            ListingStamp {
                generation: 11,
                ..stamp()
            },
            ListingStamp {
                items_len: 3,
                ..stamp()
            },
            ListingStamp {
                settings_version: 1,
                ..stamp()
            },
        ] {
            let mut listing = AutoTagListing::default();
            let old = listing.controlled_request_for_test(stamp());
            assert!(listing.reading(stamp()));
            assert!(listing.needs_request(current));
            let number = listing.request_number_for_test();
            let reply = listing.controlled_request_for_test(current);
            assert_eq!(listing.request_number_for_test(), number + 1);
            assert!(!listing.reading(stamp()));
            assert!(listing.reading(current));
            assert!(
                old.send(Ok(HashMap::from([("old".into(), Some(row()))])))
                    .is_err()
            );
            assert_eq!(listing.poll(current), (false, None));
            reply
                .send(Ok(HashMap::from([("current".into(), Some(row()))])))
                .unwrap();
            assert_eq!(listing.poll(current), (true, None));
            assert_eq!(listing.row(current.generation, "old"), None);
            assert_eq!(
                listing.row(current.generation, "current"),
                Some(&Some(row()))
            );
            assert!(!listing.reading(current));
        }
    }

    #[test]
    fn listing_refresh_1038_error_and_disconnect_end_reading_without_retry() {
        for disconnected in [false, true] {
            let mut listing = AutoTagListing::default();
            listing.seed_for_test(stamp(), HashMap::from([("known".into(), Some(row()))]));
            let reply = listing.controlled_request_for_test(stamp());
            let number = listing.request_number_for_test();
            if !disconnected {
                reply.send(Err("read failed".into())).unwrap();
            }
            drop(reply);
            assert!(listing.reading(stamp()));
            let (adopted, warning) = listing.poll(stamp());
            assert!(!adopted);
            assert!(warning.is_some());
            assert!(!listing.reading(stamp()));
            assert!(!listing.needs_request(stamp()));
            assert_eq!(listing.row(10, "known"), Some(&Some(row())));
            assert_eq!(listing.poll(stamp()), (false, None));
            assert_eq!(listing.request_number_for_test(), number);
        }
    }

    #[test]
    fn single_worker_reads_requested_keys_in_one_bulk_on_another_thread() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tags.db");
        let database = TagsDb::open_at(&path).unwrap();
        database
            .connection()
            .execute_batch(
                "INSERT INTO auto_tag_items
             (item_key, run_id, model_id, vocab_version, score_floor,
              rating_general, rating_sensitive, rating_questionable, rating_explicit, created_at)
             VALUES ('known', 1, 'test', 'test@1', 0.2, 0.8, 0.0, 0.0, 0.0, 1);",
            )
            .unwrap();
        crate::auto_tag_store::test_insert_tag(
            database.connection(),
            "known",
            "long_hair",
            "general",
            0.9,
        )
        .unwrap();
        drop(database);
        let ui_thread = std::thread::current().id();
        let (observed_tx, observed_rx) = mpsc::channel();
        let worker = spawn_worker(
            move |request| {
                observed_tx
                    .send((std::thread::current().id(), request.keys.clone()))
                    .unwrap();
                read_request(request)
            },
            || {},
        )
        .unwrap();
        let mut listing = AutoTagListing {
            worker: Some(worker),
            ..Default::default()
        };
        let context = context();
        let requested_keys = Arc::new(vec!["known".into(), "missing".into()]);
        listing
            .request(
                &egui::Context::default(),
                path.clone(),
                stamp(),
                Arc::clone(&requested_keys),
                Arc::clone(&context),
                true,
            )
            .unwrap();
        let (worker_thread, keys) = observed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(worker_thread, ui_thread);
        assert_eq!(*keys, vec!["known", "missing"]);
        assert!(Arc::ptr_eq(&keys, &requested_keys));
        // Blocking is confined to this headless test, never the UI poll path.
        let result = listing
            .last_request
            .as_ref()
            .unwrap()
            .response
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(result.get("known"), Some(&Some(row())));
        assert_eq!(result.get("missing"), Some(&None));

        listing
            .request(
                &egui::Context::default(),
                path,
                stamp(),
                Arc::new(vec!["missing".into()]),
                context,
                true,
            )
            .unwrap();
        let (second_thread, _) = observed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(second_thread, worker_thread);
        let _ = listing
            .last_request
            .as_ref()
            .unwrap()
            .response
            .as_ref()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
    }

    #[test]
    fn worker_wakes_root_for_success_and_failure() {
        for result in [Ok(HashMap::new()), Err("read failed".into())] {
            let expected_success = result.is_ok();
            let worker = spawn_worker(move |_| result.clone(), || {}).unwrap();
            let mut listing = AutoTagListing {
                worker: Some(worker),
                ..Default::default()
            };
            let repaint = egui::Context::default();
            let (tx, rx) = mpsc::channel();
            repaint.set_repaint_observer(move |info| {
                tx.send(info.viewport_id).unwrap();
            });
            listing
                .request(
                    &repaint,
                    PathBuf::new(),
                    stamp(),
                    Arc::new(Vec::new()),
                    context(),
                    true,
                )
                .unwrap();
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(5)).unwrap(),
                egui::ViewportId::ROOT
            );
            let (adopted, warning) = listing.poll(stamp());
            assert_eq!(adopted, expected_success);
            assert_eq!(warning.is_none(), expected_success);
        }
    }

    #[test]
    fn absent_database_returns_known_missing_without_creating_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("absent.db");
        let rows = std::thread::spawn({
            let path = path.clone();
            move || read_rows(&path, &["missing".into()], &context())
        })
        .join()
        .unwrap()
        .unwrap();
        assert_eq!(rows.get("missing"), Some(&None));
        assert!(!path.exists());
    }
}
