use super::{AdjustSpreadTarget, AdjustmentStandard, AdjustmentStandardScope, App};
use crate::adjustment::AdjustParams;
use crate::ui_fullscreen::{AdjustScope, SpreadPageRole};

/// 操作時にだけ作る対象列。先頭は基準、左右は画面上の位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShortcutAdjustPage {
    pub idx: usize,
    pub side: Option<AdjustSpreadTarget>,
}

impl ShortcutAdjustPage {
    pub(crate) fn single(idx: usize) -> Self {
        Self { idx, side: None }
    }

    pub(crate) fn side_label(self) -> &'static str {
        match self.side {
            Some(AdjustSpreadTarget::Left) => "左",
            Some(AdjustSpreadTarget::Right) => "右",
            None => "",
        }
    }
}

pub(crate) struct ShortcutAdjustPageOutcome {
    pub page: ShortcutAdjustPage,
    pub scope: AdjustScope,
    pub changed: bool,
    pub created_override: bool,
    pub book_page: bool,
}

pub(crate) struct ShortcutAdjustOutcome {
    pub pages: Vec<ShortcutAdjustPageOutcome>,
}

#[derive(Clone, Copy)]
pub(crate) enum ShortcutAdjustToast {
    Value,
    /// 本文に層の名前を含めない通知。見開きの書き先は末尾に出す。
    ValueScopeInSuffix,
    Pages,
    Cleared,
    Standard,
}

impl ShortcutAdjustOutcome {
    /// 単ページの本文を保ち、見開きの対象・書き先だけを共通の規則で付け足す。
    pub(crate) fn toast(
        &self,
        kind: ShortcutAdjustToast,
        body: impl FnOnce(&str) -> String,
    ) -> String {
        if self.pages.is_empty() {
            return "保存した編集を読み込んでいます。終わってから編集してください".into();
        }
        let mut text = self.toast_for_pages(kind, body);
        if matches!(
            kind,
            ShortcutAdjustToast::Value
                | ShortcutAdjustToast::ValueScopeInSuffix
                | ShortcutAdjustToast::Pages
        ) && self.pages.iter().any(|page| page.book_page && page.changed)
        {
            let at = if text.ends_with(']') {
                text.len() - 1
            } else {
                text.len()
            };
            text.insert_str(at, "（本のページは個別に設定）");
        }
        text
    }

    fn toast_for_pages(
        &self,
        kind: ShortcutAdjustToast,
        body: impl FnOnce(&str) -> String,
    ) -> String {
        let label = self.pages.first().map_or("", |page| page.scope.label());
        let same_layer = self.pages.iter().all(|page| page.scope.label() == label);
        let mut text = body(if same_layer { label } else { "" });
        if self.pages.len() < 2 {
            return text;
        }
        let suffix = match kind {
            ShortcutAdjustToast::Value | ShortcutAdjustToast::ValueScopeInSuffix => {
                let scope_in_suffix = matches!(kind, ShortcutAdjustToast::ValueScopeInSuffix);
                let created = self.pages.iter().any(|page| page.created_override);
                if !same_layer || created {
                    let mut pages: Vec<_> = self.pages.iter().collect();
                    pages.sort_by_key(|page| match page.page.side {
                        Some(AdjustSpreadTarget::Left) => 0,
                        _ => 1,
                    });
                    let details = pages
                        .into_iter()
                        .filter(|page| scope_in_suffix || !same_layer || page.created_override)
                        .map(|page| {
                            format!(
                                "{}は{}",
                                page.page.side_label(),
                                if page.created_override {
                                    "個別を作成"
                                } else {
                                    page.scope.label()
                                }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("・");
                    format!("（見開きの 2 ページ: {details}）")
                } else if scope_in_suffix {
                    format!("（見開きの 2 ページ: {label}）")
                } else {
                    "（見開きの 2 ページ）".to_owned()
                }
            }
            ShortcutAdjustToast::Pages => "（見開きの 2 ページ）".to_owned(),
            ShortcutAdjustToast::Cleared | ShortcutAdjustToast::Standard => {
                let changed: Vec<_> = self.pages.iter().filter(|page| page.changed).collect();
                let target = match changed.as_slice() {
                    [page] => format!("{}ページ", page.page.side_label()),
                    [] if matches!(kind, ShortcutAdjustToast::Standard) => return text,
                    _ => "見開きの 2 ページ".to_owned(),
                };
                let action = if matches!(kind, ShortcutAdjustToast::Standard) {
                    "の個別を解除"
                } else {
                    ""
                };
                format!("（{target}{action}）")
            }
        };
        let at = if text.ends_with(']') {
            text.len() - 1
        } else {
            text.len()
        };
        text.insert_str(at, &suffix);
        text
    }
}

impl App {
    pub(crate) fn shortcut_adjust_pages(&mut self, fs_idx: usize) -> Vec<ShortcutAdjustPage> {
        let pages = self.visible_spread_page_occurrences(fs_idx);
        if let [left, right] = pages.as_slice()
            && left.idx != right.idx
            && pages
                .iter()
                .all(|page| page.role == SpreadPageRole::Navigation)
            && let Some(anchor) = pages.iter().position(|page| page.idx == fs_idx)
        {
            let partner = 1 - anchor;
            if self
                .page_adjustment_target_for_idx(pages[partner].idx)
                .is_some()
            {
                return [anchor, partner]
                    .into_iter()
                    .map(|position| ShortcutAdjustPage {
                        idx: pages[position].idx,
                        side: Some(if position == 0 {
                            AdjustSpreadTarget::Left
                        } else {
                            AdjustSpreadTarget::Right
                        }),
                    })
                    .collect();
            }
        }
        vec![ShortcutAdjustPage::single(fs_idx)]
    }

    fn shortcut_adjust_outcome(&self, pages: &[ShortcutAdjustPage]) -> ShortcutAdjustOutcome {
        ShortcutAdjustOutcome {
            pages: pages
                .iter()
                .map(|page| ShortcutAdjustPageOutcome {
                    page: *page,
                    scope: self.resolve_adjust_scope(page.idx),
                    changed: false,
                    created_override: false,
                    book_page: self.idx_is_compiled_book_page(page.idx),
                })
                .collect(),
        }
    }

    pub(crate) fn apply_adjust_shortcut_edit(
        &mut self,
        fs_idx: usize,
        undo_summary: String,
        edit: impl Fn(&mut AdjustParams),
    ) -> ShortcutAdjustOutcome {
        if !self.admit_saved_page_edits() {
            return ShortcutAdjustOutcome { pages: Vec::new() };
        }
        let pages = self.shortcut_adjust_pages(fs_idx);
        let mut outcome = self.shortcut_adjust_outcome(&pages);
        if pages.iter().all(|page| {
            let before = self.effective_params(page.idx);
            let mut after = before.clone();
            edit(&mut after);
            after == *before
        }) {
            return outcome;
        }
        self.capture_adjust_full(undo_summary, |app| {
            // 全ページの操作前を保存する。同じ標準を使う相手も前後で比較する。
            let before: Vec<_> = pages
                .iter()
                .map(|page| {
                    (
                        app.effective_params(page.idx).clone(),
                        app.adjustment_page_params.contains_key(&page.idx),
                    )
                })
                .collect();
            for (position, result) in outcome.pages.iter_mut().enumerate() {
                let idx = result.page.idx;
                let mut params = app.effective_params(idx).clone();
                let old = params.clone();
                edit(&mut params);
                result.scope = app.resolve_adjust_scope(idx);
                if old != params {
                    if position == 0 {
                        app.write_params_for_scope(idx, result.scope, params);
                    } else {
                        result.scope = AdjustScope::PageOverride;
                        app.set_page_params(idx, params);
                    }
                }
                result.created_override = position != 0
                    && !before[position].1
                    && app.adjustment_page_params.contains_key(&idx);
            }
            for (result, (old, _)) in outcome.pages.iter_mut().zip(before) {
                let after = app.effective_params(result.page.idx).clone();
                result.changed = old != after;
                if result.changed {
                    app.clear_caches_for_param_change(result.page.idx, &old, &after);
                }
            }
        });
        outcome
    }

    pub(crate) fn apply_slot_to_shortcut_pages(&mut self, fs_idx: usize, slot_idx: usize) {
        if !self.admit_saved_page_edits() {
            return;
        }
        let Some(slot) = self.settings.preset_slots.slots[slot_idx].clone() else {
            return;
        };
        let pages = self.shortcut_adjust_pages(fs_idx);
        let mut outcome = self.shortcut_adjust_outcome(&pages);
        let before: Vec<_> = pages
            .iter()
            .map(|page| self.effective_params(page.idx).clone())
            .collect();
        let key = crate::adjustment::slot_key_label(slot_idx);
        if pages
            .iter()
            .any(|page| self.effective_params(page.idx) != &slot.params)
        {
            self.capture_adjust_full(format!("スロット{key}を適用"), |app| {
                for page in &pages {
                    app.apply_slot_to_idx(slot_idx, page.idx);
                }
            });
        }
        for (result, before) in outcome.pages.iter_mut().zip(before) {
            result.changed = before != *self.effective_params(result.page.idx);
        }
        self.show_feedback_toast(outcome.toast(ShortcutAdjustToast::Pages, |_| {
            format!("[スロット{key}:{}]", slot.name)
        }));
    }

    /// パネルは1ページ、キーは基準を先頭にした対象列を渡す。
    pub(crate) fn apply_slot_to_default_scope_for(
        &mut self,
        pages: &[ShortcutAdjustPage],
        slot_idx: usize,
    ) {
        if !self.admit_saved_page_edits() {
            return;
        }
        let Some(anchor) = pages.first() else {
            return;
        };
        let AdjustmentStandard::Writable(scope) = self.adjustment_standard_for_idx(anchor.idx)
        else {
            self.show_feedback_warning("[本のページの標準は無補正で固定です]".to_owned());
            return;
        };
        let pages: Vec<_> = pages
            .iter()
            .copied()
            .filter(|page| {
                matches!(
                    self.adjustment_standard_for_idx(page.idx),
                    AdjustmentStandard::Writable(_)
                )
            })
            .collect();
        let pages = pages.as_slice();
        let key = crate::adjustment::slot_key_label(slot_idx);
        let Some(slot) = self.settings.preset_slots.slots[slot_idx].clone() else {
            self.show_feedback_warning(format!("[スロット{key} は空です]"));
            return;
        };
        let mut outcome = self.shortcut_adjust_outcome(pages);
        for result in &mut outcome.pages {
            result.changed = self.adjustment_page_params.contains_key(&result.page.idx);
        }
        crate::logger::log(format!(
            "[adjust slot] load->default slot={key} idx={} target={} {}",
            anchor.idx,
            match scope {
                AdjustmentStandardScope::Favorite(id) => format!("favorite:{id}"),
                AdjustmentStandardScope::Global => "global".to_owned(),
            },
            crate::adjustment::color_log_summary(&slot.params),
        ));
        let target = match scope {
            AdjustmentStandardScope::Favorite(id) => {
                let name = self
                    .settings
                    .favorite_by_id(id)
                    .map(|favorite| crate::ui_helpers::truncate_name(&favorite.name, 10))
                    .unwrap_or_default();
                self.set_favorite_default(id, slot.params.clone());
                format!("お気に入り「{name}」")
            }
            AdjustmentStandardScope::Global => {
                self.copy_params_to_global(slot.params.clone());
                "共通".to_owned()
            }
        };
        for page in pages {
            self.clear_page_params(page.idx);
        }
        let excluded: Vec<_> = pages.iter().map(|page| page.idx).collect();
        let remaining = self.page_override_toast_suffix_for(&excluded);
        self.show_feedback_toast(outcome.toast(ShortcutAdjustToast::Standard, |_| {
            format!(
                "[スロット{key}:{} → 標準（{target}）{remaining}]",
                slot.name
            )
        }));
    }

    pub(crate) fn copy_global_default_to_favorite_for(&mut self, pages: &[ShortcutAdjustPage]) {
        if !self.admit_saved_page_edits() {
            return;
        }
        let Some(anchor) = pages.first() else {
            return;
        };
        let id = match self.adjustment_standard_for_idx(anchor.idx) {
            AdjustmentStandard::Writable(AdjustmentStandardScope::Favorite(id)) => id,
            AdjustmentStandard::Writable(AdjustmentStandardScope::Global) => {
                self.show_feedback_toast("[共通の標準を選択中です]".to_owned());
                return;
            }
            AdjustmentStandard::BookPageFixed => {
                self.show_feedback_warning("[本のページの標準は無補正で固定です]".to_owned());
                return;
            }
        };
        let name = self
            .settings
            .favorite_by_id(id)
            .map(|favorite| favorite.name.clone())
            .unwrap_or_default();
        let label = format!("標準（お気に入り「{name}」）へ共通の標準をコピー");
        let params = self.settings.global_preset.clone();
        self.capture_adjust_full(label.clone(), |app| app.set_favorite_default(id, params));
        self.show_feedback_toast(label);
    }

    pub(crate) fn clear_shortcut_page_params(&mut self, fs_idx: usize) {
        if !self.admit_saved_page_edits() {
            return;
        }
        let pages = self.shortcut_adjust_pages(fs_idx);
        let mut outcome = self.shortcut_adjust_outcome(&pages);
        for result in &mut outcome.pages {
            result.changed = self.adjustment_page_params.contains_key(&result.page.idx);
        }
        let changed = outcome.pages.iter().any(|result| result.changed);
        if changed {
            self.capture_adjust_full("個別設定の解除".to_owned(), |app| {
                for result in &outcome.pages {
                    if result.changed {
                        app.clear_page_params(result.page.idx);
                    }
                }
            });
        }
        let toast = outcome.toast(ShortcutAdjustToast::Cleared, |_| {
            if changed {
                "[個別設定を解除]"
            } else {
                "[個別設定なし]"
            }
            .to_owned()
        });
        if changed {
            self.show_feedback_toast(toast);
        } else {
            self.show_feedback_warning(toast);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
