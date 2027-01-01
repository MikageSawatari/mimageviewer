//! 更新後 初回起動の「重要な変更点」表示 (v2.0.0 で仕組み導入、docs/version-highlights-plan.md)。
//!
//! `update_check` (更新前・ネットワーク・全文 changelog) とは別物で、こちらは
//! **更新後・オフライン (exe 埋め込み)・操作や既定の変更を中心とした主要部分だけ**を、
//! 更新後の初回起動で 1 画面表示する。インストーラ / ポータブルで黙って更新した
//! ユーザーにも確実に届く。
//!
//! 設計の肝は **選択ロジックを純関数 [`highlights_to_show`] に集約して unit test で
//! 網羅**し、実機テストを最小化すること (バージョンまたぎは実機で再現しにくいため)。

/// 1 項目 (短文)。`title` は見出し、`body` は本文。内部用語は出さない。
#[derive(Clone, Copy, Debug)]
pub struct HighlightItem {
    pub title: &'static str,
    pub body: &'static str,
}

/// 1 バージョンぶんの変更点。`must_read` = 操作・既定の変更 (必読)、
/// `highlights` = 主な新機能 (任意)。
#[derive(Clone, Copy, Debug)]
pub struct VersionHighlights {
    pub version: &'static str,
    pub must_read: &'static [HighlightItem],
    pub highlights: &'static [HighlightItem],
}

/// 一覧のクリック選択をエクスプローラー方式へ切り替える告知エントリの版。
/// テーブルと移行判定が別々の版文字列を持たないための単一の定義元。
pub const GRID_CLICK_SELECTION_EXPLORER_VERSION: &str = "2.9.0";

/// 見開きの final pipeline 先読み既定値を広げる告知エントリの版。
/// テーブルと移行判定が別々の版文字列を持たないための単一の定義元。
pub const AI_PREFETCH_SPREAD_DEFAULT_VERSION: &str = "3.7.0";

/// 書庫のキャッシュを確認せず作成する既定へ切り替える告知エントリの版。
pub const ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION: &str = "6.3.0";

/// 起動元を含めた更新の来歴。版の無い保存済み設定を新規と混同しない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeOrigin<'a> {
    CleanInstall,
    UnknownSaved,
    Version(&'a str),
}

impl<'a> UpgradeOrigin<'a> {
    pub fn from_boot_source(
        source: crate::settings_db::BootSource,
        previous_version: Option<&'a str>,
    ) -> Self {
        use crate::settings_db::BootSource;
        match source {
            BootSource::LoadedExistingDb
            | BootSource::MigratedFromJson
            | BootSource::RestoredFromDbBackup => {
                previous_version.map_or(Self::UnknownSaved, Self::Version)
            }
            // 保存を止めた既定値での起動も、移行・累積告知の対象にはしない。
            BootSource::CleanInstall
            | BootSource::FailedFallbackDefault
            | BootSource::IncompatibleSettings => Self::CleanInstall,
        }
    }

    /// 比較は highlights_to_show に集約し、未知の保存済み設定は最古として渡す。
    pub fn previous_version(self) -> Option<&'a str> {
        match self {
            Self::CleanInstall => None,
            Self::UnknownSaved => Some("0.0.0"),
            Self::Version(version) => Some(version),
        }
    }

    /// 既読版が未保存の場合に bootstrap save へ書く、告知の開始境界。
    /// 版不明の設定も3つの移行は最古から適用するが、告知は書庫の変更以降に絞る。
    /// 現行版が上がっても書庫の告知を落とさないよう、現行版ではなく告知定数から導く。
    pub fn notice_acknowledgement_baseline(self, current: &'a str) -> &'a str {
        match self {
            Self::CleanInstall => current,
            Self::Version(version) => version,
            Self::UnknownSaved => {
                // 昇順の結果の末尾が書庫の告知なので、その直前を既読の境界にする。
                highlights_to_show(
                    self.previous_version(),
                    ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION,
                    table(),
                )
                .into_iter()
                .rev()
                .nth(1)
                .map_or("0.0.0", |entry| entry.version)
            }
        }
    }
}

/// バージョン文字列を `(major, minor, patch)` に緩くパースする。
/// `v` 接頭辞と `-pre` / `+meta` 接尾辞は無視する。パースできなければ `None`
/// (= 呼び出し側は fail-safe にスキップする)。
fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches('v');
    // major.minor.patch のコア部分だけを見る ("2.0.0-prev" → "2.0.0")。
    let core = s.split(['-', '+']).next().unwrap_or(s);
    let mut it = core.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    // patch は省略可 ("2.0" → patch 0)。
    let patch = match it.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    Some((major, minor, patch))
}

/// バージョン文字列が `parse_version` で解釈できるか。開発用 `--whatsnew-from <ver>` の
/// 値検証に使う (= 不正値を渡したのに無言でダイアログが出ないのを警告ログで知らせるため)。
pub fn is_valid_version(s: &str) -> bool {
    parse_version(s).is_some()
}

/// 更新後初回起動で表示する変更点を選ぶ (純関数、テスト対象)。
///
/// - `prev = None` (新規インストール) → 空 (新規ユーザーを「変更点」で迎えない)。
/// - `prev` がパース不能 → 空 (fail-safe、起動を止めない)。
/// - `current` がパース不能 → 空 (fail-safe)。
/// - `prev >= current` (同一 / ダウングレード) → 空。
/// - それ以外 → `prev < version <= current` の全エントリをバージョン昇順で返す
///   (バージョンを飛ばした人も途中の重要変更を見逃さない)。
pub fn highlights_to_show<'a>(
    prev: Option<&str>,
    current: &str,
    table: &'a [VersionHighlights],
) -> Vec<&'a VersionHighlights> {
    let Some(cur) = parse_version(current) else {
        return Vec::new();
    };
    let Some(prev_s) = prev else {
        return Vec::new();
    };
    let Some(prev_v) = parse_version(prev_s) else {
        return Vec::new();
    };
    if prev_v >= cur {
        return Vec::new();
    }
    let mut out: Vec<&VersionHighlights> = table
        .iter()
        .filter(|e| match parse_version(e.version) {
            Some(v) => v > prev_v && v <= cur,
            None => false,
        })
        .collect();
    out.sort_by_key(|e| parse_version(e.version).unwrap_or((0, 0, 0)));
    out
}

/// 移行用の来歴から見て v2.9.0 の告知の境界をまたぐ初回起動かを返す。
/// 独自の版比較は持たず、移行用の前版で選択したエントリ集合から導出する。
pub fn grid_click_selection_explorer_upgrade_required(
    prev: UpgradeOrigin<'_>,
    current: &str,
) -> bool {
    highlights_to_show(prev.previous_version(), current, table())
        .iter()
        .any(|entry| entry.version == GRID_CLICK_SELECTION_EXPLORER_VERSION)
}

/// 移行用の来歴から見て v3.7.0 の告知の境界をまたぐ初回起動かを返す。
/// 独自の版比較は持たず、移行用の前版で選択したエントリ集合から導出する。
pub fn ai_prefetch_spread_default_upgrade_required(prev: UpgradeOrigin<'_>, current: &str) -> bool {
    highlights_to_show(prev.previous_version(), current, table())
        .iter()
        .any(|entry| entry.version == AI_PREFETCH_SPREAD_DEFAULT_VERSION)
}

/// v6.3.0 の告知と同じ更新範囲で、書庫の既定を一度だけ移行する。
pub fn archive_auto_convert_default_upgrade_required(
    prev: UpgradeOrigin<'_>,
    current: &str,
) -> bool {
    highlights_to_show(prev.previous_version(), current, table())
        .iter()
        .any(|entry| entry.version == ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION)
}

/// 指定バージョン (= 通常は現行版) のエントリを返す。ヘルプメニューからの再表示用。
/// パース一致で引く (= `2.0.0` と `2.0` は同一視)。
pub fn for_version<'a>(
    version: &str,
    table: &'a [VersionHighlights],
) -> Vec<&'a VersionHighlights> {
    let Some(v) = parse_version(version) else {
        return Vec::new();
    };
    table
        .iter()
        .filter(|e| parse_version(e.version) == Some(v))
        .collect()
}

/// 指定バージョン以下で最も新しいエントリを返す。ヘルプメニューからの再表示で、
/// 次リリース向けのエントリを先に埋め込んだ開発版が未来の変更点を見せないために使う。
pub fn latest_not_newer_than<'a>(
    version: &str,
    table: &'a [VersionHighlights],
) -> Option<&'a VersionHighlights> {
    let current = parse_version(version)?;
    table
        .iter()
        .filter_map(|entry| {
            let parsed = parse_version(entry.version)?;
            (parsed <= current).then_some((parsed, entry))
        })
        .max_by_key(|(parsed, _)| *parsed)
        .map(|(_, entry)| entry)
}

/// exe 埋め込みの変更点テーブル。**リリースのたびに、操作・既定の変更があれば
/// このテーブルに 1 エントリ追記する** (CLAUDE.md リリース手順)。
pub fn table() -> &'static [VersionHighlights] {
    TABLE
}

/// 変更点エントリ群を egui に描く (App 非依存)。ダイアログ本体と egui_kittest スナップショット
/// テストの両方から呼べるよう、`&[&VersionHighlights]` だけを受け取る純粋な描画関数にする。
pub fn render(ui: &mut egui::Ui, entries: &[&VersionHighlights]) {
    let multi = entries.len() > 1;
    for entry in entries {
        if multi {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!("v{}", entry.version))
                    .strong()
                    .size(15.0),
            );
        }
        if !entry.must_read.is_empty() {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("操作・既定の変更")
                    .strong()
                    .color(egui::Color32::from_rgb(210, 140, 40)),
            );
            for item in entry.must_read {
                render_item(ui, "⚠", item);
            }
        }
        if !entry.highlights.is_empty() {
            ui.add_space(8.0);
            ui.label(egui::RichText::new("主な新機能").strong());
            for item in entry.highlights {
                render_item(ui, "・", item);
            }
        }
        ui.add_space(6.0);
        ui.separator();
    }
}

/// 1 項目 (見出し + 本文)。`marker` は ⚠ (必読) / ・ (新機能)。
fn render_item(ui: &mut egui::Ui, marker: &str, item: &HighlightItem) {
    ui.add_space(3.0);
    ui.label(egui::RichText::new(format!("{marker} {}", item.title)).strong());
    // Allocate the wrapped galley once in the vertical layout. horizontal_wrapped
    // allocates individual row rects, whose pixel rounding can exceed the galley's
    // bounded wrap width and feed a growing content width back into the Window.
    // Keep the existing first-line indent and minimum row height in the text job.
    let mut body = std::sync::Arc::unwrap_or_clone(
        egui::WidgetText::from(egui::RichText::new(item.body).size(12.5)).into_layout_job(
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        ),
    );
    body.sections[0].leading_space = 14.0;
    body.first_row_min_height = ui.spacing().interact_size.y;
    ui.add(egui::Label::new(body).wrap());
}

// v3.8.0 は別バージョン索引を休止したまま出荷したので、この版の告知は 2 件のまま固定する。
// 機能そのものの告知は、実際に使えるようになった v3.9.0 のエントリが持つ。
const V3_8_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "画像・動画の余白色を選べます",
        body: "静止画・本の画像の外側、静止画サムネイル列の空欄、動画の映像の外側に使う色を、黒 / 灰 / 白と任意の色から選べます (既定は黒のままです)。環境設定 → 表示 → 閲覧表示 にあります。",
    },
    HighlightItem {
        title: "動画のマウスボタンへシークを割り当てられます",
        body: "戻る / 進むボタンとホイールクリックへ、小・中・大のシークを割り当てられます。押し続けると繰り返します。操作カスタマイズから設定します。",
    },
];

const V3_9_HIGHLIGHTS: &[HighlightItem] = &[HighlightItem {
    title: "同じ絵の別バージョンを探せます",
    body: "お気に入りごとに「別バージョン索引」を ON にすると (既定は OFF)、フルスクリーン右パネルの「類似」で、いま見ている画像と同じ絵を別の大きさ・形式から探せます。画像単位と本単位の両方で探せ、本単位ではどのページが一致しているかも表示します。",
}];

const V3_10_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "切り取り中のファイルが半透明で分かります",
        body: "Windows のファイル操作で切り取った実ファイル・実フォルダを、一覧で半透明にしてハサミの印を付けます。貼り付けが終わるか、コピーや別の切り取りでクリップボードが置き換わると元に戻ります。",
    },
    HighlightItem {
        title: "見開きの端の 1 ページを本来の側に置けます",
        body: "本の先頭・末尾で 1 ページだけになるページを、中央ではなく見開きの本来ある側へ置けます (既定は OFF)。環境設定 → 表示 → 閲覧表示 の「見開きの先頭・末尾の単ページを片側に配置」で切り替えられ、本ごとにはフルスクリーンの表示モードメニューから選べます。",
    },
    HighlightItem {
        title: "切り取り枠は Ctrl+ドラッグで引き直せます",
        body: "切り取りモードで Ctrl を押しながら左ドラッグすると、既存の枠やハンドルの上からでも新しい範囲を作れます。初めて範囲を決めるときに画像全体の枠を掴んでしまうことがなくなります。このキーは操作カスタマイズで変更・無効化できます。",
    },
];

const V4_0_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "離れた場所のファイルを名前を付けた一覧にまとめられます",
        body: "上部の「コレクション」→「コレクションの管理…」で名前付きの一覧を作り、ツールバーの「コレクション:」で追加先を選んで「追加」を押すと、チェック済みの項目 (チェックがなければ選択中の項目) を登録します。登録しても元のファイルは移動もコピーもしません。並び順はドラッグで決める手動順・通常のソート・シャッフルから選べ、前後の移動やスライドショー、動画・音声の連続再生も同じ順番に従います。mIV Remote からは読み取り専用で見られます。",
    },
    HighlightItem {
        title: "並べ替えにファイルサイズ順と降順が増えました",
        body: "一覧の並べ替えでファイルサイズ順を選べるようになり、名前順・番号順では降順も選べます。フォルダツリーの並び順は一覧の並び順と別に指定できます。",
    },
    HighlightItem {
        title: "「重なる本」が大きな本でも待てる時間で答えます",
        body: "ページ数が非常に多い本で結果が出ないまま時間がかかっていました。3,000 ページを超える本は調べる側・調べられる側のどちらでも対象から外し、候補のページ数の合計が 10,000 ページを超えた時点で打ち切って、その理由を表示します。",
    },
];

const V4_1_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "表紙の次のページと最終ページを単独で表示できます",
        body: "表紙ありの見開きで、表紙の次や最後のページが単独のページとして作られた本のずれを直せます。単独にしたページの空いた側は白で埋め、「末尾に表紙を添える」が有効なら最終ページには表紙を添えます。環境設定の「表示 → 閲覧表示」と、フルスクリーンの見開きメニューで本ごとに選べます。",
    },
    HighlightItem {
        title: "★の評価を 1 段階ずつ上げ下げできます",
        body: "操作カスタマイズの「評価を1段階上げる / 下げる」にキーを割り当てて使います。未評価の項目は★3 を基準に、上げると★4、下げると★2 になります。",
    },
    HighlightItem {
        title: "シーク位置のプレビューの大きさを選べます",
        body: "動画と静止画で別々に、最小〜最大の 5 段階から選べます。既定の「大」はこれまでと同じ大きさです。",
    },
];

const V4_2_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "一覧を★の評価順に並べられます",
        body: "ツールバーの「ソート:」で「評価（高い順）」「評価（低い順）」を選べます。フォルダ、アイテム検索の結果、スマートフォルダ、mIV Remote のフォルダ一覧で使えます。表示中に★を変えても行は動かず、ソート横の「⟳」で並べ直します。",
    },
    HighlightItem {
        title: "ウィンドウを常に最前面に表示できます",
        body: "「設定」メニューの「常に最前面」にチェックを入れると、メインウィンドウと閲覧用のウィンドウを、ほかのアプリより前に表示します。",
    },
    HighlightItem {
        title: "サムネイルの列数を 20 列まで増やせます",
        body: "ツールバーの「列:」、Ctrl+マウスホイール、2 本指のピンチで 11〜20 列も選べます。",
    },
];

const V4_3_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "動画の音声トラックを選べます",
        body: "複数の音声トラックがある動画では、下部 HUD の「音声 N」ボタンから聴くトラックを選べます。選んだトラックはファイルごとに記憶し、mIV Remote でも選べます。",
    },
    HighlightItem {
        title: "音響調整 (mIV Sound) で音を整えられます",
        body: "ツールバーの「音響調整」ボタンから、イコライザーやエフェクトで動画・音声の音を整えられます。一度設定すると、次からは起動時に自動で有効になります。",
    },
    HighlightItem {
        title: "動画・音声のサムネイルに長さを表示します",
        body: "サムネイルの右下に「分:秒」で長さを表示します。環境設定の「表示 → サムネイル」でオフにできます。",
    },
];

const V4_4_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "RAW 画像を開けるようになりました",
        body: "追加の拡張機能なしで、DNG と各社カメラの RAW を開けます。フルスクリーンではまず埋め込みプレビューを表示し、現像が終わると現像した画像に切り替わります。",
    },
    HighlightItem {
        title: "クリップボードから画像を取り込めます",
        body: "環境設定の「起動と連携 → クリップボード取り込み」でオンにすると、コピーした画像を自動で保存します（既定はオフ）。一覧画面の Ctrl+V でも今のフォルダへ保存できます。",
    },
    HighlightItem {
        title: "よく使うコピー・移動先を「ファイル整理先」に登録できます",
        body: "環境設定の「ライブラリ → フォルダ・ファイル → ファイル整理先」で登録し、項目を右クリックして「ファイル整理先…」から移動・コピーします。",
    },
];

const V4_5_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "音声ファイルの一覧にジャケット画像を表示します",
        body: "音声と同じ名前の画像があればその画像を、なければ MP3 に埋め込まれた画像を表示します。目印は環境設定の「表示 → サムネイル」で選べます。",
    },
    HighlightItem {
        title: "RAR・7z などの書庫にも読書位置バーを表示します",
        body: "変換して開く書庫でも、前回読んだ位置を一覧のバーで表示します。変換済みのキャッシュを削除しても、開き直すと続きから読めます。",
    },
    HighlightItem {
        title: "F11 の全画面のときだけ、固定したバーやパネルを自動表示にできます",
        body: "環境設定の「表示 → 閲覧表示」で、上部バー・下部バーとストリップ・右情報パネル・ナビゲータを選べます（既定はすべてオフ）。",
    },
];

const V4_6_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "同梱の音響調整（mIV Sound）を新しい版にしました",
        body: "ビジュアライザーを起動時の表示に選べるようになり、再生中の曲名やジャケットも表示できます。",
    },
    HighlightItem {
        title: "幅・高さを指定した大きさで表示する「指定サイズ」を追加しました",
        body: "ズーム／フィットのメニューと 0 の切り替えから選べます。標準の値は環境設定の「表示 → 閲覧表示」で変えられます。",
    },
    HighlightItem {
        title: "アプリ全体で表示するファイルの種類を選べます",
        body: "環境設定の「ファイル処理」の「表示するファイル種類」で、種類ごとに表示・非表示を切り替えられます（既定はすべて表示）。",
    },
];

const V4_7_HIGHLIGHTS: &[HighlightItem] = &[
    HighlightItem {
        title: "本ごとにページの並びや見開きの組み方を保存できる「本の構成」を追加しました",
        body: "閲覧中の上部バーの「…」→「本の構成を編集」から開きます。元のファイルは書き換えません。",
    },
    HighlightItem {
        title: "ページめくりのアニメーションを追加しました",
        body: "環境設定の「表示 → 閲覧表示」か、閲覧中の上部バーの「…」で切り替えます（既定はオフ）。",
    },
    HighlightItem {
        title: "Everything を使ったファイル名検索を追加しました",
        body: "一覧で Ctrl+R を押します。Everything の検索クライアントを起動しておく必要があります。",
    },
];

const TABLE: &[VersionHighlights] = &[
    VersionHighlights {
        version: "2.0.0",
        must_read: &[
            HighlightItem {
                title: "ツールバーの設定は右クリックに変わりました",
                body: "ツールバーに出す項目・並び順・表示のしかたは、ツールバーを右クリックして変更します。\
                       何も無い場所を右クリックすると表示する項目を選べ、各項目名を右クリックするとその項目の設定ができます。\
                       並べ替えは、右クリックメニューで「ドラッグで並べ替えを許可」を ON にすると、項目名のドラッグでできます。\
                       (環境設定の「ツールバー」ページは無くなりました)",
            },
            HighlightItem {
                title: "タグ・本棚などのクリック操作を統一しました",
                body: "ツールバーの項目は「左クリック=開く・表示」「右クリック=付与・追加」に揃えました。\
                       タグは左クリックでタグの一覧表示、右クリックで選択中の画像へ付与します\
                       (以前と左右が逆になっています)。",
            },
            HighlightItem {
                title: "Z キーが「部分拡大ズーム」に変わりました",
                body: "フルスクリーン表示で Z キーを押すと、画像の一部を画面いっぱいに拡大し、\
                       マウスを動かすだけで拡大位置を移動できます。もう一度 Z で元に戻ります。\
                       これまで Z だった画像分析モードは Shift+Z に移動しました。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "連番画像をまとめるファイル名スタック表示",
                body: "同じ接頭辞のファイルを 1 つのセルにまとめて、一覧をすっきり表示できます。\
                       フォルダバーの「スタック」ボタンで切り替え。まとめ方の分類ルールは\
                       スクリプトでカスタマイズもできます (既定の組み込みルールでも連番・連写\
                       などを自動でまとめます)。",
            },
            HighlightItem {
                title: "よく使う本をツールバーにピン留め",
                body: "本棚の管理画面で本を「固定」すると、ツールバーにその本のボタンが並びます。\
                       左クリックで開く、右クリックで選択中の画像をその本へ追加できます。",
            },
            HighlightItem {
                title: "フォルダバーも右クリックで設定",
                body: "フォルダ入力欄の左にある「フォルダ:」を右クリックすると、表示するボタンの選択や\
                       履歴のクリアができます。",
            },
        ],
    },
    VersionHighlights {
        version: "2.2.0",
        must_read: &[],
        highlights: &[
            HighlightItem {
                title: "現在の画面で使えるショートカット一覧",
                body: "サムネイル一覧、画像 / 動画フルスクリーン、消しゴム・隠蔽加工・切り取り・テキスト注釈・補正レイヤーモードで ? キーを押すと、\
                       その場で使えるキー操作を一覧できます。キー設定を変更している場合は、変更後の割り当てで表示します。",
            },
            HighlightItem {
                title: "キー割り当て表示が設定に追従",
                body: "メニュー項目、フルスクリーンのホバーバー、動画 HUD、★フィルター、編集ツールボタンなどのキー表記が、\
                       実際のキー設定に合わせて表示されるようになりました。キーが未設定の操作もコマンド設定から割り当てられます。",
            },
            HighlightItem {
                title: "メニュー構成のカスタマイズ",
                body: "環境設定の「表示 → メニュー構成」で、上部メニューと固定メニュー項目の表示 / 非表示や並び順を変更できます。\
                       登録済みのお気に入りやタグなど、内容が状況で変わる項目はこれまでどおりの位置に表示します。",
            },
            HighlightItem {
                title: "右ドラッグのマウスジェスチャ",
                body: "設定メニューの「操作カスタマイズ…」で、グリッド、画像 / 動画フルスクリーン、編集モードごとに右ドラッグを\
                       未使用 / リングショートカット / マウスジェスチャから選べます。ジェスチャは上下左右の軌跡を登録して実行でき、長押し中は登録済み操作を一覧表示します。",
            },
            HighlightItem {
                title: "サブフォルダをまとめて表示",
                body: "フォルダバーの「サブ展開」で、現在のフォルダ以下にある画像と動画を一時的なフラット一覧として表示できます。\
                       ★・タグ・場所などの絞り込みやスタック表示と組み合わせて、複数フォルダに分かれた項目をまとめて確認できます。",
            },
        ],
    },
    VersionHighlights {
        version: "2.3.0",
        // 当初「種類フィルタで音声を選んだまま v2.2.0 へ戻すと設定が巻き戻る」注意を
        // 載せる予定だったが、保存形を v2.2.0 互換に修正した (FacetFilter::kind_audio_stash)
        // ため、その注意自体は不要になった。
        must_read: &[HighlightItem {
            title: "削除するとレーティング・タグ・補正などのデータも一緒に消えます",
            body: "これまでは、画像や動画を削除しても、その画像に付けていたレーティング・タグ・補正・\
                   回転などのデータが残ってしまうことがありました。今回から、削除するとこれらのデータも\
                   一緒に消えます (ごみ箱から戻しても、これらのデータは戻りません)。\
                   以前の削除で残ったままになっているデータは、「設定 → サムネイルキャッシュ管理 →\
                   メタデータを整理…」でまとめて掃除できます。★の件数が実際のファイル数と合わない場合\
                   などにお使いください。\
                   ※ 取り外し中の外付けドライブや、接続できないネットワークドライブのデータは、\
                   誤って消さないよう対象外にします。",
        }],
        highlights: &[
            HighlightItem {
                title: "音楽を波形・スペクトラムで見ながら再生",
                body: "音声ファイル (MP3 / FLAC / WAV / M4A など) を一覧からそのままフルスクリーンで再生できます。\
                       曲全体の波形タイムライン、半音ごとのバーと 88 鍵ピアノ鍵盤のスペクトラム、\
                       ★・タグ・ブックマーク・音量の自動調整・VST3 に対応します。",
            },
            HighlightItem {
                title: "複数ウィンドウで開けるようになりました",
                body: "環境設定の「ビューワモード」で「複数ウィンドウ」を選ぶと、画像を開くたびに別ウィンドウとして残り、\
                       一覧を操作しても各ウィンドウは独立して残ります。「フル機能ウィンドウ」ではこれまでどおり\
                       メインと 1 つの別ウィンドウを F12 で切り替えます。",
            },
        ],
    },
    VersionHighlights {
        version: "2.4.0",
        must_read: &[
            HighlightItem {
                title: "システムファイルを一覧に表示しなくなりました",
                body: "ごみ箱やシステムが保護しているフォルダなどを、一覧やフォルダツリーに\
                   表示しないようにしました。隠しファイルは環境設定 > フォルダ・ファイルの\
                   「隠しファイル・フォルダを表示する」で表示に切り替えられます。",
            },
            HighlightItem {
                title: "本のページはファイル名順で進みます",
                body: "ZIP や対応アーカイブ、画像だけのフォルダを本として読むときは、\
                   一覧の並べ替え設定にかかわらずファイル名順でページが進みます。",
            },
            HighlightItem {
                title: "フルスクリーンのパネル操作が変わりました",
                body: "通常ホバーでは、左端で補正パネル、右端で情報パネルを個別に表示します。右端へ寄せても左の編集パネルは開きません。上部の i ボタンと I / Tab キーは、情報パネルの固定ではなく、通常ホバーとクリック表示の切り替えに変わりました。",
            },
            HighlightItem {
                title: "テキスト注釈の四隅ハンドルは反対側の角を固定します",
                body: "吹き出しなどの四隅をドラッグすると、反対側の角を固定したまま拡大縮小します。\
                   Ctrl を押している間は従来どおり中心を固定し、Shift で縦横比を保てます。",
            },
            HighlightItem {
                title: "新しい吹き出しは文字が上下中央に配置されます",
                body: "作成済みの吹き出しの位置は変わりません。セリフタブの「文字を上下中央に補正」で、\
                   既存の吹き出しも新しい配置に切り替えられます。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "左右パネルのクリック表示モード",
                body: "画面の左右最端に出る細いバーをクリックしてパネルを開き、表示中のファイルでは明示的に閉じるまで表示できます。別のファイルへ移動すると、左右のパネルは閉じます。",
            },
            HighlightItem {
                title: "スクリーンショット向けの注釈図形",
                body: "テキスト注釈の「注釈追加」から、強調枠・矢印・蛍光マーカー・自動採番の番号バッジ・\
                   カーソルを配置できます。蛍光マーカーは下の文字を潰さずに色が重なります。",
            },
        ],
    },
    VersionHighlights {
        version: "2.5.0",
        must_read: &[HighlightItem {
            title: "編集結果をサムネイル一覧へ反映します",
            body: "消しゴム、補正レイヤー、隠蔽加工、テキスト／スタンプ、切り取りの結果を、\
                   編集を閉じた後も一覧へ表示します。編集プレビューキャッシュは既定で有効・上限 1GB です。\
                   環境設定の「パフォーマンス → キャッシュ」から無効化や容量変更ができます。",
        }],
        highlights: &[
            HighlightItem {
                title: "補正レイヤーで修復・塗り・クローン",
                body: "スポイト色の塗り、明るさを残した着色、周囲のテクスチャを使った修復、\
                       コピー元を指定するクローンを追加しました。画像フルスクリーンでは Ctrl+G から直接開けます。",
            },
            HighlightItem {
                title: "編集内容を別のページへコピー",
                body: "個別補正、消しゴム、隠蔽加工、補正レイヤー、切り取り、テキスト注釈をまとめて、\
                       通常画像・ZIP 内画像・PDF ページの間で再利用できます。",
            },
            HighlightItem {
                title: "テキスト注釈をまとめて整列",
                body: "複数の注釈を選択して移動・削除・整列・均等配置できます。\
                       ドラッグ中はほかの注釈へガイドを表示して吸着します。",
            },
        ],
    },
    VersionHighlights {
        version: "2.6.0",
        must_read: &[HighlightItem {
            title: "詳細表示にページ数列を追加しました",
            body: "ZIP／CBZ、PDF、画像だけのフォルダーでは、詳細表示にページ数を表示します。\
                   列ヘッダーを右クリックすると、ページ数列を表示／非表示にできます。",
        }],
        highlights: &[
            HighlightItem {
                title: "複数の場所をまとめるスマートフォルダ",
                body: "任意の複数フォルダーと表示条件を保存し、画像・動画・音声・ZIP・PDFなどを\
                       1つのフラットな一覧へまとめて表示できます。",
            },
            HighlightItem {
                title: "マウス操作とリング操作を拡充",
                body: "右ドラッグ開始時の項目選択、ウィンドウを閉じる／アプリを終了する操作、\
                       選択を変えない先頭・末尾スクロールなどを追加しました。",
            },
            HighlightItem {
                title: "文字のコントラストを選択",
                body: "メニュー、ツールバー、ダイアログ、フルスクリーンの文字を、\
                       「標準」または「強め」から選べます。",
            },
        ],
    },
    VersionHighlights {
        version: "2.7.0",
        must_read: &[HighlightItem {
            title: "本のブックマークは B キー",
            body: "画像表示中に B キーを押すと、現在のページをブックマークできます。\
                   これまで B キーに割り当てられていた透過背景の切り替えは Shift+B に変わりました。",
        }],
        highlights: &[
            HighlightItem {
                title: "動画・音声・本のブックマークをまとめて表示",
                body: "ZIP／CBZ、PDF、製本、画像だけのフォルダーでもページをブックマークできます。\
                       「場所 → ブックマーク」では、動画・音声・本をまとめて絞り込み、開けます。",
            },
            HighlightItem {
                title: "画面全体のフォントを選択",
                body: "環境設定の「表示 → フォント」から、Windows の日本語フォントや\
                       追加した日本語フォントを選べます。見本を確認し、文字の縦位置も微調整できます。\
                       文字の大きさは従来どおり「設定 → スケーリング」で変更できます。",
            },
        ],
    },
    VersionHighlights {
        version: "2.8.0",
        must_read: &[HighlightItem {
            title: "疑似カラーは「カラー化」タブへ",
            body: "ポストフィルタにあった「疑似カラー（4色刷り）」「疑似カラー（肌色）」は、\
                   画像補正パネルの新しい「カラー化」タブへ移動しました。設定済みのページ、\
                   お気に入り、保存スロットは見た目を保ったまま自動で移ります。",
        }],
        highlights: &[
            HighlightItem {
                title: "モノクロ画像の階調カラー化",
                body: "画像補正パネルの「カラー化」タブから、色と強さを指定するカスタムパレットや、\
                       スクリーントーンの網点を濃淡へ変える処理を選べます。\
                       カラー化専用の保存スロットも4個あります。",
            },
            HighlightItem {
                title: "静止画と動画へ Creative LUT",
                body: "組み込みプリセットと、環境設定へ追加した 3D LUT ファイルを、\
                       静止画・動画の画像補正パネルから選べます。",
            },
            HighlightItem {
                title: "メタ情報を別環境へ持ち運び",
                body: "実フォルダーの評価、タグ、ブックマーク、画像補正や注釈などをまとめて\
                       書き出し、別の PC やポータブル版へ取り込めます。",
            },
            HighlightItem {
                title: "一覧のクリック選択方法を選択",
                body: "環境設定の「表示 → サムネイル」から、従来のチェック方式と\
                       エクスプローラー方式を選べます。",
            },
            HighlightItem {
                title: "別ウィンドウから前後の場所へ移動",
                body: "複数ウィンドウモードの画像や本でも、Ctrl+↑／Ctrl+↓などで\
                       前後の画像フォルダー、ZIP／CBZ、PDFへ移動できます。",
            },
        ],
    },
    VersionHighlights {
        version: GRID_CLICK_SELECTION_EXPLORER_VERSION,
        must_read: &[
            HighlightItem {
                title: "クリックで以前のチェックを解除します",
                body: "一覧で項目をクリックすると、それまでのチェックが解除され、クリックした項目だけが\
                       選ばれるようになりました（エクスプローラーと同じ動作）。従来の動作に戻すには、\
                       環境設定の「表示 → サムネイル → 一覧のクリック選択」で「チェック方式」を選べます。",
            },
            HighlightItem {
                title: "画像補正はまず「その場所の標準」に効きます",
                body: "個別設定を持たないページで補正スライダーを動かすと、そのページだけでなく、\
                       その場所の標準が変わり、同じ標準を使うページすべてに反映されます。\
                       このページだけに効かせたいときは、パネル上部の適用範囲で「このページ」を選びます。\
                       お気に入りごとに標準を分けたいときは「このお気に入り用に標準を分ける」を有効にします。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "連結読みでも左パネルが使えます",
                body: "スクロールしながら読んでいる途中でも、画像補正・表示トリミング・ブックマークを\
                       開けます。編集対象のページは枠で示します。",
            },
            HighlightItem {
                title: "詳細表示の下部バーに独自の列",
                body: "下部バーに出す列を、一覧と同じ列・専用の列・非表示から選べます。\
                       列の追加や幅の調整はバーからもできます。",
            },
            HighlightItem {
                title: "動画にも画像補正の保存スロット",
                body: "明るさや Creative LUT などの設定をスロットへ保存し、\
                       Ctrl+1〜Ctrl+0 で呼び出せます。",
            },
            HighlightItem {
                title: "PDF のページ表示が速くなりました",
                body: "表示に必要な大きさでページを描くようにしました。\
                       CPU のコア数が少ない環境ほど効果があります。",
            },
        ],
    },
    VersionHighlights {
        version: "2.9.1",
        must_read: &[
            HighlightItem {
                title: "Tab キーで入力欄が移動しなくなりました",
                body: "文字を入力しているときに Tab キーを押しても、次の入力欄へ移らなくなりました。\
                       入力中に背後の機能が誤って動くのを防ぐためです。\
                       タグ編集・お気に入り編集・書き出しの画面で別の入力欄へ移るときは、\
                       その欄をクリックしてください。",
            },
            HighlightItem {
                title: "名前の変更と新しいフォルダーは Windows の画面になりました",
                body: "ファイル名の変更と新しいフォルダーの作成は、Windows 標準の入力画面で行います。\
                       文字の編集や日本語入力の扱いがエクスプローラーと同じになります。",
            },
            HighlightItem {
                title: "タスクトレイへ格納しても再生が続きます",
                body: "動画や音楽をタスクトレイへ格納しても、再生が止まらなくなりました。\
                       格納中に再生が終わったときは次のファイルへ進みます。\
                       これまでは格納すると一時停止していました。",
            },
        ],
        highlights: &[],
    },
    VersionHighlights {
        version: "2.10.0",
        must_read: &[
            HighlightItem {
                title: "「読書履歴」は「閲覧履歴」になりました",
                body: "これまで本（フォルダー・ZIP・PDF）だけだった履歴に、動画と音声も残るようになりました。\
                       音声を含むため名前を「閲覧履歴」に改めています。\
                       一覧では「すべて／動画／音声／本」や、種類・拡張子・場所で絞り込めます。",
            },
            HighlightItem {
                title: "自動で進んだものは履歴に残りません",
                body: "連続再生で次のファイルへ進んだとき、スライドショーが自動で送ったとき、\
                       スライドショーの末尾で次のフォルダーへ進んだときは履歴に記録しなくなりました。\
                       自動で流れていったものまで残すと、本当に残したいものが押し出されてしまうためです。\
                       一覧やキー操作で自分から移動したときは、これまでどおり記録されます。",
            },
            HighlightItem {
                title: "本として扱わないフォルダーは単ページで開きます",
                body: "「画像のみのフォルダを本として扱う」がオフのとき、\
                       およびオンでも画像以外のファイルが含まれるフォルダーでは、単ページで開くようになりました。\
                       そのフォルダーに見開きを保存していた場合は、これまでどおりその設定が使われます。",
            },
        ],
        highlights: &[HighlightItem {
            title: "縮小表示の見え方を選べます",
            body: "画像補正の「フィルタ」に「縮小表示のモアレを抑制する」を追加しました。\
                   オフにすると線がくっきりする代わりにモアレやちらつきが出やすくなり、\
                   オンのまま強さを上げるとモアレが減って細部が柔らかくなります。\
                   既定は今までと同じ見え方のままです。",
        }],
    },
    VersionHighlights {
        version: "2.11.0",
        must_read: &[
            HighlightItem {
                title: "原寸表示は画面のピクセル基準になりました",
                body: "「100%原寸」「拡大しない」「縮小しない」は、画面のピクセルと画像のピクセルが\
                       1対1で対応する表示になりました。Windows側で拡大縮小（125%・150%など）を\
                       設定している場合、同じ画像がこれまでより小さく表示されます。\
                       そのぶん線や文字はくっきりします。",
            },
            HighlightItem {
                title: "縮小表示の画質と設定が変わりました",
                body: "縮小表示の画質を改善し、これまでのモアレ抑制の設定は\
                       「縮小時のなめらかさ」に変わりました。網点やトーンのちらつきが\
                       気になるときに値を上げてください。上げるほど細部は柔らかくなります。",
            },
        ],
        highlights: &[],
    },
    VersionHighlights {
        version: "2.12.0",
        must_read: &[
            HighlightItem {
                title: "拡大表示の画質が上がりました",
                body: "画像を拡大したときの画質を、縮小と同じ高品質な方法へ変えました。これまでより輪郭がはっきりします。画像補正パネルの「フィルタ」から「シャープ拡大」「アニメ塗り拡大」も選べます。",
            },
            HighlightItem {
                title: "サブ展開は確認画面が開くようになりました",
                body: "「サブ展開」を押すと、たどる階層と集める項目を選ぶ画面が開きます。これまでどおり全部たどるには「無制限」を選んでください。選んだ条件は次回も引き継がれます。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "拡大中の位置を示すナビゲータ",
                body: "拡大表示中に Alt を押しているあいだ、画面の隅に全体の縮小画像といま見えている範囲の枠が出ます。枠をドラッグして表示位置を動かせます。360度パノラマにも対応しています。",
            },
            HighlightItem {
                title: "ファイル名での絞り込み",
                body: "絞り込みバーの「ファイル名」欄で、今表示している一覧をファイル名で絞り込めます。先頭に - を付けた語は、含まないものが残ります。",
            },
            HighlightItem {
                title: "一覧に出していないファイルのお知らせ",
                body: "同じ名前でまとめた分・隠れている項目・開けない形式のファイルがあると、フォルダバーに「非表示 N 件」と出ます。フォルダを削除するときは、見えていないファイルも消えることを確認画面で案内します。",
            },
        ],
    },
    VersionHighlights {
        version: "2.13.0",
        must_read: &[
            HighlightItem {
                title: "比較表示は単ページ表示専用になりました",
                body: "X でピン留めして C で見比べる機能は、単ページ表示のときだけ使えます。見開き表示のまま操作すると、その旨を表示して比較には入りません。比較中に見開きへ切り替えると比較を終了します。",
            },
            HighlightItem {
                title: "ワイプ比較の境界線は必要なときだけ出ます",
                body: "左右ワイプ比較の白い境界線は、ドラッグ中と、境界線の近くにポインターがあるあいだだけ表示します。比較中に線が絵の邪魔にならないようにするためです。線は画像の左右の端まで動かせるようになりました。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "タッチ画面で操作できるようになりました",
                body: "一覧は指のドラッグでスクロール、2本指で列数を変更できます。フルスクリーンは左右のタップでページ移動、中央のタップで操作バー、2本指で拡大縮小できます。動画と音楽にも対応しています。初めて触ったときに操作の案内を1度だけ表示します。",
            },
            HighlightItem {
                title: "一覧の「名前の変更」と「更新」",
                body: "どちらも既定ではキーが割り当てられていません。操作カスタマイズから F2 や F5 など好きなキーに割り当てられます（F1〜F6 は既定でレーティングに使われています）。「更新」はファイルメニューからも実行できます。",
            },
            HighlightItem {
                title: "削除の確認を矢印キーで選べます",
                body: "矢印キーで「削除」と「キャンセル」を選び、Enter で決定できます。ごみ箱へ移す確認は「削除」、完全に削除される可能性がある確認は「キャンセル」が最初に選ばれます。",
            },
            HighlightItem {
                title: "拡大中のナビゲータの改善",
                body: "画像全体が見えているときも隠さず表示するようになりました。比較表示中も出ます。縮小画像にカラー化や画像補正の結果が反映されます。",
            },
        ],
    },
    VersionHighlights {
        version: "3.0.0",
        // 利用者判断 (2026-08-14): この画面は「必ず見てほしい」ものだけに絞る。
        // 操作・既定の変更は全部載せ、新機能は目玉のリモート閲覧だけにする
        // (環境設定検索・バケツ・動画の向きは更新履歴に任せた)。
        must_read: &[
            HighlightItem {
                title: "分析モードのボタンが移りました",
                body: "上部バーに増えたボタンを押すと開く一覧の中に入っています。この一覧には、これまでキーだけで画面上のボタンが無かった操作 (ナビゲータの 2 つの設定、ピクセルグリッド、ルーペの固定) もまとまっています。",
            },
            HighlightItem {
                title: "比較表示中は元画像表示キーが効きません",
                body: "比較は加工後の画素で作っているため、押しても画面は変わらないまま、周囲の表示だけが乱れていました。かわりに、左 Ctrl を押しているあいだワイプの境界線が消えるので、線が重なっていた部分を確認できます。",
            },
            HighlightItem {
                title: "連続ページ送りの表示が変わりました",
                body: "キーを押しっぱなしにして連続でめくったとき、スムーズに、かつ通過するページをすべて表示するため、連続めくり中はサムネイルの画質で表示します。指を離して止まったページはフル画質に戻ります。通過中も色味は変わりません。1 回だけ押したときは画質を落としません。",
            },
        ],
        highlights: &[HighlightItem {
            title: "外出先から自宅 PC のライブラリを見られます",
            body: "自宅の PC で mImageViewer を起動したままにしておくと、外出先のスマートフォンやタブレットのブラウザから同じライブラリを開けます。画像も漫画も動画も、手元へコピーせずそのまま見られます。既定ではオフで、使うには環境設定から有効にします。接続には Tailscale と PIN の両方が必要です。",
        }],
    },
    VersionHighlights {
        version: "3.2.0",
        must_read: &[
            HighlightItem {
                title: "フォルダの代表画像の選び方が変わります",
                body: "フォルダタイルの代表画像を、一覧と同じファイル名順で選ぶように変更します。以前に番号順を選んでいた場合も、更新後に一度だけファイル名順へ変わります。番号順へ戻すには、環境設定 → フォルダ・ファイル → 「代表画像の選択基準」で「番号（昇順）」を選んでください。",
            },
            HighlightItem {
                title: "バケツで塗る範囲が既定で 1px 広がります",
                body: "「全体」と「隣接のみ」で塗ったとき、境界に細い塗り残しが出ないよう、既定で 1px 外側まで塗るようになります。以前の塗り方に戻すには、バケツの「はみ出し」を 0 にしてください。",
            },
            HighlightItem {
                title: "白黒・セピア原稿の消しゴム補完が既定で色を合わせます",
                body: "白黒やセピアの原稿を消しゴムで補完したとき、補完した部分だけ色味が浮かないよう、補完結果を周囲の色調に合わせるようになります。以前の仕上がりに戻すには、消しゴムツールパネルの「色調の許容」を 0 にしてください（既定 12）。",
            },
            HighlightItem {
                title: "動画の拡大・縮小の見え方が変わります",
                body: "動画を画面の大きさに合わせて拡大・縮小するとき、mImageViewer 側で処理するようになります。特に大きな動画を小さめのウィンドウで見たときの、細かい模様のちらつき（モアレ）が出にくくなります。以前と同じ表示に戻すには、動画を全画面で開いて左パネルの「画像補正」→「フィルタ」で「OS に任せる」を選んでください。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "コピー・移動したファイルの編集内容を引き継げます",
                body: "エクスプローラーなどでコピー・移動したファイルを開くと、元のファイルに付けていた補正・消しゴム・モザイク・注釈・トリミング・★・タグを引き継ぐか確認します。コピー元が複数見つかったときは、どれから引き継ぐかを選べます。確認が不要なら、環境設定 → フォルダ・ファイル で切ることもできます。",
            },
            HighlightItem {
                title: "バケツで塗る範囲を選べます",
                body: "全体 / 隣接のみ / 長方形 / 楕円 / 円 の 5 つから選べます。",
            },
            HighlightItem {
                title: "動画の上部バーと下部シークバーを固定表示できます",
                body: "環境設定 → 動画 の「再生画面のバー」で、上部と下部をそれぞれ固定表示にできます。固定したバーは映像に重ならず、映像はバーを除いた領域に収まります。各バー端の鍵アイコンからも切り替えられます。",
            },
            HighlightItem {
                title: "動画の拡大方法を選べます",
                body: "標準（補間あり）/ ニアレスト（補間なし）/ シャープ拡大 / アニメ塗り拡大 から選べます。動画を全画面で開いて左パネルの「画像補正」→「フィルタ」で切り替えるか、T キーで順に切り替えられます。アニメ塗り拡大は、お使いの環境で間に合う品質を自動で測って選びます。",
            },
            HighlightItem {
                title: "動画サムネイルの目印を選べます",
                body: "環境設定 → 表示 → サムネイル で、代表画像の中央に重ねる再生アイコンを、左下の小さなバッジへ替えるか、非表示にできます。",
            },
            HighlightItem {
                title: "ごみ箱へ移すときの確認を省略できます",
                body: "環境設定 → フォルダ・ファイル で、ごみ箱へ移す削除の確認を省略できます。完全に削除される場合は、この設定に関わらず確認を表示します。",
            },
            HighlightItem {
                title: "マスク編集をやり直せます",
                body: "消しゴムやモザイクのマスク編集で、取り消した操作を Ctrl+Y / Ctrl+Shift+Z でやり直せます。",
            },
            HighlightItem {
                title: "Shift+ホイールで筆の太さを変えられます",
                body: "消しゴムやモザイクの筆を、画面の大きさに対する割合で太くしたり細くしたりできます。",
            },
        ],
    },
    VersionHighlights {
        version: "3.3.0",
        must_read: &[HighlightItem {
            title: "最大化したまま終了すると、次回も最大化で起動します",
            body: "ウィンドウを最大化した状態で終了すると、次に起動したときも最大化で開きます。これまでどおり、最大化を解いたときは終了時の位置とサイズに戻ります。常に通常のウィンドウで起動したい場合は、環境設定 → 起動と連携 → 起動時の動作 → 「起動時のウィンドウ状態」で「通常ウィンドウ」を選んでください。常に最大化で起動することもできます。",
        }],
        highlights: &[
            HighlightItem {
                title: "横長のページを左右に分けて読めます",
                body: "見開きでスキャンされて 1 枚の横長画像になっているページを、片側ずつ画面いっぱいに表示して読み進められます。全画面で 8 (左→右) または 9 (右→左) を押すか、上部のバーから選んでください。分割してもページ番号は変わらず、見開きのペアも変わりません。mIV Remote でも同じように使えます。",
            },
            HighlightItem {
                title: "360 度動画を視点を動かしながら見られます",
                body: "球面メタデータを持つ正距円筒の動画や、横：縦が 2:1 の動画で、上部バーの「360」ボタンから切り替えられます。ドラッグで視点を動かし、ホイールで視野角を変えられます。投影方式は透視投影・立体射影・等距離射影・等立体角射影の 4 つから選べ、静止画の 360 度表示でも同じように選べます。",
            },
            HighlightItem {
                title: "動画のシークバーにサムネイル列と音声波形を出せます",
                body: "全画面で Shift+S を押すと、なし → サムネイル列 → 音声波形 の順に切り替わります。ホイールで表示する時間の範囲を変えられ、右上の鍵アイコンで映像に重ねずに固定表示できます。",
            },
        ],
    },
    VersionHighlights {
        version: "3.3.1",
        must_read: &[HighlightItem {
            title: "前回終了したときのカーソル位置に戻るようになりました",
            body: "前回いた場所を開き直したとき、選んでいた項目にカーソルを戻し、画面の同じ高さに表示します。ウィンドウの大きさや列数を変えていても、同じ見え方になるように位置を計算し直します。項目が無くなっていたときは先頭を選びます。戻さずに先頭から表示したい場合は、環境設定 → 起動と連携 → 起動時の動作 →「前回のカーソル位置を復元する」のチェックを外してください。",
        }],
        highlights: &[],
    },
    VersionHighlights {
        version: "3.4.0",
        must_read: &[],
        highlights: &[HighlightItem {
            title: "1 枚の絵を 2〜4 枚に切り分けて書き出せます (SNS 分割)",
            body: "X や Instagram に複数枚として投稿し、横にめくると全体で 1 枚の絵に見える投稿を作れます。全画面で画像補正パネルのいちばん右のアイコンから始めます。選んだ範囲を枚数で等分するので、「画像全体に合わせる」を押せば絵全体をそのまま分けられます。X では、画像と画像の間の隙間に隠れる帯を既定で取り除くので、めくったときに継ぎ目が繋がります。取り除かない設定にもできます。ファイル名の末尾に付く番号の順に添付してください。回転しているページでは使えません。",
        }],
    },
    VersionHighlights {
        version: "3.5.0",
        must_read: &[
            HighlightItem {
                title: "右クリックの Windows の項目は「Windows のメニュー」の中に入りました",
                body: "コピー / 送る / 関連付けアプリなど、これまで直接並んでいた Windows の項目は、既定でメニュー末尾の「Windows のメニュー」にまとまりました。開くまで読み込まないので、右クリックしたときの最初の表示が速くなります。従来どおり同じ階層へ並べたい場合は、環境設定 →「起動と連携」→「エクスプローラ連携」で戻せます。",
            },
            HighlightItem {
                title: "時刻で並べ替えるときは、種類でまとめずに時刻順だけで並びます",
                body: "レーティング一覧の「★設定時刻」順やブックマークの「登録日時」順では、フォルダ・画像・動画といった種類に関係なく、時刻の順に一列で並びます。これまでは種類ごとにまとめ直していたため、選んだ並び順のとおりになっていませんでした。",
            },
            HighlightItem {
                title: "Shift+S のシークストリップ巡回が 5 段階になりました",
                body: "動画のシークストリップに「全体表示」が加わり、非表示 → 場面 (周辺) → 場面 (全体) → 波形 (周辺) → 波形 (全体) → 非表示 の順に切り替わります。通る表示は 環境設定 →「動画」→「シークストリップをキーで切り替えるときに通す表示」で絞れます。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "よく使うアプリで開けます (外部ツール連携)",
                body: "アプリを登録しておくと、右クリックメニューやキー 1 つで、表示中の画像・動画・ページをそのアプリで開けます。圧縮ファイルや PDF の中のページも、取り出した一時ファイルとして渡せます。編集を反映して渡すか、元のファイルをそのまま渡すかも選べます。登録は 環境設定 →「起動と連携」→「外部ツール」から。",
            },
            HighlightItem {
                title: "動画の全体を 1 本の帯で見渡せます",
                body: "シークストリップに「全体表示」が加わりました。動画全体の場面サムネイルや音声波形を帯の幅に収めて表示するので、どこに明るい場面や暗い場面があるか、どこで音が続いているかを、再生を止めずに見渡せます。帯の高さも 4 段階から選べます。",
            },
            HighlightItem {
                title: "情報パネルを固定できます",
                body: "パネルのタイトルバー右端の鍵ボタンで固定すると、前後のファイルやページへ移動してもパネルが開いたままになり、中身だけが切り替わります。固定中は画像に重ならず、右側に領域を確保します。タグを付けながら次々送るような使い方ができます。",
            },
            HighlightItem {
                title: "一覧から複数の画像をまとめて書き出せます",
                body: "サムネイル一覧で選んで Ctrl+E を押すと、一括エクスポートのダイアログが開きます。ファイル名のテンプレート・形式・出力サイズを指定して、1 つのフォルダへまとめて書き出せます。",
            },
        ],
    },
    VersionHighlights {
        version: "3.6.0",
        // 既定の挙動を変えた項目は無い (サムネイル列は既定 OFF、プレビューは動画と同じ
        // 既定 ON)。ダイアログを短く保つため、新機能も 3 件に絞る。
        must_read: &[],
        highlights: &[
            HighlightItem {
                title: "ページシークバーにサムネイル列とプレビューが付きました",
                body: "シークバーの上へマウスを置くと、その位置のページがプレビューで出ます。見開きなら開いたときと同じ 2 ページを表示します。現在ページを中心にしたサムネイル列も出せます (既定は非表示)。下部バーのフィルム状ボタン、Shift+S、シークバーを上へドラッグのいずれでも切り替えられ、端の鍵アイコンで固定できます。",
            },
            HighlightItem {
                title: "通常の動画を拡大表示できます",
                body: "再生したまま V を押すと拡大表示に入り、ホイールで拡大縮小、左ドラッグで表示位置を移動できます。上部バーに現在の倍率とリセットボタンが出ます。再生・シーク・音量・画像補正は拡大中もそのまま使えます。",
            },
            HighlightItem {
                title: "右クリックの先頭に「切り取り」「コピー」が並びます",
                body: "実ファイル・実フォルダで、一覧でもフルスクリーンでも出ます。チェック済みがあれば全件が対象です。移動先の何もない場所を右クリックして「貼り付け」すれば、マウスだけでファイルの移動・複製ができます。",
            },
        ],
    },
    VersionHighlights {
        version: AI_PREFETCH_SPREAD_DEFAULT_VERSION,
        must_read: &[HighlightItem {
            title: "見開きの AI・カラー化先読みを広げました",
            body: "次の見開きの両ページを準備できるよう、先読みの既定値を前方 3・後方 2 へ変更しました。旧既定の前方 2 は更新時に一度 3 へ変わります。保存済みの後方値は変更しません。前方 2 へ戻す場合は、環境設定 → パフォーマンス → 先読みで変更できます。",
        }],
        highlights: &[],
    },
    VersionHighlights {
        version: "3.8.0",
        // 末尾の表紙は既定 ON で、更新しただけで見開きの見え方が変わるため必読へ置く。
        // 余白色の既定は従来どおり黒なので新機能側にまとめる。
        must_read: &[HighlightItem {
            title: "見開きの最後に表紙を添えるようになりました",
            body: "「表紙あり」の見開きで先頭と末尾がどちらも単独ページになる本では、最後のページの隣へ先頭の表紙を並べます。表示だけの追加で、ページ数・ページ送り・シークバー・読書位置は変わりません。既定は ON です。環境設定 → 表示 → 閲覧表示 で全体を切り替えられ、本ごとにはフルスクリーンの表示モードメニューから選べます。",
        }],
        highlights: V3_8_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "3.9.0",
        // 既定値も既存の操作の意味も変えていないので必読は無し。別バージョン索引は
        // 既定 OFF の新機能なので新機能側だけで告知する。
        must_read: &[],
        highlights: V3_9_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "3.10.0",
        // 右クリックメニューは設定の置き場所が変わるので必読へ置く (「メニュー構成」を
        // 探しに行った人が見つけられなくなるため)。動画の拡大表示は、既存の V 操作中に
        // 左右パネルが出なくなる = 既存操作の見え方が変わるので同じく必読。
        must_read: &[
            HighlightItem {
                title: "右クリックメニューの項目を並べ替え・非表示にできます",
                body: "一覧とフルスクリーンの右クリックメニューにある mImageViewer の項目を、環境設定 → 表示 →「右クリックメニュー」で並べ替えたり隠したりできます。項目の前の区切り線も指定でき、「確認する表示場面」で実際の見え方を確かめられます。これまでの「表示 → メニュー構成」は「表示 → 通常メニュー」へ名前が変わり、メニューバー側の設定はそちらにあります。Windows の項目・登録した外部ツール・関連付けアプリの並び順は変わりません。",
            },
            HighlightItem {
                title: "動画の拡大表示中は左右のパネルを隠します",
                body: "通常の動画で V を押している間は、画面の端まで動画を動かせるように左右のパネルと呼び出し部分を一時的に隠します。パネルの開閉・固定の設定は保たれ、V で終了すると元に戻ります。あわせて、画面に収まる大きさより小さく (10% まで) 縮小できるようになりました。",
            },
        ],
        highlights: V3_10_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.0.0",
        // 更新後の初回起動で索引を作り直す (= しばらく検索結果が揃わない) ことと、
        // 検索に入る文言の範囲が変わって今までヒットしていた語で出なくなることは、
        // どちらも既存の操作の結果が変わるので必読へ置く。
        must_read: &[
            HighlightItem {
                title: "この版の初回起動でアイテム検索の索引を作り直します",
                body: "アイテム検索 (Ctrl+G) が使う索引の形式が変わったため、更新後の最初の起動で作り直します。お気に入りで索引を有効にしている場所が大きいほど時間がかかり、その間はアイテム検索の結果が揃いません。タグ・★評価・閲覧履歴・サムネイルキャッシュはそのまま残ります。",
            },
            HighlightItem {
                title: "アイテム検索は生成に使われた文言だけを探します",
                body: "これまでは、差し替え前の候補をすべて並べたテンプレートのような、生成に使われたとは限らない文字列も検索の対象でした。そのため実際には使っていない語で画像が引っかかっていました。これからは生成に使われたと確かめられる文言だけを探すので、これまでヒットしていた語で出てこなくなる画像があります。生成情報の表示では、変換前の入力を「未解決の入力」として分けて見られます。",
            },
        ],
        highlights: V4_0_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.1.0",
        // フォルダのサムネイルに選ばれる画像が変わる (= 既存の一覧の見え方が変わる) ので必読へ置く。
        must_read: &[HighlightItem {
            title: "フォルダのサムネイルは直下の画像を優先します",
            body: "これまでは、直下に画像があってもサブフォルダ内の画像をフォルダのサムネイルに選んでいました。これからは直下の画像を優先し、直下に画像が無いときだけサブフォルダの画像や、サムネイルを作成済みの ZIP・PDF を使います。そのため、この版で最初に表示したときにフォルダのサムネイルを 1 度だけ作り直し、今までと違う画像になるフォルダがあります。手動で選んだ画像や動画のコマはそのまま残ります。",
        }],
        highlights: V4_1_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.2.0",
        // 既存のフォルダ一覧に EPUB が並び、ツールバーの候補が増える (= 見え方が変わる) ので必読へ置く。
        must_read: &[
            HighlightItem {
                title: "EPUB が一覧に本として並びます",
                body: "DRM のない EPUB を PDF に変換して読めるようになり、フォルダの一覧に EPUB が本として並ぶようになりました。既定では、まだ変換していない本を開くと確認画面が出て、「変換して開く」で変換してから開きます。同じフォルダに同じ名前の PDF があるときは PDF だけを表示します。EPUB を一覧に出したくない場合は、環境設定の「パフォーマンス → キャッシュ」にある「EPUB の処理」で「無視する」を選んでください。",
            },
            HighlightItem {
                title: "ツールバーの列数とソートの候補が増えました",
                body: "ツールバーの候補を変えていない場合、列数に 11〜20 列を、ソートに「評価（高い順）」「評価（低い順）」を、この版で 1 度だけ加えます。不要な候補は、ツールバーの項目を右クリックして外せます。",
            },
        ],
        highlights: V4_2_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.3.0",
        // リモート接続時の PC 側の動きを告知。通常版では音響調整ボタンの追加も必読へ置く。
        must_read: &[
            HighlightItem {
                title: "リモート接続中は PC の閲覧ウィンドウを閉じます",
                body: "mIV Remote の接続を受け付けると、フルスクリーンや別ウィンドウなど PC 側の閲覧ウィンドウを閉じ、「リモート接続中」の表示だけにします。切断すると一覧に戻ります。閉じた閲覧ウィンドウは元に戻りません。",
            },
            HighlightItem {
                title: "ツールバーに「音響調整」ボタンが加わりました",
                body: "同梱の音響調整 (mIV Sound) を開くボタンです。不要な場合は、ツールバーの項目を右クリックして外せます。",
            },
        ],
        highlights: V4_3_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.4.0",
        // 既定オンで一覧の見た目が変わる位置バーと、起動時の戻り先の変更を必読へ置く。
        must_read: &[
            HighlightItem {
                title: "サムネイルの下端に、前回の読書・再生位置を表示します",
                body: "本は最後に記録したページ位置の割合を、動画・音声は前回の再生位置をバーで表示します。そのため、ファイル名などの表示が少し上へ移ります。環境設定の「表示 → サムネイル」にある「本・動画・音声のサムネイルに前回の位置を表示」でオフにできます。",
            },
            HighlightItem {
                title: "本を直接ページ表示したまま終了したときの、次の起動時の戻り先を変えました",
                body: "「起動時に開く場所」が「前回終了した場所」のとき、本を直接ページ表示で開いていた場合は、開く前の一覧に戻ります。タスクトレイから復帰したときも同じです。読んでいたページは、本を開き直すと続きから読めます。",
            },
        ],
        highlights: V4_4_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.5.0",
        // 分割 RAR の後続巻を開けなくなる操作の変更を必読へ置く。
        must_read: &[HighlightItem {
            title: "分割した RAR は、最初のファイルから開いてください",
            body: "分割した RAR の 2 つ目以降のファイル（part2 以降）を開くと、変換せずに「最初のファイルを開いてください」と案内します。最初のファイル（part1）から開くと、これまでどおり読めます。",
        }],
        highlights: V4_5_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.6.0",
        // ★の絞り込みから外れたときの移動先が前から次に変わったことを必読へ置く。
        must_read: &[HighlightItem {
            title: "★で絞り込みから外れたとき、次の項目へ移るようになりました",
            body: "一覧で★を変えて絞り込みから外れたとき、選択はこれまでの前の項目ではなく次の項目へ移ります。フルスクリーンでも読む順の次のページへ移ります。直後の Ctrl+Z で元に戻せます。",
        }],
        highlights: V4_6_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.7.0",
        // 同名フォルダと本の既定の反転、抽出一覧の単ページ開始、音響調整ボタンの挙動変更を必読へ置く。
        must_read: &[
            HighlightItem {
                title: "同じ名前のフォルダと本が並ぶときは、本を表示するようになりました",
                body: "環境設定の「ファイル処理 → 同名ファイル」で「本を表示」「フォルダを表示」「両方表示」を選べます。これまでの既定ではフォルダを表示していたので、元の見え方に戻すには「フォルダを表示」を選んでください。",
            },
            HighlightItem {
                title: "検索や絞り込みで集めた一覧は、単ページから開きます",
                body: "Ctrl+G・タグ・★・スマートフォルダ・コレクションなどの一覧をフルスクリーンで開くと、毎回単ページから始まります。2〜5 を押すと、その間だけ見開きで読めます。",
            },
            HighlightItem {
                title: "音響調整の窓がタスクバーに出るようになり、ボタンでは閉じなくなりました",
                body: "音響調整ボタンは窓を前面に出すだけになりました。窓はタイトルバーの × で閉じます。タスクバーに出さない場合は、環境設定の「動画・音声 → 動画」でオフにします。",
            },
        ],
        highlights: V4_7_HIGHLIGHTS,
    },
    VersionHighlights {
        version: "4.8.0",
        // スライドショーのボタンと設定の場所、メニュー外側のクリックの挙動変更を必読へ置く。
        must_read: &[
            HighlightItem {
                title: "スライドショーのボタンで、すぐに開始・停止するようになりました",
                body: "閲覧中の上部のホバーバーにある再生ボタンを押すと、設定済みの内容ですぐにスライドショーを始め、もう一度押すと止まります。ページ送りの間隔などの設定は、上部の「…」→「スライドショー」から変更します。",
            },
            HighlightItem {
                title: "メニューを開いているとき、外側のクリックはメニューを閉じるだけになりました",
                body: "メニューやパネルを開いた状態で外側をクリックしても、背面の画像は動かず、メニューが閉じるだけです。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "補正をかけたページでも、ページめくりがなめらかに",
                body: "次のページを先に用意しておくので、補正をかけた解像度の高いページでも、めくり始めに止まらなくなりました。前のページへ戻るときも、少し間を置けばなめらかに戻ります。",
            },
            HighlightItem {
                title: "AVIF 画像を追加インストールなしで表示",
                body: "Windows のコーデックで表示できなかった AVIF も開けます。透過・色・表示向きも正しく扱います。",
            },
            HighlightItem {
                title: "レーティングに「本を優先」する操作",
                body: "本の閲覧中は開いている本全体に、本ではない画像や動画では表示中の項目に★を付けます。標準のキーはないので、「操作カスタマイズ」の「レーティング」で割り当ててください。",
            },
            HighlightItem {
                title: "前後移動のループと、通知の表示時間",
                body: "環境設定の「表示 → 閲覧表示 → 前後移動」で、先頭と末尾をループできます (既定は OFF)。「全体設定」では、通知の表示時間を「短い」「標準」「長い」から選べます。",
            },
        ],
    },
    VersionHighlights {
        version: "4.9.0",
        // 操作・既定の変更は無いので必読は空。新しい操作と表示の追加だけを並べる。
        must_read: &[],
        highlights: &[
            HighlightItem {
                title: "O キーで本のページを一覧表示",
                body: "閲覧中に O を押すと、本のページを並べて表示し、選んだページへ移れます。上部の「…」→「ページ一覧の表示切替」からも開けます。Esc か O で元のページに戻ります。",
            },
            HighlightItem {
                title: "一覧の並び順で前後の本へ (Ctrl+Shift+↑↓)",
                body: "通常のフォルダ一覧で絞り込み・並べ替えをした順に、次の本・前の本を開きます。Ctrl+↑↓ はこれまでどおりフォルダツリーの順です。",
            },
            HighlightItem {
                title: "検索欄をツールバーに常に表示",
                body: "コンテナ検索・現在地の絞り込み・アイテム検索・Everything 検索の入力欄を、ツールバーの空き領域の右クリックから個別に表示できます。",
            },
            HighlightItem {
                title: "Everything 検索の結果にフォルダも表示",
                body: "Ctrl+R の結果に、ファイルに加えてフォルダも並び、そのまま開けます。",
            },
        ],
    },
    VersionHighlights {
        version: "4.10.0",
        // 保存済みの「トリムなし」の扱いが変わるので必読に置く。全体設定が OFF のままなら表示は変わらない。
        must_read: &[HighlightItem {
            title: "表示トリムの「トリムなし」は「全体設定に従う」になりました",
            body: "これまで本ごとに「トリムなし」にしていた本は、新しい「全体設定に従う」として扱います。\
                   環境設定の「表示 → 閲覧表示」で「自動余白カットを標準で有効にする」をオンにしたあと、\
                   余白を詰めたくない本は、その本で「トリムなし」を選び直してください。\
                   全体設定がオフのままなら、表示は変わりません。",
        }],
        highlights: &[
            HighlightItem {
                title: "キーで段階的に拡大・縮小",
                body: "画像の閲覧中に . で拡大、, で縮小します (テンキーの + / - も使えます)。1 回で 1.25 倍ずつ、画面の中央を基準に変わります。",
            },
            HighlightItem {
                title: "Ctrl+Space を押しながら左右ドラッグで拡大・縮小",
                body: "押し始めた位置を中心に、右へ動かすと拡大、左へ動かすと縮小します。ペンタブレットでも使いやすく、消しゴムなどの編集中にも描かずに使えます。",
            },
            HighlightItem {
                title: "通常のフォルダでもページめくり",
                body: "ページめくりのアニメーションを、フォルダの画像でも使えます。消しゴムなどで編集したページは、めくっている間から編集後の絵になります。",
            },
            HighlightItem {
                title: "動画のデインターレースを手動で切り替え",
                body: "動画の上部バーの「…」から、開いている間だけ「自動 / 常に有効 / 無効」を選べます。自動の判定で横縞が残る動画に使えます。",
            },
        ],
    },
    VersionHighlights {
        version: "4.11.0",
        // 別ウィンドウを閉じたときにメインの一覧が移らなくなるのは、リリース済みの動きの変更なので必読に置く。
        must_read: &[HighlightItem {
            title: "別ウィンドウを閉じても、メインの一覧は移りません",
            body: "複数ウィンドウモードの別ウィンドウや、メインと切り離された動画・音声のウィンドウを閉じても、\
                   メインの一覧・選択・スクロール位置はそのまま残ります。これまでのように、閉じた本の親フォルダへ\
                   メインが移ることはありません。別ウィンドウで追加したブックマークは、ブックマーク一覧に反映されます。",
        }],
        highlights: &[
            HighlightItem {
                title: "サムネイルの左上に種類アイコン",
                body: "フォルダ・書庫・PDF・画像・動画・音声を形で示し、背景色を 4 つのグループで色分けします。環境設定 → 表示 → サムネイルの「サムネイルに種類アイコンを表示する」で非表示にできます。",
            },
            HighlightItem {
                title: "コレクションのサムネイルを保存",
                body: "コレクションを開き直したときや、スクロールで戻ったときに、サムネイルを作り直さずに表示します。",
            },
            HighlightItem {
                title: "実際の親フォルダへ移動",
                body: "閲覧履歴や検索から開いた本の、実際の置き場所へ移ります。操作カスタマイズで割り当てるか、フォルダバーの「フォルダ:」の右クリックからボタンを表示して使います。",
            },
            HighlightItem {
                title: "描いたマスクで囲んだ内側をバケツで塗る",
                body: "消しゴム・伏せ字・補正のバケツで「範囲の基準」を「描いたマスク」にすると、筆や図形で描いた輪郭の内側を塗れます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.0.0",
        // 音響調整のプリセット共有の終了と、アイテム検索の索引の作り直しは、リリース済みの動きの変更なので必読に置く。
        must_read: &[
            HighlightItem {
                title: "「変換」「動画」メニューを「ツール」にまとめました",
                body: "ZIP への変換と動画のアップスケールは「ツール」へ移動しました。AI 説明文の作成と作成状況もここから開けます。",
            },
            HighlightItem {
                title: "音響調整は mImageViewer 用の「mIV Sound」になりました",
                body: "設定やプリセットは mImageViewer のデータフォルダに保存し、これまでのデータは最初の起動で一度だけ引き継ぎます。\
                       DAW で使う EffeTune Mixwright やデスクトップ版の EffeTune とはプリセットを共有しなくなりました。\
                       行き来するときは、プリセットの書き出し・読み込みを使ってください。",
            },
            HighlightItem {
                title: "アイテム検索の索引を作り直しています",
                body: "AI 説明文で探せるようにするため、更新後の最初の起動でアイテム検索 (Ctrl+G) の索引を作り直します。\
                       作り直している間は、検索の結果が揃わないことがあります。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "AI アプリから mImageViewer のライブラリを検索・整理",
                body: "「設定」→「AI 連携…」で Claude Desktop や ChatGPT (Codex) を登録すると、ふだんの言葉で検索やタグ付けを頼めます。既定では無効です。",
            },
            HighlightItem {
                title: "画像や本の表紙から AI で説明文を作る",
                body: "一覧で右クリックして「AI 説明文を作る」を選びます。PC の中で作り、説明文でアイテム検索 (Ctrl+G) から探せます。",
            },
            HighlightItem {
                title: "音声から音楽ビデオを作成",
                body: "音声ファイルを右クリックして「音楽ビデオを作成」を選ぶと、画像・スペクトラム・歌詞などを重ねた MP4 を作れます。",
            },
            HighlightItem {
                title: "音響調整に歌詞と「mIV Original」の表示",
                body: "再生中の曲の歌詞をビジュアライザーに再生に合わせて表示します。ポータブル版でも音響調整を使えるようになりました。",
            },
        ],
    },
    VersionHighlights {
        version: "5.1.0",
        // 書庫内のフォルダを開いたときの動きは、「ページを表示」を選んでいる利用者にとってリリース済みの動きの変更なので必読に置く。
        must_read: &[HighlightItem {
            title: "書庫の中のフォルダも、ページを直接開くようになりました",
            body: "「開いたとき、ページを表示」を選んでいる場合、ZIP などの書庫の中にあるフォルダや入れ子の書庫も、ページのある階層を直接開きます。\
                   読んだ本を閉じると、その本を選んだ書庫内の一覧へ戻ります。",
        }],
        highlights: &[
            HighlightItem {
                title: "写真やイラストを立体的に見る「3D 写真」",
                body: "画像の表示中に D または上部バーの「3D」を押すと、PC 内の AI で奥行きを推定して立体的に動かします。GIF・APNG・MP4 にも書き出せます。",
            },
            HighlightItem {
                title: "ページ切替後の表示位置を「読み始め」に",
                body: "環境設定 → 表示 → 閲覧表示で選ぶと、はみ出す画像を上端や読む方向の端から表示します。",
            },
            HighlightItem {
                title: "フォルダ・書庫を種類のアイコンで表示",
                body: "環境設定 → 表示 → サムネイルで、代表画像の代わりに種類のアイコンを並べられます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.2.0",
        // 検索中に別の場所へ移ると検索が閉じるのはリリース済みの動きの変更、検索語の保存は既定オンの新しい保存なので必読に置く。
        must_read: &[
            HighlightItem {
                title: "検索中に別の場所へ移ると、検索を終了するようになりました",
                body: "検索中にアドレス欄・フォルダペイン・お気に入り・本棚などから別の場所へ移ると、検索を終了します。\
                       移動後は Esc で検索結果へは戻らず、← で検索前の場所へ戻ります。検索結果の項目から本やフォルダを開く操作では、これまでどおり検索を続けます。",
            },
            HighlightItem {
                title: "検索欄で使った検索語を PC 内に保存するようになりました",
                body: "保存は既定でオンで、4 種類の検索ごとに最近の 20 件を覚え、入力欄の右端の ▼ か ↓ で選び直せます。\
                       保存しない場合は、環境設定 → ライブラリ → 履歴と復元の「検索欄の入力履歴を保存する」をオフにして OK を押してください。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "本の表紙の一部分を代表サムネイルに",
                body: "本のタイルを右クリックして「代表サムネの範囲を指定…」で範囲を選べます。つながった表紙から表表紙を自動で切り出す設定も加えました (環境設定 → 表示 → サムネイル、既定はオフ)。",
            },
            HighlightItem {
                title: "一覧の項目の名前で検索",
                body: "項目を右クリックして「名前で検索」を選ぶと、名前を検索欄に入れます。語を直してから Enter で検索できます。",
            },
            HighlightItem {
                title: "F12 の別ウィンドウでも 3D 写真",
                body: "一覧と連動する別ウィンドウでも D で 3D 写真を使えます。3D 写真パネルは見出し 1 行に折りたためます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.2.1",
        // 自動切り出しの綴じ方向が「横連結の方向」から専用設定 (既定 右綴じ) に変わるのは、v5.2.0 でオンにした人の結果が変わる既定の変更なので必読に置く。
        must_read: &[HighlightItem {
            title: "表紙の自動切り出しの綴じ方向を、専用の設定で選ぶようにしました",
            body: "環境設定 → 表示 → サムネイルの「綴じ方向」で右綴じ・左綴じを選びます (既定は右綴じ)。\
                   閲覧表示の「横連結の方向」は使わなくなったので、v5.2.0 で自動切り出しをオンにしていた場合も右綴じとして判定し直します。\
                   左綴じの本を主に読む場合は「左綴じ」に変えてください。",
        }],
        highlights: &[HighlightItem {
            title: "表表紙を自動で切り出せる本を大きく増やしました",
            body: "境目が見つからない表紙でも、本文のページの形から表表紙の位置を決めて切り出します。画像フォルダの本も対象にできます (既定はオフ)。",
        }],
    },
    VersionHighlights {
        version: "5.3.0",
        // ドラッグや拡大・縮小で動かしたページをクリックで送らなくなるのは、クリックの操作の変更なので必読に置く (§1.745)。
        must_read: &[HighlightItem {
            title: "画像を動かした後のクリックでは、ページを送らないようにしました",
            body: "フルスクリーンで画像をドラッグで動かしたり拡大・縮小したりした後は、クリックでページを送りません。\
                   ダブルクリックで表示を戻すと、またクリックで送れます。動かしていないページは、これまでどおりクリックで送ります。",
        }],
        highlights: &[
            HighlightItem {
                title: "動画・音声の文字起こし",
                body: "PC 内の AI で、話し言葉を時刻つきの文字にできます。「ツール」→「文字起こしを作る」で作り、アイテム検索で話された言葉から探せます。",
            },
            HighlightItem {
                title: "見開きのまま 1 ページだけ戻る・進む",
                body: "1–2 ページから 2–3 ページの見開きへ送れます。標準キーはないので、操作カスタマイズで割り当ててください。",
            },
        ],
    },
    VersionHighlights {
        version: "5.4.0",
        // タグビュー・コレクションから開いた本で、前後の本へ移る先が変わるのは操作の変更なので必読に置く (§1.802・§1.763)。
        must_read: &[HighlightItem {
            title: "タグビューやコレクションから開いた本では、その並び順の前後の本へ移ります",
            body: "Ctrl+↑↓ と Ctrl+PageUp / PageDown で、タグの結果やコレクションの並び順の前後の本へ移ります。\
                   これまでは、実際のフォルダの前後へ移ることがありました。ZIP / PDF だけを含むフォルダは飛ばします。",
        }],
        highlights: &[
            HighlightItem {
                title: "ページ内スクロールと N 字スクロール",
                body: "環境設定で、上下キーとホイールをページ内のスクロールに切り替えられます。K / J でページの中を N 字 (または Z 字) の順に読み進められます。",
            },
            HighlightItem {
                title: "3D 写真のままスライドショー",
                body: "次のページの奥行きを先に準備して、3D 写真のまま切り替えます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.5.0",
        // タグビューの欄を空にしたときに元のフォルダへ戻らなくなるのは操作の変更なので必読に置く (Ctrl+T の入力の修正)。
        must_read: &[HighlightItem {
            title: "タグビューの検索欄を空にしても、元のフォルダへは戻りません",
            body: "結果が出たあとに検索欄を空にすると、タグビューのまま空の一覧を表示します。\
                   元のフォルダへは Esc か × でタグビューを閉じると戻ります。",
        }],
        highlights: &[
            HighlightItem {
                title: "動画・音声を長さで並べ替え・絞り込み",
                body: "ソートで長さの短い順・長い順を選べ、絞り込みバーの「長さ」で再生時間の範囲を指定して絞れます。",
            },
            HighlightItem {
                title: "フォルダツリーへドラッグして移動・コピー",
                body: "左のフォルダツリーへファイルやフォルダをドラッグして、移動・コピーできます。ツリーの右クリックから貼り付けもできます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.7.0",
        // ドライブを切り替える操作カスタマイズのキーの動きが変わるのは操作の変更なので必読に置く (§1.793 Q2)。
        must_read: &[HighlightItem {
            title: "ドライブを切り替えるキーの動きが少し変わりました",
            body: "「ドライブ C: の最後の場所へ切り替える」などのキーは、ツールバーのドライブ欄と同じ処理になりました。\
                   一覧が切り替わるのが少し遅れます。フルスクリーンから使うと、先にフルスクリーンを閉じます。",
        }],
        highlights: &[
            HighlightItem {
                title: "ブラウザで見ている画像を mIV で開く",
                body: "Chrome 用の拡張機能「mIV で見る」を入れ、環境設定 → 起動と連携 → ブラウザ連携をオンにすると、画像を右クリックして mIV の窓で開けます。",
            },
            HighlightItem {
                title: "本のページ数の表示とページ数順",
                body: "本のサムネイルの右下にページ数を表示し、ソートでページ数の少ない順・多い順を選べます。表示は環境設定 → 表示 → サムネイルで切り替えられます。",
            },
            HighlightItem {
                title: "3D 写真のまま拡大・回転",
                body: "3D 写真の動きを続けたまま、拡大・縮小・パン・回転できます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.8.0",
        must_read: &[],
        highlights: &[
            HighlightItem {
                title: "ヘルプの「AI で調べる」",
                body: "ヘルプメニューから、案内の文を入れた AI の会話を開いて mIV の使い方を質問できます。AI 連携に登録した Claude Desktop・ChatGPT があれば、そのアプリで開きます。",
            },
            HighlightItem {
                title: "音響調整の Headphone EQ",
                body: "音響調整に、ヘッドホンの測定データから補正する Headphone EQ が加わりました。機種を検索したときだけ、測定データを取得します。",
            },
            HighlightItem {
                title: "一括エクスポートの強化",
                body: "一覧からの一括エクスポートで、形式・品質・サイズ・保存先・同じ名前の扱い・透かしを選べ、設定をプリセットとして保存できます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.9.0",
        must_read: &[
            HighlightItem {
                title: "Ctrl+Shift+左ドラッグは写真の傾けになりました",
                body: "1 ページ表示の静止画では、Ctrl+Shift+左ドラッグで写真を板のように傾けます。自由な角度の回転は、これまでどおり Ctrl+左ドラッグで使えます。",
            },
            HighlightItem {
                title: "フォルダの読み込み中に押したキーは、読み込み後に押し直してください",
                body: "フォルダを開く・親へ戻るなどの読み込み中も画面が止まらなくなった代わりに、その間に押したキーは新しい一覧に渡しません。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "画像の結合",
                body: "一覧で選んだ画像を、配置・隙間・枠線・番号や説明を選んで 1 枚の画像に結合できます。右クリックの「画像を結合...」から使います。",
            },
            HighlightItem {
                title: "顔の自動検出でマスクを作成",
                body: "消しゴム・隠蔽加工・補正レイヤーの［自動検出…］で、顔の範囲をマスクに加えられます。検出は PC 内で行います。",
            },
            HighlightItem {
                title: "フォルダの手動順・魚眼ズーム・操作のスクリプト",
                body: "フォルダごとにファイルを好きな順に並べて覚えられます。静止画の魚眼ズーム (Ctrl+Shift+ホイール) と、操作を組み合わせるスクリプトも加わりました。",
            },
        ],
    },
    VersionHighlights {
        version: "5.10.0",
        must_read: &[HighlightItem {
            title: "★固定の一覧でフォルダへ移る間のページ送りは、読み込み後に押し直してください",
            body: "★固定の一覧でフォルダへ移るとき、読み込みの間も画面が止まらなくなった代わりに、その間に押したページ送りは受け付けません。読み込み中は「移動先を読み込み中…」と表示します。",
        }],
        highlights: &[
            HighlightItem {
                title: "白黒漫画モデル (MangaJaNai)",
                body: "AI アップスケールで、漫画向けの高画質化モデル MangaJaNai を使えます。補正パネルの「白黒漫画モデル」で選びます。モデル (約 0.48 GB) は別に取得します。",
            },
            HighlightItem {
                title: "色覚シミュレーション",
                body: "補正パネルの「フィルタ」タブで、色の見え方が異なる場合の見え方を、表示だけで再現します。標準のキーは Ctrl+Alt+V です。",
            },
        ],
    },
    VersionHighlights {
        version: "5.11.0",
        must_read: &[HighlightItem {
            title: "見開きでの補正のショートカットは、2 ページの両方にかかります",
            body: "見開きで AI アップスケールなどの補正のショートカット (U・N・T、保存スロットの Ctrl+数字・Ctrl+Alt+数字、Q など) を使うと、表示中の 2 ページに同じ変更を適用します。これまでは片方のページにだけかかっていました。",
        }],
        highlights: &[
            HighlightItem {
                title: "AI でタグを付ける",
                body: "一覧で画像や本を選び、右クリックまたは「ツール」メニューの「AI でタグを付ける」で、PC 内の AI がタグと内容の区分を付けます。モデル (約 0.84 GB) は初回に取得します。",
            },
            HighlightItem {
                title: "白黒漫画モデルを TensorRT で",
                body: "TensorRT を使っているとき、環境設定の「白黒漫画モデル」から TensorRT 用のエンジン (約 1.13 GB) を追加すると、白黒漫画モデルを速く処理できます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.12.0",
        must_read: &[
            HighlightItem {
                title: "内容の区分の絞り込みは、絞り込みのツールバーへ移りました",
                body: "上部のツールバーの内容の区分のボタンを外し、絞り込みのツールバーのプルダウンにしました。「絞り込み:」を右クリックして「内容の区分」を選ぶと表示できます。",
            },
            HighlightItem {
                title: "白黒漫画モデルに濃淡の自動補正が掛かります",
                body: "白黒漫画モデルで処理するページは、濃い所を黒、白い所を白に引き伸ばしてから処理します (初期値 100%)。補正パネルの白黒漫画モデルの欄で 0% にすると、これまでと同じ処理になります。",
            },
        ],
        highlights: &[HighlightItem {
            title: "白黒漫画モデルのサイズ上限",
            body: "環境設定の「パフォーマンス → 先読み」の「AI 処理のサイズ上限」で、白黒漫画モデルの上限を別に選べます (初期値 4096 x 2048 未満)。高さ 2048px 以上のページも処理できます。",
        }],
    },
    VersionHighlights {
        version: "5.13.0",
        must_read: &[
            HighlightItem {
                title: "フォルダの AI タグ付け・AI 説明文は、サブフォルダの中まで処理します",
                body: "フォルダを選んで「AI でタグを付ける」「AI 説明文を作る」を実行すると、サブフォルダの中の画像や本まで処理します。始める前に件数を表示するので、確かめてから始めてください。",
            },
            HighlightItem {
                title: "補正レイヤーの被写体マスクは、作るたびに数秒かかります",
                body: "GPU メモリを空けるため、被写体マスクのモデルはマスクを作り終えるたびに解放します。次にマスクを作るときは、モデルの読み込みで数秒かかります。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "見開きでも魚眼ズームと傾け",
                body: "見開きの左右のページを 1 枚の板のようにまとめて、魚眼ズーム (Ctrl+Shift+ホイール) と傾け (Ctrl+Shift+左ドラッグ) を使えます。",
            },
            HighlightItem {
                title: "フォルダのサムネイルに最大 4 枚",
                body: "環境設定 → ライブラリ → フォルダ・ファイルの「表示する枚数」で「最大 4 枚」を選ぶと、フォルダの中の画像を 2×2 に並べて表示します。",
            },
        ],
    },
    VersionHighlights {
        version: "5.14.0",
        must_read: &[],
        highlights: &[
            HighlightItem {
                title: "チェックした画像をパラパラ再生",
                body: "一覧で画像を 2 枚以上チェックし、右クリックまたは「ツール」メニューの「パラパラ再生...」を選ぶと、パラパラ漫画のように続けて再生します。再生画面の「書き出し…」で MP4・GIF に保存できます。",
            },
            HighlightItem {
                title: "未変換の EPUB にも表紙",
                body: "PDF へ変換していない EPUB も、一覧のサムネイルに本の中の表紙画像を表示します。",
            },
        ],
    },
    VersionHighlights {
        version: "5.15.0",
        must_read: &[
            HighlightItem {
                title: "場所欄のクリックは移動になりました",
                body: "フォルダバーの場所欄は、階層ごとのボタンで表示します。階層名をクリックするとその場所へ移動します。\
                       パスを入力するときは、階層ボタンの右の空いた部分をクリックしてください。",
            },
            HighlightItem {
                title: "本棚の中へはエクスポートできません",
                body: "画像のエクスポート (Ctrl+E) で、本棚の中 (本棚のルート、本のフォルダ、その下のサブフォルダ) には書き出せなくなりました。\
                       保存先は本棚の外を選んでください。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "場所の階層からフォルダを選ぶ",
                body: "場所欄の各階層の右の ▶ から、その下のフォルダや ZIP・PDF・EPUB などをメニューで選べます。",
            },
            HighlightItem {
                title: "名前の一部を使う",
                body: "一覧の右クリックの「名前の一部を使う…」で、名前から選んだ文字を検索・コピー・タグ付けに使えます。",
            },
        ],
    },
    VersionHighlights {
        version: "5.16.0",
        must_read: &[],
        highlights: &[HighlightItem {
            title: "末尾から次の本へ進む",
            body: "環境設定 → 閲覧表示 の「先頭 / 末尾でさらに送ったとき」で「末尾から次のフォルダ・本へ進む」を選ぶと、\
                   最後のページでさらに送ったとき、Ctrl+↓ と同じ順で次のフォルダや本を開きます。",
        }],
    },
    VersionHighlights {
        version: "6.0.0",
        must_read: &[HighlightItem {
            title: "一覧で回転した動画は、再生でも回ります",
            body: "一覧の右クリックの「右に回転」などで回した動画は、再生画面でも同じ向きで表示します。\
                   再生中は R で右に、Shift+R で左に回せます。\
                   保存・コピーした静止画と本へ追加する画像にも、この向きが反映されます。",
        }],
        highlights: &[
            HighlightItem {
                title: "付箋ボード",
                body: "画像を「付箋」としてデスクトップに置き、ほかのアプリの横や上で資料として見られます。\
                       メインの「ツール」→「付箋ボード」から始めます。付箋の並びはボードとして保存し、切り替えられます。",
            },
            HighlightItem {
                title: "AI 着色",
                body: "補正パネルのカラー化で「AI 着色 (Sana)」を選ぶと、白黒の漫画やイラストに AI で色を付けます。\
                       DirectML で動く GPU と追加モデルが必要です (環境設定の「AI 着色モデル」から追加できます)。",
            },
            HighlightItem {
                title: "左右反転して表示",
                body: "「…」の「左右反転」、または右クリックの「左右反転して表示」で、画像や動画を左右反転して表示します。\
                       ダンスの練習のように、映像を鏡に映した向きで見たいときに使えます。元のファイルは変わりません。\
                       既定のキーはないので、必要なら環境設定のキーの設定で割り当ててください。",
            },
            HighlightItem {
                title: "ページ数で絞り込む",
                body: "絞り込みの「ページ数」で、本や画像フォルダをページ数の区分 (〜10、11〜20、21〜50、51〜100、101〜200、201〜) で絞り込めます。",
            },
            HighlightItem {
                title: "場所欄からドライブを選ぶ",
                body: "場所欄の左端の ▶ から、ドライブを選んで移動できます。",
            },
            HighlightItem {
                title: "検索の入力を消すボタン",
                body: "Ctrl+S・Ctrl+G・タグビューの検索欄の × で、検索を閉じずに入力だけを消せます。\
                       入力の途中では検索せず、入力が止まってから探します。",
            },
        ],
    },
    VersionHighlights {
        version: ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION,
        must_read: &[HighlightItem {
            title: "書庫のキャッシュを確認せずに作るのを既定にしました",
            body: "7z・LZH と、ソリッド圧縮などで直接読めない RAR を開くときの既定を「確認せずキャッシュを作成する」に変えました。\
                   作り終わるまで進み具合を表示し、その間は他の本を開けません。\
                   これまで「確認してからキャッシュを作成する」にしていた場合も切り替えました\
                   (「無視する」にしていた場合は変わりません)。\
                   確認に戻すには、環境設定 → パフォーマンス → キャッシュの\
                   「RAR / 7z / LZH の処理」で選び直してください。",
        }],
        highlights: &[],
    },
    VersionHighlights {
        version: "6.5.0",
        must_read: &[HighlightItem {
            title: "動画のサムネイルにマウスを止めると再生します",
            body: "一覧で動画のサムネイルにマウスを少し止めると、音声なしで中身を繰り返し再生します。マウスを離すと元のサムネイルに戻ります。\
                   重いと感じたときや不要なときは、環境設定 → 表示 → サムネイルの\
                   「動画のサムネイルにマウスを乗せると、音声なしで再生する」をオフにしてください。",
        }],
        highlights: &[
            HighlightItem {
                title: "マニュアルに質問する",
                body: "ヘルプメニューの「マニュアルに質問する…」で、知りたいことを書くと関連するマニュアルの場所を表示します。\
                       質問は端末内で検索し、外部へ送りません。",
            },
            HighlightItem {
                title: "AI 着色に V6 を追加",
                body: "補正パネルのカラー化で「AI 着色 (V6・色差)」「AI 着色 (V6・RGB)」を選べます。\
                       モデルは環境設定の「AI 着色モデル」から追加します。",
            },
            HighlightItem {
                title: "先頭から前の本へ戻る",
                body: "環境設定 → 閲覧表示 の「先頭 / 末尾でさらに送ったとき」で「先頭から前、末尾から次のフォルダ・本へ移る」を選ぶと、\
                       先頭でさらに戻ったとき、前のフォルダや本を最後のページから開きます。",
            },
        ],
    },
    VersionHighlights {
        version: "6.6.0",
        must_read: &[HighlightItem {
            title: "音楽の画面のクリックが、再生 / 一時停止になりました",
            body: "音楽の画面で鍵盤・スペクトラム・余白をクリックすると、動画と同じく再生 / 一時停止します。\
                   以前は前後のファイルへの移動でした。波形のクリックは今までどおり再生位置の移動です。\
                   環境設定 → 動画 の「動画・音楽の画面のクリックで再生 / 一時停止する」でオフにできます。",
        }],
        highlights: &[
            HighlightItem {
                title: "全画面の左パネルを固定",
                body: "画像補正・ブックマーク・文字起こしなどの左パネルも、鍵ボタンで固定できます。\
                       画像・映像・波形に重ならず、ファイルを移っても開いたままです。右の情報パネルと同時に固定できます。",
            },
            HighlightItem {
                title: "AI アップスケールが崩れたときのお知らせ",
                body: "結果が明らかに崩れたときに、一覧に戻ったところでお知らせします。不具合の報告に使える文をコピーできます。",
            },
        ],
    },
    VersionHighlights {
        version: "6.7.0",
        must_read: &[HighlightItem {
            title: "シークバーの上のホイールで、カーソルが左右に動くようになりました",
            body: "動画・音楽のシークバーの上でホイールを回すと、マウスのカーソルが左右に動き、クリックするとその位置へ移ります。\
                   シークバーの上のホイールでは、前後のファイルへの移動や音量の変更はできなくなりました。\
                   向きと幅は 環境設定 → 動画 で変えられます。",
        }],
        highlights: &[
            HighlightItem {
                title: "本棚の本に動画を追加",
                body: "一覧で選んだ動画を本に追加し、画像と一緒に並べられます。\
                       ループアニメーションとパラパラ再生も、本へ直接書き出せます。",
            },
            HighlightItem {
                title: "ランダムな順番のスライドショー",
                body: "環境設定 → 表示 → スライドショー の「順番」で選べます。一覧に見えている画像を順不同に 1 回ずつ表示します。",
            },
            HighlightItem {
                title: "使っていない AI モデルを GPU メモリから外す",
                body: "AI の機能を 5 分間使わなかったときと、タスクトレイに入れたときに、自動で外します。\
                       次に使うときは、1〜3 秒ほどの読み込みが入ります。",
            },
        ],
    },
    VersionHighlights {
        version: "6.8.0",
        must_read: &[
            HighlightItem {
                title: "操作カスタマイズの画面を作り直しました",
                body: "キー・マウス・ジェスチャ・リングの割り当てを、1 つの画面で変えられます。今の割り当ては引き継ぎます。\
                       キーの置き換えはなくなり、いらないキーを外してから追加します。\
                       同じ画面に同じ形のジェスチャを 2 つ以上登録していた場合は、働いていた最初の 1 つだけを残します。",
            },
            HighlightItem {
                title: "割り当てた矢印キーが優先されます",
                body: "画像・動画・音楽を見ているとき、矢印キーに割り当てた操作が、ページ送りやシークより優先して働きます。\
                       元の動きに戻すには、その矢印の割り当てを外してください。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "Shift+Space で、別のウィンドウの音楽や動画を一時停止",
                body: "一覧や画像を見たまま、別のウィンドウで流している音楽や動画を一時停止・再開できます。\
                       Shift+Space をほかの操作に割り当てている場合は、その割り当てが優先されます。",
            },
            HighlightItem {
                title: "音響調整に新しい効果と 3D のビジュアライザー",
                body: "Pitch Correction、Swing、Mode Swap、Speaker Virtualizer などの効果が加わりました。\
                       ビジュアライザーの初めの表示は 3D になり、これまでの表示は「mIV Original 2D」で選べます。",
            },
        ],
    },
    VersionHighlights {
        version: "6.9.0",
        must_read: &[HighlightItem {
            title: "見ている画面へファイルを落とすと、そのファイルを開きます",
            body: "画像や動画を見ている画面へ落とすと、一覧のフォルダへコピーせずに、そのファイルを開きます。\
                   コピーしたいときは、一覧を表示してから落としてください。",
        }],
        highlights: &[
            HighlightItem {
                title: "並べ替えの「シャッフル」",
                body: "フォルダや検索結果などの一覧を、ランダムな順で見られます。もう一度選ぶと混ぜ直します。",
            },
            HighlightItem {
                title: "本に追加したページから「元の場所へ移動」",
                body: "本の一覧で右クリックすると選べます。この版より前に追加したページでは使えません。",
            },
            HighlightItem {
                title: "画像と動画を、決めた数だけまとめて送る操作",
                body: "小・中・大の 3 種類があり、枚数とフレーム数は環境設定で変えられます。\
                       最初はキーがないので、操作カスタマイズで割り当ててください。",
            },
        ],
    },
    VersionHighlights {
        version: "6.10.0",
        must_read: &[
            HighlightItem {
                title: "お気に入りの編集画面が変わりました",
                body: "左の一覧でお気に入りを選び、右側で設定を変えます。複数を選ぶと、変えた項目だけがまとめて変わります。\
                       常駐や起動時の確認などは「索引と常駐」タブにあります。",
            },
            HighlightItem {
                title: "「製本の管理」で削除した本は、ごみ箱へ移動します",
                body: "これまでは、ごみ箱に入らずに消えていました。一覧でフォルダを削除したときと同じ動きです。",
            },
        ],
        highlights: &[
            HighlightItem {
                title: "操作していない間に、サムネイルや AI タグなどを用意",
                body: "メニュー「お気に入り」→「編集」で、お気に入りごとにオンにします。最初はすべてオフです。",
            },
            HighlightItem {
                title: "Windows の起動時から、タスクトレイに常駐",
                body: "お気に入りの編集画面の「索引と常駐」でオンにします。最初はオフです。",
            },
            HighlightItem {
                title: "画像と動画が混ざったフォルダでも、ページ一覧とサムネイルの列",
                body: "並ぶのは画像だけです。画像を見ているときの番号と総数は、動画も含めて数えます。",
            },
        ],
    },
    VersionHighlights {
        version: "6.11.0",
        must_read: &[HighlightItem {
            title: "音量ノーマライズは、小窓のチェックでオフにします",
            body: "下のバーの「Norm」を押すと、オンになって小窓が開きます。オフにするには、小窓のチェックを外します。\
                   動画の「Norm」を右クリックしてオフにする操作は無くなりました。",
        }],
        highlights: &[
            HighlightItem {
                title: "曲や動画の音を歌と楽器に分けて、音量を変える",
                body: "再生中に下のバーの「Part」を押します。最初に追加モデルの取得が必要で、使える GPU に条件があります。",
            },
            HighlightItem {
                title: "PSD・CLIP STUDIO PAINT・Krita などのファイルを表示",
                body: "ファイルに保存されている完成の絵を表示します。同じ名前の PNG や JPEG があるときは、最初の設定では PNG や JPEG のほうを表示します。",
            },
            HighlightItem {
                title: "静かな所を持ち上げる音量ノーマライズと、0.05 倍刻みの再生速度",
                body: "どちらも、下のバーのボタンを押すと出るつまみで調整します。",
            },
        ],
    },
];

#[cfg(test)]
mod tests {
    #[test]
    fn archive_auto_1078_unknown_saved_notices_start_at_archive_change_even_on_future_versions() {
        let origin = UpgradeOrigin::UnknownSaved;
        assert_eq!(origin.previous_version(), Some("0.0.0"));
        assert!(grid_click_selection_explorer_upgrade_required(
            origin,
            ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION
        ));
        assert!(ai_prefetch_spread_default_upgrade_required(
            origin,
            ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION
        ));
        assert!(archive_auto_convert_default_upgrade_required(
            origin,
            ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION
        ));

        let baseline = origin.notice_acknowledgement_baseline(ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION);
        assert_eq!(
            versions(&highlights_to_show(
                Some(baseline),
                ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION,
                table()
            )),
            [ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION],
        );
        assert_eq!(origin.notice_acknowledgement_baseline("6.4.0"), baseline);
        // An entry added after the archive release is also selected by the unchanged selector.
        let mut future_table = table().to_vec();
        future_table.push(VersionHighlights {
            version: "6.4.0",
            must_read: &[],
            highlights: &[],
        });
        assert_eq!(
            versions(&highlights_to_show(Some(baseline), "6.4.0", &future_table)),
            [ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION, "6.4.0"],
        );
    }

    #[test]
    fn archive_auto_1078_origin_uses_boot_source_and_shares_all_notice_boundaries() {
        use crate::settings_db::BootSource;
        for source in [
            BootSource::CleanInstall,
            BootSource::LoadedExistingDb,
            BootSource::MigratedFromJson,
            BootSource::RestoredFromDbBackup,
            BootSource::FailedFallbackDefault,
            BootSource::IncompatibleSettings,
        ] {
            for previous in [
                None,
                Some("0.8.2"),
                Some("6.2.9"),
                Some("6.3.0"),
                Some("invalid"),
            ] {
                let origin = UpgradeOrigin::from_boot_source(source, previous);
                let saved = matches!(
                    source,
                    BootSource::LoadedExistingDb
                        | BootSource::MigratedFromJson
                        | BootSource::RestoredFromDbBackup
                );
                assert_eq!(
                    origin,
                    if saved {
                        previous.map_or(UpgradeOrigin::UnknownSaved, UpgradeOrigin::Version)
                    } else {
                        UpgradeOrigin::CleanInstall
                    }
                );
                assert_eq!(
                    origin.notice_acknowledgement_baseline(ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION),
                    if saved {
                        previous.unwrap_or_else(|| {
                            UpgradeOrigin::UnknownSaved.notice_acknowledgement_baseline(
                                ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION,
                            )
                        })
                    } else {
                        ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION
                    }
                );
                for current in [
                    "2.8.0", "2.9.0", "3.7.0", "6.2.9", "6.3.0", "6.4.0", "invalid",
                ] {
                    let entries = highlights_to_show(origin.previous_version(), current, table());
                    for (version, required) in [
                        (
                            GRID_CLICK_SELECTION_EXPLORER_VERSION,
                            grid_click_selection_explorer_upgrade_required(origin, current),
                        ),
                        (
                            AI_PREFETCH_SPREAD_DEFAULT_VERSION,
                            ai_prefetch_spread_default_upgrade_required(origin, current),
                        ),
                        (
                            ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION,
                            archive_auto_convert_default_upgrade_required(origin, current),
                        ),
                    ] {
                        assert_eq!(
                            required,
                            entries.iter().any(|entry| entry.version == version),
                            "source={source:?}, previous={previous:?}, current={current}"
                        );
                    }
                }
            }
        }
        assert!(archive_auto_convert_default_upgrade_required(
            UpgradeOrigin::UnknownSaved,
            ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION
        ));
        assert!(archive_auto_convert_default_upgrade_required(
            UpgradeOrigin::Version("6.2.9"),
            ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION
        ));
        assert!(!archive_auto_convert_default_upgrade_required(
            UpgradeOrigin::Version(ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION),
            "6.4.0"
        ));
    }

    #[test]
    fn archive_auto_1078_notice_uses_migration_version_and_explains_how_to_restore_confirmation() {
        let entries = for_version(ARCHIVE_AUTO_CONVERT_DEFAULT_VERSION, table());
        assert_eq!(entries.len(), 1);
        let notice = entries[0]
            .must_read
            .iter()
            .find(|item| item.title.contains("書庫のキャッシュ"))
            .unwrap();
        for text in [
            "7z・LZH と、ソリッド圧縮などで直接読めない RAR",
            "確認せずキャッシュを作成する",
            "進み具合",
            "他の本を開けません",
            "無視する",
            "環境設定 → パフォーマンス → キャッシュ",
            "RAR / 7z / LZH の処理",
        ] {
            assert!(notice.body.contains(text), "missing notice text: {text}");
        }
    }

    use super::*;

    const T: &[VersionHighlights] = &[
        VersionHighlights {
            version: "1.0.0",
            must_read: &[],
            highlights: &[],
        },
        VersionHighlights {
            version: "1.5.0",
            must_read: &[],
            highlights: &[],
        },
        VersionHighlights {
            version: "2.0.0",
            must_read: &[],
            highlights: &[],
        },
        VersionHighlights {
            version: "2.2.0",
            must_read: &[],
            highlights: &[],
        },
    ];

    fn versions(v: &[&VersionHighlights]) -> Vec<&'static str> {
        v.iter().map(|e| e.version).collect()
    }

    #[test]
    fn fresh_install_shows_nothing() {
        assert!(highlights_to_show(None, "2.0.0", T).is_empty());
    }

    #[test]
    fn same_version_shows_nothing() {
        assert!(highlights_to_show(Some("2.0.0"), "2.0.0", T).is_empty());
    }

    #[test]
    fn downgrade_shows_nothing() {
        assert!(highlights_to_show(Some("2.0.0"), "1.5.0", T).is_empty());
    }

    #[test]
    fn single_step_shows_one() {
        // 1.5.0 → 2.0.0: (1.5.0, 2.0.0] = {2.0.0}
        assert_eq!(
            versions(&highlights_to_show(Some("1.5.0"), "2.0.0", T)),
            ["2.0.0"]
        );
    }

    #[test]
    fn multi_step_accumulates_in_order() {
        // 0.9.0 → 2.0.0: (0.9.0, 2.0.0] = {1.0.0, 1.5.0, 2.0.0} 昇順
        assert_eq!(
            versions(&highlights_to_show(Some("0.9.0"), "2.0.0", T)),
            ["1.0.0", "1.5.0", "2.0.0"]
        );
    }

    #[test]
    fn excludes_versions_above_current() {
        // 1.0.0 → 1.5.0: (1.0.0, 1.5.0] = {1.5.0} (2.0.0 は current 超なので除外)
        assert_eq!(
            versions(&highlights_to_show(Some("1.0.0"), "1.5.0", T)),
            ["1.5.0"]
        );
    }

    #[test]
    fn unparseable_prev_shows_nothing() {
        assert!(highlights_to_show(Some("garbage"), "2.0.0", T).is_empty());
    }

    #[test]
    fn unparseable_current_shows_nothing() {
        assert!(highlights_to_show(Some("1.0.0"), "not-a-version", T).is_empty());
    }

    #[test]
    fn empty_table_shows_nothing() {
        assert!(highlights_to_show(Some("0.9.0"), "2.0.0", &[]).is_empty());
    }

    #[test]
    fn prerelease_suffix_is_ignored() {
        // 旧 last_seen_version に "2.0.0-prev" のような値が来ても落ちない。
        assert!(highlights_to_show(Some("2.0.0-prev"), "2.0.0", T).is_empty());
        assert_eq!(
            versions(&highlights_to_show(Some("1.5.0-rc1"), "2.0.0", T)),
            ["2.0.0"]
        );
    }

    #[test]
    fn for_version_picks_exact() {
        assert_eq!(versions(&for_version("2.0.0", T)), ["2.0.0"]);
        assert_eq!(versions(&for_version("2.0", T)), ["2.0.0"]);
        assert!(for_version("9.9.9", T).is_empty());
    }

    #[test]
    fn latest_not_newer_than_skips_future_entries() {
        assert_eq!(latest_not_newer_than("0.9.0", T).map(|e| e.version), None);
        assert_eq!(
            latest_not_newer_than("2.1.0", T).map(|e| e.version),
            Some("2.0.0")
        );
        assert_eq!(
            latest_not_newer_than("2.2.0", T).map(|e| e.version),
            Some("2.2.0")
        );
        assert_eq!(latest_not_newer_than("garbage", T).map(|e| e.version), None);
    }

    #[test]
    fn v2_9_grid_selection_upgrade_uses_the_highlight_selection_condition() {
        for (prev, current) in [
            (None, "2.9.0"),
            (Some("2.8.0"), "2.8.1"),
            (Some("2.8.0"), "2.9.0"),
            (Some("2.8.0"), "3.0.0"),
            (Some("2.9.0"), "3.0.0"),
            (Some("3.0.0"), "2.9.0"),
            (Some("invalid"), "2.9.0"),
        ] {
            let highlight_selected = highlights_to_show(prev, current, table())
                .iter()
                .any(|entry| entry.version == GRID_CLICK_SELECTION_EXPLORER_VERSION);
            assert_eq!(
                grid_click_selection_explorer_upgrade_required(
                    prev.map_or(UpgradeOrigin::CleanInstall, UpgradeOrigin::Version),
                    current,
                ),
                highlight_selected,
                "prev={prev:?}, current={current}"
            );
        }
    }

    #[test]
    fn v3_7_ai_prefetch_upgrade_uses_the_highlight_selection_condition() {
        for (prev, current) in [
            (None, "3.7.0"),
            (Some("3.6.0"), "3.6.0"),
            (Some("3.6.0"), "3.7.0"),
            (Some("3.6.0"), "3.8.0"),
            (Some("3.7.0"), "3.8.0"),
            (Some("3.8.0"), "3.7.0"),
            (Some("invalid"), "3.7.0"),
        ] {
            let highlight_selected = highlights_to_show(prev, current, table())
                .iter()
                .any(|entry| entry.version == AI_PREFETCH_SPREAD_DEFAULT_VERSION);
            assert_eq!(
                ai_prefetch_spread_default_upgrade_required(
                    prev.map_or(UpgradeOrigin::CleanInstall, UpgradeOrigin::Version),
                    current,
                ),
                highlight_selected,
                "prev={prev:?}, current={current}"
            );
        }
    }

    #[test]
    fn embedded_table_contains_v3_7_ai_prefetch_must_read_entry() {
        let entries = for_version(AI_PREFETCH_SPREAD_DEFAULT_VERSION, table());
        assert_eq!(versions(&entries), [AI_PREFETCH_SPREAD_DEFAULT_VERSION]);
        let entry = entries[0];
        assert!(entry.highlights.is_empty());
        let notice = entry
            .must_read
            .iter()
            .find(|item| item.title.contains("AI・カラー化先読み"))
            .expect("v3.7.0 must announce the final-pipeline prefetch default change");
        assert!(notice.body.contains("前方 3・後方 2"));
        assert!(notice.body.contains("旧既定の前方 2"));
        assert!(notice.body.contains("保存済みの後方値は変更しません"));
    }

    #[test]
    fn similar_search_is_announced_by_the_version_that_shipped_it() {
        // v3.8.0 は休止したまま出荷したので、この版の告知に別バージョン索引は出ない。
        // v3.8.0 から上げた利用者は v3.9.0 のエントリしか見ないため、告知はそちらが持つ。
        let v3_8 = table()
            .iter()
            .find(|entry| entry.version == "3.8.0")
            .expect("v3.8.0 entry");
        assert_eq!(v3_8.highlights.len(), 2);
        assert!(
            v3_8.highlights
                .iter()
                .all(|item| !item.title.contains("別バージョン"))
        );
        assert!(
            v3_8.highlights
                .iter()
                .any(|item| item.title.contains("余白色"))
        );
        assert!(
            v3_8.highlights
                .iter()
                .any(|item| item.title.contains("マウスボタン"))
        );

        let v3_9 = table()
            .iter()
            .find(|entry| entry.version == "3.9.0")
            .expect("v3.9.0 entry");
        assert!(v3_9.must_read.is_empty());
        assert!(
            v3_9.highlights
                .iter()
                .any(|item| item.title.contains("別バージョン"))
        );
        assert!(
            crate::similar_index::PRODUCT_SIMILAR_FEATURE_CAPABILITY.is_enabled(),
            "v3.9.0 announces the feature, so the product build must actually have it"
        );

        let upgraded = highlights_to_show(Some("3.8.0"), "3.9.0", table());
        assert_eq!(
            versions(&upgraded),
            ["3.9.0"],
            "a v3.8.0 user must be told about the feature on the first v3.9.0 launch"
        );
    }

    #[test]
    fn embedded_table_contains_v2_9_0_must_read_entry() {
        let entries = for_version(GRID_CLICK_SELECTION_EXPLORER_VERSION, table());
        assert_eq!(versions(&entries), [GRID_CLICK_SELECTION_EXPLORER_VERSION]);
        let entry = entries[0];
        // 選択方式の一度きりの切替はこの must_read の存在で告知される (settings.rs の移行判定と
        // 対になる)。同じバージョンに別の must_read が増えても壊れないよう、件数ではなく
        // 「その項目があること」を固定する。
        let selection_notice = entry
            .must_read
            .iter()
            .find(|item| item.title.contains("チェックを解除"))
            .expect("v2.9.0 must announce the grid click selection switch");
        assert!(selection_notice.body.contains("エクスプローラーと同じ動作"));
        assert!(selection_notice.body.contains("チェック方式"));
    }

    #[test]
    fn embedded_table_contains_v2_9_1_must_read_entries() {
        // v2.9.1 は修正リリースだが、既定動作が 3 つ変わっている (Tab / 名前ダイアログ /
        // トレイ格納中の再生継続)。新機能が無いので `highlights` は空で、告知は must_read
        // だけで成立することを固定する。
        let entries = for_version("2.9.1", table());
        assert_eq!(versions(&entries), ["2.9.1"]);
        let entry = entries[0];
        assert!(entry.highlights.is_empty());
        for expected in ["Tab キー", "Windows の画面", "タスクトレイ"] {
            assert!(
                entry
                    .must_read
                    .iter()
                    .any(|item| item.title.contains(expected)),
                "v2.9.1 must announce the {expected} default change"
            );
        }
    }

    #[test]
    fn v2_9_1_is_announced_when_upgrading_from_v2_9_0() {
        // patch 版でもテーブルに載せた以上は更新後初回起動で出ること (parse_version が
        // patch を無視していないことの回帰ガード)。
        let entries = highlights_to_show(Some("2.9.0"), "2.9.1", table());
        assert_eq!(versions(&entries), ["2.9.1"]);
    }

    #[test]
    fn embedded_table_contains_v2_2_0_entry() {
        let entries = for_version("2.2.0", table());
        assert_eq!(versions(&entries), ["2.2.0"]);
        let entry = entries[0];
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("ショートカット一覧"))
        );
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("メニュー構成"))
        );
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("サブフォルダ"))
        );
    }

    #[test]
    fn embedded_table_contains_v2_3_0_entry() {
        let entries = for_version("2.3.0", table());
        assert_eq!(versions(&entries), ["2.3.0"]);
        let entry = entries[0];
        assert_eq!(entry.must_read.len(), 1);
        assert_eq!(
            entry.must_read[0].title,
            "削除するとレーティング・タグ・補正などのデータも一緒に消えます"
        );
        assert_eq!(
            entry.must_read[0].body,
            "これまでは、画像や動画を削除しても、その画像に付けていたレーティング・タグ・補正・\
             回転などのデータが残ってしまうことがありました。今回から、削除するとこれらのデータも\
             一緒に消えます (ごみ箱から戻しても、これらのデータは戻りません)。\
             以前の削除で残ったままになっているデータは、「設定 → サムネイルキャッシュ管理 →\
             メタデータを整理…」でまとめて掃除できます。★の件数が実際のファイル数と合わない場合\
             などにお使いください。\
             ※ 取り外し中の外付けドライブや、接続できないネットワークドライブのデータは、\
             誤って消さないよう対象外にします。"
        );
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("音楽"))
        );
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("複数ウィンドウ"))
        );
        // 通知は 2 件 (音楽 / 複数ウィンドウ) に絞る方針。
        assert_eq!(entry.highlights.len(), 2);
    }

    #[test]
    fn embedded_table_contains_v2_4_0_book_page_order_notice() {
        let entries = for_version("2.4.0", table());
        assert_eq!(versions(&entries), ["2.4.0"]);
        let entry = entries[0];
        assert!(
            entry
                .must_read
                .iter()
                .any(|item| item.title == "本のページはファイル名順で進みます"),
            "§1.14 の告知は v2.4.0 の must_read に入れる"
        );
        assert!(
            entry
                .must_read
                .iter()
                .any(|item| item.title.contains("パネル操作"))
        );
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("クリック表示"))
        );
        let click_to_show = entry
            .highlights
            .iter()
            .find(|item| item.title.contains("クリック表示"))
            .expect("クリック表示モードの highlights がある");
        assert!(click_to_show.body.contains("別のファイルへ移動すると"));
        assert!(!click_to_show.body.contains("入り直したりしても維持"));
    }

    /// 本文は egui が折り返すので、文字列自体に連続空白があってはならない。
    ///
    /// v2.12.0 追加時に行継続のバックスラッシュが失われ、ソースのインデント 23 個が
    /// そのまま本文へ焼き込まれて、実機のダイアログで改行位置が崩れた。表示を目で見ないと
    /// 分からない壊れ方なので、テーブル全体を機械的に検査する。
    #[test]
    fn highlight_text_has_no_baked_in_whitespace_runs() {
        for entry in table() {
            for item in entry.must_read.iter().chain(entry.highlights.iter()) {
                for (label, text) in [("title", item.title), ("body", item.body)] {
                    assert!(
                        !text.contains("  "),
                        "v{} の {label} に連続空白がある (行継続の抜け): {text:?}",
                        entry.version
                    );
                    assert!(
                        !text.chars().any(char::is_control),
                        "v{} の {label} に制御文字がある: {text:?}",
                        entry.version
                    );
                }
            }
        }
    }

    #[test]
    fn embedded_table_contains_v2_12_0_entries() {
        let entries = for_version("2.12.0", table());
        assert_eq!(versions(&entries), ["2.12.0"]);
        let entry = entries[0];
        // 既定と操作が変わったものだけを必読へ置き、新機能は下段に分ける。
        assert_eq!(entry.must_read.len(), 2);
        assert!(entry.must_read[0].body.contains("シャープ拡大"));
        assert!(entry.must_read[1].body.contains("無制限"));
        assert_eq!(entry.highlights.len(), 3);
        assert!(entry.highlights[0].body.contains("Alt"));
    }

    #[test]
    fn embedded_table_contains_v2_11_0_must_read_entries() {
        let entries = for_version("2.11.0", table());
        assert_eq!(versions(&entries), ["2.11.0"]);
        let entry = entries[0];
        assert!(entry.highlights.is_empty());
        assert_eq!(entry.must_read.len(), 2);
        assert!(entry.must_read[0].body.contains("1対1"));
        assert!(entry.must_read[0].body.contains("拡大縮小"));
        assert!(entry.must_read[1].body.contains("縮小時のなめらかさ"));
    }

    #[test]
    fn embedded_table_contains_v3_2_0_folder_thumb_sort_notice() {
        let entries = for_version("3.2.0", table());
        assert_eq!(versions(&entries), ["3.2.0"]);
        let entry = entries[0];
        // 既定が変わるものはすべて must_read にある (highlights へ落ちていない)。
        for keyword in ["代表画像", "バケツ", "消しゴム"] {
            assert!(
                entry
                    .must_read
                    .iter()
                    .any(|item| item.title.contains(keyword)),
                "v3.2.0 must announce the changed default for {keyword}"
            );
        }
        let notice = entry
            .must_read
            .iter()
            .find(|item| item.title.contains("代表画像"))
            .expect("v3.2.0 must announce the folder thumbnail default change");
        assert!(
            notice
                .body
                .contains("環境設定 → フォルダ・ファイル → 「代表画像の選択基準」")
        );
        assert!(notice.body.contains("番号（昇順）"));
    }

    #[test]
    fn v4_3_notices_match_distribution_flavor() {
        let entries = for_version("4.3.0", table());
        assert_eq!(versions(&entries), ["4.3.0"]);
        let entry = entries[0];
        assert_eq!(entry.must_read.len(), 2);
        assert_eq!(entry.highlights.len(), 3);
        assert!(
            entry
                .must_read
                .iter()
                .any(|item| item.title.contains("リモート接続中"))
        );
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("音声トラック"))
        );
        assert!(
            entry
                .highlights
                .iter()
                .any(|item| item.title.contains("長さ"))
        );

        for items in [entry.must_read, entry.highlights] {
            let announces_effetune = items
                .iter()
                .any(|item| item.title.contains("音響調整") || item.body.contains("mIV Sound"));
            assert!(announces_effetune);
        }
    }

    #[test]
    fn embedded_table_is_parseable() {
        // 出荷テーブルの version はすべてパースできること (authoring ミス検出)。
        for e in table() {
            assert!(
                parse_version(e.version).is_some(),
                "version {:?} がパースできない",
                e.version
            );
        }
    }
}
