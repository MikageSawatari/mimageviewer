//! Second matcher of the trial: a query may run through several dictionary words.
//!
//! rustmigemo's own query looks the whole reading up as the start of ONE word. UniDic holds
//! short words (図書 + 館, 新 + 幹線, 食べる as "た" -> 食), so ordinary compounds and
//! okurigana are missed. Here the reading is a line of positions; a dictionary word moves
//! from one position to a later one, a kana moves by itself, and the last word may still be
//! unfinished. The name is walked once with a bit mask of the positions reached so far.

use rustmigemo::migemo::character_converter::han2zen;
use rustmigemo::migemo::compact_dictionary::CompactDictionary;
use rustmigemo::migemo::romaji_processor::RomajiProcessor;

/// How short an unfinished last word may be (in kana) once another word came before it.
/// `MIGEMO_TAIL` changes it for a comparison run.
fn min_open_tail() -> usize {
    std::env::var("MIGEMO_TAIL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2)
}

/// Lowercase, half width letters, hiragana, and "々" replaced by the character it repeats.
pub fn fold(text: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    for c in text.to_lowercase().chars() {
        let c = match c {
            '\u{ff61}'..='\u{ff9d}' => han2zen(c.to_string()).chars().next().unwrap_or(c),
            _ => c,
        };
        let c = match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap(),
            '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap(),
            '\u{3000}' => ' ',
            '々' => out.last().copied().unwrap_or(c),
            'ﾞ' | 'ﾟ' => {
                if let Some(last) = out.last_mut() {
                    *last = char::from_u32(*last as u32 + if c == 'ﾞ' { 1 } else { 2 }).unwrap();
                }
                continue;
            }
            _ => c,
        };
        out.push(c);
    }
    out.into_iter().collect()
}

struct Edge {
    from: u8,
    /// `END` when the word finishes the query.
    to: u8,
    text: Box<str>,
}
const END: u8 = 63;

pub struct Joined {
    needle: String,
    edges: Vec<Edge>,
    /// First character -> 1-based bucket; 0 = no edge starts with it.
    bucket_of: Vec<u16>,
    buckets: Vec<(u32, u32, u64)>,
}

fn text16(v: &[u16]) -> String {
    String::from_utf16_lossy(v)
}

impl Joined {
    pub fn new(dict: &CompactDictionary, romaji: &RomajiProcessor, query: &str) -> Joined {
        let lower: Vec<u16> = query.to_lowercase().encode_utf16().collect();
        let read = romaji.romaji_to_hiragana_predictively(&lower);
        // Longer input than 60 kana keeps only the plain substring search.
        let n = if read.prefix.len() <= 60 {
            read.prefix.len()
        } else {
            0
        };
        let prefix = &read.prefix[..n];
        let open = read.suffixes.iter().any(|s| !s.is_empty());
        let min_tail = min_open_tail();
        let one_word = std::env::var_os("MIGEMO_ONE_WORD").is_some();
        let mut edges: Vec<Edge> = Vec::new();
        let finish = |to: usize| if to == n && !open { END } else { to as u8 };

        for from in 0..n {
            // One character of the reading as it is (kana in the name, digits, marks).
            let own = fold(&text16(&prefix[from..from + 1]));
            for alt in if own == "が" || own == "か" {
                &["ゖ", "ゕ"][..]
            } else {
                &[]
            } {
                edges.push(Edge {
                    from: from as u8,
                    to: finish(from + 1),
                    text: (*alt).into(),
                });
            }
            edges.push(Edge {
                from: from as u8,
                to: finish(from + 1),
                text: own.into(),
            });
            // `MIGEMO_ONE_WORD` = the plain Migemo rule (one dictionary word), for comparison.
            for to in if one_word { n + 1..=n } else { from + 1..=n } {
                for word in dict.search(&prefix[from..to].to_vec()) {
                    edges.push(Edge {
                        from: from as u8,
                        to: finish(to),
                        text: fold(&text16(&word)).into(),
                    });
                }
            }
        }
        // The last word, possibly still being typed.
        for from in if one_word {
            vec![0, n]
        } else {
            (0..=n).collect()
        } {
            let mut words: Vec<String> = Vec::new();
            for suffix in &read.suffixes {
                let mut key = prefix[from..].to_vec();
                key.extend(suffix);
                if key.is_empty() || (read.prefix.len() > 60) {
                    continue;
                }
                if from == n {
                    words.push(fold(&text16(&key)));
                }
                if from == 0 || (!one_word && key.len() >= min_tail) {
                    words.extend(dict.predictive_search(&key).map(|w| fold(&text16(&w))));
                }
            }
            words.sort_unstable();
            // 亜 already covers 亜麻 when both finish the query.
            let mut kept: Option<String> = None;
            for w in words {
                if kept.as_ref().is_some_and(|k| w.starts_with(k.as_str())) {
                    continue;
                }
                edges.push(Edge {
                    from: from as u8,
                    to: END,
                    text: w.clone().into(),
                });
                kept = Some(w);
            }
        }
        edges.retain(|e| !e.text.is_empty());
        edges.sort_unstable_by(|a, b| (&a.text, a.from, a.to).cmp(&(&b.text, b.from, b.to)));
        edges.dedup_by(|a, b| a.text == b.text && a.from == b.from && a.to == b.to);

        let mut bucket_of = vec![0u16; 65536];
        let mut buckets: Vec<(u32, u32, u64)> = Vec::new();
        for (i, e) in edges.iter().enumerate() {
            let c = e.text.chars().next().unwrap() as usize;
            if c >= 65536 {
                continue;
            }
            if bucket_of[c] == 0 {
                buckets.push((i as u32, i as u32, 0));
                bucket_of[c] = buckets.len() as u16;
            }
            let b = &mut buckets[bucket_of[c] as usize - 1];
            b.1 = i as u32 + 1;
            b.2 |= 1 << e.from;
        }
        Joined {
            needle: fold(query),
            edges,
            bucket_of,
            buckets,
        }
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// `reach` is scratch space kept between names.
    pub fn is_match(&self, folded: &str, reach: &mut Vec<u64>) -> bool {
        folded.contains(&self.needle) || self.walk(folded, reach, None).is_some()
    }

    /// Byte range of a match that overlaps `part`.
    pub fn hits(&self, folded: &str, part: std::ops::Range<usize>) -> bool {
        folded
            .match_indices(&self.needle)
            .any(|(p, m)| p < part.end && p + m.len() > part.start)
            || folded
                .char_indices()
                .take_while(|(p, _)| *p < part.end)
                .any(|(p, _)| {
                    self.walk(folded, &mut Vec::new(), Some(p))
                        .is_some_and(|end| end > part.start)
                })
    }

    /// Example of a matched text, for the report.
    pub fn sample<'a>(&self, folded: &'a str) -> &'a str {
        folded
            .char_indices()
            .find_map(|(p, _)| {
                self.walk(folded, &mut Vec::new(), Some(p))
                    .map(|end| &folded[p..end])
            })
            .unwrap_or("")
    }

    fn walk(&self, name: &str, reach: &mut Vec<u64>, only_from: Option<usize>) -> Option<usize> {
        reach.clear();
        reach.resize(name.len() + 1, 0);
        for (p, c) in name.char_indices() {
            let start = only_from.is_none_or(|f| f == p) as u64;
            let mask = reach[p] | start;
            let Some(&bucket) = self.bucket_of.get(c as usize) else {
                continue;
            };
            if mask == 0 || bucket == 0 {
                continue;
            }
            let (lo, hi, from) = self.buckets[bucket as usize - 1];
            if from & mask == 0 {
                continue;
            }
            for e in &self.edges[lo as usize..hi as usize] {
                if mask >> e.from & 1 == 1 && name[p..].starts_with(&*e.text) {
                    let end = p + e.text.len();
                    if e.to == END {
                        return Some(end);
                    }
                    reach[end] |= 1 << e.to;
                }
            }
        }
        None
    }
}
