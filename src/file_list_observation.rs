//! Shared absence boundary for inventory and index-side deletion checks.
use std::path::Path;
use std::{collections::HashMap, path::PathBuf};
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Presence {
    Present,
    Absent,
    Uncertain,
}

pub(crate) fn observe_presence(
    place: &Path,
    target: &Path,
    mut exists: impl FnMut(&Path) -> std::io::Result<bool>,
) -> Presence {
    match exists(target) {
        Ok(true) => Presence::Present,
        Ok(false) => match exists(place) {
            Ok(true) => Presence::Absent,
            _ => Presence::Uncertain,
        },
        Err(_) => Presence::Uncertain,
    }
}

/// Evidence scoped to one bounded index comparison batch. Only a missing
/// parent followed by a visible place proves absence for its other children.
#[derive(Default)]
pub(crate) struct ComparePresence {
    parents: HashMap<PathBuf, ParentObservation>,
}

#[derive(Clone, Copy)]
enum ParentObservation {
    Present,
    Missing,
    MissingConfirmed,
    Uncertain,
}

impl ComparePresence {
    pub(crate) fn observe(
        &mut self,
        place: &Path,
        target: &Path,
        mut exists: impl FnMut(&Path) -> std::io::Result<bool>,
    ) -> Presence {
        let parent = target.parent();
        if parent.is_some_and(|p| {
            matches!(
                self.parents.get(p),
                Some(ParentObservation::MissingConfirmed)
            )
        }) {
            return Presence::Absent;
        }
        match exists(target) {
            Ok(true) => return Presence::Present,
            Err(_) => return Presence::Uncertain,
            Ok(false) => {}
        }
        let Some(parent) = parent.filter(|p| {
            let place = crate::metadata_ownership::root_key(place);
            let parent = crate::metadata_ownership::root_key(p);
            parent != place && crate::metadata_ownership::contains(&place, &parent)
        }) else {
            return match exists(place) {
                Ok(true) => Presence::Absent,
                _ => Presence::Uncertain,
            };
        };
        let parent_state =
            self.parents
                .entry(parent.to_path_buf())
                .or_insert_with(|| match exists(parent) {
                    Ok(true) => ParentObservation::Present,
                    Ok(false) => ParentObservation::Missing,
                    Err(_) => ParentObservation::Uncertain,
                });
        if matches!(parent_state, ParentObservation::Uncertain) {
            return Presence::Uncertain;
        }
        if !matches!(exists(place), Ok(true)) {
            return Presence::Uncertain;
        }
        if matches!(parent_state, ParentObservation::Missing) {
            *parent_state = ParentObservation::MissingConfirmed;
        }
        Presence::Absent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absence_rechecks_place_after_target_and_uncertainty_never_proves_absence() {
        let place = Path::new("D:\\");
        let target = Path::new("D:\\missing.jpg");
        let mut calls = Vec::new();
        let result = observe_presence(place, target, |path| {
            calls.push(path.to_path_buf());
            Ok(false)
        });
        assert_eq!(result, Presence::Uncertain);
        assert_eq!(calls, vec![target.to_path_buf(), place.to_path_buf()]);
        assert_eq!(
            observe_presence(place, target, |p| Ok(p == place)),
            Presence::Absent
        );
        assert_eq!(
            observe_presence(place, target, |p| if p == target {
                Ok(true)
            } else {
                panic!("existing target needs no absence check")
            }),
            Presence::Present
        );
        assert_eq!(
            observe_presence(place, target, |_| Err(
                std::io::ErrorKind::PermissionDenied.into()
            )),
            Presence::Uncertain
        );
    }
}
