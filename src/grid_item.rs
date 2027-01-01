//! グリッド要素のデータモデル。
//!
//! `GridItem` は一覧に表示される各セルの種別 (フォルダ・画像・動画・ZIP/PDF ファイル・
//! ZIP 内画像・ZIP 内サブディレクトリ・PDF ページ) を表す。
//! `ThumbnailState` は各セルのサムネイル読み込み状態。
//!
//! どちらも純粋なデータ型で、UI 状態や I/O は持たない。

use std::borrow::Cow;
use std::path::{Path, PathBuf};

fn path_display_name(path: &Path) -> Cow<'_, str> {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        return Cow::Borrowed(name);
    }
    let raw = path.as_os_str().to_string_lossy();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    if !trimmed.is_empty() {
        let bytes = trimmed.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            Cow::Owned(trimmed.to_ascii_uppercase())
        } else {
            Cow::Owned(trimmed.to_string())
        }
    } else if !raw.is_empty() {
        Cow::Owned(raw.into_owned())
    } else {
        Cow::Borrowed("")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GridItem {
    Folder(PathBuf),
    Image(PathBuf),
    Video(PathBuf),
    /// 音声ファイル (mp3 / flac / wav / m4a …)。フルスクリーンで音楽ビュー
    /// (波形タイムライン + スペクトラム、`docs/music-integration-plan.md`) を開いて再生する。
    /// サムネは固定の音楽アイコン (波形サムネは生成しない)。grid_item の各 helper では
    /// **Video と同じ扱い** (実ファイル・レーティング可・ページ補正なし・heavy I/O なし)。
    Audio(PathBuf),
    /// フォルダ一覧に表示される ZIP ファイル (1枚目のサムネイル + バッジ)
    ZipFile(PathBuf),
    /// フォルダ一覧に表示される PDF ファイル (1ページ目のサムネイル + バッジ)
    PdfFile(PathBuf),
    /// RAR / 7z / LZH など「ZIP に変換してから閲覧する」対象のアーカイブ。
    /// クリック時に変換ダイアログを表示し、変換済み ZIP を ZipFile 相当として開く。
    ConvertibleArchive {
        path: PathBuf,
        format: crate::archive_converter::ArchiveFormat,
    },
    /// タスク 3: ZIP ファイル内の画像エントリ
    ZipImage {
        zip_path: PathBuf,
        entry_name: String,
    },
    /// ネスト ZIP ツリーナビ (v1.3.0、`docs/nested-zip-tree-plan.md` Strategy A) で、
    /// 開いている外側 ZIP の現在階層にある「入れる子ディレクトリ / 内側アーカイブ」を表す
    /// 1 セル。Enter / ダブルクリックでその階層へ降りる (ナビは `ZipNavState`)。
    /// 実ファイルパスを持たない仮想コンテナなので、ファイル整理 / D&D / チェックの対象外。
    /// レーティング / ピン / 見開き設定は zip_path + prefix の合成キーで扱う。
    ZipDir {
        /// 外側 ZIP の実ファイルパス (= 仮想フォルダのルート identity)。
        zip_path: PathBuf,
        /// この子コンテナの prefix。末尾 '/' 付き ("chapters/" や "chapters/ch01.zip/")。
        dir_prefix: String,
        /// セグメントが `.zip` / `.cbz` で終わるか (バッジ区別用の suffix 推定。
        /// 実アーカイブと同名フォルダは entry_name 文字列だけでは区別不能なので
        /// accepted ambiguity。計画書 §9 参照)。
        is_archive: bool,
        /// 代表サムネに使う部分木の画像 `entry_name` (フルパス、sort 準拠で materialize
        /// が選定)。画像 0 枚の階層では None (アイコン表示にフォールバック)。
        representative: Option<String>,
    },
    /// PDF ファイル内の 1 ページ
    PdfPage {
        pdf_path: PathBuf,
        /// ページ番号 (0-indexed)
        page_num: u32,
        /// ページのコンテンツ種別 (ベクター/ラスター)。
        /// 列挙時は None、フルスクリーンレンダリング完了時に確定。
        content_type: Option<crate::pdf_loader::PdfPageContentType>,
    },
    /// ファイル名 prefix スタック (v2.0.0、`docs/filename-stack-plan.md`) の集約ビューで、
    /// 同一 prefix の画像 2 枚以上を 1 セルに畳んだ「スタック」を表す。代表画像 + 枚数バッジで
    /// 描き、クリックでメンバーグリッドへドリルインする (ZipDir と同じ仮想コンテナ扱い)。
    /// 単独 (1 枚) の画像はスタックにせず通常 `Image` セルとして描く。
    /// 実パスを持たない仮想コンテナなので、ファイル整理 / D&D / チェック / レーティングの
    /// 対象外 (展開後のメンバーは実 `Image` なのでそちらで操作する。MVP は「丸ごと」非対応)。
    Stack {
        /// グループ化キー。サブ展開では親フォルダスコープを含む identity。
        key: String,
        /// 代表画像の実パス (= グループ sort 先頭)。サムネ要求はこの実ファイルを読む
        /// (専用 cache key は不要 — 通常の per-file サムネをそのまま再利用する)。
        representative: PathBuf,
        /// メンバー数 (>= 2、バッジ表示用)。
        count: usize,
    },
    /// Ctrl+G グローバルメタ検索結果の集約コンテナ (v0.8.0)。
    /// トップレベル結果ビューで、ヒットを含む親フォルダ or ZIP を 1 セルで表現する。
    /// クリックでそのコンテナに入ると、drill-down ビューに遷移して階層を維持した
    /// まま絞り込み表示になる (docs/archive/search-metadata/search-expansion-design.md §10.3)。
    SearchContainer {
        /// 親フォルダ or ZIP ファイルの絶対パス
        path: PathBuf,
        /// コンテナ種別
        kind: SearchContainerKind,
        /// ヒット件数 (バッジ表示用)
        hit_count: usize,
        /// 代表サムネ対象 (Option B、v0.8.1)。ヒット内の画像 1 枚を選び、コンテナ
        /// アイコンの代わりにサムネイルとして描画する。None ならアイコン表示のみ。
        representative: Option<ContainerRepresentative>,
    },
    /// A physical source reference retained by a collection even though it cannot currently be
    /// opened. The collection-owned aligned binding carries the stable entry identity and typed
    /// reason; this value exists only so the ordinary Grid can paint the row without pretending
    /// that the source is an Image/Folder and accidentally enabling physical operations.
    CollectionPlaceholder {
        path: PathBuf,
        last_known_kind: crate::collection_store::CollectionResolvedKind,
        reason: CollectionPlaceholderReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionPlaceholderReason {
    Missing,
    Unsupported,
    AccessError,
}

impl CollectionPlaceholderReason {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Missing => "見つかりません",
            Self::Unsupported => "未対応の形式",
            Self::AccessError => "読み取れません",
        }
    }
}

/// `GridItem::SearchContainer` のコンテナ種別 (v0.8.0)。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchContainerKind {
    /// 通常フォルダ
    Folder,
    /// ZIP ファイル
    Zip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerIconKind {
    Folder,
    Archive,
    PdfEpub,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContainerIconKinds {
    pub folder: bool,
    pub archive: bool,
    pub pdf_epub: bool,
}

impl ContainerIconKinds {
    pub const NONE: Self = Self {
        folder: false,
        archive: false,
        pdf_epub: false,
    };
    pub const ALL: Self = Self {
        folder: true,
        archive: true,
        pdf_epub: true,
    };

    pub fn contains(self, kind: ContainerIconKind) -> bool {
        match kind {
            ContainerIconKind::Folder => self.folder,
            ContainerIconKind::Archive => self.archive,
            ContainerIconKind::PdfEpub => self.pdf_epub,
        }
    }
}

/// The sole kind table, shared by demand, presentation and image-wait aggregates.
pub fn container_icon_kind(item: &GridItem) -> Option<ContainerIconKind> {
    match item {
        GridItem::Folder(_)
        | GridItem::SearchContainer {
            kind: SearchContainerKind::Folder,
            ..
        } => Some(ContainerIconKind::Folder),
        GridItem::ZipFile(_)
        | GridItem::ConvertibleArchive { .. }
        | GridItem::ZipDir { .. }
        | GridItem::SearchContainer {
            kind: SearchContainerKind::Zip,
            ..
        } => Some(ContainerIconKind::Archive),
        GridItem::PdfFile(_) => Some(ContainerIconKind::PdfEpub),
        GridItem::Image(_)
        | GridItem::Video(_)
        | GridItem::Audio(_)
        | GridItem::ZipImage { .. }
        | GridItem::PdfPage { .. }
        | GridItem::Stack { .. }
        | GridItem::CollectionPlaceholder { .. } => None,
    }
}

/// Whether the main grid substitutes the existing no-art container presentation.
pub fn container_icon_only(item: &GridItem, kinds: ContainerIconKinds) -> bool {
    container_icon_kind(item).is_some_and(|kind| kinds.contains(kind))
}

/// A presentation projection only: never completes an outstanding thumbnail request.
pub(crate) fn effective_thumbnail_state<'a>(
    item: &GridItem,
    thumbnail: &'a ThumbnailState,
    kinds: ContainerIconKinds,
) -> &'a ThumbnailState {
    if container_icon_only(item, kinds) {
        &ThumbnailState::NoArt
    } else {
        thumbnail
    }
}

/// `SearchContainer` の代表サムネ (v0.8.1)。
/// Ctrl+G アグリゲートビューで、コンテナ内のヒットから 1 件をサムネ表示するための参照。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ContainerRepresentative {
    /// 画像ファイル / PDF ファイルの絶対パス。ZIP エントリの場合は ZIP ファイル本体のパス。
    pub path: PathBuf,
    /// ZIP 内エントリ名。通常ファイルなら None。
    pub zip_entry: Option<String>,
    /// PDF ファイルのときの代表ページ番号 (0-indexed)。非 PDF なら None。
    /// ScanSnap 等で PDF だけのフォルダでもサムネが出るようにするため。
    pub pdf_page: Option<u32>,
}

/// ファイル操作を断る理由。文言の持ち主は [`GridItem::file_operation_refusal`]。
///
/// 「黙って何もしない」を無くすための型。実パスが取れないことを `None` で表すと、
/// 呼び出し側は理由を持たないまま早期 return するしかなく、利用者からは
/// 拒否と無反応の区別が付かなくなる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperationRefusal {
    /// ZIP / PDF の中のページ。ディスク上に単独の実体がない。
    VirtualPage,
    /// ZIP の中のフォルダ。
    ArchiveDirectory,
    /// ファイル名スタックの集約セル。1 セルが複数ファイルを代表している。
    Stack,
    /// 検索結果の集約コンテナ。
    SearchContainer,
    /// A collection reference whose physical source is currently missing or unavailable.
    CollectionSourceUnavailable,
    /// A volume/share root, or an ambiguous drive-relative root such as `C:`.
    VolumeRoot,
    /// An application-generated location without a physical filesystem item.
    VirtualLocation,
}

impl FileOperationRefusal {
    /// `action` は利用者が実行しようとした操作 (例: `"削除"` / `"ドラッグ"` /
    /// `"コピー / カット"`)。文末は「できません」で揃える。
    pub fn message(self, action: &str) -> String {
        match self {
            Self::VirtualPage => {
                format!("圧縮ファイル / PDF 内のページは{action}できません")
            }
            Self::ArchiveDirectory => format!("圧縮ファイル内のフォルダは{action}できません"),
            Self::Stack => format!(
                "スタックのセルは{action}できません。スタック表示をオフにすると個別に選べます"
            ),
            Self::SearchContainer => format!("検索結果のまとまりは{action}できません"),
            Self::CollectionSourceUnavailable => {
                format!("見つからないコレクション項目は{action}できません")
            }
            Self::VolumeRoot => format!("ドライブや共有のルートは{action}できません"),
            Self::VirtualLocation => format!("仮想の場所は{action}できません"),
        }
    }
}

/// 削除・切り取り・名前の変更・移動の対象にできないパスなら理由を返す。
/// String/component operations only: junctions and mounted folders remain ordinary items.
pub(crate) fn structural_file_operation_path_refusal(path: &Path) -> Option<FileOperationRefusal> {
    let path = crate::path_key::lexical_normalize(path);
    let rooted_or_prefixed = path.has_root()
        || matches!(
            path.components().next(),
            Some(std::path::Component::Prefix(_))
        );
    if rooted_or_prefixed && crate::path_key::is_drive_or_share_root(&path) {
        Some(FileOperationRefusal::VolumeRoot)
    } else if crate::app::is_synthetic_view_path_normalized(&path) {
        Some(FileOperationRefusal::VirtualLocation)
    } else {
        None
    }
}

/// チェック選択に ZIP / PDF 内ページが混ざったときの共通通知。
///
/// チェック可能だが実ファイルとして渡せない項目は現状 `ZipImage` / `PdfPage` だけなので、
/// ファイル操作と外部ツール起動で同じ理由・解除方法を案内する。
pub(crate) fn checked_virtual_selection_message(action: &str) -> String {
    format!(
        "圧縮ファイル / PDF 内のページが選択に含まれています。ページは{action}できません。ページの選択を外してから実行してください"
    )
}

impl GridItem {
    /// 補正プリセット / 消しゴムマスク / タグなど、ページ単位の永続データを持てるアイテムか。
    /// 通常画像 / ZIP 内画像 / PDF ページが対象。フォルダ・動画・ZIP/PDF ファイル本体・
    /// セパレータは対象外。
    ///
    /// レーティング判定とは別軸 — レーティングは [`Self::accepts_rating`] を使う。
    /// 動画はレーティング対象だがピクセル補正対象ではないので、ここには含めない。
    pub fn has_page_data(&self) -> bool {
        matches!(
            self,
            Self::Image(_) | Self::ZipImage { .. } | Self::PdfPage { .. }
        )
    }

    /// 単一ファイル単位でレーティング (★) を持てるアイテムか。
    /// [`Self::has_page_data`] との違いは Video を含むこと: 動画は色調補正は受けないが
    /// レーティングは付与可能。フォルダ/ZIP/PDF 本体はコンテナ扱いで
    /// [`Self::is_container_ratable`] 側。
    pub fn is_rating_leaf(&self) -> bool {
        matches!(
            self,
            Self::Image(_)
                | Self::Video(_)
                | Self::Audio(_)
                | Self::ZipImage { .. }
                | Self::PdfPage { .. }
        )
    }

    /// コンテナ (フォルダ / ZIP ファイル / PDF ファイル / 変換アーカイブ /
    /// ネスト ZIP の本) 自体へのレーティング対象か。一覧画面でコンテナを★絞り込み
    /// できるようにするための判定。
    /// ZipDir (v1.3.0 ツリーナビの本セル) は実パスを持たないが、ピン/見開きと同じ
    /// 合成パスキーでレーティングを持てる (`App::rating_path_key` 参照)。
    pub fn is_container_ratable(&self) -> bool {
        matches!(
            self,
            Self::Folder(_)
                | Self::ZipFile(_)
                | Self::PdfFile(_)
                | Self::ConvertibleArchive { .. }
                | Self::ZipDir { .. }
        )
    }

    /// 代表サムネ生成に本物の同期 I/O を伴うか (heavy_io_queue 振り分け用)。
    /// Folder は `fs::read_dir` 再帰探索、ZipFile / ConvertibleArchive / ZipDir は
    /// ZIP セントラルディレクトリ読み込みや代表解決を伴う。PdfFile は別プロセス IPC
    /// 待ちでメインプロセス内 CPU を消費しないため通常 reload_queue に振る。
    pub fn is_heavy_io(&self) -> bool {
        matches!(
            self,
            Self::Folder(_)
                | Self::Audio(_)
                | Self::ZipFile(_)
                | Self::ConvertibleArchive { .. }
                | Self::ZipDir { .. }
        )
    }

    /// コンテナ系アイテム (Folder / ZipFile / PdfFile / ConvertibleArchive) のパスを返す。
    /// 画像・ページ系や Video / Separator / SearchContainer は対象外で `None`。
    /// 「開く」アクションのナビゲーション先抽出などで使う。
    pub fn container_path(&self) -> Option<&Path> {
        match self {
            Self::Folder(p) | Self::ZipFile(p) | Self::PdfFile(p) => Some(p),
            Self::ConvertibleArchive { path, .. } => Some(path),
            _ => None,
        }
    }

    /// レーティング★を付与できるアイテムかの総合判定。
    /// 単一ファイル (画像 / 動画 / ZIP 内画像 / PDF ページ) とコンテナ (フォルダ / ZIP /
    /// PDF / 変換アーカイブ / ネスト ZIP の本) の両方を含む。補正プリセット等のページ
    /// 専用データとは別物なので区別すること (補正用には [`Self::has_page_data`])。
    pub fn accepts_rating(&self) -> bool {
        self.is_rating_leaf() || self.is_container_ratable()
    }

    /// 表示用の名前を返す。
    /// - 通常: ファイル名
    /// - ZipImage: ZIP 内エントリのベース名
    /// - PdfPage: "Page N" (1-indexed)
    pub fn name(&self) -> Cow<'_, str> {
        match self {
            GridItem::Folder(p)
            | GridItem::Image(p)
            | GridItem::Video(p)
            | GridItem::Audio(p)
            | GridItem::ZipFile(p)
            | GridItem::PdfFile(p) => path_display_name(p),
            GridItem::ConvertibleArchive { path, .. } => path_display_name(path),
            GridItem::ZipImage { entry_name, .. } => {
                Cow::Borrowed(crate::zip_loader::entry_basename(entry_name))
            }
            GridItem::ZipDir { dir_prefix, .. } => Cow::Borrowed(zipdir_display_name(dir_prefix)),
            GridItem::PdfPage { page_num, .. } => Cow::Owned(format!("Page {}", page_num + 1)),
            GridItem::SearchContainer { path, .. } => path_display_name(path),
            GridItem::Stack { key, .. } => {
                Cow::Borrowed(crate::filename_stack::stack_display_name(key))
            }
            GridItem::CollectionPlaceholder { path, .. } => path_display_name(path),
        }
    }

    /// 選択情報オーバーレイなどで表示するフルパス文字列。
    /// - 通常ファイル / フォルダ / コンテナ: パスそのまま
    /// - ZipImage: "<zip>:<entry>"
    /// - PdfPage: "<pdf>:Page N" (1-indexed)
    pub fn display_path(&self) -> String {
        match self {
            GridItem::Folder(p)
            | GridItem::Image(p)
            | GridItem::Video(p)
            | GridItem::Audio(p)
            | GridItem::ZipFile(p)
            | GridItem::PdfFile(p) => p.display().to_string(),
            GridItem::ConvertibleArchive { path, .. } | GridItem::SearchContainer { path, .. } => {
                path.display().to_string()
            }
            GridItem::ZipImage {
                zip_path,
                entry_name,
            } => format!("{}:{}", zip_path.display(), entry_name),
            GridItem::PdfPage {
                pdf_path, page_num, ..
            } => format!("{}:Page {}", pdf_path.display(), page_num + 1),
            GridItem::ZipDir {
                zip_path,
                dir_prefix,
                ..
            } => format!("{}:{}", zip_path.display(), dir_prefix),
            GridItem::Stack { representative, .. } => representative.display().to_string(),
            GridItem::CollectionPlaceholder { path, .. } => path.display().to_string(),
        }
    }

    /// `is_checkable` の基礎となる、フォルダを除く実ファイルのパス。
    ///
    /// 画像・動画・音声・ZIP/PDF 本体・変換前アーカイブはディスク上に実体があるため対象。
    /// `is_checkable` 自体はフォルダを含めないが、ドライブ一覧以外では
    /// `App::grid_item_can_be_checked` がフォルダを追加で認める。単一・チェック選択を問わず、
    /// Shell コピー/カット、D&D、削除の実パス解決には [`Self::drag_source_path`] を使う。
    /// ZIP/PDF 内ページなど仮想フォルダ内アイテムは独立した実パスを持たないため対象外。
    pub fn file_operation_path(&self) -> Option<&Path> {
        match self {
            Self::Image(p)
            | Self::Video(p)
            | Self::Audio(p)
            | Self::ZipFile(p)
            | Self::PdfFile(p)
            | Self::ConvertibleArchive { path: p, .. } => Some(p),
            _ => None,
        }
    }

    /// Shell 操作 (D&D / コピー / カット / 単一選択削除) で送出できる実ファイル /
    /// 実フォルダのパス。
    ///
    /// [`Self::file_operation_path`] と同じく、実パスを持つフォルダ / ファイルだけを
    /// 対象にする。対象外:
    /// - `ZipImage` / `PdfPage` — 仮想フォルダ内でディスク上に実体がない
    /// - `SearchContainer` — 検索集約 UI のコンテナ。`path` は実フォルダ / ZIP を
    ///   指すが、初版スコープ外 (`docs/file-drag-drop-design.md` §2)。将来含める
    ///   場合はここに 1 分岐足す。
    pub fn drag_source_path(&self) -> Option<&Path> {
        match self {
            Self::Folder(p)
            | Self::Image(p)
            | Self::Video(p)
            | Self::Audio(p)
            | Self::ZipFile(p)
            | Self::PdfFile(p)
            | Self::ConvertibleArchive { path: p, .. } => Some(p),
            _ => None,
        }
    }

    /// ファイル操作 (コピー / カット / ドラッグ / 削除) を断る理由。
    /// [`Self::drag_source_path`] が `None` を返す item だけが `Some` になる。
    ///
    /// 断り方 (トースト / メニュー非表示 / 無効化) は呼び出し側が決めてよいが、
    /// **理由の分類と文言はここが唯一の持ち主**。各所で文言を書いていた頃は、
    /// `Stack` や `ZipDir` にも「ZIP内の画像やPDFページは…」というページ向けの文が
    /// 出ていた (docs/item-kind-capability-matrix.md §6-8)。
    pub fn file_operation_refusal(&self) -> Option<FileOperationRefusal> {
        match self {
            Self::Folder(_)
            | Self::Image(_)
            | Self::Video(_)
            | Self::Audio(_)
            | Self::ZipFile(_)
            | Self::PdfFile(_)
            | Self::ConvertibleArchive { .. } => None,
            Self::ZipImage { .. } | Self::PdfPage { .. } => Some(FileOperationRefusal::VirtualPage),
            Self::ZipDir { .. } => Some(FileOperationRefusal::ArchiveDirectory),
            Self::Stack { .. } => Some(FileOperationRefusal::Stack),
            Self::SearchContainer { .. } => Some(FileOperationRefusal::SearchContainer),
            Self::CollectionPlaceholder { .. } => {
                Some(FileOperationRefusal::CollectionSourceUnavailable)
            }
        }
    }

    /// Destructive file operations share kind and structural path refusals. Copy stays separate.
    pub(crate) fn structural_file_operation_refusal(&self) -> Option<FileOperationRefusal> {
        self.file_operation_refusal().or_else(|| {
            self.drag_source_path()
                .and_then(structural_file_operation_path_refusal)
        })
    }

    /// 項目の種類だけで決まる、フォルダ以外のチェック対象か。
    ///
    /// 画像・動画・音声・ZIP/PDF 本体・変換前アーカイブに加えて、ZIP/PDF 内ページも
    /// ページ操作用に対象にする。フォルダは一覧の条件を含む
    /// [`grid_item_checkable`] / `App::grid_item_can_be_checked` で追加する。
    /// ZIP セパレータ・スタック・検索集約コンテナ・取得できない登録項目は対象外。
    pub fn is_checkable(&self) -> bool {
        self.file_operation_path().is_some()
            || matches!(self, Self::ZipImage { .. } | Self::PdfPage { .. })
    }

    /// パフォーマンス計装用の相関キー文字列を返す。
    /// `perf::event` の `key` に渡すことで、解析ツールが同一画像に関する
    /// 一連のイベントを一意に紐付けられる。
    pub fn perf_key(&self) -> String {
        match self {
            GridItem::Folder(p) => format!("dir::{}", p.display()),
            GridItem::Image(p) | GridItem::Video(p) | GridItem::Audio(p) => {
                format!("{}", p.display())
            }
            GridItem::ZipFile(p) => format!("zipfile::{}", p.display()),
            GridItem::PdfFile(p) => format!("pdffile::{}", p.display()),
            GridItem::ZipImage {
                zip_path,
                entry_name,
            } => {
                format!("zip::{}#{}", zip_path.display(), entry_name)
            }
            GridItem::ZipDir {
                zip_path,
                dir_prefix,
                ..
            } => {
                format!("zipdir::{}#{}", zip_path.display(), dir_prefix)
            }
            GridItem::PdfPage {
                pdf_path, page_num, ..
            } => pdf_page_perf_key(pdf_path, *page_num),
            GridItem::ConvertibleArchive { path, format } => {
                format!("archive::{}::{}", format.label(), path.display())
            }
            GridItem::SearchContainer { path, kind, .. } => {
                let prefix = match kind {
                    SearchContainerKind::Folder => "searchdir",
                    SearchContainerKind::Zip => "searchzip",
                };
                format!("{prefix}::{}", path.display())
            }
            GridItem::Stack { representative, .. } => {
                format!("stack::{}", representative.display())
            }
            GridItem::CollectionPlaceholder { path, .. } => {
                format!("collection-missing::{}", path.display())
            }
        }
    }
}

/// `ZipDir` の `dir_prefix` ("chapters/ch01.zip/") から表示名 (最後のセグメント、
/// 例 "ch01.zip") を取り出す。末尾 '/' を除去してから最後の '/' 以降を返す。
/// ルート ("") の場合は空文字列 (通常 ZipDir はルートを指さない)。
pub fn zipdir_display_name(dir_prefix: &str) -> &str {
    let trimmed = dir_prefix.strip_suffix('/').unwrap_or(dir_prefix);
    match trimmed.rfind('/') {
        Some(pos) => &trimmed[pos + 1..],
        None => trimmed,
    }
}

/// `ZipDir` 代表サムネのカタログキー。`zipdir:` プレフィックスで通常の `entry_name`
/// キー (ZIP 内パス) と衝突しない (entry_name に ':' を含む ZIP は稀)。additive。
pub fn zipdir_cache_key(dir_prefix: &str) -> String {
    format!("zipdir:{dir_prefix}")
}

/// PDF ファイル (フォルダ一覧上) 用の perf 相関キー。
/// `pdf_loader` など GridItem を直接持たない箇所から同じ形式のキーを作るために使う。
pub fn pdf_file_perf_key(pdf_path: &Path) -> String {
    format!("pdffile::{}", pdf_path.display())
}

/// PDF ページ用の perf 相関キー。
pub fn pdf_page_perf_key(pdf_path: &Path, page_num: u32) -> String {
    format!("pdf::{}#{}", pdf_path.display(), page_num)
}

/// Document identity for display-integrity diagnostics, without a page suffix.
pub(crate) fn perf_document(key: Option<&str>) -> (&'static str, Option<&Path>) {
    match key.and_then(|key| key.strip_prefix("pdf::")) {
        Some(page) => (
            "pdf",
            page.rsplit_once('#').map(|(path, _)| Path::new(path)),
        ),
        None => ("other", None),
    }
}

#[cfg(test)]
#[test]
fn perf_document_excludes_only_pdf_page_suffix() {
    let first = pdf_page_perf_key(Path::new("book#part.pdf"), 1);
    let second = pdf_page_perf_key(Path::new("book#part.pdf"), 7);
    let other = pdf_page_perf_key(Path::new("other.pdf"), 1);
    assert_eq!(
        perf_document(Some(&first)),
        ("pdf", Some(Path::new("book#part.pdf")))
    );
    assert_eq!(perf_document(Some(&first)), perf_document(Some(&second)));
    assert_ne!(perf_document(Some(&first)), perf_document(Some(&other)));
}

/// PDF ページのカタログキーを生成する。
/// サムネイルキャッシュの保存・参照で一致させるため、全箇所でこの関数を使うこと。
pub fn pdf_page_cache_key(page_num: u32) -> String {
    format!("page_{:04}", page_num)
}

/// サムネイルセルの読み込み状態。
///
/// `Clone` を実装しているのは、Ctrl+G の検索結果ストリーミング rebuild で
/// 同一パスのサムネを使い回してテクスチャ再アップロードによるちらつきを防ぐため。
/// `egui::TextureHandle` は内部 Arc なのでクローンは refcount inc だけ。
#[derive(Clone)]
pub(crate) enum ThumbnailState {
    /// まだロードされていない
    Pending,
    /// 読み込み済みで GPU テクスチャとして保持中
    ///
    /// `origin` はキャッシュ品質か、source が評価済みの表示要求かを保持する。
    /// upgradeable cache は段階 E のアイドル時アップグレードで元画像から再デコード
    /// され、source 出力は同じ表示要求を重複評価しないための coverage を保持する。
    /// `rendered_at_px` は生成時の長辺ピクセル数で、現在のセルサイズと比較して
    /// 著しく小さい場合 (列数変更後など) もアップグレード対象になる。
    /// `source_dims` は一覧素材のピクセル寸法 (編集プレビューは crop 後、旧カタログは None)。
    /// `source_coverage` は素材の生成時に収録した範囲と crop 前の座標寸法を保持する。
    /// `layout_dims` は PDF page box の 1/1000 point 寸法で、raster の丸めと独立する。
    Loaded {
        composite_rotation: Option<crate::catalog::CompositeRotationSnapshot>,
        converted_source_binding: Option<crate::thumb_loader::ConvertedSourceBinding>,
        cover: crate::cover_source_scope::LoadedCoverIdentity,
        auto_material: crate::cover_auto_material::AutoMaterial,
        cover_cache_stamp: crate::cover_rotation_cache::CoverCacheStamp,
        tex: egui::TextureHandle,
        origin: crate::thumb_loader::ThumbLoadOrigin,
        /// 非破壊編集プレビュー由来。通常の低品質 catalog cache と異なり、
        /// 元画像で上書きする idle quality-upgrade の対象にしない。
        from_edit_preview: bool,
        rendered_at_px: u32,
        source_coverage: crate::source_coverage::SourceCoverage,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
        display_basis: crate::material_display_basis::MaterialDisplayBasis,
    },
    /// 調査済みで表紙がない。再読込まで再要求しない。
    NoArt,
    /// 読み込みに失敗した（再試行しない）
    Failed,
    /// 段階 B: 先読み範囲外に出て GPU テクスチャを破棄済み
    /// 再び範囲内に入ったら再ロードされる
    Evicted,
}

impl ThumbnailState {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn loaded_raster(
        tex: egui::TextureHandle,
        origin: crate::thumb_loader::ThumbLoadOrigin,
        from_edit_preview: bool,
        rendered_at_px: u32,
        source_coverage: crate::source_coverage::SourceCoverage,
        source_dims: Option<(u32, u32)>,
        layout_dims: Option<(u32, u32)>,
    ) -> Self {
        let display_basis =
            Self::raster_thumbnail_display_basis(tex.resolution(), source_coverage, source_dims);
        Self::Loaded {
            composite_rotation: None,
            converted_source_binding: None,
            cover: crate::cover_source_scope::LoadedCoverIdentity::Unrotatable,
            auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
            cover_cache_stamp: Default::default(),
            tex,
            origin,
            from_edit_preview,
            rendered_at_px,
            source_coverage,
            source_dims,
            layout_dims,
            display_basis,
        }
    }

    /// The selected area of the texture, resolved at paint time from the current angle.
    /// Ordinary/manual thumbnails keep their existing sampler geometry.
    pub(crate) fn tile_view_for_texture(
        &self,
        tex: &egui::TextureHandle,
        angle: crate::rotation_db::Rotation,
    ) -> crate::cover_auto_material::AutoCropView {
        let [width, height] = tex.resolution();
        let raster_dims = (width as u32, height as u32);
        if let Self::Loaded {
            auto_material: material @ crate::cover_auto_material::AutoMaterial::Automatic(_),
            source_dims,
            layout_dims,
            ..
        } = self
        {
            // The full raster can be rounded by DCT scaling / PDF rendering.
            // Automatic geometry follows the source/page-box coordinates used
            // by the detector; texture resolution only governs pixel quality.
            return crate::cover_auto_material::auto_crop_view(
                source_dims.unwrap_or(raster_dims),
                *layout_dims,
                *material,
                angle,
            );
        }
        crate::cover_auto_material::auto_crop_view(
            raster_dims,
            None,
            crate::cover_auto_material::AutoMaterial::NotAutomatic,
            angle,
        )
    }

    /// Accepted ordinary thumbnail facts. A sampler represents itself in Single,
    /// the forthcoming GPU raster in Spread, and source layout in Continuous.
    pub(crate) fn raster_thumbnail_display_basis(
        sampler: [usize; 2],
        coverage: crate::source_coverage::SourceCoverage,
        source_dims: Option<(u32, u32)>,
    ) -> crate::material_display_basis::MaterialDisplayBasis {
        use crate::material_display_basis::{
            MaterialBasisUnavailable as U, MaterialDisplayBasis as B, MaterialDisplayView as V,
            MaterialLegacyBasis as L,
        };
        // Legacy coverage permission remains dynamic. The sampler facts must
        // survive accepting an old row while crop currently makes it invisible.
        let coverage = match coverage {
            crate::source_coverage::SourceCoverage::Unknown => {
                crate::source_coverage::SourceCoverage::FullSource
            }
            coverage => coverage,
        };
        if sampler[0] == 0 || sampler[1] == 0 || source_dims.is_some_and(|(w, h)| w == 0 || h == 0)
        {
            return B::unavailable(U::InvalidDimensions);
        }
        let sampled = B::from_sampler(sampler, coverage);
        let coordinate = coverage.coordinate_dims().or_else(|| {
            source_dims
                .filter(|(w, h)| *w > 0 && *h > 0)
                .map(|(w, h)| crate::page_dims::CanonicalPageDimensions::new(w, h))
        });
        let Some(coordinate) = coordinate else {
            // A valid legacy whole-source row can lack source dimensions. Its
            // selected sampler was displayable in every fit mode; accept that
            // explicit stand-in contract now, without inventing source pixels
            // or looking the dimensions up again at paint time.
            return B::new(
                sampled.legacy(V::Single),
                sampled.legacy(V::Spread),
                L::SourceLayout {
                    basis: crate::fullscreen_specified_scale::LegacySourceLayoutBasis {
                        layout_size: egui::vec2(sampler[0] as f32, sampler[1] as f32),
                        reference_size: egui::vec2(sampler[0] as f32, sampler[1] as f32),
                    },
                },
                sampled.specified(),
            );
        };
        let (w, h) = coordinate.as_tuple();
        let layout_size = egui::vec2(w as f32, h as f32);
        let raster = coverage
            .uncropped_raster_dimensions()
            .unwrap_or_else(|| crate::canonical_image_loader::gpu_raster_dimensions(coordinate));
        let spread = L::Raster {
            layout_size: raster.as_vec2(),
            original: raster,
        };
        let specified = if coverage.is_partial() {
            crate::fullscreen_specified_scale::FullscreenFitBasis::new(
                layout_size,
                raster.as_vec2(),
            )
        } else {
            crate::fullscreen_specified_scale::FullscreenFitBasis::new(
                raster.as_vec2(),
                raster.as_vec2(),
            )
        }
        .ok_or(U::InvalidDimensions);
        B::new(
            sampled.legacy(V::Single),
            spread,
            L::SourceLayout {
                basis: crate::fullscreen_specified_scale::LegacySourceLayoutBasis {
                    layout_size,
                    reference_size: layout_size,
                },
            },
            specified,
        )
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Loaded { .. } | Self::NoArt | Self::Failed)
    }
    #[cfg(test)]
    pub fn has_pixels(&self) -> bool {
        matches!(self, Self::Loaded { .. })
    }
}

/// グリッド上段のフォルダ系ブロック (Folder / ZipFile / PdfFile / ConvertibleArchive 等)
/// を `SortOrder` に従って並べ替える。`folder_metas` は同インデックスの
/// `Some((mtime_secs, size))` (取得失敗時 `None`)。
///
/// `App::load_folder_inner` から呼ばれる本番経路。テストからも公開 API として直接呼んで
/// 「フォルダ系も sort_order に従う」「同 mtime は名前で安定」等の不変条件を検証する。
pub fn sort_folder_block(
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
    sort: crate::settings::SortOrder,
) {
    debug_assert!(
        !sort.is_size(),
        "size list sort requires aligned ListingSortMetadata"
    );
    let mut listing_metas = folders
        .iter()
        .zip(folder_metas.iter())
        .map(|(item, meta)| {
            listing_sort_metadata_for_item(
                item,
                crate::settings::ListingSortMetadata::new(
                    meta.map(|(mtime, _)| mtime).unwrap_or(0),
                    None,
                ),
            )
        })
        .collect();
    sort_folder_block_with_metadata(folders, folder_metas, &mut listing_metas, sort, 0);
}

/// `sort_folder_block` のtyped正本。producerが渡したsize availabilityをitem kindで
/// さらに狭めるが、display metadataの0やitem variantからKnownへ推測しない。
pub(crate) fn sort_folder_block_with_metadata(
    folders: &mut Vec<GridItem>,
    folder_metas: &mut Vec<Option<(i64, i64)>>,
    listing_metas: &mut Vec<crate::settings::ListingSortMetadata>,
    sort: crate::settings::SortOrder,
    listing_shuffle_seed: u64,
) {
    // pub fn の契約違反 (folders と folder_metas の長さ不一致) は release でも止める。
    // zip は短い方に合わせるので silently drop されると並びが壊れる。
    assert_eq!(folders.len(), folder_metas.len());
    assert_eq!(folders.len(), listing_metas.len());
    let mut paired: Vec<_> = folders
        .drain(..)
        .zip(folder_metas.drain(..))
        .zip(listing_metas.drain(..))
        .map(|((item, meta), listing_meta)| {
            let request = crate::rating_sort::ListingOrderRequest::from_sort(
                sort,
                Default::default(),
                listing_shuffle_seed,
            );
            let key = match item.drag_source_path() {
                Some(path) => request.row_key(&item.name(), path),
                // Synthetic rows retain a path identity even when Shell dragging is unsupported.
                None if sort == crate::settings::SortOrder::Shuffle => {
                    request.row_key(&item.name(), Path::new(&item.display_path()))
                }
                None => sort.row_key_without_shuffle(&item.name()),
            };
            let listing_meta = listing_sort_metadata_for_item(&item, listing_meta);
            (item, meta, listing_meta, key)
        })
        .collect();
    paired.sort_by(|(a, _, ma, ak), (b, _, mb, bk)| {
        sort.compare_listing_keys(ak, *ma, bk, *mb).then_with(|| {
            if sort == crate::settings::SortOrder::Shuffle {
                a.display_path().cmp(&b.display_path())
            } else {
                std::cmp::Ordering::Equal
            }
        })
    });
    for (f, m, listing_meta, _) in paired {
        folders.push(f);
        folder_metas.push(m);
        listing_metas.push(listing_meta);
    }
}

/// producer由来のtyped metadataを `GridItem` の実体性で狭める。
/// None→Someへの昇格は行わない。
pub(crate) fn listing_sort_metadata_for_item(
    item: &GridItem,
    mut metadata: crate::settings::ListingSortMetadata,
) -> crate::settings::ListingSortMetadata {
    if !matches!(
        item,
        GridItem::Image(_)
            | GridItem::Video(_)
            | GridItem::Audio(_)
            | GridItem::ZipFile(_)
            | GridItem::PdfFile(_)
            | GridItem::ConvertibleArchive { .. }
    ) {
        metadata.file_size = None;
    }
    metadata
}

/// 設定された 4 行のカテゴリ割り当てで items と同位置メタデータを並べ直す。
///
/// 各行は [`sort_folder_block`] で同じ `SortOrder` を適用する。`sort == None` は
/// 呼び出し側が既に作った行内順序を安定保持する集約ビュー用。空行は出力を持たないため
/// 自動的に読み飛ばされる。
///
/// **カテゴリ間の順序は保たれない**。行内は安定でも 4 行へ分配して連結するので、
/// 「時刻で一列に並べる」ことを要求するビューへこれを通してはならない
/// ([`materialize_view_rows`] の `arrange` を参照)。
pub fn arrange_grid_items(
    items: &mut Vec<GridItem>,
    image_metas: &mut Vec<Option<(i64, i64)>>,
    display_order: &crate::settings::GridDisplayOrder,
    sort: Option<crate::settings::SortOrder>,
) {
    debug_assert!(
        !sort.is_some_and(crate::settings::SortOrder::is_size),
        "size list sort requires aligned ListingSortMetadata"
    );
    let mut listing_metas = items
        .iter()
        .zip(image_metas.iter())
        .map(|(item, meta)| {
            listing_sort_metadata_for_item(
                item,
                crate::settings::ListingSortMetadata::new(
                    meta.map(|(mtime, _)| mtime).unwrap_or(0),
                    None,
                ),
            )
        })
        .collect();
    arrange_grid_items_with_sort_metadata(
        items,
        image_metas,
        &mut listing_metas,
        display_order,
        sort,
        0,
    );
}

pub(crate) fn arrange_grid_items_with_sort_metadata(
    items: &mut Vec<GridItem>,
    image_metas: &mut Vec<Option<(i64, i64)>>,
    listing_metas: &mut Vec<crate::settings::ListingSortMetadata>,
    display_order: &crate::settings::GridDisplayOrder,
    sort: Option<crate::settings::SortOrder>,
    listing_shuffle_seed: u64,
) {
    assert_eq!(items.len(), image_metas.len());
    assert_eq!(items.len(), listing_metas.len());
    let display_order = display_order.normalized();
    let mut row_items: [Vec<GridItem>; 4] = std::array::from_fn(|_| Vec::new());
    let mut row_metas: [Vec<Option<(i64, i64)>>; 4] = std::array::from_fn(|_| Vec::new());
    let mut row_listing_metas: [Vec<crate::settings::ListingSortMetadata>; 4] =
        std::array::from_fn(|_| Vec::new());
    let mut other_items = Vec::new();
    let mut other_metas = Vec::new();
    let mut other_listing_metas = Vec::new();

    for ((item, meta), listing_meta) in items
        .drain(..)
        .zip(image_metas.drain(..))
        .zip(listing_metas.drain(..))
    {
        let listing_meta = listing_sort_metadata_for_item(&item, listing_meta);
        if let Some(kind) = display_kind(&item) {
            let row = display_order.row_for(kind);
            row_items[row].push(item);
            row_metas[row].push(meta);
            row_listing_metas[row].push(listing_meta);
        } else {
            other_items.push(item);
            other_metas.push(meta);
            other_listing_metas.push(listing_meta);
        }
    }

    for row in 0..4 {
        if let Some(sort) = sort {
            sort_folder_block_with_metadata(
                &mut row_items[row],
                &mut row_metas[row],
                &mut row_listing_metas[row],
                sort,
                listing_shuffle_seed,
            );
        }
        items.append(&mut row_items[row]);
        image_metas.append(&mut row_metas[row]);
        listing_metas.append(&mut row_listing_metas[row]);
    }
    // §1.6 の 4 カテゴリ外にある検索専用/レガシー疑似セルは、欠落させず末尾へ保つ。
    items.append(&mut other_items);
    image_metas.append(&mut other_metas);
    listing_metas.append(&mut other_listing_metas);
}

/// Rating keys travel with rows through the display-row permutation. An
/// unsupported row is distinct from a confirmed zero-star row.
pub(crate) fn arrange_grid_items_with_rating_keys(
    items: &mut Vec<GridItem>,
    image_metas: &mut Vec<Option<(i64, i64)>>,
    listing_metas: &mut Vec<crate::settings::ListingSortMetadata>,
    rating_keys: &mut Vec<crate::rating_sort::RatingSortKey>,
    display_order: &crate::settings::GridDisplayOrder,
    spec: crate::rating_sort::RatingSortSpec,
) {
    assert_eq!(items.len(), image_metas.len());
    assert_eq!(items.len(), listing_metas.len());
    assert_eq!(items.len(), rating_keys.len());
    let display_order = display_order.normalized();
    let mut rows: [Vec<_>; 5] = std::array::from_fn(|_| Vec::new());
    for (((item, meta), listing_meta), rating_key) in items
        .drain(..)
        .zip(image_metas.drain(..))
        .zip(listing_metas.drain(..))
        .zip(rating_keys.drain(..))
    {
        let row = display_kind(&item)
            .map(|kind| display_order.row_for(kind))
            .unwrap_or(4);
        let name = crate::settings::SortOrder::FileName.name_key(&item.name());
        rows[row].push((item, meta, listing_meta, rating_key, name));
    }
    for row in &mut rows[..4] {
        row.sort_by(|a, b| spec.compare(a.3, &a.4, b.3, &b.4));
    }
    for row in rows {
        for (item, meta, listing_meta, rating_key, _) in row {
            items.push(item);
            image_metas.push(meta);
            listing_metas.push(listing_sort_metadata_for_item(
                items.last().unwrap(),
                listing_meta,
            ));
            rating_keys.push(rating_key);
        }
    }
}

/// ソート済みのビュー行から grid の items と同位置メタデータを作る。
///
/// `arrange` が真のときだけ [`arrange_grid_items`] を通し、行の並びも再配置結果へ
/// 合わせ直す。偽のときは行順がそのまま表示順になる。時刻ソートのように「一列に並べる」
/// ことが要求そのものであるビューは偽を渡す (docs/next-release-backlog.md §1.142)。
///
/// レーティング一覧とブックマーク一覧が同じ形をしているため、行を items へ落とす手順と
/// 再配置後の対応付け規約はここが唯一の所有者。
pub fn materialize_view_rows<R>(
    rows: &mut Vec<R>,
    display_order: &crate::settings::GridDisplayOrder,
    arrange: bool,
    item_of: impl Fn(&R) -> &GridItem,
    meta_of: impl Fn(&R) -> Option<(i64, i64)>,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    let mut items: Vec<GridItem> = rows.iter().map(|row| item_of(row).clone()).collect();
    let mut image_metas: Vec<Option<(i64, i64)>> = rows.iter().map(|row| meta_of(row)).collect();
    if !arrange {
        return (items, image_metas);
    }
    arrange_grid_items(&mut items, &mut image_metas, display_order, None);
    // 再配置で並びが変わったので、行も同じ順序へ合わせ直す。`perf_key` は重複し得る
    // (同一 ZIP 内の別ページなど) ので、key ごとの FIFO で 1 対 1 に対応付ける。
    let mut rows_by_key: std::collections::HashMap<String, std::collections::VecDeque<R>> =
        std::collections::HashMap::new();
    for row in rows.drain(..) {
        rows_by_key
            .entry(item_of(&row).perf_key())
            .or_default()
            .push_back(row);
    }
    *rows = items
        .iter()
        .map(|item| {
            rows_by_key
                .get_mut(&item.perf_key())
                .and_then(std::collections::VecDeque::pop_front)
                .expect("arranged grid item must retain its source row")
        })
        .collect();
    (items, image_metas)
}

pub(crate) fn display_kind(item: &GridItem) -> Option<crate::settings::GridItemDisplayKind> {
    use crate::settings::GridItemDisplayKind;
    match item {
        GridItem::Folder(_) => Some(GridItemDisplayKind::Folder),
        GridItem::ZipFile(_)
        | GridItem::PdfFile(_)
        | GridItem::ConvertibleArchive { .. }
        | GridItem::ZipDir { .. } => Some(GridItemDisplayKind::Archive),
        GridItem::Image(_)
        | GridItem::ZipImage { .. }
        | GridItem::PdfPage { .. }
        | GridItem::Stack { .. } => Some(GridItemDisplayKind::Image),
        GridItem::Video(_) | GridItem::Audio(_) => Some(GridItemDisplayKind::VideoAudio),
        GridItem::SearchContainer { .. } | GridItem::CollectionPlaceholder { .. } => None,
    }
}

/// 一覧でチェック選択できる項目か。フォルダの許可だけを一覧の所有者から受け取る。
pub(crate) fn grid_item_checkable(item: &GridItem, folders_allowed: bool) -> bool {
    item.is_checkable() || (folders_allowed && matches!(item, GridItem::Folder(_)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn shuffle_sort_ranks_synthetic_stacks_by_display_path() {
        let mut items = vec![
            GridItem::Stack {
                key: "group-b".into(),
                representative: "c:/b/image.jpg".into(),
                count: 2,
            },
            GridItem::Stack {
                key: "group-a".into(),
                representative: "c:/a/image.jpg".into(),
                count: 2,
            },
            GridItem::Image("c:/plain.jpg".into()),
        ];
        let mut expected = items.clone();
        expected.sort_by_key(|item| {
            crate::slideshow_shuffle::path_rank(
                67,
                &crate::adjustment_db::normalize_path(Path::new(&item.display_path())),
            )
        });
        let mut metadata = vec![None; items.len()];
        let mut sort_metadata =
            vec![crate::settings::ListingSortMetadata::new(0, None); items.len()];
        sort_folder_block_with_metadata(
            &mut items,
            &mut metadata,
            &mut sort_metadata,
            crate::settings::SortOrder::Shuffle,
            67,
        );
        assert_eq!(items, expected);
    }

    #[test]
    fn shuffle_grid_rows_rank_folders_and_books_with_aligned_metadata() {
        let mut items = vec![
            GridItem::Folder("c:/folders/z".into()),
            GridItem::ZipFile("c:/books/b.zip".into()),
            GridItem::Folder("c:/folders/a".into()),
            GridItem::PdfFile("c:/books/a.pdf".into()),
        ];
        let original = items.clone();
        let mut metadata: Vec<_> = (0..4).map(|i| Some((i, i))).collect();
        let mut sort_metadata: Vec<_> = (0..4)
            .map(|i| crate::settings::ListingSortMetadata::new(i, Some(i)))
            .collect();
        let display = crate::settings::GridDisplayOrder::default();
        arrange_grid_items_with_sort_metadata(
            &mut items,
            &mut metadata,
            &mut sort_metadata,
            &display,
            Some(crate::settings::SortOrder::Shuffle),
            41,
        );
        let mut expected: Vec<_> = (0..4).collect();
        expected.sort_by_key(|&i| {
            (
                display.row_for(display_kind(&original[i]).unwrap()),
                crate::slideshow_shuffle::path_rank(
                    41,
                    &crate::adjustment_db::normalize_path(original[i].drag_source_path().unwrap()),
                ),
            )
        });
        assert_eq!(
            items
                .iter()
                .map(|item| item.display_path())
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|&i| original[i].display_path())
                .collect::<Vec<_>>()
        );
        for (position, &index) in expected.iter().enumerate() {
            assert_eq!(metadata[position], Some((index as i64, index as i64)));
            assert_eq!(sort_metadata[position].mtime, index as i64);
        }
    }

    // §1.898: 実ドライブのルートは判定だけに渡す。本物の Shell を実パスに呼ばせない。
    // 実行経路のテストは一時フォルダ内の偽パスと差し替えを使う。
    use super::*;

    #[cfg(windows)]
    #[test]
    fn structural_file_operation_path_refusal_volume_roots_and_ordinary_paths() {
        for path in [
            r"C:\",
            r"C:",
            r"\\?\C:\",
            r"\\server\share",
            r"\\server\share\",
            r"\\?\UNC\server\share\",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\",
            r"X:\",
            r"C:\photos\..",
            r"\\server\share\dir\..",
            r"C:\..\..",
        ] {
            assert_eq!(
                structural_file_operation_path_refusal(Path::new(path)),
                Some(FileOperationRefusal::VolumeRoot),
                "{path}"
            );
            let item = GridItem::Folder(path.into());
            assert_eq!(
                item.structural_file_operation_refusal(),
                Some(FileOperationRefusal::VolumeRoot)
            );
            assert!(item.drag_source_path().is_some(), "copy retains {path}");
        }
        for path in [
            r"C:\foo",
            r"C:\foo\..\bar",
            r"\\server\share\dir",
            r"C:\foo.jpg",
            r"C:\mnt\vol",
            r"\\?\C:\foo\..",
        ] {
            assert_eq!(
                structural_file_operation_path_refusal(Path::new(path)),
                None,
                "{path}"
            );
        }
        assert_eq!(
            GridItem::PdfPage {
                pdf_path: "book.pdf".into(),
                page_num: 0,
                content_type: None,
            }
            .structural_file_operation_refusal(),
            Some(FileOperationRefusal::VirtualPage)
        );
    }

    #[cfg(windows)]
    #[test]
    fn drive_root_898_relative_paths_are_not_volume_roots() {
        // 911284580 は . と foo\.. を空に正規化し、VolumeRoot と誤判定する。
        for path in ["", ".", r"foo\..", "foo"] {
            assert_eq!(
                structural_file_operation_path_refusal(Path::new(path)),
                None,
                "{path}"
            );
            assert_eq!(
                GridItem::Folder(path.into()).structural_file_operation_refusal(),
                None
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn structural_file_operation_path_refusal_synthetic_normalizes_both_sides() {
        let _guard = crate::data_dir::TestDataDirGuard::new();
        for (data_dir, equivalent) in [(r".\data", r"data"), (r"C:\x\..\data", r"C:\data")] {
            crate::data_dir::set_test_override(Some(data_dir.into()));
            for name in [
                "__drive_list__",
                "__search_results__",
                "__reading_history__",
                "__bookmarks__",
                "__rating_view__",
                "__subfolder_expansion__",
                r"__smart_folder__\01234567-89ab-cdef-0123-456789abcdef",
            ] {
                for base in [data_dir, equivalent] {
                    let path = Path::new(base).join(name);
                    for spelling in [
                        path.clone(),
                        PathBuf::from(format!("{}\\", path.display())),
                        PathBuf::from(path.to_string_lossy().to_uppercase().replace('\\', "/")),
                        Path::new(base).join("child").join("..").join(name),
                    ] {
                        assert_eq!(
                            structural_file_operation_path_refusal(&spelling),
                            Some(FileOperationRefusal::VirtualLocation),
                            "data_dir={data_dir}, path={spelling:?}"
                        );
                    }
                }
            }
            assert_eq!(
                structural_file_operation_path_refusal(&Path::new(equivalent).join("ordinary")),
                None
            );
        }
    }

    #[test]
    fn folder_name() {
        let item = GridItem::Folder(PathBuf::from(r"C:\foo\bar"));
        assert_eq!(item.name(), "bar");
    }

    #[test]
    fn image_name() {
        let item = GridItem::Image(PathBuf::from(r"D:\photos\sunset.jpg"));
        assert_eq!(item.name(), "sunset.jpg");
    }

    #[test]
    fn stack_followup_1045_scoped_name_is_prefix_and_keeps_identity() {
        let path = PathBuf::from(r"C:\root\a\p_1.jpg");
        let key = crate::filename_stack::parent_scoped_key_for_path(&path, "p");
        let item = GridItem::Stack {
            key: key.clone(),
            representative: path.clone(),
            count: 2,
        };
        assert_eq!(item.name(), "p");
        assert!(!item.name().chars().any(char::is_control));
        assert!(matches!(&item, GridItem::Stack { key: actual, .. } if actual == &key));
        assert_eq!(item.display_path(), path.display().to_string());
    }

    #[test]
    fn stack_followup_1045_normal_stack_name_is_unchanged() {
        let item = GridItem::Stack {
            key: "p".into(),
            representative: PathBuf::from(r"C:\root\p_1.jpg"),
            count: 2,
        };
        assert_eq!(item.name(), "p");
    }

    #[test]
    fn drive_root_name_uses_drive_label() {
        let item = GridItem::Folder(PathBuf::from(r"c:\"));
        assert_eq!(item.name(), "C:");
    }

    #[test]
    fn video_name() {
        let item = GridItem::Video(PathBuf::from(r"E:\videos\clip.mp4"));
        assert_eq!(item.name(), "clip.mp4");
    }

    #[test]
    fn audio_name() {
        let item = GridItem::Audio(PathBuf::from(r"E:\music\track.mp3"));
        assert_eq!(item.name(), "track.mp3");
    }

    #[test]
    fn audio_behaves_like_video_leaf() {
        // 音声は grid_item の helper では Video と同じ扱い: 実ファイル・レーティング可・
        // ページ補正データなし・コンテナでない。
        let item = GridItem::Audio(PathBuf::from(r"E:\music\track.flac"));
        assert!(item.is_rating_leaf());
        assert!(item.accepts_rating());
        assert!(!item.has_page_data());
        assert!(!item.is_container_ratable());
        assert!(item.is_heavy_io());
        assert!(item.is_checkable());
        assert!(item.file_operation_path().is_some());
        assert!(item.drag_source_path().is_some());
        assert!(item.container_path().is_none());
        assert_eq!(item.perf_key(), r"E:\music\track.flac");
    }

    #[test]
    fn zip_image_name() {
        let item = GridItem::ZipImage {
            zip_path: PathBuf::from(r"C:\archive.zip"),
            entry_name: "chapter1/page01.jpg".to_string(),
        };
        assert_eq!(item.name(), "page01.jpg");
    }

    fn zipdir(prefix: &str, is_archive: bool) -> GridItem {
        GridItem::ZipDir {
            zip_path: PathBuf::from(r"C:\books\vol.zip"),
            dir_prefix: prefix.to_string(),
            is_archive,
            representative: None,
        }
    }

    #[test]
    fn zipdir_display_name_helper() {
        assert_eq!(zipdir_display_name("chapters/ch01.zip/"), "ch01.zip");
        assert_eq!(zipdir_display_name("chapters/"), "chapters");
        assert_eq!(zipdir_display_name("a/b/c/"), "c");
        // 末尾 '/' なしでも動く
        assert_eq!(zipdir_display_name("chapters/ch01.zip"), "ch01.zip");
        assert_eq!(zipdir_display_name(""), "");
    }

    #[test]
    fn zipdir_name_is_last_segment() {
        assert_eq!(zipdir(r"chapters/ch01.zip/", true).name(), "ch01.zip");
        assert_eq!(zipdir(r"chapters/", false).name(), "chapters");
    }

    #[test]
    fn zipdir_display_path_and_perf_key() {
        let item = zipdir("chapters/ch01.zip/", true);
        assert_eq!(item.display_path(), r"C:\books\vol.zip:chapters/ch01.zip/");
        assert_eq!(
            item.perf_key(),
            r"zipdir::C:\books\vol.zip#chapters/ch01.zip/"
        );
    }

    #[test]
    fn zipdir_is_virtual_non_actionable_container() {
        let item = zipdir("chapters/ch01.zip/", true);
        // 仮想コンテナ: 実パス系 helper は全て None / false。
        assert!(item.container_path().is_none());
        assert!(item.file_operation_path().is_none());
        assert!(item.drag_source_path().is_none());
        assert!(!item.is_checkable());
        assert!(!item.has_page_data());
        assert!(!item.is_rating_leaf());
        // コンテナレーティングは対象 (実機フィードバック: 本にも★を付けたい)。
        // キーは実パスではなく合成パス (App::rating_path_key の ZipDir arm)。
        assert!(item.is_container_ratable());
        assert!(item.accepts_rating());
        // サムネ代表解決で ZIP 列挙が走ることがあるため、通常画像/PDF の
        // regular queue を塞がないよう heavy I/O queue に振る。
        assert!(item.is_heavy_io());
    }

    #[test]
    fn convertible_archive_is_ratable_container() {
        let item = GridItem::ConvertibleArchive {
            path: PathBuf::from(r"C:\books\a.rar"),
            format: crate::archive_converter::ArchiveFormat::Rar,
        };

        assert!(item.is_container_ratable());
        assert!(item.accepts_rating());
        assert!(!item.is_rating_leaf());
    }

    #[test]
    fn zipdir_cache_key_is_prefixed() {
        assert_eq!(
            zipdir_cache_key("chapters/ch01.zip/"),
            "zipdir:chapters/ch01.zip/"
        );
    }

    #[test]
    fn name_root_path() {
        // ルートパスの場合もドライブ名を一覧表示名として使う。
        let item = GridItem::Folder(PathBuf::from(r"C:\"));
        assert_eq!(item.name(), "C:");
    }

    #[test]
    fn checkable_includes_real_files_except_folders() {
        // 種類だけの判定ではフォルダを含めず、一覧の許可を共通判定へ渡す。
        assert!(!GridItem::Folder(PathBuf::from(r"C:\books")).is_checkable());
        let folder = GridItem::Folder(PathBuf::from(r"C:\books"));
        assert!(grid_item_checkable(&folder, true));
        assert!(!grid_item_checkable(&folder, false));
        assert!(GridItem::Image(PathBuf::from(r"C:\books\a.jpg")).is_checkable());
        assert!(GridItem::Video(PathBuf::from(r"C:\books\a.mp4")).is_checkable());
        assert!(GridItem::ZipFile(PathBuf::from(r"C:\books\a.zip")).is_checkable());
        assert!(GridItem::PdfFile(PathBuf::from(r"C:\books\a.pdf")).is_checkable());
        assert!(
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\books\a.7z"),
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            }
            .is_checkable()
        );
        assert!(
            GridItem::ZipImage {
                zip_path: PathBuf::from(r"C:\books\a.zip"),
                entry_name: "p001.jpg".to_owned(),
            }
            .is_checkable()
        );
        assert!(
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"C:\books\a.pdf"),
                page_num: 0,
                content_type: None,
            }
            .is_checkable()
        );
        assert!(
            !GridItem::SearchContainer {
                path: PathBuf::from(r"C:\books"),
                kind: SearchContainerKind::Folder,
                hit_count: 3,
                representative: None,
            }
            .is_checkable()
        );
    }

    #[test]
    fn file_operation_path_is_only_for_movable_files() {
        // フォルダの Shell 操作は単一・複数選択とも drag_source_path で扱う。
        assert!(
            GridItem::Folder(PathBuf::from(r"C:\books"))
                .file_operation_path()
                .is_none()
        );
        assert!(
            GridItem::ZipImage {
                zip_path: PathBuf::from(r"C:\books\a.zip"),
                entry_name: "p001.jpg".to_owned(),
            }
            .file_operation_path()
            .is_none()
        );
        assert!(
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"C:\books\a.pdf"),
                page_num: 0,
                content_type: None,
            }
            .file_operation_path()
            .is_none()
        );

        let zip = GridItem::ZipFile(PathBuf::from(r"C:\books\a.zip"));
        assert_eq!(
            zip.file_operation_path()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some("a.zip")
        );
        let pdf = GridItem::PdfFile(PathBuf::from(r"C:\books\a.pdf"));
        assert_eq!(
            pdf.file_operation_path()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some("a.pdf")
        );
    }

    #[test]
    fn drag_source_path_includes_folders_and_real_files() {
        // 実フォルダ / 実ファイルは Some。
        assert!(
            GridItem::Folder(PathBuf::from(r"C:\books"))
                .drag_source_path()
                .is_some()
        );
        assert!(
            GridItem::Image(PathBuf::from(r"C:\books\a.jpg"))
                .drag_source_path()
                .is_some()
        );
        assert!(
            GridItem::Video(PathBuf::from(r"C:\books\a.mp4"))
                .drag_source_path()
                .is_some()
        );
        assert!(
            GridItem::ZipFile(PathBuf::from(r"C:\books\a.zip"))
                .drag_source_path()
                .is_some()
        );
        assert!(
            GridItem::PdfFile(PathBuf::from(r"C:\books\a.pdf"))
                .drag_source_path()
                .is_some()
        );
        assert!(
            GridItem::ConvertibleArchive {
                path: PathBuf::from(r"C:\books\a.7z"),
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            }
            .drag_source_path()
            .is_some()
        );
    }

    #[test]
    fn drag_source_path_excludes_virtual_and_pseudo_items() {
        // 仮想フォルダ内 / 擬似アイテム / 検索集約コンテナは None。
        assert!(
            GridItem::ZipImage {
                zip_path: PathBuf::from(r"C:\books\a.zip"),
                entry_name: "p001.jpg".to_owned(),
            }
            .drag_source_path()
            .is_none()
        );
        assert!(
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"C:\books\a.pdf"),
                page_num: 0,
                content_type: None,
            }
            .drag_source_path()
            .is_none()
        );
        // SearchContainer は path を持つが初版スコープ外 (docs §2)。
        assert!(
            GridItem::SearchContainer {
                path: PathBuf::from(r"C:\books"),
                kind: SearchContainerKind::Folder,
                hit_count: 3,
                representative: None,
            }
            .drag_source_path()
            .is_none()
        );
    }

    fn arranged_names(
        mut items: Vec<GridItem>,
        order: crate::settings::GridDisplayOrder,
    ) -> Vec<String> {
        let mut metas = vec![Some((0, 0)); items.len()];
        arrange_grid_items(
            &mut items,
            &mut metas,
            &order,
            Some(crate::settings::SortOrder::FileName),
        );
        items.iter().map(|item| item.name().into_owned()).collect()
    }

    fn mixed_outer_items() -> Vec<GridItem> {
        vec![
            GridItem::Image(PathBuf::from(r"C:\grid\z.jpg")),
            GridItem::Folder(PathBuf::from(r"C:\grid\b-folder")),
            GridItem::Video(PathBuf::from(r"C:\grid\c.mp4")),
            GridItem::ZipFile(PathBuf::from(r"C:\grid\a.zip")),
        ]
    }

    #[test]
    fn arrange_default_reproduces_container_then_media_blocks() {
        assert_eq!(
            arranged_names(
                mixed_outer_items(),
                crate::settings::GridDisplayOrder::default()
            ),
            ["a.zip", "b-folder", "c.mp4", "z.jpg"]
        );
    }

    #[test]
    fn arrange_supports_folder_first_and_folder_last() {
        use crate::settings::GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        let folder_first = crate::settings::GridDisplayOrder::from_rows([
            vec![Folder],
            vec![Archive, Image, VideoAudio],
            vec![],
            vec![],
        ]);
        let folder_last = crate::settings::GridDisplayOrder::from_rows([
            vec![Archive, Image, VideoAudio],
            vec![],
            vec![],
            vec![Folder],
        ]);
        assert_eq!(
            arranged_names(mixed_outer_items(), folder_first),
            ["b-folder", "a.zip", "c.mp4", "z.jpg"]
        );
        assert_eq!(
            arranged_names(mixed_outer_items(), folder_last),
            ["a.zip", "c.mp4", "z.jpg", "b-folder"]
        );
    }

    #[test]
    fn arrange_merges_archives_into_media_row() {
        use crate::settings::GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        let order = crate::settings::GridDisplayOrder::from_rows([
            vec![Folder],
            vec![Archive, Image, VideoAudio],
            vec![],
            vec![],
        ]);
        assert_eq!(
            arranged_names(
                vec![
                    GridItem::Image(PathBuf::from(r"C:\grid\a.jpg")),
                    GridItem::ZipFile(PathBuf::from(r"C:\grid\b.zip")),
                    GridItem::Video(PathBuf::from(r"C:\grid\c.mp4")),
                ],
                order,
            ),
            ["a.jpg", "b.zip", "c.mp4"]
        );
    }

    #[test]
    fn arrange_skips_empty_rows() {
        use crate::settings::GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        let order = crate::settings::GridDisplayOrder::from_rows([
            vec![],
            vec![Image],
            vec![],
            vec![Folder, Archive, VideoAudio],
        ]);
        assert_eq!(
            arranged_names(mixed_outer_items(), order),
            ["z.jpg", "a.zip", "b-folder", "c.mp4"]
        );
    }

    #[test]
    fn page_sort_883_arrange_compares_only_within_assigned_rows() {
        use crate::settings::{
            GridDisplayOrder, GridItemDisplayKind, ListingPageCount, ListingSortMetadata, SortOrder,
        };
        let input = vec![
            GridItem::Folder(PathBuf::from(r"C:\grid\ordinary")),
            GridItem::ZipFile(PathBuf::from(r"C:\grid\large.zip")),
            GridItem::Folder(PathBuf::from(r"C:\grid\photos")),
            GridItem::PdfFile(PathBuf::from(r"C:\grid\small.pdf")),
            GridItem::Video(PathBuf::from(r"C:\grid\a.mp4")),
            GridItem::Image(PathBuf::from(r"C:\grid\b.jpg")),
        ];
        let counts = [
            ListingPageCount::Unavailable,
            ListingPageCount::Known(20),
            ListingPageCount::Known(10),
            ListingPageCount::Known(10),
            ListingPageCount::Missing,
            ListingPageCount::Missing,
        ];
        for sort in [SortOrder::PageCountAsc, SortOrder::PageCountDesc] {
            let mut items = input.clone();
            let mut display = vec![Some((7, 0)); items.len()];
            let mut sort_metas: Vec<_> = counts
                .into_iter()
                .map(|page_count| ListingSortMetadata {
                    page_count,
                    ..ListingSortMetadata::new(7, None)
                })
                .collect();
            arrange_grid_items_with_sort_metadata(
                &mut items,
                &mut display,
                &mut sort_metas,
                &GridDisplayOrder::default(),
                Some(sort),
                0,
            );
            let expected = if sort == SortOrder::PageCountAsc {
                [
                    "photos",
                    "small.pdf",
                    "large.zip",
                    "ordinary",
                    "a.mp4",
                    "b.jpg",
                ]
            } else {
                [
                    "large.zip",
                    "photos",
                    "small.pdf",
                    "ordinary",
                    "a.mp4",
                    "b.jpg",
                ]
            };
            assert_eq!(
                items
                    .iter()
                    .map(|item| item.name().into_owned())
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                sort_metas
                    .iter()
                    .filter(|meta| meta.page_count == ListingPageCount::Known(10))
                    .count(),
                2
            );

            // Move images to row zero and books to row three; global count ordering
            // must never cross the user's category assignment.
            let order = GridDisplayOrder::from_rows([
                vec![GridItemDisplayKind::Image],
                vec![GridItemDisplayKind::VideoAudio],
                vec![],
                vec![GridItemDisplayKind::Folder, GridItemDisplayKind::Archive],
            ]);
            arrange_grid_items_with_sort_metadata(
                &mut items,
                &mut display,
                &mut sort_metas,
                &order,
                Some(sort),
                0,
            );
            assert_eq!(items[0].name(), "b.jpg");
            assert_eq!(items[1].name(), "a.mp4");
            assert_eq!(items[5].name(), "ordinary");
        }
    }

    #[test]
    fn size_arrange_keeps_categories_and_narrows_virtual_sizes_to_unknown() {
        use crate::settings::GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        let mut items = vec![
            GridItem::Folder(PathBuf::from(r"C:\grid\folder")),
            GridItem::Video(PathBuf::from(r"C:\grid\ten.mp4")),
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"C:\grid\book.pdf"),
                page_num: 1,
                content_type: None,
            },
            GridItem::Image(PathBuf::from(r"C:\grid\zero.jpg")),
            GridItem::Stack {
                key: "stack".into(),
                representative: PathBuf::from(r"C:\grid\stack.jpg"),
                count: 2,
            },
        ];
        let mut display_metas = vec![Some((1, 0)); items.len()];
        // All producers claim a size here. The GridItem boundary must narrow Folder/PdfPage/Stack
        // to Unknown rather than re-inferring availability from the display tuple.
        let mut sort_metas = vec![
            crate::settings::ListingSortMetadata::new(1, Some(3)),
            crate::settings::ListingSortMetadata::new(1, Some(10)),
            crate::settings::ListingSortMetadata::new(1, Some(2)),
            crate::settings::ListingSortMetadata::new(1, Some(0)),
            crate::settings::ListingSortMetadata::new(1, Some(1)),
        ];
        let one_row = crate::settings::GridDisplayOrder::from_rows([
            vec![Folder, Archive, Image, VideoAudio],
            vec![],
            vec![],
            vec![],
        ]);
        arrange_grid_items_with_sort_metadata(
            &mut items,
            &mut display_metas,
            &mut sort_metas,
            &one_row,
            Some(crate::settings::SortOrder::SizeAsc),
            0,
        );
        assert_eq!(
            items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["zero.jpg", "ten.mp4", "folder", "Page 2", "stack"]
        );
        assert_eq!(
            sort_metas
                .iter()
                .map(|metadata| metadata.file_size)
                .collect::<Vec<_>>(),
            [Some(0), Some(10), None, None, None]
        );
    }
}
