//! Shared absence boundary for inventory and the later index-side deletion check.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "inventory observation is connected in T2")
)]
use std::path::Path;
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
