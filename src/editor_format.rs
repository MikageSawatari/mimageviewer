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
