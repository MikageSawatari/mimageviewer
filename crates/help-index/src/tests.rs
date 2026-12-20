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
    let index = Bm25Index::build(FIXTURE);
    assert!(index.search("", &[], 1).is_empty());
    assert!(index.search("ZZZ", &[], 1).is_empty());
    assert_eq!(index.search("video", &[], 1)[0].section.id, "b.html#play");
    assert_eq!(
        index.search("読めない", &[], 1)[0].section.id,
        "a.html#size"
    );
}

#[test]
#[ignore = "TODO(ClaudeCode): fill from helpsearch.py"]
fn bm25_python_fixture_scores_and_ranks() {
    // Fixture is FIXTURE above. Export it as [{id,title,sections:[{id,heading,text}]}],
    // text=parts.join("\n\n"). Then in scripts/help-llm-eval:
    // Bigram(index, aliases={"a.html#size":{"aliases":["小さくて読めない"]},
    // "b.html#play":{"aliases":["動画を止める"]}}, alias_weight=8).scores(query)
    // for query in ["画像", "読めない", "video", "動画を止める"].
    // TODO(ClaudeCode): fill from helpsearch.py (ids AND f64 scores; tolerance 1e-12).
    let _ = Bm25Index::build(FIXTURE);
    panic!("TODO(ClaudeCode): fill from helpsearch.py");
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
