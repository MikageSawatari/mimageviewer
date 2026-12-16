//! Session-only history. Count unique planes owned by history, excluding current.
use super::model::*;
use local_adjust_core::LocalMask;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    mem::size_of,
    sync::Arc,
};

#[derive(Default)]
pub(crate) struct History {
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
}

struct Entry {
    doc: Arc<LoopAnimDoc>,
    protected_reset: bool,
}
impl From<Arc<LoopAnimDoc>> for Entry {
    fn from(doc: Arc<LoopAnimDoc>) -> Self {
        Self {
            doc,
            protected_reset: false,
        }
    }
}
impl std::ops::Deref for Entry {
    type Target = LoopAnimDoc;
    fn deref(&self) -> &LoopAnimDoc {
        &self.doc
    }
}

fn planes(doc: &LoopAnimDoc) -> HashMap<usize, usize> {
    let mut out = HashMap::new();
    let mut alpha = |a: &local_adjust_core::MaskAlpha| {
        out.insert(a.as_ptr() as usize, a.len() * size_of::<f32>());
    };
    for mask in doc
        .layers
        .iter()
        .map(|l| &l.mask)
        .chain(doc.freeze.iter().map(|setting| setting.kept()))
    {
        match &mask.source {
            LocalMask::Raster(m) => alpha(&m.alpha),
            LocalMask::RasterVector(m) => alpha(&m.alpha),
            LocalMask::Subject(m) => {
                alpha(&m.alpha);
                if let Some(a) = &m.source_alpha {
                    alpha(a);
                }
            }
            _ => {}
        }
        for m in [&mask.manual_override.add, &mask.manual_override.subtract]
            .into_iter()
            .flatten()
        {
            alpha(&m.alpha);
        }
    }
    for mask in doc
        .layers
        .iter()
        .map(|l| &l.mask)
        .chain(doc.freeze.iter().map(|setting| setting.kept()))
    {
        if let LocalMask::Segmentation(m) = &mask.source {
            out.insert(
                m.labels.as_ptr() as usize,
                m.labels.len() * size_of::<u32>(),
            );
        }
    }
    out
}

impl History {
    pub(crate) fn record(&mut self, before: Arc<LoopAnimDoc>, current: &LoopAnimDoc) {
        self.redo.clear();
        self.undo.push_back(before.into());
        self.trim(current);
    }
    pub(crate) fn record_reset(&mut self, before: Arc<LoopAnimDoc>, current: &LoopAnimDoc) {
        for entry in self.undo.iter_mut().chain(&mut self.redo) {
            entry.protected_reset = false;
        }
        self.redo.clear();
        self.undo.push_back(Entry {
            doc: before,
            protected_reset: true,
        });
        self.trim(current);
    }
    fn bounded_bytes(&self, current: &LoopAnimDoc) -> usize {
        if !self
            .undo
            .iter()
            .chain(&self.redo)
            .any(|entry| entry.protected_reset)
        {
            return self.bytes(current);
        }
        let mut seen: HashSet<_> = planes(current).into_keys().collect();
        self.undo
            .iter()
            .chain(&self.redo)
            .filter(|entry| !entry.protected_reset)
            .flat_map(|entry| planes(entry))
            .filter_map(|(p, n)| seen.insert(p).then_some(n))
            .sum()
    }
    pub(crate) fn bytes(&self, current: &LoopAnimDoc) -> usize {
        let mut seen: HashSet<_> = planes(current).into_keys().collect();
        self.undo
            .iter()
            .chain(&self.redo)
            .flat_map(|d| planes(d))
            .filter_map(|(p, n)| seen.insert(p).then_some(n))
            .sum()
    }
    fn trim(&mut self, current: &LoopAnimDoc) {
        self.trim_to(current, 50, 512 * 1024 * 1024);
    }
    fn trim_to(&mut self, current: &LoopAnimDoc, steps: usize, bytes: usize) {
        while self
            .undo
            .iter()
            .chain(&self.redo)
            .filter(|entry| !entry.protected_reset)
            .count()
            > steps
            || self.bounded_bytes(current) > bytes
        {
            if let Some(index) = self.undo.iter().position(|entry| !entry.protected_reset) {
                self.undo.remove(index);
            } else if let Some(index) = self.redo.iter().position(|entry| !entry.protected_reset) {
                self.redo.remove(index);
            } else {
                break;
            }
        }
    }
    pub(crate) fn undo(&mut self, current: &mut Arc<LoopAnimDoc>) -> bool {
        let Some(before) = self.undo.pop_back() else {
            return false;
        };
        self.redo.push(Entry {
            doc: std::mem::replace(current, before.doc),
            protected_reset: before.protected_reset,
        });
        self.trim(current);
        true
    }
    pub(crate) fn redo(&mut self, current: &mut Arc<LoopAnimDoc>) -> bool {
        let Some(after) = self.redo.pop() else {
            return false;
        };
        self.undo.push_back(Entry {
            doc: std::mem::replace(current, after.doc),
            protected_reset: after.protected_reset,
        });
        self.trim(current);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn doc() -> LoopAnimDoc {
        LoopAnimDoc::new(
            LoopAnimSource {
                source: crate::image_combine::CombineSourceRef::File {
                    path: "C:/test.png".into(),
                },
                composition_identity: None,
                annotation_space: None,
            },
            SourceBasis {
                composed_size: [8, 8],
                composed_hash: 0,
            },
            [8, 8],
            [0; 3],
        )
    }
    #[test]
    fn fifty_steps_and_redo_branch_are_bounded() {
        let mut history = History::default();
        let mut current = Arc::new(doc());
        for index in 0..60 {
            let before = current.clone();
            Arc::make_mut(&mut current).period_s = index as f32;
            history.record(before, &current);
        }
        assert_eq!(history.undo.len(), 50);
        for _ in 0..50 {
            assert!(history.undo(&mut current));
        }
        assert!(!history.undo(&mut current));
        assert_eq!(history.redo.len(), 50);
        assert!(history.redo(&mut current));
        history.record(current.clone(), &current);
        assert!(history.redo.is_empty());
        assert_eq!(history.bytes(&current), 0);
    }
    #[test]
    fn byte_limit_counts_unique_history_only_planes_and_evicts_oldest() {
        let mut history = History::default();
        let mut current = doc();
        current.freeze = Some(
            AnimMask {
                source: LocalMask::RasterVector(local_adjust_core::RasterVectorMask::empty(8, 8)),
                ..Default::default()
            }
            .into(),
        );
        let first = Arc::new(current.clone());
        let second = Arc::new(current.clone());
        history.undo.push_back(first.into());
        history.undo.push_back(second.into());
        assert_eq!(
            history.bytes(&current),
            0,
            "planes shared with current are free"
        );
        let LocalMask::RasterVector(mask) = &mut current.freeze.as_mut().unwrap().kept_mut().source
        else {
            unreachable!()
        };
        mask.alpha_mut()[0] = 1.;
        assert_eq!(
            history.bytes(&current),
            256,
            "two docs sharing a historic plane count it once"
        );
        let shared = Arc::new(current.clone());
        history.undo.push_back(shared.into());
        let LocalMask::RasterVector(mask) = &mut current.freeze.as_mut().unwrap().kept_mut().source
        else {
            unreachable!()
        };
        mask.alpha_mut()[1] = 1.;
        assert_eq!(history.bytes(&current), 512);
        // Scale the production byte cap down for the fixture rather than
        // allocating more than 512 MiB in an ordinary unit test.
        history.trim_to(&current, 50, 256);
        assert_eq!(history.undo.len(), 1);
        assert_eq!(history.bytes(&current), 256);
    }
    #[test]
    fn latest_reset_survives_step_and_byte_caps_and_moves_through_undo_redo() {
        let mut before = doc();
        before.period_s = 7.;
        before.freeze = Some(
            AnimMask {
                source: LocalMask::RasterVector(local_adjust_core::RasterVectorMask::empty(8, 8)),
                ..Default::default()
            }
            .into(),
        );
        let original = Arc::new(before);
        let mut current = Arc::new(doc());
        let mut history = History::default();
        history.record_reset(original.clone(), &current);
        for n in 0..60 {
            let before = current.clone();
            Arc::make_mut(&mut current).period_s = 1. + (n % 8) as f32;
            history.record(before, &current);
        }
        assert_eq!(history.undo.len(), 51);
        history.trim_to(&current, 0, 0);
        assert_eq!(history.undo.len(), 1);
        assert_eq!(history.bytes(&current), 256);
        assert!(history.undo(&mut current));
        assert_eq!(current, original);
        assert!(history.redo(&mut current));
        history.record_reset(current.clone(), &doc());
        history.trim_to(&doc(), 0, 0);
        assert_eq!(
            history
                .undo
                .iter()
                .chain(&history.redo)
                .filter(|entry| entry.protected_reset)
                .count(),
            1
        );
        assert_eq!(history.undo.len(), 1);
    }
}
