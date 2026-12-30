use super::*;

#[test]
fn read_only_sections_fail_closed() {
    let no_sections = [];
    assert!(!sections::is_word("cache_miss", &no_sections));
    assert!(redact::word_with_sections("cache_miss", &no_sections).starts_with("<s "));
    assert!(
        literal_with_sections("plain text", &no_sections)
            .as_str()
            .starts_with("<s ")
    );
    let text = "cache_miss";
    let pointer = text.as_ptr() as usize;
    assert!(sections::is_word(text, &[(pointer, pointer + text.len())]));
    assert!(!sections::is_word(
        text,
        &[(pointer, pointer + text.len() - 1)]
    ));
}

#[test]
fn deterministic_keys_and_paths() {
    let first = [1; 32];
    let second = [2; 32];
    let path = r"C:\Folder\Name.JPG";
    let variants = [r"c:/folder/name.jpg", r"\\?\C:\Folder\Name.JPG"];
    let expected = redact::path_with_key(path, Some(&first), false);
    for variant in variants {
        assert_eq!(
            expected,
            redact::path_with_key(variant, Some(&first), false)
        );
    }
    assert_eq!(
        redact::path_with_key(r"\\Server\Share\Name.png", Some(&first), false),
        redact::path_with_key(r"\\?\UNC\server\share\name.png", Some(&first), false)
    );
    assert_ne!(expected, redact::path_with_key(path, Some(&second), false));
    assert_ne!(
        redact::number(Some(&first), b"folder", b"same"),
        redact::number(Some(&first), b"file", b"same")
    );
    assert_ne!(
        redact::number(Some(&first), b"text", b"same"),
        redact::number(Some(&first), b"file", b"same")
    );
    let id = redact::number(Some(&first), b"text", b"same").unwrap();
    assert_eq!(id.len(), 16);
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(redact::path_with_key(path, None, false), "<p n18>");
    assert_eq!(redact::text_with_key("secret", None), "<s n6>");
    assert!(
        redact::path_with_key(r"C:\private\file.secret", Some(&first), false).contains(".other")
    );
}
