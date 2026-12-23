//! Exceptions must have a current witness; stale exceptions fail the suite.
use super::probe::{EPSILON, Finding, Report};

pub(super) struct Exception {
    pub case: &'static str,
    pub rule: &'static str,
    pub component: &'static str,
    pub delta: [f32; 4],
    pub reason: &'static str,
}

pub(super) const KNOWN: &[Exception] = &[];
pub(super) const ALLOWED: &[Exception] = &[];

fn matches(e: &Exception, f: &Finding) -> bool {
    e.case == f.case
        && e.rule == f.rule
        && e.component == f.component
        && e.delta
            .iter()
            .zip(f.delta)
            .all(|(a, b)| (a - b).abs() <= EPSILON)
}

pub(super) fn finish(report: &Report, cases: &[&str]) {
    let mut unexpected = Report::default();
    for finding in &report.findings {
        if let Some(e) = KNOWN.iter().chain(ALLOWED).find(|e| matches(e, finding)) {
            eprintln!("known/allowed: {finding:?}: {}", e.reason);
        } else {
            unexpected.findings.push(finding.clone());
        }
    }
    for (kind, list) in [("KNOWN", KNOWN), ("ALLOWED", ALLOWED)] {
        eprintln!("{kind}: {} entries", list.len());
        for e in list.iter().filter(|e| cases.contains(&e.case)) {
            eprintln!(
                "{kind}: {} / {} / {} / {:?} / {}",
                e.case, e.rule, e.component, e.delta, e.reason
            );
            if !report.findings.iter().any(|f| matches(e, f)) {
                unexpected.issue(e.case, "all", "stale exception", e.component, 0, e.reason);
            }
        }
    }
    assert!(unexpected.findings.is_empty(), "\n{}", unexpected.table());
}
