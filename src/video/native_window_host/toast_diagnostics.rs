//! Observations only: sampled at toast edges and after a presenter raise during a toast.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, GetWindowRgn, NULLREGION, RGN_DIFF,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetForegroundWindow, IsWindowVisible};

use super::super::native_presenter::NativeOverlayToastDiagnostic;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HudToastObservationStage {
    Activation,
    AfterPresenterRaise,
    Deactivation,
}

impl HudToastObservationStage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Activation => "hud_activation",
            Self::AfterPresenterRaise => "hud_after_presenter_raise",
            Self::Deactivation => "hud_deactivation",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ToastRegionPublication {
    NotPublished,
    NoHud,
    Applied,
    Unchanged,
    Failed,
    NoWindow,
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
    let Some([left, top, right, bottom]) = rect.filter(|r| r[0] < r[2] && r[1] < r[3]) else {
        return AppliedToastRegion::NoToastRect;
    };
    unsafe {
        let applied = CreateRectRgn(0, 0, 0, 0);
        let uncovered = CreateRectRgn(left, top, right, bottom);
        let status = if applied.is_invalid() || uncovered.is_invalid() {
            AppliedToastRegion::QueryFailed
        } else if GetWindowRgn(hud, applied).0 == 0 {
            AppliedToastRegion::QueryFailed
        } else {
            // Subtract the actual OS region, not the latest suggested rect collection.
            // This checks full union coverage, including holes and overlapping rects.
            let difference = CombineRgn(Some(uncovered), Some(uncovered), Some(applied), RGN_DIFF);
            if difference.0 == 0 {
                AppliedToastRegion::QueryFailed
            } else if difference == NULLREGION {
                AppliedToastRegion::ContainsToast
            } else {
                AppliedToastRegion::ExcludesToast
            }
        };
        if !applied.is_invalid() {
            let _ = DeleteObject(applied.into());
        }
        if !uncovered.is_invalid() {
            let _ = DeleteObject(uncovered.into());
        }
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

pub(super) fn log_toast_activation(
    stage: HudToastObservationStage,
    presenter: HWND,
    hud: HWND,
    main: HWND,
    toast: Option<NativeOverlayToastDiagnostic>,
    publication: ToastRegionPublication,
    correlation: (u64, u64),
) {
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
    let stage = stage.as_str();
    crate::logger::log(format!(
        "native-toast: stage={stage} output_id={} window_epoch={} toast_id={} \
         presenter_hwnd=0x{:x} hud_hwnd=0x{:x} hud_visibility={visibility:?} \
         toast_rect_px={rect:?} region_publication={publication:?} applied_region={region:?} \
         z_order={z_order:?} foreground={foreground_group:?} foreground_hwnd=0x{:x}",
        correlation.0,
        correlation.1,
        toast.map_or(0, |value| value.id),
        presenter.0 as usize,
        hud.0 as usize,
        foreground.0 as usize,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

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
