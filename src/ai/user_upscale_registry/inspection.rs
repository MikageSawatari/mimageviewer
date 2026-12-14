use super::super::model_catalog::ModelPrecision;
use super::*;
use ort::value::{Tensor, TensorElementType, ValueType};

fn tensor(ty: &ValueType) -> Result<(ModelPrecision, Vec<i64>), String> {
    match ty {
        ValueType::Tensor { ty, shape, .. } => {
            let precision = match ty {
                TensorElementType::Float32 => ModelPrecision::Fp32,
                TensorElementType::Float16 => ModelPrecision::Fp16,
                _ => return Err("入出力は fp32 または fp16 にしてください".into()),
            };
            Ok((precision, shape.to_vec()))
        }
        _ => Err("入出力はテンソル 1 つずつのモデルだけに対応しています".into()),
    }
}

pub(super) fn input_tile(shape: &[i64]) -> Result<u32, String> {
    if shape.len() != 4 || !(shape[0] == 1 || shape[0] <= 0) || !(shape[1] == 3 || shape[1] <= 0) {
        return Err("入力は [1,3,H,W] の形式だけに対応しています".into());
    }
    match (shape[2], shape[3]) {
        (h, w) if h <= 0 && w <= 0 => Ok(192),
        (h, w) if h == w && (64..=1024).contains(&h) => Ok(h as u32),
        _ => Err("入力の高さと幅は可変、または同じ大きさの 64〜1024 にしてください".into()),
    }
}

pub(super) fn output_contract(
    tile: u32,
    shape: &[i64],
    input_precision: ModelPrecision,
    output_precision: ModelPrecision,
) -> Result<TileTensorContract, String> {
    if tile == 0 {
        return Err("タイルの大きさが正しくありません".into());
    }
    if shape.len() != 4
        || shape[0] != 1
        || shape[1] != 3
        || shape[2] != shape[3]
        || shape[2] <= 0
        || shape[2] > 2048
        || shape[2] % i64::from(tile) != 0
    {
        return Err("出力の形に対応していません".into());
    }
    let scale = u32::try_from(shape[2] / i64::from(tile)).map_err(|e| e.to_string())?;
    if !(2..=8).contains(&scale) {
        return Err("倍率は整数の 2〜8 倍だけに対応しています".into());
    }
    Ok(TileTensorContract {
        scale,
        tile_size: tile,
        input_precision,
        output_precision,
    })
}

pub(super) fn inspect(path: &Path, cancel: &Cancellation) -> Result<TileTensorContract, String> {
    cancel.check()?;
    let mut session = super::super::runtime::temporary_user_upscale_session(path)
        .map_err(|e| format!("このモデルは読めません: {e}"))?;
    cancel.check()?;
    if session.inputs().len() != 1 || session.outputs().len() != 1 {
        return Err("入力 1 つ・出力 1 つのモデルだけに対応しています".into());
    }
    let (input_precision, input_shape) = tensor(session.inputs()[0].dtype())?;
    let (output_precision, declared_output) = tensor(session.outputs()[0].dtype())?;
    let tile = input_tile(&input_shape)?;
    if declared_output.len() != 4
        || !(declared_output[0] == 1 || declared_output[0] <= 0)
        || !(declared_output[1] == 3 || declared_output[1] <= 0)
        || declared_output[2..].iter().any(|&side| side > 2048)
    {
        return Err("出力の形に対応していません".into());
    }
    if declared_output[2] > 0 && declared_output[3] > 0 {
        output_contract(
            tile,
            &[1, 3, declared_output[2], declared_output[3]],
            input_precision,
            output_precision,
        )?;
    }
    let input = match input_precision {
        ModelPrecision::Fp32 => Tensor::from_array(ndarray::Array4::from_elem(
            (1, 3, tile as usize, tile as usize),
            0.5f32,
        ))
        .map(|t| t.upcast()),
        ModelPrecision::Fp16 => Tensor::from_array(ndarray::Array4::from_elem(
            (1, 3, tile as usize, tile as usize),
            half::f16::from_f32(0.5),
        ))
        .map(|t| t.upcast()),
    }
    .map_err(|e| e.to_string())?;
    let options = Arc::new(ort::session::RunOptions::new().map_err(|e| e.to_string())?);
    {
        let mut run = cancel.run.lock().unwrap();
        cancel.check()?;
        *run = Some(options.clone());
    }
    // terminate() is thread-safe in ort rc.15. Remove the published handle even on errors.
    let result = session.run_with_options(ort::inputs![input], &options);
    *cancel.run.lock().unwrap() = None;
    cancel.check()?;
    let outputs = result.map_err(|e| format!("試しの推論に失敗しました: {e}"))?;
    if outputs.len() != 1 {
        return Err("出力が 1 つではありません".into());
    }
    let (actual_precision, shape) = tensor(outputs[0].dtype())?;
    if actual_precision != output_precision {
        return Err("出力の型が変わりました".into());
    }
    let contract = output_contract(tile, &shape, input_precision, output_precision)?;
    let (count, finite) = match output_precision {
        ModelPrecision::Fp32 => {
            let (_, data) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            (data.len(), data.iter().all(|x| x.is_finite()))
        }
        ModelPrecision::Fp16 => {
            let (_, data) = outputs[0]
                .try_extract_tensor::<half::f16>()
                .map_err(|e| e.to_string())?;
            (data.len(), data.iter().all(|x| x.is_finite()))
        }
    };
    super::super::upscale::validate_tile_output(
        contract,
        &shape,
        Some(match output_precision {
            ModelPrecision::Fp32 => TensorElementType::Float32,
            ModelPrecision::Fp16 => TensorElementType::Float16,
        }),
        count,
    )
    .map_err(|e| e.to_string())?;
    if !finite {
        return Err("出力に NaN または無限大があります".into());
    }
    Ok(contract)
}
