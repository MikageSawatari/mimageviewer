//! Post-decode bass inference. The scope owner is the sole snapshot publisher.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use music_core::bass::{TimelineBassSegment, TimelineBassTrack, calculate_timeline_bass_segment};

const PUBLICATION_INTERVAL: Duration = Duration::from_millis(250);

struct BassPublisher {
    track: TimelineBassTrack,
    remaining: usize,
    last_publication: Duration,
}

impl BassPublisher {
    fn new(track: TimelineBassTrack) -> Self {
        Self {
            remaining: track.segment_count(),
            track,
            last_publication: Duration::ZERO,
        }
    }

    fn accept(
        &mut self,
        segment: TimelineBassSegment,
        elapsed: Duration,
    ) -> Option<Arc<TimelineBassTrack>> {
        if !self.track.merge_segment(segment) {
            return None;
        }
        self.remaining -= 1;
        if self.remaining == 0
            || elapsed.saturating_sub(self.last_publication) >= PUBLICATION_INTERVAL
        {
            self.last_publication = elapsed;
            Some(Arc::new(self.track.clone()))
        } else {
            None
        }
    }
}

/// Called after successful decode and required TimelineComplete publication when bass is needed.
pub(super) fn run(
    pcm: &crate::ui_music_spectrum::MusicPcm,
    cancel: &AtomicBool,
    run_id: u64,
    threads: usize, // §1.1162: the open-time setting owns the worker count.
    mut publish: impl FnMut(Arc<TimelineBassTrack>) -> bool,
) {
    // §1.1162: sum inference time only while perf logging is enabled; no extra locks.
    let perf_enabled = crate::perf::is_enabled();
    let perf_started = perf_enabled.then(Instant::now);
    let busy_us = AtomicU64::new(0);
    let mut segments_done = 0_usize;
    let mut publications = 0_u64;
    pcm.with_prefix(|samples, rate| {
        let mut publisher = BassPublisher::new(TimelineBassTrack::new(samples.len() / 2, rate));
        let segments = perf_enabled.then(|| publisher.track.segment_count());
        let frames = perf_enabled.then(|| publisher.track.frame_count());
        let emit_start = |spawned: usize| {
            if perf_enabled {
                crate::perf::event(
                    "music_analysis",
                    "bass_start",
                    None,
                    run_id,
                    &[
                        ("run_id", run_id.into()),
                        ("threads", threads.into()),
                        ("spawned", spawned.into()),
                        ("segments", segments.into()),
                        ("frames", frames.into()),
                    ],
                );
            }
        };
        if publisher.remaining == 0 || cancel.load(Ordering::Relaxed) {
            emit_start(0);
            return;
        }
        let count = publisher.remaining;
        let next = AtomicUsize::new(0);
        let started = Instant::now();
        let mut publish_counted = |snapshot| {
            if perf_enabled {
                publications += 1;
            }
            publish(snapshot)
        };
        std::thread::scope(|scope| {
            let (tx, rx) = mpsc::channel();
            let mut spawned_count = 0_usize;
            for worker in 0..threads {
                let tx = tx.clone();
                let next = &next;
                let busy_us = &busy_us;
                let spawned = std::thread::Builder::new()
                    .name(format!("miv-music-bass-{worker}"))
                    .spawn_scoped(scope, move || {
                        crate::similar_index::lower_current_thread_priority();
                        while !cancel.load(Ordering::Relaxed) {
                            let segment = next.fetch_add(1, Ordering::Relaxed);
                            if segment >= count {
                                break;
                            }
                            let busy_started = perf_enabled.then(Instant::now);
                            let result =
                                calculate_timeline_bass_segment(samples, rate, segment, &|| {
                                    cancel.load(Ordering::Relaxed)
                                });
                            if let Some(started) = busy_started {
                                busy_us.fetch_add(
                                    started.elapsed().as_micros() as u64,
                                    Ordering::Relaxed,
                                );
                            }
                            let Some(result) = result else {
                                break;
                            };
                            if cancel.load(Ordering::Relaxed) || tx.send(result).is_err() {
                                break;
                            }
                        }
                    });
                if let Err(error) = spawned {
                    log::warn!("music bass worker could not start: {error}");
                } else if perf_enabled {
                    spawned_count += 1;
                }
            }
            emit_start(spawned_count);
            drop(tx);
            for segment in rx {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(snapshot) = publisher.accept(segment, started.elapsed()) {
                    if cancel.load(Ordering::Relaxed) || !publish_counted(snapshot) {
                        break;
                    }
                }
            }
        });
        if perf_enabled {
            segments_done = count - publisher.remaining;
        }
    });
    if let Some(started) = perf_started {
        crate::perf::event(
            "music_analysis",
            "bass_done",
            None,
            run_id,
            &[
                ("run_id", run_id.into()),
                ("ms", (started.elapsed().as_secs_f64() * 1000.0).into()),
                ("segments_done", segments_done.into()),
                ("cancelled", cancel.load(Ordering::Relaxed).into()),
                ("publications", publications.into()),
                (
                    "busy_ms",
                    (busy_us.load(Ordering::Relaxed) as f64 / 1000.0).into(),
                ),
            ],
        );
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use music_core::bass::BassEstimate;

    pub(in crate::app) fn complete_bass_for_lru_test() -> Arc<TimelineBassTrack> {
        let mut track = TimelineBassTrack::new(960, 48_000);
        let count = track.frame_count();
        assert!(track.merge_segment(TimelineBassSegment {
            segment_index: 0,
            chroma: vec![[0.0; 12]; count],
            estimates: vec![BassEstimate::default(); count],
        }));
        assert_eq!(track.computed_frames(), count);
        Arc::new(track)
    }

    #[test]
    fn music_bass_threads_1162_off_worker_never_sends_bass_even_when_stale() {
        use super::super::MusicAnalysisMsg;
        let path = std::path::Path::new("testdata/audio-tail/tail30ms.wav");
        for (want_analysis, hit_meta) in [(true, None), (false, Some((0, 1)))] {
            let (tx, rx) = mpsc::channel();
            super::super::run_music_analysis(
                path,
                0,
                &AtomicBool::new(false),
                &tx,
                want_analysis,
                false,
                crate::settings::MusicBassAnalysis::Off.worker_count(),
                hit_meta,
                0,
            );
            drop(tx);
            let mut timeline = false;
            let mut pcm = false;
            for message in rx {
                match message {
                    MusicAnalysisMsg::Bass(_) => panic!("Off must not compute bass"),
                    MusicAnalysisMsg::TimelineComplete { .. } => timeline = true,
                    MusicAnalysisMsg::Pcm(_) => pcm = true,
                    MusicAnalysisMsg::Timeline(Err(error)) => panic!("decode: {error}"),
                    _ => {}
                }
            }
            assert!(timeline && pcm);
        }
    }

    #[test]
    fn music_bass_threads_1162_one_and_four_workers_produce_identical_tracks() {
        // §1.1162: two independent segments, with audible changing bass and harmonics.
        // §1.1455: a segment is 20 s and cannot be shortened, so the second one is
        // only 1 s. With four workers it finishes first and merges out of order.
        let rate = 48_000;
        let segment_secs = 20;
        let frames = (segment_secs + 1) * rate as usize;
        let pcm = crate::ui_music_spectrum::MusicPcm::with_capacity(rate, frames);
        let samples: Vec<f32> = (0..frames)
            .flat_map(|frame| {
                let frequency = match frame / rate as usize {
                    0..10 => 110.0,
                    10..20 => 146.832,
                    _ => 98.0,
                };
                let phase = std::f32::consts::TAU * frequency * frame as f32 / rate as f32;
                let sample = phase.sin() * 0.3 + (phase * 2.0).sin() * 0.1;
                [sample, sample]
            })
            .collect();
        pcm.append(&samples).unwrap();
        pcm.mark_complete();
        let analyze = |threads| {
            let mut final_track = None;
            run(&pcm, &AtomicBool::new(false), 0, threads, |snapshot| {
                final_track = Some(snapshot);
                true
            });
            let track = final_track.unwrap();
            assert_eq!(track.segment_count(), 2);
            assert_eq!(track.computed_frames(), track.frame_count());
            track
        };
        // The two runs share only the read-locked PCM, so they can overlap.
        let tracks = std::thread::scope(|scope| {
            let one = scope.spawn(|| analyze(1));
            let four = analyze(4);
            [one.join().unwrap(), four]
        });
        // Silence would compare equal without checking anything.
        for time in [5.0, 15.0, segment_secs as f64 + 0.5] {
            assert_ne!(tracks[0].at_secs(time).unwrap().midi, 0, "{time} s");
        }
        assert_eq!(tracks[0].frame_count(), tracks[1].frame_count());
        for frame in 0..tracks[0].frame_count() {
            let time = (frame as f64 * 0.02).min(tracks[0].duration_secs().next_down());
            assert_eq!(
                tracks[0].at_secs(time).unwrap(),
                tracks[1].at_secs(time).unwrap()
            );
            assert_eq!(
                tracks[0].chroma_at_secs(time).unwrap(),
                tracks[1].chroma_at_secs(time).unwrap()
            );
        }
    }

    #[test]
    fn music_bass_threads_1162_workers_finish_every_segment_beyond_their_count() {
        // Inference is skipped at unsupported rates, so many segments cost nothing.
        // 80 s rounds up to 4001 frames: four full segments and a one-frame tail.
        let rate = 8_000;
        let frames = 80 * rate as usize;
        let pcm = crate::ui_music_spectrum::MusicPcm::with_capacity(rate, frames);
        pcm.append(&vec![0.1; frames * 2]).unwrap();
        pcm.mark_complete();
        for threads in [1, 2, 4] {
            let mut final_track = None;
            run(&pcm, &AtomicBool::new(false), 0, threads, |snapshot| {
                final_track = Some(snapshot);
                true
            });
            let track = final_track.unwrap();
            assert_eq!(track.segment_count(), 5);
            assert_eq!(track.frame_count(), 4001);
            assert_eq!(track.computed_frames(), 4001, "{threads} workers");
        }
    }

    #[test]
    fn music_bass_threads_1162_ensure_off_hides_cached_bass_and_preserves_lru() {
        use super::super::{FsCacheEntry, MusicAnalysisCacheEntry, MusicAnalysisKey};
        use crate::settings::MusicBassAnalysis;
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("off-cached.wav");
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(1, 1);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 1,
            },
        );
        let key = MusicAnalysisKey {
            path: crate::adjustment_db::normalize_path(&path),
            stream_index: 1,
            mtime: 1,
            size: 1,
        };
        let bass = complete_bass_for_lru_test();
        app.music_analysis_lru_insert(
            key.clone(),
            MusicAnalysisCacheEntry {
                timeline: Arc::new(music_core::TimelineAnalysis::default()),
                bass: Some(bass.clone()),
            },
        );
        app.settings.music_bass_analysis = MusicBassAnalysis::Off;
        app.ensure_music_analysis(0, &path, Some((1, 1)));
        assert!(app.music_bass.is_none());
        assert!(!app.music_analysis_pending.as_ref().unwrap().bass_from_cache);
        assert!(Arc::ptr_eq(
            app.music_analysis_lru_get(&key)
                .unwrap()
                .bass
                .as_ref()
                .unwrap(),
            &bass
        ));
        app.settings.music_bass_analysis = MusicBassAnalysis::Light;
        app.ensure_music_analysis(0, &path, Some((1, 1)));
        assert!(app.music_bass.is_none()); // same source retains the open-time choice
        app.clear_music_view_state();
        app.ensure_music_analysis(0, &path, Some((1, 1)));
        assert!(Arc::ptr_eq(app.music_bass.as_ref().unwrap(), &bass));
        assert!(app.music_analysis_pending.as_ref().unwrap().bass_from_cache);
        app.cancel_music_analysis();
    }

    #[test]
    fn music_bass_lru_1162_worker_cached_and_stale_metadata() {
        use super::super::MusicAnalysisMsg;
        let path = std::path::Path::new("testdata/audio-tail/tail30ms.wav");
        let meta = std::fs::metadata(path).unwrap();
        let mtime = crate::ui_helpers::mtime_secs(&meta);
        let size = meta.len() as i64;
        for stale in [false, true] {
            let (tx, rx) = mpsc::channel();
            super::super::run_music_analysis(
                path,
                0,
                &AtomicBool::new(false),
                &tx,
                false,
                false,
                4,
                Some((mtime, size + i64::from(stale))),
                0,
            );
            drop(tx);
            let mut timeline = false;
            let mut bass_count = 0;
            let mut pcm = None;
            for message in rx {
                match message {
                    MusicAnalysisMsg::TimelineComplete { .. } => {
                        assert_eq!(bass_count, 0);
                        timeline = true;
                    }
                    MusicAnalysisMsg::Bass(track) => {
                        assert!(timeline);
                        assert_eq!(track.computed_frames(), track.frame_count());
                        bass_count += 1;
                    }
                    MusicAnalysisMsg::Pcm(value) => pcm = Some(value),
                    MusicAnalysisMsg::Timeline(Err(error)) => panic!("decode: {error}"),
                    _ => {}
                }
            }
            assert_eq!(timeline, stale);
            assert_eq!(bass_count, usize::from(stale));
            pcm.unwrap()
                .with_prefix(|samples, _| assert!(!samples.is_empty()));
        }
    }

    #[test]
    fn music_bass_lru_1162_ensure_restores_pair_and_marks_cached_worker() {
        use super::super::{FsCacheEntry, MusicAnalysisCacheEntry, MusicAnalysisKey};
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("cached-music.wav");
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(1, 1);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 1,
            },
        );
        let key = MusicAnalysisKey {
            path: crate::adjustment_db::normalize_path(&path),
            stream_index: 1,
            mtime: 1,
            size: 1,
        };
        let timeline = Arc::new(music_core::TimelineAnalysis::default());
        let bass = complete_bass_for_lru_test();
        app.music_analysis_lru_insert(
            key.clone(),
            MusicAnalysisCacheEntry {
                timeline: timeline.clone(),
                bass: Some(bass.clone()),
            },
        );
        let version = app.music_analysis_version;
        app.ensure_music_analysis(0, &path, Some((1, 1)));
        assert!(Arc::ptr_eq(app.music_analysis.as_ref().unwrap(), &timeline));
        assert!(Arc::ptr_eq(app.music_bass.as_ref().unwrap(), &bass));
        // Existing source reset + one shared timeline/bass installation, no extra bass version.
        assert_eq!(app.music_analysis_version, version + 2);
        let pending = app.music_analysis_pending.as_ref().unwrap();
        assert!(pending.bass_from_cache); // same !want_bass used by the worker spawn
        assert!(pending.lru_key.as_ref() == Some(&key));
        app.cancel_music_analysis();
    }

    #[test]
    fn music_bass_lru_1162_ensure_restores_timeline_without_cached_bass() {
        use super::super::{FsCacheEntry, MusicAnalysisCacheEntry, MusicAnalysisKey};
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("cached-timeline-only.wav");
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(1, 1);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 1,
            },
        );
        let key = MusicAnalysisKey {
            path: crate::adjustment_db::normalize_path(&path),
            stream_index: 1,
            mtime: 1,
            size: 1,
        };
        let timeline = Arc::new(music_core::TimelineAnalysis::default());
        app.music_analysis_lru_insert(
            key.clone(),
            MusicAnalysisCacheEntry {
                timeline: timeline.clone(),
                bass: None,
            },
        );
        app.ensure_music_analysis(0, &path, Some((1, 1)));
        assert!(Arc::ptr_eq(app.music_analysis.as_ref().unwrap(), &timeline));
        assert!(app.music_bass.is_none());
        let pending = app.music_analysis_pending.as_ref().unwrap();
        assert!(!pending.bass_from_cache); // §1.1162: worker must calculate missing bass.
        assert!(pending.lru_key.as_ref() == Some(&key));
        app.cancel_music_analysis();
    }

    // §1.1162: install the optimistic pair before a worker reports a rebuilt timeline.
    fn cached_bass_poll_for_lru_test(
        app: &mut super::super::App,
        path: std::path::PathBuf,
    ) -> (
        mpsc::Sender<super::super::MusicAnalysisMsg>,
        super::super::MusicAnalysisKey,
        Arc<TimelineBassTrack>,
    ) {
        use super::super::{
            FsCacheEntry, MusicAnalysisCacheEntry, MusicAnalysisKey, MusicAnalysisPending,
        };
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(1, 1);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 1,
            },
        );
        let source = app.music_analysis_source_for_player(0).unwrap();
        app.music_analysis_source = Some(source.clone());
        let key = MusicAnalysisKey {
            path: crate::adjustment_db::normalize_path(&path),
            stream_index: 1,
            mtime: 1,
            size: 1,
        };
        let timeline = Arc::new(music_core::TimelineAnalysis::default());
        let bass = complete_bass_for_lru_test();
        app.music_analysis_lru_insert(
            key.clone(),
            MusicAnalysisCacheEntry {
                timeline: timeline.clone(),
                bass: Some(bass.clone()),
            },
        );
        app.set_music_analysis(Some(timeline));
        app.music_bass = Some(bass.clone());
        let (tx, rx) = mpsc::channel();
        app.music_analysis_pending = Some(MusicAnalysisPending {
            source,
            lru_key: Some(key.clone()),
            bass_from_cache: true,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        (tx, key, bass)
    }

    #[test]
    fn music_bass_threads_1162_poll_preserves_same_key_completed_bass_without_display() {
        use super::super::{MusicAnalysisCacheEntry, MusicAnalysisMsg};
        use crate::settings::MusicBassAnalysis;
        for mode in [
            MusicBassAnalysis::Off,
            MusicBassAnalysis::Light,
            MusicBassAnalysis::Fast,
        ] {
            let mut app = super::super::tests::phase_c_support::setup_app();
            let path = app.tmp.path().join("rebuilt-same-key.wav");
            let (tx, key, bass) = cached_bass_poll_for_lru_test(&mut app, path);
            app.settings.music_bass_analysis = mode;
            if mode == MusicBassAnalysis::Off {
                app.music_bass = None;
            }
            let pending = app.music_analysis_pending.as_mut().unwrap();
            // Off misses the optimistic lookup; Light/Fast also cover stale-display retirement.
            pending.lru_key = None;
            pending.bass_from_cache = mode != MusicBassAnalysis::Off;
            let mut other_key = key.clone();
            other_key.path.push_str(".other");
            app.music_analysis_lru_insert(
                other_key.clone(),
                MusicAnalysisCacheEntry {
                    timeline: Arc::new(music_core::TimelineAnalysis::default()),
                    bass: None,
                },
            );
            assert!(app.music_analysis_lru[0].0 == other_key);
            tx.send(MusicAnalysisMsg::TimelineComplete {
                analysis: music_core::TimelineAnalysis::default(),
                meta: Some((key.mtime, key.size)),
            })
            .unwrap();
            app.poll_music_analysis(&egui::Context::default());
            assert!(app.music_bass.is_none());
            let pending = app.music_analysis_pending.as_ref().unwrap();
            assert!(!pending.bass_from_cache);
            assert!(pending.lru_key.as_ref() == Some(&key));
            assert_eq!(app.music_analysis_lru.len(), 2);
            assert!(app.music_analysis_lru[0].0 == key);
            assert!(app.music_analysis_lru[1].0 == other_key);
            assert!(Arc::ptr_eq(
                app.music_analysis_lru[0].1.bass.as_ref().unwrap(),
                &bass
            ));
            assert!(Arc::ptr_eq(
                app.music_analysis.as_ref().unwrap(),
                &app.music_analysis_lru[0].1.timeline
            ));
        }
    }

    #[test]
    fn music_bass_threads_1162_poll_off_does_not_carry_bass_to_different_metadata() {
        use super::super::MusicAnalysisMsg;
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("rebuilt-new-mtime.wav");
        let (tx, old_key, bass) = cached_bass_poll_for_lru_test(&mut app, path);
        app.settings.music_bass_analysis = crate::settings::MusicBassAnalysis::Off;
        app.music_bass = None;
        let pending = app.music_analysis_pending.as_mut().unwrap();
        pending.lru_key = None;
        pending.bass_from_cache = false;
        let mut new_key = old_key.clone();
        new_key.mtime += 1;
        tx.send(MusicAnalysisMsg::TimelineComplete {
            analysis: music_core::TimelineAnalysis::default(),
            meta: Some((new_key.mtime, new_key.size)),
        })
        .unwrap();
        app.poll_music_analysis(&egui::Context::default());
        assert!(app.music_bass.is_none());
        assert_eq!(app.music_analysis_lru.len(), 2);
        assert!(app.music_analysis_lru[0].0 == new_key);
        assert!(app.music_analysis_lru[0].1.bass.is_none());
        assert!(app.music_analysis_lru[1].0 == old_key);
        assert!(Arc::ptr_eq(
            app.music_analysis_lru[1].1.bass.as_ref().unwrap(),
            &bass
        ));
        let pending = app.music_analysis_pending.as_ref().unwrap();
        assert!(!pending.bass_from_cache);
        assert!(pending.lru_key.as_ref() == Some(&new_key));
    }

    #[test]
    fn music_bass_lru_1162_poll_partial_drops_cached_bass_and_rekeys_complete() {
        use super::super::MusicAnalysisMsg;
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("stale-partial.wav");
        let (tx, old_key, old_bass) = cached_bass_poll_for_lru_test(&mut app, path);
        let ctx = egui::Context::default();
        let version = app.music_analysis_version;
        tx.send(MusicAnalysisMsg::Timeline(Ok(
            music_core::TimelineAnalysis::default(),
        )))
        .unwrap();
        app.poll_music_analysis(&ctx);
        assert!(app.music_analysis.is_some());
        assert!(app.music_bass.is_none());
        assert_eq!(app.music_analysis_version, version + 1);
        let pending = app.music_analysis_pending.as_ref().unwrap();
        assert!(!pending.bass_from_cache);
        assert!(pending.lru_key.is_none());

        tx.send(MusicAnalysisMsg::TimelineComplete {
            analysis: music_core::TimelineAnalysis::default(),
            meta: Some((2, 2)),
        })
        .unwrap();
        app.poll_music_analysis(&ctx);
        let mut new_key = old_key.clone();
        new_key.mtime = 2;
        new_key.size = 2;
        let pending = app.music_analysis_pending.as_ref().unwrap();
        assert!(pending.lru_key.as_ref() == Some(&new_key));
        assert_eq!(app.music_analysis_version, version + 2);

        let new_bass = complete_bass_for_lru_test();
        tx.send(MusicAnalysisMsg::Bass(new_bass.clone())).unwrap();
        app.poll_music_analysis(&ctx);
        assert!(Arc::ptr_eq(app.music_bass.as_ref().unwrap(), &new_bass));
        assert_eq!(app.music_analysis_version, version + 3);
        assert!(Arc::ptr_eq(
            app.music_analysis_lru_get(&new_key)
                .unwrap()
                .bass
                .as_ref()
                .unwrap(),
            &new_bass,
        ));
        assert!(Arc::ptr_eq(
            app.music_analysis_lru_get(&old_key)
                .unwrap()
                .bass
                .as_ref()
                .unwrap(),
            &old_bass,
        ));
    }

    #[test]
    fn music_bass_lru_1162_poll_error_drops_cached_bass_and_key() {
        use super::super::MusicAnalysisMsg;
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("stale-error.wav");
        let (tx, _, _) = cached_bass_poll_for_lru_test(&mut app, path);
        let version = app.music_analysis_version;
        tx.send(MusicAnalysisMsg::Timeline(Err("decode failed".into())))
            .unwrap();
        app.poll_music_analysis(&egui::Context::default());
        assert!(app.music_bass.is_none());
        assert!(app.music_analysis.is_none());
        assert_eq!(app.music_analysis_error.as_deref(), Some("decode failed"));
        assert_eq!(app.music_analysis_version, version + 1);
        let pending = app.music_analysis_pending.as_ref().unwrap();
        assert!(!pending.bass_from_cache);
        assert!(pending.lru_key.is_none());
    }

    #[test]
    fn music_bass_lru_1162_poll_attaches_complete_only_and_clears_stale_bass() {
        use super::super::{
            FsCacheEntry, MusicAnalysisCacheEntry, MusicAnalysisKey, MusicAnalysisMsg,
            MusicAnalysisPending,
        };
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("bass-cache-poll.mkv");
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(1, 1);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 1,
            },
        );
        let source = app.music_analysis_source_for_player(0).unwrap();
        app.music_analysis_source = Some(source.clone());
        let key = MusicAnalysisKey {
            path: crate::adjustment_db::normalize_path(&path),
            stream_index: 1,
            mtime: 1,
            size: 1,
        };
        app.music_analysis_lru_insert(
            key.clone(),
            MusicAnalysisCacheEntry {
                timeline: Arc::new(music_core::TimelineAnalysis::default()),
                bass: None,
            },
        );
        let (tx, rx) = mpsc::channel();
        app.music_analysis_pending = Some(MusicAnalysisPending {
            source,
            lru_key: Some(key.clone()),
            bass_from_cache: false,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        let ctx = egui::Context::default();
        let mut partial = TimelineBassTrack::new(40 * 48_000, 48_000);
        assert!(partial.merge_segment(TimelineBassSegment {
            segment_index: 0,
            chroma: vec![[0.0; 12]; 1000],
            estimates: vec![BassEstimate::default(); 1000],
        }));
        assert!(partial.computed_frames() < partial.frame_count());
        tx.send(MusicAnalysisMsg::Bass(Arc::new(partial))).unwrap();
        app.poll_music_analysis(&ctx);
        assert!(app.music_analysis_lru_get(&key).unwrap().bass.is_none());

        let bass = complete_bass_for_lru_test();
        tx.send(MusicAnalysisMsg::Bass(bass.clone())).unwrap();
        app.poll_music_analysis(&ctx);
        assert!(Arc::ptr_eq(
            app.music_analysis_lru_get(&key)
                .unwrap()
                .bass
                .as_ref()
                .unwrap(),
            &bass,
        ));

        // A complete snapshot with no timeline key must not attach to an unrelated entry.
        app.music_analysis_pending.as_mut().unwrap().lru_key = None;
        let other = complete_bass_for_lru_test();
        tx.send(MusicAnalysisMsg::Bass(other)).unwrap();
        app.poll_music_analysis(&ctx);
        assert!(Arc::ptr_eq(
            app.music_analysis_lru_get(&key)
                .unwrap()
                .bass
                .as_ref()
                .unwrap(),
            &bass,
        ));

        app.music_bass = Some(bass);
        app.music_analysis_pending.as_mut().unwrap().bass_from_cache = true;
        let version = app.music_analysis_version;
        tx.send(MusicAnalysisMsg::TimelineComplete {
            analysis: music_core::TimelineAnalysis::default(),
            meta: Some((2, 2)),
        })
        .unwrap();
        app.poll_music_analysis(&ctx);
        assert!(app.music_bass.is_none());
        assert_eq!(app.music_analysis_version, version + 1);
        let mut fresh_key = key.clone();
        fresh_key.mtime = 2;
        fresh_key.size = 2;
        let pending = app.music_analysis_pending.as_ref().unwrap();
        assert!(pending.lru_key.as_ref() == Some(&fresh_key));
        assert!(!pending.bass_from_cache);
        assert!(
            app.music_analysis_lru_get(&fresh_key)
                .unwrap()
                .bass
                .is_none()
        );
        let fresh_bass = complete_bass_for_lru_test();
        tx.send(MusicAnalysisMsg::Bass(fresh_bass.clone())).unwrap();
        app.poll_music_analysis(&ctx);
        assert!(Arc::ptr_eq(
            app.music_analysis_lru_get(&fresh_key)
                .unwrap()
                .bass
                .as_ref()
                .unwrap(),
            &fresh_bass,
        ));
        tx.send(MusicAnalysisMsg::TimelineComplete {
            analysis: music_core::TimelineAnalysis::default(),
            meta: None,
        })
        .unwrap();
        app.poll_music_analysis(&ctx);
        assert!(
            app.music_analysis_pending
                .as_ref()
                .unwrap()
                .lru_key
                .is_none()
        );
    }

    #[test]
    fn music_bass_lru_1162_perf_events_cover_each_stage() {
        // The real writer/clock are process-global OnceLocks: isolate this fixture.
        const CHILD: &str = "MIV_MUSIC_ANALYSIS_1162_PERF_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let module = module_path!().split_once("::").unwrap().1;
            let name = format!("{module}::music_bass_lru_1162_perf_events_cover_each_stage");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let writer = crate::log_writer::test_support::writer(directory.path(), 1024, 1024 * 1024);
        crate::log_writer::test_support::install_global(&writer);
        let path = std::path::Path::new("testdata/audio-tail/tail30ms.wav");
        let meta = std::fs::metadata(path).unwrap();
        let hit_meta = Some((crate::ui_helpers::mtime_secs(&meta), meta.len() as i64));
        let mut runs = Vec::new();
        for (want_analysis, want_bass, threads) in [
            (true, true, 1),
            (false, true, 4),
            (false, false, 1),
            (true, false, 0),
        ] {
            let run_id = super::super::MUSIC_ANALYSIS_RUN_ID.fetch_add(1, Ordering::Relaxed);
            let (tx, _rx) = mpsc::channel();
            super::super::run_music_analysis(
                path,
                0,
                &AtomicBool::new(false),
                &tx,
                want_analysis,
                want_bass,
                threads,
                hit_meta,
                run_id,
            );
            runs.push((run_id, want_analysis, want_bass, threads));
        }
        let cancelled_run_id = super::super::MUSIC_ANALYSIS_RUN_ID.fetch_add(1, Ordering::Relaxed);
        let (tx, _rx) = mpsc::channel();
        super::super::run_music_analysis(
            path,
            0,
            &AtomicBool::new(true),
            &tx,
            true,
            true,
            4,
            hit_meta,
            cancelled_run_id,
        );
        assert!(writer.shutdown());
        let log = std::fs::read_to_string(directory.path().join("perf_events.jsonl")).unwrap();
        let rows: Vec<serde_json::Value> = log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|row: &serde_json::Value| row["cat"] == "music_analysis")
            .collect();
        for (run_id, want_analysis, want_bass, threads) in runs {
            let events: Vec<_> = rows.iter().filter(|row| row["run_id"] == run_id).collect();
            let kinds: Vec<_> = events
                .iter()
                .map(|row| row["kind"].as_str().unwrap())
                .collect();
            let mut expected = vec![
                "probe",
                "decode_done",
                if want_analysis {
                    "timeline_final"
                } else {
                    "skip_analyze"
                },
            ];
            if want_bass {
                expected.extend(["bass_start", "bass_done"]);
            } else {
                expected.push("skip_bass");
            }
            expected.push("end");
            assert_eq!(kinds, expected);
            assert!(
                events
                    .iter()
                    .all(|row| row["seq"] == run_id && row.get("key").is_none())
            );
            assert_eq!(
                events.last().unwrap()["stage"],
                if threads == 0 {
                    "bass_off"
                } else if want_bass {
                    "bass_finished"
                } else {
                    "bass_cached"
                },
            );
            assert_eq!(events.last().unwrap()["cancelled"], false);
            if want_bass {
                let start = events
                    .iter()
                    .find(|row| row["kind"] == "bass_start")
                    .unwrap();
                assert_eq!(start["threads"], threads);
            } else {
                let skip = events
                    .iter()
                    .find(|row| row["kind"] == "skip_bass")
                    .unwrap();
                assert_eq!(skip["reason"], if threads == 0 { "off" } else { "cached" });
            }
        }
        let cancelled_events: Vec<_> = rows
            .iter()
            .filter(|row| row["run_id"] == cancelled_run_id)
            .collect();
        assert_eq!(cancelled_events.len(), 1);
        assert_eq!(cancelled_events[0]["kind"], "end");
        assert_eq!(cancelled_events[0]["stage"], "cancel_before_probe");
        assert_eq!(cancelled_events[0]["cancelled"], true);
        assert_eq!(rows.len(), 23);
    }

    #[test]
    fn music_bass_publication_reversed_completion_is_monotone_and_throttled() {
        // Four full segments. The extra frame needed for EOF rounding is in segment four.
        let track = TimelineBassTrack::new(3_999 * 960, 48_000);
        assert_eq!(track.segment_count(), 4);
        let mut publisher = BassPublisher::new(track);
        let mut previous: Option<Arc<TimelineBassTrack>> = None;
        for (number, millis) in [(2, 250), (0, 251), (3, 500), (1, 501)] {
            let segment = TimelineBassSegment {
                segment_index: number,
                chroma: vec![[number as f32; 12]; 1000],
                estimates: vec![
                    BassEstimate {
                        midi: 40 + number as u8,
                        confidence: 0.75
                    };
                    1000
                ],
            };
            let published = publisher.accept(segment, Duration::from_millis(millis));
            if millis == 251 {
                assert!(published.is_none());
                continue;
            }
            let current = published.unwrap();
            if let Some(old) = previous {
                for frame in 0..4000 {
                    let time = frame as f64 * 0.02;
                    if let Some(value) = old.at_secs(time) {
                        assert_eq!(current.at_secs(time), Some(value));
                        assert_eq!(current.chroma_at_secs(time), old.chroma_at_secs(time));
                    }
                    assert_eq!(
                        current.at_secs(time).is_some(),
                        current.chroma_at_secs(time).is_some()
                    );
                }
            }
            previous = Some(current);
        }
        assert_eq!(publisher.remaining, 0);
    }

    #[test]
    fn music_bass_cancelled_worker_never_publishes() {
        let pcm = crate::ui_music_spectrum::MusicPcm::with_capacity(48_000, 960);
        pcm.append(&vec![0.0; 1920]).unwrap();
        pcm.mark_complete();
        run(&pcm, &AtomicBool::new(true), 0, 4, |_| {
            panic!("cancelled publication")
        });
    }

    #[test]
    fn music_bass_cancel_after_first_snapshot_stops_partial_publication() {
        let pcm = crate::ui_music_spectrum::MusicPcm::with_capacity(48_000, 40 * 48_000);
        pcm.append(&vec![0.0; 40 * 48_000 * 2]).unwrap();
        pcm.mark_complete();
        let cancel = AtomicBool::new(false);
        let mut publications = 0;
        run(&pcm, &cancel, 0, 4, |snapshot| {
            publications += 1;
            assert!(snapshot.computed_frames() > 0);
            assert!(snapshot.computed_frames() < snapshot.frame_count());
            cancel.store(true, Ordering::Relaxed);
            true
        });
        assert_eq!(publications, 1);
    }

    #[test]
    fn music_bass_lru_1162_decode_success_orders_final_before_bass_when_wanted() {
        let path = std::path::Path::new("testdata/audio-tail/tail30ms.wav");
        let meta = std::fs::metadata(path).unwrap();
        let hit_meta = Some((crate::ui_helpers::mtime_secs(&meta), meta.len() as i64));
        for want_analysis in [true, false] {
            let (tx, rx) = mpsc::channel();
            super::super::run_music_analysis(
                path,
                0,
                &AtomicBool::new(false),
                &tx,
                want_analysis,
                true,
                4,
                hit_meta,
                0,
            );
            drop(tx);
            let mut timeline = false;
            let mut bass = 0;
            for message in rx {
                match message {
                    super::super::MusicAnalysisMsg::TimelineComplete { .. } => {
                        assert_eq!(bass, 0);
                        timeline = true;
                    }
                    super::super::MusicAnalysisMsg::Bass(track) => {
                        assert_eq!(timeline, want_analysis);
                        assert!(track.at_secs(0.0).is_some());
                        assert!(track.chroma_at_secs(0.0).is_some());
                        bass += 1;
                    }
                    super::super::MusicAnalysisMsg::Timeline(Err(error)) => {
                        panic!("decode: {error}")
                    }
                    _ => {}
                }
            }
            assert_eq!(bass, 1);
            assert_eq!(timeline, want_analysis);
        }
    }

    #[test]
    fn music_bass_failed_or_cancelled_decode_does_not_start_bass() {
        for cancelled in [false, true] {
            let (tx, rx) = mpsc::channel();
            super::super::run_music_analysis(
                std::path::Path::new("testdata/no-such-music.wav"),
                0,
                &AtomicBool::new(cancelled),
                &tx,
                true,
                true,
                4,
                None,
                0,
            );
            drop(tx);
            for message in rx {
                assert!(!matches!(message, super::super::MusicAnalysisMsg::Bass(_)));
            }
        }
    }

    #[test]
    fn music_bass_poll_coalesces_final_and_four_snapshots_once_and_rejects_old_source() {
        use super::super::{FsCacheEntry, MusicAnalysisMsg, MusicAnalysisPending};
        let mut app = super::super::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("bass-poll.mkv");
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_opened_audio_stream_for_test(1, 1);
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 1,
            },
        );
        let source = app.music_analysis_source_for_player(0).unwrap();
        app.music_analysis_source = Some(source.clone());
        let (tx, rx) = mpsc::channel();
        tx.send(MusicAnalysisMsg::TimelineComplete {
            analysis: music_core::TimelineAnalysis::default(),
            meta: Some((1, 1)),
        })
        .unwrap();
        let mut latest = None;
        for frames in [100, 200, 300, 400] {
            let bass = Arc::new(TimelineBassTrack::new(frames, 48_000));
            tx.send(MusicAnalysisMsg::Bass(bass.clone())).unwrap();
            latest = Some(bass);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        app.music_analysis_pending = Some(MusicAnalysisPending {
            lru_key: None,
            bass_from_cache: false,
            source: source.clone(),
            cancel: cancel.clone(),
            rx,
        });
        let version = app.music_analysis_version;
        app.poll_music_analysis(&egui::Context::default());
        assert_eq!(app.music_analysis_version, version + 1);
        assert!(Arc::ptr_eq(
            app.music_bass.as_ref().unwrap(),
            latest.as_ref().unwrap()
        ));
        assert_eq!(app.music_analysis_lru.len(), 1);

        // Same path, different applied stream/load generation is an old source, not a bass update.
        for stale in ["stream", "load", "path"] {
            let mut old = source.clone();
            match stale {
                "stream" => old.stream_index += 1,
                "load" => old.load_seq += 1,
                _ => old.path = app.tmp.path().join("old.mkv"),
            }
            let (old_tx, old_rx) = mpsc::channel();
            old_tx
                .send(MusicAnalysisMsg::Bass(Arc::new(TimelineBassTrack::new(
                    1, 48_000,
                ))))
                .unwrap();
            let old_cancel = Arc::new(AtomicBool::new(false));
            app.music_analysis_pending = Some(MusicAnalysisPending {
                lru_key: None,
                bass_from_cache: false,
                source: old,
                cancel: old_cancel.clone(),
                rx: old_rx,
            });
            app.poll_music_analysis(&egui::Context::default());
            assert!(old_cancel.load(Ordering::Relaxed));
            assert_eq!(app.music_analysis_version, version + 1);
            assert!(Arc::ptr_eq(
                app.music_bass.as_ref().unwrap(),
                latest.as_ref().unwrap()
            ));
        }
        app.clear_music_view_state();
        assert!(app.music_bass.is_none());
    }
}
