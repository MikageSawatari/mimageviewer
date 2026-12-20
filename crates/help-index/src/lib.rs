//! Shared static manual and CPU-only retrieval. HTML parsing is build-only.
use std::collections::{BTreeMap, BTreeSet};

#[cfg(feature = "build")]
pub mod build;

#[derive(Debug)]
pub struct HelpPage {
    pub id: &'static str,
    pub title: &'static str,
    pub sections: &'static [HelpSection],
}

#[derive(Debug)]
pub struct HelpSection {
    pub id: &'static str,
    pub heading: &'static str,
    pub parts: &'static [&'static str],
    pub aliases: &'static [&'static str],
}

#[derive(Clone, Copy, Debug)]
pub struct SectionRef {
    pub page: &'static HelpPage,
    pub section: &'static HelpSection,
    pub score: f64,
}

/// Exactly the punctuation/run and ASCII-word rules of helpsearch.py::tokens.
pub fn tokens(text: &str) -> Vec<String> {
    const PUNCT: &str = "、。・「」『』（）()［］[]【】｛｝{}〈〉《》！？!?：:；;，,．.／/＼\\|｜〜~ー－-=＝+＋*＊…　 \t\n\r\"'`";
    let lower = text.to_lowercase();
    let chars: Vec<_> = lower.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_lowercase() || chars[i].is_ascii_digit() {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_lowercase()
                    || chars[i].is_ascii_digit()
                    || ".+#_-".contains(chars[i]))
            {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    let mut run = Vec::new();
    for ch in chars.into_iter().chain(std::iter::once(' ')) {
        if ch.is_ascii() || PUNCT.contains(ch) {
            if run.len() == 1 {
                out.push(run.iter().collect());
            } else {
                out.extend(run.windows(2).map(|pair| pair.iter().collect()));
            }
            run.clear();
        } else {
            run.push(ch);
        }
    }
    out
}

pub struct Bm25Index {
    documents: Vec<Document>,
    idf: BTreeMap<String, f64>,
    average: f64,
}

struct Document {
    page: &'static HelpPage,
    section: &'static HelpSection,
    tf: BTreeMap<String, usize>,
    len: usize,
}

impl Bm25Index {
    /// Product alias weight is eight; keep the alternative for evaluation fixtures.
    pub fn build(pages: &'static [HelpPage]) -> Self {
        Self::build_with_alias_weight(pages, 8)
    }

    pub fn build_with_alias_weight(pages: &'static [HelpPage], alias_weight: usize) -> Self {
        let mut documents = Vec::new();
        let mut df = BTreeMap::<String, usize>::new();
        for page in pages {
            for section in page.sections {
                let mut tf = BTreeMap::new();
                for (text, weight) in [
                    (section.heading.to_owned(), 3),
                    (page.title.to_owned(), 2),
                    (section.parts.join("\n\n"), 1),
                    (section.aliases.join(" "), alias_weight),
                ] {
                    for token in tokens(&text) {
                        *tf.entry(token).or_insert(0) += weight;
                    }
                }
                tf.retain(|_, count| *count > 0);
                for token in tf.keys() {
                    *df.entry(token.clone()).or_default() += 1;
                }
                let len = tf.values().sum();
                documents.push(Document {
                    page,
                    section,
                    tf,
                    len,
                });
            }
        }
        let n = documents.len() as f64;
        let average = if n == 0.0 {
            0.0
        } else {
            documents.iter().map(|d| d.len).sum::<usize>() as f64 / n
        };
        let idf = df
            .into_iter()
            .map(|(t, d)| (t, (1.0 + (n - d as f64 + 0.5) / (d as f64 + 0.5)).ln()))
            .collect();
        Self {
            documents,
            idf,
            average,
        }
    }

    /// Extra terms are separate so stage B can add them without repeating the question.
    pub fn search(
        &self,
        query: &str,
        extra_terms: &[String],
        extra_weight: usize,
    ) -> Vec<SectionRef> {
        let mut q = BTreeMap::<String, usize>::new();
        for token in tokens(query) {
            *q.entry(token).or_default() += 1;
        }
        for term in extra_terms {
            for token in tokens(term) {
                *q.entry(token).or_default() += extra_weight;
            }
        }
        let mut hits = Vec::new();
        if self.average == 0.0 {
            return hits;
        }
        for d in &self.documents {
            let norm = 1.2 * (1.0 - 0.75 + 0.75 * d.len as f64 / self.average);
            let mut score = 0.0;
            for (t, count) in &q {
                if let Some(&f) = d.tf.get(t) {
                    let f = f as f64;
                    score += *count as f64 * self.idf[t] * f * 2.2 / (f + norm);
                }
            }
            if score > 0.0 {
                hits.push(SectionRef {
                    page: d.page,
                    section: d.section,
                    score,
                });
            }
        }
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.section.id.cmp(b.section.id))
        });
        hits
    }
}

pub fn best_window(text: &str, query: &str, width: usize) -> String {
    let chars: Vec<_> = text.chars().collect();
    if chars.len() <= width {
        return text.to_owned();
    }
    let q: BTreeSet<_> = tokens(query).into_iter().collect();
    let mut best = None;
    for start in (0..chars.len() - width + 200).step_by(200) {
        let window: String = chars[start.min(chars.len())..(start + width).min(chars.len())]
            .iter()
            .collect();
        let count = tokens(&window).iter().filter(|t| q.contains(*t)).count();
        if best.is_none_or(|(n, _)| count > n) {
            best = Some((count, start));
        }
    }
    let start = best.unwrap().1;
    let mut result = String::new();
    if start > 0 {
        result.push('…');
    }
    result.extend(&chars[start.min(chars.len())..(start + width).min(chars.len())]);
    if start + width < chars.len() {
        result.push('…');
    }
    result
}

#[cfg(test)]
mod tests;
