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
