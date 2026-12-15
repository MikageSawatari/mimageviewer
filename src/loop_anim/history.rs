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
    undo: VecDeque<Arc<LoopAnimDoc>>,
    redo: Vec<Arc<LoopAnimDoc>>,
}

fn planes(doc: &LoopAnimDoc) -> HashMap<usize, usize> {
    let mut out = HashMap::new();
    let mut alpha = |a: &local_adjust_core::MaskAlpha| {
        out.insert(a.as_ptr() as usize, a.len() * size_of::<f32>());
    };
    for mask in doc.layers.iter().map(|l| &l.mask).chain(doc.freeze.iter()) {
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
    for mask in doc.layers.iter().map(|l| &l.mask).chain(doc.freeze.iter()) {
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
        self.undo.push_back(before);
        self.trim(current);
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
        while self.undo.len() + self.redo.len() > steps || self.bytes(current) > bytes {
            if self.undo.pop_front().is_none() {
                if self.redo.is_empty() {
                    break;
                }
                self.redo.remove(0);
            }
        }
    }
    pub(crate) fn undo(&mut self, current: &mut Arc<LoopAnimDoc>) -> bool {
        let Some(before) = self.undo.pop_back() else {
            return false;
        };
        self.redo.push(std::mem::replace(current, before));
        self.trim(current);
        true
    }
    pub(crate) fn redo(&mut self, current: &mut Arc<LoopAnimDoc>) -> bool {
        let Some(after) = self.redo.pop() else {
            return false;
        };
        self.undo.push_back(std::mem::replace(current, after));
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
        current.freeze = Some(AnimMask {
            source: LocalMask::RasterVector(local_adjust_core::RasterVectorMask::empty(8, 8)),
            ..Default::default()
        });
        let first = Arc::new(current.clone());
        let second = Arc::new(current.clone());
        history.undo.push_back(first);
        history.undo.push_back(second);
        assert_eq!(
            history.bytes(&current),
            0,
            "planes shared with current are free"
        );
        let LocalMask::RasterVector(mask) = &mut current.freeze.as_mut().unwrap().source else {
            unreachable!()
        };
        mask.alpha_mut()[0] = 1.;
        assert_eq!(
            history.bytes(&current),
            256,
            "two docs sharing a historic plane count it once"
        );
        let shared = Arc::new(current.clone());
        history.undo.push_back(shared);
        let LocalMask::RasterVector(mask) = &mut current.freeze.as_mut().unwrap().source else {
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
}
