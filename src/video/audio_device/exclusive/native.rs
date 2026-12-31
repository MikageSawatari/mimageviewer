//! Exclusive stream interfaces are created and released on the render thread.
use super::*;
use std::sync::Arc;
use windows::Win32::{
    Foundation::*,
    Media::Audio::*,
    System::{Com::*, Threading::*},
};
use windows::core::{GUID, PCWSTR, w};

struct Com;
impl Com {
    fn new(model: COINIT) -> windows::core::Result<Self> {
        unsafe {
            CoInitializeEx(None, model).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
struct Event(HANDLE);
// Kernel events support cross-thread SetEvent/wait. No COM pointer crosses threads.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Event {
    fn new(manual: bool) -> windows::core::Result<Self> {
        unsafe { Ok(Self(CreateEventW(None, manual, false, None)?)) }
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            if let Err(error) = CloseHandle(self.0) {
                crate::log!("exclusive event close: {error}");
            }
        }
    }
}
struct Timer(HANDLE);
impl Timer {
    fn new() -> windows::core::Result<Self> {
        unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .map(Self)
        }
    }
    fn arm(&self, wake_100ns: i64) -> windows::core::Result<()> {
        let due = -wake_100ns.max(1);
        unsafe { SetWaitableTimer(self.0, &due, 0, None, None, false) }
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        unsafe {
            if let Err(error) = CloseHandle(self.0) {
                crate::log!("exclusive timer close: {error}");
            }
        }
    }
}
struct Mmcss(HANDLE);
impl Drop for Mmcss {
    fn drop(&mut self) {
        unsafe {
            if let Err(error) = AvRevertMmThreadCharacteristics(self.0) {
                crate::log!("exclusive MMCSS release: {error}");
            }
        }
    }
}
struct StreamResources {
    physical: PhysicalStart,
    resources: Option<(IAudioClient, IAudioRenderClient, IMMDevice)>,
}
impl Drop for StreamResources {
    fn drop(&mut self) {
        let Some((client, output, device)) = self.resources.take() else {
            return;
        };
        if !self.physical.started {
            drop((output, client, device));
            return;
        }
        let stop_started = Instant::now();
        unsafe {
            if let Err(error) = client.Stop() {
                crate::log!("exclusive stop: {error}");
            }
        }
        let stop_ms = stop_started.elapsed().as_secs_f64() * 1000.0;
        let release_started = Instant::now();
        drop((output, client, device));
        let com_release_ms = release_started.elapsed().as_secs_f64() * 1000.0;
        super::super::physical_end_event(
            "exclusive_stop",
            self.physical.request_id,
            self.physical.stream_id,
            &[
                ("stop_ms", crate::perf_value!(stop_ms)),
                ("com_release_ms", crate::perf_value!(com_release_ms)),
            ],
        );
        // PhysicalStart drops after Stop and the endpoint COM releases, even if
        // this opening attempt failed before replying Ready.
    }
}
struct WasapiExclusive {
    stop: Arc<Event>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl PhysicalOutput for WasapiExclusive {}
impl Drop for WasapiExclusive {
    fn drop(&mut self) {
        unsafe {
            if let Err(error) = SetEvent(self.stop.0) {
                crate::log!("exclusive stop signal: {error}");
            }
        }
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                crate::log!("exclusive renderer join failed");
            }
        }
    }
}
/// The only failure that lets the caller reopen the exclusive device.
pub(super) fn start_timeout_error() -> OpenError<windows::core::Error> {
    OpenError::NotStarted(windows::core::Error::new(
        AUDCLNT_E_DEVICE_INVALIDATED,
        START_TIMEOUT_REASON,
    ))
}
fn endpoint(id: &str) -> windows::core::Result<IMMDevice> {
    let id = id
        .parse::<cpal::DeviceId>()
        .map_err(|_| windows::core::Error::from_hresult(E_INVALIDARG))?;
    let raw = id.id();
    let wide: Vec<u16> = raw.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDevice(PCWSTR(wide.as_ptr()))
    }
}
fn client(device: &IMMDevice) -> windows::core::Result<IAudioClient> {
    unsafe { device.Activate(CLSCTX_ALL, None) }
}
fn wave(candidate: Candidate, rate: u32) -> WAVEFORMATEXTENSIBLE {
    let mut format = WAVEFORMATEXTENSIBLE::default();
    format.Format.wFormatTag = if candidate.extensible { 0xfffe } else { 1 };
    format.Format.nChannels = 2;
    format.Format.nSamplesPerSec = rate;
    format.Format.wBitsPerSample = (candidate.encoding.bytes() * 8) as u16;
    format.Format.nBlockAlign = (candidate.encoding.bytes() * 2) as u16;
    format.Format.nAvgBytesPerSec = rate * candidate.encoding.bytes() as u32 * 2;
    format.Format.cbSize = if candidate.extensible { 22 } else { 0 };
    format.Samples.wValidBitsPerSample = if candidate.encoding == Encoding::Int24In32 {
        24
    } else {
        format.Format.wBitsPerSample
    };
    format.dwChannelMask = 3;
    format.SubFormat = GUID::from_u128(if candidate.encoding == Encoding::Float {
        0x00000003_0000_0010_8000_00aa00389b71
    } else {
        0x00000001_0000_0010_8000_00aa00389b71
    });
    format
}
fn negotiate(client: &IAudioClient, rate: u32) -> windows::core::Result<Option<Candidate>> {
    try_choose_format(|candidate| {
        let format = wave(candidate, rate);
        let code = unsafe {
            client.IsFormatSupported(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                std::ptr::addr_of!(format.Format),
                None,
            )
        };
        support_result(code.0)
            .map_err(|code| windows::core::Error::from_hresult(windows::core::HRESULT(code)))
    })
}
fn require_active(device: &IMMDevice) -> windows::core::Result<()> {
    if active_device(unsafe { device.GetState()? }.0) {
        Ok(())
    } else {
        Err(windows::core::Error::from_hresult(
            AUDCLNT_E_DEVICE_INVALIDATED,
        ))
    }
}
fn wait_for_render(stop: &Event, audio: HANDLE, timeout: u32) -> windows::core::Result<Wake> {
    let result = unsafe { WaitForMultipleObjects(&[stop.0, audio], false, timeout) };
    if result == WAIT_OBJECT_0 {
        Ok(Wake::Stop)
    } else if result.0 == WAIT_OBJECT_0.0 + 1 {
        Ok(Wake::Audio)
    } else if result == WAIT_TIMEOUT {
        Err(windows::core::Error::new(
            AUDCLNT_E_DEVICE_INVALIDATED,
            "audio event timeout",
        ))
    } else if result == WAIT_FAILED {
        Err(windows::core::Error::from_win32())
    } else {
        Err(windows::core::Error::from_hresult(E_UNEXPECTED))
    }
}
fn default_rate(device: &IMMDevice) -> windows::core::Result<u32> {
    unsafe {
        if let Ok(store) = device.OpenPropertyStore(STGM_READ) {
            if let Ok(mut value) = store.GetValue(&PKEY_AudioEngine_DeviceFormat) {
                let rate =
                    if value.Anonymous.Anonymous.vt == windows::Win32::System::Variant::VT_BLOB {
                        let blob = value.Anonymous.Anonymous.Anonymous.blob;
                        if blob.cbSize >= std::mem::size_of::<WAVEFORMATEX>() as u32
                            && !blob.pBlobData.is_null()
                        {
                            Some(
                                std::ptr::read_unaligned(blob.pBlobData.cast::<WAVEFORMATEX>())
                                    .nSamplesPerSec,
                            )
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                let _ =
                    windows::Win32::System::Com::StructuredStorage::PropVariantClear(&mut value);
                if let Some(rate) = rate.filter(|rate| *rate > 0) {
                    return Ok(rate);
                }
            }
        }
        let client = client(device)?;
        let format = client.GetMixFormat()?;
        let rate = (*format).nSamplesPerSec;
        CoTaskMemFree(Some(format.cast()));
        Ok(rate)
    }
}
pub(in crate::video) fn device_info(id: &str) -> Result<(Option<u32>, Vec<u32>), String> {
    // Queries share cpal's STA; the dedicated renderer initializes its own MTA.
    let _com = Com::new(COINIT_APARTMENTTHREADED).map_err(|e| e.to_string())?;
    let device = endpoint(id).map_err(|e| e.to_string())?;
    require_active(&device).map_err(|e| e.to_string())?;
    let rate = default_rate(&device).map_err(|e| e.to_string()).ok();
    Ok(device_info_with_rates(rate, || {
        let client = client(&device).map_err(|e| e.to_string())?;
        let mut rates = Vec::new();
        for rate in [44_100, 48_000, 88_200, 96_000, 176_400, 192_000] {
            if negotiate(&client, rate)
                .map_err(|e| e.to_string())?
                .is_some()
            {
                rates.push(rate);
            }
        }
        Ok(rates)
    }))
}
fn device_info_with_rates(
    default_rate: Option<u32>,
    query: impl FnOnce() -> Result<Vec<u32>, String>,
) -> (Option<u32>, Vec<u32>) {
    let rates = match query() {
        Ok(rates) => rates,
        Err(error) => {
            crate::log!("audio exclusive rate capabilities query failed: {error}");
            Vec::new()
        }
    };
    (default_rate, rates)
}
pub(in crate::video) fn open<R, T>(
    request_id: u64,
    stream_id: u64,
    id: String,
    label: String,
    rate: u32,
    mut render: impl FnMut(&mut [f32]) -> R + Send + 'static,
    mut written: impl FnMut(R, u32) + Send + 'static,
    retire: impl FnOnce() -> T + Send + 'static,
    lost: impl FnOnce(T, String) + Send + 'static,
) -> Result<(PhysicalStream, OpenedFormat), OpenError> {
    let stop = Arc::new(Event::new(true).map_err(|e| e.to_string())?);
    let worker_stop = stop.clone();
    let (reply, ready) = crossbeam_channel::bounded(1);
    let worker = std::thread::Builder::new()
        .name("audio-exclusive".into())
        .spawn(move || {
            let mut reply = OpenReply(Some(reply));
            let mut retired = None;
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), OpenError> {
                    let com = Com::new(COINIT_MULTITHREADED).map_err(|e| e.to_string())?;
                    scoped_result(com, || -> Result<(), OpenError<windows::core::Error>> {
                        let mut task = 0;
                        let mmcss = optional_mmcss(
                            unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }
                                .map(Mmcss),
                            |error| {
                                crate::log!(
                                    "exclusive MMCSS registration failed: {error}"
                                )
                            },
                        );
                        let timer = Timer::new()?;
                        let device = endpoint(&id)?;
                        let client = client(&device)?;
                        let candidate = negotiate(&client, rate)?.ok_or_else(|| {
                            windows::core::Error::new(
                                AUDCLNT_E_UNSUPPORTED_FORMAT,
                                format!(
                                    "{} kHz の 2ch 形式に対応していません",
                                    rate as f64 / 1000.0
                                ),
                            )
                        })?;
                        let format = wave(candidate, rate);
                        let mut period = 0;
                        unsafe {
                            client.GetDevicePeriod(Some(&mut period), None)?;
                        }
                        period = period.max(1);
                        initialize_polled(period, |buffer, period| {
                            let result = unsafe {
                                client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, 0, buffer, period,
                                    std::ptr::addr_of!(format.Format), None)
                            };
                            if let Err(error) = &result {
                                if error.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                                    crate::log!("exclusive timer initialization: buffer size not aligned; using shared output");
                                }
                            }
                            result
                        })?;
                        let frames = unsafe { client.GetBufferSize()? };
                        let output: IAudioRenderClient = unsafe { client.GetService()? };
                        // Keep Stop and all endpoint COM releases under one owner on this thread.
                        let mut resources = StreamResources {
                            physical: PhysicalStart::new(request_id, stream_id),
                            resources: Some((client, output, device)),
                        };
                        let (client, output, _) = resources.resources.as_ref().unwrap();
                        let physical = &mut resources.physical;
                        let mut samples = vec![0.0; frames as usize * 2];
                        let mut converter = Converter::default();
                        let mut write = |available: u32| -> windows::core::Result<()> {
                            let ((), target) = render_to_device(&mut render, &mut samples[..available as usize * 2], |samples| {
                                let data = unsafe { output.GetBuffer(available)? };
                                let bytes = unsafe {
                                    std::slice::from_raw_parts_mut(
                                        data,
                                        samples.len() * candidate.encoding.bytes(),
                                    )
                                };
                                render_bytes(samples, &mut converter, candidate.encoding, bytes);
                                unsafe {
                                    output.ReleaseBuffer(available, 0)?;
                                }
                                Ok::<_, windows::core::Error>(())
                            })?;
                            written(target, available);
                            Ok(())
                        };
                        let mut opened = OpenedFormat::shared(rate, id, label);
                        opened.backend = BackendKind::WasapiExclusive;
                        opened.encoding = candidate.encoding.sample_encoding();
                        opened.device_buffer_duration = Duration::from_secs_f64(frames as f64 / rate as f64);
                        let wake_100ns = (period / 2).max(1);
                        let full_timeout = Duration::from_nanos(period.saturating_mul(200) as u64)
                            + Duration::from_millis(200);
                        let startup_deadline = startup_deadline(full_timeout, opened.device_buffer_duration);
                        let running = retire_after_render(|| render_loop(
                            frames,
                            full_timeout,
                            startup_deadline,
                            || unsafe { client.GetCurrentPadding() }.map_err(OpenError::from),
                            |available| write(available).map_err(OpenError::from),
                            || {
                                unsafe {
                                    client.Start()?;
                                }
                                let start_time = Instant::now();
                                physical.record(
                                    &[
                                        ("stream_id", crate::perf_value!(stream_id)),
                                        ("backend", crate::perf_value!("WasapiExclusive")),
                                        ("sample_rate", crate::perf_value!(rate)),
                                        ("period_100ns", crate::perf_value!(period)),
                                        ("buffer_frames", crate::perf_value!(frames)),
                                        ("wake_100ns", crate::perf_value!(wake_100ns)),
                                        ("mmcss", crate::perf_value!(mmcss.is_some())),
                                    ],
                                );
                                Ok(start_time)
                            },
                            |progress| {
                                let first_ms = progress.first_consumption.map(|duration| duration.as_secs_f64() * 1000.0);
                                let elapsed_ms = progress.elapsed.as_secs_f64() * 1000.0;
                                let longest_gap_ms = progress.longest_gap.as_secs_f64() * 1000.0;
                                super::super::event(
                                    "exclusive_started",
                                    request_id,
                                    &[
                                        ("stream_id", crate::perf_value!(stream_id)),
                                        ("first_consumption_ms", crate::perf_value!(first_ms)),
                                        ("startup_ms", crate::perf_value!(elapsed_ms)),
                                        ("first_frames", crate::perf_value!(progress.first_frames)),
                                        ("consumed_frames", crate::perf_value!(progress.consumed_frames)),
                                        ("longest_gap_ms", crate::perf_value!(longest_gap_ms)),
                                    ],
                                );
                                if progress.elapsed > Duration::from_millis(220) {
                                    crate::log!(
                                        "exclusive startup delayed: request_id={request_id}, first_consumption_ms={first_ms:?}, startup_ms={elapsed_ms:.1}, first_frames={}, consumed_frames={}, longest_gap_ms={longest_gap_ms:.1}",
                                        progress.first_frames, progress.consumed_frames,
                                    );
                                }
                                reply.ready(opened);
                            },
                            || timer.arm(wake_100ns).map_err(OpenError::from),
                            || wait_for_render(&worker_stop, timer.0, INFINITE).map_err(OpenError::from),
                            Instant::now,
                            |progress| {
                                let first_ms = progress.first_consumption.map(|duration| duration.as_secs_f64() * 1000.0);
                                crate::log!(
                                    "exclusive startup timeout: request_id={request_id}, first_consumption_ms={first_ms:?}, startup_ms={:.1}, first_frames={}, consumed_frames={}, longest_gap_ms={:.1}",
                                    progress.elapsed.as_secs_f64() * 1000.0, progress.first_frames,
                                    progress.consumed_frames, progress.longest_gap.as_secs_f64() * 1000.0,
                                );
                                start_timeout_error()
                            },
                            || windows::core::Error::new(AUDCLNT_E_DEVICE_INVALIDATED, "audio buffer remained full").into(),
                        ), || retired = Some(retire()));
                        running?;
                        Ok(())
                    })
                }));
            let error = match result {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error),
                Err(_) => Some("exclusive renderer panicked".into()),
            };
            if let Some(error) = error {
                reply.failed(error, |error| {
                    if let Some(source) = retired {
                        lost(source, error);
                    }
                });
            }
        })
        .map_err(|e| e.to_string())?;
    let stream = WasapiExclusive {
        stop,
        worker: Some(worker),
    };
    match ready.recv() {
        Ok(Ok(format)) => Ok((Box::new(stream), format)),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("exclusive renderer stopped before ready".into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_info_preserves_default_when_capability_query_fails() {
        for reason in ["client failed", "negotiate failed"] {
            let (info, logs) = crate::logger::capture_for_test(|| {
                super::device_info_with_rates(Some(44_100), || Err(reason.into()))
            });
            assert_eq!(info, (Some(44_100), Vec::new()));
            assert_eq!(
                logs,
                vec![
                    crate::safe_format!(
                        "audio exclusive rate capabilities query failed: {}",
                        reason.to_owned()
                    )
                    .into_string()
                ]
            );
        }
        assert_eq!(
            super::device_info_with_rates(Some(44_100), || Ok(vec![44_100, 48_000])),
            (Some(44_100), vec![44_100, 48_000])
        );
    }
    #[test]
    fn wave_formats_are_stereo_at_requested_rate_with_correct_valid_bits() {
        let chosen = choose_format(|candidate| {
            let format = wave(candidate, 96_000);
            // Copy packed fields before assertions, which borrow their operands.
            let (channels, rate, bits, align, size, tag) = (
                format.Format.nChannels,
                format.Format.nSamplesPerSec,
                format.Format.wBitsPerSample,
                format.Format.nBlockAlign,
                format.Format.cbSize,
                format.Format.wFormatTag,
            );
            let valid = unsafe { format.Samples.wValidBitsPerSample };
            assert_eq!(channels, 2);
            assert_eq!(rate, 96_000);
            assert_eq!(bits, candidate.encoding.bytes() as u16 * 8);
            assert_eq!(align, bits / 4);
            assert_eq!(size, if candidate.extensible { 22 } else { 0 });
            assert_eq!(tag, if candidate.extensible { 0xfffe } else { 1 });
            assert_eq!(
                valid,
                if candidate.encoding == Encoding::Int24In32 {
                    24
                } else {
                    bits
                }
            );
            false
        });
        assert!(chosen.is_none());
    }
    #[test]
    fn stop_event_releases_wait_without_device_event() {
        let stop = Arc::new(Event::new(true).unwrap());
        let signal = stop.clone();
        let worker = std::thread::spawn(move || {
            let audio = Event::new(false).unwrap();
            matches!(wait_for_render(&stop, audio.0, 1000).unwrap(), Wake::Stop)
        });
        unsafe {
            SetEvent(signal.0).unwrap();
        }
        assert!(worker.join().unwrap());
    }
    #[test]
    fn absent_device_event_has_a_bounded_timeout_and_stop_has_priority() {
        let stop = Event::new(true).unwrap();
        let audio = Event::new(false).unwrap();
        assert_eq!(
            wait_for_render(&stop, audio.0, 1).err().unwrap().code(),
            AUDCLNT_E_DEVICE_INVALIDATED
        );
        unsafe {
            SetEvent(stop.0).unwrap();
            SetEvent(audio.0).unwrap();
        }
        assert!(matches!(
            wait_for_render(&stop, audio.0, 0).unwrap(),
            Wake::Stop
        ));
    }
    #[test]
    fn high_resolution_timer_wakes_and_stop_interrupts_next_wait() {
        let stop = Event::new(true).unwrap();
        let timer = Timer::new().unwrap();
        timer.arm(1).unwrap();
        assert!(matches!(
            wait_for_render(&stop, timer.0, 1000).unwrap(),
            Wake::Audio
        ));
        timer.arm(10_000_000).unwrap();
        unsafe {
            SetEvent(stop.0).unwrap();
        }
        assert!(matches!(
            wait_for_render(&stop, timer.0, 0).unwrap(),
            Wake::Stop
        ));
    }

    #[test]
    #[ignore = "probe: requires a real WASAPI endpoint"]
    fn probe_exclusive_default_device_capabilities() {
        use cpal::traits::{DeviceTrait, HostTrait};
        let id = cpal::default_host()
            .default_output_device()
            .unwrap()
            .id()
            .unwrap();
        let (rate, rates) = device_info(&id.to_string()).unwrap();
        assert!(rate.is_some_and(|rate| rate > 0));
        assert!(!rates.is_empty());
    }
    #[test]
    #[ignore = "probe: takes a real WASAPI endpoint exclusively"]
    fn probe_exclusive_initial_write_and_stop() {
        use cpal::traits::{DeviceTrait, HostTrait};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let id = cpal::default_host()
            .default_output_device()
            .unwrap()
            .id()
            .unwrap()
            .to_string();
        let (rate, _) = device_info(&id).unwrap();
        let rate = rate.expect("device default rate");
        let writes = Arc::new(AtomicUsize::new(0));
        let count = writes.clone();
        let errors = Arc::new(std::sync::Mutex::new(Vec::new()));
        let lost = errors.clone();
        let (stream, format) = open(
            0,
            0,
            id,
            "probe".into(),
            rate,
            move |out| {
                out.fill(0.0);
                count.fetch_add(1, Ordering::AcqRel);
            },
            |_, _| {},
            || (),
            move |(), error| {
                lost.lock().unwrap().push(error);
            },
        )
        .unwrap();
        assert_eq!(format.backend, BackendKind::WasapiExclusive);
        assert!(writes.load(Ordering::Acquire) > 0);
        drop(stream);
        assert!(errors.lock().unwrap().is_empty());
    }
}
