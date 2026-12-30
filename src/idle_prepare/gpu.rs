//! Worker-only GPU conditions. The PDH query is created lazily at the first
//! eligible AI unit and remains on the same worker between samples.
use super::decision::{CONDITION_INTERVAL, GpuWait, Kind, KindSet, WaitReason};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(5);
// RTX 4060 Ti measurement: mIV and children used 199-243 MB idle,
// 1262 MB at tagger peak (~1.0 GB increase).
const AUTO_TAG_MODEL_BYTES: u64 = 3 * 1024 * 1024 * 1024 / 2;
// Same measurement: 4564 MB at caption peak (~4.2 GB increase).
const CAPTION_MODEL_BYTES: u64 = 9 * 1024 * 1024 * 1024 / 2;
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
    WarmingExceptAutoTag,
    Valid {
        utilization: f64,
        video_decode_busy: bool,
        memory: MemoryByKind,
    },
    Unavailable,
    UnavailableExceptAutoTag,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MemoryByKind {
    free: [Option<u64>; Kind::PRIORITY.len()],
    unavailable: KindSet,
    bypass: KindSet,
}
impl MemoryByKind {
    fn new() -> Self {
        Self {
            free: [None; Kind::PRIORITY.len()],
            unavailable: KindSet::empty(),
            bypass: KindSet::empty(),
        }
    }
    #[cfg(test)]
    pub(super) fn auto_tag(free: u64) -> Self {
        let mut result = Self::new();
        result.free[Kind::AutoTag as usize - 1] = Some(free);
        result
    }
    #[cfg(test)]
    pub(super) fn with_caption(mut self, free: u64) -> Self {
        self.free[Kind::Caption as usize - 1] = Some(free);
        self
    }
    fn insufficient(self) -> KindSet {
        Kind::PRIORITY
            .iter()
            .copied()
            .filter(|&kind| {
                let required = match kind {
                    Kind::Thumbnail => return false,
                    Kind::AutoTag => AUTO_TAG_MODEL_BYTES + RESERVE_BYTES,
                    Kind::Caption => CAPTION_MODEL_BYTES + RESERVE_BYTES,
                };
                self.free[kind as usize - 1].is_some_and(|free| free < required)
            })
            .fold(KindSet::empty(), |set, kind| set.union(KindSet::one(kind)))
    }
}

pub(super) trait Counters: Send {
    fn sample(&mut self, caption: Option<&crate::ai::vlm_worker::Adapter>) -> Sample;
}

pub(super) struct GpuGate {
    counters: Box<dyn Counters>,
    last: Option<(Instant, Sample)>,
    low: u8,
    caption_luid: Option<String>,
}
impl GpuGate {
    pub(super) fn new(counters: Box<dyn Counters>) -> Self {
        Self {
            counters,
            last: None,
            low: 0,
            caption_luid: None,
        }
    }
    pub(super) fn interrupt(&mut self) {
        self.low = 0;
    }
    fn waits(&self, at: Instant, sample: Sample, retained: Option<Kind>, cpu: bool) -> GpuWait {
        let mut result = GpuWait::default();
        if cpu {
            result.bypass = KindSet::one(Kind::AutoTag);
        }
        let common = match sample {
            Sample::NoAdapter => {
                result.bypass = result.bypass.union(KindSet::one(Kind::AutoTag));
                None
            }
            Sample::Warming => Some(WaitReason::GpuMeasuring),
            Sample::WarmingExceptAutoTag => {
                result.bypass = result.bypass.union(KindSet::one(Kind::AutoTag));
                Some(WaitReason::GpuMeasuring)
            }
            Sample::Unavailable => Some(WaitReason::GpuUnavailable),
            Sample::UnavailableExceptAutoTag => {
                result.bypass = result.bypass.union(KindSet::one(Kind::AutoTag));
                Some(WaitReason::GpuUnavailable)
            }
            Sample::Valid {
                utilization,
                video_decode_busy,
                memory,
            } => {
                result.bypass = result.bypass.union(memory.bypass);
                for kind in memory
                    .unavailable
                    .iter()
                    .filter(|kind| Some(*kind) != retained)
                {
                    result.wait_for_kind(kind, WaitReason::GpuUnavailable, at + CONDITION_INTERVAL);
                }
                if video_decode_busy
                    || utilization
                        >= if retained.is_some() {
                            STOP_AT
                        } else {
                            START_BELOW
                        }
                {
                    Some(WaitReason::GpuBusy)
                } else {
                    for kind in memory
                        .insufficient()
                        .iter()
                        .filter(|kind| Some(*kind) != retained)
                    {
                        result.wait_for_kind(kind, WaitReason::GpuMemory, at + CONDITION_INTERVAL);
                    }
                    (retained.is_none() && self.low < 2).then_some(WaitReason::GpuMeasuring)
                }
            }
        };
        result.common = common.map(|reason| {
            let until = at + sample_interval(&reason);
            (reason, until)
        });
        result
    }
    #[cfg(test)]
    pub(super) fn check(&mut self, now: Instant, running: bool, cpu: bool) -> GpuWait {
        self.check_for(
            now,
            running.then_some(Kind::AutoTag),
            cpu,
            KindSet::one(Kind::AutoTag),
            None,
        )
    }
    pub(super) fn check_for(
        &mut self,
        now: Instant,
        retained: Option<Kind>,
        cpu: bool,
        active: KindSet,
        caption: Option<&crate::ai::vlm_worker::Adapter>,
    ) -> GpuWait {
        if cpu && !active.contains(Kind::Caption) {
            return GpuWait {
                bypass: KindSet::one(Kind::AutoTag),
                ..GpuWait::default()
            };
        }
        if self.caption_luid.as_deref() != caption.map(|gpu| gpu.luid.as_str()) {
            // An adapter change must not count two PDH samples less than five
            // seconds apart. Until the next sample the newly selected adapter
            // does not have a usable memory reading.
            if let Some((at, sample)) = self.last {
                let mut waits = self.waits(at, sample, retained, cpu);
                let earliest = waits
                    .common
                    .as_ref()
                    .map_or(at + SAMPLE_INTERVAL, |(_, until)| *until)
                    .max(at + SAMPLE_INTERVAL);
                if now < earliest {
                    if caption.is_some() && earliest == at + SAMPLE_INTERVAL {
                        waits.wait_for_kind(Kind::Caption, WaitReason::GpuMeasuring, earliest);
                    }
                    return waits;
                }
                if now > at + CONDITION_INTERVAL {
                    self.low = 0;
                }
            }
            self.last = None;
            self.caption_luid = caption.map(|gpu| gpu.luid.clone());
        }
        if let Some((at, sample)) = self.last {
            // Retain the streak across other kinds only within one condition interval.
            if now > at + CONDITION_INTERVAL {
                self.low = 0;
            }
            let waits = self.waits(at, sample, retained, cpu);
            let next = Kind::PRIORITY
                .iter()
                .copied()
                .filter(|&kind| {
                    kind.is_ai() && active.contains(kind) && !(cpu && kind == Kind::AutoTag)
                })
                .map(|kind| {
                    waits
                        .for_kind(kind)
                        .map_or(at + SAMPLE_INTERVAL, |(_, until)| until)
                })
                .min()
                .unwrap_or(at + SAMPLE_INTERVAL);
            if now < next {
                return waits;
            }
        }
        let sample = self.counters.sample(caption);
        self.last = Some((now, sample));
        // Preserve the existing warm-up after a memory wait when no AI kind
        // has enough memory. Otherwise the low-utilization streak is shared.
        let low_enough = match sample {
            Sample::Valid {
                utilization,
                video_decode_busy: false,
                memory,
            } if utilization < START_BELOW => {
                let insufficient = memory.insufficient();
                Kind::PRIORITY.iter().copied().any(|kind| {
                    kind.is_ai()
                        && active.contains(kind)
                        && !insufficient.contains(kind)
                        && !memory.unavailable.contains(kind)
                        && !memory.bypass.contains(kind)
                        && !(cpu && kind == Kind::AutoTag)
                })
            }
            _ => false,
        };
        if low_enough {
            self.low = (self.low + 1).min(2);
        } else {
            self.low = 0;
        }
        self.waits(now, sample, retained, cpu)
    }
}

fn sample_interval(reason: &WaitReason) -> Duration {
    match reason {
        WaitReason::GpuBusy | WaitReason::GpuUnavailable => CONDITION_INTERVAL,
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
    fn sample(&mut self, caption: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
        #[cfg(windows)]
        {
            let tag_adapter = crate::ai::runtime::directml::selected_adapter_for_pressure();
            let no_adapter = matches!(tag_adapter, Ok(None));
            if no_adapter && caption.is_none() {
                return Sample::NoAdapter;
            }
            let unavailable = if no_adapter {
                Sample::UnavailableExceptAutoTag
            } else {
                Sample::Unavailable
            };
            if self.query.is_none() {
                self.query = native::Query::open();
                if self.query.is_none() {
                    return unavailable;
                }
            }
            let Some((util, mem)) = self.query.as_mut().unwrap().collect() else {
                return unavailable;
            };
            let Some(util) = util else {
                return if no_adapter {
                    Sample::WarmingExceptAutoTag
                } else {
                    Sample::Warming
                };
            };
            let Some(processes) = native::processes() else {
                return unavailable;
            };
            let excluded = descendants(std::process::id(), &processes);
            let Some((utilization, video_decode_busy)) = utilization_rows(&util, &excluded) else {
                return unavailable;
            };
            let mut memory = MemoryByKind::new();
            let mut record = |kind: Kind, value: Option<u64>| {
                if let Some(value) = value {
                    memory.free[kind as usize - 1] = Some(value);
                } else {
                    memory.unavailable = memory.unavailable.union(KindSet::one(kind));
                }
            };
            match tag_adapter {
                Ok(Some((selected, total))) => {
                    record(Kind::AutoTag, memory_rows(&mem, selected, total))
                }
                Ok(None) => {}
                Err(()) => record(Kind::AutoTag, None),
            }
            if let Some(gpu) = caption {
                let selected = gpu.luid.split_once(':').and_then(|(high, low)| {
                    Some((
                        u32::from_str_radix(low, 16).ok()?,
                        u32::from_str_radix(high, 16).ok()? as i32,
                    ))
                });
                record(
                    Kind::Caption,
                    selected.and_then(|selected| memory_rows(&mem, selected, gpu.dedicated_bytes)),
                );
            }
            if matches!(tag_adapter, Ok(None)) {
                memory.bypass = KindSet::one(Kind::AutoTag);
            }
            Sample::Valid {
                utilization,
                video_decode_busy,
                memory,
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
