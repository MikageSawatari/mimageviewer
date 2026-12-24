//! Independent AI integration window and worker-only registration lifecycle.
use crate::agent_ipc::changes::ChangeRecord;
use crate::agent_registration::{self as backend, Action, AppTarget, RegistrationState};
use crate::app::App;
use crate::settings::{AgentLevel, PermissionSnapshot, Settings};
use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, mpsc};

pub(crate) type RegistrationDetectionResult =
    Result<(backend::RegistrationEnvironment, backend::Detection), String>;
pub(crate) type RegistrationDetectionReceiver = mpsc::Receiver<RegistrationDetectionResult>;

/// The window and Help submenu share capture, mock injection and completion handling.
pub(crate) fn spawn_registration_detection(
    ctx: &egui::Context,
    #[cfg(test)] mock: Option<&MockBackend>,
) -> RegistrationDetectionReceiver {
    let (tx, rx) = mpsc::channel();
    #[cfg(test)]
    {
        let mock = mock.expect(
            "headless AI registration detection requires an explicitly injected mock backend",
        );
        let _ = tx.send(Ok((mock.env.clone(), mock.detection.clone())));
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        return rx;
    }
    #[cfg(not(test))]
    {
        let repaint = ctx.clone();
        if std::thread::Builder::new()
            .name("agent-registration-detect".into())
            .spawn(move || {
                let result = backend::RegistrationEnvironment::capture().map(|env| {
                    let detection = backend::detect(&env);
                    (env, detection)
                });
                let _ = tx.send(result);
                repaint.request_repaint_of(egui::ViewportId::ROOT);
            })
            .is_err()
        {
            crate::logger::log("agent-registration detection worker start failed");
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        rx
    }
}

pub(crate) fn poll_registration_detection(
    rx: &RegistrationDetectionReceiver,
) -> Option<RegistrationDetectionResult> {
    match rx.try_recv() {
        Ok(result) => Some(result),
        Err(mpsc::TryRecvError::Disconnected) => Some(Err("確認に失敗しました".into())),
        Err(mpsc::TryRecvError::Empty) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PermissionSelection {
    level: AgentLevel,
    thumbnails: bool,
    gps: bool,
    sidecars: bool,
    ai_captions: bool,
    auto_tags: bool,
    transcripts: bool,
    current_view: bool,
    settings: bool,
}

impl From<&Settings> for PermissionSelection {
    fn from(s: &Settings) -> Self {
        Self {
            level: s.agent_level,
            thumbnails: s.agent_show_thumbnails,
            gps: s.agent_show_gps,
            sidecars: s.agent_show_sidecars,
            ai_captions: s.agent_show_ai_captions,
            auto_tags: s.agent_show_auto_tags,
            transcripts: s.agent_show_transcripts,
            current_view: s.agent_show_current_view,
            settings: s.agent_allow_settings,
        }
    }
}

impl From<PermissionSelection> for PermissionSnapshot {
    fn from(selection: PermissionSelection) -> Self {
        Self {
            level: selection.level,
            thumbnails: selection.thumbnails,
            gps: selection.gps,
            sidecars: selection.sidecars,
            ai_captions: selection.ai_captions,
            auto_tags: selection.auto_tags,
            transcripts: selection.transcripts,
            current_view: selection.current_view,
            settings: selection.settings,
        }
    }
}

const PERMISSION_SAVE_FAILED_MESSAGE: &str =
    "AI 連携の設定を保存できませんでした。再起動すると今回の変更が残らない可能性があります。";

struct PermissionSaveQueue {
    latest_seq: u64,
    pending: Option<(u64, PermissionSnapshot)>,
    running: bool,
    closed: bool,
}

struct PermissionSaveOutcome {
    seq: u64,
    result: Result<(), String>,
}

enum PermissionSavePoll {
    None,
    Failed(String),
    Disconnected(bool),
}

type PermissionPersistFn =
    Box<dyn Fn(PermissionSnapshot, &dyn Fn() -> bool) -> Result<(), String> + Send + 'static>;

/// Single background writer for AI integration permissions.
///
/// Uses a latest-value slot so rapid consecutive toggles coalesce and never
/// persist out of order. Lives on `App` (independent of dialog visibility) so
/// closing the window right after a toggle still delivers failure notices.
pub(crate) struct AgentPermissionSaver {
    queue: Arc<(Mutex<PermissionSaveQueue>, Condvar)>,
    outcomes: mpsc::Receiver<PermissionSaveOutcome>,
    latest_seq: u64,
    in_flight: bool,
    #[cfg(test)]
    worker: Option<std::thread::JoinHandle<()>>,
}

impl AgentPermissionSaver {
    fn spawn(ctx: &egui::Context) -> Result<Self, String> {
        Self::spawn_with_persist(
            ctx,
            Box::new(|snapshot, should_skip| {
                crate::settings::save_agent_permission_worker(snapshot, should_skip)
            }),
        )
    }

    fn spawn_with_persist(
        ctx: &egui::Context,
        persist: PermissionPersistFn,
    ) -> Result<Self, String> {
        let queue = Arc::new((
            Mutex::new(PermissionSaveQueue {
                latest_seq: 0,
                pending: None,
                running: false,
                closed: false,
            }),
            Condvar::new(),
        ));
        let (tx, rx) = mpsc::channel();
        let worker_queue = Arc::clone(&queue);
        let repaint = ctx.clone();
        let handle = std::thread::Builder::new()
            .name("agent-permission-save".into())
            .spawn(move || {
                run_permission_save_worker(worker_queue, tx, repaint, persist);
            })
            .map_err(|error| error.to_string())?;
        #[cfg(not(test))]
        let _ = handle;
        Ok(Self {
            queue,
            outcomes: rx,
            latest_seq: 0,
            in_flight: false,
            #[cfg(test)]
            worker: Some(handle),
        })
    }

    fn enqueue(&mut self, snapshot: PermissionSnapshot) {
        let (lock, cv) = &*self.queue;
        let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
        state.latest_seq = state.latest_seq.wrapping_add(1).max(1);
        let seq = state.latest_seq;
        state.pending = Some((seq, snapshot));
        self.latest_seq = seq;
        self.in_flight = true;
        cv.notify_all();
    }

    fn poll(&mut self) -> PermissionSavePoll {
        let mut latest_failure = None;
        loop {
            match self.outcomes.try_recv() {
                Ok(outcome) => {
                    if outcome.seq == self.latest_seq {
                        self.in_flight = false;
                        latest_failure = outcome.result.err();
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    return match latest_failure {
                        Some(error) => PermissionSavePoll::Failed(error),
                        None => PermissionSavePoll::None,
                    };
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    let had_in_flight = self.in_flight;
                    self.in_flight = false;
                    return match latest_failure {
                        Some(error) => PermissionSavePoll::Failed(error),
                        None => PermissionSavePoll::Disconnected(had_in_flight),
                    };
                }
            }
        }
    }

    pub(crate) fn close(&self) {
        let (lock, cv) = &*self.queue;
        let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
        state.closed = true;
        state.pending = None;
        cv.notify_all();
    }

    #[cfg(test)]
    fn wait_idle_for_test(&mut self) {
        let closed = {
            let (lock, cv) = &*self.queue;
            let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
            while !state.closed && (state.running || state.pending.is_some()) {
                state = cv.wait(state).unwrap_or_else(|p| p.into_inner());
            }
            state.closed
        };
        if closed && let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AgentPermissionSaver {
    fn drop(&mut self) {
        self.close();
        // Tests drop App directly before AppTestEnv clears the disposable
        // data-dir override and asserts no settings-family leases remain.
        // Production UI never joins worker threads.
        #[cfg(test)]
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

struct RunningGuard<'a>(&'a (Mutex<PermissionSaveQueue>, Condvar));

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        let (lock, cv) = self.0;
        let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
        state.running = false;
        if std::thread::panicking() {
            state.closed = true;
            state.pending = None;
        }
        cv.notify_all();
    }
}

fn run_permission_save_worker(
    queue: Arc<(Mutex<PermissionSaveQueue>, Condvar)>,
    tx: mpsc::Sender<PermissionSaveOutcome>,
    repaint: egui::Context,
    persist: PermissionPersistFn,
) {
    loop {
        let (seq, snapshot) = {
            let (lock, cv) = &*queue;
            let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if state.closed {
                    return;
                }
                if let Some(job) = state.pending.take() {
                    state.running = true;
                    break job;
                }
                state = cv.wait(state).unwrap_or_else(|p| p.into_inner());
            }
        };
        let _running = RunningGuard(&queue);
        let should_skip = || {
            let (lock, _) = &*queue;
            let state = lock.lock().unwrap_or_else(|p| p.into_inner());
            state.closed || state.latest_seq != seq
        };
        if should_skip() {
            continue;
        }
        let started = crate::perf::is_enabled().then(std::time::Instant::now);
        let result = persist(snapshot, &should_skip);
        if let Some(started) = started {
            crate::perf::event(
                "agent",
                "permission_save",
                None,
                seq,
                &[
                    (
                        "ms",
                        serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("ok", serde_json::json!(result.is_ok())),
                ],
            );
        }
        if should_skip() {
            continue;
        }
        let _ = tx.send(PermissionSaveOutcome { seq, result });
        repaint.request_repaint_of(egui::ViewportId::ROOT);
    }
}

enum DetectionState {
    Unchecked,
    Checking(
        mpsc::Receiver<Result<(backend::RegistrationEnvironment, backend::Detection), String>>,
    ),
    Ready(backend::RegistrationEnvironment, backend::Detection),
    Failed(String),
}

/// One owner from opening confirmation until the write result is adopted.
enum RegistrationOperation {
    Confirming {
        env: backend::RegistrationEnvironment,
        request: backend::WriteRequest,
        opened_frame: u64,
    },
    Writing {
        target: AppTarget,
        rx: mpsc::Receiver<Result<String, String>>,
    },
}

#[cfg(test)]
pub(crate) struct MockBackend {
    pub(crate) env: backend::RegistrationEnvironment,
    pub(crate) detection: backend::Detection,
    pub(crate) write_result: Result<String, String>,
    pub(crate) writes: usize,
}

pub(crate) struct AgentIntegrationState {
    detection: DetectionState,
    operation: Option<RegistrationOperation>,
    feedback: Option<(AppTarget, Result<String, String>)>,
    instructions: Option<AppTarget>,
    recent: Vec<(String, String, String)>,
    changes: Vec<Arc<ChangeRecord>>,
    #[cfg(test)]
    mock_backend: Option<MockBackend>,
    #[cfg(test)]
    dialog_scroll: Option<crate::test_ui::scroll_layout::ScrollLayout>,
    #[cfg(test)]
    pub(super) page_scroll: Option<crate::test_ui::scroll_layout::ScrollLayout>,
}

impl AgentIntegrationState {
    fn new() -> Self {
        Self {
            detection: DetectionState::Unchecked,
            operation: None,
            feedback: None,
            instructions: None,
            recent: Vec::new(),
            changes: Vec::new(),
            #[cfg(test)]
            mock_backend: None,
            #[cfg(test)]
            dialog_scroll: None,
            #[cfg(test)]
            page_scroll: None,
        }
    }

    fn start_detection(&mut self, ctx: &egui::Context) {
        if self.operation.is_some() || matches!(self.detection, DetectionState::Checking(_)) {
            return;
        }
        self.detection = DetectionState::Checking(spawn_registration_detection(
            ctx,
            #[cfg(test)]
            self.mock_backend.as_ref(),
        ));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let DetectionState::Checking(rx) = &self.detection {
            if let Some(result) = poll_registration_detection(rx) {
                self.detection = match result {
                    Ok((env, result)) => DetectionState::Ready(env, result),
                    Err(error) => DetectionState::Failed(error),
                };
            } else {
                ctx.request_repaint_after_for(
                    std::time::Duration::from_millis(100),
                    egui::ViewportId::ROOT,
                );
            }
        }
        if let Some(RegistrationOperation::Writing { target, rx }) = &self.operation {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("登録の処理に失敗しました".into()))
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after_for(
                        std::time::Duration::from_millis(100),
                        egui::ViewportId::ROOT,
                    );
                    None
                }
            };
            if let Some(result) = result {
                self.feedback = Some((*target, result));
                self.operation = None;
                self.start_detection(ctx);
            }
        }
    }

    fn confirm(&mut self, target: AppTarget, action: Action, opened_frame: u64) {
        if self.operation.is_some() {
            return;
        }
        let DetectionState::Ready(env, detection) = &self.detection else {
            return;
        };
        let Some(row) = detection.apps.iter().find(|row| row.target == target) else {
            return;
        };
        let request = match action {
            Action::Register => detection
                .command
                .as_ref()
                .ok()
                .and_then(|command| row.write_request(action, command)),
            Action::Remove => row.remove_request(),
        };
        if let Some(request) = request {
            self.operation = Some(RegistrationOperation::Confirming {
                env: env.clone(),
                request,
                opened_frame,
            });
        }
    }

    fn submit(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        assert!(
            self.mock_backend.is_some(),
            "headless AI registration writes require an explicitly injected mock backend"
        );
        let Some(RegistrationOperation::Confirming { env, request, .. }) = self.operation.take()
        else {
            return;
        };
        let target = request.target;
        let (tx, rx) = mpsc::channel();
        self.operation = Some(RegistrationOperation::Writing { target, rx });
        #[cfg(test)]
        if let Some(mock) = &mut self.mock_backend {
            mock.writes += 1;
            let _ = tx.send(mock.write_result.clone());
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            return;
        }
        let repaint = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("agent-registration-write".into())
            .spawn(move || {
                let result = backend::write(&env, &request);
                if let Err(error) = &result {
                    crate::logger::log(format!("[agent-registration] {error}"));
                }
                let _ = tx.send(result);
                repaint.request_repaint_of(egui::ViewportId::ROOT);
            });
    }
}

fn draw_permission(ui: &mut egui::Ui, settings: &mut PermissionSelection) -> egui::Response {
    let response = egui::ComboBox::from_id_salt("agent_level")
        .selected_text(level_label(settings.level))
        .show_ui(ui, |ui| {
            for level in [
                AgentLevel::Disabled,
                AgentLevel::ReadOnly,
                AgentLevel::ReadAndOpen,
                AgentLevel::Organize,
            ] {
                ui.selectable_value(&mut settings.level, level, level_label(level));
            }
        });
    ui.add_space(8.0);
    response.response
}

fn level_label(level: AgentLevel) -> &'static str {
    match level {
        AgentLevel::Disabled => "無効",
        AgentLevel::ReadOnly => "読み取りのみ",
        AgentLevel::ReadAndOpen => "読み取りと、mIV で開く",
        AgentLevel::Organize => "整理まで: タグ・★・コレクションの変更",
    }
}

fn draw_images(ui: &mut egui::Ui, settings: &mut PermissionSelection) {
    ui.checkbox(&mut settings.thumbnails, "縮小画像を AI に見せる");
    ui.checkbox(&mut settings.gps, "撮影位置 (GPS) を AI に見せる");
    ui.checkbox(
        &mut settings.sidecars,
        "画像の横のファイル (JSON・TXT) の中身を AI に見せる",
    );
    ui.scope(|ui| {
        ui.spacing_mut().indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
        ui.indent("sidecar_description", |ui| {
            ui.add(egui::Label::new(
                "撮影位置などを含むことがあります。撮影位置 (GPS) の設定とは別に、この設定で中身を渡すかどうかを決めます。",
            ).wrap());
        });
    });
    ui.checkbox(&mut settings.ai_captions, "AI 説明文を AI に見せる");
    ui.scope(|ui| {
        // Match the checkbox's icon + text gap, including custom UI spacing.
        ui.spacing_mut().indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
        ui.indent("ai_caption_description", |ui| {
            ui.add(egui::Label::new(concat!(
                "ON にすると、AI アプリが AI 説明文 (説明文・画像内の文字・検索語) で検索でき、内容も受け取ります。",
                "画像内の文字には、氏名・連絡先などが含まれる場合があります。",
                "OFF でも、名前での検索結果から、本に AI 説明文があることを推測できる場合があります。",
            )).wrap());
        });
    });
    ui.checkbox(&mut settings.auto_tags, "AI が付けたタグを AI に見せる");
    ui.checkbox(&mut settings.transcripts, "文字起こしを AI に見せる");
    ui.scope(|ui| {
        ui.spacing_mut().indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
        ui.indent("transcript_description", |ui| {
            ui.add(egui::Label::new(
                "ON にすると、AI アプリが動画・音声の文字起こしを受け取ります。私的な会話や氏名が含まれる場合があります。",
            ).wrap());
        });
    });
    ui.checkbox(&mut settings.current_view, "今開いている場所を AI に見せる");
    ui.checkbox(&mut settings.settings, "設定の確認と変更を AI に任せる");
    ui.scope(|ui| {
        ui.spacing_mut().indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
        ui.indent("settings_description", |ui| {
            ui.add(egui::Label::new(egui::RichText::new(concat!(
                "環境設定の確認と変更 (外部ツールの登録、スタック用・操作スクリプトの読み書きを含む)、",
                "キー割り当て・リング・マウスボタン・ジェスチャーの変更、",
                "mIV Sound の並びの変更とプリセットの保存、",
                "お気に入りへの登録と索引の切り替えを、確認なしで行います。",
                "外部ツールは登録までで、実行するのはあなたが mIV で選んだときだけです。",
            )).weak()).wrap());
        });
    });
    ui.add_space(8.0);
}

#[derive(Debug)]
struct Exposure {
    shown: Vec<&'static str>,
    hidden: Vec<&'static str>,
    actions: Vec<&'static str>,
}

fn exposure(draft: PermissionSelection) -> Exposure {
    let mut result = Exposure {
        shown: vec!["使い方の説明 (マニュアルと同じ内容)"],
        hidden: vec![
            "画像・動画・音声の元データ",
            "PDF / ZIP の元のファイルのデータ (ページの縮小画像は上の設定の範囲で渡す)",
            "PDF のパスワード・リモート接続の暗証番号",
        ],
        actions: Vec::new(),
    };
    if draft.level == AgentLevel::Disabled {
        result
            .hidden
            .push("ファイルやライブラリの情報、今開いている場所、環境設定の内容を含む、mIV の中の情報すべて (AI 連携は無効です)");
        result.actions.push("なし");
        return result;
    }
    result.shown.extend([
        "ファイルの場所 (絶対パス)・名前・種類・大きさ・寸法・日時",
        "タグ・★・コレクション・本棚・閲覧履歴",
        "mIV の状態 (許可の設定・検索の対象の場所など)",
        "AI 連携の許可の状態は渡しますが、AI からは変えられません",
        "撮影日時・機種などの EXIF、AI 生成画像の生成情報 (PNG tEXt チャンク・EXIF UserComment)",
        "動画・音声に埋め込まれたタイトル・アーティスト・アルバム・説明文・元の URL・長さなど (作成日時は撮影時刻とは限りません)",
        "画像・動画に埋め込まれた投稿の情報 (投稿者・投稿日時・本文・URL など)",
    ]);
    if draft.thumbnails {
        result.shown.push("縮小画像 (長辺 1568 まで。小さな文字も読める大きさになる。補正・編集は反映しない。隠す編集をした画像は渡さない。動画・書庫の代表は渡さない)");
    } else {
        result.hidden.push("縮小画像");
    }
    if draft.gps {
        result.shown.push("撮影位置 (GPS)");
    } else {
        result.hidden.push("撮影位置 (GPS)");
    }
    if draft.sidecars {
        result
            .shown
            .push("画像の横のファイル (JSON・TXT) の中身 (撮影位置などを含むことがあります)");
    } else {
        result.hidden.push("画像の横のファイル (JSON・TXT) の中身");
    }
    if draft.ai_captions {
        result.shown.push("AI 説明文 (説明文・画像内の文字・検索語。表紙に固定した本文のページや ZIP の中の画像から読み取った文字も含む)");
    } else {
        result.hidden.push("AI 説明文");
    }
    if draft.auto_tags {
        result
            .shown
            .push("AI が付けたタグ (区分ごとの語・内容の区分・作成情報)");
    } else {
        result.hidden.push("AI が付けたタグ");
    }
    if draft.transcripts {
        result
            .shown
            .push("動画・音声の文字起こし (時刻つきの本文・作成情報)");
    } else {
        result.hidden.push("文字起こし");
    }
    if draft.current_view {
        result.shown.push("今開いている場所と表示中の項目");
    } else {
        result.hidden.push("今開いている場所と表示中の項目");
    }
    if draft.settings {
        result.shown.push("環境設定の項目と値・操作カスタマイズの割り当て・mIV Sound の並びと設定値 (起動時のフォルダや保存先などの場所、外部ツールの実行ファイルと引数、スタック用・操作スクリプトの本文を含む)");
        result.actions.extend([
            "環境設定の変更 (確認なし。環境設定の画面で変えたときと同じ結果になります)",
            "キー割り当て・リング・マウスボタン・ジェスチャーの変更 (確認なし)",
            "外部ツールの登録・変更・削除 (実行はしません)",
            "スタック用・操作スクリプトの書き換え (確認なし)",
            "mIV Sound の並びの変更とプリセットの保存 (確認なし)",
            "お気に入りへの登録、索引の切り替え (確認なし)",
        ]);
    } else {
        result
            .hidden
            .push("環境設定の項目と値・操作カスタマイズの割り当て・スタック用・操作スクリプトの本文・mIV Sound の並びと設定値");
    }
    result.actions.push("情報の読み取り・検索");
    if draft.level >= AgentLevel::ReadAndOpen {
        result.actions.push("mIV の画面で開く (表示が切り替わる)");
    }
    if draft.level >= AgentLevel::Organize {
        result
            .actions
            .push("タグ・★・コレクションの変更 (確認なし。1 回 500 件まで)");
    }
    result.actions.push("AI 連携の許可とリモート接続の暗証番号は変えられません。ツールバーの表示など、環境設定の外で変える設定や、フォントの変更・LUT の一覧の編集など一部の項目は、まだ変えられません");
    result
}

fn draw_exposure(ui: &mut egui::Ui, settings: &PermissionSelection) {
    let summary = exposure(*settings);
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
        for (title, lines) in [
            ("AI に見せるもの", &summary.shown),
            ("見せないもの", &summary.hidden),
            ("AI に許す操作", &summary.actions),
        ] {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(egui::RichText::new(title).strong());
                for line in lines {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label("・");
                        ui.add(egui::Label::new(*line).wrap().selectable(true));
                    });
                }
            });
            ui.add_space(4.0);
        }
    });
    ui.add_space(6.0);
    ui.label("この情報は、お使いの AI アプリ (Claude / ChatGPT) の提供元へ送られます。各社のプライバシーポリシーに従って扱われます。mIV の開発者には送られません。");
    ui.colored_label(
        ui.visuals().warn_fg_color,
        "許可の範囲とチェックで許した操作は、AI アプリの確認なしで実行されます。ここで選ぶ範囲とチェックが上限です。",
    );
    ui.add_space(12.0);
}

pub(super) fn draw_recent(ui: &mut egui::Ui, state: &AgentIntegrationState) {
    ui.label(egui::RichText::new("AI アプリが名乗った名前です。mIV を閉じると消えます。").weak());
    if state.recent.is_empty() {
        ui.label("まだ使われていません");
    } else {
        let _ = draw_recent_table(ui, &state.recent);
    }
    ui.add_space(12.0);
}

pub(super) fn draw_changes(ui: &mut egui::Ui, state: &AgentIntegrationState) {
    draw_changes_content(ui, state, false);
}

fn draw_changes_content(ui: &mut egui::Ui, state: &AgentIntegrationState, expanded: bool) {
    ui.label(egui::RichText::new("mIV を閉じると消えます。最新 100 回分を表示します。").weak());
    if state.changes.is_empty() {
        ui.label("変更の記録はありません");
    }
    for record in &state.changes {
        let seconds = record
            .at
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let heading = format!(
            "{}  {}  {} ({} 件)  {}",
            crate::app::format_details_timestamp(seconds, true),
            record.client_name,
            record.tool,
            record.counts.total(),
            record.summary
        );
        let id = ui.make_persistent_id(("agent_change", record.id));
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, expanded)
            .show_header(ui, |ui| {
                ui.add(egui::Label::new(heading).wrap().selectable(true));
            })
            .body(|ui| {
                if let Some(target) = collection_target_text(record) {
                    ui.add(egui::Label::new(target).wrap().selectable(true));
                }
                ui.add(
                    egui::Label::new(format!(
                        "変更 {} 件 / 変更なし {} 件 / 対象外 {} 件 / 処理中 {} 件 / 失敗 {} 件",
                        record.counts.changed,
                        record.counts.unchanged,
                        record.counts.skipped,
                        record.counts.queued,
                        record.counts.failed
                    ))
                    .wrap()
                    .selectable(true),
                );
                if ui.small_button("この変更をコピー").clicked() {
                    ui.ctx().copy_text(change_record_text(record));
                }
                for (index, row) in record.rows.iter().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.separator();
                        selectable_copy(ui, &change_row_copy_text(record, row));
                    });
                }
            });
    }
    ui.add_space(12.0);
}

fn change_row_text(row: &crate::agent_ipc::changes::ChangeRow) -> String {
    use crate::agent_ipc::changes::{ChangeRowOutcome, ChangeRowResult};
    let failure;
    let (before, after, result) = match &row.result {
        ChangeRowResult::Pending => ("処理中", "処理中", "処理中"),
        ChangeRowResult::Done(result) => (
            row.before.as_str(),
            row.after.as_str(),
            match result {
                ChangeRowOutcome::Changed => "変更",
                ChangeRowOutcome::Unchanged => "変更なし",
                ChangeRowOutcome::Text(text) => text.as_str(),
            },
        ),
        ChangeRowResult::Failed(error) => {
            failure = format!("失敗: {error}");
            (row.before.as_str(), row.after.as_str(), failure.as_str())
        }
    };
    format!(
        "項目: {}\n前の値: {}\n後の値: {}\n結果: {}",
        row.item, before, after, result
    )
}

fn collection_target_text(record: &ChangeRecord) -> Option<String> {
    record.collection.as_ref().map(|target| {
        format!(
            "コレクション: {}\nコレクション ID: {}",
            target.name, target.id
        )
    })
}

fn change_row_copy_text(
    record: &ChangeRecord,
    row: &crate::agent_ipc::changes::ChangeRow,
) -> String {
    let row = change_row_text(row);
    match collection_target_text(record) {
        Some(target) => format!("{target}\n{row}"),
        None => row,
    }
}

fn change_record_text(record: &ChangeRecord) -> String {
    let mut text = format!(
        "{} / {} / {} 件 / {}",
        record.client_name,
        record.tool,
        record.counts.total(),
        record.summary
    );
    if let Some(target) = collection_target_text(record) {
        text.push('\n');
        text.push_str(&target);
    }
    for row in &record.rows {
        text.push_str("\n\n");
        text.push_str(&change_row_text(row));
    }
    text
}

/// Each row receives the full page width, and advances by its tallest natural
/// cell. Never derive column widths from a Grid cell's remaining width.
fn draw_recent_table(
    ui: &mut egui::Ui,
    recent: &[(String, String, String)],
) -> Vec<[egui::Rect; 3]> {
    ui.columns(3, |columns| {
        for (column, title) in columns.iter_mut().zip(["名前", "版", "最後に使われた時刻"])
        {
            column.strong(title);
        }
    });
    recent
        .iter()
        .map(|(name, version, time)| {
            ui.columns(3, |columns| {
                let mut cells = [egui::Rect::NOTHING; 3];
                for (index, (column, text)) in
                    columns.iter_mut().zip([name, version, time]).enumerate()
                {
                    cells[index] = column
                        .add(egui::Label::new(text).wrap().selectable(true))
                        .rect;
                }
                cells
            })
        })
        .collect()
}

fn selectable_copy(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(text).wrap().selectable(true));
    if ui.small_button("コピー").clicked() {
        ui.ctx().copy_text(text.to_owned());
    }
}

fn open_codex_settings(
    state: &mut AgentIntegrationState,
    open: impl FnOnce(crate::external_links::OpenTarget) -> Result<(), String>,
) {
    // The open itself runs on the external-open worker (no Shell call on the UI
    // thread); a failure there arrives later as the shared external-open notice.
    // `open` returning Ok means only that the worker was started, so the
    // guidance is phrased conditionally ("設定が開いたら").
    let result = open(crate::external_links::OpenTarget::AiApp(
        crate::external_links::AiAppLink::CodexSettings,
    ))
    .map(|()| {
        "設定が開いたら、左の「連携」→「プラグイン」→「MCP」のタブを選んでください".to_owned()
    })
    .map_err(|error| format!("設定を開けませんでした: {error}"));
    state.feedback = Some((AppTarget::ChatGpt, result));
}

fn draw_app(
    ui: &mut egui::Ui,
    settings: &PermissionSelection,
    state: &mut AgentIntegrationState,
    target: AppTarget,
    sink: Option<&crate::external_links::FailureSink>,
) {
    ui.scope(|ui| {
    ui.push_id(target.name(), |ui| {
        let mut requested = None;
        match &state.detection {
            DetectionState::Unchecked | DetectionState::Checking(_) => { ui.label("確認中..."); }
            DetectionState::Failed(error) => { ui.colored_label(ui.visuals().error_fg_color, error); }
            DetectionState::Ready(_, detection) => {
                if let Some(row) = detection.apps.iter().find(|row| row.target == target) {
                    ui.label(match row.state {
                        RegistrationState::NotFound => "見つからない", RegistrationState::Unregistered => "未登録",
                        RegistrationState::Registered => "登録済み", RegistrationState::DifferentTarget => "登録先が違う",
                        RegistrationState::Unreadable => "設定ファイルを読めない", RegistrationState::Ambiguous => "自動登録できません",
                    });
                    if let Some(message) = &row.message { ui.colored_label(ui.visuals().warn_fg_color, message); }
                    if let Err(error) = &detection.command { ui.colored_label(ui.visuals().error_fg_color, error); }
                    let can_write = detection.command.is_ok() && row.can_write(Action::Register);
                    ui.horizontal_wrapped(|ui| {
                        let label = if row.state == RegistrationState::DifferentTarget { "登録し直す" } else { "登録する" };
                        if ui.add_enabled(can_write, egui::Button::new(label)).clicked() { requested = Some(Action::Register); }
                        if ui.add_enabled(row.can_remove(), egui::Button::new("登録を外す")).clicked() { requested = Some(Action::Remove); }
                    });
                }
            }
        }
        if settings.level == AgentLevel::Disabled { ui.label(egui::RichText::new("登録しても、許可の範囲を選ぶまで AI アプリからは使えません").weak()); }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!matches!(state.detection, DetectionState::Checking(_)), egui::Button::new("再確認")).clicked() { state.start_detection(ui.ctx()); }
            if ui.button("手順を見る").clicked() { state.instructions = if state.instructions == Some(target) { None } else { Some(target) }; }
            if target == AppTarget::ChatGpt && ui.button("設定を開く").clicked() {
                open_codex_settings(state, |target| crate::external_links::spawn_open(target, sink.cloned()));
            }
        });
        if let Some(action) = requested { state.confirm(target, action, ui.ctx().cumulative_frame_nr()); }
        if let Some((owner, result)) = &state.feedback {
            if *owner == target { match result { Ok(message) => { ui.label(message); }, Err(error) => { ui.colored_label(ui.visuals().error_fg_color, error); } } }
        }
        if state.instructions == Some(target) {
            ui.label(match target {
                AppTarget::ClaudeDesktop => "Claude を終了 → 設定ファイルに追記 → Claude を起動。Claude が読む設定ファイルは、Claude の 設定 →「デスクトップアプリ」→「拡張機能」の「管理」→「ローカル MCP サーバー」の「設定を編集」で開けます。下のパスと違う場合は、そちらに書いてください。確認の画面が出たら「常に許可」を選んでください。",
                AppTarget::ChatGpt => "設定 →「連携」→「プラグイン」の「MCP」のタブでサーバーを追加し (STDIO)、再起動してください。",
            });
            if let DetectionState::Ready(_, detection) = &state.detection {
                if let Some(row) = detection.apps.iter().find(|row| row.target == target) {
                    for path in &row.config_paths { selectable_copy(ui, &path.display().to_string()); }
                }
                if let Ok(command) = &detection.command { selectable_copy(ui, &command.snippet(target)); }
            }
        }
        ui.add_space(12.0);
    });
    });
}

impl App {
    pub(crate) fn open_agent_integration_dialog(&mut self) {
        if self.agent_integration_dialog.is_none() {
            self.agent_integration_dialog = Some(Box::new(AgentIntegrationState::new()));
        }
    }

    pub(crate) fn agent_registration_dialog_open(&self) -> bool {
        self.agent_integration_dialog
            .as_ref()
            .is_some_and(|state| state.operation.is_some())
    }

    pub(crate) fn show_agent_integration_dialog(&mut self, ctx: &egui::Context) {
        self.poll_agent_permission_saver();
        let Some(mut state) = self.agent_integration_dialog.take() else {
            return;
        };
        state.poll(ctx);
        if let Some(changes) = &self.agent_changes {
            let shared = changes.controller.records();
            if let Ok(records) = shared.try_lock() {
                state.changes = records.entries().to_vec();
            }
        }
        if matches!(state.detection, DetectionState::Unchecked) {
            state.start_detection(ctx);
        }
        if let Some(recent) = self
            .agent_recent_apps
            .as_ref()
            .and_then(|apps| apps.try_lock().ok())
        {
            state.recent = recent
                .entries()
                .iter()
                .map(|entry| {
                    let seconds = entry
                        .last_called
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64;
                    (
                        entry.client_name.clone(),
                        entry.client_version.clone(),
                        crate::app::format_details_timestamp(seconds, true),
                    )
                })
                .collect();
        }
        let enter = self.dialog_enter_pressed(ctx);
        let escape = self.dialog_escape_pressed(ctx);
        let ime_active = self.ime_input_active(ctx);
        let mut selected = PermissionSelection::from(&*self.settings);
        let sink = self.external_open_sink(ctx);
        let open = draw_window(ctx, &mut selected, &mut state, escape, false, Some(&sink));
        if selected != PermissionSelection::from(&*self.settings) {
            self.commit_agent_permissions(ctx, selected);
        }
        draw_registration_dialog(ctx, &mut state, enter, escape, ime_active);
        if open || state.operation.is_some() {
            self.agent_integration_dialog = Some(state);
        }
    }

    pub(crate) fn poll_agent_permission_saver(&mut self) {
        let Some(saver) = self.agent_permission_saver.as_deref_mut() else {
            return;
        };
        match saver.poll() {
            PermissionSavePoll::None => {}
            PermissionSavePoll::Failed(error) => {
                crate::logger::log(format!(
                    "agent integration: permission settings save failed: {error}"
                ));
                self.show_feedback_warning(PERMISSION_SAVE_FAILED_MESSAGE.into());
            }
            PermissionSavePoll::Disconnected(had_in_flight) => {
                self.agent_permission_saver = None;
                if had_in_flight {
                    crate::logger::log("agent integration: permission save worker disconnected");
                    self.show_feedback_warning(PERMISSION_SAVE_FAILED_MESSAGE.into());
                }
            }
        }
    }

    pub(crate) fn close_agent_permission_saver_for_exit(&mut self) {
        if let Some(saver) = self.agent_permission_saver.as_deref() {
            saver.close();
        }
    }

    fn commit_agent_permissions(&mut self, ctx: &egui::Context, permission: PermissionSelection) {
        if permission == PermissionSelection::from(&*self.settings) {
            return;
        }
        let snapshot = PermissionSnapshot::from(permission);
        self.settings.agent_level = permission.level;
        self.settings.agent_show_thumbnails = permission.thumbnails;
        self.settings.agent_show_gps = permission.gps;
        self.settings.agent_show_sidecars = permission.sidecars;
        self.settings.agent_show_ai_captions = permission.ai_captions;
        self.settings.agent_show_auto_tags = permission.auto_tags;
        self.settings.agent_show_transcripts = permission.transcripts;
        self.settings.agent_show_current_view = permission.current_view;
        self.settings.agent_allow_settings = permission.settings;
        // Publish immediately in memory so the next MCP request observes the new
        // permission and revocation epoch before the background worker writes SQLite.
        crate::settings_db::publish_live_agent_permission(snapshot);
        if self.agent_permission_saver.is_none() {
            match AgentPermissionSaver::spawn(ctx) {
                Ok(saver) => {
                    self.agent_permission_saver = Some(Box::new(saver));
                }
                Err(error) => {
                    crate::logger::log(format!(
                        "agent integration: permission save worker start failed: {error}"
                    ));
                    self.show_feedback_warning(PERMISSION_SAVE_FAILED_MESSAGE.into());
                    return;
                }
            }
        }
        if let Some(saver) = self.agent_permission_saver.as_deref_mut() {
            saver.enqueue(snapshot);
        }
    }

    #[cfg(test)]
    fn install_agent_permission_saver_for_test(&mut self, saver: AgentPermissionSaver) {
        self.agent_permission_saver = Some(Box::new(saver));
    }

    #[cfg(test)]
    fn flush_agent_permission_saver_for_test(&mut self) {
        if let Some(saver) = self.agent_permission_saver.as_deref_mut() {
            saver.wait_idle_for_test();
        }
        self.poll_agent_permission_saver();
    }
}

fn panel_scroll_style() -> egui::style::ScrollStyle {
    let mut scroll = egui::style::ScrollStyle::solid();
    scroll.bar_width = 10.0;
    scroll.bar_inner_margin = 8.0;
    scroll.bar_outer_margin = 2.0;
    scroll.foreground_color = true;
    scroll
}

fn draw_body(
    ui: &mut egui::Ui,
    settings: &mut PermissionSelection,
    state: &mut AgentIntegrationState,
    expanded: bool,
    sink: Option<&crate::external_links::FailureSink>,
) {
    let label = ui.label(egui::RichText::new("許可の範囲").strong());
    draw_permission(ui, settings).labelled_by(label.id);
    ui.label(egui::RichText::new("AI に渡す情報・任せる操作").strong());
    draw_images(ui, settings);
    ui.label(egui::RichText::new("AI に見せる範囲").strong());
    draw_exposure(ui, settings);
    ui.label(egui::RichText::new("最近使った AI アプリ").strong());
    draw_recent(ui, state);
    ui.label(egui::RichText::new("AI による変更").strong());
    if expanded {
        draw_changes_content(ui, state, true);
    } else {
        draw_changes(ui, state);
    }
    for target in [AppTarget::ClaudeDesktop, AppTarget::ChatGpt] {
        ui.label(egui::RichText::new(target.name()).strong());
        draw_app(ui, settings, state, target, sink);
    }
}

fn draw_window(
    ctx: &egui::Context,
    settings: &mut PermissionSelection,
    state: &mut AgentIntegrationState,
    escape: bool,
    expanded: bool,
    sink: Option<&crate::external_links::FailureSink>,
) -> bool {
    let blocked = state.operation.is_some();
    if blocked {
        egui::Popup::close_all(ctx);
    }
    let mut open = true;
    let mut close = false;
    let screen = ctx.content_rect();
    egui::Window::new("AI 連携")
        .id(egui::Id::unique("agent_integration_dialog"))
        .drag_area(egui::WindowDrag::Anywhere)
        .default_pos(screen.min + egui::vec2(60.0, 40.0))
        .default_width(860.0)
        .default_height((screen.height() - 100.0).max(100.0))
        .max_size((screen.size() - egui::vec2(80.0, 80.0)).max(egui::vec2(100.0, 100.0)))
        .resizable(true)
        .collapsible(false)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.spacing_mut().scroll = panel_scroll_style();
            let footer = super::startup_dialog_footer_height(ui, &["閉じる"], 6.0);
            let body_height = (ui.available_height() - footer).max(1.0);
            let output = egui::ScrollArea::vertical()
                .id_salt("agent_integration_body")
                .max_height(body_height)
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    draw_body(ui, settings, state, expanded, sink);
                });
            #[cfg(test)]
            {
                state.page_scroll = Some(crate::test_ui::scroll_layout::ScrollLayout::from_output(
                    &output,
                ));
            }
            #[cfg(not(test))]
            let _ = output;
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                close = ui.button("閉じる").clicked();
            });
        });
    blocked || state.operation.is_some() || (open && !escape && !close)
}

fn draw_registration_dialog(
    ctx: &egui::Context,
    state: &mut AgentIntegrationState,
    enter: bool,
    escape: bool,
    ime_active: bool,
) {
    let Some(operation) = &state.operation else {
        return;
    };
    egui::Popup::close_all(ctx);
    let modal = super::modal_backdrop::ModalWindow::new(egui::Id::unique(
        "agent_registration_confirmation",
    ));
    let backdrop_id = egui::Id::unique("agent_registration_backdrop");
    modal.show_backdrop(ctx, backdrop_id);
    let enter = enter && modal.is_top_modal(ctx, backdrop_id);
    let escape = escape && modal.is_top_modal(ctx, backdrop_id);
    let writing = matches!(operation, RegistrationOperation::Writing { .. });
    // A sizing/layout pass can show the new window again within the opening
    // frame. Its initiating key must never double as confirmation/cancellation.
    let keyboard_allowed = matches!(operation,
        RegistrationOperation::Confirming { opened_frame, .. }
        if *opened_frame != ctx.cumulative_frame_nr());
    let mut open = true;
    let mut submit = false;
    let mut cancel = false;
    #[cfg(test)]
    let mut measured_scroll = None;
    let screen = ctx.content_rect();
    modal.window("AI アプリへの登録の確認")
        .default_pos(screen.min + egui::vec2(24.0, 24.0))
        .default_width((screen.width() - 80.0).clamp(160.0, 540.0))
        .max_size((screen.size() - egui::vec2(48.0, 48.0)).max(egui::vec2(100.0, 100.0)))
        .collapsible(false)
        .resizable(true)
        .close_button_enabled(!writing)
        .open(&mut open)
        .show(ctx, |ui| {
            let footer =
                super::startup_dialog_footer_height(ui, &["書き換える", "キャンセル"], 6.0);
            // Respect the current resize allocation as well as the viewport.
            // Include the separator so the footer cannot grow the Window again.
            let frame = egui::Frame::window(ui.style()).total_margin();
            let body_height =
                (screen.bottom() - 24.0 - frame.bottom - ui.cursor().top() - footer)
                    .min(ui.available_height() - footer)
                    .max(1.0);
            ui.spacing_mut().scroll =
                super::non_overlapping_dialog_scroll_style(panel_scroll_style());
            let output = egui::ScrollArea::vertical()
                .id_salt("agent_registration_body")
                .max_height(body_height)
                .min_scrolled_height(0.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match operation {
                        RegistrationOperation::Confirming { request, .. } => {
                            ui.add(egui::Label::new(match request.change {
                                backend::RegistrationChange::Add => "mIV の登録項目 (mimageviewer) を追加します。ほかの設定の値は変えません。",
                                backend::RegistrationChange::Replace => "mIV の登録項目 (mimageviewer) を、今の mIV の場所に書き換えます。ほかの設定の値は変えません。",
                                backend::RegistrationChange::Remove => "mIV の登録項目 (mimageviewer) を削除します。ほかの設定の値は変えません。",
                                backend::RegistrationChange::Unchanged => "登録内容の変更はありません。",
                            }).wrap());
                            ui.add(egui::Label::new(match request.target {
                                AppTarget::ClaudeDesktop => "Claude Desktop を終了してから進めてください。",
                                AppTarget::ChatGpt => "ChatGPT (Codex) を終了してから進めてください。Codex CLI・IDE 拡張も同じ設定ファイルを使うので、使っている場合は終了してください。",
                            }).wrap());
                            selectable_copy(ui, &request.path.display().to_string());
                            ui.label("書き換え前の内容は、同じ場所に .mimageviewer.bak を付けた名前で残します。");
                        }
                        RegistrationOperation::Writing { .. } => {
                            ui.label("設定を書き換えています...");
                        }
                    }
                });
            #[cfg(test)]
            {
                measured_scroll = Some(crate::test_ui::scroll_layout::ScrollLayout::from_output(
                    &output,
                ));
            }
            #[cfg(not(test))]
            let _ = output;
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let confirm = ui.add_enabled(!writing, egui::Button::new("書き換える"));
                if registration_action_requested(&confirm, enter, keyboard_allowed, ime_active) {
                    submit = true;
                }
                let cancel_button = ui.add_enabled(!writing, egui::Button::new("キャンセル"));
                if registration_action_requested(
                    &cancel_button,
                    escape,
                    keyboard_allowed,
                    ime_active,
                ) {
                    cancel = true;
                }
            });
        });
    #[cfg(test)]
    {
        state.dialog_scroll = measured_scroll;
    }
    if !writing && (cancel || !open) {
        state.operation = None;
    } else if submit {
        state.submit(ctx);
    }
}

fn registration_action_requested(
    response: &egui::Response,
    dialog_key: bool,
    keyboard_allowed: bool,
    ime_active: bool,
) -> bool {
    let focus_allows_action = response
        .ctx
        .memory(|memory| memory.focused().is_none_or(|id| id == response.id));
    // As in first_setup_should_confirm, preserve pointer/accessibility clicks
    // while rejecting egui's synthesized Enter/Space click during composition.
    let ime_keyboard_click = ime_active
        && response.ctx.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    response.clicked_by(egui::PointerButton::Primary)
        || (keyboard_allowed && response.clicked() && !ime_keyboard_click)
        || (keyboard_allowed && focus_allows_action && dialog_key)
}

/// Fixed confirmation summary; no environment capture, filesystem access or workers.
#[doc(hidden)]
pub fn draw_agent_registration_snapshot_fixture(ui: &mut egui::Ui) {
    let mut state = registration_fixture_state(ui.ctx());
    draw_registration_dialog(ui.ctx(), &mut state, false, false, false);
}

fn registration_fixture_state(ctx: &egui::Context) -> AgentIntegrationState {
    let mut state = AgentIntegrationState::new();
    state.operation = Some(RegistrationOperation::Confirming {
        env: backend::RegistrationEnvironment {
            local_app_data: None,
            app_data: None,
            user_profile: None,
            codex_home: None,
            launcher_exe: None,
            current_exe: r"C:\mImageViewer\mimageviewer-core.exe".into(),
            data_dir: r"C:\mImageViewer\data".into(),
            working_dir: r"C:\mImageViewer".into(),
        },
        request: backend::WriteRequest {
            target: AppTarget::ClaudeDesktop,
            path: r"C:\Users\User\AppData\Roaming\Claude\claude_desktop_config.json".into(),
            action: Action::Register,
            command: backend::RegistrationCommand {
                command: String::new(),
                args: Vec::new(),
            },
            change: backend::RegistrationChange::Add,
        },
        opened_frame: ctx.cumulative_frame_nr(),
    });
    state
}

/// Manual-only permission section. All optional exposure remains at its default (off).
/// The generator crops after the auto-tags checkbox, using its actual response bounds.
#[doc(hidden)]
pub fn draw_agent_auto_tag_manual_fixture(ui: &mut egui::Ui) -> egui::Rect {
    let mut selection = PermissionSelection {
        level: AgentLevel::ReadOnly,
        thumbnails: false,
        gps: false,
        sidecars: false,
        ai_captions: false,
        auto_tags: false,
        transcripts: false,
        current_view: false,
        settings: false,
    };
    ui.scope(|ui| {
        ui.label(egui::RichText::new("AI に渡す情報・任せる操作").strong());
        draw_images(ui, &mut selection);
    })
    .response
    .rect
}

/// No environment capture, filesystem access, process enumeration, or workers.
pub fn draw_agent_integration_snapshot_fixture(ui: &mut egui::Ui, level: u8) {
    let mut settings = PermissionSelection {
        auto_tags: false,
        current_view: false,
        settings: false,

        level: AgentLevel::Disabled,
        thumbnails: false,
        gps: false,
        sidecars: false,
        ai_captions: false,
        transcripts: false,
    };
    settings.level = match level {
        0 => AgentLevel::Disabled,
        1 => AgentLevel::ReadOnly,
        2 => AgentLevel::ReadAndOpen,
        _ => AgentLevel::Organize,
    };
    settings.thumbnails = level >= 2;
    settings.gps = level >= 2;
    settings.sidecars = level >= 2;
    settings.ai_captions = level >= 2;
    settings.auto_tags = level >= 2;
    settings.transcripts = level >= 2;
    settings.current_view = level >= 2;
    settings.settings = level >= 2;
    let command = backend::RegistrationCommand {
        command: r"C:\mImageViewer\mimageviewer-mcp.exe".into(),
        args: vec!["--data-dir".into(), r"C:\mImageViewer\data".into()],
    };
    let mut state = AgentIntegrationState::new();
    state.detection = DetectionState::Ready(
        backend::RegistrationEnvironment {
            local_app_data: None,
            app_data: None,
            user_profile: None,
            codex_home: None,
            launcher_exe: None,
            current_exe: PathBuf::from(r"C:\mImageViewer\mimageviewer-core.exe"),
            data_dir: PathBuf::from(r"C:\mImageViewer\data"),
            working_dir: PathBuf::from(r"C:\mImageViewer"),
        },
        backend::Detection {
            command: Ok(command.clone()),
            apps: vec![
                backend::AppRegistration {
                    target: AppTarget::ClaudeDesktop,
                    state: RegistrationState::Registered,
                    config_paths: vec![PathBuf::from(
                        r"C:\Users\User\AppData\Roaming\Claude\claude_desktop_config.json",
                    )],
                    message: None,
                    changes: backend::RegistrationChanges::from_config(
                        AppTarget::ClaudeDesktop,
                        &command.snippet(AppTarget::ClaudeDesktop),
                        Some(&command),
                    )
                    .unwrap(),
                },
                backend::AppRegistration {
                    target: AppTarget::ChatGpt,
                    state: RegistrationState::Unregistered,
                    config_paths: vec![PathBuf::from(r"C:\Users\User\.codex\config.toml")],
                    message: None,
                    changes: backend::RegistrationChanges::from_config(
                        AppTarget::ChatGpt,
                        "",
                        Some(&command),
                    )
                    .unwrap(),
                },
            ],
        },
    );
    state.recent.push((
        "Claude Desktop".into(),
        "1.0".into(),
        "2026-11-01 12:34:56".into(),
    ));
    if level >= 4 {
        let controller = crate::agent_ipc::changes::ChangeController::new();
        controller.publish(crate::agent_ipc::changes::ChangeRecord {
            id: Default::default(),
            at: std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_793_501_696),
            client_name: "Claude Desktop".into(),
            tool: "add_to_collection".into(),
            collection: Some(crate::agent_ipc::changes::CollectionTarget {
                id: "collection-travel".into(),
                name: "旅行の写真".into(),
            }),
            counts: crate::agent_ipc::changes::ChangeCounts {
                changed: 2,
                unchanged: 1,
                skipped: 1,
                ..Default::default()
            },
            summary: "コレクション「旅行の写真」に追加".into(),
            rows: vec![crate::agent_ipc::changes::ChangeRow {
                item: r"C:\写真\旅行\海辺の写真.jpg".into(),
                before: "未登録".into(),
                after: "旅行の写真".into(),
                result: crate::agent_ipc::changes::ChangeRowResult::Done(
                    crate::agent_ipc::changes::ChangeRowOutcome::Text("変更しました".into()),
                ),
            }],
            notice: String::new(),
        });
        use crate::agent_ipc::changes::{ChangeRow, ChangeRowOutcome, ChangeRowResult};
        let id = controller.records().lock().unwrap().entries()[0].id;
        controller.update(id, |record| {
            record.counts = crate::agent_ipc::changes::ChangeCounts {
                changed: 1,
                unchanged: 1,
                queued: 1,
                failed: 1,
                ..Default::default()
            };
            record.rows = [
                ("海辺.jpg", ChangeRowResult::Done(ChangeRowOutcome::Changed)),
                ("山.jpg", ChangeRowResult::Done(ChangeRowOutcome::Unchanged)),
                ("空.jpg", ChangeRowResult::Pending),
                (
                    "川.jpg",
                    ChangeRowResult::Failed("保存できませんでした".into()),
                ),
            ]
            .into_iter()
            .map(|(name, result)| ChangeRow {
                item: format!(r"C:\写真\旅行\{name}"),
                before: "未登録".into(),
                after: "旅行の写真".into(),
                result,
            })
            .collect();
        });
        state.changes = controller.records().lock().unwrap().entries().to_vec();
    }
    draw_window(ui.ctx(), &mut settings, &mut state, false, level >= 4, None);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod backdrop_tests {
    use super::*;

    #[test]
    fn registration_modal_keeps_preferences_opaque_and_blocks_pointer_until_cancel() {
        crate::ui_dialogs::modal_backdrop::test_support::check_child(
            |app| {
                app.agent_integration_dialog = Some(Box::new(registration_fixture_state(
                    &egui::Context::default(),
                )))
            },
            |app, ctx| {
                if let Some(state) = app.agent_integration_dialog.as_mut() {
                    draw_registration_dialog(ctx, state, false, false, false);
                }
            },
            |app| app.agent_registration_dialog_open(),
            egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("agent_registration_backdrop"),
            ),
            egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("agent_registration_confirmation"),
            ),
            "キャンセル",
            false,
        );
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn dialog_stability_agent_registration(
        &mut self,
        ctx: &egui::Context,
        writing: bool,
    ) {
        let mut state = AgentIntegrationState::new();
        state.detection = DetectionState::Failed("fixture".into());
        let base = crate::data_dir::get();
        state.operation = Some(if writing {
            let (tx, rx) = mpsc::channel();
            ctx.data_mut(|data| data.insert_temp(egui::Id::unique("ds_agent_write"), tx));
            RegistrationOperation::Writing {
                target: AppTarget::ClaudeDesktop,
                rx,
            }
        } else {
            RegistrationOperation::Confirming {
                env: backend::RegistrationEnvironment {
                    local_app_data: None,
                    app_data: None,
                    user_profile: None,
                    codex_home: None,
                    launcher_exe: None,
                    current_exe: base.join("fixture.exe"),
                    data_dir: base.clone(),
                    working_dir: base.clone(),
                },
                request: backend::WriteRequest {
                    target: AppTarget::ClaudeDesktop,
                    path: base.join("fixture.json"),
                    action: Action::Register,
                    command: backend::RegistrationCommand {
                        command: "fixture.exe".into(),
                        args: vec![],
                    },
                    change: backend::RegistrationChange::Add,
                },
                opened_frame: 0,
            }
        });
        self.agent_integration_dialog = Some(Box::new(state));
    }
    pub(crate) fn dialog_stability_agent_main(&mut self) {
        let mut state = AgentIntegrationState::new();
        state.detection = DetectionState::Failed("fixture".into());
        self.agent_integration_dialog = Some(Box::new(state));
    }
}
