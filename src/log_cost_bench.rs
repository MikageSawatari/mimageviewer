//! Isolated caller-side measurements; the test never starts a log writer.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::hint::black_box;
use std::time::Instant;

thread_local! {
    static ALLOCATIONS: Cell<Option<u64>> = const { Cell::new(None) };
    static DISCARDING: Cell<bool> = const { Cell::new(false) };
}

pub(super) struct CountingAllocator;

fn count() {
    let _ = ALLOCATIONS.try_with(|count| {
        if let Some(n) = count.get() {
            count.set(Some(n + 1));
        }
    });
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { mimalloc::MiMalloc.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        unsafe { mimalloc::MiMalloc.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
    }
}

pub(crate) fn discarding() -> bool {
    DISCARDING.try_with(Cell::get).unwrap_or(false)
}

fn measure(name: &str, perf_enabled: bool, mut operation: impl FnMut(u64)) {
    const ROUNDS: usize = 21;
    const CALLS: u64 = 2_000;
    let mut times = [0.0; ROUNDS];
    let mut allocations = [0.0; ROUNDS];
    crate::perf::with_enabled_for_test(perf_enabled, || {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                DISCARDING.set(false);
                ALLOCATIONS.set(None);
            }
        }
        let _reset = Reset;
        DISCARDING.set(true);
        for i in 0..CALLS {
            operation(black_box(i));
        }
        for round in 0..ROUNDS {
            let start = Instant::now();
            for i in 0..CALLS {
                operation(black_box(i));
            }
            times[round] = start.elapsed().as_secs_f64() * 1e9 / CALLS as f64;
            ALLOCATIONS.set(Some(0));
            for i in 0..CALLS {
                operation(black_box(i));
            }
            allocations[round] = ALLOCATIONS.replace(None).unwrap() as f64 / CALLS as f64;
        }
    });
    times.sort_by(f64::total_cmp);
    allocations.sort_by(f64::total_cmp);
    println!(
        "{name}: median_ns_per_call={:.1} median_allocations_per_call={:.3}",
        times[ROUNDS / 2],
        allocations[ROUNDS / 2]
    );
}

#[test]
#[ignore = "caller-side log instrumentation measurement, no writer"]
fn typed_log_entry_cost() {
    let path = std::path::Path::new(r"C:\fixture\日本語 空白🙂2024.jpg");
    measure("legacy_normal_numeric", true, |n| {
        black_box(format!("frame={n} count={}", n + 1));
    });
    measure("typed_normal_numeric", true, |n| {
        crate::log!("frame={n} count={}", n + 1)
    });
    measure("legacy_normal_path", true, |n| {
        black_box(format!("frame={n} path={}", path.display()));
    });
    measure("typed_normal_path", true, |n| {
        crate::log!("frame={n} path={}", path.display())
    });

    for enabled in [true, false] {
        measure(
            if enabled {
                "legacy_perf_10"
            } else {
                "legacy_perf_off"
            },
            enabled,
            |n| {
                let extras = black_box([
                    ("first", serde_json::Value::from(n)),
                    ("second", (n + 1).into()),
                    ("third", (n + 2).into()),
                    ("fourth", (n + 3).into()),
                    ("fifth", (n + 4).into()),
                    ("sixth", (n + 5).into()),
                    ("seventh", (n + 6).into()),
                    ("eighth", (n + 7).into()),
                    ("ninth", (n + 8).into()),
                    ("tenth", (n + 9).into()),
                ]);
                if crate::perf::is_enabled() {
                    let mut row =
                        serde_json::json!({"t":0.0,"tid":0,"cat":"frame","kind":"sample","seq":n});
                    row.as_object_mut().unwrap().extend(
                        extras
                            .into_iter()
                            .map(|(key, value)| (key.to_owned(), value)),
                    );
                    black_box(row.to_string());
                }
            },
        );
        measure(
            if enabled {
                "typed_perf_10"
            } else {
                "typed_perf_off"
            },
            enabled,
            |n| {
                crate::perf_event!("frame", "sample", seq = n, {
                    "first":n,"second":n+1,"third":n+2,"fourth":n+3,"fifth":n+4,
                    "sixth":n+5,"seventh":n+6,"eighth":n+7,"ninth":n+8,"tenth":n+9
                });
            },
        );
    }
}
