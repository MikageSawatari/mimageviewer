# §1.1278 / §1.1279 調査と引き継ぎ (2026-12-25)

§1.1278 は原因未特定のため、製品の入力・描画処理を変更していない。
追加した比較テストも未実行。依頼に従い cargo、ビルド、実機操作、レビュー依頼、
git add、commit、ブランチ切り替えは実施していない。合格・再現済みとは扱わない。

## 閉鎖から次のクリックまで

| 時点 | × | 上バーの「…」 |
| --- | --- | --- |
| 押下 | 開いているパネルが `MusicOverflowPointerStream::Captured` を得る。背面音楽 UI は disable、pointer/events を退避。パネルの入力は最後に復元したものを使う | パネル外の押下だが、開いているので同じ stream 所有を得る。背面 UI は disable |
| 解放 | stream は Idle へ戻るが、そのコマの `owns_pointer` は保持する。背面を描いた後、`draw_fs_overflow_panel_surface` の close の `clicked()` が Close を返し、`draw_music_overflow_panel` が Closed にする | `begin_music_overflow_frame_input` が外側クリックとして Closed にする。このコマの背面入力は所有されたまま。パネルを描く前に消える |
| 次のコマ | 新しい入力は、パネルが閉じ stream も Idle なら背面へ戻る。直前のパネル widget は egui の前コマの登録には残る | 新しい入力は同様に背面へ戻る。解放コマにはパネル widget を登録していない |
| ▶ | `draw_music_top_chrome_surface` の `music_top_back_to_video` が clicked を返せば `exit_video_audio_mode` を直接呼ぶ | 同左 |

入口は `src/ui_fullscreen.rs` の `music_overflow_frame_input` (7221付近)、
`begin_music_overflow_frame_input` (43223付近)、`draw_music_overflow_panel` (43303付近)。
背面の disable・退避と復元は `draw_fs_music_view` (69262、69735付近)。
× は `draw_fs_overflow_panel_surface` (7544付近)、▶ は同ファイル12445、69655付近。

egui は `vendor/egui/src/context.rs` の begin pass で前コマの widget と層順を使い、
各押下位置を hit-test する。`vendor/egui/src/interaction.rs` は解放で
`potential_click_id` / `potential_drag_id` を外し、消えた click id も次の pass で外す。
× と ▶ は異なる明示 Id。音楽パネルは背面と同じ UI の描画、静止画のパネルは
Foreground Area (`draw_fs_overflow_panel_foreground`) であり、描画経路も同一ではない。

前コマの無効な背面 widget や消えたパネルの当たり判定が直後の入力に影響する可能性はあるが、
余白を先にクリックしても直らない観測まで説明できていない。原因とは断定しない。
router の所有が正常な解放後も永続する経路は今回のコード読みでは見つからなかった。

`music_view_close_requested` の製品の書き手は音楽ビュー上バーの「閉じる」(正常時・エラー時)、
読み手は `render_fullscreen_viewport` の `mem::take` (31645付近)。パネル×と▶はこれを書かない。
したがって、このフラグによる▶要求の取り消しという説明は経路と一致しない。
`src/app/native_video.rs::exit_video_audio_mode` は mode不一致、exit中、source-swap中を拒否し、
hide待ちなら既存の presenter phase に exit を記録する。既存ログはあるが、今回の観測時の
ログを未取得のため、呼び出し到達・拒否・遷移完了を実測で切り分けてはいない。

## 比較テスト

既存の `music_overflow_tests` fixture に
`src/ui_fullscreen/music_overflow_1278_tests.rs` を追加。
切断済み player の mp4 / `video_audio_mode = Some(0)` を使い、
`render_fullscreen_viewport` の本物の描画・入力・動画へ戻る処理を通す。
実ファイルの再生、native HWND、音の生成は行わない。
各クリックは押下と解放を別のコマに分け、移動は押下のコマへ入れる。閉じた後の空コマで
前の当たり判定が片付く可能性を隠さないため、▶の前に移動だけのコマは挟まない。
既存の `click()` は押下と解放を同じコマへ入れる。音楽の実際の widget response から座標を取得する。

| テスト名 (`music_overflow_tests::` 内) | 操作 | 入力 |
| --- | --- | --- |
| `music_overflow_1278_never_opened_first_back_mouse_touch` | 一覧なし → ▶ | マウス / タッチ |
| `music_overflow_1278_button_close_first_back_mouse_touch` | … → … → ▶ | マウス / タッチ |
| `music_overflow_1278_cross_close_first_back_mouse_touch` | … → × → ▶ | マウス / タッチ |
| `music_overflow_1278_cross_blank_first_back_mouse_touch` | … → × → 時刻列の余白 → ▶ | マウス / タッチ |

最後の assert は、最初の▶で `video_audio_mode` が None になること。
観測どおりに再現すれば後二者は Some(0) のままで失敗するはず。ただし未実行であり、
修正前の失敗はまだ示せていない。全件通っても実機の不具合を否定するものではない。
fixture は native presenter の非同期 hide/show を持たない点が実機と異なる。

## 同じ×を使う一覧

全て `draw_fs_overflow_panel_surface` の同じ close widget を使う。

| 一覧 | 描画と閉鎖の持ち主 | 既存テスト・今回の確認範囲 |
| --- | --- | --- |
| MusicNoteColor | 音楽 UI と同層 / `draw_music_overflow_panel` | 上記4比較を追加、未実行 |
| Root | Foreground Area / `apply_fs_overflow_panel_action` | `detached_overflow_last_row_scrolls_into_view_below_fixed_header` は実 close まで検査。`specified_scale_overflow_wheel_reaches_real_front_panel_only_inside_its_rect` は閉鎖後の wheel も検査。次のボタン1回目は未確認 |
| Slideshow | 同じ Foreground Area / 同じ action | `fullscreen_overflow_panel_snapshot_slideshow`、`panel_slider_g_slideshow_real_surface_keeps_each_character`。閉鎖後の次のボタン1回目は未確認 |
| NavigatorPosition | 同上 | 共通 close の source 確認のみ、同症状は未確認 |
| PageReadingOrder | 同上 | 共通 close の source 確認のみ、同症状は未確認 |
| PageTurnAnimation | 同上 | 共通 close の source 確認のみ、同症状は未確認 |
| SpreadAdjustment | 同上 | 共通 close の source 確認のみ、同症状は未確認 |

共有するのは×の実装であり、入力所有と層の実装は異なる。同じ原因とも、同じ修正で直るとも
まだ言えない。この表のテストは今回実行していない。

## 次に足す記録の案 (未実装)

比較テストの実行結果を先に確認する。実機だけなら、一時的な診断を次の境界へ限定する。
通常の再生中は出さず、×の閉鎖と、その後の押下・解放のコマだけを記録する。

- frame / pass / viewport / viewer context、focus、raw の押下・解放座標、router の stream と owns/dismiss。
- close / back widget の Id、layer、enabled、hovered、clicked、egui interaction snapshot の clicked と pointer の実押下先。
- `back_to_video_clicked` の採用、`exit_video_audio_mode` の入口・拒否理由と前後の presenter phase / source-swap、既存の exit ログとの対応。

これで「egui が▶を採用しなかった」「音楽 UI が採用しなかった」「exit が拒否・保留・取り消された」を分ける。
クリックの再発行、遅延、追加 repaint、まとめて状態を消す修正は入れていない。

## 行の送り位置 (調査のみ)

`ScrollArea` の Id は `(music_timeline, fs_idx)` で、同じ項目では位置を保持する。
`ui_music_timeline.rs` の追従は、再生中・クールダウンなし・再生行が部分的に見える場合だけ。
完全に外なら引き戻さず、毎コマの再センタリングもしないというコードコメントがある。
`music_timeline_reanchor_playhead_once` は行の秒数の変更時に立ち、動画への往復では立たない。
したがって「動画へ戻り別時刻で音楽へ再入しても前の位置が残る」は現行実装と整合する。
ただしマニュアル `manual/music.html` は「再生位置に合わせて一覧を自動で送る」と説明し、
往復時の位置保持と先頭行の部分表示を明示した決定は正本の設計書から見つからなかった。
設計上の承認済み動作とは断定しない。変更していない。

## §1.1279

`timeline_metric_description` の英語固定文字列を依頼の2文へ置換し、
`timeline_metric_descriptions_are_japanese` に期待値を分けた。
説明の実装だけ旧版へ戻すと、このテストの文字列比較が失敗するはず (未実行)。
`docs/music-integration-plan.md` §5.4 も同じ日本語へ更新。

同じタイムラインの英語文字列を調査した。別の英語の説明文は見つからなかった。

| 残した表記 | 種類・判断 |
| --- | --- |
| `Loudness+Bass` / `Key` | 帯の名前。説明文ではないが利用者に見える。日本語名への統一は判断用に報告し、今回は保留 |
| `maj` / `min`、`C` / `C#` 等 | 調・音名の記号。依頼どおり変更しない |
| 時刻と `%` | 数値・単位。変更しない |

マニュアル `manual/music.html` の同じ帯は「低音の音量とベース音の目安 / 推定キー」、
設定の名前は「音楽のベースと調の解析」。依頼の「低音の強さ / ベースの音 / 調」は意味が整合し、
この説明文に別の既定の日本語は見つからなかったため、指定どおり採用した。
半角の `:` と `/` を使い、環境依存の記号は追加していない。

変更した Rust ファイルだけ指定の rustfmt を実行。元の3ファイルの CRLF を維持し、
追加ファイルも CRLF に揃えた。`git diff --check` と `python scripts/check_ui_glyphs.py` は成功
(危険なグリフなし)。コンパイル、テスト、PNG比較、実機と独立レビューは統括側で確認待ち。
