use super::*;

// Build the reference directly from the encoding table, not from any of the
// tag repair/segmentation functions being tested. Keep duplicate byte mappings.
fn fullwidth_reference() -> Vec<([u8; 2], char)> {
    let mut chars = Vec::new();
    for lead in (0x81..=0x9f).chain(0xe0..=0xfc) {
        for trail in (0x40..=0x7e).chain(0x80..=0xfc) {
            let pair = [lead, trail];
            let Some(text) = SHIFT_JIS.decode_without_bom_handling_and_without_replacement(&pair)
            else {
                continue;
            };
            let mut iter = text.chars();
            if let Some(c) = iter.next() {
                if iter.next().is_none() && !('\u{e000}'..='\u{f8ff}').contains(&c) {
                    chars.push((pair, c));
                }
            }
        }
    }
    assert_eq!(
        chars.len(),
        7_724,
        "encoding table differs from CP932 reference"
    );
    assert_eq!(
        chars
            .iter()
            .filter(|(b, _)| matches!(b[1], 0xa0 | 0x85))
            .count(),
        85
    );
    chars
}

fn silent_frames() -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..80 {
        bytes.extend([0xff, 0xfb, 0x90, 0x64]);
        bytes.extend([0; 413]);
    }
    bytes
}

fn latin1_mp3(fields: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, raw) in fields {
        body.extend_from_slice(*id);
        body.extend(((raw.len() + 1) as u32).to_be_bytes());
        body.extend([0, 0, 0]); // frame flags and Latin-1 encoding marker
        body.extend(raw);
    }
    let mut bytes = b"ID3\x03\x00\x00".to_vec();
    bytes.extend(syncsafe(body.len()));
    bytes.extend(body);
    bytes.extend(silent_frames());
    bytes
}

fn v1_mp3(title: &[u8], comment28: Option<&[u8]>) -> Vec<u8> {
    let mut bytes = silent_frames();
    bytes.extend(b"TAG");
    for field in [title.to_vec(), sjis("歌手名"), sjis("アルバム①")] {
        let mut field = field;
        field.resize(30, 0);
        field.truncate(30);
        bytes.extend(field);
    }
    bytes.extend(b"2024");
    if let Some(comment) = comment28 {
        assert_eq!(comment.len(), 28);
        bytes.extend(comment);
        bytes.extend([0, 1]);
    } else {
        bytes.extend([0; 30]);
    }
    bytes.push(0xff);
    bytes
}

fn assert_title_readers(
    dir: &std::path::Path,
    name: &str,
    bytes: &[u8],
    title: Option<&str>,
    probe_title: Option<&str>,
    ingest: &str,
) {
    ffmpeg_the_third::init().unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let input = ffmpeg_the_third::format::input(&path).unwrap();
    let tags = crate::media_tags::read_container_tags(&input);
    assert_eq!(tags.title.as_deref(), title, "container: {name}");
    let index = input
        .streams()
        .best(ffmpeg_the_third::media::Type::Audio)
        .unwrap()
        .index();
    let probe = crate::audio_decode::probe_audio_file(&path, index).unwrap();
    assert_eq!(
        probe
            .tags
            .iter()
            .find(|(k, _)| k == "タイトル")
            .map(|(_, v)| v.as_str()),
        probe_title,
        "probe: {name}"
    );
    assert_eq!(
        crate::ingest_text::tag_text_1370_ingest_for_test(&input).as_deref(),
        Some(ingest),
        "ingest: {name}"
    );
}

#[test]
fn tag_text_1370_all_fullwidth_positions() {
    let mut failures = Vec::new();
    let mut failed = 0;
    for (pair, c) in fullwidth_reference() {
        for position in 0..3 {
            let (before, after) = match position {
                0 => ("", "日本語の文章"),
                1 => ("日本語の", "文章"),
                _ => ("日本語の文章", ""),
            };
            let expected = format!("{before}{c}{after}");
            let mut raw = sjis(before);
            raw.extend(pair);
            raw.extend(sjis(after));
            for mapped in [false, true] {
                let value = if mapped {
                    latin1(&raw).into_bytes()
                } else {
                    raw.clone()
                };
                let actual = decode_tag_text(&value);
                if actual != expected {
                    failed += 1;
                    if failures.len() < 12 {
                        failures.push(format!("{pair:02X?} {c:?} position={position} mapped={mapped}: {expected:?} -> {actual:?}"));
                    }
                }
            }
        }
    }
    assert_eq!(failed, 0, "first failures:\n{}", failures.join("\n"));
}

#[test]
fn tag_text_1370_all_fullwidth_mp3() {
    let mut raw = sjis("日本語の文章");
    let mut expected = "日本語の文章".to_owned();
    for (pair, c) in fullwidth_reference() {
        raw.extend(pair);
        expected.push(c);
    }
    raw.extend(sjis("日本語の文章"));
    expected.push_str("日本語の文章");
    let bytes = latin1_mp3(&[(b"TIT2", raw), (b"TPE1", sjis("歌手名"))]);
    let dir = tempfile::tempdir().unwrap();
    assert_title_readers(
        dir.path(),
        "all.mp3",
        &bytes,
        Some(&expected),
        Some(&expected),
        &format!("{expected}\n歌手名"),
    );
}

#[test]
fn tag_text_1370_special_trail_titles() {
    let titles = [
        "予定表",
        "ソ",
        "ポ",
        "ソナタ",
        "お祭りだあ",
        "メニュ",
        "ゼ",
        "タ",
    ];
    let mut trails = Vec::new();
    let dir = tempfile::tempdir().unwrap();
    for (i, title) in titles.into_iter().enumerate() {
        let raw = sjis(title);
        // These literal titles consist solely of double-byte characters.
        assert_eq!(raw.len(), title.chars().count() * 2);
        trails.extend(raw.chunks_exact(2).map(|p| p[1]));
        for v1 in [false, true] {
            let bytes = if v1 {
                v1_mp3(&raw, None)
            } else {
                latin1_mp3(&[(b"TIT2", raw.clone()), (b"TPE1", sjis("歌手名"))])
            };
            assert_title_readers(
                dir.path(),
                &format!("trail-{i}-{v1}.mp3"),
                &bytes,
                Some(title),
                Some(title),
                &format!("{title}\n歌手名"),
            );
        }
    }
    for trail in [0x5c, 0x7c, 0x5b, 0x5e, 0xa0, 0x85] {
        assert!(trails.contains(&trail), "missing {trail:02X}");
    }
}

#[test]
fn tag_text_1370_v1_cut_leads_and_v11_comment() {
    let dir = tempfile::tempdir().unwrap();
    let expected = "A日本語の文章日本語の文章日本"; // 1 + 14*2 = 29 bytes
    assert_eq!(sjis(expected).len(), 29);
    for lead in [0x81, 0x83, 0x85, 0x8f, 0x95, 0xe3] {
        let mut raw = sjis(expected);
        raw.push(lead);
        let file = FileTagText { cp932: true };
        assert_eq!(file.decode(&raw), expected);
        assert_eq!(file.decode(latin1(&raw).as_bytes()), expected);
        let bytes = v1_mp3(&raw, None);
        assert_title_readers(
            dir.path(),
            &format!("cut-{lead:02x}.mp3"),
            &bytes,
            Some(expected),
            Some(expected),
            &format!("{expected}\n歌手名"),
        );
    }
    let comment = "A日本語の文章日本語の文章日"; // 27 bytes, plus one cut lead
    assert_eq!(sjis(comment).len(), 27);
    let mut raw = sjis(comment);
    raw.push(0x85);
    let path = dir.path().join("v11.mp3");
    std::fs::write(&path, v1_mp3(&sjis("曲名"), Some(&raw))).unwrap();
    let input = ffmpeg_the_third::format::input(&path).unwrap();
    assert_eq!(
        crate::media_tags::read_container_tags(&input)
            .description
            .as_deref(),
        Some(comment)
    );
    let index = input
        .streams()
        .best(ffmpeg_the_third::media::Type::Audio)
        .unwrap()
        .index();
    let probe = crate::audio_decode::probe_audio_file(&path, index).unwrap();
    assert_eq!(
        probe
            .tags
            .iter()
            .find(|(k, _)| k == "コメント")
            .map(|(_, v)| v.as_str()),
        Some(comment)
    );
    assert_eq!(
        crate::ingest_text::tag_text_1370_ingest_for_test(&input).as_deref(),
        Some("曲名\n歌手名\nA日本語の文章日本語の文章日")
    );
}

#[test]
fn tag_text_1370_whitespace_nul_and_empty_policies() {
    let dir = tempfile::tempdir().unwrap();
    for (i, (raw, title, probe, ingest)) in [
        (
            sjis("  曲名  "),
            Some("  曲名  "),
            Some("曲名"),
            "  曲名  \n歌手名",
        ),
        (
            [sjis("曲名"), vec![0; 12]].concat(),
            Some("曲名"),
            Some("曲名"),
            "曲名\n歌手名",
        ),
        (
            [sjis("曲名"), b"\0garbage".to_vec()].concat(),
            Some("曲名"),
            Some("曲名"),
            "曲名\n歌手名",
        ),
        (
            sjis("　曲名　"),
            Some("　曲名　"),
            Some("曲名"),
            "　曲名　\n歌手名",
        ),
        (b"   ".to_vec(), Some("   "), None, "歌手名"),
        (vec![0xa0], Some("\u{a0}"), None, "歌手名"),
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = latin1_mp3(&[(b"TIT2", raw), (b"TPE1", sjis("歌手名"))]);
        assert_title_readers(
            dir.path(),
            &format!("space-{i}.mp3"),
            &bytes,
            title,
            probe,
            ingest,
        );
    }
}

#[test]
fn tag_text_1370_western_real_trailing_whitespace() {
    for suffix in [0xa0, 0x85] {
        let mut raw = b"B\xe9nabar".to_vec();
        raw.push(suffix);
        let mapped = latin1(&raw);
        let dict = dictionary(&[
            ("title", mapped.as_bytes().to_vec()),
            ("artist", sjis("歌手名")),
        ]);
        let file = FileTagText::from_dictionary(&dict);
        assert_eq!(
            file.dict(&dict).get("title").as_deref(),
            Some(mapped.as_str())
        );
        let expected = if suffix == 0xa0 {
            "Bénabar\u{a0}"
        } else {
            "Bénabar…"
        };
        assert_eq!(file.decode(&raw), expected);
    }
}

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
    for text in ["Привет", "Σπίτι", "à la carte"] {
        assert_eq!(decode_tag_text(latin1(text.as_bytes()).as_bytes()), text);
    }
    for text in [
        "BEYONCÉ’S",
        "CAFÉ®",
        "CAFÉ…",
        "OLÉ™",
        "CAFÉ® & OLÉ®",
        "BEYONCÉ’S & OLÉ’S",
        "LIBERTÉ\u{a0}! FIERTÉ\u{a0}!",
        "SÂ’S",
    ] {
        let bytes = WINDOWS_1252.encode(text).0.into_owned();
        let mapped = latin1(&bytes);
        assert_eq!(decode_tag_text(mapped.as_bytes()), mapped);
        // Without a Latin-1 marker these bytes are valid UTF-8 and stay as they were.
        assert_eq!(
            decode_tag_text(&bytes),
            std::str::from_utf8(&bytes).unwrap()
        );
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
            "©® 1999",
            "ça va",
            "Comme ça",
            "Det är bra",
            "às 10h",
            "“l’été” (Live)",
            // 28 and 30 characters: the last one must not be taken for a cut CP932 lead.
            "A twenty-eight letter   Café",
            "One hundred and one title Café",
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
            // 猫 is 94 4C: kept as Latin-1 characters, or read as windows-1252.
            let expected = if mapped { "\u{94}L" } else { "”L" };
            let dict = dictionary(&[("title", title), ("artist", artist)]);
            let file = FileTagText::from_dictionary(&dict);
            assert!(!file.cp932);
            assert_eq!(file.dict(&dict).get("title").as_deref(), Some(expected));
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
        "上下",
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
        "“l’été” (Live)",
        "1. “l’été”",
        " “l’été” ",
        "‘l’été’ (Live)",
        "“l’œuvre d’été” (Live)",
        "“BÉLÚ”",
        "ça va",
        "Det är bra",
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
            // FFmpeg maps each byte marked Latin-1 to the same code point, so the
            // windows-1252 apostrophe stays U+0092, as before this change.
            "Café Don\u{92}t".to_owned()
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
                text.chars()
                    .map(|c| u8::try_from(u32::from(c)).unwrap())
                    .collect()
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
