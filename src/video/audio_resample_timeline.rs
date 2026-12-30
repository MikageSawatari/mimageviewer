/// One worker-owned sample timeline. Input timestamps describe decoded input,
/// while output timestamps describe samples already released by swr.
#[derive(Default)]
pub(crate) struct AudioResampleTimeline(pub(super) Option<AudioResamplePosition>);

pub(super) struct AudioResamplePosition {
    pub(super) expected_input_end: f64,
    next_output: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct AudioInputTiming {
    pub(crate) pts_secs: f64,
    pub(crate) synthesized: bool,
    pub(crate) discontinuity: bool,
}

impl AudioResampleTimeline {
    pub(crate) fn input_timing(
        &self,
        raw: Option<f64>,
        timestamp_quantum_secs: f64,
    ) -> AudioInputTiming {
        let Some(position) = self.0.as_ref() else {
            return AudioInputTiming {
                pts_secs: raw.unwrap_or(0.0),
                synthesized: raw.is_none(),
                discontinuity: false,
            };
        };
        // Container timestamps may round each frame to a declared time-base tick.
        // This tolerance comes from that precision, not an arbitrary wall-time guard.
        let quantum = timestamp_quantum_secs.abs();
        let tolerance = quantum + f64::EPSILON * position.expected_input_end.abs().max(1.0) * 4.0;
        match raw {
            Some(pts) if pts > position.expected_input_end + tolerance => AudioInputTiming {
                pts_secs: pts,
                synthesized: false,
                discontinuity: true,
            },
            Some(pts) if pts >= position.expected_input_end - tolerance => AudioInputTiming {
                pts_secs: position.expected_input_end,
                synthesized: false,
                discontinuity: false,
            },
            // WMA Pro can repeat zero timestamps after its first valid frame.
            _ => AudioInputTiming {
                pts_secs: position.expected_input_end,
                synthesized: true,
                discontinuity: false,
            },
        }
    }

    pub(crate) fn accept_input(
        &mut self,
        timing: AudioInputTiming,
        frames: usize,
        input_rate: u32,
    ) {
        let position = self.0.get_or_insert(AudioResamplePosition {
            expected_input_end: timing.pts_secs,
            next_output: timing.pts_secs,
        });
        position.expected_input_end = timing.pts_secs + frames as f64 / input_rate as f64;
    }

    pub(crate) fn output_pts(&self) -> Option<f64> {
        self.0.as_ref().map(|position| position.next_output)
    }

    pub(crate) fn advance_output(&mut self, frames: usize, output_rate: u32) {
        let position = self
            .0
            .as_mut()
            .expect("output follows accepted audio input");
        position.next_output += frames as f64 / output_rate as f64;
    }
}
