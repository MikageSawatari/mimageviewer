//! Presentation-only lifetime. No input, persistence, reducer state or timer.
use super::{
    display_materials::MaterialStatus,
    geometry::Rect,
    render_plan::{SurfacePlan, Transform},
};
use std::time::Duration;

// 2026-12-06 trial feedback: 0.15 s hold + 0.8 s fade (0.95 s) was too short to notice.
// DURATION must equal HOLD_SECONDS + FADE_SECONDS (checked by a unit test).
pub(crate) const HOLD_SECONDS: f64 = 0.4;
pub(crate) const FADE_SECONDS: f64 = 1.2;
pub(crate) const DURATION: Duration = Duration::from_millis(1600);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shape {
    pub width: u32,
    pub height: u32,
    pub surface: SurfacePlan,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ink {
    Dark,
    Accent,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Strip {
    pub rect: Rect,
    pub ink: Ink,
}
impl Strip {
    pub fn transform(self, surface: SurfacePlan) -> Transform {
        surface.drawing_transform(Transform {
            m11: self.rect.width,
            m12: 0.0,
            m21: 0.0,
            m22: self.rect.height,
            dx: self.rect.x,
            dy: self.rect.y,
        })
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Plan {
    pub shape: Shape,
    pub strips: Vec<Strip>,
}
impl Plan {
    pub fn new(shape: Shape, dpi: u32) -> Self {
        let width = f64::from(shape.width);
        let height = f64::from(shape.height);
        // Keep both colours even on very small items; all strips stay inside.
        let total = (4.0 * f64::from(dpi.max(1)) / 96.0).min(width.min(height) / 2.0);
        let dark = total / 4.0;
        let mut strips = Vec::with_capacity(8);
        for (rect, thickness, ink) in [
            (
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                },
                dark,
                Ink::Dark,
            ),
            (
                Rect {
                    x: dark,
                    y: dark,
                    width: width - 2.0 * dark,
                    height: height - 2.0 * dark,
                },
                total - dark,
                Ink::Accent,
            ),
        ] {
            for edge in [
                Rect {
                    height: thickness,
                    ..rect
                },
                Rect {
                    y: rect.y + rect.height - thickness,
                    height: thickness,
                    ..rect
                },
                Rect {
                    y: rect.y + thickness,
                    width: thickness,
                    height: rect.height - 2.0 * thickness,
                    ..rect
                },
                Rect {
                    x: rect.x + rect.width - thickness,
                    y: rect.y + thickness,
                    width: thickness,
                    height: rect.height - 2.0 * thickness,
                },
            ] {
                if edge.is_valid() {
                    strips.push(Strip { rect: edge, ink });
                }
            }
        }
        Self { shape, strips }
    }
}

pub(crate) trait Backend {
    type Visual;
    type Error;
    fn create(&mut self, plan: &Plan) -> Result<Self::Visual, Self::Error>;
    fn remove(&mut self, visual: Self::Visual) -> Result<(), Self::Error>;
}

pub(crate) enum Flash<V> {
    Off,
    Armed,
    Running {
        started: Duration,
        shape: Shape,
        visual: V,
    },
}
impl<V> Flash<V> {
    pub fn new(enabled: bool) -> Self {
        if enabled { Self::Armed } else { Self::Off }
    }

    /// Called only AFTER the ordinary image draw succeeds. Consume the arm
    /// before trying creation so even a rare error cannot restart on redraw.
    /// Dropping the item drops this owner together with its root visual.
    pub fn draw<B: Backend<Visual = V>>(
        &mut self,
        status: MaterialStatus,
        shape: Shape,
        dpi: u32,
        now: impl FnOnce() -> Duration,
        backend: &mut B,
    ) -> Result<(), B::Error> {
        match self {
            Self::Off => return Ok(()),
            Self::Armed if status == MaterialStatus::Loading => return Ok(()),
            Self::Armed => {
                *self = Self::Off;
                if status == MaterialStatus::Ready {
                    let visual = backend.create(&Plan::new(shape, dpi))?;
                    *self = Self::Running {
                        started: now(),
                        shape,
                        visual,
                    };
                }
                return Ok(());
            }
            Self::Running {
                started,
                shape: original,
                ..
            } => {
                if status == MaterialStatus::Ready
                    && *original == shape
                    && now().saturating_sub(*started) < DURATION
                {
                    return Ok(());
                }
            }
        }
        if let Self::Running { visual, .. } = std::mem::replace(self, Self::Off) {
            backend.remove(visual)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_surface_counter_transform_keeps_flash_thickness_in_client_pixels() {
        use crate::ref_board::geometry::Point;
        let surface = SurfacePlan::new(10000, 5000, 64).unwrap();
        let plan = Plan::new(
            Shape {
                width: 10000,
                height: 5000,
                surface,
            },
            144,
        );
        assert_eq!(plan.strips[0].rect.height, 1.5);
        for strip in plan.strips {
            let transform = strip.transform(surface);
            let parent = surface.visual_transform();
            let origin = parent.map(transform.map(Point { x: 0.0, y: 0.0 }));
            let end = parent.map(transform.map(Point { x: 1.0, y: 1.0 }));
            assert!(
                (origin.x - strip.rect.x).abs() < 1e-8 && (origin.y - strip.rect.y).abs() < 1e-8
            );
            assert!((end.x - strip.rect.x - strip.rect.width).abs() < 1e-8);
            assert!((end.y - strip.rect.y - strip.rect.height).abs() < 1e-8);
        }
    }
    #[derive(Default)]
    struct Recording {
        created: usize,
        removed: usize,
    }
    impl Backend for Recording {
        type Visual = ();
        type Error = std::convert::Infallible;
        fn create(&mut self, _: &Plan) -> Result<(), Self::Error> {
            self.created += 1;
            Ok(())
        }
        fn remove(&mut self, _: ()) -> Result<(), Self::Error> {
            self.removed += 1;
            Ok(())
        }
    }
    #[test]
    fn duration_is_hold_plus_fade() {
        let total = HOLD_SECONDS + FADE_SECONDS;
        assert!((DURATION.as_secs_f64() - total).abs() < 1e-9, "{total}");
    }
    #[test]
    fn surface_size_change_ends_flash_even_when_client_size_is_unchanged() {
        let mut backend = Recording::default();
        let mut flash = Flash::new(true);
        let first = Shape {
            width: 400,
            height: 200,
            surface: SurfacePlan::new(400, 200, 400).unwrap(),
        };
        flash
            .draw(
                MaterialStatus::Ready,
                first,
                96,
                || Duration::ZERO,
                &mut backend,
            )
            .unwrap();
        let smaller = Shape {
            surface: SurfacePlan::new(400, 200, 100).unwrap(),
            ..first
        };
        flash
            .draw(
                MaterialStatus::Ready,
                smaller,
                96,
                || Duration::from_millis(100),
                &mut backend,
            )
            .unwrap();
        flash
            .draw(
                MaterialStatus::Ready,
                first,
                96,
                || panic!("off flash must not read the clock"),
                &mut backend,
            )
            .unwrap();
        assert_eq!((backend.created, backend.removed), (1, 1));
    }
    #[test]
    fn failed_or_overbudget_material_consumes_the_arm_without_clock_or_visual_work() {
        for status in [MaterialStatus::Failed, MaterialStatus::OverBudget] {
            let mut backend = Recording::default();
            let mut flash = Flash::new(true);
            let shape = Shape {
                width: 80,
                height: 40,
                surface: SurfacePlan::new(80, 40, 100).unwrap(),
            };
            for status in [MaterialStatus::Loading, status, MaterialStatus::Ready] {
                flash
                    .draw(
                        status,
                        shape,
                        96,
                        || panic!("no flash can start"),
                        &mut backend,
                    )
                    .unwrap();
            }
            assert_eq!((backend.created, backend.removed), (0, 0));
        }
    }
    #[test]
    fn thin_two_colour_strips_stay_inside_small_large_and_downscaled_windows() {
        for (width, height, limit, dpi) in
            [(1, 1, 100, 96), (80, 40, 100, 144), (16384, 8192, 64, 192)]
        {
            let surface = SurfacePlan::new(width, height, limit).unwrap();
            let plan = Plan::new(
                Shape {
                    width,
                    height,
                    surface,
                },
                dpi,
            );
            assert!(plan.strips.len() <= 8);
            assert!(plan.strips.iter().any(|strip| strip.ink == Ink::Dark));
            assert!(plan.strips.iter().any(|strip| strip.ink == Ink::Accent));
            for strip in plan.strips {
                assert!(strip.rect.is_valid());
                assert!(strip.rect.x >= 0.0 && strip.rect.y >= 0.0);
                assert!(strip.rect.x + strip.rect.width <= f64::from(width));
                assert!(strip.rect.y + strip.rect.height <= f64::from(height));
            }
        }
    }
}
