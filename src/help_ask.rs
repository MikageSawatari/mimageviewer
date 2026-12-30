#[path = "help_ask_chat.rs"]
mod chat;
pub(crate) use chat::AnswerStatus;
// One modal lifetime, one session thread, one outstanding question.
use crate::ai::worker_lifetime::WorkerLifetime;
use help_index::{Bm25Index, HelpPage, HelpSection, SectionRef};
use std::sync::atomic::Ordering;
use std::sync::{
    Arc, OnceLock,
    mpsc::{self, Receiver, Sender},
};

include!(concat!(env!("OUT_DIR"), "/bundled_help.rs"));
static INDEX: OnceLock<Bm25Index> = OnceLock::new();

pub(crate) const MENU_LABEL: &str = "マニュアルに質問する…";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchOnlyReason {
    LlmFailed,
    JobRunning,
    PackChanging,
    GpuIneligible,
    GpuFailed,
    ModelMissing,
}

#[derive(Clone, Debug)]
pub(crate) enum Configure {
    SearchOnly(Option<SearchOnlyReason>),
    Chat {
        model_path: std::path::PathBuf,
        device_luid: String,
        hold: Option<std::sync::Arc<crate::idle_prepare::owner::IdleHold>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    SearchOnly(Option<SearchOnlyReason>),
    Chat,
}

/// App's preparation decision is transferred to the session only once.
/// GPU/model checks finish before one configuration is sent; question ownership is unchanged.
pub(crate) enum HelpPreparation {
    Checking,
    Decided(Configure),
    Configured,
}

impl HelpPreparation {
    fn take_configuration(&mut self) -> Option<Configure> {
        match std::mem::replace(self, Self::Configured) {
            Self::Decided(configure) => Some(configure),
            Self::Checking => {
                *self = Self::Checking;
                None
            }
            Self::Configured => None,
        }
    }
}

pub(crate) enum Command {
    Configure(Configure),
    Ask { request_id: u64, question: String },
}

pub(crate) enum Event {
    Ready(Mode),
    Result {
        request_id: u64,
        result: HelpAskResult,
        llm_retired: Option<SearchOnlyReason>,
    },
}

#[derive(Default)]
pub(crate) struct HelpAskResult {
    pub places: Vec<SectionRef>,
    pub answer: Option<String>,
    pub status: AnswerStatus,
    pub cited: Vec<String>,
    pub terms: Vec<String>,
    pub excerpt_ids: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HelpAskPhase {
    Preparing,
    PreparingWithQuestion { request_id: u64, question: String },
    Idle,
    Working { request_id: u64 },
}

impl HelpAskPhase {
    fn submit(&mut self, request_id: u64, question: String) -> Option<Command> {
        match self {
            Self::Preparing => {
                *self = Self::PreparingWithQuestion {
                    request_id,
                    question,
                };
                None
            }
            Self::Idle => {
                *self = Self::Working { request_id };
                Some(Command::Ask {
                    request_id,
                    question,
                })
            }
            _ => None,
        }
    }

    fn ready(&mut self) -> Option<Command> {
        match self {
            Self::Preparing => {
                *self = Self::Idle;
                None
            }
            Self::PreparingWithQuestion { .. } => {
                let Self::PreparingWithQuestion {
                    request_id,
                    question,
                } = std::mem::replace(self, Self::Idle)
                else {
                    unreachable!()
                };
                *self = Self::Working { request_id };
                Some(Command::Ask {
                    request_id,
                    question,
                })
            }
            _ => None,
        }
    }

    fn complete(&mut self, id: u64) -> bool {
        if *self == (Self::Working { request_id: id }) {
            *self = Self::Idle;
            true
        } else {
            false
        }
    }

    pub(crate) fn accepts_question(&self) -> bool {
        matches!(self, Self::Preparing | Self::Idle)
    }
}

pub(crate) struct HelpSession {
    commands: Option<Sender<Command>>,
    events: Receiver<Event>,
}

impl HelpSession {
    fn start(ctx: egui::Context, lifetime: Arc<WorkerLifetime>) -> Result<Self, std::io::Error> {
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("help-session".into())
            .spawn(move || {
                run_session(commands, events, &lifetime, || {
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                });
            })?;
        Ok(Self {
            commands: Some(tx),
            events: rx,
        })
    }

    fn send(&self, command: Command) {
        if let Some(tx) = &self.commands {
            let _ = tx.send(command);
        }
    }

    fn close(&mut self) {
        self.commands.take();
    }
}

fn run_session(
    commands: Receiver<Command>,
    events: Sender<Event>,
    lifetime: &WorkerLifetime,
    repaint: impl Fn(),
) {
    run_session_with_index(commands, events, lifetime, repaint, cached_index);
}

fn cached_index() -> &'static Bm25Index {
    INDEX.get_or_init(|| {
        let start = std::time::Instant::now();
        crate::perf::event("help", "index_begin", None, 0, &[]);
        let index = Bm25Index::build(PAGES);
        crate::perf::event(
            "help",
            "index_end",
            None,
            0,
            &[("ms", (start.elapsed().as_secs_f64() * 1000.0).into())],
        );
        index
    })
}

fn run_session_with_index<'a>(
    commands: Receiver<Command>,
    events: Sender<Event>,
    lifetime: &WorkerLifetime,
    repaint: impl Fn(),
    get_index: impl FnOnce() -> &'a Bm25Index,
) {
    run_session_with_factory(commands, events, lifetime, repaint, get_index, chat::start);
}

fn run_session_with_factory<'a>(
    commands: Receiver<Command>,
    events: Sender<Event>,
    lifetime: &WorkerLifetime,
    repaint: impl Fn(),
    get_index: impl FnOnce() -> &'a Bm25Index,
    start_chat: impl FnOnce(
        std::path::PathBuf,
        String,
        &WorkerLifetime,
    ) -> Result<Box<dyn chat::Chat>, ()>,
) {
    let Some(Command::Configure(configure)) = commands.recv().ok() else {
        return;
    };
    if lifetime.exit.load(Ordering::Acquire) {
        return;
    }
    let index = get_index();
    if lifetime.exit.load(Ordering::Acquire) {
        return;
    }
    let mut _idle_hold = None;
    let mut client = None;
    let mode = match configure {
        Configure::SearchOnly(reason) => Mode::SearchOnly(reason),
        Configure::Chat {
            model_path,
            device_luid,
            hold,
        } => {
            if hold.as_ref().is_some_and(|hold| {
                !hold.wait_until_quiet(|| lifetime.exit.load(Ordering::Acquire))
            }) {
                return;
            }
            match start_chat(model_path, device_luid, lifetime) {
                Ok(chat) => {
                    _idle_hold = hold;
                    client = Some(chat);
                    Mode::Chat
                }
                Err(()) => {
                    if lifetime.exit.load(Ordering::Acquire) {
                        return;
                    }
                    crate::logger::log("help: chat preparation failed");
                    Mode::SearchOnly(Some(SearchOnlyReason::LlmFailed))
                }
            }
        }
    };
    if lifetime.exit.load(Ordering::Acquire) {
        return;
    }
    if events.send(Event::Ready(mode)).is_err() {
        return;
    }
    repaint();
    while let Ok(command) = commands.recv() {
        if lifetime.exit.load(Ordering::Acquire) {
            return;
        }
        // Configure is consumed exactly once. Duplicate configuration never emits Ready.
        let Command::Ask {
            request_id,
            question,
        } = command
        else {
            continue;
        };
        let start = std::time::Instant::now();
        crate::logger::log(format!(
            "help: search request_id={request_id} chars={}",
            question.chars().count()
        ));
        let (result, llm_retired) = answer_question(index, &question, &mut client, lifetime);
        crate::perf::event(
            "help",
            "search",
            None,
            request_id,
            &search_metrics(question.chars().count(), start.elapsed()),
        );
        if lifetime.exit.load(Ordering::Acquire) {
            return;
        }
        if events
            .send(Event::Result {
                request_id,
                result,
                llm_retired,
            })
            .is_err()
        {
            return;
        }
        repaint();
    }
}

fn answer_question(
    index: &Bm25Index,
    question: &str,
    client: &mut Option<Box<dyn chat::Chat>>,
    lifetime: &WorkerLifetime,
) -> (HelpAskResult, Option<SearchOnlyReason>) {
    if let Some(chat) = client.as_mut() {
        match chat::ask(index, question, chat.as_mut(), lifetime) {
            Ok(Some(answer)) => {
                if answer.status == AnswerStatus::QuestionFailed {
                    crate::logger::log("help: chat question failed");
                }
                return (answer, None);
            }
            Ok(None) => {
                crate::logger::log("help: chat question failed");
                return (
                    HelpAskResult {
                        places: index.search(question, &[], 1).into_iter().take(4).collect(),
                        status: AnswerStatus::QuestionFailed,
                        ..Default::default()
                    },
                    None,
                );
            }
            Err(()) => {
                client.take();
                crate::logger::log("help: chat retired");
                return (
                    HelpAskResult {
                        places: index.search(question, &[], 1).into_iter().take(4).collect(),
                        ..Default::default()
                    },
                    Some(SearchOnlyReason::LlmFailed),
                );
            }
        }
    }
    (
        HelpAskResult {
            places: index.search(question, &[], 1).into_iter().take(4).collect(),
            ..Default::default()
        },
        None,
    )
}

// This interface cannot accept submitted text or result bodies.
fn search_metrics(
    chars: usize,
    elapsed: std::time::Duration,
) -> [(&'static str, serde_json::Value); 2] {
    [
        ("chars", chars.into()),
        ("ms", (elapsed.as_secs_f64() * 1000.0).into()),
    ]
}

pub(crate) struct HelpAskWindow {
    pub input: String,
    pub last_result: Option<HelpAskResult>,
    pub phase: HelpAskPhase,
    pub mode: Mode,
    pub preparation: HelpPreparation,
    session: HelpSession,
    lifetime: Arc<WorkerLifetime>,
    remote_lease: Option<crate::remote_ipc::session::LocalModalLease>,
    next_request: u64,
    pub(crate) input_context: Option<egui::Context>,
    #[cfg(test)]
    drop_observer: Option<Arc<dyn Fn(&'static str) + Send + Sync>>,
}

impl HelpAskWindow {
    pub(crate) fn open(
        ctx: &egui::Context,
        remote_lease: Option<crate::remote_ipc::session::LocalModalLease>,
    ) -> Result<Self, std::io::Error> {
        let lifetime = Arc::new(WorkerLifetime::default());
        let session = HelpSession::start(ctx.clone(), lifetime.clone())?;
        let window = Self {
            input: String::new(),
            last_result: None,
            phase: HelpAskPhase::Preparing,
            mode: Mode::SearchOnly(None),
            preparation: HelpPreparation::Checking,
            session,
            lifetime,
            remote_lease,
            next_request: 0,
            input_context: Some(ctx.clone()),
            #[cfg(test)]
            drop_observer: None,
        };
        Ok(window)
    }

    pub(crate) fn configure_if_decided(&mut self) {
        if let Some(configure) = self.preparation.take_configuration() {
            self.mode = match &configure {
                Configure::Chat { .. } => Mode::Chat,
                Configure::SearchOnly(reason) => Mode::SearchOnly(*reason),
            };
            self.session.send(Command::Configure(configure));
        }
    }

    /// Both the focused Enter and the button end here, at most once per frame.
    pub(crate) fn submit(&mut self) -> bool {
        let question: String = self.input.trim().chars().take(200).collect();
        if question.is_empty() || !self.phase.accepts_question() {
            return false;
        }
        self.next_request += 1;
        if let Some(command) = self.phase.submit(self.next_request, question) {
            self.session.send(command);
        }
        true
    }

    pub(crate) fn poll(&mut self) -> bool {
        loop {
            let event = match self.session.events.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            };
            match event {
                Event::Ready(mode) => {
                    if !matches!(
                        self.phase,
                        HelpAskPhase::Preparing | HelpAskPhase::PreparingWithQuestion { .. }
                    ) {
                        continue;
                    }
                    self.mode = mode;
                    if let Some(command) = self.phase.ready() {
                        self.session.send(command);
                    }
                }
                Event::Result {
                    request_id,
                    result,
                    llm_retired,
                } => {
                    if self.phase.complete(request_id) {
                        self.last_result = Some(result);
                        if let Some(reason) = llm_retired {
                            self.mode = Mode::SearchOnly(Some(reason));
                        }
                    }
                }
            }
        }
    }
}

impl Drop for HelpAskWindow {
    fn drop(&mut self) {
        self.lifetime.terminate();
        #[cfg(test)]
        if let Some(observe) = &self.drop_observer {
            observe("exit");
        }
        self.session.close();
        #[cfg(test)]
        if let Some(observe) = &self.drop_observer {
            observe("sender");
        }
        self.remote_lease.take();
        #[cfg(test)]
        if let Some(observe) = &self.drop_observer {
            observe("lease");
        }
        if let Some(ctx) = &self.input_context {
            let id = input_id();
            ctx.data_mut(|data| data.remove::<egui::text_edit::TextEditState>(id));
            ctx.memory_mut(|memory| memory.surrender_focus(id));
        }
    }
}

#[cfg(test)]
pub(crate) fn test_window(
    lease: Option<crate::remote_ipc::session::LocalModalLease>,
) -> (
    HelpAskWindow,
    Receiver<Command>,
    Sender<Event>,
    Arc<WorkerLifetime>,
) {
    let (tx, commands) = mpsc::channel();
    let (events, rx) = mpsc::channel();
    let lifetime = Arc::new(WorkerLifetime::default());
    (
        HelpAskWindow {
            input: String::new(),
            last_result: None,
            phase: HelpAskPhase::Preparing,
            mode: Mode::SearchOnly(None),
            preparation: HelpPreparation::Configured,
            session: HelpSession {
                commands: Some(tx),
                events: rx,
            },
            lifetime: lifetime.clone(),
            remote_lease: lease,
            next_request: 0,
            input_context: None,
            drop_observer: None,
        },
        commands,
        events,
        lifetime,
    )
}

pub(crate) fn input_id() -> egui::Id {
    egui::Id::unique("help_ask_input")
}

pub(crate) fn place_url(place: &SectionRef) -> String {
    let anchor = place
        .section
        .id
        .split_once('#')
        .map(|(_, anchor)| anchor)
        .filter(|anchor| !anchor.is_empty() && !anchor.chars().all(|ch| ch.is_ascii_digit()));
    crate::ui_helpers::manual_url(place.page.id, anchor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_preparation_transfers_configuration_once() {
        let mut preparation = HelpPreparation::Decided(Configure::SearchOnly(None));
        assert!(matches!(
            preparation.take_configuration(),
            Some(Configure::SearchOnly(None))
        ));
        assert!(preparation.take_configuration().is_none());
    }

    #[test]
    fn help_session_configures_and_readies_exactly_once() {
        let (commands, rx) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let lifetime = Arc::new(WorkerLifetime::default());
        let worker_lifetime = lifetime.clone();
        let worker = std::thread::spawn(move || run_session(rx, tx, &worker_lifetime, || {}));
        commands
            .send(Command::Configure(Configure::SearchOnly(None)))
            .unwrap();
        assert!(matches!(
            events.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(Event::Ready(Mode::SearchOnly(None)))
        ));
        commands
            .send(Command::Configure(Configure::SearchOnly(Some(
                SearchOnlyReason::LlmFailed,
            ))))
            .unwrap();
        commands
            .send(Command::Ask {
                request_id: 1,
                question: "HELP_PRIVATE_MARKER_1124".into(),
            })
            .unwrap();
        assert!(matches!(
            events.recv_timeout(std::time::Duration::from_secs(10)),
            Ok(Event::Result { request_id: 1, .. })
        ));
        lifetime.terminate();
        drop(commands);
        worker.join().unwrap();
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn help_fake_session_queued_submit_result_and_stale_result() {
        let (mut window, commands, events, _) = test_window(None);
        window.input = "質問".into();
        assert!(window.submit());
        assert!(!window.submit());
        assert!(commands.try_recv().is_err());
        events.send(Event::Ready(Mode::SearchOnly(None))).unwrap();
        window.poll();
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Ask { request_id: 1, .. })
        ));
        events
            .send(Event::Result {
                request_id: 999,
                result: HelpAskResult::default(),
                llm_retired: None,
            })
            .unwrap();
        window.poll();
        assert!(window.last_result.is_none());
        events
            .send(Event::Result {
                request_id: 1,
                result: HelpAskResult::default(),
                llm_retired: None,
            })
            .unwrap();
        window.poll();
        assert_eq!(window.phase, HelpAskPhase::Idle);
        assert!(window.last_result.is_some());
    }

    #[test]
    fn help_drop_requests_exit_disconnects_and_releases_remote_lease() {
        let handle = crate::remote_ipc::session::SessionHandle::new();
        let lease = handle.try_local_modal_lease().unwrap();
        let (mut window, commands, _events, lifetime) = test_window(Some(lease));
        let commands = Arc::new(std::sync::Mutex::new(commands));
        let trace = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (observed, rx, owner, exit) = (
            trace.clone(),
            commands.clone(),
            handle.clone(),
            lifetime.clone(),
        );
        window.drop_observer = Some(Arc::new(move |stage| {
            observed.lock().unwrap().push((
                stage,
                exit.exit.load(Ordering::Acquire),
                matches!(
                    rx.lock().unwrap().try_recv(),
                    Err(mpsc::TryRecvError::Disconnected)
                ),
                owner.try_local_modal_lease().is_some(),
            ));
        }));
        window.phase = HelpAskPhase::Working { request_id: 1 };
        assert!(handle.try_local_modal_lease().is_none());
        drop(window);
        assert!(lifetime.exit.load(Ordering::Acquire));
        assert!(matches!(
            commands.lock().unwrap().try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        assert!(handle.try_local_modal_lease().is_some());
        assert_eq!(
            *trace.lock().unwrap(),
            [
                ("exit", true, false, false),
                ("sender", true, true, false),
                ("lease", true, true, true),
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn help_diagnostics_do_not_retain_question_marker() {
        let marker = "HELP_PRIVATE_MARKER_1124";
        let (tx, commands) = mpsc::channel();
        let (events, _rx) = mpsc::channel();
        tx.send(Command::Configure(Configure::SearchOnly(None)))
            .unwrap();
        tx.send(Command::Ask {
            request_id: 1,
            question: marker.into(),
        })
        .unwrap();
        drop(tx);
        let index = Bm25Index::build(&[]);
        let (_, lines) = crate::logger::capture_for_test(|| {
            run_session_with_index(
                commands,
                events,
                &WorkerLifetime::default(),
                || {},
                || &index,
            );
        });
        assert!(
            lines
                .iter()
                .any(|line| line.contains("help: search request_id=1"))
        );
        assert!(lines.iter().all(|line| !line.contains(marker)));
        let metrics = serde_json::to_string(&search_metrics(
            marker.chars().count(),
            std::time::Duration::ZERO,
        ))
        .unwrap();
        assert!(!metrics.contains(marker));
        assert!(metrics.contains("chars"));
    }

    #[test]
    fn help_locations_named_anchor_and_numbered_page_top() {
        static PAGES: &[HelpPage] = &[HelpPage {
            id: "faq.html",
            title: "FAQ",
            sections: &[
                HelpSection {
                    id: "faq.html#0",
                    heading: "概要",
                    parts: &[],
                    aliases: &[],
                },
                HelpSection {
                    id: "faq.html#12",
                    heading: "節",
                    parts: &[],
                    aliases: &[],
                },
                HelpSection {
                    id: "faq.html#named",
                    heading: "名前",
                    parts: &[],
                    aliases: &[],
                },
            ],
        }];
        for (i, section) in PAGES[0].sections.iter().enumerate() {
            let url = place_url(&SectionRef {
                page: &PAGES[0],
                section,
                score: 1.0,
            });
            assert_eq!(url.contains('#'), i == 2);
        }
    }

    #[test]
    fn help_phase_preparing_queues_once_and_ready_sends_once() {
        let mut phase = HelpAskPhase::Preparing;
        assert!(phase.submit(1, "質問".into()).is_none());
        assert!(phase.submit(2, "二重".into()).is_none());
        assert!(matches!(
            phase.ready(),
            Some(Command::Ask { request_id: 1, .. })
        ));
        assert!(phase.ready().is_none());
        assert!(!phase.complete(2));
        assert!(phase.complete(1));
        assert!(matches!(
            phase.submit(3, "次".into()),
            Some(Command::Ask { request_id: 3, .. })
        ));
    }

    #[test]
    fn help_phase_ready_idle_rejects_stale_results() {
        let mut phase = HelpAskPhase::Preparing;
        assert!(phase.ready().is_none());
        assert_eq!(phase, HelpAskPhase::Idle);
        assert!(!phase.complete(1));
    }

    #[test]
    fn help_session_close_before_configure_never_starts_index() {
        let lifetime = WorkerLifetime::default();
        lifetime.terminate();
        let (tx, rx) = mpsc::channel();
        let (events, results) = mpsc::channel();
        tx.send(Command::Configure(Configure::SearchOnly(None)))
            .unwrap();
        let builds = std::cell::Cell::new(0);
        let index = Bm25Index::build(&[]);
        run_session_with_index(
            rx,
            events,
            &lifetime,
            || panic!("closed session repaint"),
            || {
                builds.set(builds.get() + 1);
                &index
            },
        );
        assert_eq!(builds.get(), 0);
        assert!(results.try_recv().is_err());
    }

    #[test]
    fn help_duplicate_ready_preserves_reason_in_idle_and_working() {
        let (mut window, _commands, events, _) = test_window(None);
        events.send(Event::Ready(Mode::SearchOnly(None))).unwrap();
        window.poll();
        for working in [false, true] {
            if working {
                window.input = "question".into();
                assert!(window.submit());
            }
            events
                .send(Event::Ready(Mode::SearchOnly(Some(
                    SearchOnlyReason::LlmFailed,
                ))))
                .unwrap();
            window.poll();
            assert_eq!(window.mode, Mode::SearchOnly(None));
        }
    }
}
