//! メタ情報と非破壊補正の Undo/Redo スタック。
//!
//! # スコープ
//!
//! このスタックが扱うのは次の軽量な値変更:
//!
//! - レーティング: F1-F5 / F6 / Shift+F1-F6 でファイル本体・コンテナ (フォルダ /
//!   ZIP / PDF) に付与/解除されるスター値。
//! - タグ: トグル (1 タグの追加/削除) と全 mIV タグクリア。
//! - 画像補正: ページ個別 / お気に入り標準 / 全体標準。
//! - 補正レイヤー: ページ単位のレイヤー配列。
//!
//! ファイル操作 (削除・移動・改名・カット&ペースト) は**含めない**。Cut/Paste は
//! mIV 自身が機能として持っていないし、削除はゴミ箱経由なので OS 側の責任で十分。
//! 実装範囲を絞ることで、スタックに積むエントリを「失敗しても巻き戻せる軽い操作」だけに
//! 限定できる。
//!
//! # 設計
//!
//! - 単一の VecDeque で `undo` / `redo` 2 本のスタックを保持。
//! - 1 操作 = 1 [`UndoEntry`]。10 ファイル一括の F3 でも、Ctrl+Z 1 回で全部戻る。
//! - 各エントリに `before` と `after` の両方を持たせ、Redo は `after` を再適用するだけ。
//! - 容量上限 ([`UndoStack::CAPACITY`]) 超過時は古い方から FIFO で捨てる。
//!
//! # フォルダ移動時の扱い
//!
//! `App::load_folder` で [`UndoStack::clear`] を呼んでスタックを破棄する。フォルダ間で
//! 操作を巻き戻す UX は混乱を生むため、シンプルに「現在フォルダの操作だけ Undo できる」
//! 仕様にしている。
//!
//! # タグ Undo の正しさ
//!
//! `tag_write_worker` は単一スレッド + FIFO キューで動くので、操作直後に「逆方向の状態
//! 復元ジョブ」をそのまま積めば順序は保たれる (詳細は `tag_write_worker.rs` 冒頭)。
//! 復元には [`crate::tag_write_worker::TagJobKind::SetTags`] を使い、worker 側は与えられた一覧で
//! `dc:subject` を完全に置き換える。Toggle の逆ではなく明示的な置換にしているのは、
//! Undo 待機中に外部ツールが XMP を書き換えた場合でも mIV が記録した「操作直前の状態」
//! にきっちり戻せるようにするため。

use std::collections::VecDeque;
use std::path::PathBuf;

use crate::adjustment::AdjustParams;

/// 画像補正の Undo がどの層に積まれたかを示す。
/// 書き戻しは `App::apply_adjustment_change_to_app` がスコープごとに分岐する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdjustUndoScope {
    /// ページ個別設定を**表示上の index だけ**で指す。ページキーを取れない項目
    /// (画像でない等) 用の退避先で、通常の補正はここへ積まない。
    ///
    /// この前提は「フルスクリーン中の画像移動・終了で undo_stack ごとクリアされるので
    /// idx は陳腐化しない」だったが、成り立つのは 1 つの窓の中だけだった。別の窓は自分の
    /// index を持つので、そこで Ctrl+Z を押すと同じ番号の別の画像を書き換えていた
    /// (v3.5.0 レビュー T01)。`App::page_adjust_undo_scope` を使って `PageKey` で積む。
    Page(usize),
    /// ページ個別設定を**ページの識別子**で指す。論理キーと永続化座標を capture 時に
    /// 固定し、並べ替え・別ウィンドウ・一覧に mount されていない remote ページでも
    /// 同じ対象へ Undo/Redo する。
    PageKey(crate::app::PageAdjustmentTarget),
    /// お気に入り標準 (`adjustment_favorite_params[uuid]`)。
    Favorite(uuid::Uuid),
    /// アプリ全体標準 (`settings.global_preset`)。
    Global,
}

/// 画像補正 1 件の変更記録。
///
/// `before` / `after` は `Option<AdjustParams>`:
/// - `None`: そのスコープに**エントリが無い**状態 (個別/お気に入り標準は省略可能)
/// - `Some(p)`: そのスコープに `p` が記録されている状態
///
/// `Global` スコープは常に `Some` (settings.global_preset は Optional ではない)。
#[derive(Debug, Clone, PartialEq)]
pub struct AdjustmentChange {
    pub scope: AdjustUndoScope,
    pub before: Option<AdjustParams>,
    pub after: Option<AdjustParams>,
}

/// 補正レイヤー 1 ページ分の変更記録。
///
/// 空配列は「補正レイヤーなし」を表す。DB/sidecar への反映は
/// `App::set_local_adjust_layers_for_target` が担当する。保存先は編集開始時の
/// stable target で保持し、index の再利用で別ページへ付け替えない。
#[derive(Debug, Clone, PartialEq)]
pub struct LocalAdjustmentChange {
    pub target: crate::app::PageAdjustmentTarget,
    pub before: local_adjust_core::LocalAdjustmentLayers,
    pub after: local_adjust_core::LocalAdjustmentLayers,
}

/// レーティング 1 件の変更記録。`path_key` は `adjustment_db::normalize_path` 正規化済み。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatingChange {
    /// rating_db のキー (lowercased absolute path)
    pub path_key: String,
    /// XMP 書き込み判定や grid 走査用に元のパスも保持。
    /// コンテナ (フォルダ / ZIP / PDF) でも入れる。
    pub source_path: PathBuf,
    /// rating.db の復元用メタデータ。ZipDir など、path/source だけでは
    /// 種別を復元できない仮想コンテナの Undo/Redo で使う。
    pub meta: Option<crate::rating_db::RatingMeta>,
    /// 通常の評価書き込みと同じ適用条件で確定した物理 XMP 対象。
    /// 製本ページ・ZIP/PDF 内ページ・コンテナは `None`。
    pub xmp_target: Option<PathBuf>,
    pub before: u8,
    pub after: u8,
}

/// タグ 1 件の変更記録。`before`/`after` は mIV タグの表示リスト。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagChange {
    pub path: PathBuf,
    pub tag_sidecar: Option<crate::tag_write_worker::TagSidecarTarget>,
    /// 操作直前の mIV タグ。
    pub before: Vec<String>,
    /// 操作後に**期待される** mIV タグ。Redo で使う。
    pub after: Vec<String>,
}

/// Undo スタックに積む単位。バルク操作も 1 エントリにまとめる。
#[derive(Debug, Clone)]
pub enum UndoEntry {
    Rating {
        changes: Vec<RatingChange>,
        /// Stable viewer origin for Undo after a rating-induced move or grid return.
        origin: Option<crate::rating_membership::RatingOrigin>,
        /// トースト表示用ラベル (例: "★3 を 5 件に付与")
        summary: String,
    },
    Tag {
        changes: Vec<TagChange>,
        summary: String,
    },
    Adjustment {
        changes: Vec<AdjustmentChange>,
        summary: String,
    },
    LocalAdjustment {
        changes: Vec<LocalAdjustmentChange>,
        summary: String,
    },
}

/// One simultaneous filesystem identity move. Paths retain their original spelling.
#[derive(Debug, Clone)]
pub struct UndoPathMove {
    pub from: PathBuf,
    pub to: PathBuf,
}

#[derive(Debug)]
struct UndoPathDestination {
    key: String,
    spelling: PathBuf,
}

/// Prepared once per operation and shared with all pending tag transactions.
#[derive(Debug)]
pub(crate) struct UndoPathEvent {
    sources: std::collections::HashMap<String, Option<UndoPathDestination>>,
    destinations: std::collections::HashSet<String>,
}

impl UndoPathEvent {
    /// Ancestor lookup never yields a trailing separator, so stored roots drop theirs.
    fn without_trailing_separator(path: &std::path::Path) -> PathBuf {
        path.to_str().map_or_else(
            || path.to_path_buf(),
            |text| PathBuf::from(text.trim_end_matches(['/', '\\'])),
        )
    }

    pub(crate) fn moves(moves: &[UndoPathMove]) -> Self {
        let mut sources = std::collections::HashMap::with_capacity(moves.len());
        let mut destinations = std::collections::HashSet::with_capacity(moves.len());
        for m in moves {
            let spelling = Self::without_trailing_separator(&m.to);
            let key = crate::path_key::normalize_keep_drive(&spelling);
            destinations.insert(key.clone());
            sources.insert(
                crate::path_key::normalize_keep_drive(&Self::without_trailing_separator(&m.from)),
                Some(UndoPathDestination { key, spelling }),
            );
        }
        Self {
            sources,
            destinations,
        }
    }

    pub(crate) fn discard(paths: &[PathBuf]) -> Self {
        Self {
            sources: paths
                .iter()
                .map(|p| {
                    let path = Self::without_trailing_separator(p);
                    (crate::path_key::normalize_keep_drive(&path), None)
                })
                .collect(),
            destinations: Default::default(),
        }
    }

    /// Exact, then progressively shorter slash / virtual-container ancestors.
    fn ancestors(key: &str) -> impl Iterator<Item = &str> {
        std::iter::once(key).chain(key.char_indices().rev().filter_map(move |(i, c)| {
            (c == '/' || key[i..].starts_with("::")).then_some(&key[..i])
        }))
    }

    fn rewrite(&self, value: &str, key_output: bool) -> Option<String> {
        let key = crate::path_key::normalize_keep_drive(std::path::Path::new(value));
        if let Some((prefix, destination)) =
            Self::ancestors(&key).find_map(|prefix| self.sources.get(prefix).map(|d| (prefix, d)))
        {
            let destination = destination.as_ref()?;
            let suffix = &key[prefix.len()..];
            if key_output {
                return Some(format!("{}{suffix}", destination.key));
            }
            // Count the normalized suffix backwards. Each original character is
            // visited once, even when Unicode lowercase expands its byte length.
            let mut remaining = suffix.len();
            let mut end = value.len();
            for (i, c) in value.char_indices().rev() {
                if remaining == 0 {
                    break;
                }
                remaining =
                    remaining.checked_sub(c.to_lowercase().map(char::len_utf8).sum::<usize>())?;
                end = i;
            }
            if remaining != 0 {
                return None;
            }
            return Some(format!(
                "{}{}",
                destination.spelling.to_str()?,
                &value[end..]
            ));
        }
        if Self::ancestors(&key).any(|p| self.destinations.contains(p)) {
            None
        } else {
            Some(value.to_owned())
        }
    }

    fn affects_path(&self, path: &std::path::Path) -> bool {
        let key = crate::path_key::normalize_keep_drive(path);
        Self::ancestors(&key).any(|p| self.sources.contains_key(p) || self.destinations.contains(p))
    }

    /// Join only the physical name; Path::join on verbatim Windows paths must
    /// never normalize separators belonging to an archive entry.
    fn sidecar_path(folder: &std::path::Path, rel: &str) -> PathBuf {
        let (physical, tail) = rel
            .split_once("::")
            .map_or((rel, None), |(p, t)| (p, Some(t)));
        let physical = folder.join(physical);
        if let Some(tail) = tail {
            let mut full = physical.into_os_string();
            full.push("::");
            full.push(tail);
            PathBuf::from(full)
        } else {
            physical
        }
    }

    fn path(&self, path: &mut PathBuf) -> Option<()> {
        if !self.affects_path(path) {
            return Some(());
        }
        *path = PathBuf::from(self.rewrite(path.to_str()?, false)?);
        Some(())
    }

    fn target(&self, target: &mut crate::app::PageAdjustmentTarget) -> Option<()> {
        if !self.affects_path(std::path::Path::new(&target.page_key))
            && !target
                .location_path
                .as_ref()
                .is_some_and(|p| self.affects_path(p))
            && !target
                .sidecar_coords
                .as_ref()
                .is_some_and(|(folder, rel)| self.affects_path(&Self::sidecar_path(folder, rel)))
        {
            return Some(());
        }
        let key = self.rewrite(&target.page_key, true)?;
        // Also inspect physical coordinates: they preserve spelling and can change
        // even for a case-only rename whose normalized key is unchanged.
        let mut changed = key != target.page_key
            || Self::ancestors(&target.page_key).any(|p| self.sources.contains_key(p));
        target.page_key = key;
        if let Some(path) = &mut target.location_path {
            let old = path.clone();
            self.path(path)?;
            changed |= old != *path;
        }
        if let Some((folder, rel)) = &mut target.sidecar_coords {
            // App::sidecar_coords stores the physical file/container's parent and
            // basename, followed by ::entry (or ::page_N) for virtual pages.
            let full = Self::sidecar_path(folder, rel);
            let rewritten = self.rewrite(full.to_str()?, false)?;
            let (physical, suffix) = rewritten
                .split_once("::")
                .map_or((rewritten.as_str(), None), |(p, tail)| (p, Some(tail)));
            let physical = std::path::Path::new(physical);
            let new_folder = physical.parent()?.to_path_buf();
            let name = crate::sidecar::real_file_rel_key(physical)?;
            let new_rel = suffix.map_or(name.clone(), |tail| format!("{name}::{tail}"));
            changed |= *folder != new_folder || *rel != new_rel;
            *folder = new_folder;
            *rel = new_rel;
        }
        if changed {
            target.idx_hint = crate::app::PageIndexHint::Unresolved;
        }
        Some(())
    }

    pub(crate) fn apply(&self, entry: &mut UndoEntry) {
        match entry {
            UndoEntry::Rating {
                changes, origin, ..
            } => {
                changes.retain_mut(|c| {
                    let update = || -> Option<RatingChange> {
                        let mut c = c.clone();
                        c.path_key = self.rewrite(&c.path_key, true)?;
                        self.path(&mut c.source_path)?;
                        if let Some(meta) = &mut c.meta {
                            for value in [&mut meta.source_path, &mut meta.zipdir_representative] {
                                if let Some(path) = value {
                                    *path = self.rewrite(path, false)?;
                                }
                            }
                        }
                        if let Some(path) = &mut c.xmp_target {
                            self.path(path)?;
                        }
                        Some(c)
                    };
                    if let Some(updated) = update() {
                        *c = updated;
                        true
                    } else {
                        false
                    }
                });
                if let Some(origin) = origin {
                    use crate::rating_membership::RatingOriginTarget;
                    match &mut origin.target {
                        RatingOriginTarget::Grid(key) | RatingOriginTarget::Viewer { key, .. } => {
                            if let Some(new) = self.rewrite(key, true) {
                                *key = new;
                            } else {
                                origin.target = RatingOriginTarget::ValueOnly;
                            }
                        }
                        RatingOriginTarget::ValueOnly => {}
                    }
                }
            }
            UndoEntry::Tag { changes, .. } => {
                changes.retain_mut(|c| {
                    let old = c.path.clone();
                    if self.path(&mut c.path).is_none() {
                        return false;
                    }
                    if old != c.path && c.tag_sidecar.is_some() {
                        if let Some(target) =
                            crate::tag_write_worker::sidecar_target_for_real_file(&c.path)
                        {
                            c.tag_sidecar = Some(target);
                        } else {
                            return false;
                        }
                    }
                    true
                });
            }
            UndoEntry::Adjustment { changes, .. } => changes.retain_mut(|c| match &mut c.scope {
                AdjustUndoScope::PageKey(target) => self.target(target).is_some(),
                _ => true,
            }),
            UndoEntry::LocalAdjustment { changes, .. } => {
                changes.retain_mut(|c| self.target(&mut c.target).is_some())
            }
        }
    }
}

impl UndoEntry {
    pub fn summary(&self) -> &str {
        match self {
            UndoEntry::Rating { summary, .. }
            | UndoEntry::Tag { summary, .. }
            | UndoEntry::Adjustment { summary, .. }
            | UndoEntry::LocalAdjustment { summary, .. } => summary,
        }
    }

    /// changes が 1 件以上ある = Undo する価値がある。
    pub fn is_meaningful(&self) -> bool {
        match self {
            UndoEntry::Rating { changes, .. } => !changes.is_empty(),
            UndoEntry::Tag { changes, .. } => !changes.is_empty(),
            UndoEntry::Adjustment { changes, .. } => !changes.is_empty(),
            UndoEntry::LocalAdjustment { changes, .. } => !changes.is_empty(),
        }
    }
}

#[derive(Debug, Default)]
pub struct UndoStack {
    undo: VecDeque<UndoEntry>,
    redo: VecDeque<UndoEntry>,
}

impl UndoStack {
    /// Undo/Redo 各スタックの最大長。erase_undo_stack は 20 だが、メタ操作は
    /// メモリが軽い (PathBuf + Vec<String> 程度) ので 50 まで持たせる。
    pub const CAPACITY: usize = 50;

    pub fn new() -> Self {
        Self::default()
    }

    /// 新規エントリを Undo スタックに積む。Redo スタックはクリアされる。
    /// 空のエントリ ([`UndoEntry::is_meaningful`] が false) は無視。
    pub fn push(&mut self, entry: UndoEntry) {
        if !entry.is_meaningful() {
            return;
        }
        Self::push_capped(&mut self.undo, entry);
        self.redo.clear();
    }

    /// Undo: 最新エントリを取り出す (実行は呼び出し側)。
    /// 呼び出し側は `before` 状態を適用してから [`push_redo`] で Redo に積む。
    pub fn pop_undo(&mut self) -> Option<UndoEntry> {
        self.undo.pop_back()
    }

    /// Redo: 最新エントリを取り出す。
    /// 呼び出し側は `after` 状態を再適用してから [`push_undo_from_redo`] で戻す。
    pub fn pop_redo(&mut self) -> Option<UndoEntry> {
        self.redo.pop_back()
    }

    /// Undo 実行直後にエントリを Redo スタックへ移す。
    pub fn push_redo(&mut self, entry: UndoEntry) {
        Self::push_capped(&mut self.redo, entry);
    }

    /// Redo 実行直後にエントリを Undo スタックへ戻す (Redo を消費しない普通の push と
    /// 違って Redo クリアを伴わない)。
    pub fn push_undo_from_redo(&mut self, entry: UndoEntry) {
        Self::push_capped(&mut self.undo, entry);
    }

    /// 容量上限を超えたら古い順 (front) に捨てる FIFO 切り詰め付き push。
    fn push_capped(deque: &mut VecDeque<UndoEntry>, entry: UndoEntry) {
        deque.push_back(entry);
        while deque.len() > Self::CAPACITY {
            deque.pop_front();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn peek_undo(&self) -> Option<&UndoEntry> {
        self.undo.back()
    }

    pub fn peek_redo(&self) -> Option<&UndoEntry> {
        self.redo.back()
    }

    /// 両スタックを破棄。フォルダ移動時に呼ぶ。
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// Rating-induced navigation retains only rating history. Other entries may
    /// carry page indices and must not cross the automatic landing/close.
    pub fn retain_rating(&mut self) {
        self.undo
            .retain(|entry| matches!(entry, UndoEntry::Rating { .. }));
        self.redo
            .retain(|entry| matches!(entry, UndoEntry::Rating { .. }));
    }

    /// Manual selection wins over both later Undo and Redo in the same grid.
    pub(crate) fn cancel_grid_rating_origins(&mut self, owner: u64, listing: &str) {
        use crate::rating_membership::RatingOriginTarget;
        for entry in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            if let UndoEntry::Rating {
                origin: Some(origin),
                ..
            } = entry
                && origin.owner == owner
                && origin.listing_identity == listing
                && matches!(origin.target, RatingOriginTarget::Grid(_))
            {
                origin.target = RatingOriginTarget::ValueOnly;
            }
        }
    }

    /// 貼り付け / リセットで外部から置き換えたページについて、古い編集 Undo/Redo だけを
    /// 両スタックから除く。Rating / Tag、別ページ、Favorite / Global の補正履歴は残す。
    ///
    /// 1 entry が複数ページを含む場合は対象 change だけを落とし、残りを同じ entry として
    /// 保持する。これにより一括補正の別ページまで Undo 不可にしない。
    pub fn discard_page_edit_changes(
        &mut self,
        page_indices: &[usize],
        page_key: &str,
        adjustment: bool,
        local_adjustment: bool,
    ) {
        fn retain_entry(
            mut entry: UndoEntry,
            page_indices: &[usize],
            page_key: &str,
            adjustment: bool,
            local_adjustment: bool,
        ) -> Option<UndoEntry> {
            match &mut entry {
                UndoEntry::Adjustment { changes, .. } if adjustment => {
                    changes.retain(|change| match &change.scope {
                        AdjustUndoScope::Page(idx) => !page_indices.contains(idx),
                        AdjustUndoScope::PageKey(target) => target.page_key != page_key,
                        AdjustUndoScope::Favorite(_) | AdjustUndoScope::Global => true,
                    });
                }
                UndoEntry::LocalAdjustment { changes, .. } if local_adjustment => {
                    changes.retain(|change| change.target.page_key != page_key);
                }
                _ => {}
            }
            entry.is_meaningful().then_some(entry)
        }

        fn prune(
            stack: &mut VecDeque<UndoEntry>,
            page_indices: &[usize],
            page_key: &str,
            adjustment: bool,
            local_adjustment: bool,
        ) {
            *stack = std::mem::take(stack)
                .into_iter()
                .filter_map(|entry| {
                    retain_entry(entry, page_indices, page_key, adjustment, local_adjustment)
                })
                .collect();
        }

        prune(
            &mut self.undo,
            page_indices,
            page_key,
            adjustment,
            local_adjustment,
        );
        prune(
            &mut self.redo,
            page_indices,
            page_key,
            adjustment,
            local_adjustment,
        );
    }

    pub fn apply_path_moves(&mut self, moves: &[UndoPathMove]) {
        self.apply_path_event(&UndoPathEvent::moves(moves));
    }

    pub fn discard_paths(&mut self, paths: &[PathBuf]) {
        self.apply_path_event(&UndoPathEvent::discard(paths));
    }

    pub(crate) fn apply_path_event(&mut self, event: &UndoPathEvent) {
        for stack in [&mut self.undo, &mut self.redo] {
            for entry in stack.iter_mut() {
                event.apply(entry);
            }
            stack.retain(UndoEntry::is_meaningful);
        }
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_target(page_key: &str, idx: usize) -> crate::app::PageAdjustmentTarget {
        crate::app::PageAdjustmentTarget {
            page_key: page_key.into(),
            location_path: None,
            sidecar_coords: None,
            compiled_book: false,
            idx_hint: crate::app::PageIndexHint::At(idx),
        }
    }

    fn rating_entry(path: &str, before: u8, after: u8) -> UndoEntry {
        UndoEntry::Rating {
            changes: vec![RatingChange {
                path_key: path.to_lowercase(),
                source_path: PathBuf::from(path),
                meta: None,
                xmp_target: None,
                before,
                after,
            }],
            summary: format!("★{after}"),
            origin: None,
        }
    }

    fn adjust_entry(
        scope: AdjustUndoScope,
        before: Option<AdjustParams>,
        after: Option<AdjustParams>,
    ) -> UndoEntry {
        UndoEntry::Adjustment {
            changes: vec![AdjustmentChange {
                scope,
                before,
                after,
            }],
            summary: "adj".into(),
        }
    }

    fn tag_entry(path: &str, before: Vec<&str>, after: Vec<&str>) -> UndoEntry {
        UndoEntry::Tag {
            changes: vec![TagChange {
                path: PathBuf::from(path),
                tag_sidecar: None,
                before: before.into_iter().map(String::from).collect(),
                after: after.into_iter().map(String::from).collect(),
            }],
            summary: "tag".into(),
        }
    }

    fn path_move(from: &str, to: &str) -> UndoPathMove {
        UndoPathMove {
            from: from.into(),
            to: to.into(),
        }
    }

    fn path_entries(path: &str) -> Vec<UndoEntry> {
        let mut target = page_target(&path.to_lowercase(), 7);
        target.location_path = Some(path.into());
        target.sidecar_coords = Some((
            std::path::Path::new(path).parent().unwrap().into(),
            crate::sidecar::real_file_rel_key(std::path::Path::new(path)).unwrap(),
        ));
        vec![
            rating_entry(path, 1, 4),
            tag_entry(path, vec!["#before"], vec!["#after"]),
            adjust_entry(
                AdjustUndoScope::PageKey(target.clone()),
                None,
                Some(AdjustParams::default()),
            ),
            UndoEntry::LocalAdjustment {
                changes: vec![LocalAdjustmentChange {
                    target,
                    before: Default::default(),
                    after: Default::default(),
                }],
                summary: "local".into(),
            },
        ]
    }

    fn assert_entry_path(entry: &UndoEntry, path: &str) {
        match entry {
            UndoEntry::Rating { changes, .. } => {
                assert_eq!(changes[0].path_key, path.to_lowercase());
                assert_eq!(changes[0].source_path, PathBuf::from(path));
            }
            UndoEntry::Tag { changes, .. } => assert_eq!(changes[0].path, PathBuf::from(path)),
            UndoEntry::Adjustment { changes, .. } => {
                let AdjustUndoScope::PageKey(target) = &changes[0].scope else {
                    panic!()
                };
                assert_eq!(target.page_key, path.to_lowercase());
                assert_eq!(target.location_path, Some(path.into()));
                assert_eq!(target.idx_hint, crate::app::PageIndexHint::Unresolved);
            }
            UndoEntry::LocalAdjustment { changes, .. } => {
                assert_eq!(changes[0].target.page_key, path.to_lowercase());
                assert_eq!(
                    changes[0].target.idx_hint,
                    crate::app::PageIndexHint::Unresolved
                );
            }
        }
    }

    #[test]
    fn undo_path_moves_1353_large_simultaneous_map_and_unicode_suffix() {
        let moves: Vec<_> = (0..9999)
            .map(|i| {
                path_move(
                    &format!("C:/Book/{i:04}.jpg"),
                    &format!("C:/Book/{:04}.jpg", 9998 - i),
                )
            })
            .collect();
        let changes = (0..9999)
            .map(|i| TagChange {
                path: format!("C:/Book/{i:04}.jpg").into(),
                tag_sidecar: None,
                before: vec![i.to_string()],
                after: vec![],
            })
            .collect();
        let mut stack = UndoStack::new();
        stack.push(UndoEntry::Tag {
            changes,
            summary: "large".into(),
        });
        stack.apply_path_moves(&moves);
        let UndoEntry::Tag { changes, .. } = stack.peek_undo().unwrap() else {
            panic!()
        };
        assert_eq!(changes.len(), 9999);
        for (i, change) in changes.iter().enumerate() {
            assert_eq!(
                change.path,
                PathBuf::from(format!("C:/Book/{:04}.jpg", 9998 - i))
            );
            assert_eq!(change.before, vec![i.to_string()]);
        }
        let event = UndoPathEvent::moves(&[path_move("C:/Old", "D:/New")]);
        assert_eq!(
            event.rewrite("C:/Old/\u{130}/Mixed.JPG", false).unwrap(),
            "D:/New/\u{130}/Mixed.JPG"
        );
    }

    #[test]
    fn undo_path_moves_1353_sequential_all_kinds_both_stacks() {
        let mut stack = UndoStack::new();
        for entry in path_entries("C:/pics/A.jpg") {
            stack.push_undo_from_redo(entry.clone());
            stack.push_redo(entry);
        }
        stack.apply_path_moves(&[path_move("C:/pics/A.jpg", "C:/pics/C.jpg")]);
        stack.apply_path_moves(&[path_move("C:/pics/B.jpg", "C:/pics/A.jpg")]);
        for entry in stack.undo.iter().chain(stack.redo.iter()) {
            assert_entry_path(entry, "C:/pics/C.jpg");
        }
        assert_eq!((stack.undo_len(), stack.redo_len()), (4, 4));
    }

    #[test]
    fn undo_path_moves_1353_swap_is_simultaneous_and_order_independent() {
        for reverse in [false, true] {
            let mut stack = UndoStack::new();
            stack.push(tag_entry("C:/A.jpg", vec![], vec!["#a"]));
            stack.push_redo(tag_entry("C:/B.jpg", vec![], vec!["#b"]));
            let mut moves = vec![
                path_move("C:/A.jpg", "C:/B.jpg"),
                path_move("C:/B.jpg", "C:/A.jpg"),
            ];
            if reverse {
                moves.reverse();
            }
            stack.apply_path_moves(&moves);
            assert_entry_path(stack.peek_undo().unwrap(), "C:/B.jpg");
            assert_entry_path(stack.peek_redo().unwrap(), "C:/A.jpg");
        }
    }

    #[test]
    fn undo_path_moves_1353_tree_archive_boundary_longest_and_spelling() {
        let event = UndoPathEvent::moves(&[
            path_move("C:/foo", "C:/renamed"),
            path_move("C:/foo/Book.zip", "D:/special.zip"),
        ]);
        assert_eq!(
            event.rewrite("C:/foo/Mixed/File.JPG", false).unwrap(),
            "C:/renamed/Mixed/File.JPG"
        );
        assert_eq!(
            event
                .rewrite("C:/foo/Book.zip::Dir/Page.JPG", false)
                .unwrap(),
            "D:/special.zip::Dir/Page.JPG"
        );
        assert_eq!(
            event.rewrite("C:/foobar/Page.JPG", false).unwrap(),
            "C:/foobar/Page.JPG"
        );
    }

    #[test]
    fn undo_path_moves_1353_trailing_separators_match_children() {
        let event = UndoPathEvent::moves(&[path_move("C:\\Old\\", "D:\\New\\")]);
        assert_eq!(
            event.rewrite("C:\\Old\\A.jpg", false).unwrap(),
            "D:\\New\\A.jpg"
        );
        assert_eq!(event.rewrite("c:/old/a.jpg", true).unwrap(), "d:/new/a.jpg");
        assert!(event.rewrite("D:\\New\\B.jpg", false).is_none());
        let event = UndoPathEvent::discard(&["C:\\Old\\".into()]);
        assert!(event.rewrite("C:\\Old\\A.jpg", false).is_none());
    }

    #[test]
    fn undo_path_moves_1353_destination_collision_retains_other_changes() {
        let mut stack = UndoStack::new();
        let mut entry = tag_entry("C:/destination/a.jpg", vec![], vec!["#stale"]);
        if let UndoEntry::Tag { changes, .. } = &mut entry {
            changes.push(TagChange {
                path: "C:/other.jpg".into(),
                tag_sidecar: None,
                before: vec![],
                after: vec![],
            });
        }
        stack.push(entry);
        stack.push_redo(rating_entry("C:/destination/a.jpg", 1, 2));
        stack.apply_path_moves(&[path_move("C:/source", "C:/destination")]);
        assert_entry_path(stack.peek_undo().unwrap(), "C:/other.jpg");
        assert!(!stack.can_redo());
    }

    #[test]
    fn undo_path_moves_1353_case_only_preserves_entries_and_sidecars() {
        let mut stack = UndoStack::new();
        for entry in path_entries("C:/pics/Page.JPG") {
            stack.push(entry);
        }
        stack.apply_path_moves(&[path_move("C:/pics/Page.JPG", "C:/pics/PAGE.jpg")]);
        assert_eq!(stack.undo_len(), 4);
        for entry in &stack.undo {
            assert_entry_path(entry, "C:/pics/PAGE.jpg");
        }
        let UndoEntry::Adjustment { changes, .. } = &stack.undo[2] else {
            panic!()
        };
        let AdjustUndoScope::PageKey(target) = &changes[0].scope else {
            panic!()
        };
        assert_eq!(
            target.sidecar_coords,
            Some(("C:/pics".into(), "page.jpg".into()))
        );
    }

    #[test]
    fn undo_path_moves_1353_delete_prunes_only_matching_changes() {
        let mut stack = UndoStack::new();
        for path in [
            "C:/foo/Page.jpg",
            "C:/foo.zip::Page.jpg",
            "C:/foobar/Page.jpg",
        ] {
            stack.push(tag_entry(path, vec![], vec!["#tag"]));
        }
        stack.push_redo(rating_entry("C:/foo.zip::Page.jpg", 1, 3));
        stack.discard_paths(&["C:/foo".into(), "C:/foo.zip".into()]);
        assert_eq!(stack.undo_len(), 1);
        assert_entry_path(stack.peek_undo().unwrap(), "C:/foobar/Page.jpg");
        assert!(!stack.can_redo());
    }

    #[test]
    fn undo_path_moves_1353_rating_metadata_xmp_origin_and_tag_sidecar() {
        use crate::rating_membership::{RatingOrigin, RatingOriginTarget};
        for viewer in [false, true] {
            let mut stack = UndoStack::new();
            let mut meta =
                crate::rating_db::RatingMeta::new(crate::rating_db::RatingItemKind::Image);
            meta.source_path = Some("C:/Old/Mixed.JPG".into());
            let origin_key = "c:/old/mixed.jpg".to_owned();
            stack.push(UndoEntry::Rating {
                changes: vec![RatingChange {
                    path_key: origin_key.clone(),
                    source_path: "C:/Old/Mixed.JPG".into(),
                    meta: Some(meta),
                    xmp_target: Some("C:/Old/Mixed.JPG".into()),
                    before: 1,
                    after: 4,
                }],
                origin: Some(RatingOrigin {
                    owner: 1,
                    listing_identity: "list".into(),
                    target: if viewer {
                        RatingOriginTarget::Viewer {
                            key: origin_key,
                            presentation: crate::app::ViewerPresentation::Fullscreen,
                        }
                    } else {
                        RatingOriginTarget::Grid(origin_key)
                    },
                }),
                summary: "rating".into(),
            });
            stack.apply_path_moves(&[path_move("C:/Old", "D:/New")]);
            let UndoEntry::Rating {
                changes, origin, ..
            } = stack.peek_undo().unwrap()
            else {
                panic!()
            };
            assert_eq!(changes[0].source_path, PathBuf::from("D:/New/Mixed.JPG"));
            assert_eq!(
                changes[0].meta.as_ref().unwrap().source_path.as_deref(),
                Some("D:/New/Mixed.JPG")
            );
            assert_eq!(changes[0].xmp_target, Some("D:/New/Mixed.JPG".into()));
            assert_eq!(
                origin.as_ref().unwrap().target.key().unwrap(),
                "d:/new/mixed.jpg"
            );
        }
        let mut stack = UndoStack::new();
        stack.push(UndoEntry::Tag {
            changes: vec![TagChange {
                path: "C:/Old/Mixed.JPG".into(),
                tag_sidecar: crate::tag_write_worker::sidecar_target_for_real_file(
                    std::path::Path::new("C:/Old/Mixed.JPG"),
                ),
                before: vec![],
                after: vec!["#tag".into()],
            }],
            summary: "tag".into(),
        });
        stack.apply_path_moves(&[path_move("C:/Old/Mixed.JPG", "D:/New/Other.JPG")]);
        let UndoEntry::Tag { changes, .. } = stack.peek_undo().unwrap() else {
            panic!()
        };
        assert_eq!(
            changes[0].tag_sidecar,
            crate::tag_write_worker::sidecar_target_for_real_file(std::path::Path::new(
                "D:/New/Other.JPG"
            ))
        );
    }

    #[test]
    fn undo_path_moves_1353_destination_prunes_all_kinds_preserves_other_scopes() {
        let mut stack = UndoStack::new();
        for entry in path_entries("C:/destination/Page.jpg") {
            stack.push(entry);
        }
        stack.push(adjust_entry(
            AdjustUndoScope::Global,
            None,
            Some(Default::default()),
        ));
        stack.push(adjust_entry(
            AdjustUndoScope::Favorite(uuid::Uuid::nil()),
            None,
            Some(Default::default()),
        ));
        stack.push(adjust_entry(
            AdjustUndoScope::Page(5),
            None,
            Some(Default::default()),
        ));
        stack.apply_path_moves(&[path_move("C:/source", "C:/destination")]);
        assert_eq!(stack.undo_len(), 3);
        assert!(
            stack
                .undo
                .iter()
                .all(|entry| matches!(entry, UndoEntry::Adjustment { .. }))
        );
    }

    #[test]
    fn undo_path_moves_1353_virtual_sidecar_and_unbuildable_target() {
        let mut stack = UndoStack::new();
        let mut target = page_target("c:/foo/book.zip::dir/page.jpg", 1);
        target.sidecar_coords = Some(("C:/foo".into(), "book.zip::dir/page.jpg".into()));
        stack.push(adjust_entry(
            AdjustUndoScope::PageKey(target),
            None,
            Some(Default::default()),
        ));
        stack.apply_path_moves(&[path_move("C:/foo/book.zip", "D:/new/Book.zip")]);
        let UndoEntry::Adjustment { changes, .. } = stack.peek_undo().unwrap() else {
            panic!()
        };
        let AdjustUndoScope::PageKey(target) = &changes[0].scope else {
            panic!()
        };
        assert_eq!(
            target.sidecar_coords,
            Some(("D:/new".into(), "book.zip::dir/page.jpg".into()))
        );
        stack.apply_path_moves(&[path_move("D:/new/Book.zip", "")]);
        assert!(!stack.can_undo());
    }

    #[test]
    fn push_pop_cycle() {
        let mut s = UndoStack::new();
        assert!(!s.can_undo());
        s.push(rating_entry("c:/a.jpg", 0, 3));
        s.push(rating_entry("c:/b.jpg", 2, 5));
        assert_eq!(s.undo_len(), 2);
        assert!(s.can_undo());
        assert!(!s.can_redo());

        let popped = s.pop_undo().unwrap();
        match popped {
            UndoEntry::Rating { changes, .. } => {
                assert_eq!(changes[0].path_key, "c:/b.jpg");
                assert_eq!(changes[0].before, 2);
                assert_eq!(changes[0].after, 5);
            }
            _ => panic!("expected rating"),
        }
    }

    #[test]
    fn push_clears_redo() {
        let mut s = UndoStack::new();
        s.push(rating_entry("c:/a.jpg", 0, 3));
        let entry = s.pop_undo().unwrap();
        s.push_redo(entry);
        assert_eq!(s.redo_len(), 1);

        // 新しい操作は redo を捨てる
        s.push(rating_entry("c:/b.jpg", 0, 4));
        assert_eq!(s.redo_len(), 0);
        assert_eq!(s.undo_len(), 1);
    }

    #[test]
    fn redo_round_trip_preserves_after_state() {
        let mut s = UndoStack::new();
        s.push(rating_entry("c:/a.jpg", 1, 4));

        // Undo: pop → push to redo
        let e = s.pop_undo().unwrap();
        s.push_redo(e);
        assert!(s.can_redo());

        // Redo: pop redo → push back to undo
        let e = s.pop_redo().unwrap();
        match &e {
            UndoEntry::Rating { changes, .. } => {
                assert_eq!(changes[0].before, 1);
                assert_eq!(changes[0].after, 4);
            }
            _ => panic!(),
        }
        s.push_undo_from_redo(e);
        assert!(s.can_undo());
        assert!(!s.can_redo());
    }

    #[test]
    fn capacity_overflow_drops_oldest() {
        let mut s = UndoStack::new();
        for i in 0..(UndoStack::CAPACITY + 5) {
            s.push(rating_entry(&format!("c:/{i}.jpg"), 0, 1));
        }
        assert_eq!(s.undo_len(), UndoStack::CAPACITY);
        // 最古 5 件は捨てられている
        let oldest = match s.peek_undo() {
            Some(UndoEntry::Rating { changes, .. }) => changes[0].path_key.clone(),
            _ => panic!(),
        };
        // 最新のは "54.jpg" (CAPACITY=50, 0..55 で push)
        assert_eq!(oldest, format!("c:/{}.jpg", UndoStack::CAPACITY + 4));
    }

    #[test]
    fn empty_changes_are_ignored() {
        let mut s = UndoStack::new();
        s.push(UndoEntry::Rating {
            changes: vec![],
            summary: "noop".into(),
            origin: None,
        });
        s.push(UndoEntry::Tag {
            changes: vec![],
            summary: "noop".into(),
        });
        s.push(UndoEntry::Adjustment {
            changes: vec![],
            summary: "noop".into(),
        });
        assert!(!s.can_undo());
    }

    #[test]
    fn adjustment_entry_round_trip() {
        let mut s = UndoStack::new();
        let before = AdjustParams::default();
        let mut after = AdjustParams::default();
        after.brightness = 25.0;
        s.push(adjust_entry(
            AdjustUndoScope::Page(7),
            None,
            Some(after.clone()),
        ));
        s.push(adjust_entry(
            AdjustUndoScope::Global,
            Some(before.clone()),
            Some(after.clone()),
        ));
        assert_eq!(s.undo_len(), 2);

        // pop → push_redo
        let e = s.pop_undo().unwrap();
        match &e {
            UndoEntry::Adjustment { changes, .. } => {
                assert!(matches!(changes[0].scope, AdjustUndoScope::Global));
                assert_eq!(changes[0].before.as_ref().unwrap().brightness, 0.0);
                assert_eq!(changes[0].after.as_ref().unwrap().brightness, 25.0);
            }
            _ => panic!("expected adjustment"),
        }
        s.push_redo(e);
        assert_eq!(s.redo_len(), 1);
    }

    #[test]
    fn clear_drops_both_stacks() {
        let mut s = UndoStack::new();
        s.push(rating_entry("c:/a.jpg", 0, 3));
        let e = s.pop_undo().unwrap();
        s.push_redo(e);
        assert!(s.can_redo());

        s.push(tag_entry("c:/b.jpg", vec!["#a"], vec!["#a", "#b"]));
        s.clear();
        assert!(!s.can_undo());
        assert!(!s.can_redo());
    }

    #[test]
    fn rating_grid_origin_cancellation_is_scoped_and_keeps_both_value_histories() {
        use crate::rating_membership::{RatingOrigin, RatingOriginTarget};
        let entry = |owner, listing: &str, target| {
            let mut entry = rating_entry("c:/a.jpg", 3, 4);
            let UndoEntry::Rating { origin, .. } = &mut entry else {
                unreachable!()
            };
            *origin = Some(RatingOrigin {
                owner,
                listing_identity: listing.into(),
                target,
            });
            entry
        };
        let grid = || RatingOriginTarget::Grid("a".into());
        let viewer = RatingOriginTarget::Viewer {
            key: "a".into(),
            presentation: crate::app::ViewerPresentation::Fullscreen,
        };
        let mut stack = UndoStack::new();
        stack.push(entry(17, "list", grid()));
        stack.push(entry(18, "list", grid()));
        stack.push(entry(17, "other", grid()));
        stack.push(entry(17, "list", viewer.clone()));
        stack.push(entry(17, "list", grid()));
        let redo = stack.pop_undo().unwrap();
        stack.push_redo(redo);
        stack.cancel_grid_rating_origins(17, "list");
        let targets = stack
            .undo
            .iter()
            .chain(stack.redo.iter())
            .map(|entry| {
                let UndoEntry::Rating {
                    origin: Some(origin),
                    changes,
                    ..
                } = entry
                else {
                    unreachable!()
                };
                assert_eq!(changes[0].before, 3);
                assert_eq!(changes[0].after, 4);
                origin.target.clone()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            targets,
            vec![
                RatingOriginTarget::ValueOnly,
                grid(),
                grid(),
                viewer,
                RatingOriginTarget::ValueOnly
            ]
        );
        assert_eq!(stack.undo_len(), 4);
        assert_eq!(stack.redo_len(), 1);
    }

    #[test]
    fn retain_rating_keeps_both_stack_orders_and_stable_origins() {
        let origin = crate::rating_membership::RatingOrigin {
            owner: 17,
            listing_identity: "listing".into(),
            target: crate::rating_membership::RatingOriginTarget::Viewer {
                key: "origin-page".into(),
                presentation: crate::app::ViewerPresentation::Fullscreen,
            },
        };
        let mut with_origin = rating_entry("c:/a.jpg", 3, 4);
        let UndoEntry::Rating { origin: stored, .. } = &mut with_origin else {
            panic!("expected rating");
        };
        *stored = Some(origin.clone());
        let non_rating = || {
            vec![
                tag_entry("c:/tag.jpg", vec!["a"], vec!["b"]),
                adjust_entry(
                    AdjustUndoScope::Page(2),
                    None,
                    Some(AdjustParams::default()),
                ),
                UndoEntry::LocalAdjustment {
                    changes: vec![LocalAdjustmentChange {
                        target: page_target("local-page", 2),
                        before: local_adjust_core::LocalAdjustmentLayers::default(),
                        after: local_adjust_core::LocalAdjustmentLayers::default(),
                    }],
                    summary: "local".into(),
                },
            ]
        };
        let mut s = UndoStack::new();
        s.undo.push_back(with_origin.clone());
        s.undo.extend(non_rating());
        s.undo.push_back(rating_entry("c:/b.jpg", 1, 2));
        s.redo.push_back(rating_entry("c:/c.jpg", 2, 3));
        s.redo.extend(non_rating());
        s.redo.push_back(with_origin);

        s.retain_rating();

        assert_eq!(s.undo_len(), 2);
        assert_eq!(s.redo_len(), 2);
        for (entry, expected_key, expected_origin) in [
            (&s.undo[0], "c:/a.jpg", Some(&origin)),
            (&s.undo[1], "c:/b.jpg", None),
            (&s.redo[0], "c:/c.jpg", None),
            (&s.redo[1], "c:/a.jpg", Some(&origin)),
        ] {
            let UndoEntry::Rating {
                changes,
                origin: stored,
                ..
            } = entry
            else {
                panic!("non-rating entry retained");
            };
            assert_eq!(changes[0].path_key, expected_key);
            assert_eq!(stored.as_ref(), expected_origin);
        }
        s.retain_rating();
        assert_eq!(s.undo_len(), 2);
        assert_eq!(s.redo_len(), 2);
    }

    #[test]
    fn retain_rating_drops_non_rating_only_stacks() {
        let mut s = UndoStack::new();
        s.undo.push_back(tag_entry("c:/tag.jpg", vec![], vec!["a"]));
        s.redo.push_back(adjust_entry(
            AdjustUndoScope::Page(0),
            None,
            Some(AdjustParams::default()),
        ));
        s.retain_rating();
        assert!(!s.can_undo());
        assert!(!s.can_redo());
    }

    #[test]
    fn edit_bundle_bulk_discard_keeps_metadata_and_other_page_changes() {
        let mut s = UndoStack::new();
        s.push(rating_entry("c:/rating.jpg", 0, 3));
        s.push(UndoEntry::Adjustment {
            changes: vec![
                AdjustmentChange {
                    scope: AdjustUndoScope::Page(7),
                    before: None,
                    after: Some(AdjustParams::default()),
                },
                AdjustmentChange {
                    scope: AdjustUndoScope::Page(8),
                    before: None,
                    after: Some(AdjustParams::default()),
                },
                AdjustmentChange {
                    scope: AdjustUndoScope::PageKey(crate::app::PageAdjustmentTarget {
                        page_key: "remote-target".to_string(),
                        location_path: None,
                        sidecar_coords: None,
                        compiled_book: false,
                        idx_hint: crate::app::PageIndexHint::Unresolved,
                    }),
                    before: None,
                    after: Some(AdjustParams::default()),
                },
                AdjustmentChange {
                    scope: AdjustUndoScope::Global,
                    before: Some(AdjustParams::default()),
                    after: Some(AdjustParams {
                        brightness: 0.5,
                        ..AdjustParams::default()
                    }),
                },
            ],
            summary: "mixed adjustment".to_string(),
        });
        s.push(UndoEntry::LocalAdjustment {
            changes: vec![
                LocalAdjustmentChange {
                    target: page_target("remote-target", 7),
                    before: local_adjust_core::LocalAdjustmentLayers::default(),
                    after: local_adjust_core::LocalAdjustmentLayers::new(vec![
                        local_adjust_core::LocalAdjustmentLayer::new(
                            "target",
                            local_adjust_core::LocalMask::Full,
                            local_adjust_core::LocalEffect::None,
                        ),
                    ]),
                },
                LocalAdjustmentChange {
                    // A reused index cannot make another key part of the reset.
                    target: page_target("other-local-page", 7),
                    before: local_adjust_core::LocalAdjustmentLayers::default(),
                    after: local_adjust_core::LocalAdjustmentLayers::new(vec![
                        local_adjust_core::LocalAdjustmentLayer::new(
                            "other",
                            local_adjust_core::LocalMask::Full,
                            local_adjust_core::LocalEffect::None,
                        ),
                    ]),
                },
            ],
            summary: "mixed local adjustment".to_string(),
        });
        let local_entry = s.pop_undo().unwrap();
        s.push_redo(local_entry);

        s.discard_page_edit_changes(&[7], "remote-target", true, true);

        assert_eq!(s.undo_len(), 2, "rating と adjustment entry は残る");
        assert_eq!(s.redo_len(), 1, "別ページの local-adjust change は残る");
        match &s.undo[1] {
            UndoEntry::Adjustment { changes, .. } => {
                assert_eq!(changes.len(), 2);
                assert!(matches!(changes[0].scope, AdjustUndoScope::Page(8)));
                assert!(matches!(changes[1].scope, AdjustUndoScope::Global));
            }
            _ => panic!("expected adjustment"),
        }
        match &s.redo[0] {
            UndoEntry::LocalAdjustment { changes, .. } => {
                assert_eq!(changes.len(), 1);
                assert_eq!(changes[0].target.page_key, "other-local-page");
            }
            _ => panic!("expected local adjustment"),
        }
    }
}
