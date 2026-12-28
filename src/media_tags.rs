//! Container metadata shared by playback and the agent reader. Search shares
//! only the keys: its whitespace and URL rules deliberately remain different.

use ffmpeg_the_third as ffmpeg;
use serde::{Deserialize, Serialize};

pub const MEDIA_TAGS_EXTRACTOR_VERSION: i64 = 2;
pub const TITLE_KEYS: &[&str] = &["title", "TITLE"];
pub const ALBUM_KEYS: &[&str] = &["album", "ALBUM"];
pub const ARTIST_KEYS: &[&str] = &["artist", "ARTIST", "author"];
pub const DESCRIPTION_KEYS: &[&str] = &["description", "DESCRIPTION", "comment", "COMMENT"];
pub const SEARCH_URL_KEYS: &[&str] = &[
    "purl",
    "PURL",
    "url",
    "URL",
    "webpage_url",
    "WEBPAGE_URL",
    "source_url",
    "SOURCE_URL",
    "original_url",
    "ORIGINAL_URL",
];
pub const ORIGINAL_URL_KEYS: &[&str] = &[
    "purl",
    "PURL",
    "url",
    "URL",
    "webpage_url",
    "WEBPAGE_URL",
    "source_url",
    "SOURCE_URL",
    "original_url",
    "ORIGINAL_URL",
    "comment",
    "COMMENT",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ContainerTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub date: Option<String>,
    pub creation_time: Option<String>,
    pub original_url: Option<String>,
    pub description: Option<String>,
    pub chapters: Vec<Option<String>>,
    pub chapter_count: usize,
    pub gps: Option<MediaGps>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaGps {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

/// Match playback's historical exact-key priority, including whitespace-only
/// exact values; only the case-insensitive fallback trims for emptiness.
#[cfg(test)]
fn metadata_value(dict: &ffmpeg::DictionaryRef<'_>, keys: &[&str]) -> Option<String> {
    let file = crate::media_tag_text::FileTagText::from_dictionary(dict);
    decoded_metadata_value(&file.dict(dict), keys)
}

fn decoded_metadata_value(
    dict: &crate::media_tag_text::TagDict<'_>,
    keys: &[&str],
) -> Option<String> {
    for key in keys {
        if let Some(value) = dict.get(key).filter(|value| !value.is_empty()) {
            return Some(value.to_owned());
        }
    }
    dict.iter().find_map(|(key, value)| {
        (keys
            .iter()
            .any(|candidate| key.eq_ignore_ascii_case(candidate))
            && !value.trim().is_empty())
        .then(|| value.to_owned())
    })
}

pub fn read_container_tags(input: &ffmpeg::format::context::Input) -> ContainerTags {
    let file = crate::media_tag_text::FileTagText::from_input(input);
    let dict = input.metadata();
    let chapters: Vec<_> = input
        .chapters()
        .map(|chapter| {
            let md = chapter.metadata();
            let md = file.dict(&md);
            md.get("title")
                .or_else(|| md.get("TITLE"))
                .filter(|value| !value.is_empty())
        })
        .collect();
    tags_with_text(&dict, chapters, file)
}

#[cfg(test)]
fn tags_from_dictionary(
    dict: &ffmpeg::DictionaryRef<'_>,
    chapters: Vec<Option<String>>,
) -> ContainerTags {
    tags_with_text(
        dict,
        chapters,
        crate::media_tag_text::FileTagText::from_dictionary(dict),
    )
}

fn tags_with_text(
    dict: &ffmpeg::DictionaryRef<'_>,
    chapters: Vec<Option<String>>,
    file: crate::media_tag_text::FileTagText,
) -> ContainerTags {
    let dict = file.dict(dict);
    ContainerTags {
        title: decoded_metadata_value(&dict, TITLE_KEYS),
        artist: decoded_metadata_value(&dict, ARTIST_KEYS),
        album: decoded_metadata_value(&dict, ALBUM_KEYS),
        genre: decoded_metadata_value(&dict, &["genre", "GENRE"]),
        date: decoded_metadata_value(&dict, &["date", "DATE"]),
        creation_time: decoded_metadata_value(&dict, &["creation_time"]),
        original_url: decoded_metadata_value(&dict, ORIGINAL_URL_KEYS)
            .and_then(|value| crate::external_links::normalize_http_url(&value)),
        description: decoded_metadata_value(&dict, DESCRIPTION_KEYS),
        chapter_count: chapters.len(),
        chapters,
        gps: decoded_metadata_value(&dict, &["location", "com.apple.quicktime.location.ISO6709"])
            .and_then(|value| parse_iso6709(&value)),
    }
}

/// Decimal-degree ISO 6709 as written by phone containers: +lat-lon[+alt]/.
/// Reject ambiguous degrees/minutes forms and non-finite/out-of-range values.
pub fn parse_iso6709(value: &str) -> Option<MediaGps> {
    let value = value.trim().strip_suffix('/').unwrap_or(value.trim());
    if !value.starts_with(['+', '-']) {
        return None;
    }
    let boundaries: Vec<_> = value
        .char_indices()
        .skip(1)
        .filter_map(|(idx, c)| matches!(c, '+' | '-').then_some(idx))
        .collect();
    if !(1..=2).contains(&boundaries.len()) {
        return None;
    }
    let lon_start = boundaries[0];
    let lon_end = boundaries.get(1).copied().unwrap_or(value.len());
    let latitude: f64 = value[..lon_start].parse().ok()?;
    let longitude: f64 = value[lon_start..lon_end].parse().ok()?;
    let altitude: Option<f64> = if lon_end < value.len() {
        Some(value[lon_end..].parse().ok()?)
    } else {
        None
    };
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
        || altitude.is_some_and(|n| !n.is_finite())
    {
        return None;
    }
    Some(MediaGps {
        latitude,
        longitude,
        altitude,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaDetails {
    pub duration_secs: Option<f64>,
    pub dims: Option<(u32, u32)>,
    pub codec: Option<String>,
}

pub fn duration_to_secs(duration: i64) -> Option<f64> {
    if duration == i64::MIN || duration <= 0 {
        return None;
    }
    let secs = duration as f64 / 1_000_000.0;
    (secs.is_finite() && secs > 0.0).then_some(secs)
}

/// Existing details-column semantics, from an already opened input. No I/O or
/// additional demux open is introduced by this extraction.
pub fn probe_input_details(
    input: &ffmpeg::format::context::Input,
    audio: bool,
    interrupted: impl Fn() -> bool,
) -> Result<MediaDetails, ffmpeg::Error> {
    if interrupted() {
        return Err(ffmpeg::Error::Exit);
    }
    let duration_secs = duration_to_secs(input.duration());
    let stream = input
        .streams()
        .best(if audio {
            ffmpeg::media::Type::Audio
        } else {
            ffmpeg::media::Type::Video
        })
        .ok_or(ffmpeg::Error::StreamNotFound)?;
    let params = stream.parameters();
    let codec = params.id().name().to_owned();
    let codec = (!codec.is_empty()).then_some(codec);
    let dims = if audio {
        if duration_secs.is_none() && codec.is_none() {
            return Err(ffmpeg::Error::InvalidData);
        }
        None
    } else {
        let context = ffmpeg::codec::context::Context::from_parameters(params)?;
        if interrupted() {
            return Err(ffmpeg::Error::Exit);
        }
        let decoder = context.decoder().video()?;
        match (decoder.width(), decoder.height()) {
            (w, h) if w > 0 && h > 0 => Some((w, h)),
            _ => None,
        }
    };
    Ok(MediaDetails {
        duration_secs,
        dims,
        codec,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_details_preserve_duration_codec_pixels_and_audio_null_dimensions() {
        ffmpeg::init().unwrap();
        for audio in [false, true] {
            // Build only an in-memory format/stream. This never opens a source
            // file or starts playback, and its owner uses FFmpeg's normal drop.
            let pointer = unsafe { ffmpeg::ffi::avformat_alloc_context() };
            assert!(!pointer.is_null());
            let stream = unsafe { ffmpeg::ffi::avformat_new_stream(pointer, std::ptr::null()) };
            assert!(!stream.is_null());
            unsafe {
                (*pointer).duration = 1_250_000;
                let parameters = &mut *(*stream).codecpar;
                parameters.codec_type = if audio {
                    ffmpeg::ffi::AVMediaType::AVMEDIA_TYPE_AUDIO
                } else {
                    ffmpeg::ffi::AVMediaType::AVMEDIA_TYPE_VIDEO
                };
                parameters.codec_id = if audio {
                    ffmpeg::ffi::AVCodecID::AV_CODEC_ID_PCM_S16LE
                } else {
                    ffmpeg::ffi::AVCodecID::AV_CODEC_ID_MPEG4
                };
                parameters.width = 320;
                parameters.height = 240;
                parameters.format = ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_YUV420P as i32;
                if audio {
                    parameters.sample_rate = 8_000;
                    parameters.format = ffmpeg::ffi::AVSampleFormat::AV_SAMPLE_FMT_S16 as i32;
                    ffmpeg::ffi::av_channel_layout_default(&mut parameters.ch_layout, 2);
                }
            }
            let input = unsafe { ffmpeg::format::context::Input::wrap(pointer) };
            let details = probe_input_details(&input, audio, || false).unwrap();
            assert_eq!(details.duration_secs, Some(1.25));
            assert_eq!(details.dims, if audio { None } else { Some((320, 240)) });
            assert_eq!(
                details.codec.as_deref(),
                Some(if audio { "pcm_s16le" } else { "mpeg4" })
            );
            assert!(matches!(
                probe_input_details(&input, audio, || true),
                Err(ffmpeg::Error::Exit)
            ));
            for duration in [i64::MIN, -1, 0] {
                unsafe {
                    (*pointer).duration = duration;
                }
                assert_eq!(
                    probe_input_details(&input, audio, || false)
                        .unwrap()
                        .duration_secs,
                    None
                );
            }
        }
    }

    #[test]
    fn iso6709_validates_signs_ranges_and_optional_altitude() {
        assert_eq!(
            parse_iso6709("+35.5-139.25+42.0/"),
            Some(MediaGps {
                latitude: 35.5,
                longitude: -139.25,
                altitude: Some(42.0)
            })
        );
        assert_eq!(
            parse_iso6709("-90+180/"),
            Some(MediaGps {
                latitude: -90.0,
                longitude: 180.0,
                altitude: None
            })
        );
        for invalid in [
            "35+139",
            "+91+139/",
            "+35+181/",
            "+NaN+1/",
            "+35+139+inf/",
            "+35+139+1+2/",
            "+3530+13930/",
        ] {
            assert!(parse_iso6709(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn playback_dictionary_priority_and_whitespace_are_preserved() {
        let mut dictionary = ffmpeg::Dictionary::new();
        dictionary.set("title", "  ");
        dictionary.set("author", "creator");
        dictionary.set("comment", "https://example.com/original");
        assert_eq!(
            metadata_value(&dictionary, TITLE_KEYS).as_deref(),
            Some("  ")
        );
        assert_eq!(
            metadata_value(&dictionary, ARTIST_KEYS).as_deref(),
            Some("creator")
        );
        assert_eq!(
            metadata_value(&dictionary, ORIGINAL_URL_KEYS).as_deref(),
            Some("https://example.com/original")
        );
        assert_eq!(metadata_value(&dictionary, SEARCH_URL_KEYS), None);
    }

    #[test]
    fn tag_text_1370_container_and_chapter_raw_dictionary() {
        let (_dir, input) = crate::media_tag_text::tests::raw_metadata_input();
        let tags = read_container_tags(&input);
        assert_eq!(tags.title.as_deref(), Some("夜空のテスト"));
        assert_eq!(tags.chapters, vec![Some("夜空のテスト".into())]);
    }

    #[test]
    fn shared_container_values_match_playback_and_keep_all_chapter_positions() {
        let mut dictionary = ffmpeg::Dictionary::new();
        for (key, value) in [
            ("title", "title"),
            ("album", "album"),
            ("author", "artist"),
            ("comment", "https://example.com/original"),
            ("date", "20251203"),
            ("creation_time", "2025-12-03T01:02:03Z"),
            ("genre", "genre"),
            ("location", "+35.25+139.75/"),
        ] {
            dictionary.set(key, value);
        }
        let tags = tags_from_dictionary(
            &dictionary,
            vec![Some("first".into()), None, Some("  ".into())],
        );
        assert_eq!(tags.title.as_deref(), Some("title"));
        assert_eq!(tags.album.as_deref(), Some("album"));
        assert_eq!(tags.artist.as_deref(), Some("artist"));
        assert_eq!(
            tags.original_url.as_deref(),
            Some("https://example.com/original")
        );
        assert_eq!(tags.description, tags.original_url);
        assert_eq!(tags.date.as_deref(), Some("20251203"));
        assert_eq!(tags.creation_time.as_deref(), Some("2025-12-03T01:02:03Z"));
        assert_eq!(tags.genre.as_deref(), Some("genre"));
        assert_eq!(tags.chapter_count, 3);
        assert_eq!(
            tags.chapters,
            vec![Some("first".into()), None, Some("  ".into())]
        );
        assert_eq!(tags.gps.unwrap().latitude, 35.25);
        dictionary.set("purl", "file:///private/path");
        assert!(
            tags_from_dictionary(&dictionary, Vec::new())
                .original_url
                .is_none()
        );
        let empty = tags_from_dictionary(&ffmpeg::Dictionary::new(), Vec::new());
        assert!(empty.title.is_none());
        assert!(empty.description.is_none());
        assert_eq!(empty.chapter_count, 0);
    }
}
