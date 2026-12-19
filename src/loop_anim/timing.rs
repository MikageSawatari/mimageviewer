//! Pure loop clocks used to prepare rendering uniforms.
//!
//! WGSL receives the resulting sine/cosine, circle, redraw number and camera
//! weight. It only combines these with spatial terms (flow noise, root distance,
//! ripple radius). Consequently the time formulas have one production owner.

use std::f32::consts::{PI, TAU};

pub fn phase(turns: f64) -> f32 {
    let value = turns.rem_euclid(1.0) as f32;
    // f64 values immediately below 1 can round to 1 when narrowed.
    if value >= 1.0 { 0.0 } else { value }
}

pub fn frame_count(period_s: f32, fps: f32) -> u32 {
    (f64::from(period_s) * f64::from(fps)).round().max(2.0) as u32
}

#[allow(dead_code)] // Stage C's exporter samples this clock.
pub fn frame_phase(index: u32, count: u32) -> f32 {
    phase(f64::from(index) / f64::from(count.max(2)))
}

pub fn actual_period(period_s: f32, fps: f32) -> f32 {
    frame_count(period_s, fps) as f32 / fps
}

pub fn cycle_phase(phi: f32, cycles: u32) -> f32 {
    phase(f64::from(phi) * f64::from(cycles))
}

/// `[sin(theta), cos(theta)]`; spatial phase shifts use the addition formula.
pub fn cycle_sin_cos(phi: f32, cycles: u32) -> [f32; 2] {
    let (sin, cos) = (TAU * cycle_phase(phi, cycles)).sin_cos();
    [sin, cos]
}

pub fn turbulence_circle(phi: f32, cycles: u32, radius: f32) -> [f32; 2] {
    let [sin, cos] = cycle_sin_cos(phi, cycles);
    [radius * cos, radius * sin]
}

pub fn camera_weight(phi: f32) -> f32 {
    (1.0 - cycle_sin_cos(phi, 1)[1]) * 0.5
}

pub fn line_boil_switches(period_s: f32, rate: f32, drawings: u32) -> u32 {
    let drawings = drawings.max(1);
    drawings * ((period_s * rate / drawings as f32).round() as u32).max(1)
}

pub fn line_boil_index(phi: f32, switches: u32, drawings: u32) -> u32 {
    ((phase(f64::from(phi)) * switches as f32).floor() as u32) % drawings.max(1)
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowPhases {
    pub phase: [f32; 2],
    pub weight: [f32; 2],
}

/// The shader owns the eta-dependent spatial operation for both flow modes.
/// This pure oracle exists only in tests, so production does not duplicate it.
#[cfg(test)]
pub fn flow_phases(base_phase: f32, eta: f32) -> FlowPhases {
    let a = phase(f64::from(base_phase) + f64::from(eta));
    let b = phase(f64::from(a) + 0.5);
    FlowPhases {
        phase: [a, b],
        weight: [flow_weight(a), flow_weight(b)],
    }
}

/// Test oracle for render.wgsl's source-position permissions and normalization.
/// `None` means use the unshifted sample (p-delta), rather than either phase.
/// Each moving value is 1 - freeze_at(q) * freeze_enabled.
#[cfg(test)]
pub fn flow_sample_weights(flow: FlowPhases, moving: [f32; 2], mask: [f32; 2]) -> Option<[f32; 2]> {
    let weights: [f32; 2] = std::array::from_fn(|i| flow.weight[i] * moving[i] * mask[i]);
    let sum = weights[0] + weights[1];
    (sum >= 1e-4).then(|| weights.map(|w| w / sum))
}

#[cfg(test)]
fn flow_weight(value: f32) -> f32 {
    1.0 - (2.0 * value - 1.0).abs()
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)] // Stage D particle uniforms.
pub struct ParticlePhase {
    pub age: f32,
    pub generation: u32,
}

#[allow(dead_code)] // Stage D particle uniforms.
pub fn particle_phase(phi: f32, cycles: u32, offset: f32) -> ParticlePhase {
    let cycles = cycles.max(1);
    let turns = f64::from(phase(f64::from(phi))) * f64::from(cycles) + f64::from(offset);
    ParticlePhase {
        age: phase(turns),
        generation: turns.floor().rem_euclid(f64::from(cycles)) as u32,
    }
}

#[allow(dead_code)] // Stage D particle uniforms.
pub fn particle_envelope(age: f32) -> f32 {
    (PI * age).sin().max(0.0).powi(2)
}

#[allow(dead_code)] // Stage D sparkle uniforms.
pub fn sparkle_phase(phi: f32, cycles: u32, offset: f32) -> f32 {
    phase(f64::from(phi) * f64::from(cycles) + f64::from(offset))
}

#[allow(dead_code)] // Stage D light sweep uniforms.
pub fn light_sweep_position(phi: f32, cycles: u32, span: f32, margin: f32) -> f32 {
    cycle_phase(phi, cycles) * (span + 2.0 * margin) - margin
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.0001, "{a} != {b}");
    }

    #[test]
    fn frame_rounding_and_real_duration_match_half_frame_bound() {
        assert_eq!(frame_count(0.01, 20.0), 2);
        for fps in [12.5, 20.0, 24.0, 25.0, 30.0, 50.0, 60.0] {
            for tenth in 10..=100 {
                let period = tenth as f32 * 0.1;
                assert!((actual_period(period, fps) - period).abs() <= 0.5 / fps + 0.00001);
                let count = frame_count(period, fps);
                assert_eq!(frame_phase(0, count), 0.0);
                assert!(frame_phase(count - 1, count) < 1.0);
                assert_eq!(frame_phase(count, count), 0.0);
            }
        }
    }

    #[test]
    fn redraws_are_evenly_spaced_and_cyclic() {
        for drawings in 2..=4 {
            for rate in [4.0, 8.0, 24.0] {
                let switches = line_boil_switches(3.1, rate, drawings);
                assert_eq!(switches % drawings, 0);
                assert!(switches >= drawings);
                for i in 0..switches {
                    assert_eq!(
                        line_boil_index((i as f32 + 0.5) / switches as f32, switches, drawings),
                        i % drawings
                    );
                }
                assert_eq!(line_boil_index(1.0, switches, drawings), 0);
                assert_eq!(line_boil_index(0.99999, switches, drawings), drawings - 1);
            }
        }
        assert_eq!(line_boil_switches(0.01, 4.0, 4), 4);
    }

    #[test]
    fn flow_weights_sum_to_one_and_wrap_at_zero_weight() {
        for i in 0..2000 {
            let flow = flow_phases(i as f32 / 2000.0, 0.137);
            close(flow.weight[0] + flow.weight[1], 1.0);
        }
        for eta in [0.0, 0.137, 0.75] {
            let first = flow_phases(1.0 - eta, eta);
            close(first.weight[0], 0.0);
            let second = flow_phases(1.5 - eta, eta);
            close(second.weight[1], 0.0);
        }
    }

    #[test]
    fn flow_sample_permissions_renormalize_or_use_unshifted_fallback() {
        let flow = flow_phases(0.25, 0.);
        assert_eq!(
            flow_sample_weights(flow, [0., 1.], [1., 1.]),
            Some([0., 1.])
        );
        assert_eq!(
            flow_sample_weights(flow, [1., 1.], [0., 1.]),
            Some([0., 1.])
        );
        assert_eq!(flow_sample_weights(flow, [0., 0.], [1., 1.]), None);
        assert_eq!(flow_sample_weights(flow, [1., 1.], [1e-5, 1e-5]), None);
        let weights = flow_sample_weights(flow, [0.5, 1.], [0.25, 0.5]).unwrap();
        close(weights[0], 0.2);
        close(weights[1], 0.8);
        close(weights.iter().sum(), 1.);
    }

    #[test]
    fn continuous_time_uniforms_close_at_cycles_boundaries() {
        for cycles in [1, 16] {
            for axis in 0..2 {
                close(
                    cycle_sin_cos(0.0, cycles)[axis],
                    cycle_sin_cos(1.0, cycles)[axis],
                );
                assert!(
                    (turbulence_circle(0.0, cycles, 3.0)[axis]
                        - turbulence_circle(0.999999, cycles, 3.0)[axis])
                        .abs()
                        < 0.001
                );
            }
            close(
                sparkle_phase(0.0, cycles, 0.37),
                sparkle_phase(1.0, cycles, 0.37),
            );
            assert_eq!(
                particle_phase(0.0, cycles, 0.37),
                particle_phase(1.0, cycles, 0.37)
            );
            let start = particle_phase(0.0, cycles, 0.37);
            let end = particle_phase(0.999999, cycles, 0.37);
            assert_eq!(start.generation, end.generation);
            close(start.age, end.age);
        }
        close(camera_weight(0.0), 0.0);
        close(camera_weight(0.5), 1.0);
        close(camera_weight(0.999999), 0.0);
        close(particle_envelope(0.0), 0.0);
        close(particle_envelope(1.0), 0.0);
        close(particle_envelope(0.5), 1.0);
    }

    #[test]
    fn sweep_starts_and_ends_outside_image() {
        for cycles in [1, 16] {
            let start = light_sweep_position(0.0, cycles, 1.4, 0.2);
            let end = light_sweep_position(0.999999, cycles, 1.4, 0.2);
            close(start, -0.2);
            assert!(end > 1.4 + 0.199);
        }
    }
}
