# スライドショーのランダム再生 (§1.1198) 設計

設計の正本 (2026-12-23)。再生順・表示単位・移動要求の所有規則を定める。

**実装済み、実装レビューと実機確認は未実施**

## 1. 仕様

- 現在画像から、絞り込み後の一覧の静止画を1枚ずつ1回表示する。ループは巡ごとに並べ直し、2枚以上なら直前の画像を続けない。
- ランダム再生中は、見開き表示でも 1 ページずつ表示する (2026-12-23 利用者決定、統括経由)
- 設定「順番: 一覧順 / ランダム」。既定は一覧順。本の中は従来の一覧順と見開き表示を維持する。
- 停止すると今の画像に留まり、一覧順・元の表示設定に戻る。次のフォルダへ進む場合は外側の順を変えず、中の静止画だけを並べ替える。

## 2. 列と鍵

items・visible_indices・保存データは並べ替えない。静止画の鍵は画像パス、書庫の入れ物とentry、PDFの入れ物とページ番号。同一パスの行はitems行順の出現番号で区別し、同一世代の絞り込みで番号を変えない。
順位は固定のhash(seed, key)。firstとlastはそれぞれOption<Key>1つで、開始画像を先頭、必要なら前巡末尾を末尾へ移す。次巡はShuffleRound { from_seed, seed, last }と列を同時に計算し、要求内で再利用する。
増減後の残存する鍵の前後は維持する。世代をまたぐ重複行の対応、および★のUndo元がパスだけで保存される場合は、どの行へ戻るかを保証しない。現在位置より前へ増えた画像は次巡で出る。

## 3. context と寿命

SlideshowShuffleは既存の再生状態と同じviewer contextが所有する。ViewerContextBundleのswap・fork・parkに従い、兄弟の列・cache・revisionを変更しない。detached専用のflagではない。
通常フレームの更新は主contextの先頭とactive contextのmount直後に置き、先読み・ゲームパッドより先に行う。Resume::Contextもbegin_retained_shift_readoptionの先頭で更新する。設定確定・一覧採用はその境界で更新し、fullscreen準備やretained shift pollでは重ねない。
有効列または実効表示モードが変わるとrevision、navigation cache、表示layout、spread step、ページ一覧、連続スクロールのanchorを同じ採用境界で更新する。画像を移す正規化は行わない。

## 4. 規則 A〜E

### A. 並べ替えた列の間は単ページ

唯一の判定はslideshow_shuffle_active()。viewer_sequence_order()が並べ替えた列を返す条件と一致し、古いitems世代の列は無効とする。
trueの間は表示単位を作る入口の実効modeをSingleとし、回転・相方を読まず全ページを1枚の中央表示にする。表紙補完・左右寄せ・ずらし・spread_stepを適用しない。settingsと保存済みspread_modeは書き換えない。
先読み・最終描画・めくり・連続スクロール・ページ一覧・シークも同じ単位を使う。次巡専用の見開き構成は作らない。抽出一覧のZIP/PDFの許可も対象ページ1枚だけを照会する。
抽出一覧は対象。本の構成を採用した一覧とBookScopeのArchive・Document・CompiledFolderは対象外。自動全画面のImageFolderは対象。残りはphysical_page_order_locked_with_still_images(..., false)で判定し、分類入力が変わった採用境界で再計算する。
本へ入る・出る場合も同じ述語だけで表示単位を選ぶ。動画・音声からの移動とEOFは一覧順、タイマーは静止画列の先頭から続ける。

### B. ランダム停止時の移動取消し

retire_slideshow_playbackは再生状態だけを片付ける。移動要求・保持・lockは操作しない。S等のトグル停止とSpaceだけがstop_slideshow_by_userを呼ぶ。有効な並べ替え列のときだけ、同じ画面のCollection Manualと継続待ち、FullscreenNavigation・ContinuousSeek・Slideshowの許可待ち、sidecarのdeferred_fullscreen、めくりの演出・着地待ちを取り消す。自動要求は既存の停止入口で終える。保持を終了するのは取り消したページ移動自身のDisplayだけ。別フォルダ・DFS・外側移動の継続と保持・lockを残す。
manual_shuffleの受付時保持は行わず、順位は処理時の状態から決める。停止後の新しい手動入力は一覧順。一覧順の停止は差分前の動作を保つ。

### C. Hidden

並べ替えた列なら、その静止画列 (次巡なら候補巡) の前方を1枚ずつ探す。spreadのナビゲーション計算・表示cacheを使わない。尽きたら通常自動送りと共通の末尾処理へ渡し、次巡の先頭からも全件Hiddenなら停止する。
許可照会は対象1枚のSingle・Full demandを直接作る。Hidden・検査除外後に前巡末尾が実先頭になる場合だけround.lastへ記録し末尾へ回す。可視画像が1枚だけなら同じ画像でよい。手動の端はfinish_manual_page_navigation_at_edgeへ渡し、Wrapは初めて端を越える際にnavigation_originへ起点を保存し、起点の手前か2回目の端で終える。全画面は閉じない。
一覧順のHidden処理・直接復帰対象はa5077255aのまま。動画を含む見開きでの差分前からの挙動を、この変更で修正しない。

### D. Collection

rootが載っている場合はinstalled_items_generation等でitemsとpreparedの対応を証明し、visible entry ID集合だけを母集団にする。載っていない場合は従来の全件。cacheの入力と次巡にも同じ集合を使う。
自動送りの準備中に集合が変わった場合は、既存の要求有効性確認で要求を捨てる。outer=falseのSlideshowでownerが今も有効な場合だけ次の間隔を設定する。送り先を決め直さず、昇格時には元rootの集合検査情報を外す。
workerは今巡の残りと次巡を同じ要求で検査し、検査済みIDを除外する。全滅なら製品poll経路で再生を止めpending・lockを片付ける。次巡は実際の着地でfrom_seedを照合して採用する。

### E. 開始画像

begin_slideshow_playback(start_idx)へ確定した画像idxを渡す。今の画像からの開始は今のidx、open後の再開 (次フォルダ・snapshot・deferred open・DFS) はその対象idxを渡す。
sidecarでopenが遅れfullscreen_idxが無くても、先に選んだ対象を先頭に固定する。予定・anchorは従来の各呼び出し元で設定し、snapshot再開は予定を新設しない。
次フォルダの初回画像は、明示leafがなく本でないときだけ共通helperで静止画から選ぶ。探索・DFS・通常の許可・normal_fullscreen_entry_candidate自体は変更しない。
ランダムから外側へ自動で進む非同期要求は、受付成功で再生を退役し、既存要求へ再開指定を渡す。同期着地後と受付拒否では退役しない。一覧順の再開判定は維持する。自動・手動のフォルダ移動は退役前の実際の単ページを保持に取り、ロック中の連打は既存の保持を使う。
保存済みずらしの取得・復元・記憶設定切替の保存はランダム中も一覧順で行う。表示への適用だけspread_shift_anchor_idxで止め、ずらす操作の拒否は残す。

## 5. その他の読み口

読書位置・しおり・履歴・record_book_resumeの番号、一覧のソート、動画・音声のEOFは一覧順。静止画の移動、表示、先読み、ページ番号、シーク、削除・★絞り込み後の隣は有効列を使う。変更前の有効列の次、なければ前の残存静止画を選ぶ。
NextFolderの起点は外側の順の持ち主が決める。Collectionは元順の最後の静止画、snapshotの静止画leafはsnapshot順の最後の静止画leaf。ランダムの非媒体ownerからは動画・音声leafを飛ばす。入れ物ownerと一覧順は従来どおり。
mIV RemoteとShift+上下のファイル名スタック操作は変更しない。

## 6. 採らなかった案

- 見開きのまま2枚並べる: 無作為の2枚に組の意味が薄く、開始・次巡・許可・非表示の組み合わせが増える。
- itemsやvisible_indicesを並べ替える: 一覧・保存順の所有へ漏れる。
- 着地で行き先を選び直す: 許可・先読み・演出と食い違う。
- 行を逐次照合・rollbackする: 同じ種と鍵から計算できる。
- 停止後も手動順位を保持する: 累積分の保持も必要になるため、ランダム停止で一括取消しとする。

## 7. 設定と検証

SlideshowOrder { List, Random }をserde(default)で読む。未リリース設定の移行は不要。環境設定と全画面「…」の間隔の次へ順番を置く。新しいキーは足さない。
説明: 「ランダムでは、一覧の画像を 1 枚ずつ順不同に表示します (見開き表示でも 1 枚ずつ)。本の中のページは順番どおりです」
純粋関数の全件・重複・巡境界に加え、見開き・表紙設定で3巡各1枚、開始/停止の設定不変と見開き復元、本との出入り、開始時の回転参照なし、累積要求取消し、一覧順互換、Collection全滅poll、遅延した3枚以上の子フォルダを検証対象とする。
