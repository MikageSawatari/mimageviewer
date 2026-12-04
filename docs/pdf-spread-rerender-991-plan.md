# §1.991 PDF の見開きを拡大したとき、相方のページも描き直す — 設計

- 状態: 実装済み、独立レビュー ACCEPT (`fe91e5f7b`、別の GPT-6.1 Sol / xhigh、指摘 P2 3 件と試験で見つかった優先度の昇格の 1 件を修正後)。関連テスト 1,576 件成功 (同コミット)。サブ PC での実機確認は未実施 (2026-12-04、設計担当 ClaudeCode Opus 5.5)。実装 = Codex GPT-6.1 Sol / high。
- バックログ: [next-release-backlog.md](next-release-backlog.md) §1.991。v5.14.0 の範囲 (利用者決定 2026-12-04)。

## 1. 観測と原因

- 観測 (サブ PC2 の perf ログを §1.944 の担当が読んだもの。粗さが目で分かるかは未確認):
  見開きの PDF で魚眼に入って大きく寄ったとき、描き直されたのは左ページ (1597 → 1813 px) だけで、
  右ページは 1188 px のままだった。
- 原因 (コード): 拡大時の描き直し `maybe_rerender_pdf(zoom)` (`src/ui_fullscreen.rs`) は
  `fullscreen_idx` の 1 ページだけに `request_pdf_rerender(idx, zoom, true)` を出す。
  見開きの相方は、等倍の表示解像度合わせ (`ensure_pdf_display_resolution(partner, ..)`、
  毎フレーム) にしか乗らない。2D の見開きで普通に拡大したとき (ホイール・キー・ピンチ・
  ゲームパッド・ナビゲーター) も、魚眼 (平面ビュー) に入ったときも、同じ `maybe_rerender_pdf` を通る。
- 見開きの導入時からの既存の制限で、§1.944 の退行ではない。
  指定倍率フィット (`SpecifiedScale`) は、表示中の各ページの画面上の大きさから作る絶対需要
  (`reconcile_specified_pdf_demand_with_overrides` → `request_pdf_absolute_demand`) を持っており、
  相方も描き直される。欠けているのは旧 4 方式 (ページ全体・幅・高さ・原寸) だけ。

## 2. 方針

`maybe_rerender_pdf` の対象を「`fullscreen_idx` 1 ページ」から「**いま画面に出ている表示単位の
PDF ページ** (= `fullscreen_idx` と `displayed_spread_partner(fullscreen_idx)`)」へ広げる。
相方にも同じ `zoom` で `request_pdf_rerender(partner, zoom, true)` を出す。

- 見開きの 2D 拡大では `fs_zoom` が見開き全体に一様に掛かるので、相方に同じ倍率を使うのは
  今の左ページの扱いと同じ式になる (各ページの基準長辺 `pdf_display_render_long_edge_for_idx` ×
  倍率、8192 と raster native で上限)。新しい倍率の算出はしない。
- 相方の判定は既存の `displayed_spread_partner` (= `page_is_displayed_now` と同じ正本) を使い、
  別の「相方」の綴りを作らない。記録済みの見開きを優先し、fallback は
  `current_permitted_paged_composition` の権限投影後の組を使う。片側 Hidden は単ページ、
  Checking / 全 Hidden は相方なし。提示要求の取得・保持・poll はしない。
- 毎フレームの fit 要求は最低解像度の需要として扱う。`ensure_pdf_display_resolution` は
  同じ source の生きた Critical pending PDF 再レンダが fit 以上なら発行しない (左右とも)。共有入口の
  合流・置換規則は変えず、明示的な縮小ズームは大きな pending を置き換えられる。
- 新しい状態・要求表・世代は足さない。要求の合流・取り消し・失敗記録・完了の採用・GPU アップロード
  (`fs_upload_backlog` の 1 フレーム 1 枚) は、すべて既存の `request_pdf_rerender_at_target` と
  `fs_pending` (idx ごと) の仕組みに乗る。相方の要求は `page_is_displayed_now` により scheduler でも
  High になる。

### 2.1 相方へ広げない場合 (今の挙動を維持)

`maybe_rerender_pdf` の既存の早期 return (Depth、連結読み) は今のまま。さらに次では相方へ広げない。

| 状態 | 理由 |
| --- | --- |
| 分析モード (`analysis_mode`、倍率は `analysis_zoom`) | 分析の倍率は分析表示の 1 枚のもの。相方の表示倍率ではない |
| 指定倍率フィット (`SpecifiedScale`) | 相方は絶対需要が所有している。旧方式の要求を足すと同じページに 2 つの所有者ができ、進行中の要求を互いに置き換える |
| Z (ZipPla 風ズーム、`fs_zoom_mode_effective`) / パノラマ | Z とパノラマの拡大は `maybe_rerender_pdf` を通らない (見開き Z の描き直しは §4 の別件) |
| 単ページ表示・相方が PDF でない | 相方がいない |

指定倍率フィットのときに `fullscreen_idx` 自身へ旧方式の要求が出る既存の挙動 (入力経路の
`maybe_rerender_pdf` は fit 方式を見ていない) は、今回は変えない。実装担当は、これが絶対需要と
衝突しているか (進行中を置き換え合うか) をコードで確かめて報告する。直すかどうかは設計担当が決める。

## 3. 同じ状態を作る側・使う側と lifecycle

| 経路 | 今回の扱い |
| --- | --- |
| 作る側: `maybe_rerender_pdf` の全呼び出し元 (ホイール、キー、ピンチ終了、ゲームパッド、ナビゲーター、ドラッグ拡大の終了、平面ビューの出入り、リセット、Depth 解除後の再開、単ページ描画の `note_legacy`) | 全部が同じ関数を通るので、関数の中で一度だけ広げる。呼び出し元ごとに足さない |
| 作る側: `ensure_pdf_display_resolution` (current / partner、毎フレーム) | 同じ source・取消前・Critical・target ≥ fit の pending、または同じ idx の backlog があれば共通 helper で発行を保留。Normal pending は共有入口で一度 Critical へ置換。backlog は先に採用／棄却し、次フレームに採用済み raster の不足を再判定 |
| 表示中判定: `displayed_spread_partner` / `page_is_displayed_now` | 記録済み見開き優先、fallback は権限投影後の組。`resolve_visible_spread_pair` とその出力等の消費側は変更しない |
| 使う側: `fs_pending[idx]` の合流 (同じ source・同じ長辺は取り消さない) | 変更しない。左右は別 idx なので互いに取り消さない |
| 完了・失敗: `poll` → `fs_upload_backlog` → `fs_cache`、失敗は `pdf_rerender_failures` | 変更しない。相方も同じ入口で採用・失敗記録される |
| 切り替え (ページ送り)・閉じる・items 差し替え・世代破棄 | 既存の pending 取り消し・先読み窓の整理がそのまま相方の要求にも効く (左ページの拡大描き直しと同じ扱い) |
| 複数 viewer context (detached) | `maybe_rerender_pdf` は context ごとに入れ替わる自分の field だけを読む。detached の述語・viewport・入力配送は触らない |

## 4. 範囲外 (報告のみ)

- 見開きの Z (ZipPla 風ズーム) では左右とも描き直さない ([display-pipeline.md](display-pipeline.md) の
  「既知の制限」)。今回の対象 (魚眼・2D の普通の拡大) には含めない。必要なら別項目で扱う。

## 5. 計装

サブ PC で左右とも描き直されたことを perf ログで確かめられるよう、`request_pdf_rerender_at_target_with_priority`
が実際に worker を出したとき (合流・既存キャッシュで返したときは出さない) に perf イベント
`pdf` / `rerender_request` (perf key、`target_px`、`priority`) を、worker の完了時に
`pdf` / `rerender_done` (perf key、`target_px`、`w`、`h`) を出す。perf が無効なら何もしない。

## 6. テスト

`PdfRerenderRequestProbe` を使う状態遷移テスト (`src/app/tests.rs` の既存の描き直しテストの並び):

1. 見開き (左右とも PDF) で `maybe_rerender_pdf(2.0)` → 左右の idx に要求が 1 件ずつ、各ページの基準長辺 × 2 の target。
2. 同じ倍率でもう一度呼んでも、進行中の要求を取り消さない (左右とも pending がそのまま)。
3. 単ページ表示では `fullscreen_idx` だけ。
4. 分析モード・指定倍率フィットでは相方に要求が出ない。
5. 相方が PDF でない見開き (画像 + PDF) では PDF のほうだけ。
6. 相方の要求の scheduler 優先度が High。
7. 平面ビューへの移行でも左右に要求が出る。
8. 小さい cached raster で拡大要求後に fit を照合しても、左右の pending / cancel token を維持。
   pending なし・小さい pending・取消済み・異なる source では fit を発行し、明示的な縮小は大きい pending を置換。
9. 抽出結果の片側 Hidden は相方なし・可視側だけ要求、両 Allowed は左右要求。
   Checking / 全 Hidden も相方なし。繰り返し照会で提示需要・判断・Checking の相関を変えない。
   GPU を使わない同等 fixture を `src/app/tests.rs` に置き、全 §1.991 テストは
   `test(/pdf_spread_partner_rerender/)` で選べる。
10. 他 idx の upload が先行して相方の拡大結果が backlog に残っても fit を発行しない。
    通常完了と retained hit の両方で、採用後も拡大サイズを維持。小さい結果は queued 中だけ保留し、
    採用後に fit を発行する。主ページにも同じ保留と拡大結果の採用を確認する (非 GPU)。

## 7. 簡素化の検討 (CLAUDE.md「状態の組み合わせを減らす」)

- 採用: 既存の 1 つの producer の対象を広げるだけにし、新しい状態・要求表・世代を作らない。
- 再レビュー後の採用: backlog は generation / idx / purpose を持つが source identity を持たないため、
  source を追加して照合する設計にはせず、同じ idx の結果があれば先に採用／棄却する。
  唯一のコストは、その結果の処理まで fit 判定を待つこと。既存の排出・世代／失効処理を使い、
  upload 順序・枚数上限・共有入口の置換規則は変えない。
- 不採用: 旧 4 方式も絶対需要 (各ページの画面上の大きさ) に移す案。式が変わり (1.10 の余裕・
  no-downscale の下限・2% の閾値)、リリース済みの単ページの描き直しの挙動まで変わるため。
- まれな失敗 (描き直しの失敗) は既存の割り切り (ログ + 通知、保持した画で続ける) のまま。
