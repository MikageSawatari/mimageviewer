use super::super::model_catalog::ModelPrecision::{Fp16, Fp32};
use super::*;

fn varint(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value >= 128 {
        bytes.push((value as u8 & 127) | 128);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

fn field(number: u64, value: &[u8]) -> Vec<u8> {
    let mut bytes = varint((number << 3) | 2);
    bytes.extend(varint(value.len() as u64));
    bytes.extend(value);
    bytes
}

fn model(graph: &[u8]) -> Vec<u8> {
    field(7, graph)
}
fn external() -> Vec<u8> {
    vec![0x70, 1]
}

#[test]
fn scanner_rejects_external_data_in_every_tensor_container() {
    let tensor = external();
    let mut cases = vec![model(&field(5, &tensor))];
    for part in [1, 2] {
        cases.push(model(&field(15, &field(part, &tensor))));
    }
    for attribute in [5, 10] {
        cases.push(model(&field(1, &field(5, &field(attribute, &tensor)))));
    }
    for attribute in [22, 23] {
        for part in [1, 2] {
            cases.push(model(&field(
                1,
                &field(5, &field(attribute, &field(part, &tensor))),
            )));
        }
    }
    for attribute in [6, 11] {
        cases.push(model(&field(
            1,
            &field(5, &field(attribute, &field(5, &tensor))),
        )));
    }
    let mut function_node = model(&[]);
    function_node.extend(field(25, &field(7, &field(5, &field(5, &tensor)))));
    cases.push(function_node);
    let mut function_default = model(&[]);
    function_default.extend(field(25, &field(11, &field(5, &tensor))));
    cases.push(function_default);
    cases.push(model(&field(5, &field(13, &[]))));
    for bytes in cases {
        assert!(
            scanner::scan_bytes(&bytes)
                .unwrap_err()
                .contains("外部データ")
        );
    }
}

#[test]
fn scanner_rejects_training_and_nonstandard_domains() {
    let mut training = model(&[]);
    training.extend(field(20, &[]));
    assert!(scanner::scan_bytes(&training).unwrap_err().contains("学習"));
    for domain in ["com.microsoft", "ai.onnx.ml", "custom"] {
        let mut opset = model(&[]);
        opset.extend(field(8, &field(1, domain.as_bytes())));
        assert!(scanner::scan_bytes(&opset).is_err());
        assert!(scanner::scan_bytes(&model(&field(1, &field(7, domain.as_bytes())))).is_err());
        let mut function = model(&[]);
        function.extend(field(25, &field(10, domain.as_bytes())));
        assert!(scanner::scan_bytes(&function).is_err());
    }
    for domain in ["", "ai.onnx"] {
        assert!(scanner::scan_bytes(&model(&field(1, &field(7, domain.as_bytes())))).is_ok());
    }
}

#[test]
fn scanner_rejects_malformed_wire_lengths_and_limits() {
    for bytes in [
        vec![0xff; 11],
        vec![0x3a, 0xff, 1],
        vec![0x38, 0],
        b"ORTMnotprotobuf".to_vec(),
        vec![0x3a, 0, 0],
    ] {
        assert!(scanner::scan_bytes(&bytes).is_err(), "{bytes:?}");
    }
    let mut too_large = vec![0xff; 9];
    too_large.push(2);
    assert!(scanner::scan_bytes(&too_large).is_err());
    assert!(scanner::scan_bytes(&model(&field(1, &field(4, &[b'x'; 257])))).is_err());
    let mut graph = Vec::new();
    for _ in 0..65 {
        graph = field(1, &field(5, &field(6, &graph)));
    }
    assert!(scanner::scan_bytes(&model(&graph)).is_err());
    // Tensor data_location is varint, never length-delimited; initializer is a message.
    assert!(scanner::scan_bytes(&model(&field(5, &field(14, &[])))).is_err());
    assert!(scanner::scan_bytes(&model(&[0x28, 0])).is_err());
}

#[test]
fn scanner_streams_real_exported_models_without_ort() {
    let cancel = Cancellation::default();
    // These committed small exports cover raw weights, float32 and float16 payloads.
    for file in ["resize_f32_2x.onnx", "resize_fp16_4x.onnx"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/ai/upscale/fixtures")
            .join(file);
        scanner::scan(&path, &cancel).unwrap();
    }
    // Stage-0's real export remains local-only; do not download a fixture for tests.
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("vendor/models/2xNomosUni_esrgan_multijpg_fp32_opset17.onnx");
    if path.is_file() {
        scanner::scan(&path, &cancel).unwrap();
    }
}

#[test]
fn scanner_observes_cancellation_before_work() {
    let cancel = Cancellation::default();
    cancel.request();
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), model(&[])).unwrap();
    assert!(scanner::scan(file.path(), &cancel).is_err());
}

#[test]
fn tile_input_and_scale_contracts_accept_supported_shapes_only() {
    assert_eq!(inspection::input_tile(&[-1, 3, -1, -1]).unwrap(), 192);
    assert_eq!(inspection::input_tile(&[1, 3, 64, 64]).unwrap(), 64);
    for shape in [
        [2, 3, 192, 192],
        [1, 4, 192, 192],
        [1, 3, 64, 96],
        [1, 3, -1, 192],
    ] {
        assert!(inspection::input_tile(&shape).is_err());
    }
    for scale in 2..=8 {
        let contract =
            inspection::output_contract(192, &[1, 3, 192 * scale, 192 * scale], Fp16, Fp32)
                .unwrap();
        assert_eq!(contract.scale, scale as u32);
    }
    for shape in [
        [1, 3, 192, 192],
        [1, 3, 385, 385],
        [1, 3, 384, 768],
        [1, 3, 4096, 4096],
        [2, 3, 384, 384],
    ] {
        assert!(inspection::output_contract(192, &shape, Fp32, Fp32).is_err());
    }
}

fn test_service(
    phase: RegistryPhase,
    operation: RegistryOperation,
) -> (UserUpscaleRegistry, mpsc::Receiver<Command>) {
    let (sender, receiver) = mpsc::channel();
    let service = UserUpscaleRegistry {
        sender,
        shared: Arc::new(Shared {
            snapshot: Mutex::new(Arc::new(UserRegistrySnapshot {
                revision: 0,
                phase,
                operation,
                items: Vec::new(),
            })),
            events: Mutex::new(VecDeque::new()),
            cancel: Cancellation::default(),
            ctx: egui::Context::default(),
        }),
    };
    (service, receiver)
}

#[test]
fn operation_admission_is_single_owner_and_loading_readonly_cannot_write() {
    for phase in [
        RegistryPhase::Loading,
        RegistryPhase::ReadOnly("broken".into()),
    ] {
        let (service, _) = test_service(phase, RegistryOperation::Idle);
        assert!(service.inspect(PathBuf::from("unused.onnx")).is_err());
        assert!(service.delete(UserModelId([1; 16])).is_err());
    }
    let (service, receiver) = test_service(RegistryPhase::Ready, RegistryOperation::Idle);
    service.inspect(PathBuf::from("unused.onnx")).unwrap();
    assert!(matches!(receiver.recv().unwrap(), Command::Inspect(_)));
    assert!(service.inspect(PathBuf::from("another.onnx")).is_err());
    assert!(service.register("name".into(), String::new()).is_err());
    service.cancel();
    assert!(service.shared.cancel.requested.load(Ordering::Acquire));
    assert!(matches!(
        service.snapshot().operation,
        RegistryOperation::Cancelling
    ));
    assert!(matches!(receiver.recv().unwrap(), Command::Cancel));
    service.cancel();
    assert!(receiver.try_recv().is_err());
}

#[test]
fn readonly_completion_publishes_revision_before_notification() {
    let (service, _) = test_service(RegistryPhase::Loading, RegistryOperation::Idle);
    service.shared.unavailable("broken".into());
    let snapshot = service.snapshot();
    assert_eq!(snapshot.revision, 1);
    assert!(matches!(snapshot.phase, RegistryPhase::ReadOnly(_)));
    assert!(matches!(
        service.poll_event(),
        Some(RegistryEvent::Published { deleted: None })
    ));
    assert!(matches!(
        service.poll_event(),
        Some(RegistryEvent::Error(_))
    ));
    assert!(service.poll_event().is_none());
}

#[test]
fn event_drain_returns_the_projection_containing_the_mutation() {
    let (service, _) = test_service(RegistryPhase::Ready, RegistryOperation::Saving);
    let stale = service.snapshot();
    service.shared.update(|state| {
        state.revision = 1;
        state.operation = RegistryOperation::Idle;
    });
    service.shared.event(RegistryEvent::Published {
        deleted: Some(UserModelId([1; 16])),
    });
    let (current, events) = service.drain();
    assert_eq!(stale.revision, 0);
    assert!(matches!(stale.operation, RegistryOperation::Saving));
    assert_eq!(current.revision, 1);
    assert!(matches!(current.operation, RegistryOperation::Idle));
    assert!(
        matches!(events.as_slice(), [RegistryEvent::Published { deleted: Some(id) }] if *id == UserModelId([1;16]))
    );
    assert!(service.drain().1.is_empty());
}

#[test]
fn startup_worker_publishes_ready_and_readonly_without_touching_an_invalid_registry() {
    for broken in [false, true] {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("models/user-upscale");
        let original = b"not a registry";
        let orphan = root.join("01010101010101010101010101010101/model.onnx");
        if broken {
            std::fs::create_dir_all(orphan.parent().unwrap()).unwrap();
            std::fs::write(&orphan, b"keep").unwrap();
            std::fs::write(root.join("registry.json"), original).unwrap();
        }
        let ctx = egui::Context::default();
        let (wake, receiver) = mpsc::channel();
        ctx.set_request_repaint_callback(move |_| {
            let _ = wake.send(());
        });
        let registry = UserUpscaleRegistry::start(data.path().to_path_buf(), ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut notifications = Vec::new();
        let snapshot = loop {
            let (snapshot, events) = registry.drain();
            notifications.extend(events);
            if snapshot.phase != RegistryPhase::Loading
                && (!broken
                    || notifications
                        .iter()
                        .any(|event| matches!(event, RegistryEvent::Error(_))))
            {
                break snapshot;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(
                !remaining.is_zero(),
                "registry startup must publish its terminal state"
            );
            // egui can coalesce repaint requests; a queued event remains the
            // evidence of completion, rather than receipt of a repaint alone.
            let _ = receiver.recv_timeout(remaining.min(std::time::Duration::from_millis(100)));
        };
        assert!(matches!(snapshot.operation, RegistryOperation::Idle));
        assert!(snapshot.items.is_empty());
        assert_eq!(
            notifications
                .iter()
                .filter(|event| matches!(event, RegistryEvent::Published { deleted: None }))
                .count(),
            1
        );
        assert_eq!(
            notifications
                .iter()
                .filter(|event| matches!(event, RegistryEvent::Error(_)))
                .count(),
            usize::from(broken)
        );
        if broken {
            assert!(matches!(snapshot.phase, RegistryPhase::ReadOnly(_)));
            assert_eq!(std::fs::read(root.join("registry.json")).unwrap(), original);
            assert_eq!(std::fs::read(orphan).unwrap(), b"keep");
            assert!(registry.delete(UserModelId([1; 16])).is_err());
        } else {
            assert_eq!(snapshot.phase, RegistryPhase::Ready);
            assert!(root.join("staging").is_dir());
        }
    }
}
