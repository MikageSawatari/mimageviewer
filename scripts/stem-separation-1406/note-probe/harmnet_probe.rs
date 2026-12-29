//! harmnet-probe <mono-48k.f32> <out.f32>: per 20 ms frame, mIV's keyboard probabilities (oldest head, age 8).
#[path = "../../../../claude-worktree/mimageviewer/stem-fission-1406-e88ec4/crates/music-core/src/pitch.rs"]
#[allow(dead_code)]
mod pitch;
use std::io::Write;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut x: Vec<f32> = std::fs::read(&args[1]).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    x.resize(x.len() + 48_000, 0.0);
    let mut tracker = pitch::HarmNetTracker::new(48_000);
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[2]).unwrap());
    for end in (pitch::HARMNET_HOP_SAMPLES..=x.len()).step_by(pitch::HARMNET_HOP_SAMPLES) {
        tracker.push_frame(&x[end.saturating_sub(pitch::HARMNET_LONG_WINDOW_SAMPLES)..end]);
        for head in [0usize, 3] {
            for p in tracker.probabilities(head) { out.write_all(&p.to_le_bytes()).unwrap(); }
        }
    }
}
