//! ファイル名 prefix スタックの純ロジック (`docs/filename-stack-plan.md`)。
//!
//! フォルダ内のメディア (画像 + 動画) を「投稿 = スタック」に畳むためのグループ化を行う。
//! pixiv / danbooru 等のダウンローダは 1 投稿に複数画像があるとファイル名の前半 (prefix)
//! が共通で後半 (suffix) だけ変わる (例: `12345678_p0.jpg` / `12345678_p1.jpg`)。これを
//! prefix でまとめて一覧の見通しを上げる。
//!
//! # グループ化キー
//! ファイル名 (拡張子を除いた basename) の「**末尾の区切り文字の前**」。既定の区切り文字は
//! `_` (設定 `stack_separator`)。例: `12345678_p0` → 末尾 `_` の前 = `12345678`。区切り文字が
//! 無いファイルは basename 全体 (= 単独スタック)。区切り文字の手前が空になるケース
//! (例 `_p0`) は意味のある prefix が無いので basename 全体にフォールバックする。
//!
//! # 動画
//! 動画は **決してスタックに混ぜない** (plan §3.2/§4)。各動画を必ず単独グループにする。
//!
//! # 純データ
//! I/O を一切行わない純ロジックなので UI スレッドで呼んでもブロックしない。表示用の
//! `GridItem` 生成や `self.items` への適用は呼び出し側 (App) が行う。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::grid_item::GridItem;
use crate::settings::{ListingSortMetadata, SortOrder};

/// サブ展開ビューなど複数フォルダのメディアを 1 本の一覧に混ぜるとき、同じ prefix が
/// 別フォルダ間で衝突しないようにする内部区切り。
const PARENT_SCOPE_SEPARATOR: &str = "\u{1f}";

/// Display only the grouping prefix; the parent scope remains part of the identity key.
pub fn stack_display_name(key: &str) -> &str {
    key.split_once(PARENT_SCOPE_SEPARATOR)
        .map_or(key, |(_, prefix)| prefix)
}

/// グループ化対象の 1 メディア。
#[derive(Clone, Debug, PartialEq)]
pub struct StackMember {
    pub path: PathBuf,
    /// 更新日時 (秒)。日付ソート用。
    pub mtime: i64,
    /// ファイルサイズ (バイト)。
    pub size: Option<i64>,
    /// Complete listing snapshot; comparisons must not reconstruct it from display values.
    pub(crate) sort_meta: ListingSortMetadata,
    /// 動画か (動画は単独グループに固定する)。
    pub is_video: bool,
}

/// 1 スタック (= フォルダ内の一時的な仮想本)。`members` は表示 sort 済みで常に非空。
#[derive(Clone, Debug, PartialEq)]
pub struct StackGroup {
    /// グループ化キー (prefix)。単独グループや動画は内部用の一意キーになることもある
    /// (表示には使わない)。
    pub key: String,
    /// メンバー。表示 sort 順。`len() >= 1`。
    pub members: Vec<StackMember>,
}

impl StackGroup {
    /// 元一覧で最初のメンバー。サムネに使う。
    pub fn representative(&self) -> &StackMember {
        &self.members[0]
    }

    /// メンバー数 (バッジ表示用)。
    pub fn count(&self) -> usize {
        self.members.len()
    }

    /// バッジ付きで「畳んだスタック」として描くグループか。
    /// = 画像が 2 枚以上。単独 (1 枚) や動画グループは通常サムネイルとして描く (バッジなし)。
    pub fn is_stack(&self) -> bool {
        self.members.len() >= 2 && !self.members[0].is_video
    }
}

/// 拡張子を除いた basename (`stem`) から prefix (末尾区切り文字の前) を取り出す。
///
/// - 区切り文字が無ければ `stem` 全体。
/// - 末尾が区切り文字 (例 `foo_`) のときはその手前 (`foo`)。
/// - 区切り文字の手前が空になる (例 `_p0`、先頭が区切り文字で末尾でもない場合は
///   rfind が 0 を返す) ときは意味のある prefix が無いので `stem` 全体を返す。
pub fn prefix_of(stem: &str, separator: char) -> &str {
    match stem.rfind(separator) {
        Some(0) | None => stem,
        Some(pos) => &stem[..pos],
    }
}

/// `path` の拡張子を除いた basename を返す (無ければ空文字列)。
fn stem_of(path: &Path) -> &str {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("")
}

/// `path` のファイル名 (拡張子付き) を返す (無ければ空文字列)。
#[cfg(test)]
fn name_of(path: &Path) -> &str {
    path.file_name().and_then(|s| s.to_str()).unwrap_or("")
}

/// メディア列を prefix でグループ化する。
///
/// - 画像: stem の末尾区切り文字の前でグループ化。
/// - 動画: 各々を単独グループに固定 (path を一意キーにする)。
/// - グループとメンバーは入力の初出順。入力はスタックなしの表示一覧の順。
/// - `sort` は既存呼び出しとの互換用。表示済みの順を設定から推定し直さない。
///
/// 戻り値のグループ順 = 表示順。`materialize` 系の呼び出し側はこの順でセルを並べる。
pub fn group_media(media: Vec<StackMember>, separator: char, sort: SortOrder) -> Vec<StackGroup> {
    // 組み込み既定ルール = 各メディアの prefix (末尾区切りの前) をグループキーにする。
    // 動画は group_by_keys が一意キーへ上書きするので、ここでの値は使われない。
    let keys: Vec<String> = media
        .iter()
        .map(|m| {
            let stem = stem_of(&m.path);
            let p = prefix_of(stem, separator);
            if p.is_empty() {
                stem.to_string()
            } else {
                p.to_string()
            }
        })
        .collect();
    group_by_keys(media, &keys, sort)
}

/// 親フォルダをグループキーに混ぜた、組み込み prefix ルールのキー列を作る。
///
/// サブ展開ビューでは複数フォルダの画像が 1 本の一覧に混ざるため、通常の prefix だけで
/// グループ化すると `post_p0.jpg` / `post_p1.jpg` が別フォルダ間で誤って同じスタックに
/// 入ってしまう。ここでは `親フォルダ + prefix` を内部キーにして、同じ親フォルダ内だけで
/// 畳まれるようにする。動画は `group_by_keys` 側で必ず単独化されるので任意キーでよい。
pub fn parent_scoped_group_keys(media: &[StackMember], separator: char) -> Vec<String> {
    media
        .iter()
        .map(|m| {
            let stem = stem_of(&m.path);
            let p = prefix_of(stem, separator);
            let prefix = if p.is_empty() { stem } else { p };
            parent_scoped_key_for_path(&m.path, prefix)
        })
        .collect()
}

/// 親フォルダでスコープした組み込み prefix スタック。
pub fn group_media_by_parent(
    media: Vec<StackMember>,
    separator: char,
    sort: SortOrder,
) -> Vec<StackGroup> {
    let keys = parent_scoped_group_keys(&media, separator);
    group_by_keys(media, &keys, sort)
}

/// 任意のキーを親フォルダでスコープする。サブ展開時のスクリプト分類結果にも使う。
pub fn parent_scoped_key_for_path(path: &Path, key: &str) -> String {
    let parent_key = path
        .parent()
        .map(crate::adjustment_db::normalize_path)
        .unwrap_or_default();
    format!("{parent_key}{PARENT_SCOPE_SEPARATOR}{key}")
}

/// 既に算出済みのグループキー (`media` と同じ長さ) からグループを組み立てる。
///
/// - 同じキー = 同じグループ。グループ順はキーの **初出順** (HashMap 反復順は非決定
///   なので `order` で安定化)。
/// - **動画は keys に関わらず必ず単独グループ** (path 由来の一意キーへ上書き。plan §3.2/§4)。
/// - グループ内メンバーも入力の相対順を保持する。`sort` では並べ直さない。
///
/// ユーザー定義スクリプト ([`crate::filename_stack_script`]) も組み込み既定
/// ([`group_media`]) も、このキー → グループ変換を共有する。
pub fn group_by_keys(
    media: Vec<StackMember>,
    keys: &[String],
    _sort: SortOrder,
) -> Vec<StackGroup> {
    debug_assert_eq!(media.len(), keys.len());
    let mut map: HashMap<String, Vec<StackMember>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for (i, m) in media.into_iter().enumerate() {
        let key = if m.is_video {
            // 動画はスタックに混ぜない。path を一意キーにして必ず単独グループにする。
            format!("\u{0}video\u{0}{}", m.path.display())
        } else {
            keys.get(i).cloned().unwrap_or_default()
        };
        if !map.contains_key(&key) {
            order.push(key.clone());
        }
        map.entry(key).or_default().push(m);
    }

    let mut groups: Vec<StackGroup> = Vec::with_capacity(order.len());
    for key in order {
        let members = map.remove(&key).expect("key inserted into map");
        groups.push(StackGroup { key, members });
    }

    groups
}

/// Rating facts validate the captured request; ordering belongs to the displayed
/// listing, including fallback/book order and parent-scoped subfolder order.
pub(crate) fn group_by_keys_with_order(
    media: Vec<StackMember>,
    keys: &[String],
    order: crate::rating_sort::ListingOrderRequest,
    rating_keys: Option<&HashMap<String, crate::rating_sort::RatingSortKey>>,
) -> Vec<StackGroup> {
    match order {
        crate::rating_sort::ListingOrderRequest::Standard(sort) => {
            return group_by_keys(media, keys, sort);
        }
        crate::rating_sort::ListingOrderRequest::Shuffle { .. } => {
            let mut groups = group_by_keys(media, keys, SortOrder::FileName);
            for group in &mut groups {
                group.members.sort_by(|a, b| {
                    SortOrder::FileName
                        .name_key(name_of(&a.path))
                        .compare_file_name(&SortOrder::FileName.name_key(name_of(&b.path)))
                        .then_with(|| a.path.cmp(&b.path))
                });
            }
            return groups;
        }
        crate::rating_sort::ListingOrderRequest::Rating(_) => {}
    }
    let rating_keys = rating_keys.expect("rating stack order requires complete physical facts");
    debug_assert!(media.iter().all(|member| {
        rating_keys.contains_key(&crate::adjustment_db::normalize_path(&member.path))
    }));
    group_by_keys(media, keys, SortOrder::FileName)
}

/// Construction input: positions in the already arranged, unstacked listing.
/// Converted once to cell anchors; per-member positions are not retained by the view.
#[derive(Clone, Default)]
pub(crate) struct StackListingOrder {
    passthrough: Vec<usize>,
    media: HashMap<PathBuf, usize>,
}

impl StackListingOrder {
    pub(crate) fn from_items(items: &[GridItem]) -> Self {
        let mut order = Self::default();
        for (position, item) in items.iter().enumerate() {
            match item {
                GridItem::Image(path) | GridItem::Video(path) => {
                    assert!(order.media.insert(path.clone(), position).is_none());
                }
                _ => order.passthrough.push(position),
            }
        }
        order
    }

    fn from_parts<'a>(
        passthrough_count: usize,
        media: impl Iterator<Item = &'a StackMember>,
    ) -> Self {
        Self {
            passthrough: (0..passthrough_count).collect(),
            media: media
                .enumerate()
                .map(|(index, member)| (member.path.clone(), passthrough_count + index))
                .collect(),
        }
    }
}

/// The view's sole order owner. Group anchors stay at their construction-time
/// first-member positions, even when deletion replaces the representative.
#[derive(Clone)]
struct StackCellAnchors {
    passthrough: Vec<usize>,
    groups: Vec<usize>,
}

enum StackCell {
    Passthrough(usize),
    Group(usize),
}

/// スタックモードのビュー状態 (App が `Option<StackView>` で保持)。
///
/// グリッドは常に**集約ビュー** (1 グループ = 1 セル。複数枚はスタックセル + バッジ、単独は
/// 通常セル) を表示する。スタック/画像セルを開くと、フルスクリーンは **フラット読書ビュー**
/// (= 全画像を 1 本の並びに展開) を読む: `↓↑` は境界を越えて順送り、`Shift+↓↑` で次/前のスタック
/// の先頭へジャンプ、`Ctrl+↓↑` はフォルダ移動 (据え置き)。メンバーグリッドは設けない
/// (1 枚スタックの割合が高く、毎回中間グリッドを挟むと煩雑なため。実機フィードバック 2026-06-20)。
///
/// `passthrough` は画像・動画以外のセル列。`cell_anchors` が構築時の元一覧での位置を保持し、
/// 削除ではセルを移動しない。カテゴリ行分けは元一覧で完了済み。
/// (`GridItem` が `Debug` 非対応のため `Debug` は derive しない。)
#[derive(Clone)]
pub struct StackView {
    /// このビューが束縛されている実フォルダ。別フォルダへ移動したら破棄する。
    pub folder: PathBuf,
    /// グループ化区切り文字 (構築時の値)。
    pub separator: char,
    order: StackOrderSnapshot,
    cell_anchors: StackCellAnchors,
    /// 画像・動画以外の素通しセル。
    pub passthrough: Vec<GridItem>,
    /// `passthrough` と同インデックスの `(mtime, size)`。
    pub passthrough_metas: Vec<Option<(i64, i64)>>,
    pub(crate) passthrough_sort_metas: Vec<ListingSortMetadata>,
    /// メディアグループ (表示順)。
    pub groups: Vec<StackGroup>,
    /// Derived with the materialized index maps, including after removals.
    group_by_key: HashMap<String, usize>,
    group_image_counts: Vec<usize>,
    /// 元一覧順の両投影から構築する index 写像。ナビ操作では再構築しない。
    flat_group_by_index: Vec<Option<usize>>,
    flat_group_starts: Vec<Option<usize>>,
    aggregated_group_by_index: Vec<Option<usize>>,
    aggregated_group_indices: Vec<usize>,
    #[cfg(test)]
    pub(crate) index_map_builds: usize,
}

#[derive(Clone)]
enum StackOrderSnapshot {
    Standard,
    Rating {
        keys: std::sync::Arc<HashMap<String, crate::rating_sort::RatingSortKey>>,
    },
}

impl StackView {
    /// Called on the deletion worker: keep grouping/rating snapshots, remove only
    /// confirmed outputs, and derive both navigation maps from the survivor orders.
    pub(crate) fn without_removed_paths(&self, removed: &[PathBuf]) -> Self {
        let roots: std::collections::HashSet<&Path> =
            removed.iter().map(PathBuf::as_path).collect();
        let matches = |path: &Path| path.ancestors().any(|ancestor| roots.contains(ancestor));
        let mut view = self.clone();
        let keep: Vec<bool> = view
            .passthrough
            .iter()
            .map(|item| !item.drag_source_path().is_some_and(matches))
            .collect();
        let mut flags = keep.iter();
        view.passthrough.retain(|_| *flags.next().unwrap());
        let mut flags = keep.iter();
        view.passthrough_metas.retain(|_| *flags.next().unwrap());
        let mut flags = keep.iter();
        view.passthrough_sort_metas
            .retain(|_| *flags.next().unwrap());
        let mut flags = keep.iter();
        view.cell_anchors
            .passthrough
            .retain(|_| *flags.next().unwrap());
        for group in &mut view.groups {
            group.members.retain(|member| !matches(&member.path));
        }
        let keep_groups = view
            .groups
            .iter()
            .map(|group| !group.members.is_empty())
            .collect::<Vec<_>>();
        let mut flags = keep_groups.iter();
        view.cell_anchors.groups.retain(|_| *flags.next().unwrap());
        view.groups.retain(|group| !group.members.is_empty());
        view.rebuild_materialized_index_maps();
        view
    }

    /// テスト等の分離入力: 素通しが先、その後は渡された media の順とみなす。
    pub fn build(
        folder: PathBuf,
        passthrough: Vec<GridItem>,
        passthrough_metas: Vec<Option<(i64, i64)>>,
        media: Vec<StackMember>,
        separator: char,
        sort: SortOrder,
    ) -> Self {
        let passthrough_sort_metas = passthrough_metas
            .iter()
            .map(|meta| ListingSortMetadata::new(meta.map(|(mtime, _)| mtime).unwrap_or(0), None))
            .collect();
        let listing_order = StackListingOrder::from_parts(passthrough.len(), media.iter());
        let groups = group_media(media, separator, sort);
        Self::from_groups_in_listing_order(
            folder,
            passthrough,
            passthrough_metas,
            passthrough_sort_metas,
            separator,
            groups,
            listing_order,
        )
    }

    /// 既に算出済みのグループ列から `StackView` を作る (集約状態)。
    /// 分離入力は素通しが先、その後は渡されたグループとメンバーの順とみなす。
    pub fn from_groups(
        folder: PathBuf,
        passthrough: Vec<GridItem>,
        passthrough_metas: Vec<Option<(i64, i64)>>,
        separator: char,
        _sort: SortOrder,
        groups: Vec<StackGroup>,
    ) -> Self {
        let passthrough_sort_metas = passthrough_metas
            .iter()
            .map(|meta| ListingSortMetadata::new(meta.map(|(mtime, _)| mtime).unwrap_or(0), None))
            .collect();
        let listing_order = StackListingOrder::from_parts(
            passthrough.len(),
            groups.iter().flat_map(|group| &group.members),
        );
        Self::from_groups_in_listing_order(
            folder,
            passthrough,
            passthrough_metas,
            passthrough_sort_metas,
            separator,
            groups,
            listing_order,
        )
    }

    pub(crate) fn from_groups_in_listing_order(
        folder: PathBuf,
        passthrough: Vec<GridItem>,
        passthrough_metas: Vec<Option<(i64, i64)>>,
        passthrough_sort_metas: Vec<ListingSortMetadata>,
        separator: char,
        groups: Vec<StackGroup>,
        listing_order: StackListingOrder,
    ) -> Self {
        assert_eq!(passthrough.len(), listing_order.passthrough.len());
        let group_anchors = groups
            .iter()
            .map(|group| {
                group
                    .members
                    .iter()
                    .map(|member| listing_order.media[&member.path])
                    .min()
                    .expect("nonempty stack group")
            })
            .collect();
        let cell_anchors = StackCellAnchors {
            passthrough: listing_order.passthrough,
            groups: group_anchors,
        };
        let mut view = Self {
            folder,
            separator,
            order: StackOrderSnapshot::Standard,
            cell_anchors,
            passthrough,
            passthrough_metas,
            passthrough_sort_metas,
            groups,
            group_by_key: HashMap::new(),
            group_image_counts: Vec::new(),
            flat_group_by_index: Vec::new(),
            flat_group_starts: Vec::new(),
            aggregated_group_by_index: Vec::new(),
            aggregated_group_indices: Vec::new(),
            #[cfg(test)]
            index_map_builds: 0,
        };
        view.rebuild_materialized_index_maps();
        view
    }

    pub(crate) fn set_rating_order(
        &mut self,
        _spec: crate::rating_sort::RatingSortSpec,
        keys: std::sync::Arc<HashMap<String, crate::rating_sort::RatingSortKey>>,
    ) {
        // Retain facts for the view lifetime, but never re-sort a captured listing.
        self.order = StackOrderSnapshot::Rating { keys };
        if let StackOrderSnapshot::Rating { keys } = &self.order {
            debug_assert!(
                self.groups
                    .iter()
                    .flat_map(|group| &group.members)
                    .all(|member| {
                        keys.contains_key(&crate::adjustment_db::normalize_path(&member.path))
                    })
            );
        }
    }

    #[cfg(test)]
    fn retained_rating_key_for_path(
        &self,
        path: &Path,
    ) -> Option<crate::rating_sort::RatingSortKey> {
        let StackOrderSnapshot::Rating { keys, .. } = &self.order else {
            return None;
        };
        keys.get(&crate::adjustment_db::normalize_path(path))
            .copied()
    }

    /// 畳めるスタック (画像 2 枚以上のグループ) が 1 つでもあるか。
    /// 集約しても全部単独セル = 通常一覧と同じ見た目なら、トグルしても無意味なので
    /// 呼び出し側がトーストで知らせる等に使える。
    pub fn has_collapsible_stack(&self) -> bool {
        self.groups.iter().any(|g| g.is_stack())
    }

    /// Merge cells by fixed anchors. Deletion only removes cells or members.
    fn ordered_cells(&self) -> Vec<StackCell> {
        let mut cells = Vec::with_capacity(self.passthrough.len() + self.groups.len());
        for (index, &position) in self.cell_anchors.passthrough.iter().enumerate() {
            cells.push((position, StackCell::Passthrough(index)));
        }
        for (index, &position) in self.cell_anchors.groups.iter().enumerate() {
            cells.push((position, StackCell::Group(index)));
        }
        cells.sort_unstable_by_key(|(position, _)| *position);
        cells.into_iter().map(|(_, cell)| cell).collect()
    }

    /// Collapse each group at its fixed construction-time first-member position.
    pub fn materialize_aggregated(&self) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
        let mut items = Vec::with_capacity(self.passthrough.len() + self.groups.len());
        let mut metas = Vec::with_capacity(items.capacity());
        for cell in self.ordered_cells() {
            match cell {
                StackCell::Passthrough(index) => {
                    items.push(self.passthrough[index].clone());
                    metas.push(self.passthrough_metas[index]);
                }
                StackCell::Group(index) => {
                    let group = &self.groups[index];
                    let rep = group.representative();
                    items.push(if group.is_stack() {
                        GridItem::Stack {
                            key: group.key.clone(),
                            representative: rep.path.clone(),
                            count: group.count(),
                        }
                    } else {
                        member_item(rep)
                    });
                    metas.push(Some((rep.mtime, rep.size.unwrap_or(0))));
                }
            }
        }
        (items, metas)
    }

    /// Expand aggregate cells in order, keeping each group's members contiguous.
    pub fn materialize_flat(&self) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
        let count = self.passthrough.len() + self.groups.iter().map(|g| g.count()).sum::<usize>();
        let mut items = Vec::with_capacity(count);
        let mut metas = Vec::with_capacity(count);
        for cell in self.ordered_cells() {
            match cell {
                StackCell::Passthrough(index) => {
                    items.push(self.passthrough[index].clone());
                    metas.push(self.passthrough_metas[index]);
                }
                StackCell::Group(index) => {
                    for member in &self.groups[index].members {
                        items.push(member_item(member));
                        metas.push(Some((member.mtime, member.size.unwrap_or(0))));
                    }
                }
            }
        }
        (items, metas)
    }

    /// フラットビューでのグループ g の先頭メンバーの index。範囲外なら `None`。
    pub fn flat_start_of_group(&self, g: usize) -> Option<usize> {
        if g >= self.groups.len() {
            return None;
        }
        self.flat_group_starts[g]
    }

    /// フラットビューの index `flat_idx` が属するグループ index。passthrough 領域や
    /// 範囲外なら `None`。`Shift+↓↑` のジャンプ元判定 / 閉じたときの集約セル再選択に使う。
    pub fn group_of_flat_index(&self, flat_idx: usize) -> Option<usize> {
        self.flat_group_by_index.get(flat_idx).copied().flatten()
    }

    /// 集約ビューの index `agg_idx` をフラットビューでの先頭メンバー index へ写す。
    /// passthrough 領域 (コンテナ) は `None` (= 開く動作はフルスクリーンでなく通常ナビ)。
    pub fn flat_index_for_aggregated(&self, agg_idx: usize) -> Option<usize> {
        let group = self
            .aggregated_group_by_index
            .get(agg_idx)
            .copied()
            .flatten()?;
        self.flat_group_starts.get(group).copied().flatten()
    }

    /// グループ g に対応する集約ビューの index。
    pub fn aggregated_index_of_group(&self, g: usize) -> usize {
        self.aggregated_group_indices
            .get(g)
            .copied()
            .unwrap_or(usize::MAX)
    }

    #[cfg(test)]
    pub(crate) fn group_key_at_aggregated_index(&self, index: usize) -> Option<&str> {
        let group = self
            .aggregated_group_by_index
            .get(index)
            .copied()
            .flatten()?;
        self.groups.get(group).map(|group| group.key.as_str())
    }

    #[cfg(test)]
    pub(crate) fn group_key_at_flat_index(&self, index: usize) -> Option<&str> {
        let group = self.group_of_flat_index(index)?;
        self.groups.get(group).map(|group| group.key.as_str())
    }

    #[cfg(test)]
    pub(crate) fn aggregated_index_for_group_key(&self, key: &str) -> Option<usize> {
        let group = self.group_index_by_key(key)?;
        Some(self.aggregated_index_of_group(group))
    }

    /// `Shift+↓↑` のジャンプ先 (フラットビュー index)。フラットビューの現在地 `cur` から:
    /// - `forward`: 次のスタックの先頭メンバー。最後のスタックなら `None`。
    /// - `backward`: スタック途中なら現スタックの先頭、既に先頭なら前のスタックの先頭。
    ///   先頭スタックの先頭なら `None`。
    /// `cur` が passthrough 領域 (コンテナ) のときは `None`。
    pub fn stack_jump_target(&self, cur: usize, forward: bool) -> Option<usize> {
        let g = self.flat_group_by_index.get(cur).copied().flatten()?;
        let mut ordered: Vec<(usize, usize)> = self
            .flat_group_starts
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(group, start)| start.map(|start| (group, start)))
            .collect();
        ordered.sort_by_key(|(_, start)| *start);
        let ordered_idx = ordered.iter().position(|(group, _)| *group == g)?;
        if forward {
            ordered.get(ordered_idx + 1).map(|(_, start)| *start)
        } else {
            let start = ordered[ordered_idx].1;
            if cur > start {
                Some(start)
            } else {
                ordered_idx
                    .checked_sub(1)
                    .and_then(|previous| ordered.get(previous))
                    .map(|(_, start)| *start)
            }
        }
    }

    /// 元一覧順から作る aggregate / flat items の index 写像を構築する。
    /// StackView 構築時だけ呼び、キー操作や close reconcile ではソートを繰り返さない。
    fn rebuild_materialized_index_maps(&mut self) {
        #[cfg(test)]
        {
            self.index_map_builds += 1;
        }
        let mut group_by_path: std::collections::HashMap<&Path, usize> =
            std::collections::HashMap::new();
        let mut group_by_stack_key: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        let mut group_by_key = HashMap::with_capacity(self.groups.len());
        let mut group_image_counts = Vec::with_capacity(self.groups.len());
        for (group_idx, group) in self.groups.iter().enumerate() {
            group_by_key.entry(group.key.clone()).or_insert(group_idx);
            let mut images = 0;
            for member in &group.members {
                group_by_path.insert(member.path.as_path(), group_idx);
                images += usize::from(!member.is_video);
            }
            group_image_counts.push(images);
            if group.is_stack() {
                group_by_stack_key.insert(group.key.as_str(), group_idx);
            }
        }

        let (items, _) = self.materialize_flat();
        let mut flat_group_by_index = Vec::with_capacity(items.len());
        let mut flat_group_starts = vec![None; self.groups.len()];
        for (idx, item) in items.iter().enumerate() {
            let group = match item {
                GridItem::Image(path) | GridItem::Video(path) => {
                    group_by_path.get(path.as_path()).copied()
                }
                _ => None,
            };
            if let Some(group) = group {
                flat_group_starts[group].get_or_insert(idx);
            }
            flat_group_by_index.push(group);
        }

        let (items, _) = self.materialize_aggregated();
        let mut aggregated_group_by_index = Vec::with_capacity(items.len());
        let mut aggregated_group_indices = vec![usize::MAX; self.groups.len()];
        for (idx, item) in items.iter().enumerate() {
            let group = match item {
                GridItem::Stack { key, .. } => group_by_stack_key.get(key.as_str()).copied(),
                GridItem::Image(path) | GridItem::Video(path) => {
                    group_by_path.get(path.as_path()).copied()
                }
                _ => None,
            };
            if let Some(group) = group {
                aggregated_group_indices[group] = idx;
            }
            aggregated_group_by_index.push(group);
        }

        self.flat_group_by_index = flat_group_by_index;
        self.flat_group_starts = flat_group_starts;
        self.aggregated_group_by_index = aggregated_group_by_index;
        self.aggregated_group_indices = aggregated_group_indices;
        self.group_by_key = group_by_key;
        self.group_image_counts = group_image_counts;
    }

    /// `key` を持つグループの index を返す。
    pub fn group_index_by_key(&self, key: &str) -> Option<usize> {
        self.group_by_key.get(key).copied()
    }

    pub(crate) fn image_count_for_group_key(&self, key: &str) -> usize {
        self.group_index_by_key(key)
            .and_then(|group| self.group_image_counts.get(group).copied())
            .unwrap_or(0)
    }

    /// `path` をメンバーに含むグループの集約ビュー index を返す。スタックトグル時に「カーソル
    /// 位置の画像が含まれるスタックセル」を選択し直すのに使う。
    pub fn aggregated_index_for_member_path(&self, path: &Path) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.members.iter().any(|m| m.path == path))
            .map(|g| self.aggregated_index_of_group(g))
    }
}

fn member_item(member: &StackMember) -> GridItem {
    if member.is_video {
        GridItem::Video(member.path.clone())
    } else {
        GridItem::Image(member.path.clone())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shuffle_stack_keeps_first_listing_anchor_and_sorts_only_members() {
        use crate::rating_sort::ListingOrderRequest;
        let media = vec![
            img("b_10.jpg"),
            img("a_2.jpg"),
            img("b_2.jpg"),
            img("a_1.jpg"),
        ];
        let items = media.iter().map(member_item).collect::<Vec<_>>();
        let listing = StackListingOrder::from_items(&items);
        let keys = vec!["b".into(), "a".into(), "b".into(), "a".into()];
        let normal = group_by_keys_with_order(
            media.clone(),
            &keys,
            ListingOrderRequest::Standard(SortOrder::DateDesc),
            None,
        );
        assert_eq!(member_names(&normal[0]), ["b_10.jpg", "b_2.jpg"]);
        let groups = group_by_keys_with_order(
            media,
            &keys,
            ListingOrderRequest::Shuffle { seed: 17 },
            None,
        );
        assert_eq!(super::tests::keys(&groups), ["b", "a"]);
        assert_eq!(member_names(&groups[0]), ["b_2.jpg", "b_10.jpg"]);
        assert_eq!(member_names(&groups[1]), ["a_1.jpg", "a_2.jpg"]);
        let view = StackView::from_groups_in_listing_order(
            PathBuf::from("c:/dl"),
            vec![],
            vec![],
            vec![],
            '_',
            groups,
            listing,
        );
        let (flat, _) = view.materialize_flat();
        assert_eq!(
            flat.iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b_2.jpg", "b_10.jpg", "a_1.jpg", "a_2.jpg"]
        );
        let (aggregate, _) = view.materialize_aggregated();
        assert!(
            matches!(&aggregate[0], GridItem::Stack { representative, .. } if name_of(representative) == "b_2.jpg")
        );
        assert_eq!(view.flat_start_of_group(0), Some(0));
        assert_eq!(view.flat_start_of_group(1), Some(2));
        assert_eq!(view.stack_jump_target(0, true), Some(2));
        assert_eq!(view.stack_jump_target(2, false), Some(0));
    }

    use super::*;

    // Model the upstream listing sorter, rather than asking grouping to sort.
    fn sorted_listing_media(mut media: Vec<StackMember>, sort: SortOrder) -> Vec<StackMember> {
        media.sort_by(|a, b| {
            sort.compare_listing_keys(
                &sort.row_key_without_shuffle(name_of(&a.path)),
                a.sort_meta,
                &sort.row_key_without_shuffle(name_of(&b.path)),
                b.sort_meta,
            )
            .then_with(|| a.path.cmp(&b.path))
        });
        media
    }

    fn rating_groups(
        mut media: Vec<StackMember>,
        request: crate::rating_sort::ListingOrderRequest,
        ratings: &HashMap<String, crate::rating_sort::RatingSortKey>,
    ) -> Vec<StackGroup> {
        let crate::rating_sort::ListingOrderRequest::Rating(spec) = request else {
            unreachable!()
        };
        media.sort_by(|a, b| {
            spec.compare(
                ratings[&crate::adjustment_db::normalize_path(&a.path)],
                &SortOrder::FileName.name_key(name_of(&a.path)),
                ratings[&crate::adjustment_db::normalize_path(&b.path)],
                &SortOrder::FileName.name_key(name_of(&b.path)),
            )
        });
        let keys = media
            .iter()
            .map(|m| prefix_of(stem_of(&m.path), '_').to_owned())
            .collect::<Vec<_>>();
        group_by_keys_with_order(media, &keys, request, Some(ratings))
    }

    fn view_from_listing(
        listing: &[GridItem],
        media: Vec<StackMember>,
        sort: SortOrder,
    ) -> StackView {
        let passthrough = listing
            .iter()
            .filter(|item| !matches!(item, GridItem::Image(_) | GridItem::Video(_)))
            .cloned()
            .collect::<Vec<_>>();
        let count = passthrough.len();
        let groups = group_media_by_parent(media, '_', sort);
        StackView::from_groups_in_listing_order(
            PathBuf::from(r"C:\dl"),
            passthrough,
            vec![None; count],
            vec![ListingSortMetadata::new(0, None); count],
            '_',
            groups,
            StackListingOrder::from_items(listing),
        )
    }

    // These metadata tests exercise the actual upstream row sorter before grouping.
    fn arranged_view(
        mut items: Vec<GridItem>,
        mut metas: Vec<Option<(i64, i64)>>,
        mut sort_metas: Vec<ListingSortMetadata>,
        media: Vec<StackMember>,
        sort: SortOrder,
        display: &crate::settings::GridDisplayOrder,
    ) -> (StackView, Vec<GridItem>) {
        for member in &media {
            items.push(member_item(member));
            metas.push(Some((member.mtime, member.size.unwrap_or(0))));
            sort_metas.push(member.sort_meta);
        }
        crate::grid_item::arrange_grid_items_with_sort_metadata(
            &mut items,
            &mut metas,
            &mut sort_metas,
            display,
            Some(sort),
            0,
        );
        let listing_order = StackListingOrder::from_items(&items);
        let listing = items.clone();
        let mut by_path = media
            .into_iter()
            .map(|m| (m.path.clone(), m))
            .collect::<HashMap<_, _>>();
        let mut media = Vec::new();
        let mut passthrough = Vec::new();
        let mut pass_metas = Vec::new();
        let mut pass_sort_metas = Vec::new();
        for ((item, meta), sort_meta) in items.into_iter().zip(metas).zip(sort_metas) {
            match &item {
                GridItem::Image(path) | GridItem::Video(path) => {
                    media.push(by_path.remove(path).unwrap())
                }
                _ => {
                    passthrough.push(item);
                    pass_metas.push(meta);
                    pass_sort_metas.push(sort_meta);
                }
            }
        }
        let view = StackView::from_groups_in_listing_order(
            PathBuf::from(r"C:\dl"),
            passthrough,
            pass_metas,
            pass_sort_metas,
            '_',
            group_media(media, '_', sort),
            listing_order,
        );
        (view, listing)
    }

    /// Check boundaries, first-member positions, relative member/passthrough order,
    /// close-selection maps and every aggregate -> flat start against the source.
    fn assert_listing_projection(view: &StackView, listing: &[GridItem]) {
        let (aggregate, aggregate_metas) = view.materialize_aggregated();
        let (flat, flat_metas) = view.materialize_flat();
        assert_eq!(aggregate.len(), aggregate_metas.len());
        assert_eq!(flat.len(), flat_metas.len());
        let mut seen = std::collections::HashSet::new();
        let mut expected_aggregate = Vec::new();
        let mut expected_flat = Vec::new();
        let mut expected_passthrough = Vec::new();
        for item in listing {
            let path = item.drag_source_path();
            let group = view
                .groups
                .iter()
                .position(|g| g.members.iter().any(|m| Some(m.path.as_path()) == path));
            if let Some(g) = group {
                if !seen.insert(g) {
                    continue;
                }
                let members = &view.groups[g].members;
                let source_members = listing
                    .iter()
                    .filter_map(|it| it.drag_source_path())
                    .filter(|path| members.iter().any(|m| m.path == *path))
                    .collect::<Vec<_>>();
                assert_eq!(
                    members.iter().map(|m| m.path.as_path()).collect::<Vec<_>>(),
                    source_members
                );
                let aggregate_index = expected_aggregate.len();
                let flat_start = expected_flat.len();
                expected_aggregate.push(if view.groups[g].is_stack() {
                    GridItem::Stack {
                        key: view.groups[g].key.clone(),
                        representative: members[0].path.clone(),
                        count: members.len(),
                    }
                } else {
                    member_item(&members[0])
                });
                assert_eq!(view.aggregated_index_of_group(g), aggregate_index);
                assert_eq!(
                    view.flat_index_for_aggregated(aggregate_index),
                    Some(flat_start)
                );
                for member in members {
                    let flat_index = expected_flat.len();
                    assert_eq!(view.group_of_flat_index(flat_index), Some(g));
                    assert_eq!(
                        view.aggregated_index_for_member_path(&member.path),
                        Some(aggregate_index)
                    );
                    assert_eq!(
                        view.aggregated_index_of_group(
                            view.group_of_flat_index(flat_index).unwrap()
                        ),
                        aggregate_index
                    );
                    expected_flat.push(member_item(member));
                }
            } else {
                assert_eq!(
                    view.flat_index_for_aggregated(expected_aggregate.len()),
                    None
                );
                assert_eq!(view.group_of_flat_index(expected_flat.len()), None);
                expected_passthrough.push(item.clone());
                expected_aggregate.push(item.clone());
                expected_flat.push(item.clone());
            }
        }
        assert!(aggregate == expected_aggregate);
        assert!(flat == expected_flat);
        assert!(view.passthrough == expected_passthrough);
    }

    fn stack_order_1045_global_media() -> Vec<StackMember> {
        // The B stack precedes the A/b stack despite the later parent key.
        sorted_listing_media(
            vec![
                img_at("B", "a2.jpg"),
                img_at("B", "a_p0.jpg"),
                img_at("B", "a_p1.jpg"),
                img_at("A", "b_p0.jpg"),
                img_at("A", "b_p1.jpg"),
            ],
            SortOrder::FileName,
        )
    }

    #[test]
    fn stack_order_1045_global_subfolders_mix_singletons_and_parent_scoped_stacks() {
        // Same-prefix stacks in different parents interleave in a global filename
        // listing. Flat must expand each cell, not restore that interleaving.
        let mut media = stack_order_1045_global_media();
        media.extend([img_at("A", "a_p0.jpg"), img_at("A", "a_p1.jpg")]);
        media = sorted_listing_media(media, SortOrder::FileName);
        let listing = media.iter().map(member_item).collect::<Vec<_>>();
        let view = view_from_listing(&listing, media, SortOrder::FileName);
        assert!(
            view.aggregated_index_for_member_path(&img_at("B", "a_p0.jpg").path)
                .unwrap()
                < view
                    .aggregated_index_for_member_path(&img_at("A", "b_p0.jpg").path)
                    .unwrap()
        );
        assert_listing_projection(&view, &listing);
    }

    #[test]
    fn stack_order_1045_per_folder_listing_keeps_category_rows_inside_each_folder() {
        let media = vec![
            img_at("A", "z_p0.jpg"),
            img_at("A", "z_p1.jpg"),
            img_at("B", "a_p0.jpg"),
            img_at("B", "a_p1.jpg"),
        ];
        let listing = vec![
            folder("A/sub"),
            member_item(&media[0]),
            member_item(&media[1]),
            folder("B/sub"),
            member_item(&media[2]),
            member_item(&media[3]),
        ];
        let view = view_from_listing(&listing, media, SortOrder::FileName);
        assert_listing_projection(&view, &listing);
        assert!(matches!(
            view.materialize_aggregated().0[2],
            GridItem::Folder(_)
        ));
    }

    #[test]
    fn stack_order_1045_date_listing_expands_whole_cells_before_next_cell() {
        let media = vec![
            img_dated("a_p1.jpg", 500),
            img_dated("solo.jpg", 400),
            img_dated("b_p0.jpg", 300),
            img_dated("a_p0.jpg", 200),
            img_dated("b_p1.jpg", 100),
        ];
        let listing = media.iter().map(member_item).collect::<Vec<_>>();
        let view = view_from_listing(&listing, media, SortOrder::DateDesc);
        assert_eq!(
            view.materialize_flat()
                .0
                .iter()
                .map(item_name)
                .collect::<Vec<_>>(),
            ["a_p1.jpg", "a_p0.jpg", "solo.jpg", "b_p0.jpg", "b_p1.jpg"]
        );
        assert_listing_projection(&view, &listing);
    }

    #[test]
    fn stack_order_1045_mixed_row_keeps_audio_folder_zip_pdf_and_video_positions() {
        let media = vec![img("a_p0.jpg"), img("a_p1.jpg"), vid("c.mp4"), img("d.jpg")];
        // Categories may share a row. Audio shares the media row by default.
        let listing = vec![
            member_item(&media[0]),
            GridItem::Audio(PathBuf::from(r"C:\dl\a_p0.mp3")),
            member_item(&media[1]),
            folder("b"),
            GridItem::ZipFile(PathBuf::from(r"C:\dl\b.zip")),
            GridItem::PdfFile(PathBuf::from(r"C:\dl\b.pdf")),
            member_item(&media[2]),
            member_item(&media[3]),
        ];
        for display in [crate::settings::GridDisplayOrder::default(), {
            let mut display = crate::settings::GridDisplayOrder::default();
            for kind in crate::settings::GridItemDisplayKind::ALL {
                display.assign(kind, 0);
            }
            display
        }] {
            let mut listing = listing.clone();
            let mut metas = vec![None; listing.len()];
            crate::grid_item::arrange_grid_items(
                &mut listing,
                &mut metas,
                &display,
                Some(SortOrder::FileName),
            );
            let view = view_from_listing(&listing, media.clone(), SortOrder::FileName);
            assert_listing_projection(&view, &listing);
        }
    }

    #[test]
    fn stack_order_1045_jump_and_close_selection_follow_visible_cells() {
        let media = stack_order_1045_global_media();
        let listing = media.iter().map(member_item).collect::<Vec<_>>();
        let view = view_from_listing(&listing, media, SortOrder::FileName);
        assert_listing_projection(&view, &listing);
        let starts = (0..view.materialize_aggregated().0.len())
            .map(|a| view.flat_index_for_aggregated(a).unwrap())
            .collect::<Vec<_>>();
        for (index, &start) in starts.iter().enumerate() {
            let count = view.groups[view.group_of_flat_index(start).unwrap()].count();
            for flat_index in start..start + count {
                assert_eq!(
                    view.stack_jump_target(flat_index, true),
                    starts.get(index + 1).copied()
                );
                assert_eq!(
                    view.stack_jump_target(flat_index, false),
                    if flat_index > start {
                        Some(start)
                    } else {
                        index.checked_sub(1).map(|previous| starts[previous])
                    }
                );
            }
        }
    }

    fn assert_deletion_only_filters(before: &StackView, removed: &[PathBuf]) -> StackView {
        let is_removed = |path: &Path| removed.iter().any(|root| path.starts_with(root));
        let (before_flat, before_metas) = before.materialize_flat();
        let expected_rows = before_flat
            .iter()
            .zip(&before_metas)
            .filter(|(item, _)| !item.drag_source_path().is_some_and(is_removed))
            .map(|(item, meta)| (item.clone(), *meta))
            .collect::<Vec<_>>();
        let mut expected_aggregate = Vec::new();
        for (index, item) in before.materialize_aggregated().0.into_iter().enumerate() {
            if let Some(group) = before.aggregated_group_by_index[index] {
                let original = &before.groups[group];
                let members = original
                    .members
                    .iter()
                    .filter(|m| !is_removed(&m.path))
                    .collect::<Vec<_>>();
                if let Some(rep) = members.first() {
                    expected_aggregate.push(if members.len() >= 2 && !rep.is_video {
                        GridItem::Stack {
                            key: original.key.clone(),
                            representative: rep.path.clone(),
                            count: members.len(),
                        }
                    } else {
                        member_item(rep)
                    });
                }
            } else if !item.drag_source_path().is_some_and(is_removed) {
                expected_aggregate.push(item);
            }
        }
        let after = before.without_removed_paths(removed);
        let (flat, metas) = after.materialize_flat();
        assert_eq!(
            flat,
            expected_rows
                .iter()
                .map(|(item, _)| item.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            metas,
            expected_rows
                .iter()
                .map(|(_, meta)| *meta)
                .collect::<Vec<_>>()
        );
        let aggregate = after.materialize_aggregated().0;
        assert_eq!(aggregate, expected_aggregate);
        let mut offset = 0;
        let mut starts = Vec::new();
        for (aggregate_index, item) in aggregate.iter().enumerate() {
            let group = after.groups.iter().position(|g| match item {
                GridItem::Stack { key, .. } => &g.key == key,
                GridItem::Image(path) | GridItem::Video(path) => {
                    g.members.iter().any(|m| &m.path == path)
                }
                _ => false,
            });
            if let Some(group) = group {
                assert_eq!(
                    after.flat_index_for_aggregated(aggregate_index),
                    Some(offset)
                );
                assert_eq!(after.flat_start_of_group(group), Some(offset));
                starts.push((offset, after.groups[group].count()));
                for member in &after.groups[group].members {
                    assert_eq!(flat[offset], member_item(member));
                    assert_eq!(after.group_of_flat_index(offset), Some(group));
                    assert_eq!(
                        after.aggregated_index_of_group(after.group_of_flat_index(offset).unwrap()),
                        aggregate_index
                    );
                    assert_eq!(
                        after.aggregated_index_for_member_path(&member.path),
                        Some(aggregate_index)
                    );
                    offset += 1;
                }
            } else {
                assert_eq!(after.flat_index_for_aggregated(aggregate_index), None);
                assert_eq!(after.group_of_flat_index(offset), None);
                assert_eq!(after.stack_jump_target(offset, true), None);
                assert_eq!(after.stack_jump_target(offset, false), None);
                offset += 1;
            }
        }
        assert_eq!(offset, flat.len());
        for (index, &(start, count)) in starts.iter().enumerate() {
            for current in start..start + count {
                assert_eq!(
                    after.stack_jump_target(current, true),
                    starts.get(index + 1).map(|&(next, _)| next)
                );
                assert_eq!(
                    after.stack_jump_target(current, false),
                    if current > start {
                        Some(start)
                    } else {
                        index.checked_sub(1).map(|previous| starts[previous].0)
                    }
                );
            }
        }
        after
    }

    #[test]
    fn stack_order_1045_delete_representative_keeps_original_cell_anchor() {
        let media = vec![
            img_dated("a_p0.jpg", 400),
            img_dated("b_p0.jpg", 300),
            img_dated("a_p1.jpg", 200),
            img_dated("b_p1.jpg", 100),
        ];
        let listing = media.iter().map(member_item).collect::<Vec<_>>();
        let before = view_from_listing(&listing, media, SortOrder::DateDesc);
        let after = assert_deletion_only_filters(&before, &[img("a_p0.jpg").path]);
        assert_eq!(
            after
                .materialize_flat()
                .0
                .iter()
                .map(item_name)
                .collect::<Vec<_>>(),
            ["a_p1.jpg", "b_p0.jpg", "b_p1.jpg"]
        );
        assert_eq!(after.stack_jump_target(0, true), Some(1));
        assert_eq!(
            before.materialize_flat().0.len(),
            4,
            "a shared sibling view is unchanged"
        );
    }

    #[test]
    fn stack_order_1045_deletions_only_filter_cells_and_members() {
        let media = vec![
            img_dated("a_p0.jpg", 400),
            img_dated("single.jpg", 350),
            img_dated("b_p0.jpg", 300),
            img_dated("a_p1.jpg", 200),
            img_dated("a_p2.jpg", 150),
            img_dated("b_p1.jpg", 100),
            vid("movie.mp4"),
        ];
        let mut listing = media.iter().map(member_item).collect::<Vec<_>>();
        listing.insert(2, GridItem::Audio(PathBuf::from(r"C:\dl\song.mp3")));
        listing.insert(0, folder("remove"));
        let before = view_from_listing(&listing, media, SortOrder::DateDesc);
        for names in [
            vec![],
            vec!["a_p0.jpg"],
            vec!["a_p1.jpg"],
            vec!["a_p0.jpg", "a_p1.jpg", "a_p2.jpg"],
            vec!["single.jpg"],
            vec!["remove"],
            vec!["song.mp3"],
            vec!["movie.mp4"],
            vec!["a_p0.jpg", "b_p0.jpg", "b_p1.jpg", "single.jpg", "remove"],
            vec![
                "a_p0.jpg",
                "a_p1.jpg",
                "a_p2.jpg",
                "b_p0.jpg",
                "b_p1.jpg",
                "single.jpg",
                "remove",
                "song.mp3",
                "movie.mp4",
            ],
        ] {
            let removed = names
                .iter()
                .map(|name| PathBuf::from(r"C:\dl").join(name))
                .collect::<Vec<_>>();
            assert_deletion_only_filters(&before, &removed);
        }
        // Repeated deletes retain the original anchors after group index compaction.
        let mut after = before.clone();
        for name in ["b_p0.jpg", "b_p1.jpg", "a_p0.jpg", "single.jpg", "a_p1.jpg"] {
            after = assert_deletion_only_filters(&after, &[img(name).path]);
        }
        assert_eq!(before.materialize_flat().0.len(), 9);
    }

    #[test]
    fn stack_order_1045_script_keys_and_rating_snapshot_cannot_resort_listing() {
        use crate::rating_sort::{
            ListingOrderRequest, RatingSortDirection, RatingSortKey, RatingSortSpec,
            RatingSortUnratedPosition,
        };
        let media = vec![
            img_at("A", "z0.jpg"),
            img_at("B", "a.jpg"),
            img_at("A", "z1.jpg"),
        ];
        let keys = vec!["z-script".into(), "a-script".into(), "z-script".into()];
        let standard = group_by_keys(media.clone(), &keys, SortOrder::FileName);
        assert_eq!(
            standard
                .iter()
                .map(|group| group.key.as_str())
                .collect::<Vec<_>>(),
            ["z-script", "a-script"]
        );
        let spec = RatingSortSpec {
            direction: RatingSortDirection::Desc,
            unrated_position: RatingSortUnratedPosition::BelowAll,
        };
        let ratings = media
            .iter()
            .zip([5, 4, 1])
            .map(|(m, stars)| {
                (
                    crate::adjustment_db::normalize_path(&m.path),
                    RatingSortKey::supported(stars).unwrap(),
                )
            })
            .collect::<HashMap<_, _>>();
        let groups = group_by_keys_with_order(
            media.clone(),
            &keys,
            ListingOrderRequest::Rating(spec),
            Some(&ratings),
        );
        let listing = media.iter().map(member_item).collect::<Vec<_>>();
        let mut view = StackView::from_groups_in_listing_order(
            PathBuf::from(r"C:\dl"),
            vec![],
            vec![],
            vec![],
            '_',
            groups,
            StackListingOrder::from_items(&listing),
        );
        view.set_rating_order(spec, std::sync::Arc::new(ratings));
        assert_eq!(view.groups[0].key, "z-script");
        assert_listing_projection(&view, &listing);
        assert_eq!(
            view.materialize_flat()
                .0
                .iter()
                .map(item_name)
                .collect::<Vec<_>>(),
            ["z0.jpg", "z1.jpg", "a.jpg"]
        );
    }

    #[test]
    fn image_combine_stack_key_and_member_count_indexes_follow_removals_and_clones() {
        let view = StackView::build(
            PathBuf::from(r"C:\dl"),
            Vec::new(),
            Vec::new(),
            vec![
                img("a_0.png"),
                img("a_1.png"),
                img("b_0.png"),
                img("b_1.png"),
                vid("movie.mp4"),
            ],
            '_',
            SortOrder::FileName,
        );
        for (index, group) in view.groups.iter().enumerate() {
            assert_eq!(view.group_index_by_key(&group.key), Some(index));
            assert_eq!(
                view.image_count_for_group_key(&group.key),
                group
                    .members
                    .iter()
                    .filter(|member| !member.is_video)
                    .count()
            );
        }
        assert_eq!(view.image_count_for_group_key("a"), 2);
        let removed = view.without_removed_paths(&[
            img("a_0.png").path,
            img("a_1.png").path,
            img("b_0.png").path,
        ]);
        assert!(removed.group_index_by_key("a").is_none());
        assert_eq!(removed.image_count_for_group_key("a"), 0);
        let b = removed.group_index_by_key("b").unwrap();
        assert_eq!(removed.groups[b].members[0].path, img("b_1.png").path);
        assert_eq!(removed.image_count_for_group_key("b"), 1);
        assert_eq!(view.image_count_for_group_key("b"), 2);
        assert_eq!(
            view.clone().group_index_by_key("b"),
            view.group_index_by_key("b")
        );
    }

    fn img(name: &str) -> StackMember {
        StackMember {
            path: PathBuf::from(format!(r"C:\dl\{name}")),
            mtime: 0,
            size: Some(0),
            sort_meta: crate::settings::ListingSortMetadata::new(0, Some(0)),
            is_video: false,
        }
    }

    fn img_at(folder: &str, name: &str) -> StackMember {
        StackMember {
            path: PathBuf::from(format!(r"C:\dl\{folder}\{name}")),
            mtime: 0,
            size: Some(0),
            sort_meta: crate::settings::ListingSortMetadata::new(0, Some(0)),
            is_video: false,
        }
    }

    fn img_dated(name: &str, mtime: i64) -> StackMember {
        StackMember {
            path: PathBuf::from(format!(r"C:\dl\{name}")),
            mtime,
            size: Some(0),
            sort_meta: crate::settings::ListingSortMetadata::new(mtime, Some(0)),
            is_video: false,
        }
    }

    fn vid(name: &str) -> StackMember {
        StackMember {
            path: PathBuf::from(format!(r"C:\dl\{name}")),
            mtime: 0,
            size: Some(0),
            sort_meta: crate::settings::ListingSortMetadata::new(0, Some(0)),
            is_video: true,
        }
    }

    fn keys(groups: &[StackGroup]) -> Vec<&str> {
        groups.iter().map(|g| g.key.as_str()).collect()
    }

    #[test]
    fn deletion_prunes_custom_group_members_passthrough_and_both_maps() {
        let view = StackView::from_groups(
            PathBuf::from(r"C:\dl"),
            vec![
                GridItem::Folder(PathBuf::from(r"C:\dl\first")),
                GridItem::Folder(PathBuf::from(r"C:\dl\keep")),
            ],
            vec![Some((10, 1)), Some((20, 2))],
            '_',
            SortOrder::FileName,
            vec![
                StackGroup {
                    key: "custom-a".into(),
                    members: vec![img("a_1.jpg")],
                },
                StackGroup {
                    key: "custom-b".into(),
                    members: vec![img("b_1.jpg"), img("c_2.jpg")],
                },
            ],
        );
        let removed = [
            PathBuf::from(r"C:\dl\first"),
            img("a_1.jpg").path,
            img("b_1.jpg").path,
        ];
        let survivor = view.without_removed_paths(&removed);
        assert_eq!(
            keys(&survivor.groups),
            ["custom-b"],
            "do not rerun prefix grouping"
        );
        assert_eq!(member_names(&survivor.groups[0]), ["c_2.jpg"]);
        assert_eq!(survivor.passthrough_metas, [Some((20, 2))]);
        assert_eq!(survivor.passthrough_sort_metas.len(), 1);
        let (flat, _) = survivor.materialize_flat();
        let (aggregate, _) = survivor.materialize_aggregated();
        assert_eq!(flat.len(), 2);
        assert_eq!(survivor.flat_index_for_aggregated(0), None);
        assert_eq!(survivor.flat_index_for_aggregated(1), Some(1));
        assert_eq!(survivor.group_of_flat_index(1), Some(0));
        assert_eq!(survivor.aggregated_index_of_group(0), 1);
        assert_eq!(flat[1].drag_source_path(), aggregate[1].drag_source_path());
        assert_eq!(view.groups.len(), 2);
        assert_eq!(view.groups[1].members.len(), 2);
        assert_eq!(view.passthrough.len(), 2);
    }

    fn member_names(g: &StackGroup) -> Vec<&str> {
        g.members.iter().map(|m| name_of(&m.path)).collect()
    }

    #[test]
    fn rating_stack_keeps_representative_group_order_and_flat_contiguity() {
        use crate::rating_sort::{
            ListingOrderRequest, RatingSortDirection, RatingSortKey, RatingSortSpec,
            RatingSortUnratedPosition,
        };
        let media = vec![
            img("a_1.jpg"),
            img("a_2.jpg"),
            img("b_1.jpg"),
            img("b_2.jpg"),
        ];
        let mut ratings = HashMap::new();
        for (member, stars) in media.iter().zip([1, 5, 3, 4]) {
            ratings.insert(
                crate::adjustment_db::normalize_path(&member.path),
                RatingSortKey::supported(stars).unwrap(),
            );
        }
        let request = ListingOrderRequest::Rating(RatingSortSpec {
            direction: RatingSortDirection::Desc,
            unrated_position: RatingSortUnratedPosition::BelowAll,
        });
        let groups = rating_groups(media.clone(), request, &ratings);
        assert_eq!(keys(&groups), ["a", "b"]);
        assert_eq!(member_names(&groups[0]), ["a_2.jpg", "a_1.jpg"]);
        assert_eq!(member_names(&groups[1]), ["b_2.jpg", "b_1.jpg"]);
        let mut view = StackView::from_groups(
            PathBuf::from(r"C:\dl"),
            Vec::new(),
            Vec::new(),
            '_',
            SortOrder::FileName,
            groups,
        );
        let ListingOrderRequest::Rating(spec) = request else {
            unreachable!()
        };
        view.set_rating_order(spec, std::sync::Arc::new(ratings.clone()));
        let (aggregated, _) = view.materialize_aggregated();
        assert!(
            matches!(&aggregated[0], GridItem::Stack { key, representative, .. } if key == "a" && representative.file_name().unwrap() == "a_2.jpg")
        );
        let (flat, _) = view.materialize_flat();
        assert_eq!(
            flat.iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a_2.jpg", "a_1.jpg", "b_2.jpg", "b_1.jpg"]
        );
        assert_eq!(view.group_key_at_aggregated_index(0), Some("a"));
        assert_eq!(view.flat_start_of_group(1), Some(2));

        // A later rating edit leaves the retained view untouched. Explicit reload
        // builds a new group order and restores selection by the stable group key.
        ratings.insert(
            crate::adjustment_db::normalize_path(&media[2].path),
            RatingSortKey::supported(5).unwrap(),
        );
        ratings.insert(
            crate::adjustment_db::normalize_path(&media[1].path),
            RatingSortKey::supported(2).unwrap(),
        );
        ratings.insert(
            crate::adjustment_db::normalize_path(&media[0].path),
            RatingSortKey::supported(4).unwrap(),
        );
        let reloaded = rating_groups(media, request, &ratings);
        let mut reloaded = StackView::from_groups(
            PathBuf::from(r"C:\dl"),
            Vec::new(),
            Vec::new(),
            '_',
            SortOrder::FileName,
            reloaded,
        );
        reloaded.set_rating_order(spec, std::sync::Arc::new(ratings.clone()));
        assert_eq!(reloaded.groups[0].key, "b");
        assert_eq!(reloaded.aggregated_index_for_group_key("a"), Some(1));
        assert_eq!(
            name_of(&reloaded.groups[1].representative().path),
            "a_1.jpg"
        );
        assert_eq!(view.groups[0].key, "a");
        assert_eq!(
            view.retained_rating_key_for_path(&img("a_2.jpg").path),
            RatingSortKey::supported(5)
        );
    }

    // ── prefix_of ────────────────────────────────────────────────────

    #[test]
    fn prefix_basic() {
        assert_eq!(prefix_of("12345678_p0", '_'), "12345678");
        assert_eq!(prefix_of("12345678_p12", '_'), "12345678");
    }

    #[test]
    fn prefix_no_separator_is_full_stem() {
        assert_eq!(prefix_of("12345678", '_'), "12345678");
        assert_eq!(prefix_of("cover", '_'), "cover");
    }

    #[test]
    fn prefix_uses_last_separator() {
        assert_eq!(prefix_of("a_b_c", '_'), "a_b");
        assert_eq!(prefix_of("post_123_p4", '_'), "post_123");
    }

    #[test]
    fn prefix_trailing_separator() {
        assert_eq!(prefix_of("foo_", '_'), "foo");
    }

    #[test]
    fn prefix_leading_separator_falls_back_to_full() {
        // 先頭が区切りで手前が空 → 意味のある prefix が無いので全体。
        assert_eq!(prefix_of("_p0", '_'), "_p0");
    }

    #[test]
    fn prefix_custom_separator() {
        assert_eq!(prefix_of("12345678-1", '-'), "12345678");
        assert_eq!(prefix_of("a.b.c", '.'), "a.b");
    }

    // ── group_media ──────────────────────────────────────────────────

    #[test]
    fn groups_multi_page_post() {
        let media = sorted_listing_media(
            vec![img("12345678_p1.jpg"), img("12345678_p0.jpg")],
            SortOrder::FileName,
        );
        let groups = group_media(media, '_', SortOrder::FileName);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].key, "12345678");
        // メンバーは FileName 昇順。
        assert_eq!(
            member_names(&groups[0]),
            vec!["12345678_p0.jpg", "12345678_p1.jpg"]
        );
        assert_eq!(groups[0].count(), 2);
        assert!(groups[0].is_stack());
    }

    #[test]
    fn singleton_is_not_a_stack() {
        let media = vec![img("alone.jpg")];
        let groups = group_media(media, '_', SortOrder::FileName);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].count(), 1);
        assert!(!groups[0].is_stack());
    }

    #[test]
    fn cover_without_suffix_joins_its_post() {
        // "12345678.jpg" (区切りなし → key 12345678) は同 prefix のページと同じスタックに入る。
        let media = vec![
            img("12345678.jpg"),
            img("12345678_p1.jpg"),
            img("12345678_p2.jpg"),
        ];
        let groups = group_media(media, '_', SortOrder::FileName);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].key, "12345678");
        assert_eq!(groups[0].count(), 3);
    }

    #[test]
    fn videos_never_grouped_even_same_prefix() {
        // 同 prefix の動画でも別グループ。is_stack も false。
        let media = vec![vid("clip_1.mp4"), vid("clip_2.mp4")];
        let groups = group_media(media, '_', SortOrder::FileName);
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|g| g.count() == 1));
        assert!(groups.iter().all(|g| !g.is_stack()));
    }

    #[test]
    fn video_not_merged_with_same_prefix_image() {
        // 画像 "clip_p0/p1.jpg" は prefix "clip" のスタック、動画 "clip.mp4" は
        // 同名でも別の単独グループ (動画は混ぜない)。
        let media = vec![img("clip_p0.jpg"), img("clip_p1.jpg"), vid("clip.mp4")];
        let groups = group_media(media, '_', SortOrder::FileName);
        // 画像スタック "clip" + 動画単独 = 2 グループ。
        assert_eq!(groups.len(), 2);
        let stack = groups.iter().find(|g| g.is_stack()).expect("image stack");
        assert_eq!(stack.key, "clip");
        assert_eq!(stack.count(), 2);
        // 動画グループはスタックでない。
        assert!(groups.iter().any(|g| !g.is_stack() && g.count() == 1));
    }

    #[test]
    fn parent_scoped_grouping_does_not_merge_same_prefix_across_folders() {
        let media = vec![
            img_at("a", "post_p0.jpg"),
            img_at("a", "post_p1.jpg"),
            img_at("b", "post_p0.jpg"),
            img_at("b", "post_p1.jpg"),
        ];
        let groups = group_media_by_parent(media, '_', SortOrder::FileName);
        assert_eq!(groups.len(), 2);
        assert!(groups.iter().all(|g| g.is_stack()));
        assert!(groups.iter().all(|g| g.key.ends_with("post")));
        assert_ne!(groups[0].key, groups[1].key);
        assert_eq!(member_names(&groups[0]), vec!["post_p0.jpg", "post_p1.jpg"]);
        assert_eq!(member_names(&groups[1]), vec!["post_p0.jpg", "post_p1.jpg"]);
    }

    #[test]
    fn groups_follow_first_occurrence_in_filename_listing() {
        let media = sorted_listing_media(
            vec![
                img("bbb_p0.jpg"),
                img("aaa_p1.jpg"),
                img("aaa_p0.jpg"),
                img("ccc.jpg"),
            ],
            SortOrder::FileName,
        );
        let groups = group_media(media, '_', SortOrder::FileName);
        assert_eq!(keys(&groups), vec!["aaa", "bbb", "ccc"]);
    }

    #[test]
    fn numeric_sort_natural_order_within_and_across() {
        let media = sorted_listing_media(
            vec![img("post_p10.jpg"), img("post_p2.jpg"), img("post_p1.jpg")],
            SortOrder::Numeric,
        );
        let groups = group_media(media, '_', SortOrder::Numeric);
        assert_eq!(groups.len(), 1);
        assert_eq!(
            member_names(&groups[0]),
            vec!["post_p1.jpg", "post_p2.jpg", "post_p10.jpg"]
        );
    }

    #[test]
    fn name_and_numeric_desc_apply_inside_a_stack() {
        let media = vec![img("post_p10.jpg"), img("post_p2.jpg"), img("post_p1.jpg")];
        for order in [SortOrder::FileNameDesc, SortOrder::NumericDesc] {
            let groups = group_media(sorted_listing_media(media.clone(), order), '_', order);
            assert_eq!(groups.len(), 1);
            assert_eq!(
                member_names(&groups[0]),
                ["post_p10.jpg", "post_p2.jpg", "post_p1.jpg"],
                "{order:?}"
            );
        }
    }

    #[test]
    fn date_sort_orders_groups_by_representative_mtime() {
        // DateDesc: 代表 (グループ内 sort 先頭 = 最新) が新しいグループほど前。
        let media = sorted_listing_media(
            vec![
                img_dated("old_p0.jpg", 100),
                img_dated("old_p1.jpg", 101),
                img_dated("new_p0.jpg", 200),
                img_dated("new_p1.jpg", 201),
            ],
            SortOrder::DateDesc,
        );
        let groups = group_media(media, '_', SortOrder::DateDesc);
        assert_eq!(groups.len(), 2);
        // 各グループ内も DateDesc (新しい順)。
        assert_eq!(groups[0].representative().mtime, 201);
        assert_eq!(keys(&groups), vec!["new", "old"]);
    }

    #[test]
    fn size_sorted_listing_places_stack_at_first_member_even_with_unknown_cell_size() {
        let sized = |name: &str, size: Option<i64>| StackMember {
            path: PathBuf::from(format!(r"C:\dl\{name}")),
            mtime: 0,
            size,
            sort_meta: crate::settings::ListingSortMetadata::new(0, size),
            is_video: false,
        };
        let media = vec![
            sized("post_p1.jpg", Some(10)),
            sized("post_p0.jpg", Some(1)),
            sized("large.jpg", Some(20)),
            sized("zero.jpg", Some(0)),
            sized("unknown.jpg", None),
        ];
        let asc = group_media(
            sorted_listing_media(media.clone(), SortOrder::SizeAsc),
            '_',
            SortOrder::SizeAsc,
        );
        assert_eq!(keys(&asc), ["zero", "post", "large", "unknown"]);
        let post = asc.iter().find(|group| group.key == "post").unwrap();
        assert_eq!(
            member_names(post),
            ["post_p0.jpg", "post_p1.jpg"],
            "member size remains available inside the stack"
        );

        let desc = group_media(
            sorted_listing_media(media, SortOrder::SizeDesc),
            '_',
            SortOrder::SizeDesc,
        );
        assert_eq!(keys(&desc), ["large", "post", "zero", "unknown"]);
    }

    #[test]
    fn duration_sort_survives_group_aggregate_flat_and_audio_passthrough() {
        use crate::settings::ListingDuration;
        let duration_video = |name: &str, duration| {
            let mut member = vid(name);
            member.sort_meta.duration = ListingDuration::Known(duration);
            member
        };
        let media = vec![
            duration_video("long.mp4", 2000),
            img("post_p1.jpg"),
            duration_video("short.mp4", 500),
            img("post_p0.jpg"),
        ];
        for order in [SortOrder::DurationAsc, SortOrder::DurationDesc] {
            let groups = group_media(sorted_listing_media(media.clone(), order), '_', order);
            let expected_videos = if order == SortOrder::DurationAsc {
                ["short.mp4", "long.mp4"]
            } else {
                ["long.mp4", "short.mp4"]
            };
            assert_eq!(
                name_of(&groups[0].representative().path),
                expected_videos[0]
            );
            assert_eq!(
                name_of(&groups[1].representative().path),
                expected_videos[1]
            );
            assert!(groups[2].is_stack());
            let mut audio_meta = ListingSortMetadata::new(0, Some(0));
            audio_meta.duration = ListingDuration::Known(100);
            let (view, _) = arranged_view(
                vec![GridItem::Audio(PathBuf::from(r"C:\dl\song.mp3"))],
                vec![Some((0, 0))],
                vec![audio_meta],
                media.clone(),
                order,
                &Default::default(),
            );
            let expected_prefix = if order == SortOrder::DurationAsc {
                vec!["song.mp3", "short.mp4", "long.mp4"]
            } else {
                vec!["long.mp4", "short.mp4", "song.mp3"]
            };
            let (aggregate, _) = view.materialize_aggregated();
            let (flat, _) = view.materialize_flat();
            assert_eq!(
                aggregate[..3].iter().map(item_name).collect::<Vec<_>>(),
                expected_prefix
            );
            assert_eq!(
                flat[..3].iter().map(item_name).collect::<Vec<_>>(),
                expected_prefix
            );
            assert!(matches!(aggregate[3], GridItem::Stack { .. }));
            assert_eq!(
                flat[3..].iter().map(item_name).collect::<Vec<_>>(),
                ["post_p0.jpg", "post_p1.jpg"]
            );
            assert_eq!(view.flat_index_for_aggregated(3), Some(3));
        }
    }

    #[test]
    fn page_sort_883_stack_metadata_survives_flat_and_keeps_aggregate_missing() {
        use crate::settings::{GridDisplayOrder, GridItemDisplayKind, ListingPageCount};
        let mut display = GridDisplayOrder::default();
        for kind in GridItemDisplayKind::ALL {
            display.assign(kind, 0);
        }
        let mut small = ListingSortMetadata::new(7, Some(10));
        small.page_count = ListingPageCount::Known(10);
        let mut large = ListingSortMetadata::new(8, Some(20));
        large.page_count = ListingPageCount::Known(20);
        // Known(1) is a synthetic metadata-transport case. Physical image rows
        // instead have Missing; both must keep the upstream listing's positions.
        for page_count in [ListingPageCount::Known(1), ListingPageCount::Missing] {
            let mut members = vec![img("post_p1.jpg"), img("post_p0.jpg")];
            for member in &mut members {
                member.sort_meta.page_count = page_count;
            }
            for order in [SortOrder::PageCountAsc, SortOrder::PageCountDesc] {
                let (view, listing) = arranged_view(
                    vec![
                        GridItem::ZipFile(PathBuf::from(r"C:\dl\small.zip")),
                        GridItem::PdfFile(PathBuf::from(r"C:\dl\large.pdf")),
                    ],
                    vec![Some((7, 10)), Some((8, 20))],
                    vec![small, large],
                    members.clone(),
                    order,
                    &display,
                );
                // Derive the aggregate/flat expectations by collapsing/expanding
                // the actual unstacked listing, not by sorting aggregate metadata.
                assert_listing_projection(&view, &listing);
                let (aggregate, _) = view.materialize_aggregated();
                let (flat, _) = view.materialize_flat();
                assert_eq!(flat, listing, "this listing's image members are contiguous");
                let first_image = listing
                    .iter()
                    .position(|item| matches!(item, GridItem::Image(_)))
                    .unwrap();
                let stack_index = aggregate
                    .iter()
                    .position(|item| matches!(item, GridItem::Stack { .. }))
                    .unwrap();
                assert_eq!(
                    stack_index, first_image,
                    "collapse at the first member's source position"
                );
                // A Stack has only a member-count badge. It is not eligible for
                // book page-count facts, even when its source members had Known(1).
                assert!(
                    crate::app::folder_scan::listing_page_count_path(&aggregate[stack_index])
                        .is_none()
                );
                for member in &members {
                    let flat_index = flat
                        .iter()
                        .position(|item| item.drag_source_path() == Some(member.path.as_path()))
                        .unwrap();
                    let group = view.group_of_flat_index(flat_index).unwrap();
                    let retained = view.groups[group]
                        .members
                        .iter()
                        .find(|m| m.path == member.path)
                        .unwrap();
                    assert_eq!(
                        retained.sort_meta, member.sort_meta,
                        "flat member keeps its complete metadata snapshot"
                    );
                }
            }
        }
    }

    #[test]
    fn empty_input_yields_no_groups() {
        let groups = group_media(Vec::new(), '_', SortOrder::FileName);
        assert!(groups.is_empty());
    }

    #[test]
    fn custom_separator_groups_dash() {
        let media = vec![img("777-a.png"), img("777-b.png"), img("888-a.png")];
        let groups = group_media(media, '-', SortOrder::FileName);
        assert_eq!(keys(&groups), vec!["777", "888"]);
        assert_eq!(groups[0].count(), 2);
    }

    // ── StackView ────────────────────────────────────────────────────

    fn folder(name: &str) -> GridItem {
        GridItem::Folder(PathBuf::from(format!(r"C:\dl\{name}")))
    }

    fn item_name(item: &GridItem) -> String {
        item.name().to_string()
    }

    #[test]
    fn aggregated_puts_passthrough_first_then_group_cells() {
        // フォルダ 1 + (画像スタック "post" 2枚) + (単独画像 "solo")。
        let media = vec![img("post_p0.jpg"), img("post_p1.jpg"), img("solo.jpg")];
        let sv = StackView::build(
            PathBuf::from(r"C:\dl"),
            vec![folder("sub")],
            vec![None],
            media,
            '_',
            SortOrder::FileName,
        );
        let (items, metas) = sv.materialize_aggregated();
        assert_eq!(items.len(), metas.len());
        // [0] = passthrough フォルダ。
        assert!(matches!(items[0], GridItem::Folder(_)));
        // [1] = スタックセル (post, count 2)。
        match &items[1] {
            GridItem::Stack { key, count, .. } => {
                assert_eq!(key, "post");
                assert_eq!(*count, 2);
            }
            _ => panic!("expected Stack cell at index 1"),
        }
        // [2] = 単独画像 (通常 Image セル、バッジなし)。
        assert!(matches!(items[2], GridItem::Image(_)));
        assert_eq!(item_name(&items[2]), "solo.jpg");
    }

    #[test]
    fn aggregated_singleton_video_is_video_cell() {
        let media = vec![vid("movie.mp4")];
        let sv = StackView::build(
            PathBuf::from(r"C:\dl"),
            Vec::new(),
            Vec::new(),
            media,
            '_',
            SortOrder::FileName,
        );
        let (items, _) = sv.materialize_aggregated();
        assert_eq!(items.len(), 1);
        assert!(matches!(items[0], GridItem::Video(_)));
    }

    #[test]
    fn materialize_flat_expands_all_members_after_passthrough() {
        // フォルダ 1 + スタック "post"(2枚) + 単独 "solo"。フラット = [folder, post_p0, post_p1, solo]。
        let media = sorted_listing_media(
            vec![img("solo.jpg"), img("post_p1.jpg"), img("post_p0.jpg")],
            SortOrder::FileName,
        );
        let sv = StackView::build(
            PathBuf::from(r"C:\dl"),
            vec![folder("sub")],
            vec![None],
            media,
            '_',
            SortOrder::FileName,
        );
        let (items, metas) = sv.materialize_flat();
        assert_eq!(items.len(), metas.len());
        assert!(matches!(items[0], GridItem::Folder(_)));
        let names: Vec<String> = items[1..].iter().map(item_name).collect();
        assert_eq!(names, vec!["post_p0.jpg", "post_p1.jpg", "solo.jpg"]);
        assert!(items[1..].iter().all(|i| matches!(i, GridItem::Image(_))));
    }

    #[test]
    fn flat_index_mapping_round_trips_with_groups() {
        // passthrough 1 (folder) + groups: post(2), solo(1)。
        // フラット index: 0=folder, 1=post_p0, 2=post_p1, 3=solo。
        // 集約 index:     0=folder, 1=Stack(post), 2=Image(solo)。
        let media = vec![img("post_p0.jpg"), img("post_p1.jpg"), img("solo.jpg")];
        let sv = StackView::build(
            PathBuf::from(r"C:\dl"),
            vec![folder("sub")],
            vec![None],
            media,
            '_',
            SortOrder::FileName,
        );
        // グループ起点。
        assert_eq!(sv.flat_start_of_group(0), Some(1)); // post → flat 1
        assert_eq!(sv.flat_start_of_group(1), Some(3)); // solo → flat 3
        assert_eq!(sv.flat_start_of_group(2), None);
        // 集約 index → フラット先頭。
        assert_eq!(sv.flat_index_for_aggregated(0), None); // passthrough folder
        assert_eq!(sv.flat_index_for_aggregated(1), Some(1)); // Stack(post) → flat 1
        assert_eq!(sv.flat_index_for_aggregated(2), Some(3)); // Image(solo) → flat 3
        // フラット index → グループ。
        assert_eq!(sv.group_of_flat_index(0), None); // passthrough
        assert_eq!(sv.group_of_flat_index(1), Some(0)); // post
        assert_eq!(sv.group_of_flat_index(2), Some(0)); // post の 2 枚目
        assert_eq!(sv.group_of_flat_index(3), Some(1)); // solo
        assert_eq!(sv.group_of_flat_index(99), None);
        // グループ → 集約 index。
        assert_eq!(sv.aggregated_index_of_group(0), 1);
        assert_eq!(sv.aggregated_index_of_group(1), 2);
    }

    #[test]
    fn stack_jump_target_moves_between_stacks() {
        // passthrough 1(folder) + post(2 @1,2) + solo(1 @3)。
        let media = vec![img("post_p0.jpg"), img("post_p1.jpg"), img("solo.jpg")];
        let sv = StackView::build(
            PathBuf::from(r"C:\dl"),
            vec![folder("sub")],
            vec![None],
            media,
            '_',
            SortOrder::FileName,
        );
        // forward: 現スタックのどこからでも次スタック先頭へ。最後は None。
        assert_eq!(sv.stack_jump_target(1, true), Some(3)); // post p0 → solo
        assert_eq!(sv.stack_jump_target(2, true), Some(3)); // post p1 → solo
        assert_eq!(sv.stack_jump_target(3, true), None); // solo (最後) → 端
        // backward: 途中なら現スタック先頭、先頭なら前スタック先頭、先頭スタック先頭は None。
        assert_eq!(sv.stack_jump_target(2, false), Some(1)); // post p1 → post 先頭
        assert_eq!(sv.stack_jump_target(1, false), None); // post 先頭 (最初) → 端
        assert_eq!(sv.stack_jump_target(3, false), Some(1)); // solo → 前スタック post 先頭
        // passthrough (コンテナ) からは None。
        assert_eq!(sv.stack_jump_target(0, true), None);
        assert_eq!(sv.stack_jump_target(0, false), None);
    }

    #[test]
    fn has_collapsible_stack_detects_multi_image_group() {
        let with_stack = StackView::build(
            PathBuf::from(r"C:\dl"),
            Vec::new(),
            Vec::new(),
            vec![img("p_0.jpg"), img("p_1.jpg")],
            '_',
            SortOrder::FileName,
        );
        assert!(with_stack.has_collapsible_stack());

        let only_singletons = StackView::build(
            PathBuf::from(r"C:\dl"),
            Vec::new(),
            Vec::new(),
            vec![img("a.jpg"), img("b.jpg")],
            '_',
            SortOrder::FileName,
        );
        assert!(!only_singletons.has_collapsible_stack());
    }

    #[test]
    fn aggregated_index_for_member_path_finds_containing_stack() {
        // 集約: [0]=folder, [1]=Stack(post 2枚), [2]=Image(solo)。
        let media = vec![img("post_p0.jpg"), img("post_p1.jpg"), img("solo.jpg")];
        let sv = StackView::build(
            PathBuf::from(r"C:\dl"),
            vec![folder("sub")],
            vec![None],
            media,
            '_',
            SortOrder::FileName,
        );
        // スタック内のどのメンバーからでもそのスタックセル (集約 index 1) に解決。
        assert_eq!(
            sv.aggregated_index_for_member_path(&PathBuf::from(r"C:\dl\post_p0.jpg")),
            Some(1)
        );
        assert_eq!(
            sv.aggregated_index_for_member_path(&PathBuf::from(r"C:\dl\post_p1.jpg")),
            Some(1)
        );
        // 単独画像は自身のセル (集約 index 2)。
        assert_eq!(
            sv.aggregated_index_for_member_path(&PathBuf::from(r"C:\dl\solo.jpg")),
            Some(2)
        );
        // 含まれないパスは None。
        assert_eq!(
            sv.aggregated_index_for_member_path(&PathBuf::from(r"C:\dl\nope.jpg")),
            None
        );
    }
}
