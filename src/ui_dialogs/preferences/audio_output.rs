use super::*;
use crate::settings::AudioOutputMode;
use crate::video::audio_device::{self, OutputDeviceInfo};

#[derive(Default)]
pub(super) enum DeviceList {
    #[default]
    Idle,
    Loading(crossbeam_channel::Receiver<Result<Vec<OutputDeviceInfo>, String>>),
    Ready(Vec<OutputDeviceInfo>),
    Failed(String),
}
#[derive(Default)]
pub(super) struct DeviceState {
    pub(super) list: DeviceList,
    reset_rate: Option<u32>,
}
impl From<DeviceList> for DeviceState {
    fn from(list: DeviceList) -> Self {
        Self {
            list,
            ..Default::default()
        }
    }
}
fn visible_mode(mode: AudioOutputMode) -> AudioOutputMode {
    if mode == AudioOutputMode::Asio {
        AudioOutputMode::Shared
    } else {
        mode
    }
}
fn next_rate(settings: &Settings, devices: &[OutputDeviceInfo]) -> Option<u32> {
    let selected = devices.iter().find(|d| {
        settings
            .audio_output_device_id
            .as_ref()
            .map_or(d.is_default, |id| id == &d.id)
    });
    let explicit = settings.audio_output_mode == AudioOutputMode::Asio
        || (settings.audio_output_mode == AudioOutputMode::WasapiExclusive
            && audio_device::offered_exclusive_rate(
                settings.audio_output_sample_rate,
                selected.map_or(&[][..], |d| d.exclusive_rates.as_slice()),
            )
            .is_some());
    if !explicit
        && !selected.is_some_and(|d| {
            (if settings.audio_output_mode == AudioOutputMode::WasapiExclusive {
                d.exclusive_default_rate
            } else {
                d.mix_rate
            })
            .is_some_and(|r| r > 0)
        })
    {
        return None;
    }
    Some(
        audio_device::resolve_with(&audio_device::RunningRateSettings::from(settings), |id| {
            devices
                .iter()
                .find(|d| id.map_or(d.is_default, |id| id == d.id))
                .map(|d| {
                    let rate = if settings.audio_output_mode == AudioOutputMode::WasapiExclusive {
                        d.exclusive_default_rate
                    } else {
                        d.mix_rate
                    };
                    (d.id.clone(), rate, d.exclusive_rates.clone())
                })
        })
        .sample_rate,
    )
}
pub(super) fn draw(ui: &mut egui::Ui, settings: &mut Settings, state: &mut DeviceState) {
    draw_with_rate(ui, settings, state, audio_device::published_output());
}
pub(super) fn draw_with_rate(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    state: &mut DeviceState,
    running: Option<audio_device::RunningOutput>,
) {
    let DeviceState { list, reset_rate } = state;
    ui.label(egui::RichText::new("音声の出力").strong());
    if matches!(list, DeviceList::Idle) {
        *list = DeviceList::Loading(audio_device::enumerate_outputs());
    }
    if let DeviceList::Loading(rx) = list {
        match rx.try_recv() {
            Ok(Ok(devices)) => *list = DeviceList::Ready(devices),
            Ok(Err(reason)) => *list = DeviceList::Failed(reason),
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                *list = DeviceList::Failed("音声の出力機器を取得できません".into())
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .radio(
                visible_mode(settings.audio_output_mode) == AudioOutputMode::Shared,
                "Windows の共有",
            )
            .clicked()
        {
            if settings.audio_output_mode == AudioOutputMode::Asio {
                settings.audio_output_device_id = None;
                settings.audio_output_device_label.clear();
            }
            settings.audio_output_mode = AudioOutputMode::Shared;
        }
        if ui
            .radio(
                settings.audio_output_mode == AudioOutputMode::WasapiExclusive,
                "WASAPI 排他",
            )
            .clicked()
        {
            if settings.audio_output_mode == AudioOutputMode::Asio {
                settings.audio_output_device_id = None;
                settings.audio_output_device_label.clear();
            }
            settings.audio_output_mode = AudioOutputMode::WasapiExclusive;
        }
    });
    if settings.audio_output_mode == AudioOutputMode::WasapiExclusive {
        ui.label("排他で開いた機器は、一時停止中もほかのアプリで使えません。音量は mIV の音量で調整します (Windows の音量は、機器によっては効きません)。");
        ui.label("排他で開けない場合は同じ機器の共有を試し、共有でも使えない場合は音を出さずにお知らせします。機器が見つからないときは、音を出さずにお知らせします。");
    }
    let listing_ready = matches!(list, DeviceList::Ready(_));
    let devices = match list {
        DeviceList::Ready(devices) => devices.as_slice(),
        DeviceList::Loading(_) | DeviceList::Idle => {
            ui.label("読み込み中");
            &[]
        }
        DeviceList::Failed(reason) => {
            ui.label(reason.as_str());
            &[]
        }
    };
    let hidden_asio = settings.audio_output_mode == AudioOutputMode::Asio;
    let current = if hidden_asio {
        None
    } else {
        settings.audio_output_device_id.as_ref()
    };
    let label = current
        .map(|id| {
            devices
                .iter()
                .find(|d| &d.id == id)
                .map(|d| d.label.clone())
                .unwrap_or_else(|| {
                    if listing_ready {
                        format!("(見つかりません) {}", settings.audio_output_device_label)
                    } else {
                        settings.audio_output_device_label.clone()
                    }
                })
        })
        .unwrap_or_else(|| "Windows の既定".into());
    let mut selected = None;
    let mut refresh = false;
    let device_label = ui.label("出力機器:");
    ui.horizontal(|ui| {
        let refresh_width = ui
            .painter()
            .layout_no_wrap(
                "更新".into(),
                egui::TextStyle::Button.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x
            + ui.spacing().button_padding.x * 2.0;
        let refresh_width = refresh_width.max(ui.spacing().interact_size.x);
        // A truncating ComboBox grows to the width it is given, so give it a bounded child
        // area: compact for short names, truncated at the bound for long ones, and the
        // refresh button always stays on the same row.
        let max_combo_width =
            (ui.available_width() - refresh_width - ui.spacing().item_spacing.x).clamp(0.0, 360.0);
        ui.allocate_ui_with_layout(
            egui::vec2(max_combo_width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::ComboBox::from_id_salt("audio_output_device")
                    .truncate()
                    .selected_text(label)
                    .height(180.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(current.is_none(), "Windows の既定")
                            .clicked()
                        {
                            selected = Some((None, String::new()));
                        }
                        for device in devices {
                            if ui
                                .selectable_label(current == Some(&device.id), &device.label)
                                .clicked()
                            {
                                selected = Some((Some(device.id.clone()), device.label.clone()));
                            }
                        }
                    })
                    .response
                    .labelled_by(device_label.id);
            },
        );
        refresh = ui.button("更新").clicked();
    });
    if let Some((id, label)) = selected {
        if hidden_asio {
            settings.audio_output_mode = AudioOutputMode::Shared;
        }
        settings.audio_output_device_id = id;
        settings.audio_output_device_label = label;
    }
    if settings.audio_output_mode == AudioOutputMode::WasapiExclusive {
        let available = devices.iter().find(|d| {
            settings
                .audio_output_device_id
                .as_ref()
                .map_or(d.is_default, |id| id == &d.id)
        });
        // Every entry (open, mode/device selection, refresh) converges here each draw.
        if let Some(device) = available
            && audio_device::offered_exclusive_rate(
                settings.audio_output_sample_rate,
                &device.exclusive_rates,
            ) != settings.audio_output_sample_rate
        {
            *reset_rate = settings.audio_output_sample_rate.filter(|rate| *rate > 0);
            settings.audio_output_sample_rate = None;
        }
        let label = ui.label("サンプルレート:");
        if available.is_some_and(|d| d.exclusive_rates.is_empty()) {
            ui.label("この機器で排他で使えるレートは確認できませんでした。");
        }
        egui::ComboBox::from_id_salt("audio_exclusive_rate")
            .selected_text(
                settings
                    .audio_output_sample_rate
                    .filter(|r| *r > 0)
                    .map(|r| format!("{} kHz", r as f64 / 1000.0))
                    .unwrap_or_else(|| "機器の既定".into()),
            )
            .show_ui(ui, |ui| {
                if ui
                    .selectable_value(&mut settings.audio_output_sample_rate, None, "機器の既定")
                    .clicked()
                {
                    *reset_rate = None;
                }
                if let Some(device) = available {
                    for rate in &device.exclusive_rates {
                        if ui
                            .selectable_value(
                                &mut settings.audio_output_sample_rate,
                                Some(*rate),
                                format!("{} kHz", *rate as f64 / 1000.0),
                            )
                            .clicked()
                        {
                            *reset_rate = None;
                        }
                    }
                }
            })
            .response
            .labelled_by(label.id);
        if let Some(rate) = reset_rate {
            ui.label(format!(
                "{} kHz を排他で使えない機器が選ばれたため、「機器の既定」に戻しました。",
                *rate as f64 / 1000.0
            ));
        }
    }
    if let Some(running) = running {
        ui.label(format!(
            "いま動いているレート: {} kHz (mIV の起動のときに決まります)",
            running.sample_rate as f64 / 1000.0
        ));
        if let Some(next) = next_rate(settings, devices).filter(|next| *next != running.sample_rate)
        {
            ui.label("サンプルレートは、mIV を再起動すると反映されます");
            if settings.audio_output_mode == AudioOutputMode::Asio
                || (settings.audio_output_mode == AudioOutputMode::WasapiExclusive
                    && settings.audio_output_sample_rate.is_some_and(|r| r > 0))
            {
                ui.label(format!("次のレート: {} kHz", next as f64 / 1000.0));
            } else {
                ui.label(format!(
                    "次の起動時の機器の既定 (今は {} kHz)",
                    next as f64 / 1000.0
                ));
            }
        }
    } else {
        ui.label("いま動いているレート: 読み込み中");
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
    ui.label("方式・機器は次に開くメディアから反映されます。");
    if refresh {
        *list = DeviceList::Loading(audio_device::enumerate_outputs());
    }
    ui.add_space(12.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_controls_keep_modes_and_device_refresh_on_their_rows() {
        use egui_kittest::kittest::Queryable;
        for width in [280.0, 520.0] {
            let mut settings = Settings {
                audio_output_device_id: Some("saved".into()),
                audio_output_device_label: "Very long output device name ".repeat(12),
                ..Default::default()
            };
            let mut list = DeviceState::from(DeviceList::Ready(Vec::new()));
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(width, 480.0))
                .build_ui(|ui| {
                    draw_with_rate(
                        ui,
                        &mut settings,
                        &mut list,
                        Some(audio_device::RunningOutput::default()),
                    )
                });
            harness.run();
            let shared = harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, "Windows の共有")
                .rect();
            let exclusive = harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, "WASAPI 排他")
                .rect();
            let device = harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "出力機器:")
                .rect();
            let refresh = harness
                .get_by_role_and_label(egui::accesskit::Role::Button, "更新")
                .rect();
            assert!((shared.center().y - exclusive.center().y).abs() < 1.0);
            assert!((device.center().y - refresh.center().y).abs() < 1.0);
            assert!(device.right() <= refresh.left() && refresh.right() <= width);
            assert!(harness.query_by_label("ASIO").is_none());
        }
    }
    #[test]
    fn exclusive_controls_select_only_advertised_rates_and_keep_endpoint() {
        use egui_kittest::kittest::Queryable;
        let mut settings = Settings {
            audio_output_device_id: Some("selected".into()),
            ..Default::default()
        };
        let mut list = DeviceState::from(DeviceList::Ready(vec![OutputDeviceInfo {
            id: "selected".into(),
            label: "Fake output".into(),
            mix_rate: Some(48_000),
            exclusive_default_rate: Some(44_100),
            exclusive_rates: vec![44_100, 96_000],
            is_default: false,
        }]));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 700.0))
            .build_ui(|ui| {
                draw_with_rate(
                    ui,
                    &mut settings,
                    &mut list,
                    Some(audio_device::RunningOutput::default()),
                );
            });
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::RadioButton, "WASAPI 排他")
            .click();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "サンプルレート:")
            .click();
        harness.run();
        assert!(harness.query_by_label("192 kHz").is_none());
        harness.get_by_label("96 kHz").click();
        harness.run();
        assert!(
            harness
                .query_by_label("サンプルレートは、mIV を再起動すると反映されます")
                .is_some()
        );
        drop(harness);
        assert_eq!(settings.audio_output_mode, AudioOutputMode::WasapiExclusive);
        assert_eq!(settings.audio_output_sample_rate, Some(96_000));
        assert_eq!(settings.audio_output_device_id.as_deref(), Some("selected"));
    }
    #[test]
    fn unsupported_asio_is_displayed_as_shared_without_rewriting_saved_settings() {
        let settings = Settings {
            audio_output_mode: AudioOutputMode::Asio,
            ..Default::default()
        };
        assert_eq!(
            visible_mode(settings.audio_output_mode),
            AudioOutputMode::Shared
        );
        assert_eq!(settings.audio_output_mode, AudioOutputMode::Asio);
    }
    #[test]
    fn next_start_rate_uses_device_mix_for_shared_and_setting_for_exclusive() {
        let devices = vec![OutputDeviceInfo {
            exclusive_rates: vec![44_100, 48_000, 96_000],
            exclusive_default_rate: Some(44_100),
            id: "device".into(),
            label: "device".into(),
            mix_rate: Some(44_100),
            is_default: true,
        }];
        let mut settings = Settings {
            audio_output_sample_rate: Some(96_000),
            ..Default::default()
        };
        assert_eq!(next_rate(&settings, &devices), Some(44_100));
        settings.audio_output_mode = AudioOutputMode::WasapiExclusive;
        assert_eq!(next_rate(&settings, &devices), Some(96_000));
        for (mode, rate, expected) in [
            (AudioOutputMode::Asio, None, 48_000),
            (AudioOutputMode::Asio, Some(0), 48_000),
            (AudioOutputMode::WasapiExclusive, Some(0), 44_100),
            (AudioOutputMode::Shared, Some(0), 44_100),
        ] {
            settings.audio_output_mode = mode;
            settings.audio_output_sample_rate = rate;
            assert_eq!(next_rate(&settings, &devices), Some(expected));
        }
    }
    #[test]
    fn exclusive_default_rate_is_independent_of_shared_mix_rate() {
        let mut devices = vec![OutputDeviceInfo {
            id: "endpoint".into(),
            label: "fake".into(),
            mix_rate: Some(48_000),
            exclusive_default_rate: Some(44_100),
            exclusive_rates: vec![44_100],
            is_default: true,
        }];
        let mut settings = Settings::default();
        assert_eq!(next_rate(&settings, &devices), Some(48_000));
        settings.audio_output_mode = AudioOutputMode::WasapiExclusive;
        assert_eq!(next_rate(&settings, &devices), Some(44_100));
        devices[0].exclusive_default_rate = None;
        assert_eq!(next_rate(&settings, &devices), None);
        settings.audio_output_sample_rate = Some(96_000);
        assert_eq!(next_rate(&settings, &devices), None);
        devices[0].exclusive_rates.clear();
        assert_eq!(next_rate(&settings, &devices), Some(96_000));
    }
    #[test]
    fn unknown_device_rates_never_display_the_internal_48000_fallback() {
        use egui_kittest::kittest::Queryable;
        for case in 0..3 {
            let (_keep_sender, rx) = crossbeam_channel::bounded(1);
            let mut list = DeviceState::from(match case {
                0 => DeviceList::Loading(rx),
                1 => DeviceList::Failed("unavailable".into()),
                _ => DeviceList::Ready(Vec::new()),
            });
            let mut settings = Settings {
                audio_output_device_id: Some("missing".into()),
                ..Default::default()
            };
            assert_eq!(next_rate(&settings, &[]), None);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(620.0, 600.0))
                .build_ui(|ui| {
                    draw_with_rate(
                        ui,
                        &mut settings,
                        &mut list,
                        Some(audio_device::RunningOutput {
                            sample_rate: 44_100,
                            endpoint: None,
                        }),
                    );
                });
            harness.run_steps(3);
            assert!(
                harness
                    .query_by_label("次の起動時の機器の既定 (今は 48 kHz)")
                    .is_none()
            );
            assert!(
                harness
                    .query_by_label("サンプルレートは、mIV を再起動すると反映されます")
                    .is_none()
            );
        }
    }

    #[test]
    fn preferences_audio_output_preserves_hidden_asio_during_unrelated_edit() {
        use egui_kittest::kittest::Queryable;
        let mut settings = Settings {
            audio_output_mode: AudioOutputMode::Asio,
            audio_output_device_id: Some("saved-asio".into()),
            audio_output_sample_rate: Some(96_000),
            ..Default::default()
        };
        let before = (
            settings.audio_output_mode,
            settings.audio_output_device_id.clone(),
            settings.audio_output_sample_rate,
        );
        let mut list = DeviceState::from(DeviceList::Ready(Vec::new()));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(520.0, 360.0))
            .build_ui(|ui| {
                draw_with_rate(
                    ui,
                    &mut settings,
                    &mut list,
                    Some(audio_device::RunningOutput::default()),
                );
            });
        harness.run();
        assert!(harness.query_by_label("ASIO").is_none());
        drop(harness);
        settings.video_hw_decode = !settings.video_hw_decode;
        assert_eq!(
            before,
            (
                settings.audio_output_mode,
                settings.audio_output_device_id,
                settings.audio_output_sample_rate
            )
        );
    }

    fn rate_test_device(id: &str, rates: &[u32]) -> OutputDeviceInfo {
        OutputDeviceInfo {
            id: id.into(),
            label: id.into(),
            mix_rate: Some(48_000),
            exclusive_default_rate: Some(44_100),
            exclusive_rates: rates.to_vec(),
            is_default: true,
        }
    }
    const RESET_48: &str =
        "48 kHz を排他で使えない機器が選ばれたため、「機器の既定」に戻しました。";

    #[test]
    fn exclusive_device_selection_resets_unoffered_rate_and_keeps_notice() {
        use egui_kittest::kittest::Queryable;
        let settings = Settings {
            audio_output_mode: AudioOutputMode::WasapiExclusive,
            audio_output_device_id: Some("wide".into()),
            ..Default::default()
        };
        let mut wide = rate_test_device("wide", &[44_100, 48_000]);
        wide.is_default = false;
        let state = DeviceState::from(DeviceList::Ready(vec![
            wide,
            rate_test_device("narrow", &[44_100]),
        ]));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 700.0))
            .build_ui_state(
                |ui, (settings, state): &mut (Settings, DeviceState)| {
                    draw_with_rate(
                        ui,
                        settings,
                        state,
                        Some(audio_device::RunningOutput::default()),
                    );
                },
                (settings, state),
            );
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "サンプルレート:")
            .click();
        harness.run();
        harness.get_by_label("48 kHz").click();
        harness.run();
        assert_eq!(harness.state().0.audio_output_sample_rate, Some(48_000));
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "出力機器:")
            .click();
        harness.run();
        harness.get_by_label("narrow").click();
        harness.run();
        assert_eq!(
            harness.state().0.audio_output_device_id.as_deref(),
            Some("narrow")
        );
        assert_eq!(harness.state().0.audio_output_sample_rate, None);
        assert!(harness.query_by_label(RESET_48).is_some());
        assert!(
            harness
                .query_by_label("次の起動時の機器の既定 (今は 44.1 kHz)")
                .is_some()
        );
        harness.run_steps(3);
        assert!(harness.query_by_label(RESET_48).is_some());
        for (mode, visible) in [("Windows の共有", false), ("WASAPI 排他", true)] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, mode)
                .click();
            harness.run();
            assert_eq!(harness.query_by_label(RESET_48).is_some(), visible);
            assert_eq!(harness.state().1.reset_rate, Some(48_000));
        }
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "出力機器:")
            .click();
        harness.run();
        harness.get_by_label("wide").click();
        harness.run();
        assert_eq!(harness.state().0.audio_output_sample_rate, None);
        assert!(harness.query_by_label(RESET_48).is_some());
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "サンプルレート:")
            .click();
        harness.run();
        harness.get_by_label("48 kHz").click();
        harness.run();
        assert!(harness.query_by_label(RESET_48).is_none());
        assert_eq!(harness.state().0.audio_output_sample_rate, Some(48_000));
        // Windows default is the narrow device, not the previously selected wide device.
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "出力機器:")
            .click();
        harness.run();
        harness.get_by_label("Windows の既定").click();
        harness.run();
        assert_eq!(harness.state().0.audio_output_device_id, None);
        assert_eq!(harness.state().0.audio_output_sample_rate, None);
        assert!(harness.query_by_label(RESET_48).is_some());
    }

    #[test]
    fn exclusive_preferences_open_validates_saved_rate_for_selected_or_default_device() {
        use egui_kittest::kittest::Queryable;
        for endpoint in [Some("selected"), None] {
            for (stored, expected, notice) in [
                (Some(48_000), None, true),
                (Some(44_100), Some(44_100), false),
                (None, None, false),
                (Some(0), None, false),
            ] {
                let settings = Settings {
                    audio_output_mode: AudioOutputMode::WasapiExclusive,
                    audio_output_device_id: endpoint.map(str::to_owned),
                    audio_output_sample_rate: stored,
                    ..Default::default()
                };
                let devices = vec![rate_test_device("selected", &[44_100])];
                assert_eq!(next_rate(&settings, &devices), Some(44_100));
                let state = DeviceState::from(DeviceList::Ready(devices));
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(700.0, 700.0))
                    .build_ui_state(
                        |ui, (settings, state): &mut (Settings, DeviceState)| {
                            draw_with_rate(
                                ui,
                                settings,
                                state,
                                Some(audio_device::RunningOutput::default()),
                            );
                        },
                        (settings, state),
                    );
                harness.run();
                assert_eq!(harness.state().0.audio_output_sample_rate, expected);
                assert_eq!(harness.query_by_label(RESET_48).is_some(), notice);
                assert_eq!(harness.state().1.reset_rate, notice.then_some(48_000));
                if let DeviceList::Ready(devices) = &harness.state().1.list {
                    assert_eq!(next_rate(&harness.state().0, devices), Some(44_100));
                } else {
                    panic!("device list must remain ready");
                }
            }
        }
    }

    #[test]
    fn exclusive_preferences_preserve_rate_when_capabilities_or_mode_do_not_allow_validation() {
        use egui_kittest::kittest::Queryable;
        for case in 0..7 {
            let (_keep_sender, rx) = crossbeam_channel::bounded(1);
            let list = match case {
                0 => DeviceList::Ready(Vec::new()),
                1 => DeviceList::Loading(rx),
                2 => DeviceList::Failed("unavailable".into()),
                3 => DeviceList::Ready(vec![rate_test_device("selected", &[])]),
                4 | 5 => DeviceList::Ready(vec![rate_test_device("selected", &[44_100])]),
                _ => DeviceList::Ready(vec![rate_test_device("other", &[44_100])]),
            };
            let settings = Settings {
                audio_output_mode: match case {
                    4 => AudioOutputMode::Shared,
                    5 => AudioOutputMode::Asio,
                    _ => AudioOutputMode::WasapiExclusive,
                },
                audio_output_device_id: Some("selected".into()),
                audio_output_sample_rate: Some(48_000),
                ..Default::default()
            };
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700.0, 700.0))
                .build_ui_state(
                    |ui, (settings, state): &mut (Settings, DeviceState)| {
                        draw_with_rate(
                            ui,
                            settings,
                            state,
                            Some(audio_device::RunningOutput::default()),
                        );
                    },
                    (settings, DeviceState::from(list)),
                );
            harness.run_steps(3);
            assert_eq!(harness.state().0.audio_output_sample_rate, Some(48_000));
            assert!(harness.query_by_label(RESET_48).is_none());
            assert_eq!(harness.state().1.reset_rate, None);
        }
    }

    #[test]
    fn switching_to_exclusive_validates_rate_in_the_same_draw() {
        use egui_kittest::kittest::Queryable;
        let settings = Settings {
            audio_output_sample_rate: Some(48_000),
            ..Default::default()
        };
        let state = DeviceState::from(DeviceList::Ready(vec![rate_test_device(
            "selected",
            &[44_100],
        )]));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 700.0))
            .build_ui_state(
                |ui, (settings, state): &mut (Settings, DeviceState)| {
                    draw_with_rate(
                        ui,
                        settings,
                        state,
                        Some(audio_device::RunningOutput::default()),
                    );
                },
                (settings, state),
            );
        harness.run();
        assert_eq!(harness.state().0.audio_output_sample_rate, Some(48_000));
        harness
            .get_by_role_and_label(egui::accesskit::Role::RadioButton, "WASAPI 排他")
            .click();
        harness.run();
        assert_eq!(
            harness.state().0.audio_output_mode,
            AudioOutputMode::WasapiExclusive
        );
        assert_eq!(harness.state().0.audio_output_sample_rate, None);
        assert!(harness.query_by_label(RESET_48).is_some());
    }

    #[test]
    fn choosing_exclusive_rate_clears_reset_notice_including_reselecting_default() {
        use egui_kittest::kittest::Queryable;
        for (label, expected) in [("44.1 kHz", Some(44_100)), ("機器の既定", None)] {
            let settings = Settings {
                audio_output_mode: AudioOutputMode::WasapiExclusive,
                audio_output_sample_rate: Some(48_000),
                ..Default::default()
            };
            let state = DeviceState::from(DeviceList::Ready(vec![rate_test_device(
                "selected",
                &[44_100],
            )]));
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700.0, 700.0))
                .build_ui_state(
                    |ui, (settings, state): &mut (Settings, DeviceState)| {
                        draw_with_rate(
                            ui,
                            settings,
                            state,
                            Some(audio_device::RunningOutput::default()),
                        );
                    },
                    (settings, state),
                );
            harness.run();
            assert!(harness.query_by_label(RESET_48).is_some());
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "サンプルレート:")
                .click();
            harness.run();
            harness.get_by_label(label).click();
            harness.run();
            assert_eq!(harness.state().0.audio_output_sample_rate, expected);
            assert_eq!(harness.state().1.reset_rate, None);
            assert!(harness.query_by_label(RESET_48).is_none());
        }
    }

    #[test]
    fn refreshed_exclusive_capabilities_validate_rate_when_loading_completes() {
        use egui_kittest::kittest::Queryable;
        let (tx, rx) = crossbeam_channel::bounded(1);
        let settings = Settings {
            audio_output_mode: AudioOutputMode::WasapiExclusive,
            audio_output_sample_rate: Some(48_000),
            ..Default::default()
        };
        let state = DeviceState::from(DeviceList::Loading(rx));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 700.0))
            .build_ui_state(
                |ui, (settings, state): &mut (Settings, DeviceState)| {
                    draw_with_rate(
                        ui,
                        settings,
                        state,
                        Some(audio_device::RunningOutput::default()),
                    );
                },
                (settings, state),
            );
        harness.run_steps(3);
        assert_eq!(harness.state().0.audio_output_sample_rate, Some(48_000));
        tx.send(Ok(vec![rate_test_device("selected", &[44_100])]))
            .unwrap();
        harness.run();
        assert_eq!(harness.state().0.audio_output_sample_rate, None);
        assert!(harness.query_by_label(RESET_48).is_some());
        // Refresh uses the real enumeration entry and must not erase the dialog's notice.
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "更新")
            .click();
        harness.run_steps(3);
        assert!(harness.query_by_label(RESET_48).is_some());
        assert_eq!(harness.state().1.reset_rate, Some(48_000));
    }

    fn snapshot(size: egui::Vec2, name: &str, mode: AudioOutputMode) {
        let mut settings = Settings {
            audio_output_mode: mode,
            audio_output_sample_rate: if mode == AudioOutputMode::WasapiExclusive {
                Some(96_000)
            } else {
                None
            },
            audio_output_device_id: Some("selected".into()),
            audio_output_device_label: "テスト機器".into(),
            ..Default::default()
        };
        let mut list = DeviceState::from(DeviceList::Ready(vec![OutputDeviceInfo {
            exclusive_rates: vec![44_100, 48_000, 96_000],
            exclusive_default_rate: Some(44_100),
            id: "selected".into(),
            label: "テスト機器".into(),
            mix_rate: Some(44_100),
            is_default: false,
        }]));
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            })
            .with_size(size)
            .build_ui(|ui| {
                draw_with_rate(
                    ui,
                    &mut settings,
                    &mut list,
                    Some(audio_device::RunningOutput::default()),
                );
            });
        harness.run();
        harness.snapshot(name);
    }
    #[test]
    fn preferences_audio_output_regular_snapshot() {
        snapshot(
            egui::vec2(520.0, 360.0),
            "preferences_audio_output_regular",
            AudioOutputMode::Shared,
        );
    }
    #[test]
    fn preferences_audio_output_narrow_snapshot() {
        snapshot(
            egui::vec2(280.0, 480.0),
            "preferences_audio_output_narrow",
            AudioOutputMode::Shared,
        );
    }
    #[test]
    fn preferences_audio_output_exclusive_regular_snapshot() {
        snapshot(
            egui::vec2(620.0, 620.0),
            "preferences_audio_output_exclusive_regular",
            AudioOutputMode::WasapiExclusive,
        );
    }
    #[test]
    fn preferences_audio_output_exclusive_narrow_snapshot() {
        snapshot(
            egui::vec2(360.0, 760.0),
            "preferences_audio_output_exclusive_narrow",
            AudioOutputMode::WasapiExclusive,
        );
    }
}
