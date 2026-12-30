//! Pure place planning. Filesystem link classification is supplied by the caller.
use crate::metadata_ownership::{MetadataOwnership, OwnedRange, contains, overlaps, root_key};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListTarget {
    pub favorite_id: Uuid,
    pub path: PathBuf,
    pub wants_list: bool,
    pub wants_similar_watch: bool,
}

impl ListTarget {
    pub(crate) fn is_active(&self) -> bool {
        self.wants_list || self.wants_similar_watch
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub path: PathBuf,
    pub root: String,
    /// Other independent places below this one (link barriers).
    pub excluded_roots: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WalkRoot {
    pub path: PathBuf,
    pub place: String,
    /// A fresh visited set and depth budget (40) belong to EACH walk root.
    pub range: OwnedRange,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Places {
    pub list: Vec<Place>,
    pub watches: Vec<Place>,
    pub walks: Vec<WalkRoot>,
    pub targets: Vec<ListTarget>,
    pub common_excluded: Vec<String>,
}

fn between_has_link(outer: &str, inner: &Path, is_link: &impl Fn(&Path) -> bool) -> bool {
    let mut current = Some(inner);
    while let Some(path) = current {
        let key = root_key(path);
        if key == outer || !contains(outer, &key) {
            break;
        }
        if path
            .file_name()
            .is_some_and(crate::file_list_eligibility::is_excluded_name)
            || is_link(path)
        {
            return true;
        }
        current = path.parent();
    }
    false
}

fn group(
    roots: &BTreeSet<String>,
    common: &[String],
    originals: &BTreeMap<String, PathBuf>,
    is_link: &impl Fn(&Path) -> bool,
) -> Vec<Place> {
    // Endpoint links make containment non-transitive. Compare only against
    // retained places, never a target that was itself folded into an ancestor.
    let mut outer: Vec<String> = Vec::new();
    for root in roots {
        if !outer
            .iter()
            .any(|a| contains(a, root) && !between_has_link(a, &originals[root], is_link))
        {
            outer.push(root.clone());
        }
    }
    outer
        .iter()
        .map(|root| Place {
            path: originals[root].clone(),
            root: root.clone(),
            excluded_roots: common
                .iter()
                .cloned()
                .chain(
                    outer
                        .iter()
                        .filter(|r| *r != root && contains(root, r))
                        .cloned(),
                )
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        })
        .collect()
}

pub(crate) fn plan_places(
    targets: &[ListTarget],
    common_excluded: &[PathBuf],
    is_link: impl Fn(&Path) -> bool,
) -> Places {
    let common: Vec<_> = common_excluded
        .iter()
        .map(|p| root_key(p))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let active = |t: &&ListTarget| !common.iter().any(|e| contains(e, &root_key(&t.path)));
    let list_roots: BTreeSet<_> = targets
        .iter()
        .filter(active)
        .filter(|t| t.wants_list)
        .map(|t| root_key(&t.path))
        .collect();
    let watch_roots = targets
        .iter()
        .filter(active)
        .filter(|t| t.is_active())
        .map(|t| root_key(&t.path))
        .collect();
    let mut originals = BTreeMap::new();
    let mut ordered = targets.iter().filter(|t| t.is_active()).collect::<Vec<_>>();
    ordered.sort_by_key(|t| t.favorite_id);
    for target in ordered {
        originals
            .entry(root_key(&target.path))
            .or_insert_with(|| target.path.clone());
    }
    let links = std::cell::RefCell::new(BTreeMap::new());
    let is_link = |path: &Path| {
        let key = root_key(path);
        *links
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| is_link(path))
    };
    let mut list = group(&list_roots, &common, &originals, &is_link);
    let watches = group(&watch_roots, &common, &originals, &is_link);
    let original = |root: &str| {
        targets
            .iter()
            .filter(|t| t.wants_list && root_key(&t.path) == root)
            .min_by_key(|t| t.favorite_id)
            .expect("place target")
            .path
            .clone()
    };
    for place in &mut list {
        place.path = original(&place.root);
    }
    let walks = list_roots
        .iter()
        .map(|root| {
            let place = list
                .iter()
                .filter(|p| contains(&p.root, root))
                .max_by_key(|p| p.root.len())
                .expect("list root has a place");
            WalkRoot {
                path: original(root),
                place: place.root.clone(),
                range: OwnedRange {
                    root: root.clone(),
                    exclusions: common
                        .iter()
                        .cloned()
                        .chain(
                            list_roots
                                .iter()
                                .filter(|r| *r != root && contains(root, r))
                                .cloned(),
                        )
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect(),
                },
            }
        })
        .collect();
    Places {
        list,
        watches,
        walks,
        targets: targets.to_vec(),
        common_excluded: common,
    }
}

/// Ranges no longer owned by any listed place. Marks belong to the stopped group.
pub(crate) fn diff_places(old: &Places, new: &Places) -> Vec<OwnedRange> {
    let mut removed = vec![];
    for p in &old.list {
        if !new.list.iter().any(|n| contains(&n.root, &p.root)) {
            removed.push(OwnedRange {
                root: p.root.clone(),
                exclusions: old
                    .common_excluded
                    .iter()
                    .cloned()
                    .chain(
                        new.list
                            .iter()
                            .filter(|n| contains(&p.root, &n.root))
                            .map(|n| n.root.clone()),
                    )
                    .collect(),
            });
        }
        for excluded in &new.common_excluded {
            if overlaps(&p.root, excluded)
                && !old.common_excluded.iter().any(|e| contains(e, excluded))
            {
                removed.push(OwnedRange {
                    root: if contains(&p.root, excluded) {
                        excluded.clone()
                    } else {
                        p.root.clone()
                    },
                    exclusions: old.common_excluded.clone(),
                });
            }
        }
    }
    removed
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Delivery {
    pub favorite_id: Uuid,
    /// Original notification path, or original registered path when clipped.
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangeRecipients {
    pub metadata: Vec<Delivery>,
    pub similar: Vec<Delivery>,
    /// Idle preparation has a single consumer, notified once for a listed path.
    pub notify_list: bool,
}

pub(crate) fn route_change(
    places: &Places,
    ownership: &MetadataOwnership,
    similar: &[(Uuid, PathBuf)],
    path: &Path,
    directory: bool,
) -> ChangeRecipients {
    let key = root_key(path);
    let original_root = |id, root: &str| {
        places
            .targets
            .iter()
            .find(|t| t.favorite_id == id && root_key(&t.path) == root)
            .map(|t| t.path.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_owned())
    };
    let event_path = path.to_string_lossy().into_owned();
    let mut out = ChangeRecipients::default();
    if directory {
        for owner in ownership
            .favorites
            .values()
            .filter(|o| o.effective_metadata)
        {
            if overlaps(&owner.root, &key)
                && owner.owned_range.as_ref().is_some_and(|r| {
                    r.contains(&key) || (contains(&key, &r.root) && r.contains(&r.root))
                })
            {
                out.metadata.push(Delivery {
                    favorite_id: owner.id,
                    path: if contains(&key, &owner.root) {
                        original_root(owner.id, &owner.root)
                    } else {
                        event_path.clone()
                    },
                });
            }
        }
    } else if let Some(owner) = ownership.owner(&key) {
        out.metadata.push(Delivery {
            favorite_id: owner.id,
            path: event_path.clone(),
        });
    }
    let mut deliveries = BTreeMap::new();
    for (id, original) in similar {
        let root = root_key(original);
        if contains(&root, &key) || (directory && contains(&key, &root)) {
            deliveries.insert(
                *id,
                if directory && contains(&key, &root) {
                    original.to_string_lossy().into_owned()
                } else {
                    event_path.clone()
                },
            );
        }
    }
    out.similar = deliveries
        .into_iter()
        .map(|(favorite_id, path)| Delivery { favorite_id, path })
        .collect();
    out.metadata.sort_by_key(|d| d.favorite_id);
    out.notify_list = notifies_list(places, &key, directory);
    out
}

pub(crate) fn notifies_list(places: &Places, key: &str, directory: bool) -> bool {
    places.list.iter().any(|p| {
        (contains(&p.root, key) || (directory && contains(key, &p.root)))
            && !places
                .common_excluded
                .iter()
                .any(|e| contains(e, key) || contains(e, &p.root))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_ownership::metadata_ownership;
    use crate::settings::FavoriteEntry;

    #[test]
    fn one_plan_reuses_link_answers_for_list_and_watch_grouping() {
        let calls = std::cell::RefCell::new(BTreeMap::new());
        let targets = [
            target(1, "c:/photos", true, false),
            target(2, "c:/photos/gap/inner", true, false),
        ];
        let places = plan_places(&targets, &[], |path| {
            *calls.borrow_mut().entry(root_key(path)).or_insert(0) += 1;
            false
        });
        assert_eq!(places.list, places.watches);
        assert_eq!(calls.borrow().len(), 2);
        assert!(calls.borrow().values().all(|count| *count == 1));
        // The memo is local to a plan, so the next plan inspects both paths anew.
        plan_places(&targets, &[], |path| {
            *calls.borrow_mut().entry(root_key(path)).or_insert(0) += 1;
            true
        });
        assert_eq!(calls.borrow()["c:/photos/gap/inner"], 2);
    }

    #[test]
    fn delivery_preserves_event_and_registered_drive_root_spelling() {
        let targets = [
            target(1, r"D:\", true, true),
            target(2, r"D:\Photos\MiXeD", true, true),
        ];
        let places = plan(&targets);
        let ownership = metadata_ownership(&targets.iter().map(favorite).collect::<Vec<_>>(), &[]);
        let similar = targets
            .iter()
            .map(|t| (t.favorite_id, t.path.clone()))
            .collect::<Vec<_>>();
        let root = route_change(&places, &ownership, &similar, Path::new(r"D:\"), true);
        assert_eq!(root.metadata[0].path, r"D:\");
        assert_eq!(root.similar[0].path, r"D:\");
        assert_eq!(root.metadata[1].path, r"D:\Photos\MiXeD");
        let event = r"D:\Photos\MiXeD\Image.JPG";
        let file = route_change(&places, &ownership, &similar, Path::new(event), false);
        assert_eq!(file.metadata[0].path, event);
        assert!(file.similar.iter().all(|d| d.path == event));
    }

    #[test]
    fn ancestor_timestamp_only_change_does_not_route_to_inner_registrations() {
        let targets = [
            target(1, "c:/photos", true, true),
            target(2, "c:/photos/inner", true, true),
        ];
        let places = plan(&targets);
        let favorites = targets.iter().map(favorite).collect::<Vec<_>>();
        let ownership = metadata_ownership(&favorites, &[]);
        let similar = targets
            .iter()
            .map(|t| (t.favorite_id, t.path.clone()))
            .collect::<Vec<_>>();
        let routes = route_change(&places, &ownership, &similar, Path::new("c:/photos"), false);
        assert_eq!(routes.metadata.len(), 1);
        assert_eq!(routes.metadata[0].favorite_id, Uuid::from_u128(1));
        assert_eq!(routes.similar.len(), 1);
        assert_eq!(routes.similar[0].favorite_id, Uuid::from_u128(1));
    }
    #[test]
    fn internal_names_between_explicit_roots_split_list_and_watch_places_without_io() {
        for inner in [
            "c:/photos/._work/inner",
            "c:/photos/mimageviewer.meta.miv/inner",
            "c:/photos/._inner",
        ] {
            let targets = [
                target(1, "c:/photos", true, true),
                target(2, inner, true, true),
            ];
            let places = plan_places(&targets, &[], |_| false);
            assert_eq!(places.list.len(), 2);
            assert_eq!(places.watches.len(), 2);
            assert_eq!(
                places
                    .walks
                    .iter()
                    .find(|w| w.range.root == inner)
                    .unwrap()
                    .place,
                inner
            );
        }
    }
    #[test]
    fn ancestor_directory_changes_route_to_all_overlapping_registrations() {
        let targets = [
            target(1, "c:/photos", true, true),
            target(2, "c:/photos/inner", true, true),
            target(3, "c:/photos2", true, true),
        ];
        let places = plan(&targets);
        let favorites = targets.iter().map(favorite).collect::<Vec<_>>();
        let ownership = metadata_ownership(&favorites, &[]);
        let similar = targets
            .iter()
            .map(|t| (t.favorite_id, t.path.clone()))
            .collect::<Vec<_>>();
        for path in ["c:", "c:/photos"] {
            let explicit = route_change(&places, &ownership, &similar, Path::new(path), true);

            assert!(explicit.notify_list);
            assert!(explicit.metadata.len() >= 2);
            assert!(explicit.similar.len() >= 2);
            assert!(explicit.similar.iter().all(|d| {
                contains(
                    &root_key(
                        &similar
                            .iter()
                            .find(|(id, _)| *id == d.favorite_id)
                            .unwrap()
                            .1,
                    ),
                    &d.path,
                )
            }));
        }
        let outside = route_change(&places, &ownership, &similar, Path::new("c:/photo"), false);
        assert!(outside.metadata.is_empty());
        assert!(outside.similar.is_empty());
        assert!(!outside.notify_list);
        let only_similar = plan(&[target(4, "d:/outer/inner", false, true)]);
        let recipients = route_change(
            &only_similar,
            &MetadataOwnership::default(),
            &[(Uuid::from_u128(4), "d:/outer/inner".into())],
            Path::new("d:/outer"),
            true,
        );
        assert_eq!(
            recipients.similar,
            vec![Delivery {
                favorite_id: Uuid::from_u128(4),
                path: "d:/outer/inner".into()
            }]
        );
        assert!(recipients.metadata.is_empty());
        assert!(!recipients.notify_list);
        // Only the appearance or absence of an ancestor concerns the list.
        let only_list = plan(&[target(5, "e:/outer/inner", true, false)]);
        for directory in [false, true] {
            assert_eq!(
                route_change(
                    &only_list,
                    &MetadataOwnership::default(),
                    &[],
                    Path::new("e:/outer"),
                    directory
                )
                .notify_list,
                directory
            );
        }
    }
    fn target(id: u128, path: &str, list: bool, similar: bool) -> ListTarget {
        ListTarget {
            favorite_id: Uuid::from_u128(id),
            path: path.into(),
            wants_list: list,
            wants_similar_watch: similar,
        }
    }
    fn plan(targets: &[ListTarget]) -> Places {
        plan_places(targets, &[], |_| false)
    }
    fn roots(places: &[Place]) -> Vec<&str> {
        places.iter().map(|p| p.root.as_str()).collect()
    }

    #[test]
    fn independent_list_watch_places_and_per_target_walk_partitions() {
        let targets = [
            target(1, "c:/photos", false, true),
            target(2, "c:/photos/inner", true, false),
            target(3, "C:/Photos/INNER/", true, true),
            target(4, "c:/photos/inner/deep", true, false),
        ];
        let p = plan_places(&targets, &["c:/photos/inner/private".into()], |_| false);
        assert_eq!(roots(&p.watches), vec!["c:/photos"]);
        assert_eq!(roots(&p.list), vec!["c:/photos/inner"]);
        assert_eq!(p.walks.len(), 2);
        let outer = &p.walks[0];
        assert!(!outer.range.contains("c:/photos/inner/deep/a.jpg"));
        assert!(!outer.range.contains("c:/photos/inner/private/a.jpg"));
        assert!(p.walks[1].range.contains("c:/photos/inner/deep/a.jpg"));
        assert_eq!(p.walks[1].place, "c:/photos/inner");
        let reversed: Vec<_> = targets.into_iter().rev().collect();
        let reverse = plan_places(&reversed, &["c:/photos/inner/private".into()], |_| false);
        assert_eq!(p.list, reverse.list);
        assert_eq!(p.watches, reverse.watches);
        assert_eq!(p.walks, reverse.walks);
    }

    #[test]
    fn endpoint_link_is_independent_and_its_nonlink_child_is_folded() {
        let p = plan_places(
            &[
                target(1, "c:/photos", true, true),
                target(2, "c:/photos/link", true, true),
                target(3, "c:/photos/link/inner", true, true),
            ],
            &[],
            |p| root_key(p) == "c:/photos/link",
        );
        assert_eq!(roots(&p.list), vec!["c:/photos", "c:/photos/link"]);
        assert_eq!(roots(&p.watches), roots(&p.list));
        assert_eq!(p.walks.len(), 3);
        assert_eq!(p.walks[2].place, "c:/photos/link");
    }

    fn favorite(t: &ListTarget) -> FavoriteEntry {
        FavoriteEntry {
            cover_auto_crop: Default::default(),
            id: t.favorite_id,
            name: String::new(),
            path: t.path.clone(),
            auto_index_metadata: true,
            auto_index_structure: false,
            auto_index_similar: false,
            auto_index_thumbs: false,
            idle_prepare_auto_tags: false,
            idle_prepare_captions: false,
            idle_prepare_range: crate::settings::IdlePrepareRange::All,
        }
    }
    #[test]
    fn file_owner_and_folder_overlap_distribution_clips_to_registered_root() {
        let ts = [
            target(1, "c:/photos", true, true),
            target(2, "c:/photos/inner", true, true),
            target(3, "c:/photos2", true, true),
        ];
        let favorites: Vec<_> = ts.iter().map(favorite).collect();
        let excluded = vec![PathBuf::from("c:/photos/private")];
        let ownership = metadata_ownership(&favorites, &excluded);
        let places = plan_places(&ts, &excluded, |_| false);
        let similar: Vec<_> = ts.iter().map(|t| (t.favorite_id, t.path.clone())).collect();
        let file = route_change(
            &places,
            &ownership,
            &similar,
            Path::new("c:/photos/inner/a.jpg"),
            false,
        );
        assert_eq!(
            file.metadata
                .iter()
                .map(|d| d.favorite_id)
                .collect::<Vec<_>>(),
            vec![Uuid::from_u128(2)]
        );
        assert_eq!(file.similar.len(), 2);
        assert!(file.notify_list);
        let folder = route_change(&places, &ownership, &similar, Path::new("c:/photos"), true);
        assert_eq!(folder.metadata.len(), 2);
        assert_eq!(folder.similar.len(), 2);
        assert_eq!(folder.similar[1].path, "c:/photos/inner");
        let parent = route_change(&places, &ownership, &similar, Path::new("c:"), true);
        assert_eq!(parent.similar.len(), 3);
        assert_eq!(parent.similar[0].path, "c:/photos");
        for directory in [false, true] {
            let private = route_change(
                &places,
                &ownership,
                &similar,
                Path::new("c:/photos/private/a.jpg"),
                directory,
            );
            assert!(private.metadata.is_empty());
            // Similar owns the current exclusion configuration, which may be
            // newer than this routing snapshot during a settings transition.
            assert_eq!(private.similar.len(), 1);
            assert!(!private.notify_list);
        }
    }

    #[test]
    fn index_and_ai_nesting_keep_existing_metadata_owner() {
        let targets = [
            target(1, "c:/photos", true, false),
            target(2, "c:/photos/inner", true, false),
        ];
        let places = plan(&targets);
        for metadata_index in [0, 1] {
            let mut favorites: Vec<_> = targets.iter().map(favorite).collect();
            for (index, favorite) in favorites.iter_mut().enumerate() {
                favorite.auto_index_metadata = index == metadata_index;
            }
            let ownership = metadata_ownership(&favorites, &[]);
            let recipients = route_change(
                &places,
                &ownership,
                &[],
                Path::new("c:/photos/inner/a.jpg"),
                false,
            );
            assert_eq!(recipients.metadata.len(), 1);
            assert_eq!(
                recipients.metadata[0].favorite_id,
                targets[metadata_index].favorite_id
            );
            assert!(recipients.notify_list);
            assert_eq!(roots(&places.list), vec!["c:/photos"]);
        }
    }
    #[test]
    fn removed_inventory_ranges_preserve_retained_inner_coverage_and_neighbors() {
        let outer = target(1, "c:/photos", true, false);
        let inner = target(2, "c:/photos/inner", true, false);
        let old = plan(&[outer.clone(), inner.clone()]);
        let retained = plan(&[inner.clone()]);
        let removed = diff_places(&old, &retained);
        assert_eq!(removed.len(), 1);
        assert!(removed[0].contains("c:/photos/old.jpg"));
        assert!(!removed[0].contains("c:/photos/inner/keep.jpg"));
        assert!(!removed[0].contains("c:/photos-2/keep.jpg"));
        assert!(diff_places(&old, &plan(&[outer])).is_empty());
        assert!(diff_places(&retained, &plan(&[]))[0].contains("c:/photos/inner/old.jpg"));
    }
    #[test]
    fn added_common_exclusion_deletes_only_newly_excluded_rows() {
        let targets = [target(1, "c:/photos", true, false)];
        let old = plan_places(&targets, &["c:/photos/private".into()], |_| false);
        let new = plan_places(
            &targets,
            &["c:/photos/private".into(), "c:/photos/hidden".into()],
            |_| false,
        );
        let removed = diff_places(&old, &new);
        assert_eq!(removed.len(), 1);
        assert!(removed[0].contains("c:/photos/hidden/old.jpg"));
        assert!(!removed[0].contains("c:/photos/keep.jpg"));
        assert!(diff_places(&old, &old).is_empty());
    }

    #[test]
    fn junction_between_and_inner_endpoint_split_places() {
        let outer = target(1, "c:/photos", true, true);
        let inner = target(2, "c:/photos/link/inner", true, true);
        let links = |p: &Path| root_key(p) == "c:/photos/link";
        let after = plan_places(&[outer.clone(), inner.clone()], &[], links);
        assert_eq!(
            roots(&after.list),
            vec!["c:/photos", "c:/photos/link/inner"]
        );
        assert_eq!(roots(&after.watches), roots(&after.list));
        assert!(
            after.list[0]
                .excluded_roots
                .contains(&"c:/photos/link/inner".into())
        );
        let endpoint = plan_places(
            &[outer, target(3, "c:/photos/link", true, true)],
            &[],
            links,
        );
        assert_eq!(roots(&endpoint.list), vec!["c:/photos", "c:/photos/link"]);
        let unrelated = plan_places(&[inner, target(4, "c:/photos", true, false)], &[], |p| {
            root_key(p) == "c:/photos/elsewhere"
        });
        assert_eq!(roots(&unrelated.list), vec!["c:/photos"]);
        assert_eq!(unrelated.walks.len(), 2); // independent visited sets, no alias suppression
    }
    #[test]
    fn common_exclusions_and_duplicate_paths_are_deterministic() {
        let p = plan_places(
            &[
                target(1, "C:/Photos/", true, false),
                target(2, "c:/photos", true, true),
                target(3, "c:/photos/private", true, true),
                target(4, "c:/photos2", true, false),
            ],
            &["c:/photos/private".into()],
            |_| false,
        );
        assert_eq!(roots(&p.list), vec!["c:/photos", "c:/photos2"]);
        assert_eq!(p.walks.len(), 2);
        assert!(!p.walks[0].range.contains("c:/photos/private/a.jpg"));
        let before = plan_places(
            &[target(1, "c:/photos", true, false)],
            &["c:/photos/private".into()],
            |_| false,
        );
        let after = plan_places(
            &[
                target(1, "c:/photos", true, false),
                target(2, "c:/photos/private", true, false),
            ],
            &["c:/photos/private".into()],
            |_| false,
        );
        assert!(diff_places(&before, &after).is_empty());
    }

    #[test]
    fn three_future_consumers_model_only_list_requirement_and_preserve_neighbor_partition() {
        // Bits model thumbnail/AI-tag/AI-caption consumers at the ListTarget
        // boundary. Their product-settings wiring belongs to stage B onward.
        for outer_exists in [false, true] {
            for metadata in [false, true] {
                for old_bits in 0u8..8 {
                    for new_bits in 0u8..8 {
                        let make = |bits: u8| {
                            let mut targets = vec![
                                target(1, "c:/photos/inner", metadata || bits != 0, true),
                                target(3, "d:/neighbor", true, false),
                            ];
                            if outer_exists {
                                targets.push(target(2, "c:/photos", true, false));
                            }
                            plan(&targets)
                        };
                        let old = make(old_bits);
                        let new = make(new_bits);
                        let old_wanted = metadata || old_bits != 0;
                        let new_wanted = metadata || new_bits != 0;
                        if old_wanted == new_wanted {
                            assert_eq!(old, new);
                        }
                        assert!(new.list.iter().any(|p| p.root == "d:/neighbor"));
                        assert!(new.walks.iter().any(|r| r.range.root == "d:/neighbor"));
                        assert_eq!(
                            new.walks.iter().any(|r| r.range.root == "c:/photos/inner"),
                            new_wanted
                        );
                        if outer_exists {
                            assert_eq!(
                                new.list.iter().filter(|p| p.root.starts_with("c:")).count(),
                                1
                            );
                            let outer = new
                                .walks
                                .iter()
                                .find(|r| r.range.root == "c:/photos")
                                .unwrap();
                            assert_eq!(
                                outer.range.contains("c:/photos/inner/image.png"),
                                !new_wanted
                            );
                        } else {
                            assert_eq!(
                                new.list.iter().any(|p| p.root == "c:/photos/inner"),
                                new_wanted
                            );
                        }
                        let removed = diff_places(&old, &new);
                        assert!(
                            removed
                                .iter()
                                .all(|scope| !scope.contains("d:/neighbor/image.png"))
                        );
                        if !outer_exists && old_wanted && !new_wanted {
                            assert_eq!(
                                removed.iter().map(|r| r.root.as_str()).collect::<Vec<_>>(),
                                vec!["c:/photos/inner"]
                            );
                        } else {
                            assert!(removed.is_empty());
                        }
                    }
                }
            }
        }
    }
}
