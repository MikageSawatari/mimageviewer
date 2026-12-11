//! Observations only: toast adoption, window mutations, and existing pump sampling edges.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, GetWindowRgn, NULLREGION, RGN_DIFF,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetForegroundWindow, IsWindowVisible};

use super::super::native_presenter::NativeOverlayToastDiagnostic;

// EnumWindows scales with the number of top-level windows. Keep periodic OS queries
// off the input pump's 8ms cadence; event-boundary observations remain immediate.
const PERIODIC_TOAST_OBSERVATION_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct PeriodicToastObservation {
    last: Option<Instant>,
}

impl PeriodicToastObservation {
    pub(super) fn take_if_due(&mut self, now: Instant) -> bool {
        if self.last.is_some_and(|last| {
            now.saturating_duration_since(last) < PERIODIC_TOAST_OBSERVATION_INTERVAL
        }) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HudToastObservationStage {
    Activation,
    Replacement,
    FirstRectAdopted,
    AfterPresenterRaise,
    Deactivation,
    RegionChange,
    WindowChange,
}

impl HudToastObservationStage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Activation => "hud_activation",
            Self::Replacement => "hud_toast_replaced",
            Self::FirstRectAdopted => "hud_first_rect_adopted",
            Self::AfterPresenterRaise => "hud_after_presenter_raise",
            Self::Deactivation => "hud_deactivation",
            Self::RegionChange => "hud_region_change",
            Self::WindowChange => "hud_window_change",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastRegionPublication {
    NotPublished,
    NoHud,
    Applied,
    Unchanged,
    Failed,
    NoWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastRegionRequestReason {
    RenderSnapshot,
    ForegroundSuppressed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ToastRegionUpdate {
    pub(crate) publication: ToastRegionPublication,
    pub(crate) reason: ToastRegionRequestReason,
    pub(crate) empty: bool,
}

impl ToastRegionUpdate {
    fn stable_key(mut self) -> Self {
        // Successful apply followed by the hash-skip path is the same state.
        if self.publication == ToastRegionPublication::Unchanged {
            self.publication = ToastRegionPublication::Applied;
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HudToastObservationBoundary {
    VisualApplied,
    PresenterRaise,
    VisibilityApplied,
    PumpObservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HudToastObservationReason {
    VisualAdopted {
        first_rect_adopted: bool,
    },
    VisualDeactivated,
    PresenterRaised,
    RegionApplication(ToastRegionUpdate),
    WindowStateChanged {
        boundary: HudToastObservationBoundary,
        visibility: bool,
        region: bool,
        z_order: bool,
        foreground: bool,
    },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct HudToastObservation {
    pub(super) stage: HudToastObservationStage,
    pub(super) reason: HudToastObservationReason,
    pub(super) toast: Option<NativeOverlayToastDiagnostic>,
}

#[derive(Default)]
pub(super) enum HudToastObserver {
    #[default]
    Inactive,
    Active {
        adopted: Option<NativeOverlayToastDiagnostic>,
        first_rect: Option<[i32; 4]>,
        region_update: Option<ToastRegionUpdate>,
        windows: Option<HudToastWindowSample>,
    },
}

impl HudToastObserver {
    pub(super) fn is_active(&self) -> bool {
        matches!(self, Self::Active { .. })
    }

    pub(super) fn toast(&self) -> Option<NativeOverlayToastDiagnostic> {
        match self {
            Self::Inactive => None,
            Self::Active { adopted, .. } => *adopted,
        }
    }

    pub(super) fn adopt(
        &mut self,
        active: bool,
        toast: Option<NativeOverlayToastDiagnostic>,
    ) -> Option<HudToastObservation> {
        if !active {
            let previous = std::mem::take(self);
            return previous.is_active().then(|| HudToastObservation {
                stage: HudToastObservationStage::Deactivation,
                reason: HudToastObservationReason::VisualDeactivated,
                toast: previous.toast(),
            });
        }
        let changed_id = self.toast().map(|value| value.id) != toast.map(|value| value.id);
        if !self.is_active() || changed_id {
            let stage = if self.is_active() {
                HudToastObservationStage::Replacement
            } else {
                HudToastObservationStage::Activation
            };
            let first_rect = toast.and_then(|value| value.rect_px);
            *self = Self::Active {
                adopted: toast,
                first_rect,
                region_update: None,
                windows: None,
            };
            return Some(HudToastObservation {
                stage,
                reason: HudToastObservationReason::VisualAdopted {
                    first_rect_adopted: first_rect.is_some(),
                },
                toast,
            });
        }
        let Self::Active {
            adopted,
            first_rect,
            ..
        } = self
        else {
            unreachable!();
        };
        *adopted = toast;
        if first_rect.is_none()
            && let Some(rect) = toast.and_then(|value| value.rect_px)
        {
            *first_rect = Some(rect);
            return Some(HudToastObservation {
                stage: HudToastObservationStage::FirstRectAdopted,
                reason: HudToastObservationReason::VisualAdopted {
                    first_rect_adopted: true,
                },
                toast,
            });
        }
        None
    }

    pub(super) fn after_presenter_raise(&self) -> Option<HudToastObservation> {
        self.is_active().then(|| HudToastObservation {
            stage: HudToastObservationStage::AfterPresenterRaise,
            reason: HudToastObservationReason::PresenterRaised,
            // Deliberately the last adopted visual, never a render-thread receipt.
            toast: self.toast(),
        })
    }

    pub(super) fn region_applied(
        &mut self,
        update: ToastRegionUpdate,
    ) -> Option<HudToastObservation> {
        let Self::Active {
            adopted,
            region_update,
            ..
        } = self
        else {
            return None;
        };
        let key = update.stable_key();
        let previous = region_update.replace(key);
        let abnormal = key.empty || !matches!(key.publication, ToastRegionPublication::Applied);
        (previous != Some(key) && (previous.is_some() || abnormal)).then(|| HudToastObservation {
            stage: HudToastObservationStage::RegionChange,
            reason: HudToastObservationReason::RegionApplication(update),
            toast: *adopted,
        })
    }

    pub(super) fn observe_windows(
        &mut self,
        sample: HudToastWindowSample,
        boundary: HudToastObservationBoundary,
    ) -> Option<HudToastObservation> {
        let Self::Active {
            adopted, windows, ..
        } = self
        else {
            return None;
        };
        let previous = windows.replace(sample)?;
        (previous != sample).then(|| HudToastObservation {
            stage: HudToastObservationStage::WindowChange,
            reason: HudToastObservationReason::WindowStateChanged {
                boundary,
                visibility: previous.visibility != sample.visibility,
                region: previous.region != sample.region,
                z_order: previous.z_order != sample.z_order,
                foreground: previous.foreground != sample.foreground
                    || previous.foreground_hwnd != sample.foreground_hwnd,
            },
            toast: *adopted,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HudVisibility {
    NoHud,
    Visible,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppliedToastRegion {
    NoHud,
    NoToastRect,
    Empty,
    ContainsToast,
    ExcludesToast,
    QueryFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HudZOrder {
    NoHud,
    AbovePresenter,
    BelowPresenter,
    QueryFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToastForeground {
    Main,
    Presenter,
    Hud,
    External,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HudToastWindowSample {
    visibility: HudVisibility,
    region: AppliedToastRegion,
    z_order: HudZOrder,
    foreground: ToastForeground,
    foreground_hwnd: usize,
}

fn classify_foreground(
    foreground: HWND,
    presenter: HWND,
    hud: HWND,
    main: HWND,
) -> ToastForeground {
    if foreground.0.is_null() {
        ToastForeground::None
    } else if foreground == presenter {
        ToastForeground::Presenter
    } else if foreground == hud {
        ToastForeground::Hud
    } else if foreground == main {
        ToastForeground::Main
    } else {
        // Other windows in this process (including VST editors) are not these HWNDs.
        ToastForeground::External
    }
}

fn applied_toast_region(hud: HWND, rect: Option<[i32; 4]>) -> AppliedToastRegion {
    if hud.0.is_null() {
        return AppliedToastRegion::NoHud;
    }
    unsafe {
        let applied = CreateRectRgn(0, 0, 0, 0);
        if applied.is_invalid() {
            return AppliedToastRegion::QueryFailed;
        }
        let kind = GetWindowRgn(hud, applied);
        let status = if kind.0 == 0 {
            AppliedToastRegion::QueryFailed
        } else if kind == NULLREGION {
            AppliedToastRegion::Empty
        } else if let Some([left, top, right, bottom]) = rect.filter(|r| r[0] < r[2] && r[1] < r[3])
        {
            let uncovered = CreateRectRgn(left, top, right, bottom);
            if uncovered.is_invalid() {
                let _ = DeleteObject(applied.into());
                return AppliedToastRegion::QueryFailed;
            }
            let difference = CombineRgn(Some(uncovered), Some(uncovered), Some(applied), RGN_DIFF);
            let _ = DeleteObject(uncovered.into());
            if difference.0 == 0 {
                AppliedToastRegion::QueryFailed
            } else if difference == NULLREGION {
                AppliedToastRegion::ContainsToast
            } else {
                AppliedToastRegion::ExcludesToast
            }
        } else {
            AppliedToastRegion::NoToastRect
        };
        let _ = DeleteObject(applied.into());
        status
    }
}

fn hud_z_order(presenter: HWND, hud: HWND) -> HudZOrder {
    if hud.0.is_null() {
        return HudZOrder::NoHud;
    }
    struct OrderObservation {
        presenter: HWND,
        hud: HWND,
        presenter_index: Option<usize>,
        hud_index: Option<usize>,
        index: usize,
    }
    unsafe extern "system" fn observe(hwnd: HWND, parameter: LPARAM) -> windows::core::BOOL {
        // EnumWindows is synchronous; the stack observation outlives every callback.
        let state = unsafe { &mut *(parameter.0 as *mut OrderObservation) };
        if hwnd == state.presenter {
            state.presenter_index = Some(state.index);
        }
        if hwnd == state.hud {
            state.hud_index = Some(state.index);
        }
        state.index += 1;
        true.into()
    }
    let mut state = OrderObservation {
        presenter,
        hud,
        presenter_index: None,
        hud_index: None,
        index: 0,
    };
    let result = unsafe { EnumWindows(Some(observe), LPARAM(&mut state as *mut _ as isize)) };
    match (result, state.presenter_index, state.hud_index) {
        (Ok(()), Some(presenter), Some(hud)) if hud < presenter => HudZOrder::AbovePresenter,
        (Ok(()), Some(_), Some(_)) => HudZOrder::BelowPresenter,
        _ => HudZOrder::QueryFailed,
    }
}

pub(super) fn sample_toast_windows(
    presenter: HWND,
    hud: HWND,
    main: HWND,
    toast: Option<NativeOverlayToastDiagnostic>,
) -> HudToastWindowSample {
    let visibility = if hud.0.is_null() {
        HudVisibility::NoHud
    } else if unsafe { IsWindowVisible(hud) }.as_bool() {
        HudVisibility::Visible
    } else {
        HudVisibility::Hidden
    };
    let rect = toast.and_then(|value| value.rect_px);
    let region = applied_toast_region(hud, rect);
    let z_order = hud_z_order(presenter, hud);
    let foreground = unsafe { GetForegroundWindow() };
    let foreground_group = classify_foreground(foreground, presenter, hud, main);
    HudToastWindowSample {
        visibility,
        region,
        z_order,
        foreground: foreground_group,
        foreground_hwnd: foreground.0 as usize,
    }
}

pub(super) fn log_toast_activation(
    observation: HudToastObservation,
    sample: HudToastWindowSample,
    presenter: HWND,
    hud: HWND,
    publication: ToastRegionPublication,
    correlation: (u64, u64),
) {
    let stage = observation.stage.as_str();
    let rect = observation.toast.and_then(|value| value.rect_px);
    let HudToastWindowSample {
        visibility,
        region,
        z_order,
        foreground,
        foreground_hwnd,
    } = sample;
    crate::logger::log(format!(
        "native-toast: stage={stage} output_id={} window_epoch={} toast_id={} \
         toast_id_scope=adopted_visual reason={:?} \
         presenter_hwnd=0x{:x} hud_hwnd=0x{:x} hud_visibility={visibility:?} \
         toast_rect_px={rect:?} region_publication={publication:?} applied_region={region:?} \
         z_order={z_order:?} foreground={foreground:?} foreground_hwnd=0x{:x}",
        correlation.0,
        correlation.1,
        observation.toast.map_or(0, |value| value.id),
        observation.reason,
        presenter.0 as usize,
        hud.0 as usize,
        foreground_hwnd,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_periodic_observation_waits_100ms_without_throttling_event_edges() {
        let start = Instant::now();
        let mut periodic = PeriodicToastObservation::default();
        assert!(periodic.take_if_due(start));
        for elapsed_ms in (8..100).step_by(8) {
            assert!(!periodic.take_if_due(start + Duration::from_millis(elapsed_ms)));
        }
        assert!(!periodic.take_if_due(start + Duration::from_millis(99)));

        // Event observations neither consult nor postpone the periodic sample clock.
        let mut observer = HudToastObserver::default();
        let _ = observer.adopt(true, toast(60, Some([10, 20, 100, 50])));
        let _ =
            observer.observe_windows(normal_windows(), HudToastObservationBoundary::VisualApplied);
        let hidden = HudToastWindowSample {
            visibility: HudVisibility::Hidden,
            ..normal_windows()
        };
        assert!(
            observer
                .observe_windows(hidden, HudToastObservationBoundary::VisibilityApplied)
                .is_some()
        );
        assert!(observer.adopt(true, toast(61, None)).is_some());
        assert!(observer.after_presenter_raise().is_some());
        assert!(
            observer
                .region_applied(ToastRegionUpdate {
                    empty: true,
                    ..normal_region()
                })
                .is_some()
        );

        assert_eq!(periodic.last, Some(start));
        assert!(periodic.take_if_due(start + Duration::from_millis(100)));
        assert!(!periodic.take_if_due(start + Duration::from_millis(199)));
        assert!(periodic.take_if_due(start + Duration::from_millis(200)));
    }

    fn toast(id: u64, rect_px: Option<[i32; 4]>) -> Option<NativeOverlayToastDiagnostic> {
        Some(NativeOverlayToastDiagnostic { id, rect_px })
    }

    fn normal_windows() -> HudToastWindowSample {
        HudToastWindowSample {
            visibility: HudVisibility::Visible,
            region: AppliedToastRegion::ContainsToast,
            z_order: HudZOrder::AbovePresenter,
            foreground: ToastForeground::Presenter,
            foreground_hwnd: 1039,
        }
    }

    fn normal_region() -> ToastRegionUpdate {
        ToastRegionUpdate {
            publication: ToastRegionPublication::Applied,
            reason: ToastRegionRequestReason::RenderSnapshot,
            empty: false,
        }
    }

    #[test]
    fn toast_observer_replacement_and_first_rect_are_recorded_once() {
        let mut observer = HudToastObserver::default();
        let a = toast(1, Some([10, 20, 100, 50]));
        assert_eq!(
            observer.adopt(true, a).unwrap().stage,
            HudToastObservationStage::Activation
        );
        assert!(observer.adopt(true, a).is_none());

        let b_pending = toast(2, None);
        let replaced = observer.adopt(true, b_pending).unwrap();
        assert_eq!(replaced.stage, HudToastObservationStage::Replacement);
        assert_eq!(replaced.toast, b_pending);
        assert!(observer.adopt(true, b_pending).is_none());
        let b_drawn = toast(2, Some([30, 40, 120, 70]));
        let drawn = observer.adopt(true, b_drawn).unwrap();
        assert_eq!(drawn.stage, HudToastObservationStage::FirstRectAdopted);
        assert_eq!(drawn.toast, b_drawn);
        assert!(observer.adopt(true, b_drawn).is_none());
        assert!(observer.adopt(true, b_pending).is_none());
        assert!(
            observer.adopt(true, b_drawn).is_none(),
            "the same ID's first rect logs once"
        );

        let c_drawn = toast(3, Some([50, 60, 140, 90]));
        let replaced = observer.adopt(true, c_drawn).unwrap();
        assert_eq!(replaced.stage, HudToastObservationStage::Replacement);
        assert_eq!(
            replaced.reason,
            HudToastObservationReason::VisualAdopted {
                first_rect_adopted: true
            }
        );
        assert_eq!(replaced.toast, c_drawn);
        assert!(observer.adopt(true, c_drawn).is_none());
    }

    #[test]
    fn toast_observer_raise_before_replacement_visual_keeps_adopted_identity() {
        let mut observer = HudToastObserver::default();
        let a = toast(10, Some([10, 20, 100, 50]));
        let b = toast(11, Some([30, 40, 120, 70]));
        observer.adopt(true, a);
        // Render has accepted B, but pump commands run before adopting B's visual.
        // The raise observation must explicitly remain scoped to adopted A.
        let raised = observer.after_presenter_raise().unwrap();
        assert_eq!(raised.stage, HudToastObservationStage::AfterPresenterRaise);
        assert_eq!(raised.toast, a);
        assert_eq!(observer.toast(), a, "a raise never adopts a render receipt");

        let replaced = observer.adopt(true, b).unwrap();
        assert_eq!(replaced.stage, HudToastObservationStage::Replacement);
        assert_eq!(replaced.toast, b);
        assert_eq!(observer.after_presenter_raise().unwrap().toast, b);
        assert!(observer.adopt(true, b).is_none());
    }

    #[test]
    fn toast_observer_foreground_region_loss_and_restore_are_edges() {
        let mut observer = HudToastObserver::default();
        let a = toast(20, Some([10, 20, 100, 50]));
        observer.adopt(true, a);
        assert!(observer.region_applied(normal_region()).is_none());
        let suppressed = ToastRegionUpdate {
            reason: ToastRegionRequestReason::ForegroundSuppressed,
            empty: true,
            ..normal_region()
        };
        let edge = observer.region_applied(suppressed).unwrap();
        assert_eq!(edge.stage, HudToastObservationStage::RegionChange);
        assert_eq!(
            edge.reason,
            HudToastObservationReason::RegionApplication(suppressed)
        );
        assert_eq!(edge.toast, a);
        assert!(observer.region_applied(suppressed).is_none());
        assert!(
            observer
                .region_applied(ToastRegionUpdate {
                    publication: ToastRegionPublication::Unchanged,
                    ..suppressed
                })
                .is_none()
        );
        assert!(
            observer.region_applied(normal_region()).is_some(),
            "restoration is observable"
        );
        assert!(observer.region_applied(normal_region()).is_none());
        assert!(
            observer
                .region_applied(ToastRegionUpdate {
                    empty: true,
                    ..normal_region()
                })
                .is_some(),
            "an empty render snapshot has its own reason"
        );
    }

    #[test]
    fn toast_observer_region_apply_failure_is_deduplicated_and_rearmed() {
        let mut observer = HudToastObserver::default();
        observer.adopt(true, toast(30, Some([10, 20, 100, 50])));
        let failed = ToastRegionUpdate {
            publication: ToastRegionPublication::Failed,
            ..normal_region()
        };
        assert_eq!(
            observer.region_applied(failed).unwrap().reason,
            HudToastObservationReason::RegionApplication(failed)
        );
        assert!(observer.region_applied(failed).is_none());
        assert!(observer.region_applied(normal_region()).is_some());
        assert!(
            observer
                .region_applied(ToastRegionUpdate {
                    publication: ToastRegionPublication::Unchanged,
                    ..normal_region()
                })
                .is_none()
        );
        assert!(
            observer.region_applied(failed).is_some(),
            "a new failure after success is a new edge"
        );
    }

    #[test]
    fn toast_observer_window_changes_use_visibility_and_existing_pump_boundaries() {
        let mut observer = HudToastObserver::default();
        let a = toast(40, Some([10, 20, 100, 50]));
        observer.adopt(true, a);
        assert!(
            observer
                .observe_windows(normal_windows(), HudToastObservationBoundary::VisualApplied)
                .is_none()
        );
        let hidden = HudToastWindowSample {
            visibility: HudVisibility::Hidden,
            ..normal_windows()
        };
        let edge = observer
            .observe_windows(hidden, HudToastObservationBoundary::VisibilityApplied)
            .unwrap();
        assert_eq!(edge.toast, a);
        assert_eq!(
            edge.reason,
            HudToastObservationReason::WindowStateChanged {
                boundary: HudToastObservationBoundary::VisibilityApplied,
                visibility: true,
                region: false,
                z_order: false,
                foreground: false,
            }
        );
        assert!(
            observer
                .observe_windows(hidden, HudToastObservationBoundary::PumpObservation)
                .is_none()
        );
        let lost = HudToastWindowSample {
            region: AppliedToastRegion::Empty,
            ..hidden
        };
        assert_eq!(
            observer
                .observe_windows(lost, HudToastObservationBoundary::PumpObservation)
                .unwrap()
                .reason,
            HudToastObservationReason::WindowStateChanged {
                boundary: HudToastObservationBoundary::PumpObservation,
                visibility: false,
                region: true,
                z_order: false,
                foreground: false,
            }
        );
        assert!(
            observer
                .observe_windows(lost, HudToastObservationBoundary::PumpObservation)
                .is_none()
        );
        let moved = HudToastWindowSample {
            z_order: HudZOrder::BelowPresenter,
            foreground: ToastForeground::Main,
            foreground_hwnd: 2000,
            ..lost
        };
        assert!(
            observer
                .observe_windows(moved, HudToastObservationBoundary::PumpObservation)
                .is_some()
        );
        assert!(
            observer
                .observe_windows(moved, HudToastObservationBoundary::PumpObservation)
                .is_none()
        );
    }

    #[test]
    fn toast_observer_deactivation_retains_latest_rect_and_stops_observations() {
        let mut observer = HudToastObserver::default();
        observer.adopt(true, toast(50, None));
        let b = toast(51, Some([30, 40, 120, 70]));
        observer.adopt(true, b);
        let ended = observer.adopt(false, None).unwrap();
        assert_eq!(ended.stage, HudToastObservationStage::Deactivation);
        assert_eq!(ended.toast, b);
        assert!(observer.adopt(false, None).is_none());
        assert!(observer.after_presenter_raise().is_none());
        assert!(observer.region_applied(normal_region()).is_none());
        assert!(
            observer
                .observe_windows(
                    normal_windows(),
                    HudToastObservationBoundary::PumpObservation
                )
                .is_none()
        );
    }

    #[test]
    fn toast_observation_stage_names_distinguish_edges_and_presenter_raise() {
        assert_eq!(
            HudToastObservationStage::Activation.as_str(),
            "hud_activation"
        );
        assert_eq!(
            HudToastObservationStage::AfterPresenterRaise.as_str(),
            "hud_after_presenter_raise"
        );
        assert_eq!(
            HudToastObservationStage::Deactivation.as_str(),
            "hud_deactivation"
        );
        assert_eq!(
            HudToastObservationStage::Replacement.as_str(),
            "hud_toast_replaced"
        );
        assert_eq!(
            HudToastObservationStage::FirstRectAdopted.as_str(),
            "hud_first_rect_adopted"
        );
        assert_eq!(
            HudToastObservationStage::RegionChange.as_str(),
            "hud_region_change"
        );
        assert_eq!(
            HudToastObservationStage::WindowChange.as_str(),
            "hud_window_change"
        );
    }

    #[test]
    fn toast_foreground_requires_an_exact_known_hwnd() {
        let hwnd = |value: usize| HWND(value as *mut _);
        assert_eq!(
            classify_foreground(hwnd(1), hwnd(2), hwnd(3), hwnd(1)),
            ToastForeground::Main
        );
        assert_eq!(
            classify_foreground(hwnd(2), hwnd(2), hwnd(3), hwnd(1)),
            ToastForeground::Presenter
        );
        assert_eq!(
            classify_foreground(hwnd(3), hwnd(2), hwnd(3), hwnd(1)),
            ToastForeground::Hud
        );
        assert_eq!(
            classify_foreground(hwnd(4), hwnd(2), hwnd(3), hwnd(1)),
            ToastForeground::External
        );
        assert_eq!(
            classify_foreground(hwnd(0), hwnd(2), hwnd(0), hwnd(0)),
            ToastForeground::None
        );
    }
}
