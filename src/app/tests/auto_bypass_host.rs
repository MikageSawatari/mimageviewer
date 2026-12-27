//! §1.1316: exercise the existing frame entry and synchronous fake-host command boundary.
use super::*;
use crate::video::dsp::DspBridge;
use crate::video::dsp::bridge::Bridge;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

// At the bridge's default 48 kHz the two-second limit is 96,000 samples.
const OVER: u32 = 100_000;
const SMALL: u32 = 24_000;

fn install_pair(app: &mut App) -> (Arc<Bridge>, mpsc::Receiver<Value>) {
    let (host, commands, _events) = Bridge::fake_host_for_test();
    app.dsp_bridge = DspBridge::new();
    app.settings.vst3_plugins.clear();
    for slot_id in 0..2 {
        let path = format!("auto-bypass-host-{slot_id}.vst3");
        app.dsp_bridge
            .install_fake_host_slot_for_test(Arc::clone(&host), slot_id, path.clone());
        app.settings
            .vst3_plugins
            .push(crate::settings::Vst3PluginEntry {
                path,
                bypass: false,
                ..Default::default()
            });
    }
    app.dsp_bridge.mark_enabled_without_bridge_for_test();
    host.set_cached_latency_for_test(0, OVER);
    host.set_cached_latency_for_test(1, SMALL);
    (host, commands)
}

fn bypass_commands(commands: &mpsc::Receiver<Value>) -> Vec<Value> {
    // set_bypass is synchronous: inspect all commands immediately after the frame.
    commands
        .try_iter()
        .filter(|command| command["cmd"] == "set_bypass")
        .collect()
}

fn bypass(slot_id: u64, enabled: bool) -> Value {
    json!({"cmd": "set_bypass", "slot_id": slot_id, "bypass": if enabled { 1 } else { 0 }})
}

fn assert_auto_off(app: &App, index: usize) {
    let slot = app.dsp_bridge.slot(index).unwrap();
    assert!(slot.bypass);
    assert!(slot.auto_bypassed_for_latency);
    assert!(!app.dsp_bridge.slot(1 - index).unwrap().bypass);
    assert_eq!(app.dsp_bridge.active_slot_count(), 1);
}

#[test]
fn auto_bypass_host_only_affected_slot_receives_once() {
    let mut app = setup_app_for_test();
    let (_host, commands) = install_pair(&mut app);
    assert_eq!(app.dsp_bridge.total_latency_samples(), SMALL);
    assert_auto_off(&app, 0);
    app.poll_effetune(&egui::Context::default());
    assert_eq!(bypass_commands(&commands), vec![bypass(0, true)]);
}

#[test]
fn auto_bypass_host_refused_manual_on_is_not_resent_by_frame() {
    let mut app = setup_app_for_test();
    let (_host, commands) = install_pair(&mut app);
    assert_eq!(app.dsp_bridge.total_latency_samples(), SMALL);
    assert_auto_off(&app, 0);
    assert!(bypass_commands(&commands).is_empty());
    // The latency still exceeds the limit, so manual ON is refused and sends OFF.
    app.dsp_bridge.set_bypass(0, false);
    assert_eq!(bypass_commands(&commands), vec![bypass(0, true)]);
    assert_auto_off(&app, 0);
    let ctx = egui::Context::default();
    app.poll_effetune(&ctx);
    assert!(bypass_commands(&commands).is_empty());
    app.poll_effetune(&ctx);
    assert!(bypass_commands(&commands).is_empty());
}

#[test]
fn auto_bypass_host_combined_limit_sends_largest_slot_bypass() {
    let mut app = setup_app_for_test();
    let (host, commands) = install_pair(&mut app);
    host.set_cached_latency_for_test(0, 48_000);
    host.set_cached_latency_for_test(1, 60_000);
    assert_eq!(app.dsp_bridge.total_latency_samples(), 48_000);
    assert_auto_off(&app, 1);
    app.poll_effetune(&egui::Context::default());
    assert_eq!(bypass_commands(&commands), vec![bypass(1, true)]);
}

#[test]
fn auto_bypass_host_next_frame_does_not_resend() {
    let mut app = setup_app_for_test();
    let (_host, commands) = install_pair(&mut app);
    app.dsp_bridge.total_latency_samples();
    let ctx = egui::Context::default();
    app.poll_effetune(&ctx);
    // The old code must fail here, rather than pass on an always-empty channel.
    assert_eq!(bypass_commands(&commands), vec![bypass(0, true)]);
    app.poll_effetune(&ctx);
    assert!(bypass_commands(&commands).is_empty());
}

#[test]
fn auto_bypass_host_stopped_over_limit_is_not_decided_by_frame() {
    let mut app = setup_app_for_test();
    let (host, commands) = install_pair(&mut app);
    assert_eq!(app.dsp_bridge.slot(0).unwrap().latency_samples, 0);
    // Only the cached notification exists; no total_latency_samples call yet.
    let ctx = egui::Context::default();
    app.poll_effetune(&ctx);
    app.poll_effetune(&ctx);
    for slot in app.dsp_bridge.slots() {
        assert!(!slot.bypass);
        assert!(!slot.auto_bypassed_for_latency);
    }
    assert_eq!(app.dsp_bridge.active_slot_count(), 2);
    assert!(commands.try_iter().collect::<Vec<_>>().is_empty());

    host.set_cached_latency_for_test(0, 12_000);
    app.poll_effetune(&ctx);
    // Playback starts after the transient latency spike has already passed.
    assert_eq!(app.dsp_bridge.total_latency_samples(), 12_000 + SMALL);
    for slot in app.dsp_bridge.slots() {
        assert!(!slot.bypass);
        assert!(!slot.auto_bypassed_for_latency);
    }
    assert_eq!(app.dsp_bridge.active_slot_count(), 2);
    assert!(commands.try_iter().collect::<Vec<_>>().is_empty());
}

#[test]
fn auto_bypass_host_audio_latency_poll_does_not_send() {
    let mut app = setup_app_for_test();
    let (_host, commands) = install_pair(&mut app);
    assert_eq!(app.dsp_bridge.total_latency_samples(), SMALL);
    assert_auto_off(&app, 0);
    assert!(bypass_commands(&commands).is_empty());
}

#[test]
fn auto_bypass_host_audio_decision_wakes_frame_once_after_unlock() {
    let mut app = setup_app_for_test();
    let (host, commands) = install_pair(&mut app);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wake_count = Arc::clone(&wakes);
    let weak = Arc::downgrade(&app.dsp_bridge);
    app.dsp_bridge.set_gui_result_wake(Arc::new(move || {
        let bridge = weak.upgrade().unwrap();
        // Never use a blocking reader here: an incorrect wake under the inner
        // lock must fail this assertion immediately instead of hanging the test.
        assert_eq!(bridge.try_slot_bypass_for_test(0), Some((true, true)));
        assert_eq!(bridge.active_slot_count(), 1);
        wake_count.fetch_add(1, Ordering::SeqCst);
    }));

    host.set_cached_latency_for_test(0, 12_000);
    assert_eq!(app.dsp_bridge.projected_latency_samples(), 12_000 + SMALL);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    assert_eq!(app.dsp_bridge.total_latency_samples(), 12_000 + SMALL);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);

    host.set_cached_latency_for_test(0, OVER);
    assert_eq!(app.dsp_bridge.projected_latency_samples(), SMALL);
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    assert!(!app.dsp_bridge.slot(0).unwrap().bypass);
    assert_eq!(app.dsp_bridge.total_latency_samples(), SMALL);
    assert_auto_off(&app, 0);
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    assert!(commands.try_iter().collect::<Vec<_>>().is_empty());

    for _ in 0..2 {
        assert_eq!(app.dsp_bridge.total_latency_samples(), SMALL);
        assert_eq!(app.dsp_bridge.projected_latency_samples(), SMALL);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }
    assert!(commands.try_iter().collect::<Vec<_>>().is_empty());
}

#[test]
fn auto_bypass_host_manual_on_then_exceeded_sends_again() {
    let mut app = setup_app_for_test();
    let (host, commands) = install_pair(&mut app);
    let ctx = egui::Context::default();
    app.dsp_bridge.total_latency_samples();
    app.poll_effetune(&ctx);
    let first_off = bypass_commands(&commands);

    host.set_cached_latency_for_test(0, 12_000);
    app.dsp_bridge.total_latency_samples(); // Refresh even the bypassed slot's latency.
    app.dsp_bridge.set_bypass(0, false);
    assert_eq!(bypass_commands(&commands), vec![bypass(0, false)]);
    assert!(!app.dsp_bridge.slot(0).unwrap().bypass);
    assert!(!app.dsp_bridge.slot(0).unwrap().auto_bypassed_for_latency);
    app.poll_effetune(&ctx);
    assert!(bypass_commands(&commands).is_empty());

    host.set_cached_latency_for_test(0, OVER);
    app.dsp_bridge.total_latency_samples();
    app.poll_effetune(&ctx);
    let second_off = bypass_commands(&commands);
    assert_auto_off(&app, 0);
    assert_eq!(first_off, vec![bypass(0, true)]);
    assert_eq!(second_off, vec![bypass(0, true)]);
}

#[test]
fn auto_bypass_host_report_only_sound_bridge_does_not_send() {
    let mut app = setup_app_for_test();
    let (user_host, user_commands) = install_pair(&mut app);
    // Keep the user chain below its own limit to isolate ReportOnly behavior.
    user_host.set_cached_latency_for_test(0, 0);
    user_host.set_cached_latency_for_test(1, 0);
    let sound = DspBridge::new_for_miv_sound(app.tmp.path().join("sound"));
    let (host, commands, _events) = Bridge::fake_host_for_test();
    sound.install_fake_host_for_test(Arc::clone(&host));
    sound.mark_enabled_without_bridge_for_test();
    host.set_cached_latency_for_test(0, OVER);
    assert_eq!(sound.total_latency_samples(), OVER);
    app.effetune
        .set_test_load_bridge_completion(Arc::clone(&sound));
    app.poll_effetune(&egui::Context::default());
    assert!(matches!(
        app.effetune.runtime,
        crate::effetune::EffetuneRuntime::Running { .. }
    ));
    assert!(!sound.slot(0).unwrap().bypass);
    assert!(!sound.slot(0).unwrap().auto_bypassed_for_latency);
    assert!(bypass_commands(&commands).is_empty());
    assert!(bypass_commands(&user_commands).is_empty());
}

#[test]
fn auto_bypass_host_preserves_saved_entries_without_saving() {
    let mut app = setup_app_for_test();
    let (_host, _commands) = install_pair(&mut app);
    let slots = app.dsp_bridge.slots();
    let before: Vec<_> = slots
        .iter()
        .map(|slot| {
            let entry = app
                .settings
                .vst3_plugins
                .iter()
                .find(|entry| entry.path == slot.plugin_path)
                .expect("saved entry must match the runtime slot's path");
            assert!(!entry.bypass);
            (entry.path.clone(), serde_json::to_value(entry).unwrap())
        })
        .collect();
    let saves = crate::settings::save_attempts_for_test();
    let generation = crate::settings::save_generation();
    app.dsp_bridge.total_latency_samples();
    assert_auto_off(&app, 0);
    let ctx = egui::Context::default();
    app.poll_effetune(&ctx);
    app.poll_effetune(&ctx);
    for (path, expected) in before {
        let entry = app
            .settings
            .vst3_plugins
            .iter()
            .find(|entry| entry.path == path)
            .expect("auto bypass must retain the same saved path");
        assert_eq!(serde_json::to_value(entry).unwrap(), expected);
    }
    assert_eq!(crate::settings::save_attempts_for_test(), saves);
    assert_eq!(crate::settings::save_generation(), generation);
}
