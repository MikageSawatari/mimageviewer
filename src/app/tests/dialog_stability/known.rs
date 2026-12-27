//! Exceptions must have a current witness; stale exceptions fail the suite.
use super::probe::{Finding, FindingKind, Report};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub(super) struct Limit {
    pub position: f32,
    pub size: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Exception {
    pub kind: FindingKind,
    pub case: &'static str,
    pub rule: &'static str,
    pub component: &'static str,
    pub screen: Option<&'static str>,
    pub limit: Limit,
    pub amount: &'static str,
    pub operation: &'static str,
    pub backlog: &'static str,
    pub opening_growth: Option<f32>,
    pub reason: &'static str,
}

const fn annotation_hover(component: &'static str, position: f32, size: f32) -> Exception {
    Exception {
        kind: FindingKind::Compare,
        case: "text_add_annotation",
        rule: "2",
        component,
        screen: None,
        limit: Limit { position, size },
        amount: "メイン PC の出力 (af1ae8744 の代表 113 件): 赤 dh -2; 線太さの行 dy -2; 下のボタン dy -1; 窓 dh -1。両画面で同じ",
        operation: "hover Button:赤#0 (the selected color)",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "ui_text.rs:1933-1937 overrides the selected button's stroke after the default style compensated its hover stroke.",
    }
}

const fn animated_opening(
    case: &'static str,
    screen: &'static str,
    component: &'static str,
    size: f32,
) -> Exception {
    Exception {
        kind: FindingKind::Compare,
        case,
        rule: "animated-opening",
        component,
        screen: Some(screen),
        limit: Limit {
            position: 0.0,
            size,
        },
        amount: "w1.log: positive settled width difference, per screen/start",
        operation: "animated opening only",
        backlog: "§1.1277",
        opening_growth: None,
        reason: "§1.1277",
    }
}

// A screen=None limit is the larger absolute delta across the two screens.
pub(super) const KNOWN: &[Exception] = &[
    animated_opening(
        "agent_integration",
        "1600x900@1",
        "window width start=0",
        2.0,
    ),
    animated_opening(
        "agent_integration",
        "1600x900@1",
        "window width start=3",
        0.4688,
    ),
    animated_opening(
        "agent_integration",
        "1093x614@1.5",
        "window width start=0",
        0.1875,
    ),
    {
        let mut entry = annotation_hover("window height return from Button:赤#0", 0.0, 1.0);
        entry.rule = "settled-size";
        entry.amount = "all5.log: 両画面 dh +1.0";
        entry.operation = "pointer leaves Button:赤#0";
        entry
    },
    Exception {
        kind: FindingKind::Compare,
        case: "about",
        rule: "3-window-x",
        component: "window right edge",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 0.625,
            size: 0.0,
        },
        amount: "メイン PC の出力 (ce860fa01 の 429 件): 1093x614@1.5 [+0.625,0,0,0]、最初のフレーム 573、13 フレーム",
        operation: "click DirectML ライセンス 全文",
        backlog: "§1.1277",
        opening_growth: None,
        reason: "ライセンスの全文を開くと窓の右端が 698.4 から 699.0 へ広がり、閉じても戻らない。1600x900@1 では動かない。中身の幅が 1/1.5 の丸めで窓を押し広げる疑いだが、原因の行は未特定。窓の左右の端を見る決まりを足して見つかった。",
    },
    // pages.rs:12036-12043 uses a natural-width DragValue before the unit.
    // Percent uses one decimal (80.0), pixels zero (80); DragValue's text Button
    // (vendor/egui/src/widgets/drag_value.rs:524-529,611-625) becomes narrower.
    // The unbounded preferences branch and decimal switch originated in
    // 4b8fe1c07 (4.5.0, 2026-10-09); db47fecb95 extracted the shared helper.
    // The exact 1.03125 amount is witnessed by 355bc33b0, not an old-version run.
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode",
        rule: "3",
        component: "ComboBox:幅 / 単位#0",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 366, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode",
        rule: "3",
        component: "ComboBox:高さ / 単位#0",
        screen: Some("1600x900@1"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 546, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode_small",
        rule: "3",
        component: "ComboBox:幅 / 単位#0",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 366, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_spread_mode_small",
        rule: "3",
        component: "ComboBox:高さ / 単位#0",
        screen: Some("1093x614@1.5"),
        limit: Limit {
            position: 1.03125,
            size: 0.0,
        },
        amount: "メイン PC の出力 (355bc33b0 の235件): both screens [-1.03125,0,0,0], first frame 546, 24 affected frames",
        operation: "select px / return ％",
        backlog: "§1.1249 (利用者の判断待ち)",
        opening_growth: None,
        reason: "pages.rs:12036-12043 changes the preceding natural-width numeric field from 80.0 to 80; its text-sized DragValue Button shifts the separate unit combo. Layout introduced in 4b8fe1c07 (v4.5.0, 2026-10-09), extracted by db47fecb95.",
    },
    // Hovering the selected palette button shrinks it by 2pt, so every later row and the window move.
    annotation_hover("window", 0.0, 1.0),
    annotation_hover("GenericContainer:#0", 0.0, 1.0),
    annotation_hover("GenericContainer:#1", 0.0, 1.0),
    annotation_hover("GenericContainer:#2", 0.0, 1.0),
    annotation_hover("GenericContainer:#5", 0.0, 1.0),
    annotation_hover("GenericContainer:#6", 0.0, 1.0),
    annotation_hover("Button:キャンセル#0", 1.0, 0.0),
    annotation_hover("Button:ピンク#0", 1.0, 0.0),
    annotation_hover("Button:太#0", 2.0, 0.0),
    annotation_hover("Button:極太#0", 2.0, 0.0),
    annotation_hover("Button:標準#0", 2.0, 0.0),
    annotation_hover("Button:橙#0", 1.0, 0.0),
    annotation_hover("Button:細#0", 2.0, 0.0),
    annotation_hover("Button:緑#0", 1.0, 0.0),
    annotation_hover("Button:赤#0", 0.0, 2.0),
    annotation_hover("Button:追加#0", 1.0, 0.0),
    annotation_hover("Button:青#0", 1.0, 0.0),
    annotation_hover("Button:黄#0", 1.0, 0.0),
    annotation_hover("ColorWell:Color#0", 2.0, 0.0),
    annotation_hover("GenericContainer:#10", 2.0, 0.0),
    annotation_hover("GenericContainer:#11", 2.0, 0.0),
    annotation_hover("GenericContainer:#12", 2.0, 0.0),
    annotation_hover("GenericContainer:#13", 1.0, 0.0),
    annotation_hover("GenericContainer:#14", 1.0, 0.0),
    annotation_hover("GenericContainer:#15", 1.0, 0.0),
    annotation_hover("GenericContainer:#16", 0.0, 1.0),
    annotation_hover("GenericContainer:#17", 0.0, 1.0),
    annotation_hover("GenericContainer:#9", 0.0, 2.0),
    annotation_hover("Label:(3.0 px)#0", 2.0, 0.0),
    annotation_hover("Label:カスタム:#0", 2.0, 0.0),
    annotation_hover("Label:線太さ#0", 2.0, 0.0),
    annotation_hover("Window:注釈を追加#0", 0.0, 1.0),
    // preferences/pages.rs:1240-1270: Single removes the first-column threshold label.
    Exception {
        kind: FindingKind::Compare,
        case: "preferences_external_tools",
        rule: "3",
        component: "ComboBox:複数選択#0",
        screen: None,
        limit: Limit {
            position: 0.875,
            size: 9.40625,
        },
        amount: "サブ PC の出力 t1249h: dx -0.875, dw -9.40625 on both screens",
        operation: "click Button:1 件#0",
        backlog: "§1.1249",
        opening_growth: None,
        reason: "Removing the threshold label changes the Grid first-column width and shifts the selector left.",
    },
];
pub(super) const ALLOWED: &[Exception] = &[];

fn same_identity(e: &Exception, f: &Finding) -> bool {
    e.case == f.case
        && e.kind == f.kind
        && e.rule == f.rule
        && (e.component == "*" || e.component == f.component)
        && e.screen.is_none_or(|screen| screen == f.screen)
}

pub(super) fn matches(e: &Exception, f: &Finding) -> bool {
    same_identity(e, f) && within_limit(e, f)
}

pub(super) fn within_limit(e: &Exception, f: &Finding) -> bool {
    if f.rule == "animated-opening" {
        return f.delta[0] == 0.0
            && f.delta[1] == 0.0
            && f.delta[3] == 0.0
            && e.limit.size.is_finite()
            && e.limit.size >= 0.0
            && f.delta[2].is_finite()
            && f.delta[2] > 0.0
            && f.delta[2] <= e.limit.size + super::settled_size::SETTLED_SIZE_EPSILON;
    }
    let tolerance = if f.rule == "settled-size" {
        0.0
    } else {
        super::probe::EPSILON
    };
    let bound = |values: &[f32], limit: f32| {
        limit.is_finite()
            && limit >= 0.0
            && values
                .iter()
                .all(|value| value.is_finite() && value.abs() <= limit + tolerance)
    };
    bound(&f.delta[..2], e.limit.position) && bound(&f.delta[2..], e.limit.size)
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
                "{kind}: {} / {} / {} / finding_kind={:?} / screen={:?} / amount={} / limit={:?} / operation={} / backlog={} / {}",
                e.case,
                e.rule,
                e.component,
                e.kind,
                e.screen,
                e.amount,
                e.limit,
                e.operation,
                e.backlog,
                e.reason
            );
            if !report.findings.iter().any(|f| same_identity(e, f)) {
                unexpected.issue(e.case, "all", "stale exception", e.component, 0, e.reason);
            }
        }
    }
    // The compact table shows only the first few parts. Print the signed peak per
    // axis for every remaining identity.
    let mut peaks = BTreeMap::<_, [f32; 4]>::new();
    for finding in &unexpected.findings {
        let peak = peaks
            .entry((
                &finding.case,
                &finding.screen,
                &finding.rule,
                &finding.component,
                finding.kind,
            ))
            .or_insert([0.0; 4]);
        for (previous, current) in peak.iter_mut().zip(finding.delta) {
            if !current.is_finite() || current.abs() > previous.abs() {
                *previous = current;
            }
        }
    }
    for ((case, screen, rule, component, kind), delta) in peaks {
        eprintln!(
            "unregistered-peak case={case} screen={screen} rule={rule} component={component} kind={kind:?} delta={delta:?}"
        );
    }
    // Keep compact tables while exposing every omitted identity for the next run.
    let mut names = BTreeMap::<_, BTreeSet<_>>::new();
    for finding in &unexpected.findings {
        names
            .entry((&finding.case, &finding.screen, &finding.rule))
            .or_default()
            .insert(&finding.component);
    }
    for ((case, screen, rule), components) in names {
        eprintln!(
            "unregistered-components case={case} screen={screen} rule={rule} components={components:?}"
        );
    }
    unexpected
}

pub(super) fn finish(report: &Report, cases: &[&str]) {
    // Opening audits own their scoped stale checks; ordinary interactions cannot witness these marks.
    let known: Vec<_> = KNOWN
        .iter()
        .filter(|e| e.rule != "animated-opening")
        .copied()
        .collect();
    let unexpected = classify(report, cases, &known, ALLOWED);
    assert!(unexpected.findings.is_empty(), "\n{}", unexpected.table());
}

pub(super) fn classify_openings(report: &Report, scopes: &[(&str, String, usize)]) -> Report {
    let known: Vec<_> = KNOWN
        .iter()
        .filter(|e| {
            e.rule == "animated-opening"
                && scopes.iter().any(|(case, screen, start)| {
                    e.case == *case
                        && e.screen == Some(screen.as_str())
                        && e.component == format!("window width start={start}")
                })
        })
        .copied()
        .collect();
    let cases: Vec<_> = scopes.iter().map(|(case, _, _)| *case).collect();
    classify(report, &cases, &known, &[])
}
