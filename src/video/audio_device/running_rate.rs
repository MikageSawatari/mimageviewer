//! The process rate is resolved before stream and plugin work enters the FIFO.
use super::*;
use crate::settings::AudioOutputMode;
#[cfg(test)]
thread_local! {
    static TEST_RATE: std::cell::RefCell<Option<Box<dyn Fn() -> u32>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
pub(crate) fn with_running_rate_for_test<T>(
    rate: impl Fn() -> u32 + 'static,
    body: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Box<dyn Fn() -> u32>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_RATE.with(|r| *r.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(TEST_RATE.with(|r| r.borrow_mut().replace(Box::new(rate))));
    body()
}
thread_local! {
    static DEVICE_RATE: std::cell::RefCell<Option<Arc<RatePublication>>> = const { std::cell::RefCell::new(None) };
}
pub(super) fn enter_device_thread(rate: Arc<RatePublication>) {
    DEVICE_RATE.with(|slot| *slot.borrow_mut() = Some(rate));
}
pub(super) fn on_device_thread() -> bool {
    DEVICE_RATE.with(|slot| slot.borrow().is_some())
}

#[derive(Clone, Debug, Default)]
pub struct RunningRateSettings {
    pub mode: AudioOutputMode,
    pub endpoint: Option<String>,
    pub sample_rate: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct RunningOutput {
    pub sample_rate: u32,
    pub endpoint: Option<String>,
}

impl Default for RunningOutput {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            endpoint: None,
        }
    }
}

#[derive(Default)]
pub(super) struct RatePublication {
    pub(super) value: OnceLock<RunningOutput>,
    lock: Mutex<()>,
    changed: Condvar,
}
impl RatePublication {
    pub(super) fn publish(&self, output: RunningOutput) {
        let _guard = self.lock.lock().unwrap();
        let _ = self.value.set(output);
        self.changed.notify_all();
    }
    pub(super) fn wait(&self) -> RunningOutput {
        if let Some(output) = self.value.get() {
            return output.clone();
        }
        assert!(
            !on_device_thread(),
            "audio-device must not wait for its own rate publication"
        );
        let mut guard = self.lock.lock().unwrap();
        loop {
            if let Some(output) = self.value.get() {
                return output.clone();
            }
            guard = self.changed.wait(guard).unwrap();
        }
    }
}

/// Keep only a positive saved rate offered by the selected exclusive device.
/// An empty list means capabilities are unknown, so preserve the saved rate.
pub(crate) fn offered_exclusive_rate(stored: Option<u32>, rates: &[u32]) -> Option<u32> {
    stored.filter(|rate| *rate > 0 && (rates.is_empty() || rates.contains(rate)))
}

pub(crate) fn resolve_with(
    settings: &RunningRateSettings,
    probe: impl FnOnce(Option<&str>) -> Option<(String, Option<u32>, Vec<u32>)>,
) -> RunningOutput {
    resolve_details_with(settings, probe).0
}

fn resolve_details_with(
    settings: &RunningRateSettings,
    probe: impl FnOnce(Option<&str>) -> Option<(String, Option<u32>, Vec<u32>)>,
) -> (RunningOutput, Option<mimageviewer_safe_log::SafeText>) {
    // ASIO must never load a driver here.
    if settings.mode == AudioOutputMode::Asio {
        return (
            RunningOutput {
                sample_rate: settings.sample_rate.filter(|r| *r > 0).unwrap_or(48_000),
                endpoint: None,
            },
            None,
        );
    }
    let found = probe(settings.endpoint.as_deref());
    let default_rate = found
        .as_ref()
        .and_then(|(_, rate, _)| *rate)
        .filter(|r| *r > 0);
    let exclusive_rate = if settings.mode == AudioOutputMode::WasapiExclusive {
        let rates = found
            .as_ref()
            .map_or(&[][..], |(_, _, rates)| rates.as_slice());
        offered_exclusive_rate(settings.sample_rate, rates)
    } else {
        None
    };
    let sample_rate = exclusive_rate
        .or(default_rate)
        .filter(|r| *r > 0)
        .unwrap_or(48_000);
    let notice = if settings.mode == AudioOutputMode::WasapiExclusive
        && let Some(stored) = settings.sample_rate.filter(|r| *r > 0)
        && exclusive_rate.is_none()
    {
        Some(if let Some(rate) = default_rate {
            crate::safe_format!(
                "exclusive rate {stored} Hz is not offered by the device; using the device default {rate} Hz"
            )
        } else {
            crate::safe_format!(
                "exclusive rate {stored} Hz is not offered by the device and its default rate is unknown; using 48000 Hz"
            )
        })
    } else if exclusive_rate.is_none() && default_rate.is_none() {
        Some(crate::safe_format!(
            "audio endpoint rate query failed; using {sample_rate} Hz"
        ))
    } else {
        None
    };
    (
        RunningOutput {
            sample_rate,
            endpoint: found.map(|(id, _, _)| id),
        },
        notice,
    )
}

pub(super) fn resolve(settings: &RunningRateSettings) -> RunningOutput {
    let (output, notice) = resolve_details_with(settings, |endpoint| {
        #[cfg(all(windows, not(test)))]
        if settings.mode == AudioOutputMode::WasapiExclusive {
            use cpal::traits::{DeviceTrait, HostTrait};
            let host = cpal::default_host();
            let id = match endpoint {
                Some(id) => id.to_owned(),
                None => host.default_output_device()?.id().ok()?.to_string(),
            };
            return super::exclusive::device_info(&id)
                .ok()
                .map(|(rate, rates)| (id, rate, rates));
        }
        probe_endpoint(endpoint).map(|(id, rate)| (id, Some(rate), Vec::new()))
    });
    if let Some(notice) = notice {
        crate::log!("{}", notice);
    }
    output
}

#[cfg(not(test))]
fn probe_endpoint(endpoint: Option<&str>) -> Option<(String, u32)> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let id = match endpoint {
        Some(id) => id.parse::<cpal::DeviceId>().ok()?,
        None => host.default_output_device()?.id().ok()?,
    };
    let device = host.device_by_id(&id)?;
    Some((
        id.to_string(),
        device.default_output_config().ok()?.sample_rate(),
    ))
}

// Library tests use fake rates and backends, including indirect player setup.
#[cfg(test)]
fn probe_endpoint(_endpoint: Option<&str>) -> Option<(String, u32)> {
    None
}

/// Enqueue once, without waiting on the UI. Startup calls this after overrides.
pub fn initialize_running_rate(settings: RunningRateSettings) {
    service().resolve_rate(Box::new(move || resolve(&settings)));
}

/// Worker-only: no device I/O runs on the reader's thread.
pub fn running_output() -> RunningOutput {
    #[cfg(test)]
    if let Some(sample_rate) = TEST_RATE.with(|r| r.borrow().as_ref().map(|get| get())) {
        return RunningOutput {
            sample_rate,
            endpoint: None,
        };
    }
    if let Some(output) = DEVICE_RATE.with(|slot| {
        slot.borrow().as_ref().map(|rate| {
            if rate.value.get().is_none() {
                let started = Instant::now();
                rate.publish(resolve(&RunningRateSettings::default()));
                event(
                    "resolve_running_rate",
                    0,
                    &[
                        ("inline", crate::perf_value!(true)),
                        (
                            "ms",
                            crate::perf_value!((started.elapsed().as_millis() as u64)),
                        ),
                    ],
                );
            }
            rate.value.get().unwrap().clone()
        })
    }) {
        return output;
    }
    initialize_running_rate(RunningRateSettings::default());
    let started = Instant::now();
    let output = service().rate.wait();
    event(
        "running_rate_wait",
        0,
        &[(
            "ms",
            crate::perf_value!((started.elapsed().as_millis() as u64)),
        )],
    );
    output
}
pub fn published_output() -> Option<RunningOutput> {
    service().rate.value.get().cloned()
}
impl From<&crate::settings::Settings> for RunningRateSettings {
    fn from(settings: &crate::settings::Settings) -> Self {
        Self {
            mode: settings.audio_output_mode,
            endpoint: settings.audio_output_device_id.clone(),
            sample_rate: settings.audio_output_sample_rate,
        }
    }
}
pub fn running_sample_rate() -> u32 {
    running_output().sample_rate
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rate_resolution_reports_default_or_internal_fallback_without_logging() {
        for (stored, default, expected, message) in [
            (
                Some(96_000),
                Some(44_100),
                44_100,
                "exclusive rate 96000 Hz is not offered by the device; using the device default 44100 Hz",
            ),
            (
                Some(96_000),
                None,
                48_000,
                "exclusive rate 96000 Hz is not offered by the device and its default rate is unknown; using 48000 Hz",
            ),
            (
                None,
                None,
                48_000,
                "audio endpoint rate query failed; using 48000 Hz",
            ),
        ] {
            let settings = RunningRateSettings {
                mode: AudioOutputMode::WasapiExclusive,
                sample_rate: stored,
                ..Default::default()
            };
            let probe = |_: Option<&str>| Some(("found".into(), default, vec![44_100]));
            let (output, notice) = resolve_details_with(&settings, probe);
            assert_eq!(output.sample_rate, expected);
            assert_eq!(output.endpoint.as_deref(), Some("found"));
            assert_eq!(
                notice.as_ref().map(mimageviewer_safe_log::SafeText::as_str),
                Some(message)
            );
            #[cfg(windows)]
            {
                let (output, logs) =
                    crate::logger::capture_for_test(|| resolve_with(&settings, probe));
                assert_eq!(output.sample_rate, expected);
                assert!(logs.is_empty());
            }
        }
    }
    #[test]
    fn offered_exclusive_rate_keeps_only_positive_offered_or_unknown_rates() {
        for (stored, rates, expected) in [
            (Some(48_000), &[44_100, 48_000][..], Some(48_000)),
            (Some(48_000), &[44_100][..], None),
            (Some(48_000), &[][..], Some(48_000)),
            (None, &[44_100][..], None),
            (Some(0), &[44_100][..], None),
            (Some(0), &[][..], None),
        ] {
            assert_eq!(offered_exclusive_rate(stored, rates), expected);
        }
    }

    #[test]
    fn exclusive_running_rate_checks_selected_and_default_endpoint_capabilities() {
        for endpoint in [Some("selected"), None] {
            for (stored, found, default, rates, expected) in [
                (
                    Some(48_000),
                    true,
                    Some(44_100),
                    &[44_100, 48_000][..],
                    48_000,
                ),
                (Some(48_000), true, Some(44_100), &[44_100][..], 44_100),
                (Some(48_000), false, None, &[][..], 48_000),
                (Some(96_000), false, None, &[][..], 96_000),
                (Some(48_000), true, Some(44_100), &[][..], 48_000),
                (None, true, Some(44_100), &[][..], 44_100),
                (None, true, Some(44_100), &[44_100][..], 44_100),
                (Some(0), true, Some(44_100), &[44_100][..], 44_100),
                (None, false, None, &[][..], 48_000),
                // Capabilities may be available even if the default format query failed.
                (Some(96_000), true, None, &[44_100, 96_000][..], 96_000),
                (Some(96_000), true, None, &[44_100][..], 48_000),
            ] {
                let settings = RunningRateSettings {
                    mode: AudioOutputMode::WasapiExclusive,
                    endpoint: endpoint.map(str::to_owned),
                    sample_rate: stored,
                };
                let output = resolve_with(&settings, |id| {
                    assert_eq!(id, endpoint);
                    found.then(|| ("resolved".into(), default, rates.to_vec()))
                });
                assert_eq!(output.sample_rate, expected);
                assert_eq!(output.endpoint.as_deref(), found.then_some("resolved"));
            }
        }
    }

    struct Stream;
    impl PhysicalOutput for Stream {}
    #[test]
    fn device_thread_running_output_before_resolution_never_waits_on_fifo() {
        let service = AudioDeviceService::spawn();
        let (tx, rx) = crossbeam_channel::bounded(1);
        service
            .tx
            .send(Command::WarmUp(
                Box::new(move |_| {
                    let output = running_output();
                    tx.send(output.sample_rate).unwrap();
                    Ok((
                        Box::new(Stream) as PhysicalStream,
                        OpenedFormat::shared(output.sample_rate, "fake".into(), "fake".into()),
                    ))
                }),
                Duration::ZERO,
            ))
            .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), 48_000);
        service.resolve_rate(Box::new(|| panic!("inline resolution must remain final")));
        let finished = service.enumerate(Box::new(|| Ok(Vec::new())));
        assert!(
            finished
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .is_ok()
        );
        assert_eq!(service.rate.wait().sample_rate, 48_000);
    }
    #[test]
    fn running_rate_resolves_all_modes_and_query_failure() {
        for (mode, requested, mix, expected) in [
            (AudioOutputMode::Shared, Some(96_000), Some(44_100), 44_100),
            (AudioOutputMode::Shared, None, None, 48_000),
            (AudioOutputMode::WasapiExclusive, None, Some(44_100), 44_100),
            (
                AudioOutputMode::WasapiExclusive,
                Some(96_000),
                Some(44_100),
                96_000,
            ),
            (AudioOutputMode::WasapiExclusive, None, None, 48_000),
            (AudioOutputMode::Asio, Some(96_000), None, 96_000),
            (AudioOutputMode::Asio, None, None, 48_000),
            (AudioOutputMode::Asio, Some(0), None, 48_000),
        ] {
            let settings = RunningRateSettings {
                mode,
                endpoint: Some("selected".into()),
                sample_rate: requested,
            };
            let output = resolve_with(&settings, |id| {
                assert_ne!(mode, AudioOutputMode::Asio);
                assert_eq!(id, Some("selected"));
                mix.map(|rate| ("resolved".into(), Some(rate), vec![44_100, 96_000]))
            });
            assert_eq!(output.sample_rate, expected);
        }
        let output = resolve_with(&RunningRateSettings::default(), |id| {
            assert_eq!(id, None);
            Some(("startup-default".into(), Some(44_100), Vec::new()))
        });
        assert_eq!(output.endpoint.as_deref(), Some("startup-default"));
    }

    #[test]
    fn rate_resolution_is_fifo_once_and_publication_is_immutable() {
        let service = AudioDeviceService::spawn();
        let (entered, started) = crossbeam_channel::bounded(1);
        let (release, blocked) = crossbeam_channel::bounded(1);
        service.resolve_rate(Box::new(move || {
            entered.send(()).unwrap();
            blocked.recv().unwrap();
            RunningOutput {
                sample_rate: 44_100,
                endpoint: Some("startup".into()),
            }
        }));
        started.recv_timeout(Duration::from_secs(3)).unwrap();
        // Reconfiguration is ignored even while the first resolution is blocked.
        service.resolve_rate(Box::new(|| panic!("rate must resolve only once")));
        assert!(service.rate.value.get().is_none());
        let (warmed, warmup) = crossbeam_channel::bounded(1);
        let rate = Arc::clone(&service.rate);
        service
            .tx
            .send(Command::WarmUp(
                Box::new(move |_| {
                    let output = rate.wait();
                    warmed.send((output.sample_rate, output.endpoint)).unwrap();
                    Ok((
                        Box::new(Stream) as PhysicalStream,
                        OpenedFormat::shared(
                            output.sample_rate,
                            "startup".into(),
                            "startup".into(),
                        ),
                    ))
                }),
                Duration::ZERO,
            ))
            .unwrap();
        assert!(warmup.try_recv().is_err());
        release.send(()).unwrap();
        assert_eq!(
            warmup.recv_timeout(Duration::from_secs(3)).unwrap(),
            (44_100, Some("startup".into()))
        );
        assert_eq!(service.rate.wait().sample_rate, 44_100);
        service.rate.publish(RunningOutput::default());
        assert_eq!(service.rate.wait().sample_rate, 44_100);
    }

    #[test]
    fn bridge_loading_entries_read_running_rate_without_device_queries() {
        for (source, entry) in [
            (include_str!("../../app.rs"), "PluginLoadEntry::Startup"),
            (
                include_str!("../../ui_dialogs/vst3_actions.rs"),
                "PluginLoadEntry::Rebuild",
            ),
            (
                include_str!("../../effetune/mod.rs"),
                "PluginLoadEntry::Effetune",
            ),
        ] {
            assert!(source.contains("audio_device::load_running_plugin"));
            assert!(source.contains(entry));
            assert!(!source.contains("default_output_sample_rate()"));
        }
    }

    #[test]
    fn later_open_uses_process_rate_after_endpoint_and_setting_changes() {
        let service = AudioDeviceService::spawn();
        service.resolve_rate(Box::new(|| RunningOutput {
            sample_rate: 44_100,
            endpoint: Some("old".into()),
        }));
        for endpoint in ["old", "new"] {
            let (events, _) = unbounded();
            let request = AudioOutputRequest::with_service(
                crate::video::EngineEventSender::new(
                    events,
                    Arc::new(crate::video::VideoUiWake::default()),
                ),
                false,
                Arc::clone(&service),
            );
            let rate = Arc::clone(&service.rate);
            request.arm(
                Box::new(SharedCpal(move || {
                    let rate = rate.wait().sample_rate;
                    Ok((
                        Box::new(Stream) as PhysicalStream,
                        OpenedFormat::shared(rate, endpoint.into(), endpoint.into()),
                    ))
                })),
                Box::new(|| {}),
            );
            assert!(matches!(
                request.begin(true),
                OutputState::Ready {
                    sample_rate: 44_100,
                    ..
                }
            ));
            request.close();
            service.resolve_rate(Box::new(|| RunningOutput {
                sample_rate: 96_000,
                endpoint: Some("new".into()),
            }));
        }
    }
}
