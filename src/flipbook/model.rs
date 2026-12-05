//! Pure playback and preparation limits. No viewer or filesystem state is read here.
use crate::rotation_db::Rotation;
use crate::vram_budget::{VramPoolBudget, rgba8_bytes_to_texels};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub(crate) const FLIPBOOK_MAX_FRAMES: usize = 1000;
pub(crate) const DEFAULT_FLIPBOOK_FPS: u32 = 12;
pub(crate) const FLIPBOOK_SPEEDS: [u32; 16] =
    [1, 2, 3, 4, 5, 6, 8, 10, 12, 15, 20, 24, 30, 40, 50, 60];
pub(crate) const FLIPBOOK_MIN_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const FLIPBOOK_MAX_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum FlipbookMode {
    #[default]
    Loop,
    PingPong,
    Once,
}

impl FlipbookMode {
    pub(crate) const ALL: [Self; 3] = [Self::Loop, Self::PingPong, Self::Once];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Loop => "ループ",
            Self::PingPong => "往復",
            Self::Once => "1 回",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum FlipbookOrder {
    #[default]
    List,
    Reverse,
    Shuffle,
}

impl FlipbookOrder {
    pub(crate) const ALL: [Self; 3] = [Self::List, Self::Reverse, Self::Shuffle];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::List => "一覧の順",
            Self::Reverse => "逆順",
            Self::Shuffle => "シャッフル",
        }
    }
}

pub(crate) fn normalize_flipbook_fps(fps: u32) -> u32 {
    *FLIPBOOK_SPEEDS
        .iter()
        .min_by_key(|&&value| value.abs_diff(fps))
        .unwrap()
}

pub(crate) fn step_flipbook_fps(fps: u32, increase: bool) -> u32 {
    let current = normalize_flipbook_fps(fps);
    let index = FLIPBOOK_SPEEDS
        .iter()
        .position(|&value| value == current)
        .unwrap();
    FLIPBOOK_SPEEDS[if increase {
        (index + 1).min(FLIPBOOK_SPEEDS.len() - 1)
    } else {
        index.saturating_sub(1)
    }]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FlipbookFrameAt {
    pub(crate) frame_index: usize,
    pub(crate) position: usize,
    pub(crate) cycle: u64,
    pub(crate) reached_end: bool,
}

/// Fisher-Yates with a session-local deterministic generator. No shared RNG state.
pub(crate) fn flipbook_sequence(
    n: usize,
    order: FlipbookOrder,
    seed: u64,
    cycle: u64,
) -> Vec<usize> {
    let mut sequence: Vec<_> = (0..n).collect();
    match order {
        FlipbookOrder::List => {}
        FlipbookOrder::Reverse => sequence.reverse(),
        FlipbookOrder::Shuffle => {
            let mut state = seed.wrapping_add(cycle);
            for end in (1..n).rev() {
                state = state.wrapping_add(0x9e3779b97f4a7c15);
                let mut random = state;
                random = (random ^ (random >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                random = (random ^ (random >> 27)).wrapping_mul(0x94d049bb133111eb);
                random ^= random >> 31;
                sequence.swap(end, (random % (end as u64 + 1)) as usize);
            }
        }
    }
    sequence
}

pub(crate) fn flipbook_frame_at(
    step: u64,
    n: usize,
    mode: FlipbookMode,
    order: FlipbookOrder,
    seed: u64,
) -> FlipbookFrameAt {
    assert!(n > 0, "playback requires at least one frame");
    let count = n as u64;
    let (position, cycle, reached_end) = match mode {
        FlipbookMode::Loop => ((step % count) as usize, step / count, false),
        FlipbookMode::PingPong if n > 1 => {
            let period = count * 2 - 2;
            let p = step % period;
            ((if p < count { p } else { period - p }) as usize, 0, false)
        }
        FlipbookMode::PingPong => (0, 0, false),
        FlipbookMode::Once => (step.min(count - 1) as usize, 0, step >= count - 1),
    };
    let frame_index = match order {
        FlipbookOrder::List => position,
        FlipbookOrder::Reverse => n - 1 - position,
        FlipbookOrder::Shuffle => flipbook_sequence(n, order, seed, cycle)[position],
    };
    FlipbookFrameAt {
        frame_index,
        position,
        cycle,
        reached_end,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FlipbookPlayback {
    Playing {
        anchor_step: u64,
        anchor_time: Instant,
    },
    Paused {
        position: usize,
        cycle: u64,
    },
}

impl FlipbookPlayback {
    pub(crate) fn step(self, now: Instant, fps: u32) -> Option<u64> {
        match self {
            Self::Playing {
                anchor_step,
                anchor_time,
            } => Some(
                anchor_step.saturating_add(
                    u64::try_from(
                        now.saturating_duration_since(anchor_time)
                            .as_nanos()
                            .saturating_mul(fps as u128)
                            / 1_000_000_000,
                    )
                    .unwrap_or(u64::MAX),
                ),
            ),
            Self::Paused { .. } => None,
        }
    }

    pub(crate) fn reanchor_speed(&mut self, now: Instant, old_fps: u32) {
        if let Some(step) = self.step(now, old_fps) {
            *self = Self::Playing {
                anchor_step: step,
                anchor_time: now,
            };
        }
    }

    pub(crate) fn resume(&mut self, now: Instant, n: usize, mode: FlipbookMode) {
        if let Self::Paused { position, cycle } = *self {
            let anchor_step = if mode == FlipbookMode::Loop {
                cycle
                    .saturating_mul(n as u64)
                    .saturating_add(position as u64)
            } else {
                position as u64
            };
            *self = Self::Playing {
                anchor_step,
                anchor_time: now,
            };
        }
    }

    pub(crate) fn until_next_frame(self, now: Instant, fps: u32) -> Option<Duration> {
        match self {
            Self::Playing { anchor_time, .. } => {
                let fps = fps.max(1) as u128;
                let phase = now
                    .saturating_duration_since(anchor_time)
                    .as_nanos()
                    .saturating_mul(fps)
                    % 1_000_000_000;
                Some(Duration::from_nanos(
                    (1_000_000_000 - phase).div_ceil(fps) as u64
                ))
            }
            Self::Paused { .. } => None,
        }
    }
}

pub(crate) fn flipbook_texel_budget(pool: VramPoolBudget, accounted_non_thumb: u64) -> usize {
    let bytes = pool
        .fullscreen_bytes
        .map_or(FLIPBOOK_MAX_BYTES, |available| {
            available
                .saturating_sub(accounted_non_thumb)
                .clamp(FLIPBOOK_MIN_BYTES, FLIPBOOK_MAX_BYTES)
        });
    rgba8_bytes_to_texels(bytes)
}

/// Return resize dimensions BEFORE applying the saved rotation.
pub(crate) fn flipbook_frame_dims(
    src: [u32; 2],
    rotation: Rotation,
    surface: [u32; 2],
    n: usize,
    texel_budget: usize,
) -> [u32; 2] {
    let [width, height] = src.map(|v| v.max(1));
    let [mut surface_w, mut surface_h] = surface.map(|v| v.max(1));
    let surface_texels = surface_w as u64 * surface_h as u64;
    if matches!(rotation, Rotation::Cw90 | Rotation::Cw270) {
        std::mem::swap(&mut surface_w, &mut surface_h);
    }
    let cap = (texel_budget / n.max(1))
        .max(1)
        .min(surface_texels as usize);
    let scale = 1.0_f64
        .min(surface_w as f64 / width as f64)
        .min(surface_h as f64 / height as f64)
        .min(8192.0 / width as f64)
        .min(8192.0 / height as f64)
        .min((cap as f64 / (width as f64 * height as f64)).sqrt());
    let mut dims = [
        (width as f64 * scale).floor().max(1.0) as u32,
        (height as f64 * scale).floor().max(1.0) as u32,
    ];
    // Clamping an extreme short edge to 1 must not exceed the texel cap.
    if dims[0] as u64 * dims[1] as u64 > cap as u64 {
        let long = usize::from(dims[1] > dims[0]);
        dims[long] = (cap as u64 / dims[1 - long] as u64).max(1) as u32;
    }
    dims
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flipbook_modes_orders_and_cycle_permutations() {
        for n in [2, 3, 1000] {
            for order in FlipbookOrder::ALL {
                let expected = flipbook_sequence(n, order, 42, 0);
                for (position, &frame_index) in expected.iter().enumerate() {
                    for mode in FlipbookMode::ALL {
                        let actual = flipbook_frame_at(position as u64, n, mode, order, 42);
                        assert_eq!(
                            (actual.frame_index, actual.position),
                            (frame_index, position)
                        );
                    }
                }
                for step in 0..(n * 4) {
                    let a = flipbook_frame_at(step as u64, n, FlipbookMode::PingPong, order, 42);
                    let b =
                        flipbook_frame_at(step as u64 + 1, n, FlipbookMode::PingPong, order, 42);
                    assert_ne!(a.frame_index, b.frame_index);
                }
                let end = flipbook_frame_at(u64::MAX, n, FlipbookMode::Once, order, 42);
                assert_eq!(end.position, n - 1);
                assert!(end.reached_end);
                assert!(
                    !flipbook_frame_at(n as u64 - 2, n, FlipbookMode::Once, order, 42).reached_end
                );
            }
        }
        let first = flipbook_sequence(40, FlipbookOrder::Shuffle, 42, 0);
        assert_eq!(first, flipbook_sequence(40, FlipbookOrder::Shuffle, 42, 0));
        assert_ne!(first, flipbook_sequence(40, FlipbookOrder::Shuffle, 42, 1));
        for cycle in 0..5 {
            let mut permutation = flipbook_sequence(40, FlipbookOrder::Shuffle, 42, cycle);
            permutation.sort_unstable();
            assert_eq!(permutation, (0..40).collect::<Vec<_>>());
        }
    }

    #[test]
    fn flipbook_reanchor_and_resume_preserve_position() {
        let start = Instant::now();
        let now = start + Duration::from_millis(2250);
        let mut playback = FlipbookPlayback::Playing {
            anchor_step: 4,
            anchor_time: start,
        };
        let before = playback.step(now, 12).unwrap();
        playback.reanchor_speed(now, 12);
        assert_eq!(playback.step(now, 60), Some(before));
        for mode in FlipbookMode::ALL {
            let mut playback = FlipbookPlayback::Paused {
                position: 2,
                cycle: 5,
            };
            playback.resume(now, 4, mode);
            let at = flipbook_frame_at(
                playback.step(now, 12).unwrap(),
                4,
                mode,
                FlipbookOrder::Shuffle,
                20,
            );
            assert_eq!(at.position, 2);
            assert_eq!(at.cycle, if mode == FlipbookMode::Loop { 5 } else { 0 });
        }
    }

    #[test]
    fn flipbook_dimensions_obey_surface_rotation_and_budget() {
        let budget = rgba8_bytes_to_texels(FLIPBOOK_MAX_BYTES);
        assert_eq!(
            flipbook_frame_dims([100, 50], Rotation::None, [1920, 1080], 2, budget),
            [100, 50]
        );
        assert_eq!(
            flipbook_frame_dims([4000, 2000], Rotation::None, [1920, 1080], 2, budget),
            [1920, 960]
        );
        for rotation in [Rotation::Cw90, Rotation::Cw270] {
            assert_eq!(
                flipbook_frame_dims([4000, 2000], rotation, [1920, 1080], 2, budget),
                [1080, 540]
            );
        }
        for src in [[4000, 2000], [u32::MAX, 1], [1, u32::MAX], [50000, 50000]] {
            let dims = flipbook_frame_dims(src, Rotation::None, [50000, 50000], 1000, budget);
            assert!(dims.iter().all(|&v| (1..=8192).contains(&v)));
            assert!(dims[0] as usize * dims[1] as usize <= budget / 1000);
        }
        assert_eq!(
            flipbook_frame_dims([50000, 50000], Rotation::None, [50000, 50000], 2, budget),
            [8192, 8192]
        );
    }

    #[test]
    fn flipbook_budget_uses_fullscreen_share_and_floor() {
        use crate::vram_budget::VramBudgetMode;
        let unlimited = VramPoolBudget::from_pool_bytes(None, VramBudgetMode::Grid);
        assert_eq!(
            flipbook_texel_budget(unlimited, u64::MAX),
            rgba8_bytes_to_texels(FLIPBOOK_MAX_BYTES)
        );
        let pool =
            VramPoolBudget::from_pool_bytes(Some(2 * 1024 * 1024 * 1024), VramBudgetMode::Grid);
        assert_eq!(
            flipbook_texel_budget(pool, 12),
            rgba8_bytes_to_texels(pool.fullscreen_bytes.unwrap() - 12)
        );
        assert_eq!(
            flipbook_texel_budget(pool, u64::MAX),
            rgba8_bytes_to_texels(FLIPBOOK_MIN_BYTES)
        );
    }

    #[test]
    fn flipbook_speed_normalization_and_steps() {
        assert_eq!(normalize_flipbook_fps(0), 1);
        assert_eq!(normalize_flipbook_fps(u32::MAX), 60);
        assert_eq!(normalize_flipbook_fps(11), 10);
        assert_eq!(step_flipbook_fps(1, false), 1);
        assert_eq!(step_flipbook_fps(60, true), 60);
        assert_eq!(step_flipbook_fps(12, true), 15);
        assert_eq!(step_flipbook_fps(12, false), 10);
        assert_eq!(FlipbookMode::default(), FlipbookMode::Loop);
        assert_eq!(FlipbookOrder::default(), FlipbookOrder::List);
    }
}
