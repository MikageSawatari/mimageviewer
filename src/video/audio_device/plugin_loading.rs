#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginLoadEntry {
    Startup,
    Rebuild,
    Effetune,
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
    load_with_rate(entry, loader, plugin, super::running_sample_rate)
}
fn load_with_rate(
    entry: PluginLoadEntry,
    loader: &impl PluginLoader,
    plugin: PluginLoad<'_>,
    rate: impl FnOnce() -> u32,
) -> Result<usize, String> {
    loader.load(entry, rate(), plugin)
}
#[cfg(test)]
mod tests {
    use super::*;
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
                load_with_rate(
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
                    || rate,
                )
                .unwrap();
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
