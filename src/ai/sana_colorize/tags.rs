//! Model tag IDs. ID 0 means unspecified; IDs 1.. follow upstream data.py FIELDS.
//! Source: Sana Manga Coloring v1 f2ac524, data.py FIELDS / TAGS ClassLabel.
//! params.json and meta.json contain no vocabulary. Japanese labels were checked
//! in order against compare/tool/colorize_compare.py SANA_FIELDS (2026-12-08).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct AiColorizeTags {
    pub mood: u8,
    pub time_of_day: u8,
    pub lighting: u8,
    pub saturation: u8,
    pub palette: u8,
}

impl AiColorizeTags {
    pub fn sanitize(&mut self) {
        for (value, count) in [
            (&mut self.mood, MOOD.len()),
            (&mut self.time_of_day, TIME_OF_DAY.len()),
            (&mut self.lighting, LIGHTING.len()),
            (&mut self.saturation, SATURATION.len()),
            (&mut self.palette, PALETTE.len()),
        ] {
            if usize::from(*value) >= count {
                *value = 0;
            }
        }
    }

    pub fn ids(self) -> [u8; 5] {
        let mut value = self;
        value.sanitize();
        [
            value.mood,
            value.time_of_day,
            value.lighting,
            value.saturation,
            value.palette,
        ]
    }
}

/// (upstream spelling, Japanese label), indexed by the model tag ID.
pub const MOOD: &[(&str, &str)] = &[
    ("<null>", "おまかせ"),
    ("calm", "穏やか"),
    ("tense", "緊張"),
    ("horror", "ホラー"),
    ("sad", "悲しみ"),
    ("action", "アクション"),
    ("comedic", "コミカル"),
    ("romantic", "ロマンチック"),
    ("nostalgic", "懐かしい"),
    ("mysterious", "神秘的"),
    ("cheerful", "明るい"),
    ("melancholic", "物憂い"),
    ("dramatic", "ドラマチック"),
];

pub const TIME_OF_DAY: &[(&str, &str)] = &[
    ("<null>", "おまかせ"),
    ("morning", "朝"),
    ("dawn", "夜明け"),
    ("day", "昼"),
    ("evening", "夕方"),
    ("night", "夜"),
];

pub const LIGHTING: &[(&str, &str)] = &[
    ("<null>", "おまかせ"),
    ("soft diffuse", "柔らかな光"),
    ("golden warm", "暖かな金色"),
    ("neutral", "中立"),
    ("strong contrast", "強いコントラスト"),
    ("flat gray-blue", "灰青色"),
    ("golden orange", "金橙色"),
    ("warm orange-yellow", "黄橙色"),
    ("cool blue", "涼しい青"),
    ("cool silver", "銀色"),
    ("pale harsh", "淡く硬い光"),
    ("magenta-cyan", "マゼンタとシアン"),
];

pub const SATURATION: &[(&str, &str)] = &[
    ("<null>", "おまかせ"),
    ("muted", "控えめ"),
    ("moderate", "標準"),
    ("vivid", "鮮やか"),
];

pub const PALETTE: &[(&str, &str)] = &[
    ("<null>", "おまかせ"),
    (
        "cold blue-gray with a touch of dull red",
        "青灰とくすんだ赤",
    ),
    ("warm amber and brown", "琥珀と茶"),
    ("soft pastel pinks and blues", "パステルピンクと青"),
    ("soft pastel pink and light blue", "淡いピンクと水色"),
    ("deep teal and orange", "深い青緑と橙"),
    ("green and earthy brown", "緑と土色"),
    ("green and brown", "緑と茶"),
    ("purple and midnight blue", "紫と夜の青"),
    ("purple and dark navy", "紫と濃紺"),
    ("bright primary colors", "明るい原色"),
    ("bright red, blue and yellow", "鮮やかな赤・青・黄"),
    ("sepia and cream", "セピアとクリーム"),
    ("sepia brown and cream", "焦茶とクリーム"),
    ("crimson and black", "深紅と黒"),
    ("crimson red and black", "赤と黒"),
    ("fresh spring greens and sky blue", "春の緑と空色"),
    ("light green and light blue", "淡い緑と水色"),
];

#[cfg(test)]
mod sana_colorize_tag_tests {
    use super::*;

    #[test]
    fn upstream_vocabulary_fixture_and_japanese_mapping() {
        // Independent literal fixture from data.py FIELDS, not params/meta.
        let fixtures: [(&[(&str, &str)], &str, &str); 5] = [
            (
                MOOD,
                "<null>|calm|tense|horror|sad|action|comedic|romantic|nostalgic|mysterious|cheerful|melancholic|dramatic",
                "おまかせ|穏やか|緊張|ホラー|悲しみ|アクション|コミカル|ロマンチック|懐かしい|神秘的|明るい|物憂い|ドラマチック",
            ),
            (
                TIME_OF_DAY,
                "<null>|morning|dawn|day|evening|night",
                "おまかせ|朝|夜明け|昼|夕方|夜",
            ),
            (
                LIGHTING,
                "<null>|soft diffuse|golden warm|neutral|strong contrast|flat gray-blue|golden orange|warm orange-yellow|cool blue|cool silver|pale harsh|magenta-cyan",
                "おまかせ|柔らかな光|暖かな金色|中立|強いコントラスト|灰青色|金橙色|黄橙色|涼しい青|銀色|淡く硬い光|マゼンタとシアン",
            ),
            (
                SATURATION,
                "<null>|muted|moderate|vivid",
                "おまかせ|控えめ|標準|鮮やか",
            ),
            (
                PALETTE,
                "<null>|cold blue-gray with a touch of dull red|warm amber and brown|soft pastel pinks and blues|soft pastel pink and light blue|deep teal and orange|green and earthy brown|green and brown|purple and midnight blue|purple and dark navy|bright primary colors|bright red, blue and yellow|sepia and cream|sepia brown and cream|crimson and black|crimson red and black|fresh spring greens and sky blue|light green and light blue",
                "おまかせ|青灰とくすんだ赤|琥珀と茶|パステルピンクと青|淡いピンクと水色|深い青緑と橙|緑と土色|緑と茶|紫と夜の青|紫と濃紺|明るい原色|鮮やかな赤・青・黄|セピアとクリーム|焦茶とクリーム|深紅と黒|赤と黒|春の緑と空色|淡い緑と水色",
            ),
        ];
        assert_eq!(
            [
                MOOD.len(),
                TIME_OF_DAY.len(),
                LIGHTING.len(),
                SATURATION.len(),
                PALETTE.len()
            ],
            [13, 6, 12, 4, 18]
        );
        for (table, english, japanese) in fixtures {
            assert_eq!(
                table
                    .iter()
                    .map(|entry| entry.0)
                    .collect::<Vec<_>>()
                    .join("|"),
                english
            );
            assert_eq!(
                table
                    .iter()
                    .map(|entry| entry.1)
                    .collect::<Vec<_>>()
                    .join("|"),
                japanese
            );
            assert_eq!(table[0], ("<null>", "おまかせ"));
        }
    }

    #[test]
    fn out_of_range_ids_reset_without_changing_valid_ids() {
        let mut tags = AiColorizeTags {
            mood: 12,
            time_of_day: 5,
            lighting: 11,
            saturation: 3,
            palette: 17,
        };
        tags.sanitize();
        assert_eq!(tags.ids(), [12, 5, 11, 3, 17]);
        tags = AiColorizeTags {
            mood: 13,
            time_of_day: 6,
            lighting: 12,
            saturation: 4,
            palette: 18,
        };
        assert_eq!(tags.ids(), [0; 5]);
        tags.sanitize();
        assert_eq!(tags, AiColorizeTags::default());
        assert_eq!(
            serde_json::from_str::<AiColorizeTags>("{}").unwrap(),
            AiColorizeTags::default()
        );
    }
}
