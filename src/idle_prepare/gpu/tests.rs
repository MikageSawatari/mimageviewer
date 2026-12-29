use super::*;
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct FakeCounters {
    rows: VecDeque<Sample>,
    reads: Arc<AtomicUsize>,
}
impl Counters for FakeCounters {
    fn sample(&mut self) -> Sample {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.rows.pop_front().expect("unexpected PDH sample")
    }
}
fn valid(utilization: f64, free_bytes: u64) -> Sample {
    Sample::Valid {
        utilization,
        free_bytes,
    }
}
fn gate(rows: impl IntoIterator<Item = Sample>) -> (GpuGate, Arc<AtomicUsize>) {
    let reads = Arc::new(AtomicUsize::new(0));
    (
        GpuGate::new(Box::new(FakeCounters {
            rows: rows.into_iter().collect(),
            reads: reads.clone(),
        })),
        reads,
    )
}

#[test]
fn gpu_engine_sums_physical_engines_and_excludes_process_descendants() {
    let excluded = descendants(10, &[(30, 20), (20, 10), (40, 20), (50, 99)]);
    assert_eq!(excluded, HashSet::from([10, 20, 30, 40]));
    let mut rows = [
        (
            "pid_10_luid_0x00000000_0x00000001_phys_0_eng_0_engtype_3D",
            90.0,
        ),
        (
            "pid_30_luid_0x00000000_0x00000002_phys_0_eng_0_engtype_3D",
            80.0,
        ),
        (
            "pid_50_luid_0x00000000_0x00000001_phys_0_eng_0_engtype_3D",
            6.0,
        ),
        (
            "pid_51_luid_0x00000000_0x00000001_phys_0_eng_0_engtype_3D",
            8.0,
        ),
        (
            "pid_51_luid_0x00000000_0x00000001_phys_1_eng_0_engtype_3D",
            12.0,
        ),
        (
            "pid_51_luid_0x00000000_0x00000002_phys_0_eng_0_engtype_3D",
            13.0,
        ),
    ]
    .map(|(name, value)| (name.to_owned(), Some(value)));
    rows[1].1 = None; // An invalid sample from our own descendant is irrelevant.
    assert_eq!(utilization_rows(&rows, &excluded), Some(14.0));
    rows[3].1 = None;
    assert_eq!(utilization_rows(&rows, &excluded), Some(13.0));
    let memory = [
        ("luid_0x00000000_0x00000001_phys_0", 200),
        ("luid_0x00000000_0x00000001_phys_1", 300),
        ("luid_0x00000000_0x00000002_phys_0", 900),
    ]
    .map(|(name, value)| (name.to_owned(), Some(value)));
    assert_eq!(memory_rows(&memory, (1, 0), 1000), Some(500));
    assert_eq!(memory_rows(&memory, (3, 0), 1000), None);
}

#[test]
fn gpu_engine_ignores_invalid_values_and_names_but_requires_a_valid_row() {
    let excluded = HashSet::from([10]);
    let invalid = [
        ("pid_50_luid_0x0_0x1_phys_0_eng_0", None),
        ("unrecognized instance", Some(99.0)),
        ("pid_51_luid_0x0_0x1_phys_0_eng_0", Some(-1.0)),
        ("pid_52_luid_0x0_0x1_phys_0_eng_0", Some(f64::INFINITY)),
        ("pid_53_luid_0x0_0x1_phys_0_eng_0", Some(f64::NAN)),
    ]
    .map(|(name, value)| (name.to_owned(), value));
    assert_eq!(utilization_rows(&invalid, &excluded), None);
    assert_eq!(utilization_rows(&[], &excluded), Some(0.0));
    let mut mixed = invalid.to_vec();
    mixed.push(("pid_10_luid_0x0_0x1_phys_0_eng_0".into(), Some(99.0)));
    assert_eq!(utilization_rows(&mixed, &excluded), None);
    mixed.push(("pid_54_luid_0x0_0x1_phys_0_eng_0".into(), Some(7.0)));
    assert_eq!(utilization_rows(&mixed, &excluded), Some(7.0));
    assert_eq!(
        utilization_rows(
            &[("pid_10_luid_0x0_0x1_phys_0_eng_0".into(), Some(99.0))],
            &excluded
        ),
        Some(0.0)
    );
    assert_eq!(
        utilization_rows(
            &[("pid_10_luid_0x0_0x1_phys_0_eng_0".into(), None)],
            &excluded
        ),
        Some(0.0)
    );

    // Invalid data for the selected GPU must still block the memory check.
    let memory = [
        ("luid_0x0_0x1_phys_0".into(), Some(200)),
        ("luid_0x0_0x1_phys_1".into(), None),
    ];
    assert_eq!(memory_rows(&memory, (1, 0), 1000), None);
}

#[test]
fn gpu_gate_requires_two_valid_low_samples_and_uses_hysteresis_and_deadlines() {
    let now = Instant::now();
    let big = MODEL_BYTES + RESERVE_BYTES;
    let (mut gate, reads) = gate([
        Sample::Warming,
        valid(9.0, big),
        valid(9.9, big),
        valid(29.9, big),
        valid(30.0, big),
        valid(0.0, big - 1),
        Sample::Unavailable,
        valid(1.0, big),
        valid(1.0, big),
    ]);
    assert_eq!(
        gate.check(now, false, false),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
    );
    assert_eq!(
        gate.check(now + Duration::from_secs(1), false, false),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
    );
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        gate.check(now + SAMPLE_INTERVAL, false, false),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL * 2))
    );
    assert_eq!(gate.check(now + SAMPLE_INTERVAL * 2, false, false), None);
    assert_eq!(gate.check(now + SAMPLE_INTERVAL * 3, true, false), None);
    let stopped = now + SAMPLE_INTERVAL * 4;
    assert_eq!(
        gate.check(stopped, true, false),
        Some((WaitReason::GpuBusy, stopped + CONDITION_INTERVAL))
    );
    assert_eq!(
        gate.check(stopped + SAMPLE_INTERVAL, false, false),
        Some((WaitReason::GpuBusy, stopped + CONDITION_INTERVAL))
    );
    let next = stopped + CONDITION_INTERVAL;
    assert_eq!(
        gate.check(next, false, false),
        Some((WaitReason::GpuMemory, next + CONDITION_INTERVAL))
    );
    let next = next + CONDITION_INTERVAL;
    assert_eq!(
        gate.check(next, false, false),
        Some((WaitReason::GpuUnavailable, next + CONDITION_INTERVAL))
    );
    let next = next + CONDITION_INTERVAL;
    assert_eq!(
        gate.check(next, false, false),
        Some((WaitReason::GpuMeasuring, next + SAMPLE_INTERVAL))
    );
    assert_eq!(gate.check(next + SAMPLE_INTERVAL, false, false), None);
    assert_eq!(reads.load(Ordering::SeqCst), 9);
}

#[test]
fn gpu_gate_cpu_skips_pdh_entirely() {
    let (mut gate, reads) = gate([]);
    assert_eq!(gate.check(Instant::now(), false, true), None);
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}
