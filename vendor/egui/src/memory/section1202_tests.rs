use super::*;

fn layer(name: &str, order: Order) -> LayerId {
    LayerId::new(order, Id::unique(name))
}

#[test]
fn section1202_ranks_are_stable_combined_and_cleared_per_pass() {
    let ids =
        ["both", "explicit", "touch_a", "touch_b", "idle"].map(|name| layer(name, Order::Middle));
    let [both, explicit, a, b, idle] = ids;
    let mut areas = Areas::default();
    for id in ids {
        areas.move_to_top(id);
    }
    areas.end_pass();
    areas.touch(b);
    areas.touch(a); // call order must not replace the previous relative order
    areas.touch(both);
    areas.move_to_top(explicit);
    areas.move_to_top(both);
    areas.end_pass();
    assert_eq!(areas.order(), &[idle, a, b, both, explicit]);
    assert!(areas.touched.is_empty());
    assert!(areas.wants_to_be_on_top.is_empty());
    areas.touch(idle);
    areas.end_pass();
    assert_eq!(areas.order().last(), Some(&idle));
}

#[test]
fn section1202_order_boundaries_and_sublayers_are_preserved() {
    let low = layer("low", Order::Middle);
    let parent = layer("parent", Order::Foreground);
    let child = layer("child", Order::Foreground);
    let high = layer("high", Order::Tooltip);
    let mut areas = Areas::default();
    for id in [child, parent, high, low] {
        areas.move_to_top(id);
    }
    areas.end_pass();
    areas.move_to_top(low);
    areas.touch(parent);
    areas.set_sublayer(parent, child);
    areas.end_pass();
    assert_eq!(areas.order(), &[low, parent, child, high]);
}

#[test]
fn section1202_same_ids_in_other_viewport_keep_their_order() {
    let mut memory = Memory::default();
    let a = layer("a", Order::Foreground);
    let b = layer("b", Order::Foreground);
    let other = crate::ViewportId::from_hash_of("other");
    let viewports = [crate::ViewportId::ROOT, other].into_iter().collect();
    for viewport_id in [crate::ViewportId::ROOT, other] {
        memory.begin_pass(
            &RawInput {
                viewport_id,
                ..Default::default()
            },
            &viewports,
        );
        memory.areas_mut().move_to_top(a);
        memory.areas_mut().move_to_top(b);
        memory.end_pass(&IdMap::default());
    }
    memory.begin_pass(&RawInput::default(), &viewports);
    memory.areas_mut().touch(a);
    memory.end_pass(&IdMap::default());
    assert_eq!(memory.areas().order(), &[b, a]);
    memory.begin_pass(
        &RawInput {
            viewport_id: other,
            ..Default::default()
        },
        &viewports,
    );
    assert_eq!(memory.areas().order(), &[a, b]);
    memory.end_pass(&IdMap::default());
}

#[cfg(feature = "persistence")]
#[test]
fn section1202_old_serde_form_has_no_touched_field() {
    // All fields in the pre-patch form, with a non-empty explicit request.
    #[derive(serde::Serialize)]
    struct OldAreas {
        areas: IdMap<area::AreaState>,
        visible_areas_last_frame: ahash::HashSet<LayerId>,
        visible_areas_current_frame: ahash::HashSet<LayerId>,
        order: Vec<LayerId>,
        order_map: OrderMap,
        wants_to_be_on_top: ahash::HashSet<LayerId>,
        sublayers: ahash::HashMap<LayerId, HashSet<LayerId>>,
    }
    let a = layer("saved", Order::Foreground);
    let old = OldAreas {
        areas: Default::default(),
        visible_areas_last_frame: Default::default(),
        visible_areas_current_frame: [a].into_iter().collect(),
        order: vec![a],
        order_map: Default::default(),
        wants_to_be_on_top: [a].into_iter().collect(),
        sublayers: Default::default(),
    };
    let encoded = ron::to_string(&old).unwrap();
    let mut restored: Areas = ron::from_str(&encoded).unwrap();
    assert!(restored.touched.is_empty());
    assert!(restored.wants_to_be_on_top.contains(&a));
    restored.touch(a);
    assert!(!ron::to_string(&restored).unwrap().contains("touched"));
    restored.end_pass();
    assert_eq!(restored.order(), &[a]);
}
