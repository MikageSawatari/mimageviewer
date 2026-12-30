//! Worker-only GPU conditions. The PDH query is created lazily at the first
//! eligible AI unit and remains on the same worker between samples.
use super::decision::{CONDITION_INTERVAL, WaitReason};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(5);
// Provisional until the tagger's actual peak is measured.
const MODEL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const RESERVE_BYTES: u64 = 1024 * 1024 * 1024;
const START_BELOW: f64 = 20.0;
const VIDEO_DECODE_BUSY: f64 = 0.5;
const STOP_AT: f64 = 30.0;

type Luid = (u32, i32);
type Engine = (Luid, u32, u32);

#[derive(Clone, Copy, Debug)]
pub(super) enum Sample {
    NoAdapter,
    Warming,
    Valid {
        utilization: f64,
        video_decode_busy: bool,
        free_bytes: u64,
    },
    Unavailable,
}

pub(super) trait Counters: Send {
    fn sample(&mut self) -> Sample;
}

pub(super) struct GpuGate {
    counters: Box<dyn Counters>,
    last: Option<(Instant, Sample)>,
    low: u8,
}
impl GpuGate {
    pub(super) fn new(counters: Box<dyn Counters>) -> Self {
        Self {
            counters,
            last: None,
            low: 0,
        }
    }
    pub(super) fn interrupt(&mut self) {
        self.low = 0;
    }
    fn wait(&self, sample: Sample, running: bool) -> Option<WaitReason> {
        match sample {
            Sample::NoAdapter => None,
            Sample::Warming => Some(WaitReason::GpuMeasuring),
            Sample::Unavailable => Some(WaitReason::GpuUnavailable),
            Sample::Valid {
                utilization,
                video_decode_busy,
                free_bytes,
            } => {
                if video_decode_busy || utilization >= if running { STOP_AT } else { START_BELOW } {
                    Some(WaitReason::GpuBusy)
                } else if !running && free_bytes < MODEL_BYTES + RESERVE_BYTES {
                    Some(WaitReason::GpuMemory)
                } else if !running && self.low < 2 {
                    Some(WaitReason::GpuMeasuring)
                } else {
                    None
                }
            }
        }
    }
    pub(super) fn check(
        &mut self,
        now: Instant,
        running: bool,
        cpu: bool,
    ) -> Option<(WaitReason, Instant)> {
        if cpu {
            return None;
        }
        if let Some((at, sample)) = self.last {
            // A long interval spent on other work cannot confirm continuous
            // low utilization using an old sample and the interval average.
            if now > at + CONDITION_INTERVAL {
                self.low = 0;
            }
            let reason = self.wait(sample, running);
            let interval = sample_interval(reason.as_ref());
            if now < at + interval {
                return reason.map(|reason| (reason, at + interval));
            }
        }
        let sample = self.counters.sample();
        self.last = Some((now, sample));
        if matches!(sample, Sample::Valid { utilization, video_decode_busy: false, free_bytes } if utilization < START_BELOW && free_bytes >= MODEL_BYTES + RESERVE_BYTES)
        {
            self.low = (self.low + 1).min(2);
        } else {
            self.low = 0;
        }
        let reason = self.wait(sample, running)?;
        Some((reason.clone(), now + sample_interval(Some(&reason))))
    }
}
fn sample_interval(reason: Option<&WaitReason>) -> Duration {
    match reason {
        Some(WaitReason::GpuBusy | WaitReason::GpuMemory | WaitReason::GpuUnavailable) => {
            CONDITION_INTERVAL
        }
        _ => SAMPLE_INTERVAL,
    }
}

fn descendants(root: u32, rows: &[(u32, u32)]) -> HashSet<u32> {
    let mut result = HashSet::from([root]);
    loop {
        let old = result.len();
        for &(pid, parent) in rows {
            if result.contains(&parent) {
                result.insert(pid);
            }
        }
        if result.len() == old {
            return result;
        }
    }
}

fn field<'a>(parts: &'a [&str], name: &str) -> Option<&'a str> {
    parts
        .windows(2)
        .find(|pair| pair[0].eq_ignore_ascii_case(name))
        .map(|pair| pair[1])
}
fn hex(value: &str) -> Option<u32> {
    u32::from_str_radix(
        value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix("0X"))?,
        16,
    )
    .ok()
}
fn adapter(parts: &[&str]) -> Option<Luid> {
    let index = parts
        .iter()
        .position(|part| part.eq_ignore_ascii_case("luid"))?;
    // PDH names encode high DWORD followed by low DWORD.
    Some((
        hex(parts.get(index + 2)?)?,
        hex(parts.get(index + 1)?)? as i32,
    ))
}
fn video_decode_engine(parts: &[&str]) -> bool {
    let Some(index) = parts
        .iter()
        .position(|part| part.eq_ignore_ascii_case("engtype"))
    else {
        return false;
    };
    let kind: String = parts[index + 1..]
        .iter()
        .flat_map(|part| part.chars())
        .filter(|ch| !ch.is_whitespace())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    kind == "videodecode"
        || kind.strip_prefix("videocodec").is_some_and(|suffix| {
            suffix
                .trim_start_matches('#')
                .chars()
                .all(|ch| ch.is_ascii_digit())
        })
}

fn utilization_rows(
    rows: &[(String, Option<f64>)],
    excluded: &HashSet<u32>,
) -> Option<(f64, bool)> {
    let mut engines = HashMap::<Engine, f64>::new();
    let mut decode_engines = HashMap::<Engine, f64>::new();
    let mut saw_external = false;
    let mut valid = false;
    for (name, value) in rows {
        let parts: Vec<_> = name.split('_').collect();
        let pid = field(&parts, "pid").and_then(|pid| pid.parse::<u32>().ok());
        if pid.is_some_and(|pid| excluded.contains(&pid)) {
            continue;
        }
        saw_external = true;
        if pid.is_none() {
            continue;
        }
        let Some(luid) = adapter(&parts) else {
            continue;
        };
        let Some(phys) = field(&parts, "phys").and_then(|phys| phys.parse::<u32>().ok()) else {
            continue;
        };
        let Some(eng) = field(&parts, "eng").and_then(|eng| eng.parse::<u32>().ok()) else {
            continue;
        };
        let Some(value) = *value else {
            continue;
        };
        if !value.is_finite() || value < 0.0 {
            continue;
        }
        valid = true;
        let engine = (luid, phys, eng);
        *engines.entry(engine).or_default() += value;
        if video_decode_engine(&parts) {
            *decode_engines.entry(engine).or_default() += value;
        }
    }
    (valid || !saw_external).then(|| {
        (
            engines.values().copied().fold(0.0, f64::max),
            decode_engines
                .values()
                .any(|value| *value >= VIDEO_DECODE_BUSY),
        )
    })
}
fn memory_rows(rows: &[(String, Option<u64>)], selected: Luid, total: u64) -> Option<u64> {
    let mut used = 0u64;
    let mut found = false;
    for (name, value) in rows {
        let parts: Vec<_> = name.split('_').collect();
        if adapter(&parts)? == selected {
            used = used.saturating_add((*value)?);
            found = true;
        }
    }
    found.then(|| total.saturating_sub(used))
}

#[derive(Default)]
pub(super) struct NativeCounters {
    #[cfg(windows)]
    query: Option<native::Query>,
}
impl Counters for NativeCounters {
    fn sample(&mut self) -> Sample {
        #[cfg(windows)]
        {
            let (selected, total) =
                match crate::ai::runtime::directml::selected_adapter_for_pressure() {
                    Ok(Some(adapter)) => adapter,
                    Ok(None) => return Sample::NoAdapter,
                    Err(()) => return Sample::Unavailable,
                };
            if self.query.is_none() {
                self.query = native::Query::open();
                if self.query.is_none() {
                    return Sample::Unavailable;
                }
            }
            let Some((util, mem)) = self.query.as_mut().unwrap().collect() else {
                return Sample::Unavailable;
            };
            let Some(util) = util else {
                return Sample::Warming;
            };
            let Some(processes) = native::processes() else {
                return Sample::Unavailable;
            };
            let excluded = descendants(std::process::id(), &processes);
            match (
                utilization_rows(&util, &excluded),
                memory_rows(&mem, selected, total),
            ) {
                (Some((utilization, video_decode_busy)), Some(free_bytes)) => Sample::Valid {
                    utilization,
                    video_decode_busy,
                    free_bytes,
                },
                _ => Sample::Unavailable,
            }
        }
        #[cfg(not(windows))]
        {
            Sample::Unavailable
        }
    }
}

#[cfg(windows)]
mod native {
    use windows::Win32::System::Performance::*;
    use windows::core::PCWSTR;

    pub(super) struct Query {
        handle: PDH_HQUERY,
        engine: PDH_HCOUNTER,
        memory: PDH_HCOUNTER,
        collected: bool,
    }
    // The handles are exclusively owned; the first PDH call occurs on the
    // owner worker, and no collection or close can overlap another call.
    unsafe impl Send for Query {}
    impl Drop for Query {
        fn drop(&mut self) {
            unsafe {
                let _ = PdhCloseQuery(self.handle);
            }
        }
    }
    impl Query {
        pub(super) fn open() -> Option<Self> {
            unsafe {
                let mut handle = PDH_HQUERY::default();
                if PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) != 0 {
                    return None;
                }
                let mut query = Self {
                    handle,
                    engine: PDH_HCOUNTER::default(),
                    memory: PDH_HCOUNTER::default(),
                    collected: false,
                };
                let engine: Vec<u16> = r"\GPU Engine(*)\Utilization Percentage"
                    .encode_utf16()
                    .chain([0])
                    .collect();
                let memory: Vec<u16> = r"\GPU Adapter Memory(*)\Dedicated Usage"
                    .encode_utf16()
                    .chain([0])
                    .collect();
                if PdhAddEnglishCounterW(handle, PCWSTR(engine.as_ptr()), 0, &mut query.engine) != 0
                    || PdhAddEnglishCounterW(handle, PCWSTR(memory.as_ptr()), 0, &mut query.memory)
                        != 0
                {
                    return None;
                }
                Some(query)
            }
        }
        pub(super) fn collect(
            &mut self,
        ) -> Option<(
            Option<Vec<(String, Option<f64>)>>,
            Vec<(String, Option<u64>)>,
        )> {
            unsafe {
                if PdhCollectQueryData(self.handle) != 0 {
                    return None;
                }
                if !std::mem::replace(&mut self.collected, true) {
                    return Some((None, Vec::new()));
                }
                let engine = read(self.engine, PDH_FMT_DOUBLE, |item| {
                    Some(item.FmtValue.Anonymous.doubleValue)
                })?;
                let memory = read(self.memory, PDH_FMT_LARGE, |item| {
                    u64::try_from(item.FmtValue.Anonymous.largeValue).ok()
                })?;
                Some((Some(engine), memory))
            }
        }
    }
    unsafe fn read<T>(
        counter: PDH_HCOUNTER,
        format: PDH_FMT,
        value: impl Fn(&PDH_FMT_COUNTERVALUE_ITEM_W) -> Option<T>,
    ) -> Option<Vec<(String, Option<T>)>> {
        unsafe {
            let mut bytes = 0;
            let mut count = 0;
            let status =
                PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, None);
            if status == 0 && count == 0 {
                return Some(Vec::new());
            }
            if status != PDH_MORE_DATA || bytes == 0 || count == 0 {
                return None;
            }
            // Use an aligned allocation for the item array and its inline strings.
            let mut buffer = Vec::<std::mem::MaybeUninit<PDH_FMT_COUNTERVALUE_ITEM_W>>::new();
            buffer.resize_with(
                (bytes as usize).div_ceil(std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
                std::mem::MaybeUninit::uninit,
            );
            let ptr = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, Some(ptr)) != 0
            {
                return None;
            }
            let items = std::slice::from_raw_parts(ptr, count as usize);
            let mut result = Vec::with_capacity(items.len());
            for item in items {
                let valid = item.FmtValue.CStatus == PDH_CSTATUS_VALID_DATA
                    || item.FmtValue.CStatus == PDH_CSTATUS_NEW_DATA;
                result.push((
                    item.szName.to_string().ok()?,
                    if valid { value(item) } else { None },
                ));
            }
            Some(result)
        }
    }

    pub(super) fn processes() -> Option<Vec<(u32, u32)>> {
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_NO_MORE_FILES, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        struct Snapshot(HANDLE);
        impl Drop for Snapshot {
            fn drop(&mut self) {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
        unsafe {
            let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let handle = Snapshot(handle);
            let mut row: PROCESSENTRY32W = std::mem::zeroed();
            row.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut next = Process32FirstW(handle.0, &mut row);
            let mut rows = Vec::new();
            while next != 0 {
                rows.push((row.th32ProcessID, row.th32ParentProcessID));
                next = Process32NextW(handle.0, &mut row);
            }
            (GetLastError() == ERROR_NO_MORE_FILES && !rows.is_empty()).then_some(rows)
        }
    }
}

#[cfg(test)]
mod tests;
