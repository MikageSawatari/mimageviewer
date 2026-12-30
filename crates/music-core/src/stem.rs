use std::collections::VecDeque;
use std::sync::Arc;

pub use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

pub type Stereo = [f32; 2];
pub const RATE: usize = 44_100;
pub const CHUNK: usize = 8 * RATE;
pub const FADE: usize = CHUNK / 10;
pub const STEP: usize = CHUNK - FADE;
pub const FFT: usize = 2048;
pub const HOP: usize = 441;
pub const BINS: usize = FFT / 2 + 1;
pub const FRAMES: usize = CHUNK / HOP + 1;
pub const PLANE: usize = FRAMES * BINS;

fn reflect(index: isize, len: usize) -> usize {
    if len == 1 {
        return 0;
    }
    let period = 2 * (len - 1);
    let index = index.rem_euclid(period as isize) as usize;
    index.min(period - index)
}

/// Channel-major complex spectrum; FFT plans, scratch and overlap weights
/// are reused across all parts and chunks.
pub struct Stft {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    buffer: Vec<Complex32>,
    window: Vec<f32>,
    weight: Vec<f32>,
    total: Vec<f32>,
    spectrum: Vec<Complex32>,
}

impl Default for Stft {
    fn default() -> Self {
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(FFT);
        let inverse = planner.plan_fft_inverse(FFT);
        let window: Vec<_> = (0..FFT)
            .map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / FFT as f64).cos()) as f32)
            .collect();
        let mut weight = vec![0.0; CHUNK + FFT];
        for frame in 0..FRAMES {
            for (i, &w) in window.iter().enumerate() {
                weight[frame * HOP + i] += w * w;
            }
        }
        Self {
            scratch: vec![
                Complex32::default();
                forward
                    .get_inplace_scratch_len()
                    .max(inverse.get_inplace_scratch_len())
            ],
            forward,
            inverse,
            buffer: vec![Complex32::default(); FFT],
            window,
            weight,
            total: vec![0.0; CHUNK + FFT],
            spectrum: vec![Complex32::default(); 2 * PLANE],
        }
    }
}

impl Stft {
    pub fn spectrum(&mut self, chunk: &[Stereo]) -> &[Complex32] {
        assert_eq!(chunk.len(), CHUNK);
        for channel in 0..2 {
            for frame in 0..FRAMES {
                for i in 0..FFT {
                    let index = reflect((frame * HOP + i) as isize - (FFT / 2) as isize, CHUNK);
                    self.buffer[i] = Complex32::new(chunk[index][channel] * self.window[i], 0.0);
                }
                self.forward
                    .process_with_scratch(&mut self.buffer, &mut self.scratch);
                let start = channel * PLANE + frame * BINS;
                self.spectrum[start..start + BINS].copy_from_slice(&self.buffer[..BINS]);
            }
        }
        &self.spectrum
    }

    /// Apply one complex mask to the most recently calculated spectrum.
    pub fn sound(&mut self, mask: &[Complex32], drop_dc: bool, output: &mut [Stereo]) {
        assert_eq!(mask.len(), 2 * PLANE);
        assert_eq!(output.len(), CHUNK);
        for channel in 0..2 {
            self.total.fill(0.0);
            for frame in 0..FRAMES {
                let start = channel * PLANE + frame * BINS;
                for i in 0..BINS {
                    self.buffer[i] = self.spectrum[start + i] * mask[start + i];
                }
                if drop_dc {
                    self.buffer[0] = Complex32::default();
                }
                self.buffer[0].im = 0.0;
                self.buffer[FFT / 2].im = 0.0;
                for i in 1..FFT / 2 {
                    self.buffer[FFT - i] = self.buffer[i].conj();
                }
                self.inverse
                    .process_with_scratch(&mut self.buffer, &mut self.scratch);
                for i in 0..FFT {
                    self.total[frame * HOP + i] += self.buffer[i].re * self.window[i] / FFT as f32;
                }
            }
            for (i, sample) in output.iter_mut().enumerate() {
                sample[channel] = self.total[i + FFT / 2] / self.weight[i + FFT / 2];
            }
        }
    }
}

/// Push-driven crossfade. The input deque retains one chunk of history for
/// right reflection and the unprocessed input. Nothing scales with song length.
pub struct Separator {
    input: VecDeque<Stereo>,
    base: usize,
    received: usize,
    next: usize,
    chunk: Vec<Stereo>,
    parts: Vec<Vec<Stereo>>,
    overlap: Vec<Vec<Stereo>>,
    output: Vec<Vec<Stereo>>,
    ramp: Vec<f32>,
}

impl Separator {
    pub fn new(predicted_parts: usize) -> Self {
        assert!(predicted_parts > 0);
        Self {
            input: VecDeque::with_capacity(2 * CHUNK),
            base: 0,
            received: 0,
            next: 0,
            chunk: vec![[0.0; 2]; CHUNK],
            parts: vec![vec![[0.0; 2]; CHUNK]; predicted_parts],
            overlap: vec![vec![[0.0; 2]; FADE]; predicted_parts],
            output: vec![Vec::with_capacity(STEP); predicted_parts + 1],
            ramp: (0..FADE)
                .map(|i| (i as f64 / (FADE - 1) as f64) as f32)
                .collect(),
        }
    }

    pub fn push<E>(
        &mut self,
        mut input: &[Stereo],
        process: &mut impl FnMut(&[Stereo], &mut [Vec<Stereo>]) -> Result<(), E>,
        emit: &mut impl FnMut(&[Vec<Stereo>]) -> Result<(), E>,
    ) -> Result<(), E> {
        while !input.is_empty() {
            let needed = self.next + CHUNK - FADE - self.received;
            let take = input.len().min(needed);
            self.input.extend(&input[..take]);
            self.received += take;
            input = &input[take..];
            if take == needed {
                self.run_chunk(process, emit)?;
            }
        }
        Ok(())
    }

    /// Returns false for an empty song.
    pub fn finish<E>(
        &mut self,
        process: &mut impl FnMut(&[Stereo], &mut [Vec<Stereo>]) -> Result<(), E>,
        emit: &mut impl FnMut(&[Vec<Stereo>]) -> Result<(), E>,
    ) -> Result<bool, E> {
        if self.received == 0 {
            return Ok(false);
        }
        while self.next < self.received + FADE {
            self.run_chunk(process, emit)?;
        }
        Ok(true)
    }

    fn run_chunk<E>(
        &mut self,
        process: &mut impl FnMut(&[Stereo], &mut [Vec<Stereo>]) -> Result<(), E>,
        emit: &mut impl FnMut(&[Vec<Stereo>]) -> Result<(), E>,
    ) -> Result<(), E> {
        for (i, sample) in self.chunk.iter_mut().enumerate() {
            let index = reflect((self.next + i) as isize - FADE as isize, self.received);
            *sample = self.input[index - self.base];
        }
        process(&self.chunk, &mut self.parts)?;
        for part in &mut self.output {
            part.clear();
        }
        // Only the first STEP samples are final; the remaining FADE samples
        // belong to the overlap with the next chunk.
        let start = FADE.saturating_sub(self.next);
        let end = STEP.min(self.received + FADE - self.next);
        for i in start..end {
            let mut residual = self.chunk[i];
            for (part, (overlap, output)) in self
                .parts
                .iter()
                .zip(self.overlap.iter().zip(&mut self.output))
            {
                let mut sample = part[i];
                if i < FADE {
                    for c in 0..2 {
                        sample[c] = sample[c] * self.ramp[i] + overlap[i][c];
                    }
                }
                for c in 0..2 {
                    residual[c] -= sample[c];
                }
                output.push(sample);
            }
            self.output.last_mut().unwrap().push(residual);
        }
        for (part, overlap) in self.parts.iter().zip(&mut self.overlap) {
            for i in 0..FADE {
                let w = self.ramp[FADE - 1 - i];
                overlap[i] = [part[STEP + i][0] * w, part[STEP + i][1] * w];
            }
        }
        emit(&self.output)?;
        self.next += STEP;
        let keep_from = self
            .next
            .saturating_sub(FADE)
            .min(self.received.saturating_sub(CHUNK));
        self.input.drain(..keep_from - self.base);
        self.base = keep_from;
        Ok(())
    }
}
