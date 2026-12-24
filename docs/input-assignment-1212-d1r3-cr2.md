# D1 r3・C r2 の対応（未コンパイル・試験未実行）

基準 HEAD は `9c65317dc`。レビュー全文、計画 §15、D1h の引き継ぎと実コードを確認した。

| 指摘 | 修正した場所 | 記述した試験・理由 |
| --- | --- | --- |
| A P1-1・B P1-1 | `arrow_owner.rs` の動画受付・画像 context 受付へ `false`。`assigned_image_action.rs` の下位関数には `remote_pad` を引き渡す | 全呼び出しの引数を照合。物理キーへパッドの例外を持ち込まない |
| A P2-1 | `keymap.rs` の履歴・ModifierHold・外部 viewport Hold・native ヘルプの問い合わせを記録。native の試験は presenter が呼ぶ同じヘルプ判定も呼ぶ。描画側の実 Hold 問い合わせを収集 | 全分類比較から `mode <= 1` の Hold 期待値を撤去。タイルの6操作×2経路は Right の割り当てと実ハンドラで問い合わせ到達を観測し、6分割。通常の native 問い合わせ一覧の VK=0 は全問い合わせを列挙するために残し、矢印優先は別の VK_RIGHT 試験で検査 |
| A P2-2 | D1 の Context に synthetic input plugin を登録 | 閉じる・保持試験は Right の pressed／down を先に検査。スライダーは egui の pressed／down に加え、native 併用時の Win32 edge を検査 |
| A P3-1 | `arrow_help_rows_with` の画面による先行除外を呼び出し側へ移す。ビューアは `arrow_help_action_allowed` が音声専用例外も含めて決定 | 音声ファイル／動画の音声モード×6ページ操作のヘルプと実 Right の所有者を比較。汎用の `arrow_help_rows` は画面フィルターを維持。候補が無いときの既存行は変更しない |
| B P2-1（設計変更） | `recorded_keyboard_owner_for_viewport` を撤去。対象の現在の focus と TextEditState、IME、Popup、アプリ modal だけを読む。Undo 特例も撤去 | egui Memory に既存の focus を読む `focused_in` を追加。新しい記録は作らない。対象の TextEdit→ボタン（古い Modal 記録を残す）→viewport 退役→同じ ID の再作成を検査。既存のパッド行列も TextEdit を実際に描く準備へ変更 |
| B P2-2 | `apply_fs_secondary_after_canvas` が `added_screen_navigation_identity` を前後で比較。Continue でもページ番号等が変われば ViewerReplaced を既存の描画終了へ返す | LocalAdjust の own ジェスチャから同一フォルダ内の ImageHome／ImageEnd を実行し、移動先と旧ページ処理の終了を比較 |
| B P3-1 | preview active フラグの手動切り替えを撤去。Tab の合成押下・解放と実際の hold 判定を使う | 描画開始→Tab 押下→Undo→保持継続→Tab 解放を別 pass に分け、BlockedUntilRelease／Released とプレビュー非表示を比較。既存8分割を維持 |

問い合わせと受付を区別する行:

| 行 | 問い合わせの収集元 | 受付との違い・理由 |
| --- | --- | --- |
| UndoLastAction | `consume_edit_history_key` | 問い合わせの漏れであり、例外扱いにしない |
| FsZoomMode | キー処理の KeyHold | 押下後の no-op も受け手として扱う。問い合わせを実測 |
| FsScrubZoomHold | 実ホイール／キャンバス入口 | `scrub_canvas` を満たす経路だけ受け手。問い合わせを実測 |
| FsNavigatorHold・FsLoupeHold・FsOriginalPreviewHold | 実 navigator・loupe・original preview 判定 | キー処理本体の外にあるため描画側を通す。ModifierHold の記録も補完 |
| native HelpShowContextShortcuts | presenter のヘルプ判定 | App dispatch だけでは問い合わせないため、同じ presenter 下位関数を通す |
| egui 動画の FsImageAnalysis など、共有スコープから問い合わせる画像専用操作 | 実キー処理 | 問い合わせがあっても `action_screens` に Video がない行は受け手なし。問い合わせと画面分類を別々に照合 |
| 音声ファイルのページ6操作 | 実音楽キー処理 | Video 分類の例外。動画の音声モードには広げない。物理矢印とヘルプを別途比較 |

文字入力の寿命は所有者キャッシュでなく egui の現在の focus を使う。TextEditState がデータ領域に残っても、対象 viewport の focus がなければ拒否しない。
`Memory::remove_viewports` は focus を削除するため再作成へ持ち越さない。対象が描画休止している間は、その viewport の現在の focus 自体は残る。したがって、休止中も TextEdit が focus を持つなら文字入力中として拒否する。これは前 pass の Modal／FocusedUi の記録を使うこととは異なる。対象の次の描画で部品が消えると、既存の `Focus::end_pass` が未使用の focus を解除する。

今回の指摘に反対して残した製品不具合はない。問い合わせ一覧の VK=0 と、候補が無い場合の既定ヘルプは上記の目的で維持する。
開放定数は空。新しい待ち・窓別記録・フォルダ／本移動の変更はない。型・引数・可視性・cfg を静的に確認するが、コンパイル・試験・60秒以内の計測・実機は未実施。
受領した detached の判定は AGREE。今回の修正に対する新しいレビュー判定はない。
