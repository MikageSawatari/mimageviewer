//! Worker-only haruka-tagger inference. The job owns runtime initialization and
//! its LocalAiActivityLease; this module borrows the runtime for one image only.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use image::{DynamicImage, Rgb, RgbImage};
use ort::value::{TensorElementType, ValueType};
use serde::Deserialize;

use super::AiError;
use super::runtime::AiRuntime;

pub const INPUT_SIZE: usize = 448;
pub const OUTPUT_TAGS: usize = 98_782;
pub const SCORE_FLOOR: f32 = 0.2;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaggerCategory {
    General,
    Character,
    Copyright,
}
impl TaggerCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Character => "character",
            Self::Copyright => "copyright",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaggerTag {
    pub tag: String,
    pub category: TaggerCategory,
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaggerOutput {
    /// General, sensitive, questionable, explicit; each is an independent sigmoid.
    pub ratings: [f32; 4],
    pub tags: Vec<TaggerTag>,
}

#[derive(Debug)]
struct VocabularyEntry {
    tag: String,
    category: Option<TaggerCategory>,
}

/// Immutable model vocabulary, loaded exactly once by the job's worker.
#[derive(Debug)]
pub struct TaggerMetadata {
    entries: Vec<VocabularyEntry>,
    rating_indices: [usize; 4],
}

#[derive(Deserialize)]
struct RawMetadata {
    total_tags: usize,
    idx_to_tag: HashMap<String, String>,
    tag_to_category: HashMap<String, String>,
}

fn invalid(message: impl Into<String>) -> AiError {
    AiError::ImageProcessing(format!("Tagger: {}", message.into()))
}

impl TaggerMetadata {
    /// Synchronous worker-only I/O. Production accepts only the fixed vocabulary.
    pub fn load(path: &Path) -> Result<Self, AiError> {
        let _perf = TaggerPerf::new("metadata_load");
        let bytes = std::fs::read(path)?;
        Self::parse(&bytes, OUTPUT_TAGS)
    }

    fn parse(bytes: &[u8], expected: usize) -> Result<Self, AiError> {
        let raw: RawMetadata = serde_json::from_slice(bytes)
            .map_err(|error| invalid(format!("invalid metadata JSON: {error}")))?;
        if raw.total_tags != expected || raw.idx_to_tag.len() != expected {
            return Err(invalid(
                "metadata vocabulary length does not match model output",
            ));
        }
        let mut entries = Vec::with_capacity(expected);
        let mut names = HashSet::with_capacity(expected);
        let mut rating_indices = [None; 4];
        for index in 0..expected {
            let tag = raw
                .idx_to_tag
                .get(&index.to_string())
                .ok_or_else(|| invalid(format!("missing vocabulary index {index}")))?;
            if tag.is_empty() || !names.insert(tag.as_str()) {
                return Err(invalid("empty or duplicate vocabulary tag"));
            }
            let category = raw
                .tag_to_category
                .get(tag)
                .ok_or_else(|| invalid(format!("missing category for {tag}")))?;
            if let Some(rating) = ["rating_g", "rating_s", "rating_q", "rating_e"]
                .iter()
                .position(|name| *name == tag.as_str())
            {
                if category != "rating" {
                    return Err(invalid(format!("invalid rating category for {tag}")));
                }
                rating_indices[rating] = Some(index);
            }
            entries.push(VocabularyEntry {
                tag: tag.clone(),
                category: match category.as_str() {
                    "general" => Some(TaggerCategory::General),
                    "character" => Some(TaggerCategory::Character),
                    "copyright" => Some(TaggerCategory::Copyright),
                    // Artist, year, rating and any other category are never tags.
                    _ => None,
                },
            });
        }
        let rating_indices =
            rating_indices.map(|index| index.ok_or_else(|| invalid("missing rating tag")));
        let [g, s, q, e] = rating_indices;
        Ok(Self {
            entries,
            rating_indices: [g?, s?, q?, e?],
        })
    }

    fn decode_logits(&self, logits: &[f32]) -> Result<TaggerOutput, AiError> {
        if logits.len() != self.entries.len() || logits.iter().any(|value| !value.is_finite()) {
            return Err(invalid("invalid logits length or non-finite output"));
        }
        let ratings = self.rating_indices.map(|index| sigmoid(logits[index]));
        let tags = self
            .entries
            .iter()
            .zip(logits)
            .filter_map(|(entry, &logit)| {
                let category = entry.category?;
                let score = sigmoid(logit);
                (score >= SCORE_FLOOR).then(|| TaggerTag {
                    tag: entry.tag.clone(),
                    category,
                    score,
                })
            })
            .collect();
        Ok(TaggerOutput { ratings, tags })
    }
}

fn sigmoid(value: f32) -> f32 {
    if value >= 0.0 {
        1.0 / (1.0 + (-value).exp())
    } else {
        let exp = value.exp();
        exp / (1.0 + exp)
    }
}

/// Borrow the shared external session only for this image's inference. Session
/// loading and CPU fallback remain owned by AiRuntime, with no extra GPU gate.
pub fn infer(
    runtime: &AiRuntime,
    metadata: &TaggerMetadata,
    image: &DynamicImage,
    model_path: &Path,
) -> Result<TaggerOutput, AiError> {
    let input = {
        let _perf = TaggerPerf::new("preprocess");
        preprocess(image)?
    };
    let logits = runtime.with_external_session(model_path, |session| {
        if session.inputs().len() != 1 || session.outputs().len() != 1 {
            return Err(invalid("expected one input and one output"));
        }
        validate_tensor(session.inputs()[0].dtype(), &[1, 3, 448, 448], "input")?;
        validate_tensor(
            session.outputs()[0].dtype(),
            &[1, OUTPUT_TAGS as i64],
            "output",
        )?;
        let input_name = session.inputs()[0].name().to_owned();
        let output_name = session.outputs()[0].name().to_owned();
        let _perf = TaggerPerf::new("inference");
        let tensor =
            ort::value::Tensor::from_array(([1usize, 3, INPUT_SIZE, INPUT_SIZE], input))
                .map_err(|error| AiError::ort_status(&error, format!("Tagger input: {error}")))?;
        let outputs = session
            .run(ort::inputs![input_name.as_str() => tensor])
            .map_err(|error| AiError::ort_status(&error, format!("Tagger run: {error}")))?;
        let output = outputs
            .get(output_name.as_str())
            .ok_or_else(|| invalid("missing model output"))?;
        let (shape, values) = output
            .try_extract_tensor::<f32>()
            .map_err(|error| AiError::ort_status(&error, format!("Tagger logits: {error}")))?;
        if shape.as_ref() != [1, OUTPUT_TAGS as i64] || values.len() != OUTPUT_TAGS {
            return Err(invalid("expected logits shape [1, 98782]"));
        }
        Ok(values.to_vec())
    })?;
    let _perf = TaggerPerf::new("postprocess");
    metadata.decode_logits(&logits)
}

fn validate_tensor(ty: &ValueType, expected: &[i64], role: &str) -> Result<(), AiError> {
    match ty {
        ValueType::Tensor {
            ty: TensorElementType::Float32,
            shape,
            ..
        } if valid_batch_shape(shape.as_ref(), expected) => Ok(()),
        _ => Err(invalid(format!("unexpected {role} type or shape: {ty:?}"))),
    }
}

// Model declarations may use a symbolic batch (-1); every actual run uses one
// image and still validates its returned tensor as [1, OUTPUT_TAGS].
fn valid_batch_shape(shape: &[i64], expected: &[i64]) -> bool {
    shape.len() == expected.len()
        && matches!(shape.first(), Some(-1 | 1))
        && shape[1..] == expected[1..]
}

/// Pillow-compatible white composite, bicubic letterbox and ImageNet NCHW.
/// Keep source alpha until compositing; the caption resize_rgb path drops it.
pub fn preprocess(image: &DynamicImage) -> Result<Vec<f32>, AiError> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    if width == 0 || height == 0 {
        return Err(invalid("empty image"));
    }
    let rgb = match image {
        DynamicImage::ImageRgb8(rgb) => rgb.clone(),
        _ => {
            let rgba = image.to_rgba8();
            RgbImage::from_fn(width as u32, height as u32, |x, y| {
                let pixel = rgba.get_pixel(x, y).0;
                let alpha = u32::from(pixel[3]);
                Rgb(std::array::from_fn(|channel| {
                    ((u32::from(pixel[channel]) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
                }))
            })
        }
    };
    let scale = (INPUT_SIZE as f64 / width as f64).min(INPUT_SIZE as f64 / height as f64);
    let out_width = ((width as f64 * scale) as usize).max(1);
    let out_height = ((height as f64 * scale) as usize).max(1);
    let resized = resize_bicubic(&rgb, out_width, out_height);
    let (left, top) = ((INPUT_SIZE - out_width) / 2, (INPUT_SIZE - out_height) / 2);
    let plane = INPUT_SIZE * INPUT_SIZE;
    let mut input = vec![0.0; plane * 3];
    for channel in 0..3 {
        input[channel * plane..(channel + 1) * plane].fill((1.0 - MEAN[channel]) / STD[channel]);
    }
    for y in 0..out_height {
        for x in 0..out_width {
            let pixel = resized.get_pixel(x as u32, y as u32).0;
            let index = (y + top) * INPUT_SIZE + x + left;
            for channel in 0..3 {
                input[channel * plane + index] =
                    (pixel[channel] as f32 / 255.0 - MEAN[channel]) / STD[channel];
            }
        }
    }
    Ok(input)
}

// Pillow's 8-bit RGB resize rounds/clamps after each separable pass. Applying
// image::resize's floating intermediate changes edge pixels and model inputs.
const PRECISION: i64 = 1 << 22;
struct Coefficients {
    start: usize,
    weights: Vec<i64>,
}
fn coefficients(input: usize, output: usize) -> Vec<Coefficients> {
    let scale = input as f64 / output as f64;
    let filter_scale = scale.max(1.0);
    let support = 2.0 * filter_scale;
    (0..output)
        .map(|index| {
            let center = (index as f64 + 0.5) * scale;
            let start = ((center - support + 0.5) as isize).max(0) as usize;
            let end = ((center + support + 0.5) as usize).min(input);
            let weights: Vec<f64> = (start..end)
                .map(|sample| {
                    let x = ((sample as f64 - center + 0.5) / filter_scale).abs();
                    if x < 1.0 {
                        ((1.5 * x - 2.5) * x) * x + 1.0
                    } else if x < 2.0 {
                        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
                    } else {
                        0.0
                    }
                })
                .collect();
            let sum: f64 = weights.iter().sum();
            Coefficients {
                start,
                weights: weights
                    .into_iter()
                    .map(|weight| (weight / sum * PRECISION as f64).round() as i64)
                    .collect(),
            }
        })
        .collect()
}

fn resize_bicubic(source: &RgbImage, width: usize, height: usize) -> RgbImage {
    let horizontal = if source.width() as usize == width {
        source.clone()
    } else {
        let coeffs = coefficients(source.width() as usize, width);
        RgbImage::from_fn(width as u32, source.height(), |x, y| {
            let coeff = &coeffs[x as usize];
            Rgb(std::array::from_fn(|channel| {
                let sum: i64 = coeff
                    .weights
                    .iter()
                    .enumerate()
                    .map(|(index, weight)| {
                        i64::from(source.get_pixel((coeff.start + index) as u32, y).0[channel])
                            * weight
                    })
                    .sum();
                ((sum + PRECISION / 2) >> 22).clamp(0, 255) as u8
            }))
        })
    };
    if horizontal.height() as usize == height {
        return horizontal;
    }
    let coeffs = coefficients(horizontal.height() as usize, height);
    RgbImage::from_fn(width as u32, height as u32, |x, y| {
        let coeff = &coeffs[y as usize];
        Rgb(std::array::from_fn(|channel| {
            let sum: i64 = coeff
                .weights
                .iter()
                .enumerate()
                .map(|(index, weight)| {
                    i64::from(horizontal.get_pixel(x, (coeff.start + index) as u32).0[channel])
                        * weight
                })
                .sum();
            ((sum + PRECISION / 2) >> 22).clamp(0, 255) as u8
        }))
    })
}

struct TaggerPerf {
    phase: &'static str,
    started: Option<Instant>,
}
impl TaggerPerf {
    fn new(phase: &'static str) -> Self {
        Self {
            phase,
            started: crate::perf::is_enabled().then(Instant::now),
        }
    }
}
impl Drop for TaggerPerf {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            crate::perf::event(
                "auto_tag",
                self.phase,
                None,
                0,
                &[(
                    "ms",
                    serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                )],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn model_shape_accepts_only_fixed_or_symbolic_batch_with_fixed_remaining_dimensions() {
        let input = [1, 3, 448, 448];
        assert!(valid_batch_shape(&input, &input));
        assert!(valid_batch_shape(&[-1, 3, 448, 448], &input));
        for shape in [
            vec![],
            vec![1, 3, 448],
            vec![1, 3, 448, 448, 1],
            vec![0, 3, 448, 448],
            vec![2, 3, 448, 448],
            vec![-2, 3, 448, 448],
            vec![-1, -1, 448, 448],
            vec![-1, 4, 448, 448],
            vec![-1, 3, 447, 448],
            vec![-1, 3, 448, 449],
        ] {
            assert!(!valid_batch_shape(&shape, &input), "{shape:?}");
        }
        let output = [1, OUTPUT_TAGS as i64];
        assert!(valid_batch_shape(&output, &output));
        assert!(valid_batch_shape(&[-1, OUTPUT_TAGS as i64], &output));
        assert!(!valid_batch_shape(&[1, -1], &output));
        assert!(!valid_batch_shape(&[2, OUTPUT_TAGS as i64], &output));
    }

    fn metadata() -> TaggerMetadata {
        TaggerMetadata::parse(br#"{
            "total_tags":10,
            "idx_to_tag":{"0":"rating_e","1":"one","2":"rating_g","3":"artist_x","4":"person_x","5":"rating_q","6":"work_x","7":"rating_s","8":"year_x","9":"two"},
            "tag_to_category":{"rating_e":"rating","one":"general","rating_g":"rating","artist_x":"artist","person_x":"character","rating_q":"rating","work_x":"copyright","rating_s":"rating","year_x":"year","two":"general"}
        }"#, 10).unwrap()
    }

    #[test]
    fn logits_use_named_ratings_keep_all_three_categories_and_apply_only_floor() {
        let output = metadata()
            .decode_logits(&[3.0, -1.0, 0.0, 100.0, 2.0, 1.0, -1.0, 2.0, 100.0, -2.0])
            .unwrap();
        assert_eq!(
            output.ratings,
            [sigmoid(0.0), sigmoid(2.0), sigmoid(1.0), sigmoid(3.0)]
        );
        assert_eq!(
            output
                .tags
                .iter()
                .map(|tag| (tag.tag.as_str(), tag.category.as_str()))
                .collect::<Vec<_>>(),
            [
                ("one", "general"),
                ("person_x", "character"),
                ("work_x", "copyright")
            ]
        );
        assert!(output.tags.iter().all(|tag| tag.score >= SCORE_FLOOR));
        assert_eq!(metadata().decode_logits(&[0.0; 10]).unwrap().tags.len(), 4);
        assert_eq!(
            metadata()
                .decode_logits(&[-4.0_f32.ln(); 10])
                .unwrap()
                .tags
                .len(),
            4
        );
        assert!(metadata().decode_logits(&[0.0; 9]).is_err());
        let mut bad = [0.0; 10];
        bad[3] = f32::NAN;
        assert!(metadata().decode_logits(&bad).is_err());
    }

    #[test]
    fn malformed_metadata_is_rejected_before_inference() {
        let raw =
            br#"{"total_tags":1,"idx_to_tag":{"0":"only"},"tag_to_category":{"only":"general"}}"#;
        assert!(TaggerMetadata::parse(raw, 1).is_err()); // missing all four ratings
        assert!(TaggerMetadata::parse(raw, 2).is_err());
        let complete = serde_json::json!({
            "total_tags":4,
            "idx_to_tag":{"0":"rating_g","1":"rating_s","2":"rating_q","3":"rating_e"},
            "tag_to_category":{"rating_g":"rating","rating_s":"rating","rating_q":"rating","rating_e":"rating"}
        });
        for change in 0..5 {
            let mut bad = complete.clone();
            match change {
                0 => {
                    bad["idx_to_tag"].as_object_mut().unwrap().remove("0");
                }
                1 => bad["idx_to_tag"]["0"] = "rating_e".into(),
                2 => bad["tag_to_category"]["rating_g"] = "general".into(),
                3 => {
                    bad["tag_to_category"]
                        .as_object_mut()
                        .unwrap()
                        .remove("rating_g");
                }
                _ => {
                    bad["idx_to_tag"]["0"] = "".into();
                }
            }
            assert!(TaggerMetadata::parse(&serde_json::to_vec(&bad).unwrap(), 4).is_err());
        }
    }

    #[test]
    fn composite_preserves_alpha_and_letterbox_is_white_in_nchw() {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_fn(448, 224, |x, _| match x % 3 {
            0 => Rgba([0, 100, 200, 255]),
            1 => Rgba([0, 100, 200, 128]),
            _ => Rgba([10, 20, 30, 0]),
        }));
        let actual = preprocess(&image).unwrap();
        let plane = INPUT_SIZE * INPUT_SIZE;
        assert_eq!(actual.len(), plane * 3);
        for channel in 0..3 {
            assert_eq!(
                actual[channel * plane],
                (1.0 - MEAN[channel]) / STD[channel]
            );
            for (x, rgb) in [[0, 100, 200], [127, 177, 227], [255, 255, 255]]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    actual[channel * plane + 112 * INPUT_SIZE + x],
                    (rgb[channel] as f32 / 255.0 - MEAN[channel]) / STD[channel]
                );
            }
        }
        assert!(preprocess(&DynamicImage::new_rgba8(0, 1)).is_err());
    }

    /// Shared tiny opaque/half-transparent/transparent input for Python constants.
    /// The design owner supplies a little-endian f32 file from preprocess_haruka;
    /// no Python runtime or package dependency is introduced into ordinary tests.
    fn python_fixture_input() -> DynamicImage {
        DynamicImage::ImageRgba8(
            RgbaImage::from_raw(
                3,
                2,
                vec![
                    255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 13, 27, 249, 64, 8, 90, 170, 192,
                    51, 102, 153, 255,
                ],
            )
            .unwrap(),
        )
    }

    #[test]
    fn python_preprocess_comparison_when_reference_is_supplied() {
        let Some(path) = std::env::var_os("MIV_TAGGER_PREPROCESS_REFERENCE") else {
            return;
        };
        let raw = std::fs::read(path).unwrap();
        let actual = preprocess(&python_fixture_input()).unwrap();
        assert_eq!(raw.len(), actual.len() * 4);
        for (index, (actual, raw)) in actual.iter().zip(raw.chunks_exact(4)).enumerate() {
            let expected = f32::from_le_bytes(raw.try_into().unwrap());
            assert!(
                (actual - expected).abs() <= 1e-6,
                "NCHW index {index}: actual {actual}, Python {expected}"
            );
        }
    }

    /// Opt in with a downloaded fixed ONNX path; metadata is its sibling.
    #[test]
    fn real_model_contract_and_inference_when_model_is_supplied() {
        let Some(path) = std::env::var_os("MIV_TAGGER_MODEL_PATH") else {
            return;
        };
        let path = Path::new(&path);
        let metadata = TaggerMetadata::load(&crate::tagger_addon::metadata_path(path)).unwrap();
        let runtime = AiRuntime::new_with_backend(super::super::AiBackend::Cpu).unwrap();
        let result = infer(&runtime, &metadata, &python_fixture_input(), path).unwrap();
        assert!(
            result
                .ratings
                .iter()
                .all(|score| score.is_finite() && (0.0..=1.0).contains(score))
        );
        assert!(
            result
                .tags
                .iter()
                .all(|tag| (SCORE_FLOOR..=1.0).contains(&tag.score))
        );
    }
}
