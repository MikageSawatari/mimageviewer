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

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// Measures short legacy and typed runs in turn, swapping which goes first, so
/// clock changes and other load affect both sides alike.
fn compare(
    name: &str,
    perf_enabled: bool,
    mut legacy: impl FnMut(u64),
    mut typed: impl FnMut(u64),
) {
    const ROUNDS: usize = 201;
    const CALLS: u64 = 1_000;
    let mut times = [vec![0.0; ROUNDS], vec![0.0; ROUNDS]];
    let mut allocations = [0.0; 2];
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
        let mut run = |side: usize| {
            for i in 0..CALLS {
                if side == 0 {
                    legacy(black_box(i));
                } else {
                    typed(black_box(i));
                }
            }
        };
        for side in 0..2 {
            run(side);
            ALLOCATIONS.set(Some(0));
            run(side);
            allocations[side] = ALLOCATIONS.replace(None).unwrap() as f64 / CALLS as f64;
        }
        for round in 0..ROUNDS {
            for turn in 0..2 {
                let side = (round + turn) % 2;
                let start = Instant::now();
                run(side);
                times[side][round] = start.elapsed().as_secs_f64() * 1e9 / CALLS as f64;
            }
        }
    });
    let mut difference: Vec<_> = times[1]
        .iter()
        .zip(&times[0])
        .map(|(typed, legacy)| typed - legacy)
        .collect();
    println!(
        "{name}: legacy_ns={:.0} typed_ns={:.0} difference_ns={:.0} legacy_allocations={:.1} typed_allocations={:.1}",
        median(&mut times[0]),
        median(&mut times[1]),
        median(&mut difference),
        allocations[0],
        allocations[1]
    );
}

#[test]
#[ignore = "caller-side log instrumentation measurement, no writer"]
fn typed_log_entry_cost() {
    let path = std::path::Path::new(r"C:\fixture\日本語 空白🙂2024.jpg");
    compare(
        "normal_numeric",
        true,
        |n| {
            black_box(format!("frame={n} count={}", n + 1));
        },
        |n| crate::log!("frame={n} count={}", n + 1),
    );
    compare(
        "normal_path",
        true,
        |n| {
            black_box(format!("frame={n} path={}", path.display()));
        },
        |n| crate::log!("frame={n} path={}", path.display()),
    );
    for enabled in [true, false] {
        compare(
            if enabled {
                "perf_10_fields"
            } else {
                "perf_off"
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
            |n| {
                crate::perf_event!("frame", "sample", seq = n, {
                    "first":n,"second":n+1,"third":n+2,"fourth":n+3,"fifth":n+4,
                    "sixth":n+5,"seventh":n+6,"eighth":n+7,"ninth":n+8,"tenth":n+9
                });
            },
        );
    }
}
