//! Source-local movement counts used by the waveform view.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlaybackMoves {
    pub moves: u64,
    pub loop_returns: u64,
}

impl PlaybackMoves {
    pub fn record(&mut self, is_loop: bool) {
        if is_loop {
            self.loop_returns = self.loop_returns.wrapping_add(1);
        } else {
            self.moves = self.moves.wrapping_add(1);
        }
    }
}
