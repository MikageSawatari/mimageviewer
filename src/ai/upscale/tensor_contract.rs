use super::{ModelPrecision, TileTensorContract, tensor_element_type};
use ort::value::TensorElementType;

/// A tensor that violates the selected model's contract is never cropped or
/// padded into an apparently successful result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TileOutputError {
    InvalidContract,
    Shape {
        expected: [i64; 4],
        actual: Vec<i64>,
    },
    ElementType {
        expected: ModelPrecision,
        actual: Option<TensorElementType>,
    },
    ElementCount {
        expected: usize,
        actual: usize,
    },
    InvalidCrop {
        width: usize,
        height: usize,
        output: Vec<i64>,
    },
}

impl std::fmt::Display for TileOutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidContract => write!(f, "invalid tile tensor contract"),
            Self::Shape { expected, actual } => {
                write!(f, "tile output shape {actual:?}, expected {expected:?}")
            }
            Self::ElementType { expected, actual } => {
                write!(f, "tile output type {actual:?}, expected {expected:?}")
            }
            Self::ElementCount { expected, actual } => {
                write!(f, "tile output element count {actual}, expected {expected}")
            }
            Self::InvalidCrop {
                width,
                height,
                output,
            } => {
                write!(f, "tile crop {width}x{height} exceeds output {output:?}")
            }
        }
    }
}

impl std::error::Error for TileOutputError {}

impl TileOutputError {
    pub(crate) fn log_detail(&self) -> mimageviewer_safe_log::SafeText {
        let shape = |dimensions: &[i64]| match dimensions {
            [a, b, c, d] => crate::safe_format!("[{a}, {b}, {c}, {d}]"),
            other => {
                let mut text = crate::safe_format!("rank={} dims=[", other.len());
                for (i, dimension) in other.iter().take(8).enumerate() {
                    if i != 0 {
                        text.push(&crate::safe_format!(", "));
                    }
                    text.push(&crate::safe_format!("{dimension}"));
                }
                text.push(&crate::safe_format!("]"));
                text
            }
        };
        match self {
            Self::InvalidContract => crate::safe_format!("InvalidContract"),
            Self::Shape { expected, actual } => crate::safe_format!(
                "Shape expected={} actual={}",
                shape(expected),
                shape(actual)
            ),
            Self::ElementType { expected, actual } => crate::safe_format!(
                "ElementType expected={} actual={}",
                match expected {
                    ModelPrecision::Fp32 => "Fp32",
                    ModelPrecision::Fp16 => "Fp16",
                },
                match actual {
                    Some(TensorElementType::Float32) => "Float32",
                    Some(TensorElementType::Uint8) => "Uint8",
                    Some(TensorElementType::Int8) => "Int8",
                    Some(TensorElementType::Uint16) => "Uint16",
                    Some(TensorElementType::Int16) => "Int16",
                    Some(TensorElementType::Int32) => "Int32",
                    Some(TensorElementType::Int64) => "Int64",
                    Some(TensorElementType::String) => "String",
                    Some(TensorElementType::Bool) => "Bool",
                    Some(TensorElementType::Float16) => "Float16",
                    Some(TensorElementType::Float64) => "Float64",
                    Some(TensorElementType::Uint32) => "Uint32",
                    Some(TensorElementType::Uint64) => "Uint64",
                    Some(TensorElementType::Bfloat16) => "Bfloat16",
                    Some(TensorElementType::Complex64) => "Complex64",
                    Some(TensorElementType::Complex128) => "Complex128",
                    Some(TensorElementType::Float8E4M3FN) => "Float8E4M3FN",
                    Some(TensorElementType::Float8E4M3FNUZ) => "Float8E4M3FNUZ",
                    Some(TensorElementType::Float8E5M2) => "Float8E5M2",
                    Some(TensorElementType::Float8E5M2FNUZ) => "Float8E5M2FNUZ",
                    Some(TensorElementType::Uint4) => "Uint4",
                    Some(TensorElementType::Int4) => "Int4",
                    Some(TensorElementType::Float4E2M1) => "Float4E2M1",
                    Some(TensorElementType::Uint2) => "Uint2",
                    Some(TensorElementType::Int2) => "Int2",
                    Some(TensorElementType::Float8E8M0) => "Float8E8M0",
                    Some(TensorElementType::Undefined) => "Undefined",
                    // ort marks the enum non-exhaustive.
                    Some(_) => "Other",
                    None => "None",
                },
            ),
            Self::ElementCount { expected, actual } => {
                crate::safe_format!("ElementCount expected={expected} actual={actual}")
            }
            Self::InvalidCrop {
                width,
                height,
                output,
            } => crate::safe_format!(
                "InvalidCrop width={width} height={height} output={}",
                shape(output)
            ),
        }
    }
}

/// Pure boundary check, shared by local inference and the TensorRT worker.
pub fn validate_tile_output(
    contract: TileTensorContract,
    dims: &[i64],
    element_type: Option<TensorElementType>,
    element_count: usize,
) -> Result<(), TileOutputError> {
    validate_tile_output_shape(contract, dims, element_count)?;
    if element_type != Some(tensor_element_type(contract.output_precision)) {
        return Err(TileOutputError::ElementType {
            expected: contract.output_precision,
            actual: element_type,
        });
    }
    Ok(())
}

/// Shape/count boundary used before reading untrusted worker shared memory.
pub fn validate_tile_output_shape(
    contract: TileTensorContract,
    dims: &[i64],
    element_count: usize,
) -> Result<(), TileOutputError> {
    let side = contract
        .tile_size
        .checked_mul(contract.scale)
        .filter(|&side| side > 0)
        .ok_or(TileOutputError::InvalidContract)?;
    let expected = [1, 3, i64::from(side), i64::from(side)];
    if dims != expected {
        return Err(TileOutputError::Shape {
            expected,
            actual: dims.to_vec(),
        });
    }
    let side = usize::try_from(side).map_err(|_| TileOutputError::InvalidContract)?;
    let expected = side
        .checked_mul(side)
        .and_then(|size| size.checked_mul(3))
        .ok_or(TileOutputError::InvalidContract)?;
    if element_count != expected {
        return Err(TileOutputError::ElementCount {
            expected,
            actual: element_count,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract() -> TileTensorContract {
        TileTensorContract {
            tile_size: 8,
            scale: 4,
            input_precision: ModelPrecision::Fp32,
            output_precision: ModelPrecision::Fp32,
        }
    }

    #[test]
    fn exact_output_contract_accepts_expected_shape_type_and_count() {
        assert_eq!(
            validate_tile_output(
                contract(),
                &[1, 3, 32, 32],
                Some(TensorElementType::Float32),
                3 * 32 * 32,
            ),
            Ok(())
        );
        let fp16 = TileTensorContract {
            output_precision: ModelPrecision::Fp16,
            ..contract()
        };
        assert_eq!(
            validate_tile_output(
                fp16,
                &[1, 3, 32, 32],
                Some(TensorElementType::Float16),
                3 * 32 * 32,
            ),
            Ok(())
        );
    }

    #[test]
    fn exact_output_contract_rejects_larger_and_smaller_scale() {
        for side in [16, 64] {
            assert!(matches!(
                validate_tile_output(
                    contract(),
                    &[1, 3, side, side],
                    Some(TensorElementType::Float32),
                    (3 * side * side) as usize,
                ),
                Err(TileOutputError::Shape { .. })
            ));
        }
    }

    #[test]
    fn exact_output_contract_rejects_channels_batch_rank_and_negative_dimensions() {
        for dims in [
            vec![1, 1, 32, 32],
            vec![2, 3, 32, 32],
            vec![1, 3, 32, 32, 1],
            vec![1, 3, -32, 32],
        ] {
            assert!(matches!(
                validate_tile_output(
                    contract(),
                    &dims,
                    Some(TensorElementType::Float32),
                    3 * 32 * 32,
                ),
                Err(TileOutputError::Shape { .. })
            ));
        }
    }

    #[test]
    fn tile_output_diagnostic_preserves_type_and_dimensions() {
        let error = TileOutputError::ElementType {
            expected: ModelPrecision::Fp32,
            actual: Some(TensorElementType::Int64),
        };
        assert_eq!(
            error.log_detail().as_str(),
            "ElementType expected=Fp32 actual=Int64"
        );
        let error = TileOutputError::Shape {
            expected: [1, 3, 32, 32],
            actual: vec![1, 3, 64, 64],
        };
        assert_eq!(
            error.log_detail().as_str(),
            "Shape expected=[1, 3, 32, 32] actual=[1, 3, 64, 64]"
        );
    }

    #[test]
    fn tile_output_diagnostic_keeps_rank_and_first_eight_dimensions() {
        let error = TileOutputError::Shape {
            expected: [1, 3, 32, 32],
            actual: vec![1, 2, 3, 4, 5, 6, 7, 8, 999],
        };
        assert_eq!(
            error.log_detail().as_str(),
            "Shape expected=[1, 3, 32, 32] actual=rank=9 dims=[1, 2, 3, 4, 5, 6, 7, 8]"
        );
    }

    #[test]
    fn exact_output_contract_rejects_wrong_type_and_element_count() {
        for ty in [
            Some(TensorElementType::Float16),
            Some(TensorElementType::Int64),
            None,
        ] {
            assert!(matches!(
                validate_tile_output(contract(), &[1, 3, 32, 32], ty, 3 * 32 * 32),
                Err(TileOutputError::ElementType { .. })
            ));
        }
        for count in [3 * 32 * 32 - 1, 3 * 32 * 32 + 1] {
            assert!(matches!(
                validate_tile_output(
                    contract(),
                    &[1, 3, 32, 32],
                    Some(TensorElementType::Float32),
                    count,
                ),
                Err(TileOutputError::ElementCount { .. })
            ));
        }
    }
}
