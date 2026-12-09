//! Automatic-layer completion reads. One worker coalesces queued inputs;
//! replacing a request's receiver also retires its late completion.
use crate::auto_tags::AutoTagReadContext;
use crate::settings::AutoTagNameMode;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AutoTagSuggestion {
    pub english: String,
    pub name: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    input: String,
    version: u64,
}

enum State {
    Idle,
    Pending {
        key: Key,
        result: mpsc::Receiver<Result<Vec<AutoTagSuggestion>, String>>,
    },
    Ready {
        key: Key,
        choices: Vec<AutoTagSuggestion>,
    },
}
impl State {
    fn key(&self) -> Option<&Key> {
        match self {
            Self::Idle => None,
            Self::Pending { key, .. } | Self::Ready { key, .. } => Some(key),
        }
    }
}
struct Request {
    key: Key,
    db_path: PathBuf,
    context: Arc<AutoTagReadContext>,
    mode: AutoTagNameMode,
    result: mpsc::Sender<Result<Vec<AutoTagSuggestion>, String>>,
    repaint: egui::Context,
    #[cfg(test)]
    caller: std::thread::ThreadId,
}

pub(crate) struct AutoTagSuggestionCache {
    state: State,
    worker: Option<mpsc::Sender<Request>>,
}
impl Default for AutoTagSuggestionCache {
    fn default() -> Self {
        Self {
            state: State::Idle,
            worker: None,
        }
    }
}
impl AutoTagSuggestionCache {
    pub fn invalidate(&mut self) {
        self.state = State::Idle;
    }
    #[cfg(test)]
    pub(crate) fn pending_for_test(
        &mut self,
        input: &str,
        version: u64,
    ) -> mpsc::Sender<Result<Vec<AutoTagSuggestion>, String>> {
        let (tx, result) = mpsc::channel();
        self.state = State::Pending {
            key: Key {
                input: input.into(),
                version,
            },
            result,
        };
        tx
    }
    pub fn choices(&self) -> &[AutoTagSuggestion] {
        match &self.state {
            State::Ready { choices, .. } => choices,
            _ => &[],
        }
    }
    pub fn request(
        &mut self,
        ctx: &egui::Context,
        input: &str,
        context: Arc<AutoTagReadContext>,
        mode: AutoTagNameMode,
    ) -> Result<(), String> {
        let key = Key {
            input: crate::tags_db::normalize_tag_key(input),
            version: context.settings_version,
        };
        if self.state.key() == Some(&key) {
            return Ok(());
        }
        if self.worker.is_none() {
            match start_worker() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    self.state = State::Ready {
                        key,
                        choices: Vec::new(),
                    };
                    return Err(error.to_string());
                }
            }
        }
        let (tx, result) = mpsc::channel();
        let request = Request {
            key: key.clone(),
            db_path: crate::tags_db::TagsDb::db_path(),
            context,
            mode,
            result: tx,
            repaint: ctx.clone(),
            #[cfg(test)]
            caller: std::thread::current().id(),
        };
        if self.worker.as_ref().unwrap().send(request).is_err() {
            self.state = State::Ready {
                key,
                choices: Vec::new(),
            };
            return Err("automatic tag completion worker disconnected".into());
        }
        self.state = State::Pending { key, result };
        Ok(())
    }
    pub fn poll(&mut self) -> Option<String> {
        let State::Pending { key, result } = &self.state else {
            return None;
        };
        let value = match result.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("automatic tag completion worker disconnected".into())
            }
        };
        let key = key.clone();
        let (choices, warning) = match value {
            Ok(choices) => (choices, None),
            Err(error) => {
                crate::logger::log(format!("auto_tag suggestions: {error}"));
                (Vec::new(), Some(error))
            }
        };
        self.state = State::Ready { key, choices };
        warning
    }
}

fn start_worker() -> std::io::Result<mpsc::Sender<Request>> {
    let (tx, rx) = mpsc::channel::<Request>();
    std::thread::Builder::new()
        .name("auto-tag-suggestions".into())
        .spawn(move || {
            while let Ok(mut request) = rx.recv() {
                // Only the newest queued input still has an interested receiver.
                for newer in rx.try_iter() {
                    request = newer;
                }
                #[cfg(test)]
                assert_ne!(
                    request.caller,
                    std::thread::current().id(),
                    "automatic completion must read on its worker"
                );
                let value = read_choices(&request);
                if request.result.send(value).is_ok() {
                    request.repaint.request_repaint_of(egui::ViewportId::ROOT);
                }
            }
        })?;
    Ok(tx)
}

fn read_choices(request: &Request) -> Result<Vec<AutoTagSuggestion>, String> {
    let start = std::time::Instant::now();
    let result = (|| {
        match std::fs::metadata(&request.db_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
            Ok(_) => {}
        }
        let db = crate::tags_db::TagsDb::open_readonly(&request.db_path)
            .map_err(|error| error.to_string())?;
        let counts = crate::auto_tags::tag_counts(
            db.connection(),
            &request.context,
            Some(&request.key.input),
            200,
        )
        .map_err(|error| error.to_string())?;
        Ok(counts
            .into_iter()
            .map(|count| AutoTagSuggestion {
                name: request
                    .context
                    .dictionary
                    .display_name(&count.tag, request.mode)
                    .into_owned(),
                english: count.tag,
                count: count.count,
            })
            .collect())
    })();
    crate::perf::event(
        "auto_tag",
        "suggestions",
        None,
        request.key.version,
        &[(
            "ms",
            serde_json::json!(start.elapsed().as_secs_f64() * 1000.0),
        )],
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto_tags::AutoTagReadPolicy;
    use crate::tag_dictionary::TagDictionary;

    fn context(version: u64) -> Arc<AutoTagReadContext> {
        Arc::new(AutoTagReadContext::new(
            AutoTagReadPolicy {
                settings_version: version,
                ..Default::default()
            },
            Arc::new(TagDictionary::bundled(version)),
        ))
    }
    fn controlled() -> (AutoTagSuggestionCache, mpsc::Receiver<Request>) {
        let (tx, rx) = mpsc::channel();
        (
            AutoTagSuggestionCache {
                worker: Some(tx),
                ..Default::default()
            },
            rx,
        )
    }
    fn choice(name: &str) -> Vec<AutoTagSuggestion> {
        vec![AutoTagSuggestion {
            english: "long_hair".into(),
            name: name.into(),
            count: 1,
        }]
    }
    #[test]
    fn auto_tag_suggestions_retire_pending_requests_on_input_version_and_mutation_invalidation() {
        let (mut cache, requests) = controlled();
        let ctx = egui::Context::default();
        cache
            .request(&ctx, "long", context(0), AutoTagNameMode::Both)
            .unwrap();
        let old = requests.recv().unwrap();
        assert!(cache.choices().is_empty());
        cache.invalidate();
        cache
            .request(&ctx, "long", context(0), AutoTagNameMode::Both)
            .unwrap();
        let current = requests.recv().unwrap();
        assert!(old.result.send(Ok(choice("obsolete"))).is_err());
        current.result.send(Ok(choice("current"))).unwrap();
        assert!(cache.poll().is_none());
        assert_eq!(cache.choices()[0].name, "current");
        cache
            .request(&ctx, "hair", context(0), AutoTagNameMode::Both)
            .unwrap();
        let old = requests.recv().unwrap();
        cache
            .request(&ctx, "hair", context(1), AutoTagNameMode::Both)
            .unwrap();
        let current = requests.recv().unwrap();
        assert!(old.result.send(Ok(choice("old version"))).is_err());
        current.result.send(Ok(choice("new version"))).unwrap();
        cache.poll();
        assert_eq!(cache.choices()[0].name, "new version");
    }

    #[test]
    fn auto_tag_suggestions_worker_matches_english_and_japanese_and_returns_display_name() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let db = crate::tags_db::TagsDb::open_at(&data.path().join("tags.db")).unwrap();
        db.connection()
            .execute(
                "INSERT INTO auto_tag_items
            (item_key,run_id,model_id,vocab_version,score_floor,mtime,size,cover_ref,rotation,
             rating_general,rating_sensitive,rating_questionable,rating_explicit,created_at)
            VALUES ('item',1,'model','vocab',0.2,0,0,'',0,0.1,0.8,0.2,0.1,1)",
                [],
            )
            .unwrap();
        crate::auto_tag_store::test_insert_tag(
            db.connection(),
            "item",
            "long_hair",
            "general",
            0.9,
        )
        .unwrap();
        let mut cache = AutoTagSuggestionCache::default();
        for input in ["long", "長い"] {
            cache
                .request(
                    &egui::Context::default(),
                    input,
                    context(0),
                    AutoTagNameMode::Both,
                )
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while matches!(cache.state, State::Pending { .. }) {
                assert!(cache.poll().is_none());
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert_eq!(cache.choices(), choice("長い髪"));
        }
    }
}
