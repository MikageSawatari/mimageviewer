//! Measurements for the Migemo trial (backlog 1.1433). It does not touch mIV.
//!
//!   migemo-bench build <text-dict> <out>
//!   migemo-bench info <dict>
//!   migemo-bench show <dict> <query>...
//!   migemo-bench hits <dict> <names.tsv> <details-out.tsv>
//!   migemo-bench noise <dict> <names.tsv> <word>...
//!   migemo-bench symbols <dict>
//!   migemo-bench speed <dict> <names.tsv>
//!
//!   migemo-bench cross <dict> <names.tsv>
//!
//! `--joined` before the command uses the matcher of joined.rs instead of the regular
//! expression that rustmigemo makes.
//!
//! A query is matched the way mIV matches a file name: split at spaces, every part must
//! match (AND), and the name is lowercased first.

mod joined;

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::{BTreeMap, HashMap};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use regex::{Regex, RegexBuilder};
use rustmigemo::migemo::compact_dictionary::CompactDictionary;
use rustmigemo::migemo::compact_dictionary_builder;
use rustmigemo::migemo::query::{query, query_a_word_with_generator, tokenize};
use rustmigemo::migemo::regex_generator::{RegexGenerator, RegexOperator};
use rustmigemo::migemo::romaji_processor::RomajiProcessor;

use joined::{Joined, fold};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        PEAK.fetch_max(
            LIVE.fetch_add(layout.size(), Relaxed) + layout.size(),
            Relaxed,
        );
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

const BIG_LIMIT: usize = 1 << 30;

fn load(path: &str) -> CompactDictionary {
    CompactDictionary::new(&std::fs::read(path).expect("dict"))
}

/// The regular expression of rustmigemo's `query`.
///
/// Its TernaryRegexGenerator drops a word when a longer word with the same beginning came
/// first (イラスト after イラスト集). `MIGEMO_GEN=list` uses its older generator, which does not.
fn pattern(dict: &CompactDictionary, word: &str) -> String {
    let word = word.to_lowercase();
    if std::env::var_os("MIGEMO_GEN").is_none() {
        return query(word, dict, &RegexOperator::Default);
    }
    tokenize(&word)
        .map(|w| {
            query_a_word_with_generator(
                w,
                dict,
                &RegexOperator::Default,
                &mut RegexGenerator { root: None },
            )
        })
        .collect()
}

fn compile(pattern: &str, limit: usize) -> Result<Regex, regex::Error> {
    RegexBuilder::new(pattern).size_limit(limit).build()
}

struct Engine {
    dict: CompactDictionary,
    romaji: RomajiProcessor,
    joined: bool,
}

enum Matcher {
    Regex(Regex),
    Joined(Joined),
}

impl Engine {
    fn new(path: &str, joined: bool) -> Engine {
        Engine {
            dict: load(path),
            romaji: RomajiProcessor::new(),
            joined,
        }
    }
    /// The text a name is searched in; mIV would keep it in its list of names.
    fn hay(&self, name: &str) -> String {
        if self.joined {
            fold(name)
        } else {
            name.to_lowercase()
        }
    }
    fn matcher(&self, word: &str) -> Matcher {
        if self.joined {
            Matcher::Joined(Joined::new(&self.dict, &self.romaji, word))
        } else {
            Matcher::Regex(compile(&pattern(&self.dict, word), BIG_LIMIT).expect("regex"))
        }
    }
}

impl Matcher {
    fn is_match(&self, hay: &str, reach: &mut Vec<u64>) -> bool {
        match self {
            Matcher::Regex(re) => re.is_match(hay),
            Matcher::Joined(j) => j.is_match(hay, reach),
        }
    }
    /// True when some match overlaps the part the query was typed for.
    fn hits_part(&self, hay: &str, part: &str) -> bool {
        let at = hay.find(part).unwrap_or_else(|| panic!("{part} in {hay}"));
        let part = at..at + part.len();
        match self {
            Matcher::Regex(re) => re
                .find_iter(hay)
                .any(|m| m.start() < part.end && m.end() > part.start),
            Matcher::Joined(j) => j.hits(hay, part),
        }
    }
    fn sample<'a>(&self, hay: &'a str) -> &'a str {
        match self {
            Matcher::Regex(re) => re.find(hay).map_or("", |m| m.as_str()),
            Matcher::Joined(j) => j.sample(hay),
        }
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// `category \t file name \t romaji=part romaji=part ...`
struct Name {
    category: String,
    name: String,
    parts: Vec<(String, String)>,
}

fn names(path: &str) -> Vec<Name> {
    let text = std::fs::read_to_string(path).expect("names");
    let mut out = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let cols: Vec<&str> = line.split('\t').collect();
        assert_eq!(cols.len(), 3, "{line}");
        let parts: Vec<_> = cols[2]
            .split(' ')
            .map(|p| {
                let (romaji, part) = p.split_once('=').unwrap_or_else(|| panic!("{line}"));
                assert!(cols[1].contains(part), "{part} is not in {}", cols[1]);
                (romaji.to_string(), part.to_string())
            })
            .collect();
        out.push(Name {
            category: cols[0].into(),
            name: cols[1].into(),
            parts,
        });
    }
    out
}

fn hits(engine: &Engine, path: &str, out: &str) {
    #[derive(Default)]
    struct Sum {
        names: usize,
        first: usize,
        any: usize,
        all: usize,
        joined: usize,
        joinable: usize,
        parts: usize,
        part_hits: usize,
    }
    let mut sums: BTreeMap<String, Sum> = BTreeMap::new();
    let mut details = String::from("category\tname\tfirst\tall\tjoined\tmissed parts\n");
    for n in names(path) {
        let hay = engine.hay(&n.name);
        let mut ok = Vec::new();
        for (romaji, part) in &n.parts {
            ok.push(engine.matcher(romaji).hits_part(&hay, &engine.hay(part)));
        }
        // Typing the whole name without spaces only makes sense when the parts touch.
        let text: String = n.parts.iter().map(|p| p.1.as_str()).collect();
        let joinable = n.parts.len() > 1 && n.name.contains(&text);
        let joined: String = n.parts.iter().map(|p| p.0.as_str()).collect();
        let joined_hit = joinable && engine.matcher(&joined).is_match(&hay, &mut Vec::new());
        let missed: Vec<String> = n
            .parts
            .iter()
            .zip(&ok)
            .filter(|(_, ok)| !**ok)
            .map(|((r, p), _)| format!("{r}={p}"))
            .collect();
        for key in [n.category.clone(), "~total".into()] {
            let s = sums.entry(key).or_default();
            s.names += 1;
            s.first += ok[0] as usize;
            s.any += ok.iter().any(|o| *o) as usize;
            s.all += missed.is_empty() as usize;
            s.joined += joined_hit as usize;
            s.joinable += joinable as usize;
            s.parts += ok.len();
            s.part_hits += ok.iter().filter(|o| **o).count();
        }
        details += &format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            n.category,
            n.name,
            ok[0] as u8,
            missed.is_empty() as u8,
            if joinable {
                joined_hit.to_string()
            } else {
                "-".into()
            },
            missed.join(" ")
        );
    }
    std::fs::write(out, details).unwrap();
    println!("category\tnames\tfirst word\tany word\tall words\tno spaces\twords");
    for (k, s) in sums {
        let pct = |a: usize, b: usize| format!("{a} ({:.0}%)", a as f64 * 100.0 / b as f64);
        println!(
            "{k}\t{}\t{}\t{}\t{}\t{}\t{}/{} ({:.0}%)",
            s.names,
            pct(s.first, s.names),
            pct(s.any, s.names),
            pct(s.all, s.names),
            if s.joinable == 0 {
                "-".into()
            } else {
                format!("{}/{}", s.joined, s.joinable)
            },
            s.part_hits,
            s.parts,
            s.part_hits as f64 * 100.0 / s.parts as f64
        );
    }
}

fn noise(engine: &Engine, path: &str, words: &[String]) {
    let list = names(path);
    let hay: Vec<(bool, String)> = list
        .iter()
        .map(|n| (n.category == "english", engine.hay(&n.name)))
        .collect();
    let english = hay.iter().filter(|h| h.0).count();
    println!(
        "names: {} japanese, {english} english only",
        hay.len() - english
    );
    println!("word\tliteral\tmigemo\textra in japanese\textra in english\texamples");
    for w in words {
        let m = engine.matcher(w);
        let (mut literal, mut all, mut ja, mut en) = (0, 0, 0, 0);
        let mut examples = Vec::new();
        for (is_en, h) in &hay {
            let lit = h.contains(w.as_str());
            literal += lit as usize;
            if !m.is_match(h, &mut Vec::new()) {
                assert!(!lit, "{w} lost {h}");
                continue;
            }
            all += 1;
            if !lit {
                if *is_en {
                    en += 1
                } else {
                    ja += 1
                }
                if examples.len() < 4 {
                    examples.push(format!("{h}[{}]", m.sample(h)))
                }
            }
        }
        println!(
            "{w}\t{literal}\t{all}\t{ja}\t{en}\t{}",
            examples.join(" / ")
        );
    }
}

/// Every romaji word of the list against every other name: how many names come up that do
/// not hold any text the word was written for.
fn cross(engine: &Engine, path: &str) {
    let list = names(path);
    let hay: Vec<String> = list.iter().map(|n| engine.hay(&n.name)).collect();
    let mut words: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (r, p) in list
        .iter()
        .filter(|n| n.category != "english")
        .flat_map(|n| &n.parts)
    {
        words.entry(r).or_default().push(engine.hay(p));
    }
    let mut by_len: BTreeMap<usize, (usize, usize, usize, Vec<(usize, String)>)> = BTreeMap::new();
    for typed in 1..=8usize {
        for (word, parts) in &words {
            // Prefixes as typed so far; a whole word counts once, at its own length.
            if word.chars().count() < typed {
                continue;
            }
            let q: String = word.chars().take(typed).collect();
            let m = engine.matcher(&q);
            let mut wrong = Vec::new();
            let mut right = 0;
            for h in &hay {
                if m.is_match(h, &mut Vec::new()) {
                    if parts.iter().any(|p| h.contains(p.as_str())) {
                        right += 1
                    } else {
                        wrong.push(m.sample(h))
                    }
                }
            }
            let e = by_len.entry(typed).or_default();
            e.0 += 1;
            e.1 += right;
            e.2 += wrong.len();
            wrong.dedup();
            e.3.push((
                wrong.len(),
                format!(
                    "{q}:{}",
                    wrong.into_iter().take(3).collect::<Vec<_>>().join(",")
                ),
            ));
        }
    }
    println!(
        "typed\tqueries\tmeant hits per query\tother hits per query\tshare of all names\tworst"
    );
    for (typed, (n, right, wrong, mut worst)) in by_len {
        worst.sort_by(|a, b| b.cmp(a));
        worst.dedup();
        println!(
            "{typed}\t{n}\t{:.2}\t{:.2}\t{:.1}%\t{}",
            right as f64 / n as f64,
            wrong as f64 / n as f64,
            wrong as f64 * 100.0 / (n * hay.len()) as f64,
            worst
                .iter()
                .take(4)
                .map(|w| w.1.as_str())
                .collect::<Vec<_>>()
                .join(" / ")
        );
    }
}

fn symbols(engine: &Engine) {
    let dict = &engine.dict;
    let printable: Vec<char> = (' '..='~').filter(|c| *c != ' ').collect();
    let marks: Vec<char> = printable
        .iter()
        .copied()
        .filter(|c| !c.is_alphanumeric())
        .collect();
    let mut cases: Vec<String> = Vec::new();
    for a in &printable {
        cases.push(a.to_string());
        for b in &printable {
            cases.push(format!("{a}{b}"))
        }
    }
    for a in &marks {
        for b in &marks {
            for c in &marks {
                cases.push(format!("{a}{b}{c}"))
            }
        }
    }
    for a in 'a'..='z' {
        for b in 'a'..='z' {
            for c in "aiueony".chars() {
                cases.push(format!("{a}{b}{c}"))
            }
        }
    }
    for m in &marks {
        for w in ["ka", "sakura", "2024", "桜", "さくら"] {
            cases.push(format!("{m}{w}"));
            cases.push(format!("{w}{m}"));
            cases.push(format!("{m}{w}{m}"));
        }
    }
    for w in [
        "〜", "・", "ー", "…", "「", "①", "ｶﾞ", "ガ", "か゛", "𠮟", "👍", "\u{0301}", "ß", "İ", "ﾟ",
        "　", "\u{0}", "\t",
    ] {
        cases.push(w.into());
        cases.push(format!("a{w}"));
        cases.push(format!("{w}a"));
    }
    std::panic::set_hook(Box::new(|_| {}));
    let (mut bad, mut lost, mut panics, mut over, mut same) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), 0);
    if engine.joined {
        for q in &cases {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine.matcher(q).is_match(&engine.hay(q), &mut Vec::new())
            })) {
                Ok(true) => same += 1,
                Ok(false) => lost.push(q.clone()),
                Err(_) => panics.push(q.clone()),
            }
        }
        println!("queries {}  matches itself {same}", cases.len());
        println!(
            "panics {} {:?}",
            panics.len(),
            panics.iter().take(20).collect::<Vec<_>>()
        );
        println!(
            "does not match itself {} {:?}",
            lost.len(),
            lost.iter().take(20).collect::<Vec<_>>()
        );
        return;
    }
    for q in &cases {
        let Ok(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pattern(dict, q)))
        else {
            panics.push(q.clone());
            continue;
        };
        match compile(&p, BIG_LIMIT) {
            Err(e) => bad.push(format!("{q:?}: {e}")),
            Ok(re) => {
                if re.is_match(&q.to_lowercase()) {
                    same += 1
                } else {
                    lost.push(q.clone())
                }
                if q.chars().count() <= 2 && compile(&p, 10 << 20).is_err() {
                    over.push(q.clone())
                }
            }
        }
    }
    println!("queries {}  matches itself {same}", cases.len());
    println!(
        "regex errors {} {:?}",
        bad.len(),
        bad.iter().take(20).collect::<Vec<_>>()
    );
    println!(
        "panics {} {:?}",
        panics.len(),
        panics.iter().take(20).collect::<Vec<_>>()
    );
    println!(
        "does not match itself {} {:?}",
        lost.len(),
        lost.iter().take(20).collect::<Vec<_>>()
    );
    println!(
        "1-2 chars over the 10 MiB default size_limit {} {:?}",
        over.len(),
        over
    );
}

/// Repeatable list: pieces of the trial names joined with numbers.
fn many(list: &[Name], count: usize) -> Vec<Box<str>> {
    let parts: Vec<&str> = list
        .iter()
        .flat_map(|n| n.parts.iter().map(|p| p.1.as_str()))
        .collect();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    (0..count)
        .map(|i| {
            let s = match i % 4 {
                0 => format!(
                    "{}_{}_{:04}.jpg",
                    parts[next(parts.len())],
                    parts[next(parts.len())],
                    next(10000)
                ),
                1 => format!("{} ({}).png", list[next(list.len())].name, next(300)),
                2 => format!("IMG_{:08}_{:06}.jpg", 20200000 + next(70000), next(240000)),
                _ => format!(
                    "[{}] {} 第{:02}巻 {}.zip",
                    parts[next(parts.len())],
                    parts[next(parts.len())],
                    next(40),
                    parts[next(parts.len())]
                ),
            };
            s.to_lowercase().into_boxed_str()
        })
        .collect()
}

fn speed(engine: &Engine, path: &str) {
    let dict = &engine.dict;
    let list = names(path);
    let raw = many(&list, 100_000);
    let t = Instant::now();
    let n100k: Vec<Box<str>> = raw.iter().map(|n| engine.hay(n).into_boxed_str()).collect();
    println!(
        "preparing 100k names {:.1} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    let n10k = &n100k[..10_000];
    let mut reach = Vec::new();
    println!(
        "query\tpattern KiB or edges\tmake ms\tcompile ms\tregex MiB\tmatch 10k ms\tmatch 100k ms\tshare hit\tplain 100k ms"
    );
    let groups: [&[&str]; 4] = [
        &[
            "a", "i", "u", "e", "o", "k", "s", "t", "n", "h", "m", "y", "r", "w", "g", "z", "d",
            "b", "p", "c", "f", "j", "l", "q", "v", "x",
        ],
        &["ka", "ko", "sh", "to", "ki", "me", "ky", "in", "no", "ta"],
        &[
            "kan", "sho", "tou", "sak", "kou", "man", "neko", "art", "sei", "yam",
        ],
        &[
            "sakur", "touky", "kawai", "manga", "yoshi", "gensh", "fuukei", "kyout", "photo",
            "shuug",
        ],
    ];
    for group in groups {
        let mut worst: Vec<Vec<f64>> = vec![Vec::new(); 5];
        for q in group {
            let reps = 5;
            let (mut make, mut comp, mut m10, mut m100, mut plain) =
                (vec![], vec![], vec![], vec![], vec![]);
            let (mut mem, mut size, mut share) = (0, 0.0, 0.0);
            for _ in 0..reps {
                let before = LIVE.load(Relaxed);
                let t = Instant::now();
                let re = if engine.joined {
                    let j = Joined::new(dict, &engine.romaji, q);
                    make.push(t.elapsed().as_secs_f64() * 1e3);
                    comp.push(0.0);
                    size = j.edge_count() as f64;
                    Matcher::Joined(j)
                } else {
                    let p = pattern(dict, q);
                    make.push(t.elapsed().as_secs_f64() * 1e3);
                    size = p.len() as f64 / 1024.0;
                    let t = Instant::now();
                    let re = compile(&p, BIG_LIMIT).unwrap();
                    comp.push(t.elapsed().as_secs_f64() * 1e3);
                    Matcher::Regex(re)
                };
                // A fresh regex each time: the first pass also pays for the lazy DFA, as in the app.
                let t = Instant::now();
                black_box(n10k.iter().filter(|h| re.is_match(h, &mut reach)).count());
                m10.push(t.elapsed().as_secs_f64() * 1e3);
                let t = Instant::now();
                let c = n100k.iter().filter(|h| re.is_match(h, &mut reach)).count();
                m100.push(t.elapsed().as_secs_f64() * 1e3);
                share = c as f64 / 1e5;
                mem = LIVE.load(Relaxed) - before;
                let t = Instant::now();
                black_box(n100k.iter().filter(|h| h.contains(black_box(*q))).count());
                plain.push(t.elapsed().as_secs_f64() * 1e3);
            }
            let row = [
                median(make),
                median(comp),
                median(m10),
                median(m100),
                median(plain),
            ];
            println!(
                "{q}\t{:.1}\t{:.2}\t{:.2}\t{:.1}\t{:.2}\t{:.1}\t{:.0}%\t{:.2}",
                size,
                row[0],
                row[1],
                mem as f64 / 1048576.0,
                row[2],
                row[3],
                share * 100.0,
                row[4]
            );
            for (w, r) in worst.iter_mut().zip(row) {
                w.push(r)
            }
        }
        let f = |g: fn(Vec<f64>) -> f64| {
            worst
                .iter()
                .map(|w| format!("{:.2}", g(w.clone())))
                .collect::<Vec<_>>()
                .join("\t")
        };
        println!(
            "== {} chars, median\tmake/compile/10k/100k/plain\t{}",
            group[0].len(),
            f(median)
        );
        println!(
            "== {} chars, worst\tmake/compile/10k/100k/plain\t{}",
            group[0].len(),
            f(|w| w.into_iter().fold(0.0, f64::max))
        );
    }
}

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let joined = a[0] == "--joined";
    if joined {
        a.remove(0);
    }
    match (a[0].as_str(), &a[1..]) {
        ("build", [text, out]) => {
            let mut map: HashMap<String, Vec<String>> = HashMap::new();
            for line in std::fs::read_to_string(text).unwrap().lines() {
                let mut cols = line.split('\t').map(str::to_string);
                map.insert(cols.next().unwrap(), cols.collect());
            }
            let (keys, pairs) = (map.len(), map.values().map(Vec::len).sum::<usize>());
            let t = Instant::now();
            let bytes = compact_dictionary_builder::build(map);
            println!(
                "keys {keys} pairs {pairs} -> {} bytes in {:.1} s",
                bytes.len(),
                t.elapsed().as_secs_f64()
            );
            std::fs::write(out, bytes).unwrap();
        }
        ("info", [dict]) => {
            let bytes = std::fs::read(dict).unwrap();
            let before = LIVE.load(Relaxed);
            PEAK.store(before, Relaxed);
            let d = CompactDictionary::new(&bytes);
            let (live, peak) = (LIVE.load(Relaxed) - before, PEAK.load(Relaxed) - before);
            drop(d);
            let times = (0..21)
                .map(|_| {
                    let t = Instant::now();
                    black_box(load(dict));
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            println!(
                "file {} bytes  heap {:.2} MiB (peak {:.2})  read+load median {:.1} ms",
                bytes.len(),
                live as f64 / 1048576.0,
                peak as f64 / 1048576.0,
                median(times)
            );
        }
        ("show", [dict, words @ ..]) => {
            let d = load(dict);
            for w in words {
                println!("{w}\t{}", pattern(&d, w))
            }
        }
        ("hits", [dict, list, out]) => hits(&Engine::new(dict, joined), list, out),
        ("noise", [dict, list, words @ ..]) => noise(&Engine::new(dict, joined), list, words),
        ("symbols", [dict]) => symbols(&Engine::new(dict, joined)),
        ("speed", [dict, list]) => speed(&Engine::new(dict, joined), list),
        ("cross", [dict, list]) => cross(&Engine::new(dict, joined), list),
        _ => panic!("bad arguments"),
    }
}
