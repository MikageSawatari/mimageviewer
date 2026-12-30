use super::{App, FsCacheEntry};
use crate::video::{AbRepeatState, SeekOrigin, SeekPlayback};

impl App {
    pub(crate) fn player_ab_repeat(&self, fs_idx: usize) -> AbRepeatState {
        match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.ab_repeat(),
            _ => AbRepeatState::Off,
        }
    }

    #[cfg(windows)]
    fn ab_repeat_feedback(&mut self, fs_idx: usize, message: String) {
        if self.fs_music_view_active(fs_idx) {
            self.show_music_feedback(Some(fs_idx), message, crate::feedback::FeedbackKind::Info);
        } else {
            self.show_native_video_overlay_toast(message, false);
        }
    }

    #[cfg(windows)]
    pub(crate) fn advance_ab_repeat(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        surface: super::VideoKeyActionSurface,
    ) -> bool {
        use crate::video::AbRepeatAdvance;
        if self.fullscreen_idx != Some(fs_idx) {
            return false;
        }
        if self.video_continuous_mode.is_enabled() {
            self.ab_repeat_feedback(fs_idx, "連続再生中は A-B リピート無効".into());
            return false;
        }
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return false;
        };
        let Some(info) = player.info() else {
            self.ab_repeat_feedback(fs_idx, "再生の準備中です".into());
            return false;
        };
        let was_active = matches!(player.ab_repeat(), AbRepeatState::Active { .. });
        let advance = player
            .ab_repeat()
            .advance(player.user_seek_base_secs(), info.duration_secs);
        let message = match advance {
            AbRepeatAdvance::SetA { a } => {
                player.set_ab_repeat(AbRepeatState::APending { a });
                format!(
                    "A-B リピート: A を {} に設定",
                    crate::video_jump::format_jump_entry_time(a, [a])
                )
            }
            AbRepeatAdvance::Activated { a, b } => {
                player.set_ab_repeat(AbRepeatState::Active { a, b });
                if surface == super::VideoKeyActionSurface::EguiMusic {
                    self.music_seek_to(fs_idx, a);
                } else {
                    self.handle_native_video_seek_command(ctx, fs_idx, a);
                }
                format!(
                    "A-B リピート: {} - {}",
                    crate::video_jump::format_jump_entry_time(a, [a, b]),
                    crate::video_jump::format_jump_entry_time(b, [a, b])
                )
            }
            AbRepeatAdvance::Cleared => {
                player.clear_ab_repeat();
                if was_active {
                    self.apply_current_media_loop_mode(fs_idx);
                }
                "A-B リピートを解除".into()
            }
            AbRepeatAdvance::RejectedNearEnd => {
                self.ab_repeat_feedback(fs_idx, "末尾に近すぎます".into());
                return false;
            }
        };
        self.ab_repeat_feedback(fs_idx, message);
        true
    }

    #[cfg(windows)]
    fn ab_repeat_edit_input(&mut self, fs_idx: usize) -> Option<(AbRepeatState, f64, f64)> {
        if self.fullscreen_idx != Some(fs_idx) {
            return None;
        }
        if self.video_continuous_mode.is_enabled() {
            self.ab_repeat_feedback(fs_idx, "連続再生中は A-B リピート無効".into());
            return None;
        }
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return None;
        };
        let Some(info) = player.info() else {
            self.ab_repeat_feedback(fs_idx, "再生の準備中です".into());
            return None;
        };
        Some((
            player.ab_repeat(),
            player.user_seek_base_secs(),
            info.duration_secs,
        ))
    }

    #[cfg(windows)]
    pub(crate) fn set_ab_repeat_start(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        surface: super::VideoKeyActionSurface,
    ) -> bool {
        let Some((state, pos, duration)) = self.ab_repeat_edit_input(fs_idx) else {
            return false;
        };
        self.apply_ab_repeat_edit(ctx, fs_idx, surface, state.set_start(pos, duration))
    }

    #[cfg(windows)]
    pub(crate) fn set_ab_repeat_end(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        surface: super::VideoKeyActionSurface,
    ) -> bool {
        let Some((state, pos, duration)) = self.ab_repeat_edit_input(fs_idx) else {
            return false;
        };
        self.apply_ab_repeat_edit(ctx, fs_idx, surface, state.set_end(pos, duration))
    }

    #[cfg(windows)]
    pub(crate) fn clear_ab_repeat_by_user(&mut self, fs_idx: usize) -> bool {
        let Some((state, _, _)) = self.ab_repeat_edit_input(fs_idx) else {
            return false;
        };
        if state.is_off() {
            self.ab_repeat_feedback(fs_idx, "A-B リピートは設定されていません".into());
            return false;
        }
        self.fs_video_player(fs_idx).unwrap().clear_ab_repeat();
        if matches!(state, AbRepeatState::Active { .. }) {
            self.apply_current_media_loop_mode(fs_idx);
        }
        self.ab_repeat_feedback(fs_idx, "A-B リピートを解除".into());
        true
    }

    #[cfg(windows)]
    fn apply_ab_repeat_edit(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        surface: super::VideoKeyActionSurface,
        edit: crate::video::ab_repeat::AbRepeatEdit,
    ) -> bool {
        use crate::video::ab_repeat::{AbRepeatEdit, AbRepeatReject};
        let message = match edit {
            AbRepeatEdit::Rejected(reason) => {
                let message = match reason {
                    AbRepeatReject::NearEnd => "末尾に近すぎます",
                    AbRepeatReject::StartNotBeforeEnd => "始点は終点より前に置いてください",
                    AbRepeatReject::EndNotAfterStart => "終点は始点より後に置いてください",
                    AbRepeatReject::TooShort => "区間が短すぎます",
                };
                self.ab_repeat_feedback(fs_idx, message.into());
                return false;
            }
            AbRepeatEdit::Pending { a } => {
                self.fs_video_player(fs_idx)
                    .unwrap()
                    .set_ab_repeat(AbRepeatState::APending { a });
                format!(
                    "A-B リピート: A を {} に設定",
                    crate::video_jump::format_jump_entry_time(a, [a])
                )
            }
            AbRepeatEdit::Active { a, b, seek_to_a } => {
                self.fs_video_player(fs_idx)
                    .unwrap()
                    .set_ab_repeat(AbRepeatState::Active { a, b });
                if seek_to_a {
                    if surface == super::VideoKeyActionSurface::EguiMusic {
                        self.music_seek_to(fs_idx, a);
                    } else {
                        self.handle_native_video_seek_command(ctx, fs_idx, a);
                    }
                } else {
                    // Unlike setting B, editing A does not seek and must apply the new EOF target here.
                    self.apply_current_media_loop_mode(fs_idx);
                }
                format!(
                    "A-B リピート: {} - {}",
                    crate::video_jump::format_jump_entry_time(a, [a, b]),
                    crate::video_jump::format_jump_entry_time(b, [a, b])
                )
            }
        };
        self.ab_repeat_feedback(fs_idx, message);
        true
    }

    pub(crate) fn apply_current_media_loop_mode(&mut self, fs_idx: usize) {
        #[cfg(windows)]
        if !self.fs_music_view_active(fs_idx) {
            self.apply_loop_mode_to_player(fs_idx);
            return;
        }
        self.apply_music_loop_mode(fs_idx);
    }

    /// Called only after the caller has handled continuous mode and paused baselines.
    /// Returns the deadline and its starting position (also used for native picture limits).
    pub(crate) fn tick_ab_repeat_boundary(
        &mut self,
        fs_idx: usize,
        cur: f64,
        serial: u64,
        speed: f64,
        a: f64,
        b: f64,
    ) -> (Option<std::time::Duration>, f64) {
        let (prev, prev_serial) = self
            .last_loop_pos
            .get(&fs_idx)
            .copied()
            .unwrap_or((cur, serial));
        let schedule_from = match crate::settings::decide_boundary_action(
            prev,
            prev_serial,
            cur,
            serial,
            a,
            Some(b),
            0.020,
        ) {
            crate::settings::BoundaryDecision::Loop { seek_to } => {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.seek(
                        seek_to,
                        SeekPlayback::StartPlayback,
                        SeekOrigin::Internal(crate::video::InternalContinuation::Loop),
                    );
                }
                self.last_loop_pos.insert(fs_idx, (seek_to, serial));
                seek_to
            }
            crate::settings::BoundaryDecision::BaselineUpdate
            | crate::settings::BoundaryDecision::Continue => {
                self.last_loop_pos.insert(fs_idx, (cur, serial));
                cur
            }
        };
        (
            super::playback_position_deadline(schedule_from, b, speed),
            schedule_from,
        )
    }
}
