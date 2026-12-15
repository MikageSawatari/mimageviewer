#![cfg(windows)]

use super::*;
use crate::settings::{UiFontSelection, UiFontSettings};
use std::time::{Duration, Instant};

const TRIALS: usize = 3;

fn meiryo_settings() -> UiFontSettings {
    let path = std::path::PathBuf::from(r"C:\Windows\Fonts\meiryo.ttc");
    let mut database = fontdb::Database::new();
    database.load_font_file(&path).unwrap_or_else(|error| {
        panic!("timing requires the Windows Meiryo collection at {path:?}: {error}")
    });
    let face_index = database
        .faces()
        .find(|face| {
            face.style == fontdb::Style::Normal
                && face
                    .families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("Meiryo"))
        })
        .map(|face| face.index)
        .expect("timing requires an upright Meiryo face in meiryo.ttc");
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|error| panic!("timing requires readable Meiryo bytes: {error}"));
    assert!(
        selected_face_is_eligible(&bytes, face_index),
        "Meiryo face {face_index} must be eligible as a Japanese UI primary"
    );
    UiFontSettings {
        selection: UiFontSelection::Face {
            display_name: "Meiryo".to_owned(),
            path,
            face_index,
            post_script_name: String::new(),
        },
        vertical_adjust: 0.0,
    }
}

fn print_summary(label: &str, mut samples: [Duration; TRIALS]) {
    samples.sort_unstable();
    eprintln!(
        "ui_fonts timing {label}: samples={} min_ms={:.3} median_ms={:.3}",
        samples.len(),
        samples[0].as_secs_f64() * 1000.0,
        samples[samples.len() / 2].as_secs_f64() * 1000.0,
    );
}

/// Run alone in a nextest process. Resetting the definitions cache does not
/// flush Windows filesystem/standby caches or make disk reads OS-cold.
#[test]
#[ignore = "Windows font timing; run explicitly with nextest --run-ignored ignored-only --nocapture"]
fn measure_font_definitions_builds() {
    let default_settings = UiFontSettings::default();
    let meiryo_settings = meiryo_settings();
    assert_ne!(
        font_settings_cache_key(&default_settings),
        font_settings_cache_key(&meiryo_settings),
        "the second definitions build must use a different settings key"
    );
    eprintln!(
        "ui_fonts timing: {TRIALS} trials; a=default definitions with cold process \
         definitions cache; b=Meiryo definitions with a different settings key. \
         Both builds include font-file reads. Resets do not flush OS/disk caches; Meiryo \
         eligibility is checked before timing."
    );
    let mut initial_samples = [Duration::ZERO; TRIALS];
    let mut second_samples = [Duration::ZERO; TRIALS];

    for trial in 0..TRIALS {
        clear_font_caches_for_measurement();
        let started = Instant::now();
        let initial = base_font_definitions_cached(&default_settings);
        initial_samples[trial] = started.elapsed();
        for required in ["japanese", "emoji"] {
            assert!(
                initial.font_data.contains_key(required),
                "timing requires Windows {required} font; the default build omitted it"
            );
        }

        let started = Instant::now();
        let second = base_font_definitions_cached(&meiryo_settings);
        second_samples[trial] = started.elapsed();
        let primary = second
            .font_data
            .get("ui_primary")
            .expect("timing requires Meiryo to be installed as the selected primary");
        let UiFontSelection::Face { face_index, .. } = &meiryo_settings.selection else {
            unreachable!("Meiryo settings select a face")
        };
        assert_eq!(primary.index, *face_index);
        assert!(second.font_data.contains_key("emoji"));
        std::hint::black_box((&initial, &second));
        drop((initial, second));

        eprintln!(
            "ui_fonts timing trial={}: a_default_cold_process_ms={:.3} \
             b_meiryo_different_settings_ms={:.3}",
            trial + 1,
            initial_samples[trial].as_secs_f64() * 1000.0,
            second_samples[trial].as_secs_f64() * 1000.0,
        );
    }
    clear_font_caches_for_measurement();
    print_summary("a_default_cold_process", initial_samples);
    print_summary("b_meiryo_different_settings", second_samples);
}
