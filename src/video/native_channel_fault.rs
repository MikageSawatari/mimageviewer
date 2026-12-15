//! Per-output bounded-route faults. Recording never blocks a sender or a wndproc.

use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeChannelRoute {
    OutputEvent,
    Command,
    WindowEvent,
    PumpControl,
    Lifecycle,
}

impl NativeChannelRoute {
    const ALL: [Self; 5] = [
        Self::OutputEvent,
        Self::Command,
        Self::WindowEvent,
        Self::PumpControl,
        Self::Lifecycle,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::OutputEvent => "output-event",
            Self::Command => "command",
            Self::WindowEvent => "window-event",
            Self::PumpControl => "pump-control",
            Self::Lifecycle => "lifecycle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeChannelFaultKind {
    Overflow,
    Disconnected,
    Poisoned,
}

impl NativeChannelFaultKind {
    const ALL: [Self; 3] = [Self::Overflow, Self::Disconnected, Self::Poisoned];

    fn label(self) -> &'static str {
        match self {
            Self::Overflow => "overflow",
            Self::Disconnected => "disconnected",
            Self::Poisoned => "poisoned",
        }
    }
}

fn fault_bit(route: NativeChannelRoute, kind: NativeChannelFaultKind) -> u32 {
    1 << (route as u32 * 3 + kind as u32)
}

#[derive(Default)]
pub(crate) struct NativeChannelFaults(AtomicU32);

impl NativeChannelFaults {
    pub(super) fn record(&self, route: NativeChannelRoute, kind: NativeChannelFaultKind) {
        self.0.fetch_or(fault_bit(route, kind), Ordering::Release);
    }

    pub(super) fn take(&self) -> NativeChannelFaultSnapshot {
        NativeChannelFaultSnapshot(self.0.swap(0, Ordering::AcqRel))
    }

    #[cfg(test)]
    pub(super) fn snapshot(&self) -> NativeChannelFaultSnapshot {
        NativeChannelFaultSnapshot(self.0.load(Ordering::Acquire))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NativeChannelFaultSnapshot(u32);

impl NativeChannelFaultSnapshot {
    pub(super) fn contains(self, route: NativeChannelRoute, kind: NativeChannelFaultKind) -> bool {
        self.0 & fault_bit(route, kind) != 0
    }

    #[cfg(test)]
    pub(super) fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(super) fn merge(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Full/poison remain failures during shutdown. Only disconnection is expected then.
    pub(super) fn quarantine_message(self, stopping: bool) -> Option<String> {
        let has = |kind| {
            NativeChannelRoute::ALL
                .into_iter()
                .any(|route| self.contains(route, kind))
        };
        let reason = if has(NativeChannelFaultKind::Overflow) {
            "native video bounded event route overflow"
        } else if has(NativeChannelFaultKind::Poisoned) {
            "native video bounded event route lock poisoned"
        } else if !stopping && has(NativeChannelFaultKind::Disconnected) {
            "native video bounded event route disconnected"
        } else {
            return None;
        };
        let routes = NativeChannelRoute::ALL
            .into_iter()
            .flat_map(|route| {
                NativeChannelFaultKind::ALL
                    .into_iter()
                    .filter_map(move |kind| {
                        self.contains(route, kind)
                            .then(|| format!("{}:{}", route.label(), kind.label()))
                    })
            })
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!("{reason} ({routes})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_channel_fault_classification_preserves_reasons_routes_and_shutdown_policy() {
        for route in NativeChannelRoute::ALL {
            for kind in NativeChannelFaultKind::ALL {
                let faults = NativeChannelFaults::default();
                faults.record(route, kind);
                let snapshot = faults.take();
                assert!(snapshot.contains(route, kind));
                assert!(faults.take().is_empty());
                for stopping in [false, true] {
                    let message = snapshot.quarantine_message(stopping);
                    if stopping && kind == NativeChannelFaultKind::Disconnected {
                        assert_eq!(message, None);
                    } else {
                        let message = message.unwrap();
                        assert!(message.contains(kind.label()));
                        assert!(message.contains(route.label()));
                        assert_eq!(
                            message.contains("overflow"),
                            kind == NativeChannelFaultKind::Overflow
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn native_channel_fault_merge_never_hides_full_or_poison_behind_shutdown_disconnect() {
        let faults = NativeChannelFaults::default();
        faults.record(
            NativeChannelRoute::Lifecycle,
            NativeChannelFaultKind::Disconnected,
        );
        let disconnected = faults.take();
        for kind in [
            NativeChannelFaultKind::Overflow,
            NativeChannelFaultKind::Poisoned,
        ] {
            faults.record(NativeChannelRoute::OutputEvent, kind);
            let merged = disconnected.merge(faults.take());
            assert!(merged.contains(
                NativeChannelRoute::Lifecycle,
                NativeChannelFaultKind::Disconnected
            ));
            assert!(
                merged
                    .quarantine_message(true)
                    .unwrap()
                    .contains(kind.label())
            );
        }
    }
}
