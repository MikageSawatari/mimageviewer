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

pub const MEL_FRAMES: usize = 800;
pub const MEL_BANDS: usize = 128;
const MEL_RATE: usize = 24_000;
const MEL_SAMPLES: usize = 8 * MEL_RATE;
const MEL_FFT: usize = 1024;
const MEL_HOP: usize = 240;
const MEL_PAD: usize = (MEL_FFT - MEL_HOP) / 2;
const RESAMPLE_IN: usize = 147;
const RESAMPLE_OUT: usize = 80;
const RESAMPLE_WIDTH: usize = 12;

/// The nonzero span of a resampling or mel filter.
struct Filter {
    start: usize,
    weights: Vec<f32>,
}

impl Filter {
    fn new(weights: impl Iterator<Item = f64>) -> Self {
        let weights: Vec<_> = weights.map(|w| w as f32).collect();
        let start = weights.iter().position(|&w| w != 0.0).unwrap();
        let end = weights.iter().rposition(|&w| w != 0.0).unwrap() + 1;
        Self {
            start,
            weights: weights[start..end].to_vec(),
        }
    }

    fn apply(&self, input: &[f32]) -> f32 {
        self.weights
            .iter()
            .zip(&input[self.start..self.start + self.weights.len()])
            .map(|(&w, &x)| w * x)
            .sum()
    }
}

/// Frame-major, normalized log-mel input of the four-part model.
/// All tables, FFT plans and work buffers are owned by this processor.
pub struct LogMel {
    resample_filters: Vec<Filter>,
    mel_filters: Vec<Filter>,
    mono: Vec<f32>,
    resampled: Vec<f32>,
    forward: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    buffer: Vec<Complex32>,
    window: Vec<f32>,
    magnitude: Vec<f32>,
    output: Vec<f32>,
}

impl LogMel {
    pub fn new() -> Self {
        use std::f64::consts::{PI, TAU};
        // Torchaudio's default Hann-windowed sinc, 147 input samples to 80 output samples.
        let base = RESAMPLE_OUT as f64 * 0.99;
        let resample_filters = (0..RESAMPLE_OUT)
            .map(|phase| {
                Filter::new((0..2 * RESAMPLE_WIDTH + RESAMPLE_IN).map(|i| {
                    let t = ((i as f64 - RESAMPLE_WIDTH as f64) / RESAMPLE_IN as f64
                        - phase as f64 / RESAMPLE_OUT as f64)
                        * base;
                    if t.abs() >= 6.0 {
                        return 0.0;
                    }
                    let sinc = if t == 0.0 {
                        1.0
                    } else {
                        (PI * t).sin() / (PI * t)
                    };
                    sinc * (PI * t / 12.0).cos().powi(2) * base / RESAMPLE_IN as f64
                }))
            })
            .collect();

        // Librosa's Slaney mel scale and area-normalized triangular filters.
        let log_step = 6.4_f64.ln() / 27.0;
        let max_mel = 15.0 + 12.0_f64.ln() / log_step;
        let edges: Vec<_> = (0..MEL_BANDS + 2)
            .map(|i| {
                let mel = max_mel * i as f64 / (MEL_BANDS + 1) as f64;
                if mel < 15.0 {
                    mel * 200.0 / 3.0
                } else {
                    1000.0 * ((mel - 15.0) * log_step).exp()
                }
            })
            .collect();
        let mel_filters = edges
            .windows(3)
            .map(|edge| {
                let (low, mid, high) = (edge[0], edge[1], edge[2]);
                Filter::new((0..=MEL_FFT / 2).map(|bin| {
                    let hz = bin as f64 * MEL_RATE as f64 / MEL_FFT as f64;
                    ((hz - low) / (mid - low))
                        .min((high - hz) / (high - mid))
                        .max(0.0)
                        * 2.0
                        / (high - low)
                }))
            })
            .collect();

        let forward = FftPlanner::new().plan_fft_forward(MEL_FFT);
        Self {
            resample_filters,
            mel_filters,
            mono: vec![0.0; CHUNK + 2 * RESAMPLE_WIDTH + RESAMPLE_IN],
            resampled: vec![0.0; MEL_SAMPLES],
            scratch: vec![Complex32::default(); forward.get_inplace_scratch_len()],
            forward,
            buffer: vec![Complex32::default(); MEL_FFT],
            window: (0..MEL_FFT)
                .map(|i| (0.5 - 0.5 * (TAU * i as f64 / MEL_FFT as f64).cos()) as f32)
                .collect(),
            magnitude: vec![0.0; MEL_FFT / 2 + 1],
            output: vec![0.0; MEL_FRAMES * MEL_BANDS],
        }
    }

    pub fn process(&mut self, chunk: &[Stereo]) -> &[f32] {
        assert_eq!(chunk.len(), CHUNK);
        // Only the middle is written; the padding stays zero for every chunk.
        for (mono, sample) in self.mono[RESAMPLE_WIDTH..RESAMPLE_WIDTH + CHUNK]
            .iter_mut()
            .zip(chunk)
        {
            *mono = (sample[0] + sample[1]) * 0.5;
        }
        for (group, output) in self.resampled.chunks_exact_mut(RESAMPLE_OUT).enumerate() {
            let input = &self.mono[group * RESAMPLE_IN..];
            for (sample, filter) in output.iter_mut().zip(&self.resample_filters) {
                *sample = filter.apply(input);
            }
        }

        for (frame, output) in self.output.chunks_exact_mut(MEL_BANDS).enumerate() {
            for i in 0..MEL_FFT {
                let index = reflect(
                    (frame * MEL_HOP + i) as isize - MEL_PAD as isize,
                    MEL_SAMPLES,
                );
                self.buffer[i] = Complex32::new(self.resampled[index] * self.window[i], 0.0);
            }
            self.forward
                .process_with_scratch(&mut self.buffer, &mut self.scratch);
            for (magnitude, z) in self.magnitude.iter_mut().zip(&self.buffer) {
                *magnitude = (z.norm_sqr() + 1e-9).sqrt();
            }
            for (value, filter) in output.iter_mut().zip(&self.mel_filters) {
                let energy = f64::from(filter.apply(&self.magnitude));
                let energy = if energy < 1e-5 { 1e-5 } else { energy };
                *value = ((energy.ln() + 4.089994845986366) / 2.0242277159094813) as f32;
            }
        }
        &self.output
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
