#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginLoadEntry {
    Startup,
    Rebuild,
    Effetune,
}
pub fn finish_startup_load(
    result: Result<Option<usize>, String>,
    loaded: impl FnOnce(),
    failed: impl FnOnce(String) -> bool,
) -> bool {
    match result {
        Ok(Some(_)) => {
            loaded();
            true
        }
        Ok(None) => false,
        Err(error) => failed(error),
    }
}
pub struct PluginLoad<'a> {
    pub path: &'a str,
    pub block_size: u32,
    pub bypass: bool,
    pub hidden: bool,
    pub state: Option<&'a str>,
    pub position: Option<(i32, i32)>,
    pub size: Option<(u32, u32)>,
}
pub trait PluginLoader {
    fn load(
        &self,
        entry: PluginLoadEntry,
        rate: u32,
        plugin: PluginLoad<'_>,
    ) -> Result<usize, String>;
}
#[cfg(windows)]
impl PluginLoader for crate::video::dsp::DspBridge {
    fn load(&self, _entry: PluginLoadEntry, rate: u32, p: PluginLoad<'_>) -> Result<usize, String> {
        self.add_plugin(
            p.path,
            rate,
            p.block_size,
            p.bypass,
            p.hidden,
            p.state,
            p.position,
            p.size,
        )
    }
}
pub fn load_running_plugin(
    entry: PluginLoadEntry,
    loader: &impl PluginLoader,
    plugin: PluginLoad<'_>,
) -> Result<usize, String> {
    Ok(load_running_plugin_if_current(entry, loader, plugin, || true)?.unwrap())
}
pub fn load_running_plugin_if_current(
    entry: PluginLoadEntry,
    loader: &impl PluginLoader,
    plugin: PluginLoad<'_>,
    current: impl FnOnce() -> bool,
) -> Result<Option<usize>, String> {
    let rate = super::running_sample_rate();
    if !current() {
        return Ok(None);
    }
    loader.load(entry, rate, plugin).map(Some)
}
#[cfg(all(test, windows))]
thread_local! {
    static ADD_PROBE: std::cell::RefCell<Option<Box<dyn Fn(u32) -> Result<usize, String>>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(all(test, windows))]
pub(crate) fn intercept_plugin_addition_for_test(rate: u32) -> Option<Result<usize, String>> {
    ADD_PROBE.with(|p| p.borrow().as_ref().map(|f| f(rate)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn superseded_startup_never_logs_loaded_or_failure() {
        assert!(!finish_startup_load(
            Ok(None),
            || panic!("not loaded"),
            |_| panic!("not failure")
        ));
        let messages = std::cell::RefCell::new(Vec::new());
        assert!(finish_startup_load(
            Ok(Some(0)),
            || messages.borrow_mut().push("loaded"),
            |_| panic!("not failure")
        ));
        assert!(!finish_startup_load(
            Err("failure".into()),
            || panic!("not loaded"),
            |_| {
                messages.borrow_mut().push("failed");
                false
            }
        ));
        assert_eq!(*messages.borrow(), vec!["loaded", "failed"]);
    }
    fn plugin() -> PluginLoad<'static> {
        PluginLoad {
            path: "fake",
            block_size: 480,
            bypass: false,
            hidden: true,
            state: None,
            position: None,
            size: None,
        }
    }
    #[test]
    fn startup_and_rebuild_stale_during_rate_wait_never_load() {
        use std::sync::{
            Arc,
            atomic::{AtomicU64, AtomicUsize, Ordering},
        };
        struct Fake(Arc<AtomicUsize>);
        impl PluginLoader for Fake {
            fn load(&self, _: PluginLoadEntry, _: u32, _: PluginLoad<'_>) -> Result<usize, String> {
                self.0.fetch_add(1, Ordering::AcqRel);
                Ok(0)
            }
        }
        for entry in [PluginLoadEntry::Startup, PluginLoadEntry::Rebuild] {
            let generation = Arc::new(AtomicU64::new(1));
            let current = generation.clone();
            let calls = Arc::new(AtomicUsize::new(0));
            let called = calls.clone();
            let (entered, waiting) = crossbeam_channel::bounded(1);
            let (release, blocked) = crossbeam_channel::bounded(1);
            let worker = std::thread::spawn(move || {
                super::super::with_running_rate_for_test(
                    move || {
                        entered.send(()).unwrap();
                        blocked.recv().unwrap();
                        44_100
                    },
                    || {
                        load_running_plugin_if_current(entry, &Fake(called), plugin(), || {
                            current.load(Ordering::Acquire) == 1
                        })
                        .unwrap()
                    },
                )
            });
            waiting
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            generation.store(2, Ordering::Release);
            release.send(()).unwrap();
            assert_eq!(worker.join().unwrap(), None);
            assert_eq!(calls.load(Ordering::Acquire), 0);
        }
    }
    #[cfg(windows)]
    #[test]
    fn production_entry_and_dsp_bridge_forward_running_rate_to_add_plugin() {
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                ADD_PROBE.with(|p| *p.borrow_mut() = None);
            }
        }
        for rate in [44_100, 96_000] {
            let bridge = crate::video::dsp::DspBridge::new();
            let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let calls = received.clone();
            ADD_PROBE.with(|p| {
                *p.borrow_mut() = Some(Box::new(move |rate| {
                    calls.lock().unwrap().push(rate);
                    Ok(0)
                }))
            });
            let _clear = Clear;
            super::super::with_running_rate_for_test(
                move || rate,
                || {
                    for entry in [
                        PluginLoadEntry::Startup,
                        PluginLoadEntry::Rebuild,
                        PluginLoadEntry::Effetune,
                    ] {
                        load_running_plugin(entry, &*bridge, plugin()).unwrap();
                    }
                },
            );
            assert_eq!(*received.lock().unwrap(), vec![rate; 3]);
        }
    }
    #[cfg(windows)]
    #[test]
    fn real_bridge_generations_changed_during_rate_wait_never_add_plugins() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        for entry in [PluginLoadEntry::Startup, PluginLoadEntry::Rebuild] {
            let bridge = crate::video::dsp::DspBridge::new();
            let generation = bridge.bump_chain_rebuild_gen();
            let worker_bridge = bridge.clone();
            let calls = Arc::new(AtomicUsize::new(0));
            let called = calls.clone();
            let (entered, waiting) = crossbeam_channel::bounded(1);
            let (release, blocked) = crossbeam_channel::bounded(1);
            let worker = std::thread::spawn(move || {
                ADD_PROBE.with(|p| {
                    *p.borrow_mut() = Some(Box::new(move |_| {
                        called.fetch_add(1, Ordering::AcqRel);
                        Ok(0)
                    }))
                });
                super::super::with_running_rate_for_test(
                    move || {
                        entered.send(()).unwrap();
                        blocked.recv().unwrap();
                        96_000
                    },
                    || {
                        load_running_plugin_if_current(entry, &*worker_bridge, plugin(), || {
                            !worker_bridge.is_chain_rebuild_stale(generation)
                        })
                        .unwrap()
                    },
                )
            });
            waiting
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            bridge.bump_chain_rebuild_gen();
            release.send(()).unwrap();
            assert_eq!(worker.join().unwrap(), None);
            assert_eq!(calls.load(Ordering::Acquire), 0);
        }
    }
    #[test]
    fn all_three_plugin_entries_pass_resolved_rate_to_loader() {
        struct Fake(std::cell::RefCell<Vec<(PluginLoadEntry, u32)>>);
        impl PluginLoader for Fake {
            fn load(
                &self,
                entry: PluginLoadEntry,
                rate: u32,
                p: PluginLoad<'_>,
            ) -> Result<usize, String> {
                assert_eq!(p.path, "fake");
                self.0.borrow_mut().push((entry, rate));
                Ok(0)
            }
        }
        for rate in [44_100, 96_000] {
            let fake = Fake(Default::default());
            for entry in [
                PluginLoadEntry::Startup,
                PluginLoadEntry::Rebuild,
                PluginLoadEntry::Effetune,
            ] {
                super::super::with_running_rate_for_test(
                    move || rate,
                    || {
                        load_running_plugin(
                            entry,
                            &fake,
                            PluginLoad {
                                path: "fake",
                                block_size: 480,
                                bypass: false,
                                hidden: true,
                                state: None,
                                position: None,
                                size: None,
                            },
                        )
                        .unwrap()
                    },
                );
            }
            assert_eq!(
                fake.0.into_inner(),
                vec![
                    (PluginLoadEntry::Startup, rate),
                    (PluginLoadEntry::Rebuild, rate),
                    (PluginLoadEntry::Effetune, rate)
                ]
            );
        }
    }
}

#[cfg(test)]
mod direct_load_inventory_tests {
    #[test]
    fn plugin_addition_call_inventory_has_no_unregistered_direct_paths() {
        fn collect(
            dir: &std::path::Path,
            root: &std::path::Path,
            found: &mut std::collections::BTreeMap<String, usize>,
        ) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                let path = entry.path();
                if kind.is_dir() {
                    collect(&path, root, found);
                } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                    let source: String = std::fs::read_to_string(&path)
                        .unwrap()
                        .split_whitespace()
                        .collect();
                    let count = ["add_plugin", "add_plugin_with_load_timeout"]
                        .iter()
                        .map(|method| source.matches(&format!(".{}(", method)).count())
                        .sum();
                    if count > 0 {
                        found.insert(
                            path.strip_prefix(root)
                                .unwrap()
                                .to_string_lossy()
                                .replace('\\', "/"),
                            count,
                        );
                    }
                }
            }
        }
        // Includes egui and integration-test calls: additions need explicit classification.
        let expected: std::collections::BTreeMap<_, _> = [
            ("app/egui037_connection_tests.rs", 2),
            ("app/list_video_preview_handler_tests.rs", 1),
            ("app.rs", 1),
            ("cvd_sim.rs", 2),
            ("focus_debug.rs", 1),
            ("key_input.rs", 9),
            ("keyboard_input.rs", 1),
            ("keymap.rs", 1),
            ("modifier_probe.rs", 1),
            ("pointer_input_time.rs", 1),
            ("ui_adjustment_panel.rs", 2),
            ("ui_dialogs/context_menu.rs", 2),
            ("ui_dialogs/thumb_quality_fullscreen.rs", 1),
            ("ui_fullscreen/cvd_indicator_tests.rs", 8),
            ("ui_fullscreen/page_turn.rs", 1),
            ("ui_loop_anim.rs", 1),
            ("ui_loop_anim/stage_d_fix5_tests.rs", 1),
            ("ui_main/address_breadcrumb.rs", 1),
            ("ui_main.rs", 1),
            ("ui_page_overview.rs", 2),
            // Only the ignored headless load measurement, which fixes the rate per condition.
            ("video/audio/stem_pump_tests.rs", 1),
            ("video/audio_device/plugin_loading.rs", 1),
            ("video/clockless_transcode.rs", 1),
            ("video/dsp/mod.rs", 1),
        ]
        .into_iter()
        .map(|(path, count)| (path.to_owned(), count))
        .collect();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = std::collections::BTreeMap::new();
        collect(&root, &root, &mut found);
        assert_eq!(found, expected);
    }
}
