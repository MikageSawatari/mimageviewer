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
    fn sample(&mut self, _: Option<&crate::ai::vlm_worker::Adapter>) -> Sample {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.rows.pop_front().expect("unexpected PDH sample")
    }
}
fn valid(utilization: f64, free_bytes: u64) -> Sample {
    Sample::Valid {
        video_decode_busy: false,
        utilization,
        memory: MemoryByKind::auto_tag(free_bytes),
    }
}
const FAILURE: CounterFailure = CounterFailure {
    site: FailureSite::Collect,
    code: 0xC0000001,
};
const UNAVAILABLE: Sample = Sample::Unavailable(FAILURE);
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
    .map(|(name, value)| (name.to_owned(), Ok(value)));
    rows[1].1 = Err(0xC0000002); // An invalid sample from our own descendant is irrelevant.
    assert_eq!(utilization_rows(&rows, &excluded), Ok((14.0, false)));
    rows[3].1 = Err(0xC0000003);
    assert_eq!(utilization_rows(&rows, &excluded), Ok((13.0, false)));
    let memory = [
        ("luid_0x00000000_0x00000001_phys_0", 200),
        ("luid_0x00000000_0x00000001_phys_1", 300),
        ("luid_0x00000000_0x00000002_phys_0", 900),
    ]
    .map(|(name, value)| (name.to_owned(), Ok(value)));
    assert_eq!(memory_rows(&memory, (1, 0), 1000), Ok(500));
    assert_eq!(
        memory_rows(&memory, (3, 0), 1000),
        Err(CounterFailure {
            site: FailureSite::MemoryRowsMissing,
            code: 0,
        })
    );
}

#[test]
fn gpu_engine_ignores_invalid_values_and_names_but_requires_a_valid_row() {
    let excluded = HashSet::from([10]);
    let invalid = [
        ("pid_10_luid_0x0_0x1_phys_0_eng_0", Err(0xC0000002)),
        ("unrecognized instance", Err(0xC0000003)),
        ("another unrecognized instance", Ok(99.0)),
        ("pid_50_luid_0x0_0x1_phys_0_eng_0", Err(0xC0000004)),
        ("pid_55_luid_0x0_0x1_phys_0_eng_0", Err(0xC0000005)),
        ("pid_51_luid_0x0_0x1_phys_0_eng_0", Ok(-1.0)),
        ("pid_52_luid_0x0_0x1_phys_0_eng_0", Ok(f64::INFINITY)),
        ("pid_53_luid_0x0_0x1_phys_0_eng_0", Ok(f64::NAN)),
    ]
    .map(|(name, value)| (name.to_owned(), value));
    assert_eq!(utilization_rows(&invalid, &excluded), Err(0xC0000004));
    assert_eq!(utilization_rows(&invalid[5..], &excluded), Err(0));
    assert_eq!(utilization_rows(&invalid[1..3], &excluded), Err(0));
    assert_eq!(
        utilization_rows(&[invalid[5].clone(), invalid[3].clone()], &excluded),
        Err(0)
    );
    assert_eq!(utilization_rows(&[], &excluded), Ok((0.0, false)));
    let mut mixed = invalid.to_vec();
    mixed.push(("pid_10_luid_0x0_0x1_phys_0_eng_0".into(), Ok(99.0)));
    assert_eq!(utilization_rows(&mixed, &excluded), Err(0xC0000004));
    mixed.push(("pid_54_luid_0x0_0x1_phys_0_eng_0".into(), Ok(7.0)));
    assert_eq!(utilization_rows(&mixed, &excluded), Ok((7.0, false)));
    assert_eq!(
        utilization_rows(
            &[("pid_10_luid_0x0_0x1_phys_0_eng_0".into(), Ok(99.0))],
            &excluded
        ),
        Ok((0.0, false))
    );
    assert_eq!(
        utilization_rows(
            &[("pid_10_luid_0x0_0x1_phys_0_eng_0".into(), Err(0xC0000002))],
            &excluded
        ),
        Ok((0.0, false))
    );

    // Invalid data for the selected GPU must still block the memory check.
    let memory = [
        ("luid_0x0_0x2_phys_0".into(), Err(0xC0000002)),
        ("luid_0x0_0x1_phys_0".into(), Ok(200)),
        ("luid_0x0_0x1_phys_1".into(), Err(0xC0000004)),
        ("luid_0x0_0x1_phys_2".into(), Err(0xC0000005)),
    ];
    assert_eq!(
        memory_rows(&memory, (1, 0), 1000),
        Err(CounterFailure {
            site: FailureSite::MemoryValueInvalid,
            code: 0xC0000004,
        })
    );
}

#[test]
fn gpu_gate_requires_two_valid_low_samples_and_uses_hysteresis_and_deadlines() {
    let now = Instant::now();
    let big = AUTO_TAG_MODEL_BYTES + RESERVE_BYTES;
    let (mut gate, reads) = gate([
        Sample::Warming,
        valid(9.0, big),
        valid(9.9, big),
        valid(29.9, big),
        valid(30.0, big),
        valid(0.0, big - 1),
        UNAVAILABLE,
        valid(1.0, big),
        valid(1.0, big),
    ]);
    assert_eq!(
        gate.check(now, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
    );
    assert_eq!(
        gate.check(now + Duration::from_secs(1), false, false)
            .for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
    );
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        gate.check(now + SAMPLE_INTERVAL, false, false)
            .for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL * 2))
    );
    assert_eq!(
        gate.check(now + SAMPLE_INTERVAL * 2, false, false)
            .for_kind(Kind::AutoTag),
        None
    );
    assert_eq!(
        gate.check(now + SAMPLE_INTERVAL * 3, true, false)
            .for_kind(Kind::AutoTag),
        None
    );
    let stopped = now + SAMPLE_INTERVAL * 4;
    assert_eq!(
        gate.check(stopped, true, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuBusy, stopped + CONDITION_INTERVAL))
    );
    assert_eq!(
        gate.check(stopped + SAMPLE_INTERVAL, false, false)
            .for_kind(Kind::AutoTag),
        Some((WaitReason::GpuBusy, stopped + CONDITION_INTERVAL))
    );
    let next = stopped + CONDITION_INTERVAL;
    assert_eq!(
        gate.check(next, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMemory, next + CONDITION_INTERVAL))
    );
    let next = next + CONDITION_INTERVAL;
    assert_eq!(
        gate.check(next, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, next + SAMPLE_INTERVAL))
    );
    let next = next + SAMPLE_INTERVAL;
    assert_eq!(
        gate.check(next, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, next + SAMPLE_INTERVAL))
    );
    assert_eq!(
        gate.check(next + SAMPLE_INTERVAL, false, false)
            .for_kind(Kind::AutoTag),
        None
    );
    assert_eq!(reads.load(Ordering::SeqCst), 9);
}

#[test]
fn gpu_gate_expires_low_confirmation_only_after_condition_interval() {
    let now = Instant::now();
    for gap in [
        CONDITION_INTERVAL,
        CONDITION_INTERVAL + Duration::from_secs(1),
    ] {
        let (mut gate, reads) = gate([valid(1.0, u64::MAX); 3]);
        assert_eq!(
            gate.check(now, false, false).for_kind(Kind::AutoTag),
            Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
        );
        let second = now + gap;
        let result = gate.check(second, false, false).for_kind(Kind::AutoTag);
        if gap > CONDITION_INTERVAL {
            assert_eq!(
                result,
                Some((WaitReason::GpuMeasuring, second + SAMPLE_INTERVAL))
            );
            assert_eq!(
                gate.check(second + SAMPLE_INTERVAL, false, false)
                    .for_kind(Kind::AutoTag),
                None
            );
            assert_eq!(reads.load(Ordering::SeqCst), 3);
        } else {
            assert_eq!(result, None);
            assert_eq!(reads.load(Ordering::SeqCst), 2);
        }
    }
}

#[test]
fn gpu_memory_wait_is_per_kind_and_ignored_for_retained_model() {
    let now = Instant::now();
    let (mut gate, reads) = gate([valid(1.0, 0)]);
    let waits = gate.check(now, false, false);
    assert_eq!(waits.for_kind(Kind::Thumbnail), None);
    assert_eq!(
        waits.for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMemory, now + CONDITION_INTERVAL))
    );
    assert_eq!(gate.check(now, true, false).for_kind(Kind::AutoTag), None);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn gpu_gate_cpu_skips_pdh_entirely() {
    let (mut gate, reads) = gate([]);
    assert_eq!(
        gate.check(Instant::now(), false, true)
            .for_kind(Kind::AutoTag),
        None
    );
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

#[test]
fn no_hardware_adapter_runs_but_unavailable_counters_wait() {
    let now = Instant::now();
    let (mut cpu, _) = gate([Sample::NoAdapter]);
    assert_eq!(cpu.check(now, false, false).for_kind(Kind::AutoTag), None);
    let (mut unavailable, _) = gate([UNAVAILABLE]);
    assert_eq!(
        unavailable.check(now, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
    );
}

#[test]
fn gpu_single_failure_stops_even_a_retained_model_until_two_low_samples() {
    let now = Instant::now();
    for running in [false, true] {
        let (mut gate, reads) = gate([UNAVAILABLE, valid(1.0, u64::MAX), valid(1.0, u64::MAX)]);
        let first = (WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL);
        assert_eq!(
            gate.check(now, running, false).for_kind(Kind::AutoTag),
            Some(first.clone())
        );
        assert_eq!(
            gate.check(now + Duration::from_secs(1), false, false)
                .for_kind(Kind::AutoTag),
            Some(first)
        );
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(gate.low, 0);
        let next = now + SAMPLE_INTERVAL;
        assert_eq!(
            gate.check(next, false, false).for_kind(Kind::AutoTag),
            Some((WaitReason::GpuMeasuring, next + SAMPLE_INTERVAL))
        );
        assert_eq!(
            gate.check(next + SAMPLE_INTERVAL, false, false)
                .for_kind(Kind::AutoTag),
            None
        );
        assert_eq!(reads.load(Ordering::SeqCst), 3);
    }
}

#[test]
fn gpu_three_consecutive_failures_keep_the_long_deadline() {
    let (mut gate, reads) = gate([UNAVAILABLE; 4]);
    let now = Instant::now();
    let mut at = now;
    for i in 1..=4 {
        let (reason, interval) = if i < 3 {
            (WaitReason::GpuMeasuring, SAMPLE_INTERVAL)
        } else {
            (WaitReason::GpuUnavailable, CONDITION_INTERVAL)
        };
        let expected = Some((reason, at + interval));
        assert_eq!(
            gate.check(at, false, false).for_kind(Kind::AutoTag),
            expected
        );
        assert_eq!(
            gate.check(at + Duration::from_secs(1), false, false)
                .for_kind(Kind::AutoTag),
            expected
        );
        assert_eq!(reads.load(Ordering::SeqCst), i);
        at += interval;
    }
}

#[test]
fn gpu_unavailable_except_auto_tag_keeps_the_bypass() {
    let now = Instant::now();
    let gpu = fictional_gpu("00000000:00000001");
    let (mut gate, _) = gate([Sample::UnavailableExceptAutoTag(FAILURE); 3]);
    for i in 0..3 {
        let at = now + SAMPLE_INTERVAL * i;
        let waits = gate.check_for(at, None, false, KindSet::all(), Some(&gpu));
        assert_eq!(waits.for_kind(Kind::AutoTag), None);
        let expected = if i < 2 {
            (WaitReason::GpuMeasuring, at + SAMPLE_INTERVAL)
        } else {
            (WaitReason::GpuUnavailable, at + CONDITION_INTERVAL)
        };
        assert_eq!(waits.for_kind(Kind::Caption), Some(expected));
    }
    assert_eq!(gate.failures[Kind::AutoTag as usize - 1].count, 3);
}

#[test]
fn gpu_success_resets_the_failure_streak() {
    let now = Instant::now();
    let (mut gate, _) = gate([UNAVAILABLE, UNAVAILABLE, valid(1.0, u64::MAX), UNAVAILABLE]);
    for i in 0..4 {
        let at = now + SAMPLE_INTERVAL * i;
        assert_eq!(
            gate.check(at, false, false).for_kind(Kind::AutoTag),
            Some((WaitReason::GpuMeasuring, at + SAMPLE_INTERVAL))
        );
    }
    assert_eq!(gate.failures[Kind::AutoTag as usize - 1].count, 1);
    // The caption memory was never requested by the successful sample.
    assert_eq!(gate.failures[Kind::Caption as usize - 1].count, 3);
}

#[test]
fn gpu_failure_streak_survives_interrupt_elapsed_time_and_warming() {
    let now = Instant::now();
    let (mut gate, _) = gate([
        UNAVAILABLE,
        UNAVAILABLE,
        Sample::Warming,
        UNAVAILABLE,
        UNAVAILABLE,
    ]);
    assert_eq!(
        gate.check(now, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
    );
    gate.interrupt();
    let next = now + CONDITION_INTERVAL + SAMPLE_INTERVAL;
    assert_eq!(
        gate.check(next, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, next + SAMPLE_INTERVAL))
    );
    let warming = next + SAMPLE_INTERVAL;
    assert_eq!(
        gate.check(warming, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, warming + SAMPLE_INTERVAL))
    );
    let third = warming + SAMPLE_INTERVAL;
    assert_eq!(
        gate.check(third, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuUnavailable, third + CONDITION_INTERVAL))
    );
    gate.interrupt();
    let fourth = third + CONDITION_INTERVAL;
    assert_eq!(
        gate.check(fourth, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuUnavailable, fourth + CONDITION_INTERVAL))
    );
}

fn fictional_gpu(luid: &str) -> crate::ai::vlm_worker::Adapter {
    crate::ai::vlm_worker::Adapter {
        name: "fictional".into(),
        luid: luid.into(),
        dedicated_bytes: u64::MAX,
        software: false,
    }
}

#[test]
fn gpu_busy_takes_priority_over_memory_read_failures() {
    let now = Instant::now();
    let gpu = fictional_gpu("00000000:00000001");
    let ai = KindSet::one(Kind::AutoTag).union(KindSet::one(Kind::Caption));
    let failure = CounterFailure {
        site: FailureSite::MemoryValueInvalid,
        code: 0xC0000004,
    };
    for failed in [ai, KindSet::one(Kind::AutoTag), KindSet::one(Kind::Caption)] {
        let mut memory = MemoryByKind::new();
        for kind in ai.iter() {
            memory.record(
                kind,
                if failed.contains(kind) {
                    Err(failure)
                } else {
                    Ok(u64::MAX)
                },
            );
        }
        let sample = Sample::Valid {
            utilization: 50.0,
            video_decode_busy: false,
            memory,
        };
        let (mut gate, reads) = gate([sample]);
        let waits = gate.check_for(now, None, false, ai, Some(&gpu));
        for kind in ai.iter() {
            assert_eq!(
                waits.for_kind(kind),
                Some((WaitReason::GpuBusy, now + CONDITION_INTERVAL))
            );
            assert_eq!(
                gate.failures[kind as usize - 1].count,
                if failed.contains(kind) { 1 } else { 0 }
            );
        }
        let cached = gate.check_for(now + SAMPLE_INTERVAL, None, false, ai, Some(&gpu));
        for kind in ai.iter() {
            assert_eq!(cached.for_kind(kind), waits.for_kind(kind));
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn gpu_caption_memory_failures_only_wait_for_caption_and_spare_retained_caption() {
    let now = Instant::now();
    let gpu = fictional_gpu("00000000:00000001");
    let mut memory = MemoryByKind::auto_tag(u64::MAX);
    memory.record(
        Kind::Caption,
        Err(CounterFailure {
            site: FailureSite::MemoryRowsMissing,
            code: 0,
        }),
    );
    let sample = Sample::Valid {
        utilization: 1.0,
        video_decode_busy: false,
        memory,
    };
    let (mut gate, reads) = gate([sample; 4]);
    for i in 0..3 {
        let at = now + SAMPLE_INTERVAL * i;
        let waits = gate.check_for(at, None, false, KindSet::all(), Some(&gpu));
        assert_eq!(
            waits.for_kind(Kind::AutoTag),
            (i == 0).then_some((WaitReason::GpuMeasuring, at + SAMPLE_INTERVAL))
        );
        let expected = if i < 2 {
            (WaitReason::GpuMeasuring, at + SAMPLE_INTERVAL)
        } else {
            (WaitReason::GpuUnavailable, at + CONDITION_INTERVAL)
        };
        assert_eq!(waits.for_kind(Kind::Caption), Some(expected));
    }
    let at = now + SAMPLE_INTERVAL * 2;
    // The already loaded model needs utilization checks, not free-memory checks.
    let waits = gate.check_for(at, Some(Kind::Caption), false, KindSet::all(), Some(&gpu));
    assert_eq!(waits.for_kind(Kind::Caption), None);
    let waits = gate.check_for(
        at + SAMPLE_INTERVAL,
        Some(Kind::Caption),
        false,
        KindSet::all(),
        Some(&gpu),
    );
    assert_eq!(waits.for_kind(Kind::Caption), None);
    assert_eq!(reads.load(Ordering::SeqCst), 4);
    assert_eq!(gate.failures[Kind::AutoTag as usize - 1].count, 0);
    assert_eq!(gate.failures[Kind::Caption as usize - 1].count, 4);
}

#[test]
fn gpu_caption_luid_change_resets_only_caption_failures() {
    let now = Instant::now();
    let first = fictional_gpu("00000000:00000001");
    let second = fictional_gpu("00000000:00000002");
    let (mut gate, reads) = gate([UNAVAILABLE; 4]);
    for i in 0..3 {
        gate.check_for(
            now + SAMPLE_INTERVAL * i,
            None,
            false,
            KindSet::all(),
            Some(&first),
        );
    }
    let last = now + SAMPLE_INTERVAL * 2;
    let deadline = last + CONDITION_INTERVAL;
    let cached = gate.check_for(
        last + SAMPLE_INTERVAL,
        None,
        false,
        KindSet::all(),
        Some(&second),
    );
    assert_eq!(
        cached.for_kind(Kind::Caption),
        Some((WaitReason::GpuUnavailable, deadline))
    );
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    let waits = gate.check_for(deadline, None, false, KindSet::all(), Some(&second));
    assert_eq!(
        waits.for_kind(Kind::Caption),
        Some((WaitReason::GpuMeasuring, deadline + SAMPLE_INTERVAL))
    );
    assert_eq!(
        waits.for_kind(Kind::AutoTag),
        Some((WaitReason::GpuUnavailable, deadline + CONDITION_INTERVAL))
    );
    assert_eq!(gate.failures[Kind::AutoTag as usize - 1].count, 4);
    assert_eq!(gate.failures[Kind::Caption as usize - 1].count, 1);
}

#[test]
fn gpu_caption_adapter_absence_and_return_reset_only_caption_failures() {
    let now = Instant::now();
    let gpu = fictional_gpu("00000000:00000001");
    let (mut gate, reads) = gate([UNAVAILABLE, Sample::Warming, UNAVAILABLE, Sample::Warming]);
    for (i, caption, tag_count, caption_count) in [
        (0, Some(&gpu), 1, 1),
        (1, None, 1, 0),
        (2, None, 2, 1),
        (3, Some(&gpu), 2, 0),
    ] {
        let active = if caption.is_some() {
            KindSet::all()
        } else {
            KindSet::one(Kind::AutoTag)
        };
        gate.check_for(now + SAMPLE_INTERVAL * i, None, false, active, caption);
        assert_eq!(gate.failures[Kind::AutoTag as usize - 1].count, tag_count);
        assert_eq!(
            gate.failures[Kind::Caption as usize - 1].count,
            caption_count
        );
    }
    assert_eq!(reads.load(Ordering::SeqCst), 4);
}

#[test]
fn gpu_failure_log_transitions_are_bounded_and_identify_the_kind() {
    let mut streak = FailureStreak::default();
    let kind = Kind::AutoTag;
    assert_eq!(streak.recovered(kind), None);
    assert_eq!(
        streak.failed(kind, FAILURE).as_ref().map(SafeText::as_str),
        Some("idle_prepare: GPU counters failed for AutoTag at Collect 0xC0000001 (1 in a row)")
    );
    assert_eq!(streak.failed(kind, FAILURE), None);
    let changed = CounterFailure { code: 7, ..FAILURE };
    assert_eq!(
        streak.failed(kind, changed).as_ref().map(SafeText::as_str),
        Some("idle_prepare: GPU counters failed for AutoTag at Collect 0x00000007 (3 in a row)")
    );
    assert_eq!(streak.failed(kind, changed), None);
    let changed_site = CounterFailure {
        site: FailureSite::EngineData,
        ..changed
    };
    assert_eq!(
        streak
            .failed(kind, changed_site)
            .as_ref()
            .map(SafeText::as_str),
        Some("idle_prepare: GPU counters failed for AutoTag at EngineData 0x00000007 (5 in a row)")
    );
    let changed_code = CounterFailure {
        code: 8,
        ..changed_site
    };
    assert_eq!(
        streak
            .failed(kind, changed_code)
            .as_ref()
            .map(SafeText::as_str),
        Some("idle_prepare: GPU counters failed for AutoTag at EngineData 0x00000008 (6 in a row)")
    );
    assert_eq!(
        streak.recovered(kind).as_ref().map(SafeText::as_str),
        Some("idle_prepare: GPU counters recovered for AutoTag after 6")
    );
    assert_eq!(streak.recovered(kind), None);

    // An unchanged failure still logs on the third sample.
    let kind = Kind::Caption;
    assert_eq!(
        streak.failed(kind, FAILURE).as_ref().map(SafeText::as_str),
        Some("idle_prepare: GPU counters failed for Caption at Collect 0xC0000001 (1 in a row)")
    );
    assert_eq!(streak.failed(kind, FAILURE), None);
    assert!(
        streak
            .failed(kind, FAILURE)
            .unwrap()
            .as_str()
            .ends_with("(3 in a row)")
    );
    assert_eq!(streak.failed(kind, FAILURE), None);

    let instance = "fictional_instance_name";
    let failure = memory_rows(&[(instance.into(), Ok(42))], (1, 0), 1000).unwrap_err();
    let message = streak.failed(kind, failure).unwrap();
    assert_eq!(
        message.as_str(),
        "idle_prepare: GPU counters failed for Caption at MemoryValueInvalid 0x00000000 (5 in a row)"
    );
    assert!(!message.as_str().contains(instance));
    assert_eq!(
        streak.recovered(kind).as_ref().map(SafeText::as_str),
        Some("idle_prepare: GPU counters recovered for Caption after 5")
    );
}

#[test]
fn gpu_video_decode_blocks_start_and_running_at_half_percent() {
    let own = descendants(10, &[(11, 10)]);
    let big = AUTO_TAG_MODEL_BYTES + RESERVE_BYTES;
    let build = |pid, kind: &str, value| {
        (
            format!("pid_{pid}_luid_0x0_0x1_phys_0_eng_0_engtype_{kind}"),
            Ok(value),
        )
    };
    for (name, busy) in [
        ("VideoDecode", true),
        ("Video Decode", true),
        ("VIDEO CODEC 1", true),
        ("VideoEncode", false),
        ("VideoProcessing", false),
    ] {
        assert_eq!(
            utilization_rows(&[build(12, name, 2.0)], &own),
            Ok((2.0, busy))
        );
    }
    assert_eq!(
        utilization_rows(&[build(12, "VideoDecode", 0.4)], &own),
        Ok((0.4, false))
    );
    assert_eq!(
        utilization_rows(
            &[
                build(10, "VideoDecode", 90.0),
                build(11, "Video Codec", 90.0),
                build(12, "VideoEncode", 5.0)
            ],
            &own
        ),
        Ok((5.0, false))
    );
    assert_eq!(
        utilization_rows(
            &[
                build(12, "VideoDecode", 0.3),
                build(13, "Video Decode", 0.2)
            ],
            &own
        ),
        Ok((0.5, true))
    );
    let sample = |utilization, video_decode_busy| Sample::Valid {
        utilization,
        video_decode_busy,
        memory: crate::idle_prepare::gpu::MemoryByKind::auto_tag(big),
    };
    let now = Instant::now();
    let (mut blocked, _) = gate([sample(22.9, true)]);
    assert_eq!(
        blocked.check(now, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuBusy, now + CONDITION_INTERVAL))
    );
    let (mut running, _) = gate([sample(0.4, false), sample(5.0, false), sample(2.0, true)]);
    assert_eq!(
        running.check(now, true, false).for_kind(Kind::AutoTag),
        None
    );
    assert_eq!(
        running
            .check(now + SAMPLE_INTERVAL, true, false)
            .for_kind(Kind::AutoTag),
        None
    );
    assert_eq!(
        running
            .check(now + SAMPLE_INTERVAL * 2, true, false)
            .for_kind(Kind::AutoTag),
        Some((
            WaitReason::GpuBusy,
            now + SAMPLE_INTERVAL * 2 + CONDITION_INTERVAL
        ))
    );
}

#[test]
fn gpu_start_threshold_is_twenty_percent() {
    let now = Instant::now();
    let big = AUTO_TAG_MODEL_BYTES + RESERVE_BYTES;
    let (mut gate, _) = gate([
        valid(19.9, big),
        valid(20.0, big),
        valid(19.9, big),
        valid(19.9, big),
    ]);
    assert_eq!(
        gate.check(now, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, now + SAMPLE_INTERVAL))
    );
    let at = now + SAMPLE_INTERVAL;
    assert_eq!(
        gate.check(at, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuBusy, at + CONDITION_INTERVAL))
    );
    let at = at + CONDITION_INTERVAL;
    assert_eq!(
        gate.check(at, false, false).for_kind(Kind::AutoTag),
        Some((WaitReason::GpuMeasuring, at + SAMPLE_INTERVAL))
    );
    assert_eq!(
        gate.check(at + SAMPLE_INTERVAL, false, false)
            .for_kind(Kind::AutoTag),
        None
    );
}

#[test]
fn gpu_memory_is_per_kind_and_running_model_ignores_its_memory() {
    use super::super::decision::{Decision, KindState, Remaining, apply_gpu};
    let now = Instant::now();
    let sample = |caption_free| {
        let mut memory = MemoryByKind::auto_tag(RESERVE_BYTES);
        memory.free[Kind::Caption as usize - 1] = Some(caption_free);
        Sample::Valid {
            utilization: 3.0,
            video_decode_busy: false,
            memory,
        }
    };
    let (mut gate, reads) = gate([
        sample(8 * RESERVE_BYTES),
        sample(8 * RESERVE_BYTES),
        sample(0),
        sample(0),
    ]);
    let kinds = [
        KindState {
            kind: Kind::Thumbnail,
            has_target: true,
            remaining: Remaining::None,
        },
        KindState {
            kind: Kind::AutoTag,
            has_target: true,
            remaining: Remaining::Yes,
        },
        KindState {
            kind: Kind::Caption,
            has_target: true,
            remaining: Remaining::Yes,
        },
    ];
    let gpu = crate::ai::vlm_worker::Adapter {
        name: "fictional".into(),
        luid: "00000000:00000001".into(),
        dedicated_bytes: 8 * RESERVE_BYTES,
        software: false,
    };
    let active = KindSet::all();
    let first = gate.check_for(now, None, false, active, Some(&gpu));
    assert!(matches!(
        apply_gpu(Decision::Run(Kind::AutoTag), &kinds, &first, KindSet::all()),
        Decision::Wait {
            reason: WaitReason::GpuMeasuring,
            ..
        }
    ));
    let second = gate.check_for(now + SAMPLE_INTERVAL, None, false, active, Some(&gpu));
    assert_eq!(
        apply_gpu(
            Decision::Run(Kind::AutoTag),
            &kinds,
            &second,
            KindSet::all()
        ),
        Decision::Run(Kind::Caption)
    );
    let running = gate.check_for(
        now + SAMPLE_INTERVAL * 2,
        Some(Kind::Caption),
        false,
        active,
        Some(&gpu),
    );
    assert!(running.for_kind(Kind::Caption).is_none());
    let blocked = gate.check_for(
        now + SAMPLE_INTERVAL * 2 + CONDITION_INTERVAL,
        None,
        false,
        active,
        Some(&gpu),
    );
    assert_eq!(
        apply_gpu(
            Decision::Run(Kind::AutoTag),
            &kinds,
            &blocked,
            KindSet::all()
        ),
        Decision::Wait {
            reason: WaitReason::GpuMemory,
            until: Some(now + SAMPLE_INTERVAL * 2 + CONDITION_INTERVAL * 2)
        }
    );
    assert_eq!(reads.load(Ordering::SeqCst), 4);
}

#[test]
fn gpu_low_streak_excludes_an_unprepared_or_unavailable_caption_kind() {
    let now = Instant::now();
    let sample = Sample::Valid {
        utilization: 1.0,
        video_decode_busy: false,
        memory: MemoryByKind::auto_tag(0),
    };
    let (mut gate, reads) = gate([sample, sample]);
    let active = KindSet::one(Kind::AutoTag);
    let first = gate.check_for(now, None, false, active, None);
    assert_eq!(
        first.for_kind(Kind::AutoTag).unwrap().0,
        WaitReason::GpuMemory
    );
    assert_eq!(gate.low, 0);
    let second = gate.check_for(now + CONDITION_INTERVAL, None, false, active, None);
    assert_eq!(
        second.for_kind(Kind::AutoTag).unwrap().0,
        WaitReason::GpuMemory
    );
    assert_eq!(gate.low, 0);
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}
