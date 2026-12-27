//! The same name boundary for inventory traversal and every index producer.
use std::path::{Path, PathBuf};

pub(crate) fn is_excluded_name(name: &std::ffi::OsStr) -> bool {
    crate::fs_entry::is_internal_app_entry_name(name) || name.to_string_lossy().starts_with("._")
}

pub(crate) fn is_excluded(place: &Path, path: &Path, common: &[PathBuf]) -> bool {
    if crate::books::path_is_under_any(path, common) {
        return true;
    }
    if !crate::metadata_ownership::contains(
        &crate::metadata_ownership::root_key(place),
        &crate::metadata_ownership::root_key(path),
    ) {
        return false;
    }
    path.components()
        .skip(place.components().count())
        .any(|c| is_excluded_name(c.as_os_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_names_below_place_are_checked_but_internal_ancestors_are_allowed() {
        let place = Path::new("C:/._parent/mimageviewer.meta.miv/photos");
        for child in [
            "._work/a.jpg",
            "mimageviewer.meta.miv/a.jpg",
            "normal/._part/a.jpg",
        ] {
            assert!(is_excluded(place, &place.join(child), &[]));
        }
        assert!(!is_excluded(place, &place.join("normal/a.jpg"), &[]));
        assert!(!is_excluded(place, place, &[]));
        assert!(is_excluded(
            place,
            &place.join("excluded/a.jpg"),
            &[place.join("excluded")]
        ));
    }
}
