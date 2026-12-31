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
fn perf_names_require_the_entire_read_only_range() {
    for name in ["ai", "export_batch/item"] {
        let start = name.as_ptr() as usize;
        let end = start + name.len();
        assert_eq!(redact::perf_name_with_sections(name, &[(start, end)]), name);
        for sections in [&[][..], &[(start, end - 1)][..], &[(start + 1, end)][..]] {
            assert_ne!(redact::perf_name_with_sections(name, sections), name);
        }
    }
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

#[test]
fn backtrace_discards_unrecognized_lines_and_directories() {
    let text = crate::parse_backtrace_text(
        "garbage 日本語 空白🙂 2024.jpg cafe\n 0: core::panicking::panic\n at C:\\日本語 空白🙂 cafe\\example.rs:12:3\n",
    );
    assert_eq!(
        text.as_str(),
        "0: core::panicking::panic\n             at example.rs:12\n"
    );
}

#[cfg(feature = "test-script")]
#[test]
fn names_scope_restores_privacy_after_unwind() {
    let marker = "日本語 空白🙂 2024.jpg cafe".to_owned();
    assert!(!safe_format!("{marker}").as_str().contains(&marker));
    let result = std::panic::catch_unwind(|| {
        let _scope = crate::test_names::scope();
        assert_eq!(safe_format!("{marker}").as_str(), marker);
        assert_eq!(crate::test_names::text(&marker).as_str(), marker);
        panic!("scope unwind");
    });
    assert!(result.is_err());
    assert!(!crate::test_names::text(&marker).as_str().contains(&marker));
    assert!(!safe_format!("{marker}").as_str().contains(&marker));
}
