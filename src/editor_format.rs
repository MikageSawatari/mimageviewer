//! Formats containing an editor-rendered composite.
use std::path::Path;

pub const EDITOR_EXTENSIONS: &[&str] = &["psd", "psb", "clip", "kra", "ora"];

pub fn is_editor_ext(extension: &str) -> bool {
    EDITOR_EXTENSIONS
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

pub fn is_editor_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(is_editor_ext)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_extension_case_and_paths() {
        assert_eq!(EDITOR_EXTENSIONS.len(), 5);
        for ext in EDITOR_EXTENSIONS {
            assert!(is_editor_ext(&ext.to_ascii_uppercase()));
            assert!(is_editor_path(Path::new(&format!("file.{ext}"))));
        }
        assert!(!is_editor_path(Path::new("file.psd.png")));
        assert!(!is_editor_ext("xcf"));
    }
}

#[cfg(test)]
#[test]
fn editor_extension_lists_and_saved_priority_completion() {
    use crate::folder_tree::SUPPORTED_EXTENSIONS;
    assert_eq!(SUPPORTED_EXTENSIONS.len(), 40);
    assert_eq!(&SUPPORTED_EXTENSIONS[35..], EDITOR_EXTENSIONS);
    let defaults = crate::settings::default_image_ext_priority();
    let mut saved = defaults[..35].to_vec();
    saved.reverse();
    let original = saved.clone();
    assert!(crate::settings::normalize_image_ext_priority(&mut saved));
    assert_eq!(&saved[..35], &original);
    assert_eq!(&saved[35..], EDITOR_EXTENSIONS);
    assert!(!crate::settings::normalize_image_ext_priority(&mut saved));
}
