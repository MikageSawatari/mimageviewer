use music_core::stem::*;

fn song(samples: usize) -> Vec<Stereo> {
    let mut state = 1u32;
    (0..samples)
        .map(|i| {
            let t = i as f64 / RATE as f64;
            std::array::from_fn(|c| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = f64::from(state) / 2_147_483_648.0 - 1.0;
                (0.5 * (std::f64::consts::TAU * (110.0 + 7.0 * c as f64) * t + 0.3 * c as f64)
                    .sin()
                    + 0.3 * (std::f64::consts::TAU * 1234.5 * t).sin()
                    + 0.1 * noise) as f32
            })
        })
        .collect()
}

fn masks() -> Vec<Complex32> {
    (0..2)
        .flat_map(|c| {
            (0..FRAMES).flat_map(move |f| {
                (0..BINS).map(move |b| {
                    Complex32::new(
                        ((1.0 + 0.5 * (0.1 * f as f64 + c as f64).sin()) / (1.0 + b as f64 / 200.0))
                            as f32,
                        (0.2 * (0.05 * b as f64 + 0.01 * f as f64).cos()) as f32,
                    )
                })
            })
        })
        .collect()
}

fn fixture(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

fn compare(actual: &[f32], expected: &[f32], limit: f64) {
    assert_eq!(actual.len(), expected.len());
    let error: f64 = actual
        .iter()
        .zip(expected)
        .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum();
    let energy: f64 = expected.iter().map(|&b| f64::from(b).powi(2)).sum();
    let db = 10.0 * (error / energy).log10();
    assert!(db <= limit, "relative RMS error {db} dB > {limit} dB");
}

fn slices(samples: &[Stereo], starts: &[usize]) -> Vec<f32> {
    starts
        .iter()
        .flat_map(|&start| {
            (start..start + 2048).flat_map(|i| samples.get(i).copied().unwrap_or_default())
        })
        .collect()
}

#[test]
fn stem_1406_spectrum_and_chunk_reference() {
    let mut stft = Stft::default();
    let chunk = song(CHUNK);
    let z = stft.spectrum(&chunk);
    let mut actual = Vec::new();
    for c in 0..2 {
        for f in [0, 1, 400, 800] {
            for bin in &z[c * PLANE + f * BINS..c * PLANE + (f + 1) * BINS] {
                actual.extend([bin.re, bin.im]);
            }
        }
    }
    compare(
        &actual,
        &fixture(include_bytes!("fixtures/stem/spectrum.bin")),
        -90.0,
    );
    let mut sound = vec![[0.0; 2]; CHUNK];
    stft.sound(&masks(), true, &mut sound);
    compare(
        &slices(&sound, &[0, 176_400, 350_752]),
        &fixture(include_bytes!("fixtures/stem/chunk.bin")),
        -90.0,
    );
}

fn separate(input: &[Stereo], batch: usize, mask: &[Complex32], drop_dc: bool) -> Vec<Vec<Stereo>> {
    let mut stft = Stft::default();
    let mut separator = Separator::new(1);
    let mut result = vec![Vec::new(), Vec::new()];
    let mut process = |chunk: &[Stereo], parts: &mut [Vec<Stereo>]| {
        stft.spectrum(chunk);
        stft.sound(mask, drop_dc, &mut parts[0]);
        Ok::<_, ()>(())
    };
    let mut emit = |parts: &[Vec<Stereo>]| {
        for (out, part) in result.iter_mut().zip(parts) {
            out.extend_from_slice(part);
        }
        Ok(())
    };
    for samples in input.chunks(batch) {
        separator.push(samples, &mut process, &mut emit).unwrap();
    }
    assert!(separator.finish(&mut process, &mut emit).unwrap());
    result
}

#[test]
fn stem_1406_song_reference_streaming() {
    let masks = masks();
    for (len, starts, bytes) in [
        (
            926_100,
            &[0, 316_496, 352_800, 633_996, 800_000, 924_052][..],
            &include_bytes!("fixtures/stem/song-926100.bin")[..],
        ),
        (
            132_300,
            &[0, 60_000, 130_252][..],
            &include_bytes!("fixtures/stem/song-132300.bin")[..],
        ),
        (
            1000,
            &[0][..],
            &include_bytes!("fixtures/stem/song-1000.bin")[..],
        ),
    ] {
        let input = song(len);
        let expected = fixture(bytes);
        for batch in [len, 1, 441, 100_003] {
            let result = separate(&input, batch, &masks, true);
            assert_eq!(result[0].len(), len);
            compare(&slices(&result[0], starts), &expected, -90.0);
        }
    }
}

#[test]
fn stem_1406_identity_short_and_boundary_lengths() {
    let masks = vec![Complex32::new(1.0, 0.0); 2 * PLANE];
    // 282,240 is where the second chunk starts to be needed; the last two reach back to the
    // oldest sample kept for the reflection at the end.
    for len in [
        1, 2, 35_279, 35_280, 282_240, 282_241, 317_520, 352_800, 352_801, 599_761, 917_281,
    ] {
        let input = song(len);
        let result = separate(&input, 100_003, &masks, false);
        assert_eq!(result[0].len(), len);
        assert_eq!(result[1].len(), len);
        let input_flat: Vec<_> = input.iter().flatten().copied().collect();
        compare(
            &result[0].iter().flatten().copied().collect::<Vec<_>>(),
            &input_flat,
            -90.0,
        );
        for ((&original, &voice), &rest) in input.iter().zip(&result[0]).zip(&result[1]) {
            for c in 0..2 {
                assert!(rest[c].abs() < 3.2e-5);
                assert!((voice[c] + rest[c] - original[c]).abs() < 1e-7);
            }
        }
    }
}

#[test]
fn stem_1406_empty_song() {
    let mut separator = Separator::new(1);
    let result = separator
        .finish(
            &mut |_, _| -> Result<(), ()> { panic!("empty input") },
            &mut |_| panic!("empty output"),
        )
        .unwrap();
    assert!(!result);
}
