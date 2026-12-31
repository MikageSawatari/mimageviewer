//! Product prompts and retrieval; also used by the ignored quality evaluation.
use super::*;
pub(super) const TERMS_SYSTEM: &str = r#"あなたは画像ビューア mImageViewer (mIV) のマニュアルを検索する係です。利用者の質問に答える節を探すための検索語を 3〜6 個、JSON の文字列の配列だけで出力してください。マニュアルに書かれていそうな機能名・メニュー名・画面の名前・操作の名前を優先し、「方法」「したい」「できる」のような一般的な語は入れないでください。説明や前置きは書かないでください。"#;
pub(super) const ANSWER_SYSTEM_JSON: &str = r#"あなたは画像ビューア mImageViewer (mIV) のヘルプ係です。下の「マニュアルの抜粋」だけを根拠に、利用者の質問に日本語で短く (1〜3 文で) 答えてください。操作の手順は、抜粋に書かれているメニュー名・キーの名前をそのまま使ってください。JSON で出力してください。found は抜粋に答えが書かれているときだけ true、answer は答えの文、cited は根拠にした抜粋の番号の配列です。抜粋に答えが無いときは、推測で答えずに found を false、answer を空、cited を空にしてください。"#;

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum AnswerStatus {
    #[default]
    SearchOnly,
    Answer,
    ModelDeclined,
    NoCitation,
    NoExcerpts,
    QuestionFailed,
}
#[derive(serde::Deserialize)]
struct Answer {
    found: bool,
    answer: String,
    cited: Vec<i64>,
}

pub(super) trait Chat {
    fn complete(&mut self, kind: &str, system: &str, user: &str) -> Result<Option<String>, ()>;
}
#[cfg(windows)]
impl Chat for crate::ai::chat_worker::ChatWorkerClient {
    fn complete(&mut self, kind: &str, system: &str, user: &str) -> Result<Option<String>, ()> {
        self.complete(kind, system, user).map_err(|_| ())
    }
}
pub(super) fn excerpts(hits: Vec<SectionRef>, query: &str) -> (String, Vec<SectionRef>) {
    let mut blocks = Vec::new();
    let mut places = Vec::new();
    let mut used = 0;
    for place in hits.into_iter().take(4) {
        let body = help_index::best_window(&place.section.parts.join("\n\n"), query, 1400);
        let block = format!(
            "[{}] {} > {}\n{}",
            places.len() + 1,
            place.page.title,
            place.section.heading,
            body
        );
        if used + block.chars().count() > 4800 && !blocks.is_empty() {
            break;
        }
        used += block.chars().count();
        blocks.push(block);
        places.push(place);
    }
    (blocks.join("\n\n"), places)
}
fn validate_answer(text: &str, mut result: HelpAskResult) -> Option<HelpAskResult> {
    let answer: Answer = serde_json::from_str(text).ok()?;
    if answer.answer.chars().count() > 300 || answer.cited.len() > 4 {
        return None;
    }
    if !answer.found {
        result.status = AnswerStatus::ModelDeclined;
        return Some(result);
    }
    let mut cited = Vec::new();
    for n in answer.cited {
        if n > 0 && (n as usize) <= result.places.len() {
            let id = result.places[n as usize - 1].section.id;
            if !cited.contains(&id) {
                cited.push(id);
            }
        }
    }
    if cited.is_empty() || answer.answer.trim().is_empty() {
        result.status = AnswerStatus::NoCitation;
    } else {
        result.places.sort_by_key(|p| {
            cited
                .iter()
                .position(|id| *id == p.section.id)
                .unwrap_or(usize::MAX)
        });
        result.answer = Some(answer.answer.trim().to_owned());
        result.status = AnswerStatus::Answer;
        result.cited = cited.into_iter().map(str::to_owned).collect();
    }
    Some(result)
}
pub(super) fn ask(
    index: &Bm25Index,
    question: &str,
    chat: &mut dyn Chat,
    lifetime: &WorkerLifetime,
) -> Result<Option<HelpAskResult>, ()> {
    if lifetime.exit.load(Ordering::Acquire) {
        return Err(());
    }
    let Some(text) = chat.complete("terms", TERMS_SYSTEM, question)? else {
        return Ok(None);
    };
    let Ok(terms) = serde_json::from_str::<Vec<String>>(&text) else {
        return Ok(None);
    };
    if !(1..=6).contains(&terms.len()) || terms.iter().any(|s| s.chars().count() > 24) {
        return Ok(None);
    }
    let query = format!("{} {}", question, terms.join(" "));
    let (context, places) = excerpts(index.search(question, &terms, 1), &query);
    let result = HelpAskResult {
        excerpt_ids: places.iter().map(|p| p.section.id.to_owned()).collect(),
        places,
        terms,
        status: AnswerStatus::NoExcerpts,
        ..Default::default()
    };
    if result.places.is_empty() {
        return Ok(Some(result));
    }
    if lifetime.exit.load(Ordering::Acquire) {
        return Err(());
    }
    let user = format!("マニュアルの抜粋:\n{context}\n\n質問: {question}");
    let reply = chat.complete("answer", ANSWER_SYSTEM_JSON, &user)?;
    if let Some(text) = reply {
        if let Some(answer) = validate_answer(
            &text,
            HelpAskResult {
                places: result.places.clone(),
                terms: result.terms.clone(),
                excerpt_ids: result.excerpt_ids.clone(),
                ..Default::default()
            },
        ) {
            return Ok(Some(answer));
        }
    }
    Ok(Some(HelpAskResult {
        places: index.search(question, &[], 1).into_iter().take(4).collect(),
        terms: result.terms,
        excerpt_ids: result.excerpt_ids,
        status: AnswerStatus::QuestionFailed,
        ..Default::default()
    }))
}
// Closures keep the process-free lifecycle tests on the production sequence.
fn prepare_client<P, C>(
    lifetime: &WorkerLifetime,
    resolve: impl FnOnce() -> Result<P, ()>,
    spawn: impl FnOnce(P) -> Result<C, ()>,
    publish: impl FnOnce(&mut C) -> Result<(), ()>,
    hello: impl FnOnce(&mut C) -> Result<(), ()>,
    load: impl FnOnce(&mut C) -> Result<(), ()>,
) -> Result<C, ()> {
    let check = || {
        if lifetime.exit.load(Ordering::Acquire) {
            Err(())
        } else {
            Ok(())
        }
    };
    check()?;
    let path = resolve()?;
    check()?;
    let mut client = spawn(path)?;
    check()?;
    publish(&mut client)?;
    check()?;
    hello(&mut client)?;
    check()?;
    load(&mut client)?;
    check()?;
    Ok(client)
}

#[cfg(windows)]
pub(super) fn start(
    model_path: std::path::PathBuf,
    device_luid: String,
    lifetime: &WorkerLifetime,
) -> Result<Box<dyn Chat>, ()> {
    use crate::ai::chat_worker::{ChatWorkerClient, LoadRequest, worker_executable};
    let client = prepare_client(
        lifetime,
        || worker_executable().map_err(|_| ()),
        |path| ChatWorkerClient::start_at(&path).map_err(|_| ()),
        |client| {
            if lifetime.publish(client.kill_handle()) {
                Ok(())
            } else {
                Err(())
            }
        },
        |client| client.hello().map_err(|_| ()),
        |client| {
            client
                .load(&LoadRequest {
                    model_path,
                    device_luid,
                    cpu_threads: 4,
                })
                .map(|_| ())
                .map_err(|_| ())
        },
    )?;
    Ok(Box::new(client))
}
#[cfg(not(windows))]
pub(super) fn start(
    _: std::path::PathBuf,
    _: String,
    _: &WorkerLifetime,
) -> Result<Box<dyn Chat>, ()> {
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;
    static PAGES: &[HelpPage] = &[HelpPage {
        id: "p",
        title: "help",
        sections: &[
            HelpSection {
                id: "p#a",
                heading: "help",
                parts: &["help body"],
                aliases: &[],
            },
            HelpSection {
                id: "p#b",
                heading: "answer",
                parts: &["question body"],
                aliases: &[],
            },
        ],
    }];
    fn result() -> HelpAskResult {
        HelpAskResult {
            places: PAGES[0]
                .sections
                .iter()
                .map(|section| SectionRef {
                    page: &PAGES[0],
                    section,
                    score: 1.0,
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn help_chat_citations_filter_deduplicate_reorder_and_decline() {
        for (text, status, ids) in [
            (
                r#"{"found":true,"answer":"answer","cited":[2,2,99,-1]}"#,
                AnswerStatus::Answer,
                vec!["p#b"],
            ),
            (
                r#"{"found":true,"answer":"answer","cited":[0,99]}"#,
                AnswerStatus::NoCitation,
                vec![],
            ),
            (
                r#"{"found":true,"answer":"answer","cited":[]}"#,
                AnswerStatus::NoCitation,
                vec![],
            ),
            (
                r#"{"found":false,"answer":"answer","cited":[1]}"#,
                AnswerStatus::ModelDeclined,
                vec![],
            ),
        ] {
            let r = validate_answer(text, result()).unwrap();
            assert_eq!(r.status, status);
            assert_eq!(r.cited, ids);
            assert_eq!(r.places.len(), 2);
            if r.status == AnswerStatus::Answer {
                assert_eq!(r.places[0].section.id, "p#b");
            } else {
                assert!(r.answer.is_none());
            }
        }
        assert!(validate_answer("bad JSON", result()).is_none());
    }
    struct Fake {
        replies: std::collections::VecDeque<Result<Option<String>, ()>>,
        calls: usize,
    }
    impl Chat for Fake {
        fn complete(&mut self, _: &str, _: &str, _: &str) -> Result<Option<String>, ()> {
            self.calls += 1;
            self.replies.pop_front().unwrap()
        }
    }
    #[test]
    fn help_chat_question_failure_preserves_client_and_fatal_retires() {
        let index = Bm25Index::build(PAGES);
        for response in [Ok(None), Ok(Some("bad JSON".into())), Err(())] {
            let fatal = response.is_err();
            let mut client: Option<Box<dyn Chat>> = Some(Box::new(Fake {
                replies: [response].into(),
                calls: 0,
            }));
            let (r, retired) =
                answer_question(&index, "help", &mut client, &WorkerLifetime::default());
            assert!(!r.places.is_empty());
            assert_eq!(client.is_none(), fatal);
            assert_eq!(retired.is_some(), fatal);
        }
    }
    #[test]
    fn help_chat_excerpts_only_include_sent_places() {
        let (_, places) = excerpts(result().places, "help");
        assert_eq!(places.len(), 2);
        let mut long = result();
        for _ in 0..4 {
            long.places.extend(result().places);
        }
        let (context, places) = excerpts(long.places, "help");
        assert_eq!(places.len(), 4);
        assert!(context.starts_with("[1] help > help\n"));
    }
    #[test]
    fn help_chat_prompts_match_python_evaluation() {
        let py = include_str!("../scripts/help-llm-eval/run_help_eval.py").replace("\r\n", "\n");
        for (name, expected) in [
            ("TERMS_SYSTEM", TERMS_SYSTEM),
            ("ANSWER_SYSTEM_JSON", ANSWER_SYSTEM_JSON),
        ] {
            let prefix = format!("{name} = (");
            let block = py
                .split(prefix.as_str())
                .nth(1)
                .unwrap()
                .split("\n)")
                .next()
                .unwrap();
            let text = block
                .lines()
                .map(str::trim)
                .filter(|s| s.starts_with('"'))
                .map(|s| serde_json::from_str::<String>(s).unwrap())
                .collect::<String>();
            assert_eq!(text, expected);
        }
    }
    #[cfg(windows)]
    mod gpu_tests {
        use super::*;
        #[cfg(windows)]
        #[test]
        #[ignore = "Quality evaluation: explicit worker/model and output paths required"]
        fn help_chat_product_eval() {
            use crate::ai::chat_worker::{ChatWorkerClient, LoadRequest};
            use std::io::Write;
            let env = |key| std::env::var_os(key).expect(key);
            let mut c =
                ChatWorkerClient::start_at(std::path::Path::new(&env("MIV_HELP_EVAL_WORKER")))
                    .unwrap();
            c.hello().unwrap();
            c.load(&LoadRequest {
                model_path: env("MIV_HELP_EVAL_MODEL").into(),
                device_luid: std::env::var("MIV_HELP_EVAL_LUID").unwrap_or_default(),
                cpu_threads: 4,
            })
            .unwrap();
            let mut client: Option<Box<dyn Chat>> = Some(Box::new(c));
            let questions: Vec<serde_json::Value> =
                serde_json::from_slice(&std::fs::read(env("MIV_HELP_EVAL_QUESTIONS")).unwrap())
                    .unwrap();
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(env("MIV_HELP_EVAL_OUT"))
                .unwrap();
            let index = cached_index();
            for q in questions {
                let question = q["q"]
                    .as_str()
                    .unwrap()
                    .trim()
                    .chars()
                    .take(200)
                    .collect::<String>();
                let (r, retired) =
                    answer_question(index, &question, &mut client, &WorkerLifetime::default());
                writeln!(out,"{}",serde_json::json!({"id":q["id"],"terms":r.terms,"excerpt_ids":r.excerpt_ids,"answer":r.answer,"cited":r.cited,"places":r.places.iter().map(|p|p.section.id).collect::<Vec<_>>(),"status":r.status,"llm_retired":retired.is_some()})).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    struct Fake {
        responses: std::collections::VecDeque<Result<Option<String>, ()>>,
    }
    impl Chat for Fake {
        fn complete(&mut self, _: &str, _: &str, _: &str) -> Result<Option<String>, ()> {
            self.responses
                .pop_front()
                .expect("unexpected extra complete")
        }
    }
    static PAGES: &[HelpPage] = &[HelpPage {
        id: "p",
        title: "help",
        sections: &[HelpSection {
            id: "p#a",
            heading: "help",
            parts: &["help"],
            aliases: &[],
        }],
    }];
    #[test]
    fn idle_prepare_help_chat_waits_for_quiet_and_search_only_does_not() {
        use std::time::Duration;
        for cancelled in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let index = Bm25Index::build(PAGES);
            let (search_tx, search_rx) = mpsc::channel();
            let (events, results) = mpsc::channel();
            search_tx
                .send(Command::Configure(Configure::SearchOnly(None)))
                .unwrap();
            drop(search_tx);
            run_session_with_factory(
                search_rx,
                events,
                &WorkerLifetime::default(),
                || {},
                || &index,
                |_, _, _| panic!("search only starts no model"),
            );
            assert!(matches!(
                results.recv().unwrap(),
                Event::Ready(Mode::SearchOnly(None))
            ));
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);

            let (tx, commands) = mpsc::channel();
            let (events, results) = mpsc::channel();
            let (started, model_started) = mpsc::channel();
            let lifetime = Arc::new(WorkerLifetime::default());
            let worker_lifetime = lifetime.clone();
            tx.send(Command::Configure(Configure::Chat {
                model_path: "fictional.gguf".into(),
                device_luid: String::new(),
                hold: Some(Arc::new(app.idle_prepare.owner.hold())),
            }))
            .unwrap();
            let worker = std::thread::spawn(move || {
                let index = Bm25Index::build(PAGES);
                run_session_with_factory(
                    commands,
                    events,
                    &worker_lifetime,
                    || {},
                    || &index,
                    move |_, _, _| {
                        started.send(()).unwrap();
                        Ok(Box::new(Fake {
                            responses: Default::default(),
                        }))
                    },
                );
            });
            app.idle_prepare.owner.wait_for_hold_waiter_for_test();
            assert!(model_started.try_recv().is_err());
            assert!(results.try_recv().is_err());
            lifetime.exit.store(cancelled, Ordering::Release);
            app.idle_prepare.stop();
            release.send(()).unwrap();
            if !cancelled {
                model_started.recv_timeout(Duration::from_secs(10)).unwrap();
                assert!(matches!(
                    results.recv_timeout(Duration::from_secs(10)).unwrap(),
                    Event::Ready(Mode::Chat)
                ));
                assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
            }
            drop(tx);
            worker.join().unwrap();
            if cancelled {
                assert!(model_started.try_recv().is_err());
            }
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
            exit.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    }

    #[test]
    fn help_chat_session_ready_once_question_failure_then_answer_and_retirement() {
        for fatal in [false, true] {
            let (tx, commands) = mpsc::channel();
            let (events, rx) = mpsc::channel();
            tx.send(Command::Configure(Configure::Chat {
                hold: None,
                model_path: "fake".into(),
                device_luid: String::new(),
            }))
            .unwrap();
            tx.send(Command::Configure(Configure::SearchOnly(None)))
                .unwrap();
            for request_id in 1..=2 {
                tx.send(Command::Ask {
                    request_id,
                    question: "help".into(),
                })
                .unwrap();
            }
            drop(tx);
            let replies = if fatal {
                vec![Err(())]
            } else {
                vec![
                    Ok(None),
                    Ok(Some(r#"["help"]"#.into())),
                    Ok(Some(r#"{"found":true,"answer":"help","cited":[1]}"#.into())),
                ]
            };
            let index = Bm25Index::build(PAGES);
            run_session_with_factory(
                commands,
                events,
                &WorkerLifetime::default(),
                || {},
                || &index,
                move |_, _, _| {
                    Ok(Box::new(Fake {
                        responses: replies.into(),
                    }))
                },
            );
            assert!(matches!(rx.recv().unwrap(), Event::Ready(Mode::Chat)));
            let Event::Result {
                request_id,
                result,
                llm_retired,
            } = rx.recv().unwrap()
            else {
                panic!()
            };
            assert_eq!(request_id, 1);
            assert_eq!(llm_retired.is_some(), fatal);
            assert_eq!(result.places.len(), 1);
            let Event::Result {
                request_id,
                result,
                llm_retired,
            } = rx.recv().unwrap()
            else {
                panic!()
            };
            assert_eq!(request_id, 2);
            assert!(llm_retired.is_none());
            assert_eq!(
                result.status,
                if fatal {
                    AnswerStatus::SearchOnly
                } else {
                    AnswerStatus::Answer
                }
            );
            assert!(rx.try_recv().is_err());
        }
    }
    #[test]
    fn help_chat_window_preparing_ready_working_idle_then_retired() {
        let (mut w, commands, events, _) = test_window(None);
        w.input = "help".into();
        assert!(w.submit());
        events.send(Event::Ready(Mode::Chat)).unwrap();
        w.poll();
        assert_eq!(w.mode, Mode::Chat);
        assert!(matches!(w.phase, HelpAskPhase::Working { request_id: 1 }));
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Ask { request_id: 1, .. })
        ));
        events
            .send(Event::Result {
                request_id: 1,
                result: HelpAskResult::default(),
                llm_retired: Some(SearchOnlyReason::LlmFailed),
            })
            .unwrap();
        w.poll();
        assert_eq!(w.phase, HelpAskPhase::Idle);
        assert_eq!(w.mode, Mode::SearchOnly(Some(SearchOnlyReason::LlmFailed)));
    }
}

#[cfg(test)]
mod excerpt_budget_tests {
    use super::*;
    struct TermsOnly(usize);
    impl Chat for TermsOnly {
        fn complete(&mut self, kind: &str, _: &str, _: &str) -> Result<Option<String>, ()> {
            assert_eq!(kind, "terms");
            self.0 += 1;
            Ok(Some(r#"["help"]"#.into()))
        }
    }
    #[test]
    fn help_chat_no_excerpts_never_requests_answer() {
        let index = Bm25Index::build(&[]);
        let mut fake = TermsOnly(0);
        let r = ask(&index, "help", &mut fake, &WorkerLifetime::default())
            .unwrap()
            .unwrap();
        assert_eq!(r.status, AnswerStatus::NoExcerpts);
        assert!(r.places.is_empty());
        assert_eq!(fake.0, 1);
    }
    #[test]
    fn help_chat_excerpt_budget_does_not_fill_with_unsent_hits() {
        let text: &'static str = Box::leak("help ".repeat(500).into_boxed_str());
        let parts: &'static [&'static str] = Box::leak(vec![text].into_boxed_slice());
        let sections: &'static [HelpSection] = Box::leak(
            vec![HelpSection {
                id: "p#a",
                heading: "help",
                parts,
                aliases: &[],
            }]
            .into_boxed_slice(),
        );
        let page: &'static HelpPage = Box::leak(Box::new(HelpPage {
            id: "p",
            title: "help",
            sections,
        }));
        let hits = vec![
            SectionRef {
                page,
                section: &sections[0],
                score: 1.0
            };
            4
        ];
        let (context, places) = excerpts(hits, "help");
        assert_eq!(places.len(), 3);
        assert!(!context.contains("[4]"));
        assert!(context.chars().count() < 4800);
    }
}

#[cfg(test)]
mod revision_tests {
    use super::*;
    static PAGES: &[HelpPage] = &[HelpPage {
        id: "p",
        title: "help",
        sections: &[HelpSection {
            id: "p#a",
            heading: "help",
            parts: &["help"],
            aliases: &[],
        }],
    }];
    #[test]
    fn help_prepare_close_stops_at_each_boundary() {
        for stop in 0..=5 {
            let (window, _commands, _events, lifetime) = test_window(None);
            let window = std::cell::RefCell::new(Some(window));
            let trace = std::cell::RefCell::new(Vec::new());
            let drops = std::rc::Rc::new(std::cell::Cell::new(0));
            struct Client(std::rc::Rc<std::cell::Cell<usize>>);
            impl Drop for Client {
                fn drop(&mut self) {
                    self.0.set(self.0.get() + 1);
                }
            }
            let step = |n| {
                trace.borrow_mut().push(n);
                if n == stop {
                    window.borrow_mut().take();
                }
                Ok(())
            };
            if stop == 0 {
                window.borrow_mut().take();
            }
            let result = prepare_client(
                &lifetime,
                || step(1),
                |_| {
                    step(2)?;
                    Ok(Client(drops.clone()))
                },
                |_| step(3),
                |_| step(4),
                |_| step(5),
            );
            assert!(result.is_err());
            assert_eq!(*trace.borrow(), (1..=stop).collect::<Vec<_>>());
            assert_eq!(drops.get(), usize::from(stop >= 2));
        }
    }
    #[test]
    fn help_prepare_hello_load_failure_answers_queued_question_once() {
        for fail in [4, 5] {
            let (mut window, commands, events, lifetime) = test_window(None);
            window.input = "help".into();
            assert!(window.submit());
            let (tx, rx) = mpsc::channel();
            tx.send(Command::Configure(Configure::Chat {
                hold: None,
                model_path: "fake".into(),
                device_luid: String::new(),
            }))
            .unwrap();
            let index = Bm25Index::build(PAGES);
            // Run preparation separately to let the UI consume Ready and release its queued question.
            let (ready_tx, ready_rx) = mpsc::channel();
            let started = std::thread::spawn(move || {
                run_session_with_factory(
                    rx,
                    ready_tx,
                    &WorkerLifetime::default(),
                    || {},
                    || &index,
                    |_, _, life| {
                        prepare_client(
                            life,
                            || Ok(()),
                            |_| Ok(()),
                            |_| Ok(()),
                            |_| if fail == 4 { Err(()) } else { Ok(()) },
                            |_| {
                                assert_eq!(fail, 5, "load called after hello failure");
                                Err(())
                            },
                        )?;
                        unreachable!()
                    },
                );
            });
            let Event::Ready(mode) = ready_rx.recv().unwrap() else {
                panic!()
            };
            assert_eq!(mode, Mode::SearchOnly(Some(SearchOnlyReason::LlmFailed)));
            events.send(Event::Ready(mode)).unwrap();
            window.poll();
            tx.send(
                commands
                    .try_recv()
                    .expect("queued question was not released"),
            )
            .unwrap();
            drop(tx);
            let result = ready_rx.recv().unwrap();
            assert!(matches!(
                &result,
                Event::Result {
                    request_id: 1,
                    llm_retired: None,
                    ..
                }
            ));
            events.send(result).unwrap();
            window.poll();
            assert_eq!(window.phase, HelpAskPhase::Idle);
            assert!(window.last_result.as_ref().unwrap().places.len() == 1);
            started.join().unwrap();
            assert!(ready_rx.try_recv().is_err());
            assert!(commands.try_recv().is_err());
            drop(lifetime);
        }
    }
    struct AnswerFake {
        reply: Option<Result<Option<String>, ()>>,
        close: Option<Box<dyn FnOnce()>>,
    }
    impl Chat for AnswerFake {
        fn complete(&mut self, kind: &str, _: &str, _: &str) -> Result<Option<String>, ()> {
            if kind == "terms" {
                if let Some(close) = self.close.take() {
                    close();
                }
                return Ok(Some(r#"["help"]"#.into()));
            }
            self.reply.take().expect("duplicate answer")
        }
    }
    #[test]
    fn help_answer_phase_question_failures_preserve_client_fatal_retires() {
        let index = Bm25Index::build(PAGES);
        for reply in [Ok(None), Ok(Some("bad JSON".into())), Err(())] {
            let fatal = reply.is_err();
            let mut client: Option<Box<dyn Chat>> = Some(Box::new(AnswerFake {
                reply: Some(reply),
                close: None,
            }));
            let (r, retired) =
                answer_question(&index, "help", &mut client, &WorkerLifetime::default());
            assert_eq!(retired.is_some(), fatal);
            assert_eq!(client.is_none(), fatal);
            assert_eq!(r.places.len(), 1);
            if !fatal {
                assert_eq!(r.status, AnswerStatus::QuestionFailed);
            }
        }
    }
    #[test]
    fn help_close_after_terms_never_starts_answer() {
        let (window, _commands, _events, life) = test_window(None);
        let mut fake = AnswerFake {
            reply: None,
            close: Some(Box::new(move || drop(window))),
        };
        assert!(ask(&Bm25Index::build(PAGES), "help", &mut fake, &life).is_err());
    }
    #[test]
    fn help_blank_answer_is_no_citation_and_nonblank_is_trimmed() {
        for text in [
            r#"{"found":true,"answer":"","cited":[1]}"#,
            r#"{"found":true,"answer":" \n ","cited":[1]}"#,
        ] {
            let result = HelpAskResult {
                places: Bm25Index::build(PAGES).search("help", &[], 1),
                ..Default::default()
            };
            let result = validate_answer(text, result).unwrap();
            assert_eq!(result.status, AnswerStatus::NoCitation);
            assert!(result.answer.is_none());
            assert!(result.cited.is_empty());
        }
        let result = HelpAskResult {
            places: Bm25Index::build(PAGES).search("help", &[], 1),
            ..Default::default()
        };
        let result = validate_answer(
            r#"{"found":true,"answer":"  answer  ","cited":[1]}"#,
            result,
        )
        .unwrap();
        assert_eq!(result.answer.as_deref(), Some("answer"));
    }
    #[cfg(windows)]
    #[test]
    fn help_closed_preparation_does_not_log_failure_or_emit_ready() {
        let (tx, commands) = mpsc::channel();
        let (events, rx) = mpsc::channel();
        tx.send(Command::Configure(Configure::Chat {
            hold: None,
            model_path: "fake".into(),
            device_luid: String::new(),
        }))
        .unwrap();
        drop(tx);
        let index = Bm25Index::build(&[]);
        let (_, lines) = crate::logger::capture_for_test(|| {
            run_session_with_factory(
                commands,
                events,
                &WorkerLifetime::default(),
                || panic!("repaint after close"),
                || &index,
                |_, _, life| {
                    life.terminate();
                    Err(())
                },
            )
        });
        assert!(rx.try_recv().is_err());
        assert!(!lines.iter().any(|s| s.contains("preparation failed")));
    }
    #[cfg(windows)]
    #[test]
    fn help_fatal_detail_is_not_copied_by_product_failure_path() {
        let mut client: Option<Box<dyn Chat>> = Some(Box::new(
            crate::ai::chat_worker::fake_loaded_for_test("fatal"),
        ));
        let ((_, retired), lines) = crate::logger::capture_for_test(|| {
            answer_question(
                &Bm25Index::build(PAGES),
                "QUESTION_PRIVATE_MARKER",
                &mut client,
                &WorkerLifetime::default(),
            )
        });
        assert!(retired.is_some());
        assert!(client.is_none());
        assert!(lines.iter().any(|s| s.contains("chat retired")));
        assert!(lines.iter().all(|s| !s.contains("PRIVATE_MARKER")));
    }
}
