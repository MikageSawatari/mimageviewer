### 10.8 提示後の可視状態更新を release でも実行する (開始 HEAD `e2ce977a0`)

設計担当から、独立実装レビューの再確認で、v3.10.0 から出荷済みの提示後更新の不具合を
発見したとの報告を受けた。以下は実装担当のソース監査と修正記録であり、実機での再現や
修正後の独立レビュー・コンパイル・テスト成功を示すものではない。
書き込みは `src/video/mod.rs` と本節だけに限定する。

`debug_assert!` の引数に `mark_current_visible` を置いた 9 箇所では、release で状態更新が
実行されず、再表示後も Hidden が残る、または Visible の copy fence が古いままになる。
`NativeFrameOutputContext::did_present_current_frame` に通常の文として更新を集約し、
戻り値だけを `debug_assert!` で検査する。修正済みだった CVD の再提示も同じ helper に揃える。
新しい再描画・状態・待機・回復処理は足さず、release を従来の debug の状態遷移に一致させる。

#### 修正した提示成功の入口

行番号は監査開始時の `e2ce977a0` の `src/video/mod.rs` を示す。

| 旧行 | 入口 | 判断・修正 |
| --- | --- | --- |
| 4912 | `refresh_settled_resize_if_due` | settled resize の再提示後の可視化・fence 更新を必ず実行 |
| 5369 | `apply_desired_video_scale_to_held_frame` | 拡縮適用後の更新を必ず実行。必要時に Hidden へ戻す順序は維持 |
| 6533 | `SetVideoGrade` | grade の再提示後の fence 更新を必ず実行 |
| 6575 | `SetPanoramaPose` | panorama の再提示後の fence 更新を必ず実行 |
| 6617 | `SetVideoZoomState` | zoom の再提示後の fence 更新を必ず実行 |
| 6666 | `SetVideoCanvasColor` | 背景色の再提示後の fence 更新を必ず実行 |
| 6931 | `SetWindowVisible(true)` | Hidden → Visible と fence 更新を必ず実行 |
| 7229 | 同一 placement への `PreparePlacement` の再表示 | Hidden → Visible と fence 更新を必ず実行 |
| 7450 | 新 presenter への `PreparePlacement` の prime | 新 presenter の fence を必ず記録 |
| 4863–4864 | `SetDisplayColorTransform` の共用 handler | 既に通常の文で更新していた。重複をなくし同じ helper に統一 |

`SetWindowVisible` のフレーム処理は、本番の command arm とテストが共用する
`handle_native_frame_visibility_command` へ切り出す。既存の GPU 操作の置換境界は
`NativeFrameRefreshPresenter` と改名して共用し、窓・transport の所有権は移さない。
show は既存の desired scale 適用 → hidden frame の present → PTS・可視状態・fence・retire 更新 →
pump の show / 確認待ち、hide は pump の hide / 確認待ち → frame の Hidden 化の順序を維持する。
提示失敗時のログと current frame の解放、保持フレームがないときの処理も維持する。
同一 placement / 新 presenter の分岐・detached 述語・viewport 配送は変更しない。

#### `src/video/` 全体の assertion 監査

`debug_assert!` / `debug_assert_eq!` / `debug_assert_ne!` の実呼出し 45 件の引数と、
その中で呼ぶ getter / predicate を確認した。上の 9 件以外に、状態更新・fence 更新・
retire・キュー消費など、release でも実行が必要な副作用を持つ呼出しは見つからなかった。
残る 36 件の一覧を以下に示す。パスは `src/video/` からの相対、行は開始 HEAD のもの。

| ファイル・旧行 | assertion の内容と判断 |
| --- | --- |
| `mod.rs`: 2026 | source epoch の値の一致。更新は assertion 外 |
| `mod.rs`: 4864 | 更新済みの `marked_visible` の bool。今回 helper に移す |
| `mod.rs`: 5542, 8118 | 到達してはいけない overlay command の定数 false。状態変更なし |
| `mod.rs`: 6645 | 処理済みの `handled` の bool。command は assertion 外で処理済み |
| `mod.rs`: 8879, 8880, 8974, 9012 | hidden の bool、queue の空判定、候補数、選択済み frame の有無。いずれも読み取り |
| `audio.rs`: 1151 | samples の長さと channel 数の剰余。読み取り |
| `audio_diagnostics.rs`: 293 | id が 0 でないこと。読み取り |
| `clock.rs`: 617 | anchor の source が Frozen でないこと。anchor / playing 更新は assertion 外 |
| `decoder.rs`: 1559 | seek serial の大小比較。`current_seek_serial` は atomic load のみ |
| `decoder.rs`: 7004, 7005, 7009 | resampled format / packed 属性の getter と pointer の null 判定。変換・frame 更新なし |
| `dsp/mod.rs`: 3253 | 入出力 slice の長さ。読み取り |
| `engine/actor.rs`: 469, 582, 619 | anchor source、engine state、速度の正値・有限判定。状態遷移は assertion 外 |
| `engine/clock.rs`: 164, 169 | PTS と速度の有限・正値判定。読み取り |
| `frame_selection.rs`: 98 | 最後の選択 action の値。queue 消費なし |
| `media_timeline.rs`: 50 | origin の有限判定。読み取り |
| `native_presenter/panorama_pipeline.rs`: 431 | determinant が ±1 であること。読み取り |
| `native_presenter/render_core.rs`: 11158 | 二重 pointer release の定数 false。release の実行や状態更新なし |
| `native_touch.rs`: 791 | primary pressed の bool。更新は assertion 外 |
| `native_ui_smoke.rs`: 3691 | 検証済み flag と pump / render の値の比較。操作や receipt 更新なし |
| `native_window_host.rs`: 123, 132, 461 | target role と generation の比較。`render_targets` は owner thread 検査と既存 handle / generation の投影のみ |
| `native_window_pump.rs`: 2218 | reset 済み icon の有無。cursor reset は assertion 外 |
| `seek_strip_wave.rs`: 680 | coverage / failed の chunk 数の比較。読み取り |
| `stream/video_tap.rs`: 284 | frame format の getter。AVFrame clone は assertion 外 |
| `thumbnail.rs`: 665 | 算出済み寸法の一致。読み取り |
| `tile_thumbnails.rs`: 668 | 算出済み寸法の一致。読み取り |

`cfg!(debug_assertions)` の HUD 診断表示と `cfg(any(debug_assertions, test))` の thread 所有確認は、
上記の assertion 呼出し数には含めない。今回の原因である assertion 内の状態更新ではないため変更しない。
監査の結果、許可範囲外の修正は不要だった。

#### 回帰テストと引継ぎ

- `native_cvd_command_paused_hide_show_refreshes_and_updates_copy_fence`: clock を停止させ、
  本番と同じ `SetWindowVisible(false)` → `SetWindowVisible(true)` → `SetDisplayColorTransform` の
  処理を通す。show の fence 9→10、CVD の fence 10→11、再提示回数、PTS、retire、
  次の frame への置換で保持される fence 11 を検査する。重複 hide / show / CVD の idle も検査する。
- `native_frame_presentation_show_failure_keeps_pts_and_retirement`: show の提示失敗時の current 解放、
  PTS / fence / retire の不変と、空の current での show が提示しないことを検査する。
- `native_frame_presentation_debug_asserts_never_own_visibility_updates`: `src/video/` 配下の Rust source を
  再帰走査し、複数行・入れ子の呼出しを含め、debug assertion の括弧内に `mark_current_visible` の呼出しが
  残っていないことを検査する。診断文字列の括弧と後続の更新文を分離する入力も検査する。

状態更新と command 処理は通常の文で実行し、結果だけを assertion で観測するため、
debug assertions の有無でテスト対象の処理が省かれることはない。実行は設計担当へ依頼する。

```text
-E 'test(native_cvd_command) | test(frame_presentation) | test(video_scale)'
```

同じ filter を debug assertions 無効の構成でも流すことを依頼する。今回の変更に vendor / GPU / UI snapshot の更新はない。

最終の軽量確認: root の引数なし `cargo fmt` は終了コード 0、`git diff --check` は成功。
差分は許可された上記 2 ファイルのみ、HEAD は `e2ce977a0` のまま。
cargo build/test/check/clippy・製品起動・commit は行っていない。コンパイルと追加テストの結果は未確認。
