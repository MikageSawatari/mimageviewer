use super::*;
use crate::settings::AudioOutputMode;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputSelection {
    pub mode: AudioOutputMode,
    pub device_id: Option<String>,
    pub label: String,
}
impl From<&crate::settings::Settings> for OutputSelection {
    fn from(s: &crate::settings::Settings) -> Self {
        Self {
            mode: s.audio_output_mode,
            device_id: s.audio_output_device_id.clone(),
            label: s.audio_output_device_label.clone(),
        }
    }
}
impl OutputSelection {
    #[cfg(test)]
    pub(in crate::video) fn resolve_endpoint(
        &self,
        default: impl FnOnce() -> Option<String>,
        exists: impl FnOnce(&str) -> bool,
    ) -> Result<String, String> {
        self.resolve_device(default, |id| exists(id).then_some(()))
            .map(|(id, _)| id)
    }
    pub(in crate::video) fn resolve_device<T>(
        &self,
        default: impl FnOnce() -> Option<String>,
        find: impl FnOnce(&str) -> Option<T>,
    ) -> Result<(String, T), String> {
        if let Some(reason) = self.unsupported() {
            return Err(reason);
        }
        let id = self
            .device_id
            .clone()
            .or_else(default)
            .ok_or_else(|| "音声を出力できません".to_owned())?;
        let Some(device) = find(&id) else {
            return Err(if self.device_id.is_some() {
                self.missing_notice()
            } else {
                "音声を出力できません".into()
            });
        };
        Ok((id, device))
    }
    pub fn for_consumer(self, headless: bool) -> Self {
        if headless { Self::default() } else { self }
    }
    pub(super) fn unsupported(&self) -> Option<String> {
        (self.mode == AudioOutputMode::Asio)
            .then(|| "このビルドは ASIO に対応していません".to_owned())
    }
    pub fn fallback_notice(&self, label: &str, reason: &str) -> Option<String> {
        (self.mode == AudioOutputMode::WasapiExclusive)
            .then(|| format!("{label} を排他で使えないため、共有で再生します ({reason})"))
    }
    pub fn missing_notice(&self) -> String {
        format!("選んだ出力機器 {} が見つかりません", self.label)
    }
}

#[derive(Clone, Debug)]
pub struct OutputDeviceInfo {
    pub id: String,
    pub label: String,
    pub mix_rate: Option<u32>,
    pub exclusive_rates: Vec<u32>,
    pub exclusive_default_rate: Option<u32>,
    pub is_default: bool,
}
pub fn enumerate_outputs() -> Receiver<Result<Vec<OutputDeviceInfo>, String>> {
    service().enumerate(Box::new(enumerate))
}
#[cfg(not(test))]
pub(super) fn enumerate() -> Result<Vec<OutputDeviceInfo>, String> {
    assert!(running_rate::on_device_thread());
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.id().ok());
    let devices = host.output_devices().map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for device in devices {
        let id = device.id().map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let (exclusive_default_rate, exclusive_rates) =
            match super::exclusive::device_info(&id.to_string()) {
                Ok(info) => info,
                Err(error) => {
                    crate::logger::log(format!("audio exclusive capabilities {id}: {error}"));
                    (None, Vec::new())
                }
            };
        #[cfg(not(windows))]
        let (exclusive_default_rate, exclusive_rates) = (None, Vec::new());
        result.push(OutputDeviceInfo {
            exclusive_rates,
            exclusive_default_rate,
            is_default: default.as_ref() == Some(&id),
            id: id.to_string(),
            label: device
                .description()
                .map(|d| d.name().to_owned())
                .unwrap_or_default(),
            mix_rate: device.default_output_config().ok().map(|c| c.sample_rate()),
        });
    }
    Ok(result)
}
#[cfg(test)]
pub(super) fn enumerate() -> Result<Vec<OutputDeviceInfo>, String> {
    assert!(running_rate::on_device_thread());
    Ok(Vec::new())
}
pub fn output_status(state: &OutputState) -> String {
    match state {
        OutputState::Ready { format, .. } => {
            let mode = if format.backend == BackendKind::WasapiExclusive {
                "WASAPI 排他"
            } else {
                "共有"
            };
            let encoding = match format.encoding {
                SampleEncoding::Float32 => "32 bit float".to_owned(),
                SampleEncoding::Pcm {
                    container_bits,
                    valid_bits,
                } => {
                    if container_bits == valid_bits {
                        format!("{valid_bits} bit PCM")
                    } else {
                        format!("{valid_bits} bit PCM ({container_bits} bit)")
                    }
                }
            };
            let mut text = format!(
                "出力: {mode} / {} / {} kHz {encoding}",
                format.label,
                format.sample_rate as f64 / 1000.0
            );
            if format.fallback_notice.is_some() {
                text.push_str(" (排他を使えなかったため)");
            }
            if let Some(rate) = format.mix_sample_rate.filter(|rate| {
                format.backend == BackendKind::SharedCpal && *rate != format.sample_rate
            }) {
                text.push_str(&format!(
                    " (Windows が {} kHz へ変換)",
                    rate as f64 / 1000.0
                ));
            }
            text
        }
        OutputState::NoAudio(reason) => format!("出力: なし ({})", failure_label(reason)),
        OutputState::Lost(reason) => format!(
            "出力: なし ({}、再生中に使えなくなりました)",
            failure_label(reason)
        ),
        OutputState::Closed => "出力: なし (終了)".into(),
        _ => "出力: 準備中".into(),
    }
}
fn failure_label(reason: &OutputFailure) -> String {
    match reason {
        OutputFailure::Open(s) | OutputFailure::DeviceLost(s) | OutputFailure::Unavailable(s) => {
            s.clone()
        }
        OutputFailure::NoTrack => "音声トラックなし".into(),
        OutputFailure::Timeout => "時間切れ".into(),
        OutputFailure::ServiceStopped => "出力サービスが停止しました".into(),
        OutputFailure::SetupFailed => "音声を準備できません".into(),
        OutputFailure::DecodeEnded => "音声のデコードが終了しました".into(),
    }
}

#[cfg(test)]
pub(crate) fn open_selected_fake_for_test(
    selection: OutputSelection,
    current_rate: u32,
) -> OutputState {
    struct Stream;
    impl PhysicalOutput for Stream {}
    let (tx, _) = unbounded();
    let service = AudioDeviceService::spawn();
    service.resolve_rate(Box::new(move || RunningOutput {
        sample_rate: current_rate,
        endpoint: None,
    }));
    let request = AudioOutputRequest::with_selection(
        crate::video::EngineEventSender::new(tx, Arc::new(crate::video::VideoUiWake::default())),
        false,
        service,
        selection.clone(),
    );
    let source = Arc::new(Mutex::new(super::super::audio::AudioBuffer::empty(
        current_rate,
    )));
    let opened_source = source.clone();
    request.arm(
        Box::new(ConnectionJob(
            move |ledger: &mut ledger::Ledger, request: &Arc<AudioOutputRequest>| {
                let (id, ()) = selection.resolve_device(|| None, |_| Some(()))?;
                connection::open(
                    ledger,
                    request,
                    &selection,
                    connection::Target {
                        endpoint: id,
                        label: selection.label.clone(),
                        rate: running_sample_rate(),
                        mix_sample_rate: None,
                    },
                    &opened_source,
                    |_| {
                        feed::Source::new(
                            request,
                            Arc::new(crate::video::audio_diagnostics::AudioDiagnostics::new(
                                Instant::now(),
                            )),
                            |out| out.fill(0.0),
                        )
                    },
                    |kind, target, _feed, _stream_id| {
                        let mut format = OpenedFormat::shared(
                            target.rate,
                            target.endpoint.clone(),
                            target.label.clone(),
                        );
                        format.backend = kind;
                        Ok((Box::new(Stream) as PhysicalStream, format))
                    },
                )
            },
        )),
        Box::new(move || {
            super::super::audio::revoke_candidate_buffer(&source);
        }),
    );
    let state = request.begin(true);
    request.close();
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_status_uses_negotiated_encoding_without_windows_conversion() {
        let mut format = OpenedFormat::shared(44_100, "endpoint".into(), "Fake output".into());
        format.backend = BackendKind::WasapiExclusive;
        format.mix_sample_rate = Some(48_000);
        assert_eq!(
            output_status(&OutputState::Ready {
                sample_rate: 44_100,
                format: format.clone()
            }),
            "出力: WASAPI 排他 / Fake output / 44.1 kHz 32 bit float"
        );
        format.encoding = SampleEncoding::Pcm {
            container_bits: 32,
            valid_bits: 24,
        };
        assert_eq!(
            output_status(&OutputState::Ready {
                sample_rate: 44_100,
                format
            }),
            "出力: WASAPI 排他 / Fake output / 44.1 kHz 24 bit PCM (32 bit)"
        );
    }
    #[test]
    fn missing_saved_device_never_resolves_windows_default() {
        let selected = OutputSelection {
            device_id: Some("missing".into()),
            label: "saved".into(),
            ..Default::default()
        };
        assert_eq!(
            selected.resolve_endpoint(
                || panic!("must not redirect audio"),
                |id| {
                    assert_eq!(id, "missing");
                    false
                }
            ),
            Err(selected.missing_notice())
        );
    }
    #[test]
    fn selected_device_lookup_is_once_and_returns_the_acquired_device() {
        let selection = OutputSelection {
            device_id: Some("id".into()),
            ..Default::default()
        };
        let count = std::cell::Cell::new(0);
        let (id, device) = selection
            .resolve_device(
                || panic!("not default"),
                |id| {
                    count.set(count.get() + 1);
                    assert_eq!(id, "id");
                    Some(42)
                },
            )
            .unwrap();
        assert_eq!((id.as_str(), device, count.get()), ("id", 42, 1));
    }
    #[test]
    fn enumeration_runs_on_service_thread_with_fake_devices() {
        let caller = std::thread::current().id();
        let service = AudioDeviceService::spawn();
        let rx = service.enumerate(Box::new(move || {
            assert_ne!(std::thread::current().id(), caller);
            assert!(running_rate::on_device_thread());
            Ok(vec![OutputDeviceInfo {
                exclusive_rates: vec![44_100, 48_000, 96_000],
                exclusive_default_rate: Some(44_100),
                id: "fake".into(),
                label: "fake".into(),
                mix_rate: Some(44_100),
                is_default: true,
            }])
        }));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3)).unwrap().unwrap()[0].id,
            "fake"
        );
    }
    #[test]
    fn settings_round_trip_and_open_selection_freeze_d3_values() {
        let mut settings = crate::settings::Settings {
            audio_output_mode: AudioOutputMode::WasapiExclusive,
            audio_output_device_id: Some("old".into()),
            audio_output_device_label: "label".into(),
            audio_output_sample_rate: Some(96_000),
            ..Default::default()
        };
        let restored: crate::settings::Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(
            OutputSelection::from(&settings),
            OutputSelection::from(&restored)
        );
        assert_eq!(
            RunningRateSettings::from(&restored).sample_rate,
            Some(96_000)
        );
        let old = OutputSelection::from(&settings);
        settings.audio_output_mode = AudioOutputMode::Shared;
        settings.audio_output_device_id = Some("new".into());
        settings.audio_output_sample_rate = Some(44_100);
        let new = OutputSelection::from(&settings);
        assert_eq!(old.device_id.as_deref(), Some("old"));
        assert_eq!(new.device_id.as_deref(), Some("new"));
        assert_eq!(old.mode, AudioOutputMode::WasapiExclusive);
        assert!(old.fallback_notice("label", "unsupported").is_some());
        assert!(new.fallback_notice("label", "unsupported").is_none());
        assert_eq!(new.for_consumer(true), OutputSelection::default());
    }
    #[test]
    fn asio_unavailable_never_probes_another_endpoint() {
        let selection = OutputSelection {
            mode: AudioOutputMode::Asio,
            ..Default::default()
        };
        assert_eq!(
            selection.unsupported().as_deref(),
            Some("このビルドは ASIO に対応していません")
        );
        assert!(
            selection
                .resolve_endpoint(
                    || panic!("ASIO must not resolve WASAPI"),
                    |_| panic!("ASIO must not probe WASAPI")
                )
                .is_err()
        );
    }
    #[test]
    fn same_output_notice_is_shown_once_per_device_and_reason() {
        // Identical keys in concurrent services must not share a process-static history.
        let workers: Vec<_> = (0..2)
            .map(|_| {
                std::thread::spawn(|| {
                    let service = AudioDeviceService::spawn();
                    let (events, _) = unbounded();
                    let wake = crate::video::EngineEventSender::new(
                        events,
                        Arc::new(crate::video::VideoUiWake::default()),
                    );
                    for (device, reason, expected) in [
                        ("notice-device-one", "missing", true),
                        ("notice-device-one", "missing", false),
                        ("notice-device-two", "missing", true),
                        ("notice-device-one", "unavailable", true),
                    ] {
                        let request = AudioOutputRequest::with_selection(
                            wake.clone(),
                            true,
                            Arc::clone(&service),
                            OutputSelection {
                                device_id: Some(device.into()),
                                ..Default::default()
                            },
                        );
                        request.fail_initial(OutputFailure::Unavailable(reason.into()));
                        assert_eq!(request.take_notice().is_some(), expected);
                        assert!(request.take_notice().is_none());
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
    }
    #[test]
    fn default_output_notices_are_deduplicated_by_resolved_endpoint() {
        let service = AudioDeviceService::spawn();
        let (events, _) = unbounded();
        let wake = crate::video::EngineEventSender::new(
            events,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        for (endpoint, expected) in [("first", true), ("second", true), ("first", false)] {
            let request = AudioOutputRequest::with_selection(
                wake.clone(),
                true,
                Arc::clone(&service),
                OutputSelection::default(),
            );
            request.endpoint.set(endpoint.into()).unwrap();
            request.fail_initial(OutputFailure::Unavailable("same failure".into()));
            assert_eq!(request.take_notice().is_some(), expected);
        }
    }
    #[test]
    fn output_status_reports_shared_conversion_fallback_and_loss() {
        let mut format = OpenedFormat::shared(44_100, "device".into(), "label".into());
        format.mix_sample_rate = Some(48_000);
        format.fallback_notice = Some("exclusive unavailable".into());
        let text = output_status(&OutputState::Ready {
            sample_rate: 44_100,
            format,
        });
        assert!(text.contains("44.1 kHz"));
        assert!(text.contains("Windows が 48 kHz"));
        assert!(text.contains("排他を使えなかったため"));
        assert!(
            output_status(&OutputState::Lost(OutputFailure::DeviceLost(
                "removed".into()
            )))
            .contains("再生中に使えなくなりました")
        );
    }
}
