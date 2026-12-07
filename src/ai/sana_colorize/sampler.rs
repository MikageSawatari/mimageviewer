//! Deterministic host-side part of the v1 sampler. Arithmetic and RNG follow
//! the research ort-trial exactly; changing them requires a sampler-key bump.

use crate::ai::AiError;

pub(super) const STEPS: usize = 20;
pub(super) const CACHE_THRESHOLD: f32 = 0.15;

#[derive(Clone, Debug)]
pub(super) struct HostTensor {
    pub shape: Vec<i64>,
    pub data: Vec<f32>,
}

impl HostTensor {
    pub fn twice(&self) -> Self {
        let mut shape = self.shape.clone();
        shape[0] *= 2;
        let mut data = self.data.clone();
        data.extend_from_slice(&self.data);
        Self { shape, data }
    }

    pub fn expect_shape(&self, shape: &[i64], name: &str) -> Result<(), AiError> {
        let len = shape.iter().try_fold(1usize, |n, &dimension| {
            usize::try_from(dimension)
                .ok()
                .and_then(|d| n.checked_mul(d))
        });
        if self.shape != shape || len != Some(self.data.len()) {
            return Err(AiError::ImageProcessing(format!(
                "Sana {name}: unexpected tensor {:?} ({} values), expected {shape:?}",
                self.shape,
                self.data.len()
            )));
        }
        if self.data.iter().any(|value| !value.is_finite()) {
            return Err(AiError::ImageProcessing(format!(
                "Sana {name}: non-finite values"
            )));
        }
        Ok(())
    }
}

/// The reference shifts the schedule endpoint before interpolation, and shifts
/// each interpolated sigma a second time. Keep that order for identical output.
pub(super) fn sigmas() -> Vec<f32> {
    let shift = 3.0f32;
    let shifted = |s: f32| shift * s / (1. + (shift - 1.) * s);
    let end = shifted(1. / 1000.);
    let mut values: Vec<f32> = (0..STEPS)
        .map(|i| shifted(1. + (end - 1.) * i as f32 / (STEPS - 1) as f32))
        .collect();
    values.push(0.);
    values
}

/// xorshift64* and f64 Box-Muller; cast only the final normal samples to f32.
pub(super) fn noise(w: usize, h: usize) -> HostTensor {
    let n = 32 * (h / 32) * (w / 32);
    let seed = 0u64;
    let mut state = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    let mut uniform = || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        ((state.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut data = Vec::with_capacity(n);
    while data.len() < n {
        let (a, b) = (uniform(), uniform());
        let r = (-2.0 * a.ln()).sqrt();
        data.push((r * (std::f64::consts::TAU * b).cos()) as f32);
        if data.len() < n {
            data.push((r * (std::f64::consts::TAU * b).sin()) as f32);
        }
    }
    HostTensor {
        shape: vec![1, 32, (h / 32) as i64, (w / 32) as i64],
        data,
    }
}

pub(super) fn grayscale_input(w: usize, h: usize, luma: &[u8]) -> Result<HostTensor, AiError> {
    if w == 0
        || h == 0
        || w % 32 != 0
        || h % 32 != 0
        || w > 1536
        || h > 1536
        || w.checked_mul(h) != Some(luma.len())
    {
        return Err(AiError::ImageProcessing(
            "Invalid Sana input dimensions or buffer".into(),
        ));
    }
    let channel: Vec<f32> = luma
        .iter()
        .map(|&value| (value as f32 / 255. - 0.5) / 0.5)
        .collect();
    let mut data = Vec::with_capacity(channel.len() * 3);
    for _ in 0..3 {
        data.extend_from_slice(&channel);
    }
    Ok(HostTensor {
        shape: vec![1, 3, h as i64, w as i64],
        data,
    })
}

/// Conditional batch first, unconditional second. Only the first receives tags.
pub(super) fn tag_batch(tags: [u8; 5]) -> Vec<i64> {
    tags.into_iter().map(i64::from).chain([0; 5]).collect()
}

pub(super) fn euler_step(
    z: &mut HostTensor,
    velocity: &HostTensor,
    dt: f32,
) -> Result<(), AiError> {
    let mut shape = z.shape.clone();
    shape[0] *= 2;
    velocity.expect_shape(&shape, "velocity")?;
    let half = velocity.data.len() / 2;
    for (k, value) in z.data.iter_mut().enumerate() {
        let (conditional, unconditional) = (velocity.data[k], velocity.data[half + k]);
        *value += dt * (unconditional + 2.0 * (conditional - unconditional));
    }
    Ok(())
}

struct CachedResidual {
    r0: HostTensor,
    tail: HostTensor,
}

#[derive(Default)]
pub(super) struct StepCache {
    residual: Option<CachedResidual>,
    consecutive_skips: usize,
}

impl StepCache {
    pub fn reuse(
        &mut self,
        h0: &HostTensor,
        r0: &HostTensor,
        threshold: f32,
    ) -> Option<HostTensor> {
        if threshold <= 0. || self.consecutive_skips >= 2 {
            return None;
        }
        let cached = self.residual.as_ref()?;
        if cached.r0.shape != r0.shape
            || cached.tail.shape != h0.shape
            || cached.r0.data.len() != r0.data.len()
            || cached.tail.data.len() != h0.data.len()
            || r0.data.is_empty()
        {
            return None;
        }
        let numerator = r0
            .data
            .iter()
            .zip(&cached.r0.data)
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            / r0.data.len() as f32;
        let denominator =
            cached.r0.data.iter().map(|a| a.abs()).sum::<f32>() / cached.r0.data.len() as f32;
        if !(numerator / denominator.max(1e-8) < threshold) {
            return None;
        }
        self.consecutive_skips += 1;
        Some(HostTensor {
            shape: h0.shape.clone(),
            data: h0
                .data
                .iter()
                .zip(&cached.tail.data)
                .map(|(a, b)| a + b)
                .collect(),
        })
    }

    pub fn record(&mut self, h0: &HostTensor, r0: HostTensor, hn: &HostTensor) {
        self.residual = Some(CachedResidual {
            r0,
            tail: HostTensor {
                shape: h0.shape.clone(),
                data: hn.data.iter().zip(&h0.data).map(|(a, b)| a - b).collect(),
            },
        });
        self.consecutive_skips = 0;
    }
}

pub(super) fn rgb_bytes(rgb: &HostTensor, w: usize, h: usize) -> Result<Vec<u8>, AiError> {
    rgb.expect_shape(&[1, 3, h as i64, w as i64], "decode output")?;
    let pixels = w * h;
    let mut bytes = Vec::with_capacity(pixels * 3);
    for index in 0..pixels {
        for channel in 0..3 {
            bytes.push((rgb.data[channel * pixels + index].clamp(0., 1.) * 255.).round() as u8);
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tensor(values: &[f32]) -> HostTensor {
        HostTensor {
            shape: vec![1, values.len() as i64],
            data: values.to_vec(),
        }
    }

    #[test]
    fn sampler_schedule_is_descending_with_reference_endpoint() {
        let s = sigmas();
        assert_eq!(s.len(), 21);
        assert_eq!(s[0], 1.);
        assert_eq!(s[20], 0.);
        assert!((s[19] - 0.0089285).abs() < 0.000001);
        assert!(s.windows(2).all(|pair| pair[0] > pair[1]));
    }

    #[test]
    fn seed_zero_noise_matches_research_dump() {
        // First eight little-endian f32 samples in ort-trial
        // dump75_512x736_dml_int8/noise.f32 (also identical in dump_run5_plain).
        let expected = [
            0xbf41fe49, 0xbfb37646, 0xbe87449f, 0x3f417381, 0x3efb9e29, 0xc0165330, 0xbe97c978,
            0xbf11c844,
        ];
        let generated = noise(32, 32);
        assert_eq!(generated.shape, [1, 32, 1, 1]);
        for (actual, expected) in generated.data.iter().zip(expected) {
            assert_eq!(actual.to_bits(), expected);
        }
        assert_eq!(generated.data, noise(32, 32).data);
    }

    #[test]
    fn input_channels_and_cfg_batch_order_match_reference() {
        let mut luma = vec![255; 32 * 32];
        luma[0] = 0;
        let input = grayscale_input(32, 32, &luma).unwrap();
        assert_eq!(input.shape, [1, 3, 32, 32]);
        assert_eq!(&input.data[..1024], &input.data[1024..2048]);
        assert_eq!(input.data[0], -1.);
        assert_eq!(input.data[1], 1.);
        assert_eq!(input.twice().shape, [2, 3, 32, 32]);
        assert_eq!(tag_batch([1, 2, 3, 4, 5]), [1, 2, 3, 4, 5, 0, 0, 0, 0, 0]);
        let mut z = tensor(&[1., 2.]);
        let velocity = HostTensor {
            shape: vec![2, 2],
            data: vec![3., 4., 1., 2.],
        };
        euler_step(&mut z, &velocity, -0.5).unwrap();
        assert_eq!(z.data, [-1.5, -1.]);
        assert!(grayscale_input(31, 32, &luma).is_err());
        assert!(grayscale_input(32, 32, &[]).is_err());
    }

    #[test]
    fn cache_reuses_last_full_residual_at_most_twice() {
        let mut cache = StepCache::default();
        let h0 = tensor(&[2., 4.]);
        let r0 = tensor(&[1., 1.]);
        assert!(cache.reuse(&h0, &r0, CACHE_THRESHOLD).is_none());
        cache.record(&h0, r0.clone(), &tensor(&[5., 9.]));
        let next = tensor(&[3., 5.]);
        assert_eq!(
            cache
                .reuse(&next, &tensor(&[1.1, 1.1]), CACHE_THRESHOLD)
                .unwrap()
                .data,
            [6., 10.]
        );
        assert!(cache.reuse(&next, &r0, CACHE_THRESHOLD).is_some());
        assert!(cache.reuse(&next, &r0, CACHE_THRESHOLD).is_none());
        cache.record(&next, r0.clone(), &tensor(&[7., 11.]));
        assert!(cache.reuse(&next, &r0, 0.).is_none());
        assert!(
            cache
                .reuse(&next, &tensor(&[1.2, 1.2]), CACHE_THRESHOLD)
                .is_none()
        );
        assert!(cache.reuse(&next, &r0, CACHE_THRESHOLD).is_some());
    }

    #[test]
    fn cache_compares_to_last_full_step_and_handles_zero_residual() {
        let mut cache = StepCache::default();
        let h0 = tensor(&[1., 2.]);
        cache.record(&h0, tensor(&[1., 1.]), &tensor(&[3., 5.]));
        assert!(
            cache
                .reuse(&h0, &tensor(&[1.1, 1.1]), CACHE_THRESHOLD)
                .is_some()
        );
        // A skipped step must not become the comparison baseline.
        assert!(
            cache
                .reuse(&h0, &tensor(&[1.2, 1.2]), CACHE_THRESHOLD)
                .is_none()
        );
        cache.record(&h0, tensor(&[0., 0.]), &tensor(&[3., 5.]));
        assert!(
            cache
                .reuse(&h0, &tensor(&[0., 0.]), CACHE_THRESHOLD)
                .is_some()
        );
        assert!(
            cache
                .reuse(&h0, &tensor(&[1e-7, 1e-7]), CACHE_THRESHOLD)
                .is_none()
        );
    }

    #[test]
    fn decoded_rgb_is_interleaved_clamped_and_rejects_nan() {
        let mut rgb = HostTensor {
            shape: vec![1, 3, 1, 2],
            data: vec![-0.1, 1.1, 0.5, 0., 1., 0.25],
        };
        assert_eq!(rgb_bytes(&rgb, 2, 1).unwrap(), [0, 128, 255, 255, 0, 64]);
        rgb.data[0] = f32::NAN;
        assert!(rgb_bytes(&rgb, 2, 1).is_err());
    }
}
