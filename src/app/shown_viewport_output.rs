//! Identity and ownership of the active renderer's already managed output.
use super::{App, ViewerContextId, ViewerPresentation};

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn passive_runtime_cannot_be_claimed_until_resume() {
        for passive in [
            super::super::DetachedWindowState::Parked,
            super::super::DetachedWindowState::ParkedLive,
        ] {
            let mut app = crate::app::setup_app_for_test();
            let window_id = 116527;
            app.begin_mounted_detached_session_for_test(
                window_id,
                super::super::DetachedSource::Image,
            );
            app.transition_detached_window_state(
                window_id,
                super::super::DetachedWindowState::Active,
                "claim_test_active",
            );
            app.transition_detached_window_state(window_id, passive, "claim_test_passive");
            assert_eq!(app.detached_window_state(window_id), Some(passive));
            let output = ShownViewportOutput::Detached { window_id };
            app.claim_shown_viewport_output(output);
            assert!(
                app.fs_viewport_output.is_none(),
                "passive output belongs to its passive renderer"
            );
            app.transition_detached_window_state(
                window_id,
                super::super::DetachedWindowState::Resuming,
                "claim_test_resume",
            );
            app.claim_shown_viewport_output(output);
            assert!(app.fs_viewport_output.unwrap().same_output(&output));
        }
    }

    #[test]
    fn conflicting_claim_retains_unreleased_output_and_bounds_diagnostics() {
        let mut app = crate::app::setup_app_for_test();
        let old = ShownViewportOutput::Standalone {
            owner: app.viewer_context_main(),
            generation: 10,
            recreate_after_hide: true,
        };
        let proposed = ShownViewportOutput::Standalone {
            owner: app.viewer_context_main(),
            generation: 11,
            recreate_after_hide: false,
        };
        app.fs_viewport_output = Some(old);
        let (_, lines) = crate::logger::capture_for_test(|| {
            for _ in 0..3 {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    app.claim_shown_viewport_output(proposed);
                }));
                assert_eq!(result.is_err(), cfg!(debug_assertions));
                assert!(app.fs_viewport_output.unwrap().same_output(&old));
                assert!(matches!(
                    app.fs_viewport_output,
                    Some(ShownViewportOutput::Standalone {
                        recreate_after_hide: true,
                        ..
                    })
                ));
            }
        });
        assert!(
            lines
                .iter()
                .filter(|line| line.contains("shown_output_claim_invariant"))
                .count()
                <= 1
        );
    }

    #[test]
    fn orphaned_output_checks_do_not_log_every_frame_or_discard_output() {
        let mut app = crate::app::setup_app_for_test();
        let orphan = ShownViewportOutput::Standalone {
            owner: ViewerContextId::for_test(u64::MAX),
            generation: 10,
            recreate_after_hide: false,
        };
        app.fs_viewport_output = Some(orphan);
        let (_, lines) = crate::logger::capture_for_test(|| {
            for _ in 0..3 {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    app.fs_viewport_cleanup_pending(None)
                }));
                if cfg!(debug_assertions) {
                    assert!(result.is_err());
                } else {
                    assert!(!result.unwrap());
                }
                assert!(app.fs_viewport_output.unwrap().same_output(&orphan));
            }
        });
        assert!(
            lines
                .iter()
                .filter(|line| line.contains("shown_output_owner_invariant"))
                .count()
                <= 1
        );
    }

    #[test]
    fn section1165_same_output_ignores_recreate_but_compares_owner_and_generation() {
        let owner = ViewerContextId::for_test(1);
        let original = ShownViewportOutput::Standalone {
            owner,
            generation: 42,
            recreate_after_hide: true,
        };
        let repeated = ShownViewportOutput::Standalone {
            owner,
            generation: 42,
            recreate_after_hide: false,
        };
        assert!(original.same_output(&repeated));
        assert_eq!(original.viewport_id(), repeated.viewport_id());
        for different in [
            ShownViewportOutput::Standalone {
                owner: ViewerContextId::for_test(2),
                generation: 42,
                recreate_after_hide: true,
            },
            ShownViewportOutput::Standalone {
                owner,
                generation: 43,
                recreate_after_hide: true,
            },
            ShownViewportOutput::Detached { window_id: 42 },
        ] {
            assert!(!original.same_output(&different));
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ShownViewportOutput {
    Standalone {
        owner: ViewerContextId,
        generation: u64,
        recreate_after_hide: bool,
    },
    Detached {
        window_id: u64,
    },
}

impl ShownViewportOutput {
    fn log_detail(self) -> mimageviewer_safe_log::SafeText {
        match self {
            Self::Standalone {
                owner,
                generation,
                recreate_after_hide,
            } => crate::safe_format!(
                "Standalone(owner={}, generation={generation}, recreate_after_hide={recreate_after_hide})",
                owner.serial()
            ),
            Self::Detached { window_id } => crate::safe_format!("Detached(window_id={window_id})"),
        }
    }

    pub(crate) fn presentation(self) -> ViewerPresentation {
        match self {
            Self::Standalone { .. } => ViewerPresentation::Fullscreen,
            Self::Detached { .. } => ViewerPresentation::DetachedWindow,
        }
    }

    pub(crate) fn viewport_id(self) -> egui::ViewportId {
        match self {
            Self::Standalone { generation, .. } => {
                egui::ViewportId::from_hash_of(("fullscreen_viewer", generation))
            }
            Self::Detached { window_id } => App::detached_image_window_viewport_id(window_id),
        }
    }

    pub(crate) fn owner_context(self, app: &App) -> Option<ViewerContextId> {
        match self {
            Self::Standalone { owner, .. } => Some(owner),
            Self::Detached { window_id } => app.locate_window_context(window_id).map(|(id, _)| id),
        }
    }

    /// A recreate request belongs to the output; it does not change its identity.
    pub(crate) fn same_output(&self, other: &Self) -> bool {
        match (*self, *other) {
            (
                Self::Standalone {
                    owner: a,
                    generation: ag,
                    ..
                },
                Self::Standalone {
                    owner: b,
                    generation: bg,
                    ..
                },
            ) => a == b && ag == bg,
            (Self::Detached { window_id: a }, Self::Detached { window_id: b }) => a == b,
            _ => false,
        }
    }
}

impl App {
    pub(crate) fn proposed_shown_viewport_output(&self) -> ShownViewportOutput {
        if self.viewer_session_is_detached_or_switching()
            && let Some(window_id) = self
                .detached_viewer_window_id()
                .or_else(|| self.active_detached_window_id())
        {
            ShownViewportOutput::Detached { window_id }
        } else {
            ShownViewportOutput::Standalone {
                owner: self.projected_viewer_context_id(),
                generation: self.fs_viewport_generation,
                recreate_after_hide: false,
            }
        }
    }

    /// Called immediately before the producer begins managing visibility.
    pub(crate) fn claim_shown_viewport_output(&mut self, output: ShownViewportOutput) {
        if self
            .fs_viewport_output
            .is_some_and(|old| old.same_output(&output))
        {
            return;
        }
        let eligible = match output {
            ShownViewportOutput::Detached { window_id } => {
                matches!(
                    self.detached_window_state(window_id),
                    Some(
                        super::DetachedWindowState::Opening
                            | super::DetachedWindowState::Resuming
                            | super::DetachedWindowState::Active
                    )
                ) && (self.detached_viewer_window_id() == Some(window_id)
                    || self.active_detached_window_id() == Some(window_id))
            }
            ShownViewportOutput::Standalone { owner, .. } => {
                owner == self.projected_viewer_context_id()
                    && !self.viewer_session_is_detached_or_switching()
            }
        };
        if eligible {
            if let Some(old) = self.fs_viewport_output {
                // Diagnostic only: once per process, never part of ownership decisions.
                static REPORTED: std::sync::Once = std::sync::Once::new();
                REPORTED.call_once(|| {
                    crate::log!(
                        "shown_output_claim_invariant retained={} rejected={}",
                        old.log_detail(),
                        output.log_detail()
                    );
                });
                debug_assert!(
                    self.fs_viewport_output.is_none(),
                    "existing output must be released before claim"
                );
                // Only hide, handoff, and retirement can release the old owner.
                // Overwriting it here would lose the outstanding cleanup authority.
                return;
            }
            self.fs_viewport_output = Some(output);
        }
    }

    pub(crate) fn owns_shown_viewport_output(&self) -> bool {
        self.fs_viewport_output.is_some_and(|output| {
            output.owner_context(self) == Some(self.projected_viewer_context_id())
        })
    }

    pub(crate) fn shown_viewport_cleanup_pending(&self) -> bool {
        self.owns_shown_viewport_output()
            && self.fullscreen_idx.is_none()
            && !self.shown_viewport_holdover_wanted()
    }

    /// Root consumes only main's mounted state or the active mount's final result.
    pub(crate) fn fs_viewport_cleanup_pending(
        &self,
        active_cleanup: Option<(ShownViewportOutput, bool)>,
    ) -> bool {
        let Some(output) = self.fs_viewport_output else {
            return false;
        };
        let owner = output.owner_context(self);
        if owner == Some(self.projected_viewer_context_id()) {
            return self.shown_viewport_cleanup_pending();
        }
        let active_owner = self.active_viewer_context_id();
        let owned_by_active = owner.is_some() && owner == active_owner;
        if !owned_by_active {
            static REPORTED: std::sync::Once = std::sync::Once::new();
            REPORTED.call_once(|| {
                crate::log!(
                    "shown_output_owner_invariant output={} active={:?}",
                    output.log_detail(),
                    active_owner.map(ViewerContextId::serial)
                );
            });
            debug_assert!(
                owned_by_active,
                "shown output has neither projected nor active owner"
            );
        }
        active_cleanup.is_some_and(|(sampled, pending)| {
            output.same_output(&sampled)
                && (pending
                    || matches!(output,
                ShownViewportOutput::Detached { window_id } if
                self.detached_window_state(window_id) == Some(super::DetachedWindowState::Closing)))
        })
    }

    /// Consume one exact standalone lifetime after hide or retirement. Teardown may
    /// have set its recreate request after the caller captured the output identity.
    pub(crate) fn release_shown_standalone_output(
        &mut self,
        expected: ShownViewportOutput,
        force_recreate: bool,
    ) {
        if let Some(ShownViewportOutput::Standalone {
            recreate_after_hide,
            ..
        }) = self.fs_viewport_output
            && self
                .fs_viewport_output
                .is_some_and(|current| current.same_output(&expected))
        {
            self.fs_viewport_output = None;
            if recreate_after_hide || force_recreate {
                self.fs_viewport_generation = self.fs_viewport_generation.wrapping_add(1);
            }
        }
    }

    /// Retirement never renders a hidden viewport or reacquires a registration.
    pub(super) fn release_retiring_context_output(
        &mut self,
        owner: ViewerContextId,
        window: Option<u64>,
    ) {
        let Some(output) = self.fs_viewport_output else {
            return;
        };
        match output {
            ShownViewportOutput::Detached { window_id } if Some(window_id) == window => {
                self.fs_viewport_output = None;
            }
            ShownViewportOutput::Standalone { owner: id, .. } if id == owner => {
                if self
                    .fullscreen_viewport_binding
                    .as_ref()
                    .is_some_and(|binding| binding.viewport_id() == output.viewport_id())
                {
                    self.transfer_fullscreen_viewport_retirement();
                }
                self.release_shown_standalone_output(output, false);
            }
            _ => {}
        }
    }
}
