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

impl Places {
    /// Expand selected logical scopes into independent traversal starts. In
    /// particular, never share a visited set across the returned roots.
    pub(crate) fn walks_for_path(&self, scope: &OwnedRange, path: &Path) -> Vec<WalkRoot> {
        debug_assert_eq!(root_key(path), scope.root);
        let scopes = std::slice::from_ref(scope);
        let mut walks = BTreeMap::new();
        for base in &self.walks {
            for scope in scopes {
                if !overlaps(&base.range.root, &scope.root) {
                    continue;
                }
                let root = if contains(&base.range.root, &scope.root) {
                    scope.root.clone()
                } else {
                    base.range.root.clone()
                };
                let range = OwnedRange {
                    root: root.clone(),
                    exclusions: base
                        .range
                        .exclusions
                        .iter()
                        .chain(&scope.exclusions)
                        .cloned()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect(),
                };
                if range.contains(&root) {
                    walks.insert(
                        root,
                        WalkRoot {
                            path: if range.root == base.range.root {
                                base.path.clone()
                            } else {
                                path.to_path_buf()
                            },
                            place: base.place.clone(),
                            range,
                        },
                    );
                }
            }
        }
        walks.into_values().collect()
    }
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
        .filter(|t| t.wants_list || t.wants_similar_watch)
        .map(|t| root_key(&t.path))
        .collect();
    let mut originals = BTreeMap::new();
    let mut ordered = targets
        .iter()
        .filter(|t| t.wants_list || t.wants_similar_watch)
        .collect::<Vec<_>>();
    ordered.sort_by_key(|t| t.favorite_id);
    for target in ordered {
        originals
            .entry(root_key(&target.path))
            .or_insert_with(|| target.path.clone());
    }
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlacesDelta {
    pub stop_watches: Vec<String>,
    // Runtime starts missing controls from `Places.watches`; the pure planning
    // table also checks the exact set of newly introduced roots.
    #[cfg(test)]
    pub start_watches: Vec<String>,
    pub reuse_watches: Vec<String>,
    /// Logical ranges to walk once. Expand using the new per-target walk roots.
    pub walk_ranges: Vec<OwnedRange>,
    pub delete_ranges: Vec<OwnedRange>,
    pub walks: Vec<WalkRoot>,
    pub clear_walked: Vec<String>,
}

fn compact(roots: BTreeSet<String>) -> Vec<String> {
    roots
        .iter()
        .filter(|r| !roots.iter().any(|a| a != *r && contains(a, r)))
        .cloned()
        .collect()
}

pub(crate) fn diff_places(old: &Places, new: &Places, extensions_changed: bool) -> PlacesDelta {
    let old_w: BTreeSet<_> = old.watches.iter().map(|p| p.root.clone()).collect();
    let new_w: BTreeSet<_> = new.watches.iter().map(|p| p.root.clone()).collect();
    let mut delta = PlacesDelta {
        stop_watches: old_w.difference(&new_w).cloned().collect(),
        #[cfg(test)]
        start_watches: new_w.difference(&old_w).cloned().collect(),
        reuse_watches: old_w.intersection(&new_w).cloned().collect(),
        ..Default::default()
    };
    let mut walks = BTreeSet::new();
    for t in new.targets.iter().filter(|t| t.wants_list) {
        let root = root_key(&t.path);
        if !new.common_excluded.iter().any(|e| contains(e, &root))
            && new.list.iter().any(|p| contains(&p.root, &root))
            && !old.targets.iter().any(|o| {
                o.wants_list
                    && root_key(&o.path) == root
                    && !old.common_excluded.iter().any(|e| contains(e, &root))
                    && old.list.iter().any(|p| contains(&p.root, &root))
            })
        {
            walks.insert(root);
        }
    }
    for p in &new.list {
        if extensions_changed || old.common_excluded != new.common_excluded {
            walks.insert(p.root.clone());
        }
        let nearest = |places: &Places| {
            places
                .watches
                .iter()
                .filter(|w| contains(&w.root, &p.root))
                .max_by_key(|w| w.root.len())
                .map(|w| w.root.clone())
        };
        if nearest(old) != nearest(new) {
            walks.insert(p.root.clone());
        }
        for watch in &delta.stop_watches {
            if p.root != *watch && contains(&p.root, watch) {
                walks.insert(watch.clone());
            }
        }
    }
    let requested = walks.clone();
    delta.walk_ranges = compact(walks)
        .into_iter()
        .map(|root| OwnedRange {
            exclusions: new
                .common_excluded
                .iter()
                .cloned()
                .chain(
                    new.list
                        .iter()
                        .filter(|p| {
                            p.root != root
                                && contains(&root, &p.root)
                                && !requested.iter().any(|w| contains(&p.root, w))
                        })
                        .map(|p| p.root.clone()),
                )
                .collect(),
            root,
        })
        .collect();
    for p in &old.list {
        if !new.list.iter().any(|n| contains(&n.root, &p.root)) {
            delta.delete_ranges.push(OwnedRange {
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
        // A mark vouches for every row of its place, so it goes with any row
        // that is removed and with any range the place takes over.
        let mut clear = new.list.iter().find(|n| n.root == p.root).is_none_or(|n| {
            p.excluded_roots
                .iter()
                .any(|e| !n.excluded_roots.contains(e))
        });
        for excluded in &new.common_excluded {
            if overlaps(&p.root, excluded)
                && !old.common_excluded.iter().any(|e| contains(e, excluded))
            {
                delta.delete_ranges.push(OwnedRange {
                    root: if contains(&p.root, excluded) {
                        excluded.clone()
                    } else {
                        p.root.clone()
                    },
                    exclusions: old.common_excluded.clone(),
                });
                clear = true;
            }
        }
        if clear {
            delta.clear_walked.push(p.root.clone());
        }
    }
    for range in &delta.walk_ranges {
        let path = new
            .targets
            .iter()
            .chain(&old.targets)
            .filter(|t| root_key(&t.path) == range.root)
            .min_by_key(|t| t.favorite_id)
            .map(|t| t.path.clone());
        let path = path.expect("a reconfiguration walk originates at a registered target");
        delta.walks.extend(new.walks_for_path(range, &path));
    }
    delta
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
    out.notify_list = places.list.iter().any(|p| {
        (contains(&p.root, &key) || (directory && contains(&key, &p.root)))
            && !places
                .common_excluded
                .iter()
                .any(|e| contains(e, &key) || contains(e, &p.root))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata_ownership::metadata_ownership;
    use crate::settings::FavoriteEntry;
    #[test]
    fn same_registered_root_keeps_inventory_when_its_metadata_owner_changes() {
        let before = plan(&[
            target(1, "c:/photos", true, false),
            target(2, "c:/photos", false, false),
        ]);
        let after = plan(&[
            target(1, "c:/photos", false, false),
            target(2, "c:/photos", true, false),
        ]);
        let delta = diff_places(&before, &after, false);
        assert!(delta.walks.is_empty());
        assert!(delta.clear_walked.is_empty());
        assert!(delta.delete_ranges.is_empty());
        assert_eq!(delta.reuse_watches, vec!["c:/photos"]);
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
    fn changed_outer_watch_does_not_rescan_reused_link_place() {
        let inner = target(1, "c:/photos/link", true, true);
        let middle = target(2, "c:/photos", true, true);
        let outer = target(3, "c:/", true, true);
        let links = |p: &Path| root_key(p) == "c:/photos/link";
        let old = plan_places(&[inner.clone(), middle.clone()], &[], links);
        let new = plan_places(&[inner, middle, outer], &[], links);
        let delta = diff_places(&old, &new, false);
        assert!(delta.reuse_watches.contains(&"c:/photos/link".into()));
        assert_eq!(
            delta
                .walks
                .iter()
                .map(|w| w.place.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["c:"])
        );
        let only_link = plan_places(&[target(4, "c:/photos/link", true, true)], &[], links);
        assert_eq!(roots(&only_link.list), vec!["c:/photos/link"]);
    }
    #[test]
    fn removed_inner_target_keeps_original_path_in_cut_out_walk() {
        let outer = target(1, "D:\\", true, false);
        let inner = target(2, "D:\\Jump\\MiXeD", true, false);
        let old = plan_places(&[outer.clone(), inner.clone()], &[], |p| {
            root_key(p) == "d:/jump"
        });
        let new = plan_places(&[outer], &[], |p| root_key(p) == "d:/jump");
        let delta = diff_places(&old, &new, false);
        assert_eq!(delta.walks.len(), 1);
        assert_eq!(delta.walks[0].path, inner.path);
        assert_eq!(new.list[0].path, PathBuf::from("D:\\"));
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
    fn walk_roots(delta: &PlacesDelta) -> Vec<&str> {
        delta.walk_ranges.iter().map(|r| r.root.as_str()).collect()
    }

    #[test]
    fn configuration_changes_table_matches_section_six() {
        let outer = target(1, "c:/photos", true, false);
        let inner = target(2, "c:/photos/inner", true, false);
        let similar = target(3, "c:/photos", false, true);
        let disabled = target(1, "c:/photos", false, false);
        // wants_list intentionally says nothing about which consumer is on:
        // index outside / AI inside and the inverse have the same inventory.
        let cases = vec![
            (
                "first feature",
                vec![],
                vec![outer.clone()],
                vec!["c:/photos"],
                vec!["c:/photos"],
                vec![],
            ),
            (
                "second feature on",
                vec![outer.clone()],
                vec![outer.clone()],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "index off while AI remains",
                vec![outer.clone()],
                vec![outer.clone()],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "index on while AI remains",
                vec![outer.clone()],
                vec![outer.clone()],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "scope or days changed",
                vec![outer.clone()],
                vec![outer.clone()],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "add inner",
                vec![outer.clone()],
                vec![outer.clone(), inner.clone()],
                vec!["c:/photos/inner"],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "remove inner",
                vec![outer.clone(), inner.clone()],
                vec![outer.clone()],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "add outer",
                vec![inner.clone()],
                vec![outer.clone(), inner.clone()],
                vec!["c:/photos"],
                vec!["c:/photos"],
                vec![],
            ),
            (
                "remove outer",
                vec![outer.clone(), inner.clone()],
                vec![inner.clone()],
                vec!["c:/photos/inner"],
                vec!["c:/photos/inner"],
                vec![],
            ),
            (
                "last feature off",
                vec![outer.clone()],
                vec![disabled],
                vec![],
                vec![],
                vec![],
            ),
            (
                "similar outside add list inside",
                vec![similar.clone()],
                vec![similar.clone(), inner.clone()],
                vec!["c:/photos/inner"],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "similar outside remove list inside",
                vec![similar.clone(), inner.clone()],
                vec![similar.clone()],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "similar outside list on",
                vec![similar.clone(), target(2, "c:/photos/inner", false, false)],
                vec![similar.clone(), inner.clone()],
                vec!["c:/photos/inner"],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "similar outside list off",
                vec![similar.clone(), inner.clone()],
                vec![similar.clone(), target(2, "c:/photos/inner", false, false)],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
            (
                "remove similar outside",
                vec![similar.clone(), inner.clone()],
                vec![inner.clone()],
                vec!["c:/photos/inner"],
                vec!["c:/photos/inner"],
                vec![],
            ),
            (
                "move root",
                vec![outer.clone()],
                vec![target(1, "d:/photos", true, false)],
                vec!["d:/photos"],
                vec!["d:/photos"],
                vec![],
            ),
            (
                "idle or elapsed time",
                vec![outer.clone()],
                vec![outer.clone()],
                vec![],
                vec![],
                vec!["c:/photos"],
            ),
        ];
        for (name, before, after, walks, starts, reuse) in cases {
            let delta = diff_places(&plan(&before), &plan(&after), false);
            assert_eq!(walk_roots(&delta), walks, "{name}");
            assert_eq!(delta.start_watches, starts, "{name}");
            assert_eq!(delta.reuse_watches, reuse, "{name}");
        }
        let p = plan(&[outer]);
        assert_eq!(walk_roots(&diff_places(&p, &p, true)), vec!["c:/photos"]);
        let excluded = plan_places(&p.targets, &["c:/photos/private".into()], |_| false);
        let delta = diff_places(&p, &excluded, false);
        assert_eq!(walk_roots(&delta), vec!["c:/photos"]);
        assert!(
            delta
                .delete_ranges
                .iter()
                .any(|r| r.contains("c:/photos/private/a.jpg"))
        );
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
        let selected = p.walks_for_path(
            &OwnedRange {
                root: "c:/photos/inner".into(),
                exclusions: vec![],
            },
            Path::new("c:/photos/inner"),
        );
        assert_eq!(selected, p.walks);
        let deep = p.walks_for_path(
            &OwnedRange {
                root: "c:/photos/inner/deep/more".into(),
                exclusions: vec![],
            },
            Path::new("c:/photos/inner/deep/more"),
        );
        assert_eq!(deep.len(), 1);
        assert_eq!(deep[0].range.root, "c:/photos/inner/deep/more");
        let reversed: Vec<_> = targets.into_iter().rev().collect();
        let reverse = plan_places(&reversed, &["c:/photos/inner/private".into()], |_| false);
        assert_eq!(p.list, reverse.list);
        assert_eq!(p.watches, reverse.watches);
        assert_eq!(p.walks, reverse.walks);
    }

    #[test]
    fn junction_between_and_inner_endpoint_split_places() {
        let outer = target(1, "c:/photos", true, true);
        let inner = target(2, "c:/photos/link/inner", true, true);
        let links = |p: &Path| root_key(p) == "c:/photos/link";
        let before = plan_places(&[outer.clone()], &[], links);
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
        let added = diff_places(&before, &after, false);
        assert_eq!(walk_roots(&added), vec!["c:/photos/link/inner"]);
        assert_eq!(
            after
                .walks_for_path(&added.walk_ranges[0], Path::new("c:/photos/link/inner"))
                .iter()
                .map(|w| w.range.root.as_str())
                .collect::<Vec<_>>(),
            vec!["c:/photos/link/inner"]
        );
        assert_eq!(added.reuse_watches, vec!["c:/photos"]);
        let removed = diff_places(&after, &before, false);
        assert_eq!(walk_roots(&removed), vec!["c:/photos/link/inner"]);
        assert_eq!(
            before
                .walks_for_path(&removed.walk_ranges[0], Path::new("c:/photos/link/inner"))
                .iter()
                .map(|w| w.range.root.as_str())
                .collect::<Vec<_>>(),
            vec!["c:/photos/link/inner"]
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
    fn a_kept_place_loses_its_mark_with_removed_rows_or_a_taken_over_range() {
        let targets = [target(1, "c:/photos", true, false)];
        let open = plan(&targets);
        let excluded = plan_places(&targets, &["c:/photos/nested".into()], |_| false);
        let added = diff_places(&open, &excluded, false);
        assert_eq!(added.delete_ranges.len(), 1);
        assert_eq!(added.clear_walked, vec!["c:/photos"]);
        assert!(diff_places(&open, &open, false).clear_walked.is_empty());

        let outer = target(1, "c:/photos", true, false);
        let inner = target(2, "c:/photos/link/inner", true, false);
        let link = |p: &Path| root_key(p) == "c:/photos/link";
        let both = plan_places(&[outer.clone(), inner], &[], link);
        assert_eq!(both.list.len(), 2);
        let merged = plan_places(&[outer], &[], link);
        let mut cleared = diff_places(&both, &merged, false).clear_walked;
        cleared.sort();
        assert_eq!(cleared, vec!["c:/photos", "c:/photos/link/inner"]);
        assert!(
            !diff_places(&merged, &both, false)
                .clear_walked
                .contains(&"c:/photos".to_owned())
        );
    }

    #[test]
    fn deletion_ranges_preserve_retained_coverage_and_neighbors() {
        let outer = target(1, "c:/photos", true, false);
        let inner = target(2, "c:/photos/inner", true, false);
        let before = plan(&[outer.clone(), inner.clone()]);
        let remove_inner = diff_places(&before, &plan(&[outer]), false);
        assert!(remove_inner.delete_ranges.is_empty());
        let remove_outer = diff_places(&before, &plan(&[inner.clone()]), false);
        assert!(
            remove_outer
                .delete_ranges
                .iter()
                .any(|r| r.contains("c:/photos/a.jpg"))
        );
        for path in ["c:/photos/inner/a.jpg", "c:/photos2/a.jpg"] {
            assert!(remove_outer.delete_ranges.iter().all(|r| !r.contains(path)));
        }
        assert_eq!(remove_outer.clear_walked, vec!["c:/photos"]);
        let none = diff_places(&plan(&[inner]), &plan(&[]), false);
        assert_eq!(none.stop_watches, vec!["c:/photos/inner"]);
        assert!(none.delete_ranges[0].contains("c:/photos/inner/a.jpg"));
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
        let delta = diff_places(&plan(&[]), &p, false);
        assert_eq!(walk_roots(&delta), vec!["c:/photos", "c:/photos2"]);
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
        assert!(diff_places(&before, &after, false).walk_ranges.is_empty());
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
}
