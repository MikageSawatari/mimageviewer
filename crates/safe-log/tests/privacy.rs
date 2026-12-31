use mimageviewer_safe_log::{
    RoundedBytes, legacy_text, legacy_value, legacy_word, path_key, perf_fields, perf_value,
    register_words, safe_format,
};
use std::borrow::Cow;
use std::cell::Cell;
use std::ffi::{CString, OsString};
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

#[test]
fn explicit_perf_arrays_preserve_nested_fields_and_evaluate_in_order() {
    let calls = Cell::new(0);
    let next = || {
        calls.set(calls.get() + 1);
        calls.get()
    };
    let secret = String::from("PRIVATE_NAME_1372");
    let fields = perf_fields!("items": @array [next(), {"next": next()}, @array [secret, next()]], "empty": @array []);
    let items = &fields.as_value()["items"];
    assert_eq!(items[0], 1);
    assert_eq!(items[1]["next"], 2);
    assert!(items[2][0].as_str().unwrap().starts_with("<s "));
    assert_eq!(items[2][1], 3);
    assert_eq!(fields.as_value()["empty"], serde_json::json!([]));
    assert_eq!(calls.get(), 3);
}

#[test]
fn stable_ids_use_process_local_numbers_without_formatting_the_integer() {
    let id = 0x1234_5678_9abc_def0u64;
    let expected = safe_format!("{}", format!("0x{id:016x}"));
    assert_eq!(
        safe_format!("{:?}", mimageviewer_safe_log::StableId::new(id)),
        expected
    );
    assert_eq!(
        perf_value!(mimageviewer_safe_log::StableId::new(id))
            .as_value()
            .as_str(),
        Some(expected.as_str())
    );
    assert!(!expected.as_str().contains("123456789abcdef0"));
}

#[test]
fn literal_words_and_runtime_copies() {
    fn fixed_word() -> &'static str {
        "cache_miss"
    }
    assert_eq!(safe_format!("{}", fixed_word()).as_str(), "cache_miss");
    for word in ["cache_miss", "io.read", "Zip"] {
        assert_eq!(safe_format!("{word}").as_str(), word);
        assert_eq!(legacy_word(word).as_str(), word);
        assert_eq!(
            safe_format!("{:?}", Some(word)).as_str(),
            format!("Some({word})")
        );
        let owned = word.to_owned();
        let leaked = Box::leak(owned.clone().into_boxed_str());
        let mut stack = [0_u8; 32];
        stack[..word.len()].copy_from_slice(word.as_bytes());
        let copied = std::str::from_utf8(&stack[..word.len()]).unwrap();
        for text in [&*owned, &*leaked, copied] {
            assert!(safe_format!("{text}").as_str().starts_with("<s "));
            assert!(legacy_word(text).as_str().starts_with("<s "));
            assert!(
                safe_format!("{:?}", Some(text))
                    .as_str()
                    .starts_with("Some(<s ")
            );
        }
        assert!(safe_format!("{owned}").as_str().starts_with("<s "));
    }
    for word in [
        "%E3",
        "a",
        "ab",
        "000",
        "0-0",
        "0x1234abcd",
        "os error 12345",
        "日本語",
        "two words",
        "abc!",
    ] {
        assert!(safe_format!("{word}").as_str().starts_with("<s "), "{word}");
        assert!(
            safe_format!("{:?}", Some(word))
                .as_str()
                .starts_with("Some(<s ")
        );
    }
    for name in ["2024", "cafe", "dead.beef", "mixed-名!"] {
        assert!(
            safe_format!("{}", name.to_owned())
                .as_str()
                .starts_with("<s ")
        );
    }
    let padded = String::from(" cache_miss ");
    assert!(
        safe_format!("{}", padded.trim())
            .as_str()
            .starts_with("<s ")
    );
}

#[test]
fn percent_encoding_fragments() {
    // Same layout as percent_encode_byte: choose a three-byte slice of a static table.
    static TABLE: &str = concat!(
        "%80%81%82%83%84%85%86%87%88%89%8A%8B%8C%8D%8E%8F",
        "%90%91%92%93%94%95%96%97%98%99%9A%9B%9C%9D%9E%9F",
        "%A0%A1%A2%A3%A4%A5%A6%A7%A8%A9%AA%AB%AC%AD%AE%AF",
        "%B0%B1%B2%B3%B4%B5%B6%B7%B8%B9%BA%BB%BC%BD%BE%BF",
        "%C0%C1%C2%C3%C4%C5%C6%C7%C8%C9%CA%CB%CC%CD%CE%CF",
        "%D0%D1%D2%D3%D4%D5%D6%D7%D8%D9%DA%DB%DC%DD%DE%DF",
        "%E0%E1%E2%E3%E4%E5%E6%E7%E8%E9%EA%EB%EC%ED%EE%EF",
        "%F0%F1%F2%F3%F4%F5%F6%F7%F8%F9%FA%FB%FC%FD%FE%FF"
    );
    struct Encoded;
    impl fmt::Display for Encoded {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            for &byte in "日本語".as_bytes() {
                let offset = usize::from(byte - 128) * 3;
                f.write_str(&TABLE[offset..offset + 3])?;
            }
            Ok(())
        }
    }
    for &byte in "日本語".as_bytes() {
        let offset = usize::from(byte - 128) * 3;
        assert!(
            safe_format!("{}", &TABLE[offset..offset + 3])
                .as_str()
                .starts_with("<s ")
        );
    }
    assert_eq!(safe_format!("{}", Encoded).as_str(), "<v n27>");
}

#[test]
fn unknown_whole_value_and_single_display() {
    struct Chars<'a>(&'a str, &'a Cell<usize>);
    impl fmt::Display for Chars<'_> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            use fmt::Write;
            self.1.set(self.1.get() + 1);
            for c in self.0.chars() {
                f.write_char(c)?;
            }
            Ok(())
        }
    }
    let calls = Cell::new(0);
    for name in [
        "secret",
        "dead.beef",
        "000",
        "0-0",
        "cafe",
        "0x1234abcd",
        "os error 12345",
    ] {
        assert_eq!(
            safe_format!("{}", Chars(name, &calls)).as_str(),
            format!("<v n{}>", name.len())
        );
    }
    assert_eq!(calls.get(), 7);
    #[derive(Debug)]
    enum Payload {
        Zip(String),
        Idle,
    }
    let payload = Payload::Zip("secret".into());
    if let Payload::Zip(value) = &payload {
        assert_eq!(value.len(), 6);
    }
    for value in [
        safe_format!("{:?}", payload),
        safe_format!("{:?}", Payload::Idle),
        safe_format!("{:?}", CString::new("secret").unwrap()),
        safe_format!("{:?}", OsString::from("secret")),
        safe_format!("{:?}", &b"secret"[..]),
    ] {
        assert!(value.as_str().starts_with("<v n"), "{value}");
        assert!(!value.as_str().contains("secret"));
    }
    struct Reentrant;
    impl fmt::Display for Reentrant {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(safe_format!("nested {}", 3).as_str())
        }
    }
    assert_eq!(safe_format!("{}", Reentrant).as_str(), "<v n8>");
    struct Failed;
    impl fmt::Display for Failed {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("secret")?;
            Err(fmt::Error)
        }
    }
    assert_eq!(safe_format!("{}", Failed).as_str(), "<v n6>");
    assert!(
        safe_format!("{:?}", Some(Payload::Idle))
            .as_str()
            .starts_with("<v n")
    );
    fn generic<T: fmt::Display>(value: T) -> String {
        safe_format!("{value}").into_string()
    }
    assert_eq!(generic(123), "<v n3>");
}

#[test]
fn format_syntax_and_evaluation_order() {
    let name = 17;
    let x = (3, true);
    let w = 8;
    assert_eq!(
        safe_format!(
            "{{ {} {name} {0} {x:?} {:>8.3} {:#x} {:>w$}",
            17,
            1.23456,
            15,
            7
        )
        .as_str(),
        format!(
            "{{ {} {name} {0} {x:?} {:>8.3} {:#x} {:>w$}",
            17, 1.23456, 15, 7
        )
    );
    assert_eq!(safe_format!("{:.*}", 3, 1.23456).as_str(), "1.235");
    assert_eq!(
        safe_format!("{0:1$.2} {0:-}", 1.25, 8).as_str(),
        format!("{0:1$.2} {0:-}", 1.25, 8)
    );
    assert_eq!(safe_format!("{:#?}", x).as_str(), format!("{:#?}", x));
    assert_eq!(
        safe_format!("{thing:*>+08.2}", thing = 1.25).as_str(),
        format!("{thing:*>+08.2}", thing = 1.25)
    );
    assert_eq!(
        safe_format!("{:+#010x} {:^7} {:e}", 23, 7, 0.125).as_str(),
        format!("{:+#010x} {:^7} {:e}", 23, 7, 0.125)
    );
    macro_rules! via_macro {
        ($fmt:literal) => {
            safe_format!($fmt)
        };
    }
    assert_eq!(via_macro!("{name}").as_str(), "17");
    struct Holder;
    impl fmt::Debug for Holder {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("secret")
        }
    }
    impl Holder {
        fn line(&self) -> String {
            safe_format!("holder {self:?}").into_string()
        }
    }
    assert_eq!(Holder.line(), "holder <v n6>");
    let calls = std::cell::RefCell::new(Vec::new());
    let make = |n| {
        calls.borrow_mut().push(n);
        n
    };
    assert_eq!(
        safe_format!("{1} {0} {1}", make(1), make(2)).as_str(),
        "2 1 2"
    );
    assert_eq!(*calls.borrow(), vec![1, 2]);
    assert!(
        safe_format!("{}", String::from("secret").as_str())
            .as_str()
            .starts_with("<s ")
    );
}

#[test]
fn known_types_paths_references_and_options() {
    let mut number = 42;
    let mut owned = String::from("secret");
    assert_eq!(
        safe_format!("{} {:?}", &&&mut number, Some((3, true))).as_str(),
        "42 Some((3, true))"
    );
    assert_eq!(
        safe_format!("{:?}", Duration::from_millis(123)).as_str(),
        "123ms"
    );
    assert_eq!(
        safe_format!("{:?}", std::thread::current().id()).as_str(),
        format!("{:?}", std::thread::current().id())
    );
    assert_eq!(
        safe_format!("{:?}", std::io::ErrorKind::NotFound).as_str(),
        "NotFound"
    );
    assert!(safe_format!("{}", &&mut owned).as_str().starts_with("<s "));
    assert_eq!(safe_format!("{:?}", None::<String>).as_str(), "None");
    let path = PathBuf::from(r"C:\private\日本語.jpg");
    let repr = safe_format!("{:?}", path);
    assert!(repr.as_str().starts_with("<p "));
    assert_eq!(repr, safe_format!("{}", path.as_path()));
    assert_eq!(repr, safe_format!("{}", path.display()));
    assert_eq!(repr, safe_format!("{}", path.to_string_lossy()));
    assert_eq!(
        repr,
        safe_format!("{}", Cow::<str>::Owned(path.to_string_lossy().into_owned()))
    );
    assert_eq!(
        repr,
        safe_format!("{}", r"c:/PRIVATE/日本語.JPG".to_owned())
    );
    assert_eq!(repr, path_key(path.to_str().unwrap()));
    let borrowed: Cow<'_, str> = Cow::Borrowed("cache_miss");
    assert!(safe_format!("{}", borrowed).as_str().starts_with("<s "));
    assert!(
        safe_format!("{}", Cow::<str>::Owned("cache_miss".into()))
            .as_str()
            .starts_with("<s ")
    );
    let io = std::io::Error::from_raw_os_error(3);
    assert_eq!(
        safe_format!("{io}").as_str(),
        format!("io::{:?} os=3", io.kind())
    );
    assert_eq!(
        safe_format!("{:?}", std::io::Error::other("secret")).as_str(),
        "io::Other"
    );
}

#[test]
fn registration_perf_and_legacy() {
    enum State {
        Idle,
        Hidden,
    }
    register_words!(State { State::Idle => "Idle", State::Hidden => "%E3" });
    assert_eq!(safe_format!("{:?}", State::Idle).as_str(), "Idle");
    assert!(
        safe_format!("{}", State::Hidden)
            .as_str()
            .starts_with("<s ")
    );
    let fields = perf_fields! {"count": 7, "allocation": {"enabled": true, "name": String::from("secret")}, "state": State::Idle};
    let json = fields.as_value();
    assert_eq!(json["count"], 7);
    assert_eq!(json["allocation"]["enabled"], true);
    assert!(
        json["allocation"]["name"]
            .as_str()
            .unwrap()
            .starts_with("<s ")
    );
    assert_eq!(json["state"], "Idle");
    assert_eq!(perf_value!(Some(7)).as_value(), &serde_json::json!(7));
    assert_eq!(
        perf_value!(None::<u32>).as_value(),
        &serde_json::Value::Null
    );
    assert_eq!(perf_value!(5.25).as_value(), &serde_json::json!(5.25));
    assert_eq!(perf_value!(true).as_value(), &serde_json::json!(true));
    assert_eq!(
        perf_value!((3, true)).as_value(),
        &serde_json::json!([3, true])
    );
    assert!(
        perf_value!(String::from("Idle"))
            .as_value()
            .as_str()
            .unwrap()
            .starts_with("<s ")
    );
    let calls = std::cell::RefCell::new(Vec::new());
    let make = |n| {
        calls.borrow_mut().push(n);
        n
    };
    let ordered = perf_fields! {"first": make(1), "nested": {"second": make(2)}, "third": make(3)};
    assert_eq!(*calls.borrow(), [1, 2, 3]);
    assert_eq!(ordered.as_value()["nested"]["second"], 2);
    let legacy = legacy_value(&serde_json::json!({"secret": ["secret", 7, true, null]}));
    assert!(!legacy.as_value().to_string().contains("secret"));
    assert!(legacy.as_value().to_string().contains("true"));
    let site = std::panic::Location::caller();
    assert!(legacy_text(site, 6).as_str().ends_with(" n6>"));
    assert_eq!(RoundedBytes::new(1023).get(), Some(0));
    assert_eq!(RoundedBytes::new(1024).get(), Some(1024));
    assert_eq!(RoundedBytes::unknown().get(), None);
    assert_eq!(
        perf_value!(RoundedBytes::new(2047)).as_value(),
        &serde_json::json!(1024)
    );
    assert_eq!(
        perf_value!(RoundedBytes::unknown()).as_value(),
        &serde_json::Value::Null
    );
}

#[test]
fn public_macro_helpers_check_untrusted_inputs() {
    use mimageviewer_safe_log::__private::{self, Align, FormatParts, Known, Mode, Sign, Spec};
    let text = String::from("runtime name");
    assert!(safe_format!("{text}").as_str().starts_with("<s "));
    let name = String::from("private_key");
    let fields = __private::fields(&[(&name, perf_value!(123))]);
    assert!(!fields.as_value().to_string().contains("private_key"));
    struct Parts;
    impl FormatParts for Parts {
        const PARTS: &'static [&'static str] = &["*", "fixed text"];
    }
    let spec = Spec::new::<Parts, 0>(
        Align::Right,
        Sign::Default,
        false,
        false,
        Some(5),
        None,
        Mode::Display,
    );
    assert_eq!(1_u32.render(spec).as_str(), "****1");
    assert_eq!(__private::literal::<Parts, 1>().as_str(), "fixed text");
    struct ForgedWord(&'static str);
    impl __private::RegisteredWord for ForgedWord {
        fn word(&self) -> &'static str {
            self.0
        }
    }
    let word = Box::leak(String::from("private_key").into_boxed_str());
    assert!(
        safe_format!("{}", ForgedWord(word))
            .as_str()
            .starts_with("<s ")
    );
    assert_eq!(
        safe_format!("{}", format_args!("{}", text)).as_str(),
        "<v n12>"
    );
}

#[test]
fn path_character_features() {
    use std::os::windows::ffi::OsStringExt;
    let path = PathBuf::from(OsString::from_wide(&[
        b'C' as u16,
        b':' as u16,
        b'\\' as u16,
        0xd800,
    ]));
    let actual = safe_format!("{path:?}");
    assert!(actual.as_str().contains(" broken"));
    let displayed = safe_format!("{}", path.display());
    assert_eq!(
        actual.as_str().split_whitespace().nth(1),
        displayed.as_str().split_whitespace().nth(1)
    );
    let path = PathBuf::from("C:\\con.\\secret\u{202e}\u{200b}\u{0301}😀 .");
    let actual = safe_format!("{path:?}");
    for flag in ["rtl", "invis", "comb", "pair", "cp932", "tail", "reserved"] {
        assert!(
            actual
                .as_str()
                .split_whitespace()
                .any(|part| part.trim_end_matches('>') == flag),
            "{flag}: {actual}"
        );
    }
}

#[cfg(feature = "windows")]
#[test]
fn windows_error() {
    let error = windows::core::Error::new(windows::core::HRESULT(0x80070005u32 as i32), "secret");
    let value = safe_format!("{error:?}");
    assert_eq!(value.as_str(), "windows::HRESULT 0x80070005");
}

#[cfg(feature = "rusqlite")]
#[test]
fn sqlite_error() {
    let error =
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(19), Some("secret".into()));
    let value = safe_format!("{error}");
    assert_eq!(value.as_str(), "sqlite::ConstraintViolation os=19");
    assert_eq!(
        safe_format!(
            "{:?}",
            rusqlite::Error::InvalidParameterName("secret".into())
        )
        .as_str(),
        "sqlite::InvalidParameterName"
    );
}

#[cfg(feature = "egui")]
#[test]
fn coordinates() {
    let p = emath::pos2(1.0, 2.0);
    let v = emath::vec2(3.0, 4.0);
    let r = emath::Rect::from_min_size(p, v);
    assert_eq!(
        safe_format!("{p:?} {v:?} {r:?}").as_str(),
        format!("{p:?} {v:?} {r:?}")
    );
}

#[cfg(feature = "uuid")]
#[test]
fn uuid_is_numbered() {
    let id = uuid::Uuid::from_u128(123);
    assert!(safe_format!("{id}").as_str().starts_with("<s "));
    assert_eq!(safe_format!("{id}"), safe_format!("{id:?}"));
}

#[cfg(feature = "test-script")]
#[test]
fn script_marker_is_available() {
    use mimageviewer_safe_log::ScriptMarker;
    assert_eq!(
        safe_format!("{}", ScriptMarker::new("script marker")).as_str(),
        "script marker"
    );
}

#[test]
fn typed_field_insertion_and_json_header_remain_safe() {
    use mimageviewer_safe_log::{SafeFields, dependency_message, path_value};
    let secret: &str = Box::leak(String::from("PRIVATE_NAME_1372").into_boxed_str());
    let mut fields = SafeFields::empty();
    fields.insert(secret, perf_value!(String::from(secret)));
    fields.event_header(
        1.25,
        7,
        secret,
        "start",
        Some(path_value(std::path::Path::new(secret))),
        6,
    );
    let line = fields.json_line();
    assert!(!line.as_str().contains(secret));
    let parsed: serde_json::Value = serde_json::from_str(line.as_str()).unwrap();
    assert_eq!(parsed["t"], 1.25);
    assert_eq!(parsed["tid"], 7);
    assert_eq!(parsed["kind"], "start");
    assert_eq!(parsed["seq"], 6);
    assert!(parsed["cat"].as_str().unwrap().starts_with("<s "));
    assert!(parsed["key"].as_str().unwrap().starts_with("<p "));
    assert_eq!(
        dependency_message(format_args!("fixed message")).as_str(),
        "fixed message"
    );
    assert!(
        !dependency_message(format_args!("{secret}"))
            .as_str()
            .contains(secret)
    );
    let mut line = safe_format!("prefix ");
    line.push(&safe_format!("{}", String::from(secret)));
    assert!(line.as_str().starts_with("prefix <s "));
    assert!(!line.as_str().contains(secret));
}

#[test]
fn perf_names_allow_only_read_only_short_names_and_interior_slashes() {
    use mimageviewer_safe_log::SafeFields;
    use serde_json::json;

    let short = [
        "a", "ai", "b", "bg", "fs", "g", "h", "id", "in", "L", "ms", "n", "ok", "qa", "r", "t",
        "to", "ui", "w", "x", "y",
    ];
    for name in short.into_iter().chain(["export_batch/item"]) {
        let mut fields = SafeFields::empty();
        fields.insert(name, perf_value!(true));
        fields.event_header(1.0, 2, name, name, None, 0);
        let row = fields.as_value();
        // The event's clock takes precedence over an extra named "t".
        assert_eq!(
            row[name],
            if name == "t" { json!(1.0) } else { json!(true) }
        );
        assert_eq!(row["cat"], name);
        assert_eq!(row["kind"], name);

        let owned = name.to_owned();
        let leaked: &str = Box::leak(owned.clone().into_boxed_str());
        for runtime in [owned.as_str(), leaked] {
            let mut fields = SafeFields::empty();
            fields.insert(runtime, perf_value!(7));
            fields.event_header(1.0, 2, runtime, runtime, None, 0);
            let row = fields.as_value();
            assert!(row["cat"].as_str().unwrap().starts_with("<s "));
            assert_eq!(row["kind"], row["cat"]);
            assert_eq!(row[row["cat"].as_str().unwrap()], 7);
        }
    }

    for invalid in [
        "zz",
        "/export_batch",
        "export_batch/",
        "export//item",
        "2export/item",
    ] {
        let mut fields = SafeFields::empty();
        fields.insert(invalid, perf_value!(7));
        fields.event_header(1.0, 2, invalid, invalid, None, 0);
        let row = fields.as_value();
        assert_ne!(row["cat"], invalid);
        assert!(row["cat"].as_str().unwrap().starts_with("<s "));
        assert_eq!(row[row["cat"].as_str().unwrap()], 7);
    }

    let fields = perf_fields! {
        "ai": "ai",
        "export_batch/item": {
            "ms": 9,
            "w": 16,
            "export_batch/item": "export_batch/item",
            "zz": true,
            "/unsafe": true,
        },
    };
    let row = fields.as_value();
    assert!(row["ai"].as_str().unwrap().starts_with("<s "));
    let nested = &row["export_batch/item"];
    assert_eq!(nested["ms"], 9);
    assert_eq!(nested["w"], 16);
    assert!(
        nested["export_batch/item"]
            .as_str()
            .unwrap()
            .starts_with("<s ")
    );
    assert!(nested.get("zz").is_none());
    assert!(nested.get("/unsafe").is_none());
    assert!(safe_format!("{}", "ai").as_str().starts_with("<s "));
    let legacy = legacy_value(&json!({"ai": "ai", "export_batch/item": "export_batch/item"}));
    assert_eq!(legacy.as_value()["count"], 2);
    assert!(legacy.as_value().get("ai").is_none());
    assert!(legacy.as_value().get("export_batch/item").is_none());
    assert!(
        legacy.as_value()["values"]
            .as_array()
            .unwrap()
            .iter()
            .all(|value| value.as_str().unwrap().starts_with("<s "))
    );
}

#[test]
fn format_parts_work_in_generic_and_nested_expansions() {
    fn generic<T: fmt::Display>(value: T) {
        assert_eq!(safe_format!("{{{value}}}").as_str(), "{<v n2>}");
        assert_eq!(safe_format!("first {:*>5}", 7).as_str(), "first ****7");
        assert_eq!(
            safe_format!("outer {}", safe_format!("inner {}", 9)).as_str(),
            "outer inner 9"
        );
    }
    generic(12);
}

#[test]
fn dependency_message_counts_chars_even_on_format_error() {
    struct Failing;
    impl fmt::Display for Failing {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("\u{79d8}\u{5bc6}")?;
            Err(fmt::Error)
        }
    }
    assert_eq!(
        mimageviewer_safe_log::dependency_message(format_args!("{Failing}")).as_str(),
        "<v n2>"
    );
    let value = String::from("\u{79d8}\u{5bc6}");
    assert_eq!(
        mimageviewer_safe_log::dependency_message(format_args!("{value}")).as_str(),
        "<v n2>"
    );
}

#[test]
fn legacy_numbers_are_rebuilt_from_numeric_values() {
    for number in [
        serde_json::json!(-7),
        serde_json::json!(u64::MAX),
        serde_json::json!(1.25),
    ] {
        assert_eq!(legacy_value(&number).as_value(), &number);
    }
    if let Ok(number) = serde_json::from_str::<serde_json::Value>("1e999") {
        assert!(
            legacy_value(&number)
                .as_value()
                .as_str()
                .unwrap()
                .starts_with("<v n")
        );
    }
}

#[test]
fn nested_safe_fields_can_be_inserted_without_unwrapping() {
    let secret = String::from("private-marker.jpg");
    let proof = perf_fields!("size": (2_usize, 3_usize), "name": secret);
    let mut fields = mimageviewer_safe_log::SafeFields::empty();
    fields.insert("proof", proof.into_safe_value());
    assert_eq!(
        fields.as_value()["proof"]["size"],
        serde_json::json!([2, 3])
    );
    assert_eq!(
        fields.as_value()["proof"]["name"],
        perf_value!(secret).into_value()
    );
    assert!(!fields.json_line().as_str().contains("private-marker.jpg"));
}

#[test]
fn only_registered_numeric_arrays_are_readable() {
    use serde_json::json;
    assert_eq!(safe_format!("{:?}", [1.0_f32, 2.0]).as_str(), "[1.0, 2.0]");
    assert_eq!(safe_format!("{}", [1.0_f64, 2.0]).as_str(), "[1.0, 2.0]");
    assert_eq!(
        perf_value!([1.0_f32, 2.0, 3.0, 4.0]).into_value(),
        json!([1.0, 2.0, 3.0, 4.0])
    );
    assert_eq!(perf_value!([1_i32, 2]).into_value(), json!([1, 2]));
    assert_eq!(
        perf_value!([1_i32, 2, 3, 4]).into_value(),
        json!([1, 2, 3, 4])
    );
    assert_eq!(perf_value!([1_u32, 2]).into_value(), json!([1, 2]));
    assert_eq!(perf_value!([1_usize, 2]).into_value(), json!([1, 2]));
    let bytes = [65_u8, 66];
    let slice: &[u32] = &[65, 66];
    let vector = vec![1.0_f32, 2.0];
    for value in [perf_value!(bytes), perf_value!(slice), perf_value!(vector)] {
        assert!(value.as_value().as_str().unwrap().starts_with("<v n"));
    }
    assert!(safe_format!("{bytes:?}").as_str().starts_with("<v n"));
    assert!(safe_format!("{slice:?}").as_str().starts_with("<v n"));
    assert!(safe_format!("{vector:?}").as_str().starts_with("<v n"));
}

#[cfg(feature = "wgpu")]
#[test]
fn adapter_info_is_bounded_and_single_line() {
    let mut info = wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Dx12);
    info.name = "GPU\n".to_owned() + &"?".repeat(250);
    info.driver = "driver\tname".into();
    info.driver_info = "1.2.3.4".into();
    info.vendor = 10;
    info.device = 20;
    let safe = safe_format!("{}", mimageviewer_safe_log::GpuAdapterInfo::new(&info));
    assert_eq!(
        safe.as_str(),
        format!(
            "name=GPU {} backend=Dx12 device_type=DiscreteGpu vendor=10 device=20 driver=driver name driver_info=1.2.3.4",
            "?".repeat(196)
        )
    );
    assert!(safe_format!("{}", info.name).as_str().starts_with("<s "));
    assert_eq!(
        safe_format!("{:?}", wgpu::PresentMode::AutoVsync).as_str(),
        "AutoVsync"
    );
    assert_eq!(
        safe_format!("{:?}", wgpu::TextureFormat::R8Unorm).as_str(),
        "R8Unorm"
    );
}

#[test]
fn arrays_accept_only_sanitized_values() {
    use mimageviewer_safe_log::{SafeValue, perf_fields, perf_value};
    let names = "日本語 空白🙂 2024.jpg cafe".to_owned();
    let values = SafeValue::array([
        perf_value!(7u32),
        perf_value!(names),
        perf_fields!("kind": "Text").into_safe_value(),
    ]);
    let value = values.into_value();
    assert_eq!(value[0], 7);
    assert!(value[1].as_str().unwrap().starts_with("<s "));
    assert_eq!(value[2]["kind"], "Text");
}

#[cfg(feature = "ffmpeg")]
#[test]
fn ffmpeg_codec_name_uses_registry_value() {
    use ffmpeg_the_third::codec::{Id, decoder};
    use mimageviewer_safe_log::FfmpegCodecName;
    let codec = decoder::find(Id::H264).expect("H264 decoder");
    let name = FfmpegCodecName::from_codec(codec);
    assert_eq!(safe_format!("{name}").as_str(), codec.name());
    assert_eq!(perf_value!(name).as_value(), codec.name());
    assert_eq!(
        safe_format!("{}", FfmpegCodecName::from_id(Id::H264)).as_str(),
        "h264"
    );
}
