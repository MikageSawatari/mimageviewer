use super::*;

#[cfg(windows)]
#[test]
fn folder_grid_rotation_in_another_context_evicts_only_stale_at_rest_and_retiring_tiles() {
    use crate::catalog::{CompositeRotationSnapshot, CompositeSlotRotation};
    use crate::cover_source_scope::LoadedCoverIdentity;
    use crate::rotation_db::Rotation;
    use crate::thumb_loader::{ThumbLoadOrigin, ThumbnailRequestId};

    struct Probe {
        generation: u64,
        cancel: Arc<AtomicBool>,
        cancelled: bool,
        reload: Arc<NotifyQueue>,
        heavy: Arc<NotifyQueue>,
        requests: Vec<ThumbnailRequestId>,
        projections: Vec<crate::app::thumbnail_requests::ThumbnailRequestProjection>,
        textures: Vec<egui::TextureId>,
    }

    fn seed(owner: &mut App, ctx: &egui::Context, prefix: &str) -> Probe {
        owner.items = (0..2)
            .map(|idx| GridItem::Folder(PathBuf::from(format!("c:/{prefix}/{idx}"))))
            .collect();
        owner.image_metas = vec![Some((17, 0)); 2];
        owner.thumbnails = (0..2)
            .map(|idx| {
                let texture = ctx.load_texture(
                    format!("grid-{prefix}-{idx}"),
                    egui::ColorImage::filled([4, 6], egui::Color32::WHITE),
                    Default::default(),
                );
                let mut thumbnail = ThumbnailState::loaded_raster(
                    texture,
                    ThumbLoadOrigin::SourceGenerated {
                        evaluated_display_px: 6,
                    },
                    false,
                    6,
                    crate::source_coverage::SourceCoverage::FullSource,
                    Some((40, 60)),
                    None,
                );
                if let ThumbnailState::Loaded {
                    composite_rotation,
                    cover,
                    ..
                } = &mut thumbnail
                {
                    *cover = LoadedCoverIdentity::Unrotatable;
                    *composite_rotation = Some(CompositeRotationSnapshot {
                        book_root_setting: owner.settings.book_root.clone(),
                        slots: vec![CompositeSlotRotation {
                            key: Some(format!("c:/{prefix}/{idx}/page.png")),
                            angle: 0,
                        }],
                    });
                }
                thumbnail
            })
            .collect();
        let textures = owner
            .thumbnails
            .iter()
            .map(|thumbnail| {
                let ThumbnailState::Loaded { tex, .. } = thumbnail else {
                    unreachable!()
                };
                tex.id()
            })
            .collect();
        owner.requested.clear();
        let requests = (0..2)
            .map(|idx| {
                let mut request = LoadRequest {
                    idx,
                    items_gen: owner.items_generation,
                    path: PathBuf::from(format!("c:/{prefix}/{idx}")),
                    ..Default::default()
                };
                request.request_id = owner
                    .requested
                    .begin_for_request(&request, ThumbnailRequestKind::Upgrade, None)
                    .unwrap();
                request
            })
            .collect::<Vec<_>>();
        owner.reload_queue = Some(Arc::new((Mutex::new(requests.clone()), Condvar::new())));
        owner.heavy_io_queue = Some(Arc::new((Mutex::new(requests.clone()), Condvar::new())));
        Probe {
            generation: owner.items_generation,
            cancel: Arc::clone(&owner.cancel_token),
            cancelled: owner.cancel_token.load(Ordering::Relaxed),
            reload: Arc::clone(owner.reload_queue.as_ref().unwrap()),
            heavy: Arc::clone(owner.heavy_io_queue.as_ref().unwrap()),
            requests: requests.iter().map(|request| request.request_id).collect(),
            projections: owner.requested.diagnostic_requests(),
            textures,
        }
    }

    // App and parked bundles expose the same context-owned resource fields.
    macro_rules! assert_context {
        ($state:expr, $probe:expr, $changed:expr) => {{
            let state = $state;
            let probe = $probe;
            let changed = $changed;
            assert_eq!(state.items_generation, probe.generation);
            assert!(Arc::ptr_eq(&state.cancel_token, &probe.cancel));
            assert_eq!(state.cancel_token.load(Ordering::Relaxed), probe.cancelled);
            assert!(Arc::ptr_eq(state.reload_queue.as_ref().unwrap(), &probe.reload));
            assert!(Arc::ptr_eq(state.heavy_io_queue.as_ref().unwrap(), &probe.heavy));
            for idx in 0..2 {
                if changed && idx == 0 {
                    assert!(matches!(state.thumbnails[idx], ThumbnailState::Evicted));
                    assert_eq!(state.requested.id(idx), None);
                } else {
                    assert!(matches!(&state.thumbnails[idx], ThumbnailState::Loaded { tex, .. }
                        if tex.id() == probe.textures[idx]));
                    assert_eq!(state.requested.id(idx), Some(probe.requests[idx]));
                }
            }
            let expected = if changed { vec![1] } else { vec![0, 1] };
            assert_eq!(state.requested.diagnostic_requests(), probe.projections.iter()
                .copied().filter(|request| !changed || request.idx != 0).collect::<Vec<_>>());
            for queue in [&probe.reload, &probe.heavy] {
                let rows = queue.0.lock().unwrap();
                assert_eq!(rows.iter().map(|request| request.idx).collect::<Vec<_>>(), expected);
                for request in rows.iter() {
                    assert_eq!(request.items_gen, probe.generation);
                    assert_eq!(request.request_id, probe.requests[request.idx]);
                }
            }
        }};
    }

    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    let main = app.viewer_context_main();
    let main_probe = seed(&mut app, &ctx, "affected");
    let mut sibling_probe = None;
    let sibling = app.build_window_context_for_test(18731, |owner| {
        sibling_probe = Some(seed(owner, &ctx, "unrelated"));
    });
    let sibling_probe = sibling_probe.unwrap();
    let mut retiring_probe = None;
    let retiring = app.build_window_context_for_test(18732, |owner| {
        retiring_probe = Some(seed(owner, &ctx, "affected"));
    });
    let retiring_probe = retiring_probe.unwrap();
    app.viewer_contexts.table.begin_retire(retiring).unwrap();
    let mut source_probe = None;
    let source = app.build_window_context_for_test(18733, |owner| {
        source_probe = Some(seed(owner, &ctx, "rotation-source"));
    });
    let source_probe = source_probe.unwrap();

    app.with_window_context_for_test(source, |owner| {
        assert_eq!(
            owner.viewer_contexts.table.residence(main),
            ContextResidence::AtRest
        );
        owner.update_rotation_page_owner([("c:/affected/0/page.png".into(), Rotation::Cw90)]);
        // Check before mounting main again: normal context swaps do not invoke
        // retained-root reconciliation, so the parked invalidation must do it.
        assert_context!(
            owner.viewer_contexts.table.at_rest(main).unwrap(),
            &main_probe,
            true
        );
        assert_context!(
            owner.viewer_contexts.table.at_rest(sibling).unwrap(),
            &sibling_probe,
            false
        );
        let Slot::Retiring(bundle) = owner.viewer_contexts.table.slots.get(&retiring).unwrap()
        else {
            panic!("retiring owner must remain retiring")
        };
        assert_context!(bundle, &retiring_probe, true);
        assert_context!(&*owner, &source_probe, false);
    });
    assert_context!(&*app, &main_probe, true);
    assert_context!(
        app.viewer_contexts.table.at_rest(sibling).unwrap(),
        &sibling_probe,
        false
    );
}
