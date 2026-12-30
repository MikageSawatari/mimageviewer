use std::path::Path;

use half::f16;
use music_core::stem::{BINS, Complex32, FRAMES, PLANE};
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
        spectrum: &[Complex32],
        masks: &mut [Vec<Complex32>],
    ) -> Result<(), StemError>;
}

pub(crate) struct VocalModel {
    session: Session,
}

impl VocalModel {
    pub(crate) fn load(path: &Path) -> Result<Self, StemError> {
        let result = (|| {
            let environment = sana_ort_environment().map_err(|_| StemError::GpuUnavailable)?;
            let session = directml::create_session_directml_only_typed(
                environment,
                path,
                DirectMlSessionLogs::Redacted,
            )
            .map_err(|error| match error {
                DirectMlOnlyError::Provider(_) => StemError::GpuUnavailable,
                DirectMlOnlyError::Model(_) => StemError::Model,
            })?;
            Ok(Self { session })
        })();
        if let Err(error) = &result {
            super::log_error(error);
        }
        result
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
        spectrum: &[Complex32],
        masks: &mut [Vec<Complex32>],
    ) -> Result<(), StemError> {
        // Input order is L.re, L.im, R.re, R.im.
        let mut input = vec![f16::ZERO; 4 * PLANE];
        for channel in 0..2 {
            for i in 0..PLANE {
                let z = spectrum[channel * PLANE + i];
                input[channel * 2 * PLANE + i] = f16::from_f32(z.re);
                input[(channel * 2 + 1) * PLANE + i] = f16::from_f32(z.im);
            }
        }
        if input.iter().any(|value| !value.is_finite()) {
            return Err(StemError::other("audio out of range"));
        }
        let tensor =
            Tensor::from_array(([1usize, 4, FRAMES, BINS], input)).map_err(|_| StemError::Model)?;
        let inputs = ort::inputs!["spectrum" => tensor];
        let outputs = {
            let _gpu_inference = crate::ai::gpu_pressure::GpuInferenceGuard::new();
            self.session.run(inputs)
        }
        // A lost device or full GPU memory, not a broken model file. The message may hold paths.
        .map_err(|error| StemError::Other(format!("inference: {:?}", error.code())))?;
        let (shape, data) = outputs
            .get("masks")
            .ok_or(StemError::Model)?
            .try_extract_tensor::<f16>()
            .map_err(|_| StemError::Model)?;
        if shape.as_ref() != [1, 4, FRAMES as i64, BINS as i64]
            || data.iter().any(|value| !value.is_finite())
        {
            return Err(StemError::Model);
        }
        // Output order is L.re, R.re, L.im, R.im.
        for channel in 0..2 {
            for i in 0..PLANE {
                masks[0][channel * PLANE + i] = Complex32::new(
                    data[channel * PLANE + i].to_f32(),
                    data[(channel + 2) * PLANE + i].to_f32(),
                );
            }
        }
        Ok(())
    }
}
