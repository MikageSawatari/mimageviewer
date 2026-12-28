use super::*;

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}
fn sjis(text: &str) -> Vec<u8> {
    let (bytes, _, errors) = SHIFT_JIS.encode(text);
    assert!(!errors, "{text}");
    bytes.into_owned()
}

fn dictionary(entries: &[(&str, Vec<u8>)]) -> ffmpeg_the_third::Dictionary<'static> {
    let mut ptr = std::ptr::null_mut();
    for (key, value) in entries {
        let key = CString::new(*key).unwrap();
        let value = CString::new(value.as_slice()).unwrap();
        // SAFETY: av_dict_set copies the live C strings. The final Owned
        // dictionary is the sole owner and frees all entries.
        unsafe {
            assert_eq!(
                ffi::av_dict_set(&mut ptr, key.as_ptr(), value.as_ptr(), 0),
                0
            );
        }
    }
    // SAFETY: ptr is null or the uniquely owned dictionary allocated above.
    unsafe { ffmpeg_the_third::Dictionary::own(ptr) }
}

#[test]
fn tag_text_1370_restore_utf8_latin1() {
    assert_eq!(decode_tag_text("Ã©".as_bytes()), "é");
    for text in ["夜空のテスト", "Beyoncé", "Leoš", "Dvořák"] {
        assert_eq!(decode_tag_text(latin1(text.as_bytes()).as_bytes()), text);
    }
    for text in ["BEYONCÉ’S", "CAFÉ®", "CAFÉ…", "OLÉ™"] {
        let bytes = WINDOWS_1252.encode(text).0.into_owned();
        let mapped = latin1(&bytes);
        assert_eq!(decode_tag_text(mapped.as_bytes()), mapped);
        assert_eq!(decode_tag_text(&bytes), text);
    }
}

#[test]
fn tag_text_1370_sibling_japanese_and_western() {
    let dict = dictionary(&[
        ("title", "正しい日本語🎵".as_bytes().to_vec()),
        ("artist", sjis("歌手名")),
    ]);
    let file = FileTagText::from_dictionary(&dict);
    assert!(file.cp932);
    assert_eq!(
        file.dict(&dict).get("title").as_deref(),
        Some("正しい日本語🎵")
    );
    for mapped in [false, true] {
        let encode = |bytes: Vec<u8>| {
            if mapped {
                latin1(&bytes).into_bytes()
            } else {
                bytes
            }
        };
        for text in ["猫", "海", "使用", "ｻｸﾗ", "嵐 feat. X", "男"] {
            let dict = dictionary(&[
                ("title", encode(sjis(text))),
                ("artist", encode(sjis("歌手名"))),
            ]);
            let file = FileTagText::from_dictionary(&dict);
            assert!(file.cp932);
            assert_eq!(file.dict(&dict).get("title").as_deref(), Some(text));
        }
        for text in [
            "Bénabar",
            "Hélène",
            "Björk",
            "Édith Piaf",
            "Don’t",
            "Café Don’t",
            "À la claire fontaine",
            "© 1999",
        ] {
            let bytes = WINDOWS_1252.encode(text).0.into_owned();
            let value = encode(bytes);
            let expected = if mapped {
                std::str::from_utf8(&value).unwrap().to_owned()
            } else {
                text.to_owned()
            };
            let dict = dictionary(&[("title", value), ("artist", encode(sjis("歌手名")))]);
            let file = FileTagText::from_dictionary(&dict);
            assert_eq!(file.dict(&dict).get("title"), Some(expected), "{text}");
        }
    }
}

#[test]
fn tag_text_1370_evidence_requires_mistagged_japanese() {
    let mut mostly_utf8 = "長い日本語の説明を保持して根拠にはしない"
        .as_bytes()
        .to_vec();
    mostly_utf8[6] = 0xff;
    let dict = dictionary(&[("title", sjis("猫")), ("description", mostly_utf8)]);
    assert!(!FileTagText::from_dictionary(&dict).cp932);
    for mapped in [false, true] {
        let encode = |text| {
            if mapped {
                latin1(&sjis(text)).into_bytes()
            } else {
                sjis(text)
            }
        };
        for artist in [
            encode("海"),
            "正しい日本語".as_bytes().to_vec(),
            latin1("夜空のテスト".as_bytes()).into_bytes(),
        ] {
            let title = encode("猫");
            let expected = decode_tag_text(&title);
            let dict = dictionary(&[("title", title), ("artist", artist)]);
            let file = FileTagText::from_dictionary(&dict);
            assert!(!file.cp932);
            assert_eq!(file.dict(&dict).get("title"), Some(expected));
        }
    }
    let dict = dictionary(&[
        ("title", b"B\xe9nabar".to_vec()),
        ("artist", b"Don\x92t".to_vec()),
    ]);
    let file = FileTagText::from_dictionary(&dict);
    assert!(!file.cp932);
    assert_eq!(file.dict(&dict).get("title").as_deref(), Some("Bénabar"));
}

pub(crate) fn sibling_input(
    chapter_evidence: bool,
) -> (tempfile::TempDir, ffmpeg_the_third::format::context::Input) {
    let (dir, mut input) = raw_metadata_input();
    let cat = CString::new(sjis("猫")).unwrap();
    let evidence = CString::new(sjis("歌手名")).unwrap();
    // SAFETY: exclusive access to this disposable context and all its metadata.
    // av_dict_free clears the fixture's old evidence; av_dict_set copies strings.
    unsafe {
        let ctx = input.as_mut_ptr();
        let chapter = *(*ctx).chapters;
        let stream = *(*ctx).streams;
        for dict in [
            &mut (*ctx).metadata,
            &mut (*chapter).metadata,
            &mut (*stream).metadata,
        ] {
            ffi::av_dict_free(dict);
            assert_eq!(
                ffi::av_dict_set(dict, c"title".as_ptr(), cat.as_ptr(), 0),
                0
            );
        }
        assert_eq!(
            ffi::av_dict_set(&mut (*ctx).metadata, c"lyrics".as_ptr(), cat.as_ptr(), 0),
            0
        );
        let evidence_dict = if chapter_evidence {
            &mut (*chapter).metadata
        } else {
            &mut (*stream).metadata
        };
        assert_eq!(
            ffi::av_dict_set(evidence_dict, c"artist".as_ptr(), evidence.as_ptr(), 0),
            0
        );
    }
    (dir, input)
}

#[test]
fn tag_text_1370_chapter_or_stream_evidence_reaches_container() {
    for chapter in [false, true] {
        let (_dir, input) = sibling_input(chapter);
        let tags = crate::media_tags::read_container_tags(&input);
        assert_eq!(tags.title.as_deref(), Some("猫"));
        assert_eq!(tags.chapters, vec![Some("猫".into())]);
    }
}

#[test]
fn tag_text_1370_japanese_raw_and_latin1() {
    for text in [
        "夜空のテスト",
        "歌手名",
        "アルバム①",
        "嵐",
        "桜",
        "雪",
        "夢",
        "東京",
        "世界",
        "椎名林檎",
        "初音ミク",
        "DJ松永",
        "Love☆",
        "さくら",
        "記録",
        "永遠",
        "交響曲第5番",
        "林檎 vs 桜",
        "Vol.1 完全版",
        "DAY 1 東京公演",
    ] {
        let bytes = sjis(text);
        assert_eq!(decode_tag_text(&bytes), text, "raw {bytes:?}");
        assert_eq!(
            decode_tag_text(latin1(&bytes).as_bytes()),
            text,
            "Latin-1 {bytes:?}"
        );
    }
}

#[test]
fn tag_text_1370_western_raw_and_latin1() {
    for text in [
        "Bénabar",
        "Don’t",
        "Mötley Crüe",
        "Björk",
        "Sigur Rós",
        "Édith Piaf",
        "Café Don’t",
        "Hélène",
        "élégie",
        "éléphant",
        "été",
        "L’été indien",
        "l’âme",
        "“l’été”",
        "“I’m Yours”",
        "‘Heroes’",
        "‘É’",
        "‚Über den Wolken‘",
        "Škoda",
        "ŠK",
        "Žižek",
        "Šašaši",
        "cœur",
        "Rock ’n’ Roll",
        "…Baby",
        "A–B–C",
        "ÀÉÈ",
        "¿Dónde está?",
        "«À la vie»",
        "Größe",
        "’Ñ",
        "™…",
    ] {
        let (bytes, _, errors) = WINDOWS_1252.encode(text);
        assert!(!errors);
        let mapped = latin1(&bytes);
        assert_eq!(decode_tag_text(mapped.as_bytes()), mapped, "Latin-1 {text}");
        assert_eq!(decode_tag_text(&bytes), text, "raw {bytes:?}");
    }
}

#[test]
fn tag_text_1370_insufficient_evidence() {
    for text in ["猫", "海", "使用", "ｻｸﾗ"] {
        let bytes = sjis(text);
        assert!(cp932_reading(&bytes).is_none(), "{text}");
        let mapped = latin1(&bytes);
        assert_eq!(decode_tag_text(mapped.as_bytes()), mapped);
        assert_eq!(
            decode_tag_text(&bytes),
            WINDOWS_1252.decode_without_bom_handling(&bytes).0
        );
    }
}

#[test]
fn tag_text_1370_boundaries_and_utf8_damage() {
    for n in [28, 30] {
        let mut bytes = b"A".to_vec();
        bytes.extend(sjis(&"夜".repeat(16)));
        bytes.truncate(n);
        let expected = format!("A{}", "夜".repeat((n - 2) / 2));
        assert_eq!(cp932_reading(&bytes), Some(expected.clone()));
        assert_eq!(decode_tag_text(&bytes), expected);
        assert_eq!(decode_tag_text(latin1(&bytes).as_bytes()), expected);
    }
    let mut bytes = b"AB".to_vec();
    bytes.extend(sjis(&"夜".repeat(16)));
    bytes.truncate(29);
    assert!(cp932_reading(&bytes).is_none());
    let mapped = latin1(&bytes);
    assert_eq!(decode_tag_text(mapped.as_bytes()), mapped);
    let cut = &"a夜空のテスト夜空のテスト".as_bytes()[..30];
    assert_eq!(decode_tag_text(cut), "a夜空のテスト夜空の");
    let mut damaged = "日本語の長い説明文を保持するための文字列"
        .as_bytes()
        .to_vec();
    damaged[12] = 0xff;
    assert_eq!(decode_tag_text(&damaged), String::from_utf8_lossy(&damaged));
    for text in [
        "",
        "ASCII only",
        "\u{a0}",
        "\u{80}",
        "ý",
        "正しい日本語",
        "音楽🎵",
    ] {
        assert_eq!(decode_tag_text(text.as_bytes()), text);
    }
    let mistaken_utf8 = latin1("あい".as_bytes());
    assert!(cp932_reading("あい".as_bytes()).is_some());
    assert_eq!(
        decode_tag_text(mistaken_utf8.as_bytes()),
        "\u{3042}\u{3044}"
    );
    for (bytes, text) in [
        (&[0xa0][..], "\u{a0}"),
        (&[0x80][..], "€"),
        (&[0xfd][..], "ý"),
    ] {
        assert_eq!(decode_tag_text(bytes), text);
    }
    // A valid two-byte UTF-8 sequence is sufficient for the UTF-8 fallback,
    // but does not outrank positive CP932 evidence.
    assert_eq!(decode_tag_text(b"caf\xc3\xa9\xff"), "café�");
    assert!(cp932_reading(&[0xf0, 0x40, 0x81, 0x40]).is_none());
    assert!(cp932_reading(&[0x81, 0x7f]).is_none());
}

#[test]
fn tag_text_1370_raw_dictionary() {
    use ffmpeg_the_third as ffmpeg;
    let value = CString::new(sjis("夜空のテスト")).unwrap();
    let mut ptr = std::ptr::null_mut();
    // SAFETY: av_dict_set copies the live C strings; Owned takes sole ownership
    // of the allocated dictionary and frees it at the end of this test.
    let dict = unsafe {
        assert_eq!(
            ffi::av_dict_set(&mut ptr, c"title".as_ptr(), value.as_ptr(), 0),
            0
        );
        ffmpeg::Dictionary::own(ptr)
    };
    let file = FileTagText::from_dictionary(&dict);
    let dict = file.dict(&dict);
    assert_eq!(dict.get("TITLE").as_deref(), Some("夜空のテスト"));
    assert_eq!(
        dict.iter().collect::<Vec<_>>(),
        vec![("title".into(), "夜空のテスト".into())]
    );
    assert_eq!(dict.get("missing"), None);
}

fn syncsafe(n: usize) -> [u8; 4] {
    [
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ]
}

/// Disposable metadata demuxer input with raw invalid UTF-8 in all three
/// ownership scopes. No decoder or product application is launched.
pub(crate) fn raw_metadata_input() -> (tempfile::TempDir, ffmpeg_the_third::format::context::Input)
{
    use ffmpeg_the_third as ffmpeg;
    ffmpeg::init().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("raw.ffmeta");
    std::fs::write(&path, b";FFMETADATA1\ntitle=placeholder\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1000\ntitle=placeholder\n").unwrap();
    let path_c = CString::new(path.to_str().unwrap()).unwrap();
    // SAFETY: FFmpeg copies/consumes this live filename while opening the
    // header. On success Input takes sole ownership of the allocated context.
    // This header-only fixture has no media streams to probe yet.
    let mut input = unsafe {
        let mut ctx = std::ptr::null_mut();
        assert_eq!(
            ffi::avformat_open_input(
                &mut ctx,
                path_c.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut()
            ),
            0
        );
        ffmpeg::format::context::Input::wrap(ctx)
    };
    let value = CString::new(sjis("夜空のテスト")).unwrap();
    // SAFETY: the input is exclusively borrowed; av_dict_set copies the live
    // C strings into dictionaries owned by the context/chapter/new stream.
    // FFmpeg allocates and later frees the new stream and its codec parameters.
    unsafe {
        let ctx = input.as_mut_ptr();
        assert_eq!((*ctx).nb_chapters, 1);
        let chapter = *(*ctx).chapters;
        assert!(!chapter.is_null());
        let stream = ffi::avformat_new_stream(ctx, std::ptr::null());
        assert!(!stream.is_null());
        (*(*stream).codecpar).codec_type = ffi::AVMediaType::AVMEDIA_TYPE_AUDIO;
        (*(*stream).codecpar).codec_id = ffi::AVCodecID::AV_CODEC_ID_MP3;
        (*stream).start_time = 0;
        (*stream).duration = ffi::AV_NOPTS_VALUE;
        (*stream).time_base = ffi::AVRational { num: 1, den: 1000 };
        for dict in [
            &mut (*ctx).metadata,
            &mut (*chapter).metadata,
            &mut (*stream).metadata,
        ] {
            assert_eq!(
                ffi::av_dict_set(dict, c"title".as_ptr(), value.as_ptr(), 0),
                0
            );
        }
        assert_eq!(
            ffi::av_dict_set(
                &mut (*stream).metadata,
                c"language".as_ptr(),
                c" jpn ".as_ptr(),
                0
            ),
            0
        );
        assert_eq!(
            ffi::av_dict_set(
                &mut (*stream).metadata,
                c"DURATION".as_ptr(),
                c"00:00:01.000".as_ptr(),
                0
            ),
            0
        );
        assert_eq!(
            ffi::av_dict_set(&mut (*ctx).metadata, c"lyrics".as_ptr(), value.as_ptr(), 0),
            0
        );
    }
    (dir, input)
}

#[test]
fn tag_text_1370_synthetic_mp3_readers_agree() {
    use ffmpeg_the_third as ffmpeg;
    ffmpeg::init().unwrap();
    let dir = tempfile::tempdir().unwrap();
    for case in 0..7 {
        let western = case == 3;
        let id3v1 = matches!(case, 1 | 5);
        let title = if matches!(case, 4 | 5) {
            "猫".to_owned()
        } else if western {
            "Café Don’t".to_owned()
        } else if case == 1 {
            format!("A{}", "夜".repeat(14))
        } else {
            "夜空のテスト".to_owned()
        };
        let artist = if western {
            "Café Don’t"
        } else {
            "歌手名"
        };
        let album = if western {
            "Café Don’t"
        } else {
            "アルバム①"
        };
        let encode = |text: &str| {
            if case == 6 {
                text.as_bytes().to_vec()
            } else if western {
                WINDOWS_1252.encode(text).0.into_owned()
            } else {
                sjis(text)
            }
        };
        let mut bytes = Vec::new();
        if !id3v1 {
            let mut body = Vec::new();
            for (id, text) in [
                (b"TIT2", title.as_str()),
                (b"TPE1", artist),
                (b"TALB", album),
            ] {
                let mut value = vec![if case == 2 { 3 } else { 0 }];
                value.extend(encode(text));
                body.extend(id);
                body.extend(if case == 2 {
                    syncsafe(value.len())
                } else {
                    (value.len() as u32).to_be_bytes()
                });
                body.extend([0, 0]);
                body.extend(value);
            }
            bytes.extend(b"ID3");
            bytes.extend([if case == 2 { 4 } else { 3 }, 0, 0]);
            bytes.extend(syncsafe(body.len()));
            bytes.extend(body);
        }
        for _ in 0..80 {
            bytes.extend([0xff, 0xfb, 0x90, 0x64]);
            bytes.extend([0; 413]);
        }
        if id3v1 {
            bytes.extend(b"TAG");
            for text in [
                if case == 1 {
                    format!("{title}夜")
                } else {
                    title.clone()
                },
                artist.into(),
                album.into(),
            ] {
                let mut field = encode(&text);
                field.resize(30, 0);
                field.truncate(30);
                bytes.extend(field);
            }
            // Year (4), comment (30), genre (1): ID3v1 is exactly 128 bytes.
            bytes.extend([0; 35]);
        }
        let path = dir.path().join(format!("case-{case}.mp3"));
        std::fs::write(&path, bytes).unwrap();
        let input = ffmpeg::format::input(&path).unwrap();
        let stream_index = input
            .streams()
            .best(ffmpeg::media::Type::Audio)
            .unwrap()
            .index();
        let tags = crate::media_tags::read_container_tags(&input);
        assert_eq!(tags.title.as_deref(), Some(title.as_str()), "case {case}");
        assert_eq!(tags.artist.as_deref(), Some(artist), "case {case}");
        assert_eq!(tags.album.as_deref(), Some(album), "case {case}");
        let probe = crate::audio_decode::probe_audio_file(&path, stream_index).unwrap();
        for (label, expected) in [
            ("タイトル", title.as_str()),
            ("アーティスト", artist),
            ("アルバム", album),
        ] {
            assert_eq!(
                probe
                    .tags
                    .iter()
                    .find(|(k, _)| k == label)
                    .map(|(_, v)| v.as_str()),
                Some(expected),
                "case {case}: {label}"
            );
        }
    }
}
