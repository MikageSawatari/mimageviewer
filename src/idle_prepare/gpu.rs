//! Worker-only GPU conditions. The PDH query is created lazily at the first
//! eligible AI unit and remains on the same worker between samples.
use super::decision::{CONDITION_INTERVAL, GpuWait, Kind, KindSet, WaitReason};
use mimageviewer_safe_log::SafeText;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(5);
const UNAVAILABLE_AFTER: u8 = 3;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FailureSite {
    OpenQuery,
    AddEngineCounter,
    AddMemoryCounter,
    Collect,
    EngineSize,
    EngineData,
    MemorySize,
    MemoryData,
    Processes,
    NoUsableEngineRows,
    MemoryRowsMissing,
    MemoryValueInvalid,
    AutoTagAdapter,
}

impl FailureSite {
    fn log_word(self) -> &'static str {
        match self {
            Self::OpenQuery => "OpenQuery",
            Self::AddEngineCounter => "AddEngineCounter",
            Self::AddMemoryCounter => "AddMemoryCounter",
            Self::Collect => "Collect",
            Self::EngineSize => "EngineSize",
            Self::EngineData => "EngineData",
            Self::MemorySize => "MemorySize",
            Self::MemoryData => "MemoryData",
            Self::Processes => "Processes",
            Self::NoUsableEngineRows => "NoUsableEngineRows",
            Self::MemoryRowsMissing => "MemoryRowsMissing",
            Self::MemoryValueInvalid => "MemoryValueInvalid",
            Self::AutoTagAdapter => "AutoTagAdapter",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CounterFailure {
    pub(super) site: FailureSite,
    pub(super) code: u32,
}

#[derive(Clone, Copy, Default)]
struct FailureStreak {
    count: u64,
    last: Option<CounterFailure>,
}
impl FailureStreak {
    fn failed(&mut self, kind: Kind, failure: CounterFailure) -> Option<SafeText> {
        let previous = self.count;
        self.count = self.count.saturating_add(1);
        let changed = self.last.replace(failure) != Some(failure);
        let threshold = u64::from(UNAVAILABLE_AFTER);
        (changed || previous < threshold && self.count == threshold).then(|| {
            crate::safe_format!(
                "idle_prepare: GPU counters failed for {kind:?} at {} 0x{:08X} ({} in a row)",
                failure.site.log_word(),
                failure.code,
                self.count
            )
        })
    }

    fn recovered(&mut self, kind: Kind) -> Option<SafeText> {
        let count = std::mem::take(self).count;
        (count != 0).then(|| {
            crate::safe_format!("idle_prepare: GPU counters recovered for {kind:?} after {count}")
        })
    }

    fn reason(self) -> WaitReason {
        if self.count >= u64::from(UNAVAILABLE_AFTER) {
            WaitReason::GpuUnavailable
        } else {
            WaitReason::GpuMeasuring
        }
    }
}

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
    Unavailable(CounterFailure),
    UnavailableExceptAutoTag(CounterFailure),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MemoryByKind {
    free: [Option<u64>; Kind::PRIORITY.len()],
    unavailable: [Option<CounterFailure>; Kind::PRIORITY.len()],
    bypass: KindSet,
}
impl MemoryByKind {
    fn new() -> Self {
        Self {
            free: [None; Kind::PRIORITY.len()],
            unavailable: [None; Kind::PRIORITY.len()],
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

    fn record(&mut self, kind: Kind, value: Result<u64, CounterFailure>) {
        let index = kind as usize - 1;
        match value {
            Ok(free) => self.free[index] = Some(free),
            Err(failure) => self.unavailable[index] = Some(failure),
        }
    }
}

pub(super) trait Counters: Send {
    fn sample(&mut self, caption: Option<&crate::ai::vlm_worker::Adapter>) -> Sample;
}

pub(super) struct GpuGate {
    counters: Box<dyn Counters>,
    last: Option<(Instant, Sample)>,
    low: u8,
    failures: [FailureStreak; Kind::PRIORITY.len()],
    caption_luid: Option<String>,
}
impl GpuGate {
    pub(super) fn new(counters: Box<dyn Counters>) -> Self {
        Self {
            counters,
            last: None,
            low: 0,
            failures: [FailureStreak::default(); Kind::PRIORITY.len()],
            caption_luid: None,
        }
    }
    pub(super) fn interrupt(&mut self) {
        self.low = 0;
    }
    fn record_sample(&mut self, sample: Sample) {
        for kind in [Kind::AutoTag, Kind::Caption] {
            let index = kind as usize - 1;
            let streak = &mut self.failures[index];
            let message = match sample {
                Sample::Unavailable(failure) | Sample::UnavailableExceptAutoTag(failure) => {
                    streak.failed(kind, failure)
                }
                Sample::Valid { memory, .. } => {
                    if let Some(failure) = memory.unavailable[index] {
                        streak.failed(kind, failure)
                    } else if memory.free[index].is_some() {
                        streak.recovered(kind)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(message) = message {
                crate::logger::write(message);
            }
        }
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
            Sample::Unavailable(_) | Sample::UnavailableExceptAutoTag(_) => {
                if matches!(sample, Sample::UnavailableExceptAutoTag(_)) {
                    result.bypass = result.bypass.union(KindSet::one(Kind::AutoTag));
                }
                // The common deadline is the earliest one; individual kinds may
                // have different failure streaks and later deadlines.
                let mut common = WaitReason::GpuUnavailable;
                for kind in [Kind::AutoTag, Kind::Caption] {
                    let reason = self.failures[kind as usize - 1].reason();
                    if !result.bypass.contains(kind) && reason == WaitReason::GpuMeasuring {
                        common = WaitReason::GpuMeasuring;
                    }
                    let until = at + sample_interval(&reason);
                    result.wait_for_kind(kind, reason, until);
                }
                Some(common)
            }
            Sample::Valid {
                utilization,
                video_decode_busy,
                memory,
            } => {
                result.bypass = result.bypass.union(memory.bypass);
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
                    for kind in [Kind::AutoTag, Kind::Caption] {
                        let index = kind as usize - 1;
                        if memory.unavailable[index].is_some() && Some(kind) != retained {
                            let reason = self.failures[index].reason();
                            let until = at + sample_interval(&reason);
                            result.wait_for_kind(kind, reason, until);
                        }
                    }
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
            self.failures[Kind::Caption as usize - 1] = FailureStreak::default();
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
        self.record_sample(sample);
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
                        && memory.unavailable[kind as usize - 1].is_none()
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
    rows: &[(String, Result<f64, u32>)],
    excluded: &HashSet<u32>,
) -> Result<(f64, bool), u32> {
    let mut engines = HashMap::<Engine, f64>::new();
    let mut decode_engines = HashMap::<Engine, f64>::new();
    let mut saw_external = false;
    let mut valid = false;
    let mut first_invalid = None;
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
        let value = match *value {
            Ok(value) if value.is_finite() && value >= 0.0 => value,
            Err(code) => {
                first_invalid.get_or_insert(code);
                continue;
            }
            Ok(_) => {
                first_invalid.get_or_insert(0);
                continue;
            }
        };
        valid = true;
        let engine = (luid, phys, eng);
        *engines.entry(engine).or_default() += value;
        if video_decode_engine(&parts) {
            *decode_engines.entry(engine).or_default() += value;
        }
    }
    if valid || !saw_external {
        Ok((
            engines.values().copied().fold(0.0, f64::max),
            decode_engines
                .values()
                .any(|value| *value >= VIDEO_DECODE_BUSY),
        ))
    } else {
        Err(first_invalid.unwrap_or(0))
    }
}
fn memory_rows(
    rows: &[(String, Result<u64, u32>)],
    selected: Luid,
    total: u64,
) -> Result<u64, CounterFailure> {
    let invalid = CounterFailure {
        site: FailureSite::MemoryValueInvalid,
        code: 0,
    };
    let mut used = 0u64;
    let mut found = false;
    for (name, value) in rows {
        let parts: Vec<_> = name.split('_').collect();
        if adapter(&parts).ok_or(invalid)? == selected {
            used =
                used.saturating_add((*value).map_err(|code| CounterFailure { code, ..invalid })?);
            found = true;
        }
    }
    if found {
        Ok(total.saturating_sub(used))
    } else {
        Err(CounterFailure {
            site: FailureSite::MemoryRowsMissing,
            code: 0,
        })
    }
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
            let unavailable = |failure| {
                if no_adapter {
                    Sample::UnavailableExceptAutoTag(failure)
                } else {
                    Sample::Unavailable(failure)
                }
            };
            if self.query.is_none() {
                match native::Query::open() {
                    Ok(query) => self.query = Some(query),
                    Err(failure) => return unavailable(failure),
                }
            }
            let (util, mem) = match self.query.as_mut().unwrap().collect() {
                Ok(sample) => sample,
                Err(failure) => return unavailable(failure),
            };
            let Some(util) = util else {
                return if no_adapter {
                    Sample::WarmingExceptAutoTag
                } else {
                    Sample::Warming
                };
            };
            let processes = match native::processes() {
                Ok(processes) => processes,
                Err(failure) => return unavailable(failure),
            };
            let excluded = descendants(std::process::id(), &processes);
            let (utilization, video_decode_busy) = match utilization_rows(&util, &excluded) {
                Ok(value) => value,
                Err(code) => {
                    return unavailable(CounterFailure {
                        site: FailureSite::NoUsableEngineRows,
                        code,
                    });
                }
            };
            let mut memory = MemoryByKind::new();
            match tag_adapter {
                Ok(Some((selected, total))) => {
                    memory.record(Kind::AutoTag, memory_rows(&mem, selected, total))
                }
                Ok(None) => {}
                Err(()) => memory.record(
                    Kind::AutoTag,
                    Err(CounterFailure {
                        site: FailureSite::AutoTagAdapter,
                        code: 0,
                    }),
                ),
            }
            if let Some(gpu) = caption {
                let selected = gpu.luid.split_once(':').and_then(|(high, low)| {
                    Some((
                        u32::from_str_radix(low, 16).ok()?,
                        u32::from_str_radix(high, 16).ok()? as i32,
                    ))
                });
                memory.record(
                    Kind::Caption,
                    selected
                        .ok_or(CounterFailure {
                            site: FailureSite::MemoryValueInvalid,
                            code: 0,
                        })
                        .and_then(|selected| memory_rows(&mem, selected, gpu.dedicated_bytes)),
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
            Sample::Unavailable(CounterFailure {
                site: FailureSite::OpenQuery,
                code: 0,
            })
        }
    }
}

#[cfg(windows)]
mod native {
    use super::{CounterFailure, FailureSite};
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
        pub(super) fn open() -> Result<Self, CounterFailure> {
            unsafe {
                let mut handle = PDH_HQUERY::default();
                let status = PdhOpenQueryW(PCWSTR::null(), 0, &mut handle);
                if status != 0 {
                    return Err(CounterFailure {
                        site: FailureSite::OpenQuery,
                        code: status,
                    });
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
                let status =
                    PdhAddEnglishCounterW(handle, PCWSTR(engine.as_ptr()), 0, &mut query.engine);
                if status != 0 {
                    return Err(CounterFailure {
                        site: FailureSite::AddEngineCounter,
                        code: status,
                    });
                }
                let status =
                    PdhAddEnglishCounterW(handle, PCWSTR(memory.as_ptr()), 0, &mut query.memory);
                if status != 0 {
                    return Err(CounterFailure {
                        site: FailureSite::AddMemoryCounter,
                        code: status,
                    });
                }
                Ok(query)
            }
        }
        pub(super) fn collect(
            &mut self,
        ) -> Result<
            (
                Option<Vec<(String, Result<f64, u32>)>>,
                Vec<(String, Result<u64, u32>)>,
            ),
            CounterFailure,
        > {
            unsafe {
                let status = PdhCollectQueryData(self.handle);
                if status != 0 {
                    return Err(CounterFailure {
                        site: FailureSite::Collect,
                        code: status,
                    });
                }
                if !std::mem::replace(&mut self.collected, true) {
                    return Ok((None, Vec::new()));
                }
                let engine = read(
                    self.engine,
                    PDH_FMT_DOUBLE,
                    FailureSite::EngineSize,
                    FailureSite::EngineData,
                    |item| Ok(item.FmtValue.Anonymous.doubleValue),
                )?;
                let memory = read(
                    self.memory,
                    PDH_FMT_LARGE,
                    FailureSite::MemorySize,
                    FailureSite::MemoryData,
                    |item| u64::try_from(item.FmtValue.Anonymous.largeValue).map_err(|_| 0),
                )?;
                Ok((Some(engine), memory))
            }
        }
    }
    unsafe fn read<T>(
        counter: PDH_HCOUNTER,
        format: PDH_FMT,
        size_site: FailureSite,
        data_site: FailureSite,
        value: impl Fn(&PDH_FMT_COUNTERVALUE_ITEM_W) -> Result<T, u32>,
    ) -> Result<Vec<(String, Result<T, u32>)>, CounterFailure> {
        unsafe {
            let mut bytes = 0;
            let mut count = 0;
            let status =
                PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, None);
            if status == 0 && count == 0 {
                return Ok(Vec::new());
            }
            if status != PDH_MORE_DATA || bytes == 0 || count == 0 {
                return Err(CounterFailure {
                    site: size_site,
                    code: status,
                });
            }
            // Use an aligned allocation for the item array and its inline strings.
            let mut buffer = Vec::<std::mem::MaybeUninit<PDH_FMT_COUNTERVALUE_ITEM_W>>::new();
            buffer.resize_with(
                (bytes as usize).div_ceil(std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
                std::mem::MaybeUninit::uninit,
            );
            let ptr = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let status =
                PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, Some(ptr));
            if status != 0 {
                return Err(CounterFailure {
                    site: data_site,
                    code: status,
                });
            }
            let items = std::slice::from_raw_parts(ptr, count as usize);
            let mut result = Vec::with_capacity(items.len());
            for item in items {
                let valid = item.FmtValue.CStatus == PDH_CSTATUS_VALID_DATA
                    || item.FmtValue.CStatus == PDH_CSTATUS_NEW_DATA;
                result.push((
                    item.szName.to_string().map_err(|_| CounterFailure {
                        site: data_site,
                        code: 0,
                    })?,
                    if valid {
                        value(item)
                    } else {
                        Err(item.FmtValue.CStatus)
                    },
                ));
            }
            Ok(result)
        }
    }

    pub(super) fn processes() -> Result<Vec<(u32, u32)>, CounterFailure> {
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
                return Err(CounterFailure {
                    site: FailureSite::Processes,
                    code: GetLastError(),
                });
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
            let status = GetLastError();
            if status == ERROR_NO_MORE_FILES && !rows.is_empty() {
                Ok(rows)
            } else {
                Err(CounterFailure {
                    site: FailureSite::Processes,
                    code: status,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests;
