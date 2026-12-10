//! Process-local display preference. This is deliberately absent from persisted settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DisplayMirror(pub(crate) bool);

impl DisplayMirror {
    pub(crate) fn is_enabled(self) -> bool {
        self.0
    }
    pub(crate) fn effective(self, editing: bool, exclusive: bool, comparing: bool) -> bool {
        self.0 && !editing && !exclusive && !comparing
    }
}
