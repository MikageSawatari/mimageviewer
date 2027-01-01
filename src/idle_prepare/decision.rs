//! Pure scheduling decision. All observations are supplied by the caller.

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub(crate) const CONDITION_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i64)]
pub(crate) enum Kind {
    Thumbnail = 1,
    AutoTag = 2,
    Caption = 3,
}

impl Kind {
    pub(crate) fn is_ai(self) -> bool {
        match self {
            Self::Thumbnail => false,
            Self::AutoTag | Self::Caption => true,
        }
    }
    pub(crate) const PRIORITY: &'static [Self] = &[Self::Thumbnail, Self::AutoTag, Self::Caption];
}

/// A small set of the currently supported kinds, independent of priority.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KindSet(u8);
impl KindSet {
    pub(crate) const fn empty() -> Self {
        Self(0)
    }
    pub(crate) const fn one(kind: Kind) -> Self {
        Self(1 << (kind as u8 - 1))
    }
    pub(crate) const fn all() -> Self {
        let mut set = Self(0);
        let mut i = 0;
        while i < Kind::PRIORITY.len() {
            set = set.union(Self::one(Kind::PRIORITY[i]));
            i += 1;
        }
        set
    }
    pub(crate) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub(crate) fn contains(self, kind: Kind) -> bool {
        self.0 & Self::one(kind).0 != 0
    }
    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub(crate) fn iter(self) -> impl Iterator<Item = Kind> {
        Kind::PRIORITY
            .iter()
            .copied()
            .filter(move |&kind| self.contains(kind))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreparationProblem {
    ModelMissing,
    GpuIneligible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AppReason {
    Playback,
    Slideshow,
    FileOperation,
    VisibleLoading,
    Transcription,
    LocalAi,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Database(String),
    Work(String),
}

impl Failure {
    pub(crate) fn log_word(&self) -> &'static str {
        match self {
            Self::Database(_) => "Database",
            Self::Work(_) => "Work",
        }
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Remaining {
    Yes,
    None,
    MissingDrive(PathBuf),
    Unavailable(PreparationProblem),
    Failed(Failure),
}

/// Supply kinds in priority order. A blocked kind does not block another kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KindState {
    pub(crate) kind: Kind,
    pub(crate) has_target: bool,
    pub(crate) remaining: Remaining,
}

/// Scheduling inputs. B2 supplies these from actual settings and App state;
/// the default value is a disabled core, not the product's settings defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Policy {
    pub(crate) enabled: bool,
    pub(crate) in_tray: bool,
    pub(crate) allow_in_tray: bool,
    pub(crate) allow_battery: bool,
    pub(crate) wait_for_gpu: bool,
    pub(crate) app_reasons: std::collections::BTreeSet<AppReason>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            in_tray: false,
            allow_in_tray: false,
            allow_battery: false,
            wait_for_gpu: true,
            app_reasons: std::collections::BTreeSet::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Power {
    Ac,
    Battery,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DriveProblem {
    LowSpace(PathBuf),
    Missing(PathBuf),
}

#[derive(Clone, Debug)]
pub(crate) struct Observation {
    /// Deadline derived from the newer of the two last-input times and the
    /// configured quiet period by the observation provider (B2).
    pub(crate) idle_until: Instant,
    pub(crate) power: Power,
    /// Either of the cache/data drives can block all kinds.
    pub(crate) drive_problem: Option<DriveProblem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WaitReason {
    Disabled,
    NoTarget,
    Held,
    App(AppReason),
    InTray,
    NotIdle,
    Battery,
    LowSpace(PathBuf),
    MissingDrive(PathBuf),
    SourceDriveMissing {
        kind: Kind,
        drive: PathBuf,
    },
    GpuMeasuring,
    GpuBusy,
    GpuMemory,
    GpuUnavailable,
    Unavailable {
        kind: Kind,
        reason: PreparationProblem,
    },
    NoRemaining,
    Failed {
        kind: Kind,
        failure: Failure,
    },
}

impl WaitReason {
    pub(crate) fn log_word(&self) -> &'static str {
        match self {
            Self::Disabled => "Disabled",
            Self::NoTarget => "NoTarget",
            Self::Held => "Held",
            Self::App(_) => "App",
            Self::InTray => "InTray",
            Self::NotIdle => "NotIdle",
            Self::Battery => "Battery",
            Self::LowSpace(_) => "LowSpace",
            Self::MissingDrive(_) => "MissingDrive",
            Self::SourceDriveMissing { .. } => "SourceDriveMissing",
            Self::GpuMeasuring => "GpuMeasuring",
            Self::GpuBusy => "GpuBusy",
            Self::GpuMemory => "GpuMemory",
            Self::GpuUnavailable => "GpuUnavailable",
            Self::Unavailable { .. } => "Unavailable",
            Self::NoRemaining => "NoRemaining",
            Self::Failed { .. } => "Failed",
        }
    }

    pub(crate) fn log_detail(&self) -> mimageviewer_safe_log::SafeText {
        match self {
            Self::App(reason) => crate::safe_format!("detail={reason:?}"),
            Self::SourceDriveMissing { kind, .. } => crate::safe_format!("kind={kind:?}"),
            Self::Unavailable { kind, reason } => {
                crate::safe_format!("kind={kind:?} detail={reason:?}")
            }
            Self::Failed { kind, failure } => {
                crate::safe_format!("kind={kind:?} detail={}", failure.log_word())
            }
            _ => crate::safe_format!(""),
        }
    }

    pub(crate) fn log_path(&self) -> Option<&std::path::Path> {
        match self {
            Self::LowSpace(path)
            | Self::MissingDrive(path)
            | Self::SourceDriveMissing { drive: path, .. } => Some(path.as_path()),
            _ => None,
        }
    }
}

#[cfg(test)]
#[test]
fn waiting_log_preserves_inner_reason_and_kind() {
    assert_eq!(
        WaitReason::App(AppReason::Playback).log_detail().as_str(),
        "detail=Playback"
    );
    assert_eq!(
        WaitReason::App(AppReason::Slideshow).log_detail().as_str(),
        "detail=Slideshow"
    );
    assert_eq!(
        WaitReason::Unavailable {
            kind: Kind::AutoTag,
            reason: PreparationProblem::ModelMissing
        }
        .log_detail()
        .as_str(),
        "kind=AutoTag detail=ModelMissing"
    );
    assert_eq!(
        WaitReason::Unavailable {
            kind: Kind::Caption,
            reason: PreparationProblem::GpuIneligible
        }
        .log_detail()
        .as_str(),
        "kind=Caption detail=GpuIneligible"
    );
    assert_eq!(
        WaitReason::Failed {
            kind: Kind::Caption,
            failure: Failure::Work("private cafe".into())
        }
        .log_detail()
        .as_str(),
        "kind=Caption detail=Work"
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Run(Kind),
    Wait {
        reason: WaitReason,
        until: Option<Instant>,
    },
}

pub(crate) fn decide(
    now: Instant,
    policy: &Policy,
    kinds: &[KindState],
    held: bool,
    observed: &Observation,
    preferred: Option<Kind>,
) -> Decision {
    let wait = |reason| Decision::Wait {
        reason,
        until: None,
    };
    let timed = |reason, until| Decision::Wait {
        reason,
        until: Some(until),
    };
    if !policy.enabled {
        return wait(WaitReason::Disabled);
    }
    let mut targets = kinds.iter().filter(|kind| kind.has_target).peekable();
    if targets.peek().is_none() {
        return wait(WaitReason::NoTarget);
    }
    let mut runnable = None;
    let mut missing = None;
    let mut failed = None;
    let mut unavailable = None;
    for target in targets {
        match &target.remaining {
            Remaining::Yes => {
                if preferred == Some(target.kind) {
                    runnable = Some(target.kind);
                } else {
                    runnable.get_or_insert(target.kind);
                }
            }
            Remaining::None => {}
            Remaining::MissingDrive(drive) => {
                missing.get_or_insert_with(|| WaitReason::SourceDriveMissing {
                    kind: target.kind,
                    drive: drive.clone(),
                });
            }
            Remaining::Unavailable(reason) => {
                unavailable.get_or_insert((target.kind, *reason));
            }
            Remaining::Failed(failure) => {
                failed.get_or_insert_with(|| WaitReason::Failed {
                    kind: target.kind,
                    failure: failure.clone(),
                });
            }
        }
    }
    if runnable.is_none() && missing.is_none() {
        return wait(
            failed
                .or_else(|| {
                    unavailable.map(|(kind, reason)| WaitReason::Unavailable { kind, reason })
                })
                .unwrap_or(WaitReason::NoRemaining),
        );
    }
    // Notification-only blockers take precedence over deadlines. In particular,
    // never arm a periodic timer while disabled, held, or out of work.
    if held {
        return wait(WaitReason::Held);
    }
    if let Some(reason) = policy.app_reasons.first() {
        return wait(WaitReason::App(*reason));
    }
    if policy.in_tray && !policy.allow_in_tray {
        return wait(WaitReason::InTray);
    }
    if now < observed.idle_until {
        return timed(WaitReason::NotIdle, observed.idle_until);
    }
    let next_check = now + CONDITION_INTERVAL;
    if observed.power == Power::Battery && !policy.allow_battery {
        return timed(WaitReason::Battery, next_check);
    }
    if let Some(problem) = &observed.drive_problem {
        let reason = match problem {
            DriveProblem::LowSpace(drive) => WaitReason::LowSpace(drive.clone()),
            DriveProblem::Missing(drive) => WaitReason::MissingDrive(drive.clone()),
        };
        return timed(reason, next_check);
    }
    if let Some(kind) = runnable {
        return Decision::Run(kind);
    }
    timed(
        missing.expect("remaining work is blocked by a missing drive"),
        next_check,
    )
}

/// Shared utilization wait and per-kind memory waits from a single sample.
#[derive(Clone, Debug, Default)]
pub(crate) struct GpuWait {
    pub(super) common: Option<(WaitReason, Instant)>,
    pub(super) bypass: KindSet,
    pub(super) memory: [Option<(WaitReason, Instant)>; Kind::PRIORITY.len()],
}
impl GpuWait {
    pub(super) fn wait_for_kind(&mut self, kind: Kind, reason: WaitReason, until: Instant) {
        self.memory[kind as usize - 1] = Some((reason, until));
    }

    pub(super) fn for_kind(&self, kind: Kind) -> Option<(WaitReason, Instant)> {
        if !kind.is_ai() || self.bypass.contains(kind) {
            return None;
        }
        self.memory[kind as usize - 1]
            .clone()
            .or_else(|| self.common.clone())
    }

    pub(super) fn active(&self, now: Instant) -> Self {
        Self {
            bypass: self.bypass,
            common: self.common.clone().filter(|(_, until)| now < *until),
            memory: self
                .memory
                .clone()
                .map(|wait| wait.filter(|(_, until)| now < *until)),
        }
    }
}

/// Select the first available kind in the same decision. A memory shortage
/// for one AI kind need not prevent another from running.
pub(super) fn apply_gpu(
    decision: Decision,
    kinds: &[KindState],
    gpu: &GpuWait,
    gated: KindSet,
) -> Decision {
    let wait_for = |kind| gated.contains(kind).then(|| gpu.for_kind(kind)).flatten();
    if let Decision::Run(kind) = decision
        && let Some((reason, until)) = wait_for(kind)
    {
        let mut wait = (reason, until);
        for item in kinds
            .iter()
            .filter(|item| item.has_target && item.remaining == Remaining::Yes)
        {
            match wait_for(item.kind) {
                None => return Decision::Run(item.kind),
                Some(other) if other.1 < wait.1 => wait = other,
                _ => {}
            }
        }
        Decision::Wait {
            reason: wait.0,
            until: Some(wait.1),
        }
    } else {
        decision
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_selection_skips_memory_blocked_kind_in_one_decision() {
        let now = Instant::now();
        let mut kinds = [
            KindState {
                kind: Kind::Thumbnail,
                has_target: true,
                remaining: Remaining::Yes,
            },
            KindState {
                kind: Kind::AutoTag,
                has_target: true,
                remaining: Remaining::Yes,
            },
        ];
        let mut gpu = GpuWait::default();
        gpu.wait_for_kind(
            Kind::AutoTag,
            WaitReason::GpuMemory,
            now + CONDITION_INTERVAL,
        );
        assert_eq!(
            apply_gpu(Decision::Run(Kind::AutoTag), &kinds, &gpu, KindSet::all()),
            Decision::Run(Kind::Thumbnail)
        );
        kinds[0].remaining = Remaining::None;
        assert_eq!(
            apply_gpu(Decision::Run(Kind::AutoTag), &kinds, &gpu, KindSet::all()),
            Decision::Wait {
                reason: WaitReason::GpuMemory,
                until: Some(now + CONDITION_INTERVAL)
            }
        );
    }

    struct Case {
        name: &'static str,
        policy: Policy,
        kind: KindState,
        held: bool,
        observation: Observation,
        expected: Decision,
    }

    #[test]
    fn reasons_and_deadlines() {
        let now = Instant::now();
        let idle_until = now + Duration::from_secs(17);
        let minute = now + CONDITION_INTERVAL;
        let drive = PathBuf::from("Q:/");
        let fail = Failure::Work("fictional decoder failure".into());
        let wait = |reason, until| Decision::Wait { reason, until };
        let base = || Case {
            name: "ready",
            policy: Policy {
                enabled: true,
                ..Policy::default()
            },
            kind: KindState {
                kind: Kind::Thumbnail,
                has_target: true,
                remaining: Remaining::Yes,
            },
            held: false,
            observation: Observation {
                idle_until: now,
                power: Power::Ac,
                drive_problem: None,
            },
            expected: Decision::Run(Kind::Thumbnail),
        };
        let case = |name, expected, change: fn(&mut Case)| {
            let mut case = base();
            case.name = name;
            case.expected = expected;
            change(&mut case);
            case
        };
        let mut cases = vec![
            base(),
            case("disabled", wait(WaitReason::Disabled, None), |c| {
                c.policy.enabled = false
            }),
            case("no target", wait(WaitReason::NoTarget, None), |c| {
                c.kind.has_target = false
            }),
            case("held", wait(WaitReason::Held, None), |c| c.held = true),
            case("tray", wait(WaitReason::InTray, None), |c| {
                c.policy.in_tray = true
            }),
            case("tray allowed", Decision::Run(Kind::Thumbnail), |c| {
                c.policy.in_tray = true;
                c.policy.allow_in_tray = true;
            }),
            case("battery", wait(WaitReason::Battery, Some(minute)), |c| {
                c.observation.power = Power::Battery
            }),
            case("battery allowed", Decision::Run(Kind::Thumbnail), |c| {
                c.observation.power = Power::Battery;
                c.policy.allow_battery = true;
            }),
            case("unknown power", Decision::Run(Kind::Thumbnail), |c| {
                c.observation.power = Power::Unknown
            }),
            case("exhausted", wait(WaitReason::NoRemaining, None), |c| {
                c.kind.remaining = Remaining::None
            }),
            case("held and battery", wait(WaitReason::Held, None), |c| {
                c.held = true;
                c.observation.power = Power::Battery;
            }),
            case("tray and battery", wait(WaitReason::InTray, None), |c| {
                c.policy.in_tray = true;
                c.observation.power = Power::Battery;
            }),
            case(
                "exhausted and battery",
                wait(WaitReason::NoRemaining, None),
                |c| {
                    c.kind.remaining = Remaining::None;
                    c.observation.power = Power::Battery;
                },
            ),
        ];
        for reason in [
            AppReason::Playback,
            AppReason::Slideshow,
            AppReason::FileOperation,
            AppReason::VisibleLoading,
            AppReason::Transcription,
            AppReason::LocalAi,
        ] {
            let mut c = base();
            c.name = "App reason";
            c.policy.app_reasons.insert(reason);
            c.expected = wait(WaitReason::App(reason), None);
            cases.push(c);
        }
        let mut c = base();
        c.name = "idle time";
        c.observation.idle_until = idle_until;
        c.expected = wait(WaitReason::NotIdle, Some(idle_until));
        cases.push(c);
        let mut c = base();
        c.name = "idle time and battery";
        c.observation.idle_until = idle_until;
        c.observation.power = Power::Battery;
        c.expected = wait(WaitReason::NotIdle, Some(idle_until));
        cases.push(c);
        let mut c = base();
        c.name = "App reason and idle time and battery";
        c.policy.app_reasons.insert(AppReason::Playback);
        c.observation.idle_until = idle_until;
        c.observation.power = Power::Battery;
        c.expected = wait(WaitReason::App(AppReason::Playback), None);
        cases.push(c);
        for (name, problem, reason) in [
            (
                "low space",
                DriveProblem::LowSpace(drive.clone()),
                WaitReason::LowSpace(drive.clone()),
            ),
            (
                "missing destination drive",
                DriveProblem::Missing(drive.clone()),
                WaitReason::MissingDrive(drive.clone()),
            ),
        ] {
            let mut c = base();
            c.name = name;
            c.observation.drive_problem = Some(problem);
            c.expected = wait(reason, Some(minute));
            cases.push(c);
        }
        let mut c = base();
        c.name = "missing source drive";
        c.kind.remaining = Remaining::MissingDrive(drive.clone());
        c.expected = wait(
            WaitReason::SourceDriveMissing {
                kind: Kind::Thumbnail,
                drive,
            },
            Some(minute),
        );
        cases.push(c);
        let mut c = base();
        c.name = "failed and battery";
        c.kind.remaining = Remaining::Failed(fail.clone());
        c.observation.power = Power::Battery;
        c.expected = wait(
            WaitReason::Failed {
                kind: Kind::Thumbnail,
                failure: fail,
            },
            None,
        );
        cases.push(c);
        for c in cases {
            assert_eq!(
                decide(now, &c.policy, &[c.kind], c.held, &c.observation, None),
                c.expected,
                "{}",
                c.name
            );
        }
    }
}
