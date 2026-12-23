//! Exceptions must have a current witness; stale exceptions fail the suite.
use super::probe::{Finding, Report};

pub(super) struct Exception {
    pub case: &'static str,
    pub rule: &'static str,
    pub component: &'static str,
    pub screen: Option<&'static str>,
    pub amount: &'static str,
    pub operation: &'static str,
    pub backlog: &'static str,
    pub reason: &'static str,
}

pub(super) const KNOWN: &[Exception] = &[
    Exception {
        case: "file_organize",
        rule: "3",
        component: "DisclosureTriangle:対象の一覧#0",
        screen: None,
        amount: "1600x900@1: dy -14",
        operation: "click DisclosureTriangle:対象の一覧#0",
        backlog: "§1.1249 (利用者の判断待ち)",
        reason: "押した部品そのものが動く",
    },
    Exception {
        case: "folder_targets",
        rule: "4",
        component: "window",
        screen: None,
        amount: "1600x900@1: dy -31 dh +63",
        operation: "phase Confirm",
        backlog: "§1.1249 (利用者の判断待ち)",
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "window",
        screen: None,
        amount: "1600x900@1: dy +21 dh -42 (設定→結果の既測定値。Running経由は再実行で確認)",
        operation: "phase synthetic export result",
        backlog: "§1.1249 (利用者の判断待ち)",
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "folder_targets",
        rule: "4",
        component: "row: 中止 -> タグを付ける",
        screen: None,
        amount: "実行して記入",
        operation: "phase Confirm",
        backlog: "§1.1249 (利用者の判断待ち)",
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "row: エクスポート -> キャンセル",
        screen: None,
        amount: "実行して記入",
        operation: "phase synthetic export running",
        backlog: "§1.1249 (利用者の判断待ち)",
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "row: キャンセル -> 閉じる",
        screen: None,
        amount: "実行して記入",
        operation: "phase synthetic export result",
        backlog: "§1.1249 (利用者の判断待ち)",
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
    Exception {
        case: "metadata_transfer",
        rule: "4",
        component: "row: エクスポート -> 閉じる",
        screen: None,
        amount: "実行して記入",
        operation: "phase synthetic export result",
        backlog: "§1.1249 (利用者の判断待ち)",
        reason: "状態の切り替えで中央の窓の高さが変わる。押した部品は動かない",
    },
];
pub(super) const ALLOWED: &[Exception] = &[];

pub(super) fn matches(e: &Exception, f: &Finding) -> bool {
    e.case == f.case
        && e.rule == f.rule
        && (e.component == "*" || e.component == f.component)
        && e.screen.is_none_or(|screen| screen == f.screen)
}

pub(super) fn classify(
    report: &Report,
    cases: &[&str],
    known: &[Exception],
    allowed: &[Exception],
) -> Report {
    let mut unexpected = Report::default();
    let mut expected = Report::default();
    for e in allowed.iter().filter(|e| e.component == "*") {
        unexpected.issue(
            e.case,
            "all",
            "invalid exception",
            "ALLOWED wildcard",
            0,
            e.reason,
        );
    }
    for finding in &report.findings {
        if known
            .iter()
            .chain(allowed.iter().filter(|e| e.component != "*"))
            .any(|e| matches(e, finding))
        {
            expected.findings.push(finding.clone());
        } else {
            unexpected.findings.push(finding.clone());
        }
    }
    if !expected.findings.is_empty() {
        eprintln!("known/allowed:\n{}", expected.table());
    }
    for (kind, list) in [("KNOWN", known), ("ALLOWED", allowed)] {
        eprintln!("{kind}: {} entries", list.len());
        for e in list.iter().filter(|e| cases.contains(&e.case)) {
            eprintln!(
                "{kind}: {} / {} / {} / screen={:?} / amount={} / operation={} / backlog={} / {}",
                e.case, e.rule, e.component, e.screen, e.amount, e.operation, e.backlog, e.reason
            );
            if !report.findings.iter().any(|f| matches(e, f)) {
                unexpected.issue(e.case, "all", "stale exception", e.component, 0, e.reason);
            }
        }
    }
    unexpected
}

pub(super) fn finish(report: &Report, cases: &[&str]) {
    let unexpected = classify(report, cases, KNOWN, ALLOWED);
    assert!(unexpected.findings.is_empty(), "\n{}", unexpected.table());
}
