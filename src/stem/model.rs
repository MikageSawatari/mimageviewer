use std::path::Path;

use half::f16;
use music_core::stem::{BINS, Complex32, FRAMES, LogMel, MEL_BANDS, MEL_FRAMES, PLANE, Stereo};
use ort::{session::Session, value::Tensor};

use super::{StemError, StemMode};
use crate::ai::runtime::{
    directml::{self, DirectMlOnlyError, DirectMlSessionLogs},
    sana_ort_environment,
};

pub(crate) trait StemModel {
    fn mode(&self) -> StemMode;
    fn drop_dc(&self) -> bool;
    fn masks(
        &mut self,
        chunk: &[Stereo],
        spectrum: &[Complex32],
        masks: &mut [Vec<Complex32>],
    ) -> Result<(), StemError>;
}

pub(crate) struct VocalModel {
    session: Session,
}

impl VocalModel {
    pub(crate) fn load(path: &Path) -> Result<Self, StemError> {
        Ok(Self {
            session: load_session(path)?,
        })
    }
}

impl StemModel for VocalModel {
    fn mode(&self) -> StemMode {
        StemMode::Vocals
    }
    fn drop_dc(&self) -> bool {
        true
    }

    fn masks(
        &mut self,
        _chunk: &[Stereo],
        spectrum: &[Complex32],
        masks: &mut [Vec<Complex32>],
    ) -> Result<(), StemError> {
        infer_masks(&mut self.session, StemMode::Vocals, spectrum, None, masks)
    }
}

pub(crate) struct FourPartModel {
    session: Session,
    log_mel: LogMel,
}

impl FourPartModel {
    pub(crate) fn load(path: &Path) -> Result<Self, StemError> {
        Ok(Self {
            session: load_session(path)?,
            log_mel: LogMel::new(),
        })
    }
}

impl StemModel for FourPartModel {
    fn mode(&self) -> StemMode {
        StemMode::Four
    }

    fn drop_dc(&self) -> bool {
        false
    }

    fn masks(
        &mut self,
        chunk: &[Stereo],
        spectrum: &[Complex32],
        masks: &mut [Vec<Complex32>],
    ) -> Result<(), StemError> {
        let mel = self.log_mel.process(chunk);
        infer_masks(
            &mut self.session,
            StemMode::Four,
            spectrum,
            Some(mel),
            masks,
        )
    }
}

fn load_session(path: &Path) -> Result<Session, StemError> {
    let result = (|| {
        let environment = sana_ort_environment().map_err(|_| StemError::GpuUnavailable)?;
        directml::create_session_directml_only_typed(
            environment,
            path,
            DirectMlSessionLogs::Redacted,
        )
        .map_err(|error| match error {
            DirectMlOnlyError::Provider(_) => StemError::GpuUnavailable,
            DirectMlOnlyError::Model(_) => StemError::Model,
        })
    })();
    if let Err(error) = &result {
        super::log_error(error);
    }
    result
}

fn check_input(input: &[f16]) -> Result<(), StemError> {
    if input.iter().any(|value| !value.is_finite()) {
        return Err(StemError::other("audio out of range"));
    }
    Ok(())
}

fn spectrum_input(spectrum: &[Complex32]) -> Result<Vec<f16>, StemError> {
    // Input order is L.re, L.im, R.re, R.im for both models.
    let mut input = vec![f16::ZERO; 4 * PLANE];
    for channel in 0..2 {
        for i in 0..PLANE {
            let z = spectrum[channel * PLANE + i];
            input[channel * 2 * PLANE + i] = f16::from_f32(z.re);
            input[(channel * 2 + 1) * PLANE + i] = f16::from_f32(z.im);
        }
    }
    check_input(&input)?;
    Ok(input)
}

fn unpack_masks(
    mode: StemMode,
    shape: &[i64],
    data: &[f16],
    masks: &mut [Vec<Complex32>],
) -> Result<(), StemError> {
    let (model_parts, kept): (usize, &[usize]) = match mode {
        StemMode::Vocals => (1, &[0]),
        StemMode::Four => (4, &[3, 0, 1]),
    };
    let planes = 4 * model_parts;
    if shape != [1, planes as i64, FRAMES as i64, BINS as i64]
        || data.len() != planes * PLANE
        || data.iter().any(|value| !value.is_finite())
    {
        return Err(StemError::Model);
    }
    // Output planes are [real/imaginary][model part][channel]. Keep vocals first;
    // the last output part is calculated as the residual by Separator.
    for (&part, mask) in kept.iter().zip(masks) {
        for channel in 0..2 {
            let re = (part * 2 + channel) * PLANE;
            let im = re + 2 * model_parts * PLANE;
            for i in 0..PLANE {
                mask[channel * PLANE + i] =
                    Complex32::new(data[re + i].to_f32(), data[im + i].to_f32());
            }
        }
    }
    Ok(())
}

fn infer_masks(
    session: &mut Session,
    mode: StemMode,
    spectrum: &[Complex32],
    mel: Option<&[f32]>,
    masks: &mut [Vec<Complex32>],
) -> Result<(), StemError> {
    let tensor = Tensor::from_array(([1usize, 4, FRAMES, BINS], spectrum_input(spectrum)?))
        .map_err(|_| StemError::Model)?;
    let inputs = if let Some(mel) = mel {
        let input: Vec<_> = mel.iter().map(|&value| f16::from_f32(value)).collect();
        check_input(&input)?;
        let mel_tensor = Tensor::from_array(([1usize, MEL_FRAMES, MEL_BANDS], input))
            .map_err(|_| StemError::Model)?;
        ort::inputs!["spectrum" => tensor, "mel" => mel_tensor]
    } else {
        ort::inputs!["spectrum" => tensor]
    };
    let outputs = {
        let _gpu_inference = crate::ai::gpu_pressure::GpuInferenceGuard::new();
        session.run(inputs)
    }
    // A lost device or full GPU memory, not a broken model file. The message may hold paths.
    .map_err(|error| StemError::Other(format!("inference: {:?}", error.code())))?;
    let (shape, data) = outputs
        .get("masks")
        .ok_or(StemError::Model)?
        .try_extract_tensor::<f16>()
        .map_err(|_| StemError::Model)?;
    unpack_masks(mode, shape.as_ref(), data, masks)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exactly representable in f16, with independent plane, frame and bin markers.
    const TEST_FRAMES: [usize; 4] = [0, 1, 400, FRAMES - 1];
    const TEST_BINS: [usize; 4] = [0, 1, 512, BINS - 1];

    fn marker(plane: usize, frame: usize, bin: usize) -> f32 {
        (1 + 64 * plane + 8 * frame + bin) as f32
    }

    #[test]
    fn stem_1406_spectrum_input_layout() {
        let mut spectrum = vec![Complex32::default(); 2 * PLANE];
        for channel in 0..2 {
            for (f, &frame) in TEST_FRAMES.iter().enumerate() {
                for (b, &bin) in TEST_BINS.iter().enumerate() {
                    spectrum[channel * PLANE + frame * BINS + bin] =
                        Complex32::new(marker(channel * 2, f, b), marker(channel * 2 + 1, f, b));
                }
            }
        }
        let input = spectrum_input(&spectrum).unwrap();
        assert_eq!(input.len(), 4 * PLANE);
        for plane in 0..4 {
            for (f, &frame) in TEST_FRAMES.iter().enumerate() {
                for (b, &bin) in TEST_BINS.iter().enumerate() {
                    assert_eq!(
                        input[plane * PLANE + frame * BINS + bin].to_f32(),
                        marker(plane, f, b)
                    );
                }
            }
        }
        spectrum[0].re = f32::NAN;
        assert_eq!(
            spectrum_input(&spectrum),
            Err(StemError::other("audio out of range"))
        );
    }

    #[test]
    fn stem_1406_mask_output_layout_and_validation() {
        // Per kept part: the real/imaginary planes for the left and right channels.
        let vocal_planes = [[(0, 2), (1, 3)]];
        let four_planes = [[(6, 14), (7, 15)], [(0, 8), (1, 9)], [(2, 10), (3, 11)]];
        for (mode, planes, expected) in [
            (StemMode::Vocals, 4, vocal_planes.as_slice()),
            (StemMode::Four, 16, four_planes.as_slice()),
        ] {
            let mut data = vec![f16::ZERO; planes * PLANE];
            for plane in 0..planes {
                for (f, &frame) in TEST_FRAMES.iter().enumerate() {
                    for (b, &bin) in TEST_BINS.iter().enumerate() {
                        data[plane * PLANE + frame * BINS + bin] =
                            f16::from_f32(marker(plane, f, b));
                    }
                }
            }
            let shape = [1, planes as i64, FRAMES as i64, BINS as i64];
            let mut masks = vec![vec![Complex32::default(); 2 * PLANE]; expected.len()];
            unpack_masks(mode, &shape, &data, &mut masks).unwrap();
            for (mask, channels) in masks.iter().zip(expected) {
                for (channel, &(re, im)) in channels.iter().enumerate() {
                    for (f, &frame) in TEST_FRAMES.iter().enumerate() {
                        for (b, &bin) in TEST_BINS.iter().enumerate() {
                            assert_eq!(
                                mask[channel * PLANE + frame * BINS + bin],
                                Complex32::new(marker(re, f, b), marker(im, f, b))
                            );
                        }
                    }
                }
            }
            let wrong_shape = [1, planes as i64, BINS as i64, FRAMES as i64];
            assert_eq!(
                unpack_masks(mode, &wrong_shape, &data, &mut masks),
                Err(StemError::Model)
            );
            // Even unused "other" output in Four mode must be finite.
            let plane = if mode == StemMode::Four { 4 } else { 0 };
            data[plane * PLANE] = f16::from_f32(f32::NAN);
            assert_eq!(
                unpack_masks(mode, &shape, &data, &mut masks),
                Err(StemError::Model)
            );
        }
    }
}
