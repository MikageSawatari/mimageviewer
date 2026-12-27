//! Pure decisions shared by local playback and clockless remote audio.

pub const MAX_PLUGIN_LATENCY_SECS: f64 = 2.0;

#[derive(Default)]
pub struct StageHealth {
    failures: u32,
    successes: u32,
}

impl StageHealth {
    pub fn failure_count(&self) -> u32 {
        self.failures
    }

    pub fn succeeded(&mut self) {
        self.successes = self.successes.saturating_add(1);
        if self.successes >= 5 {
            self.failures = 0;
        }
    }

    /// Returns true only when the dedicated stage reaches the three-failure threshold.
    pub fn failed(&mut self) -> bool {
        self.successes = 0;
        self.failures = self.failures.saturating_add(1);
        if self.failures >= 3 {
            self.failures = 0;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageComposition {
    pub plugin_latency_secs: f64,
    pub effetune_generation: Option<u64>,
}

/// Called before processing the EffeTune stage. The user chain has priority.
pub fn admit_effetune(user_latency_secs: f64, effetune_latency_secs: f64) -> Result<(), f64> {
    let total = user_latency_secs + effetune_latency_secs;
    if total > MAX_PLUGIN_LATENCY_SECS {
        Err(total)
    } else {
        Ok(())
    }
}

/// Exact ceiling to hundredths for independently rated bridges.
pub(crate) fn latency_hundredths(user: u32, user_rate: u32, sound: u32, sound_rate: u32) -> u64 {
    let ur = user_rate.max(1) as u128;
    let sr = sound_rate.max(1) as u128;
    let numerator = (user as u128 * sr + sound as u128 * ur) * 100;
    numerator.div_ceil(ur * sr) as u64
}

pub(crate) fn latency_text(hundredths: u64, warning: bool) -> String {
    let seconds = format!("{}.{:02}", hundredths / 100, hundredths % 100);
    if warning {
        format!(
            "音の遅れが合計 {seconds} 秒になり、上限の 2 秒を超えました。音響調整を通さずに再生します。音響調整の窓で効果を減らすと戻ります。"
        )
    } else {
        format!(
            "音の遅れが合計 {seconds} 秒で、上限の 2 秒を超えています。今は音響調整を通していません。窓を開いて効果を減らすと戻ります。"
        )
    }
}

/// None means the runtime is not Running; leaving Running is not recovery.
pub(crate) fn latency_transition(previous: &mut bool, over: Option<bool>) -> Option<bool> {
    let Some(over) = over else {
        *previous = false;
        return None;
    };
    if *previous == over {
        return None;
    }
    *previous = over;
    Some(over)
}

pub fn compose(
    user_latency_secs: f64,
    effetune_applied: bool,
    effetune_latency_secs: f64,
    effetune_generation: Option<u64>,
) -> StageComposition {
    StageComposition {
        plugin_latency_secs: user_latency_secs
            + if effetune_applied {
                effetune_latency_secs
            } else {
                0.0
            },
        effetune_generation: effetune_applied.then_some(effetune_generation).flatten(),
    }
}

/// Select the final samples and stage metadata. On EffeTune failure, `user_samples`
/// is returned unchanged. The other buffer is returned for reuse by the caller.
pub fn compose_samples(
    mut user_samples: Vec<f32>,
    mut effetune_samples: Vec<f32>,
    user_latency_secs: f64,
    effetune_applied: bool,
    effetune_latency_secs: f64,
    effetune_generation: Option<u64>,
) -> (Vec<f32>, Vec<f32>, StageComposition) {
    if effetune_applied {
        std::mem::swap(&mut user_samples, &mut effetune_samples);
    }
    let composition = compose(
        user_latency_secs,
        effetune_applied,
        effetune_latency_secs,
        effetune_generation,
    );
    (user_samples, effetune_samples, composition)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_stage_has_priority_and_fallback_keeps_its_latency() {
        assert_eq!(admit_effetune(1.5, 0.5), Ok(()));
        assert_eq!(admit_effetune(1.5, 0.51), Err(2.01));
        let composed = compose(0.3, false, 0.4, Some(8));
        assert_eq!(composed.plugin_latency_secs, 0.3);
        assert_eq!(composed.effetune_generation, None);
        let composed = compose(0.3, true, 0.4, Some(9));
        assert_eq!(composed.plugin_latency_secs, 0.7);
        assert_eq!(composed.effetune_generation, Some(9));
        assert_eq!(compose(0.0, false, 0.4, None).plugin_latency_secs, 0.0);
    }

    #[test]
    fn effect_health_needs_five_successes_to_clear_partial_failures() {
        let mut health = StageHealth::default();
        assert!(!health.failed());
        for _ in 0..4 {
            health.succeeded();
        }
        assert!(!health.failed());
        assert!(health.failed());
        for _ in 0..5 {
            health.succeeded();
        }
        assert!(!health.failed());
        assert!(!health.failed());
        assert!(health.failed());
    }

    #[test]
    fn failed_effect_returns_the_post_user_chain_samples() {
        let user = vec![0.3, -0.3];
        let effect = vec![0.9, -0.9];
        let (output, scratch, info) =
            compose_samples(user.clone(), effect.clone(), 0.2, false, 0.4, Some(4));
        assert_eq!(output, user);
        assert_eq!(scratch, effect);
        assert_eq!(info.plugin_latency_secs, 0.2);
        let (output, scratch, info) =
            compose_samples(user, effect.clone(), 0.2, true, 0.4, Some(5));
        assert_eq!(output, effect);
        assert_eq!(scratch, vec![0.3, -0.3]);
        assert_eq!(info.effetune_generation, Some(5));
    }
}

#[cfg(test)]
mod latency_limit_tests {
    use super::*;
    #[test]
    fn seconds_round_up_exactly_without_float_error() {
        assert_eq!(latency_hundredths(0, 48_000, 96_096, 48_000), 201);
        assert_eq!(latency_hundredths(0, 48_000, 107_520, 48_000), 224);
        assert_eq!(latency_hundredths(44_100, 44_100, 59_520, 48_000), 224);
        assert!(latency_text(224, false).contains("2.24 秒"));
    }
    #[test]
    fn transitions_notify_once_and_leaving_running_is_not_recovery() {
        let mut previous = false;
        assert_eq!(latency_transition(&mut previous, Some(true)), Some(true));
        assert_eq!(latency_transition(&mut previous, Some(true)), None);
        assert_eq!(latency_transition(&mut previous, Some(false)), Some(false));
        assert_eq!(latency_transition(&mut previous, Some(false)), None);
        assert_eq!(latency_transition(&mut previous, Some(true)), Some(true));
        assert_eq!(latency_transition(&mut previous, None), None);
        assert!(!previous);
    }
}
