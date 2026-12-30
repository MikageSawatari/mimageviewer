# egui-winit 0.38.0 のローカル変更（段2a-1）

更新基準: [egui 0.38 更新計画](../../docs/egui-0.38-update-plan.md) §1・§3・§4（2026-12-15）。
原本: crates.io `egui-winit` 0.38.0、archive SHA-256 `716ad746afba4b2d6ce5983692f33289f0b2d262fcf9a6ba08f10a420c0aa8bf`。
上流 commit: `21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67`（`crates/egui-winit`）。
原本ファイル inventory は [upstream-provenance.json](../upstream-provenance.json)。
再取り込みは `python vendor/import-upstream.py --version 0.38.0 egui-winit`（既存の配置先は上書きしない）。

各節の「0.38.0 判定」が今回の採否。既存 mIV 差分は上流と重なる箇所も含めて維持し、
採否を変える箇所は明記する。旧版の設計・実行結果・レビュー・準備 graph の記述は履歴として残す。
それらを0.38での成功・合意へ読み替えない。今回の cargo・製品起動・実機検証は未実施。

## §1.919: Process input clock and wndproc timestamp ownership (2026-11-27)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

`input_clock` は全 State / 窓世代で共通の OnceLock 起点。Windows の `native_pointer_time` は
winit msg hook の MSG を一度だけ受信し、別 id の subclass が全メッセージの呼出枠を管理する。
ボタンの入れ子呼出で未使用の外枠を曖昧化し、保留したイベントへ外側の時刻を貸さない。
時刻は MouseInput の窓・ボタン・押す/離すが一致した最内枠だけから取得し、touch・位置なし離しには付けない。
順序は時刻 → provenance → PointerButton。古さは GetTickCount の wrapping 差 0〜5000ms に限定する。

原本の版・archive checksum・VCS・全ファイルhashは
[upstream-provenance.json](../upstream-provenance.json) に記録する。
0.37.0原本へ必要な旧差分を付け直し、旧manifestを上書きコピーしていない。
README、Cargo.toml.orig、同梱Cargo.lockと、元のclipboard等の他ソースは原本を保持する。
準備graphは親の [Cargo.toml](../Cargo.toml)、製品graphは旧vendorのままである。

## 差分と分類

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

| 項目 | 分類 | 実装・根拠 |
| --- | --- | --- |
| Windows Process基本機構 | (a) 本家を土台 | 0.37にもProcess遮断があるため旧基本機構の二重追加はしない。HashSetの配送履歴不足だけを次行で置換する |
| Hidden / Forwarded | (b) 保持 | StateごとのHashMapが物理holdの配送履歴を所有。Process repeatでForwardedをHiddenへ戻さない |
| releaseとfocus終端 | (b) 保持 | releaseはIME許可・logicalに依存せずremoveしてHiddenだけ遮断。focus喪失は対象Stateだけclear。IME許可変更・Disabledでは履歴を消さない |
| Disabled producer通知 | (b) 付け直し | `State::on_ime`で非推奨通知を限定的に配送。WindowsのDisabled-only取消を共有normalizerへ届ける。Enabledも保持（旧Linux例外を維持）。理由付き非推奨許容は変換armに限定する |
| State→正規化→TextEdit回帰 | (b・新規) | `disabled_ime_tests.rs`。本物のState変換・準備用egui-ime plugin・実run_ui TextEditを通す。合成normalizerやwindowは使わない |
| trace・文字秘匿 | (b) 保持 | `ime_key_trace.rs`の既定無効・共通時計・worker I/O・append範囲観測を維持。構造体PreeditとDeleteSurroundingへ適応。新版の印字キーIntlBackslashも他の文字キーと同じく秘匿。通常ログのlogical key全文とinvalid rangeのpreedit全文も出さず、入力文字と範囲を秘匿する |
| 配送・State・網羅回帰 | (b) 保持 | `keyboard_input_tests.rs`へ既存17件を全移植。6入力×IME許可2通りの長さ1〜6全3,257,436列を省略しない |
| egui-ime依存・clipboard共有 | (b) 保持 | 通常path依存は準備用`../egui-ime`。Key/Text/clipboardより前にProcess判定。共有winit条件でCtrl+Shiftを保持し、専用キー・Insert/Delete・論理優先/物理fallback・CRLF・空Paste・early returnも保持 |
| §1.931 Alt付きclipboard文字 | (b・修正) | 共有egui-ime条件でAlt/AltGr付きX/C/Vをclipboard命令にせずKeyとして配送する。Ctrl+V / Ctrl+Shift+V、専用キーとInsert/Deleteは維持し、delivery回帰を追加（実装担当の内部確認、実行は設計担当） |
| 新modifierとclipboard API | (a) 本家を土台 | Stateのmodifier owner・イベント順・runtime OS判定を維持。0.37のclipboard_shortcuts設定とimage paste fallbackも維持し追加回帰で確認。modifier変換をprivate helperへ挙動不変で抽出 |
| 旧has_sent_ime_enabled・合成通知 | (c) 不要 | 新TextEditと正規化はPreedit/Commitを直接処理する。旧enable latchやCommit後の合成Disabledを戻さず、実OS通知だけを互換配送する。新Preeditのactive_range_chars・Noneを維持 |
| 旧300ms補正 | (c) 撤去済み | 時間窓・pending boolを復活させない |
| Windows枠なし窓の影 (§1.426) | (b・新規) mIV固有契約の復元 | 本家 #8169 の常時影要求と #8449 のwinit fullscreen限定除外は、独自borderless全画面を使うmIVではv4.8.0からclient原点を1pxずらす回帰になる。生成時の `with_undecorated_shadow(false)` とDecorations時の `set_undecorated_shadow(false)` で全枠なしviewportをv4.7.1の影なしへ戻す。影を必要とする窓がないためper-viewport APIは追加しない。本家へは報告しない。非表示実HWNDで生成・true→false更新のclient/window原点・寸法一致を固定し、修正前は両方の原点不一致で失敗。タスクバーとの因果・native動画の解消は実機未確認 |

新manifestの追加は共有crateの依存edgeと、headlessテスト専用egui default_fontsだけ。
通常の共有crate依存から既定フォントは入れない。新版依存版・featureは原本を基準にする。

## 回帰の境界

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

Disabledは同一/別pass、focus喪失後、Commit後、重複通知/空Commit、通常選択、兄弟State/viewport、
直後の通常Enter/Escapeを検査する。Disabledでphysical holdが消えないことも別に検査する。
Unicode byte→character範囲変換、invalid/None範囲、Enabled配送、modifierイベント順、
Ctrl+Shift+C、clipboard無効設定、画像paste、traceの新variant秘匿も検査する。
実windowを必要とする`take_egui_input`のgeometry更新だけを除外し、Stateが所有するRawInputを
`take`して実Contextへ渡す。headless FullOutputは検査後に明示破棄する。

本家同様Disabledを捨てる変異で取消回帰が失敗し、復元後成功する証拠は
[段2検証台帳](../../docs/egui-0.37-stage2-verification.md) に記録する。
この文書は実装担当の内部確認であり、正式な独立レビュー・製品操作差の受入れではない。

段2a-2のIME中断要求・discard集約、段2a-3の非描画退役、eframe/egui-wgpuには触れない。
vendor削除は、Hidden/Forwardedの配送保証とDisabled取消が本家同等になり、traceも不要と
判断できた時点とする。Enabled/Disabledを警告削減だけで削除しない。

## ライセンス

0.38.0 判定: 移植。既存の差分・回帰・ライセンスの扱いを継承する。以下の旧版の実行結果・未実装記録は当時の履歴。

宣言`MIT OR Apache-2.0`を維持。原本archiveに本文がないため、旧vendorの同名本文を
byte変更なしで同梱する。

| コピー元 | SHA-256 |
| --- | --- |
| `../../vendor/egui-winit/LICENSE-MIT` | `3fceb7b317f3c70451942b0e123723a2e250c7eaf970ce4b490a57a94c5588ff` |
| `../../vendor/egui-winit/LICENSE-APACHE` | `1ac50a5abd5cff5331d59928d83369b66b0099a88f0111dc2175526b3c666dec` |


## Stage 3: terminal command ownership (design revision 4.5, 2026-10-17)

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

RetireApproved belongs to the eframe pass-outside consumer. Reaching ordinary
window-command processing is a contract violation, rather than a Close event or
a silently dropped command. Existing Close/CancelClose behavior is preserved.

## Stage 3: formal vendor graph

0.38.0 判定: 判断変更。正式 vendor と root / standalone graph を0.38へそろえる。以下の準備 graph の記述・結果は履歴。

Earlier descriptions of vendor-next/preparation-only graphs are historical.
Stage 3 uses the formal vendor/ crates from the root Cargo.toml and Cargo.lock.
Each normalized vendor manifest has its own [workspace] and [patch.crates-io]
pointing at the same formal egui, egui-winit, egui-wgpu, and eframe crates.
Cargo.toml.orig and the upstream README are retained. Original upstream lockfile
hashes remain in the provenance inventory. Active standalone Cargo.lock files were
initially copied from the root lock during WIP setup and are resolved/recorded by
ordinary offline Cargo; they are not original upstream lockfiles.
The shared IME implementation lives in crates/egui-ime; egui-winit and
eframe use ../../crates/egui-ime. Archive/VCS/checksum and original file hashes
were moved to vendor/upstream-provenance.json. Graph migration is not evidence
that runtime checks or release gates have passed.

## 依頼50 A: normalized pointer observer（2026-11-14）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。
固定文字列・tuple から作る observer / 回帰の大域 ID は、同じ hash を生成する `Id::unique` へ改名し、登録・取得・解除のキーを維持する（`Id::new` は0.38で非推奨）。

Parked静止画の復帰gestureを、後続passでRawInputを読む時点ではなく、実入力を生成した時点の
ownerに所属させるための観測APIを追加した。Active時に蓄積したDown/Upを、Immediateから
Deferredへ切り替えた後の新callbackが復帰操作として再所属させないために使う。

- `pointer_input_observer`の公開APIはContext共有のobserverを登録・解除する。
  `State::on_window_event`は既存変換をinnerへ委譲し、そのWindowEventが実際に追加した
  `egui_input.events`のsliceだけを観測する。observerはContext data lockを解放してから
  最大一度呼ぶ。利用側は共有input ownerへのenqueueだけを行い、App/eframeへ再入しない。
- observerは`Option<egui::Id>`を返す。Pressedの生成時ownerを証明できた場合のopaque tokenだけを、
  そのWindowEventが追加した最初のraw Touch Startまたはprimary pressの直前へ
  `Event::PointerInputProvenance(id)`として挿入する。NoneとReleased/Cancelledの返値では挿入しない。
  markerは非操作イベントで、古いActive入力と新しいParked入力が同じbatchへ合流しても
  新しいproofを古いDownが奪わないための相関である。event indexによる推測は使わず、
  RawInputのtake/append、旧Stateの保留入力との合流、key releaseの先頭追加、raw列の再利用でも
  markerが対応Startと一緒に移動する。eguiの通常pointer操作を生成・取消するmarkerではない。
  egui自身のdiscard再passはvolatile eventsを再配送しないため、markerもStartも再配送しない。
- sourceは物理WindowEventに従い、MouseInputのtouch simulationもMouse、TouchはTouch(id)とする。
  mouse primaryのraw pressがなければPressedを生成しない。位置消失等でraw releaseを追加できない
  mouse releaseはCancelledを通知し、既存gestureを未来のreleaseへ残さない。
  Touchはraw Start/End/Cancelを使い、primary昇格のない指も通知する。昇格分の二重通知はしない。
  motion、focus、keyboard、非primary mouseは復帰producerにしない。
- RawInput/IME/event列を消去・再構成せず、State fieldを追加しない。winitのWM_POINTER履歴や
  WM_TOUCH、eframeのallocation/lifecycleには手を入れない。headlessテストのため、既存のtouch
  変換が必要とするWindow由来のscaleとcursor座標変換だけをhelper境界へ分けた。

回帰は実WindowEvent・Stateの実mouse/touch producer・追加sliceのmappingを使い、位置なし、
既存queueの非再所属、touch simulation、非昇格touch、取消、二重昇格なし、Context/viewportの
所有、callbackからのContext参照・observer解除を検査する。Window/EventLoopは生成しない。
provenanceのSome/None、fresh Start直前だけの挿入、Touchの昇格有無、terminal返値の無視、
RawInputの実take/appendとkey先頭追加、eguiのdiscardによる実再passも検査する。
実Window経由の配送・実機での復帰はこのheadless回帰の証明範囲には含めない。

上流へ戻す際は、このAPIを削除するだけで利用側を古いRawInputの推測へ戻さないこと。
同等の生成時通知・物理source・一イベント一通知・Context lock外callbackの契約を保ち、
利用側のowner証明と、markerによる実Startとの相関を合わせて移植する。
単なるnative Down/Up通知やbatch内FIFO/indexで置換してはならない。
## 依頼55 独立レビュー: 位置なしreleaseと診断sink（2026-11-15）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

再レビュー§5.9では、simulate_touch_screenの位置なしmouse Upから出すraw Touchを
EndではなくCancelに変更した。最後の検出点をTouch Endへ渡すとtap等の認可になり得るため、
接点保持だけを終える。physical `PointerButtonReleased`とobserverのReleasedは維持し、
案1のParked復帰は同じ既存ownerで完了できる。通常の位置付きtouch／mouse入力は変更しない。

winit 0.30.13 Windowsはcapture中にも窓外座標のCursorMovedを送り、後着の
WM_MOUSELEAVEがCursorLeftだけを出し得る。WM_LBUTTONUPはReleaseCaptureの後に
位置なしMouseInputを送り、last_positionを更新しない。logical位置Noneはrelease取消の証拠ではない。

Stateは実MouseInputでforwardした保持をbuttonごとに所有し、位置なしの実Upは
eguiの`PointerButtonReleased`で一度だけ終える。過去の座標をPointerButtonへ代入しない。
observerはこのraw終端をReleasedとして認め、downを見ていないUpは従来どおりCancelled。
touch昇格は物理mouse保持を作らず、State再生成でも保持を移さない。
simulate_touch_screenのraw Touch Endは既存Touch契約の最後に検出した点で終え、hoverを復元しない。
上流へ戻す際はegui側の位置なし終端とAppのordered consumerを一緒に移し、
通常のPointerGoneはdownを消さないという上流の意味を維持すること。

診断Infoのtargetは`egui_winit::pointer_input_observer::diagnostic`へ固定する。
製品loggerはこの正確なtargetだけを許可し、vendor全体のInfoは開けない。
入力破棄の押下境界だけで出力する。通常sinkへの到達も製品側の実writer回帰で検査する。
caption buttonの判定はvendorで推測せず、既存native ownerの解放hit／WM_SYSCOMMANDに委ねる。
根拠・headlessと実機未確認の区別は依頼50調査書§5.8を参照。

## 依頼55: client入力破棄の診断（2026-11-15）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

primary押下の境界だけで `PointerInputDiscardReason` を通常ログへ出す。
Stateにpointer位置がない場合は `PointerPositionUnavailable`、raw押下が生成されても
Context共有observerが未設置なら `ObserverNotInstalled`。viewportと現在registrationを併記する。
入力生成・配送・cursor寿命は変更せず、位置のOS再探索、observerの再設置、retryはしない。
上流移植時は観測と対処を分け、この診断の代わりに位置推定や入力再生を導入しないこと。

## 依頼55 A: Windowsの同座標再入とpointer位置の寿命（2026-11-15）

0.38.0 判定: 移植。既存 mIV 差分の所有境界・挙動と回帰を残す（本更新の実行検証は未実施）。

winit 0.30.13のWindows backendはWM_MOUSELEAVEでCursorLeftを出すが、
MouseState::last_positionを保持する。再入時のWM_MOUSEMOVEはCursorEnteredを出しても、
同client座標ならCursorMovedを省略する。egui-winitがLeftでlogical位置を消した後、
Enteredで復元しなかったためMouseInputからPointerButtonを作れなかった。

- Windowsの各Stateは最後のCursorMovedの物理位置を保持する。
  winitのlast_positionと保持位置はCursorMovedごとに一致する。Leftでは従来どおり
  pointer_pos_in_pointsをNoneにしてPointerGoneを出し、物理位置は保持する。
  Enteredは保持した値を現在の実効pixels_per_point（native scale×egui zoom）へ変換し、
  通常のon_cursor_movedと同じPointerMoved生成を通す。後続の別位置Movedはそれを上書きする。
- Touch End／Cancelのlogical位置清掃では物理mouse位置を消さない（winitも消さない）。
  新規StateはNoneで始める。Windows eframeのState再作成はnative window再生成と同じ寿命で、
  別allocation／兄弟Stateへ履歴を引き継がない。根拠範囲に合わせ、Entered復元はWindowsだけとする。
- `State::on_pointer_event` はWindow不要のpointer-only変換API。
  normal WindowEvent経路と同じprivate変換helperを使い、normalized observerを一度だけ呼ぶ。
  normal経路のAccessKit／IME traceとouter observerの位置は維持する。
  非pointer eventはNone／無変更。Appのheadless反復試験もこの正規変換で実observer／proofを通す。

回帰は同座標Left→Entered→Down、別Movedの上書き、履歴なし、倍率変更、touch終端後、
root／child分離、新Stateの履歴なし、observer一回を検査する。
実機の依頼55との対応とpart3の座標差は未観測で、原因機構の証明とは区別する。
上流へ戻す際はwinitのlast_position／Entered／Movedの契約を再確認し、
入力の位置推定・OS照会・rect探索・次frameの再送へ置換しないこと。

## 0.38: WindowEvent::Moved の再描画を維持（2026-12-15）

0.38.0 判定: 判断変更。上流 #8947 で外れた Moved を再描画する分類へ戻す（更新計画 §3.2）。

mIV は frame 内の ViewportInfo::outer_rect を placement 保存・monitor 判定・画面座標の popup に使う。
窓の移動を次の入力まで未反映にしないため、0.37 と同じ再描画を保つ。guard・遅延・再試行、
viewport の生成・退役、placement の保存先・同期経路は追加しない。
位置を読む各 consumer が Moved の事実を自分で受ける構造になった時点で、上流へ合わせて撤去を検討する。

## 0.38: IME 候補位置の送り直し（2026-12-15）

0.38.0 判定: 判断変更。上流の位置変更 / 失効時だけの送り直しと、mIV の Enabled / Disabled 配送を両方残す（更新計画 §3.3）。

focus を得た時の `ime_cursor_rect_px = None` を既存 `on_focused` へ入れ、Ime::Enabled でも
同じ失効処理を行う。set_ime_allowed の切替でも上流どおり送り直す。IME 正規化の終端に必要な
Enabled / Disabled の配送を削除しない。位置 cache は viewport ごとの State に属し、共有しない。
Windows の候補窓位置を保つかは未検証で、実機確認の対象。上流 monitor_refresh_rate も取り込む。

???????? `disabled_ime_tests::ime_cursor_area_reset_is_owned_by_the_focused_or_enabled_state`?
focus ???? Enabled ??? State ??????????????????? Enabled / Disabled ??????????????


## §1.1430: ウィンドウごとのタッチポインタ所有 (2026-12-30)

指の押下とマウスの位置通知が同じ egui ポインタを動かし、一覧のタップ・長押しが
ファイルドラッグへ変わる、または詳細表示の列の幅が別の位置に設定される問題への対応。
設計は [touch-pointer-owner-1430-plan.md](../../docs/touch-pointer-owner-1430-plan.md)。

- `pointer_touch` は既存の `pointer_touch_id` を最新の `Touch` に置き換えた窓単位の所有値。
  所有中は `CursorMoved` の物理位置履歴だけ更新し、`CursorEntered` / `CursorLeft` と
  マウスの `Released` を egui に流さない。同じ接点の `Moved` で所有値の位置を更新する。
- マウスの `Pressed` は観測範囲と `PointerButtonTime` より先に共通の準備を通す。
  所有中の指は通常の `Touch(Cancelled)` の変換・観測で終え、位置なしの primary release を続ける。
  位置が無い場合、準備前の列に指の終端が無ければ、同じ native 押下から得た窓内座標で位置を補う。
  `native_pointer_time::take` は既存の wndproc invocation の証跡から時刻と符号付き client pixels を一緒に返す。
  位置補完で物理位置履歴は更新しない。通常の `on_window_event`、`on_pointer_event`、座標付きの入口は
  同じ準備・変換・観測の経路を使う。通常経路は AccessKit の処理後にこの経路を呼び、IME trace は従来の入口で扱う。
- 指の `Start` が新しい所有者を得る時は、観測の範囲を取る前にマウスの保持記録を空にする。
  左の記録があれば `Cancelled(Mouse)` を観測へ渡してから、egui の当該 viewport のボタン状態と
  未配送列から押下中と分かるボタンだけを位置なしで離す。記録だけが残っている場合も観測への
  取り消しは行い、余分な release は出さない。新しい指の `Pressed` はその後に観測する。
  別ウィンドウを起こす処理へ、所有交代の離しを実際のマウスの離しと誤認させない。
- 未配送列の判定は `State` の持つ列に限る。描画停止中に eframe が保持した `pending_raw_input` の分は
  判定に含めない。まれな失敗として割り切る (設計書 §5)。

上流へ戻す時は、winit の押下座標・時刻の呼出単位の証跡、egui の位置なし release による
押下候補の終端、mIV の raw Touch と合成 pointer の隣接・観測順序を確認対象とする。
物理履歴から押下位置を推測すると別の部品を押す可能性がある。同じ列の指の終端を見ずに位置を
補完すると mIV のタップ命令・抑制が取り消され得る。両方向の交代、窓間の独立性、既存の
同座標再入、native drag 後の保持記録の扱いを移植時に保つ。
