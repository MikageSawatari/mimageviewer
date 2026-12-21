use super::*;

static FIXTURE: &[HelpPage] = &[
    HelpPage {
        id: "a.html",
        title: "画像",
        sections: &[
            HelpSection {
                id: "a.html#size",
                heading: "拡大",
                parts: &["画像を大きくする"],
                aliases: &["小さくて読めない"],
            },
            HelpSection {
                id: "a.html#rotate",
                heading: "回転",
                parts: &["画像を右へ回す"],
                aliases: &[],
            },
        ],
    },
    HelpPage {
        id: "b.html",
        title: "Video",
        sections: &[HelpSection {
            id: "b.html#play",
            heading: "再生",
            parts: &["video play pause"],
            aliases: &["動画を止める"],
        }],
    },
];

#[test]
fn tokens_match_python_ascii_words_and_cjk_runs() {
    assert_eq!(
        tokens("ABC C++ foo_bar 日本語、絵ー図"),
        ["abc", "c++", "foo_bar", "日本", "本語", "絵", "図"]
    );
}

#[test]
fn bm25_empty_and_tie_order_are_stable() {
    static TIES: &[HelpPage] = &[HelpPage {
        id: "tie.html",
        title: "same",
        sections: &[
            HelpSection {
                id: "tie.html#z",
                heading: "same",
                parts: &["same"],
                aliases: &[],
            },
            HelpSection {
                id: "tie.html#a",
                heading: "same",
                parts: &["same"],
                aliases: &[],
            },
        ],
    }];
    let hits = Bm25Index::build(TIES).search("same", &[], 1);
    assert_eq!(hits[0].score, hits[1].score);
    assert_eq!(
        hits.iter().map(|h| h.section.id).collect::<Vec<_>>(),
        ["tie.html#a", "tie.html#z"]
    );
    let index = Bm25Index::build(FIXTURE);
    assert!(index.search("", &[], 1).is_empty());
    assert!(index.search("ZZZ", &[], 1).is_empty());
    assert_eq!(index.search("video", &[], 1)[0].section.id, "b.html#play");
    assert_eq!(
        index.search("読めない", &[], 1)[0].section.id,
        "a.html#size"
    );
}

#[cfg(feature = "build")]
#[test]
fn manual_index_cards_remain_in_overview() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../htdocs/mimageviewer/manual/index.html");
    let page =
        crate::build::extract_page("index.html", &std::fs::read_to_string(path).unwrap()).unwrap();
    let overview = page
        .sections
        .iter()
        .find(|s| s.id == "index.html#0")
        .unwrap()
        .parts
        .join("\n\n");
    let ask = page
        .sections
        .iter()
        .find(|s| s.id == "index.html#ask-manual")
        .unwrap()
        .parts
        .join("\n\n");
    assert!(overview.contains("現時点で把握している不具合と回避方法"));
    assert!(!ask.contains("現時点で把握している不具合と回避方法"));
    assert!(!ask.contains("バージョンごとの新機能"));
}

#[cfg(feature = "build")]
#[test]
fn alias_warning_only_reports_stale_or_missing() {
    assert_eq!(crate::build::alias_warning(0, 0), None);
    assert_eq!(
        crate::build::alias_warning(1, 0).as_deref(),
        Some("cargo:warning=help aliases: 1 stale, 0 missing")
    );
    assert_eq!(
        crate::build::alias_warning(0, 2).as_deref(),
        Some("cargo:warning=help aliases: 0 stale, 2 missing")
    );
}

#[test]
fn bm25_python_fixture_scores_and_ranks() {
    // Expected values come from scripts/help-llm-eval/helpsearch.py (2026-12-20, ClaudeCode):
    // FIXTURE exported as [{id,title,sections:[{id,heading,text}]}] with text=parts.join("\n\n"),
    // Bigram(index, aliases={"a.html#size":{"aliases":["小さくて読めない"]},
    // "b.html#play":{"aliases":["動画を止める"]}}, alias_weight=8).scores(query).
    // The last case is the stage-B form: question + terms repeated terms_weight times
    // ("画像 回転 回転" in Python).
    let index = Bm25Index::build(FIXTURE);
    let cases: &[(&str, &[&str], usize, &[(&str, f64)])] = &[
        (
            "画像",
            &[],
            0,
            &[
                ("a.html#rotate", 0.8778008957971827),
                ("a.html#size", 0.653653628727021),
            ],
        ),
        ("読めない", &[], 0, &[("a.html#size", 5.313927962345828)]),
        ("video", &[], 0, &[("b.html#play", 1.4983252777008005)]),
        (
            "動画を止める",
            &[],
            0,
            &[("b.html#play", 9.260579312037724)],
        ),
        (
            "画像",
            &["回転"],
            2,
            &[
                ("a.html#rotate", 4.5414866349880425),
                ("a.html#size", 0.653653628727021),
            ],
        ),
    ];
    for (query, terms, weight, expected) in cases {
        let terms: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
        let hits = index.search(query, &terms, *weight);
        let got: Vec<(&str, f64)> = hits.iter().map(|h| (h.section.id, h.score)).collect();
        assert_eq!(got.len(), expected.len(), "{query}: {got:?}");
        for ((gid, gs), (eid, es)) in got.iter().zip(expected.iter()) {
            assert_eq!(gid, eid, "{query}: {got:?}");
            assert!((gs - es).abs() < 1e-12, "{query}: {gid} {gs} != {es}");
        }
    }
}

#[test]
fn best_window_preserves_short_text_and_first_tie() {
    assert_eq!(best_window("日本語", "日本", 1400), "日本語");
    assert_eq!(
        best_window(&"あ".repeat(1600), "z", 1400),
        format!("{}…", "あ".repeat(1400))
    );
}

#[cfg(feature = "build")]
mod aliases {
    use crate::build::*;
    use serde_json::json;

    #[test]
    fn alias_hash_input_matches_python_utf8_bytes() {
        let s = Section {
            id: "p.html#x".into(),
            heading: "見出し".into(),
            parts: vec!["一\n二".into(), "三".into()],
        };
        assert_eq!(
            section_hash_input("p.html", &s),
            "p.html\n見出し\n一\n二\n\n三".as_bytes()
        );
        // hashlib.sha256(that.encode()).hexdigest()[:16] (gen_aliases.py, 2026-12-20)
        assert_eq!(section_hash("p.html", &s), "dff2edb2b293bca1");
    }

    #[test]
    fn aliases_match_stale_missing_and_malformed() {
        let pages = vec![
            extract_page(
                "a.html",
                "<main class='content'><h1>画像</h1><h2 id='size'>拡大</h2><p>本文</p></main>",
            )
            .unwrap(),
        ];
        let mut sections = serde_json::Map::new();
        for s in &pages[0].sections {
            sections.insert(
                s.id.clone(),
                json!({"hash":section_hash("a.html", s),"aliases":["別名"]}),
            );
        }
        let source = |sections| {
            json!({"schema":1,"generator":{"model_id":"fixture","prompt_version":1},"sections":sections}).to_string()
        };
        let matched = match_aliases(&pages, &source(sections.clone())).unwrap();
        assert_eq!(matched.aliases.len(), pages[0].sections.len());
        assert_eq!((matched.stale, matched.missing), (0, 0));
        sections.get_mut("a.html#size").unwrap()["hash"] = json!("outdated");
        sections.remove("a.html#0");
        let matched = match_aliases(&pages, &source(sections)).unwrap();
        assert_eq!((matched.stale, matched.missing), (1, 1));
        assert!(matched.aliases.is_empty());
        for malformed in ["{", "{}", r#"{"schema":2,"generator":{},"sections":{}}"#] {
            assert!(match_aliases(&pages, malformed).is_err());
        }
    }

    #[test]
    fn exported_body_excludes_aliases() {
        let pages = vec![
            extract_page(
                "p.html",
                "<main class='content'><h1>題</h1><p>本文</p></main>",
            )
            .unwrap(),
        ];
        let value: serde_json::Value = serde_json::from_str(&export_json(&pages).unwrap()).unwrap();
        assert_eq!(
            value[0]["sections"][0]["text"],
            pages[0].sections[0].parts.join("\n\n")
        );
        assert!(value[0]["sections"][0].get("aliases").is_none());
    }
}
