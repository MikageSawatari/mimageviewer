//! CPU session inspection, using generated tiny ONNX graphs and no downloaded models.
//! Run the `ai::user_upscale_registry::cpu_tests::cpu_inspection_` filter on the
//! normal main-library test build. The bundled vendor/ort CPU-capable DLLs must
//! be present. Each test isolates ORT globals in a libtest child and redirects
//! data_dir to a parent-owned temporary folder; no real profile is opened.

use super::super::model_catalog::ModelPrecision;
use super::*;
use std::time::{Duration, Instant};

fn varint(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value >= 128 {
        bytes.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

fn integer(number: u64, value: u64) -> Vec<u8> {
    let mut bytes = varint(number << 3);
    bytes.extend(varint(value));
    bytes
}

fn field(number: u64, payload: &[u8]) -> Vec<u8> {
    let mut bytes = varint((number << 3) | 2);
    bytes.extend(varint(payload.len() as u64));
    bytes.extend(payload);
    bytes
}

fn tensor_info(name: &str, element_type: u64, side: u64) -> Vec<u8> {
    let mut shape = Vec::new();
    for dimension in [1, 3, side, side] {
        shape.extend(field(1, &integer(1, dimension)));
    }
    let mut tensor_type = integer(1, element_type);
    tensor_type.extend(field(2, &shape));
    let mut info = field(1, name.as_bytes());
    info.extend(field(2, &field(1, &tensor_type)));
    info
}

fn initializer(name: &str, dimensions: &[u64], values: &[f32]) -> Vec<u8> {
    let mut tensor = Vec::new();
    for &dimension in dimensions {
        tensor.extend(integer(1, dimension));
    }
    tensor.extend(integer(2, 1)); // TensorProto.FLOAT
    tensor.extend(field(8, name.as_bytes()));
    let raw: Vec<_> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    tensor.extend(field(9, &raw));
    tensor
}

fn node(operator: &str, inputs: &[&str], output: &str) -> Vec<u8> {
    let mut node = Vec::new();
    for input in inputs {
        node.extend(field(1, input.as_bytes()));
    }
    node.extend(field(2, output.as_bytes()));
    node.extend(field(4, operator.as_bytes()));
    node
}

/// A 64x64 grey RGB input becomes 128x128 through one opset-10 Resize operation.
/// Optional scalar Add creates a nonfinite output without a large tensor fixture.
fn resize_model(
    element_type: u64,
    bias: Option<f32>,
    extra_input: bool,
    extra_output: bool,
) -> Vec<u8> {
    let resize_output = if bias.is_some() { "resized" } else { "Y" };
    // Resize-10 takes [X, scales]. Resize-11 adds a required roi input, so an
    // empty name in that position makes the graph invalid before inspection.
    let mut graph = field(1, &node("Resize", &["X", "scales"], resize_output));
    graph.extend(field(2, b"user-upscale-inspection-fixture"));
    graph.extend(field(
        5,
        &initializer("scales", &[4], &[1.0, 1.0, 2.0, 2.0]),
    ));
    if let Some(bias) = bias {
        graph.extend(field(5, &initializer("bias", &[], &[bias])));
        graph.extend(field(1, &node("Add", &["resized", "bias"], "Y")));
    }
    graph.extend(field(11, &tensor_info("X", element_type, 64)));
    graph.extend(field(12, &tensor_info("Y", element_type, 128)));
    if extra_input {
        graph.extend(field(11, &tensor_info("unused_input", element_type, 64)));
    }
    if extra_output {
        graph.extend(field(12, &tensor_info("X", element_type, 64)));
    }
    let mut model = integer(1, 7); // IR version 7 supports this opset-10 inference graph.
    model.extend(field(2, b"mIV-generated-test"));
    model.extend(field(7, &graph));
    model.extend(field(8, &integer(2, 10))); // standard-domain OperatorSetIdProto
    model
}

fn unsupported_precision_model(element_type: u64) -> Vec<u8> {
    // Identity has CPU kernels for these tensor types. Rejection must come from
    // registration metadata validation, rather than an unsupported Resize kernel.
    let mut graph = field(1, &node("Identity", &["X"], "Y"));
    graph.extend(field(2, b"unsupported-precision-fixture"));
    graph.extend(field(11, &tensor_info("X", element_type, 64)));
    graph.extend(field(12, &tensor_info("Y", element_type, 64)));
    let mut model = integer(1, 7);
    model.extend(field(7, &graph));
    model.extend(field(8, &integer(2, 11)));
    model
}

struct ChildDataDir {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Drop for ChildDataDir {
    fn drop(&mut self) {
        crate::data_dir::set_test_override(None);
    }
}

/// The parent owns the directory until the child has exited, so loaded ORT DLLs
/// have been released before TempDir attempts to remove them on Windows.
fn isolated(test_name: &str) -> Option<ChildDataDir> {
    const CHILD_ENV: &str = "MIV_USER_UPSCALE_INSPECTION_CPU_CHILD";
    const DATA_ENV: &str = "MIV_USER_UPSCALE_INSPECTION_CPU_DATA";
    if std::env::var(CHILD_ENV).ok().as_deref() == Some(test_name) {
        let directory =
            PathBuf::from(std::env::var_os(DATA_ENV).expect("isolated fixture directory"));
        assert!(directory.is_absolute() && directory.is_dir());
        let lock = crate::data_dir::test_override_lock();
        crate::data_dir::set_test_override(Some(directory));
        return Some(ChildDataDir { _lock: lock });
    }
    let directory = tempfile::tempdir().expect("parent-owned CPU inspection directory");
    let mut child = std::process::Command::new(std::env::current_exe().expect("libtest binary"))
        .args(["--exact", test_name, "--nocapture"])
        .env(CHILD_ENV, test_name)
        .env(DATA_ENV, directory.path())
        .spawn()
        .expect("spawn isolated registration inspection test");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait().expect("poll isolated inspection test") {
            assert!(
                status.success(),
                "isolated CPU inspection failed: {test_name}: {status}"
            );
            return None;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("isolated CPU inspection timed out: {test_name}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn inspect_fixture(bytes: &[u8]) -> Result<TileTensorContract, String> {
    let path = crate::data_dir::get().join("generated.onnx");
    std::fs::write(&path, bytes).expect("write generated ONNX");
    let cancel = Cancellation::default();
    // Exercise the production ordering as well as the real temporary CPU session.
    scanner::scan(&path, &cancel)?;
    let result = inspection::inspect(&path, &cancel);
    assert!(
        cancel.run.lock().unwrap().is_none(),
        "run cancellation handle must be unpublished at every terminal"
    );
    result
}

#[test]
fn cpu_inspection_resize_grey_succeeds_at_the_registered_fixed_tile() {
    let Some(_data) = isolated(
        "ai::user_upscale_registry::cpu_tests::cpu_inspection_resize_grey_succeeds_at_the_registered_fixed_tile",
    ) else {
        return;
    };
    let contract = inspect_fixture(&resize_model(1, None, false, false)).unwrap();
    assert_eq!(
        contract,
        TileTensorContract {
            scale: 2,
            tile_size: 64,
            input_precision: ModelPrecision::Fp32,
            output_precision: ModelPrecision::Fp32,
        }
    );
}

#[test]
fn cpu_inspection_rejects_nan_and_infinite_probe_outputs() {
    let Some(_data) = isolated(
        "ai::user_upscale_registry::cpu_tests::cpu_inspection_rejects_nan_and_infinite_probe_outputs",
    ) else {
        return;
    };
    // Prove the same Resize + scalar Add graph reaches a successful probe when
    // its bias is finite, rather than mistaking a load failure for rejection.
    let baseline = inspect_fixture(&resize_model(1, None, false, false))
        .expect("single-IO Resize fixture must pass CPU inspection");
    let finite = inspect_fixture(&resize_model(1, Some(0.0), false, false))
        .expect("finite scalar Add fixture must pass CPU inspection");
    assert_eq!(finite, baseline);
    for bias in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let error = inspect_fixture(&resize_model(1, Some(bias), false, false)).unwrap_err();
        assert_eq!(
            error, "出力に NaN または無限大があります",
            "unexpected probe failure for bias {bias:?}"
        );
    }
}

#[test]
fn cpu_inspection_rejects_fp64_and_int64_before_probe() {
    let Some(_data) = isolated(
        "ai::user_upscale_registry::cpu_tests::cpu_inspection_rejects_fp64_and_int64_before_probe",
    ) else {
        return;
    };
    for element_type in [11, 7] {
        // DOUBLE and INT64
        let error = inspect_fixture(&unsupported_precision_model(element_type)).unwrap_err();
        assert!(
            error.contains("fp32 または fp16"),
            "unexpected type failure: {error}"
        );
    }
}

#[test]
fn cpu_inspection_rejects_multiple_inputs_or_outputs_before_probe() {
    let Some(_data) = isolated(
        "ai::user_upscale_registry::cpu_tests::cpu_inspection_rejects_multiple_inputs_or_outputs_before_probe",
    ) else {
        return;
    };
    inspect_fixture(&resize_model(1, None, false, false))
        .expect("single-IO Resize fixture must pass CPU inspection");
    for (extra_input, extra_output) in [(true, false), (false, true)] {
        let error = inspect_fixture(&resize_model(1, None, extra_input, extra_output)).unwrap_err();
        assert_eq!(
            error, "入力 1 つ・出力 1 つのモデルだけに対応しています",
            "unexpected IO-count failure for extra_input={extra_input}, extra_output={extra_output}"
        );
    }
}
