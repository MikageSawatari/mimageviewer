use super::*;

#[test]
fn user_upscale_saved_identity_is_canonical_and_round_trips() {
    let id = UserModelId([1; 16]);
    let model = UpscaleModelRef::User(id);
    let key = model.as_saved();
    assert_eq!(key, "user:01010101010101010101010101010101");
    assert_eq!(
        UpscaleRequest::from_saved(Some(&key)),
        UpscaleRequest::Model(model)
    );
    for value in [
        "user:0101010101010101010101010101010",
        "user:00112233445566778899AABBCCDDEEFF",
        "user:../../model.onnx",
    ] {
        assert!(matches!(
            UpscaleRequest::from_saved(Some(value)),
            UpscaleRequest::Unknown(_)
        ));
    }
}

#[test]
fn user_upscale_loading_waits_only_for_requests_that_reference_users() {
    let owner = UpscaleSelectionOwner::default();
    let registry = super::super::user_upscale_registry::snapshot_for_test("写真モデル");
    let model = UpscaleModelRef::User(registry.items[0].id);
    let mut definitions = slots(size_slot(SelectionSizeMetric::LongEdge, 1000));
    definitions[1] = Some(UpscaleSelectSlot {
        name: String::new(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold: 0,
            at_least: Some(model.as_saved()),
            below: None,
        },
    });
    owner.publish(definitions.clone());
    owner.begin_user_loading();
    let waiting = owner.capture();
    assert!(
        waiting
            .try_admit(UpscaleRequest::Model(model), None)
            .is_none()
    );
    assert!(
        waiting
            .try_admit(UpscaleRequest::SelectSlot(2), None)
            .is_none()
    );
    assert!(
        waiting
            .try_admit(UpscaleRequest::SelectSlot(1), None)
            .is_some()
    );
    assert!(waiting.try_admit(UpscaleRequest::Auto, None).is_some());
    assert!(
        waiting
            .try_admit(
                UpscaleRequest::Model(ModelKind::UpscaleNomosUni2x.into()),
                None
            )
            .is_some()
    );
    owner.publish_downloaded_pack(true);
    owner.publish(definitions);
    assert!(
        waiting
            .try_admit(UpscaleRequest::Model(model), None)
            .is_none(),
        "other parts cannot finish registry loading"
    );
    let worker = std::thread::spawn(move || {
        waiting
            .admit(UpscaleRequest::Model(model), None, &AtomicBool::new(false))
            .unwrap()
    });
    owner.publish_user_registry(Arc::new(registry));
    let admitted = worker.join().unwrap();
    let snapshot = admitted.snapshot.unwrap();
    assert_eq!(
        snapshot.evaluate_model(&model.as_saved(), AiFeatureMode::HighQuality),
        Ok(model)
    );
    assert_eq!(
        snapshot.evaluate_model(&model.as_saved(), AiFeatureMode::Light),
        Err(UnselectedReason::ModeRestricted)
    );
    assert!(snapshot.has_downloaded_pack());
    assert!(snapshot.slot(2).is_some());
    let mut broken = super::super::user_upscale_registry::snapshot_for_test("unused");
    broken.items.clear();
    broken.phase = RegistryPhase::ReadOnly("壊れた登録表".into());
    owner.begin_user_loading();
    owner.publish_user_registry(Arc::new(broken));
    let terminal = owner
        .capture()
        .try_admit(UpscaleRequest::Model(model), None)
        .unwrap();
    assert_eq!(
        terminal
            .snapshot
            .unwrap()
            .evaluate_model(&model.as_saved(), AiFeatureMode::HighQuality),
        Err(UnselectedReason::ModelUnavailable)
    );
}

#[test]
fn user_upscale_partial_publications_keep_other_parts_and_ignore_display_metadata_in_digest() {
    let owner = UpscaleSelectionOwner::default();
    let mut registry = super::super::user_upscale_registry::snapshot_for_test("最初の名前");
    let model = UpscaleModelRef::User(registry.items[0].id);
    let request = UpscaleRequest::Model(model);
    let definitions = slots(UpscaleSelectSlot {
        name: "条件".into(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold: 0,
            at_least: Some(model.as_saved()),
            below: None,
        },
    });
    owner.publish(definitions.clone());
    owner.publish_downloaded_pack(true);
    owner.publish_user_registry(Arc::new(registry.clone()));
    let old = owner.capture().try_admit(request.clone(), None).unwrap();
    let slot_digest = old.snapshot.as_ref().unwrap().selection_digest(1);
    registry.items[0].name = "変更した名前".into();
    registry.items[0].memo = "表示用のメモ".into();
    registry.revision += 1;
    let mut another = registry.items[0].clone();
    another.id = UserModelId([2; 16]);
    registry.items.push(another);
    owner.publish_user_registry(Arc::new(registry.clone()));
    owner.publish(definitions);
    let current = owner.capture().try_admit(request.clone(), None).unwrap();
    let snapshot = current.snapshot.as_ref().unwrap();
    assert_eq!(old.selection_digest(), current.selection_digest());
    assert_eq!(slot_digest, snapshot.selection_digest(1));
    assert_eq!(snapshot.model_label(model), "変更した名前");
    assert!(snapshot.has_downloaded_pack());
    assert_eq!(
        old.snapshot.as_ref().unwrap().model_label(model),
        "最初の名前"
    );
    registry.items.remove(0);
    registry.revision += 1;
    owner.publish_user_registry(Arc::new(registry));
    let removed = owner.capture().try_admit(request, None).unwrap();
    assert_ne!(old.selection_digest(), removed.selection_digest());
    assert_ne!(
        slot_digest,
        removed.snapshot.as_ref().unwrap().selection_digest(1)
    );
    assert_eq!(
        old.snapshot
            .unwrap()
            .evaluate_model(&model.as_saved(), AiFeatureMode::HighQuality),
        Ok(model)
    );
}

#[test]
fn nomosuni_availability_and_request_keys_follow_the_same_snapshot() {
    let kind = ModelKind::UpscaleNomosUni2x;
    let slot = UpscaleSelectSlot {
        name: "2倍".into(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold: 0,
            at_least: Some(kind.as_str().into()),
            below: None,
        },
    };
    let definitions = slots(slot);
    let owner = UpscaleSelectionOwner::new(definitions.clone());
    let direct = UpscaleRequest::Model(kind.into());
    let conditional = UpscaleRequest::SelectSlot(1);
    let old_direct = owner.capture().try_admit(direct.clone(), None).unwrap();
    let old_slot = owner
        .capture()
        .try_admit(conditional.clone(), None)
        .unwrap();
    let old = old_direct.snapshot.as_ref().unwrap();
    assert_eq!(
        old.evaluate_model(kind.as_str(), AiFeatureMode::HighQuality),
        Err(UnselectedReason::NotDownloaded)
    );
    for mode in [AiFeatureMode::Light, AiFeatureMode::Disabled] {
        assert_eq!(
            old.evaluate_model(kind.as_str(), mode),
            Err(UnselectedReason::ModeRestricted)
        );
        assert_eq!(
            old.evaluate(1, [1, 1], ImageCategory::RealLife, mode),
            Err(UnselectedReason::ModeRestricted)
        );
    }
    assert_eq!(
        old.evaluate(
            1,
            [1, 1],
            ImageCategory::RealLife,
            AiFeatureMode::HighQuality
        ),
        Err(UnselectedReason::NotDownloaded)
    );
    owner.publish_downloaded_pack(true);
    owner.publish(definitions); // Editing slots must retain downloaded availability.
    let new_direct = owner.capture().try_admit(direct, None).unwrap();
    let new_slot = owner.capture().try_admit(conditional, None).unwrap();
    assert_eq!(
        new_direct
            .snapshot
            .as_ref()
            .unwrap()
            .evaluate_model(kind.as_str(), AiFeatureMode::HighQuality),
        Ok(kind.into())
    );
    assert_eq!(
        new_slot.snapshot.as_ref().unwrap().evaluate(
            1,
            [1, 1],
            ImageCategory::RealLife,
            AiFeatureMode::HighQuality
        ),
        Ok(kind.into())
    );
    assert_ne!(old_direct.selection_digest(), new_direct.selection_digest());
    assert_ne!(old_slot.selection_digest(), new_slot.selection_digest());
    assert_eq!(
        old.evaluate_model(kind.as_str(), AiFeatureMode::HighQuality),
        Err(UnselectedReason::NotDownloaded)
    );
    for request in [
        UpscaleRequest::Auto,
        UpscaleRequest::Model(ModelKind::UpscaleNmkdSiax4x.into()),
    ] {
        assert_eq!(
            owner
                .capture()
                .try_admit(request, None)
                .unwrap()
                .selection_digest(),
            None
        );
    }
}

#[test]
fn nomosuni_preparing_waits_without_blocking_released_direct_models() {
    let admission = UpscaleSelectionOwner::preparing_for_test().capture();
    assert!(
        admission
            .try_admit(
                UpscaleRequest::Model(ModelKind::UpscaleNomosUni2x.into()),
                None
            )
            .is_none()
    );
    assert!(
        admission
            .try_admit(
                UpscaleRequest::Model(ModelKind::UpscaleNmkdSiax4x.into()),
                None
            )
            .is_some()
    );
}

fn size_slot(metric: SelectionSizeMetric, threshold: u64) -> UpscaleSelectSlot {
    UpscaleSelectSlot {
        name: "写真".into(),
        rule: UpscaleSelectRule::Size {
            metric,
            threshold,
            at_least: Some("realesr_general_v3".into()),
            below: Some("nmkd_siax_4x".into()),
        },
    }
}

fn slots(slot: UpscaleSelectSlot) -> UpscaleSelectSlots {
    [Some(slot), None, None, None, None]
}

#[test]
fn upscale_slots_size_metrics_include_the_boundary_and_use_u64_pixels() {
    for (metric, threshold, below, boundary) in [
        (SelectionSizeMetric::LongEdge, 1000, [999, 700], [700, 1000]),
        (
            SelectionSizeMetric::ShortEdge,
            700,
            [1000, 699],
            [700, 1000],
        ),
        (
            SelectionSizeMetric::Pixels,
            700_000,
            [999, 700],
            [700, 1000],
        ),
        (
            SelectionSizeMetric::Pixels,
            u64::from(u32::MAX) * 2,
            [1, u32::MAX],
            [2, u32::MAX],
        ),
    ] {
        let snapshot = UpscaleSelectionSnapshot::new(1, slots(size_slot(metric, threshold)));
        assert_eq!(
            snapshot.evaluate(
                1,
                below,
                ImageCategory::RealLife,
                AiFeatureMode::HighQuality
            ),
            Ok(ModelKind::UpscaleNmkdSiax4x.into())
        );
        assert_eq!(
            snapshot.evaluate(
                1,
                boundary,
                ImageCategory::RealLife,
                AiFeatureMode::HighQuality
            ),
            Ok(ModelKind::UpscaleRealEsrGeneralV3.into())
        );
    }
}

#[test]
fn upscale_slots_all_four_categories_and_normal_noop_reasons() {
    let rule = UpscaleSelectRule::ImageType {
        photo: Some("nmkd_siax_4x".into()),
        illustration: Some("realesrgan_anime6b".into()),
        comic: Some("realcugan_4x".into()),
        three_d: Some("realesrgan_x4plus".into()),
    };
    let mut snapshot = UpscaleSelectionSnapshot::new(
        1,
        slots(UpscaleSelectSlot {
            name: "種類".into(),
            rule,
        }),
    );
    for (category, kind) in [
        (ImageCategory::RealLife, ModelKind::UpscaleNmkdSiax4x),
        (
            ImageCategory::Illustration,
            ModelKind::UpscaleRealEsrganAnime6B,
        ),
        (ImageCategory::Comic, ModelKind::UpscaleRealCugan4x),
        (ImageCategory::ThreeD, ModelKind::UpscaleRealEsrganX4Plus),
    ] {
        assert_eq!(
            snapshot.evaluate(1, [1, 1], category, AiFeatureMode::HighQuality),
            Ok(kind.into())
        );
    }
    assert_eq!(
        snapshot.evaluate(1, [1, 1], ImageCategory::RealLife, AiFeatureMode::Light),
        Err(UnselectedReason::ModeRestricted)
    );
    assert_eq!(
        snapshot.evaluate(
            2,
            [1, 1],
            ImageCategory::RealLife,
            AiFeatureMode::HighQuality
        ),
        Err(UnselectedReason::EmptySlot)
    );
    snapshot.models.remove("nmkd_siax_4x");
    assert_eq!(
        snapshot.evaluate(
            1,
            [1, 1],
            ImageCategory::RealLife,
            AiFeatureMode::HighQuality
        ),
        Err(UnselectedReason::ModelUnavailable)
    );
    snapshot.slots[0] = Some(UpscaleSelectSlot {
        name: "なし".into(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold: 0,
            at_least: None,
            below: Some("auto".into()),
        },
    });
    assert_eq!(
        snapshot.evaluate(
            1,
            [1, 1],
            ImageCategory::RealLife,
            AiFeatureMode::HighQuality
        ),
        Err(UnselectedReason::NoUpscale)
    );
    // Even a malformed imported target must never silently become Auto.
    if let Some(UpscaleSelectSlot {
        rule: UpscaleSelectRule::Size { threshold, .. },
        ..
    }) = &mut snapshot.slots[0]
    {
        *threshold = 2;
    }
    assert_eq!(
        snapshot.evaluate(
            1,
            [1, 1],
            ImageCategory::RealLife,
            AiFeatureMode::HighQuality
        ),
        Err(UnselectedReason::ModelUnavailable)
    );
}

#[test]
fn upscale_slots_saved_strings_keep_unknown_numbers_and_malformed_values() {
    for number in 1..=5 {
        let saved = format!("select:{number}");
        assert_eq!(
            UpscaleRequest::from_saved(Some(&saved)),
            UpscaleRequest::SelectSlot(number)
        );
    }
    for saved in [
        "select:0",
        "select:6",
        "select:256",
        "select:01",
        "select:-1",
        "select:",
        "select:１",
        "SELECT:1",
        "select:1 ",
    ] {
        let params: crate::adjustment::AdjustParams =
            serde_json::from_value(serde_json::json!({"upscale_model":saved})).unwrap();
        assert_eq!(
            params.upscale_request(),
            UpscaleRequest::Unknown(saved.into())
        );
        assert_eq!(
            serde_json::to_value(&params).unwrap()["upscale_model"],
            saved
        );
    }
    let owner = UpscaleSelectionOwner::default();
    let admitted = owner
        .capture()
        .try_admit(UpscaleRequest::SelectSlot(1), None)
        .unwrap();
    assert!(admitted.selection_digest().is_some());
    assert_eq!(
        admitted.snapshot.unwrap().evaluate(
            1,
            [1, 1],
            ImageCategory::Comic,
            AiFeatureMode::HighQuality
        ),
        Err(UnselectedReason::EmptySlot)
    );
}

#[test]
fn upscale_slots_preparing_display_does_not_admit_and_builtins_never_wait() {
    let owner = UpscaleSelectionOwner::preparing_for_test();
    let captured = owner.capture();
    assert!(
        captured
            .try_admit(UpscaleRequest::SelectSlot(1), None)
            .is_none()
    );
    for request in [
        UpscaleRequest::None,
        UpscaleRequest::Auto,
        UpscaleRequest::Model(ModelKind::UpscaleRealCugan4x.into()),
    ] {
        let admitted = captured
            .admit(request, None, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(admitted.selection_digest(), None);
        assert!(admitted.snapshot.is_none());
    }
}

#[test]
fn upscale_slots_worker_wait_is_cancelable_and_ready_capture_is_immutable() {
    let owner = UpscaleSelectionOwner::preparing_for_test();
    let cancel = Arc::new(AtomicBool::new(false));
    let waiting = owner.capture();
    let worker_cancel = cancel.clone();
    let (started, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        started.send(()).unwrap();
        waiting.admit(UpscaleRequest::SelectSlot(1), None, &worker_cancel)
    });
    receiver
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap();
    cancel.store(true, Ordering::Release);
    assert!(worker.join().unwrap().is_none());

    let waiting = owner.capture();
    let worker = std::thread::spawn(move || {
        waiting
            .admit(
                UpscaleRequest::SelectSlot(1),
                Some([1000, 700]),
                &AtomicBool::new(false),
            )
            .unwrap()
    });
    owner.publish(slots(size_slot(SelectionSizeMetric::LongEdge, 1000)));
    let admitted = worker.join().unwrap();
    let digest = admitted.selection_digest();
    owner.publish(slots(size_slot(SelectionSizeMetric::LongEdge, 1001)));
    assert_eq!(admitted.selection_digest(), digest);
    assert_eq!(
        admitted.snapshot.as_ref().unwrap().evaluate(
            1,
            admitted.canonical_dims.unwrap(),
            ImageCategory::RealLife,
            AiFeatureMode::HighQuality
        ),
        Ok(ModelKind::UpscaleRealEsrGeneralV3.into())
    );
    assert_ne!(
        owner
            .capture()
            .try_admit(UpscaleRequest::SelectSlot(1), None)
            .unwrap()
            .selection_digest(),
        digest
    );
}

#[test]
fn upscale_slots_digest_excludes_other_slots_revision_and_unrelated_availability() {
    let mut snapshot =
        UpscaleSelectionSnapshot::new(1, slots(size_slot(SelectionSizeMetric::Pixels, 42)));
    let digest = snapshot.selection_digest(1);
    snapshot.slots[0].as_mut().unwrap().name = "名前だけ変更".into();
    assert_eq!(snapshot.selection_digest(1), digest);
    snapshot.revision += 1;
    snapshot.slots[4] = Some(size_slot(SelectionSizeMetric::LongEdge, 100));
    snapshot.models.get_mut("realesrgan_anime6b").unwrap().1 = false;
    assert_eq!(snapshot.selection_digest(1), digest);
    snapshot.models.get_mut("nmkd_siax_4x").unwrap().1 = false;
    assert_ne!(snapshot.selection_digest(1), digest);
}

#[test]
fn upscale_slots_pdf_dimensions_ignore_render_size_and_keep_exact_points() {
    use crate::pdf_loader::{PdfPageContentType as Kind, PdfPageSizePoints as Points};
    for _render in [[1000, 1200], [4096, 4915], [6827, 8192]] {
        assert_eq!(
            canonical_pdf_selection_dims(Kind::Raster { w: 9000, h: 10800 }, None),
            Some([9000, 10800])
        );
        assert_eq!(
            canonical_pdf_selection_dims(
                Kind::Vector,
                Some(Points {
                    width: 612.0,
                    height: 792.0
                })
            ),
            Some([2550, 3300])
        );
    }
    assert_eq!(canonical_pdf_selection_dims(Kind::Vector, None), None);
    let exact = Points {
        width: 72.1199,
        height: 72.0,
    };
    assert_eq!(
        canonical_pdf_selection_dims(Kind::Vector, Some(exact)),
        Some([300, 300])
    );
    // A catalog-rounded page box cannot reconstruct the canonical size.
    let (w, h) = exact.catalog_layout_dims().unwrap();
    assert_eq!(
        canonical_pdf_selection_dims(
            Kind::Vector,
            Some(Points {
                width: w as f32 / 1000.0,
                height: h as f32 / 1000.0
            })
        ),
        Some([301, 300])
    );
}
