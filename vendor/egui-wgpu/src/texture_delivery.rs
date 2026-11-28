//! Optional submission diagnostics at the shared native texture-delivery owner.

use std::sync::OnceLock;
#[cfg(feature = "winit")]
use std::sync::atomic::{AtomicU64, Ordering};

/// CPU wall time for individual texture-update calls, excluding GPU completion.
/// `None` means the stage did not run or was not measured; `Some(0)` is valid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureUpdateTimings {
    pub create_texture_us: Option<u64>,
    pub write_texture_us: Option<u64>,
    pub mipmap_generate_us: Option<u64>,
}

/// An absent destination keeps the ordinary path free of clock reads.
pub(crate) fn measure_texture_update<T>(
    elapsed_us: Option<&mut Option<u64>>,
    action: impl FnOnce() -> T,
) -> T {
    let Some(elapsed_us) = elapsed_us else {
        return action();
    };
    let started = web_time::Instant::now();
    let result = action();
    *elapsed_us = Some(started.elapsed().as_micros().min(u64::MAX as u128) as u64);
    result
}

/// One texture update whose writes and necessary mip generation have been submitted.
/// This is queue submission evidence, not GPU completion or application readiness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDeliverySubmitted {
    pub renderer: u64,
    pub texture_id: epaint::TextureId,
    pub batch: u64,
    /// Level-zero bytes written by this delta (RGBA8); excludes generated mip levels.
    pub bytes: u64,
    /// Whether this update actually generated and submitted lower mip levels.
    pub mipmap: bool,
    /// CPU wall time in `Device::create_texture`; absent for partial updates.
    pub create_texture_us: Option<u64>,
    /// CPU wall time in `Queue::write_texture`, not GPU completion.
    pub write_texture_us: Option<u64>,
    /// CPU wall time in mip generation, excluding lazy generator initialization.
    pub mipmap_generate_us: Option<u64>,
    pub site: crate::atlas_diag::Site,
}

struct Observer {
    #[cfg_attr(not(feature = "winit"), expect(dead_code))]
    enabled: fn() -> bool,
    #[cfg_attr(not(feature = "winit"), expect(dead_code))]
    submitted: fn(TextureDeliverySubmitted),
}

static OBSERVER: OnceLock<Observer> = OnceLock::new();
#[cfg(feature = "winit")]
static NEXT_BATCH: AtomicU64 = AtomicU64::new(1);

/// Install process-wide lightweight diagnostics once; returns false if already installed.
/// The enabled predicate runs before metadata collection. Callbacks run after submission,
/// outside the renderer lock, and before frees. They must not reenter App/UI or submit work.
pub fn install_texture_delivery_observer(
    enabled: fn() -> bool,
    submitted: fn(TextureDeliverySubmitted),
) -> bool {
    OBSERVER.set(Observer { enabled, submitted }).is_ok()
}

/// Diagnostic metadata only: no texture handles or delivery authority.
#[cfg(feature = "winit")]
pub(crate) struct DeliveryObservation {
    observer: &'static Observer,
    batch: u64,
    updates: Vec<TextureDeliverySubmitted>,
}

#[cfg(feature = "winit")]
impl DeliveryObservation {
    pub(crate) fn begin() -> Option<Self> {
        let observer = OBSERVER.get().filter(|observer| (observer.enabled)())?;
        Some(Self {
            observer,
            batch: NEXT_BATCH.fetch_add(1, Ordering::Relaxed),
            updates: Vec::new(),
        })
    }

    pub(crate) fn record(
        &mut self,
        renderer: u64,
        texture_id: epaint::TextureId,
        delta: &epaint::ImageDelta,
        mipmap: bool,
        site: crate::atlas_diag::Site,
        timings: TextureUpdateTimings,
    ) {
        self.updates.push(TextureDeliverySubmitted {
            renderer,
            texture_id,
            batch: self.batch,
            bytes: delta.image.width() as u64 * delta.image.height() as u64 * 4,
            mipmap,
            create_texture_us: timings.create_texture_us,
            write_texture_us: timings.write_texture_us,
            mipmap_generate_us: timings.mipmap_generate_us,
            site,
        });
    }

    /// Called only after the owner has submitted every recorded update.
    pub(crate) fn submitted(&mut self) {
        for update in self.updates.drain(..) {
            (self.observer.submitted)(update);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_texture_update_measurement_preserves_action_and_absent_stages() {
        let mut calls = 0;
        let unobserved = measure_texture_update(None, || {
            calls += 1;
            17
        });
        assert_eq!(unobserved, 17);
        assert_eq!(calls, 1);

        let mut timings = TextureUpdateTimings::default();
        let observed = measure_texture_update(Some(&mut timings.write_texture_us), || {
            calls += 1;
            29
        });
        assert_eq!(observed, 29);
        assert_eq!(calls, 2);
        assert!(timings.write_texture_us.is_some());
        assert_eq!(timings.create_texture_us, None);
        assert_eq!(timings.mipmap_generate_us, None);
    }

    #[cfg(feature = "winit")]
    #[test]
    fn delivery_observation_copies_missing_zero_and_nonzero_texture_update_times() {
        static OBSERVER: Observer = Observer {
            enabled: || true,
            submitted: |_| {},
        };
        let mut observation = DeliveryObservation {
            observer: &OBSERVER,
            batch: 91,
            updates: Vec::new(),
        };
        let delta = epaint::ImageDelta::full(
            epaint::ColorImage::filled([2, 3], epaint::Color32::WHITE),
            epaint::textures::TextureOptions::LINEAR,
        );
        for (index, timings) in [
            TextureUpdateTimings::default(),
            TextureUpdateTimings {
                create_texture_us: Some(0),
                write_texture_us: Some(123),
                mipmap_generate_us: None,
            },
            TextureUpdateTimings {
                create_texture_us: None,
                write_texture_us: Some(0),
                mipmap_generate_us: Some(456),
            },
        ]
        .into_iter()
        .enumerate()
        {
            observation.record(
                7,
                epaint::TextureId::Managed(index as u64),
                &delta,
                timings.mipmap_generate_us.is_some(),
                crate::atlas_diag::Site::AppliedNoPaint,
                timings,
            );
            let event = observation.updates.last().unwrap();
            assert_eq!(event.create_texture_us, timings.create_texture_us);
            assert_eq!(event.write_texture_us, timings.write_texture_us);
            assert_eq!(event.mipmap_generate_us, timings.mipmap_generate_us);
            assert_eq!(event.bytes, 24);
        }
        assert_eq!(observation.updates.len(), 3);
    }
}
