//! VST3 プラグインホスト bridge との連携モジュール (動画音声 DSP 経路)。
//!
//! 設計の全体像は [`docs/vst3-integration.md`] 参照。要点だけここに記す:
//!
//! - **C++ bridge プロセス** (`mimageviewer-vst3-host.exe`) を `include_bytes!` で
//!   メイン exe に埋め込み、初回 VST3 enable 時に
//!   `%APPDATA%\mimageviewer\vst3\` に展開する (PDFium / Susie ワーカーと同パターン)。
//! - **DspBridge** は 1 本のチェーンを所有する。ユーザー VST のアプリ lifetime の
//!   singleton をローカル再生と時計なしリモート配信で共有し、音響調整は別インスタンスを持つ。
//! - **プラグインチェーン**: 全スロットを 1 bridge プロセス内で順番に処理する。
//!   bypass=true のスロットはスキップし、チェーン全体の音声 IPC は 1 roundtrip。
//! - 音声経路への結線は [`super::audio`] の audio-pump スレッドで行う。

#![cfg(windows)]

pub mod bridge;
pub mod coordinator;
pub mod extract;
pub(crate) mod foreground;
pub mod gui;
pub mod scanner;
#[cfg(test)]
pub(crate) mod visible_editor_tests;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

pub use bridge::{Bridge, Cmd, Event};
pub use scanner::{
    DiscoveredPlugin, default_vst3_paths, scan, scan_with_audio_probe,
    scan_with_audio_probe_progress,
};

/// この版で VST3 プラグイン機能を利用できるか (= bridge host exe が手に入るか)。
///
/// 通常ビルド (インストーラ / 単体 exe) は bridge exe を `include_bytes!` で埋め込んで
/// いるので常に `true`。ポータブルビルドも署名した host を exe 隣に同梱する。
/// そのファイルが欠けている配布物では `false` を返し、設定で ON にできないようにする。
pub fn vst3_supported() -> bool {
    use std::sync::OnceLock;
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        #[cfg(feature = "portable")]
        {
            crate::native_assets::bundled("mimageviewer-vst3-host.exe").is_ok()
        }
        #[cfg(not(feature = "portable"))]
        {
            true
        }
    })
}

#[cfg(test)]
mod effetune_policy_tests {
    use super::*;

    #[test]
    fn latency_plan_individual_total_and_report_only() {
        let (_, individual) =
            plan_latency(&[(96_001, false, true), (100, false, false)], true, 96_000);
        assert_eq!(individual.len(), 1);
        assert!(individual[0].individual);
        let (total, combined) = plan_latency(
            &[(60_000, false, true), (40_000, false, true)],
            true,
            96_000,
        );
        assert_eq!(total, 40_000);
        assert_eq!(combined[0].index, 0);
        assert!(!combined[0].individual);
        assert_eq!(
            plan_latency(&[(96_001, false, true)], false, 96_000),
            (96_001, vec![])
        );
    }

    #[test]
    fn latency_projection_is_read_only_and_matches_applied_auto_bypass() {
        for report_only in [false, true] {
            for latencies in [vec![96_001], vec![60_000, 40_000]] {
                let bridge = if report_only {
                    crate::effetune::new_bridge()
                } else {
                    DspBridge::new()
                };
                for &latency in &latencies {
                    let (host, _commands, _events) = Bridge::fake_host_for_test();
                    host.set_cached_latency_for_test(0, latency);
                    bridge.install_fake_host_for_test(host);
                }
                bridge.sample_rate.store(48_000, Ordering::Release);
                bridge
                    .active_slot_count
                    .store(latencies.len(), Ordering::Release);
                let projected = bridge.projected_latency_samples();
                assert_eq!(bridge.active_slot_count(), latencies.len());
                assert!(bridge.inner.lock().unwrap().slots.iter().all(|s| !s.bypass));
                let before =
                    crate::effetune::composition::admit_effetune(projected as f64 / 48_000.0, 0.1);
                assert_eq!(bridge.total_latency_samples(), projected);
                let count = if report_only {
                    latencies.len()
                } else {
                    latencies.len() - 1
                };
                assert_eq!(bridge.active_slot_count(), count);
                assert_eq!(
                    bridge
                        .inner
                        .lock()
                        .unwrap()
                        .slots
                        .iter()
                        .filter(|s| !s.bypass)
                        .count(),
                    count
                );
                assert_eq!(
                    crate::effetune::composition::admit_effetune(
                        bridge.projected_latency_samples() as f64 / 48_000.0,
                        0.1
                    ),
                    before
                );
            }
        }
    }

    #[test]
    fn loaded_slot_wakes_after_unlock_and_projection_publication() {
        let bridge = DspBridge::new();
        let donor = DspBridge::new();
        let (host, _commands, _events) = Bridge::fake_host_for_test();
        host.set_cached_latency_for_test(0, 128);
        donor.install_fake_host_for_test(host);
        let slot = donor.inner.lock().unwrap().slots.remove(0);
        let observed = Arc::new(AtomicUsize::new(0));
        let wake_count = observed.clone();
        let weak = Arc::downgrade(&bridge);
        bridge.set_gui_result_wake(Arc::new(move || {
            let bridge = weak.upgrade().unwrap();
            assert!(bridge.inner.try_lock().is_ok());
            assert!(bridge.gui_result_wake.try_lock().is_ok());
            assert_eq!(bridge.projected_latency_samples(), 128);
            assert_eq!(bridge.active_slot_count(), 1);
            wake_count.fetch_add(1, Ordering::AcqRel);
        }));
        assert_eq!(bridge.publish_loaded_slot(slot), 0);
        assert_eq!(observed.load(Ordering::Acquire), 1);
    }

    #[test]
    fn latency_projection_and_apply_match_at_limit_with_bypassed_and_unloaded_slots() {
        for report_only in [false, true] {
            for active_latency in [96_000, 96_001] {
                let bridge = if report_only {
                    crate::effetune::new_bridge()
                } else {
                    DspBridge::new()
                };
                for (latency, bypass, state) in [
                    (active_latency, false, SlotState::Loaded),
                    (200_000, true, SlotState::Loaded),
                    (300_000, false, SlotState::Loading),
                    (400_000, false, SlotState::Error),
                ] {
                    let (host, _commands, _events) = Bridge::fake_host_for_test();
                    host.set_cached_latency_for_test(0, latency);
                    bridge.install_fake_host_for_test(host);
                    let mut inner = bridge.inner.lock().unwrap();
                    let slot = inner.slots.last_mut().unwrap();
                    slot.bypass = bypass;
                    slot.state = state;
                }
                bridge.active_slot_count.store(1, Ordering::Release);
                let projected = bridge.projected_latency_samples();
                let expected = if !report_only && active_latency > 96_000 {
                    0
                } else {
                    active_latency
                };
                assert_eq!(projected, expected);
                assert_eq!(bridge.active_slot_count(), 1);
                assert!(!bridge.inner.lock().unwrap().slots[0].bypass);
                assert_eq!(bridge.total_latency_samples(), projected);
                assert_eq!(bridge.projected_latency_samples(), projected);
                assert_eq!(bridge.active_slot_count(), usize::from(expected > 0));
                let inner = bridge.inner.lock().unwrap();
                assert_eq!(inner.slots[0].latency_samples, active_latency);
                assert_eq!(inner.slots[1].latency_samples, 200_000);
                assert_eq!(inner.slots[2].latency_samples, 0);
                assert_eq!(inner.slots[3].latency_samples, 0);
            }
        }
    }

    #[test]
    fn editor_bypass_chrome_defaults_on_and_effetune_can_hide_it() {
        let user = DspBridge::new();
        assert_eq!(user.gui_owner_policy, GuiOwnerPolicy::Auto);
        assert_eq!(user.latency_policy, LatencyPolicy::AutoBypass);
        assert!(!user.strict_state);
        assert!(user.show_editor_bypass_button);

        let effect = crate::effetune::new_bridge();
        assert_eq!(effect.gui_owner_policy, GuiOwnerPolicy::Unowned);
        effect.set_main_hwnd(123);
        effect.register_fullscreen_owner(456);
        assert_eq!(effect.current_gui_owner_hwnd(), 0);
        assert!(GuiOwnerPolicy::Unowned.accepts_owner(0));
        assert!(!GuiOwnerPolicy::Unowned.accepts_owner(123));
        assert!(!GuiOwnerPolicy::Auto.accepts_owner(0));
        assert!(GuiOwnerPolicy::Auto.accepts_owner(123));
        assert_eq!(effect.latency_policy, LatencyPolicy::ReportOnly);
        assert!(effect.strict_state);
        assert!(!effect.show_editor_bypass_button);
    }

    #[test]
    fn effetune_taskbar_normal_snapshot_is_frame_scoped_and_close_is_causal() {
        use bridge::{GuiVisibilityOutcome, NormalScreenRect};
        let (host, _commands, events) = Bridge::fake_host_for_test();
        let effect = crate::effetune::new_bridge();
        effect.install_fake_host_for_test(Arc::clone(&host));
        effect.mark_enabled_without_bridge_for_test();
        effect.set_gui_hwnd(0, 41);
        let first = NormalScreenRect {
            x: -1800,
            y: 80,
            outer_width: 710,
            outer_height: 530,
        };
        events.emit(Event::GuiNormalRect {
            slot_id: 0,
            container_hwnd: 41,
            normal_rect: first,
        });
        effect.pump_gui_signals();
        assert_eq!(
            effect.snapshot_all_window_positions(),
            vec![("fake-host".into(), -1800, 80, 710, 530)]
        );
        let close = NormalScreenRect {
            x: -1700,
            y: 160,
            outer_width: 730,
            outer_height: 550,
        };
        // Minimized native bounds are never queried. Close carries the host's immutable normal rect.
        events.emit(Event::GuiUserHidden {
            slot_id: 0,
            container_hwnd: 41,
            normal_rect: Some(close),
        });
        let changes = effect.pump_gui_signals();
        assert_eq!(changes.user_hidden_paths, vec!["fake-host"]);
        assert_eq!(
            effect.snapshot_all_window_positions()[0],
            ("fake-host".into(), -1700, 160, 730, 550)
        );
        // The frame is retired; even a same-slot old close cannot hide/update its replacement.
        effect.set_gui_hwnd(0, 42);
        events.emit(Event::GuiVisibilityResult {
            request_id: 1,
            slot_id: 0,
            outcome: GuiVisibilityOutcome::Shown,
        });
        events.emit(Event::GuiNormalRect {
            slot_id: 0,
            container_hwnd: 42,
            normal_rect: first,
        });
        events.emit(Event::GuiUserHidden {
            slot_id: 0,
            container_hwnd: 41,
            normal_rect: Some(close),
        });
        events.emit(Event::GuiNormalRect {
            slot_id: 0,
            container_hwnd: 42,
            normal_rect: NormalScreenRect {
                outer_width: 0,
                ..close
            },
        });
        assert!(effect.pump_gui_signals().user_hidden_paths.is_empty());
        assert!(effect.slots()[0].gui_visible);
        assert_eq!(
            effect.snapshot_all_window_positions()[0],
            ("fake-host".into(), -1800, 80, 710, 530)
        );
        // Obsolete slot is likewise rejected; changes in exstyle cannot reinterpret received pixels.
        events.emit(Event::GuiNormalRect {
            slot_id: 9,
            container_hwnd: 42,
            normal_rect: close,
        });
        effect.pump_gui_signals();
        assert_eq!(effect.snapshot_all_window_positions()[0].1, -1800);
        assert!(!DspBridge::new().gui_show_in_taskbar.load(Ordering::Acquire));
    }

    #[test]
    fn gui_attach_handler_reports_typed_error_to_registered_owner() {
        let bridge = DspBridge::new();
        let (tx, rx) = std::sync::mpsc::channel();
        let wake_count = Arc::new(AtomicUsize::new(0));
        let wake_count_for_callback = Arc::clone(&wake_count);
        bridge.set_gui_result_wake(Arc::new(move || {
            wake_count_for_callback.fetch_add(1, Ordering::SeqCst);
        }));
        bridge.set_gui_failure_sink(tx);
        assert!(bridge.show_slot_gui(0).is_err());
        assert!(matches!(
            rx.try_recv().unwrap(),
            GuiFailure::Attach(detail) if detail.contains("スロット範囲外")
        ));
        assert_eq!(wake_count.load(Ordering::SeqCst), 1);
        assert_eq!(bridge.state(), DspState::Disabled);
    }
}

/// PDC (Plugin Delay Compensation) で許容する最大遅延 (秒)。
///
/// 用途:
/// - decoder pacing 側: `PACE_LEAD + min(pdc_latency, MAX_PDC_LATENCY_SECS)` で
///   先読み許可量を計算 (= plugin に未来 input を供給するため)
/// - 自動 bypass 側: 単一 plugin が報告した latency がこれを超えたら自動で bypass=true
///   に切り替え、警告ログを出す
///
/// 2.0 秒の根拠 (Codex 助言、2026-05-01):
/// - 実用的なプラグイン latency は数十ms〜数百ms (= linear-phase EQ で 100-200ms、
///   look-ahead リミッターで 5-50ms、plate reverb pre-delay で 数百ms)
/// - 1 秒を超える「構造的遅延」は PDC で動画クロックを遅らせる範囲としては大きすぎる
///   (= 動画再生開始時に音声出力までの待ち時間が長くなる)
/// - 共有メモリ ring (= 80ms) と AudioBuffer cap (= 300ms) のジッタ吸収余裕が
///   2 秒級では不足、underrun リスクが上がる
/// - 2 秒は実用シナリオを十分カバーする上限
pub const MAX_PDC_LATENCY_SECS: f64 = 2.0;

/// DSP bridge 全体の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DspState {
    /// VST3 機能無効 (デフォルト)。bridge プロセスは 1 本も起動しない。
    Disabled,
    /// VST3 有効、スロットは 0 個以上。
    Enabled,
    /// エラー状態。再 enable で復旧。
    Error(&'static str),
}

/// 1 スロットの状態。`Loaded` のスロットだけが音声処理に参加する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Loading,
    Loaded,
    Error,
}

/// UI に渡すための per-slot スナップショット。
#[derive(Debug, Clone)]
pub struct SlotInfo {
    pub plugin_path: String,
    pub plugin_name: Option<String>,
    pub state: SlotState,
    pub latency_samples: u32,
    pub bypass: bool,
    /// プラグイン GUI が現在可視かどうか (= ShowWindow 状態)。
    /// 旧 `gui_hwnd != 0` を「可視」の意味で使っていたが、永続 GuiHost 設計では
    /// HWND は作成後に保持され続けるので、可視状態は別フラグで管理する。
    pub gui_visible: bool,
    /// `MAX_PDC_LATENCY_SECS` 超過で自動 bypass にされたか。UI 側で警告バッジ表示に使う。
    pub auto_bypassed_for_latency: bool,
}

#[derive(Debug, Default)]
pub struct GuiSignalChanges {
    pub user_hidden_paths: Vec<String>,
    pub warnings: Vec<String>,
    pub bypass_updates: Vec<(String, bool)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuiFailure {
    Attach(String),
}

/// Editor registrations and the visibility allowlist published atomically. Readers clone
/// the Arc under a short lock and release it before querying any HWND.
#[derive(Debug, Default)]
pub(crate) struct EditorUiSnapshot {
    /// All registered editor containers, including hidden/requested-hidden ones.
    /// Visibility itself is read from Win32, never inferred from a show request.
    pub(crate) registered_hwnd_pids: std::collections::HashMap<u64, u32>,
    pub(crate) hwnds: std::collections::HashSet<u64>,
    pub(crate) hwnd_pids: std::collections::HashMap<u64, u32>,
    pub(crate) bridge_pids: std::collections::HashSet<u32>,
}

pub(crate) type SharedEditorUiSnapshot = Arc<RwLock<Arc<EditorUiSnapshot>>>;

pub(crate) fn read_editor_ui_snapshot(shared: &SharedEditorUiSnapshot) -> Arc<EditorUiSnapshot> {
    shared.read().unwrap_or_else(|err| err.into_inner()).clone()
}

pub(crate) fn publish_editor_ui_snapshot(shared: &SharedEditorUiSnapshot, next: EditorUiSnapshot) {
    *shared.write().unwrap_or_else(|err| err.into_inner()) = Arc::new(next);
}

/// Child-process environment owned by the bridge's purpose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BridgeEnvironment {
    UserVst,
    MivSound(std::path::PathBuf),
}

impl BridgeEnvironment {
    fn apply(&self, command: &mut std::process::Command) {
        match self {
            Self::UserVst => {
                // Never expose the audio-adjustment profile to user plugins,
                // including when the parent inherited this variable externally.
                command.env_remove("MIV_SOUND_DATA_DIR");
            }
            Self::MivSound(directory) => {
                crate::logger::log(format!(
                    "[miv-sound] bridge environment: MIV_SOUND_DATA_DIR={}, WEBVIEW2_USER_DATA_FOLDER removed",
                    directory.display()
                ));
                command.env("MIV_SOUND_DATA_DIR", directory);
                command.env_remove("WEBVIEW2_USER_DATA_FOLDER");
            }
        }
    }
}

#[cfg(test)]
mod bridge_environment_tests {
    use super::BridgeEnvironment;
    use std::ffi::OsStr;

    #[test]
    fn audio_adjustment_overrides_only_its_child_environment() {
        let directory = std::path::PathBuf::from(r"C:\isolated\音響調整");
        let mut sound = std::process::Command::new("unused");
        BridgeEnvironment::MivSound(directory.clone()).apply(&mut sound);
        let sound_env: std::collections::BTreeMap<_, _> = sound.get_envs().collect();
        assert_eq!(
            sound_env[OsStr::new("MIV_SOUND_DATA_DIR")],
            Some(directory.as_os_str())
        );
        assert_eq!(sound_env[OsStr::new("WEBVIEW2_USER_DATA_FOLDER")], None);
        let mut user = std::process::Command::new("unused");
        BridgeEnvironment::UserVst.apply(&mut user);
        let user_env: std::collections::BTreeMap<_, _> = user.get_envs().collect();
        assert_eq!(user_env[OsStr::new("MIV_SOUND_DATA_DIR")], None);
        assert!(!user_env.contains_key(OsStr::new("WEBVIEW2_USER_DATA_FOLDER")));
        // Independent commands retain independent configuration; no global env writes.
        assert_eq!(sound.get_envs().count(), 2);
    }
}

#[cfg(test)]
pub(crate) trait TestAudioProcessor: Send + Sync {
    fn reset(&self) -> Result<(), String>;
    fn process(&self, input: &[f32], output: &mut [f32]) -> Result<(), String>;
    fn latency(&self) -> u32;
    fn flush(&self) {}
}

// Snapshot calculation only: no bridge calls, mutation, logging, or atomics.
#[derive(Debug, PartialEq)]
struct LatencyDecision {
    index: usize,
    individual: bool,
    total_before: u32,
}

fn plan_latency(
    slots: &[(u32, bool, bool)],
    auto_bypass: bool,
    max: u32,
) -> (u32, Vec<LatencyDecision>) {
    let mut bypass: Vec<bool> = slots.iter().map(|s| s.1).collect();
    let mut decisions = Vec::new();
    if auto_bypass {
        for (index, &(latency, _, updated)) in slots.iter().enumerate() {
            if updated && !bypass[index] && latency > max {
                bypass[index] = true;
                decisions.push(LatencyDecision {
                    index,
                    individual: true,
                    total_before: latency,
                });
            }
        }
    }
    loop {
        let total = slots
            .iter()
            .enumerate()
            .filter(|(i, _)| !bypass[*i])
            .fold(0u32, |sum, (_, s)| sum.saturating_add(s.0));
        if !auto_bypass || total <= max {
            return (total, decisions);
        }
        let Some((index, _)) = slots
            .iter()
            .enumerate()
            .filter(|(i, _)| !bypass[*i])
            .max_by_key(|(_, s)| s.0)
        else {
            return (total, decisions);
        };
        bypass[index] = true;
        decisions.push(LatencyDecision {
            index,
            individual: false,
            total_before: total,
        });
    }
}

/// DspBridge — 1 本の VST3 チェーンホスト bridge との対話を管理する。
///
/// アプリ起動時に読み込んだユーザー VST と音響調整の各 bridge をローカル再生と
/// 時計なしリモート配信で共有する。audio-pump と配信 worker の process/reset/flush は
/// `DspProcessingCoordinator` の世代付き許可で排他する。
pub struct DspBridge {
    #[cfg(test)]
    test_audio_processor: std::sync::OnceLock<Arc<dyn TestAudioProcessor>>,
    startup_gate: Arc<crate::effetune::startup::HostStartupGate>,
    inner: Mutex<DspBridgeInner>,
    environment: BridgeEnvironment,
    gui_owner_policy: GuiOwnerPolicy,
    gui_gate: std::sync::OnceLock<Arc<crate::effetune::gui_gate::GuiGate>>,
    latency_policy: LatencyPolicy,
    strict_state: bool,
    show_editor_bypass_button: bool,
    gui_show_in_taskbar: AtomicBool,
    gui_failure_sink: Mutex<Option<std::sync::mpsc::Sender<GuiFailure>>>,
    gui_result_wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    gui_command_dispatch: Mutex<Option<Arc<dyn Fn(Arc<Bridge>, serde_json::Value) + Send + Sync>>>,
    /// audio-pump thread が高速判定するためのフラグ。Mutex を取らずに読める。
    enabled: AtomicBool,
    /// 「処理対象スロット (= Loaded 且つ bypass=false) の個数」を atomic で公開。
    /// audio-pump はこれが 0 ならパススルーで早期 return できる。
    active_slot_count: AtomicUsize,
    session_disabled_reason: Mutex<Option<String>>,
    /// プラグイン GUI ウィンドウを TOPMOST にしておきたいか (= フルスクリーン
    /// 動画再生中の "希望状態")。`set_all_guis_topmost` で更新され、`show_slot_gui`
    /// の新規作成・再表示パスで「現在の希望状態に合わせて」最終的な TOPMOST を
    /// 適用する。これにより fullscreen 中に後から作った HWND にも TOPMOST が
    /// 自動適用される (Codex P3 不具合 3 対応)。
    gui_topmost_desired: AtomicBool,
    /// Bridge-owned plugin surfaces should stay above the video only while
    /// mIV itself or one of its VST bridge processes is foreground.
    gui_app_active_effective: AtomicBool,
    /// True while a background first-visible editor attach batch is running.
    /// GUI attach can take seconds for some plugins, so VST button handling must
    /// never wait for it on the egui/UI thread.
    gui_show_all_in_progress: AtomicBool,
    /// Latest requested all-GUI visibility. A background attach batch checks
    /// this before applying final z-order so a quick hide request wins.
    gui_all_visible_desired: AtomicBool,
    /// Debounce transient foreground changes so clicking the fullscreen
    /// viewport does not briefly drop plugin editors behind the video.
    gui_app_inactive_since: Mutex<Option<Instant>>,
    /// audio output の sample_rate (= cpal 出力レート)。`add_plugin` の 1 回目で
    /// 設定される (= 全 slot 同一)。UI で latency を ms 表示する際に使う。
    /// 0 = 未設定 (= プラグイン未追加状態)。
    sample_rate: AtomicU32,
    /// mIV main HWND. Bridge-owned VST editor windows use this as their owner.
    main_hwnd: AtomicU64,
    /// フルスクリーン動画再生中の native presenter HWND (= VST editor の owner
    /// に強制的に使う値)。0 = フルスクリーン外。`register_fullscreen_owner` /
    /// `unregister_fullscreen_owner` で App から更新される。
    /// `current_gui_owner_hwnd` がこの値を最優先で返すことで、cursor 依存の
    /// `WindowFromPoint` 経路よりも先に presenter HWND を確定させる
    /// (= VST が `WindowFromPoint` で HUD HWND を選んでしまうのを防ぐ)。
    fullscreen_owner_hwnd: AtomicU64,
    /// HUD overlay HWND (= bars / interactive UI 用の独立 top-level)。
    /// owner 候補にはしない (= `current_gui_owner_hwnd` から絶対に返さない、
    /// VST が HUD owned になると目的逆転するため)。
    /// 用途は HUD raise の allowlist 判定で「mIV の既知 HWND」として参照すること。
    hud_hwnd: AtomicU64,
    /// 編集中 (= 現在 visible な) VST editor container HWND のスナップショット。
    /// HUD raise の allowlist 判定で参照される。slot 作成 / show / hide /
    /// user_hidden / remove / bridge disconnect / 一括 visibility の全経路で
    /// 「visible かつ `IsWindow` で生存している HWND だけ」で再構築する。
    /// `gui_hwnd` は hidden 後も残るので「slot に HWND がある」だけでは入れない。
    editor_ui_snapshot: SharedEditorUiSnapshot,
    /// Newer refreshes and disable invalidate any older in-flight snapshot.
    editor_snapshot_revision: AtomicU64,
    /// HUD overlay を最前面に上げ直す要求を流すフック。App が `set_hud_raise_hook`
    /// で登録し、各 z-order op (`set_all_guis_topmost` / `set_all_guis_visible_blocking`
    /// / `set_all_guis_app_active` / `send_chain_z_order` 等) の末尾で発火する。
    /// hook 側は App-owned latest-value latch を更新するだけの非ブロッキング処理を行う。
    hud_raise_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// チェーン再構築の単調世代カウンタ (Codex R-VST-001 / T21、2026-05-16)。
    ///
    /// `kick_off_vst3_chain_rebuild` / `kick_off_vst3_startup_load` がワーカーを spawn
    /// する直前に `bump_chain_rebuild_gen()` で増分し、ワーカーは自分の `my_gen` と
    /// `current_chain_rebuild_gen()` を要所で比較する。新しい rebuild 要求が来ると
    /// 旧 worker は次のチェックポイントで諦めて exit する (= "last request wins")。
    ///
    /// チェックポイントの粒度: disable 前 / enable 後 / 各 add_plugin 前 / 末尾の
    /// set_all_guis_visible 前。チェーン中盤で見捨てられる worker は (a) 既に enable
    /// 済みなら新 worker が disable で wipe するため副作用なし、(b) 既に add 済みの
    /// プラグインも新 worker の disable→add ループで上書きされる。
    chain_rebuild_gen: AtomicU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuiOwnerPolicy {
    Auto,
    FixedMain,
    /// A tool window with no Win32 owner; main HWND is only a presentation reference.
    Unowned,
}

impl GuiOwnerPolicy {
    fn accepts_owner(self, hwnd: u64) -> bool {
        match self {
            Self::Unowned => hwnd == 0,
            Self::Auto | Self::FixedMain => hwnd != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LatencyPolicy {
    AutoBypass,
    ReportOnly,
}

struct DspBridgeInner {
    state: DspState,
    slots: Vec<PluginSlot>,
    next_slot_id: u64,
    /// 直近 hide した時点の z-order スナップショット (top-to-bottom 順 HWND リスト)。
    /// `set_all_guis_visible(false)` 直前に取得し、`set_all_guis_visible(true)` で
    /// 復元するために使う。これにより VST ボタン toggle で z-order が保たれる
    /// (= ユーザー報告 2026-04 「登録順に戻る」の対策)。
    last_z_order_snapshot: Vec<u64>,
}

pub(crate) struct PluginSlot {
    pub slot_id: u64,
    /// 子 bridge プロセス。`Arc` 化することで audio-pump が snapshot を取って
    /// inner ロックを解放してから IPC を行えるようにする。
    pub bridge: Arc<Bridge>,
    pub plugin_path: String,
    pub plugin_name: Option<String>,
    pub state: SlotState,
    pub latency_samples: u32,
    pub bypass: bool,
    /// Last bypass value sent to the host; automatic decisions may differ until UI sync.
    pub host_bypass: bool,
    /// プラグイン GUI HWND (0 = まだ作成されていない)。
    /// **一度作成されたら slot 削除まで非 0** のまま保持される (= 永続 GuiHost 設計)。
    /// 表示・非表示の切替は `gui_visible` フラグで管理し、ShowWindow(SW_HIDE/SW_SHOWNA)
    /// で実装する。これにより show/hide のたびに createView/removed をする
    /// プラグイン重い処理 (Pro-Q 4 / Insight2 等) を 1 回に抑え、DAW 並みの
    /// 高速トグルを実現する。
    pub gui_hwnd: u64,
    /// Only the host GUI thread produces this canonical normal-screen snapshot.
    pub normal_screen_rect: Option<bridge::NormalScreenRect>,
    /// プラグイン GUI が現在可視か (= ShowWindow の状態を mIV 側で覚えておく)。
    /// `gui_hwnd != 0 && !gui_visible` = ウィンドウは作成済みだが SW_HIDE 状態。
    pub gui_visible: bool,
    /// ユーザーが個別に GUI × で閉じたかどうか (= 一斉表示しても再表示しない希望)。
    /// パネルの「GUI ×」ボタンで true、「GUI」ボタンで false。
    /// `set_all_guis_visible(true)` (= VST ボタン全表示) は user_hidden=true のスロット
    /// を skip する (= ユーザー報告 2026-04 「個別に閉じたものは再表示しないで」)。
    pub user_hidden: bool,
    /// 自動 bypass が発動しているか (= latency が `MAX_PDC_LATENCY_SECS` 超過で
    /// `bypass=true` に切り替えられた状態)。UI 側で「上限超過のため自動 OFF」表示や
    /// 警告アイコンを出すために使う。settings には永続化しない (= ランタイム保護)。
    /// ユーザーが手動で再 ON にしてもまた latency が超過なら同じチェックで再発火する。
    pub auto_bypassed_for_latency: bool,
    /// 新規 GUI ウィンドウ作成時の初期位置 (左上、screen coordinate)。
    /// `add_plugin` で settings から渡された値を保持し、初回 `show_slot_gui` で
    /// CreateWindowExW に渡す。None なら OS 既定 (= CW_USEDEFAULT)。
    /// ウィンドウ作成後 (= gui_hwnd != 0) は HWND の現在位置が source of truth に
    /// なるので、この field は使われない (= 復元のための初期値専用)。
    pub desired_window_pos: Option<(i32, i32)>,
    /// プラグイン GUI ホスト (Win32 子ウィンドウスレッド)。slot 削除で自動終了する。
    pub gui_host: Option<gui::GuiHost>,
    /// ホストウィンドウの × ボタン押下シグナル。
    pub gui_close_signal: Option<Arc<Mutex<Option<std::sync::mpsc::Receiver<()>>>>>,
    /// ホストウィンドウのリサイズシグナル。
    pub gui_resize_signal: Option<Arc<Mutex<Option<std::sync::mpsc::Receiver<(u32, u32)>>>>>,
    /// Latest host-window resize waiting for throttled notify_host_resize delivery.
    pub pending_resize_notify: Option<(u32, u32)>,
    /// Last notify_host_resize send time for this slot.
    pub last_resize_notify: Option<Instant>,
    /// ホストウィンドウの WM_ENTERSIZEMOVE / WM_EXITSIZEMOVE シグナル
    /// (= ユーザー drag による resize/move session 開始 / 終了、Codex P4 対応)。
    pub gui_resize_session_signal: Option<Arc<Mutex<Option<std::sync::mpsc::Receiver<bool>>>>>,
    /// Host HWND WM_ACTIVATEAPP signal. Used to hide bridge-owned plugin
    /// surfaces while another application is foreground.
    pub gui_app_active_signal: Option<Arc<Mutex<Option<std::sync::mpsc::Receiver<bool>>>>>,
    /// True while the user is dragging/resizing the GUI host window. During
    /// this session bridge surface move notifications are sent without the
    /// normal throttle so D3D editors do not visibly lag behind the host.
    pub gui_resize_session_active: bool,
    /// Initial host-window outer size restored from settings. Used only before
    /// the editor window is created; once `gui_hwnd != 0`, the HWND rect is the
    /// source of truth.
    pub desired_window_size: Option<(u32, u32)>,
}

impl DspBridge {
    pub(crate) fn new_waiting_for_migration(
        gate: Arc<crate::effetune::startup::HostStartupGate>,
    ) -> Arc<Self> {
        Self::new_with_environment(
            GuiOwnerPolicy::Auto,
            LatencyPolicy::AutoBypass,
            false,
            true,
            BridgeEnvironment::UserVst,
            gate,
        )
    }

    fn require_startup_permission(&self) -> Result<(), String> {
        let allowed = match self.environment {
            BridgeEnvironment::UserVst => self.startup_gate.user_vst_allowed(),
            BridgeEnvironment::MivSound(_) => self.startup_gate.sound_allowed(),
        };
        if allowed {
            Ok(())
        } else {
            Err("音響調整のデータ引き継ぎが完了していません".into())
        }
    }

    pub fn new() -> Arc<Self> {
        Self::new_with_policies(GuiOwnerPolicy::Auto, LatencyPolicy::AutoBypass, false)
    }

    pub fn new_with_policies(
        gui_owner_policy: GuiOwnerPolicy,
        latency_policy: LatencyPolicy,
        strict_state: bool,
    ) -> Arc<Self> {
        Self::new_with_gui_chrome(gui_owner_policy, latency_policy, strict_state, true)
    }

    pub fn new_with_gui_chrome(
        gui_owner_policy: GuiOwnerPolicy,
        latency_policy: LatencyPolicy,
        strict_state: bool,
        show_editor_bypass_button: bool,
    ) -> Arc<Self> {
        Self::new_with_environment(
            gui_owner_policy,
            latency_policy,
            strict_state,
            show_editor_bypass_button,
            BridgeEnvironment::UserVst,
            crate::effetune::startup::HostStartupGate::ready(),
        )
    }

    #[cfg(test)]
    pub(crate) fn new_for_miv_sound(directory: std::path::PathBuf) -> Arc<Self> {
        Self::new_for_miv_sound_with_startup_gate(
            directory,
            crate::effetune::startup::HostStartupGate::ready(),
        )
    }

    pub(crate) fn new_for_miv_sound_with_startup_gate(
        directory: std::path::PathBuf,
        gate: Arc<crate::effetune::startup::HostStartupGate>,
    ) -> Arc<Self> {
        Self::new_with_environment(
            GuiOwnerPolicy::Unowned,
            LatencyPolicy::ReportOnly,
            true,
            false,
            BridgeEnvironment::MivSound(directory),
            gate,
        )
    }

    fn new_with_environment(
        gui_owner_policy: GuiOwnerPolicy,
        latency_policy: LatencyPolicy,
        strict_state: bool,
        show_editor_bypass_button: bool,
        environment: BridgeEnvironment,
        startup_gate: Arc<crate::effetune::startup::HostStartupGate>,
    ) -> Arc<Self> {
        Arc::new(Self {
            startup_gate,
            environment,
            inner: Mutex::new(DspBridgeInner {
                state: DspState::Disabled,
                slots: Vec::new(),
                next_slot_id: 0,
                last_z_order_snapshot: Vec::new(),
            }),
            gui_owner_policy,
            gui_gate: std::sync::OnceLock::new(),
            latency_policy,
            strict_state,
            show_editor_bypass_button,
            gui_show_in_taskbar: AtomicBool::new(false),
            gui_failure_sink: Mutex::new(None),
            gui_result_wake: Mutex::new(None),
            gui_command_dispatch: Mutex::new(None),
            enabled: AtomicBool::new(false),
            active_slot_count: AtomicUsize::new(0),
            #[cfg(test)]
            test_audio_processor: std::sync::OnceLock::new(),
            session_disabled_reason: Mutex::new(None),
            gui_topmost_desired: AtomicBool::new(false),
            gui_app_active_effective: AtomicBool::new(true),
            gui_show_all_in_progress: AtomicBool::new(false),
            gui_all_visible_desired: AtomicBool::new(false),
            gui_app_inactive_since: Mutex::new(None),
            sample_rate: AtomicU32::new(0),
            main_hwnd: AtomicU64::new(0),
            fullscreen_owner_hwnd: AtomicU64::new(0),
            hud_hwnd: AtomicU64::new(0),
            editor_ui_snapshot: Arc::new(RwLock::new(Arc::new(EditorUiSnapshot::default()))),
            editor_snapshot_revision: AtomicU64::new(0),
            hud_raise_hook: Mutex::new(None),
            chain_rebuild_gen: AtomicU64::new(0),
        })
    }

    /// チェーン再構築世代を 1 つ進め、新しい世代値を返す (T21 / R-VST-001)。
    ///
    /// 戻り値は spawn する worker が「自分の generation」として保持する値。
    /// 後続の要求が再度 bump すると現在値が増え、worker は `is_chain_rebuild_stale`
    /// で stale を検出して exit する。AcqRel で全体順序を確立する (= 後続の
    /// `add_plugin` 等が古い worker から visible にならないように)。
    pub fn bump_chain_rebuild_gen(&self) -> u64 {
        // fetch_add は前の値を返すので +1 して新世代を作る。
        self.chain_rebuild_gen.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// 現在のチェーン再構築世代を返す (T21 / R-VST-001)。
    pub fn current_chain_rebuild_gen(&self) -> u64 {
        self.chain_rebuild_gen.load(Ordering::Acquire)
    }

    /// `my_gen` が古い世代ならば true。worker は要所で呼んで stale 検出する。
    #[inline]
    pub fn is_chain_rebuild_stale(&self, my_gen: u64) -> bool {
        self.current_chain_rebuild_gen() != my_gen
    }

    pub(crate) fn set_gui_gate(&self, gate: Arc<crate::effetune::gui_gate::GuiGate>) {
        let _ = self.gui_gate.set(gate);
    }

    pub fn set_main_hwnd(&self, hwnd: u64) {
        self.main_hwnd.store(hwnd, Ordering::Release);
    }

    pub fn set_gui_failure_sink(&self, sink: std::sync::mpsc::Sender<GuiFailure>) {
        *self.gui_failure_sink.lock().unwrap() = Some(sink);
    }

    pub fn set_gui_result_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *self.gui_result_wake.lock().unwrap() = Some(wake);
    }

    fn wake_gui_result(&self) {
        let wake = self.gui_result_wake.lock().unwrap().clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    pub fn set_gui_command_dispatch(
        &self,
        dispatch: Arc<dyn Fn(Arc<Bridge>, serde_json::Value) + Send + Sync>,
    ) {
        *self.gui_command_dispatch.lock().unwrap() = Some(dispatch);
    }

    fn dispatch_gui_value(&self, bridge: Arc<Bridge>, value: serde_json::Value) {
        if let Some(dispatch) = self.gui_command_dispatch.lock().unwrap().as_ref() {
            dispatch(bridge, value);
        } else {
            let _ = bridge.send_value(&value);
        }
    }

    fn gui_failure_owned_by_controller(&self) -> bool {
        self.gui_failure_sink.lock().unwrap().is_some()
    }

    fn report_gui_failure(&self, detail: String) {
        if let Some(sink) = self.gui_failure_sink.lock().unwrap().as_ref() {
            let _ = sink.send(GuiFailure::Attach(detail));
        }
        if let Some(wake) = self.gui_result_wake.lock().unwrap().as_ref() {
            wake();
        }
    }

    /// フルスクリーン動画再生開始時に presenter HWND を登録。
    /// `current_gui_owner_hwnd` がこの値を最優先で返すようになる (= VST owner が
    /// 必ず presenter HWND になり、HUD HWND が owner 候補に出ない)。
    pub fn register_fullscreen_owner(&self, hwnd: u64) {
        self.fullscreen_owner_hwnd.store(hwnd, Ordering::Release);
    }

    /// フルスクリーン解除時に呼ぶ。owner 強制を解いて通常経路に戻す。
    pub fn unregister_fullscreen_owner(&self) {
        self.fullscreen_owner_hwnd.store(0, Ordering::Release);
    }

    /// HUD overlay HWND を登録 / クリア (0 を渡すとクリア)。
    /// `foreground_allows_hud_raise` で「mIV 既知 HWND」判定に使う。
    /// **`current_gui_owner_hwnd` の候補には絶対に出さない**ことに注意。
    pub fn set_hud_hwnd(&self, hwnd: u64) {
        self.hud_hwnd.store(hwnd, Ordering::Release);
    }

    pub fn hud_hwnd(&self) -> u64 {
        self.hud_hwnd.load(Ordering::Acquire)
    }

    pub(crate) fn editor_ui_snapshot(&self) -> SharedEditorUiSnapshot {
        Arc::clone(&self.editor_ui_snapshot)
    }

    /// Whether this chain currently has a visible, restored editor container.
    /// Clone the shared identity before native queries; never take the DSP inner
    /// lock or send IPC to the plugin process from the input handler.
    pub(crate) fn has_visible_editor(&self) -> bool {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
        };
        let editors = read_editor_ui_snapshot(&self.editor_ui_snapshot);
        editors
            .registered_hwnd_pids
            .iter()
            .any(|(&raw, &expected_pid)| {
                let hwnd = HWND(raw as *mut _);
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    raw != 0
                        && pid == expected_pid
                        && IsWindow(Some(hwnd)).as_bool()
                        && IsWindowVisible(hwnd).as_bool()
                        && !IsIconic(hwnd).as_bool()
                }
            })
    }

    /// HUD raise hook を登録する。引数のクロージャは `set_all_guis_topmost` 等の
    /// 末尾で発火される。クロージャ側は latest-value latch の更新だけを行い、
    /// 非ブロッキングで返ること (worker thread から呼ばれる可能性があるため)。
    #[allow(dead_code)]
    pub fn set_hud_raise_hook(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.hud_raise_hook.lock() {
            *slot = Some(hook);
        }
    }

    /// HUD raise hook を発火 (= 登録済みクロージャを呼ぶ)。inner lock を握ったまま
    /// 呼ばないこと (Codex P2 #5: hook 内 send が間接的に lock を取り得るため)。
    /// Mutex を短時間取って clone → lock 解放 → 呼び出し の順で contention を避ける。
    fn fire_hud_raise_hook(&self) {
        let hook = {
            let guard = match self.hud_raise_hook.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            guard.clone()
        };
        if let Some(h) = hook {
            h();
        }
    }

    /// `editor_hwnds` snapshot を再構築する。**現在 visible (= `gui_visible == true`)
    /// で `IsWindow` で生存している HWND** だけを set に入れる。
    /// `gui_hwnd` は hidden 後も残るので「slot に HWND があるだけ」では入れない。
    ///
    /// Lock 順序 (Codex 7 P2 #5):
    /// 1. inner lock で「HWND + visible 状態」をローカル `Vec` にコピー (短時間)。
    /// 2. inner lock 解放後に Windows API (`IsWindow`) を呼んで filter。
    /// 3. inner を取り直して候補がまだ同じなら snapshot を入れ替える。
    ///    GUI worker と UI thread の refresh が前後しても古い capture は publish しない。
    fn refresh_editor_hwnds_snapshot(&self) {
        // Step 1: revision と HWND capture を同じ inner lock で順序づける。
        let (revision, candidates, registered_candidates, bridge_pids): (
            u64,
            Vec<(u64, u32)>,
            Vec<(u64, u32)>,
            std::collections::HashSet<u32>,
        ) = {
            let inner = match self.inner.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            (
                self.editor_snapshot_revision.fetch_add(1, Ordering::AcqRel) + 1,
                Self::editor_snapshot_candidates(&inner),
                Self::registered_editor_snapshot_candidates(&inner),
                Self::bridge_snapshot_candidates(&inner),
            )
        };

        // Step 2: inner lock 外で IsWindow チェックして filter。
        #[cfg(windows)]
        let filtered: Vec<(u64, u32)> = {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::IsWindow;
            candidates
                .iter()
                .copied()
                .filter(|(raw, _)| {
                    let hwnd = HWND(*raw as *mut _);
                    unsafe { IsWindow(Some(hwnd)) }.as_bool()
                })
                .collect()
        };
        #[cfg(not(windows))]
        let filtered: Vec<(u64, u32)> = candidates.clone();

        let next = EditorUiSnapshot {
            registered_hwnd_pids: registered_candidates.iter().copied().collect(),
            hwnds: filtered.iter().map(|(hwnd, _)| *hwnd).collect(),
            hwnd_pids: filtered.iter().copied().collect(),
            bridge_pids: bridge_pids.clone(),
        };

        // Step 3: inner を握ったまま候補と revision を確認し、両 view を一度に公開。
        // 全 writer の revision 更新も inner の下なので、check と swap の間に
        // 新しい refresh/disable が割り込むことはない。
        let inner = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if !editor_snapshot_publish_is_current(
            revision,
            self.editor_snapshot_revision.load(Ordering::Acquire),
            &candidates,
            &Self::editor_snapshot_candidates(&inner),
        ) || registered_candidates != Self::registered_editor_snapshot_candidates(&inner)
            || bridge_pids != Self::bridge_snapshot_candidates(&inner)
        {
            return;
        }
        publish_editor_ui_snapshot(&self.editor_ui_snapshot, next);
    }

    fn editor_snapshot_candidates(inner: &DspBridgeInner) -> Vec<(u64, u32)> {
        inner
            .slots
            .iter()
            .filter(|s| s.gui_hwnd != 0 && s.gui_visible)
            .map(|s| (s.gui_hwnd, s.bridge.process_id()))
            .collect()
    }

    fn registered_editor_snapshot_candidates(inner: &DspBridgeInner) -> Vec<(u64, u32)> {
        inner
            .slots
            .iter()
            .filter(|slot| slot.gui_hwnd != 0)
            .map(|slot| (slot.gui_hwnd, slot.bridge.process_id()))
            .collect()
    }

    fn bridge_snapshot_candidates(inner: &DspBridgeInner) -> std::collections::HashSet<u32> {
        inner
            .slots
            .iter()
            .map(|slot| slot.bridge.process_id())
            .collect()
    }

    /// VST editor の owner にする mIV 側 HWND を返す。
    ///
    /// 優先順:
    /// 1. **`fullscreen_owner_hwnd` (= presenter HWND) が登録されているとき**は
    ///    無条件にそれを返す。これにより cursor / foreground の状態に関わらず、
    ///    フルスクリーン中は VST editor が必ず presenter HWND の owned になる。
    ///    `WindowFromPoint` が cursor 下の HUD HWND を返してしまうケースを排除する。
    /// 2. フルスクリーン外では従来通り cursor / foreground 経由で mIV process の
    ///    任意の top-level (= main / 設定ダイアログ等) を選び、取れなければ main にフォールバック。
    ///
    /// HUD HWND は `set_hud_hwnd` で別系統に登録されるが、`current_gui_owner_hwnd`
    /// の候補には決して出ない (= VST が HUD owned になり目的逆転するのを防ぐ)。
    #[cfg(windows)]
    fn current_gui_owner_hwnd(&self) -> u64 {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::System::Threading::GetCurrentProcessId;
        use windows::Win32::UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
            IsWindow, WindowFromPoint,
        };

        if self.gui_owner_policy == GuiOwnerPolicy::Unowned {
            return 0;
        }
        if self.gui_owner_policy == GuiOwnerPolicy::FixedMain {
            let main = self.main_hwnd.load(Ordering::Acquire);
            if main != 0
                && unsafe { IsWindow(Some(windows::Win32::Foundation::HWND(main as *mut _))) }
                    .as_bool()
            {
                return main;
            }
            crate::logger::log("[VST3 GUI] fixed main owner is unavailable".to_string());
            return 0;
        }

        // 1. フルスクリーン中は presenter HWND を強制 (= cursor 依存判定をバイパス)。
        let fullscreen = self.fullscreen_owner_hwnd.load(Ordering::Acquire);
        if fullscreen != 0 {
            return fullscreen;
        }

        // 2. フルスクリーン外は従来通り cursor / foreground 経由 (HUD HWND は除外)。
        let hud = self.hud_hwnd.load(Ordering::Acquire);
        let fallback = self.main_hwnd.load(Ordering::Acquire);
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                let hovered = WindowFromPoint(pt);
                if !hovered.0.is_null() {
                    let root = GetAncestor(hovered, GA_ROOT);
                    let owner = if root.0.is_null() { hovered } else { root };
                    let owner_raw = owner.0 as u64;
                    // HUD HWND は owner 候補から除外 (念のため、フルスクリーン外では
                    // HUD HWND も 0 のはずだが、過渡期に残ったケースも防ぐ)。
                    if hud != 0 && owner_raw == hud {
                        // 次の foreground 経路にフォールスルー
                    } else {
                        let mut owner_pid = 0_u32;
                        let _ = GetWindowThreadProcessId(owner, Some(&mut owner_pid));
                        if owner_pid == GetCurrentProcessId() {
                            return owner_raw;
                        }
                    }
                }
            }

            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return fallback;
            }
            let raw = hwnd.0 as u64;
            if hud != 0 && raw == hud {
                return fallback;
            }
            let mut foreground_pid = 0_u32;
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut foreground_pid));
            if foreground_pid == GetCurrentProcessId() {
                return raw;
            }
        }
        fallback
    }

    #[cfg(not(windows))]
    fn current_gui_owner_hwnd(&self) -> u64 {
        self.main_hwnd.load(Ordering::Acquire)
    }

    fn sync_existing_gui_owner(&self, owner_hwnd: u64) {
        if self.gui_owner_policy == GuiOwnerPolicy::Unowned || owner_hwnd == 0 {
            return;
        }
        let bridges: Vec<Arc<Bridge>> = {
            let inner = self.inner.lock().unwrap();
            let mut bridges: Vec<Arc<Bridge>> = Vec::new();
            for slot in inner.slots.iter().filter(|s| s.gui_hwnd != 0) {
                if !bridges.iter().any(|b| Arc::ptr_eq(b, &slot.bridge)) {
                    bridges.push(slot.bridge.clone());
                }
            }
            bridges
        };
        for bridge in bridges {
            if let Err(err) = bridge.set_chain_owner(owner_hwnd) {
                crate::logger::log(format!(
                    "[VST3 GUI] set_chain_owner failed owner=0x{owner_hwnd:x}: {err}"
                ));
            }
        }
    }

    fn sync_existing_gui_owner_to_current_viewport(&self) {
        self.sync_existing_gui_owner(self.current_gui_owner_hwnd());
    }

    pub fn set_existing_guis_owner_to_main(&self) {
        self.sync_existing_gui_owner(self.main_hwnd.load(Ordering::Acquire));
    }

    pub fn set_existing_guis_owner_to_hwnd(&self, owner_hwnd: u64) {
        self.sync_existing_gui_owner(owner_hwnd);
    }

    /// audio output の sample_rate (= cpal 出力レート)。0 = 未設定。UI で
    /// プラグイン latency を ms に変換する際の分母として使う。
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::Acquire)
    }

    #[cfg(windows)]
    fn foreground_belongs_to_miv_or_bridge(&self) -> bool {
        let editors = read_editor_ui_snapshot(&self.editor_ui_snapshot);
        match crate::video::native_window::foreground_ui_group(
            &editors.hwnd_pids,
            &editors.bridge_pids,
        ) {
            crate::video::native_window::ForegroundUiGroup::OwnProcess
            | crate::video::native_window::ForegroundUiGroup::RegisteredEditor
            | crate::video::native_window::ForegroundUiGroup::OtherBridgeWindow
            | crate::video::native_window::ForegroundUiGroup::Unknown => return true,
            crate::video::native_window::ForegroundUiGroup::External => {}
        }
        false
    }

    #[cfg(not(windows))]
    fn foreground_belongs_to_miv_or_bridge(&self) -> bool {
        true
    }

    /// `audio-pump` スレッドからのホットパスチェック。Mutex を取らない。
    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// `audio-pump` スレッドからのホットパスチェック。Mutex を取らない。
    /// 0 ならパススルー (= 早期 return) できる。
    #[inline]
    pub fn active_slot_count(&self) -> usize {
        self.active_slot_count.load(Ordering::Acquire)
    }

    pub fn session_disabled_reason(&self) -> Option<String> {
        self.session_disabled_reason.lock().unwrap().clone()
    }

    fn latency_limit_samples(&self) -> u32 {
        let rate = self.sample_rate();
        let rate = if rate == 0 { 48_000 } else { rate };
        (MAX_PDC_LATENCY_SECS * rate as f64) as u32
    }

    fn latest_slot_latency(slot: &PluginSlot) -> u32 {
        let latest = slot.bridge.cached_latency_samples_value_slot(slot.slot_id);
        if latest == u32::MAX {
            slot.latency_samples
        } else {
            latest
        }
    }

    fn current_latency_total(inner: &DspBridgeInner) -> u32 {
        inner
            .slots
            .iter()
            .filter(|slot| matches!(slot.state, SlotState::Loaded) && !slot.bypass)
            .fold(0u32, |sum, slot| {
                sum.saturating_add(Self::latest_slot_latency(slot))
            })
    }

    fn update_slot_latency(slot: &mut PluginSlot, latest: u32) {
        if matches!(slot.state, SlotState::Loaded) && latest != slot.latency_samples {
            crate::logger::log(format!(
                "[VST3 PDC] slot latency_samples updated: '{}' {} -> {}",
                slot.plugin_name.as_deref().unwrap_or("?"),
                slot.latency_samples,
                latest
            ));
            slot.latency_samples = latest;
        }
    }

    fn latency_snapshot(&self, inner: &DspBridgeInner) -> (Vec<(u32, bool, bool)>, u32) {
        let slots = inner
            .slots
            .iter()
            .map(|slot| {
                let latest = slot.bridge.cached_latency_samples_value_slot(slot.slot_id);
                let loaded = matches!(slot.state, SlotState::Loaded);
                let latency = if loaded && latest != u32::MAX {
                    latest
                } else {
                    slot.latency_samples
                };
                (
                    latency,
                    slot.bypass || !loaded,
                    loaded && latest != u32::MAX && latest != slot.latency_samples,
                )
            })
            .collect();
        (slots, self.latency_limit_samples())
    }

    pub(crate) fn projected_latency_samples(&self) -> u32 {
        #[cfg(test)]
        if let Some(processor) = self.test_audio_processor.get() {
            return processor.latency();
        }
        let inner = self.inner.lock().unwrap();
        let total = Self::current_latency_total(&inner);
        if self.latency_policy != LatencyPolicy::AutoBypass || total <= self.latency_limit_samples()
        {
            return total;
        }
        let (slots, max) = self.latency_snapshot(&inner);
        plan_latency(
            &slots,
            self.latency_policy == LatencyPolicy::AutoBypass,
            max,
        )
        .0
    }

    /// PDC (Plugin Delay Compensation) 用: アクティブな (Loaded && !bypass) スロットの
    /// `latency_samples` を合計して返す (= プラグインチェーン全体の構造的遅延、サンプル数)。
    ///
    /// audio-pump 側はこれを sample_rate で割って秒に変換し、AudioBuffer に同梱する。
    /// `fill_output` がそれを `clock.set_audio_pts` 時に減算することで、video clock を
    /// プラグインチェーン分遅らせ、A/V sync が保たれる仕組み。
    ///
    /// **呼び出し頻度**: pump push 毎 (= ~21ms 周期)。Mutex を取るが slots iter のみで
    /// 軽量。bypass 切替や latency 変化があれば次の push で自動追従する。
    ///
    /// **動的 latency 反映**: 各スロットの bridge から `cached_latency_samples_value()` を
    /// pull して、Loaded 時の値と異なれば slot.latency_samples を更新する。
    /// プラグインが UI でモード切替して `restartComponent(kLatencyChanged)` を発火すると、
    /// bridge プロセスがそれを検知し stdout で通知 → mIV 側 event-pump が atomic 更新 →
    /// このメソッドが次回呼ばれた時に slot に反映、UI も次のフレームで新しい値が見える。
    ///
    /// **自動 bypass (Codex 助言、2026-05-01 改訂)**:
    /// 計算は `plan_latency` が行い、この関数はその結果を反映する。
    /// 判定は次の 2 段階:
    ///
    /// 1. **個別 latency 更新時** (= `latest != s.latency_samples`): その slot 単独で
    ///    `MAX_PDC_LATENCY_SECS` 超過なら bypass する (= 単一 plugin が大きすぎる)。
    ///    ログ連打を避けるため値変化時のみ。
    ///
    /// 2. **合計 active total** が `MAX_PDC_LATENCY_SECS` を超えるなら、active slot の
    ///    うち latency_samples 最大のものを bypass する (= 合計が cap 以下になるまで loop)。
    ///    複数 plugin の合計が原因のケース (= 個別はどれも < 2s だが合計 > 2s) に対応。
    ///    選ばれた有効スロットごとにログを 1 回出す。
    ///
    /// settings には永続化しない (= ランタイム保護、再起動後は再評価される)。
    /// Host delivery is handled by `sync_auto_bypass_to_host` on the UI thread.
    pub fn total_latency_samples(&self) -> u32 {
        #[cfg(test)]
        if let Some(processor) = self.test_audio_processor.get() {
            return processor.latency();
        }
        let sr = self.sample_rate();
        let mut inner = self.inner.lock().unwrap();
        let total = Self::current_latency_total(&inner);
        if self.latency_policy != LatencyPolicy::AutoBypass || total <= self.latency_limit_samples()
        {
            for slot in &mut inner.slots {
                if matches!(slot.state, SlotState::Loaded) {
                    let latest = Self::latest_slot_latency(slot);
                    Self::update_slot_latency(slot, latest);
                }
            }
            return total;
        }
        let (slots, max) = self.latency_snapshot(&inner);
        let (total, decisions) = plan_latency(
            &slots,
            self.latency_policy == LatencyPolicy::AutoBypass,
            max,
        );
        for (index, (slot, &(latest, _, updated))) in inner.slots.iter_mut().zip(&slots).enumerate()
        {
            if updated {
                Self::update_slot_latency(slot, latest);
            }
            if decisions
                .iter()
                .any(|decision| decision.individual && decision.index == index)
            {
                slot.bypass = true;
                slot.auto_bypassed_for_latency = true;
                crate::logger::log(format!(
                    "[VST3 PDC] AUTO-BYPASS (individual): '{}' latency {} samples ({:.1}ms) exceeds {:.1}s cap.",
                    slot.plugin_name.as_deref().unwrap_or("?"),
                    slot.latency_samples,
                    slot.latency_samples as f64 / sr.max(1) as f64 * 1000.0,
                    MAX_PDC_LATENCY_SECS
                ));
            }
        }
        for decision in decisions.iter().filter(|decision| !decision.individual) {
            let slot = &mut inner.slots[decision.index];
            slot.bypass = true;
            slot.auto_bypassed_for_latency = true;
            crate::logger::log(format!(
                "[VST3 PDC] AUTO-BYPASS (total): chain total {:.1}ms exceeds {:.1}s cap, disabling largest active plugin '{}' ({:.1}ms).",
                decision.total_before as f64 / sr.max(1) as f64 * 1000.0,
                MAX_PDC_LATENCY_SECS,
                slot.plugin_name.as_deref().unwrap_or("?"),
                slot.latency_samples as f64 / sr.max(1) as f64 * 1000.0
            ));
        }
        if !decisions.is_empty() {
            let count = inner
                .slots
                .iter()
                .filter(|s| !s.bypass && matches!(s.state, SlotState::Loaded))
                .count();
            self.active_slot_count.store(count, Ordering::Release);
            drop(inner);
            // Wake once per new auto-bypass decision batch, after releasing the state lock.
            self.wake_gui_result();
        }
        total
    }

    /// UI-thread only: audio-thread sends could wait on the same write lock as large state restores.
    /// Do not decide here: a stopped plugin's knob may only pass briefly through excessive latency.
    pub fn sync_auto_bypass_to_host(&self) {
        if self.latency_policy != LatencyPolicy::AutoBypass {
            return;
        }
        let mut updates = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap();
            for slot in &mut inner.slots {
                if matches!(slot.state, SlotState::Loaded) && slot.bypass && !slot.host_bypass {
                    slot.host_bypass = true;
                    updates.push((Arc::clone(&slot.bridge), slot.slot_id));
                }
            }
        }
        for (bridge, slot_id) in updates {
            let _ = bridge.set_bypass_slot(slot_id, true);
        }
    }

    pub fn state(&self) -> DspState {
        self.inner.lock().unwrap().state
    }

    /// 全スロットの SlotInfo を返す (UI 表示用)。
    pub fn slots(&self) -> Vec<SlotInfo> {
        self.inner
            .lock()
            .unwrap()
            .slots
            .iter()
            .map(|s| SlotInfo {
                plugin_path: s.plugin_path.clone(),
                plugin_name: s.plugin_name.clone(),
                state: s.state,
                latency_samples: s.latency_samples,
                bypass: s.bypass,
                gui_visible: s.gui_visible,
                auto_bypassed_for_latency: s.auto_bypassed_for_latency,
            })
            .collect()
    }

    /// 指定 idx のスロット情報を返す。
    pub fn slot(&self, idx: usize) -> Option<SlotInfo> {
        self.inner.lock().unwrap().slots.get(idx).map(|s| SlotInfo {
            plugin_path: s.plugin_path.clone(),
            plugin_name: s.plugin_name.clone(),
            state: s.state,
            latency_samples: s.latency_samples,
            bypass: s.bypass,
            gui_visible: s.gui_visible,
            auto_bypassed_for_latency: s.auto_bypassed_for_latency,
        })
    }

    /// VST3 機能を有効化する。bridge exe を APPDATA に展開する (子プロセスは
    /// プラグイン追加時に `add_plugin` から個別に spawn される)。
    /// 既に enable 済みなら no-op。
    pub fn enable(&self) -> Result<(), String> {
        self.require_startup_permission()?;
        let mut inner = self.inner.lock().unwrap();
        if matches!(inner.state, DspState::Enabled) {
            return Ok(());
        }
        // bridge exe が APPDATA に展開できるか先にテスト (失敗時はここで早期 return)
        extract::ensure_bridge_extracted().map_err(|e| format!("bridge exe 展開失敗: {e}"))?;
        inner.state = DspState::Enabled;
        *self.session_disabled_reason.lock().unwrap() = None;
        self.enabled.store(true, Ordering::Release);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn install_audio_processor_for_test(&self, processor: Arc<dyn TestAudioProcessor>) {
        assert!(self.test_audio_processor.set(processor).is_ok());
        self.mark_enabled_without_bridge_for_test();
        self.active_slot_count.store(1, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn mark_enabled_without_bridge_for_test(&self) {
        self.inner.lock().unwrap().state = DspState::Enabled;
        self.enabled.store(true, Ordering::Release);
    }

    /// Install only the loaded plugin boundary; all GUI operations remain real.
    #[cfg(test)]
    pub(crate) fn install_fake_host_for_test(&self, host: Arc<Bridge>) {
        let mut inner = self.inner.lock().unwrap();
        inner.slots.push(PluginSlot {
            slot_id: 0,
            bridge: host,
            plugin_path: "fake-host".into(),
            plugin_name: Some("fake-host".into()),
            state: SlotState::Loaded,
            latency_samples: 0,
            bypass: false,
            host_bypass: false,
            gui_hwnd: 0,
            normal_screen_rect: None,
            gui_visible: false,
            user_hidden: false,
            auto_bypassed_for_latency: false,
            desired_window_pos: None,
            desired_window_size: None,
            gui_host: None,
            gui_close_signal: None,
            gui_resize_signal: None,
            pending_resize_notify: None,
            last_resize_notify: None,
            gui_resize_session_signal: None,
            gui_app_active_signal: None,
            gui_resize_session_active: false,
        });
    }

    #[cfg(test)]
    pub(crate) fn install_fake_host_slot_for_test(
        &self,
        host: Arc<Bridge>,
        slot_id: u64,
        plugin_path: String,
    ) {
        self.install_fake_host_for_test(host);
        let mut inner = self.inner.lock().unwrap();
        let slot = inner.slots.last_mut().unwrap();
        slot.slot_id = slot_id;
        slot.plugin_path = plugin_path;
        inner.next_slot_id = inner.next_slot_id.max(slot_id + 1);
        self.recalc_active_count(&inner);
    }

    #[cfg(test)]
    pub(crate) fn try_slot_bypass_for_test(&self, idx: usize) -> Option<(bool, bool)> {
        let inner = self.inner.try_lock().ok()?;
        inner
            .slots
            .get(idx)
            .map(|slot| (slot.bypass, slot.auto_bypassed_for_latency))
    }

    #[cfg(test)]
    pub(crate) fn set_fake_slot_id_for_test(&self, slot_id: u64) {
        self.inner.lock().unwrap().slots[0].slot_id = slot_id;
    }

    #[cfg(test)]
    pub(crate) fn gui_all_visible_desired_for_test(&self) -> bool {
        self.gui_all_visible_desired.load(Ordering::Acquire)
    }

    /// VST3 機能を無効化する。全スロットを破棄して各 bridge 子プロセスを終了する。
    pub fn disable(&self) {
        self.disable_with_reason(None);
    }

    pub fn disable_with_reason(&self, reason: Option<String>) {
        self.enabled.store(false, Ordering::Release);
        self.active_slot_count.store(0, Ordering::Release);
        *self.session_disabled_reason.lock().unwrap() = reason;
        let mut inner = self.inner.lock().unwrap();
        for slot in inner.slots.drain(..) {
            // bridge は Arc<Bridge> なので、まだ使用中なら解放されない。
            // shutdown は best-effort で送るが、Arc の最後の参照が落ちる時点で
            // Drop 経路で kill される。
            let _ = slot.bridge.shutdown_async();
        }
        inner.next_slot_id = 0;
        inner.state = DspState::Disabled;
        self.editor_snapshot_revision.fetch_add(1, Ordering::AcqRel);
        // Publish the empty identity under the same inner lock as revision
        // invalidation, so an older refresh cannot restore a stale editor.
        publish_editor_ui_snapshot(&self.editor_ui_snapshot, EditorUiSnapshot::default());
        drop(inner);
        // bridge disconnect / quarantine 経路。HUD は VST がいなくなったあと
        // 最前面を維持しておきたいので念のため raise hook を発火する。
        self.fire_hud_raise_hook();
    }

    /// 指定パスの VST3 プラグインを新しいスロットとしてチェーン末尾に追加する。
    /// **worker thread から呼ぶ前提** (= bridge spawn は ~数百 ms 取るので UI を止めない)。
    /// 戻り値: 追加された位置 (idx)。
    pub fn add_plugin(
        &self,
        plugin_path: &str,
        sample_rate: u32,
        block_size: u32,
        bypass: bool,
        user_hidden: bool,
        initial_state: Option<&str>,
        initial_window_pos: Option<(i32, i32)>,
        initial_window_size: Option<(u32, u32)>,
    ) -> Result<usize, String> {
        #[cfg(test)]
        if let Some(result) =
            crate::video::audio_device::intercept_plugin_addition_for_test(sample_rate)
        {
            return result;
        }
        self.add_plugin_with_load_timeout(
            plugin_path,
            sample_rate,
            block_size,
            bypass,
            user_hidden,
            initial_state,
            initial_window_pos,
            initial_window_size,
            std::time::Duration::from_secs(20),
        )
    }

    /// Worker-only variant for callers with a stricter enclosing operation budget.
    pub(crate) fn add_plugin_with_load_timeout(
        &self,
        plugin_path: &str,
        sample_rate: u32,
        block_size: u32,
        bypass: bool,
        user_hidden: bool,
        initial_state: Option<&str>,
        initial_window_pos: Option<(i32, i32)>,
        initial_window_size: Option<(u32, u32)>,
        load_timeout: std::time::Duration,
    ) -> Result<usize, String> {
        self.require_startup_permission()?;
        // enable 状態チェック (Mutex を保持しない)
        if !self.is_enabled() {
            return Err("VST3 が無効化されています (enable を先に)".to_string());
        }

        crate::logger::log(format!(
            "[VST3 GUI] add_plugin request path=\"{}\" bypass={} hidden={} initial_pos={:?} initial_size={:?}",
            plugin_path, bypass, user_hidden, initial_window_pos, initial_window_size
        ));

        let (bridge_arc, slot_id) = {
            let inner = self.inner.lock().unwrap();
            if let Some(first) = inner.slots.first() {
                let slot_id = inner.next_slot_id.max(inner.slots.len() as u64).max(1);
                (first.bridge.clone(), slot_id)
            } else {
                drop(inner);
                let exe = extract::ensure_bridge_extracted()
                    .map_err(|e| format!("bridge exe 展開失敗: {e}"))?;
                let gui_signal_wake = self.gui_result_wake.lock().unwrap().clone();
                let mut bridge = Bridge::spawn_with_gui_signal_wake(
                    exe,
                    |line| crate::logger::log(format!("[vst3-bridge] {line}")),
                    gui_signal_wake,
                    &self.environment,
                )
                .map_err(|e| format!("bridge spawn 失敗: {e}"))?;
                if let Err(e) = bridge.send(&Cmd::Hello {
                    version: crate::video::dsp::bridge::PROTOCOL_VERSION,
                }) {
                    let reason = format!("hello send: {e}");
                    self.disable_with_reason(Some(reason.clone()));
                    return Err(reason);
                }
                match bridge.recv() {
                    Ok(Event::Ready { version }) => {
                        // T09 (v0.9.0): bridge exe が古い・新しすぎる場合は
                        // PROTOCOL_VERSION 不一致で握りつぶさず spawn を失敗させる。
                        // Codex P2 round 6: 単に Err を返すだけだと per-plugin skip 扱いで
                        // chain が is_enabled() のまま放置される。明示的に
                        // `disable_with_reason` してセッション全体を止める。
                        if let Err(reason) = bridge::require_current_protocol(version) {
                            self.disable_with_reason(Some(reason.clone()));
                            return Err(reason);
                        }
                    }
                    Ok(Event::Error { detail }) => {
                        // T09 (v0.9.0): bridge 側が version mismatch / その他で error を返した
                        let reason = format!("VST3 bridge handshake error: {detail}");
                        self.disable_with_reason(Some(reason.clone()));
                        return Err(reason);
                    }
                    Ok(other) => {
                        let reason = format!("予期しないイベント (ready 待ち): {other:?}");
                        self.disable_with_reason(Some(reason.clone()));
                        return Err(reason);
                    }
                    Err(e) => {
                        let reason = format!("ready recv: {e}");
                        self.disable_with_reason(Some(reason.clone()));
                        return Err(reason);
                    }
                }
                bridge
                    .open_audio_pipe(
                        plugin_path,
                        sample_rate,
                        block_size,
                        initial_state,
                        self.strict_state,
                    )
                    .map_err(|e| format!("open_audio_pipe: {e}"))?;
                (Arc::new(bridge), 0)
            }
        };

        let _sync_guard = if slot_id != 0 {
            Some(bridge_arc.sync_call_guard())
        } else {
            None
        };

        if slot_id != 0 {
            bridge_arc
                .add_plugin_to_chain(
                    slot_id,
                    plugin_path,
                    initial_state,
                    bypass,
                    self.strict_state,
                )
                .map_err(|e| format!("add_plugin_to_chain: {e}"))?;
        }

        // loaded イベントを待つ (= bridge は state 復元 + setActive 完了後に Loaded を返す)
        let load_deadline = std::time::Instant::now() + load_timeout;
        let (plugin_name, latency_samples) = loop {
            let now = std::time::Instant::now();
            if now >= load_deadline {
                drop(_sync_guard);
                self.disable_with_reason(Some(format!("Plugin load timed out: {plugin_path}")));
                return Err(format!("plugin load timed out: {plugin_path}"));
            }
            match bridge_arc.recv_timeout(load_deadline - now) {
                Ok(Event::Loaded {
                    plugin_name,
                    latency_samples,
                    slot_id: got_slot,
                }) if got_slot == slot_id => break (plugin_name, latency_samples),
                Ok(Event::Error { detail }) => {
                    let bridge_poisoned = detail.contains("timeout")
                        || detail.contains("timed out")
                        || detail.contains("quarantined");
                    drop(_sync_guard);
                    if bridge_poisoned {
                        crate::logger::log(format!(
                            "[VST3] disabling bridge for this session after plugin load error: {detail}"
                        ));
                        self.disable_with_reason(Some(format!(
                            "Plugin load error for {plugin_path}: {detail}"
                        )));
                    }
                    return Err(format!("プラグインロード失敗: {detail}"));
                }
                Ok(_) => continue,
                Err(e) => {
                    drop(_sync_guard);
                    self.disable_with_reason(Some(format!(
                        "Bridge event receive failed while loading {plugin_path}: {e}"
                    )));
                    return Err(format!("recv: {e}"));
                }
            }
        };
        if bypass {
            let _ = bridge_arc.set_bypass_slot(slot_id, true);
        }
        drop(_sync_guard);
        // PDC 診断: プラグインがレポートした latency をログに残す。
        crate::logger::log(format!(
            "[VST3 PDC] plugin loaded: '{}' latency_samples={} ({:.3}ms@{}Hz)",
            plugin_name,
            latency_samples,
            latency_samples as f64 / sample_rate as f64 * 1000.0,
            sample_rate,
        ));

        // ── プラグイン pre-warm: 無音ブロックを数回流し、内部状態 (フィルタ係数の
        //   FTZ 経路 / IIR ステート / 内部 alloc / ページフォルト等) を温める。
        //   これがないと「動画再生開始直後に process_block の応答が遅く、cpal が
        //   下流で underrun してプチプチノイズになる」現象が出る (動画 4-5 個目以降は
        //   別動画が来ても plugin の状態は維持されているので問題なし、初回のみ重い)。
        //   block_size * 2 channels, 20 ブロック ≈ 200ms 相当の silence を流す。
        {
            let n = (block_size as usize) * 2;
            let silence = vec![0.0f32; n];
            let mut dst = vec![0.0f32; n];
            for _ in 0..20 {
                // T07 (v0.9.0) Codex P2: `push_audio` + `pull_audio` の pair で
                // `pull_audio` が short read を Ok(n<dst.len()) で返すケースを
                // 見落としていた。`process_audio_blocking` を使えば
                // short read は Err 化される (deadline 内に揃わなければ TimedOut)。
                if bridge_arc
                    .process_audio_blocking(&silence, &mut dst, 200)
                    .is_err()
                {
                    break;
                }
            }
        }

        // sample_rate を DspBridge に保存 (= UI 表示用、初回 add_plugin で設定)
        self.sample_rate.store(sample_rate, Ordering::Release);

        let idx = self.publish_loaded_slot(PluginSlot {
            slot_id,
            bridge: bridge_arc,
            plugin_path: plugin_path.to_string(),
            plugin_name: Some(plugin_name),
            state: SlotState::Loaded,
            latency_samples,
            bypass,
            host_bypass: bypass,
            gui_hwnd: 0,
            normal_screen_rect: None,
            gui_visible: false,
            user_hidden,
            auto_bypassed_for_latency: false,
            desired_window_pos: initial_window_pos,
            desired_window_size: initial_window_size,
            gui_host: None,
            gui_close_signal: None,
            gui_resize_signal: None,
            pending_resize_notify: None,
            last_resize_notify: None,
            gui_resize_session_signal: None,
            gui_app_active_signal: None,
            gui_resize_session_active: false,
        });
        self.refresh_editor_hwnds_snapshot();
        self.prewarm_slot_gui(idx);
        Ok(idx)
    }

    fn publish_loaded_slot(&self, slot: PluginSlot) -> usize {
        let idx = {
            let mut inner = self.inner.lock().unwrap();
            let idx = inner.slots.len();
            inner.next_slot_id = inner
                .next_slot_id
                .max(slot.slot_id.saturating_add(1))
                .max(1);
            inner.slots.push(slot);
            self.recalc_active_count(&inner);
            idx
        };
        self.wake_gui_result();
        idx
    }

    /// 全 Loaded スロットのプラグイン内部状態 (= EQ カーブ / chunk) を **並列に** query する。
    /// 戻り値: `(plugin_path, base64_state)` のリスト。失敗した slot は **含めない**
    /// (= 呼出側は path 検索で既存 state を上書きするだけ、失敗 slot の state は保持される)。
    ///
    /// **path をキーにする**: `settings.vst3_plugins` と bridge slots は load 失敗で
    /// index がズレうるため (Codex P2、2026-05-01)。path 一意性は preferences が保証。
    ///
    /// **並列実行**: 各 bridge への IPC は独立 (= 別子プロセス + 別 stdin/stdout +
    /// 別 shm) なので、N 個の `query_state_sync` を並列に走らせて total wait を
    /// `N × 1秒` から `max(1秒)` に短縮する。チェーン上限 10 個で worst case ~1 秒。
    /// shutdown / settings.save 経由で呼ばれるので UI 同期 hot-path には乗らない。
    /// bypass の slot も query する (= 内部 state はあるので保存対象)。
    pub fn snapshot_all_plugin_states(&self) -> Vec<(String, String)> {
        // T22 (Codex R-VST-003): 旧 API はテスト・worker thread から呼ばれていた経路の互換。
        // 10 秒の総枠を内部で持つ (= 旧 1秒×10 slot と同じ最悪値)。UI スレッドは
        // 必ず `snapshot_all_plugin_states_with_deadline` を呼ぶこと。
        self.snapshot_all_plugin_states_with_deadline(std::time::Duration::from_secs(10))
    }

    /// 総時間 deadline を上限とする snapshot バリアント (T22 / Codex R-VST-003)。
    ///
    /// chain bridge では stdout/event stream を共有するため per-slot query は順次実行
    /// しかできないが、UI スレッドから呼ぶ場合は 10 slot × 1秒 タイムアウトで最大
    /// 10 秒のフリーズに化けていた。本 API は `total_deadline` を渡し、残り時間で
    /// per-slot timeout を min(残り, 1秒) に絞り込む。残りが切れた slot は skip。
    ///
    /// UI スレッドからは 2 秒、終了 / disable 経路は 1 秒程度を推奨。worker thread から
    /// 呼ぶ場合 (= chain rebuild 内) は 10 秒など長め。
    pub fn snapshot_all_plugin_states_with_deadline(
        &self,
        total_deadline: std::time::Duration,
    ) -> Vec<(String, String)> {
        if !self.is_enabled() {
            return Vec::new();
        }
        let bridges: Vec<(String, Arc<Bridge>, u64)> = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .filter(|s| matches!(s.state, SlotState::Loaded))
                .map(|s| (s.plugin_path.clone(), s.bridge.clone(), s.slot_id))
                .collect()
        };
        if bridges.is_empty() {
            return Vec::new();
        }
        let started = std::time::Instant::now();
        let per_slot_cap = std::time::Duration::from_secs(1);
        let total = bridges.len();
        let mut out = Vec::with_capacity(total);
        let mut skipped: usize = 0;
        for (idx, (path, bridge, slot_id)) in bridges.into_iter().enumerate() {
            let elapsed = started.elapsed();
            if elapsed >= total_deadline {
                skipped = total - idx;
                break;
            }
            let remaining = total_deadline - elapsed;
            let slot_timeout = remaining.min(per_slot_cap);
            match bridge.query_state_sync_slot(slot_id, slot_timeout) {
                Ok(state) => out.push((path, state)),
                Err(e) => crate::logger::log(format!(
                    "[VST3] snapshot_all_plugin_states: query failed for '{}': {e}",
                    path,
                )),
            }
        }
        if skipped > 0 {
            crate::logger::log(format!(
                "[VST3] snapshot_all_plugin_states: total deadline {}ms exceeded, {} slot(s) skipped (= 最新 state は前回値を保持)",
                total_deadline.as_millis(),
                skipped,
            ));
        }
        out
    }

    /// Snapshot the real slot under the DSP lock; serialization and pipe I/O run
    /// after releasing it, without an audio processing permit.
    pub(crate) fn send_now_playing(
        &self,
        snapshot: &crate::effetune::now_playing::NowPlayingSnapshot,
    ) -> std::io::Result<()> {
        let (host, slot_id) = {
            let inner = self.inner.lock().unwrap();
            let slot = inner.slots.first().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotConnected, "no EffeTune slot")
            })?;
            (Arc::clone(&slot.bridge), slot.slot_id)
        };
        host.send(&snapshot.command(slot_id))
    }

    pub(crate) fn send_playback_position(&self, mut command: bridge::Cmd) -> std::io::Result<()> {
        let (host, real_slot) = {
            let inner = self.inner.lock().unwrap();
            let slot = inner.slots.first().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotConnected, "no EffeTune slot")
            })?;
            (Arc::clone(&slot.bridge), slot.slot_id)
        };
        let bridge::Cmd::SetPlaybackPosition { slot_id, .. } = &mut command else {
            unreachable!("position command");
        };
        *slot_id = real_slot;
        host.send(&command)
    }

    /// Request the first loaded plugin's state without occupying the normal
    /// bridge event channel. The receiver may be waited on by a worker.
    pub fn query_first_state_concurrent(
        &self,
    ) -> Result<
        crossbeam_channel::Receiver<Result<String, bridge::ConcurrentStateError>>,
        bridge::ConcurrentStateError,
    > {
        let (bridge, slot_id) = {
            let inner = self.inner.lock().unwrap();
            let slot = inner.slots.first().ok_or_else(|| {
                bridge::ConcurrentStateError::HostResponse("no EffeTune plugin loaded".to_string())
            })?;
            (Arc::clone(&slot.bridge), slot.slot_id)
        };
        bridge.query_state_concurrent(slot_id)
    }

    /// Only the controller's serial worker sends sound commands. Copy the host
    /// handle under the metadata lock, then release it before pipe I/O/waits.
    pub(crate) fn sound_request(
        &self,
        command: bridge::SoundCommand,
    ) -> Result<
        crossbeam_channel::Receiver<Result<bridge::SoundReply, bridge::ConcurrentStateError>>,
        bridge::ConcurrentStateError,
    > {
        let (host, slot_id) = {
            let inner = self.inner.lock().unwrap();
            let slot = inner
                .slots
                .first()
                .ok_or(bridge::ConcurrentStateError::HostExited)?;
            (Arc::clone(&slot.bridge), slot.slot_id)
        };
        host.sound_request(slot_id, command)
    }

    pub(crate) fn sound_locked(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .slots
            .first()
            .is_some_and(|slot| slot.bridge.sound_locked())
    }

    pub(crate) fn poll_sound_release(&self) -> Option<bridge::SoundLockRelease> {
        self.inner
            .lock()
            .unwrap()
            .slots
            .first()?
            .bridge
            .poll_sound_release()
    }

    pub fn host_exit_code_after(&self, timeout: Duration) -> Option<u32> {
        let host = self
            .inner
            .lock()
            .unwrap()
            .slots
            .first()
            .map(|slot| Arc::clone(&slot.bridge))?;
        host.wait_host_exit_code(timeout)
    }

    /// Used only when the dedicated EffeTune host exceeds the exit fence.
    pub fn terminate_host_now(&self) {
        let bridges: Vec<Arc<Bridge>> = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .map(|slot| Arc::clone(&slot.bridge))
                .collect()
        };
        for bridge in bridges {
            bridge.terminate_now();
        }
    }

    /// The host-control worker owns this setting and the pipe writes. The atomic
    /// snapshot also configures future editor creation before Show.
    pub(crate) fn set_gui_show_in_taskbar(&self, value: bool) {
        self.gui_show_in_taskbar.store(value, Ordering::Release);
        let targets: Vec<_> = self
            .inner
            .lock()
            .unwrap()
            .slots
            .iter()
            .filter(|s| s.gui_hwnd != 0)
            .map(|s| (Arc::clone(&s.bridge), s.slot_id))
            .collect();
        for (bridge, slot_id) in targets {
            if let Err(error) = bridge.send_value(&serde_json::json!({ "cmd": "set_gui_taskbar", "slot_id": slot_id, "value": value })) {
                self.report_gui_failure(format!("taskbar setting: {error}"));
            }
        }
    }

    /// Return path-keyed outer positions/sizes. EffeTune reads only the host's
    /// completed normal-screen snapshot, including while iconic. Generic VST
    /// retains its existing GetWindowRect path. Drain GUI signals before saving.
    pub fn snapshot_all_window_positions(&self) -> Vec<(String, i32, i32, u32, u32)> {
        if !self.is_enabled() {
            return Vec::new();
        }
        let inner = self.inner.lock().unwrap();
        inner
            .slots
            .iter()
            .filter(|s| s.gui_hwnd != 0)
            .filter_map(|s| {
                if self.gui_owner_policy == GuiOwnerPolicy::Unowned {
                    s.normal_screen_rect.map(|r| {
                        (
                            s.plugin_path.clone(),
                            r.x,
                            r.y,
                            r.outer_width,
                            r.outer_height,
                        )
                    })
                } else {
                    gui::get_window_rect(s.gui_hwnd)
                        .map(|(x, y, w, h)| (s.plugin_path.clone(), x, y, w, h))
                }
            })
            .collect()
    }

    /// シーク時の同期 reset fence (= Codex 助言、2026-05-01):
    /// **アクティブ (= !bypass && Loaded)** プラグインに `Cmd::Reset` を送り、
    /// 各 bridge が `ResetDone` ack を返すまで待つ。
    ///
    /// bridge 側の挙動:
    /// 1. control thread が `reset_pending_` flag を立てる
    /// 2. audio thread が loop 先頭で flag を見て、in/out ring を drain + plugin reset
    ///    + ResetDone を返す (= process と setProcessing を同 thread で直列化、race 排除)
    ///
    /// mIV 側の効果:
    /// - シーク前 audio (= bridge in_ring + out_ring + plugin delay-line) を完全 flush
    /// - post-seek audio が plugin に流れる時点で plugin は zero state (= 正しい新規再生)
    ///
    /// **呼び出しタイミング**: pump thread から「新 seek 世代の最初の post-seek frame を
    /// process_block する直前」に呼ぶ。これにより post-seek input は reset 後の plugin で
    /// 処理される。
    ///
    /// **active filter** (Codex P2-1, 2026-05-01): bypass=true の slot は `process_block`
    /// チェーンに入っていないので reset 不要。`process_block()` / `total_latency_samples()`
    /// と同じ active 判定 (= !bypass && Loaded) で filter する。これで bypass 状態の slot
    /// (= 例 auto-bypass された plugin) で無駄な reset を走らせないので、シーク 1 回あたりの
    /// 総 reset 時間が短縮される。
    ///
    /// **timeout** (Codex P2-2, 2026-05-01): 2.0 秒に延長。
    /// 内訳: bridge audio thread `read_in_available` 100ms timeout + reset 処理 数 ms +
    /// `flush_with_silence` (= 最大 ~200ms@2s latency) + IPC roundtrip + 安全余裕。
    /// timeout 時は **CRITICAL log** を出して return (= 後続 process_block は走るので、
    /// pre-seek tail が一瞬漏れる可能性あり、log でユーザーが気付ける)。
    /// 完全な fence-fail (= 該当 bridge を mute or 一時 bypass) は将来課題 (P2-2 残)。
    pub fn reset_plugins_sync(&self) {
        if !self.is_enabled() {
            return;
        }
        if let Err(error) = self.try_reset_plugins_sync() {
            crate::logger::log(format!(
                "[VST3] CRITICAL: reset_plugins_sync failed: {error}; pre-seek audio may leak briefly"
            ));
        }
    }

    pub fn try_reset_plugins_sync(&self) -> Result<(), String> {
        #[cfg(test)]
        if let Some(processor) = self.test_audio_processor.get() {
            return processor.reset();
        }
        self.try_reset_plugins_before(Instant::now() + std::time::Duration::from_secs(2))
    }

    pub fn try_reset_plugins_before(&self, deadline: Instant) -> Result<(), String> {
        if !self.is_enabled() {
            return Err("VST3 bridge disabled".to_string());
        }
        let mut bridges: Vec<Arc<Bridge>> = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .filter(|s| !s.bypass && matches!(s.state, SlotState::Loaded))
                .map(|s| s.bridge.clone())
                .collect()
        };
        bridges.dedup_by(|a, b| Arc::ptr_eq(a, b));
        if bridges.is_empty() {
            return Ok(());
        }
        // 各 bridge ごとに `reset_sync` (= ID 付き send + ack 照合 wait) を呼ぶ。
        // 順次実行で十分 (= active bridge 数 max 10、各 reset は数 ms-数百 ms)。
        for b in &bridges {
            if Instant::now() >= deadline {
                return Err("reset deadline expired".to_string());
            }
            b.reset_sync_result_until(deadline)?;
        }
        Ok(())
    }

    /// 全 active プラグインに **無音ブロックを N 個流す**。
    ///
    /// 用途は 2 つ:
    /// 1. 動画再生終了時 (= AudioOutput drop): bridge in_ring に残った最後の audio が
    ///    プラグイン LUFS / Visualizer に表示され続けるのを止めるため、silence を
    ///    押し込んで visualizer を 0 に落とす
    /// 2. 動画再生直前の追加 warm-up: kick_off_vst3_startup から呼び、cpal callback の
    ///    最初の数ブロックに対して bridge IPC が安定して走る状態にする
    ///
    /// blocks=10 で約 100ms 相当 (block_size=480 @ 48kHz)。bridge への push が
    /// fail した時点で打ち切り (= 既にシャットダウン中の bridge をキックして
    /// 待機しないようにする)。
    pub fn flush_silence(&self, block_size: u32, blocks: u32) {
        #[cfg(test)]
        if let Some(processor) = self.test_audio_processor.get() {
            processor.flush();
            return;
        }
        if !self.is_enabled() {
            return;
        }
        let mut bridges: Vec<Arc<Bridge>> = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .filter(|s| matches!(s.state, SlotState::Loaded))
                .map(|s| s.bridge.clone())
                .collect()
        };
        bridges.dedup_by(|a, b| Arc::ptr_eq(a, b));
        if bridges.is_empty() {
            return;
        }
        let n = (block_size as usize) * 2;
        let silence = vec![0.0f32; n];
        let mut dst = vec![0.0f32; n];
        for b in &bridges {
            for _ in 0..blocks {
                // T07 (v0.9.0) Codex P2: short read を Err 化するため
                // `process_audio_blocking` を使う (pair 呼び出しでは Ok(0<want) を
                // 見逃していた)。
                if b.process_audio_blocking(&silence, &mut dst, 200).is_err() {
                    break;
                }
            }
        }
    }

    /// Native main state used by the worker before publishing a new show intent.
    pub fn main_window_is_minimized(&self) -> bool {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::IsIconic;
        unsafe { IsIconic(HWND(self.main_hwnd.load(Ordering::Acquire) as *mut _)) }.as_bool()
    }

    /// Worker-only checked presentation after hidden attach. A failed pipe write
    /// must not publish requested-visible state to the toolbar.
    pub fn show_slot_gui_checked(
        &self,
        idx: usize,
        minimized_sequence: u64,
        remote_token: u64,
    ) -> Result<(), String> {
        self.show_slot_gui_checked_with_origin(idx, minimized_sequence, remote_token, None)
            .map(|_| ())
    }

    pub(crate) fn show_slot_gui_checked_with_origin(
        &self,
        idx: usize,
        minimized_sequence: u64,
        remote_token: u64,
        auto_revision: Option<u64>,
    ) -> Result<bridge::GuiVisibilityOutcome, String> {
        let (bridge, slot_id, hwnd) = {
            let inner = self.inner.lock().unwrap();
            let slot = inner.slots.get(idx).ok_or("GUI slot is missing")?;
            (Arc::clone(&slot.bridge), slot.slot_id, slot.gui_hwnd)
        };
        if hwnd == 0 || self.gui_gate.get().is_none() {
            return Err("GUI or presentation gate is not attached".into());
        }
        if auto_revision.is_none() {
            foreground::allow_host(bridge.process_id());
        }
        // Only the ordered host signal stream publishes slot visibility.
        bridge
            .set_gui_visibility_checked_with_origin(
                slot_id,
                true,
                minimized_sequence,
                remote_token,
                auto_revision,
            )
            .map_err(|error| error.to_string())
    }

    pub fn attach_slot_gui_hidden(&self, idx: usize) -> Result<(), String> {
        let result = self.ensure_slot_gui_attached(idx, false, true);
        self.refresh_editor_hwnds_snapshot();
        result
    }

    pub fn set_slot_gui_remote_session_checked(
        &self,
        idx: usize,
        active: bool,
    ) -> Result<(), String> {
        let slot = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .get(idx)
                .map(|s| (Arc::clone(&s.bridge), s.slot_id))
        };
        if let Some((bridge, slot_id)) = slot {
            bridge.send_value(&serde_json::json!({
                "cmd": "set_gui_remote_session", "slot_id": slot_id, "active": u32::from(active),
            })).map_err(|error| format!("GUI suppression: {error}"))?;
        }
        Ok(())
    }

    /// Worker-side main visibility relay; host reads IsIconic at execution time.
    pub fn sync_main_window_visibility(&self) {
        if self.gui_owner_policy != GuiOwnerPolicy::Unowned {
            return;
        }
        let slots: Vec<_> = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .map(|slot| (Arc::clone(&slot.bridge), slot.slot_id))
                .collect()
        };
        for (bridge, slot_id) in slots {
            self.dispatch_gui_value(
                bridge,
                serde_json::json!({
                    "cmd": "sync_gui_main_visibility", "slot_id": slot_id,
                }),
            );
        }
    }

    pub fn activate_slot_gui(&self, idx: usize) {
        use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
        let slot = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .get(idx)
                .map(|slot| (Arc::clone(&slot.bridge), slot.slot_id))
        };
        if let Some((bridge, slot_id)) = slot {
            unsafe {
                let _ = AllowSetForegroundWindow(bridge.process_id());
            }
            self.dispatch_gui_value(
                bridge,
                serde_json::json!({
                    "cmd": "activate_gui", "slot_id": slot_id,
                }),
            );
        }
    }

    fn send_slot_gui_visible(&self, idx: usize, visible: bool) {
        let slot = {
            let inner = self.inner.lock().unwrap();
            inner.slots.get(idx).map(|s| (s.bridge.clone(), s.slot_id))
        };
        if let Some((bridge, slot_id)) = slot {
            if !visible {
                crate::logger::log(format!(
                    "[VST3 GUI] send_slot_gui_visible idx={idx} slot={slot_id} visible=false"
                ));
            }
            let _ = bridge.send_value(&serde_json::json!({
                "cmd": "set_gui_visible",
                "slot_id": slot_id,
                "visible": if visible { 1 } else { 0 },
            }));
        }
    }

    fn send_slot_gui_topmost(&self, idx: usize, topmost: bool) {
        let slot = {
            let inner = self.inner.lock().unwrap();
            inner.slots.get(idx).map(|s| (s.bridge.clone(), s.slot_id))
        };
        if let Some((bridge, slot_id)) = slot {
            let _ = bridge.send_value(&serde_json::json!({
                "cmd": "set_gui_topmost",
                "slot_id": slot_id,
                "topmost": if topmost { 1 } else { 0 },
            }));
        }
    }

    fn send_slot_gui_app_active(&self, idx: usize, active: bool) {
        let slot = {
            let inner = self.inner.lock().unwrap();
            inner.slots.get(idx).map(|s| (s.bridge.clone(), s.slot_id))
        };
        if let Some((bridge, slot_id)) = slot {
            self.dispatch_gui_value(
                bridge,
                serde_json::json!({
                    "cmd": "set_gui_app_active",
                    "slot_id": slot_id,
                    "active": if active { 1 } else { 0 },
                }),
            );
        }
    }

    fn send_chain_z_order(&self, ordered_top_to_bottom: &[u64], topmost: bool) {
        let commands: Vec<(Arc<Bridge>, Vec<u64>)> = {
            let inner = self.inner.lock().unwrap();
            let mut out: Vec<(Arc<Bridge>, Vec<u64>)> = Vec::new();
            for hwnd in ordered_top_to_bottom {
                let Some(slot) = inner.slots.iter().find(|s| s.gui_hwnd == *hwnd) else {
                    continue;
                };
                if let Some((_, slots)) = out.iter_mut().find(|(b, _)| Arc::ptr_eq(b, &slot.bridge))
                {
                    slots.push(slot.slot_id);
                } else {
                    out.push((slot.bridge.clone(), vec![slot.slot_id]));
                }
            }
            out
        };

        for (bridge, slots) in commands {
            if slots.is_empty() {
                continue;
            }
            let ordered_slots = slots
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            self.dispatch_gui_value(
                bridge,
                serde_json::json!({
                    "cmd": "set_chain_z_order",
                    "topmost": if topmost { 1 } else { 0 },
                    "ordered_slots": ordered_slots,
                }),
            );
        }
    }

    fn send_chain_visible(&self, ordered_top_to_bottom: &[u64], visible: bool, topmost: bool) {
        let commands: Vec<(Arc<Bridge>, Vec<u64>)> = {
            let inner = self.inner.lock().unwrap();
            let mut out: Vec<(Arc<Bridge>, Vec<u64>)> = Vec::new();
            for hwnd in ordered_top_to_bottom {
                let Some(slot) = inner.slots.iter().find(|s| s.gui_hwnd == *hwnd) else {
                    continue;
                };
                if let Some((_, slots)) = out.iter_mut().find(|(b, _)| Arc::ptr_eq(b, &slot.bridge))
                {
                    slots.push(slot.slot_id);
                } else {
                    out.push((slot.bridge.clone(), vec![slot.slot_id]));
                }
            }
            out
        };
        for (bridge, slots) in commands {
            let ordered_slots = slots
                .iter()
                .map(|slot| slot.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let _ = bridge.send_value(&serde_json::json!({
                "cmd": "set_chain_visible",
                "visible": if visible { 1 } else { 0 },
                "topmost": if topmost { 1 } else { 0 },
                "ordered_slots": ordered_slots,
            }));
        }
    }

    fn prewarm_slot_gui(&self, idx: usize) {
        crate::logger::log(format!(
            "[VST3 GUI] hidden prewarm skipped for slot {idx}: GUI editors attach on first visible show"
        ));
    }

    pub fn show_slot_gui(&self, idx: usize) -> Result<(), String> {
        let result = self.ensure_slot_gui_attached(idx, true, true);
        // editor が visible になった可能性があるので allowlist 更新。
        // 失敗時 (= attach error / quarantine 等) でも `disable_with_reason` が走った
        // 可能性があるので refresh は維持する (Codex CP1 P3 反映)。
        self.refresh_editor_hwnds_snapshot();
        // raise hook は **成功時のみ** 発火 (失敗時に raise しても意味がないため)。
        if result.is_ok() {
            self.fire_hud_raise_hook();
        }
        result
    }

    pub fn show_slot_gui_async(self: Arc<Self>, idx: usize) {
        if self.gui_show_all_in_progress.swap(true, Ordering::AcqRel) {
            crate::logger::log(format!(
                "[VST3 GUI] show_slot_gui idx={idx} skipped: GUI attach already in progress"
            ));
            return;
        }
        let bridge = Arc::clone(&self);
        if let Err(err) = std::thread::Builder::new()
            .name(format!("vst3-gui-show-slot-{idx}"))
            .spawn(move || {
                crate::logger::log(format!("[VST3 GUI] async show-slot begin idx={idx}"));
                let attach_ok = match bridge.ensure_slot_gui_attached(idx, true, true) {
                    Ok(()) => true,
                    Err(err) => {
                        crate::logger::log(format!(
                            "[VST3 GUI] async show-slot failed idx={idx}: {err}"
                        ));
                        false
                    }
                };
                // 失敗時でも `disable_with_reason` 経由で stale が残る可能性があるので
                // refresh は維持。raise hook は成功時のみ発火 (Codex CP1 P3 反映)。
                bridge.refresh_editor_hwnds_snapshot();
                if attach_ok {
                    bridge.fire_hud_raise_hook();
                }
                bridge
                    .gui_show_all_in_progress
                    .store(false, Ordering::Release);
                if let Some(wake) = bridge.gui_result_wake.lock().unwrap().as_ref() {
                    wake();
                }
                crate::logger::log(format!("[VST3 GUI] async show-slot end idx={idx}"));
            })
        {
            self.gui_show_all_in_progress
                .store(false, Ordering::Release);
            crate::logger::log(format!(
                "[VST3 GUI] failed to spawn async show-slot idx={idx}: {err}"
            ));
            self.report_gui_failure(format!("GUI attach worker spawn: {err}"));
        }
    }

    fn is_bridge_poison_detail(detail: &str) -> bool {
        detail.contains("timeout") || detail.contains("timed out") || detail.contains("quarantined")
    }

    fn ensure_slot_gui_attached(
        &self,
        idx: usize,
        visible: bool,
        clear_user_hidden: bool,
    ) -> Result<(), String> {
        let result = self.ensure_slot_gui_attached_inner(idx, visible, clear_user_hidden);
        if let Err(error) = &result {
            if error != "main HWND not ready" {
                self.report_gui_failure(error.clone());
            }
        }
        result
    }

    fn ensure_slot_gui_attached_inner(
        &self,
        idx: usize,
        visible: bool,
        clear_user_hidden: bool,
    ) -> Result<(), String> {
        if visible
            && self.gui_owner_policy == GuiOwnerPolicy::FixedMain
            && self.current_gui_owner_hwnd() == 0
        {
            return Err("main HWND not ready".to_string());
        }
        // 既存ウィンドウが作成済みなら可視化のみで早期 return (= 高速パス)
        // **z-order は触らない**: ユーザーが手で並べた前後関係を保持する (Codex P1)。
        // ただし `gui_topmost_desired` の現在値は最後に適用する (= fullscreen 中に
        // 作った HWND にも TOPMOST が反映される、Codex P3)。
        {
            let inner = self.inner.lock().unwrap();
            if let Some(slot) = inner.slots.get(idx) {
                if !matches!(slot.state, SlotState::Loaded) {
                    return Err("プラグイン未ロード".to_string());
                }
                if slot.gui_hwnd != 0 {
                    if self.gui_owner_policy == GuiOwnerPolicy::Unowned {
                        return Ok(());
                    }
                    drop(inner);
                    if visible {
                        self.sync_existing_gui_owner_to_current_viewport();
                    }
                    self.send_slot_gui_visible(idx, visible);
                    // 現在の topmost desired state を反映
                    let topmost = self.gui_topmost_desired.load(Ordering::Acquire);
                    if visible {
                        self.send_slot_gui_topmost(idx, topmost);
                    }
                    let mut inner2 = self.inner.lock().unwrap();
                    if let Some(s2) = inner2.slots.get_mut(idx) {
                        s2.gui_visible = visible;
                        if clear_user_hidden {
                            s2.user_hidden = false;
                        }
                    }
                    return Ok(());
                }
            } else {
                return Err("スロット範囲外".to_string());
            }
        }

        // ─ Step 1: bridge に推奨 GUI サイズを問い合わせる (Mutex 外) ─
        let (bridge_arc, slot_id) = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .get(idx)
                .map(|s| (s.bridge.clone(), s.slot_id))
                .ok_or_else(|| "スロット範囲外".to_string())?
        };
        let plugin_name = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .get(idx)
                .and_then(|s| s.plugin_name.clone())
                .unwrap_or_else(|| "VST3 Plugin".to_string())
        };
        let mut gui_sync_guard = Some(bridge_arc.sync_call_guard());
        bridge_arc
            .send_value(&serde_json::json!({
                "cmd": "query_gui_size",
                "slot_id": slot_id,
            }))
            .map_err(|e| format!("send QueryGuiSize: {e}"))?;
        let (pref_w, pref_h, resizable) =
            match bridge_arc.recv_timeout(std::time::Duration::from_secs(6)) {
                Ok(Event::GuiSize {
                    width,
                    height,
                    resizable,
                }) => (width, height, resizable),
                Ok(other) => {
                    crate::logger::log(format!(
                        "vst3 query_gui_size: unexpected {other:?}, fallback 1200x800"
                    ));
                    (1200, 800, true)
                }
                Err(e) => {
                    crate::logger::log(format!("vst3 query_gui_size: {e}, fallback 1200x800"));
                    drop(gui_sync_guard.take());
                    if !self.gui_failure_owned_by_controller() {
                        self.disable_with_reason(Some(format!(
                            "GUI size query timed out for {plugin_name}: {e}"
                        )));
                    }
                    return Err(format!("query_gui_size recv: {e}"));
                }
            };

        // ─ Step 2: ホストウィンドウを spawn (resizable に応じてサイズ変更可否を切替) ─
        // 初期位置は slot に保持されている `desired_window_pos` を使う (= settings から
        // 復元した値、または前回終了時の値)。None なら OS 既定 (= 中央付近) で開く。
        let (initial_pos, initial_size) = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .get(idx)
                .map(|s| (s.desired_window_pos, s.desired_window_size))
                .unwrap_or((None, None))
        };
        let owner_hwnd = self.current_gui_owner_hwnd();
        if !self.gui_owner_policy.accepts_owner(owner_hwnd) {
            return Err("main HWND not ready".to_string());
        }
        crate::logger::log(format!(
            "[VST3 GUI] show_gui request idx={} slot={} name=\"{}\" visible={} initial_pos={:?} initial_size={:?} pref={}x{} resizable={}",
            idx,
            slot_id,
            plugin_name,
            visible,
            initial_pos,
            initial_size,
            pref_w,
            pref_h,
            resizable
        ));

        // ─ Step 3: bridge に attach 命令 (Mutex 外、bridge_arc 経由) ─
        bridge_arc
            .send_value(&serde_json::json!({
                "cmd": "show_gui",
                "slot_id": slot_id,
                "owner_hwnd": owner_hwnd,
                "unowned": if self.gui_owner_policy == GuiOwnerPolicy::Unowned { 1 } else { 0 },
                "gui_gate_name": self.gui_gate.get().map(|gate| gate.name()),
                "main_hwnd": if self.gui_owner_policy == GuiOwnerPolicy::Unowned { self.main_hwnd.load(Ordering::Acquire) } else { 0 },
                "visible": if visible { 1 } else { 0 },
                "width": pref_w,
                "height": pref_h,
                "resizable": if resizable { 1 } else { 0 },
                "hide_bypass_button": if self.show_editor_bypass_button { 0 } else { 1 },
                "show_in_taskbar": self.gui_show_in_taskbar.load(Ordering::Acquire),
                "has_initial_pos": if initial_pos.is_some() { 1 } else { 0 },
                "x": initial_pos.map(|p| p.0).unwrap_or(0),
                "y": initial_pos.map(|p| p.1).unwrap_or(0),
                "has_initial_size": if initial_size.is_some() { 1 } else { 0 },
                "outer_width": initial_size.map(|s| s.0).unwrap_or(0),
                "outer_height": initial_size.map(|s| s.1).unwrap_or(0),
                "title": plugin_name,
            }))
            .map_err(|e| format!("send ShowGui: {e}"))?;
        let mut hwnd = 0_u64;
        let mut attached_normal_rect = None;
        match bridge_arc.recv_timeout(std::time::Duration::from_secs(6)) {
            Ok(Event::GuiAttached {
                width: _,
                height: _,
                slot_id: got_slot,
                container_hwnd,
                normal_rect,
            }) if got_slot == slot_id => {
                hwnd = container_hwnd;
                attached_normal_rect = normal_rect.filter(|rect| rect.valid());
                if hwnd == 0 {
                    return Err("bridge did not return editor HWND".to_string());
                }
            }
            Ok(Event::Error { detail }) => {
                if Self::is_bridge_poison_detail(&detail) && !self.gui_failure_owned_by_controller()
                {
                    drop(gui_sync_guard.take());
                    self.disable_with_reason(Some(format!(
                        "GUI attach failed for {plugin_name}: {detail}"
                    )));
                }
                return Err(format!("gui attach: {detail}"));
            }
            Ok(other) => {
                crate::logger::log(format!("vst3 attach: unexpected {other:?}"));
            }
            Err(e) => {
                drop(gui_sync_guard.take());
                if !self.gui_failure_owned_by_controller() {
                    self.disable_with_reason(Some(format!(
                        "GUI attach timed out for {plugin_name}: {e}"
                    )));
                }
                return Err(format!("attach recv: {e}"));
            }
        }

        // ─ Step 4: スロットに GUI 情報を書き戻す ─
        drop(gui_sync_guard.take());

        let mut inner = self.inner.lock().unwrap();
        if let Some(slot) = inner.slots.get_mut(idx) {
            slot.gui_hwnd = hwnd;
            slot.normal_screen_rect = attached_normal_rect;
            slot.gui_visible = visible;
            // 起動後 settings から復元された user_hidden=true 状態でも、明示的な
            // show_slot_gui (= パネル「GUI」ボタン押下) で初めて作成された window
            // なので user_hidden を解除する (= 既存 hwnd!=0 の早期 return path と同様)。
            if clear_user_hidden {
                slot.user_hidden = false;
            }
            slot.gui_host = None;
            slot.gui_close_signal = None;
            slot.gui_resize_signal = None;
            slot.pending_resize_notify = None;
            slot.last_resize_notify = None;
            slot.gui_resize_session_signal = None;
            slot.gui_app_active_signal = None;
            slot.gui_resize_session_active = false;
        }
        drop(inner);
        // Publish each attached container before any later IPC (including the
        // next slot's attach). A show-all worker may already have shown this
        // editor while the remainder of the chain is still being attached.
        // Both the IPC guard and inner lock are released before publication.
        self.refresh_editor_hwnds_snapshot();
        // 新規作成時も「現在の topmost desired state」を反映
        // (= フルスクリーン中に作った HWND にも TOPMOST が必ず付く、Codex P3 対応)。
        if visible {
            let topmost = self.gui_topmost_desired.load(Ordering::Acquire);
            self.send_slot_gui_topmost(idx, topmost);
        }
        Ok(())
    }

    /// 指定 idx のプラグイン GUI を **隠す** (= 一括 hide / 内部呼出用)。
    /// `user_hidden` フラグは触らない。VST 全体トグル / フルスクリーン解除等の
    /// 暗黙 hide パスで使う。
    pub fn hide_slot_gui(&self, idx: usize) {
        crate::logger::log(format!("[VST3 GUI] hide_slot_gui idx={idx}"));
        let hwnd = {
            let mut inner = self.inner.lock().unwrap();
            if let Some(slot) = inner.slots.get_mut(idx) {
                slot.gui_visible = false;
                slot.gui_hwnd
            } else {
                0
            }
        };
        if hwnd != 0 {
            self.send_slot_gui_visible(idx, false);
        }
        // HUD raise allowlist から外す + raise hook 発火 (VST が消えたら HUD は他の
        // editor の前にいるはずだが、念のため再アサート)。
        self.refresh_editor_hwnds_snapshot();
        self.fire_hud_raise_hook();
    }

    fn record_user_hidden_from_host(&self, idx: usize) {
        if let Some(slot) = self.inner.lock().unwrap().slots.get_mut(idx) {
            slot.gui_visible = false;
            slot.user_hidden = true;
        }
        self.refresh_editor_hwnds_snapshot();
        self.fire_hud_raise_hook();
    }

    /// 指定 idx のプラグイン GUI をユーザーが明示的に閉じた。
    /// `user_hidden = true` をセットし、以降の `set_all_guis_visible(true)` (=
    /// VST ボタン全表示) では表示しない (= ユーザー報告 2026-04 「個別に閉じた
    /// ものは再表示しないでほしい」)。
    pub fn user_hide_slot_gui(&self, idx: usize) {
        crate::logger::log(format!("[VST3 GUI] user_hide_slot_gui idx={idx}"));
        let hwnd = {
            let mut inner = self.inner.lock().unwrap();
            if let Some(slot) = inner.slots.get_mut(idx) {
                slot.gui_visible = false;
                slot.user_hidden = true;
                slot.gui_hwnd
            } else {
                0
            }
        };
        if hwnd != 0 {
            self.send_slot_gui_visible(idx, false);
        }
        // HUD raise allowlist から外す + raise hook 発火。
        self.refresh_editor_hwnds_snapshot();
        self.fire_hud_raise_hook();
    }

    /// 指定 idx の GUI が表示中かをトグルする。
    pub fn toggle_slot_gui(&self, idx: usize) -> Result<(), String> {
        let visible = {
            let inner = self.inner.lock().unwrap();
            inner.slots.get(idx).map(|s| s.gui_visible).unwrap_or(false)
        };
        if visible {
            self.hide_slot_gui(idx);
            Ok(())
        } else {
            self.show_slot_gui(idx)
        }
    }

    /// 全プラグイン GUI を表示/非表示一斉トグル (= VST ボタン)。
    ///
    /// **z-order 保持** (Codex P1 / ユーザー報告 2026-04):
    /// - hide 直前に **現在の z-order を snapshot**
    /// - show 後に snapshot を bottom-to-top で SetWindowPos 復元
    /// これでユーザーが手で並べた前後関係が VST トグル後も保たれる。
    ///
    /// **per-slot user_hidden 尊重**: スロットごとの `user_hidden` フラグが
    /// true のスロットは、VST 全体トグルで show=true にしても表示しない
    /// (= ユーザーが個別に GUI × した状態を尊重)。
    pub fn set_all_guis_visible(&self, target_visible: bool) {
        self.gui_all_visible_desired
            .store(target_visible, Ordering::Release);
        self.set_all_guis_visible_blocking(target_visible);
    }

    /// UI-facing VST-button path. Hiding existing GUI windows is quick and stays
    /// synchronous, but first-visible editor attach may block inside a plugin for
    /// many seconds, so showing missing editors runs on a background worker.
    pub fn set_all_guis_visible_async(self: Arc<Self>, target_visible: bool) {
        self.gui_all_visible_desired
            .store(target_visible, Ordering::Release);
        if !target_visible {
            self.set_all_guis_visible_blocking(false);
            return;
        }

        if self.gui_show_all_in_progress.swap(true, Ordering::AcqRel) {
            crate::logger::log(
                "[VST3 GUI] show-all already in progress; keeping latest visible request"
                    .to_string(),
            );
            return;
        }

        let bridge = Arc::clone(&self);
        if let Err(err) = std::thread::Builder::new()
            .name("vst3-gui-show-all".to_string())
            .spawn(move || {
                crate::logger::log("[VST3 GUI] async show-all begin".to_string());
                bridge.set_all_guis_visible_blocking(true);
                if !bridge.gui_all_visible_desired.load(Ordering::Acquire) {
                    bridge.set_all_guis_visible_blocking(false);
                }
                bridge
                    .gui_show_all_in_progress
                    .store(false, Ordering::Release);
                crate::logger::log("[VST3 GUI] async show-all end".to_string());
            })
        {
            self.gui_show_all_in_progress
                .store(false, Ordering::Release);
            crate::logger::log(format!("[VST3 GUI] failed to spawn async show-all: {err}"));
        }
    }

    fn set_all_guis_visible_blocking(&self, target_visible: bool) {
        if !target_visible {
            // ── hide 経路: 現 z-order を snapshot してから全 hide ──
            let target_hwnds: Vec<u64> = {
                let inner = self.inner.lock().unwrap();
                inner
                    .slots
                    .iter()
                    .filter(|s| s.gui_hwnd != 0 && s.gui_visible)
                    .map(|s| s.gui_hwnd)
                    .collect()
            };
            let snapshot = if target_hwnds.is_empty() {
                Vec::new()
            } else {
                let snapshot = gui::snapshot_z_order(&target_hwnds);
                if snapshot.is_empty() {
                    target_hwnds.clone()
                } else {
                    snapshot
                }
            };
            let n = {
                let mut inner = self.inner.lock().unwrap();
                inner.last_z_order_snapshot = snapshot.clone();
                inner.slots.len()
            };
            let mut hide_hwnds = Vec::new();
            {
                let mut inner = self.inner.lock().unwrap();
                for idx in 0..n {
                    if let Some(slot) = inner.slots.get_mut(idx) {
                        if slot.gui_hwnd != 0 && slot.gui_visible {
                            hide_hwnds.push(slot.gui_hwnd);
                            slot.gui_visible = false;
                        }
                    }
                }
            }
            if !snapshot.is_empty() {
                self.send_chain_visible(&snapshot, false, false);
            }
        } else {
            // ── show 経路: 全 SW_SHOWNA → snapshot 順序で z-order 復元 ──
            // user_hidden=true のスロットは飛ばす。
            self.sync_existing_gui_owner_to_current_viewport();

            enum ShowAction {
                Skip,
                BatchExisting(u64),
                Create,
            }

            let n = {
                let inner = self.inner.lock().unwrap();
                inner.slots.len()
            };
            let mut shown_hwnds: Vec<u64> = Vec::with_capacity(n);
            for idx in 0..n {
                let action = {
                    let mut inner = self.inner.lock().unwrap();
                    match inner.slots.get_mut(idx) {
                        Some(slot)
                            if !slot.user_hidden && matches!(slot.state, SlotState::Loaded) =>
                        {
                            if slot.gui_hwnd != 0 {
                                // Existing HWNDs are shown only by the final DeferWindowPos batch,
                                // avoiding a visible intermediate z-order before restoration.
                                slot.gui_visible = true;
                                slot.user_hidden = false;
                                ShowAction::BatchExisting(slot.gui_hwnd)
                            } else {
                                ShowAction::Create
                            }
                        }
                        _ => ShowAction::Skip,
                    }
                };

                match action {
                    ShowAction::Skip => {}
                    ShowAction::BatchExisting(hwnd) => {
                        shown_hwnds.push(hwnd);
                    }
                    ShowAction::Create => {
                        if let Err(err) = self.ensure_slot_gui_attached(idx, true, true) {
                            crate::logger::log(format!(
                                "[VST3 GUI] show-all attach failed idx={idx}: {err}"
                            ));
                            continue;
                        }
                        let hwnd = {
                            let mut inner = self.inner.lock().unwrap();
                            if let Some(slot) = inner.slots.get_mut(idx) {
                                if slot.gui_hwnd != 0 {
                                    slot.gui_visible = true;
                                    slot.user_hidden = false;
                                }
                                slot.gui_hwnd
                            } else {
                                0
                            }
                        };
                        if hwnd != 0 {
                            shown_hwnds.push(hwnd);
                        }
                    }
                }
            }
            // ── z-order 復元: snapshot を bottom-to-top で SetWindowPos ──
            // snapshot に含まれる HWND だけ対象 (= user_hidden で skip した
            // スロットや、新規に追加されて snapshot に無いものは触らない)。
            let snapshot: Vec<u64> = {
                let inner = self.inner.lock().unwrap();
                inner.last_z_order_snapshot.clone()
            };
            let shown_set: std::collections::HashSet<u64> = shown_hwnds.iter().copied().collect();
            let mut restore_order: Vec<u64> = snapshot
                .into_iter()
                .filter(|hwnd| shown_set.contains(hwnd))
                .collect();
            for hwnd in shown_hwnds {
                if !restore_order.contains(&hwnd) {
                    restore_order.push(hwnd);
                }
            }
            if !restore_order.is_empty() && self.gui_all_visible_desired.load(Ordering::Acquire) {
                let topmost = self.gui_topmost_desired.load(Ordering::Acquire);
                self.send_chain_visible(&restore_order, true, topmost);
            }
        }

        // editor_hwnds snapshot を再構築 (visible / IsWindow フィルタで stale 排除)。
        // VST z-order が変わった可能性があるので HUD raise 要求を流す。
        // どちらも inner lock 外で実行する (Codex 7 P2 #5)。
        self.refresh_editor_hwnds_snapshot();
        self.fire_hud_raise_hook();
    }

    /// 全プラグイン GUI ウィンドウの TOPMOST 属性を一斉切替。
    /// - フルスクリーン動画再生に入るとき `true` (= 動画の上に出す)
    /// - フルスクリーン解除時 `false` (= 通常 z-order に戻す。SSL Meter Pro 等の
    ///   ポップアップメニューが正しく動作するため非フルスクリーン中は TOPMOST 解除)
    ///
    /// **Codex P1 対応**: `SetWindowPos(HWND_TOPMOST/HWND_NOTOPMOST)` は呼び出し
    /// 順に z-order を上書きするため、ユーザーが手で並べた前後関係が壊れる。
    /// 切替前にデスクトップの top-to-bottom 順で plugin HWND の現在 z-order を
    /// snapshot し、切替後に bottom-to-top で再適用して元の前後関係を復元する。
    ///
    /// **Codex P3 対応**: `gui_topmost_desired` を更新することで、後から
    /// `show_slot_gui` で作る / 再表示する HWND にも自動的に同じ TOPMOST 状態が
    /// 適用される (= フルスクリーン中に VST ボタン 1 回目で plugin GUI を作る
    /// ケースでも見える状態になる)。
    pub fn set_all_guis_topmost(&self, topmost: bool) {
        // 希望状態を更新 (= 後続の show_slot_gui で参照される)
        self.gui_topmost_desired.store(topmost, Ordering::Release);

        // 対象 HWND を収集
        let target_hwnds: Vec<u64> = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .filter(|s| s.gui_hwnd != 0 && s.gui_visible)
                .map(|s| s.gui_hwnd)
                .collect()
        };
        if target_hwnds.is_empty() {
            return;
        }
        if topmost {
            self.sync_existing_gui_owner_to_current_viewport();
        }

        // 現在の z-order を top-to-bottom で snapshot (= EnumWindows で desktop の
        // 前面順を走査し、target_hwnds に該当するものだけ拾う)。
        let ordered_top_to_bottom = gui::snapshot_z_order(&target_hwnds);

        // TOPMOST 切替と z-order 復元は bridge 側に一括依頼する。Rust 側で
        // editor HWND を直接 ShowWindow/SetWindowPos すると、owner 変更 IPC と
        // 表示順序が前後して main viewport が持ち上がることがある。
        self.send_chain_z_order(&ordered_top_to_bottom, topmost);

        // editor の visible 状態は変わらないが念のため stale をクリーンアップ。
        self.refresh_editor_hwnds_snapshot();
        // VST z-order を動かしたあとは HUD overlay を最前面に上げ直す要求を出す
        // (= App が drain & coalesce で presenter thread に伝え、retry burst で raise)。
        self.fire_hud_raise_hook();
    }

    /// mIV が他アプリへ切り替わった時は plugin GUI を NOTOPMOST/非表示にし、
    /// フルスクリーンへ戻った時だけ動画の上へ復帰させる。
    fn set_all_guis_app_active(&self, active: bool) {
        let effective_topmost = active && self.gui_topmost_desired.load(Ordering::Acquire);
        let target_hwnds: Vec<u64> = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .filter(|s| s.gui_hwnd != 0 && s.gui_visible)
                .map(|s| s.gui_hwnd)
                .collect()
        };
        if !target_hwnds.is_empty() {
            let ordered_top_to_bottom = gui::snapshot_z_order(&target_hwnds);
            self.send_chain_z_order(&ordered_top_to_bottom, effective_topmost);
        }
        let n = {
            let inner = self.inner.lock().unwrap();
            inner.slots.len()
        };
        for idx in 0..n {
            self.send_slot_gui_app_active(idx, active);
        }

        // editor の visible 状態は変わらないが念のため stale をクリーンアップ。
        self.refresh_editor_hwnds_snapshot();
        // VST z-order が変わった可能性があるので HUD raise 要求を流す。
        self.fire_hud_raise_hook();
    }

    /// V キーハンドラ用: 「現在 1 個でも表示されているなら全て非表示」
    /// 「1 個も表示されていないなら全て表示」のトグル。
    /// 戻り値: 操作後の表示状態 (true = 全て表示)。
    pub fn toggle_all_guis(&self) -> bool {
        let any_visible = {
            let inner = self.inner.lock().unwrap();
            inner.slots.iter().any(|s| s.gui_visible)
        };
        let target = !any_visible;
        self.set_all_guis_visible(target);
        target
    }

    /// 毎 frame 呼ぶ: 全スロットの GUI close/resize シグナルを処理する。
    /// close 通知 (= ユーザーが × を押した) → そのスロットの GUI を **隠す** (= 永続 GuiHost
    /// 設計のため window/view は破棄しない)。
    /// resize 通知 → bridge に notify_host_resize を送る。
    ///
    /// 戻り値: settings 側に同期すべき GUI 操作結果。idx ではなく path を返すのは、
    /// bridge slots と `settings.vst3_plugins` で index がズレる (= ロード失敗で詰まる)
    /// ため (Codex P2 2026-05-01)。
    pub fn pump_gui_signals(&self) -> GuiSignalChanges {
        let mut visibility_changed = false;
        let mut warnings = Vec::new();
        let (bridge_user_hidden_slot_ids, bridge_bypass_toggle_slot_ids): (Vec<u64>, Vec<u64>) = {
            let bridges: Vec<Arc<Bridge>> = {
                let inner = self.inner.lock().unwrap();
                let mut bridges: Vec<Arc<Bridge>> = Vec::new();
                for slot in &inner.slots {
                    if !bridges
                        .iter()
                        .any(|bridge| Arc::ptr_eq(bridge, &slot.bridge))
                    {
                        bridges.push(slot.bridge.clone());
                    }
                }
                bridges
            };
            let mut user_hidden_slot_ids = Vec::new();
            let mut bypass_toggle_slot_ids = Vec::new();
            for bridge in bridges {
                for signal in bridge.drain_gui_visibility() {
                    use bridge::GuiVisibilitySignal;
                    if self.gui_owner_policy == GuiOwnerPolicy::Unowned {
                        if let GuiVisibilitySignal::Warning {
                            slot_id,
                            container_hwnd,
                            detail,
                        } = &signal
                        {
                            if self.inner.lock().unwrap().slots.iter().any(|slot| {
                                slot.slot_id == *slot_id
                                    && Arc::ptr_eq(&slot.bridge, &bridge)
                                    && slot.gui_hwnd != 0
                                    && slot.gui_hwnd == *container_hwnd
                            }) {
                                crate::logger::log(format!("[EffeTune GUI] {detail}"));
                                warnings.push(detail.clone());
                            }
                            continue;
                        }
                        let frame = match &signal {
                            GuiVisibilitySignal::Closed {
                                slot_id,
                                container_hwnd,
                                normal_rect,
                            } => Some((*slot_id, *container_hwnd, *normal_rect)),
                            GuiVisibilitySignal::NormalRect {
                                slot_id,
                                container_hwnd,
                                normal_rect,
                            } => Some((*slot_id, *container_hwnd, Some(*normal_rect))),
                            _ => None,
                        };
                        let mut inner = self.inner.lock().unwrap();
                        if let Some((slot_id, hwnd, rect)) = frame {
                            let Some(slot) = inner.slots.iter_mut().find(|slot| {
                                slot.slot_id == slot_id
                                    && Arc::ptr_eq(&slot.bridge, &bridge)
                                    && slot.gui_hwnd != 0
                                    && slot.gui_hwnd == hwnd
                            }) else {
                                continue;
                            };
                            if let Some(rect) = rect.filter(|rect| rect.valid()) {
                                slot.normal_screen_rect = Some(rect);
                            }
                        }
                        let Some((slot_id, visible, user_hidden)) = signal.projection() else {
                            continue;
                        };
                        let Some(slot) = inner.slots.iter_mut().find(|slot| {
                            slot.slot_id == slot_id && Arc::ptr_eq(&slot.bridge, &bridge)
                        }) else {
                            continue;
                        };
                        slot.gui_visible = visible;
                        slot.user_hidden = user_hidden;
                        visibility_changed = true;
                        if user_hidden {
                            user_hidden_slot_ids.push(slot_id);
                        } else {
                            user_hidden_slot_ids.retain(|id| *id != slot_id);
                        }
                    } else if let GuiVisibilitySignal::Closed { slot_id, .. } = signal {
                        user_hidden_slot_ids.push(slot_id);
                    }
                }
                bypass_toggle_slot_ids.extend(bridge.drain_gui_bypass_toggle_slots());
            }
            (user_hidden_slot_ids, bypass_toggle_slot_ids)
        };
        if visibility_changed {
            self.refresh_editor_hwnds_snapshot();
        }
        // close 通知の検出 (Mutex 内で全 slot を調べる)
        let mut close_targets: Vec<usize> = Vec::new();
        let mut resize_targets: Vec<(usize, u32, u32)> = Vec::new();
        let mut session_targets: Vec<(usize, bool)> = Vec::new();
        let mut bypass_toggle_targets: Vec<(usize, String, bool)> = Vec::new();
        let mut app_active_latest: Option<bool> = None;
        let now = Instant::now();
        let normal_resize_interval = Duration::from_millis(16);
        {
            let mut inner = self.inner.lock().unwrap();
            for (idx, slot) in inner.slots.iter_mut().enumerate() {
                if bridge_user_hidden_slot_ids.contains(&slot.slot_id) {
                    close_targets.push(idx);
                    continue;
                }
                // One UI frame naturally coalesces repeated native-titlebar clicks
                // for the same slot into a single toggle target.
                if bridge_bypass_toggle_slot_ids.contains(&slot.slot_id) {
                    bypass_toggle_targets.push((idx, slot.plugin_path.clone(), !slot.bypass));
                }
                if let Some(arc) = slot.gui_close_signal.as_ref() {
                    if let Ok(guard) = arc.lock() {
                        if let Some(rx) = guard.as_ref() {
                            if matches!(rx.try_recv(), Ok(())) {
                                close_targets.push(idx);
                                continue;
                            }
                        }
                    }
                }
                if let Some(arc) = slot.gui_resize_signal.as_ref() {
                    if let Ok(guard) = arc.lock() {
                        if let Some(rx) = guard.as_ref() {
                            // 最新のリサイズだけ採用 (= drain しながら最後だけ覚える)
                            let mut latest: Option<(u32, u32)> = None;
                            while let Ok(size) = rx.try_recv() {
                                latest = Some(size);
                            }
                            if let Some(size) = latest {
                                slot.pending_resize_notify = Some(size);
                            }
                        }
                    }
                }
                if let Some(arc) = slot.gui_resize_session_signal.as_ref() {
                    if let Ok(guard) = arc.lock() {
                        if let Some(rx) = guard.as_ref() {
                            let mut latest: Option<bool> = None;
                            while let Ok(active) = rx.try_recv() {
                                latest = Some(active);
                            }
                            if let Some(active) = latest {
                                slot.gui_resize_session_active = active;
                                session_targets.push((idx, active));
                            }
                        }
                    }
                }
                if let Some((w, h)) = slot.pending_resize_notify {
                    let resize_interval = if slot.gui_resize_session_active {
                        Duration::ZERO
                    } else {
                        normal_resize_interval
                    };
                    let ready = slot
                        .last_resize_notify
                        .map(|last| now.duration_since(last) >= resize_interval)
                        .unwrap_or(true);
                    if ready {
                        slot.pending_resize_notify = None;
                        slot.last_resize_notify = Some(now);
                        resize_targets.push((idx, w, h));
                    }
                }
                if let Some(arc) = slot.gui_resize_session_signal.as_ref() {
                    if let Ok(guard) = arc.lock() {
                        if let Some(rx) = guard.as_ref() {
                            // 直近の active 状態だけ採用 (= drain しながら最後だけ覚える)
                            let mut latest: Option<bool> = None;
                            while let Ok(active) = rx.try_recv() {
                                latest = Some(active);
                            }
                            if let Some(active) = latest {
                                session_targets.push((idx, active));
                            }
                        }
                    }
                }
                if let Some(arc) = slot.gui_app_active_signal.as_ref() {
                    if let Ok(guard) = arc.lock() {
                        if let Some(rx) = guard.as_ref() {
                            while let Ok(active) = rx.try_recv() {
                                app_active_latest = Some(active);
                            }
                        }
                    }
                }
            }
        }
        // close は Mutex 外で実施 (DspBridge::user_hide_slot_gui が再 lock するので)。
        // **user_hide_slot_gui を使う**: プラグインウィンドウの × ボタン押下は
        // ユーザーの明示的な意図 = `user_hidden=true` をセットして以降の VST 全表示
        // トグルでも復活しないようにする (= ユーザー報告 2026-04 「× で閉じた状態を
        // 記憶したい」)。
        // path は user_hide_slot_gui で slot を変更する **前** に snapshot で取得する
        // (= 設計上は user_hide_slot_gui で path は変わらないが、idx の有効性も含めて
        // ここで一気に取った方が安全)。
        let mut user_hidden_paths: Vec<String> = Vec::with_capacity(close_targets.len());
        {
            let inner = self.inner.lock().unwrap();
            for &idx in &close_targets {
                if let Some(slot) = inner.slots.get(idx) {
                    user_hidden_paths.push(slot.plugin_path.clone());
                }
            }
        }
        for &idx in &close_targets {
            if self.gui_failure_owned_by_controller() {
                // The dedicated host already hid the surface before sending
                // GuiUserHidden; no UI-thread pipe write is needed here.
                self.record_user_hidden_from_host(idx);
            } else {
                self.user_hide_slot_gui(idx);
            }
        }
        // session 切替は bridge に最初に伝える (= 後続の resize より先に状態確定)
        for (idx, active) in session_targets {
            let slot = {
                let inner = self.inner.lock().unwrap();
                inner.slots.get(idx).map(|s| (s.bridge.clone(), s.slot_id))
            };
            if let Some((b, slot_id)) = slot {
                self.dispatch_gui_value(
                    b,
                    serde_json::json!({
                        "cmd": "set_user_resizing",
                        "slot_id": slot_id,
                        "active": if active { 1 } else { 0 },
                    }),
                );
            }
        }
        // resize は bridge に send (Mutex 外で bridge clone してから)
        let foreground_active = self.foreground_belongs_to_miv_or_bridge();
        let active = if cfg!(windows) {
            if foreground_active {
                if let Ok(mut inactive_since) = self.gui_app_inactive_since.lock() {
                    *inactive_since = None;
                }
                true
            } else {
                let previous = self.gui_app_active_effective.load(Ordering::Acquire);
                let inactive_long_enough =
                    if let Ok(mut inactive_since) = self.gui_app_inactive_since.lock() {
                        let since = inactive_since.get_or_insert(now);
                        now.duration_since(*since) >= Duration::from_millis(160)
                    } else {
                        true
                    };
                if inactive_long_enough {
                    false
                } else {
                    previous
                }
            }
        } else {
            app_active_latest.unwrap_or(foreground_active)
        };
        if self.gui_owner_policy != GuiOwnerPolicy::Unowned
            && self.gui_app_active_effective.swap(active, Ordering::AcqRel) != active
        {
            self.set_all_guis_app_active(active);
        }
        for (idx, w, h) in resize_targets {
            let slot = {
                let inner = self.inner.lock().unwrap();
                inner.slots.get(idx).map(|s| (s.bridge.clone(), s.slot_id))
            };
            if let Some((b, slot_id)) = slot {
                self.dispatch_gui_value(
                    b,
                    serde_json::json!({
                        "cmd": "notify_host_resize",
                        "slot_id": slot_id,
                        "width": w,
                        "height": h,
                    }),
                );
            }
        }
        let mut bypass_updates = Vec::with_capacity(bypass_toggle_targets.len());
        for (idx, path, requested_bypass) in bypass_toggle_targets {
            if !self.gui_failure_owned_by_controller() {
                self.set_bypass(idx, requested_bypass);
            }
            let actual_bypass = {
                let inner = self.inner.lock().unwrap();
                inner
                    .slots
                    .get(idx)
                    .map(|slot| slot.bypass)
                    .unwrap_or(requested_bypass)
            };
            bypass_updates.push((path, actual_bypass));
        }
        GuiSignalChanges {
            warnings,
            user_hidden_paths,
            bypass_updates,
        }
    }

    /// 指定 idx のスロットを削除する。bridge 子プロセスは shutdown される。
    /// **永続 GuiHost 設計**: ウィンドウが残っている場合はここで完全破棄する
    /// (= bridge にデタッチ命令 → GuiHost drop でウィンドウ destroy + thread quit)。
    pub fn remove_plugin(&self, idx: usize) {
        let mut inner = self.inner.lock().unwrap();
        if idx >= inner.slots.len() {
            return;
        }
        let mut slot = inner.slots.remove(idx);
        let shared_count = inner
            .slots
            .iter()
            .filter(|s| Arc::ptr_eq(&s.bridge, &slot.bridge))
            .count()
            + 1;
        // GUI が作られていたら撤収
        if slot.gui_hwnd != 0 {
            // bridge にデタッチ命令 (= plugin view->removed())
            let _ = slot.bridge.send_value(&serde_json::json!({
                "cmd": "hide_gui",
                "slot_id": slot.slot_id,
            }));
            // GuiHost drop で Cmd::Quit が送られてスレッドが close_window 経由で
            // DestroyWindow → 自然 exit する (detach 方式)。
            if let Some(host) = slot.gui_host.take() {
                host.close();
            }
        }
        if shared_count <= 1 {
            let _ = slot.bridge.shutdown_async();
            if inner.slots.is_empty() {
                inner.next_slot_id = 0;
            }
        } else {
            let _ = slot.bridge.set_bypass_slot(slot.slot_id, true);
        }
        self.recalc_active_count(&inner);
        drop(inner);
        // slot 削除 = editor が消えた可能性。allowlist を更新 + HUD raise を再アサート。
        self.refresh_editor_hwnds_snapshot();
        self.fire_hud_raise_hook();
    }

    /// スロットを `from` 位置から `to` 位置に移動する。to >= len なら末尾。
    pub fn move_plugin(&self, from: usize, to: usize) {
        let mut inner = self.inner.lock().unwrap();
        if from >= inner.slots.len() || from == to {
            return;
        }
        let slot = inner.slots.remove(from);
        let to = to.min(inner.slots.len());
        let bridge = slot.bridge.clone();
        let slot_id = slot.slot_id;
        inner.slots.insert(to, slot);
        let before_slot_id = inner.slots.get(to + 1).map(|s| s.slot_id);
        drop(inner);
        let _ = bridge.move_plugin_slot(slot_id, before_slot_id);
    }

    /// 指定 idx の bypass フラグを設定する。
    pub fn set_bypass(&self, idx: usize, bypass: bool) {
        let sr = self.sample_rate.load(Ordering::Acquire);
        let max_samples: u32 = if sr > 0 {
            (MAX_PDC_LATENCY_SECS * sr as f64) as u32
        } else {
            (MAX_PDC_LATENCY_SECS * 48_000.0) as u32
        };

        let mut inner = self.inner.lock().unwrap();
        let mut bridge_update: Option<(Arc<Bridge>, u64, bool)> = None;
        if let Some(slot) = inner.slots.get_mut(idx) {
            // 手動 ON 時の事前チェック (= Codex P1-G、2026-05-01):
            // この slot を ON にして active total が MAX_PDC_LATENCY_SECS を
            // 超えるなら refuse (= bypass=true 維持) + auto_bypassed_for_latency=true。
            // ユーザーは UI 上で「ON にしようとしたが上限超過のため OFF のまま」と認識できる。
            if !bypass && slot.bypass {
                let this_latency = slot.latency_samples;
                let other_active_total: u32 = inner
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(i, s)| *i != idx && !s.bypass && matches!(s.state, SlotState::Loaded))
                    .map(|(_, s)| s.latency_samples)
                    .sum();
                let would_be_total = other_active_total.saturating_add(this_latency);
                if would_be_total > max_samples {
                    let plugin_name = inner
                        .slots
                        .get(idx)
                        .and_then(|s| s.plugin_name.clone())
                        .unwrap_or_else(|| "(?)".to_string());
                    let this_ms = this_latency as f64 / sr.max(1) as f64 * 1000.0;
                    let total_ms = would_be_total as f64 / sr.max(1) as f64 * 1000.0;
                    crate::logger::log(format!(
                        "[VST3 PDC] REFUSE manual ON: '{}' ({:.1}ms) would push total to {:.1}ms (cap {:.1}s). Reduce other plugin latencies or this plugin first.",
                        plugin_name, this_ms, total_ms, MAX_PDC_LATENCY_SECS,
                    ));
                    if let Some(s) = inner.slots.get_mut(idx) {
                        s.bypass = true; // refuse: 維持
                        s.host_bypass = true;
                        s.auto_bypassed_for_latency = true;
                        bridge_update = Some((s.bridge.clone(), s.slot_id, true));
                    }
                    self.recalc_active_count(&inner);
                    drop(inner);
                    if let Some((bridge, slot_id, bypass)) = bridge_update {
                        let _ = bridge.set_bypass_slot(slot_id, bypass);
                    }
                    return;
                }
            }
            // 通常経路: bypass を反映、ON に戻すなら auto-bypass フラグもクリア
            if let Some(s) = inner.slots.get_mut(idx) {
                s.bypass = bypass;
                s.host_bypass = bypass;
                if !bypass {
                    s.auto_bypassed_for_latency = false;
                }
                bridge_update = Some((s.bridge.clone(), s.slot_id, bypass));
            }
        }
        self.recalc_active_count(&inner);
        drop(inner);
        if let Some((bridge, slot_id, bypass)) = bridge_update {
            let _ = bridge.set_bypass_slot(slot_id, bypass);
        }
    }

    /// 指定 idx の GUI HWND を更新する (UI ホスト側がウィンドウ作成 / 破棄したときに呼ぶ)。
    pub fn set_gui_hwnd(&self, idx: usize, hwnd_u64: u64) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(slot) = inner.slots.get_mut(idx) {
            if slot.gui_hwnd != hwnd_u64 {
                slot.normal_screen_rect = None;
            }
            slot.gui_hwnd = hwnd_u64;
        }
        drop(inner);
        self.refresh_editor_hwnds_snapshot();
    }

    /// 指定 idx の bridge への参照を取得して fn を実行する。
    /// UI から GUI 関連コマンド (ShowGui/HideGui 等) を送るときに使う。
    /// `audio-pump` がロックを長時間握ることはないので blocking 待ちは ms オーダー。
    pub fn with_slot_bridge<F, R>(&self, idx: usize, f: F) -> Option<R>
    where
        F: FnOnce(&Bridge) -> R,
    {
        let inner = self.inner.lock().unwrap();
        inner.slots.get(idx).map(|s| f(&s.bridge))
    }

    /// 音声処理: chain bridge にスナップショット越しに 1 回だけ IPC を発行する。
    /// `dst.len() == src.len()` が前提。
    ///
    /// 設計メモ (chain bridge 移行後): 全ての PluginSlot は同じ bridge プロセスを
    /// 共有する Arc<Bridge> を保持している。bridge 内部の audio_loop が
    /// `input → loader[0] → loader[1] → ... → output` を in-place で処理するため、
    /// mIV 側は 1 回の `process_audio_blocking` 呼び出しで済む。複数の bridge を
    /// 跨ぐ ping-pong は per-plugin bridge 時代の遺物で、現状の chain bridge 構造
    /// では発生しない。
    pub fn process_block(&self, src: &[f32], dst: &mut [f32]) -> Result<(), String> {
        #[cfg(test)]
        if let Some(processor) = self.test_audio_processor.get() {
            return processor.process(src, dst);
        }
        debug_assert_eq!(src.len(), dst.len());

        // ── ホットパス: chain bridge を Mutex 短時間保持で取る ──
        // process_block は audio-pump からのみ呼ばれるが、UI からの add/remove と
        // 競合する可能性があるので Mutex で snapshot を取る (= IPC roundtrip 中は
        // ロック解放済み)。
        let bridge = {
            let inner = self.inner.lock().unwrap();
            inner
                .slots
                .iter()
                .find(|s| !s.bypass && matches!(s.state, SlotState::Loaded))
                .map(|s| s.bridge.clone())
        };

        let Some(bridge) = bridge else {
            // 全 slot が bypass か未ロード: パススルー
            dst.copy_from_slice(src);
            return Ok(());
        };

        bridge
            .process_audio_blocking(src, dst, 100)
            .map_err(|e| format!("process_audio: {e}"))
    }

    /// active_slot_count atomic を再計算 (= Loaded かつ bypass=false なものの個数)。
    /// `inner` の Mutex を呼び出し側で保持している前提。
    fn recalc_active_count(&self, inner: &DspBridgeInner) {
        let count = inner
            .slots
            .iter()
            .filter(|s| !s.bypass && matches!(s.state, SlotState::Loaded))
            .count();
        self.active_slot_count.store(count, Ordering::Release);
    }
}

fn editor_snapshot_publish_is_current(
    captured_revision: u64,
    current_revision: u64,
    captured: &[(u64, u32)],
    current: &[(u64, u32)],
) -> bool {
    captured_revision == current_revision && captured == current
}

#[cfg(test)]
#[test]
fn stale_editor_refresh_cannot_overwrite_newer_identity_snapshot() {
    let old = [(0x301, 42)];
    let replaced = [(0x301, 43)];
    assert!(!editor_snapshot_publish_is_current(1, 2, &old, &old));
    assert!(!editor_snapshot_publish_is_current(2, 2, &old, &replaced));
    assert!(editor_snapshot_publish_is_current(
        2, 2, &replaced, &replaced
    ));
}

impl Drop for DspBridge {
    fn drop(&mut self) {
        self.disable();
    }
}

/// HUD overlay HWND を最前面に上げ直して良いかを判定する `pub(crate)` ヘルパー。
///
/// 既存の `foreground_belongs_to_miv_or_bridge` (PID ベース) とは **別物**。
/// `set_all_guis_app_active` などが PID ベース判定を「bridge が foreground」という
/// 別の意味で使っているので、HUD raise 用にセマンティクスを変えず別系統にする
/// (Codex 7/8 回目 P1 #1 反映)。
///
/// 判定:
/// 1. foreground が mIV の既知 HWND (presenter / HUD / main) のいずれか → 許可。
///    **mIV PID 一致の任意 HWND は許可しない** (Codex 10 回目 P1 #1: 設定ダイアログ等
///    の mIV モーダルが foreground のとき HUD raise しないため)。
/// 2. foreground HWND 自身 or `GA_ROOT` が `editor_hwnds` に含まれる → editor。
///    `IsWindow` / `IsWindowVisible` で stale 排除 (Codex 6 回目 P1 #1)。
///    **`GA_ROOTOWNER` は使わない** (editor を owner にする popup を誤許可しないため)。
/// 3. editor が foreground でも、editor が popup/menu を出していたら skip (P1 #2)。
///    `GetLastActivePopup(editor)` は editor の最後の popup chain を返す:
///       - popup なし → editor 自身を返す
///       - 右クリックメニューや plugin 独自 popup → 別 HWND を返す**ことがある** (best-effort)
///    返り値が editor 以外 (= popup 検出できた) かつ allowlist 外なら skip。
///    すべての plugin が last-active-popup を正しく返すとは限らないので、検証で
///    取りこぼしが出たら `EnumWindows` ベースの fallback を追加する。
///
/// presenter thread から呼ぶ場合、引数 `editor_hwnds` は `RwLock<HashSet<u64>>` から
/// **clone した HashSet を渡す** こと (read lock を持ったまま Windows API を呼ばないため、
/// Codex 10 回目 P2 #4)。
#[cfg(windows)]
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct HudRaiseForegroundDecision {
    pub(crate) allowed: bool,
    pub(crate) foreground_hwnd: u64,
    pub(crate) classification: &'static str,
}

#[cfg(windows)]
pub(crate) fn hud_raise_foreground_decision(
    presenter_hwnd: u64,
    hud_hwnd: u64,
    main_hwnd: u64,
    editor_hwnds: &std::collections::HashSet<u64>,
) -> HudRaiseForegroundDecision {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetForegroundWindow, GetLastActivePopup, GetWindowThreadProcessId,
        IsWindow, IsWindowVisible,
    };

    unsafe {
        let foreground = GetForegroundWindow();
        let decision = |allowed, classification| HudRaiseForegroundDecision {
            allowed,
            foreground_hwnd: foreground.0 as usize as u64,
            classification,
        };
        if foreground.0.is_null() {
            return decision(false, "none");
        }
        let raw = foreground.0 as u64;

        // 1. mIV の既知 HWND だけ許可 (= presenter / HUD / main)。
        if raw == presenter_hwnd || raw == hud_hwnd || raw == main_hwnd {
            return decision(true, "known_miv_window");
        }
        let mut pid = 0_u32;
        let _ = GetWindowThreadProcessId(foreground, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            // mIV process 内の別 HWND (= 設定ダイアログ等) → skip。
            return decision(false, "other_miv_window");
        }

        // 2. editor allowlist 判定 (foreground 自身 + GA_ROOT、GA_ROOTOWNER は使わない)。
        let root = GetAncestor(foreground, GA_ROOT);
        let candidates: [HWND; 2] = [foreground, root];
        let mut editor_matched = false;
        for &c in &candidates {
            if c.0.is_null() {
                continue;
            }
            let c_raw = c.0 as u64;
            if !editor_hwnds.contains(&c_raw) {
                continue;
            }
            if !IsWindow(Some(c)).as_bool() {
                continue;
            }
            if !IsWindowVisible(c).as_bool() {
                continue;
            }
            editor_matched = true;
            break;
        }
        if !editor_matched {
            return decision(false, "external_unregistered");
        }

        // 3. editor が foreground でも、editor が popup を出していたら skip。
        for editor_raw in editor_hwnds.iter() {
            let editor = HWND(*editor_raw as *mut _);
            if !IsWindow(Some(editor)).as_bool() {
                continue;
            }
            let popup = GetLastActivePopup(editor);
            if popup.0.is_null() || popup.0 == editor.0 {
                continue;
            }
            let popup_raw = popup.0 as u64;
            if !editor_hwnds.contains(&popup_raw) && IsWindowVisible(popup).as_bool() {
                return decision(false, "editor_popup");
            }
        }

        decision(true, "registered_editor")
    }
}
