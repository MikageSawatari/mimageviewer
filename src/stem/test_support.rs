use super::{StemData, StemMode, opus::OpusEncoder};
use music_core::stem::{RATE, Stereo};
use std::sync::Arc;

pub(crate) struct FakeModel(pub(crate) StemMode);

impl super::model::StemModel for FakeModel {
    fn mode(&self) -> StemMode {
        self.0
    }
    fn drop_dc(&self) -> bool {
        false
    }
    fn masks(
        &mut self,
        chunk: &[Stereo],
        _: &[music_core::stem::Complex32],
        masks: &mut [Vec<music_core::stem::Complex32>],
    ) -> Result<(), super::StemError> {
        assert_eq!(chunk.len(), music_core::stem::CHUNK);
        let gains: &[f32] = match self.0 {
            StemMode::Vocals => &[0.5],
            StemMode::Four => &[0.4, 0.3, 0.2],
        };
        assert_eq!(masks.len(), gains.len());
        for (mask, &gain) in masks.iter_mut().zip(gains) {
            mask.fill(music_core::stem::Complex32::new(gain, 0.0));
        }
        Ok(())
    }
}

pub(crate) fn tone(part: usize, time: f64) -> Stereo {
    let tau = std::f64::consts::TAU;
    let frequencies = [311.0, 1913.0, 733.7, 2701.0];
    let f = frequencies[part];
    let envelope = 0.7 + 0.3 * (tau * (2.0 + part as f64) * time).sin();
    let wave = |phase: f64| {
        (envelope
            * (0.18 * (tau * f * time + phase).sin()
                + 0.07 * (tau * (f * 1.31) * time + phase).sin())) as f32
    };
    [wave(0.0), wave(0.6)]
}

pub(crate) fn data(mode: StemMode, frames: usize, origin_secs: f64) -> Arc<StemData> {
    let count = mode.predicted_parts() + 1;
    let mut parts = Vec::new();
    let mut frames_48k = 0;
    for part in 0..count {
        let samples = (0..frames)
            .map(|i| tone(part, i as f64 / RATE as f64))
            .collect::<Vec<_>>();
        let mut encoder = OpusEncoder::new().unwrap();
        for batch in samples.chunks(1003) {
            encoder.push(batch).unwrap();
        }
        let (len, encoded) = encoder.finish().unwrap();
        frames_48k = len;
        parts.push(encoded);
    }
    Arc::new(StemData {
        mode,
        origin_secs,
        frames_48k,
        parts,
    })
}
