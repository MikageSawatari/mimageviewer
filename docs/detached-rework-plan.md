# Detached viewer 構造リワーク マスタープラン (正本)

作成: 2026-07-05 / ClaudeCode
体制: **実装 = Codex / 検収 = ClaudeCode / 実機検証 = ユーザー**

対象: F12 別ウィンドウ表示 (detached viewer) と複数ウィンドウ (passive /
always-new) のライフサイクル全体。CUT 後の現行仕様には pin はなく、再導入する場合は
「独立窓として複製する」将来機能として別途設計する。

技術的な診断の正本は
[detached-viewer-lifecycle-redesign-proposal.md](detached-viewer-lifecycle-redesign-proposal.md)
(以下「提案書」)。本書はそれを **実行計画** に落としたもので、提案書と矛盾する場合は
本書が優先する (本書の方が新しい)。

---

## 1. なぜリワークするのか (2 段落で)

detached viewer は約 3 週間で 88 コミットの修正を重ねても収束していない。提案書が
特定したとおり、原因は個別バグではなく **7 つの壊れた前提 (BA-1〜BA-7)** の上に
ヒューリスティックを積んでいる構造にある。直近の「動画ウィンドウ左右振動」も
BA-1 (rect 一致による HWND 誤同定) × BA-6 (placement 三重所有) の帰結で、症状パッチ
では同クラスのバグが再生産され続ける。

そのため **新規の症状パッチを凍結し、提案書 §5 の構造リワークをステージ実行**する。
各ステージは「1 セッションで完結する粒度 + 機械的に確認できる完了条件 + 実機 smoke」
を持ち、Codex が実装し ClaudeCode が検収する。

## 2. 憲法 (全ステージ共通の不変条件・禁止事項) ⚠️ 最重要

実装セッション (Codex) は、**着手前に本節を読み、作業中に矛盾する誘惑が生じたら
手を止めて報告する**こと。これらは過去 15 ラウンド以上の失敗から抽出したルールであり、
「目の前の症状を早く消す」ためにこれらを破ると必ず別経路が壊れる。

> **適用範囲 (2026-07-29 明確化)**: 本節はリワークのステージ作業を縛る。
> **リワーク外の作業が detached 述語 / viewport 経路に触れること自体は禁止していない。**
> 禁止しているのは症状パッチである。他機能の修正や構造的に正しい修正で触れる場合は、
> CLAUDE.md「Detached viewer リワーク中のルール」の条件 —— 本節を読む / ClaudeCode と Codex の
> 双方のレビューで「症状パッチではなく構造的修正である」ことに合意する / 触れた範囲と判断理由を
> 本書へ記録する —— を満たせば実施してよい。記録は §11 (リワーク外からの変更記録) に追記する。

1. **rect 一致捕捉に条件を足さない**: `find_visible_thread_window_matching_rect` /
   `_excluding` (src/dwm_transitions.rs) へ、新しい除外・閾値・スコアリング・
   リトライを追加してはならない。滑るケースを見つけたら、直さずに報告して止まる。
   この機構は R1 で detached 経路から**撤去される予定**のもの。
2. **geometry 由来の host_lost を recreate トリガにしない** (提案書 BA-3)。
   viewport の再生成はユーザー/明示イベント起点のみ。
3. **App に新しい detached 用 bool / Option フラグを足さない** (提案書 BA-7)。
   状態が必要になったら R2 で導入する `DetachedWindowRuntime` / 状態 enum に足す。
   R2 より前のステージでどうしても必要なら、追加前に ClaudeCode に相談する。
4. **placement (位置・サイズ) の新しい保存先・同期経路を作らない** (提案書 BA-6)。
   既定サイズ拒否のようなヒューリスティック防波堤も新設しない。
5. **時間窓 (debounce / grace / settle ms) で競合を吸収しない**。判定は、問うている事柄と
   **同じ時間・所有境界の事実**で行う (世代、イベント生成時の情報、必要な場合の現在 OS 状態)。
   `GetAsyncKeyState` が示す**処理時点の current level を、既に配送された離散 `KeyDown` の
   fresh / stale identity の代用にしてはならない**。native F12 では、旧 HWND 由来 event を
   per-window epoch / generation で、hold による repeat を `WM_KEYDOWN` の previous-key-state
   (lParam bit 30) で判定し、App 側に追加の時間窓・物理 level proxy・generation guard を置かない。
   時間窓は「頻度を下げるだけでループを消さない」。

   > ⚠ **旧版はこの規則の好例として「stale F12 再配送を `GetAsyncKeyState` の物理状態で
   > 棄却した実例」を挙げていたが、2026-08-26 に実機ログで反証されて撤回した**。
   > その probe は本物の連打を stale と誤分類していた (backlog §1.124)。一般原則は維持される。
6. **実機で新症状が出ても、その場でヒューリスティックを入れない**。症状を BA 番号
   (提案書 §2) に対応付けて報告し、どのステージで根治されるかを確認してから動く。
7. **ステージの指示書に書かれていないファイル・機構を「ついでに」直さない**。
   気付いた問題は報告に含めるだけにする (スコープ膨張がレビューを壊す)。
8. 既存の detached テスト (src/app/tests.rs、104 本) を**削除・弱体化しない**。
   仕様変更で赤くなるテストは、指示書に列挙されたもの以外は ClaudeCode に確認してから
   書き換える。

## 3. 体制とステージ実行プロトコル

各ステージは次のサイクルで回す:

| # | 誰が | 何を |
| --- | --- | --- |
| 1 | ClaudeCode | ステージ指示書 `docs/detached-rework-stage-<ID>.md` を作成 (完了条件・触ってよいファイル・テスト要件を明記) |
| 2 | ユーザー | Codex に投入。プロンプト例: 「`docs/detached-rework-plan.md` の §2 (憲法) と `docs/detached-rework-stage-<ID>.md` を読んでから、指示書どおりに実装して」 |
| 3 | Codex | 実装 + テスト。同一ステージ内の往復は同一セッション (resume) で継続 |
| 4 | Codex | 完了条件の機械チェック (grep / cargo test) 結果を含む完了報告を書く |
| 5 | ClaudeCode | 検収: diff を指示書の完了条件と照合。指摘があれば 3 に戻す |
| 6 | ユーザー | 実機 smoke (指示書が指定する [smoke-matrix](archive/detached/detached-viewer-smoke-matrix-20260630.md) のケース) |
| 7 | — | 緑になったら master へ統合、次ステージへ |

- 検収 (5) は ClaudeCode の利用量節約のため「指示書との照合」に絞る。設計判断が
  必要な逸脱が見つかった場合のみ ClaudeCode が構造判断をする。
- 実装ブランチ: `detached-rework` (main working tree 上でよい。ただし**リワーク中は
  detached 関連を他セッションで並行して触らない**。並行作業が必要になったら
  worktree 分離 + `scripts/safe-worktree-remove.ps1` 運用)。
- コミットメッセージには `(detached-rework R<N>)` を含める (履歴の紐付け)。

## 4. ステージ構成

順序は提案書 §6 から変更している: **HWND 同定の根治 (提案書 S2) を最初に**やる。
現在進行中の振動バグを含む「窓の誤同定」クラスを最初に絶滅させるのが、以降の
ステージの検証を安定させる最短路のため。

### R0: スパイク — child viewport の HWND を geometry 非依存で取得できるか

- 提案書 §5.3 / §7-2 の未確認事項を確定する調査タスク。本体コードは変更しない。
- 指示書: [archive/detached/detached-rework-stage-r0.md](archive/detached/detached-rework-stage-r0.md)
- 成果物: 調査レポート + 使い捨てプロトタイプ。結論次第で R1 の実装方式が決まる:
  - (a) eframe/egui-winit/raw-window-handle 経由で直接取得できる → それを使う
  - (b) できない → 生成直前後の `EnumThreadWindows` 差分法 (提案書 §5.3)

### R1: HWND は生成イベントで 1 回だけ確定 — rect 捕捉を detached から全廃 (提案書 S2 / BA-1)

- R0 で確定した方式で、detached 窓 (active / passive とも) の HWND を生成時に確定し
  `IsWindow` 生存確認のみで運用する。
- **撤去対象** (完了条件として grep で 0 件を確認):
  - detached の host 同定経路からの `find_visible_thread_window_matching_rect*` 呼び出し
    (`capture_detached_viewer_host_hwnd_from_logical_rect` 系)
  - 振動バグ対応で入れた passive HWND 除外リスト
    (`find_visible_thread_window_matching_rect_excluding` + `passive_detached_host_hwnds`)
  - `detached_capture_rect_looks_like_default_viewport` 等、誤同定を前提にした防波堤
- **対象外** (rect 捕捉の非 detached 用途、そのまま残す):
  `raise_visible_thread_window_matching_rect` (窓 raise)、仮想デスクトップ同期
  (app.rs の `fs_viewport_virtual_desktop_synced_hwnd` 経路)、キー入力 subclass 導入
  (ui_fullscreen.rs)。→ R1 完了後に「確定 HWND レジストリを使う形に移行できるか」を
  別途評価する (backlog 化、必須ではない)。
- 実機 smoke: smoke-matrix S1/S3 の A/B 系 + 動画 detached の F12 往復。

### R2: 状態の集約 — `DetachedWindowRuntime` + reducer + placement 一本化 (提案書 S1 / BA-6, BA-7)

- **R2a** (挙動不変): `DetachedWindowRuntime { window_id, state, hwnd, linked, ... }`
  を導入し、R1 の hwnd registry を吸収。状態 enum
  `{ Opening, Active, Parked, ParkedLive, Resuming, Closing }` を定義し、既存遷移点
  から `transition_detached_window_state()` 1 本で**記録** (診断ログ専用の shadow state)。
  指示書: [stage-r2a](archive/detached/detached-rework-stage-r2a.md)
- **R2b** (挙動変更): Runtime を経由する park/close/activate routing と
  **§6-3 のメディア live-park (`ParkedLive`) を実装**する。純粋 reducer、合法遷移の
  検証、相互排他的な pending/flag の typed state 集約までを本来の完了条件とする
  (park 時にメディアは凍結せず native presenter を生かしたまま非アクティブ化、
  クリックで復帰、新メディア再生開始で旧窓 close)。実機 smoke は R2b 完了後に実施。
- **R2c**: placement を runtime に一本化 (settings は seed のみ)。
  **既定サイズ拒否ヒューリスティックは削除しない** (BA-5 が根治するまで防波堤として
  残す。2026-07-05 の実機で有効性を実証済み)。テスト検証のみで実機は最終 matrix に
  委ねる。

### R3: viewport identity を window_id に一本化 (提案書 S3 / BA-4)

- active / passive / fullscreen の ViewportId を window_id 由来に統一。
  `fs_viewport_generation` は content 世代専用に格下げ。
- 現行実装では `fullscreen_viewport_id()` が active session の `window_id` を最優先する。
  passive window も window_id 由来であり、このステージは実質完了している。
- active↔passive 切替・folder-nav reopen で OS 窓が作り直されないことをログで確認。

### R4 (実施判断はゲート C で): deferred viewport 化 + state machine 完成 (提案書 S4)

- `show_viewport_deferred` へ移行し「毎フレーム描かないと死ぬ」制約から解放。
  keep-alive / holdover / backstop の特殊フレーム分岐を撤去。
- リスク最大。R3 まで到達した時点の安定度と残バグの性質を見て、実施可否を
  ユーザー + ClaudeCode で判断する。R3 までで smoke が安定していれば見送り (= 出荷) も可。
- 現行には keepalive / holdover / backstop が残り、通常 render と複数の描画入口を構成する。
  single render entry 化は未実施である。

## 5. ゲート (ステージ間の判断点)

- **ゲート A (R0 完了後)**: 取得方式の確定。ClaudeCode が R1 指示書を方式に合わせて作成。
- **ゲート B (R1 完了後)**: 「窓の誤同定」クラスのバグが実機で消えたかを確認。
  ここで振動・小窓フラッシュ・host_lost ループの再発が観測されたら、原因を BA に
  対応付けて計画を修正する (先に進まない)。
- **ゲート C (R3 完了後)**: R4 の実施可否 + 出荷判断。出荷基準は §7。

## 6. スコープ判断 (2026-07-06 確定)

1. **動画 detached は第 1 弾に含める** (ユーザーが実使用しており、§6.3 の新要件も
   動画前提のため)。
2. **paused_bundle による復帰モデルは維持** (Fable 判断): R1 系の修正後、クリック
   限定の復帰は安定動作している。bundle を捨てて再オープンにすると zoom / ページ
   状態が失われる UX 退行になるため、割り切り案は採用しない。
3. **新要件: メディア窓の live-park (ユーザー決定 2026-07-06)**。再生中の動画 / 音声の
   detached 窓は、別の窓をアクティブ化しても**閉じずに再生を継続**する
   (現行は park 不能 → `close_legacy_detached` で閉じてしまう)。仕様:
   - live-park は OFF / ON の両モードに適用。メディア窓は常に最大 1 本
     (再生エンジンが 1 本のため)。当初案にあった pin は後続 CUT で撤去済み。
   - 非アクティブ中は映像と音声のみ継続。**操作は最初のクリックで復帰のみ**
     (シークバー等は復帰後に有効化。passive のクリック限定ルールと一貫)。
   - 別のメディアを新しく再生開始したら、live-park 中の古いメディア窓は**閉じる**。
   - 実装は R2b (状態 `ParkedLive`)。仕様書 implementation-plan への反映も R2b。

## 7. 出荷ゲート (リリース基準)

- [smoke-matrix](archive/detached/detached-viewer-smoke-matrix-20260630.md) の 3 設定セット × 全ケースを
  **連続 2 回**グリーン。
- マスタープランの基準は、その後 **2 週間の実機常用で新規 P1 ゼロ**
  (P2 以下は backlog 化して出荷可)。
- ただし 2026-07-07 の当該リリース出荷判断では、ユーザー判断により
  [出荷前チェックリスト](detached-rework-ship-checklist.md) の **1 日程度**へ短縮した。
  これは release-specific override であり、一般基準の変更ではない。
- `panic.log` に detached 起因の新規 panic なし (Y-32 / OOM 含む)。
- 満たせない場合は「設定既定 OFF の実験的機能」としての出荷、または動画 detached の
  部分封印 (§6-1) へフォールバック。

## 8. 現在の未コミット作業の扱い

振動バグ対応 (rect 捕捉への passive HWND 除外リスト、2026-07-05 時点で Codex が
作業中・未コミット) は**応急処置として完成させてコミットしてよい**。ただし:

- コミットメッセージに「stopgap: detached-rework R1 で除外リストごと撤去予定」と明記。
- これが landed してから R0 に着手する (作業ツリー衝突を避ける)。

## 9. 進捗記録

### 9.1 現況 (唯一の進捗表、R2b close を 2026-08-28 に反映)

この表だけを現行ステージ判定に使う。後続のコミット・検収記録は、各時点の実装履歴であり、
現在の完了判定ではない。コードから実装を確認できた範囲を記載し、7 月 24〜26 日分を含む
直近変更の手動検証状況は未確認とする。

| ステージ | 現況 | コード上の到達点 / 残件 |
| --- | --- | --- |
| R0 | **完了** | geometry 非依存の生成前後 HWND registry 方式を採用済み |
| R1 | **完了** | detached host HWND は registry 所有へ移行済み。キー入力 subclass の rect 探索は R1 の対象外として残り、BA-1 の後続課題 |
| R2a | **完了** | `DetachedWindowRuntime` と manager を導入済み |
| R2b | **完了 (2026-08-28、§9.8)** | Runtime routing / `ParkedLive` / context registry の所有型化に加え、presentation migration を `PresentationTransitionOwner` の純粋 reducer へ集約した。旧 `pending_detached_video_host_switch` / `native_video_mode_switch` は廃止し、host/native の publish・activation・retire・terminal close と z-order recovery permit を同じ request generation で所有する。R4 の deferred viewport / single render entry / host persistence は含まない |
| R2c | **完了** | placement は runtime 所有、settings は seed |
| R2d | **完了** | live-park と active 復帰の直列化を実装済み |
| R3 | **実質完了** | active session の `window_id` を ViewportId 決定で最優先し、passive も window_id 由来 |
| R4 | **未完** | keepalive / holdover / backstop はあるが、deferred viewport 化と single render entry 化は未実施。park で holdover が消える件は §10 の未解決項目 |
| CUT | **完了** | 現行は OFF=連動 1 窓、ON=独立複数窓。pin は撤去済み |

完了済みの拡張と、後続 lifecycle 整理は次のとおり。

| 項目 | 現況 | コード上の到達点 / 残件 |
| --- | --- | --- |
| stage-audio | **完了** | 音声も動画と共通の単一メディア窓へ接続済み |
| stage-folder-nav | **完了** | 独立静止画窓の通常画像 / PDF / ZIP の物理フォルダ移動を context-owned pending で実装済み |
| physical open routing | **実装済み** | strict target と detached `window_id` を維持して bundle 内で poll / apply |
| terminal close routing | **完了** | 7b991af0 の `ViewerContextBundle::cancel_all_context_work` と `Drop` 集約により、terminal retire は context-owned の全 in-flight producer を停止する。有限 pending は各 pending 型の `Drop` を維持 |
| nav lock ownership | **実装済み** | lock generation と遅延 nav intent は `ViewerContextBundle` 所有 |
| holdover ownership | **実装済み** | holdover texture は `ViewerContextBundle` とともに mount / swap |
| manager / session 分離 | **実装済み** | `DetachedWindowManager` と `ViewerSession` を導入済み |

### 9.2 実装・検収履歴

以下は当時の状態を保存した履歴である。たとえば R2b の当時の検収合格は、現在の
R2b 完了条件 (純粋 reducer / 合法遷移 / typed state 集約) を満たしたことを意味しない。

| ステージ | 状態 | 指示書 | 完了日 / メモ |
| --- | --- | --- | --- |
| R0 | **完了** (da4c6b5d、実機ログ解析済み 2026-07-05) | [stage-r0](archive/detached/detached-rework-stage-r0.md) | 差分法合格 (8/8 生成が created_count=1、同期生成、混入ゼロ)。旧 rect 捕捉は同一 rect に 9 HWND 重畳で交互捕捉チャーンを実測 = 振動バグの直接証拠。所見は [r0-report](archive/detached/detached-rework-stage-r0-report.md) 末尾 |
| R1 | **実装済み・検収合格 (01727a4c)。ゲート B: 振動/rect 誤同定の解消は確認、新規露出 2 件 → R1b へ** | [stage-r1](archive/detached/detached-rework-stage-r1.md) | 正味 −271 行、registry 一本化。ゲート B 実機 (2026-07-05) で①フォーカス到達だけで passive がアクティブ化しピンポン (`via=focus`)、②show 中の窓再生成を registry が取り逃がす穴 (no_new_window リトライ 37f) を発見 |
| R1b | **実装済み・検収合格 (41cfdc08)。ゲート B 再実施: R1/R1b 部分は正常動作を確認、別の既知 P2 が露出 → R1c へ** | [stage-r1b](archive/detached/detached-rework-stage-r1b.md) | クリックのみ復帰・focus 時間窓削除・未請求窓消去法。再実施実機 (2026-07-05) でクリック限定/registry/即時回復は正常動作。露出 2 件 = ①未 gate の font atlas resync (`native_video_backdrop_hide`) の discard パスが passive 窓を破棄→再生成 (BA-5 の 2 度目の実害、ピン再設計時の既知 P2 残)、②PDF 見開きの pause snapshot が単ページ凍結 (当初からの積み残し) |
| R1c | **完了** (727507e8、検収合格 + 実機で見開き/動画 F12 の解消確認 = **ゲート B 通過**) | [stage-r1c](archive/detached/detached-rework-stage-r1c.md) | 全 resync を gated wrapper に一本化 (遅延不可 reason なし)、見開き 2 ページ凍結。方針変更: 既定サイズ拒否ヒューリスティックは BA-5 根治まで残す |
| R2a | **完了** (807dbbf7、Fable 検収合格 2026-07-06) | [stage-r2a](archive/detached/detached-rework-stage-r2a.md) | Runtime 導入 + registry 吸収 + shadow state。state の読み取りは診断ログ 1 箇所のみ = 挙動不変を確認。hwnd テスト 7 本緑 |
| R2b | **fix3 (c192a09a) まで適用済み・Fable 検収合格。実機 gate は帰宅後バッチで** | [stage-r2b](archive/detached/detached-rework-stage-r2b.md) | 所見履歴: [findings-1](archive/detached/detached-rework-stage-r2b-findings-1.md) F1〜F4 → fix1 (76f36d94) / [findings-2](archive/detached/detached-rework-stage-r2b-findings-2.md) F5 クリック復帰不能 → fix2 (bfc6f530、実機確認済) / [findings-3](archive/detached/detached-rework-stage-r2b-findings-3.md) F6 メイン文脈持ち逃げ + F7 復帰時窓再生成 → fix3 (preserve_main_context clone 戻し + 復帰 commit を passive render 後に遅延、テスト固定)。F7 は **BA-5 gap フレームと確定 (実害 3 件目) → エスカレーション条件成立、R2d 新設** |
| R2c | **完了** (5858e391、Fable 検収合格 2026-07-06) | [stage-r2c](archive/detached/detached-rework-stage-r2c.md) | placement 旧フィールド grep 0 件・既定サイズ拒否は runtime 付け替えで温存・入力経路表 (§3.0.1) 追加。⚠ 報告 2 件は既知/backlog: 当時は音声 F12 detached が意図的 no-op (音楽 Inc7 で先送り、後続 stage-audio で解除)、gamepad folder-nav の foreground 依存は rework 外 backlog |
| R2d | **完了** (本体 55643b7b + fix1 67996621、実機確認済み 2026-07-06 夜) | [stage-r2d](archive/detached/detached-rework-stage-r2d.md) | 実機バッチで live-park 通し・メイン文脈無傷・動画窓 HWND 安定を確認。fix1 = deferred→immediate 復帰の未登録フレームを「activation commit の次 root frame 遅延」で解消 (実機でちらつき消失確認)。**残リスク: ParkedLive は BA-5 非免疫** (ゲート C / R4 で再評価) |

| findings-4 | fix (5a130ec9) 適用も **F8-v2 実機 NG** → CUT で経路ごと削除する方針に転換 | [findings-4](archive/detached/detached-rework-findings-4.md) | ログ確定: 連動窓の park が `park_legacy_active_to_passive` で Parked→Closing に上書きされ、Closing ガードが復帰要求を無限に無視。F9 (session_begin ストーム) / F10 (ログ間引き) は 5a130ec9 で対応済み |
| **CUT** | **完了** (実装 d3b56c15/64cddcab + fix1 f966a68c + fix2 5a71c196 + fix3 500cbd1f。§6 smoke 全消化 2026-07-07: OFF live-park 通し / ON 独立 3 枚 / ピン不在 / 設定 ON⇔OFF 切替の全窓クローズ + トースト OK) | [stage-cut](archive/detached/detached-rework-stage-cut.md) | **連動時の任意ピンを撤去、2 モード制へ** (ON=全窓独立/OFF=連動 1 枚のみ・passive にならない)。連動⇔独立境界のバグクラス (F8 系 3 連続) を設計から削除。設定切替時は全窓自動クローズ + トースト。live-park は両モード維持。ピンは将来「独立窓として複製」意味論で再導入可 |

| findings-8 | A1v4 (0f57c361) / A2 (939825b7) 適用済み | [findings-8](archive/detached/detached-rework-findings-8.md) | クリック取りこぼしを watcher スレッド化 (A1v3→v4)、open フラッシュを初回描画まで非可視化 (A2) |
| findings-9 | B1 (cff57ab1) / B2 (0f264f91) 適用済み。**B1 が多窓 churn の回帰を導入 → findings-10 へ** | [findings-9](archive/detached/detached-rework-findings-9.md) | B1 = stale-hwnd クリック棄却の解消 (生存監視 + watcher 修復) は成功。ただし追加した clear-on-park が回帰源。B2 = texture defer デカップリングは成功 (実機で deferred_for_resync=0) |
| findings-10 | **完了** (4901ac4f、実機で切替/PDF サムネ/別窓 PDF の解消確認 2026-07-07) | [findings-10](archive/detached/detached-rework-findings-10.md) | **B1 の clear-on-park (`handoff_clear_host_for_deferred`) を撤去**。park のたびに登録 hwnd を捨てる → 未確定化 → R2d 直列化が `show_viewport_deferred` をスキップ → egui が OS 窓を破棄・再生成する多窓 churn (実機 4 症状の主因)。証拠 = id=2 の park→再採用が短間隔では同一 HWND (窓生存)・多窓競合の 4.4s 間隔でのみ HWND 変化。B1 の生存監視/watcher 修復・B2 は残す |
| findings-11 | **指示書作成済み・実装待ち** (Fable 診断 2026-07-07) | [findings-11](archive/detached/detached-rework-findings-11.md) | C1 = **fa09cc5a (サムネ stale 掃除) の revert**: requested+Evicted は enqueue 後の正常 in-flight 状態で、stale と誤判定して毎フレーム remove→重複 requeue のループ (同一 idx に 2842 回/68s、55 idx)。ログ spam 16MB/68s が close 問題の証拠をローテートで破壊。C2 = 窓 close 時の別窓 消失/突然表示/再表示 (churn とは別機構)。C1/C3 適用後に MIV_DETACHED_WINDOW_DEBUG=1 で再現→機構確定 (修正は Fable 承認制)。C3 = logger デバッグ保持モード (デバッグ env フラグ時のみ 256MB × .bak1-4 の 4 世代、通常 16MB×1 は不変) = 手動ログ退避の廃止 (証拠喪失 2 回の再発防止、ユーザー承認 2026-07-07)。**C1 (c12d721b) / C3 (0a795d64) 完了・検収合格**。C2 の再現ログは C3 初回稼働で完全取得 → findings-12 で機構確定 |
| findings-12 | **完了** (D1=322c37a8 / D2=2a9f9a4e / D3=e362f3d7、検収合格。実機確認 4 点すべてクリア 2026-07-07: 複数窓切替/close OK・book open 時のグリッド静止 OK・読み込み中 book open のサムネ継続 OK) | [findings-12](archive/detached/detached-rework-findings-12.md) | D1 = close 時フラッシュ: font resync 発火の early-return (update_early, app.rs:44851) が render_detached_image_windows (45667) より前で return し deferred 登録ゼロの pass が発生 → egui が parked 窓を破棄 (BA-5 実害 4 件目)。再生成は initial_placement_applied=true のため既定 533x400 小窓で出現 = フラッシュ。修正 = early-return 前に deferred 登録 + hwnd clear 時に placement 再適用リセット。D2 = watcher repair が close 直後の dying hwnd (未請求化直後・生存中) を隣の窓に geometry 根拠で養子縁組 + 同一クリック二重解釈 (× 押下で隣窓 activate)。修正 = repair は対象窓の登録 hwnd が 0/死亡のときのみ。D3 = book open が main context 経由で load するため bundle 外グローバル (auto_aspect / queue+worker) が汚染 → ①メイングリッドのアスペクトリフロー = 「スクロールする」の正体 ②bundle 復元で requested が孤児化 = 元の「サムネ停止」の真の leak point (Codex の観測は実在、fa09cc5a は検出方法だけが誤り)。修正 = auto_aspect を bundle に追加 + swap-in で requested/pending_finalize クリア |
| findings-13 | **Phase 1 完了・クローズ** (計装 3bc9ce77、Fable 解析 2026-07-07: 全 2681 フレームで paint 欠落なし + 録画の合成結果クリーン = 消去法で scanout/DWM flip 遷移レベル [アプリ外] と確定。Phase 2 実施せず P3 環境依存としてクローズ、出荷ブロッカーにしない) |
| stage-settings | **完了** (e4e8535e、検収合格 2026-07-07。実機は ship-checklist と合流) | [stage-settings](archive/detached/detached-rework-stage-settings.md) | 設定 UI を「ビューワモード」(フル機能ウィンドウ / 複数ウィンドウ) の 1 構造に再構成。**複数ウィンドウモードは ZIP/PDF/本を常に直開きに固定** (ON×ページ一覧の組み合わせを設計から削除 = 検証パターン削減)。保存キー 3 つは不変 (auto_fullscreen_zip_pdf は v2.2.0 リリース済みのため実効値ヘルパーで override、マイグレーション不要)。findings-7 の ON×直開きOFF 象限テストのみ書き換え許可 |
| stage-audio | **完了** (Phase I=b2063ef3 / fix1=d9bb93c4 / fix2=27704d25 / fix2b=0925d749、検収合格 2026-07-07。実機 = 症状 A/B とも解消確認は fix2b 後の checklist と合流) | [stage-audio](archive/detached/detached-rework-stage-audio.md) | 音声 detached の no-op 解除 (F12 含む)。メディア窓は動画と共用 1 本・live-park 同規則・music_* 非 bundle 化 (メディア窓 1 本規則で混線を構造排除)。fix1 = ParkedLive 音声窓の最小ライブ描画 (方式 a)。fix2 = F11 を toggle_egui_viewer_window_mode_for_input に集約 (detached 中は borderless 切替)。fix2b = 音声モード中の host resync / presenter rect sync を no-op 化 (video_audio_mode_hides_native_presenter_for 所有境界、VST 中は除外) = F11 settle が hidden presenter に SwitchPlacement を投げて再表示される問題の根治 |
| findings-14 | **完了** (計装 6727e713 / 修正 5f6cd105、検収合格 2026-07-07) | [findings-14](archive/detached/detached-rework-findings-14.md) | 動画 detached 窓のドラッグ後振動 = 動画中毎フレーム seed (BA-5 防波堤) の builder position が 1 フレーム遅れの保存値を live 追従 → egui patch との周期 2 遅延フィードバック (最後の 2 報告値を永久往復)。修正 = builder_placement_latch (真の seed 契機のみ更新・生存中は定数) = echo 構造的消滅・フラッシュ防波堤は維持 |
| findings-15 | **完了** (27201f0c) | [findings-15](archive/detached/detached-rework-findings-15.md) | parked 窓復帰の速いクリックが up_dragged で棄却され 2 クリック必要 (G1) + × ボタンの間欠不発 (G2)。watcher / deferred 入力の findings-8 世代由来 (リワーク新規退行ではない)。ドラッグ判定を押下位置で層別 |
| findings-16 | **完了** (e3acbc76) | [findings-16](archive/detached/detached-rework-findings-16.md) | メイングリッドのフォルダ移動 (epoch bump) が detached PDF 窓の先読みページレンダを stale prune → `FsLoadResult::Failed` が fs_cache に焼き付き「デコード失敗」表示。フルスクリーン PDF レンダをグリッド epoch の対象外に |
| findings-17 | **完了** (cc488bd9) | [findings-17](archive/detached/detached-rework-findings-17.md) | 動画 live-park でメイングリッドの自動比率が 1:1 にリセット (findings-12 D3 の取り漏らし = `clone_current_viewer_context_grid_fields_into` に auto_aspect が無く default で復元)。clone 対象に追加 |
| findings-19 | **fix15 まで適用・検収済み** (eac47547〜01910684、実機 OK 記録あり: fix10〜12) | [findings-19](archive/detached/detached-rework-findings-19.md) | ON モードのアクティブ切替が close+reopen 往復で窓を再構築し高速切替で窓が消える (A/P1) + アクティブ化時に画像がわずかに移動 (B/P2)。fix10a=in-place park / fix10b=snapshot rect 一致 / fix11=passive の OS × ボタン / fix12=VST UI を main fullscreen 限定 / fix13 系=凍結見開きの trim/clip パリティ / fix14=trim bbox の runtime 焼き込み / fix15=trim 状態の viewer context 保持 |

**当時の判断: ゲート C (2026-07-06 到達)、スコープ決定 = CUT
(2026-07-07)。現在のステージ判定は §9.1 を正とする。**
**2026-07-09 追記: 出荷前品質レビュー (docs/archive/review-v2.3.0/final-report.md) で BA-7 系の構造修正を実施 (コミット 1bb26360): ロード複合体 (thumb channel / cancel_token / worker queue / keep atomic) の ViewerContextBundle 化 + bundle Drop teardown + legacy ParkedLive park の複合体引き継ぎ + unclaimed HWND fallback の可視性フィルタ (BA-1/BA-4)。凍結例外はユーザー指示。実機確認は archive/review-v2.3.0/fix-verification-checklist.md。**

**2026-07-09 夜 追記 (実機検証で出た findings-19 続報 + stage-media-window 前倒し、凍結例外はユーザー指示):**

- **クリック照準バグ** (findings-19 実機 3 件目の真因): parked 窓が重なっていると、activation watcher の down-edge 照準解決が「targets リスト先頭からの矩形あたり判定」で背面窓を選び、実クリック先 (cursor_root_hwnd) と不一致 → クリック丸ごと棄却。修正 = hwnd 一致 target を最優先で解決 (`detached_activation_target_for_cursor_root`)。リスト順 ≠ z-order。
- **stale window_id 再利用** (d6bf04f0) / **legacy park のゴースト連動セッション** (5c9be17d): 同夜の実機 2 件、個別修正済み。
- **連動 park 画像窓の復帰フォールバック**: 連動セッション由来の parked still (descriptor=none) は main の一覧変更で stamp_not_resolved になり復帰不能だった。`ViewerContextDescriptor::Image` を parked snapshot 専用フォールバックとして追加 (open ルーティングは不変)。activation は stamp 優先・解決不能時のみ親フォルダを窓内コンテキストとして開き直す。
- **stage-media-window (旧バックログ §1.7) 前倒し実装**: フル機能モードのサブオプション「動画・音声は別ウィンドウで再生」(`Settings::fullfeature_media_window` + 派生述語 `effective_media_in_media_window()`)。メディア窓インフラはモード非依存のまま、入口 (`requested_viewer_presentation_for_open` / F12 / カーソル同期 skip / grid open 前の unbundled live-park) だけ実効述語化。

### 9.3 DetachedWindowManager 構造分離 (2026-07-15)

`App` が直接所有していた window_id ごとの runtime map、activation watcher、HWND 生存判定用の
テスト状態を `src/app/detached_window_manager.rs` の `DetachedWindowManager` へ移した。
`DetachedWindowRuntime` と watcher の型・worker 実装も同モジュールへ移し、`App` は設定への
placement 永続化、メディア presenter、ログなど複数領域をまたぐオーケストレーションだけを担う。

2026-11-14の依頼50 Aで、このwatcherは撤去し、callback／native input ownerの離散入力から
Managerの同じintentへ配送する構造へ置き換えた（§11）。以下は構造分離当時の記録。

- runtime の生成、state / linked / placement / trim bbox / builder latch / HWND / deferred activation
  の変更は Manager の意味付き API を経由する。runtime map への直接変更は残さない。
- gamepad の固定入力は Manager が保持する最後の入力面を fallback に使う。通常は OS 前面 HWND
  を優先し、メイン HWND ならグリッド、それ以外の自プロセス HWND なら viewer を対象にする。
- マウス割り当てボタンは grid / viewer の呼び出し元が面を明示し、同じ context resolver へ渡す。
- gamepad picker overlay と中ボタン短クリック状態も発火面を所有する。別 viewport の描画・
  空入力 pass が、所有面の picker を二重描画したり短クリック開始状態を消したりしない。
- `ViewerContextBundle` の swap 廃止、`ViewerSession` / `MediaWindowSession` 導入、native presenter
  再設計はこの段階の対象外。Manager 抽出後も既存の表示・park / resume 意味論は維持する。

### 9.4 ViewerSession 準備分離 (2026-07-16、実機確認済み)

退避中の `ViewerContextBundle` が個別フィールドとして持っていた次の session 意味状態を
`src/app/viewer_session.rs` の `ViewerSession` に集約した。

- `ViewerPresentation`
- 最後に同期した `ViewerSyncStamp`
- independent detached の active 状態
- 次の静止画を detached で開く one-shot 状態
- session が使う detached window ID

現在表示中の session は、互換性を保つため引き続き `App` の既存フィールドへマウントする。
bundle との交換は `ViewerSession::swap_with_mounted` に集約し、5項目の追加・交換漏れを純粋な
round-trip test で固定した。退避 bundle を independent detached として再開するときも、4項目の
identity tuple を `activate_independent_detached` で同時設定する。

この段階では挙動変更を行わず、次は対象外とする。

- `ViewerContextBundle` 全体の swap 廃止、または表示中 `App` 状態の全面的な session 化
- `pending_detached_video_host_switch`、`video_audio_*`、`music_*` など media 固有状態
- HWND / placement / activation watcher (`DetachedWindowManager` 所有)
- native presenter / `MediaWindowSession` の再設計

自動テストに加え、active / passive 切替、ParkedLive 復帰、複数 detached 窓の切替・close を
Windows 実機で確認済み。次は表示中 `App` の session 化か `MediaWindowSession` のどちらへ
進むかを判断する。

### 9.5 R2 残件の再定義と、依存する 2 件の先行実施 (2026-08-21)

R2b の残件 (純粋 reducer / 合法遷移制約 / 散在 pending・flag の typed 集約) と、それに依存すると
記録されていた backlog §1.99 / §1.100 に着手した。**設計を 2 周レビューした結果、作業順を
§1.99 → §1.100 → R2e (所有の型化) に変更した** (利用者判断 2026-08-21)。

**所有の型化 (R2e) の設計は 2 版とも落とせず、第 3 版が要る。**
正本は [briefs/detached-r2e-ownership-design.md](briefs/detached-r2e-ownership-design.md)。
第 1 版 (単一スカラーで「今マウントされている所有者」を表す) は、次を表現できずに破棄した。

- **Vacant**: `take_current_viewer_context_bundle` は App に**空 bundle** を残す (`src/app.rs:16067`)
- **Building**: 新しい detached context は App のフィールド上で組み立てられる
  (`src/app.rs:39778` → `39885`)。identity は**予約済みだが未 commit** (serial は `39793` で払い出し済み)
- **押しのけられた bundle はスタックローカルにあり `self` から到達できない** (`src/app.rs:16103`)
- **owner に window_id は使えない**。フォルダ再オープンで意図的に再利用される (`src/app.rs:37568`)

第 2 版 (phase + slot map + 復元スタック) にも BLOCKER が 4 件残っている (同書 §6)。
所有の transaction が無い / `window_id → ViewerContextId` の対応表が無い /
ステージ分割がコンパイルできない切り方になっている / 「組み立て中は identity が無い」が誤り。

**第 3 版を書いた (2026-08-23、branch `r2e-ownership`、worktree `C:\home\mimageviewer-r2e`)。
Codex レビュー 6 巡で BLOCKER 0 に到達。**正本は同じファイル
[briefs/detached-r2e-ownership-design.md](briefs/detached-r2e-ownership-design.md)。要点:

- 診断は 1 つ ——「1 個の保管場所の値の有無で、identity 以外の軸 (所在 / 駆動者 / 時制) を
  答えている」。**修理は 3 箇所に分かれる**: 所在 = R2e、右ドラッグの producer = R2f、
  placement の現在/復元ジオメトリ = レーン A-0 (§1.4)。R2e に 3 件全部を持ち込まない。
- 保管を 1 箇所に統合する。`active_detached_viewer_context` と `paused_bundle` の往復を
  registry の slot 1 種類にし、active か parked かは `DetachedWindowRuntime.state` だけが持つ。
- `ViewerContextId` に `Main` 変種を置かない (`Main` は identity ではなく binding)。
- 所有を動かす操作は mount / build / fork / retire / promote の 5 transaction だけ。
  生 bundle を返す API を 1 つも置かない。
- binding は registry 所有で `bind` / `unbind` / `transfer` の 3 本。build 中の binding は
  予約として積み、commit と同時にだけ公開する。
- 完了確認の第一の門は **Rust の可視性** (型を registry モジュールへ移してフィールドを private に
  すると、生成 / destructure / 生 swap がモジュール外で書けなくなる)。syn 監査 (A1〜A7) は
  可視性で表せない残りだけを見る。塞げない穴 (マクロ展開 / ローカル関数エイリアス /
  別モジュール再エクスポート / 意味的到達可能性) は明記した。
- ステージは ① 抽象データ構造 → ②-pre 手書き mount の helper 化 → ②-a 終端 digest →
  ②-b 型の移設 → ②-c accessor と監査 → **②-d 保管・binding・transaction の一括切替 (1 コミット)**
  → ②-e 完全 private と allowlist → ③ 巡回 → ④ 非同期 identity。各段の終了時に
  コンパイルが通る状態を明記した。

レビューで訂正した事実 (実装時に踏まないこと):

- **folder-nav reopen (Ctrl+↑↓) は「同じ窓・同じ context・新しいフォルダ」**。
  `close_fullscreen_for_folder_nav_reopen` ([app.rs:52211](../src/app.rs:52211)) は
  マウント中の context を保つ。window_id 再利用は ViewportId を安定させるためで、
  context の差し替えではない。
- **生きた context 同士で窓が移る経路は実在する**: live-media fork
  ([app.rs:41868](../src/app.rs:41868))。`transfer_window_binding` が要る。
- **build transaction は 2 本ある**: `start_active_detached_book_context_with_start` と
  `open_bookmark_media_in_detached_context` ([startup_ops.rs:608](../src/app/startup_ops.rs:608))。
  後者には正常な失敗経路があるので `BuildOutcome::Abort` が要る。
- **App の投影は空にできない** (225 個の実フィールドで `Option` ではない)。
  「取り出す」と「空を据える」は 1 動作。
- abort の drop は **main を戻した後** ([startup_ops.rs:652](../src/app/startup_ops.rs:652)〜654)。
- `ViewerContextBundle` は **225 フィールド**。tests.rs 側の参照は 294 行。

ステージ①の実装指示書は
[detached-rework-stage-r2e-1.md](detached-rework-stage-r2e-1.md) (2026-08-23)。
`ContextTable<P>` (payload ジェネリックの状態機械) を 1 モジュール追加するだけで、
production は `mod` 宣言 1 行しか変わらない。**モジュール外への公開は 0 件**
(②-e で入れる監査 A4 の allowlist が空から始まる)。実機 smoke 不要。

**ステージ① 完了 (2026-08-23、実装 = Codex / 検収 = ClaudeCode)。**
`src/app/viewer_context_registry.rs` (1,400 行弱) + `src/app.rs` の `mod` 宣言 1 行のみ。
挙動不変 (誰からも呼ばれない)。registry テスト 22 本、ライブラリ全体 6224 本が緑、
`cargo fmt --check` clean、公開項目 0、非 test cfg 0、既存テストファイルの差分ゼロ。

検収で見つかった **BLOCKER 2 件** (いずれも修正済み。②以降で同じ罠を踏まないこと):

1. **`main` が指す context を retire できてしまい I4 が回復不能に壊れた。**
   fork → 別 context を mount → 旧 main が `AtRest` → `begin_retire(main)` が通る。
   以後 `main()` は Retired な id を指し、mount も promote もできない。
   → `RetireError::IsMain` で拒否する。**main は `promote` で置き換えるもので、破棄しない。**
   「`main` が非 Option だから I4 は守られる」は**誤り**だった (名前が常にあることと、
   指す先が存在することは別)。
2. **op ベクタのテストが fork の policy を固定していなかった。**
   `plan_fork(LiveMediaPark)` が `ForkProjectionIntoTransient(MaterializedStillOpen)` を
   返す実装でも全テストが通った。②-d では policy が 225 フィールドの move / clone 分けを
   決めるので、間違えると静かに壊れる。→ 両 policy の完全一致 assert + 派生 payload の検証。

**②-d への申し送り**: ①の failpoint sweep は **op と op の境目**にしか panic を注入しない。
op の内部で binding を早く公開して正常終了までに戻す実装は検出できない。production の
`ReplaceProjectionWithFreshEmpty` / `RestoreProjectionAndDropDisplacedEmpty` は
`swap_viewer_context_bundle` を通り、その中で rating 同期と visible index 再構築が走る
= **op の内部で panic し得る**。②-d では swap の内側にも failpoint を刺すこと。

**ステージ②-pre 完了 (2026-08-24、実装 = Codex / 検収 = ClaudeCode)。実機 smoke 待ち。**
指示書 [detached-rework-stage-r2e-2pre.md](detached-rework-stage-r2e-2pre.md)、
憲法 §2 の合意は §11 の 2026-08-23 の項。手書き mount 18 箇所 (active 9 / parked 9) を
`with_active_detached_viewer_context` と新設 `with_paused_detached_context` の 2 本へ集約。
`src/app.rs` は正味 19 行減、`src/app/tests.rs` は 592 行追加・**削除ゼロ**、
ライブラリ全体 6235 本が緑。mount inventory は active take 4 件 / parked take 5 件
(= helper 2 本 + 変換しない 7 箇所) で手書きは 0。

検収で見つかった **P1 1 件** (修正済み):

- **parked-live の入力 marker が panic でリークした。** VST3 の deferred consume は
  marker を立てて実行し**後で**戻していたので、consume が panic すると helper が投影と
  bundle を復元する一方 marker は `Some(id)` のまま残り、**「main がマウント中なのに
  marker は parked 窓を指す」**という旧コードには作れない状態になった
  (旧コードは panic 時に parked 投影をマウントしたまま落ちるので両者は一致していた)。
  → 呼び出し元側で `catch_unwind` → marker 復元 → `resume_unwind`。
  **helper は marker 非関与のまま** (§11 の合意どおり)。

**「落ちないテスト」を 4 件強化した**(いずれもこのステージ特有の誤実装を通してしまう形だった):

- 窓が closure 内で閉じられるテストに**後続の兄弟窓**を足した (無いと、id ではなく
  保存した index で戻す誤実装が通る)
- 累積値の不変テストを **true 始まり**にした (false 始まりだと「代入で累積を潰す」誤りを検出できない)
- 「既にマウント中の context も処理される」を、**どの context に何回走ったかの列を完全一致で
  検証**する形にした (「1 回以上」だと parked ループを丸ごと飛ばす実装も二重実行も通る)
- panic 経路そのもののテストが無かったので追加した

**②-d への申し送り** (設計 §7 ②-d に記録):
現行の全 context 操作は「マウント中を先に処理 → その後 parked を巡回」で、マウント中のものは
巡回に含まれない。②-d の統一 mount は「既にマウント済みなら swap せず `f` を実行」するので、
**巡回側にマウント中の id が含まれると `f` が 2 回走る**。上の exactly-once テストが
それを捕まえるので、②-d で弱めないこと。ほかに、②-pre が holder 側に残した前置きフィルタ
2 箇所 (vst3 の pending 判定 / rename 述語) を `ContextRef` 経由へ移すこと。

**実機 smoke (2026-08-24) で挙がった 2 件** — どちらも②-pre の退行ではない
(`release_viewer_surfaces_for_removed_paths` も `stale_before_apply` も
`git diff 488e00f0..HEAD -- src/app.rs` に 1 行も出てこない):

1. **ファイル名変更で開いていた PDF ウィンドウが閉じる → 仕様として確認済み (利用者判断 2026-08-24)。**
   `poll_rename_pending` ([ui_dialogs/rename_item.rs:139](../src/ui_dialogs/rename_item.rs:139)) が
   `release_viewer_surfaces_for_removed_paths(.., "rename_old_path")` を呼び、旧パスを表示している
   viewer を active / parked とも閉じる ([app.rs:27709](../src/app.rs:27709))。
   **新パスで開き直す形には変えない。** 動画では開き直しても再生が一度止まるので、
   「移動されたら閉じる」方が動きとして自然、という判断。
   ⚠ **将来これを「症状」と誤認して開き直しを実装しないこと。**
2. **PDF のレーティングが import 後に右パネルへ反映されない** → **表示側の既存問題だった。**
   import も refresh も正常で、**グリッドはコンテナキー、右パネルは現在ページのキー**を読んでいて
   どちらも正しい値を出していた。パネルにコンテナ★を出す行は存在したが、対象を
   **タグ行のラベル文字列 `"フォルダ"` を探して**決めていたため、PDF ページ (ラベル `None`) では
   行が見つからず出なかった。→ `current_container_rating_target()` を正にする形へ修正 (fa731724)。
   ついでに ZIP 内ディレクトリの合成キー誤読と、コンテナ★書き込みの種別 (`Folder` 固定) と
   Undo 欠落も直った。
3. **インポートで別ウィンドウの動画が停止し、窓が真っ黒になる** → **既存の重大な不具合だった**
   (導入は 2026-07-23 の `c169a081`)。代表サムネの更新が **`load_folder()` = ナビゲーションの
   プリミティブ**を呼んでおり、`start_loading_items_inner` → `close_fullscreen` まで走っていた。
   影響 context ごとに 1 回走るので、parked-live の動画はプレイヤーがキャッシュから落ちて
   presenter が停止し、アクティブな静止画 context は静止 snapshot 化されて次フレームで
   bundle が drop された (detached 窓が main 由来の `items_gen` を持っていたのはこれ)。
   → キャッシュ更新をナビゲーションで書くのをやめ、影響サムネの evict / 不要 `#pin:` 行の削除 /
   video pin の再 seed / context 所有の worker channel 交換に置き換えた (b3ea74bb)。
4. **★の Ctrl+Z がパネルから効かない** → **同じ書き込みなのに操作元で挙動が違っていた。**
   フルスクリーンのキーと動画 HUD は自分の呼び出し側で Undo を記録していたが、パネルと
   音楽パネルは記録していなかった。→ 記録を書き込みと同じ場所 (`set_rating`) へ移し、
   呼び出し側のコピー 2 つを削除 (6316102c)。グリッド一括は「操作 1 回 = 1 エントリ」を維持。

**実機 smoke 全項目グリーン (利用者確認 2026-08-24)。②-pre 完了。**

⚠ 上の 2〜4 はいずれも**②-pre の退行ではない**が、**レーンの外**の修正である。
2 と 4 は表示・Undo の一貫性、3 は「ナビゲーションのプリミティブをキャッシュ更新に再利用していた」
という R2e と同じ形の構造問題。3 の教訓は②-d に効く: **所有権を動かす経路を、別の目的で
呼び直さない。**

**ステージ②-a も完了** (2026-08-24、`3c435070`、指示書
[detached-rework-stage-r2e-2a.md](detached-rework-stage-r2e-2a.md))。
終端 2 本 — ブックマーク照合と メディア teardown — が生 bundle を外へ出さなくなった。
`ClosedBookmarkSummary` が reconcile の読む 4 値 + PDF パスワードの bool を運び、
teardown は窓ごとに plan → normalize clear → drop してから App-global の後始末をする。
**保管も挙動も変えていない。** lib テスト 6251 件緑。

指示書で「推測せず確かめろ」と書いた 2 点の結論:

- **PDF パスワードの畳みが `detached_viewport_finalized` 側に無いのは意図的。**
  両分岐とも `should_drop` の内側にあり、`should_drop` は
  `active_detached_transition_outstanding()` が偽であることを要求する。この述語は
  **detached bundle をマウントした状態で評価される**うえ `pdf_password_request.is_some()` を
  含むので、そこへ来る context は request を持ち得ない。畳みが効くのは gate の無い
  明示 close 経路 (`close_current_active_detached_viewer_context`) の方である。
- **teardown plan の入力は context を跨がない。** よって 2 窓目の plan を 1 窓目の drop 後に
  作っても値は同じ。加えて、App-global の後始末より前に走るようになった
  `normalize_ui_states` / `normalize_auto_scan_suppressed` の clear は
  **`Copy` の素データで `Drop` を持たない**ため観測不能で、後始末側は plans と main 自身の
  state しか読まない (`cancel_viewer_context_teardown_normalize` /
  `clear_music_state_after_viewer_context_teardown` を確認済み)。

⚠ **検収で 1 件差し戻した。指示書の要求が間違っていた。**
指示書に「追加テストは現行コードで必ず落ちること」と書いたが、**この段は挙動不変なので
挙動テストは原理的に落ちない**。実装側はそれを `include_str!("../app.rs").contains(...)` の
**ソース文字列 assertion 3 本**で満たしていた。これは (1) 完了判定を grep でやらないという
設計 §6 に反し、(2) 目的の文字列が消えた瞬間から永久に真になって何も守らなくなり、
(3) ②-b / ②-d で当の関数が移動すると腐る。3 本とも削除し、うち 1 本が守っていた
「窓が bundle を持たないとき」のテストは**混在ケース** (bundle 無しの窓を先頭に置く) へ
書き直した。

**挙動不変の段では「旧コードで落ちること」ではなく「間違った新コードで落ちること」を
要求する。** 今回はそれを mutation で実証した:

| 変異 | 落ちたテスト |
| --- | --- |
| bundle が無い窓で `continue` せず `break` する | `media_teardown_skips_a_bundleless_window_without_abandoning_the_rest` (新規) |
| tile-companion / mode-switch の判定を take の後に動かす | `parked_close_clears_bundle_owned_tile_companion_without_pending` (既存) |

2 つ目は、§3.3 の「判定をループより前から動かすな」を**既存テストが既に守っていた**ことの
確認でもある。

**ステージ②-b も完了** (2026-08-24、`fd121be3`、指示書
[detached-rework-stage-r2e-2b.md](detached-rework-stage-r2e-2b.md))。
`ViewerContextBundle` (225 フィールド) / `Drop` / `impl` 3 メソッド /
`swap_viewer_context_bundle` / `split_current_context_preserving_main_grid` の 5 ブロック
1602 行が `src/app/viewer_context_registry.rs` へ移った。**純粋な移設**で、5 ブロックの
SHA-256 が可視性接頭辞を除いて一致することを実装側が確認している。
lib テスト 6251 件緑 (件数不変)、`src/app/tests.rs` は無変更。

- **実効可視性は変わっていない。** 移設前は app.rs 内の private = `app` とその子孫から見える。
  移設後は `pub(in crate::app)` = 同じ範囲。**広げていない**ことを検収で確認済み
  (移設領域に `pub` / `pub(crate)` が 1 つも無い)。
- 素直に移すと壊れる 2 点を指示書で先に潰した:
  **①`impl App` のメソッドの private は「`impl` を書いたモジュール」の private** なので、
  移設した 2 プリミティブには `pub(in crate::app)` が要る。
  **②`#![allow(dead_code)]` はファイル全体に効く**ので、そのままだと production 型にもかかり
  未使用フィールドの検出が止まる。stage ① の非テスト 13 項目への個別付与に置き換えた
  (②-d で registry が本番に繋がったら全部外す)。
- ②-e で弾けるようになるのはこの移設の結果である。今はまだフィールドが
  `pub(in crate::app)` なので**何も弾けていない**。

**設計の②-c は 3 つに割った。** 「accessor 移行」と「監査ツール導入」は共有するものが無く、
accessor 側も**読みと書きで性質が違う**ため。②-c1 (読み) / ②-c1b (書き) / ②-c2 (監査ツール)。

**ステージ②-c1 完了** (2026-08-25、`2918e639`、指示書
[detached-rework-stage-r2e-2c1.md](detached-rework-stage-r2e-2c1.md))。
lib テスト 6251 件緑 (件数不変)。

### 対象を数えた — 見積もりを使わなかった

設計 B-3 の「~26 種」を使わず、**225 フィールドを一時的に private にして
`cargo check -p mimageviewer --bin mimageviewer-core` を通した**。設計 §6.1 の完了判定は
この性質そのものなので、ここで一度使って確かめた意味もある。

| | 箇所 |
| --- | --- |
| 外部アクセス 合計 | 164 |
| うち `split_materialized_physical_context_for_independent_still_open` の中 | 31 |
| うち **書き** | 27 |
| **読み (②-c1 の対象)** | **106** (21 フィールド) |

⚠ **見積もりとの差より重要だったのは、27 箇所が書きだったこと。** 書きに場当たりで setter を
生やすのは設計 §6.2 が名指しする「公開面が静かに育つ」に当たるので、②-c1b へ回した。

### ②-c1 で分かったこと

- **`ViewerSession` には mounted 側の実体が無い。** App は `last_viewer_sync_stamp` /
  `detached_viewer_window_id` / `detached_viewer_independent_active` を**別々のミラー
  フィールド**として持ち、`ViewerSession::swap_with_mounted` が対応付けている。よって
  `ContextRef` からは `&ViewerSession` を返せず、**成分 3 つの accessor に分解**した。
  「mounted 側は bundle の逐語ミラー」という素朴な前提が成り立たない実例。
- `contains_video` の 2 本は **`self.` と `bundle.` の違いだけで一字一句同じ**だった。
  3 経路が 1 本になった。`is_music_consumer` の片方は元から delegate だけの wrapper。

### 検収で 1 件差し戻した — `impl Into<ContextRef>`

helper 3 本が `impl Into<ContextRef<'a>>` を取り、`From<&ViewerContextBundle> for ContextRef`
経由で `&bundle` をそのまま渡せる形になっていた。**`src/app/tests.rs` を無変更にする**という
指示書の条件を満たすためだったが、
① 生の `&ViewerContextBundle` が helper 境界を**暗黙に**越え続ける、
② 設計 §6.3 の A4 が「ジェネリック境界と trait 実装は可視性だけ見る監査を素通りする」と
名指ししている形そのもの、の 2 点で採らなかった。helper は `ContextRef<'_>` を直接取り、
テスト 6 箇所が `ContextRef::at_rest(...)` と明示するようにした。
**「テストを触らない」は「API の変化をテストで糊塗しない」ための代理条件**であって、
読み口を明示するための 6 行の書き換えはそれに当たらない。

### ⚠ 数が合っても中身は変わり得る

完了判定を「private 化したとき残る E0616 がちょうど 27」としたが、**27 のまま中身が入れ替わって
いた**。私の分類器が `bundle.viewer_session.activate_independent_detached(..)` のような
「フィールド経由の mutating メソッド呼び出し」を読みと誤判定していたためで、実装側は
それらに狭い名前付き操作を足し (`activate_independent_detached_session` /
`pause_animations_for_remote_session` / `adopt_bookmark_media_open_pending`)、
代わりに catalogue 済みだった `details_order.clear()` を `clear_details_order()` へ変えていた。
差し引き 27 のまま。**リストを突き合わせるまで気づけなかった。数だけの門は弱い。**

### ②-c1b の材料 (②-c1 完了後の実測、`2918e639`)

残る 27 箇所。**この 4 本は既に②-c1 で名前付き操作になっている**ので、②-c1b は同じ形に揃える:
`clear_details_order` / `activate_independent_detached_session` /
`pause_animations_for_remote_session` / `adopt_bookmark_media_open_pending`。

| # | 束 | 箇所 (`2918e639`) |
| --- | --- | --- |
| W1 | tag prewarm 起動 | app.rs:27289 / 27296 (同じ代入が 2 箇所) |
| W2 | normalize state の破棄 | app.rs:38495 / 38496 (設計 §4.4 が `clear_normalize_state()` と命名済み) |
| W3 | auto-open intent の解除 | app.rs:39210〜39213 (4 フラグ) / 40105〜40106 (**同じ 4 つのうち 2 つだけ**) |
| W4 | detached physical への読み替え | app.rs:40983〜41000 (9 箇所。`details_order` は②-c1 で分離済みなので**畳み直すこと**) |
| W5 | index を指し直す | app.rs:41210〜41217 (7 箇所。`viewer_session` への直接代入を含む) |
| W6 | bookmark_view_state の設定 | startup_ops.rs:591 |

⚠ **W3 の非対称は②-c1b で結論を出す。** 意図的な部分解除か、同型経路の直し残しか。

**ステージ②-c1b 完了** (2026-08-25、`2894926c`、指示書
[detached-rework-stage-r2e-2c1b.md](detached-rework-stage-r2e-2c1b.md))。
書き 27 箇所が registry モジュール内の名前付き操作になった。lib テスト 6251 件緑 (件数不変)。

### 到達点: 非テストのビルドは 225 フィールド private で通る

`ViewerContextBundle` の全 225 フィールドを private にして
`cargo check -p mimageviewer --bin mimageviewer-core` が **E0616 ゼロ・exit 0**。
設計 §6.1 が「モジュールの外では struct literal も destructure も `empty()` も
言語仕様として書けなくなる」と言っている状態に、**非テスト面では既に到達している**。
残るのは `src/app/tests.rs` からの直接アクセスだけで、それが②-e (`test_access`) の仕事。

主な操作: `ensure_tag_prewarm_started` / `clear_normalize_state` (設計 §4.4 の命名) /
`activate_parked_live_as_independent_detached` / `activate_passive_as_independent_detached` /
`become_independent_detached_viewer` / `retarget_bookmark_media_open` /
`split_materialized_physical_context_for_detached_scope` (fork + 絞り込みを 1 本に)。

**ステージ②-d 実装完了・実機 smoke 待ち (2026-08-25、`bf391e6a`。指示書
[detached-rework-stage-r2e-2d.md](detached-rework-stage-r2e-2d.md))。**
`App::active_detached_viewer_context` と `DetachedImageWindowSnapshot::paused_bundle` を削除し、
production の唯一の保管先を `ViewerContextRegistry` の slot に切り替えた。registry は
`ViewerContextId` / `ContextResidence`、window↔context の双方向 binding、mount / build / fork /
retire / promote の 5 transaction を所有する。build の binding は commit まで公開せず、
live-media fork は binding を旧 main から新 context へ transfer する。

- §6.5 の 3 stopgap は `locate_window_context()` と `ContextResidence` の問い合わせへ置換した。
  active / parked は保管場所ではなく `DetachedWindowRuntime.state` が引き続き表す。
- 全 context 操作は mounted id を先に 1 回処理し、同じ id を registry 巡回から除外する。
  `all_context_clear_processes_a_paused_context_that_is_already_mounted` の完全一致列は維持した。
- VST3 と rename の前置きフィルタは `ContextRef` へ移した。VST3 consume の marker 復元は
  呼び出し元の `catch_unwind` 境界に残した。
- swap 内部 failpoint を production payload の build abort / panic unwind に対して追加し、
  I8 (commit 前の binding 非公開) を確認した。`RetireError::IsMain` と
  `highest_reserved_serial` による Retired / Unknown の区別も維持している。
- 4 one-shot の解除は registry 内の activate 操作へ集約した。ただし mounted 側に
  `ViewerSession` の逐語実体があるとは扱わず、App の 3 ミラーは従来どおり個別に復元する。
- 監査 A1 / A5 を有効化した。A1 は bundle 型の registry 外流出、A5 は旧 2 識別子の復活を
  fixture で検出する。production 監査は既知の `activate_snapshot` 1 件だけを維持している。
- library は 6285 tests / exit 0、audit は 25 tests / exit 0。実機では F12 still の
  always-new / reuse、PDF/ZIP の park・resume と folder-nav、video/audio の live park・resume と
  main context change promote、複数窓の順不同 close、右ドラッグ / keep-alive、tray / remote、
  native presenter の HWND / focus / z-order を確認する。

### ②-d 回帰修正と dead API 清算 (2026-08-25)

detached 動画の host 準備前に作った `NativeVideoOpenPending` が再開しない回帰を修正した。
pending は enqueue 時の `native_video_parked_live_input_window_id` を owner として持ち、poll は
その値を現在の marker と比較していた。②-d で marker の set / restore が registry mount の
closure 内へ移ったため、**同じ viewer context のままでも marker の寿命だけが先に終わる**。
この場合 owner gate は deadline 判定と repaint 要求より前で return し、host が登録された後も
pending が永久に残った。marker は入力 routing の一時 policy であって context identity ではない。

修正後の regular-open pending は enqueue 時の `ViewerContextId` を持つ。App の投影が Building
中でも予約済み ID を取得でき、AtRest / Mounted の移動や window binding の変化では owner を
書き換えない。live-media fork で payload が新 context へ分岐する transaction だけが pending
owner も同時に transfer する。poll は現在 App に投影された context ID と照合する。host 準備判定
自体は従来どおり、登録済み HWND に対する `GetClientRect` の正サイズで成立する。

回帰テストは marker がある状態で defer し、marker を復元した次 frame で host 未準備の待機を
確認した後、同じ context を再 mount して host 準備済みにすると resume callback が実行され、
pending が消えるところまで固定する。pending の生成だけを確認するテストではない。

②-d が残した dead item 16 個 (warning group 11 件) も清算した。旧 bundle-side の bookmark retarget / tag prewarm /
remote animation pause / detached activation / promote helper は、実際に
`with_viewer_context` から呼ばれる mounted-side 実装へ置換済みだったため削除した。
window binding の公開 transfer wrapper 2 本は、`finish_fork` が同じ `transfer_core` を ownership
transaction 内で直接呼ぶため削除した。未使用の汎用巡回 helper、read accessor 2 本、
`ContextMut` の未使用 ID も削除した。

`ViewerContextBundle::pause_background_work_keep_current_frame` については、失われた挙動ではなかった。
②-d の同じ差分が同内容の `App::pause_mounted_background_work_keep_current_frame` を追加し、
`pause_current_active_viewer_context` の mount closure 内で snapshot 作成直後・AtRest へ戻す前に
呼んでいる。final-AI cancellation を含む既存の実 park テストもこの経路を通る。したがって未使用の
bundle 版は重複として削除し、その同等性テストは mounted-side 実装へ移した。

### 検収 (ClaudeCode、2026-08-25)

**テストが減っていないことを最優先で確認した** (この段は `src/app/tests.rs` が
956 追加 / 1238 削除 = 差し引き 282 行減っているため)。

- `src/app/tests.rs` の `#[test]` 数は **1399 → 1399 で不変**。消えた 6 つの識別子は
  helper 3 つ (`paused_test_window` / `parked_bundle_snapshot` /
  `passive_right_drag_image_bundle`) と、**改名された test 3 つ**だった:
  `paused_detached_mount_skips_missing_bundle_and_window` →
  `window_mount_rejects_unbound_snapshot_and_unknown_window`、
  `paused_detached_mount_drops_bundle_when_target_closes_inside_closure` →
  `window_mount_round_trips_context_when_snapshot_vector_changes_inside_closure`、
  `exit_resume_harvest_reads_active_and_paused_bundles_without_dropping_them` →
  `..._active_and_parked_contexts_without_dropping_them`。
  行数減はテスト本体ではなく**セットアップの共通化** (直書き 4 行 →
  `push_window_context_for_test` 1 行) による。
  ⚠ 2 番目の改名は**意味も変わっている**: 窓の snapshot が消えても context は registry に
  残るので drop されない。これは②-d の目的そのものであって退行ではない。
- 保護指定した 2 本は健在。`all_context_clear_processes_a_paused_context_that_is_already_mounted`
  の**完全一致列の assert は diff に現れない = 無変更**。差分は setup の移行のみ。
- test helper と failpoint は**すべて `#[cfg(all(test, windows))]`** で、production に costs が無い。
  failpoint は**本物の `swap_viewer_context_bundle` の内側** (rating 同期と
  visible index 再構築の直後) に刺さっている。
- 独立実行: `cargo fmt --check` 無出力 / `cargo run -p viewer_context_audit` exit 0 (既知の指摘
  1 件のまま) / `cargo test -p viewer_context_audit` 25 件 / **`rg "active_detached_viewer_context|paused_bundle"
  src/ -g "!viewer_context_registry.rs"` が 0 件** / `cargo test -p mimageviewer --lib` **6258 passed**。
- registry モジュールの `#[test]` は 22 → 29 (+7)。lib 件数 6251 → 6258 と一致する。

### 実機 smoke 結果 (2026-08-25)

| シナリオ | 結果 |
| --- | --- |
| 1 複数ウィンドウ (always-new) の静止画・順不同 close | **OK** |
| 2 フル機能ウィンドウの窓再利用・フォルダ移動 | **OK** |
| 3 PDF を別ウィンドウで | **OK** |
| 4 detached 動画の再生 | **OK** (下の退行を直した後) |
| 7 複数ウィンドウで PDF / 動画を開閉 | **OK** |
| 5 VST3 | **OK** |
| 6 parked 右ドラッグ (非アクティブ窓へのリング) | **OK** |
| 8 マルチモニター (窓移動 / 最小化・復元) | **OK** |

**②-d の実機 smoke は完了 (2026-08-25)。**

- 8 の「VST GUI の開閉」は**確認対象外だった**。in-window モードは設計上 VST を対象外にしており、
  フルスクリーン以外へ切り替える時点で VST GUI を自動的に隠す
  ([native_video.rs](../src/app/native_video.rs) の placement 切替、
  「in-window モードは VST を対象外にするため」のコメント)。利用者の観測どおりで正常。
- smoke 中に F12 の placement 往復が遅いという指摘が出たが、**利用者が v3.2.0 と v3.0.0
  ポータブルでも同じだと確認した既存の問題**。R2e は presenter 本体を 1 行も触っていない。
  backlog [next-release-backlog.md](next-release-backlog.md) **§1.116** に、
  共有出力プール枯渇のログ証拠付きで積んだ。

### ステージ②-e 完了: bundle の言語境界と audit A4 / A6 (2026-08-25)

`ViewerContextBundle` の 225 フィールドをすべて module private にし、`empty()` /
`set_items_generation()` / `clear_normalize_state()` も registry module private にした。
registry 外では struct literal、destructure、field access、`empty()` 呼び出しを Rust の可視性規則が
拒否する。production / detached の挙動は変えていない。

- `src/app/tests.rs` の bundle 構築 103 箇所と field write 約 230 箇所は、context を一時 mount して
  `&mut App` を受け取る closure setup へ移した。読み取り assertion も mounted App 上で行う。
  assertion マクロ数・期待値・message は変更していない。
- bundle を引数／戻り値にする test helper は削除した。`build_window_context_for_test` は
  `install_window_context_for_test` の closure 版後継であり、snapshot を追加しない at-rest window
  context の構築に必要。test 専用 registry 入口は 14 → 9 に減った。
- A3 の `tests.rs` 特例除外を削除した。A4 は production registry の正規化 API 指紋 62 件を
  完全一致 allowlist とし、正確な可視性、generic / bound / where、public field / variant、
  re-export、公開型への trait impl と関連型まで固定する。
- A6 は設計が想定した未実装の `viewer_context_registry::test_access::` ではなく、実在する
  `#[cfg(all(test, windows))] impl App` の `*_for_test` 定義と呼び出しを対象に再定義した。
  `_for_test` 定義は `cfg(test)` を含む必要があり、呼び出しも test cfg 外では禁止する。
  この差は audit allowlist コメントにも明記した。
- 検証は library **6261 passed / 0 failed / 27 ignored** (検出総数 6288)、audit **31 passed**。
  audit 実行は A1 / A2a / A2b / A3 / A4 / A5 / A6 / A7 が有効で、既知の
  `activate_snapshot` 1 件のみ。library の dead-code warning は従来どおり **9 件**。

### ステージ④完了: metadata import refresh の context identity (2026-08-25)

`metadata_import_refresh::ContextSlot` を廃止し、request / result が
`ViewerContextId` を所有するようにした。main は場所を表す特別値ではなく、request 構築時の
`registry.main()` を焼き込む。window context も Vec index / window id から適用時に引き直さず、
要求時の同じ identity を worker 往復後まで保持する。`items_generation` は従来どおり別フィールドに
残し、「どの context か」と「その items snapshot がまだ current か」を独立に照合する。

- apply 前後は registry の `residence(ViewerContextId)` を正本にする。`Mounted` / `AtRest` だけが
  適用可能、`Retired` は正常な遅延結果として debug 記録だけで破棄、`Unknown` は identity
  不変条件違反を常時ログして破棄する。UI thread の同期 transaction 外から観測不能な
  `Building` / `Retiring` も不変条件違反として診断し、guard / retry / delay は追加しない。
- 変更前の HEAD で、先行 window close により後続 window の refresh が失われるテストと、
  request / apply 間の main promote で別 context に結果が入るテストがともに失敗することを確認した。
  修正後は両テストに retired / unknown の分岐テストを加えた 3 本が通る。
- `ContextSlot` は `src/` で **0 件**。A4 は non-Windows の単一 context identity を構築する
  `ViewerContextId::single_context()` の正確な指紋を同じ変更で allowlist へ追加した。
- 検証は library **6313 passed / 0 failed / 27 ignored** (検出総数 6340)、audit **31 passed**。
  library の dead-code warning は従来どおり **9 件**。実機 smoke はこの behavior change の
  verification build で利用者確認待ち。

## ②-d の退行 1 件と、その調査でかかった 3 往復

**症状**: detached で動画を開くと黒いウィンドウのまま再生が始まらない (両モード)。

**真因** (`549be614` で修正): `should_poll_main_video_context` の第 1 項を
②-d が `active_detached_viewer_context_contains_video()` から
`active_viewer_context_contains_video()` へ**改名と同時に意味を広げていた**。

- 旧: holder を読む = context が **at rest のときだけ** true
- 新: `locate_window_context` の結果から **residence を捨てる** = **mounted でも** true

detached で動画を開く瞬間、その context は App にマウントされていて `fullscreen_idx` が
動画を指す。よって門が閉じ、**main が `poll_video` を飛ばす**。飛ばされた poll こそが
プレイヤーを作る当人で、detached 側の poll 経路は「生きたプレイヤーがある」ことが前提。
**動画を開く poll が、「動画を開こうとしているから」閉じる門の後ろにいた。**
期限判定も poll の中なのでタイムアウトも出ない。

述語は `other_active_viewer_context_contains_video` へ改名し、投影中の context を除外した。
**11 箇所の呼び出し全部が旧い意味を必要としていた** (広い意味が要る箇所はゼロ)。

### 調査から得たもの

- **計装が答えを出した。** 無言だった出口 3 つ (`bc723138`) と破棄 4 箇所 (`0bb5dd81`) に
  理由を書かせた結果、**7 つとも無言のまま**だった。その沈黙自体が
  「誰も pending を見ていない = poll が呼ばれていない」を意味し、門にたどり着けた。
- ⚠ **最初に掴んだ手がかりを捨てた。** この述語の変化は、最初にログを読んだ直後に
  ②-d の diff で目に留めていた。にもかかわらず dead-code 警告 11 件という
  **機械的で分かりやすい手がかり**へ乗り換え、そこから 2 往復を空振りした。
  警告は確かに何かの印だったが「掃除し忘れ」であって退行ではなかった。
- ⚠ **dead-code 警告から「呼び出しが落ちた」と推論しない。** 16 件を 1 件ずつ
  ②-d の diff と突き合わせたところ、**全部が置き換え後の残骸**だった。
  「後継が実際に呼ばれているか」を見るまでは、どちらとも言えない。
- 回帰テストは**門の戻り値ではなく poll への到達**を見る。前者は門を書き換えれば通る。
  述語を元の広い形へ戻す変異でこのテストだけが落ちることを確認済み。

### 実機 smoke シナリオ (利用者へ)

リポジトリルートから。**起動前にインストール版 / トレイ常駐版を終了すること**
(single-instance mutex を共有する)。**引数なしでは実利用中の `%APPDATA%\mimageviewer` を
使う**ので、設定・キャッシュ・ログを更新し得る。

```powershell
Start-Process -FilePath .\target\dev-runtime\mimageviewer-core.exe
```

1. **always-new の静止画**: 「常に別ウィンドウで開く」ON。静止画 A を F12 → main へ戻る →
   B を開く → A を再アクティブ化 → **B を A より先に閉じる**。
   各窓が画像・選択・ズーム/パン・配置・フォーカス・右ドラッグの identity を保つか。
2. **reuse の静止画**: always-new OFF。F12 で開き、Ctrl+↑↓ でフォルダ移動、閉じて開き直す。
   **同じ OS ウィンドウ / サイズが再利用され、小窓のチラつきが出ない**か。
3. **PDF / ZIP の本**: 別ウィンドウで開き、**非同期の列挙中とパスワード入力中**に park / resume。
   ページ / フォルダ移動。空の viewport・別の本・パスワード状態の喪失が無いか。
4. **動画 / 音声 + promote**: detached で再生 → main 側のフォルダ / お気に入り /
   スマートフォルダを変更。**再生が promote をまたいで続き**、main の一覧は独立し、
   再アクティブ化で同じセッションに戻るか。
5. **VST3**: 4 を VST3 有効で。deferred media open コマンドも含める。
   再生 / marker の所有 / VST GUI / pending コマンドが**正しい窓に付いたまま**か。
6. **右ドラッグ (park 中 / keep-alive の隙間)**: parked な窓、または PDF/ZIP の keep-alive 中に
   passive 右ドラッグ。**その窓だけに届き**、viewport が消えないか。
7. **順不同 close + tray / remote**: 静止画 / PDF / 動画の窓を複数作り、**順不同で閉じる**。
   トレイへの hide / 復帰、リモートセッションの pause / resume。兄弟窓が壊れないか。
8. **マルチモニター / 混在 DPI**: detached 動画窓をモニター間で移動し、アクティブ化・
   最小化 / 復元・VST GUI・close。native child HWND の配置・フォーカス・z-order・
   presenter の連続性。

## 「独立 detached viewer にする」3 経路のフラグ集合が違う — 調査済み・不具合なし

**②-c1b では意図的に揃えなかった** (揃えると 2 経路の挙動が変わるため)。
名前だけ分けて集合はそのまま保ってある。

| 経路 | `fs_open_intent_from_grid` | `pending_auto_fs_open` | `pending_return_to_parent` | `pdf_prefetch_grace_until` |
| --- | --- | --- | --- | --- |
| ParkedLive → active | ✓ | ✓ | ✓ | ✓ |
| passive → active | ✓ | — | — | ✓ |
| promote | ✓ | ✓ | ✓ | — |

履歴 (実際に `git show` で確認済み):

- `7ee84fdb` (2026-06-28) passive resume 新設 — `pdf_prefetch_grace_until` のみ
- `5ba4d537` (2026-07-01) promote 新設 — 3 フラグ。`pdf_prefetch_grace_until` は当時既に
  存在していたので、「フィールドが無かったから」ではない
- `76f36d94` (2026-07-06) ParkedLive 経路 新設 — 4 フラグまとめて
- `d3b56c15` (2026-07-06、`(detached-rework CUT) remove linked detached pin`) —
  passive resume に `fs_open_intent_from_grid` **だけ**追加。**同じ diff の中に 4 フラグ版が
  見えている状態で、残り 2 つは足していない**

**非対称を意図的だと述べたコミットメッセージもコメントも無い。** 3 経路が別々の時期に
別々のリストとして育ち、`d3b56c15` は目の前の症状に対応する 1 つだけを足した形に見える。

### 決着 (2026-08-25、Codex Sol に read-only で調査依頼 → 主要 3 点を自分で照合)

**不具合は無い。差は「どこで消すか」の違いであって「消さない」ではない。**

| 経路 | park 時 | activate 時 | 結果 |
| --- | --- | --- | --- |
| passive → active | `pause_background_work_keep_current_frame` が `pending_auto_fs_open` / `pending_return_to_parent` を消す ([viewer_context_registry.rs:1489](../src/app/viewer_context_registry.rs:1489)、呼び出しは [app.rs:37447](../src/app.rs:37447)) | 残り 2 つ | **4 つとも false** |
| ParkedLive → active | **消さない** (メディアを生かしたまま park するので `pause_background_work_...` を通らない) | 4 つとも | **4 つとも false** |
| promote | — (mounted context をそのまま取る) | 3 つ | `pdf_prefetch_grace_until` だけ残る |

promote が残す 1 つは**観測できない**。理由 3 つとも確認済み:
① grace が `Some` になるのは **PDF 仮想フォルダを開いたときだけ** ([app.rs:22495](../src/app.rs:22495) / [:22546](../src/app.rs:22546))、
② promote は現在のフルスクリーン項目が **video / audio のときしか走らない** ([app.rs:41156](../src/app.rs:41156))、
③ 消費側 `update_keep_range_and_requests` を呼ぶ `update_thumbnail_frame_bookkeeping` の
production 呼び出しは [app.rs:65555](../src/app.rs:65555) **1 箇所だけ**で、detached bundle を
マウントしている `update_active_detached_viewer_context` ([app.rs:65862](../src/app.rs:65862)) より
**前**に走る。マウント中の値は誰も読まない。
そもそも grace は絶対時刻 100ms の期限で、読まれれば期限切れとして clear される。

**したがって挙動は変えない。** 3 経路の集合は現状のまま正しい。

### ここから出た②-d への申し送り 3 件

1. **「active detached になる context は 4 つの one-shot がすべて false」という不変条件が、
   経路によって別の場所で維持されている** (park 時 / activate 時)。これは R2e が畳もうとしている
   「1 つの不変条件を 2 箇所が分担する」形そのもの。②-d の mount / activate transaction が
   1 箇所で持てば、**挙動を変えずに** 3 経路が同じ集合になる。今やると挙動変更になるのでやらない。
2. **active detached 側の `pending_return_to_parent` 消費が、フィールドの documented semantics と
   違う。** 定義 ([app.rs:16034](../src/app.rs:16034)) は「親のファイル一覧へ戻るナビを解決して流す」
   だが、active detached の消費は `mem::take` して `close_fullscreen()` するだけ
   ([app.rs:40478](../src/app.rs:40478))。R2e 由来ではないが、別途見る価値がある。
3. **caller 側の所有権**: `pending_auto_fs_open` は container dispatcher が走る前に立つことがあり
   ([app.rs:17962](../src/app.rs:17962))、ZIP dispatch は消費 ([app.rs:20917](../src/app.rs:20917)) より
   前に promote を試みる ([app.rs:20871](../src/app.rs:20871))。通常の grid 経路は新しい intent を
   立てる前に旧 context を park する ([ui_main.rs:13082](../src/ui_main.rs:13082)) が、
   起動引数 / 外部 / 変換アーカイブ経路までは確認できていない。**promote が現に消しているので
   今のリスクは無い**が、これは 3 つの activate メソッドでは決着しない caller 側の問題。

## その他

- W1 (tag prewarm 起動) は **mounted 側に 3 コピー目がある** ([app.rs:27280](../src/app.rs:27280))。
  `&mut` が要るので②-d の `ContextMut` 待ち。触っていない。
- ②-c1 で `From<&ViewerContextBundle> for ContextRef` + `impl Into<ContextRef>` を
  差し戻したのと同じ理由で、②-c1b でも引数でフラグ集合が変わる汎用操作は作っていない。

**ステージ②-c2 完了** (2026-08-25、指示書
[detached-rework-stage-r2e-2c2.md](detached-rework-stage-r2e-2c2.md))。
`tools/viewer_context_audit` (workspace member、`syn` の source-only 解析、本体に非依存) が
**A2 / A3 / A7** を実装。自身のテスト 23 件、CI に 3 つ目の軽量 job を追加
(apt も FFmpeg ヘッダも要らない)。**`src/` は 1 行も変えていない。**

### 規則を実測してから 2 点ずらした

| 規則 | 設計のまま | 実測 | 採用した形 |
| --- | --- | --- | --- |
| A2 | swap/replace/take の実引数に 225 フィールド名 → 行単位 allowlist | **62 箇所・全部 false positive**。`mem::swap` は **0 件** | **A2a** = `mem::swap` に bundle フィールド (0 件) + **A2b** = 1 関数内の**異なる**フィールドが **3 つ以上** (5 件) |
| A3 | `src/**/*.rs` 全部 | **110 箇所中 109 が `tests.rs` の `empty()`** | `#[cfg(test)]` と `tests.rs` を除外。②-e で `test_access` が入れば**コンパイラが弾く**ので監査は不要 |

A2b の分離は 21 / 11 / 10 / 5 と **2 以下**で、閾値 3 に十分なマージンがある。
allowlist の鍵は**行番号ではなくファイル + 関数名 + 理由** (`src/app.rs` は 4 万行あり
行キーは即腐る)。**A7 は対象 (`App::viewer_contexts`) が②-d まで存在しない**ので、
(a)〜(f) の 6 形すべてを fixture テストで覆ってある。「本番 0 件」を根拠にしない。

## 監査が初回実行で見つけた本物: `activate_snapshot` ✅ 解決済み (2026-08-26)

**当初は allowlist に入れず「既知の指摘」として記録した (R2e の範囲外だったため)。
後述の「R2e snapshot ownership follow-up」で解決し、KNOWN_FINDINGS は空になった。**

`activate_snapshot` ([src/app/snapshot_ops.rs:270](../src/app/snapshot_ops.rs:270)) は
**per-context の 5 フィールド** (`items` / `thumbnails` / `visible_indices` /
`scroll_offset_y` / `selected`) を `App::snapshot` へ `mem::replace` で退避する。

**`App::snapshot` は `ViewerContextBundle` のフィールドではなく、
`swap_viewer_context_bundle` で交換されない** (`swap_field!(snapshot)` は存在しない)。
つまり **per-context の状態を App-global の枠が持っている** — R2e が畳もうとしている
BA-7 系の形そのもの。

書き戻す経路は 1 つだけ ([snapshot_ops.rs:539](../src/app/snapshot_ops.rs:539)) で、
`current_folder == snap.origin` で守られている。`current_folder` 自体も per-context なので、
context を切り替えた後は通常「snapshot を捨てて再読み込み」に倒れる。
**ただし 2 つの context が同じフォルダを指していれば一致する** — main と同じフォルダで
detached viewer を開いた状態がそれ。

正しい修正は `snapshot` を per-context にすることだが、**挙動が変わる**ので別の段の仕事。
②-d で registry が context を所有するようになっても、`snapshot` を bundle へ移す判断は
別に要る。

→ **その段を 2026-08-26 に実施した。下の「R2e snapshot ownership follow-up」を参照。**

### 「既知の指摘」というカテゴリを足した理由

allowlist に入れれば見えなくなり、違反のままなら CI が永久に赤い。どちらも良くない。
既知の指摘は **毎回印字され / 実行は失敗させず / 検出されなくなったら失敗する**。
最後の性質が要点で、誰かが黙って消したり規則が退行したりしたときに気づける
(stale allowlist entry も同じ扱いで失敗する)。

ついでに `ENABLE_ALLOWLIST` という const スイッチを `--no-allowlist` フラグに置き換えた。
フリップして忘れられるうえ、false 側が誰も通らない死んだ枝になっていたため。

**ステージ②-d-pre 完了** (2026-08-25、`7282fd01`、指示書
[detached-rework-stage-r2e-2d-pre.md](detached-rework-stage-r2e-2d-pre.md))。
lib テスト 6251 件緑 (件数不変)、監査 exit 0 (既知の指摘 1 件のまま)。

### 設計に無い段を足した (保管は分けていない)

設計 §7 は②-d を「ここだけは分けられない」とする。**保管についてはそのとおり**なので
**保管は 1 コミットで切り替える**。分けたのは**読み方**である。実測 (非テスト):

| | 箇所 |
| --- | --- |
| `.active_detached_viewer_context` のフィールドアクセス | 84 (うち存在検査 47 / 所有操作 23) |
| `.paused_bundle` のフィールドアクセス | 42 (うち存在検査 4 / 所有操作 33) |

**存在検査 51 箇所がこの rework の病因そのもの。** 設計 §1 の診断は
「`None` は『ここに無い』であって決して『別の場所にある』ではない」で、`.is_some()` は
その 2 つを混ぜたまま書ける形 = **どの問いなのかがコードに書かれていない**。
保管を差し替える段で同時に問いを決めると、**命名の誤りが保管のバグに見える**。

### 判断サイト 23 箇所の読み解き

| 付けた名前 | 箇所 | 意味 |
| --- | --- | --- |
| `active_detached_context_is_at_rest()` | 13 | holder に context が在る (2 箇所は否定で使用。否定形の名前は作らない) |
| `active_detached_context_exists()` | **5** | context が在る **または** session が detached。**同じ問いが 5 回書かれていた** |
| `viewer_session_is_detached_or_switching()` | 3 | **生の OR / AND が冗長だった** (下記) |
| `detached_viewer_host_owns_surface()` | 1 | presentation が detached、または holder に context |
| `mounted_projection_owns_active_detached_session()` | 2 | §6.5 の暫定回避策。**撤去せず名前で言う** |

**判断不能だったサイトは無し。**

- **5 コピー**: `had_active_detached` の 3 行 (直前の `base_placement` 行を含む) が
  4 箇所でバイト単位一致、5 つ目は改行だけ違う同じ問いだった。1 本に畳んだ。
- **冗長だった 3 箇所**: `viewer_session_is_detached_or_switching()` は
  **冒頭で holder に context があれば true を返す**ので、同じ検査を `||` で足すのも、
  その否定に `&& is_none()` を足すのも**元から意味が無かった** (防御ではなく重複)。
  非 Windows 側も元から `false` 固定で、挙動は変わらない。
- **§6.5 stopgap 2 箇所**: `!is_at_rest()` に
  `mounted_projection_owns_active_detached_session()` という名前を付け、
  **「holder が空であることは mounted session の所有を証明しない」**とコメントに書いた。
  撤去は②-d。
- ログ引数 28 箇所は 1 つの診断入口 (`active_detached_context_debug_state()`) に通した。
  **出力文字列は変えていない。**
- ②-pre が holder 側に残した前置きフィルタ 2 つ (vst3 pending / rename 述語) は
  `.as_deref().is_some_and(..)` の形で、この段の存在検査には含まれない。②-d で扱う。

### ②-d に残っているもの

- 所有操作 **56 箇所** (`as_ref` / `as_mut` / `take` / 代入、23 + 33)
- 保管 2 つの削除と `App::viewer_contexts` への統合
- 生プリミティブ 4 種 → 5 transaction (設計 §4)、window binding table
- §6.5 の暫定回避策 3 種の撤去 (stopgap 2 箇所 + keep-alive backstop)
- 監査 **A1 / A5** の有効化 (保管が消えて初めて通る)
- swap の内側への failpoint (設計 §7 ②-d の I8 確認)

### ステージ④の実機 smoke — 想定を 1 度書き直した (2026-08-25)

最初に出した手順は**実機で成立しなかった**。利用者の指摘で 3 点とも誤りと分かった:

1. **「import 実行中に窓を閉じる」は時間的に無理。** 通常サイズのフォルダでは import が
   速すぎて、要求〜適用の窓に手が入らない。
2. **「import 中に F12」も同じ理由で無理。**
3. **複数ウィンドウモードに F12 は無い。** `ToggleDetachedViewerMode` は
   **フル機能ウィンドウの main ⇄ 別ウィンドウ切替**であって、常に別ウィンドウで開くモードには
   切り替える対象が無い。**F12 を使う手順はフル機能ウィンドウモードでしか書けない。**

**そもそもレースを実機で狙う必要が無かった。** ④ が直した 2 つのレースは
**現行コードで落ちる単体テスト**で捕まえてある
(`metadata_refresh_context_identity_survives_closing_an_earlier_window` /
`..._survives_main_promotion`、どちらも旧コードで結果が別 context へ届くことを示して失敗した)。
相関ロジックは決定的なので、実機で再現させる価値は低い。

**実機で見るべきは日常の経路**である。④ は要求の作り方 (registry の id を列挙) と
適用の引き方 (residence で分岐) を両方変えたので、そこが壊れていないことを見る:

| # | モード | 手順 | 見るところ |
| --- | --- | --- | --- |
| A | 複数ウィンドウ | 別ウィンドウ 3 つにそれぞれ違う値の項目 → import | **各窓が自分の値**を受け取るか (混ざらないか) |
| B | **フル機能ウィンドウ** | main と別ウィンドウ (F12) で別項目 → import | 両方が自分の値を受け取るか (`Main` の焼き付け経路) |
| C (任意) | どちらでも | **数千枚**のフォルダで import 中に窓を 1 つ閉じる | 窓を広げたいときだけ。DB は 500 件ずつ chunk 読みなので大きいフォルダなら秒単位の窓ができる |

**教訓**: smoke 手順を書くときは「**その操作が実機で成立する時間があるか**」と
「**そのモードにその操作が存在するか**」を先に確かめる。決定的なロジックの検証は
単体テストの仕事で、実機に回すのは**実機でしか出ないもの** (HWND / focus / 実 viewport /
タイミング) に限る。

### R2e snapshot ownership follow-up (2026-08-26 完了)

R2e が保留した監査の既知の指摘 1 件を閉じた。**リワーク外の変更 (§11) ではなく、
R2e の続きの独立ステージ**としてここに記録する (Codex の手続き判断)。

**守るべき不変条件**: 表示中の `items` と、それを元へ戻す `SnapshotState` は
**同じ `ViewerContextId` が所有する**。

`activate_snapshot` は `items` / `thumbnails` / `image_metas` / `visible_indices` /
`scroll_offset_y` / `selected` / `zip_nav` の **7 つとも bundle field** を `App::snapshot` へ
退避する。ところが
`App::snapshot` だけが App-global で `swap_viewer_context_bundle` で交換されなかった。
**表面の `top_level_grid_view` (どの top-level surface を表示中か) は既に per-context** なので、
「表示は context ごと・取り消しは App 共有」という所有境界の食い違いになっていた。

**入れたもの**: `snapshot` を `ViewerContextBundle` の field にした。bundle に field を
足すと R2e の完了ゲートが働き、**3 箱所でコンパイルが止まって分類を迫られた**:
`empty()` / swap の destructure / `split_current_context_preserving_main_grid` の destructure。
park 時は `duplicate_for_parked!` (= `items` / `top_level_grid_view` と同クラス)、
物理フォルダ scope の detached fork は `detached.snapshot = None` (隔壁の
`top_level_grid_view` リセットと対)。

**動かさなかった隣接フィールドと、その理由**:

- `snapshot_internal_nav` — set → call → clear を同一同期スコープで行う再入フラグ。
  ⚠ Codex の指摘で訂正: 「call tree に swap が絶対に無い」は強すぎる。`load_folder` の下流には
  `start_loading_items_inner` → `promote_active_detached_video_for_main_context_change` という
  transaction 経路がある。ただし現在の 2 入口は promotion の `fullscreen_idx` 条件を
  満たさないので、正常実行で `true` のまま swap する経路は見つからない。
- `snapshot_next_generation_id` — global のまま。
  ⚠ **当初書いた根拠は誤りだった**。field の doc コメントは「stale な pending folder nav を
  無視するため」と言うが、**`SnapshotState::generation_id` を読む production の consumer は
  存在しない** (採番とテストだけ)。将来の ID allocator として global に残すのは妥当だが、
  「global でなければならない」までは言えない。**doc コメントが実装より古い**。

**監査の handshake (Codex の指摘で修正)**: `snapshot` を bundle へ移しても
`activate_snapshot` は 6 field の `mem::replace` + `zip_nav.take()` のままなので、
**A2b は検出され続ける**。
KNOWN_FINDINGS から削除するだけだと untracked violation になるので、
**ALLOWLIST_ENTRIES へ意味を移した** (理由 = 退避先が context 所有になったこと)。
KNOWN_FINDINGS は空になり、「既知の指摘が存在する前提」の監査テスト 1 本も直した
(合成データ側の 3 本が描画・失敗条件を担っているので、実リストが空でも回帰は検知できる)。

**挙動の変化** (Codex の列挙を採用):

- A / B がそれぞれ独立した snapshot を持てる (旧: 2 つ目が 1 つ目の退避を上書き)
- 同じフォルダでも他 context の退避を復元しなくなる
- A だけ snapshot 中で B は通常、が可能になる (旧は badge / ナビ制限 / `is_snapshot_active()` に漏れた)
- `build_viewer_context` の fresh context は snapshot inactive から始まる
- `promote` では旧 context と一緒に stash され、fresh main へ漏れない
- `retire` では所有 context と一緒に破棄される
- 他 context の snapshot があるだけで materialized-still fork が阻止される現象が消える

**回帰テスト** (どちらも `swap_field!(snapshot)` を取り除く変異で落ちることを確認済み):

- `a_second_context_taking_a_snapshot_does_not_clobber_the_first_stash`
- `deactivating_does_not_restore_another_context_stash_for_the_same_folder`
  — 変異下で main の解除が他 context の `other.jpg` を書き戻し、**実バグをそのまま再現した**

### R2e active detached session / binding lifetime follow-up (backlog §1.138、2026-08-28)

最初の診断は「session が window ID を保持したまま registry binding が先に消えた」だったが、
次の実機 run の追加計装が方向を反証した。通常 open (`src/app.rs`) の session set は
`ViewerContextId(0)/Mounted` を伴う一方、`apply_video_presentation_switched`
(`src/app/native_video.rs`) の set は同じ window でも `binding=none` だった。その間に unbind は無い。
backstop が見つけたのは早期 release ではなく、**最初から binding の無い window を名指す session**
である。

active session は backstop が registry owner を mount して描く公開済み所有権なので、unbound session
は正当な中間状態ではない。通常 open に既にあった `bind_window(mounted, id)` を共通 helper へ集約し、
native placement commit と egui F12 も session begin の前に通す。Building binding は I8 により
commit 前非公開なので、detached book build の session begin は closure 内から commit 後・repaint
前へ移した。production の session begin 境界も Mounted / AtRest binding の存在を要求する。
backstop の共通 `with_window_viewer_context` mount 契約と観測計装は弱めず残す。

前回の修正で入れた `App::unbind_window` assertion、`retire_context` 内の matching session finish、
active→passive / always-new の handoff-before-unbind は、観測された 1.138 の原因ではなかった。
ただし binding 確立後の反対向きの lifetime 違反 (session を残した release) を owner 境界で拒否する
補完的不変条件であり、撤去しない。対応テストも実再現の証明ではなく retire / release ownership
hardening として残す。

同じ run で、§9.8 transition owner が `DetachedWindow → DetachedWindow` host resync に current
host を outgoing として持たせ、commit 後に live host を destroy する別退行も確定した。これは R2e
binding defect とは独立である。request の host 意味を `None / KeepLive / RetireOutgoing` に型付けし、
成功時に host を退役できるのは detached から non-detached へ離れる遷移だけとした。candidate
abort / failure と terminal close の host cleanup は別 effect のまま維持する。

**残した確認事項の解決 (2026-08-26)**:
`rating_filter_suppressed_at` と `favsearch_subfolder_restore` /
`global_search_subfolder_restore` も `ViewerContextBundle` 所有へ移した。検索 fallback の
先行 `take()`、`image_metas` と Details index state の交換漏れも同時に、互いを混ぜない
ownership / index-space 修正として閉じた。判断と変更境界は §11 の同日記録を参照。

### R2e の現況 (2026-08-25 時点、新しいセッションはここを最初に見る)

**R2e は全段完了。** master へは②-e まで (`189803b5`) をファストフォワードで投入済み。
その後 ③ / ④ が `r2e-ownership` に載っており、**master より 8 コミット先**。

| 段 | 内容 | 状態 |
| --- | --- | --- |
| ① 〜 ②-e | 状態機械 / mount helper / digest / 型移設 / accessor / 監査 / 保管切替 / private 化 | ✅ master 投入済み |
| ③ | `other_ids()` — 巡回から「投影中の context」を正しく除く | ✅ 未 merge |
| ④ | `ContextSlot` → `ViewerContextId`。**挙動が変わる** | ✅ 未 merge・実機 smoke 実施済み |

**④ の実機 smoke (2026-08-25)**: 別ウィンドウ 3 つ (**A / A / C** — 利用者が A を 2 つ開いた)
でメタ情報 import → **各窓に正しく反映された**。C は A と別の値なので
**「別 context の結果が混ざらない」は確認できている**。A 同士の取り違えは同値のため区別できない。
厳密な A / B / C は未実施だが、実用上は通過と見なす。

**残件 (R2e の外)**:

- **backlog §1.123** — スレッド終了中の heap 例外を、例外ハンドラ自身が二次クラッシュで
  握り潰す。**通常操作 (タグ付け → フォルダ移動) で落ちた実機クラッシュ。**
  利用者は**次のリリースまでに直したい**意向。(B) 二次 AV は解決済みで一次例外は観測待ち。
  **未解決のまま残っている唯一の項目。**
- **backlog §1.122** — F12 の placement 往復が遅い。✅ **主因は 2026-08-25 に解決**
  (NIS シェーダの実行時コンパイル 2.1 秒。当初書いた「共有出力プール枯渇」は**誤診**で、
  引用ログが別セッションのものだった)。残りは `publish` 289-424ms と `egui_overlay` 116-139ms。
- **backlog §1.124** — F12 連打で本物の押下が捨てられる。✅ **2026-08-26 に解決** (廃れた
  `GetAsyncKeyState` proxy の撤去)。憲法 §2 規則 5 の好例記述もこれで撤回した。
- ~~**監査の既知の指摘 1 件**~~ — ✅ **2026-08-26 に解決**。`snapshot` を
  `ViewerContextBundle` の field にした。上の「R2e snapshot ownership follow-up」を参照。
  KNOWN_FINDINGS は空になった。

### R2e の作業環境 (新しいセッションが最初に読むもの)

- **worktree**: `C:\home\mimageviewer-r2e` / branch `r2e-ownership`。
  master の作業ツリー (`C:\home\mimageviewer`) ではない。
- **master へのマージは全ステージ完了後にまとめて行う** (利用者判断 2026-08-24)。
  途中でマージしない。**master 側では別のバグ修正が進行中なので、時期は利用者が決める**
  (こちらから merge を提案しない)。差分は docs + `src/` のみで、他レーンとは衝突していない。
- **vendor は実体コピー済み** (junction 禁止。`ffmpeg` / `pdfium` / `ort` / `susie-worker` /
  `vst3-host` / `models` / `twemoji`)。`eframe` / `egui-wgpu` は git 追跡下なので触らない。
  worktree を作り直す場合は
  [briefs/session-lane-b-video-strip.md](briefs/session-lane-b-video-strip.md) §5 の robocopy 手順。
- **`cargo test` は PowerShell から実行する。** bash 経由の `PATH` 追加では
  FFmpeg DLL が解決されず `STATUS_DLL_NOT_FOUND` になる。DLL は
  `target\debug` と `target\debug\deps` へコピー済み (worktree を作り直したら再度必要)。
- **Git for Windows の `grep.exe` は Codex の制限付きトークン下で
  `CreateFileMapping ... Win32 error 5` で落ちる。** Codex には `rg` / `Select-String` を使わせる。
- **実機確認バイナリ**: `.\scripts\build-dev.ps1` → `target\dev-runtime\mimageviewer-core.exe`。
  引数なしでは実利用中の `%APPDATA%\mimageviewer` を使うので、**エージェントは起動しない**。
- **Codex は 1 worktree に 1 本だけ**走らせる (同時実行すると変更が混ざる)。

**§1.99 / §1.100 は R2e の完成に依存しない** (ClaudeCode / Codex 双方で確認)。

- §1.99 が必要とするのは既存 context の所有者ではなく「この要求のために新しい detached context を
  作る」型付きの宛先意図で、ブックマーク経路 (`src/app.rs:39993`) が同型で先行実装されている。
- §1.100 のコマンドは**アクティブ化 commit 後の既存マウント境界の中**で実行するので、
  マウントされていない context へ適用する必要が無い。
  ⚠ ただし `activate_detached_image_window_snapshot` は **Main をマウントしたまま return する**
  (`src/app.rs:40130`〜`40142`)。detached owner が実際にマウントされるのは同じ pass の後段
  `update_active_detached_viewer_context` (`src/app.rs:40380`、root の呼び出し順は
  `src/app.rs:66256` → `66258`)。**アクティブ化から戻った直後に実行すると Main に当たる。**

| 項目 | 状態 | 指示書 | メモ |
| --- | --- | --- | --- |
| §1.99 複数ウィンドウでの RAR / 7z / LZH open | **実装済み・検収合格 (21c3dc0d + fix1 d7e139d0)。実機確認待ち** | [stage-archive-open](detached-rework-stage-archive-open.md) | typed open plan に `ConvertibleArchiveCandidate` を追加し、直読み完了 / 変換完了 / 変換キャッシュ命中の 3 経路すべてを detached へ着地。着地結果は `Opened` / `Cancelled(reason)` / `Failed` の typed outcome で、stale と設定 OFF はトーストを出さずログのみ。App に `detached_grid_archive_open_request_seq: u64` を 1 つ追加した (既存 `bookmark_open_request_seq` と同型の単調 sequence。**憲法 3 が禁じる detached 用 bool / Option フラグではない**と双方で判断)。visibility 述語 / `show_viewport_*` builder / viewport ID / HWND registry / activation watcher / placement には触れていない |
| §1.100 非アクティブ窓の右ドラッグ | **実装済み・検収合格 (8db282e3 + fix1 5b83df3f)。実機確認済み 2026-08-21** | [stage-passive-gesture](detached-rework-stage-passive-gesture.md) | `MouseGestureState` / `MouseFlickState` は `RightDragOwner` を保持。deferred 静止画と `ParkedLive` は sequence 付きの同一 reducer を通り、成立コマンドは `DetachedWindowRuntime.activation_intent` の `Recognized → Activating → PendingExecution` を経て、`update_active_detached_viewer_context` の owner mount 中だけ実行する。通常クリックは同じ intent の `ActivateOnly` として従来動作を維持。実行の可否は active window ID 一致 / mounted window ID 一致 / `fullscreen_idx` の readiness / **認識時に控えた viewer identity** (paused bundle の `items_generation`、無ければ `reopen_sync_stamp`) の一致で決め、時間窓は使わない。fix1 = 種別 (`RightDragContext`) 比較だけでは、列挙が確定しないまま待ち続けたコマンドが同じ窓の別画像に当たり得た退行を閉じたもの。⚠ 実装コミットが backlog §1.100 の項目を丸ごと削除していたため 8f1c9b17 で復元した (憲法 7。実装コミットで backlog 項目を消さない) |

### 9.6 非アクティブ窓のジェスチャガイド (2026-08-21)

§1.100 の前段を実機確認した利用者から「非アクティブでも UI のガイド表示はそのまま出したい」
という要望が出たため、続きとして実施した。指示書は
[stage-passive-gesture-guide](detached-rework-stage-passive-gesture-guide.md)。

- **原因**: ガイドを描く 2 関数が `owner != RightDragOwner::Root` で早期 return していたことと、
  非アクティブな静止画窓の deferred コールバックが `self` を借りられず
  `settings` / `mouse_gesture` / `mouse_ring_flick` を読めないこと。
- **変更**: 各描画関数を「所有者を受け取って内容を組み立てる `right_drag_guide_for_owner`」と
  「データだけを受け取る `draw_right_drag_guide`」に分割。**描画の実装は 1 本**で、
  呼び出し元は 3 つ (アクティブ overlay / deferred 静止画窓 / `ParkedLive` 窓)。
  抑止条件 (モード / `*_help_visible` / `ring_picker` / context 一致 / `guide_visible()`) は
  すべて組み立て側へ集約した。
- ⚠ **`owner != RightDragOwner::Root` の判定は全部で 6 箇所ある。変えたのは描画側の 2 箇所だけ。**
  残り 4 箇所は Root 限定が正しいので温存した: 右クリックメニュー抑止
  (`src/app/gamepad_input.rs:1379` / `:1399`) と native video HUD (`:3980` / `:4166`)。
  ここを一律に変えると別機能が壊れる。
- 子 viewport の repaint は、その窓のジェスチャが生きている間だけ
  `request_detached_right_drag_guide_repaint` が要求し、終了 / cancel のフレームで
  消去用に 1 回出す。**判定は所有者と状態で行い、時間窓では行っていない** (憲法 5)。
  ガイド出現遅延 (`mouse_flick_menu_delay`) は既存の UX 仕様で、その時刻に描き直すだけ。
- コミット: d2c19796。**実機確認済み 2026-08-21**。

### 9.7 再生中の動画ウィンドウの右ドラッグ (2026-08-21)

§9.6 を実機確認した利用者から「動画は右クリックが反応しない」と報告があった。
**これは退行ではなく §6-3 の live-park 仕様そのもの**で、実機ログに明示的な記録がある:

```
[native-video] parked-live passive event ignored: idx=59 window_id=9 event=Window(MouseMove(...))
```

`handle_native_video_output_event` (`src/app/native_video.rs:3583` 付近) は
`native_video_parked_live_input_window_id` が `Some` のとき、左ボタンを「クリックで復帰」へ、
HUD コマンドをアクティブ化へ変換し、**それ以外の利用者入力をすべて捨てる**。

**利用者決定 (2026-08-21): 静止画と揃える。ガイドも出す。**
指示書は [stage-passive-gesture-video](detached-rework-stage-passive-gesture-video.md)。

- **入力**: allow-list に足したのは **右ボタンの非ダブルクリック down / up** (右ドラッグ有効時のみ) と、
  **その窓を所有者とするジェスチャ / リングが進行中の間の `MouseMove`** だけ
  (`src/app/native_video.rs:3496` 付近)。キー / ホイール / Touch / IME / seek / 音量 / 速度 /
  中ボタンは従来どおり遮断。左ボタンのクリック復帰と HUD 変換も不変。
  `RightDragMode::Disabled` では右ボタンも通さない。
  **進行中判定は状態 (owner + context 一致) だけで行い、時間窓を使っていない。**
- **ガイド**: 動画は native presenter (別 HWND) が映像を描き、egui のビューポートはその裏にいるため
  §9.6 の egui ガイドは見えない。**native presenter のオーバーレイへ流す。**
  `set_native_video_*_overlay` は `fullscreen_idx` / `fs_cache` から player を引くので、
  **その窓の bundle がマウントされている区間でしか正しい presenter を指せない**。
  組み立てと push は `poll_parked_live_detached_windows` のマウント区間内で行う
  (`src/app.rs:39547`)。`None` も必ず push して残留を消す。
- **排他**: egui 側は music view (presenter hidden) のときだけガイドを組み立て
  (`src/ui_fullscreen.rs:11918`)、native 側は music view のとき両オーバーレイを `None` にする
  (`src/app/gamepad_input.rs:4245`)。構造として二重に出ない。
- ⚠ §9.6 の指示書は native オーバーレイ組み立ての 2 箇所を「Root 限定のまま」としていたが、
  **本ステージで所有者引数を取る形へ変更した**。右クリックメニュー抑止の 2 箇所
  (`src/app/gamepad_input.rs:1399` / `:1419`) は**引き続き Root 限定**。
- コミット: c71d8c08 + fix1 4c5260a2 + fix2 12f60c97。**実機確認済み 2026-08-21** (リング / ジェスチャとも動作)。
- **fix1 (実機ログで確定した退行)**: 再生中の動画ウィンドウで右ドラッグ状態の **producer が 2 つ**になっていた。
  native presenter がドラッグを開始する一方、presenter の裏にいる egui の ParkedLive 経路は
  右ボタンを一度も見ないため `right_drag_live && !secondary_down` を満たし、
  `Cancel { ButtonStateLost }` を発行して native が始めたドラッグを殺していた。
  `right_drag_pointer_pos` (`src/app/gamepad_input.rs:1161`) は**所有者でしか絞っておらず、
  どちらの producer が持っているかを区別しない**のが原因。
  - 実機ログの証拠 (`MIV_DETACHED_WINDOW_DEBUG=1`、2026-08-21): 記録された right_drag イベント
    10 行が**すべて** `reason=button_state_lost` のキャンセル (5 試行 sequence 0〜4)。
    一方 `parked-live passive event ignored ... MouseButton` は **0 件**で、
    allow-list は正しく右ボタンを通していた。
  - 修正: `egui_owns_right_drag` (`src/ui_fullscreen.rs:11911`) を**唯一の所有判定**として
    1 回だけ評価し、ガイドと入力の両方に使う。所有していない側はキャンセルも入力も発行しない。
    イベント種別の決定は自由関数 `parked_live_egui_right_drag_event_kind`
    (`src/ui_fullscreen.rs:3144`) へ切り出してテストで固定した。
    **ガイドと入力で所有者判定を分けないこと。分けるとこのクラスのバグが再発する。**
- **fix2 (実機ログで確定した 2 件目)**: 成立したコマンドが `phase=recognized
  reason=viewer_identity_unavailable` で捨てられていた (5 試行すべて)。
  `right_drag_viewer_identity` は `snapshot.paused_bundle` から `items_generation` を読むが、
  `poll_parked_live_detached_windows` はポーリングの間 **bundle を snapshot から take して
  App にマウントする**。native のジェスチャが成立するのはその区間の中なので、
  読みに行った瞬間だけ `paused_bundle` が `None` だった (メディア snapshot には
  `reopen_sync_stamp` も無くフォールバックも効かない)。
  - 修正: その窓の bundle がマウント中かどうかを事実で判定し、マウント中なら
    マウント中の `items_generation` を identity にする (`src/app.rs:1249`)。
    判定材料の `native_video_parked_live_input_window_id` は**マウント区間の内側でしか立たない**
    (`src/app.rs:39556`〜`39564`)。identity 検査の強度は変えていない。
  - ⚠ **これは parked-live 経路にしか無い facts に依存した暫定解であり、一般解ではない。**
    R2e 第 3 版で「この window の bundle は今どこにあるか」を一級の問い合わせにすること
    (材料は [briefs/detached-r2e-ownership-design.md](briefs/detached-r2e-ownership-design.md) §6.5)。

### 9.8 遷移所有者 (R2b 完了) — backlog §1.137 の根治として実施 (2026-08-28 合意)

利用者の報告「F12 でタスクバーが何度も明滅する / 白い窓が出てから最大化される」
(backlog §1.137) の根治。**出荷前に実施する** (利用者判断 2026-08-28)。

#### 測定された事実

- キャプチャの下端 18px をフレームごとに分類し、**F12 1 往復でタスクバーが 16 回反転**
  (334ms に 9 回、333ms に 7 回、ほぼ 1 フレームごと)。
- ホスト viewport は表示後 376ms 中身が無い。動画の子窓はその後に作られる。
- §1.115 (font atlas resync) の撤去後もこの反転は残った。**別機構**であることが実測で確定している。

#### なぜ構造修正か (ClaudeCode / Codex 双方合意、憲法 §2 の要件)

現状、**「遷移中に何が画面を覆うか」の所有者が存在しない**。fullscreen → detached の
待機中は `viewer_presentation` が旧 Fullscreen のままなので、`ensure_native_video_front` が
新ホストを「presenter 以外の前面」と見て旧 presenter の raise を要求できる。
ホスト表示側と旧フルスクリーン復旧側が**別々に z-order を動かせる**のが反転の正体。

したがって直し方は順序の微調整ではなく、**所有境界の一本化**であり、
本書 §9.1 が **R2b の未完件として既に記録している「純粋 reducer」「散在 pending / flag の
typed 集約」そのもの**。R4 の半端な先行実装ではない。

#### スコープ (R4 は含めない)

- **含む**: `pending_detached_video_host_switch` と `native_video_mode_switch` を一つの
  typed transition owner へ畳む。`Stable → Preparing → Ready → Committing → Stable`。
  ホストの `Visible` / `Focus`、native publish、outgoing retire、terminal session close を
  **reducer の effect としてのみ**発行する。native contract の `TargetReady` を
  `Prepare` / `Ready` / `Commit` へ分ける。
- **含まない (R4)**: `show_viewport_deferred` 化、single render entry、ホストの永続化。
  F12 OFF でホスト HWND を terminal destroy する現行仕様は維持する。

#### 実施後に残るもの (利用者への説明用)

タスクバーの反転と**空の白い窓は消える**。残るのは:

- hidden host の生成待ち 約 300ms (旧フルスクリーン映像がそのまま見える)
- F12 OFF で host HWND を destroy し、次の ON で新規生成 → mIV のタスクバーボタンが
  **1 往復に 1 回ずつ**消えて現れる (現行の 16 回反転とは別物)

#### 受け入れ基準

- 両方向で **outgoing presenter の raise 0 回**、**cover の変化 1 回**。
  遷移 ID 付きで `Visible` / `Focus` / `Publish` / `Raise` / `Destroy` を記録し、
  画面キャプチャのフレーム分類と突き合わせて確認する。
- content-ready 前の host activation 0 回。
- 固定 ms で commit / 復帰しない (憲法 §2 規則 5)。abort / 再入力 / Esc / close /
  player 終了を合法遷移としてテストする。

#### これをやったら症状パッチになる (明示的に禁止)

- `ensure_native_video_front` へ `if pending… { return; }` を足すだけ。
- 別の bool で `Visible(true)` を遅らせる。
- 既存 2 つの pending を残したまま 3 つ目の transition state を足す。

#### 留保

`ensure_native_video_front` 単独が 7〜9 回の反転を生んだとは**まだ言えない**。
recover raise には 250ms gate があり、333ms に 7〜9 回を直接発行する経路ではない。
egui host の `Visible+Focus`、新 presenter の `show_and_raise`、旧 presenter の destroy、
HUD/VST の raise も同じ遷移に参加している。reducer は**それら全部**を集約する。

#### 実装結果 (2026-08-28、R2b close)

- `PresentationTransitionOwner` を `ViewerContextBundle` と mounted App projection の同じ
  context-owned field として導入した。状態は `Stable / Preparing / Ready / Committing`、
  request は current / target / generation / activation intent / outgoing presenter と、detached host の
  typed disposition (`None / KeepLive / RetireOutgoing`) を所有する。同一 presentation の host resync
  は live host を保持し、detached から離れる遷移だけが outgoing host を退役できる。
  F12、detached host resync、source-swap completion、Esc / window close / player end は同じ
  reducer event/effect 境界へ入る。
- native host contract は `TargetReady` で publish せず、hidden create + attach + frame prime の
  後に `Ready`、reducer の `PublishNative` 後に `TargetCommit` とする。`NativeCommitted` は
  pump の publish 完了 ack なので、同じ effect batch で host の `Visible` / `Focus` を先に発行し、
  続けて `TargetRetire` を発行する。失敗/abort は candidate だけを破棄し prior host/core を残す。
  Ready / Commit / Retire / Abort は request generation と native generation の双方で stale を
  棄却し、commit/recovery の deadline は置かない。
- egui host の `Visible` / `Focus` / `Destroy`、native `Publish` / outgoing `Destroy` は reducer
  effect だけから発行する。transition 中は App と native pump の recovery permit を閉じ、
  `ensure_native_video_front`、HUD、VST、grid same-media raise、main-focus restore、tray restore が
  独自の raise / activation を行わない。tray visibility intent は permit 再開時の active epoch へ
  再束縛する。
- `[presentation-transition] id=... target=... effect=... hwnd=0x...` で、実際に適用された
  `Visible / Focus / Publish / Destroy` を記録する。stale contract event は effect が無いため
  記録されず、transition-owned `Raise` は存在しない。`[ui-frame-gap]` / `[atlas-probe]` は維持した。
- pure reducer と native contract の回帰テストで、両方向、candidate failure、F12 再入力、
  Esc、window close、player end、newer request 後の stale Ready / Commit を固定した。
  自動検証後の実機検収は、両方向で outgoing raise 0、cover change 1、content-ready 前 activation 0
  を 1 往復の画面キャプチャと上記ログで照合する。

#### build I follow-up: outgoing retire を incoming host の poll から分離 (2026-08-28)

build I では `Publish` / `placement committed` / host `Visible` / `Focus` の後、outgoing presenter の
`Destroy` が 5.9 秒来なかった。その間 `shared output pool exhausted waiting for free slot` が約 500ms
ごとに続き、次の `[ui-frame-gap]` も 5899.4ms だった。window click 直後に `App::update` が再開し、
`Destroy` / `PlacementRetired` が完了したため、UI thread の lock / GPU wait ではなく idle sleep が
確定した。

原因は reducer の `Committing::AwaitingHostVisible`。`PlacementCommitted` を取り込んだ pass は host の
`Visible` / `Focus` を発行するだけで、次の `App::update` が `IsWindowVisible(host)` を再観測して
`HostVisible` を dispatch するまで `RetirePlacement` を発行しなかった。poll 末尾の
`ctx.request_repaint()` が次 pass を起こす想定だったが、native event bus の root wake を持つ
`PlacementCommitted` と `PlacementRetired` の間に UI-only poll を置いたため、実機では window event
が無いまま sleep できた。build F の約 70ms は同じ reducer が第2 passを必要としており、host の
visibility / focus / redraw 等の incidental event で進んだだけである。

この依存は `DetachedHostDisposition` 変更で導入されたものではない。
`Fullscreen → DetachedWindow` の disposition は変更前後とも host retire を所有しない `None` で、
同変更の source diff も `AwaitingHostVisible` 経路を変えていない。スケジューリング上の偶発 wake が
無い run で、R2b 導入時からあった依存が露出した。

所有権の cutover は OS host visibility ではなく `NativeCommitted` である。この event は candidate の
create / attach / current-frame prime と pump publish が完了した後だけ生成される。outgoing presenter が
正当に待てるのはここまでで、別 owner である egui host の可視 level を待たせない。
`AwaitingHostVisible` / `HostVisible` poll を撤去し、commit effect の順序を
`ApplyPresentation → Visible → Focus → RetireOutgoing` とした。host command は retire より先に発行するが、
その OS-level confirmation を native resource retirement の前提にはしない。timeout / retry / settle window /
追加 repaint は無く、観測計装も維持する。

共有 GPU output pool は 16 slot、visible source queue は最大 8、copy-fence retire queue は最大 4 で、
candidate prime のための短い二重生存を許す設計である。二 presenter が一瞬でも共存不能という
zero-overlap 制約ではない。旧 presenter の fence ownership を 5.9 秒残したことが pool を枯らしたので、
容量調整ではなく commit ownership 境界で retire を発行する lifecycle correctness として修正した。

回帰テスト
`fullscreen_to_detached_retires_on_native_commit_without_waiting_for_host_visibility` は commit effect の
完全な順序と `AwaitingRetire` を固定する。killing mutation として retire を incoming host visibility
event の後ろへ戻すと、commit batch から `RetireOutgoing` が消えて失敗する。

R4 に残すものは契約どおり `show_viewport_deferred`、single render entry、host persistence。
F12 OFF の terminal host destroy と、次の ON で約 300ms hidden host 作成を待つ仕様は維持する。

## 10. 将来候補 (現行仕様では未採用)

- **pin の再導入**: CUT 前の linked/pin 意味論は戻さない。必要なら、既存窓を
  「独立窓として複製する」明示操作として新規設計する。
- **R4 の実施**: ステージ状態は §9.1 だけで管理する。deferred viewport 化と
  single render entry 化を行う場合は、BA-5 と BA-7 を同時に閉じる設計として扱う。
- **未解決: park で旧表示の保持が消える (§1.1020 段 B から、2026-12-08)**: `pause_mounted_background_work_keep_current_frame` は
  `fs_holdover_tex` と連結読みの `continuous_page_transitions` を無条件に捨てるため、旧表示の保持は mount 中だけ効く。
  再ラスタ化・ソースの読み直しで旧素材を保持している最中に別窓へ切り替え、新しい素材の完成前に戻ると、保持は消えている。
  AI 着色では白黒 → フェード、LUT のカラー化など他の最終効果でも同じく旧表示が戻らない既存の挙動。リワークで park の意味
  (どの表示用の保持を park をまたいで context に残すか) を見直すときに扱う。凍結中のため §1.1020 では変えず、割り切りとして
  §11 の同日の記録と [AI 着色計画](ai-colorize-1020-plan.md) §6.4 に記録した (統括了承)。

---

## 11. リワーク外からの変更記録

2026-12-31 §1.1449: アプリ終了時に `page_edit_tools_owned_by_projected_context()` で既存の編集所有境界を参照し、前面の context の隠蔽加工・テキストをサイドカー flush 前に確定する。モード退場時と同じ保存処理を直接使い、見開きの復元や表示の作り直しを行わない。別窓への一時投影や全窓の走査は不要。窓の寿命・配置・述語・viewport 経路の変更は無い。実装済み、自動検証・実機確認待ち。
§1.1453: 同じ編集キーの見開きでは保存・削除時に相手のページの隠蔽加工の印と世代・キャッシュへ反映する。
反映は前面の context 内の見開きの組にだけ作用し、別ウィンドウの状態には触れない。

2026-12-30 §1.1417 段 A: root の初回表示の完了に非表示の終端を加え、既存のトレイ常駐状態への遷移を共用する。初回表示の所有者で表示の有無を確定し、一覧の受付済み要求と常駐可否の所有者を参照する構造変更。別窓の終了から root を退避する `apply_detached_close_batch` も同じ常駐可否を参照し、登録失敗時は既存の最小化経路を使う。子 viewport の表示・再作成・placement と detached の述語は既存経路のまま。時間待ちや反復再描画で症状を吸収する変更は無い。設計レビューの記録は [設計書 §12](tray-autostart-1417-plan.md#12-独立レビューの記録)。実装済み・自動検証待ち、実機未確認。
実装レビュー r1 の反映として、root の復帰採用時に `Visible(true)` を一度送り、後続の初回最大化に先立って winit の可視フラグをそろえる。
§1.1417 追加修正: root の初回最大化だけを native 復帰操作の終了後に発行し、遅れて届く初回 WM_SIZE と MAXIMIZED の競合を原因の順序で解消する。可視状態の採用、復帰方針、子 viewport の経路は従来どおり。修正後の mIV は自動検証・実機確認待ち。
2026-12-31 §1.1417 段 B: 常駐 OFF 時は controller の破棄前に既存 root 復帰を行い、保留済みの閉じる要求も現在の常駐可否を共用する。`PreserveForeground` で採用した root 復帰の初回最大化は root が前面になるまで既存 geometry の待ちに留め、前面化しない方針を維持する。子 viewport の状態・placement・寿命の判定は既存経路のまま。自動検証・実機確認待ち。
§1.1417 b5: root の初回のみ通常 geometry の適用後に native 最大化の印を共有 slot に置き、native 復帰終了後に winit の可視を同期する。終了の採用経路は維持し、初回最大化だけを終了意図の公開後は保留する。通常矩形の記録境界で native 最大化を参照し、子 viewport 経路は従来どおり。自動検証・実機確認待ち。

2026-12-29 §1.1268 段 B3: 空き時間側の停止理由を集約するため、既存 `ContextRef` から再生・スライドショー・表示中の要求を読み取る。トレイへの隠し・復帰、外部可視状態の採用と root の処理終端で App 共通所有者へ方針を通知する。detach の判定、mount、viewport への配送、窓の寿命・placement は従来の経路を使用する。関連テストは成功 (サブ PC 8,046 件、サブ PC2 1,907 件)。独立レビューと実機での確認はまだ。

2026-12-28 §1.1345: 元の場所へ移動した後の着地待ちはメインの表示だけが持つ。着地待ち側の入口で `main_folder_history_available()` を読み、別の表示を一時的に載せている間の構成の反映や PDF の読み取りの完了・失敗からメインの待機を変更しない。既存の述語を読むだけで、detached の述語・viewport の経路・窓の寿命・配置は変えていない。テストとレビューの結果は [book-page-origin-plan.md](book-page-origin-plan.md) の §9.5・§11 (対象のコミットと一緒に記載)。実機確認は未実施。

### 2026-12-29: §1.1407 段 1 メイン一覧に結び付いたメディア窓の再利用

一覧から次のメディアを開くときの退避分岐と、受付後の前メディアの退役の継ぎ目に同じ述語を使う。
通常用途の窓で結び付きが一致し、閉じかけでなく一覧を維持する場合に同じ host を使う。スタック展開は
型付き引数で一覧の差し替えを伝える。保留移動の所有を判定してからタイル一覧を閉じ、再生位置の保存・
前メディアの退役後に通常の一覧 open へ進む。動画と音楽は既存のそれぞれの前面化要求を 1 回使う。
窓を件単位で退役していた BA-7 の所有の分散を解消する (K1・K5)。rect 捕捉・配置保存・host の再生成条件に
手を加えず、新しい App 状態や時間窓も追加しない。
「症状パッチではなく構造的修正である」ことに、ClaudeCode (Opus 5.6) と独立設計レビュー担当
(Codex GPT-6.3 Astra / high、設計第 3 版 `a96b070ff`) が合意した。
[段 1 の設計](media-window-reuse-1407-plan.md) に沿って実装した。実装の独立レビュー (Codex GPT-6.3 Astra / high) は 2 回目に ACCEPT。
自動テストは `c65060788` で本体 lib 全件 (リリース前だけの重いテストを除く) 30,762 件に合格。直しを外した変異 3 本では `linked_media_*` が落ちる。
実機での見た目 (サブ PC2 の Claude が 2026-12-30 に確認。前の版 `c38a5b570` と後の版 `c65060788` を比べた): 一覧から次の動画・音楽を開いた
13 回で、前の版は 13 回とも窓が消えた (74〜113 ms)。後の版は 13 回とも消えず、同じ窓・位置・大きさのまま前に出た。画像を開いても動画の再生は
両方の版で続いた。次の映像までは、窓の中が黒い画面になる (後の版 233〜467 ms、前の版は壁紙の後に 267〜433 ms)。
残り: 動画を再生中に画像を開き、画像を閉じて別の動画を開くと、最初の 1 回だけ窓が作り直される (後の版で 114.7 ms、1 回の記録)。画像を開く時に
窓を独立した context へ移し、次のメディアを開く時に閉じる、今までの経路。前の版の記録にも同じ順番で新しい窓番号の割り当てがあり、
段 1 で増えた動きではない。[設計の段 2](media-window-reuse-1407-plan.md) で扱う。

### 2026-12-28: §1.1361 同じ窓の `SetCapture` の取り直しを、喪失と扱わない

別ウィンドウの動画も使う presenter / HUD の窓の `WM_CAPTURECHANGED` で、lparam が自分の窓なら後始末をしない。押しているボタンの離しを作っていた原因を除く構造的な修正で、guard・待ち・状態は足していない。detached の述語・viewport・窓の寿命・配置・App 側の入力の持ち主は変えない。本当の喪失と `WM_CANCELMODE` は今までどおり。実機は未確認。「症状パッチではなく構造的な修正である」ことに、設計担当 (ClaudeCode Opus 5.6) とレビュー担当 (Codex Sol / xhigh) が合意した。テストの結果はバックログ §1.1361。

### 2026-12-27: §1.1335 他の役目に使った左押下と OS の組の2打目

メニュー範囲の既存フィールドを `NativeVideoPrimaryPressUse` の単一列挙へ置換。通常／切り替え待ち出力の既存共通受け口で、前面化・ParkedLive の左押下を「他の役目」と記録する。復帰後の2打目も一つの判定で捨て、組でない次の押下は通常処理へ進む。入力の役目を同じ出力に保持する構造的修正で、detached 述語・viewport・復帰要求・右ドラッグ取消・Remote・出力所有の判定は変更しない。時間窓や追加フィールドは無い。MouseLeave では保持し、実出力破棄で終了する。きっかけは統括の依頼 (サブ PC2 の Claude が e97a33a6d で 4 回中 4 回見た、前面化のダブルクリックで再生が切り替わる件)。「症状パッチではなく構造的な修正である」ことに、設計担当 (ClaudeCode Opus 5.6) と Astra (再レビュー `15f3162ec`、右ドラッグの取り消しを含む) が合意した。テストの結果はバックログ §1.1335。実機 (サブ PC2 の Claude、2026-12-28、`15f3162ec`): 裏の窓を前に出すダブルクリックと、待機中の別ウィンドウへ戻るダブルクリックは、各 3/3 で再生が変わらず、その後の普通のクリックは各 3/3 で 1 回だけ切り替わった。

### 2026-12-27: §1.1309 全画面の画像・音楽と動画の覆いの間の窓の引き継ぎ

- 変更範囲は Standalone 全画面 viewport の builder だけ。taskbar は新規作成時だけ指定し、
  既存窓の描画・待機・非表示では省く。別ウィンドウの述語・viewport・窓の寿命・配置には触れていない。
- taskbar の変更が backend に窓の再生成を要求し、保存された hidden builder で窓を隠す原因を除く。
  表示 command の追加・待ち・再試行で症状を隠す修正ではない。K5 に沿って新しい状態を足さない。
- 実描画から builder を捕捉して保存 builder に patch する回帰テストを追加。
- 独立レビュー (Astra) の指摘に対応: command は子の出力でなく最外側の FullOutput から回収する。
  `recreate_after_hide=true` の列挙待ちでも、生きている Standalone 窓の taskbar を省く。
  画像→覆い→この待機分岐の回帰テストを追加。geometry と非表示後の再作成の意味は変更しない。
  破棄済み窓を cleanup が作り直す既存問題は今回の対象外。
- 対応後の Astra の再レビューは ACCEPT で、症状パッチではなく構造的な修正であることに ClaudeCode と合意した。
  関連テスト 3,096 件は成功 (サブ PC、`327f081ba`)。実機は未確認。

2026-12-26 §1.1325: 波形の ScrollArea ID の交代を検出して既存の中央寄せを 1 回使う修正は波形の側だけで済み、detached の述語・viewport・窓の寿命・placement・F12 の経路に触れていない。Sol / xhigh の独立レビューは ACCEPT で、症状パッチではなく原因への直しという点にも同意した (関連テスト成功、実機未確認)。

### 2026-12-26: §1.1219 編集プレビューの保存・取り込み時の所有境界

App 共通の編集ツール pivot は投影 context が所有するときだけ参照し、ローカル補正の pivot は
context 所有のまま、見開き両ページを手放す境界で保存する。取り込みで増えた編集のプレビューだけを
commit worker の ACK 前に削除し、通知を既存の mount 巡回で保持中の全 context へ適用する。
adjusted の追加は全 context の通常ページ・固定代表の既存補正失効へ渡す。対象限定通知は
鍵集合と各 context の一覧・代表キーを一度ずつ照合し、退去とキュー除外をまとめる。
保存対象は保持レイアウト／読み取り専用構成から求め、DB 読み書きを起こさない。
context の要求世代・取消・channel、
viewport・foreground の所有権は変えない。症状を隠す reset や再描画ではなく、保存対象の欠落と
永続共有キャッシュの不必要な全削除を所有境界で直す設計。保存時は、App 共通の編集の有無にある種類を
その context が知らなければ Skip し、取り込み前の窓が古い絵を書き戻さない。mount・foreground・通知は増やさない。
ClaudeCode の設計、Codex の実装。関連テストは成功、独立レビュー (Astra) の指摘は対応したか別項目 (§1.1321・§1.1327) へ分け、実機は未確認。
残る経路は §1.1327。

### 2026-12-27: §1.1336 既存メディア窓への共通再生操作 (実装・関連テスト済み、実機未確認)

独立レビュー (Astra / high、2026-12-27) で「構造的な変更」であることに合意。
判定は REVISE で、指摘は直した。音楽のモーダル抑止・remote_target の入力所有・intent による選択と回帰テストを修正。

既存の viewer_context_ids / with_viewer_context_ref / with_viewer_context を使い、
Local now-playing owner、再生中、一時停止中の順に既存の再生器を一つ選んで、
その context 内の handle_native_video_toggle_play_command に配送する。
ContextRef には terminal close の読取だけを追加し、監査の API 許可表も更新する。
退役・消滅した context、Closing の窓、terminal close 中の presentation、shutdown/エラーの再生器は対象外。
最終 EOF の生きた再生器は、その窓の再生キーと同じ先頭からの再生を行う (K1)。
窓の activation・placement・viewport 生成や新しい所有状態には触れない。
ハンドラーが更新する foreground 共通のカーソル状態は、別 context への配送時だけ
既存の fullscreen_cursor_state / restore_fullscreen_cursor_state で保持する。
egui 音楽の再生キーはカーソルタイマーを更新しないので、同じ context の音楽もその状態を保持する。
待ち・再試行・追加 repaint による症状対応ではなく、既存の所有境界を使う新操作の接続。
同期の一回の操作なので、新しい pending・モーダル化・対象記憶を設ける必要はない。
関連テストはサブ PC で通った (`753792ed6` で 1,528 件、残り 1 件はテストの準備の不足で `1b06bcdf8` で合格。`e0fe25abc` で viewer_context_audit も合格。サブ PC の Claude の報告)。
2026-12-28 に §1.1319 を含む master を取り込み、関連テスト 3098 件と viewer_context_audit がメイン PC で通った。実機確認は未実施。

### 2026-12-26: §1.1317 native 動画中のマウス・リング移動の取り出し漏れ

`dispatch_native_backdrop_navigation` で App 全体が持つ `mouse_ring_nav` を毎回一度取り出し、
ゲームパッド → キーボード → マウス・リングの優先で一つだけ配送する。drive/folder の結果回収より前に扱う。
通常の tail と同じく負けた候補は捨て、一覧切替の既存 close に任せるため、新しい close・guard・待ち・再試行・再描画は足さない。
症状の抑え込みではなく、通常 tail へ届かない native の早期 return 経路での取り出し漏れの修正。
`mouse_ring_nav` は viewer context bundle の所有ではなく App 共通の一覧移動候補であり、context mount で交換されない。
F12・切り離した動画の前面時の既存 `block_gamepad_grid_folder_nav_for_detached_foreground` と
native backdrop の対象判定、viewport・context の経路は変更しない。
状態の追加やモーダル化は不要で、既存の候補選択と一覧切替へ合流させる。
回帰テストはマウス入口の履歴、履歴なし、同フレームの競合、リング・選択窓確定後の一度だけの配送を追加。
関連テスト 357 件は成功し、直しを外すと新しい 4 件が取り出し漏れで落ちる。独立レビュー (GPT-6.1 Sol / xhigh、2026-12-26) は指摘なしの ACCEPT で、
症状の抑え込みではなく構造的な修正であることに ClaudeCode と合意した。実機確認はサブ PC2 で済み (2026-12-26、F12 の別ウィンドウを含む)。

### 2026-12-24: §1.1212 サブ PC 試験の前面所有者の準備

- `viewer_context_registry.rs` に test 専用の `mount_foreground_context_for_test` を追加。
  既存の `plan_mount` → `execute_viewer_context_ops` → `finish_mount` を使い、サービス用の一時投影と前面の切替を区別する。
- C2b の編集 Undo と閉じる試験は、この前面マウント後に実行する。Undo 試験の入れ子の本体側投影はサービス用のままにし、
  前面の編集を操作できない検査を残す。前面の入力は対象 viewport で処理し、main のページ・画素が変わらない検査も残す。
- 製品の detached 述語・viewport 経路・編集所有権・閉じる配送は変更しない。§2 の所有原則に沿う試験の準備の訂正であり、
  guard・待ち時間・状態フラグの追加はない。コンパイル・試験・実機確認は未実行。詳細は [22 件の修正記録](input-assignment-1212-fix22.md)。

### 2026-12-24: §1.1212 D1 の状態判定・D2 の一覧受付と移動要求

正本: 入力割り当て計画 §15・§16、[D2 実装と再レビュー対応](input-assignment-1212-d2-implementation.md)。
D1 のヘルプ・保持は表示状態だけを読み、ダイアログ・ピッカーの拒否は実入力の既存所有者側へ分離した。
D2 の一覧キーは、連動した F12 窓の有無そのものではなく、既存の `viewer_session_blocks_main_window`・一覧 owner・編集 modal の受付を共用する。
ツリーが所有するキーを消費せず、移動要求は既存の `AddressBarNav::ContextJump`・ナビゲーション調停へ返し、採用後にだけ走査を開始する。
native 動画音声モードの VST は既存の Escape／解除を先に解決し、その後で Explorer を解決する。
触れた範囲は一覧キー配送・共通受付と native の操作解決、D1 の状態判定とヘルプ、およびその試験。窓の生成・配置・寿命やフォルダ・本の移動本体は変えない。
新しい待ち・所有者記録・時間窓を追加せず、既存の所有境界と調停へ揃える構造的な直しであり、症状への当て布ではない。
独立レビュー: Astra が AGREE (12-24)。今回の修正のコンパイル・試験・実機は未実施。

### 2026-12-24: §1.1212 再レビュー D1 r3・C r2

正本: [対応記録](input-assignment-1212-d1r3-cr2.md)、入力割り当て計画 §15。
設計変更に従い、別 viewport のパッドは keyboard owner の過去の記録を使わず、対象の現在の TextEdit focus・IME・Popup とアプリ modal のみで受付する。
既存 egui Memory の focus を読み、窓別記録は追加しない。viewport 退役時の focus 削除も既存処理を利用する。
LocalAdjust の描画後ジェスチャもページ番号を含む既存 identity で前後を比較し、変更時は旧描画を終了する。
窓の生成・配置・寿命、フォルダ・本の移動本体は変更しない。既存の所有境界・描画終了へ揃える構造的な修正である。
受領した detached の判定は AGREE。今回の修正のコンパイル・試験・実機・再レビューは未実施。

### 2026-12-24: §1.1212 C2b の編集所有者・配送結果と A3／C1 のパッド受付

正本: [入力割り当て計画](input-assignment-unify-1212-plan.md)、[C2b レビュー1対応](input-assignment-1212-c2b-review1.md)。
編集画面の解決・実行で `page_edit_tools_owned_by_projected_context` と既存の active mount を照合し、別 context の一時投影に foreground の下書きを貸さない。
追加画面の戻る・進むからの移動先と閉じる所有者を、FsKeyAction／既存のナビ・close dispatcher へ返す。画面・対象の変更後は古い fs_idx で続けない。
パッドの Key は、対象 viewport の既存 keyboard owner・IME・Popup とアプリのモーダルを読み、非 ROOT の操作を ROOT の残存 focus で断らない。再描画も対象へ要求する。
窓別の新しい記録・待ち・持ち越しは追加しない。物理キー・マウスの viewport 判定、窓の生成・配置・寿命、フォルダ・本の移動本体は変更しない。
LocalAdjust 自画面ジェスチャの順序は同じ pass のローカル値で直し、common の順序は維持する。入力の所有境界と結果の返却を揃える構造的な修正である。
設計担当の今回の決定に従う。受領した C2b レビューの detached 判定は **AGREE**。今回の修正の再レビュー・コンパイル・試験・実機は未実施。

### 2026-12-24: §1.1212 C1・C2b の割り当て元と対象窓の所有境界

正本: [入力割り当て計画](input-assignment-unify-1212-plan.md)、[レビュー1対応](input-assignment-1212-c1-c2b-review1.md)。
認識した右ドラッグの命令に、自画面の欄／共通欄と `OperationScreenId` を保持する。
止まっている窓の画面は `locate_window_context` と `with_viewer_context_ref` から読み、
App 全体の編集 draft は foreground context の所有を照合する。画面固有欄の要求は実行直前の画面変更で捨てる。
既存の識別情報・mount・持ち越し・閉じる結果の所有者を利用し、時限・再試行・新たな持ち越しは足さない。
Browser は追加画面の receiver viewport を排出前に選び、非担当 root が子の入力を消費しないようにする。
viewport の生成・配置・HWND 捕捉・寿命は変更しない。入力の出どころと所有境界を明示する構造的な変更である。
設計担当の決定と Astra の判定は「**AGREE、ただし P2-2 は直すこと**」。その修正を C1・C2b に適用した。
今回の修正の再レビュー、cargo 検査・試験・ビルド、実機確認は未実施。これ以外の判定は記載しない。


2026-12-25 独立レビューの P2-2 を受け、別 viewport への実行判定を入力の source から独立させた。
`assigned_remote_target` / `assigned_remote_owner_allowed` を画像・動画/音楽・ページ一覧・編集で共有し、
判定する窓を実行する窓と同じにした構造の修正。編集の物理 hold / drag 前処理は対象窓の描画パスが所有する。
窓 ID・世代・画面照合と一度だけの取り出し、既存 ID の配送受付は変更しない。追加試験は未実行。

### 2026-12-24: §1.1212 A3・A4 割り当てた画像・動画・音楽の操作を、今の配送のまま動かす (構造的変更に合意、テスト・実機は未確認)

正本: [input-assignment-unify-1212-plan.md](input-assignment-unify-1212-plan.md) §5.2・§5.4、「実装の記録 — A3」「実装の記録 — A4」。
割り当てた `Key(..)` を、画像 (A3) と動画・音声モード・音楽 (A4) の画面で、キーと同じ本体で実行する。detached に関わる所は次のとおり。

- **右ドラッグの配送**: 描画の前・描画の途中・止まっている窓 (parked) の今の 3 つの経路をそのまま使う。命令の型、取り出しと確認の条件、
  配送先、前面の判定、mount の順番は変えていない。止まっている窓の操作は、今の確認を通って取り出した後に実行する。
- **実行する画面 (`AssignedSurface`)**: 画像・egui の動画・音楽・native の動画のどれかを、入力を受け付けたときに 1 回だけ決める。
  描画の所有者へ渡した要求は、実行の直前に画面・表示先・ページが変わっていたら捨てる。次の pass や別の窓へは持ち越さない。
- **native の入口の印 (`native_assigned_ingress`)**: native のウィンドウと、source の切り替え中に取り置いた出力から届いた入力だと知らせる。
  同期の呼び出しの間だけの印で、`Drop` で元に戻る。前面や focus を上書きするものではない。
- **閉じる結果**: 今の `ViewerCloseResults` と `DetachedCloseOwner` のまま。native の Browser キー (`0xA6` / `0xA7`) が結果を捨てている件は、
  この枝では直さず、`browse-nav-bundle` に任せる (正本 §9.1)。

待ち時間・再試行・一括の reset・窓ごとの特例は足していない。入力ごとに違っていた実行と受付を、キーの本体に揃える変更で、症状パッチではない。
設計担当 (ClaudeCode) と Astra の独立レビューが、構造的な変更であることに合意した
(2026-12-24、A3 は `ade57465c`・`48c24aa2c`・`c762c8514`、A4 は `c762c8514`・`7aae44b16` の差分に対する AGREE)。
新しい割り当ては `NEW_ASSIGNMENT_SCREENS` が空の間は設定に残らないので、途中の版で利用者に見える動きは変わらない。

### 2026-12-24: §1.1212 A2 割り当てた一覧の操作を、キーと同じ受付で動かす (構造的変更に合意、テスト・実機は未確認)

正本: [input-assignment-unify-1212-plan.md](input-assignment-unify-1212-plan.md) §5.2・§5.4、「実装の記録 — A2」。
マウスのボタン・ジェスチャ・リング・パッドに割り当てた `Key(..)` を、一覧の画面で実行する入口 `run_assigned_action` を足した。
detached に関わるのは受付だけで、使うのは今ある述語と本体だけ: `viewer_session_blocks_main_window()`・`viewer_mutation_modal_active()`・
`detached_viewer_editing_blocks_grid_input()`・`toggle_detached_viewer_mode()`。閉じる結果は `ViewerCloseResults` のまま。
前面の判定、待ち時間、再試行、repaint、窓の状態、配送先、持ち越しは足していない。入力が配送まで届く条件も変えていない。
入力ごとに違っていた受付を、キーの受付の正本に揃える変更で、症状パッチではない。設計担当 (ClaudeCode) と Astra の独立レビューが、
構造的な変更であることに合意した (2026-12-24、`ff9f36fa9` の差分に対する AGREE)。
新しい割り当ては `NEW_ASSIGNMENT_SCREENS` が空の間は設定に残らないので、途中の版で利用者に見える動きは変わらない。

### 2026-12-24: §1.1259 準備中の別ウィンドウの書庫変換窓 (構造的修正に合意、テスト・実機確認済み。パスワードの窓の実機は未確認)

範囲は殻の Esc の判定（後述）と、`App::service_mounted_document_open_dialogs` に書庫変換の描画を加え、
本文側の個別呼び出しを削る2行の製品コード変更。mounted context の文書 open の窓
（書庫変換・EPUB 変換・PDF password）を、本文の有無によらない同じ入口で描く。
準備中の loading shell / holdover と backstop は既にこの入口を呼ぶが、書庫だけが
本文の `fullscreen_idx` に依存していたため、所有 viewport に窓が描かれなかった。
描画責任の欠落を既存の共通境界で直すもので、症状パッチを加える変更ではない。
構造的修正であることに、設計担当 (ClaudeCode) と Astra の独立レビューが合意した
（2026-12-24、`1dce4d4ae` の差分に対する AGREE。agy の第3の意見も ACCEPT）。

レビューの指摘で、loading shell と holdover の Esc の判定を `dialog_escape_pressed` に揃えた。
殻は Esc を直接読んでいたため、窓の中のパスワード欄で IME の変換を取り消す Esc でも、
開く要求を別ウィンドウごと取り消し得た（PDF password の窓では以前からある経路）。
判定を共通の1つに揃えるだけで、OS の × と、窓が無いときの Esc の動きは変わらない。
Astra の再確認（2026-12-24、`8e24512ff`）は、この追加分も含めて AGREE、製品コードへの指摘なし。
残った指摘はテスト2件（backstop の前提と IME の frame をまたぐ状態）で、テスト側を直した。

触れた viewport 経路は loading shell・holdover・backstop・非 embedded 本文からの
mounted dialog 呼び出し。`archive_convert_dialog_viewport()` の所有 context 判定、
`fullscreen_idx`・`embedded`・生存/描画済み述語の条件は変更しない。
ROOT の結果回収 `service_archive_convert` と既存の ROOT 直接描画は維持する。
書庫変換は App に一つのままで、`ContextAsyncOwner` への登録、新しい状態・bool・
Option・pending、遅延・再試行・追加 repaint・reset・fallback は加えない。
既存のモーダル受付で組み合わせを制限し、取消の新しい調停機構も作らない。

静的な呼び出し監査: loading shell / holdover は分岐末尾で return、本文は
`fullscreen_idx` がある場合の `!embedded` 内、backstop は同 frame 描画済みなら return。
ROOT は通常の `render_main_conversion_dialogs` または early-return ごとの直接描画。
`external_view_dialog.rs` の mounted 呼び出し2か所はテストで、直接描画と同 pass に
重ねていない。描画先の不一致は既存の `archive_convert_dialog_viewport()` で除外する。

`archive_modal_1078_tests.rs::section1259` に immediate viewport の描画先/回数、
実際の detached open の確認/変換中/password/error、確認・取消ボタン、shell の
Esc/viewport close と dialog 自身の×、主一覧と履歴の保持、二重終端、主/別窓の受付競合と再受付、
本文ありの主/別窓 modal の回帰を追加した。worker transport と段階だけを固定し、
実際の要求 owner と既存の終端を使う。描画回数は Window の source label を数え、
loading canvas のパス表示では成功しない形にした。
メインの入力の持ち主も検査する。変換の窓が描かれる viewport と `modal_dialog_block_reason()` の
`archive_convert` が同時に成り立ち、終わると両方なくなること、別ウィンドウが書庫・EPUB・PDF password の
どの窓を持つときも、メインの矢印キー・ダブルクリックで開く操作・新しい open が同じように止まることを見る。
メインの入力の規則は変えていない。

直す前の版の実機の観測（サブ PC2、2026-12-24、master `2e8a711ad` の exe）: 「複数ウィンドウ」で
未変換の 7z を開くと、確認・変換中・エラーの窓は別ウィンドウにもメインにも出ず「読込中...」のまま。
Esc と × で閉じられた。その間もメインの1回クリックの選択は効き、ダブルクリックと矢印キーは効かなかった。
ログは `all keyboard input is now held by a dialog: archive_convert`。パスワードの窓は試していない。

直した版の実機の観測（サブ PC2、2026-12-24、`c16f43d2e` の exe、v660-m）: 「複数ウィンドウ」で未変換の 7z を開くと、
確認・変換中・エラーの窓が別ウィンドウの中に1つ出て、メインには出なかった。確認の窓の「キャンセル」、Esc、別ウィンドウの ×、
「変換して開く」、エラーの「閉じる」がどれも効き、変換後は同じ別ウィンドウで本が開いた。閉じた後の6回とも、メインの
クリックの選択と矢印キーが効いた。窓が出ている間のメインは、1回クリックで選べ、ダブルクリックでは何も開かない（前回と同じ）。
見ていないこと: 変換中の「キャンセル」、「次回から表示しない」、別ウィンドウを複数開いた場合、フル機能ウィンドウ、
窓が出ている間のメインの矢印キー、パスワードの窓（IME の変換を取り消す Esc を含む）。

テスト（2026-12-24）: 下の filter 1,477 件（GPU 以外、`f33bd7366`）は 1,475 件成功、残る2件は検査側の前提の不備
（本文の入力記録の登録漏れ、ページも holdover も無い窓を backstop に描かせていた）で、直した `fff058695` で
`section1259` の6件がすべて成功。GPU の22件も成功。製品コードは `722722bce` から同じ。
変異はサブ PC で2本。描画を本文だけに戻すと描画の4件が「最初の frame に窓が無い」で落ち、殻の Esc を直接読みに
戻すと IME の Esc の検査が落ちる。
backstop は、ページも holdover も無い窓では何も描かずに戻る（既存の仕様、変更なし）。準備中の窓に変換の窓を
描くのは loading shell / holdover である。
関連 nextest filter は `test(section1259) | test(section1078) | test(section1463) | test(section1936)`。

更新履歴の案（v6.6 に入る場合。文面は公開前に利用者が確認する）:

- 「ビューワモード」が「複数ウィンドウ」のとき、7z・LZH・ソリッド圧縮の RAR など変換が必要な書庫を開くと、変換の確認・進み具合・パスワード入力・エラーの画面が出ず、別ウィンドウが「読込中...」のままになることがあった問題を修正しました。どの画面も、開いた別ウィンドウの中に表示します。
- 複数ウィンドウで開く途中のパスワード入力欄（書庫・PDF）で、日本語入力の変換を <kbd>Esc</kbd> で取り消すと、別ウィンドウごと閉じることがある問題を修正しました。

マニュアルの直しは不要と判断した。`books.html`「書庫の中の本を読む」と `tut-archive.html` は、変換中の進み具合と
取消、パスワードとエラーの確認を表示すると既に書いており、直した動きがその説明に合う。変換の画面が出る場所を
ウィンドウの種類で分けた説明や、この問題を書いた `known-issues.html` の項目は無い。
パスワード欄の件はコードの読みとレビューの指摘で、実機で起きたという報告は無い。

### 2026-12-23: §1.1247 動画タッチ中の静止マウス通知 (実機未確認・レビュー待ち)

正本 `video-touch-pointer-1247-plan.md` §3 に従い、共用の動画 overlay の MouseMove 入口と
polling 専用消去、NativeTouchAdapter の読み取り専用述語を変更した。
接触中の静止マウス通知がタッチのポインターを上書きする所有境界を修正するため、
マウスだけが書く client 物理 px を比較し、接触中の polling はポインターを消さない。
detached の述語・viewport・窓の寿命・context の取り付け・placement は変更しない。
時間窓・再試行・追加 repaint・detached 状態による症状回避は追加しない。
設計の段階で、独立レビュー (GPT-6.3 Astra) と「症状パッチではなく構造的修正」に合意した。実機未確認、実装のレビュー待ち。

### 2026-12-23: §1.1235 連結読みの配置寸法の記憶 (独立レビュー ACCEPT・構造的修正に合意・実機未確認)

- 範囲: `src/ui_fullscreen.rs` の連結読みの配置 (`permitted_continuous_reading_layout`・`continuous_reading_layout_with_canonical`・
  測定の記憶と照合)。通常の窓と別ウィンドウが共用する。detached の述語・viewport の生成/配送/寿命・context の mount/swap・registry は変更しない。
  記憶は従来どおり context ごとの `spread_display_units_cache` にあり、新しい共有状態は無い。
- 構造的な変更である理由: 測定の identity を画像提示の許可から分け、「同じ unit の配置寸法は許可の有無で変わらない」を、寸法を決める関数と
  確定済み参照の所有者をそれぞれ 1 つにして成り立たせた。繰り返しの上限・待ち・再描画・前の絵を出す処理は足していない。
- 凍結用の配置 (`detached_continuous_frozen_pages_for_snapshot`) は全ページを渡すため、記憶を書かないようにした。以前は ZIP・PDF で凍結のたびに
  全ページ分が記憶を通り、窓の測定記録を入れ替えていた。
- 合意: 独立レビュー (GPT-6.3 Astra / high、実装者とは別のセッション) が 3 回目 (`8bf2b190a`) で ACCEPT、3 回とも構造的修正であることに合意
  (1・2 回目は寸法の食い違いが残るため REJECT)。設計担当 (ClaudeCode Opus 5.6) も同意する。別ウィンドウでの実機確認は未実施。

### 2026-12-23: §1.1148 段階 D・E (構造的修正の合意済み・別ウィンドウの実機はサブ PC2 が確認)

動画 policy の左固定と映像の左右予約、共通音楽描画の左原点・左右予約を追加。
既存 context の `fs_info_panel` を使い、viewport の作成・切り替え・終了、registry には触れない。
音声表示を動画の右予約禁止より先に判定する。描画と確保・入力に同じ値を渡す構造的変更であり、
rect 一致・時間待ち・再生成・追加の detached 状態による症状回避は加えていない。
設計担当 (ClaudeCode Opus 5.6) と独立レビュー (Codex GPT-6.3 Astra / high、1〜4 回目とも) の双方が、
症状パッチではなく構造的修正であることに合意した。
別ウィンドウの実機 (サブ PC2 の Claude): 「動画・音声は別ウィンドウで再生」の窓での固定は期待どおり (2026-12-23、master ed3d19d40)。
F12 の別ウィンドウでは、固定したままのシークで欄と映像が動かず、元の画面も変わらなかった (2026-12-24、master 2e8a711ad)。

### 2026-12-23: §1.1206 (5) 並べ替え要求の色保持方針の伝搬 (検証・独立レビュー待ち)

`FolderOpenScanPurpose::CurrentViewOrderRefresh` が持つ型付きの色保持方針を、
`poll_detached_physical_folder_open` の既存の完了分岐でも共通の採用処理へ渡す。
同じ要求値を渡す機械的な変更であり、detached の述語・owner 照合・viewport・
状態遷移は変更しない。症状を抑える条件・時間待ち・状態は追加しない。
利用者の指定により実装担当は独立レビューを呼ばず、統括へ引き継ぐ。

### 2026-12-23: §1.1200 段階 1a 前半 — 本の動画の名前変更・削除に伴う記録整理

- 範囲: `app.rs` の本の構造操作の成功完了処理。変わる動画の旧パスだけを
  `release_viewer_surfaces_for_removed_paths` で閉じてから、再生位置・見終わった印・音声トラックを全件同時に付け替える。
  本の改名は worker が返す配下動画の対応表を使う。削除・追加取消の今回の完了処理は動画だけを解放する。削除時の画像窓と、追加取消の従来の受付処理は維持する。
- 理由: 通常の名前変更と同じ所有境界で終了時の保存を終えてから記録を移すため。入れ替えで逐次移行による上書きを起こさない。
  画像の窓と不変の動画には改名の解放処理を適用しない。別ウィンドウの状態・述語・タイマー・待機は追加しない。
- 設計担当との合意記録: ClaudeCode Opus 5.6 と独立レビュー (GPT-6.3 Astra / high) が、症状パッチではなく構造的修正であることに合意 (2026-12-23、並べ替え・移動・改名は 1 回目、削除・追加の取り消しは解放を動画に限った 2 回目のレビュー)。実機では未確認。

### 2026-12-23: §1.1161 音楽 VST シェルからの復帰 (実装済み・独立レビュー ACCEPT・構造的修正に合意)

- 修正2回目: メインの音楽シェルを覆う状態からの `open_fullscreen_from_fs_navigation` で、通常離脱による旧viewportの解放を先に行う。続くopenの即時終了と次の初回描画の既存Visible+Focusをつなぎ、連続再生で旧presenterを捨てる際の入力所有権の空白をなくす。detachedの入口は対象外。状態・時間窓は追加しない。
- 対象はメイン全画面だけの音楽 VST シェル。音楽 viewport の初回 Focus 発行・観測の既存 hook を音声モードと共通の入口にし、Returning の入力所有権を exact focus acknowledgement で返す。異なる viewport id や main 以外の投影 context の hook は音楽シェルを進めない。
- 症状パッチではなく、既存の動画→音声モードと同じ handoff への統一。presenter を先に捨ててメインへ入力所有権が戻る遷移自体を変更する。時間窓・retry・追加 repaint・detached 状態/geometry の変更は追加しない。detached の描画先・所有権・音声モード自体の段階遷移は変更しない。
- 構造的修正へのレビューの合意: Codex (Astra、4 回目で ACCEPT) と設計担当 ClaudeCode が合意。agy も 1 回目で合意 (直した版は見ていない)。実機は未確認。順序の詳細は [music-integration-plan.md](music-integration-plan.md) §5.9。

### 2026-12-23: §1.1198 ランダム再生の context 所有

- `SlideshowShuffle` と再生列 revision は全 viewer 共通の再生状態として bundle の swap・fork・park に従う。detached 専用 flag・pending は追加しない。退役は再生状態だけを片付け、利用者停止だけが投影中 context の全画面内のページ移動を取り消す。別フォルダ移動・DFS・外側の保持とlockは残す。
- active viewer の mount 直後、先読み・ゲームパッドより前に列を更新する。`Resume::Context` は `begin_retained_shift_readoption` の先頭で更新される。通常の fullscreen 準備・retained shift poll では重ねて比較しない。
- 開始入口は開始画像 idx を渡す。シャッフル列の間だけ単ページの組を派生し、保存された見開き・表紙・ずらしの設定を変更しない。viewport の述語・生成・配置・focus・host 判定は変更しない。全 viewer 共通の構造変更であり症状パッチではない。

### 2026-12-21: §1.1168 `--view` の大きさ・位置の保存 (実装済み・独立レビュー ACCEPT・構造的修正に合意)

- 設計担当 ClaudeCode の [設計](view-placement-1168-plan.md) と実装指示に基づき、生成時の位置指定の有無を enum で seed → runtime → close owner に運ぶ。媒体から静止画への窓交換でも同じ値を引き継ぐ。
- 構造的修正と判断した理由: 保存しない原因である用途だけの判定を、要求を採用する生成境界で確定した事実による判定へ変更する。保存の実行箇所・保存先・用途・focus・閉じる理由は既存のまま。App の bool / Option / pending、guard・delay・retry・silent fallback は追加しない (憲法 §2-3／§2-4)。
- 合意: 実装の独立レビュー (GPT-6.3 Astra / high、read-only、実装者とは別のセッション) が 1 回目 (`72e37692c`) で ACCEPT・AGREE、P3 2 件 (テストの値・文書の名前) を `8bc8c6ff0` で直し 2 回目も ACCEPT・AGREE。レビュー担当の言葉:「従来の保存方針を決めていた所有境界そのものを変更しており、症状パッチには該当しません。」設計担当 ClaudeCode も同意する。agy の第 3 の意見も ACCEPT (P3 2 件は、今の本番に経路が無い潜在の指摘と、ほかのテストで検査済みの指摘)。
- 検証: 関連 nextest 641 件のうち 640 件成功。残る 1 件 (`plugin_addition_call_inventory_has_no_unregistered_direct_paths`) は master の §1.1079 の `list_video_preview_handler_tests.rs` が未登録のためで、§1.1168 とは無関係 (統括へ報告済み)。実機は未確認。

### 2026-12-20: §1.1165 最終状態 (Astra の実装レビュー 6 回目・7 回目で ACCEPT・狙った RED 確認・lib 全件成功・サブ PC で計測済み・報告者の環境は未確認)

- 対象: `claude/fs-shown-1165`、基点 `29759d83d`、最終 `96be2e1b0` (途中で master を `ba10db908` で取り込み)。下の同日の記録 7 件は修正の回ごとの経過で、見出しの「未実行・再レビュー前」はその時点の状態。最終の状態はこの記録を正とする。
- 合意: Astra / high の設計レビューは 2 回目で案 A' を構造的修正と合意し、5 回目で ACCEPT。実装レビューは 1〜5 回目が要修正 (1 回目は agy の第 3 の意見も同じく構造的修正と合意)、6 回目 (`0fbd78867`) で ACCEPT と「症状パッチではなく構造的修正」への合意。7 回目 (`ba10db908..96be2e1b0`、テストだけの修正) も ACCEPT。各回の指摘はすべて実在と判断して修正し、false positive はなかった。
- 途中で直した既存の問題 (基点 `29759d83d` にもあった): 通常画像の復帰で open が拒否されても成功扱いになっていた点、main の mounted context へ同期で復帰した操作が active-context 更新の early return で実行されなかった点。
- 検証: T1 の旧式版を基点に当てた RED は、狙った検査 (「real root consumed an idle child cleanup request」) で失敗することを確認。lib 全件は `96be2e1b0` で 27,694 件成功・154 件スキップ (共有 runner、2026-12-20 23:01)。`96be2e1b0` で既存テスト 2 件 (depth の書き出しダイアログ・動画の右クリックメニュー) を実際の detached identity を使う fixture へ移した。検査の目的は変えていない (Astra 7 回目で確認)。
- サブ PC での計測 (2026-12-21、master `86ebae706`、RTX 4060 Ti、使い捨ての data-dir、各 30 秒・入力なし): 修正前 (2026-12-20、`cf91a20cd`) に毎秒約 32 回 (30 秒で 982〜983 フレーム、理由はすべて `fs_viewport_cleanup`) だった複数ウィンドウの 3 計測 (画像の窓 1 つが前面・一覧が前面・画像の窓 2 つ) が、すべて 0 フレームになった。フル機能の F12 の窓と、一覧とつながらない画像の窓 (動画で窓を譲った後に一覧を別フォルダへ移し、残った画像の窓をクリック) も、前面・一覧が前面・閉じた後の 4 計測すべて 0 フレーム。GPU 3D は 9 計測とも 0%。操作・前面の窓・CPU と GPU の値はサブ PC の Claude の観測、フレーム数はサブ PC の perf ログをメイン PC で数え直したもの。
- 残り: 報告者の環境での確認は未実施。Astra 7 回目の任意の P3-1 (T4/T9 の hide しないことの検査で、比較用の viewport を同じ pass で登録する) は入れていない。

### 2026-12-20: §1.1165 lib 全件失敗のテスト修正 (修正済み・再実行待ち。経過記録、最終状態は上の記録)

- 利用者から 0fbd78867 の Astra 6回目 ACCEPT と lib 10件失敗を引き継ぎ、master 取り込み ba10db908 で残る9件を調査。既知の AI fixture 修正には触れない。
- tracking 初期化、専用 viewport を想定したテストの埋め込み設定、Detached identity、ID 分離後の depth dialog layout、回転 memo の初期値という fixture の前提を修正した。命令・owner・非漏出・復帰・入力消費の検査目的は維持し、製品コードの guard/delay/repaint は追加していない。depth の viewport 分離による差と再検証の限界は設計書 §9.10 に記録。
- 全件ログとコードによる判断であり、今回の修正後のコンパイル・テストは共有 runner 待ち。cargo fmt 以外の cargo とコミットは実行しない。

### 2026-12-20: §1.1165 実装レビュー5回目・T1 fixture 修正 (実装済み・修正後のコンパイル/テスト未実行・再レビュー前。経過記録、最終状態は上の記録)

- Astra の P2 3件と P3 1件をコードで確認して修正。Closing 中の ActivateOnly を保持する既存契約・既存テストは変更せず、操作コマンドの破棄を分離。main-mounted の close は既存 user-close batch を通して通常 Focus と外部 return policy を保つ。
- テストは debug ログ依存を除き、状態変化と消費を各更新直後に検査する。旧 test-only mark API を廃止し、本番 token 照合で既存の誤 payload／誤所有の検査目的を維持した。弱体化による解決はしていない。
- 旧式 T1 の報告 FAIL は begin-pass 追跡未初期化の panic で、RED 証拠ではない。現行にも同じ初期化漏れがあり、新旧 fixture を既存シナリオと同じ登録手順へ修正した。製品の guard・delay・repaint は追加しない。詳細は設計書 §9.10。狙った RED／GREEN と lib 全件は共有 runner 待ち。

### 2026-12-20: §1.1165 実装レビュー4回目への対応 (実装済み・修正後のコンパイル/テスト未実行・再レビュー前。経過記録、最終状態は上の記録)

- Astra の P2-1/P3-1 を確認して修正。復帰要求の拒否・非同期受付・成立を区別し、Manager の Activating と既存 continuation に同じ操作要求の識別子を通す。実際の成立で PendingExecution に進め、取消・対象消滅では同じ要求を破棄する。App の pending フィールド・時間窓・retry・追加 repaint は導入しない。
- main の mounted context へ同期復帰した操作が未実行になる既存問題も修正する。これは旧版でも active-context 更新の early return が原因で、同じ既存操作を正しい所有 context で一回実行する変更。dispatch 元からの同期・非同期・拒否・取消・対象 close・古い完了の回帰検査を追加。generation ログは実 counter を種類が分かる名前へ変更した。
- BA-7/Phase A2 の分離を維持。詳細と旧挙動の根拠は設計書 §9.10。今回も cargo fmt 以外の cargo とコミットは実行しない。

### 2026-12-20: §1.1165 実装レビュー3回目への対応 (実装済み・修正後のコンパイル/テスト未実行・再レビュー前。経過記録、最終状態は上の記録)

- Astra の4指摘を確認し、Option/Result の取り違え、通常画像復帰の成立判定、recreate 世代更新の上書き、session なしカーソルの肯定範囲を修正した。
- 通常画像復帰は既存 `ViewerOpenAdoption` に窓 ID を持つ typed continuation を追加し、snapshot を残したまま admission を通す。非同期 Accepted を成功とせず、実 open の確定時だけ handoff/adopt/claim する。既存 composition/sidecar の継続所有者を使い、新しい App 状態・時間窓・待機・retry・追加 repaint は導入しない。要求の宛先と表示済み runtime を分離し、BA-7/Phase A2 の境界を保つ。
- Standalone counter は context serial から分離し、recreate 更新を一度だけ維持する。詳細、旧版でも存在した Still 復帰拒否の不備、追加検査は設計書 §9.10。今回も cargo fmt 以外の cargo とコミットは実行しない。

### 2026-12-20: §1.1165 実装レビュー2回目への対応 (実装済み・修正後のコンパイル/テスト未実行・再レビュー前。経過記録、最終状態は上の記録)

- Astra の6指摘をコードで確認して修正。失敗前の Standalone 解放と Building 中の generation 公開を廃止し、成功確定後・新 session/claim 前の共通境界へ集約した。連動画像窓の再利用も同じ境界を通す。旧出力は保存 ID と一致する既存 registration の retirement と共有解放で終え、main の閲覧内容は維持する。
- session 消失後の静止画カーソル処理は、window_id に対応する context の現在アイテム・画像/本 snapshot descriptor で判別する。Video/Audio に操作を広げない。HUD・popup の fixture を実際の引き継ぎ対象／claim済出力で構成し直し、旧出力と recreate 要求を持つ Abort・連動窓再利用を補強した。
- BA-7 と Phase A2 の分離を維持。App の状態フィールド、時間窓、retry、追加 repaint は導入しない。詳細と追加 grep 監査は設計書 §9.10 の追補。今回も cargo fmt 以外の cargo・コミットは実行しない。

### 2026-12-20: §1.1165 実装レビュー1回目への対応 (実装済み・修正後のコンパイル/テスト未実行・再レビュー前。経過記録、最終状態は上の記録)

- Astra / high と agy の両レビューは構造的修正に合意し要修正。各指摘をコードと照合し、Standaloneから復帰・新規loadingへの出力終了、正確なOS close registration、sessionなしhandoff、passive claim除外、fixtureとT1/T6/T7/T11の検査を修正。詳細は設計書 §9.10 の追補。
- 旧版で復帰後に消えていたStandalone出力を、所有移譲境界で保存IDへhideして解放する。mainの閲覧内容は維持する。新しいApp状態・待機・retry・追加repaintを作らず、BA-7とPhase A2のcontent/runtime分離を保つ。通常操作を禁止しない。
- 共有runnerの556012716でのcargo check成功は利用者引き継ぎ。今回の変更後はcargo fmt以外を実行せず、テスト結果・実装レビューACCEPTはまだ記録しない。

### 2026-12-20: §1.1165 閲覧の出力に identity と所有者を持たせる・案 A' (実装済み・コンパイル/テスト未実行・Astra の実装レビュー前。経過記録、最終状態は上の記録)

- 対象: `claude/fs-shown-1165`、基点 `29759d83d`。正本: [設計 §9](fs-viewport-shown-owner-1165-plan.md#9-確定する設計-案-a-利用者決定-2026-12-20案-a-を-11124-11080-と同じ並行開発の扱いで進める)。具体と検証の引き継ぎは同書 §9.10。
- 触れた範囲: App の shown / presentation / recreate の 3 フィールドを `Option<ShownViewportOutput>` に集約。通常描画・loading shell・native backdrop の表示管理開始、hide、handoff、resume commit、window/context retirement、standalone OS close、root 末尾判定、tray・focus・chrome・script の読み手とテスト fixture を変更。bundle / swap / fork の構造・placement・入力配送は変更しない。
- 判断理由: BA-7 の所有不一致 (子の出力の表示状態と main の fullscreen_idx を合成) を、出力の identity・生成時 owner・generation と、owner の mount 最後の判定にそろえる。Phase A2 の content / active output runtime の分離を保ち、bundle に表示状態を戻さない。継続判定は共通 helper、退役は既存 registration の移譲とし、時間窓・retry・追加 repaint・一括 reset は追加しない。
- 合意の経緯: Astra 設計レビュー 1 回目は案 A の bundle 回帰を指摘し合意なし。2 回目は案 A' を構造的修正と合意し、所有者・終了順序・commit 公開・recreate の 4 条件を提示。3 回目は R1〜R5、4 回目は S1〜S5 で成立時点・正確な retirement・unmount 後の terminal・always-new 再束縛を具体化した。ClaudeCode の設計とこの実装はその条件を採用する。実装レビューの結果はまだない。
- 検証: 利用者の明示指示により cargo の build/check/test/nextest/clippy は一切実行しない。T1 の旧式抽出だけの RED 確認用 patch を保存し、共有 runner での確認を設計担当へ引き継ぐ。実機確認・検証バイナリの作成も未実施。
- 追補: `919c19d86` に対する共有 runner のコンパイル指摘を修正 (fixture の ID 公開順序、既存 helper の利用、可視性拡張なし)。利用者引き継ぎの設計レビュー 5 回目 ACCEPT の P3-1/P3-2 は既存の判定順序・tuple 戻り値で満たすことを確認。claim 衝突は旧出力を保持して診断し、release の panic を廃止。owner 不整合を含む診断は各種プロセス 1 回とし、所有判定用の状態は増やさない。詳細は設計書 §9.10、修正後のコンパイル・テストは共有 runner 待ち。

### 2026-12-18: §1.1118 連動の窓でも一覧のサムネイル保持帯を毎フレームの bookkeeping と同じ判定で保つ (実装済み・Astra の実装レビュー 3 回目で ACCEPT・関連テスト成功・実機未確認)

- 対象: ブランチ `claude/thumb-keep-1118-91ec1f` (`45a54b210`・`05fc93397`・`0b1122448`)。設計: [サムネイル保持帯の所有者](thumbnail-keep-owner-1118-plan.md)。
- 触れた範囲: `reconcile_foreground_thumbnail_keep_owners` (src/app.rs) が grid band を入れるかを、`viewer_session_is_detached()` (表示形態) ではなく、投影中の context が main か (`projected_viewer_context_id() == viewer_context_main()`、毎フレームの Grid bookkeeping を受ける context) で決める。連動の窓 (`--view` の窓を含む) は main context なので、シーク列・ページ一覧の需要が変わっても一覧のサムネイルを捨てない。独立窓 (main 以外の context・Building 中の context) は今までどおり grid band を足さない。あわせて `fork_mounted_context` は、registry の identity が `pending` 中に読めないので、ページ一覧の close を `plan_fork` の前へ出し、直後に `debug_assert` を置いた (split の中の close は fork 以外の呼び出し元のため残す)。新しい状態・時間窓・retry・repaint は足していない。viewport の生成・破棄・placement・HWND・入力配送は変えていない。
- fork した子が元の `keep_set` / `thumbnails` の複製を持つのは既存の動き (子の最初の表示の素材) で、本件では変えない。fork 後に子を再投影する案は、子が再要求できず素材まで捨てるため取り下げた (設計書 §2.0)。子が持つ範囲の定義は別件。
- 判断理由: 同じ context の保持集合を作る 2 つの所有者が別の述語で grid band を決めていた (BA-7 に近い) のを、既存の context identity 1 つにそろえる構造的修正。GPT-6.3 Astra / high が設計レビュー (1・2 回目) と実装レビュー (1〜3 回目) で「症状パッチではなく構造的修正」と明示して合意。agy (gemini-4-neon-high) も実装 `45a54b210` を構造的修正と判断。ClaudeCode も同じ判断。

### 2026-12-18: §1.1149 窓の中の動画を前面に出すクリックを、窓単位の前面の事実で捨て、ParkedLive の復帰は App が答える (実装済み・Astra 実装レビュー 8 回目で ACCEPT)

- 関連542件の3件失敗への対応: F12・タグ欄の既存 input stamp 契約を復元し、poll 外の parked 所有者を含む出力更新・破棄の binding 判定とは別名で区別した。兄弟連続 nav テストは本番の描画ラッチを通す fixture に訂正し、0→1→2と所有 pending 不変の期待を維持。修正後の検証は未実施。

- stale reopen 取消の補強: `cancel_stale_video_tile_reopen` の tile pending 消去にも共通の所有照合を適用し、兄弟静止画の連続 nav から所有出力の待機を保護する。6呼び出し元と owner 情報のない companion 状態の扱い、未実行の連続 nav／所有者取消テストを設計書に記録した。

- 後段 swap の所有補強: 出力移譲後の fast/tile pending も source pending と同じ helper で照合し、兄弟の静止画 nav を止めず所有者自身だけ待機させる。兄弟タイル表示状態の後処理は今回は変更せず、別番号での起票候補とした。未実行テストと受領指摘は設計書 §7・§10 に記録した。

- 所有境界の追加補強: 他 context の deferred pending はナビゲーション入口で変更せず通常経路へ戻す。registry の payload 直接 drop と Collection の退避 player の非再挿入で実出力の破棄を検出し、所有する場合だけ入力を初期化する。棚卸しと未実行の回帰テストは設計書 §3.2・§7 に追記した。

- 出力寿命の補強: `reset_native_video_input_press_state` に初期化を集約。close は捕捉した所有事実で1回だけ呼び、動画→静止画ホスト交換など出力の実破棄でも呼ぶ。source swap・ParkedLive の移譲には適用しない。経路の表と未実行の回帰テストは [設計書 §3.2・§7](activate-click-1149-plan.md) に記録した。

- 追加の実装: native の右押下の既存フィールドを `Idle / Pending / Consumed` に型置換し、取消後の右離しを native 自身が所有する。一覧 idle と復帰確定をまたぐ取消、通常/pending 出力それぞれのガイド消去、対象 idx 照合を補強した。detached 専用のフィールド・時間窓・retry は追加していない。コンパイル・テスト・整形・実機確認は未実施。指摘の記録と対応は [§1.1149 設計書 §10](activate-click-1149-plan.md) を参照。

- 対象: ブランチ `claude/activate-click-1149-8181d3`。設計: [前面化クリック](activate-click-1149-plan.md)。
- 触れる範囲: presenter の `WM_MOUSEACTIVATE` (`src/video/native_window.rs`) の子窓の判定を、プロセスが前面か (`foreground_belongs_to_current_process_strict`) から、自分のルート (`GetAncestor(hwnd, GA_ROOT)`) が前面かに替える。捨てた前面化クリックは新しい窓のイベントとして `MouseButton` と同じ render route で App へ送り、overlay は入力の所有にかかわらず転送する。App は通常の出力と動画の切り替え待ちの出力の両方で、所有者の確認の後に共通の受け口を通し、ParkedLive の左ボタンの変換・押下の境界 (押下の記録の破棄・同じ窓の右ドラッグの取消)・戻る要求を答える。タッチの前面化タップの判定も同じ窓単位の述語にする (合成クリックの抑止と前面の取り戻しの 2 点だけ)。detached の入力の表・公開時点・allocation・viewport の生成と破棄・placement・HWND の捕捉は変えない。App に detached 用の状態を足さない (既存の `native_video_parked_live_input_window_id` / `native_video_parked_live_left_down_window_id` を使う)。
- 判断理由 (BA-7): 入力が属する窓の判定をプロセスで代用していたのを窓の事実に直す。§1.1147 §5 の「受け身の受け付け先の表を WndProc が読む」案は、描画の末尾で公開される写しを所有者とみなす点で §2 第 5 項に反し、Astra が 2 回とも合意しなかった。今回は WndProc が OS の事実 (クリックの時点で自分のルートが前面か) だけで答え、「受け身の窓へ戻る操作か」は所有者の App が自分の状態で答えるので、写しと所有者のずれが無くなる。時間窓・retry・guard・追加の repaint は使わない。
- 合意: Astra (gpt-6.3-astra / high) の設計レビュー 2 回目で「症状パッチではなく構造的修正である」に明示で合意 (1 回目は切り替え待ちの出力が ParkedLive の分岐を通らない P1 で保留)、3 回目で ACCEPT と合意の維持。ClaudeCode も同じ判断。
- 後続 (今回は変えない): 切り替え待ちの出力では、左ボタン以外の受け身の入力の絞り込み (`native_video_event_blocked_by_parked_live_filter`) が通常の出力と違って効いていない (既存の差、Astra も後続に回すことに賛成)。タッチの受け身の窓の判定 (`NativeMediaTouchRoute::ActivateOnly`) は今も公開済みの登録を読むので、公開の時間差が残る。
- 実装記録: 上の範囲で `MouseActivationEaten` と通常/pending 出力共通の受け口を追加。取消は `right_drag_in_progress_for_owner(owner, VideoFullscreen)` を先に照合する。handler-level テストを追加し、既存の detached テストは維持した。cargo は依頼の制約により実行しておらず、コンパイル・テスト・整形・検証ビルド・実装レビュー・実機確認は未実施。

### §1.1140 音楽 HUD の Active → Passive の所有移行（2026-12-18）

- `App::handoff_active_detached_viewport_to_passive` の移行開始時に、既存の
  `close_music_playback_controls` を呼ぶ。板・速度の選択欄とwheel端数は移行時に終了し、
  未確定の音量は既存のdrag終了処理と同じく、適用済みの設定値を1回保存する。
  所有viewportの各HUD passで、実際にPrimaryを押下・drag中の1つのIDを
  `(ViewportRegistration, Id)` として記録し、移行時にその記録だけを取り出す。
  記録対象には下部Moreとバー・板の速度ボタンも含め、旧押下のreleaseで板を開き直さない。
  HUD専用の `PlaybackInputPlugin` が、所有viewportの新しいraw inputを処理する前に
  1回だけeguiのボタン取消APIへ渡す。描画後の状態を見て取消対象を決め直さない。
  合成入力とは所有する状態が異なるため、既存のSyntheticInputPluginとは分離する。
  pluginは各input hookで閉じたviewport・登録寿命の異なる要求を破棄する。
  Contextの一時データには取消予約を残さず、別viewportのdragや後続の新しいpressを取消さない。
- `MusicHudPresentation::Passive` を追加し、ParkedLiveの描画から指定する。
  `Disabled` は所有側のモーダルによる操作無効化として残す。同じViewportId / HWND / fs_idxでも、
  受動描画はpopup・runtime・未確定音量を変更せず、現在のmounted contextからの配置準備に入らない。
- 動画は `NativeEguiOverlayState::set_hud_dimmed` のfalse→trueで板・速度選択と操作を終了する。
  未確定音量は発生時のsource epochを持つ `FinishVolumeDrag` として送り、
  配送時の新しいepochへ付け替えず、Appのsource epoch検査後に保存する。
  `reset_overlay_source_session` では未確定のdrag値と未配送の旧sourceの音量コマンドを破棄する。
  通常の `SetVolume` と、移動プレビューで先に生成された未配送の確定も対象に含める。
  既存の旧epochのSetVolumeと同じく、新しいplayerへ旧音量を適用・保存しない。
  この終了イベントはParkedLiveの保守処理として許可し、HUDクリックによる活性化要求とは区別する。
  undimは終了済みの板を開き直さない。
  `SetHudDimmed` の集約で消えた中間遷移は配送しない。presenterが所有喪失を見る前に
  所有が戻った場合は、最終の所有状態とpresenterの継続状態が矛盾しないため。
- 判定のguardや時間窓、viewportの生成・破棄、HWND、placement、フォーカスの変更ではなく、
  終了処理を既存の所有移行へ置き、描画の種類を型で区別する構造的な修正。
  設計担当・レビュー担当の構造的修正とする方針に従った実装記録であり、修正後の検証結果は別途確認する。

### 2026-12-17: §1.1129 閲覧の中から開くメイン専用ダイアログを、受け付けた 1 回だけ閲覧の close へ渡す (設計の合意、実装済み・Astra の実装レビュー 3 回目で ACCEPT)

§1.1406 でパート別の音量のモデル取得確認を `MainWindowDialogRequest` に加えた。既存の受付・閲覧 close の経路を共用する。

- 対象: ブランチ `claude/fs-dialogs-1129-1130-b01cc9`。設計: [全画面からのメイン専用ダイアログ](fullscreen-main-dialog-1129-1130-plan.md) §2。
- 触れる範囲: 補正パネル・情報パネルの類似画像から環境設定・お気に入りの編集を開く入口を、App の 1 つの入口 (`request_main_window_dialog_from_viewer`) に集める。既存の `viewer_session_blocks_main_window()` を読むだけ。受け付けたら全画面のフレームの既存の `close_fs` に 1 回だけ OR し、close の実行 (親へ戻る走査を含む) は既存の所有者に任せる。detached の要求は、この変更の前と同じ (detached の窓を閉じずにメインの窓へ開く)。設計の途中で「メインの窓が別の閲覧で占められていれば断る」案を入れたが、メインの context の占有 (埋め込み・列挙後の再表示待ち・ROOT が隠れている・最小化) を detached 側から正しく読む述語が無く、読むための状態を足すことになるため、実装レビュー 2 回目の後に外した。detached の要求でメインの窓が見えない場合は、この変更の前からある兄弟 context の不具合として後続に回す ([設計](fullscreen-main-dialog-1129-1130-plan.md) §5)。
- 判断理由: 描く面 (ROOT) が見えないのに共通モーダルの表が全画面の入力を止める食い違いを、入口の受け付けで解く構造的修正。viewport の生成・破棄・placement・HWND の検出・入力配送は変えず、detached 用の状態を足さない。Astra の設計レビュー 1 回目・2 回目で「症状パッチではなく構造的修正」と明示して合意 (毎フレーム状態から close を導く 1 回目の案には合意せず、取り下げた)。ClaudeCode も同じ判断。
- 実機確認 (2026-12-18、サブ PC2 の Claude、master @ c458772b4): `F12` の別ウィンドウから「モデルを管理…」を押すと、別ウィンドウは残り、環境設定はメインの窓に開いたが、前面は別ウィンドウのままだったと報告。v6.3.0 も同じで (どちらの版も ROOT へ Focus を送らない)、この変更で変わった点ではない。メインの窓を前に出すかは、メインの窓が見えない兄弟 context の件と合わせて後続に回した ([設計](fullscreen-main-dialog-1129-1130-plan.md) §2.5・§5)。

### 2026-12-16: §1.1018 右クリックからのダイアログ入口を共通受付に乗せる（実装・コンパイル/実行未確認）

- 対象: `fix/small-bugs-next`、基点 `83548435d`。設計担当からの段4の指示に従う。レビューは起動していない。
- 触れた範囲: `src/ui_dialogs/context_menu.rs` の Grid / Fullscreen が共有する command dispatch、native の結果採用と fullscreen の egui fallback の `close_fullscreen` 判定。
  detached viewer の右クリックも `present_fs_context_menu_for_frame` → `show_fs_context_menu` → 同じ dispatch を通る。
  `App::dialog_entry_allowed` は既存の `main_chrome_pointer_blocked` に委ね、呼び出し元メニューだけを除いた共通の blocker 表を使う。
- 判断理由: ダイアログの入口の受付所有がメニューバー・toolbar・キーでは共通化されているのに、右クリックだけ迂回していた境界を揃える構造的修正。
  detached 専用の症状 guard、時間待ち、retry、再描画、追加 state は作らない。拒否した設定項目の fullscreen 閉鎖も、同じ受付結果に従わせる。
  window / viewport の生成・破棄・binding・mount・registry・placement・入力配送は変更しない。
- 新しいテスト `section11018_detached_context_settings_rejects_without_changing_owner` と、共通 handler / fullscreen fallback の正負対照を追加した。コンパイル・実行・実機確認は設計担当へ引き継ぐ。
- 全 surface の棚卸しと対象外の操作は [段4の受付記録](context-menu-dialog-admission-1018.md) を参照。

### 2026-12-16: §1.1003 紙めくり中の操作スクリプトの移動を共通 barrier に保持する (実装・R2と関連7件成功・初回replayの修正は後続の件)

- ブランチ `fix/small-bugs-next`。受理済みの移動が入力の fact の欠落で消える境界を直す。
- 触れた範囲: `src/ui_fullscreen/page_turn/barrier.rs::page_turn_defer_navigation_intent`。
  ROOT 埋め込み・専用全画面・active detached が共用する presentation の continuation に、従来の明示 operation / 非キー fact の選択でも
  fact が無い場合だけ `UnattributedNavigation` の fact を作る。生成した fact は command 内だけに持ち、observer・transaction の facts・演出候補には入れない。
  `ViewerOperationId` のコメントと、採用前の flat / replay / 子と ROOT / sequence・履歴の一回性を測る cfg(test) の補助・回帰も変更する。
- 触れないもの: `merge_script_action` の `None`、binding の一致条件、detached 専用の述語・viewport の生成・破棄・入力配送・mount・registry・placement。
  新しい pending / queue / App のフラグ、guard・delay・retry・追加 repaint は足していない。
- 判断理由: BA-7 の所有境界に対応する構造的修正。物理入力の attribution と受理済みの移動の所有を分け、入力 fact が無くても
  解決済み target を既存の1枠へ保持し、所有 context の canonical flat 採用後にだけ一度取り出す。不足した入力の代役を作って演出を起こす変更ではない。
- 設計レビュー (GPT-6.1 Sol / xhigh、会話 `01a27b72-55df-7f11-ade6-5980819d2032`) REVISE、構造的修正への合意あり。実装レビューは未実施。
- 残件: 読み方向を変えてから移動するスクリプトは旧 incoming の `reading_rtl` の binding 不一致で継続を失い得る。既存問題として対象外とし、
  binding を緩めず、不動の結果を回帰期待に固定しない。ON→OFF は既存の `cancel_for_settings` が Completing を保持し、enabled は binding に含まれないため、
  コード上は同型ではない。ON→OFF→移動の正対照を含む7件は設計担当の共有実行で成功した。実機確認は未実施。
- 段3のテスト整理: R2 の失敗は、commit 後の barrierなし・ROOT入力なしの frame に handled=true 必須の harness を使った前提違反。
  通常 idle では handled=false / root_turn=None を明示的に要求するテスト用入口へ分け、製品の入力経路は変えていない。
  修正後の R2 と関連7件は設計担当の共有実行で成功した。
- 初回の子 pass の replay: **実在を専用テストで確認 (設計担当が実行、失敗)。修正は後続の件で行い、今回のブランチでは入れない。**
  9件中8件成功で script の初回子 pass の replay だけが continuation 必須の検査に失敗した。
  専用の再現・対照テストコードは本ブランチの回帰群に含めず、後続の件の調査ノートで扱う。
  段5で同じ harness の通常 `→` の対照を採取するが、結果は未確認。製品の入力・描画経路は変更しない。
  識別の契約・テスト名・実行 filter は [§1.897 設計](page-turn-root-keys-897-plan.md) §10.13 を参照。

### 2026-12-16: §1.1013 回転メニューを開いたままの Esc を、パス開始時の popup の所有に乗せる (実装・関連テスト成功・実機未確認)

- ブランチ `claude/fix-small-bugs-v63-d26062` の 4877e4f3a と、独立レビュー P2 の修正 13ddf76a2。
- 触れた範囲: 静止画の全画面の共通の閉じるキー処理 `consume_still_reader_close_key_selected` (`src/ui_fullscreen.rs`)。ROOT 埋め込み・専用全画面・active の detached viewer がここを通る。
  `keyboard_input` のパス開始時の popup の snapshot を viewport ごとに持つ形へ広げ (`popup_owned_escape_at_pass_start_for`)、
  ROOT へ転送された Esc は表示先の viewport の popup で判定する。別の viewport の popup は既存の全画面の `ViewportCommandBinding` に持たせた
  閉じる要求 1 つ (登録 `ViewportRegistration` に結び付き、binding の退役・置換で消える) を、表示先のパスの早期 close の前に適用して閉じる。
  同じ登録を再 capture したときは binding を置き換えない (要求を残すため)。
- 触れないもの: detached の述語・viewport の生成・破棄・mount・registry・placement・F11・キーの配送の経路。時間窓・retry・guard は足していない。repaint は、閉じる要求を表示先の viewport に届けるため、その viewport へ 1 回要求する (`request_repaint_of(display)`、要求の配送に必要な wake) だけを足した。
- 判断理由: 回転メニューは §1.999 で R・L・. を通す必要があり、シークバーのメニューのような Terminal の owner にできない。既にある「パス開始時に開いていた popup が Esc を所有する」規則に回転メニューを正しく乗せ、表示先の viewport を所有の単位にした。兄弟の context・viewport には作用しない (要求は表示先の binding の登録に結び付く)。
- 合意: 「症状パッチではなく構造的修正である」に、独立レビュー (GPT-6.1 Sol / xhigh、read-only、会話 `01a27b0a-652f-7da0-b89f-397c8329541a` の 1 回目) が合意した。レビュー担当の言葉: 「active detached も共通 close 入口を通り、既存のパス開始時 popup 所有へ回転メニューを載せる変更で、専用 guard・delay・状態を追加していません。」 同じ回の P2 (ROOT 転送の経路) は 13ddf76a2 で直した。設計担当 (ClaudeCode Opus 5.5) も合意する。再レビュー (同じ会話の 2 回目) は P2 の解消を確かめ、合意を維持した: 「要求を既存登録の寿命に結び付け、表示先の所有境界で処理しています。配送用 wake もこの構造に必要です。」 同じ回の P3 (この記録の repaint の書き方) は直した。

### 2026-12-15: §1.1071 egui 0.38 移植の viewport 境界（段 1・段 2 とも実装・検証済み）

- 正本は [egui 0.38 更新計画](egui-0.38-update-plan.md) §3・§4・§6。
  vendor の eframe / egui-winit の viewport lifecycle・入力・出力経路へ上流追加を合わせる。
  既存 mIV の登録・生成・退役・非描画・texture 配送の所有境界を維持する移植で、detached の述語は変えない。
- 上流 #8947 の Moved 分類だけは0.37と同じ再描画へ戻す。frame の outer_rect を読む
  placement 保存・monitor 判定・popup へ最新位置を渡す既存契約を保つため（BA-6）。
  placement の新しい保存先・同期経路、geometry 由来の再生成、guard・時間窓・retry は加えない。
- dispatch_timers_before_paint は本体の NativeOptions で false を明示し、独自窓の timer と
  native 入力所有へ新しい再入を混ぜない。上流既定の採用と問題後の切替は通常操作の順序を変えるため採らない。
  about_to_wait 全体の event loop context は上流 #8832 と同等でも mIV 側を残す。
- IME の同じ widget への focus 再要求は3入口とも中断なしに統一し、別 widget / 明示中断の
  viewport 隔離、Enabled / Disabled 配送を維持する。候補位置の失効は各 State が所有する。
- 症状パッチを加えず既存挙動と所有を保つ移植、というのが更新計画の判断根拠。
- 合意 (段 1、2026-12-16 追記): 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode と
  独立レビュー (GPT-6.1 Sol / xhigh、更新計画の設計レビュー 1 回目) の双方が合意した。
  - 対象は Moved の分類と dispatch_timers_before_paint。
  - レビュー担当の言葉: 「前二者は既存の配送契約を保つ移植であり、症状パッチには当たらないという主張に合意します。」
  - 設計レビュー 2 回目でもこの合意は維持された。
- 実装レビュー (別の会話の Sol xhigh):
  - 1 回目は REVISE。指摘は keyboard_input の互換テスト 1 件で、viewport 境界ではない。同じレビューで NativeOptions 全 8 か所・Moved の repaint・IME の 3 入口と viewport 隔離が確かめられている。
  - 2〜4 回目は ACCEPT。
- 統括の実行結果 (4f78c7d45):
  - 本体 lib 全件: 通常版はすべて成功。test-script 版は、このブランチと関係のない負荷由来の 1 件を除いて成功 (詳細は更新計画 §8)。
  - eframe の実 Window witness: 69 件成功。
- 製品の起動と、複数 viewport / IME / placement の実機確認は、まだ行っていない (利用者に依頼する予定)。
- 段 2 (§1.1074 P2、2026-12-16): 押下ごとに、押した位置でヒットテストを 1 回だけ行い、押下の順に並べる。読み取り専用の証跡と interact は同じ列を読む。
  - 変えた場所は、vendor/egui の `ContextImpl::begin_pass` と `interaction::interact`。
  - 押下先の所有の規則・InteractionState・capture・離し・drag の終端は変えていない。detached の述語と viewport の経路にも触れていない。列は pass の中だけで使い、他の viewport には持ち越さない。
  - 合意: 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode と独立実装レビュー (GPT-6.1 Sol / xhigh、23b04a382) の双方が合意した。レビュー担当の言葉: 「押下候補を誤った時点の位置から作っていた原因を、候補の生成箇所で直しています。」
  - 判定: 独立実装レビューは ACCEPT。第 3 の意見 (agy) も ACCEPT で、テストの補強 3 件は修正 2 回目 (ea4164d4c) で直した。
  - 検証: 親子 viewport の分離はテスト (`press_position_tests`) で固定した。本体 lib 全件は、通常版・test-script 版ともすべて成功。

### 2026-12-15: §1.1082 アニメーションの読み込み中の仕事の置き場所の移動に合わせ、止める境界と処理中の判定を広げる (設計の合意、実装前)

- 設計: [anim-webp-progressive-plan.md](anim-webp-progressive-plan.md) 第 6 版 + B′ の利用者の判断 (§4.7)。実装前の記録 (コードは未変更、ブランチ `feat/anim-webp-1082`)。
- 触れる範囲 (この 3 つと追記の場所だけ):
  1. `ContextAsyncOwner::FullscreenDecode::terminate_on_park` (`src/app/viewer_context_registry.rs` 3382 付近)。本番の呼び出しは、active の detached context を手放す `pause_viewer_context_for_handoff` (`src/app.rs` 71804 付近) → `pause_mounted_background_work_keep_current_frame` だけ。今の fs_pending の drain と取消に、同じ context の fs_cache で未完のストリームを持つエントリを 1 コマ目の静止画に戻すこと (ticket の Drop で取消が立つ) と、`fs_upload_backlog` にあるストリームの頭を捨てることを足す。退避の窓の表示は、取消の前に作る既存の snapshot が持つ (再生の途中ならそのコマが残る)。変えるのは context のキャッシュの側だけで、snapshot と snapshot 専用の park の経路 (`src/app.rs` 76966 付近) は変えない。
  2. `FullscreenDecode` の `is_pending` (同 3207 付近、今は「fs_pending が空でない」)。未完のストリームを持つエントリと backlog の頭も処理中に数える (Mounted・AtRest とも)。読み手は park の後の debug_assert (同 4445 付近) と列挙 (`pending_context_async_owners`)。`needs_mounted_service` は FullscreenDecode なら先に false を返し、test-script の安定判定 (`src/app/test_script_support/stability.rs` 116 付近) は FullscreenDecode を除外しているので、どちらも挙動は変わらない。
  3. `defer_page_turn_full_resolution_work` (`src/app.rs` 98315 付近、ページめくりの開始)。detached 固有ではないが同じ所有境界。
  4. 追記 (1 枚ずつのテクスチャ化) は背景の service (`FullscreenDecode.service(..Background)` → `poll_prefetch(TopLevel)`) の upload の後で行う。fullscreen viewport の poll (`PollPrefetchOrigin::FullscreenViewport`) では追記せず、寿命の判定 (表示中でない未完を 1 コマ目に戻す) だけを通す。
- 触れないもの: viewport の生成・破棄・mount・registry・host・rect・F11・placement。App に detached 用の bool / Option を足さない (ストリームは `FsCacheEntry::Animated` の中にあり、context ごとの bundle の fs_cache に属する)。時間窓・retry・guard・追加 repaint を足さない (描き直しは今の読み込み中と同じ poll の方式)。Remote の `retire_local_document_open_intents_for_remote` は FullscreenDecode を含まないので変えない。
- 判断理由: これらの境界は「デコード中の仕事 = fs_pending」として止めている。この変更で、デコード中の仕事の一部が fs_pending から fs_cache のエントリと backlog の頭へ移る。止める対象と処理中の数え方をその新しい置き場所へ広げるだけで、新しい状態は足さない。ストリームの寿命はエントリの寿命と一致し、fs_cache・backlog・fs_pending は context 単位で交換され (`src/app/viewer_context_registry.rs` 5010 付近)、ticket の取消も要求単位なので、兄弟の context には作用しない (憲法 §2-3・§2-5・§2-7)。
- 統括の合意の条件 (実装とテストに入れる):
  - (1) ページめくりの開始で戻す・捨てる対象は「めくった先の表示対象ではないエントリ・頭」に限る。先読み済みのめくった先のストリームを 1 コマ目に戻して読み直させない。めくった先のストリームが続くことをテストで確かめる。
  - (2) is_pending を広げたことによる test-script の安定判定への影響を確かめる (独立レビューで、安定判定は FullscreenDecode を除外していると確認済み。該当するシナリオがあれば流す)。
  - (3) 寿命の判定が、fullscreen viewport の poll と背景の service のどちらから呼ばれても、同じフレームで 2 回呼ばれても結果が同じ (冪等) ことをテストで固定する。
- 合意: 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode (§1.1082 の担当と統括 Opus 5.5) と独立レビュー (GPT-6.1 Sol / xhigh、read-only、設計レビューの会話 `01a27057-e865-7340-98ae-4bf651f5f233` の 7 回目、master 7095681ae の作業ツリーで照合) の双方が合意した。レビュー担当の言葉: 「§4.7は、進行中の仕事の所有先が変わることに伴う取消・処理中判定の拡張であり、症状パッチではありません。」 P1・P2 は無く、P3 の 2 点 (退避の窓の表示は既存の snapshot が持つこと、安定判定は FullscreenDecode を除外していること) は上の記録に入れた。統括の言葉: 「「これは症状パッチではなく構造的修正である」に AGREE します。」 (条件は上の 3 つ)。実装のレビューで、触れた範囲がこの記録と一致するかを確かめ、結果を追記する。
- 実装後の確認 (2026-12-15): 段 1 (`a5d21ef3f`)・段 2 (`980f6c041`)・レビュー対応 (`5070f5406`) で、触れた範囲は上の記録と一致した (停止の境界 3 か所・処理中の判定・追記の場所。detached の述語と viewport の経路は足していない)。独立実装レビュー (GPT-6.1 Sol / xhigh、実装とは別の会話 `01a2789d-6137-7343-95d6-2a04abeefc45`) の 1 回目 (`980f6c041`) は ACCEPT_WITH_CHANGES (P3 1 件、試験の不足) で `§4.7: AGREE`、2 回目 (`5070f5406`) は ACCEPT で `§4.7: AGREE`。2 回目の言葉: 「追加された取消によって移動先・見開きの相方・連結読みの現在unitの昇格を誤取消する経路は見つかりませんでした。」統括の条件 (1)〜(3) は試験で固定した (`anim_stream_1082_page_turn_preserves_*`・`anim_stream_1082_stability_observation_excludes_stream_and_head_async_owners`・両 poll からの冪等の試験)。レビュー対応で、表示から外れた昇格の取消を両 poll の寿命の判定 (`reconcile_animation_stream_lifetimes`) へ移した (ページ一覧を開いた間に昇格が止まらなかったため。detached 固有の経路ではない)。
- 案 S (2026-12-15 夜、利用者の決定で WebP・APNG の開始の規則を置き換え、`909938077`・`17ed20907`) は、開始の合図と待つ間の表示だけを変え、停止の境界・処理中の判定・追記の場所には触れていない。同じ独立実装レビューの会話の 3 回目 (`909938077`、REVISE: 表示と開始の順番の P2 2 件・P3 1 件) と 4 回目 (`17ed20907`、ACCEPT) で、どちらも `§4.7: AGREE`。

### 2026-12-15: §1.1078 段1 修正8・backend close の lifetime 分類（テスト・文書、未実行）

- 統括判断 12-15 の案1で、§1.1078 §4.4 の取消を `backend_detached` と `scale_detached` に適用する。
  `direct=false/true` の双方で実際に owner context を退役するため、継続テストから既存の退役テストへ移した。
  失うのは途中の変換だけで、次に開けば作り直せる。本番の lifetime を変更する案3は採らず、製品の処理は変更しない。
- `backend_detached_mounted` 等の16形は context 保持。元 receiver と変換後の一覧採用・復帰なしを維持する。
  mounted close 後の owner は AtRest に戻り、新 Main と別なので poll / 採用の検査を owner ID に合わせ、main の不変も検査する。
- 退役側は main の一覧・選択・lock / holdover 不変、token / receiver の終了と既存の終端ログ理由を検査する。
  logger の追加は test-only の本文 capture で、製品ログの形式・writer 設定・App field・viewport 経路は変更しない。
  32継続＋8退役の40ケースと分類根拠、filter は正本 `archive-auto-cache-1078-plan.md` §9.11。
  会話内の補助エージェントの source 分類は独立レビューではない。cargo・製品起動・commit・branch 切替・外部取得は未実施。

### 2026-12-15: §1.1078 段1 修正7・表示終了と要求取消の分離（実装・backend lifetime は設計確認待ち）

- 基準 `c46561162`。設計担当の指摘 P1 / P2 と共有 runner の lib 2失敗を照合した。
  原因・テスト・入口の全表・filter は正本 `archive-auto-cache-1078-plan.md` §9.11。
- Collection の終端を `CollectionNavigationEnd::{PresentationClosed, CancelRequest}` で選ぶ。
  presentation close は accepted archive の Physical / native owner と source・sequence・revision・exact target を保持し、
  復帰・累積・slideshow の権限だけを退役する。非書庫・未移管の pending は従来の取消へ進める。
  content teardown は要求を取り消さず、true close の受付と要求取消を区別する。手動停止・Remote の取消は維持する。
  独立 Collection の Retired owner は fullscreen index の代わりに型が持つ受理済み target を使い、source の厳密な照合は残す。
- 構造的修正の根拠は request lifetime の判断を typed terminal に集め、pixel teardown から要求の操作を除くこと。
  App の detached bool / Option、geometry / HWND / placement、viewport 再生成、時間窓・retry は追加しない（憲法 §2-1〜5）。
  main / 独立 Collection / slideshow 起点の実 close → worker 結果 → 一覧採用の回帰を追加・拡張した（未実行）。
- 新規入力の拒否診断は実入力境界だけに追加。per-frame / timer / pure query で反復記録しない。
  direct load の門を cursor / Undo の変更より前へ移し、拒否前の DataDir mutex 取得という本番不備を修正する。
- 残る既存 startup notices の最初の取消は、backend_detached の fixture が actual owner context を退役するためだった。
  「表示だけの close」という指示の前提と実コードが異なるため設計担当へ照会中。このテストの期待と actual context の取消は変更していない。
  presentation close の修正と context lifetime の仕様判断を混同しない。
  会話内の補助エージェントによる実装・照合は独立レビューではない。cargo・製品起動・commit・branch 切替・外部取得は未実施。

### 2026-12-15: §1.1078 段1 修正6・統括判断による可視拒否と context 退役の回帰分離（実装・未検証）

- 設計担当から統括の判断（2026-12-15）を受領。可視の変換中の新しい開く・移動は兄弟窓も含め拒否し、
  owner context の実際の破棄は要求を取り消す。CLAUDE.md の長い処理をモーダルにする方針と §4.2 / §4.4 / Q5 に従う。
  許可された既存5件の対象部分だけを、可視拒否 / 非表示置換・継続 / context 終端の回帰へ分ける。
  テスト名と filter、判断の理由は正本 `archive-auto-cache-1078-plan.md` §9.10。
- 本番の変更は、通常 open・bookmark・gamepad・新規 DFS / fullscreen Ctrl の拒否境界から、
  既存 logger / perf へ entry・reason・操作側 context を記録すること。拒否のための lock / holdover / reopen は取らない。
  gamepad の決定は folder pane の操作より前に共通の門を見る。modal の read-only 照会・timer の予約の仕組みは変えない。
- 構造的修正の根拠は、既にある新規受付の所有境界に診断を接続し、拒否された要求の副作用が発生しないことを固定すること。
  App にフラグを足さず、geometry / HWND / placement / viewport の生成・破棄・registry の mount / swap・時間窓へ触れない（憲法 §2-1〜5）。
  actual context の退役前の取消と、ROOT の owner 消失終端は維持し、別の context への fallback は作らない。
- A の request / token / receiver / lock と無関係な兄弟の状態保持、B の不要な待機状態がないこと、拒否理由を回帰で検査する（未実行）。
  通常の presentation close の残る既存期待は変えない。会話内の補助エージェントによるテスト実装・照合は独立レビューではない。
  本差分の独立レビュー判定は未受領。cargo・製品起動・コミット・branch 切替・外部取得は実施しない。

### 2026-12-15: §1.1078 段1 修正5・presentation と context 終了の所有境界（実装・設計判断待ちを含む）

- 設計担当の共有 runner は `71a89c897` の lib 26,203件中10件失敗を報告した。
  各原因と未解決の設計衝突は正本 `archive-auto-cache-1078-plan.md` §9.9、取消22入口の全相照合は §8.8。
  `hq_model_addon` は指示どおり触らない。既存テストの期待値は変更していない。
- `viewer_context_registry.rs::retire_viewer_reopen_requests` は presentation の終了であり、worker / 一覧採用を
  保つ契約だった。ここから state 全体を取り消した段1の退行を、completion context に一致する復帰権限だけの退役へ直す。
  旧 `deferred_fullscreen` と移管済み Prepared Collection の復帰・slideshow・累積送りを同じ境界で終える。
  source / generation / revision / exact target は保持。Prepared の既存 `ResponseWait` は `Retired` へ改名する。
- 実際の context / window lifetime 終了の `retire_context_with_close_owner` は、begin_retire 前の全取消を保つ。
  兄弟の終了では archive owner に触れず、lock / holdover は既存の各 close sequence が自分の context で解放する。
  `detached_close.rs` の iterator 更新は debug assertion の外へ出し、debug / release で実行の意味を揃える。
- `discard_stale_staged_history_archive_conversion` は StagedHistory の所有 context を先に照合する。
  Collection B の取消後に A の staged owner を B の履歴で stale と判定する誤りを防ぐ。本人の source current 検査は残す。
- 構造的修正の根拠は、presentation の終了・context lifetime の終了・所有者の stale 判定を、それぞれの既存の所有境界に戻すこと。
  窓ごとの分岐や名前による例外、App の新しい bool / Option、geometry / placement / HWND 捕捉、時間待ちや retry は追加しない。
  registry の mount / swap や viewport 生成・破棄の実装は変更しない（憲法 §2-1〜5）。
- 通常 close / 全相の取消・兄弟の stale 照会・Collection の一覧採用を回帰に追加した（未実行）。
  可視変換中の新しい移動を許す既存4件と、actual context 破棄後にも一覧採用を求める既存1件の一部は §4.2 / §4.4 と衝突する。
  期待値の変更前に設計担当へ停止を報告し、統括の判断を依頼する。門を迂回する本番修正はしていない。
  本差分への独立レビュー判定は未受領。会話内の補助エージェントによる照合は独立レビューではない。
  cargo・製品起動・禁止 git 操作・外部取得は実施せず、自動検証は設計担当へ渡す。

### 2026-12-15: §1.1078 段1 修正4・snapshot helper の拒否終端を復元（実装・検証待ち）

- 設計担当の共有 runner は `b8c6545e9` で関連576件中573件成功・3件失敗を報告。
  既存 §1.913 の modal 拒否は、本番の早期 return が caller の holdover 終端を迂回した退行だった。
  残る新規2件は、同期拒否を非同期の中間相で検査したことと、outer の source 準備に media 専用 origin を使った fixture の誤り。
  原因・修正・追加 filter は正本 `archive-auto-cache-1078-plan.md` §9.8。
- 変更する本番の境界は `snapshot_advance_for_slideshow` の拒否だけ。
  既に holdover を取った caller は、既存の通常期限の再設定と fullscreen 失敗終端へ通す。
  timer / DFS handler の入口での拒否は維持し、そこでは新しい holdover を取らず期限も動かさない。
- 構造的修正の根拠は、途中で打ち切った要求を既存の所有者終端に接続すること。
  mounted context の描画資源だけを終え、別 context の modal・lock・holdover を保持する。
  App の detached 用 bool / Option、viewport の生成・破棄・geometry・placement・registry・mount / swap、
  時間窓・retry・反復 repaint は追加しない（憲法 §2-1〜5）。
- 既存 `snapshot_entry_worker_913.rs` の期待値は変更しない。追加回帰は別 context の Confirm を使い、
  caller だけの解放、一度だけの通常予約、後続 timer の非反復、modal owner の不変を検査する（未実行）。
  直前差分への独立再レビュー3回目は設計担当から ACCEPT_WITH_CHANGES / P1・P2 なしとして受領した。
  本修正への独立レビューの判定は未受領。補助エージェントの fixture 照合・テスト棚卸しは独立レビューではない。
  cargo・製品起動・禁止 git 操作・外部取得は行わず、検証は共有 runner に渡す。

### 2026-12-15: §1.1078 段1 修正2・採用前の拒否と modal 解除による timer 再開（実装・再検証待ち）

- 基準 `e29b5cfb2`。設計担当の共有 runner は関連480件中476件成功・4件失敗を報告。
  4件の原因、仕様変更とテスト前提の区別、回帰と filter は正本 `archive-auto-cache-1078-plan.md` §9.6。
  本修正後のコンパイル・テストは実行していない。
- 独立再レビュー（実装者とは別の Sol / xhigh）の結果を設計担当から受領した。
  判定は REVISE、前回 P1・P2 は解消、構造的修正への AGREE は維持。新 P2 は兄弟の期限切れ slideshow の連続再描画。
  本修正差分への独立再レビュー・ACCEPT は未受領。実装者の会話内の補助エージェントの照合とは区別する。
- 触れた範囲: Prepared Collection の root delivery / target を履歴・全画面・一覧の変更前に検査し、
  不備は所有者の既存の拒否・lock 解放へ閉じる。独立・main staged・outer の同型採用を対象とする。
  型名から成功を仮定した `expect` を fallible な返却に変え、close を準備検査後の hook へ移す。
  source / revision / exact target の既存検査は緩めない。
- timer は通常 slideshow・連続 scroll・進捗 ring の3 producer を同じ共通の門に揃える。
  拒否中の即時 / 0ms 予約を止め、期限・scroll・表示・要求は保つ。modal の可視→非可視の境界で
  ROOT へ一回だけ再開を通知する。実 timer は ROOT の実 viewer 更新で immediate viewport 復帰後に評価され、
  deferred 静止画は timer を持たない。無関係な child へ直接 wake は出さない。ctx 無しの取消は既存の保存済み context を使う。
- 構造的修正である根拠: 採用の準備検査と副作用の順序を根元で揃え、modal 解除という事実を timer の再開境界にする。
  症状を隠す反復 repaint・時間待ち・復旧 queue は足さない。App の detached 用 bool / Option を追加しない（§2-3）。
  viewport の生成・破棄・geometry・placement・registry・mount / swap は変更しない（§2-1・2・4）。
  時間窓や寿命のヒューリスティックを使わない（§2-5）。再開通知は modal の解除に一回だけ対応する。
- cargo・コミット・ブランチ切替・製品起動・外部取得は禁止のまま。自動検証と実機確認は設計担当へ引き継ぐ。

### 2026-12-15: §1.1078 段1 修正1・新規移動の受付と Collection 応答待ちの権限退役（実装・再検証待ち）

- 基準 `47c535e0f`。設計担当の共有 runner は lib test のビルドで28件のエラーを報告した。
  import・既存型へのテスト追随・明示的な phase match・借用順序を修正する。検査条件や型の公開範囲を緩めない。
- 設計担当から、実装者とは別の会話の独立レビュー（GPT-6.1 Sol / xhigh、read-only）を受領。
  初回差分は **REVISE**、構造的修正には **AGREE**。これは補助エージェントの照合ではない。
  本修正差分の独立再レビュー・ACCEPT と設計担当による最終受入は未受領。
- P1 の範囲は新しい DFS と slideshow / continuous scroll / EOF、関連入力 handler の受付境界。
  共通の門を取消・holdover・sequence・EOF の消費より前に確認し、modal 拒否を別経路への fallback にしない。
  hidden Book の permission / index 完了は、照合済み context・items generation・既存 source lifetime を持つ継続として運ぶ。
  既に受理した DFS / media resolver の完了は、既存の owner 検査と modal 枠の判断を維持して処理する。
  同 context の新しい書庫受理では、既存の open 退役に古い `ZipDfs` / `ContinueDfs` を含める。
  owner だけを退役し、別 context の継続や表示用の許可結果・source lifetime は一括 reset しない。
- P2 の範囲は `PreparedCollectionPhysicalNavigation` と書庫の応答待ち。
  既存 `restore_video_tile` bool を presentation の相（`Continuing` / `ResponseWait`）へ置き換え、
  確認・password・error 待ちではその owner の復帰・slideshow・累積送りの権限を退役し lock を解放する。
  context / source / revision / exact target の採用権限は同じ request に残す。
  Convert の確認自動通過と、main の §1.1046 の継続は保持する。
- **構造的修正と判断する根拠**: P1 は新規受付と受理済み継続の権限を作成元で分ける修正、
  P2 は旧 field から見えなくなった予約を新しい所有者の相で終える修正である。
  App に detached 用 bool / Option を足さず（§2-3）、既存の採用検査を緩めない。
  viewport の生成・破棄・geometry・placement・registry・mount / swap は変更しない（§2-1・2・4）。
  時間窓・delay・retry・追加 repaint・一括 reset・寿命判定のヒューリスティックは足さない（§2-5）。
- 回帰は、新規受付の副作用がないこと、既受理継続、独立 Collection の応答待ち後の採用と予約の非再開、
  main / 兄弟 context 不変を検査する。入口の数と全テスト・filter は正本 `archive-auto-cache-1078-plan.md` §8.7・§9.5。
  修正後の cargo・テスト・mutation・ビルド・製品起動・実機確認は行わず、共有 runner へ渡す。

### 2026-12-14: §1.1078 段1・§1.1065 書庫変換のモーダルと所有 context（実装済み・自動検証待ち）

- 正本は [書庫変換の設計](archive-auto-cache-1078-plan.md) §4.2・§4.4・§8。
  書庫変換は App 全体で一つとし、見える相だけを既存の開く操作の門へ接続する。
  非表示の走査は門の外に保ち、先に受理された activation の resolver が終わるまでは
  同じ要求の非表示相で待つ。F12 の切替も新しい受理として同じ門を通す。
- 触れる範囲は completion の所有 context、独立 Collection の準備済み採用権限の移譲、
  ROOT service から所有 context への検査・終端の配送、所有する窓での描画と close、
  受理済み継続の枠の判断。変換結果を主一覧の投影で検査・採用・取消しない。
  native 表示の退避と全画面の lock・復帰予約の終端も、その所有 context に限定する。
- BA-7 に関連する構造的修正と判断する理由: §1.1065 は独立 Collection の要求が
  `MainGridArchive` に包まれ、ROOT の主一覧 stamp で古いと判断される所有の欠落である。
  所有する context と `PreparedCollectionPhysicalNavigation` を成功の採用まで運び、
  source・items の世代・sequence・revision・exact target の既存検査は残す。
  新しい寿命フラグ、guard による検査の緩和、delay / retry / 追加 repaint / 一括 reset は使わない。
  App に detached 用の bool / Option は足さず、rect 捕捉・geometry 起点の再生成・placement・
  時間窓には触れない（憲法 §2 の1〜5）。
- 簡素化は変換が見える間の新しい開く操作をモーダルで断ることで行う。
  既に受理した別 context の継続は、型の照合 → 既存 modal 所有者と枠の保護 → 副作用の順。
  新たな変換や modal が不要ならその context に採用し、必要で枠を取れなければ旧表示を保って終える。
  中断の巻戻し・再開 queue は作らない。背景の読み取りと兄弟の再生は引き続き許す。
- 非 main DFS の PDF は従来 close の後に password の要否が分かるため、別 context の可視変換 A と
  競合する既受理 B だけを既存 preflight worker で準備する。準備済み payload を同じ B へ渡し、
  Ready 時点の枠を判断してから表示の close / install を行う。通常の DFS に新しい往復を足さず、
  直接 RAR / 変換キャッシュは既存の backing・種類証明を使う。nonmain 採用へ main 専用の
  catchup epoch 等の副作用を持ち込まない。この具体化は実装担当の会話の中の補助エージェントとも照合した (独立レビューではない)。
- Collection / physical の未判定書庫も、既存 scan worker の結果をその要求の preflight owner で運ぶ。
  Direct / Cached で新 modal が不要なら同じ要求へ prepared backing を渡し、必要な場合だけ Ready 時点の枠を判断する。
  判断本体・読み口の分岐を変更せず、第2の App-global state や復旧 queue は作らない。
- 実装担当 (Codex GPT-6.1 Sol / high) は自分の会話の中の補助エージェントに照合させたが、独立レビューではない。
  設計担当の実装指示は同じ所有境界の修正を指定している。
  **「症状パッチではなく構造的修正である」ことの合意は、設計担当と独立実装レビュー (実装者とは別の Sol / xhigh) で取る。現時点で未受領**。
  **設計担当による最終合意、cargo による型確認、ビルド・テスト・実機確認は未実施**。
  cargo（fmt 含む）・製品起動・コミット・ブランチ切替を行わず、検証は設計担当の共有 runner へ渡す。

### 2026-12-13: §1.1064 A EPUB の DFS 種類証明を既存の列挙・変換 owner へ渡す（実装・未検証）

- 触れた製品経路は `load_folder_nav_target_with_search_origin` の Detached /
  Folder | NativeZipPdf だけ。§1.1062 r3 の EPUB 特例を外し、pre_scan / 採用済み Directory /
  DFS の肯定的な `FolderNavSourceKind` を既存の優先順位で分類済み入口へ渡す。
  main / 連動 F12 の physical-history、viewport / HWND / placement、Ask / Convert / Ignore は変更しない。
- BA-7 に関連する構造的修正と判断する理由: 不要な再分類で全画面意図を失う入口を除き、
  列挙予約 → `epub_convert.deferred_fullscreen` → 再列挙予約 → 表示完了という既存所有者の連鎖へ接続する。
  新しい分類継続、App の bool / Option、時間窓、延命条件、追加 repaint、rollback は作らない。
  既存の変換 modal を使い、複雑な interleaving の機構を増やさない。§2 の他の規則も維持する。
- §1.1062 r3 の既存テストは暫定の EPUB 特例の途中経路（Classifying / 分類予約）を固定していた。
  その先の閉窓は §1.1064 の不具合そのもので、守るべき出荷済み機能ではないと設計担当が判断した。
  実装担当の停止報告の後、設計担当が期待値更新を許可し (統括が承認)、同じ入力の全組合せを残して改名・更新する。
  Ask の確認・Convert・方向追従は既存 owner が保持する。Ignore・描画先・main / 連動 F12 の期待値は変更しない。
- 非 main の独立物理 context で cached / Ask / Convert の最終着地、方向・保存済み見開き、
  確認取消 / 変換取消、列挙 / 変換 / 再列挙中の true close と遅延完了を検査する回帰を追加。
  main / sibling の予約・lock・items・generation・選択・全画面・binding の不変を要求する。
  `epub_convert.rs` の worker 注入は path ごとの `cfg(test)` のみで、本番の変換処理は変えない。
- 取消後の旧ページへの帰着、隠し画像だけ（+ RAR）の空の着地、B の分類継続は次の版。
  取消後の閉窓をテストで固定しない。初期 pin なしの背景 admission・実 converter / PDFium・実機は未確認。
  経路、テスト全名、filter、fixture と残件は `boundary-advance-1023-plan.md` §1.1064。
- **構造的修正への双方の合意は実装レビューで取る。現時点で独立実装レビューの合意・成功結果は未受領**。
  cargo（fmt 含む）・ビルド・テスト・製品起動・禁止 git 操作・vendor 変更は行わない。
  変更した Rust ファイルだけを cargo を介さず整形し、静的確認を設計担当へ引き渡す。
- 設計担当の追記: コミット `92f288826`。共有 runner (`--features test-script`) で関連 502 件成功。本番の変更だけを戻すと `section1064_` 7 件中 6 件が失敗。
  合意: 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode と独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、§1.1064 の設計レビューと同じ会話 `01a26e73-fed5-7f61-98f9-e1c68676869a`、実装者とは別) の双方が合意した。判定 ACCEPT (P1〜P3 なし)。
  レビュー担当の言葉:「不要な再分類を除き、DFS の種類証明を既存の予約所有の連鎖へ渡す修正です。寿命フラグや延命条件を追加せず、§11 の記録とも一致しています。」
  確認ダイアログの出る窓: レビュー担当の読み (コード) では、v6.1.0 でも分類・列挙・EPUB 変換の待ちの間は独立窓が保たれ、その callback が確認を描く構造で、対象の経路で確認が ROOT に出ていた根拠は無い。A は描画先を変えていない。設計担当の依頼書にあった「v6.1 では確認の前に窓が閉じ確認は出ない」という説明は誤りで、レビュー担当が訂正した。

### 2026-12-13: §1.1074 最近開いたフォルダの 1 件削除を既存の所有境界へ接続

- 新しい `App::remove_recent_folder_entry` は、記録側の `remember_recent_folder` と同じ既存の
  `main_folder_history_available()` に接続する。detached の投影中は変更せず、利用可能な場合は
  `recent_folder_entries()` と同じ持ち主 (表示中の A/B、スロット無しなら App) から値で消す。
- 述語の定義・viewport の経路・context の交換・窓の寿命は変えない。もう片方の A/B の履歴、
  戻る/進む、お気に入りも変更しない。新しい detached 用の状態や独自の判定は足さない。
- 設計担当 ClaudeCode と独立レビュー (GPT-6.1 Sol / xhigh、2026-12-13) は、既存の所有境界への
  構造的な接続であり、症状パッチではないことに合意した (AGREE)。根拠とレビュー記録は
  [history-row-delete-plan.md §3.3・§5.3・§11](history-row-delete-plan.md) を参照。

### 2026-12-12: §1.1062 PDF landing の種類の証明と Collection の sidecar 待機（実装・未検証）

- 触れた範囲: `folder_tree::FolderNavLanding` / `resolve_folder_nav_landing` の File / Directory 証明、
  `load_folder_nav_target_with_search_origin` の Detached / NativeZipPdf の種類付き読込、
  `PreparedCollectionPhysicalNavigation` の再開条件と `SidecarLoadContinuation::fullscreen_reopen_pending`。
- DFS worker の metadata が肯定した種類を landing に保持する。NativeZipPdf という経路名や拡張子から
  File と推測しない。pre_scan / 採用済み Directory は引き続き File より優先する。PDF の方向取得は
  既存の列挙 owner に任せ、不要な分類により全画面再開要求が途切れる所有境界を修正する。
- Collection の採用 owner は OuterFullscreen / Slideshow のときだけ全画面を再開する。
  この事実を owner の共通述語にまとめ、sidecar の待機／既存 true-close 取消と finish が共有する。
  一覧向け OuterGrid 等は待機に含めない。context / source / generation / cancel の既存照合は維持。
- 構造的修正と判断した理由: BA-7 に当たる detached 専用の状態や寿命フラグを足さず、既存要求が既に
  持つ種類の証明と再開意図を producer から consumer へ渡している。guard / delay / retry / 追加 repaint /
  一括 reset / silent fallback は追加していない。viewport 生成・配送・context mount / swap は変更なし。
  簡素化は新 pending / modal ではなく既存の typed owner の再利用で行い、状態の組合せを増やさない。
- 合意: r3 (`f25d15365`) の独立再レビュー (Codex Sol xhigh) は ACCEPT、「症状パッチではなく構造的修正である」に AGREE。
  設計担当 (ClaudeCode) も同じ主張に同意する。経緯: r1 (`e6e4d07b2`) は構造的修正に AGREE、P1/P2 なし、EPUB の説明の P3 で REVISE。
  r2 (`870bdb432`) の関連 307 件は設計担当の共有 runner で 305 成功・EPUB 2 件失敗。commit と cargo fmt は設計担当が行った。
  master `8d0af8a6a` 取り込み後の関連 nextest 711 件成功 (設計担当の共有 runner、2026-12-12)。lib 全件・実機は未実施。
  回帰名と修正前の失敗点は [境界送り計画 §1.1062](boundary-advance-1023-plan.md#11062-pdf-の種類の証明と-collection-の-sidecar-待機2026-12-12)。
- r3: EPUB は今回の範囲外で §1.1064 へ戻す。既存 `path_extension_lower` で EPUB を判定し、
  Detached / Folder | NativeZipPdf から従来の `load_folder_with_scan_owned_outcome` へ渡す。
  landing の File 証明は渡さず、generic の種類分類入口を保つ。PDF / ZIP 等の種類の証明と
  Directory / pre_scan の優先、Collection の sidecar 待機判定は維持する。
  分類 owner に全画面の移動意図を持たせる設計は §1.1064 で行い、r3 では原因を追究しない。
- §1.1064 への引継ぎ: r2 で File 証明を EPUB に渡した場合、cached の回帰でも全画面の待機が切れ、
  uncached は変換受付待ちで 30 秒タイムアウトした（設計担当の共有 runner、2 件失敗）。
  r2 の「EPUB も解消」という説明を撤回する。隠し画像だけのフォルダ・RAR fallback 等も §1.1064 の残件。
- 失敗した EPUB 成功回帰 2 件と未使用の cfg(test) 変換 worker 差し替えを削除。
  Ignore の回帰を維持し、File 証明付き landing でも EPUB は従来の種類分類を通る回帰を追加する。
  窓が閉じることを期待にはしない。r3 の新しい寿命状態や viewport 経路は追加していない。

### 2026-12-12: ParkedLive の右ドラッグ案内を変更時だけ通知 (§1.1060)

- 状態: **実装済み・統括の再テストと独立再レビュー待ち**。
  統括からの報告: r1 (`671db347c`) の独立レビュー (Sol xhigh) は「症状パッチではなく構造的修正である」に合意。
  判定は REVISE。P1 はテスト用 enum の Clone 不足 1 件で、統括のテストでも E0599 が 2 件出た。
  r2 では `NativeRingOverlayCommandForTest` に Clone を derive し、下記の再生成の接続検査を追加した。
  統括からの r2 (`afdecdcd0`) の検証報告: コンパイル成功、関連 120 件中 116 成功・4 失敗。
  再生成の接続テストは成功し、4 件の poll 回帰は要求をすべて即時 ROOT に限定した共通 assert で失敗した。
  r3 は下記の fixture と検査対象・診断の修正。r3 のコンパイル・テスト・独立再レビューは未実施。
  以下の製品コードの設計判断と触れた範囲は r1 と同じ。
- 観測の出どころ: 利用者の起動中の v6.0.0 を統括が読み取りだけで計測し、一時停止した別窓動画がある間も
  ROOT が約 130〜160 frame/s、原因が `request_native_video_hud_repaint` で継続していた (§1.1060)。
  実装担当はソースで poll → 案内 setter → 無条件の HUD 要求を確認した。修正後の実行時挙動は未確認。
- 触れた範囲: `src/video/mod.rs` の `NativeVideoOutput` が picker / guide の最後に送った値を所有し、
  setter が同値なら送信せず false、変更を送ったら true を返す。初期値は presenter と同じ None。
  App の setter はこの結果を渡すだけで比較・履歴を持たない。picker は到達した player の idx も返し、
  既存の clear 呼出元へは同値・未送信でも到達した idx を返す契約を維持する。
  `gamepad_input.rs` の parked 同期・root の各同期／clear は変更通知時だけ既存の HUD 再描画を要求する。
  picker と guide は両方を評価してから parked の再描画を 1 回要求する。None→Some、Some の中身の変更、
  Some→None は通知するため、完了・取消・音楽ビューへの切替による古い案内の消去を保つ。
- 所有・寿命: 履歴は player の native output とともに mount / park / take / attach を移動し、兄弟窓へ共有しない。
  source switch は同じ output の案内を従来どおり保持する。新しい output は独立した None から始まる。
  同一 output 内での placement による presenter 再生成には、受信済みの案内を render-local snapshot から
  初回 overlay tick 前に引き継ぐ。これがないと送信済みの Some が新 presenter に届かなくなる。
  presenter の既存の同値比較は GPU 側の dirty / 描画矩形を保つ責務として維持する。
- 変えないもの: detached の述語、viewport の生成・移動・入力配送、mount / park の処理、bundle の交換一覧、
  HWND / focus / z-order、再生・シーク・右ドラッグ認識・案内の表示条件、App の状態一覧。
- 実装担当の判断: BA-7 の所有境界に沿い、通知済み値を既存 output の寿命へ集約する構造的修正。
  頻度を下げる guard・delay・retry・追加 repaint・一括 reset・silent fallback・App の detached 用 bool / Option は足さない。
  §2 の 1〜8 の凍結機構は変えない。単純化として、poll ごとの App 側の別履歴や窓の閉じ直しを作らず、
  既存の setter の返り値を通知の有無に揃える。まれな失敗は既定の割り切り (既存 command bus の fault と通知) とし、回復処理を足さない。
- テスト: `src/app/tests/detached_repaint_1060.rs`。偽 player と実 command bus の既存 probe を使い、
  `poll_parked_live_detached_windows` 本体を通す。egui の既存 repaint observer で backend callback の集約前の要求を数える。
  別 worker の文字起こし読取完了による wake は除外し、poll の実行 thread の ROOT 要求を検査する。
  アイドル 3 回、両案内の None→Some / 中身の変更 / Some→None と各同値 poll、同じ path・idx の main と parked の履歴の独立、
  main の clear が parked を変えないこと、新 output への同じ案内の再配信、gesture→ring で両方を更新しても再描画は 1 回だけになることを検査する。
  `-E 'test(/parked_live_repaint_1060_/)'`。無条件の HUD 要求へ戻せばアイドル／同値 poll の ROOT・Render が増えて落ち、
  送信側の同値比較だけを外しても同値 poll の Picker / Guide command が増えて落ちる。
  実装担当は cargo (fmt を含む)・テスト・ビルド・製品 exe・git の変更操作を未実行。r3 の整形・自動検証・独立再レビュー・実機確認は統括へ引き継ぐ。
- r2 の追加テスト: `parked_live_repaint_1060_recreated_presenter_restores_guides_before_first_tick`。
  既存の CVD の再生成接続テストと同じ方式で `run_native_video_output` の本番コードだけを切り出し、
  picker / guide の受信時に Some / None を保存してから現 presenter へ渡すこと、保存値を新 presenter の初回 overlay tick より前に復元することを検査する。
  受信時の保存やどちらかの復元を削除・None 固定にした場合、または復元を tick 後へ移した場合に失敗する。
  既存 4 件は player / output の交換と poll の検査で、同一 output 内の presenter 再生成自体は通していない。
  今回追加したのもソース上の接続・順序の検査であり、HWND / GPU を伴う実際の再生成・描画の確認ではない。
  実機確認は引き続き未実施。nextest filter は既存と同じ `-E 'test(/parked_live_repaint_1060_/)'`。
- r3 の poll 検査の修正 (製品コードは変更しない): `install_native_deadline_player` は
  `configure_native_timing_for_test(10.0, 30.0, false, false)` で一時停止・表示済みの player を用意する。
  ただし本テストの `install` はさらに `fullscreen_idx = Some(idx)` を設定し、マーカー cache は未準備だった。
  `poll_video` 冒頭の `ensure_fullscreen_video_marker_cache` → `refresh_fullscreen_video_marker_cache` →
  `start_fullscreen_video_marker_thumb_decode` が初回読取を開始し、直後の `poll_fullscreen_video_marker_thumb_decode` は
  未完了なら `ctx.request_repaint_after(16ms)`、結果を採用した回は `ctx.request_repaint()` を出す。
  次回からは同じ idx / path の cache が一致し読取を再起動せず、pending も採用時に take される。
  これはマーカー読取に必要な既存の動作で、案内の同値 poll が無条件に即時描画を継続する問題とは別。
  実際に失敗した 4 回の要求の値は旧 assert が出力しなかったため未採取であり、16ms だったと実測したわけではない。
  fixture は既存の軽量 cache builder で空のマーカー cache を先に用意し、非同期読取とその完了通知を分離する。
  player の時刻・再生状態、製品のマーカー処理・poll 本体は変えない。
  observer の検査は全要求を保存したまま即時 ROOT の数だけを数え、案内の Render command 数との一致を検査する。
  既存の各回帰は引き続き案内 command の全内容と即時 ROOT 件数を 0 / 1 で厳密に検査する。
  不一致の assert は `requests` 全件 (viewport_id / delay を含む) と案内 command 全件を出力する。

同型経路の棚卸し (ソース確認のみ。行番号ではなく関数名を記録する):

| 入口／呼出元 | HUD 再描画・ROOT 再描画の条件／今回の扱い |
| --- | --- |
| ROOT update → `poll_parked_live_detached_windows` → `sync_parked_live_native_video_right_drag_overlays` | 今回の無条件ループ。通知済み値との差分時だけ送信・再描画へ変更 |
| `sync_native_video_picker_overlay` / `sync_native_video_favorite_picker_overlay` / `sync_native_video_marker_picker_overlay`、`clear_native_video_picker_overlay` | 各 picker の開始・変更・終了から呼ばれる。同じ output setter の結果で再描画を制御 |
| `sync_native_video_ring_guide_overlay_for_context` / `clear_native_video_ring_guide_overlay` | root の右ドラッグと `dispatch_gamepad_analog` の West 保持中の毎 poll も到達。同値の送信・HUD 要求を今回停止 |
| `sync_native_video_mouse_gesture_overlay` / `clear_native_video_mouse_gesture_overlay` | 開始・保持・移動・完了・取消。同じ output setter の結果で再描画を制御 |
| `apply_ring_action_in_phase` / `add_ring_video_bookmark` | mute の変更／ブックマーク追加の離散操作。poll 自体から無条件には到達しない |
| `dispatch_video_adjust_slot_key`、`handle_native_video_output_event_inner` | 調整キー、受信した deinterlace・音声 track・panorama 操作。変更／有効な操作の処理時だけ |
| `handle_native_video_window_event` | MouseLeave 等の受信イベント。案内以外の pointer 状態も消す既存の再描画を維持。静止 idle から無条件には到達しない |
| `apply_native_video_panorama_drag` / `apply_native_video_panorama_wheel` / `reset_native_video_panorama`、`apply_native_video_zoom_drag` / `apply_native_video_zoom_wheel` / `reset_native_video_zoom`、`apply_native_video_display_mode_toggle` | drag / wheel は変更時、reset / toggle は離散操作。毎 poll の通知ではない |
| `execute_video_key_action` / `execute_video_key_action_with_seek_outcome` / `dispatch_native_video_key_event` | キー／HUD／マウス／スクリプトの実行要求・rating / mute の変更・操作通知。入力なしの poll からは要求しない |
| `show_native_video_boundary_toast`、`handle_fullscreen_list_order_nav_context_with_position` / `show_fullscreen_nav_noop`、`handle_video_input` | 移動の境界・失敗通知、拡縮設定キー。離散操作／通知を描くための要求 |
| `poll_video` → `VideoPlayer::tick` / loop boundary / mouse seek hold | paused idle は期限なし。Loading / Buffering の 50ms、再生中の境界・EOF drain、seek 固有の期限・hold cadence、再生位置保存 5 秒等を最寄り期限へ統合。native frame の通常提示自体は render thread が所有 |
| `poll_video` → native events / EOF / closed / display-color failure | 新しく受け取ったイベント、EOF の遷移、終了・失敗の処理による要求。定常 paused idle の要求ではない |
| `poll_native_video_open_pending_with_readiness` / `poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count` / `poll_video_tile_swap` | open / source swap の pending がある間の進捗確認と、成功・期限・失敗の終端処理。pending のない paused idle では要求しない |
| `poll_video_presentation_transition` / `poll_video_audio_mode_runtime` | placement / hide / show の遷移中だけ。遷移後は要求しない。既存の遷移と期限は変更しない |
| ROOT update → `tick_music_vst_shell` / `tick_video_audio_vst` | VST を開く際の owner 登録待ちは即時 repaint を続ける既存仕様。activate / Active 後は止まる。待ち条件が成立し続ける場合の event 駆動化・寿命整理は今回の案内通知の範囲外として未変更・統括へ報告 |
| parked 内の `poll_collection_grid` / `poll_collection_navigation` / `poll_bookmark_media_open` / `update_parked_live_audio_music_view_state` | collection の採用・削除・進行中要求の期限、bookmark open の処理、音楽解析・再生中の spectrum 更新。保留のない paused native 動画では要求しない |
| ROOT update の gamepad / right-drag guide 更新 | 操作・方向保持中、guide / menu の表示時刻、armed 中の既存の間隔での描画。操作の寿命外は要求しない。egui 案内の描画 cadence は変更しない |
| ROOT update の close 後ナビ／遅い items 採用／embedded holdover | close ナビを受理した回、items 世代が変わった回、folder / PDF / ZIP の保留がある間だけ。active detached の遷移待ちも 16ms の既存条件付き要求 |
| ROOT update の tail repaint | `folder_nav_pending`、実進行中の thumbnail / texture backlog、可視動画 thumbnail、PDF / ZIP 列挙、動画 upscale / 削除、各 bookmark 操作の pending、viewport close 後の 1 回の cleanup が即時要求。AI は 33ms、collection / idle upgrade は固有期限。単に parked 動画が存在することは理由に含まれない |
| `mark_native_video_hud_activity` | native の受信した操作イベントや連続再生設定の変更から到達する既存 wrapper。cursor activity と ROOT 再描画を出すが、イベントのない毎 frame poll からの無条件呼出は見つからない |

### 2026-12-09: AI 着色の完成単位と購読の一括公開 (§1.1020 段 H)

- 状態: 実装済み、ビルド・回帰は設計担当の runner で確認待ち。
- 触れた範囲: `FinalCompositeCache` 内の世代 owner に items 世代を含め、cache の終了で owner も終了する。
  ページ送りの既存構成と連結読みの段付き配置計画が揃った境界から、その context の pending / cache の購読だけを一括公開する。
  park / mount が既存 cache を移動して世代を保つこと、session-close が所有 context の世代を終了することをテストで読む。
- 変えないもの: detached の述語、viewport の生成・移動・入力配送、mount / park の処理、`ViewerContextBundle` の入れ替え一覧。
- 実装担当の判断: 世代の寿命を既存 cache の所有境界へ合わせ、部分更新を一つの queue mutex 境界へまとめる構造的変更。
  guard・時間窓・retry・追加 repaint・App の detached 用フラグは追加しない。§2 の1〜8の凍結機構を変更しない。
- 合意: 独立レビュー (Sol xhigh) が ba052dc71 で構造的修正に同意。

### 2026-12-08: AI 着色の保持期限を worker に集約 (§1.1020 段 E)

- 利用者決定の固定 60 秒アイドル解放を、共有 service の worker が最後の推論終了・lease 数・admission だけで決める。
  `src/app/sana_colorize.rs` の `sessions_wanted` と開閉からの導出、`src/app/viewer_context_registry.rs` の
  `sana_colorize_parked_fullscreen_open`、対応する viewer context 監査 allowlist を削除した。
- 全画面の状態を解放条件から外す所有境界の整理であり、detached の競合を隠す guard・時間窓・再試行は追加しない。
  固定 60 秒は利用者が選んだモデル保持の仕様であり、viewport のタイミング調整には使わない。
  `projected_viewer_session_open_for` 自体と、detached 述語、viewport の生成・退役、context の mount / swap、入力・終了経路は変更しない。
  App 回帰は開閉・mount / park による service の参照・admission / revision と保持 ticket / 画素の同一性の不変を検査する。
- 実装担当の判断: worker へ保持判断を集約して不要な開閉 query を削除する構造的な変更。§2 の 1〜8 の機構・禁止事項には変更を加えない。
- 合意 (2026-12-08): 独立レビュー (GPT-6.1 Sol xhigh) が「全画面の観測をセッション寿命の判断から外し worker の所有境界へ集約する構造的な変更で、固定 60 秒は利用者指定の資源保持の仕様であり detached の競合を隠す時間窓ではない」に同意し ACCEPT。設計担当 (ClaudeCode) も同意する。

### 2026-12-08: AI 着色の共有サービス・取得画面・通常描画の所有 (§1.1020 段 B1+B2)

- 状態: `fbbdf502e..2224062b5` の B1+B2 を実装担当がソース監査した記録。
  監査開始時の HEAD は `2224062b5d8e00171eeb3cc20004e9d35c96de3f`。以下の行参照はこのコミットを指す。
  正本は [AI 着色計画](ai-colorize-1020-plan.md) §4.4・§6.3〜6.5・§7.3・§14。
  §2 を読み、対象差分とその所有者・兄弟経路を確認した。独立レビューの判定・設計担当の合意を代筆する記録ではない。
  この監査では cargo・テスト・製品 exe・GPU・ネットワークを実行せず、git の変更操作もしていない。
- 触れた範囲 (変更した箇所と、根拠として読んだ既存経路を区別する):
  1. **共有サービスと wanted** — `src/app.rs:20127` の `sana_colorize_addon`・`sana_colorize_setup`・
     `sana_colorize` と constructor の初期化、`src/app/sana_colorize.rs` の `SanaColorizeApp`・
     `derive_admission` (`:200`)・`reconcile_sana_colorize_service` (`:268`) を追加した。
     サービスは App 共通の 1 個で、mount ごとに作り直さず bundle に入れない。
     wanted は既存 `projected_viewer_session_open_for(SourceSwapOwnership::MountedContext)` (`src/app.rs:25552`) と
     `sana_colorize_parked_fullscreen_open` (`src/app/viewer_context_registry.rs:6214`) の論理和。
     後者は `Slot::AtRest` の既存 bundle を `ContextRef::at_rest` (`:3218`)・`ContextRef::fullscreen_idx` (`:3231`)
     で読むだけで、`Slot::Retiring` は数えない。AtRest を mount・更新・取消せず、新しい表示処理を起動しない。
     `SanaColorizeService::set_sessions_wanted` (`src/ai/sana_colorize/service.rs:422`) へ導出値が変わったときだけ伝える。
     `sessions_wanted: Option<bool>` は共有推論セッションの通知済み値で、detached の生存状態の第二の所有者ではない。
  2. **parked の前提として読んだ経路 (無変更)** — `ViewerContextBundle` (`src/app/viewer_context_registry.rs:2315`) の
     `fullscreen_idx`、`build_viewer_context` (`:6644`)、`with_viewer_context_state` (`:6590`)、
     `with_window_viewer_context` / `with_window_viewer_context_state` (`:6622` 付近)、
     `ContextAsyncOwner::terminate_on_park` (`:3059`)、`App::update_active_viewer_context` (`src/app.rs:74177`)、
     `poll_book_composition_service` (`src/app/book_composition_runtime.rs:742`) を確認した。
     Building の descriptor open が `fs_nav_after_pdf_enumerate` を持ち `fullscreen_idx == None` のまま Commit / AtRest となる
     既存経路はあるが、AtRest で新たに open を始める経路ではない。次の active pass は既存の mount 後に進む。
     wanted はこの遅延意図を独自に数えず、指定どおり AtRest の `fullscreen_idx().is_some()` だけを読む。
     `active_detached_context_is_at_rest` による active pass の条件、gamepad 配送前の mount と close-owner 取得も変えない。
  3. **受付時の viewport と完了通知** — `ai_colorize_stage` / `bind_ai_colorize_wake`
     (`src/app/sana_colorize.rs:324`・`:363`) は `page_turn_destination().viewport` を受付時に Waker に固定する。
     既存 `final_prepare_wake` (`src/app/final_prepare.rs:241`) と同じ導出で、
     `page_turn_destination` (`src/app/viewer_context_registry.rs:13066`) 本体は無変更。
     同 helper が読む `detached_viewer_window_id`・`viewer_chrome_surface`・`fullscreen_viewport_id`・
     `projected_viewer_context_id` の MainEmbedded=ROOT / Fullscreen / Detached(window_id) の区別を維持する。
     `TicketSlot::publish_terminal` / `wake` / `complete` (`src/ai/sana_colorize/service.rs:106`・`:122`・`:128`) は
     subscriber が保持した宛先へ通知し、worker の現在の viewport や mount 中の別 context へ付け替えない。
     `spawn_final_effect_job` (`src/app.rs:97632`)、`spawn_prepared_final_job` (`src/app/final_prepare.rs:859`)、
     `spawn_prepared_edit_job` (`src/app/prepared_edit.rs:1493`) が計画へ wake を結び付ける。
     viewport の生成・Focus・raise・再生成ではなく、既存 producer の完了配送への参加である。
  4. **仕上げの producer と採用** — `prefetch_retained_paged_composites` / `prefetch_final_effects`
     (`src/app.rs:90465`・`:90586`)、`prefetch_next_final_unit` / `prefetch_previous_final_unit`
     (`src/app/final_prepare.rs:458`・`:779`)、`ensure_final_composite_texture_impl` (`src/app.rs:97943`) から
     `reconcile_ai_colorize_finishes` / `reconcile_ai_colorize_previous_finishes` /
     `reconcile_ai_colorize_finishes_for_role` (`src/app/sana_colorize.rs:567`・`:576`・`:585`) を呼ぶ。
     producer 境界だけで当該 context の Pending と終端 ticket を照合し、既存 final-effect owner に仕上げを置く。
     `FinishTag` / `ai_colorize_finish_matches` は同じ entry の base の `Arc::ptr_eq` で採用先を確定する。
     `collect_final_prepare_results` / `adopt_final_prepare_results` / `poll_final_effects`
     (`src/app.rs:96974`・`:97053`・`:96967`) は結果を運び、別 Pending・別 context に採用しない。
     `finish_started_frame` は既存投機処理と同じ ROOT 出力フレームの予算で、そのフレームを使い切った場合には
     `request_repaint_of(page_turn_destination().viewport)` を追加している。「追加 repaint なし」とはしない。
     これは予算で見送った仕事の次回配送で、detached の競合を再描画で隠す仕組みではない。
     Next の current-presented 条件、Previous 専用 producer、既存 admission・容量判定を使い、parked 観測・receipt から起動しない。
  5. **取得画面の owner と detached 述語への接続** — `SanaSetup` / `Dialog { owner, phase }` と
     `modal_open` / `dialog_owner_context` / `modal_owner_context` (`src/ui_dialogs/sana_colorize_addon.rs:32`・`:42`・`:54`・`:57`)
     が導入操作を所有する。`request_sana_colorize_setup` (`:95`) は呼出元 owner を 1 回だけ保持し、
     `depth_modal_entry_waiting_for_transition` (`src/app/depth_dialog.rs:111`) の既存の切替受付を読む。
     同 helper の `active_detached_transition_outstanding` (`src/app.rs:69941`) の判定本体は無変更。
     `sana_colorize_dialog_in_mounted_viewer` / `sana_colorize_dialog_on_main` /
     `sana_colorize_independent_modal_owner` (`src/app/depth_dialog.rs:73`・`:76`・`:80`) を追加し、
     `depth_independent_modal_owned_by` (`:101`) に Sana の owner を加えた。この独立 modal 所有判定は意図的に拡張している。
     これを読む既存 `accept_active_detached_window_close` (`src/app/viewport_retirement.rs:32`) の close 受付は
     同じ window の context を mount して所有を確認する。`accept_viewport_close_request` (`:88`) の retirement 配送も無変更。
     Sana の確認画面がその owner の close を止める機能登録で、独自の close 保留・再生成・retirement 状態は足さない。
     既存 `viewer_context_live` / `depth_dialog_owner_surface` / `depth_dialog_in_mounted_viewer` (`:13`・`:26`・`:40`) と、
     それらが読む `active_viewer_context_id`・`detached_active_window_alive_wanted` (`src/app.rs:69928`) は無変更。
     owner が生存する独立 viewer ならその viewer、その他は既存規則で Main へ導く。新しい症状別 fallback ではない。
     `modal_dialog_block_reason_filtered` (`src/app.rs:25305`) へ `ai_colorize_model_setup` を追加した。
     `any_modal_dialog_open_for_fullscreen_keys` (`:25499`) と `handle_fs_navigation_with_operation`
     (`src/ui_fullscreen.rs:48534`) / `handle_fs_navigation_with_list_order_operation` の既存 modal 判定・入力経路の実装は変えず、
     登録した modal として効く。`fullscreen_root_input_for_frame` (`src/ui_fullscreen.rs:36069`) の root 入力配送も無変更。
     `common_modal_dialog_open` が読む `modal_dialog_block_reason_filtered` には Sana / MangaJaNai とも登録済み。
     今回の追補では `document_open_modal_admission_blocked` (`src/app.rs`) に
     `sana_colorize_independent_modal_owner().is_some()` を、既存の depth / MangaJaNai と同じ形で追加する。
     これにより独立 viewer 所有の Sana 確認画面も既存の document-open / passive activation 受付を止める。
     Main の modal 登録と独立 owner の modal 全段階、Running / Done / Cancelled / Error および close 後の解除を
     headless 回帰で検査する。新しい modal 状態や独自の入力配送・close 保留は作らない。
  6. **取得画面を描く場所・入口・後始末** — `draw_adjustment_panel` / `draw_colorize_settings`
     (`src/ui_adjustment_panel.rs:17159`・`:10120`) は不変 availability を `draw_method` / `draw_controls` /
     `select_ai_method` (`src/ui_sana_colorize.rs:22`・`:67`・`:6`) に渡し、未導入なら設定を書かず setup 要求だけ返す。
     `draw_adjustment_panel` は `Some(edit_request_owner_context())`、環境設定の
     `page_sana_colorize_addon` (`src/ui_dialogs/preferences/pages.rs:8542`) →
     `process_sana_colorize_preferences_requests` (`src/ui_dialogs/sana_colorize_addon.rs:160`) は `None` (Main) を渡す。
     `show_preferences_dialog` (`src/ui_dialogs/preferences.rs:3712`) の `refresh_sana_colorize_preferences`・要求処理と
     `PreferencesState` の行を追加した。
     `update_frame` (`src/app.rs:107541`、Sana 呼出 `:108185`) は Main が blocked でなく fullscreen が無いときだけ Main 向けに描き、
     `render_fullscreen_viewport_with_outcome` (`src/ui_fullscreen.rs:29395`、Sana 呼出 `:32231`) は mounted viewer 向けに描く。
     両方が同じ owner-surface helper を使う。viewport の生成・root 入力の配送・window_id の導出は変えない。
     `eframe::App::ui` (`src/app.rs:109494`) に `poll_sana_colorize_setup` と service reconcile を登録した。
     `show_sana_colorize_setup` / `poll_sana_colorize_setup` / `sana_colorize_setup_event` (`src/ui_dialogs/sana_colorize_addon.rs:298`・`:200`・`:283`)
     と `SanaSetup::close` / `Drop` (`:67`・`:78`) が段階と取消を所有する。Checking / Index / Confirm / ReaddConfirm /
     RemoveConfirm は modal、Running / Done / Cancelled / Error は非 modal。close は index を取消して owner を捨て、
     画面の Close は addon の取消も要求する。完了は通知だけで最初の選択を再実行しない。
     `draw_dialog` (`:343`)・`draw_preferences` (`:417`) は値だけの描画で、独自 viewport を作らない。
     polling 中の 100ms `request_repaint_after` と worker 完了 repaint は追加しているが、取得進捗の配送であり、
     detached の順序判定・待機 grace・retry には使わない。
  7. **entry の snapshot と bundle** — `EntryAiColorize` / `EntryAiColorizeSnapshot` / `snapshot` と相互変換
     (`src/app/sana_colorize.rs`) は ticket・base・計測値と UI 側の描画事実を運ぶ。
     `prepared_edit_input` / `execute` / `adopt_prepared_edit` (`src/app/prepared_edit.rs:1146`・`:267`・`:585`) は
     Completed 入力に不変 snapshot を渡して戻し、UI の Cell を worker で共有しない。新しい App pending は持たない。
     `ViewerContextBundle` の `final_composite_cache`・`final_effect_pending`・`continuous_page_transitions`・`fs_holdover_tex`
     (`src/app/viewer_context_registry.rs:2705`・`:2706`・`:2589`・`:2636`) は既存のまま。
     `empty` (`:3761`)・`swap_viewer_context_bundle` (`:4194`)・その分解 / swap 一覧・
     `cancel_all_context_work` (`:3633`)・`Drop for ViewerContextBundle` (`:3703`) の製品コードは無変更。
     ticket・fade・保持の由来は各 cache entry / holdover に入り、同じ既存 bundle と移譲・退役する。
     registry 差分は前記の read-only wanted helper と既存テスト fixture の新項目だけで、共有サービスを swap しない。
  8. **last_drawn・描画先フレーム・fade** — `paint_ai_colorize_normal_overlay` / `ai_colorize_paint_still_displays` /
     `take_ai_colorize_fade` / `clean_ai_colorize_fades` (`src/app/sana_colorize/fade.rs:48`・`:161`・`:192`・`:242`) を追加した。
     Pending の `last_drawn` は実際に描いた painter の `(ViewportId, cumulative_frame_nr_for(viewport))`、
     `last_paint` は transform / clip / Native size / UV / 後段条件と表示帯の事実を持つ。
     ensure・offer・receipt・比較・元表示・holdover・補助描画は通常描画の証拠を書かない。
     採用時は `page_turn_destination().viewport` とその viewport 自身の累積フレームを比較し、ROOT のフレームで代用しない。
     同じ表示帯にある実描画の当該フレームまたは直前フレームだけを使う。これは描画事実の有効範囲で、離散入力や detached
     lifetime を ms の時間窓で推定するものではない。375ms は演出の長さだけで、正しさを待って決める settle 時間ではない。
     entry が旧 texture と Native output の強参照を所有し、条件が変われば fade を終了、poll 時の cleanup で解放する。
     fade 中は描画先への repaint を追加している。アニメーション配送であり、host-lost / activation の回避 repaint ではない。
  9. **通常描画と paint owner** — `draw_fs_image_with_initial_placement` / `submit_fs_spread_prepared` /
     `draw_fs_spread_page` (`src/ui_fullscreen.rs:49841`・`:56092`・`:57847`) から通常の画像直後だけ hook を呼ぶ。
     `submit_paged_display_unit` / `submit_paged_display_unit_with_flat_crop` / `submit_paged_display_unit_at_crop_phase` /
     `paint_flat_page_at_crop_phase` (§1.1049 で削除。呼び出しは `_then` に統一) / `paint_flat_page_at_crop_phase_then`
     (`src/ui_fullscreen/page_turn.rs:2888`・`:2903`・`:2950`・`:3658`・`:3667`) に通常描画の引数と after-image hook を加えた。
     無効 / ineligible / flat 分岐でも画像→fade→crop/UI の順で、補助・captured・curl から通常描画の事実を作らない。
     `draw_fs_continuous_reading_with_outcome` (`src/ui_fullscreen.rs:53516`) も既存のページ描画を使う。
     `FsLanczosCache::take_ai_colorize_output` (`src/gpu_lanczos.rs:2670`) は page / source / Native output が一致する既存 allocation を
     cache から移譲する。`retain_owner_for_fullscreen_paint_batch` (`:150`) の既存描画バッチ所有へ強参照を渡し、
     cache 退去後も提出済み paint が使う allocation を保持する。描画先 viewport や入力経路の別 owner は作らない。
  10. **旧カラー・代役・周辺 consumer** — `new_material_supersedes_held` / `material_ai_colorize_applied` /
      `final_material_supersedes_held` / `release_continuous_transition_for_final` / `select_continuous_processed_material` /
      `passthrough_ai_colorize_result` / `same_ai_colorize_result` (`src/app/sana_colorize/materials.rs:5` 以降)
      は素材の状態・画素 identity を一か所で扱う。
      `set_continuous_page_transition` / `observe_continuous_page_processed_texture` /
      `capture_final_effect_source_reload_holdover` (`src/app.rs:93845`・`:93889`・`:93915`) と
      `capture_fs_display_unit_page` / `final_effect_source_reload_holdover_for_draw` / `fs_fit_payload_for_idx`
      (`src/ui_fullscreen.rs:13694`・`:13758`・`:34507`) に既存の旧素材を維持 / 解放する共通述語を接続した。
      Pending の白黒で既存カラーを上書きしないという素材採用の意味で、detached 生存 guard や blanket reset ではない。
      `ensure_passthrough_rendition_inner` / `cached_passthrough_material` (`src/app.rs:104191`・`:104446`) は解決済み結果だけを使い、
      `resolve_pano_source` / `ensure_pano_upload` (`:103150`・`:103652`)・`try_paint_panorama` (`src/ui_fullscreen.rs:54614`) は
      画素 Arc の identity も照合する。既存 context の素材 owner だけを変え、window identity は変えない。
      `exact_complete_final_composite_pixels_entry` / `ai_colorize_pixels_pending` / `ensure_final_composite_input`
      (`src/app.rs:98305`・`:98314`・`:98241`)、`resident_final_prepare_material` (`src/app/final_prepare.rs:150`)、
      `resident_depth_prepare_material` / `depth_current_settled` / `advance_depth_next` (`src/app/depth_view.rs:828`・`:853`・`:1550`)、
      `depth_page_progress` / `depth_comic_bake_pending` (`src/app/depth_progress.rs:10`・`:155`)、
      `resolve_fs_processed_payload_and_depth` / `prepare_capture_pixel_job_with_output_crop_state` / `draw_fs_ai_status`
      (`src/ui_fullscreen.rs:14080`・`:62155`・`:60258`) は画素消費の終端待ちと表示の完成を区別する。
      同じ素材の型付き状態で待つもので、sleep・retry・viewport 再生成で成立させない。
      段 B 全体の指摘への修正として、`detached_continuous_frozen_pages_for_snapshot` (`src/ui_fullscreen.rs:24212` 付近) の
      非 analysis の素材選択も `select_continuous_processed_material` へ接続する。凍結は
      `pause_viewer_context_for_handoff` (`src/app.rs:70115` の snapshot 構築 → `:70117` の pause) で park より先に行い、
      snapshot 内の `detached_frozen_pages_for_snapshot` (`src/app.rs:74817`) は保持中の旧カラーを同じ述語で選べる。
      paged は既存 `CapturedPagedDisplayUnit` の live で捕捉した資源を使うため、素材の選び直しは加えない。
      park の寿命は無変更で、`pause_mounted_background_work_keep_current_frame` は既存どおり `fs_holdover_tex` と
      `continuous_page_transitions` を捨てる。保持中に切り替えて仕上げの前に戻ったページは白黒 → フェードとなる。
      park をまたぐ専用の保持は作らず、凍結中の park の意味も変えない (2026-12-08 設計担当判断、段 B レビュー P1)。
      毎フレームの `ai_colorize_display_pending` と、同じ全件の鍵計算をしていた保持の照合・代役の結果選択・通常 paint の entry 選択は、
      `ai_colorize_entry_candidates` に共有する既存 promotion と同形の候補鍵 lookup へ接続する。非対象なら鍵の hash 前に返し、
      対象なら hash は 1 回、bg 候補の直接 lookup と entry 自身の source size の照合だけを行う。
      汎用 exact helper、画素の消費・入力ロード抑止の呼出しは変えず、context の状態や寿命・admission の条件も足さない。
  11. **全 context の VRAM 会計** — `ViewerTextureCaches::add_fullscreen_textures` (`src/app/vram_accounting.rs:141`) に
      entry の fade が持つ managed texture と Native scaled output を加えた。
      既存 `App::viewer_texture_caches` / `App::add_fullscreen_textures` / `add_other_viewer_textures` /
      `vram_accounting_snapshot` (`:400`・`:427`・`:354`・`:479`) と
      `ContextRef::texture_caches` / `with_viewer_context_ref` (`src/app/viewer_context_registry.rs:3280`・`:6438`) の経路は無変更。
      mounted と AtRest の同じ cache view を read-only で数え、TextureId の既存重複排除を使う。
      兄弟 context を mount・evict・取消せず、fade の強参照と提出済み paint の所有に会計を合わせる変更である。
  12. **今回のレビュー指摘に対する追補 (上記固定コミット後の作業ツリー、実行未確認)** —
      前回追補の `viewport_registration(id).is_some()` による存在確認の正当化は撤回し、
      `paint_ai_colorize_normal_overlay` / `take_ai_colorize_fade` (`src/app/sana_colorize/fade.rs`) の両確認を撤去する。
      根因は `83a03c012` / `2224062b5` の `take_ai_colorize_fade` が、実描画の viewport と現在の宛先を比較する前に
      現在宛先の frame を読んでいた順序にある。旧回帰の wrong-viewport 分岐は ROOT だけを描き、未生成の fullscreen 宛先を
      照会していた。修正は `viewport != page_turn_destination().viewport` を先に返し、一致した実描画先の frame だけを読む。
      描画先の登録を新しく作ったり、未知の宛先に frame=0 を与えたりはしない。
      `last_drawn` / `last_paint` と `AiColorizeFade` は `FinalCompositeEntry` (`src/app.rs:12556`) が所有する。
      以下の open / switch / park / close / cancel / recreate の既存境界を追い、同じ宛先の有効な描画事実を残したまま
      登録だけが失われる通常経路は確認できなかった。close 側の消去漏れも確認できず、新たな消去処理は足さない。

      | 経路と確認箇所 (今回監査時の行) | 描画事実・fade・viewport の寿命 |
      | --- | --- |
      | 通常描画: `src/app/sana_colorize/fade.rs::paint_ai_colorize_normal_overlay`、`src/ui_fullscreen.rs:32359`・`:32370` | ROOT または実際の child viewport callback 内だけで描画事実を記録する。ensure / offer / receipt は作らない。 |
      | mount / switch: `src/app/viewer_context_registry.rs:4194`・`:4868`、`src/app/depth_view.rs:1076` | cache 全体を既存 bundle と swap する。presentation 変更は素材を保持するが、旧描画先と新宛先が異なれば frame を読む前に拒否する。 |
      | park / activation: `src/app/viewer_context_registry.rs:4109`、`src/app.rs:70103`・`:70161`・`:72160`、`src/ui_fullscreen.rs:26106`・`:26230` | park は cache を保持し、同じ window ID の viewport を passive renderer へ移譲する。`fs_holdover_tex` と連結読みの transition は park で既存どおり捨てる (旧カラーの保持は mount 中だけ)。passive は非表示時も各 ROOT pass で deferred viewport を登録し、activation は既存 context を mount する。 |
      | 通常 close / main 復帰: `src/app.rs:88582`・`:88633`・`:89238`・`:89254`、`clear_all_final_pipeline_caches_for_session_close` (`:92675`) | context 所有の final cache を全削除して描画事実と fade を捨て、Native cache も消す。兄弟 context の資源には作用しない。 |
      | detached close / Retiring / drop: `src/app.rs:70332`、`src/app/viewer_context_registry.rs:6992`・`:6917`・`:1338`・`:5931`・`:3703` | 所有 context の close を完遂してから Retiring を withdraw / drop する。bundle の field drop が残る entry と managed texture / Native Arc を解放する。viewport の terminal retirement (`src/app.rs:4185`) は既存 owner のまま。 |
      | 初期 open の cancel: `src/app.rs:69687` | Preparing の lease に属する producer を取り消して Closing にする。通常 content の初描画前なので有効な `last_drawn` はまだ無い。 |
      | recreate / embedded 復帰: `src/ui_fullscreen.rs:34984`・`:35033`・`:32359`・`:34948`、`src/app.rs:75991` | fullscreen の再生成は generation を進める。window ID が同じ detached の再生成は同じ pass に再 show する。embedded 復帰は先に ROOT へ描いてから旧 viewport を隠す。host-lost は HWND を捨てるだけで再生成しない。 |
      | egui GC / 資源会計: `vendor/egui/src/context.rs:3550`、`src/app/vram_accounting.rs:167`・`:354` | 子 viewport は親 pass で未使用なら GC されるが、通常の passive 登録は続く。fade の managed texture と Native output は所有中の context の会計に入り、cache clear / bundle drop でその強参照がなくなる。 |

      ROOT の実描画後に未生成の fullscreen 宛先へ切り替える回帰は、描画先不一致によって frame query 前に拒否する。
      一方、描画事実を手で未登録 ID に書き換えたり、担当 renderer を省いて同一 ID を GC させたりする人工回帰は撤回する。
      このように製品の寿命を飛ばした状態を、存在確認を残す根拠にはしない。
      `promote_ai_colorize_for_display_at` / `ai_colorize_completion_events_at` / `ai_colorize_display_unit_pages` /
      `reconcile_ai_colorize_finishes_for_role` (`src/app/sana_colorize.rs`) は現在表示 unit を基準に計時し、
      unit から外れた entry の `display_requested_at` の Cell 値を捨てる。戻ったらその表示要求から新しく計時する。
      これは計測値の寿命を実際の表示要求に合わせる処理で、ticket / pixels の reset・cancel や finish の受付条件にはしない。
      当該 mounted context だけを処理し、parked context の計時・ticket・cache は触らない。
- 変えないもの: detached の HWND 同定、rect 捕捉、host_lost / recreate、viewport の生成・退役・Focus・F12・park / resume、
  placement の保存・同期、root / gamepad / キー / pointer の配送、context の mount / swap / close の所有者。
  前記の「modal 所有への登録」「wanted の AtRest 読取り」「通常画像の after-image 描画・宛先への通知」は追加 / 変更した範囲であり、
  それらまで「viewport / detached に一切触れていない」とは表現しない。
- 実装担当の判断: 窓の症状に応じて条件を増やす変更ではなく、共有推論と viewer 固有素材の所有を分け、
  要求時の宛先・採用元 base・実描画の事実をその所有境界で運ぶ構造的追加と判断する。§2 の各規則との関係は次のとおり。
  (1) `find_visible_thread_window_matching_rect*` に条件・閾値・再試行を足さない。
  (2) geometry から host_lost / viewport 再生成を起動しない。
  (3) App へ新しい detached 用 bool / Option は足さない。共有機能 owner 3 個、Sana 内の共有セッション通知値とフレーム予算、
  entry 内の ticket / fade / snapshot はそれぞれ機能・素材の所有で、detached lifecycle の重複表現ではない。
  (4) placement の保存先・同期先・既定サイズ拒否を追加しない。
  (5) service / ticket / base / destination / 実描画フレームを直接照合し、debounce / grace / settle / 物理キー level proxy は足さない。
  375ms の演出と 100ms の取得進捗更新は前述の用途だけで、競合を吸収する時間窓ではない。
  (6) 実機で新症状を観測していないので、実機症状に対する推測パッチは行わない。
  (7) AI 着色計画の B1+B2 の機能登録・素材所有・消費側に範囲を限り、detached リワークの機構をついでに修理しない。
  (8) 既存 detached テストを削除・弱体化しない。対象差分の既存 fixture には新項目の初期値を補うだけで、assertion の撤去はない。
  素材 identity / owner / 実描画条件の検証は追加しているが、誤採用を作る境界で必要な不変条件であり、
  窓の症状を guard・delay・retry・追加 repaint・reset・silent fallback で隠す条件ではない。
- 回帰 (追加・更新ソースを確認、成功の記録ではない):
  `ai_colorize_wanted_keeps_other_at_rest_fullscreen_after_one_viewer_closes` と
  `ai_colorize_observation_preserves_parked_sibling_ticket_pixels_and_cache` (`src/app/sana_colorize/metrics_tests.rs:142`・`:179`) は
  wanted と兄弟の ticket / pixels / cache の不変を検査する。
  `ai_colorize_fade_uses_destination_viewport_frames_and_rejects_other_viewport_paint`、
  `ai_colorize_fade_take_and_cleanup_do_not_mutate_parked_sibling`、
  `ai_colorize_pending_actual_single_and_spread_draw_record_normal_paint`、
  `ai_colorize_fade_vram_counts_old_managed_and_native_allocations_until_cleanup`
  (`src/app/sana_colorize/fade/tests.rs:240`・`:422`・`:465`・`:372`) は viewport のフレーム・実描画・兄弟・所有資源を検査する。
  `ai_colorize_finish_adoption_fades_only_the_page_actually_drawn_and_still_displayed` と
  `ai_colorize_changed_base_rejects_old_ready_without_gpu_publication` (`src/app/sana_colorize/tests.rs:321`・`:367`) は採用境界を検査する。
  `ai_colorize_setup_request_opens_without_mutating_saved_colorize`、`ai_colorize_setup_completion_does_not_select_method`、
  `ai_colorize_setup_running_and_terminal_phases_are_nonmodal`、`ai_colorize_setup_close_cancels_only_index_request`
  (`src/ui_dialogs/sana_colorize_addon.rs:622`・`:649`・`:670`・`:691`) は選択と導入操作・後始末の分離を検査する。
  `ai_colorize_download_small_viewport_actions_are_visible_and_clickable` (`:504`) は小画面 100% / 200% の操作行を検査する。
  snapshot fixture は `ai_colorize_panel_light` / `ai_colorize_panel_dark` / `ai_colorize_unavailable_dark`
  (`src/ui_adjustment_panel.rs:10471`) と `ai_colorize_download_small_light` / `ai_colorize_preferences_dark`
  (`src/ui_dialogs/sana_colorize_addon.rs:568`) の 5 枚。PNG の生成・目視・比較は共有 runner に残る。
  `src/app/tests.rs` の既存 `final_ai_results_deferred_until_detached_context_is_mounted` と registry の既存回帰も保持した。
  今回追補の fixture は製品と同じ `show_viewport_immediate` と headless renderer の登録を使う形へ変更した。
  人工的な未登録 / GC 状態を使う旧 `ai_colorize_fade_missing_or_retired_destination_never_queries_its_frame` は撤回し、
  `ai_colorize_fade_checks_destination_before_reading_its_frame` (`src/app/sana_colorize/fade/tests.rs`) に置換する。
  ROOT を実描画してから未生成の fullscreen 宛先へ切り替え、描画先の不一致だけで frame query 前に拒否することを検査する。
  同ファイルの `ai_colorize_fade_accepts_current_and_previous_destination_frame` は同じ宛先の当該 / 直前 frame を採用することを検査する。
  `ai_colorize_fade_context_close_releases_owned_resources_without_changing_sibling` は通常 close と context retire の双方で、
  所有 entry の描画事実・fade・旧 texture・Native 強参照・VRAM が解放され、兄弟の描画事実・cache・資源は変わらないことを
  texture metadata・Native 弱参照・会計と照合する。新たな close-side の製品コード変更を正当化するテストではなく、既存の所有寿命の回帰である。
  `src/ui_dialogs/sana_colorize_addon.rs` の追補は Main の common modal 登録と独立 owner の全 modal phase、
  Running / Done / Cancelled / Error と close 後の document-open 受付の解除を検査する。
  `ai_colorize_display_wait_is_discarded_when_finishing_after_leaving_page` /
  `ai_colorize_display_wait_restarts_at_return_to_display_unit` (`src/app/sana_colorize/tests.rs`) は離脱・再表示の計時を検査する。
  `ai_colorize_parked_ready_ticket_survives_lru_eviction_and_finishes_on_remount` (同ファイル) は実際の mount / park 後に
  ticket を Ready にし、共有メモリ LRU の 64 件を押し出してから resume の producer / adoption を通す。
  退避した A の結果採用と、兄弟 B の cache の画素 Arc / texture が変わらないことを検査する。これらもすべて未実行。
  自動検証・viewer_context_audit・実機の結果はこの記録では主張せず、設計担当の runner と独立レビューへ引き継ぐ。
- 合意: 設計担当 ClaudeCode と独立レビュー (GPT-6.1 Sol / xhigh、実装担当とは別の会話) の双方が、上の 1〜12 と段 B レビュー後の追補
  (凍結画像の素材選択、viewer_context_audit の許可リスト) について、症状パッチではなく構造的な修正であることに合意した。
  - 設計担当 (12 か所とも `fbbdf502e..3de4f05fd` の差分と該当コードを読んで判断した。いずれも guard・delay・retry・症状を隠す
    追加 repaint・一括 reset・silent fallback・App の detached 用 bool/Option ではない):
    1. wanted は `Slot::AtRest` の `fullscreen_idx` を読むだけで Retiring を数えず、サービスへは値の変化時だけ伝える。共有推論の要否を
       既存の context 状態から導く構造で、detached の生存を別に持たない。
    2. registry の製品コードの差分は読み取り専用の `sana_colorize_parked_fullscreen_open` だけ (他は既存テストの fixture の項目)。
       app.rs の変更 54 関数に mount・park・activation・`terminate_on_park`・`update_active_viewer_context` は無い。
    3. `bind_ai_colorize_wake` は既存 `final_prepare_wake` と同じ `page_turn_destination().viewport` を受付時に固定し、
       完了は service がその宛先だけへ `request_repaint_of` する。完了配送への参加で、宛先の付け替えや再生成はしない。
    4. 仕上げは producer 境界で既存の final-effect owner に置き、`FinishTag` の base `Arc::ptr_eq` で採用先を確定する。
       予算で見送ったときの repaint は見送った仕事の次回配送で、detached の競合を隠すものではない。
    5. 取得画面の登録 4 か所 (modal 一覧・document-open 受付・独立 modal 所有・Main 描画条件) は MangaJaNai と同じ形で
       既存の判定に owner を足しただけで、判定本体・close 受付・retirement は変えていない。
    6. 描く場所は depth・MangaJaNai と並ぶ既存の mounted viewer 向けの位置で、渡された ctx に描く。取得中の 100ms の再描画は
       depth・MangaJaNai の取得画面と同じ進捗配送で、detached の順序判定には使わない。
    7. snapshot は不変の値の写しで、worker から戻ると同じ context の cache の entry へ戻す。bundle の swap 一覧・取消・`Drop` は無変更。
    8・12. fade は宛先 viewport の比較を frame の照会より先に行い、一致した実描画先の frame だけを読む。存在確認の guard を持たない。
       取り出した旧 entry は直後の新 entry の登録で置き換わり、描画事実・fade・資源は所有 context の cache と一緒に消える。
    9. 白黒の描画事実を書くフックは通常描画の経路にだけ `normal_colorize_paint = true` が渡り、補助の経路は false で何も書かない。
       記録する viewport は実際に描いた painter のもの。Native 出力は cache から取り出して fade が単独で所有し、既存の描画バッチの
       強参照で提出済みの描画まで保つ。
    10. 保持の開始 (`set_continuous_page_transition`) と解放 (`observe_continuous_page_processed_texture`、source reload holdover の
        target ready) が同じ述語 `final_material_supersedes_held` を使い、印 `ai_applied` は既存の保持の型に 1 項目足しただけ。
        凍結画像の素材選択も同じ述語へ接続した。新しい保持の状態は作らない。
    11. VRAM 会計は既存の context ごとの cache を数えるループの中で、その entry の fade の texture と Native 出力を足すだけで、
        走査する範囲と数える context は変えていない。
    park で保持が消える件は、park の意味を変えない割り切りとして §10 の未解決項目へ送った (統括了承)。
  - 段 B 全体の独立レビュー (`759792471`、REVISE): 12 項目すべて「AGREE: structural, not a symptom patch」。例えば
    12:「宛先比較を frame query より先に行う修正であり、存在確認 guard・代替 frame・再生成を追加していません。」
    4:「producer 境界と既存 pending owner を使い、採用元 base を照合し、repaint はフレーム予算後の配送に限定しています。」
    「§11 の『無変更』とする範囲は差分と一致し、記録から漏れた追加の detached／viewport 変更は見つかりません。」
    指摘 (P1 凍結画像の素材選択、P1 park をまたぐ保持、P2 毎フレームの全件走査) は `3de4f05fd` で対応・記録した。
  - 確認レビュー (`3de4f05fd`、ACCEPT、指摘なし):「凍結画像の素材選択 — snapshot の素材採用を既存の共通述語へ揃える変更で、
    park の寿命や viewport 制御を変更していません。」「監査の許可リスト — AtRest を読む既存 query の署名だけを登録し、
    監査条件を包括的に緩めていません。」「前回の12項目の構造判定に変更はありません。」

### 2026-12-10: 動画の反転入場通知をopen情報で配送する (§1.1039)

- 原因と変更の詳細は [左右反転設計 §10.10](display-mirror-1039-plan.md#1010-実装レビュー-r1-への対応)。
  player作成前に発行した通知がnativeへ届かないため、既存の `fs_open_intent_from_grid` を
  `FsGridOpenIntent::{None, Grid, ViewerEntry}` にし、新規入場の事実も同じone-shot ownerへ含める。
  新しいAppのbool/Option・detached専用の通知待ち状態は追加しない。
- registryの退避項目は同じfieldの型だけを置換した。既存の初期化・分解・swap・restore・dropを使い、
  通常open・起動待ち・decoder/host待ちの先でplayer/outputが採用されたとき通知する。
  従来の一覧起点の判定は `is_from_grid()` というbool射影に置き換え、条件・順序・割当・focus・
  mount・viewport生成/退役の規則は維持する。既存のcancel/close/resetは同じownerを空にする。
- これは入場という離散的な事実を、そのopenを所有する既存情報で配送する修正。
  時間窓・追加repaint・リトライ・存在しないplayerへの通知再送ループは追加しない。
  source切替のdecoder数は既存poll内の読み取りを引数化しただけで、同じatomic値・判定・所有gateを使う。
- 終了境界の追補: [左右反転設計 §10.11](display-mirror-1039-plan.md#1011-実装レビュー-r2-への対応)。
  VST要求の `idx` とAppへ戻した入場情報が別々に退役していたため、既存fieldの型を
  `DeferredMediaOpen { idx, open_intent }` にまとめた。bundleは要求全体を退避・復元し、
  通常close、無効要求破棄、items/snapshotの対象削除、context退役で要求とEntryを同時に退役させる。
  通常openとparkedの対象採用は共通のmounted要求退役を通し、同じindexへの再openも旧要求を置換する。
  nativeのdecoder/host待ちは同じcontext IDで所有を判定し、close・discard・source swap・timeout・
  target不一致・remap欠落で既存要求とEntryが一緒に消える。VST/nativeの成功時はloadへ直接intentを渡し、
  Appの未受理Gridスロットへ戻さない。別contextの要求と未受理Gridは保持する。
  起動復元・sidecar・archive/EPUB・folder/collection/media候補解決の待機は入場受理前でEntryを持たない。
  追加のpending field、detached述語、viewport生成/退役条件の変更はない。

### 2026-12-10: 左右反転の表示入力 (§1.1039 段1)

- 正本: [左右反転設計](display-mirror-1039-plan.md) §6。変更はsnapshot入力と捕捉時のmirror_x、
  非アクティブ画像の直接描画の引数、保持transformの再束縛、全contextの動画出力への要求配送、全viewportの再描画要求。
- 共通幾何と既存context投影の所有境界に必須の反転入力を足す構造変更として実装。
  凍結画像は捕捉時の素材・ROI・向きを一組で維持し、操作で通常描画へ戻ると現在の実効値を使う。
  凍結ページの既存uv_rectにはtrim/splitのsource範囲を記録し、直接描画のpaint rectから鏡映軸を求める。
- detached専用の操作状態・時間窓・placement経路・viewport再生成・一括cache破棄は追加しない。
  タイトルと既存のactivation/close/mount判定は変更しない。
- 合意: 設計レビュー (GPT-6.1 Sol / xhigh、r1〜r4、最終 ACCEPT `03a5064ff`) は「共通幾何と既存の context 投影境界を
  拡張する変更は、症状パッチではなく構造変更である」という主張に同意し、設計担当 ClaudeCode も同意 (着手前)。
- 合意 (実装): 独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装担当とは別のセッション `01a25de4-cf30-7803-818b-2b4f4717bd0a`、
  対象 `master...4eacafb63` = 段1 `d7faee99e`・段2 `192f906c1`・r1 対応 `4bfd23ba8`・r2 対応 `4eacafb63`) は r1 REJECT (P1×2・P2×1)、
  r2 REJECT (P1×1)、r3 ACCEPT (指摘なし)。凍結ルールについて r1〜r3 の各回で同意。r3 のレビュー担当の言葉:
  「構造的修正に同意します。detached の変更は既存要求と context の所有境界を整えるもので、§11 の記録範囲内です。」
  r1 では「共有幾何への必須入力、保持値の再束縛、凍結値の保持、context ごとの出力配送は構造変更であり、…症状パッチではありません。」
  設計担当 ClaudeCode も同意する。関連テストは設計担当が共有 runner で実行し、最後の 6,864 件が全件成功。
  本体 lib 全件は統括が v6-trial への取り込み後に実行する (共有の土台の例外による)。
- コレクション直下画像の fresh/resume 共用入口はグリッド意図を持たないため、F12 の新しい窓で開いたときの入場通知は出ない。
  通知の判定から Opening/Resuming を読む新しい依存は §6 の範囲を超えるため足さず、既知の制限とした (設計担当の判断)。

### 2026-12-09: 検索の入力と確定の境界を Ctrl+S / Ctrl+G / Ctrl+T で共用する (§1.1032)

- 設計の正本: [検索の入力・確定・開閉 §12](search-consistency-1032-1033-plan.md) (補足は §12.9、§12.10 の順に優先)。
  対象は検索の編集・実行受付・予約と共通の一覧置換境界。閲覧判定は既存の `tag_view_edit_waits_for_submit()`
  (= `projected_viewer_session_open_for(SourceSwapOwnership::MountedContext)`) を3検索で共用し、定義を変えない。
  viewport の生成・配送・寿命、detached の遷移、context の mount / swap と各検索の結果採用規則は変更しない。
- 設計時のコード追跡 (§12.9): 従来の Ctrl+S は編集による `execute_favsearch` の開始で main の一覧要求・開き直しを退役させ、
  `apply_prepared_favsearch_results` → `start_loading_items` の通常 loader による context 切替で閲覧に影響する。
  linked の静止画は閉じ、独立画像窓の設定対象は park、条件を満たす動画・音声は独立 context へ保持するため、
  「同じ項目が検索結果に残れば保持」とは限らない。Ctrl+G は編集時の reset で同じ退役境界を通り、
  G の結果一覧上の閲覧は空の一覧への採用時に集合から外れて閉じる。初回・物理子からの G の採用は別の既存境界を通るが、今回は変えない。
  開き直し待ちも S の実行開始 / G の reset で退役する。これらはソース上の調査であり、実アプリの観測ではない。
- 構造上の理由: main context の閲覧中 (開き直し待ちを含む) は下書きだけを変え、予約も旧要求の退役も G の結果破棄も行わない。
  一覧を置き換える要求の生成を Enter・一覧からの選択・条件変更などの確定点へ集約する。
  途中の語による結果採用を guard / delay / retry で隠す変更ではない。閲覧が無いときの 300 ms は入力停止を待つ操作仕様であり、
  detached の競合を時間窓で吸収するものではない。予約後の閲覧開始は既存状態の判定で予約を破棄し、閲覧終了だけでは未確定の語を実行しない。
- G は実行受付時の query / filters を run の正本にし、stream・再投影・採用が閲覧中の下書き編集の影響を受けないようにする。
  自動更新は実行済み条件を使って下書きと予約を保ち、手動更新は確定点とする。実際の一覧移動は予約を捨て、
  S の未採用要求も共通の退役境界に含めて子の一覧への遅着を防ぐ。既存の閲覧の保持・終了処理はその境界の後に任せる。
- 合意 (CLAUDE.md の detached リワーク中の規則): 設計レビュー (Codex GPT-6.1 Sol / xhigh、3 回目 ACCEPT) と実装レビュー (別の Sol / xhigh、2 回目 ACCEPT) が
  「途中の語から一覧の置き換えの要求を作らず検索の受付を確定点へ集める構造的修正であり、症状パッチではない」との主張に同意し、
  設計担当 (ClaudeCode Opus 5.5) も同じ判断。述語の定義を変えずに共用する判断にも双方が同意した。F12・複数窓の実機確認は未実施。

### 2026-12-08: 手動送りの末尾から既存の本移動へ渡す (§1.1023)

- 範囲: 手動ページ移動の境界 router と、本移動中の受付を既存状態から読む2述語。
  操作した窓の mount 中 context から既存 `handle_fullscreen_ctrl_nav_context` を呼ぶ。
  detached 固有の述語、viewport の生成・配送・寿命、context の mount / swap は変更しない。
- 実装担当の判断: 既存の文脈移動入口へ境界結果を集約する構造的な機能追加であり、症状パッチではない。
  App に状態を追加せず、探索順・着地・文脈所有は既存の Ctrl+↓ に任せる。
- 設計時の合意は [設計書 §12](boundary-advance-1023-plan.md#12-レビュー記録) の記録を参照。
  実装の独立レビュー (GPT-6.1 Sol / xhigh、2 回、最終 ACCEPT) も「AGREE。既存の mounted context と
  Ctrl+↓ 入口を再利用する構造的追加です。detached 述語、viewport の生成・配送・寿命、mount/swap は
  変更されず、App の bool/Option フィールドも追加されていません。」と合意した (設計担当 ClaudeCode も同意)。
  mounted DetachedPhysical の手動境界から DFS を始めても main の items / fullscreen_idx /
  pending_folder_nav_steps を変えない handler 回帰を追加し、runner で成功した (733cb20d3)。実機確認は未実施。

### 2026-12-11: 巻だけの書庫への着地と準備完了の起床 (§1.1041)

- §1.678 の旧挙動を固定した調査テストを §1.1041 の先頭巻着地へ更新し、独立窓の既知不具合テストの ignore を解除。Ctrl+PageUp/PageDown も同じ consumer で着地する前後の回帰を追加した（今回の製品コード変更・cargo 実行・再レビューはなし）。
- 範囲: 共通 `ZipNavState` の画像あり階層 DFS、全画面再開の selector と既存 IndexOnly
  continuation の待機契約、パス分類・物理履歴 preflight・フォルダ scan の完了通知。
  F12 / mounted 独立 context にも共通処理として効く。detached 固有述語、DetachedReadable の
  候補規則、物理 DFS の優先、viewport 生成・配送・寿命、mount/swap は変更しない。
- 統括から 2026-12-11 の利用者決定として v6.0.0 への実装依頼を受けた範囲。
  2026-12-11 の独立レビュー 1 回目 (Sol xhigh、統括が実行) は **REVISE (P2 2 件)**。
  detached への影響は構造修正と判断された。修正後に再レビューする。
  以前この節に書いた「独立設計レビューと合意」は誤りで、実装担当の自己確認だった。
  新しい detached フラグや待機状態は追加せず、true close は既存の継続取消を使う。
  worker は結果送信成功後に ROOT の回収 owner を起こし、別 context の結果を採用しない。
- 実装時の自己確認で、IndexOnly の一般の再開要求にも全画面待機意図があることを確認し、
  同じ common 所有証明による待機判定へ揃えた。CurrentArchiveBook の追加 scope
  検証は維持。待機中 close と、遅い完了で再表示しない回帰も追加した。
- `9602ecdca` の関連 580 件は 3 件失敗 (統括の実行)。通常 open にも降下した退行と、
  二段テストの描画通知不足を修正した。入口は既存 `ArchiveBookEntry::Activation / Dfs` で区別し、
  降下後の非表示判定も既存 `ArchiveDfsContinue` を使う。修正後の runner・再レビューは未実施。
  今回 cargo・ビルド・実機確認は実行していない。
  詳細・呼び出し元と worker の監査は [境界送りの計画 §1.1041](boundary-advance-1023-plan.md#11041-rar-調査で確認した-2-件の修正2026-12-11) を参照。

### 2026-12-08: §1.999 ROOTのメニュー入力の所有

- 範囲: `MenuWheelInput::input_hook` のROOT判定と、ROOT明示のpopup ID／pointer／pass参照。
  ROOTの場所欄メニュー向けLine入力だけを所有し、他viewportの入力は素通しする。
  Memoryの実装・選択状態や、別ウィンドウの述語・生成・配送・寿命は変更しない。
- 判断理由: 入力の所属をROOTへ明示して別viewportの直前passから独立させる構造的修正であり、症状パッチではない。
  レビュー担当・設計担当ともこの判断に合意済み（統括から受領）。
- 実装・回帰・検証待ちの詳細は [§1.999引き継ぎ文書](breadcrumb-999-handoff.md) を参照。

### 2026-12-07: native 動画の待ちの取り消しを停止に揃える (§1.1010)

- 状態: 実装済み (3a096f61c)。関連 nextest 52 件が成功 (3a096f61c、設計担当が run-heavy で実行)、`cargo check --bin mimageviewer-core --features test-script` も成功。実行時の観測はまだ無い。
- 触れた範囲: `src/video/mod.rs` の終了型・共通分類、attach / published / resize / visibility /
  transition control の待ち、初回・通常 loop の後始末、render wrapper。
  `native_window_pump.rs` の render client の送信結果を Full / PumpTerminated に型付けし、
  pump wrapper の既存結果 match をテスト可能な関数へ抽出した。runtime の処理・失敗記録順序は変えない。
  `native_startup_timeline.rs` は Drop 終端処理のテスト用出力注入、`native_window_host.rs` は
  HWND を作らない `#[cfg(test)]` の opaque transfer constructor のみ。
  新規 `native_output_cancel_tests.rs` に待ち・wrapper・共通後始末の CPU-only 回帰を置く。
- 変えないもの: App / detached の述語、viewport の生成・配送・寿命、placement 判断、§1.1009 の世代付け。
  4つの window 待ちの現世代 Detached 読み捨ても維持する。
  transition control が読んだ非終端 lifecycle は局所 queue を経て従来の main loop drain へ渡す。
- 実装担当の判断: これは症状パッチではなく構造的修正である。待ちと送信の結果を作る境界から
  終了型を揃え、通常停止の所有者が後始末する。文字列判定・個別 guard・delay・retry・silent fallback は追加しない。
  loop drain の Shutdown / 現世代 Detached は正常停止の意味を維持して共通末尾へ揃える。
  candidate と局所 old presenter は既存 Drop、current は共通末尾で明示 detach。
- 回帰: `native_output_cancel_attach_wait_terminals`、
  `native_output_cancel_published_wait_terminals_with_timeline`、
  `native_output_cancel_published_wait_terminals_without_timeline`、
  `native_output_cancel_resize_wait_terminals`、`native_output_cancel_visibility_wait_terminals`、
  `native_output_cancel_transition_control_wait_terminals`、
  `native_output_cancel_classifier_checks_cancel_before_receiving`、
  `native_output_cancel_loop_wait_stop_uses_normal_cleanup`、
  `native_output_cancel_before_attach_uses_initial_cleanup`、
  `native_output_cancel_wrapper_reports_only_failure_or_panic`、
  `native_output_cancel_timeline_drop_terminal_keeps_reason_and_timeout`、
  `native_output_cancel_control_send_distinguishes_full_and_terminated`、
  `native_output_cancel_initial_commit_after_pump_exit_stops`、
  `native_output_cancel_candidate_ready_after_pump_exit_uses_stop_cleanup`、
  `native_output_cancel_abnormal_pump_records_fault_before_channels_disconnect`。
  既存の公開前取消と本当の pump Fault の回帰も実際の待ちを通す形へ強化して保持。
- 合意: 「これは症状パッチではなく構造的修正である」に、設計担当 (ClaudeCode Opus、指示書・追補 1 と検収) と独立レビュー (GPT-6.1 Sol / xhigh、実装者とは別の会話 `01a24edf-c072-7ad3-92ab-c74a6f1a01b2`) の双方が合意した。レビューの言葉: 「待ち・送信の結果を作る境界で停止と失敗を型付けし、既存の所有者へ後始末を集約する構造的修正です。症状を抑える guard・遅延・再試行・握りつぶしによる修正ではありません。」 判定 ACCEPT。

### 2026-12-06: 上部情報バーの名前表示 3 択 (§1.1006)

- 触れた範囲: [設計 r2](top-bar-name-display-1006-plan.md) §3。`top_bar_location_text` で item と論理 source から
  full / short を作り、`FsFrameState`・`FsTopBarPageInfo` で運ぶ。描画先選択時の既存 `ViewerChromeSurface` を読み、
  pass のローカル値を上部バーへ渡す。passive 静止画の snapshot に full を加え、3 builder・Clone・deferred view を経て hover に使う。
- 変えないもの: detached の述語・viewport の生成 / 配送 / 寿命・placement・装飾の変更手順。
  App・bundle・context に bool / Option / pending を追加しない。passive の名前と寸法の表示、native 動画 HUD・音楽 chrome・OS タイトル、
  lock・自動表示・touch latch は維持する。読込中のラベルは full のまま。
- 回帰: `top_bar_name_policy_covers_all_modes_and_surfaces`、`top_bar_name_active_detached_and_main_resolve_own_surface`、
  `top_bar_name_f11_keeps_pass_selection_until_next_pass_in_both_directions`、`top_bar_name_passive_bar_keeps_short_and_hover_full_with_dimensions`、
  `top_bar_name_passive_snapshot_clone_and_deferred_keep_both_names`、`top_bar_name_single_and_spread_draw_short_and_hover_full_with_info`、
  `top_bar_name_hover_stays_left_of_buttons_at_narrow_widths`、`top_bar_name_frame_partner_and_loading_keep_full_and_short`。
- 合意: 「これは症状パッチではなく構造的修正である」に、設計担当 (ClaudeCode Opus、設計 r2 と実装の検収) と独立レビュー (GPT-6.1 Sol / xhigh、設計 r1・r2 と実装 r1・r2、2026-12-07 の実装 r2 で ACCEPT) の双方が合意した。detached の状態・寿命・遷移処理を増やさず、既存の `ViewerChromeSurface` (タイトルバーの有無の唯一の持ち主) の投影を pass の開始で読むだけ、という判断。

### 2026-12-07: PDF/EPUB descriptorのFile証拠を読み込み受付へ渡す (§1.418)

- 原因: PdfFile/PdfPageに由来する `ViewerContextDescriptor::Pdf` が、低位読み込みで種類不明へ戻っていた。
  EPUBは方向追従OFF/ONともClassifyingとなり、初回構築のAbortまたは再開の終了に入る。
  これは未知PDFについて伝えた追加分類の条件外の退行である（コード読み、実行未確認）。
- 触れた範囲: `src/app.rs::load_detached_book_descriptor` のPdf枝から
  `load_pdf_as_folder_owned_with_source_kind` へFileを渡す。初回構築と再開が共有するleafのみを接続し、
  同context/pathのFolder行・採用済みDirectoryがあればそちらを優先する。
  型付きproducerの証拠をconsumerへ運ぶ構造的修正であり、Classifyingの受入れ・guard・retryを足さない。
- 既存のLoaded判定、commit/Abort/終了、detached述語、viewportの生成・配送・寿命、
  placement、context切替の経路は変更しない。EPUBへの同期stat、pending/状態の追加もない。
- 合意の状況: 利用者が上記の証拠伝播を明示指示。独立設計レビュー担当（Sol / xhigh）は
  構造的修正であることに合意した。設計担当の合意・受入れは設計担当側で行う。
  本記録は設計担当とレビュー担当の合意が両方成立済みという記録ではない。
- 回帰: `detached_epub_descriptor_initial_and_continue_keep_file_proof_418`。
  PdfFile/PdfPage由来・方向追従OFF/ONで初回と再開のLoaded、分類なし・Abort/Closingなし、
  mainの行/generation保持を製品入口から検査する。eguiのpassは回さない。
- 検証: cargo・製品起動・commitは利用者指示により未実施。実行確認と最終受入れは設計担当へ引き継ぐ。

### 2026-12-07追補: 種類証拠の全入口監査 (§1.418、144860221レビュー対応)

- 利用者報告: 144860221の独立レビューは構造的修正AGREE・実装REVISE。前記3経路の構造的修正は合意済み。
  REVISEのSmart reload・PdfFile行と、全呼び出し棚卸しで確認した同型を追加修正する。
- 追加で触れた別context関連leaf: snapshot_opsのrequired PdfPage/ZipImageと対象pathの一致からFileを渡す受付、
  app.rsの型付きConvertibleArchiveの未分類受付、startup_opsのmedia別窓の初回／準備中受付。
  startupは既存resolverのOpenablePathKindをFile/Directoryの型で保持し、bookmarkの形式だけでDirectoryに固定しない。
  closureへ同じ型を渡す引数を追加し、既存mediaテストは実在親Directoryの証拠をfixtureに明示する。
- 根拠: 型付きtarget/行／resolverが作った証拠をconsumerへ渡す構造的修正。
  新しい同期stat、Classifying受入れ、guard/retry、pendingの追加はない。
  detached述語、viewport生成・配送・寿命、context切替、placement、Abort/終了条件は変更しない。
  既存EPUB/変換書庫のgeneric分類gate・owner/stage/intentも維持する。
- 回帰: `non_main_required_pdf_page_keeps_file_proof_418` と既存startup/media・書庫入力の回帰。
  全producer/consumerのcallsite表はbook-composition-plan §3.1。追加差分の静的独立レビューで指摘した
  startupの種別固定をresolver由来へ修正済み。cargo・製品起動・commitは未実施。実行確認は設計担当が行う。
- 合意の成立 (2026-12-07、master への取り込み時): 統括 (ClaudeCode Opus 5.5) が、上の 2 節の変更は
  「症状パッチではなく構造的修正である」に合意した。差分は型付きの証拠 (`OpenPathKind::PdfFile`・`PhysicalSourceKind`) を
  producer から consumer へ渡すもので、guard・retry・pending・同期 I/O を足していない。独立レビュー (Sol / xhigh) の
  AGREE と合わせ、CLAUDE.md の detached 凍結規則の双方の合意がそろった。ブランチ側の関連 nextest 2390 件成功 (3a9b56642)。
  実行時の挙動は未確認。

### 2026-12-07追補2: Required 全画面の場所読み込みで、受付結果に従って確定と終端を分ける (§1.418 取り込み後の警告修正)

- 経緯: §1.418 を master に取り込んだ後、pre-push の warning gate が 3 件で止まった。その 1 件が
  `src/app/snapshot_ops.rs::open_required_fullscreen_from_location_load` の通常経路の unused_must_use。§1.418 で呼び先が
  bool の `load_folder_with_scan_owned` から `FolderOpenOutcome` (#[must_use]) を返す関数へ替わった。旧コードは bool を捨てて
  無条件に `finish_required_fullscreen_load` を呼んでいた (コード読み)。この経路は非 main (別窓) の context でも通る。
- 触れた範囲: 同関数で outcome を網羅的に match する。Loaded / Classifying では従来どおり finish する。
  ConversionDialogOpened / Ignored / Refused では finish せず、RequiredTargetMissing / Hidden と同じ終端で終える
  (ナビゲーション所有者の失敗終了 → 任意の通知 → `#[cfg(windows)] terminate_active_detached_open_before_viewport`)。
  その 3 か所の共通部分は `src/app.rs::finish_required_fullscreen_open_failed` に切り出し、順序・既存の文言・reason は変えていない。
  今回の reason は `required_location_open_not_accepted`。Refused は受付側の通知だけにし、Ignored / ConversionDialogOpened は
  兄弟経路と同じ「画像の場所を開けません」を出す。
- 旧挙動との関係: 非 accepted のとき、旧コードは古い items で Required target を探し、RequiredTargetMissing で同じ終端に
  入っていた (detached open の終端もその中で呼ばれていた)。今回は終端関数への入り方を受付結果から直接決める。
  Refused の二重通知だけがなくなる。
- 変えないもの: detached の述語、viewport の生成・配送・寿命、placement、context 切替、Abort/終了条件、
  `terminate_active_detached_open_before_viewport` 自体。bool / Option / pending、guard・retry、同期 I/O は追加していない。
- 既知の穴 (既存、§1.418 由来ではない): 非 main の EPUB / 変換書庫が Classifying になると、分類完了の再入に Required target が
  渡らないまま即時の finish が走る。`Classifying` は §1.418 以前 (d820c8b16^1) から存在し、旧 bool も true だった。
  独立レビューも §1.418 によってこの経路の Classifying 入力は増えていないと判断した。今回は挙動を保ってコメントに残し、別件とする。
- 回帰: `required_fullscreen_refusal_does_not_finish_or_leave_reopen_418` (Refused で finish・再開予約・所有者が残らず、
  通知は 1 回、表示済みの別窓は Closing にならず、次のナビゲーションを開始できる) と
  `required_fullscreen_ignored_modal_reports_and_ends_navigation_418` (モーダルによる Ignored で通知 1 回・所有者の終端・
  Preparing の open が Closing)。
- 合意: 設計担当 (ClaudeCode Opus 5.5、本セッション) と独立レビュー (GPT-6.1 Sol / xhigh、r1 で P2 を指摘し REVISE、bbd09053e の r2 で ACCEPT) の双方が、2026-12-07 に「これは症状パッチではなく構造的修正である」に合意した (r1・r2 とも AGREE)。#[must_use] の契約どおり受付結果で後続の確定と終端を分け、既存の失敗終端を共有するもので、detached の状態・遷移・終了判定を増やしていない。実行時の挙動は未確認。

### 2026-12-05: 紙めくりの演出中に ROOT に届いたキーを ROOT の pass の中で処理する (§1.897)

- 正本: [設計 r10 と実装記録](page-turn-root-keys-897-plan.md)。共有 Context の clone を ROOT の入力の代わりに子 pass へ渡しており、
  子 pass の中では子の入力を読んでいた (原因はコードの読みで確認、今回のテスト・製品の実行確認は未実施)。転送を撤去し、
  ROOT の入力の段で専用の終了キー (A)、全画面の描画の後で残りのキー (D) を ROOT の ctx のまま処理する。
  利用者判断 Q5 により D の表示は次のフレーム。終了・移動の受付があるフレームは D を省き、残りの ROOT の押下を D の位置の直後の 1 か所で排出する。
- 触れた範囲: `src/ui_fullscreen.rs` の `fullscreen_root_input_for_frame`、`handle_fullscreen_root_key_input_staged`、
  `handle_fullscreen_root_keys_before_viewer` / `after_viewer`、`drain_root_turn_keys`、`resolve_fs_key_prefix_route`、
  `fs_exit_binding_share`、`resolve_page_turn_exit_key` / `apply_page_turn_exit_key`、`render_fullscreen_viewport_with_outcome`、
  `begin_page_turn_viewer_frame`。後者 2 つから ROOT の引数と、共有 Context の比較に頼った 3 か所を撤去した。
  `src/app.rs` の update は描画結果を受け、ROOT の D と排出を描画直後に行う。`src/ui_fullscreen/page_turn.rs` は継続の有無を読む helper を公開する。
- 変えないもの: detached の述語、viewport の生成・配送・寿命、placement、root→detached を拒否する routing、
  key_input・keyboard_input・keymap・in_page_scroll の製品コード。App・bundle・context に bool / Option / pending を追加していない。
  F12 の従来の描画 wrapper は ROOT 入力を渡さず、結果を捨てる。Remote・ゲームパッド・passive/pinned の別窓は ROOT キー転送の入口ではなく既存経路のまま。
- 合意: **設計担当と独立設計レビュー r10 (Sol / xhigh) の合意 (2026-12-05)**。ROOT の pass に入力の所有を戻し、
  clone の identity 比較を撤去する構造的修正であり、症状パッチではないことへの合意 (設計担当 AGREE、独立設計レビュー AGREE / ACCEPT WITH CHANGES、指摘は設計へ反映済み)。
  実装 f673f0830 の独立レビュー (同じ Sol / xhigh 担当) は構造的合意 AGREE、判定 REVISE。今回の修正後の再レビューは未実施。実装に対する ACCEPT の記録ではない。
- 回帰を追加: `root_escape_during_turn_closes_the_viewport_viewer_in_shared_context`、`page_turn_root_897_*`
  (共有 pass・commit/replay・終了と native-only F12・押し続け・所有者別の押下/離し・専用/共有・兄弟 context)、
  `operation_script_media_same_context_root_keys_run_script_after_viewer_pass`。
  既存の `section1676_embedded_page_turn_barrier_keeps_pending_close_for_update_delivery` は利用者・設計担当の判断どおり
  `forwarded.is_some_and(|f| f.after_viewer.is_none())` へ変更。`operation_script_event_hook_is_before_overview_and_normal_key_paths`
  は削除した転送分岐への assertion だけを外し、検出回数とページ一覧・通常キーより前の期待を保持した。
- 検証: cargo のビルド・テストと検証バイナリの build は利用者指示により未実施。整形は `rustfmt` を直接実行。
  設計担当の関連テストのビルドは E0599 で失敗し、テストは 1 件も走っていない。修正後の実行による確認と再レビューは設計担当へ引き継ぐ。commit・他 worktree の変更は行っていない。

- 2026-12-06 追補: `input_regression_tests.rs` の上書きは既存の KeymapSettings の API へ、未消費キューの検査は pressed_key_down / consume_key_edges へ変更。`drain_root_turn_keys` の native 排出件数は消費 API の matched_count から得る。
  R20(g) の Ordinary の公開操作の列挙と Full / A→D の実行・終了の比較、FX1 / FX2、R17b(iii) の直接登録 + ROOT Ctrl、実 ZIP の親一覧への帰還、検索条件と未送信 draft を伴う全 update の回帰を追加した (実テスト名は正本 §10.1)。
  `pipeline_debug.rs::start_pipeline_debug_export`、`ui_dialogs/context_menu.rs::execute_copy_key_action`、`ui_fullscreen.rs::try_save_image_capture_to_file` は `ui_fullscreen/root_key_effect_probe.rs` の cfg(test) の明示的な記録中だけ外部出力を受ける。共有 fixture の再公開も cfg(test, windows) のみ。製品の処理順・detached 述語・viewport 経路は変えていない。
  R23(d) を外す初回判断は、一時欄にも TextEdit の無効化が及ぶと解釈していた。その後、08eda063a への再レビュー P2 を設計担当が受け入れ、一時欄について撤回した。固定欄だけが無効で、一時欄の実 TextEdit と全 update の回帰を戻す (正本 §10.4・§10.9)。各 phase の排出除外の単体回帰も維持する。

- 2026-12-06 追加のビルドエラーへの対応: de6dd9e14 は App のテストから private の page_turn_has_continuation を呼び E0624 (実行 0 件)。`archive_inner_book_s1.rs` の assertion を既存の cfg(test) の `continuation_operation_for_test().is_none()` へ変更し、製品の公開範囲は変えていない。
  呼び出しの可視性・引数・型・借用のソース照合と、detached 演出中の ROOT が A / D / 排出の対象外であることのコード確認は正本 §10.5。別窓の bundle は復元され、main が一覧なら ROOT の frame 入力は None なので検索欄の入力は今回の排出に届かない。製品コード・述語・viewport 経路は未変更。cargo・commit・再レビューは未実施。

- 2026-12-06 関連テスト実行後の追補: 設計担当の 3716aa76a の nextest 1849 件では既存回帰は成功、新規 §1.897 は 7 件失敗・1 件タイムアウト。入力の準備を最初から子非フォーカスに統一し、通常側の手動 state 解除を新しい fixture に変更し、全 update は実フォルダ公開と起動完了の準備を使う。R16 は読込と共通の連番でなく、既存の cfg(test) probe で add_current_book_bookmark の入口が 0 回であることを観測する。製品ビルドにはこの hook は無い。
  R20(g) は AppTestEnv の data-dir lock の入れ子を撤去し、純粋な Ordinary 全列挙と代表 2 組の handler 比較へ分割。延長・retry・製品 guard は追加しない。R2 はスクリプトの operation=None と共有 barrier の非キー fact の要求が一致せず、継続を作らない製品の不足。識別子 / 受付規則の設計判断が必要なため実装・期待を変更せず返す。全件の切り分け・変更ファイル・テスト名は正本 §10.6。今回の修正後の cargo・独立レビュー・commit は未実施。

- 2026-12-06 R2 の設計担当判断の反映: master 77afaff59 の子フォーカスでも、スクリプト移動の operation=None と共有 barrier の非キー fact の要求により移動が消える既存問題とコードで確認した。§1.897 の範囲は ROOT / 子の規則と結果の一致なので、R2 を同じテストで両経路の結果を比較する形へ変更 (正本 §10.7)。前の記録で返した R2 の検査範囲は、この判断で ROOT / 子の一致に確定した。共有の移動消失は §1.897 の範囲外で、master の §1.1003 (275b9a7c9) として起票済み。
  変更は operation_script_media_tests.rs の比較、SharedImmediateFrame の R2 用 focus の指定 (既定値は不変)、operation_script_runtime.rs の evaluate_slot 直前の cfg(test) の回数の記録と文書。スクリプトは通常どおり評価・実行する。製品の barrier / 識別子 / 公開範囲・detached 述語・viewport 経路は変更せず、他の 6 件の fixture と R20(g) の分割も維持。cargo・commit・修正後の実行 / 独立レビューは未実施。

- 2026-12-06 ceaaa13b6 の関連テスト後の追補: 設計担当の nextest は 1851 件中 1848 件成功、残りは R16 / R8 / R3 の 3 件。R2 と R20(g) は成功、タイムアウトも解消した。残りの fixture は `input_regression_tests.rs` だけを変更した。SharedImmediateFrame::install で最初の実描画より前に既存の begin-pass 追跡を登録し、R8 は seed の後の直前の子 pass で実 close_response の矩形を登録する。R3 は popup を実描画して所有 pass ごとに表示を継続し、D 直前の開閉状態も検査する。
  テスト名・切り分け・再実行の式は正本 §10.8。製品の不変条件・処理順・detached 述語・viewport の製品経路・公開範囲と従来の期待値は変更しない。cargo・commit・今回差分の実行 / 独立レビューは未実施。

- 2026-12-06 08eda063a の検証・再レビューへの追補: 設計担当の関連 nextest は 1851 件すべて成功。独立実装再レビュー (Sol / xhigh) は構造的合意 AGREE、判定 ACCEPT WITH CHANGES (08eda063a)。一時検索欄は履歴だけが無効で TextEdit は有効とコードで確認し、設計担当の判断 1 を一時欄について撤回した。固定欄は TextEdit 全体が無効となるため区別する。
  新規回帰は `page_turn_root_897_update_temporary_search_text_and_escape_match_ordinary`。実 TextEdit を全画面中にクリックし、全 update で TextInput の所有・文字と矢印・Esc による検索欄の終了を通常経路と比較する (正本 §10.9)。製品の入力順・述語・viewport 経路・公開範囲は未変更。追加分は未実行で、追加差分のレビュー結果は未受領。cargo・commit は実行していない。

- 2026-12-06 a14730ce0 の R23(d) の観測修正: 設計担当の関連 378 件中 377 件成功、追加回帰だけが owner の ID 比較で失敗。共通の Esc begin-pass で egui がフォーカスを外し、App が前フレームの検索 focus フラグから NULL / Focused を cache する順序は演出なしにも成立する。検索欄の実 ID は helper の recovery に残り、検索の consumer もこれを読む。製品の不足ではなく、テストが異なる役割・時点の ID を同一視した観測の誤りと判断した (正本 §10.10)。
  同じ回帰で、ROOT begin-pass の実 helper ID と end-pass の App cache を同じ pass に対応付けて厳密比較し、両経路の trace にも widget ID / owner を含める。assertion に during_turn / キーも追加。製品コード・述語・viewport 経路は未変更。cargo・commit・修正後の実行 / 独立レビューは未実施。受領済みの判定は ACCEPT WITH CHANGES (08eda063a) のまま。

- 2026-12-06 3645554d8 の R23(d) の fixture 修正: 設計担当の関連 378 件中 377 件成功。通常側の全入力を通過し、演出側の最初の tick で barrier が落ちた。簡易 seed の下地 WHITE と実描画の初期下地 BLACK は prepared binding の不一致で正当に Flat へ戻る条件を満たすため、fixture の問題と切り分けた (正本 §10.11)。
  同じ R23(d) の中で実 TextEdit の focus を先に取得し、全体 update の実描画による準備と子の実 wheel で演出を開始する。演出中のクリック・文字・矢印・Esc・barrier の期待を維持し、開始時と同じ tracker の Started が各入力後も続くことを追加検査する。共通 seed_turn・製品コード・述語・viewport 経路は未変更。cargo・commit・修正後の実行 / 独立レビューは未実施。受領済みの判定は ACCEPT WITH CHANGES (08eda063a) のまま。

- 2026-12-06 2ea13de17 の R23(d) の受付 / 描画の境界の修正: 設計担当の関連 378 件中 377 件成功。実全体 update の wheel の受付は子の描画後の ROOT にあるため、その tick の Offered は正しい。次の子の incoming 描画と出力採用で Started になる経路を最後までコードで照合した (正本 §10.12)。
  同じ回帰で wheel の直後の Offered と、次の 1 回の owning pass の同じ tracker の Started / origin を厳密検査する。演出中の全検査は維持。retry・待機・時刻の延長は無し。製品コード・述語・viewport 経路は未変更。参考は child_key_and_wheel_navigation_start_and_complete_after_outer_root_acceptance と clock_tests の delayed_prepare_starts_at_zero_then_finishes_by_wall_time_after_first_accepted_output。cargo・commit・修正後の実行 / 独立レビューは未実施。受領済み判定は ACCEPT WITH CHANGES (08eda063a) のまま。

### 2026-12-05: 編集ツールの入場排他 (§1.915、ブランチ fix-915-edit-mode-exclusion)

- 正本: [編集ツールの入場排他](local-adjustment-layer-v1.1.0-plan.md)。実装は `4e47c1c78`。
- 触れた範囲: 連動 F12 と共有する `handle_fs_key_input_with_operation` の入場条件、補正パネルと各ツールの入口、非同期完了 (`complete_conceal_mode_entry`、補正レイヤー描画後の `EnterConceal` の両経路、`resume_original_material_entry`) の排他判定を共通化した。
- 変えないもの: detached の述語、viewport の生成・配送・寿命、context 交換。既存モードフィールドの所有も変えない (`local_adjust_mode` だけ bundle と交換し、他の 5 モードは foreground 所有)。
- 判断理由: モードを作る境界で他ツールとの排他を守り、同じ pass の複数入力と非同期完了に同じ判断を適用する構造的修正。待ち時間・retry・症状を隠す guard は足していない。同じツールでの見開きページ切替は許可する。
- 合意: 独立レビュー (Sol / xhigh、r1、対象 `4e47c1c78`) は「症状パッチではなく構造的修正」と判断し、設計担当 ClaudeCode も同意している (本追記の依頼で共有された結果)。

### 2026-12-05: 固定 Esc の入力共有部品で native 押下も claim (§1.723、fix-723-shift-esc-claim、2026-12-05 master 取り込み)

- 利用者承認の案 A と修飾条件の訂正に基づき、`keyboard_input::consume_fullscreen_raw_key` の固定 Esc と全画面・編集終了系の直接 consume を `consume_fixed_escape(ctx, viewport)` に集約。egui の消費成功時に、その viewport の native press / repeat も `matches_logically(NONE)` と同条件で claim する。Shift / Alt は無視し、Ctrl / Command は対象外。
- detached の述語・viewport の経路・生成・寿命・context 所属は変更しない。共有部品の入力所有境界で二重配送を終端し、待機・retry・新しい状態を足さない。loading shell / viewport navigation gap の全修飾 `key_pressed(Escape)` は挙動を変えず残す。詳細な入口棚卸しは [キーカスタマイズ実装プラン §1.723](key-customization-impl-plan.md#1723-固定-esc-の-egui--native-claim-2026-12-05)。
- `section1723_` の handler / viewport / 警告回帰を追加。関連テスト 20 件成功 (nextest)。独立レビュー (Sol / xhigh) は ACCEPT、「症状パッチではなく構造的修正」への合意は AGREE (設計担当 ClaudeCode も同意)。製品の実行時の確認は未実施。

### 2026-12-04: 複数ウィンドウの「一覧を開く」を main の一覧移動へ通す (§1.938、ブランチ mixed-archive-938)

- 正本: [設計 r3 と記録](mixed-archive-list-open-938-plan.md)。直下に画像とフォルダが混ざる書庫は、複数ウィンドウでは別窓で直下の画像だけの本になり、中のフォルダへ一覧から届かなかった (観測者: サブ PC の Claude、公開済み v5.9.0)。利用者決定 (2026-12-04) は、開き方を変えず「一覧を開く」を複数ウィンドウでも使えるようにすること。
- detached に触れる範囲: main の明示コマンドの入口 `open_grid_container_with_mode` (src/app.rs) で、ZIP / PDF の行に対して detached の入口 `open_grid_container_in_detached_book_context_with_auto_fullscreen` を呼ぶ条件を「ページを開く」(`auto_fs` が真) のときだけに絞った。「一覧を開く」は detached の入口を呼ばず、フル機能ウィンドウと同じ既存の main の一覧移動を通る。無効の判定 `explicit_grid_container_open_disabled_reason` は開き方付きになり、複数ウィンドウで無効なのは「ページを開く」だけ (今までどおりトーストだけで状態を変えない)。
- 変えないもの: detached の述語、viewport の生成・配送・寿命、placement、context の取り付けと bundle の構造、別窓の入力処理。App・bundle に新しい bool / Option / pending は足していない。開いている別窓は「一覧を開く」の後もそのまま残る (兄弟 context の不変はテスト `src/app/mixed_archive_list_open_tests.rs` で確認)。
- 同じブランチの共通の開く経路の変更 (5f8f45ffd): main の dispatcher で、受理した要求の `auto_fullscreen` で `pending_auto_fs_open` を置き換える (以前は真のときだけ立てていた)。古い予約が「一覧を開く」を別窓のページ表示に変えていたため。dispatcher の呼び出し元 9 か所と予約の producer を照合し、置き換えに頼らない入口が無いことを確認した ([§1.853 の追補](ui-sync-853-plan.md))。
- 合意 (設計): 独立設計レビュー (GPT-6.1 Sol / xhigh、read-only、新しいセッション `01a24111-3047-7510-af83-3243535352c0`) r1 の質問 4 で、レビュー担当の言葉:「提示設計は detached 側の述語／viewport 経路を変更せず実装できます。」「症状パッチではない、という主張に合意します。」r3 (f1962f325) で ACCEPT。
- 合意 (実装): 独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装担当とは別のセッション `01a24169-c6cd-7ab0-96ac-77a7bf8e9998`、対象 `f1962f325..5f8f45ffd`) は ACCEPT。レビュー担当の言葉:「detached 述語・viewport・寿命の変更はなく、症状パッチには当たりません。」設計担当 ClaudeCode も同意する。関連テスト 432 件・本体 lib 全件 23,262 件成功 (52af5ea06)。実機の確認はサブ PC で実施待ち。

### 2026-12-04: ★固定のフォルダ読み込み結果を同期 open の前に扱う (§1.996 段1)

- `snapshot_ops.rs` の `snapshot_load_grid_with_scan` が `FolderOpenOutcome` を返し、
  読書側は `Loaded` の場合だけ既存の同期 open／ZIP・PDF の deferred reopen へ進む。
  `Ignored`／`Refused` と一般の分類・変換への受理は snapshot の読書結果として
  `SnapshotEntryOpen::Refused` を返す。後者の一覧読み込み自体は既存の継続が完了を持つ。
- 全 fullscreen 呼び出し元の拒否処理を既存の
  `finish_required_fullscreen_folder_scan_failure` に揃える。内容の close 後は
  `RequestFailed` でロック・sequence・情報パネル・類似検索の要求を終え、
  fullscreen が残る入口拒否は `Superseded` で扱う。読み込み側の拒否通知を重複させない。
  `ui_fullscreen.rs::finish_fs_navigation_sequence` は、下位 loader が既にロックを解放した
  場合も、表示ページのない終了済み viewer の情報パネルを終了する。走査失敗時にも
  同じ終了契約を適用し、ロックがあった場合だけの後始末にしない。
- 非メイン経路には、投影中の detached viewer context と、main の履歴保存を抑止する
  経路を含む。`DetachedPhysical` scope も worker／本の main 履歴経路を使わない。
  この共通処理の変更は detached にも効くが、context の投影・述語・viewport・窓の寿命・
  placement・focus の仕組みは変更しない。
- 設計担当の今回の方針に実装担当も同意する。must_use の結果を型で扱い、受理されていない
  一覧の item を開くことを止め、既存の終了境界へ接続する構造的な修正であり、症状パッチではない。
  状態の組み合わせを増やす専用 continuation・復元・pending・flag は追加しない。
- close の順序は維持するため、読み込みが拒否された読書は一覧に戻る。
  非メインの EPUB などが一般の分類へ進む場合も一覧で完了し、snapshot の target／
  スライドショー再開は引き継がない。専用 continuation の拡張は段1の対象外とした既知の制限。
- 実際の別 context で拒否と分類を確認する headless 回帰を `worker_913` に追加。
  cargo は利用者指示により fmt だけとし、コンパイル・テスト・実機確認・独立レビューは未実施。
- 2026-12-05 追記: 設計担当がコンパイルと関連テスト (844 件成功) を流し、独立レビュー
  (GPT-6.1 Sol / xhigh、実装者と別) は P1〜P3 なしで ACCEPT。レビュー担当も「読み込み結果を型で
  伝播し、未受理の一覧から旧 item を開く原因を除く構造的修正で、症状パッチではない」に同意した
  (設計担当 ClaudeCode と合わせて双方の合意)。段 2 込みの本体 lib 全件は `warnings-996` の
  e32eb78a2 で 23,248 件中 23,246 件成功、残る 2 件は段 2 の取り込み名変更による nextest の
  gpu グループ外れで 44a7347bc で解消 (コードの失敗ではない)。実機確認は未実施。
- 同じブランチの段 2 (通常のビルドの警告の整理) は、detached 由来の警告 54 件 (`detached_*.rs`・
  `viewer_context_registry.rs`・`app.rs` の detached 項目・`multiwindow_scenario_tests.rs` など) を
  凍結に従い変更せず残した。リワーク側で未使用の項目を整理するときの一覧 (e32eb78a2 時点の行):
  - `app.rs`: `DetachedActivationTargetState` の import、`DeferredDetachedImageWindowEvent::Frame.pixels_per_point`、
    `DetachedRightDragCancelReason::PrimaryButtonPressed`、`queue_deferred_detached_window_activation`、
    `DetachedBookContextStart::ScannedFolder`、`DetachedPlacementObservationAuthority` と `from_host_visibility`・`label`、
    `BookmarkViewState::origin_grid_mut`、`adopt_collection_surface_for_physical_load`、
    `teardown_paused_media_bundles_for_window_ids`、`execute_detached_grid_item_open_plan`、
    `native_video_placement_to_viewer_presentation`、`active_detached_placement_observation_authority`、`close_fullscreen_now`
  - `app/depth_view.rs`: `commit_viewer_presentation_deferred_feedback`
  - `app/detached_activation.rs`・`app/detached_activation_gesture.rs`・`app/multiwindow_scenario_tests.rs`: egui の
    非推奨 `Id::new` (7 か所)、`ControlBoundary::Native`・`CancelAfterPressed`、テストの pointer 入力の `EventResponse`
  - `app/detached_placement.rs`: `observe_detached_window_host_placement`
  - `app/detached_window_manager.rs`: `DetachedActivationIntent::ActivateOnly`、`set_host_awaiting_unzoom`、
    `registered_hwnds`、`queue_deferred_activation`、`has_activation_intent`、`claimed_hwnds`
  - `app/gamepad_input.rs`: `apply_ring_picker_state`。`app/native_video.rs`: `apply_video_presentation_switched`。
    `app/startup_ops.rs`: `open_bookmark_book_in_detached_context`
  - `app/viewer_context_registry.rs`: `panorama_state`、`raw_pages`、`epub_convert`、`pending_context_async_owners`、
    `fs_lanczos_cache`、`selected`、`send_thumbnail_for_test`、`split_current_context_preserving_main_grid`、
    `split_materialized_physical_context_for_detached_scope`、`close_and_retire_context`
  - `app/tests.rs`: `detached_backend_hwnd_adoption_requires_current_logical_lifetime` の `retire_viewport` の戻り値
  - `displayed_image_transform.rs`: `VisibleRegionRequest::full` (detached の backstop)
  - `key_input.rs`: `NativeDetachedInputSource::hwnd`、`NativeDetachedInputEvent::sequence`
  - `ui_dialogs/collections.rs`: `CollectionAddOrigin::Manager`、`ClassificationTarget::Relink`、
    `CollectionDialogOperation::Name`・`ExportSnapshot` (変えると凍結中の detached の分岐に及ぶため)
- 2026-12-05 補足 (§1.996 の pre-push 警告検査の基準づくり): 上の 54 件は警告の行数で、非テストの `src/app.rs` の
  `multiple methods are never used` は 1 行で 21 メソッドを含んでいた。そのうち detached と関係のないテスト専用の
  wrapper 10 件 (`load_pdf_as_folder`・`offer_zip_foreign_archive_conversion`・`spawn_rename_key_migration`・
  `write_user_rating_shared`(`_deferred`)・`set_local_adjust_layers_for_idx`・`apply_local_adjust_write_completion`・
  `insert_retained_final_ai_with_used_upscale`・`insert_retained_final_ai_with_key`・`ensure_passthrough_rendition`) は
  `warn-gate-996` の 9085037ff で `#[cfg(test)]` にした (detached の述語・viewport 経路には触れていない)。同じ警告に残るのは、
  上の一覧の app.rs の項目に加えて `pause_current_active_viewer_context`・
  `start_active_detached_book_context_from_scanned_folder_with_restore`・`park_active_detached_context_as_live_media`・
  `save_detached_viewer_placement_from_logical_rect_with_source`・`activate_existing_detached_viewer_for_grid_open` と、
  `cfg(not(windows))` の本番呼び出しがある `apply_jump_to_physical_folder_ready`。これらは基準ファイル
  (`scripts/warning-baseline.txt`) に残し、リワーク側で整理する。

### 2026-12-03: 付箋ボードの管理画面を共通 modal に登録 (§1.975 P2c-2)

`App::modal_dialog_block_reason_filtered` に、実際に管理画面を描く状態を返す
`ref_board_manager_visible()` を追加した。これにより `common_modal_dialog_open` を使う
メイン・全画面の背面入力と既存 detached 窓の起動可否が同じ管理画面の表示状態に従う。
これはブリーフ §2 / 付箋計画 §13 で設計担当が認めた構造的な追加であり、
detached の症状への条件追加ではない。viewport・mount/swap・detached 独自の述語は変更していない。
F12 からの「付箋にする」は既存の入力受付位置で mount 済みの context を捕捉するだけとした。
管理画面の一覧は service snapshot のみを読み、App に一覧の写しを追加しない。
共通 modal の登録を検査する headless テストを追加したが、今回のビルド・テストと独立レビューは未実施。

### 2026-12-04: 合成フォルダサムネイルの回転失効を非マウント owner にも適用（§1.873 P2-1）

- `app/cover_rotation.rs` のマウント中の保持素材の照合と、
  `app/viewer_context_registry.rs::evict_legacy_cover_thumbnails` の既存の AtRest / Retiring 巡回で、
  同じ `cover_thumbnail_needs_rotation_reload` を使う。合成の snapshot は共通の純粋関数
  `catalog::composite_rotations_current` へ本棚の設定値とメモリ上の回転値を渡して照合する。
- 古い合成だけを、その owner の既存の queue 除去・要求／CPU 画素／texture の退去へ戻す。
  context の世代・cancel token・mount / swap・detached 述語・viewport の寿命は変更しない。
  I/O、時間窓、retry、追加の待機やフラグは足さない。
- 設計担当から提示された「既存の context 別の無効化ループに同じ照合を足す構造的修正」
  という方針に、§2 と所有境界を確認した実装担当も同意する。非マウント側だけが素材の
  有効性の照合から漏れていた所有境界を揃える変更であり、症状パッチではない。
- 別 context で回転し、AtRest の main と Retiring の該当タイルだけが退去する回帰を追加。
  同じ owner の無関係なタイル、sibling と回転元の要求・queue・世代・cancel token は維持する。
  テスト名は `folder_grid_rotation_in_another_context_evicts_only_stale_at_rest_and_retiring_tiles`。
  実装担当は依頼に従い Rust のビルド・テスト・監査コマンドを実行せず、共有 runner へ引き継ぐ。

### 2026-12-03: 入れ物の評価をキー付きの context 所有状態へ移す (§1.945 第2段、検証待ち)

独立レビューの P2 (キーなしキャッシュの取り違え・通常閲覧で未取得が続く) を統括が確認し、
統括 (ClaudeCode) から、実装前に独立レビュー担当が確認した確定設計として受領した。表示先の判定へ条件を足す症状パッチではなく、評価の値と受信口の所有境界を置き換える。
`ContainerRatingState` を bundle と交換し、park・resume・promote は保持、fork は Ready のみ複製、stop・retire・drop は receiver を破棄する。
前面の独立 viewer の metadata 回収の隣でだけ poll を追加し、連動 F12 はメイン側の poll で取得する。
viewport の生成・placement・linked 判定・入力資格・一時 mount の動作は変更しない。cache worker として resource 監査へ明示的に加える。
実装・未確認のテストは [操作スクリプト計画 §20](operation-script-plan.md#20-入れ物全体の評価を読む-19452026-12-03) を参照。

### 2026-12-03: 起動時のアイコン色と窓のピン留め情報 (§1.970)

対象は `vendor/eframe/src/native_window_input.rs` 冒頭の契約文、`src/lib.rs` の listener 登録と
新規 `src/app_icon.rs` の install/retire。契約文を native allocation に結び付く入力・シェルの property に広げ、
backend の実装は変更しない。起動時に固定した情報を全 viewport の native allocation と同じ寿命で持たせる。
install は key_input→app_icon、retire は逆順。key_input の失敗時も app_icon の lease をその場で retire し、
入力の Err と既存の報告経路は維持する。property の部分的な設定失敗でも retire は全4項目を外す。

症状パッチではなく、既存の窓の割り当ての所有境界へ資源を追加する構造的変更である。
detached 専用の状態、探索、待機、再試行、追加 repaint は増やさない。窓の位置・表示・作り直しの契機は変えない。
設計段階の双方の合意と理由は [設計 §6](app-icon-color-970-plan.md#6-detached-viewer-リワークとの関係) を参照。
2026-12-04: 実装の独立レビュー I1 (GPT-6.1 Sol / xhigh、実装者とは別のセッション) も「症状パッチではなく構造的な変更」に同意した (property の寿命を既存の native allocation の lease に結び付け、作り直し・閉じる・終了で共通の retire を使う。detached 専用の状態・HWND の探索・待機・再試行・追加 repaint は増えていない)。関連の自動テストは通過、本体 lib 全件の失敗 3 件は無関係の既知 1 件とテストの画面外 2 件 (テストを直して再実行で通過) (記録は設計 §12)。実機確認は未実施で、子の窓の表示後に property が付く期間の採用条件 (同設計 §4.5) はサブ PC の依頼 B で確かめる。
2026-12-04 (続き): サブ PC2 の依頼 B (観測者 = サブ PC2 の Claude と利用者) で同設計 §4.5 の採用条件 (1)〜(3) を満たしたので、子の窓を表示しない状態で作る構造への切り替えはしない。同日、利用者の決定で AppUserModelID を色ごとに分けた (property に入れる ID の値が起動時の色で変わるだけ)。実装の独立レビュー I2 (GPT-6.1 Sol / xhigh、新しいセッション) は、listener・lease・retire と窓の作成・表示・作り直しの経路が変わらず、I1 の合意の範囲に収まることに同意した (設計 §12)。

### 2026-12-02: viewer context の大きな Option 状態を Box に移す（§1.967 U4）

対象は `folder_pane_open_pending`、`global_search_subfolder_restore`、`external_rescan_pending`、
`favsearch_subfolder_restore`、`rating_view_pending`、`bookmark_open_pending`、
`zip_enumerate_pending`、`pdf_enumerate_pending`、`page_edit_snapshot`、`adjustment_drag_session`、
`adjustment_standard_drag_session`、`fs_holdover_tex`、`snapshot` の13個。
App と `ViewerContextBundle` の同名フィールドを、インラインの `Option<T>` から
`Option<Box<T>>` へ揃える保存場所だけの変更である。

当初対象14個のうち `details_meta_pending` は実装時の調査で除外した。
`App::advance_details_meta_target_plan` は走査計画が未完了の各フレームで状態を分解し、
`Some(DetailsMetaPending { ... })` で組み直すため、毎フレームの Some 再構成経路は対象外とする
実装指示に従い、App／bundle とも従来のインライン型を維持する。

mount／park／swap／fork／取消／Drop、述語、viewport、入力経路の意味は変えない。
`swap_field!` の交換は維持し、take 後に戻す経路では同じ Box を再挿入する。
live fork の複製・直接 reader の移譲、materialized fork、snapshot の交換、VRAM 集計、
ContextRef の参照型も従来の所有と値の意味を保つ。常時型の bundle フィールドは、
mount の fresh empty での確保を避けるため対象外とし、対象 Option の fresh empty は None のままとする。

独立設計レビュー担当（GPT-6.1 Sol / xhigh、セッション
`01a23682-f798-75f3-8a0f-94d7ac907709`）は r1・r2 で、構造的変更であり症状パッチではないという判断に合意済み。
設計担当 ClaudeCode Opus 5.5 も同意している。
独立実装レビュー (同じレビュー担当・セッションの続き、対象 `8981ea183..b67252546` と master の取り込み `2e354ca21` の衝突の解消) は
ACCEPT WITH CHANGES (P3 backlog の数字のみ、反映済み)。レビュー担当の言葉:「実装についても、detached 凍結規則上の
「構造的変更であり、症状パッチではない」という判断に合意します。§11 の13対象と除外理由は実装に一致しています。」設計担当も同意する。

### 2026-12-02: リングの表示エフェクトのプレビューを所有 context へ配送 (§1.962 P2-2)

- `app/gamepad_input.rs` の PostFilter 行だけを、確定と同じ `with_owner_viewer_context(picker.owner)`
  へ配送し、所有 context 内で anchor を照合してからプレビュー・復元基点の捕捉を行う。
  owner が消滅していればプレビューしない。他の行の配送、detached の述語・viewport・窓の寿命は変えない。
- 同じ画像を表示する別 context は anchor が同じでも別の補正層を持つ。書込み・取消・確定の所有先を
  同じ owner に揃える構造的修正であり、同一画像の判定を追加して症状を回避する修正ではない。
  設計担当が採用方針として指定し、実装担当 Codex もこの構造的修正の主張に同意する。
- P2-3 の通常終了・トレイ退避も同じ未確定終端を再利用し、最初の設定保存より前に所有 context の
  プレビューを戻す。App/bundle のフィールド、HWND・配置・focus の処理は追加/変更しない。
- 同じ画像の A/B で B からプレビュー・取消して A だけが変更/復元されるテストと、owner 不在の
  プレビュー拒否、終了・トレイ退避後に設定を読み直すテストを追加。関連テスト (reading_history・ring_picker・
  post_filter・gamepad・tray・exit) 559 件成功 (設計担当が run-heavy で実行)。独立レビュー (GPT-6.1 Sol / xhigh、再レビュー) は P2-2・P2-3 を ACCEPT し、
  「プレビューと確定の所有境界を一致させる構造的修正であり、症状パッチではない」ことに同意した。設計担当 (ClaudeCode) も同じ判断。
  P2-1 (プレビュー中の別の補正編集) は利用者の判断で割り切り (2026-12-02)。
  別の補正編集との排他 (P2-1) は入口の分散を確認したため実装せず、[棚卸しと入力側の代案](preset-and-adjustment.md) を設計担当へ返す。

### 2026-12-02: 全画面の描画の計測順 (§1.968、未レビュー)

- 設計担当の実装指示に沿い、共有 viewport の計測順と記録器の借用だけを変更。静止画の準備を viewport 内へ移した `0d1b1f99f` 以後の実行順へ定義をそろえ、段の省略を許す前進検査を維持する。
- Rebased の3箇所と immediate viewport の後続 layout pass は記録器を受け取らず、再準備は `ViewportRender` に含める。App/context の追加状態、detached の述語、窓の生成/所有/寿命、入力・描画の機能は変更しない。
- 実装担当の判断: 計測の所有境界で重複記録を作らなくする構造的修正であり、guard/delay/retry/検査の撤去による症状パッチではない。設計担当の明示指示を根拠に実施し、実装レビューは未了。棚卸し・回帰・未実施の検証は [計装の記録 §7.6](ui-responsiveness.md#76-全画面の描画の計測順1968)。

### 2026-12-01: MangaJaNai の TensorRT エンジン (§1.948 段 2)

- 共有の final AI の受付・実行材料を、モデルの snapshot から `MangaAdmitted` (モデルと独立したエンジンの snapshot の組) に広げる。
  変更箇所は `app.rs` の final AI enqueue・`run_final_ai_job`、共通 `ai/final_pipeline.rs`、`ai/upscale.rs`。
  detached でも同じ材料を使うため影響するが、要求の受付の所有境界で組を固定し、ウィンドウ固有の追加状態や判定は持たない。
- アドオンの共通ダイアログは既存の表示経路のまま取得対象を型で区別する。detached の述語・viewport の生成・所有・focus の処理は変更しない。
  既存症状の回避策ではなく、[機能設計 §4・実装記録 §11](mangajanai-trt-948-plan.md) の要求単位のモデル経路を共有パイプラインに通す変更。
  Rust のビルド・テスト・snapshot PNG・実機の検証は実装担当では未実施 (利用者指定で設計担当へ引き継ぐ)。

### 2026-11-29: 複数ウィンドウで、直下にページが無い書庫を一覧から開いたときの行き先 (§1.936、ブランチ fix-936-zip-multi-root)

- 正本: [設計 r4 と記録](archive-root-list-fallback-936-plan.md)。5ch >>928 の報告。サブ PC の確認 (観測者: サブ PC の Claude、公開済み v5.9.0) で、複数ウィンドウで一覧から開いた直下にページの無い ZIP は、別窓が作られ約 0.12 秒後に通知なしに閉じ、メインの一覧からは中を見る手段が無かった。
- 原因と修正の主張: §1.675 S3 が書庫の中の `ZipDir` に決めた「直下ページの無い階層は main の一覧移動」が、書庫の root を一覧から開く入口に無かった。分類に列挙が要るため、行き先の決定を、別窓の context で ZIP の木を取り付けた直後 (`install_prepared_zip_grid`、変換提案・構成・hydration より前) に置き、§1.675 S3 と同じ述語 (`archive_level_has_direct_pages`) で決める。BA 番号に当たる壊れた前提は無い (行き先の決定の欠け)。
- detached に触れる範囲:
  - 一覧から開く ZIP 系 RootBook の plan で、main が非破壊に捕捉した権限 (`RootListAuthority`: main の書庫を開く出所と副作用、表示元の照合) を作り、`DetachedZipTarget::RootGridOpen` → 変換 owner (`DetachedGridArchiveOpenRequestOwner`、引き継ぎで移す) → `DeferredFsTarget::RootGridOpen` → 入れ子変換キャッシュの再入 (既存の dispatcher のまま権限だけを運ぶ) で運ぶ。行が見つからなければ権限を付けず、従来の挙動のまま。
  - `DetachedWindowRuntime` に型付きの初回 open の終端 (`DetachedInitialOpenTerminal::ListInMain`) を置く (憲法 3 が認める置き場所)。判定では shell を閉じず Preparing のまま。既存の取消 (X / Escape・park・置換・Remote、Closing / Parked への遷移) が終端を明示的に捨てる。
  - `update_active_viewer_context` の closure が戻った後に、処理した lease が Preparing のときだけ終端を 1 回取り出し、既存の `cancel_detached_loading_shell_from_main(lease, "root_list_in_main")` で shell を閉じる (フォルダの `GridFolderCandidate` の混在時と同じ順序)。その後、表示元の照合・未採用の main の一覧要求なし (既存の照会と `direct_navigation_scan_pending()` の論理和)・一覧から開く入口と同じ操作可否を満たすときだけ、main の既存の書庫を開く経路で一覧の意図で開く。満たさなければ main を動かさず通知。
  - 初回の別窓 open が「表示できるページ 0」で実際に終了したときに通知を足す (`terminate_active_detached_open_before_viewport` が true のときだけ)。
  - 変えないもの: detached の述語・viewport の生成と配送・窓の寿命の遷移・placement・HWND の捕捉・context の取り付けと bundle の構造・loading shell の入力処理の順序。App・bundle に detached 用の bool / Option は足していない。時間窓は使っていない。
- 合意 (設計): 独立設計レビュー (GPT-6.1 Sol / xhigh、read-only、新しいセッション `01a22522-d4ee-7cf0-8fcd-68b512fa7430`) は r1〜r3 が REVISE、r4 (33b47392a) で ACCEPT。凍結ルールの主張には r1 から毎回合意があり、r4 でのレビュー担当の言葉:「私は、r4がroot openの行き先決定と要求の所有境界を補う構造的修正であり、症状パッチではないという§8の主張に合意します。入力順序やviewport生成を変更せず、既存の取消・mainへの復帰境界を利用する点も適切です。」設計担当 ClaudeCode も同意する。
- 合意 (実装): 独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、新しいセッション `01a22582-d391-7a12-b25b-578c991e30ed`、対象 `024a41782..5981a60d7`) の r1 は REVISE (P2 一般のモーダル中の消費、P3 本節の記録)。凍結ルールについてのレビュー担当の言葉:「この差分はroot openの行き先と権限の所有境界を補う構造的修正であり、guard／delay／retry／追加repaint／一括reset／silent fallbackによる症状パッチではありません。設計§8の範囲を超えるdetached述語、viewport生成・配送、窓の寿命遷移、placement、HWND捕捉、context attachmentの変更もありません。」
  r2 (同じセッションの続き、対象 `5981a60d7..abc9b671f`: 一般のダイアログ中の消費を `grid_open_from_click_allowed()` で止める修正、本節の記録、マニュアルの 1 文) は ACCEPT WITH CHANGES (P3 マニュアルの条件の書き方のみ、反映済み)。レビュー担当の言葉:「凍結ルールへの合意は維持します。本修正は行き先と権限の所有境界を補う構造的修正であり、症状パッチではありません。」設計担当 ClaudeCode も同意する。
  本体 lib 全件で、関連 filter の外の既存テスト `section1678_direct_independent_branch_zip_declares_initial_terminal` が旧挙動 (一覧から開いたフォルダだけの ZIP で準備中の窓が閉じる = §1.936 の症状) を期待していた。2 つの接頭辞の分岐だけを新しい契約 (閉じず Preparing のまま、同じ lease に対象 ZIP の `ListInMain` 終端) に合わせた (`375710c69`)。単一フォルダ (`wrapper/`) の分岐と、同じファイルの main / linked の Ctrl+↓・main の直開きの検査は変えていない。r3 (同じセッションの続き) は ACCEPT (指摘なし)。旧 assertion が守っていたのは §1.936 の場合だけで、直下ページのある本・内部の ZipDir の本・フル機能モードの検査は弱めていない、との確認あり。レビュー担当の言葉:「凍結ルールへの合意は維持します。今回は承認済みの構造的修正に合わせたテスト契約の更新であり、detachedテストの弱体化や症状パッチではありません。」設計担当 ClaudeCode も同意する。

### 2026-11-29: 編集キャンバスの静止時の再描画と全画面の原因計装 (§1.921)

- `ui_fullscreen.rs` の隠蔽・消しゴムの通常描画分岐と `ui_erase.rs` のパネル末尾から、無条件の再描画要求を除去する。入力、worker 完了、bucket flash の既存の起床経路を使う。
- immediate viewport の描画 closure 内で、その viewport の前の pass の repaint causes を性能ログへ採取する。ROOT の原因と混同しないため、viewport ID も同時に残す。
- viewer context の所有、mount、配置、viewport の作成・閉鎖は変更しない。既存の headless EpiIntegration backend で ROOT と全画面を駆動する回帰テストを追加する。詳細は [ui-responsiveness.md](ui-responsiveness.md) を参照。
- あわせて公開後の後始末として `ViewerContextBundle::empty()` を private に戻し、対応する A4 許可リスト行を除去する。registry 外のテストは既存の App helper を使う。

### 2026-11-29: §1.913 ★固定の物理フォルダ移動の worker 化

- 正本: [設計 r3 と記録](snapshot-move-worker-scan-913-plan.md)。既存の設計レビュー r1〜r3 の構造的修正への AGREE は同書 §7.1〜§7.3。
  実装の独立レビュー (Sol xhigh) は ACCEPT、構造的修正への AGREE を同書 §7.5 に記録。本体 lib 全件は既定・test-script とも成功 (2026-11-29)。
- worker の分岐と PDF 検証の保留は `main_folder_history_available()` かつ `!navigation_scope.is_detached_physical()` に限定。
  main 以外の snapshot の同期読込、detached の述語・viewport・Focus・session の寿命は変更しない。
- 共通の pane purpose に `SnapshotEntryOpen`、全画面 sequence に要求 ID 付き `SnapshotEntry` を追加。
  source・移動の種類・取消・採用を既存 owner に持たせる構造的変更であり、遅延・retry・追加 repaint・一括 reset による症状パッチではない。
  main の通常 tail／embedded／native の既存 poll seam で完了を回収し、detached の poll に誤配送された purpose は既存の main-owned 拒否 arm でログを残して拒否する。
- true close は worker だけを退役して既存の ViewerExited に終端を任せる。採用以外は鍵の一致する sequence だけ Superseded。
  main focus guard の keep 条件と ROOT Focus の発行点は変更していない。
- 状態遷移・handler-level・main/別 context の隔離のテストを追加した。実機での確認は未実施。

### 2026-11-29: 操作のスクリプトを F12 の窓 (メインの context のまま結び付けた窓) の画像でも実行する (§1.927 段 1)

- 正本は [operation-script-plan.md](operation-script-plan.md) §18。§1.363 の利用資格の条件 2 (今の viewer の表示先が別ウィンドウか・切り替え中か) を、型付きの表示先の事実 (`MainWindow` / `LinkedDetachedAtRest` / `OtherDetachedOrSwitching`) に分け、F12 の窓が開き終わっていて (`Active`)、結び付きが linked・Normal で、独立でなく、切り替え中でない画像だけ、スロットの実行を許す。イベントは F12 の窓では検出しない。
- detached に触れる範囲: 利用資格の関数と事実の取り出し (既存の述語を読むだけ)、描画の所有 pass の末尾の所有の確かめ (要求の識別の表示先・pass の始めの表示先・今の表示先が等しいときだけ実行。pass のローカル変数だけ)、スクリプト自身の通知の面、状態の写しの `window.mode` / `window.fullscreen`。別ウィンドウの述語・viewport の生成と配送・窓の寿命・placement・HWND の捕捉・context の取り付けと bundle・表示先の遷移・右ドラッグの命令の積み方は変えない。App・bundle・runtime に状態を足さない (憲法 3)。時間窓を使わない (憲法 5)。機能の範囲の拡大で、BA 番号に当たるものは無い。
- 合意: 独立設計レビュー (GPT-6.1 Sol / xhigh、read-only、新しいセッション) の r1 (8e094ef10) では、方針には合意したが、事実の集合だけで所有の境界を判定できる点には P1 (F12 を戻した同じ pass の要求) のため合意が無かった。r2 (571bd058f) で所有 pass の確かめを足し、レビュー担当の言葉:「§18.7 の『症状パッチではなく構造的な決定』という主張に合意します。所有 pass の事実を同じ実行境界で照合する設計になりました。」(判定 ACCEPT WITH CHANGES、通知の 2 件は反映済み)。設計担当 ClaudeCode も、既存の context・表示先・結び付き・窓の状態と同じ実行境界の所有 pass の事実で範囲を定める構造的な決定であり、症状パッチではないことに同意する。
- 合意 (実装): 独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、新しいセッション `01a22314-e588-7c03-b4de-21dd942daba0`、対象 `4b0aa9e31..33de44896`) で ACCEPT (指摘なし)。レビュー担当の言葉:「凍結の決まりの主張に合意します。この差分は症状パッチではなく、既存の context・表示先・結び付き・窓の状態と、同じ実行境界の所有 pass の事実で、メイン context の機能所有範囲を F12 窓まで広げる構造的変更です。detached の述語・viewport の生成／配送・窓の寿命・context の取り付け・bundle は変更していません。」設計担当 ClaudeCode も同意する。 その後、既存回帰で見つかった通知の退行 (native 動画・音楽の表示でスクリプトの通知が egui 側に出ない) を直した差分 `33de44896..a70c0e5f1` も同じセッションの続きで ACCEPT (指摘なし)。レビュー担当の言葉:「凍結の決まりへの合意は変わりません。今回は通知の描画面と配送方針を発行境界で分離する構造的修正です。detached の述語・viewport・窓の寿命・context の取り付け・bundle は変更していません。」
- 実装 (実装担当、2026-11-29。本体 lib 全件 22,051 件が成功、実機は未確認):
  - `src/app/operation_script_runtime.rs:60` / `:67` の `ScriptViewerPlacement` / `ScriptInvocation`、`:157` の `eligibility_from_facts`、`:432` の `script_viewer_placement`、`:460` の `operation_script_eligibility` で、既存の context・結び付き・窓の状態・表示先遷移をその都度読む。`:1123` の `run_script_slot_with_metrics` と `src/app/operation_script_runtime/events.rs:244` / `:367` の検出・各操作前に Slot/Event を渡す。新しい detached 用の保存状態はない。
  - `src/ui_fullscreen.rs:29297` の `render_fs_body` 冒頭のローカル表示先と、`:35681` の `finish_fs_script_frame` で要求・pass開始・現在の表示先を照合する。既存の items/page 識別の比較も維持する。表示先の切り替え自体・述語・viewport 配送・窓の寿命は変更しない。
  - `src/app/operation_script_runtime.rs:997` の `publish_script_feedback_on_surface`、`src/ui_fullscreen.rs:35649` / `:35654` の `notify_fs_script_frame` / `notify_fullscreen_script_feedback` が、通知時点で viewer が閉じていれば一覧へ出す。Text timing と Info/Warning を保つ。描画前の `run_fullscreen_script_slot_for_action` (`src/ui_fullscreen.rs:35563`) は通知をローカルな戻り値で渡し、ROOT 予備経路 (`:35456`) とリングの `apply_ring_script_slot` (`src/app/gamepad_input.rs:9431`) も既存の dispatcher の後で通知する。
  - `src/app/operation_script_runtime.rs:767` の `collect_operation_script_snapshot` は F12 画像窓の `window.mode = "detached"` と `viewer_chrome_surface()` の `borderless_applied` を読む。一覧面の状態は変更しない。
  - テスト: `src/app/operation_script_runtime/tests/script_927.rs:5`、`src/app/multiwindow_scenario_tests/script_927.rs:46` / `:222`、`src/ui_fullscreen/operation_script_owner_tests.rs:121` / `:173` / `:228` / `:287` / `:1086`、`src/ui_fullscreen/operation_script_merge_tests.rs:108`、`src/ui_fullscreen.rs:106724`、`src/app/gamepad_input.rs:16007` / `:16068`、`src/ui_dialogs/context_menu.rs:4861`。既存 detached テストの削除・アサーションの弱体化はしない。利用資格 API の引数更新と、runtime を作っていない拒否 fixture の名称訂正だけを既存テストへ反映した。
  - 機能の所有範囲と同じ実行境界の事実を照合する §18 の実装であり、症状パッチではない、というのが実装担当の判断。独立レビューの合意記録は設計担当に委ねる。操作別の照合表・検証の限界は `operation-script-plan.md` §18.11。

### 2026-11-28: v5.9.0 の公開前の viewer_context_audit (A3・A4) の登録

- master (`b34e61c0a`) で `viewer_context_audit` が 9 件の違反を出した。CI でしか流れない監査で、v5.9.0 の各ブランチの検証に入っていなかった (v5.6.0 と同じ経緯)。
- A4 (公開 API の fingerprint) の未登録: §1.911 段 2 の `ViewerContextBundle.folder_order` (Box) と読み取りの `ContextRef::folder_order`、§1.920 の読み取りの `foreground_viewer_context_id` (2 cfg) と `page_edit_tools_owned_by_projected_context`。どれも上の §1.911・§1.920 の記録の範囲のままで、mount も変更もしない。fingerprint と理由だけを許可リストに足した。
- A3 (registry の外で `ViewerContextBundle` の関連関数を呼ぶ): §1.914 と §1.911 段 6 のテスト 2 件が、別ファイルのテストから `ViewerContextBundle::empty()` を呼んでいた。registry に試験用の `App::empty_viewer_context_bundle_for_test()` (cfg(all(test, windows))) を足し、2 件をそれに差し替えた。
- `ViewerContextBundle::empty()` は §1.911 段 6 (`e80fecb5d`) でテストのために `pub(crate)` へ広げられていた。外からの呼び出しは無くなったが、v5.9.0 の配布物と同じ製品ソースを保つため、今回は許可リストに登録して残し、公開後に非公開へ戻す。
- 製品のコード・detached の述語・viewport の経路は変えていない (変更はテスト・試験用 helper・監査ツールの許可リストだけ)。統括 ClaudeCode の判断で、独立レビューは未実施。

### 2026-11-28: C5 の main 全画面 close と Focus の所有 (§1.853、v590-focus-close)

- 正本は [ui-sync-853-plan.md §6.19〜§6.19.4](ui-sync-853-plan.md#619-c5-の退行の修正-メインへの-focus-を全画面を閉じる時点へ移す-2026-11-28利用者決定案-1-で根本的に直す)。
  設計レビュー r1〜r3 は症状パッチではなく構造的修正であることに **AGREE**、設計担当 ClaudeCode も同意している。
  これは設計時の合意の記録であり、今回の独立実装レビューを実施したという意味ではない。
- 触れた範囲は main context の close 受付／dispatch／C5 採用と main focus guard の keep 条件。
  実際の close と帰路の受付を型で分け、入口の Focus 宛先を既存 continuation に属させる。
  C5 だけ採用側へ責務を移し、閉じる前の専用 still HWND と送信直前の OS foreground を照合する。
  新しい App 全体の pending、待ち時間、再試行、追加 repaint は導入しない。
- 設計返却 R1 への設計担当の回答で、Focus は実 dispatch の適用後に判断する形へ改訂した。
  SmartFolder の resident 復元は同期 close 後、全画面を残す staged 復元は従前どおり受付フレームで送る。
  補足回答により RatingViewBack も従前維持とし、同じ形の captured origin の
  Physical／Collection history、サブ展開 Return も受付フレームで送る。既存 owner の ID／sequence／token を
  dispatch の呼出内だけで比較する読取 helper で成功受付を確認する。Smart／サブ展開の worker 自体は変更しない。
  新しい採用時 Focus、wait／guard の拡張、detached session の変更は行わない。
- 独立実装レビュー r1 (REJECT、P2×1・P3×1) の対応で、main の Direct／DirectNavigation／DirectScan の成功した
  suffix 分類受付も、既存 request ID の照合による同フレームの Focus 対象へ含めた。分類済み Directory は scan を持ち、別の C5 待ちを作らない。
  Everything は同期 close だったため、誤った前提の legacy Focus helper を削除した。detached の owner と lifecycle は変更しない。
  これは別の独立レビュアーの指摘への対応記録であり、修正後の実装レビュー ACCEPT を得たという記録ではない。
- detached の session／述語／viewport identity／寿命／placement／配送は変更しない。
  共有 continuation は同じ bundle field を維持し、状態 enum を内包する形にした。
  `viewer_context_registry.rs` の変更は既存テストの state 参照の機械的な追従だけで、session 実装の変更はない。
  native presenter/HUD は既存 effect と reclaim に任せ、sibling が前面なら main の C5 採用で Focus を送らない。
- コンパイル・テスト・実機確認・独立実装レビューは未実施。利用者の指示によりビルドと実行は設計担当へ引き渡す。

### 2026-11-28: master取り込み後のAppのサイズ

`ViewerContextBundle`が持つ`FsExclusiveView::Depth`の中身を`Box<DepthViewState>`へ変更した。型の格納だけを変え、所有・寿命・退避/swap・退役、detached述語とviewport配送は変更しない。

### 2026-11-27: マスクの自動検出の待ちを context の束に置き、一時停止で取り消す (§1.914 段 1b、ブランチ auto-conceal-914)

- 正本は [マスクの自動検出の設計](auto-conceal-detection-plan.md) §7。検出の待ち `MaskDetectPending` を viewer context の束に
  1 つ置き、先例の被写体マスクの待ち (`local_adjust_segmentation_pending`) と同じ lifecycle に入れた。
- 2026-11-28 の取り込み後の追補: App の inline 削減のため、設定窓・待ち・session を
  `Box<MaskDetectContextState>` にまとめ、既存の bundle swap でこの Box だけを交換する。
  catalog は App 共通の `Box<MaskDetectState>` に残す。既存の create / swap / fork / cancel / drop の意味は変えず、
  detached の述語・viewport・前面所有の条件には触れない。close 回帰は、前面の所有を assert して実際に閉じる fixture へ直す。
  実装担当の判断は既存の所有境界を保つ配置変更であり、症状パッチではない。今回の検証・独立レビューは未実施 (正本 §23.12)。
- detached に触れる範囲: (1) detached の一時停止・前面の引き渡しの処理 (`src/app.rs`、既存の
  `local_adjust_segmentation_pending = None` の隣) で `cancel_mask_detect()` を呼び、旧い持ち主の待ちを取り消す。
  (2) 全画面 viewport の既存のダイアログ描画の並び (`show_bulk_page_edit_dialog` の隣、`src/ui_fullscreen.rs`) に
  検出の設定ダイアログの描画を 1 行足した。detached の述語・viewport の選択と配送・窓の寿命・placement・HWND の処理は
  変えていない。guard・delay・retry・一括 reset・silent fallback は足していない。受け取り時は開始時に確定した request
  (context・items_generation・page_key・入力画素の Arc ほか) と照合し、合わなければ何も変えずに捨てる。
- 合意: 設計担当 ClaudeCode と独立実装レビュー (実装者とは別の GPT-6.1 Sol / xhigh、段 1b の 1 回目、`eb9f86384`) は、
  これが症状パッチではなく構造的修正であることに合意。レビュー担当の言葉:「既存の所有・終了境界への接続なので、
  本レビューでは症状パッチではなく構造的変更と判断します。」設計担当の確認: 一時停止の処理では先例の待ちと同じ場所で
  取り消し、ダイアログは既存のダイアログと同じ描画経路に載せているだけで、新しい分岐は無い。実機は未確認。

### 魚眼ズームの既存占有ownerへの追加 (§1.917、2026-11-27)

`FsExclusiveView::PlaneView` を既存のcontext所有variantへ追加した。
変更範囲は設計書 [§4.4](fisheye-plane-view-plan.md#44-別ウィンドウ-detached--リワーク中の規則との関係) のとおり、
Depthの表示所有者交代の退役を `retire_exclusive_view_for_owner_change` に集約してPlaneViewも通すこと。
F11/F12/session確定、fork、live pass引き渡し、parkとpauseで使い、scoped mountは保持する。
Panoramaの既存退役・intent保持、Depthの再入場案内は既存の分岐に残す。
キャンバスドラッグは既存2起点を `FsCanvasDrag::Image` にまとめ、`PlaneLens` と排他にした (bundleの項目は1つ減る)。
新しいdetached述語・viewport・入力配送・時間窓は追加しない。登録待ちの次pass要求は素材のrenderer登録境界でだけ行う。
実装後のコンパイル・自動検証・実機確認は未実施。実装記録・ソースとの相違は設計書§11へ記載する。

### 2026-11-27: 編集中の画像の交代と前面 context の所有境界 (§1.920、実装済み・自動検証済み・実機未確認)

- 正本: [page-edit-item-change-plan.md](page-edit-item-change-plan.md) §3・§5。
  linked の別ウィンドウで 6 編集ツールを使う間は一覧の共通の門で項目操作を拒否し、操作時だけ案内する。
  一覧領域への drop は背景コピーへ読み替えず拒否する。ツールへの入場でスライドショーを停止し、
  受理済みの移動中は入場の開始・非同期完了を受け付けない。
- 別項目の open・items の identity/index 空間の採用・true close は、旧項目が有効なうちに各ツールの既存の退出で
  保存する。同じ identity が残る付け替えでは補正レイヤーの既存 owner による継続を保つ。
  同一項目の open は従来どおり消しゴムだけ reset し、ほかの 5 ツールは継続する。
  close のテキスト・切り取り・SNS の退避は従来どおり戻さず捨て、構成の採用は終了の保存後に鮮度を検証する。
- registry の投影の表が scoped mount の最外の元 id を保持し、前面の所有者を返す。新しい一覧の門・入場・終了・
  close の App 共通編集の保存と終了は前面の投影だけに作用し、sibling の一時投影で前面の下書きを保存・破棄しない。
  App に detached 用の bool / Option は追加しない。
- detached の既存の述語の意味・viewport・窓の所有・session の開始・park の退出・見開き内の左右切り替えは変更しない。
  BA-7 の下書きと寿命を決める遷移の所有を結ぶ構造的修正であり、遅延・再試行・追加 repaint による症状パッチではない。
- 合意: ClaudeCode (設計担当) と独立設計レビュー r1〜r5 (GPT-6.1 Sol / xhigh、r4 ACCEPT、r5 で所有者の経路と
  close の所有条件を追補)。実装の独立レビュー (実装者とは別の GPT-6.1 Sol / xhigh、r1 ACCEPT + P3 → r2・r3 REVISE
  (補正レイヤーの継続判定の対象) → r4 ACCEPT、`7dd968445..e20097823`) も、構造的修正であることに AGREE。
  所有者を読む経路・close の所有条件・スマートフォルダの固定結果・補正レイヤーの例外・同じ画像の open の消しゴムは
  正本 §3.4 の追記に従う。
- 検証: 状態遷移・handler-level の回帰テストを追加。ClaudeCode が run-heavy 経由で本体 lib 全件を実行し
  21448 件すべて成功 (`e20097823`)。実機未確認。
- スマートフォルダは RootReady・install・resident 復帰の検証と ChildReady の旧 root 捕捉より前に終了する。
  session が無い間は保存後の既存 revision 検証で再準備し、session がある間は固定結果を維持する。
  保存後に再利用 metadata のバッジが古く見え得る点は Esc と同じ既存挙動として範囲外。新たな失効・再検索は足さない。

### 2026-11-27: 実入力時刻をクリック判定まで保つ (§1.919、実装・検証待ち)

- 正本: [fullscreen-double-click-close-plan.md](fullscreen-double-click-close-plan.md) §16、実装記録は §16.17。
  Windows の共有入力経路 (eframe の msg hook、egui-winit の timestamp subclass、egui の PointerState) を変更した。
  timestamp subclass の資源は既存 `NativeWindowAllocationLease` に載せ、窓の置換・終了と同じ退役点で外す。
  ROOT の listener replay 後も vendor subclass を最外へ戻し、listener が設置した subclass より先に呼出を claim する。
  detached の述語・窓の選択・viewport 経路・open / close の動作は変更していない。
- 実装者として、処理待ちを物理クリックの長さへ混ぜていた入力の境界を直す構造的修正と判断する。
  呼出枠と不透明な provenance は別の証跡で、再入・保留で元メッセージを証明できない時刻は渡さない。
  別窓の入力履歴を reset せず、閾値・猶予・待ち・追加 repaint で症状を吸収していない。
- 設計の構造的修正への合意は正本 §16.14〜16.16 の記録による (ClaudeCode と独立設計レビュー)。
  独立設計レビュー (Sol xhigh) は r1〜r4 の各回で構造的修正であることに AGREE し、r4 で ACCEPT。
  実装の独立レビュー (実装者と別の Sol xhigh、ClaudeCode が依頼) は r1・r2 とも ACCEPT で、構造的修正であり症状パッチではないことに AGREE (2026-11-27、正本 §16.18)。


### 2026-11-26: 閉じるモードの数え方の区切りと、この pass の押下位置 (§1.900・§1.907)

- 正本: [fullscreen-double-click-close-plan.md](fullscreen-double-click-close-plan.md) §14・§15。F12 の別ウィンドウと共有する
  viewer の入力のうち、閉じるモードの数え方 (`accept_close_mode_clicks`) の受け付け数を 1・2 の繰り返しにする (§14)。
  押下位置をボタンごとに「この pass のそのボタンの最後の押下、無ければ押下中のときだけ `press_origin`」で読む入口
  (`ui_helpers::button_press_origin`) を置き、ドラッグ拡大の和音はこの pass の左の流れを順に処理し、Depth パネルの除外を
  左・中で分ける (§15)。native presenter の popup の外側の押下も同じ入口のボタンを問わない版を使う。
- detached の述語・viewport の経路・窓の所有・open / close の初期化は変更しない。§14 は列の区切りを egui の頭打ちの回数に
  任せていた数え方の前提、§15 は離しで消える値を押した pass の判定に使っていた入力の境界を直す構造的修正であり、
  guard・遅延・再試行・時間切れによる症状パッチではない。前の pass から続く和音のドラッグに同じ pass で離す・押すが入る場合は
  今の結果のまま (§15.2 の範囲外)。
- 構造的修正であることの合意: Codex 独立設計レビュー r1・r2・r3 (GPT-6.1 Sol / xhigh、r3 ACCEPT) と ClaudeCode (設計担当)。
  実装担当 (Codex GPT-6.1 Sol / high) も同じ判断を報告。実装の独立レビュー (実装者とは別の GPT-6.1 Sol / xhigh、
  `2990a608e..ddff279d7`) も、構造的修正であることに合意。

### 2026-11-26: main の未走査呼び出しの継続と全画面の閉じ戻り（§1.853 C・D・E、実装・検証待ち）

判断は `main_folder_history_available()` と `!navigation_scope.is_detached_physical()` に限定し、
detached／投影中の別 context の loader は従来どおり同期とする。`FolderOpenScanPurpose::DirectNavigation` は
同じ呼び出しの引数を保持する boxed continuation となり、context 所有の pane pending が取消・採用・失敗を所有する。
main の待ちは兄弟 context の入力・scan・cache を退役させない。

main の全画面から親へ戻る場合だけ、true-close 前の描画単位を既存 close continuation → navigation へ移し、
同じ要求 ID の `CloseReturn` sequence で保持する。新しい close の受付で待ちを退役させ、
受付済み content-close の teardown では繰り返さない。通常描画に戻っても lock は保持し、採用境界だけで `ViewerExited` とする。
native の対象入力の新規受付と受付済み非同期 continuation も型で区別する。

ClaudeCode の設計合意と、本件の独立設計レビュー r1〜r7（[記録 §6.9〜§6.16](ui-sync-853-plan.md#69-設計レビュー-r1-gpt-61-sol--xhighread-only30ee454c72026-11-26-reject)）は、
走査の判断・close の受付・採用済み teardown・描画資源の所有を各境界へ集める構造的修正であり、症状パッチではないことに AGREE。
この記録はそれらの設計合意を参照するもので、今回の独立実装レビューは未実施。コンパイル・テスト・実機確認も未実施。

### 2026-11-26: 押す・離すが同じフレームのクリックの止めの寿命 (§1.906)

- 正本: [fullscreen-double-click-close-plan.md](fullscreen-double-click-close-plan.md) §13。共有 viewer 入力の
  `FullscreenPrimarySuppression` に「離し済みの流れを、この pass の残りだけ止める」状態 (`ReleasedThisPass`) を足し、
  止めを立てる入口を 1 つ (`App::arm_fs_primary_suppression`、`ctx` の最終の押下を読む) にする。
  `advance_viewer_primary_pointer_frame` は今ある流れへの離しを先に渡し、その後で右ドラッグ取消・F1 を立てる。
- detached の述語・viewport の経路・窓の所有は変更しない。`fs_primary_suppression` は今どおり前面 viewer に 1 つの
  App の状態で、open・close・park・新しい窓・passive の採用での初期化も変えない。離し済みの入力から持続する止めを
  作っていた生成の境界を直す構造的修正であり、guard・遅延・再試行・時間切れによる症状パッチではない。
- 構造的修正であることの合意: Codex 独立設計レビュー r1 (方針に合意、第 1 版は不合意)・r2 (第 2 版全体に合意、
  GPT-6.1 Sol / xhigh) と ClaudeCode (設計担当)。実装の独立レビュー (実装者とは別の GPT-6.1 Sol / xhigh、
  r1 REVISE → r2 ACCEPT、`8a6c2f541..be712caf9`) も、最終版全体が構造的修正であることに合意。

### 2026-11-25: 閉じるモードのフォーカス復帰クリック (§1.899)

- 正本: [fullscreen-double-click-close-plan.md](fullscreen-double-click-close-plan.md) §12。共有 viewer 入力の
  `FullscreenPrimarySuppression` とフレーム判定に抑制理由を持たせ、閉じるモードだけ、フォーカス復帰のみで
  止めた離しを通常と同じに数える。F2 の早期 return も通常経路と候補面・受付・作用の適用を共有する。
- detached の述語・viewport の経路・窓の所有は変更しない。既存の抑制の寿命を維持し、抑制理由を区別せず
  候補から外していた入力所有境界を直す構造的修正であり、guard・遅延・再試行による症状パッチではない。
- 構造的修正であることの合意: Codex 独立設計レビュー r1・r2 (GPT-6.1 Sol / xhigh) と ClaudeCode (設計担当)。
  実装の独立レビュー (実装者とは別の GPT-6.1 Sol / xhigh、`39ae1d3c6..207f247b6`) も ACCEPT で、構造的修正であることに合意。

### 2026-11-25: browser key と OS AppCommand の二重 (§1.864)

- 正本: [次版マウスシーク計画](next-version-mouse-seek-plan.md) §9。全画面と F12 で共有する
  presenter wndproc に、HWND ごとの方向別未組 press FIFO (各 64 件) を追加した。
  pump の Peek / Translate / Dispatch の RAII TLS frame と配送情報を使い、条件を満たす
  AppCommand だけを既存 press と組にして処理済みで返す。HUD と raw XButton の動作は維持する。
- detached の述語・viewport・lifecycle・placement は変更しない。FIFO は既存 WindowState と同じ寿命を持つ。
  同スレッド hook と key-only producer の併用で残る場合は、§9.4 の利用者決定に従う。
- 構造的な修正であることの合意: ClaudeCode (設計・検収) と Codex の独立レビュー (GPT-6.1 Sol / xhigh、
  実装レビュー r8、df123c1bb) が、§9.4 の利用者決定の範囲で「共有 presenter WndProc を単一の入力所有境界とし、
  HWND 寿命の FIFO と pump frame で重複を解く構造的修正であり、症状パッチではない」ことに合意した。
  r6・r7 の設計レビューは、残る場合を理由にこの合意を出していなかった。

### 2026-11-25: 取り込み系の場所の未作成保存先の通知 (§1.862、ブランチ prefs-890)

- [設計 C](prefs-890-857-862-plan.md#c-1862-取り込み系の場所で保存先がまだ無いときの表示) に従い、走査 purpose に `CaptureDestinationNavigation` を追加した。`poll_detached_physical_folder_open` の exhaustive match では既存 `PaneNavigation` と同じ arm に含めただけで、成功時の処理を維持する。detached の述語・viewport・窓の寿命は変えない。要求が文言の意図を所有する変更で、症状パッチではない。設計担当 (ClaudeCode) と独立実装レビュー (Codex gpt-6.1-sol / xhigh、r1 で明示的に同意、r2 ACCEPT) の双方がこの判断に合意した。関連テストは設計担当が実行して成功。

### 2026-11-25: 起動 resolver の main 走査の段階（§1.853、実装・検証待ち）

- 正本: [ui-sync-853-plan.md](ui-sync-853-plan.md) §3.2・§5.3。main の resolver と detached lease 付き
  ブックマークを既存の所有境界で区別し、さらに `main_folder_history_available()` で今の投影 context を確かめる。
  走査を同じ worker に移すことに伴う入力/待機表示/同じ request ID の期限の契約で、症状を隠す guard・delay ではない。
- detached の分類・記述子・viewport・placement は変えない。実装前に §2 を読み、設計 r3 の main 投影と lease 除外を
  実装の根拠とした。受けていない独立実装レビューの合意・検証結果は記載しない。コンパイル・Rust テストは未実施。

### 2026-11-24: 操作のスクリプトはメインウィンドウの context だけで実行・イベント検出する (§1.363、設計の段階。実装はこれから)

- 正本は [operation-script-plan.md](operation-script-plan.md) §3.2「凍結の決まり (detached リワーク) との照合」。キー・リング・右クリック等からスクリプトの操作の並びを実行し、本を開いた・ページが変わった等のイベントでも動く機能。
- detached に触れる範囲: 入口の関数 (全画面のキー処理・`apply_ring_action`・右クリックメニュー) とイベントの検出点 (`render_fs_body`) は、別ウィンドウの context を取り付けている間も走る。本機能は 1 つの利用資格の関数を `run_script_slot` の冒頭とイベントの検出の冒頭の 2 か所から呼び、既存の述語を読むだけで判断する: 今の context がメインか (`projected_viewer_context_id() == viewer_context_main()`、§1.733 と同じ)、全画面の viewer の面では今の viewer の表示先が別ウィンドウか・そこへ切り替え中か (`current_viewer_session_is_detached_or_switching`。F12 の別ウィンドウ表示はメインの context のままでも起きるため)。メインウィンドウの一覧の面はメインの viewer の表示先を見ない。別ウィンドウの述語・viewport・窓の寿命・placement・context の取り付けと bundle の入れ替えは変えない。App に足す状態はメインの context 用で、bundle には入れない。
- 合意: 独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) の r6 では、方針 (メイン専用の所有範囲を既存の context・表示先・遷移の事実で定義する) は「症状パッチではなく構造的な決定」と評価されたが、具体案 (context ID の比較だけ) には合意が無かった。r7 で表示先・遷移の事実を加え、r7 のレビューで合意を得た。レビュー担当の言葉:「r7 が、既存の context・現在の表示先・遷移先・入力面によってメイン専用の所有範囲を定義することは、症状パッチではなく構造的な決定であることに合意します。detached の寿命・placement・取り付けを変更せず、メイン専用状態を bundle 外で保持する方針も、憲法と context 所有規則に整合します。」設計担当 ClaudeCode も、症状パッチではなく「メインウィンドウだけの機能」という所有の範囲を既存の事実で表す構造的な決定であることに同意する。設計の残りの指摘 (detached 以外) を r8・r9 で直し、r9 で ACCEPT WITH CHANGES (文言 1 件、反映済み)。r8・r9 でも合意は変わらないことを確かめた。
- 実装の段 2a (2026-11-25、cd48a44fc・f106e2e3f、ブランチ script-363-impl): 利用資格の関数は `src/app/operation_script_runtime.rs` の `eligibility_from_facts` (125 行) と `operation_script_eligibility` (307 行)。上の既存の述語を読むだけで、一覧の面は表示先を見ない。描画の前と中の区別は呼び出しの引数と戻り値だけで運び、App の pending や bundle の項目を足していない。
  - 段 2a のレビューの P3 (`GridOpenSelected` が開けなかった場合も成功を返す) の修正で、一覧から開く処理の「受け付けたか」を返すために、別ウィンドウへ開く経路の関数にも戻り値を足した。`src/app.rs` の `prepare_detached_context_for_grid_open(_with_admission)` (73038・73050 行)・`activate_existing_detached_viewer_for_grid_open(_with_admission)` (72931・72941 行)・`raise_active_detached_media_for_grid_open(_with_admission)` (72850・72860 行)・`open_grid_item_in_detached_book_context(_classified)(_with_admission)` (69687〜69765 行)・`execute_detached_grid_item_open_plan(_with_admission)` (69799・69810 行)・`open_bookmark_browser_row_with_admission` の別ウィンドウの読み込みの開始 (55246 行〜、`start_detached_bookmark_loading_context` の呼び出し 55359・55452 行)。呼び出し元は `src/app.rs` 2804・74019 行、`src/app/archive_inner_book.rs` 222 行、`src/filename_stack_ui.rs` 2227 行。既存の関数は同じ名前の bool を返す形で残し、`_with_admission` が受付の結果を足して返す。判定の順序 (Remote の拒否 → 既存の別ウィンドウの前面化 → 退避して新しく開く)・早期 return・副作用・非同期の開始の条件は変えていない。
  - 合意: 段 2a の実装の独立レビュー (GPT-6 Astra / medium、read-only、新しい会話) で、初回 (cd48a44fc) は「既存のcontext・現在の表示先・遷移先・入力面でメイン専用の所有範囲を定義する、症状パッチではない構造的な決定」と合意 (判定は別の指摘で REVISE)。修正後の再確認 (f106e2e3f、同じ会話の続き) で、レビュー担当の言葉:「変更範囲は受付結果の伝搬まで広がりましたが、寿命・placement・contextの取り付け・bundleの所有境界を変えず、既存の判断結果を明示する構造的修正です。症状パッチではありません。」判定 ACCEPT WITH CHANGES (この記録の追補だけ)。設計担当 ClaudeCode も、既存の判断の結果を戻り値で明示するだけの構造的な修正であることに同意する。
- 実装の段 2b (2026-11-25、38d42f4c9〜e4447cd07): 全画面の描画の中の入口 (通常・転送のキー処理、secondary 入力のジェスチャー・リング、右ドラッグ、中ボタン、全画面の右クリックメニュー) は、別ウィンドウの context を取り付けている間も走る経路。これらはスクリプトの要求をその場で実行せず、描画の所有 pass (`render_fs_body`) のローカル変数へ返し、末尾の 1 か所で段 2a の利用資格の関数を通して実行する。別ウィンドウの述語・viewport の生成・窓の寿命・context の取り付け・bundle は変えていない。App の pending や bundle の項目は足していない。
  - 合意: 段 2b の実装の独立レビュー (GPT-6 Astra / medium、read-only、新しい会話、対象 e4447cd07、判定 ACCEPT) で、レビュー担当の言葉:「既存の context・表示先・遷移の述語によってメイン専用の利用範囲を定義する構造的な決定であり、症状パッチではありません。今回の差分は detached の述語、viewport、窓の寿命、context の取り付け、bundle の所有境界を変更していません。」設計担当 ClaudeCode も、要求を描画の所有者へ返して既存の判定で実行するだけの構造的な修正であることに同意する。
- 実装の段 3 (2026-11-25、adc256441〜13558102f): native 動画のリング・ジェスチャーの、既存の別ウィンドウの命令へ委ねる経路 (`queue_recognized_detached_right_drag_command` 等) は変えず、`ScriptSlot*` に解決された要求は共通の利用資格の関数で拒否される。native 動画の入口 (キー・Browser キー・XButton・中ボタン・リング) と egui の動画・音楽の表示は、同じ利用資格を通してから実行する。別ウィンドウの述語・viewport・窓の寿命・context の取り付け・bundle は変えていない。App の pending や bundle の項目は足していない。
  - 合意: 段 3 の実装の独立レビュー (GPT-6 Astra / medium、read-only、新しい会話、対象 13558102f、判定 ACCEPT WITH CHANGES、指摘は設計書の文書の P3 だけ) で、レビュー担当の言葉:「今回の触れ方は、既存の context・表示先・遷移の事実でメイン専用の利用範囲を定める構造的な決定であり、症状パッチではありません。detached の述語、viewport、窓の寿命、context の取り付け、bundle の所有境界は変更していません。」設計担当 ClaudeCode も同意する。
- 実装の段 4 (2026-11-25〜26、c7627e6fc〜47fdcb264): イベントの検出はメインの context だけで行う。基準・覚えておく本の構成の `Arc`・フレームの番号 (ROOT の `cumulative_frame_nr_for`)・時刻は App 側に置き、bundle に入れない。取り付け中の別の context からの検出は、基準を更新する前に共通の利用資格で拒否する。別ウィンドウの述語・viewport・窓の寿命・context の取り付け・bundle は変えていない。
  - 合意: 段 4 の実装の独立レビュー (GPT-6 Astra / medium、read-only、1 回目は新しい会話・対象 cf856ebba、3 回目の 47fdcb264 で ACCEPT) で、レビュー担当の言葉 (1 回目):「既存の context・表示先・遷移の述語でメイン専用の所有範囲を定める構造的な決定であり、症状パッチではありません。」3 回目も「既存の所有境界に沿う構造的な決定であり、症状パッチではありません。今回もdetachedの述語・viewport・窓の寿命・contextの取り付け・bundleは変更されていません。」設計担当 ClaudeCode も同意する。
- 実装の段 5 (2026-11-26、4d8bfbf93〜9e46c1127): 環境設定のページ・設定の確定との接続・状態の写し・App が持つ loader の中のファイルの worker (読み込み・開く・既定に戻すを 1 本の FIFO)。別ウィンドウの述語・viewport・窓の寿命・context の取り付け・bundle には触れていない。読み込みの状態は段 1 から App が持ち bundle に入れていない (変わらない)。
  - 合意: 段 5 の実装の独立レビュー (GPT-6 Astra / medium、read-only、新しい会話、2 回目の 9e46c1127 で ACCEPT) で、レビュー担当の言葉 (1 回目):「段5はApp所有のloader内でファイル要求を直列化し、環境設定から接続する変更です。別ウィンドウの述語・viewport・寿命・context取り付け・bundleを変更せず、段1〜4の利用資格も維持しています。症状を隠す追加条件ではなく、既存の所有境界を保つ構造的な決定です。」設計担当 ClaudeCode も同意する。
- 段 4 (イベント) の実装の後に独立レビューを受け、結果をここに足す。

### 2026-11-26: 3D 写真・スライドショーのキーの受付条件を判定の関数にし、操作のスクリプトと共用する (§1.363 の v5.9.0 の追加)

- 正本は [操作のスクリプトの設計](operation-script-plan.md) §17.2。`FsDepthParallax`・`FsSlideshow` をスクリプトの許可リスト (種別 A、イベント不可) に足すため、
  `ui_fullscreen.rs` のキーの受付の条件を純粋な判定の関数 (`fullscreen_depth_input_allowed`・`fullscreen_slideshow_input_allowed`・`fullscreen_slideshow_view_allowed`) にした。
  キーは consume・条件の評価・実行の位置を 1 つも動かさず、式を関数の呼び出しに置き換えただけ。スクリプトは共用の入口 (`apply_fullscreen_shared_key_action`) で同じ判定を評価し、
  同じ本体 (`toggle_depth_parallax`・`toggle_fullscreen_slideshow`) を呼ぶ。スクリプトの実行は今までどおりメインの context だけ。
- detached の述語・viewport の選択と配送・窓の寿命・context の取り付け・bundle は変えていない。guard・delay・retry・一括 reset・silent fallback は足していない。
  同じ判定は別ウィンドウの viewer のキーからも、その viewer の値で評価される (今と同じ)。
- 合意 (設計の段階): 設計担当 ClaudeCode と独立設計レビュー (GPT-6 Astra / medium) は、条件の評価の時点を保つ形なら症状パッチではなく構造的修正であることに合意。
  レビュー担当の言葉:「§17.2 は、上記2の条件評価時点も保存する形なら、既存の context 所有を維持した実行入口の共用化であり、症状パッチではなく構造的な修正であることに明示的に同意します。」
- 合意 (実装): 独立実装レビュー (GPT-6 Astra / medium、対象 `521accf85..9e71c99f1`) で ACCEPT。レビュー担当の言葉:「主張に明示的に同意します。
  §11 の2026-11-26記録と実装は一致しています。前半は評価時点と context 所有を維持した構造的な共用化であり、症状パッチではありません。後半も App の
  loader と agent 受付に閉じ、detached の述語・viewport・寿命・context 取り付け・bundle を変更していません。」
- 同じ追加の MCP tool `operation_script` (§17.5) は App の loader と agent の受付だけで、detached に触れない (同じレビューで同意)。

### 2026-11-23: ブラウザ閲覧の保存先のフォルダはページ構成の既定を単ページにする (§1.870、設計の段階。実装はこれから)

- 正本は [browser-view-single-page-plan.md](browser-view-single-page-plan.md)。ブラウザから開いた画像が、保存先の月のフォルダの関係のない画像と見開きになる件。
- 変更の内容: 保存先の根の下の実フォルダの一覧は、ページ構成の既定を単ページにする。読み込み・保存の比較・メタデータの再計算・Remote で同じ既定を使う。根の外は変えない。
- detached に触れる範囲: 別ウィンドウの述語・viewport・窓の寿命・placement は変えない。読み込みで確定した「保存キー + 実フォルダの一覧である事実」を、一覧の所有 context の状態として持ち、bundle の入れ替え (`swap_field!`)・fork・★固定 (snapshot) の保存と復元で運ぶ。retire では持ち主の bundle と一緒に消える。
- 合意: 独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) を 5 回受け、5 回目 (`74a76e17a`) で ACCEPT。凍結の決まりの点の合意は 1 回目から毎回あり。5 回目のレビュー担当の言葉:「読込元の事実を一覧の所有 context とともに運ぶ案 A は、detached の述語・viewport を変更せず、既定と保存比較の整合を保つ構造的修正であり、症状パッチではない。」設計担当 ClaudeCode も、症状パッチではなく原因 (既定値の決定の境界) に対応する構造的な修正であることに同意する。
- 実装の完了時に独立レビューを受け、結果をここに足す。

### 2026-11-24: ブラウザ閲覧の保存先のフォルダでは「末尾に表紙を添える」の全体の既定を OFF として扱う (§1.884、設計の段階。実装はこれから)

- 正本は [browser-view-single-page-plan.md](browser-view-single-page-plan.md) §10。保存先の月のフォルダで表紙ありの見開きを選ぶと、関係のない最初の画像が末尾に表紙として添えられる件。
- 変更の内容: デスクトップの実効値の関数と Remote の実効値の計算で、保存先のフォルダなら全体の既定を OFF にする。本ごとの選択の優先と保存してある値は変えない。共有の入力 (全体の値・保存先の根) が変わったときの表示の無効化を 1 つの入口にまとめ、根の変更のときは、読み込みの事実 (実フォルダの key) が保存先の下かどうかが古い根と新しい根で変わる context だけを無効化する。
- detached に触れる範囲: 別ウィンドウの述語・viewport・窓の寿命・placement は変えない。判定は §1.870 で context ごとに運ぶようにした `spread_presentation_source` と本ごとの選択を使い、窓の種類を見ない。停めた束の表示の無効化は既存の処理と同じ中身。
- 合意: 独立設計レビュー (GPT-6.1 Sol / xhigh、read-only) を 3 回受け、3 回目 (`d0f6e47c0`) で ACCEPT。凍結の決まりの点の合意は 1 回目から変わらない。レビュー担当の言葉:「読込元の事実と現在の保存先設定から共通の実効値決定境界で全体既定を解決する本方針は、detached の述語・viewport・窓の寿命・placement を変更しない構造的修正であり、症状パッチではない。」設計担当 ClaudeCode も、症状パッチではなく原因 (本の規則を本でない保存先のフォルダへ当てていたこと) に対応する構造的な修正であることに同意する。
- 実装 (`92f8be392`) の独立レビュー (GPT-6.1 Sol / xhigh、実装者とは別の会話) は 1 回目で ACCEPT。レビュー担当の言葉:「読込元の事実と現在の共有設定から実効値と無効化対象を共通の境界で決める本実装は、detached の述語・viewport・窓の寿命・placement を変更しない構造的修正であり、症状パッチではない。」停めた束の表示の無効化の関数は、引数で対象を選ぶ形になったので、`viewer_context_audit` の A4 の許可リストの署名を合わせた。

### 2026-11-23: コレクションの一覧の要求の印が今の context のものかを読み取りで確かめる (§1.851、viewer_context_audit A4)

- `ContextRef::collection_grid_request_stamp_is_current` (`b5057ecca`、§1.851「見つからない項目をすべて外す」) も、A4 の許可リストに未登録だった。§1.818 の 3 件と同じ CI の実行で落ちた。
- 関数は読み取りだけ。mount 中または退避中の、その context 自身の `top_level_grid_view` と items の世代を、要求の印と照らす。mount も変更もしない。既存の `grid_scroll`・`page_overview_view` と同じ種類の読み取りの投影なので、許可リストに足した。
- §1.851 の作業時には、「症状パッチではなく構造的修正」への独立レビューの合意が取られていなかった。設計担当 ClaudeCode は、読み取りだけで detached の述語・viewport の経路を変えないので、凍結の決まりの対象外と判断した。
- 独立レビュー (GPT-6.1 Sol / xhigh、read-only、HEAD `1f395db46`、2026-11-23) で合意 (指摘なし)。
  - 確かめた範囲: 関数本体、App 側の判定 (`collection_grid.rs`)、`collections.rs` の呼び出し元。
  - 確かめた点: 印が古いときは受付の中止・取消を利用者に通知し、他の context や窓を変えない。
  - `b5057ecca` が `viewer_context_registry.rs` に入れたのは、この関数の 17 行だけ。
  - レビュー担当の言葉:「対象 API は所有 context の一覧状態を mount せず照合する読み取り専用関数であり、古い削除要求も通知付きで拒否するため、detached 周りの症状パッチには該当しないと独立レビューで合意した。」

### 2026-11-22: ブラウザから重ねて開く窓 (§1.818 段 2) の着手前の合意 (計画の段階。実装はこれから)

**変更の内容** (正本は [browser-to-miv-plan.md](browser-to-miv-plan.md) §9 と [browser-to-miv-impl-plan.md](browser-to-miv-impl-plan.md))

- 拡張「mIV で見る」から、ブラウザの表示領域に重ねる位置を持った開く要求 (`BrowserOverlay`) を、既存の activation チャネルへ型付きで入れる。
- 段階 2: 開く要求が、フォルダの履歴の復元を待つ間も一覧の選択と表示の意図を持つ。通常の 2 重起動でも、復元が選択を前回の項目へ戻し、F12 の連動窓が前回の画像を開き直し得る経路があり (計画 §1、コードからの判断で実機では未確認)、同じ直し方で直る。
- 段階 3: 窓の用途 (`Normal` / `BrowserView`) を `DetachedWindowRuntime` に置き、閉じる処理の始めで用途と理由を値 (`DetachedCloseOwner`) として捕捉して、位置の保存とメインへの focus を決める。F12 は `toggle_detached_viewer_mode` の入口で、対象の窓の用途から断る。
- 段階 4: 連動窓は window ID を確保した後・通常の種を確保する前に、要求の位置を種として渡す。複数ウィンドウは loading と materialized の両経路で種と用途を渡す。既存の連動窓は型付きの「ブラウザ窓への置換」で閉じて作り直す。トレイからの復帰は可視性を既存どおり全部戻し、focus / raise だけを型付きの方針で分ける。
- 段階 5: 新しい pipe `mImageViewerBrowserView_v1` を既存の受付へ合流させ、core の起動競合の経路も同じにする。activation event は立てない。

**detached に触れる範囲と、憲法 §2 との照合** (計画 §3)

- §2-1: HWND の同定は既存の allocation / window lease のまま。拡張の矩形は placement の入力だけ。
- §2-2: 再生成は受理した要求による明示的な置換だけ。geometry を契機にしない。
- §2-3: App に detached の bool / Option を足さない。意図は要求と continuation、用途は runtime、終了方針は捕捉した値。
- §2-4: 生成時の種と既存の runtime placement を使い、新しい保存先を作らない。`BrowserView` は位置の保存から外す。
- §2-5: 要求 ID・context・世代・item identity・window lease で判断し、時間窓を使わない (試作の時刻による期限は移さない)。
- §2-8: 既存の F11 / F12 / park / 複数ウィンドウのテストは弱めない。

**合意**

- 独立レビュー (GPT-6.1 Sol / xhigh、read-only、設計書のレビューと同じ担当) を計画に対して 2 回受けた。第 12 回: 段階 2・3・5 は合意、段階 4 は不合意 (トレイ復帰で root だけを戻す案が、既存の可視性の復帰まで抑えていた)。段階 4 を「可視性は全部戻し、focus / raise だけを分ける」に改め、第 13 回で合意、計画は ACCEPT。
- レビュー担当の言葉 (第 13 回): 「段階4は既存窓・presenter の可視性復帰を維持し、focus／raise だけを既存の復帰 owner の型付き方針で分けています。症状パッチではなく構造的変更として合意します。」
- 設計担当 ClaudeCode も、段階 2〜5 は症状パッチではなく、所有の境界を型で表す構造的な変更であることに同意する (2026-11-22)。
- 各段階の実装の完了時に、実装が計画どおりかを独立レビューで確かめ、ここに結果を足す。
- **段階 2 の実装 (2026-11-22、`af98859b9`・`8b9e480fe`)**: 独立レビューで ACCEPT、凍結の決まりの構造的変更 (実装) にも合意。直す前のコード `5982ed756` に再現テストだけを入れて流し、F12 の連動窓で、2 重起動で開いた画像の後に履歴の復元が一覧の選択を前回の画像へ戻し、同期で連動窓が前回の画像を開き直すことを確かめた (テスト上の再現、実機では未確認)。ふだんの起動の変化の洗い出しで見つかった退行 2 つ (履歴のスクロール・保留中のファイル操作の自動チェック) は `8b9e480fe` で戻した。
- **段階 3 の実装 (2026-11-22、`5f631f116`)**: 独立レビューで ACCEPT、凍結の決まりの構造的変更 (実装) にも合意。用途は生成時に固定、終了は削除の前に捕捉した `DetachedCloseOwner` の値で決め、F12 は対象の窓の用途で共通の入口とメニューが断る。`Normal` の既存の経路に退行は見つからなかった。関連テスト 156 件成功。
- **段階 4 の実装 (2026-11-22、`b92b6e243`・`d6623e62c`)**: 1 回目は REVISE で不合意 (P1: 前の linked 窓の置換による終了が、新しく作った DirectMedia reader の一覧を戻して要求の画像を開けなくする。新旧の reader の所有境界が成り立っていない)。前の reader の終了を新しい reader を作る前に完了させ、要求を保って引き継ぐ形に直し、2 回目で ACCEPT、凍結の決まりの構造的変更 (実装) にも合意。関連テスト 190 件成功。本体 lib の全件 19,659 件は `b92b6e243` で成功 (P1 の修正の前)。
- **段階 5 の実装 (2026-11-22、`6c07dc523`・`fb20fbbe5`・`201f8fdb6`)**: 構造 (要求を既存の受付の所有へ合流させる) には 1 回目から合意。通信の終端で P1 (応答の直後の切断が未読の応答を捨てる) と P2 (接続を保持するクライアントに上限が無い) を直し、3 回目で ACCEPT・合意。launcher のテストは release の入力が要るため段階 6 の後に流す。
- **viewer_context_audit A4 への登録 (2026-11-23、v5.6.0 の公開後)**: 段階 3 の `retire_context_with_close_owner`・`close_and_retire_context_with_close_owner` (`5f631f116`) と、段階 4 の `fork_materialized_still_context_with_seed` (`b92b6e243`) が、A4 (公開 API の fingerprint) の許可リストに未登録だった。push 後の CI の監査で落ちた。
  - 段階の作業の検証に、この監査が入っていなかった。監査はローカルのスクリプト (test-focused / test-lib-full / test-full) にも、各段階の指示書にも無い。CI でしか動かず、ブランチは push しなかったので、master の push まで誰も流さなかった。
  - 関数の中身は上の段階 3・4 の合意の範囲のままで、変えていない。fingerprint と理由だけを許可リストに足した。
    - `*_with_close_owner`: 捕捉済みの終了方針を受ける入口。既存の `retire_context` / `close_and_retire_context` は、捕捉してから委譲する。
    - `fork_materialized_still_context_with_seed`: 新しい context だけを 1 回 mount して、自分の窓を種で結ぶ。

**段階2の実装引き継ぎ (2026-11-22、検証・独立レビュー待ち)**

- 要求の相関 ID・表示意図・明示選択を `external_open.rs` の型に置き、既存の startup／navigation／sidecar／composition owner で表示の確定境界まで運ぶ。App の追加フラグ、時間窓、HWND／geometry／placement の判定変更はない (§2-1〜5)。独立 context への既存 handoff は要求を保持し、routing origin だけを変更する。
- 履歴を適用してから連動 sync を止める症状パッチではなく、復元 owner の context・世代・item identity 検証後に明示対象を選択の正本とする。取消・close・error・対象消失は既存の要求退役へ合流する。DirectMedia の close 取消も同じ owner の処理に含めた。
- linked F12 の選択／表示／sync stamp、同一パスの相関、待機の取消・置換、sibling の generation／cancel／channel／cache／window binding の回帰テストを追加。既存 detached テストは削除・弱化しない (§2-8)。ビルド・テストは設計担当の共有実行枠へ引き継ぐ。窓の用途・終了方針・overlay の表示分岐は段階3・4で実装する。

段階2の追加修正では、カーソルを明示要求に保ちつつ履歴スクロールと操作結果のチェック付与を復元する（[実装計画の追加記録](browser-to-miv-impl-plan.md)）。既存の復元 owner の効果を分ける変更で、sync を抑止する分岐、App の追加フラグ、HWND／placement の変更はない。activation 受付から連動窓の sync・close までを一本で通すテストを追加し、元の characterization の各不一致点で要求画像が維持されることを assert する。今回のビルド・テストは引き継ぎ待ち。

**段階3の実装引き継ぎ (2026-11-22、検証・独立レビュー待ち)**

- 合意した構造のまま、用途を runtime の生成時だけ設定し、終了前の window lease・用途・型付き理由を `DetachedCloseOwner` に捕捉する。active の入力・描画前と passive の一括終了前の値を teardown／finalizer に運び、削除後の runtime の有無から方針を推測しない。
- §2-1・2: HWND 同定・geometry・再生成条件は変更しない。§2-3: App の detached field は増やさず、用途は runtime、終了はローカルな所有値に置く。§2-4: 保存は既存 runtime 除去の一か所に保ち、BrowserView だけを除く。§2-5: lease と型付き理由で決め、時間窓を追加しない。
- §2-6・7: 新しい症状に対する補修は行わない。native 動画の F12 の理由も型で運ぶため、計画の範囲表以外では既存 transition effect と native 消費側だけを更新した。順序や待ちは不変。§2-8: 既存テストを維持し、Normal／BrowserView の表・早期除去・passive・F11・F12・sibling の回帰テストを追加した。
- F12 の拒否は共通入口で切替対象 lease の用途から行い、メニューも同じ判定を使う。位置保存と focus の所有境界の変更であり、症状パッチではない。Normal の保存・既存の idle focus・F11・F12 は維持する。実行結果と独立レビューの合意は未取得で、設計担当へ引き継ぐ。

**段階4の実装引き継ぎ (2026-11-22、検証・独立レビュー待ち)**

- 合意済みの用途・位置の組を linked／loading／materialized の生成境界へ渡す。linked の置換は `BrowserReplacement`、独立窓は既存の park／fork／loading を使う。F12 OFF の連動は実 runtime の BrowserView＋linked 所有で維持し、設定は反転しない。
- §2-1・2: HWND の同定は従来の lease のまま、再生成は受理済み要求による明示置換だけ。§2-3・4: App の field・位置の保存先を追加せず、用途は runtime、seed はローカル生成値に置く。§2-5: 要求の意図・context・window identity で分岐し、時間窓は追加しない。
- トレイ復帰は第12回レビュー後の形を維持する。可視性は root・retained viewport・全 native presenter で既存どおり戻し、型付き方針で focus／raise だけを分ける。旧配置待ち show の focus だけも新しい受付へ所有を渡し、可視性・最大化・配置待ちは捨てない。`tray.rs` の保存済み位置の復帰にも同じ方針を渡した。
- §2-6・7・8: 実機症状への補修や別機能の警告整理は行わない。既存テストは維持し、通常要求／F12 OFF／生成経路／拒否の前面化／旧窓・sibling／3D退役を検査する回帰を追加した。GPU を作るテストは gpu_tests 配下に置いた。表示・focus の所有境界を型で表す変更で、症状パッチではない。実行結果・独立レビューの判断は未取得。

段階4のテスト失敗に対する修正では、BrowserOverlay の旧reader終了が選択を旧画像へ戻した後、新しい明示要求が選択を確定する順序に直した。close側のカーソル復元を止めるguardや二重の選択書き戻しは加えない。表示公開前の所有引き継ぎを修正するもので、通常要求・利用者closeの動作、Appのfield、時間窓、viewport同定・位置保存は変更しない。失敗したassertを維持・強化し、旧MainWindow／Fullscreen／BrowserViewの終了と後続syncを検査する回帰を追加した。設計担当から修正前の182件中181件成功・1件失敗の報告があり、今回の再検証は引き継ぎ待ち。

**段階4の独立レビュー P1 修正 (2026-11-22、再検証・再レビュー待ち)**

`b92b6e243` は設計担当から lib 全19,659件成功の報告があったが、独立レビューは REVISE、実装への構造合意は保留。新 DirectMedia reader の構築後に旧 linked 窓を終了する順序が、新旧 reader の所有境界を破っていた。

レビュー・設計担当が指定した方針どおり、sidecar continuation と即時 action の2つの構築入口を共通化した。対象パス・準備済みメタデータ・要求を値で保持し、BrowserOverlay の旧 reader の終了／park を先に完了してから、終了後の一覧で新 reader を構築する。MainWindow／Fullscreen／BrowserView の同じ置換にも適用する。元一覧を復元する既存 close の処理や Preferences の順序は変更しない。

引き継ぎ済みの要求は `ViewerOpenOrigin::MainPrepared` として、相関 ID・意図・選択所有を保って既存の hydration／表示確定へ運ぶ。新 reader を閉じ直す二重 handoff を防ぐ所有状態であり、App の bool／Option や時間窓は増やさない (§2-3・5)。HWND 同定・再生成条件・placement 保存先は変更しない (§2-1・2・4)。元一覧復元の条件追加ではなく構築境界の順序を直し、既存テストを維持したまま activation からの回帰と即時入口・相関・通常順序の回帰を追加する (§2-6〜8)。今回のビルド・テストは設計担当へ引き継ぐ。実装の構造合意は再レビュー待ち。

P1 修正の再検証は設計担当から190件中189件成功・activation 回帰の close 後一覧検査1件失敗の報告があった。原因は、viewer teardown の完了を帰り先一覧の非同期復元の完了と誤認したテスト側の確認境界。製品の close／restore は変更せず、既存の履歴復元完了 helper を通してから同じ PNG assert と元一覧への完全一致を検査するよう修正した。assert の弱化・製品への待ちや guard の追加はない。今回のテスト修正の再実行・独立レビューは引き継ぎ待ち。

**段階5の実装引き継ぎ (2026-11-22、ビルド・テスト・独立レビュー待ち)**

- 新 pipe／CLI の共通 crate から既存の activation channel と InitialStartup へ BrowserOverlay の要求を運ぶ。listener は `ActivationOpenPath::received` で Remote 所有と受信順を捕捉し、既存の最新一件・保留・破棄・拒否の owner に渡す。App の detached 用 field は増やさない (§2-3)。
- 起動済み launcher と mutex 競合で後着になった core の双方を専用の終端分岐へ接続した。版・channel 配送までの応答を確認し、旧 open-path pipe／activation event／別 core への fallback と再試行を持たない。接続した server PID へ送信前に前面化の許可を渡し、未起動 core の spawn 後も child PID へ渡す。失敗はログに残す。host の spawn は段階6で接続する。
- listener の寿命は ActivationListener の service owner に置き、接続・読込・書込の全待ちを永続 stop event で解除する。これは transport の停止所有であり、detached の競合を隠す待ち・時間窓を追加するものではない (§2-5)。PID／許可は注入でき、テストから desktop は変えない。
- HWND 同定・viewport 経路・再生成条件・用途・placement 保存先は変更しない (§2-1・2・4)。段階2〜4で合意した要求の型へ入口を繋ぐ構造変更であり、症状 guard は足さない (§2-6・7)。既存テストを維持し、新規19件と通常の起動・MCP・名前空間の回帰を引き継ぐ (§2-8)。cargo は最後の fmt 以外実行しない。実装に対する構造合意は再レビュー待ち。

**段階5の独立レビュー P1 修正 (2026-11-22、再検証・再レビュー待ち)**

`6c07dc523` の独立レビューは、既存の受付 owner に要求を合流させる構造には合意、応答を即座の切断で破棄し得る通信終端の P1 で REVISE。応答後は stop で解除可能な overlapped read で client の close を待ち、その後に切断する。終了待ちに期限や FlushFileBuffers は使わない。

単一 instance の受付 loop を EOF 待ちで塞がないよう、次の待受を確保してから接続を worker に引き渡す transport owner に集約した。接続ごとの reader／reply／close はその worker が持ち、共通 stop で native operation を解除し、全 worker を join してから listener を終える。既存の DACL と要求受付 callback を使い、App field・viewport／HWND の同定・用途・placement・activation event は変更しない。実 pipe の遅延読込・次の受付・client close・stop の回帰を追加し、既存テストを維持する。通信終端の所有境界の修正であり、detached の時間窓や症状 guard ではない。今回のビルド・テスト・P1 再レビューは引き継ぎ待ち。

**段階5の独立レビュー P2 修正 (2026-11-22、再検証・再レビュー待ち)**

`fb20fbbe5` の独立レビューでは応答保持の P1 は解消、構造に合意。保持 peer の資源量が無制限な P2 には、設計担当の指定どおり固定4件の上限を置いた。容量と寿命は `PeerWorkers` の JoinHandle 集合が持ち、受付後に終了済み worker を回収してから判定する。満杯の接続は応答・worker・activation を作らず切断し、待受 instance を再利用して listener を継続する。まれな失敗として既存の client の失敗通知に合流し、再試行・待ち行列・設定項目は足さない。停止とエラー時は同じ owner が全 worker を stop／join する。

実 pipe で上限の拒否・listener 存続・close 後の枠の回収を検査する2回帰を追加し、既存の停止回帰は4件保持へ強化した。P1 の期限なし・停止可能な EOF 待ちは維持する。App field・viewport／HWND の同定・用途・placement・既存の activation event に変更はない。transport の資源所有に上限を置く変更であり、時間窓や症状 guard ではない。今回のビルド・テスト・P2 再レビューは引き継ぎ待ち。

P2 修正の再検証は設計担当から共有 crate の17件中16件成功・手動の枠回収テスト1件失敗、本体 lib の127件成功の報告があった。テストが再利用 instance の接続待ちを始める前に client open を行っていた確認手順の誤りであり、製品コードは変更しない。テストは OS の待受状態・connect 完了・client thread の join で順序を確定し、worker 終了は既存の is_finished を使う形に修正した。sleep・再試行・assert の弱化、製品への時間窓や追加状態はない。今回のテスト修正の再実行は引き継ぎ待ち。

### 2026-11-21: 絞り込みの変更で一覧を読み直さない・AI の絞り込みを一覧全体の取得の証明へ (§1.835、実装済み・自動検証済み・実機未確認)

**変更の内容**

- 自動更新の判定 key (`folder_projection_key_with_presentation`) から facet を外す。
  - facet は行の記録の後の表示投影で、行を作る条件ではない。
  - それでも key に入っていたので、facet を変えるたびにフォルダ全体の読み直しが走り、範囲指定のメニューが 1 文字目で閉じていた。
- 読み直しが隠していた、AI モデル・ツールの絞り込みの取得不足も同時に直す。
  - 修正前は、絞り込み後の一覧だけを取得し、完了を一覧全体で 1 つの状態から推していた。
  - 長さ (§1.762) と同じ「一覧全体の走査 + 取得の証明」へ移した。
- 評価フィルタの解除で未取得の画像が消える既存の不具合も段階1テストで再現し、同じ修正対象とした。

**detached に触れる範囲**

- `viewer_context_registry.rs:5159` の fork は key を計算し直すだけで、コードは変えない。変わるのは関数の意味だけ。
- §1.762 で登録した `duration_scan_proof` を、`listing_meta_scan_proof: Option<ListingMetaScanProof>`へ置き換えた。
  - 証明は`generation`・`items_len`・`ListingMetaRequirements { duration, ai }`を持つ。
  - 既存の登録 (構造体・初期化・swap・fork) の型と名前を揃え、所有の分類は変えない。
  - fork 先は空、元 context が保持する。
- 変えないもの: detached の述語・viewport の選択・配送・HWND・placement・bundle の所有と交換。

**合意**

- 独立設計レビュー (gpt-6.1-sol / xhigh、read-only) を 5 回受けた。
  - r1〜r5 のすべてで「STRUCTURAL: AGREE」、r5 で「VERDICT: ACCEPT」。
  - レビュー担当の言葉 (r1): 「キーから不要な facet を除く変更自体は、誤った失効条件の生成元を直す構造的修正であり、症状パッチではないことに同意します。」
  - r3 では、証明を metadata cache と同じ context に置き、swap で移し、fork 先を空にする方針も、症状パッチに当たらないとした。
- 統括 ClaudeCode も合意した (2026-11-21)。判断は「案 A は誤った失効条件と取得の持ち主の食い違いを根本で直すもの」。
- 設計担当 ClaudeCode (worktree `range-filter-835`) も同意する。

**参照**

- 正本は [facet-projection-key-835-plan.md](facet-projection-key-835-plan.md)。
- 段階2はkeyからfacetだけを除外し、段階3は既存details-meta ownerへ統合証明・要件snapshotを接続した。
  要件の和・未証明条件の不適用・停止時の有効証明保持・AIメニューの停止保持を同じ契約とする。
- 段階1の21本は設計担当の実行で緑5・赤16 (正本§10.1)。
- 段階3の関連テストと lib 全件は、設計担当の実行で緑 (正本§10.3・§10.4)。lib 全件は 5498fd963 で 19418 本。
- 独立実装レビュー (gpt-6.1-sol / xhigh): 1 回目は REVISE (P2 2 件・P3 1 件)。修正後の再レビューで「VERDICT: ACCEPT」「STRUCTURAL: AGREE」。
  - 1 回目の言葉: 「registryの製品差分は型・名前の置換で、所有分類・detached述語・viewport／host／placement／bundle交換の変更はありません。」
  - 再レビューの言葉: 「所有境界と既存機構に沿う構造的修正という判断も維持します。」
- fork 先の証明が空であることは registry のテスト (`viewer_context_registry.rs:66`・`:111`) で検査する。
- 実機動作は未確認 (サブ PC の確認を予定)。
- 静的レビューのP2は設計担当が正本§4.2.2-10の追補として採用し、表示集合の拡大時に新たな行の
  通常列を既存の予算付きAllRequirementsで補充する形へ実装した。全体proof・cache・停止状態を保持し、
  追加のcontext状態・owner・UI全走査・I/Oや、detachedの述語・viewport経路の変更は加えない。
- 収録版は v5.6.0 (利用者決定)。

### 2026-11-20: ページ内スクロールの拡張（§1.823〜§1.826）

補間のbundle追加・swapと型付き着地の配送を追加した。**検証は未実施**。
実装時に判明した保留境界と設計追補、実装・検証状況は
[実装記録](fullscreen-scroll-page-turn-plan.md#11-実装記録)を参照。

[拡張設計 r3](fullscreen-scroll-page-turn-plan.md) §2〜5 と独立設計レビュー ACCEPT に沿う拡張。
detached の述語・viewport の選択／入力配送・HWND の取得／配置／寿命は変更しない。
既存の viewer context の所有境界へ補間を載せ、送りの要求へ型付きの着地引数を運ぶだけとする。
補間は `ViewerContextBundle` と一緒に swap し、兄弟 context の一時 mount では変更しない。
描画済み単位・幾何・倍率・配送先 `ViewportId`・時刻を照合して失効し、補間中だけその viewport へ再描画を要求する。
独立実装レビュー r3 後の規則では、開始時刻は未確定を持ち、配送先の描画passでだけ確定・期限判定する。入力は時刻を読まない。
目標の差し替えには最後の実描画panを使い、開始済みならその描画時刻も開始時刻へ引き継ぐ (r4の連続入力停止の修正)。panと時刻は同じ描画条件で対として記録する。
このpan・時刻も同じ補間オブジェクトに属するため、既存bundleの補間slotごとswapされ、兄弟へ漏れない。
論理位置は入力直後から最終位置のため、他の入力・保存・端の判断へ途中位置を混ぜない。
着地は `FsPageNavRequest` と入場までの型付き引数、および既存の保留保持者へ所属させる。
本の構成確認・サイドカー・コレクション直下の非同期送りも保持した着地で再開し、
コレクションの送りの蓄積は既存の一致条件に `page_landing` の一致を加える。
別の移動・スライドショー・兄弟 context へ暗黙の一時指定を残さず、取消は保持者の既存規則に従う。
`LoadFailed` の例外は描画の印だけを置き換え、面・items 世代・紙めくり演出／送り待ちの拒否条件は保つ。
演出中は送りを発行しないため、紙めくり継続へ着地は追加しない。
設計担当と独立設計レビューは、既存の配送と context swap 内の構造的な拡張であり、
detached の症状パッチではないことに合意した（設計 §10）。実装・検証の記録は同設計書に集約する。

### 2026-11-20: 生イベントのホイールの持ち主が egui の平滑化の残量も終える (§1.827 候補 F)

egui は Line/Page 単位のホイールを内部の残量に積み、約 0.25 秒かけて吐き出す。その間は毎 pass 即時の再描画を要求する。
mIV の生イベントの持ち主は、イベントとその pass の delta だけを消し、残量を残していた。そのため、ノッチごとにリフレッシュレートで何も変わらない描画が続いていた。
`wheel_input::finish_raw_wheel_consumption` を新設し、次の持ち主が、ホイールのイベントを実際に取り除き、その pass にホイールが残っていないときだけ、既存の `InputState::discard_pending_scroll()` を呼ぶようにした。
- 一覧 `process_scroll`
- 全画面のホイール処理 (通常と後回しの合流、detached 動画の二重処理防止を含む)
- ナビゲーター
- 筆の太さ
- 音楽の Ctrl+ホイール
- 動画のシーク列とそのメニュー
- 音声トラックのポップアップ

ポップアップと背面への素通し防止 (`consume_popup_wheel_input`) は、ScrollArea が残量で動くので今のまま保つ。
detached の host viewport でも同じ消費点を通るが、変えたのは既存の消費点での残量の終え方だけである。detached の述語・viewport の選択・配送・context の所有は変えていない。
捨てる処理は viewport の InputState 全体に効く。別の viewport には効かず、同じ viewport の別の持ち主へは「ホイールが残っていれば捨てない」で効かせない。
設計担当と独立レビュー (Sol / xhigh、実装前と実装後) の双方が、「消費した持ち主の境界で使われない平滑化を終える構造的修正であり、guard・delay・repaint 抑止の症状パッチではない」ことに合意した。
設計は [wheel-smoothing-tail-plan.md](wheel-smoothing-tail-plan.md)。回帰は `wheel_input.rs`・`wheel_frame_tests.rs` (子 viewport の破棄が root の次 pass を変えない検査を含む)・`in_page_scroll/handler_tests.rs`・`app/tests.rs`・`render_core.rs` の各テスト。実機の F12・複数窓の確認は未実施。

### 2026-11-20 §1.830 全画面の「…」から別ウィンドウ表示を切り替える（実装済み・実機未確認）

設計正本は [§1.830 設計メモ](fullscreen-overflow-detached-toggle-830-plan.md)。
既存 toggle の remote → 音声モード → 所有 source-swap の拒否順を保ち、続く経路選択だけを
`detached_toggle_route()` へ切り出す。行の ON / OFF と無効理由も同じ分類から導出する。
静止画の Root 末尾行と native 動画 popup の行を追加し、native command / event・両変換・
ParkedLive の HUD クリック分類・metadata を既存の source epoch / 所有 context 経路へ接続した。
`fs_overflow_panel_state` は App 全体の前面状態のまま保持し、context bundle へ移さない。
行の操作はパネルを閉じてから共通 toggle を呼び、別窓へ開状態を持ち越す組み合わせを作らない。
新しい App の bool / Option / pending、待機・再試行・一括 reset は追加しない。
ClaudeCode と独立レビュアー（実装前 r1 ACCEPT、設計メモ §10）は、既存の所有境界で入口を合流させる
構造的変更であり症状パッチではないことに合意済み。実装後の独立レビュー (Sol / xhigh、2026-11-20) も ACCEPT で、
実装についても同じ判断に同意した。
検証: 関連テスト (detached_overflow / detached_toggle / native_detached / native_more_popup / fullscreen_overflow /
overflow_input_tests / still_window_mode_key_tests / f12 等) 693 件成功、スナップショット 4 枚を更新して目視。
実描画テストは残留所有 (前面の押下所有・一次ボタン抑止) に対象を限り、フォーカス復帰ガードは検証していない (既存の仕組み、変更なし)。
F12・複数窓の実機確認は未実施。

### 2026-11-20 §1.476 タグ欄の検索確定（案 A、実機未確認）

設計担当からの利用者決定に従い、`render_tag_view_bar` の入力変更による検索の受付だけを変更。
`tag_view_edit_waits_for_submit()` を実行境界で読み、main の閲覧中 (開き直し待ちを含む) は Enter・一覧▼・種類変更で
確定する。Enter の通常／フォーカス予約経路は既存の `submit_tag_search_input` に集約する。
閲覧述語の定義・viewport・detached の遷移や ownership は変更しない。
Codex の判断: 入力途中の結果要求自体を作らず確定点へ揃える構造的修正であり、結果採用の guard・
delay・retry による症状パッチではない。単一窓の「このタグで探す」と §2.23 の採用規則は維持する。
設計と採らなかった案は [タグ設計 §5.1](tag-catalog-redesign-plan.md#51-タグビュー-ctrlt--タグツールバーの検索ボタン)。
独立レビュー r1 (REVISE) の P2: 当初使った `projected_viewer_session_open()` は、別の context の動画の
source-swap 待ち (`parked_live_window_id == None`) でも真になり、main の入力ごとの検索を止め得た。
r2 (REVISE) の P2: `fullscreen_idx` だけでは、同じ context の開き直し待ち (deferred reopen) の間に打ち直しで検索が始まり、
検索開始の退役 (`retire_main_list_requests_for_surface_switch`) が開き直しを取り消す。最終形は、既存の
`projected_viewer_session_open()` と同じ項目を `projected_viewer_session_open_for(SourceSwapOwnership)` に移し、
タグ欄だけ source-swap の項目を `current_context_owns_source_swap_pending()` (mount 中の context が持つ場合) で読む。
既存の述語の結果は変えない (`SharedStamp`)。detached の述語の定義は変更しない。
handler 回帰は `src/app/tests/tag_applied_at.rs` の `section1476_` 群。F12・複数窓の実機確認は未実施。

### 2026-11-19: ページ内スクロールの宛先 viewport の矩形を egui と同じ丸めで読む (§1.815)

§1.474 の入力照合が宛先 viewport の content rect を丸める前の `input.content_rect()` で読んでいた。
描画側の `CentralPanel` は egui が `round_ui()` した矩形なので、1/32 point の倍数でない窓では記録と入力が一致しなかった。
`in_page_scroll.rs` の helper `rounded_content_rect_for_viewport` で `Context::content_rect()` と同じ規則に揃え、
入力幾何と前面メニュー照会の 2 か所から使う。detached を含む全 viewport に適用されるが、変わるのは矩形の読み方だけで、
viewport の選択・配送・detached の述語・context の所有と寿命は変えない。一致判定は緩めず、guard・待機・retry・repaint も足さない。
設計担当と独立レビュー (Sol / xhigh) の双方が、症状パッチではなく構造的修正であることに合意した。
Windows backend は safe area を設定しないので、描画側 (`viewport_rect()` 起点の root UI) とも一致する。非ゼロの safe area まで一般化はしない (レビュー所見)。
回帰は実描画経路の `fractional_window_viewport_*` 3 件 (`initial_placement/tests/viewport_input.rs`)。記録はバックログ §1.815。

### 2026-11-19: §1.803 変換書庫source表とrevisionのcontext所有

表紙計画§31の設計担当と独立設計レビューr1〜r3が構造修正として合意した範囲。
`ViewerContextBundle`は`ConvertedArchiveSources`（表＋反映済みrevision）と既存batchを
一緒にswapし、mount後にそのcontextだけがDB変更記録へ追いつく。
管理画面削除時の`invalidate_converted_archive_sources_in_parked_contexts`は撤去した。
通知配布・休眠contextの直接変更を、共有DBの変更記録と所有者自身の使用前追従へ集約するためで、
guard・時間窓・追加repaintによる症状パッチではない。viewport/placement/入力の契約は触らない。
direct-readerの元一覧復元でもsnapshotに対で保存した表を戻して追いつき、素材を照合する。
回帰は実registry mount/swapでrevisionとbatchの保持、休眠中の変更の一度の反映、旧応答の破棄、
兄弟contextへの非波及を検査する。実行結果は表紙計画§31.10に記録する。

### 2026-11-19: context 所有の fs_pan を描画で収める・配送先 viewport の Popup の照会 (§1.806・§1.807・§1.810)

[採択設計（案C）](fullscreen-pan-and-front-menu-input-plan.md)に従い、各contextが通常の完成素材を
描く境界で自身の `fs_pan` と自動初期配置の比較値を確定し、同じlayoutへ最終transformを記録する。
紙めくりの保持素材を選ぶframe（OFFのCompletingと片側だけの保持を含む）は、補正前の束縛照合で一時表示として除外する。
見開きの固定間隔と側は描いたページへ記録する。新しいcontext field、detached述語、viewport経路は追加・変更しない。
キー側は§1.474の配送元／配送先Popup照会をナビゲーションの消費前で共用するだけで、配送は変えない。
入力時だけの制約を描画の所有境界にも適用する構造的修正であり、回転検出・待機・retry・repaintは追加しない。
設計担当の案Cおよび実装前独立レビューr8 ACCEPTの範囲で実装。検証・変更箇所は同設計書§6に集約する。

### 2026-11-18: §1.805 main直接移動のworker走査

設計レビューr1で構造的変更としてAGREEした
[直接移動の設計](direct-navigation-worker-scan-plan.md)に従い、bundle所有の
`FolderOpenScanPurpose`にmain専用の`DirectNavigation`を追加した。
対象はmainのお気に入り・アドレス欄Enter (検索外)・最近開いたフォルダのメニューだけ (r10)。
共通spawnへ呼出元のnavigationを引き継ぎ、purposeはフィールドを持たず、完了はExplicitList・
Navigation ownerとして戻す。Collection物理元・一覧フォルダ・親移動等の同期走査は維持する。
全画面予約の移送・消去は加えず、走査済みパスの再分類省略も撤回する。
既存purposeのcaptureとdetached contextの経路は変更しない。
`start_folder_nav`受付で取り消すのはmainのDirectNavigationだけで、PaneNavigation・
detached用purpose・RequiredFullscreenTarget・CurrentViewOrderRefreshには触れない。
saved-group受付も既知の拒否判定後にDirectNavigationだけを取り消す。
通常nav裁定は拒否された後続でも取消す。裁定外の受理済み後続は、claim成功時のowner_contextがmainの
場合と共通退役 (retained == Paneも含む) で退役する。直接移動の待ちだけを専用の停止理由で識別し、
Esc・スタック切替キーを止める。他の停止理由の挙動は維持する。
共有pendingの開始時刻は待機表示の500 ms猶予にだけ使い、detachedの競合判定には使わない。

### 2026-11-18: sidecar復元Modalの共通表示猶予とroot限定の計装

設計担当ClaudeCodeの方針とCodexの前提確認に基づき、共通helperの表示猶予定数
`SIDECAR_RESTORE_MODAL_GRACE`を100 msから500 msへ変更した範囲を記録する。
通常の待ちが約350 ms、読込直後のフレームが50〜140 msとなる利用者ログに対し、
全viewport共通の表示方針の値を調整したもので、detached固有のguard／delayではない。
detached子viewportから共通helper経由で描くModalの表示時期にも同じ値が効く。
計装はroot viewportの描画だけを数え、子viewportの直接描画・共通helper経由は対象外とする。
detachedのコード・述語・viewport経路は変更しない。新しい待機状態や回復処理も加えない。
症状に応じたdetachedの条件追加ではなく、共通表示方針の調整と計装対象の明確化である。
詳細は[sidecar非同期復元計画](sidecar-import-async-plan.md)のModal表示猶予・計装の記述を参照。

### 2026-11-18: §1.763 コレクション由来の兄弟移動の入力共有

- 合意: 設計担当 (ClaudeCode Opus) の差分確認と、実装者とは別の独立 Sol / xhigh レビュー
  (r1 REVISE P2 → r2 ACCEPT、コミット 8fd817815 + 3410164e3) で、既存の述語・要求所有者を共有する
  構造的修正であり症状パッチではないことに合意した。
- `has_detached_collection_navigation_origin` に既存 Ctrl+上下の Collection return 判定を抽出し、
  Ctrl+上下の全画面 handler とページ一覧の受付で共有する (Ctrl+上下の判定は変更しない)。
  兄弟は ZIP 内 DFS を経由せず、同じ Collection origin / outer request へ渡す。独立物理窓の述語・
  scope・viewport・host・placement の規則は変えない。
- 兄弟移動・ページ一覧の兄弟受付は、既存の surface / navigation_scope / return_to と context 所有者
  (`collection_sibling_navigation_origin_available` / `independent_collection_sibling_navigation_available`)
  で本の移動由来を判定し、★固定・検索の一時一覧が持つ Collection 帰路を由来とみなさない (r1 P2)。
  本体の★固定・検索・ローカル絞り込みの優先順は §1.763 前と同じ。
- Collection の pending と Smart の worker / staged preflight への混在追加入力も既存 owner に集約する。
  新しい detached 状態や pending owner、guard、delay、retry、repaint、reset は追加しない。
  OuterGrid の PhysicalSource 起点には既存の物理 owner を捕捉して検証し、mount 中の context だけが既存処理を実行する。
- 別窓 Collection 本の移動で main と別の別窓の items / generation / pending / lock が変わらない
  handler 回帰を追加する。実アプリの起動・実機確認は本実装作業では行わない。

### 2026-11-18: 3D 写真のままスライドショー（§1.771、設計段階の合意）

3D 中のスライドショーの自動送りを、所有 viewer の描画の後の呼び出しだけで評価する。スライドショーのタイマーを直接呼ぶ 2 か所
(`render_fullscreen_viewport_with_root_input` の描画後と、汎用の入力処理の wrapper `handle_fs_navigation_with_list_order_operation`) に
`SlideshowTimerPass { ViewerRender { viewport, visible } | InputOnly }` を足し、描画 closure の中で取った所有 viewport の id と可視性を運ぶ。
root の `ctx` から可視性を読み直さない。3D でないときは両方で今までどおり評価する。detached の述語・registry・所有者の判定は変えない。
独立設計レビュー (gpt-6.1-sol / xhigh、第 4 回、基点 `8954ef4a4`) と設計担当 ClaudeCode は、入力の処理と描画後の自動処理を区別し
所有描画の時点の事実を渡す構造的修正であり、症状パッチではないことに合意した。実装レビューで同じ主張への合意を取り直し、ここに追記する。
正本は [3D スライドショー設計 §5.7.1](depth-slideshow-plan.md)。

2026-11-18 の実装差分の独立レビュー（Sol / xhigh、§1.771 の実装担当とは別の会話、第 1 回）でも、入力配送と所有描画後の自動処理を
明示的に分け、可視性を描画 closure の中で捉え、所有者判定を変えず遅延・再試行で症状を隠していない構造的修正であることに合意した
（判定は第 3 回で ACCEPT）。この合意は viewport 経路の変更範囲についてのもので、実機確認を意味しない。
実装後の焦点試験はmainの通常全画面childとdetached childで、rootとは異なるminimized値を与え、
非表示 / 最小化時の休止・復帰後の起算・InputOnlyでの自動送り抑止を検査する。結果は正本§12へ記録する。

### 2026-11-18: ページ内スクロールの描画済み layout の印（§1.474）

[ページ内スクロール設計 r4 §2.3](fullscreen-in-page-scroll-plan.md)（独立設計レビュー ACCEPT）に沿い、
context 所有の `FullscreenPageLayout` に描画済み通常画像の表示単位・幾何の印を1つ追加する。
layout の既存の swap / clear / begin と同じ寿命に置き、別の pending・世代同期・配送状態は作らない。
キーとホイールは既存の入力配送を通り、所有 context の layout・`fs_pan`・`fs_zoom` だけを読み書きする。
兄弟 context を失効・変更させず、detached 述語・viewport 経路・HWND は変更しない。
入力時の実効倍率（`fs_zoom_pan()` が None なら1、Someならその倍率）が所有 layout の描画時と異なる場合は
消費のみとし、次の描画からスクロールを受け付ける。スクロールを書き込むときは同じ context の `fs_zoom` も
layout の実効倍率に揃え、見た目の倍率を保つ（設計 §6.9）。raw 倍率の比較で代用しない。
既存のパン制約は変更せず、待機・再配送・新しい pending 状態を追加しない（設計 §6.8 の B 決定）。
旧 layout に入力を適用しない照合であり、detached の症状パッチではない。

2026-11-18 r2追補（独立実装レビュー担当 Sol / xhigh の r2 指摘と、設計担当のコード判断に基づく対応）:
ページ内スクロールの入力照合は、detached runtimeの取得済み自動trim回答を優先する。
RAWプレビューの描画が既存の画素cacheへ回答を入れてもruntimeへ保存しない場合は、
入力側も同じload_seq・画素pointerに対応する取得済み回答を読む。`ui_view_trim` の解析・Static限定のruntime保存規則は変更しない。
`canonical_demand` の画素cache readerだけを共用し、そのcollectorのruntime必須の規則も維持する。
新Actionの前面メニュー判定は、幾何の入力先と同じviewport IDを使い、eguiの既存のviewport別Popup記憶を読む。
ROOTの配送そのもの、固定矢印、HWND・focus・配置・runtimeの保存・contextの所有・swapは変更しない。
実装担当のコード上の判断でも、描画と入力で同じ所有者の取得済み情報を読む照合境界の修正であり、
新しいdetached状態、時間窓、再試行や症状を隠す保存処理は追加しない。
独立実装レビュー r3 (Sol / xhigh、6ba253d26) と設計担当 (ClaudeCode) の双方が、§2 に照らして「症状パッチではなく構造的修正である」ことに合意した
(描画と入力の読み取り契約の不一致を直す変更で、証拠が無ければ照合不成立にし、未知値の補完や失敗の隠蔽をしない)。

### 2026-11-18: §1.776 B-B のデバイス単位 scaler pipeline 共有（実装前合意）

- 正本は `G:/home/mimageviewer-perf801-notes/design-776b-prebuild.md` 第3版。
  設計担当 ClaudeCode と独立レビュー（第1回 REVISE の構造的修正への合意、第2回 ACCEPT）、
  実装担当 Codex の前提確認で、不変なデバイス単位資源を context の可変 cache から切り出す
  構造的修正であり、症状パッチではないことに合意した。
- App 所有の `ScalerPipelineStore` から main / detached の `GpuLanczosCache` へ参照を渡す。
  共有対象は NIS の layout / pipeline 組と Anime4K resampler だけで、context の単一 Arc slot が
  prepare / encode の両方で同じ資源を保持する。store は park / swap / bundle の対象に入れない。
- 変更範囲は App のデバイス資源と初回通常 present 後の root 処理、共通 scaler の作成・取得、
  通常 resolve と既存 prewarm の参照受け渡し。detached の述語・viewport・状態遷移は変更しない。
  entries / texture / bind group / uniform / 出力 VRAM 会計・破棄は所有 context に残す。
- 起動時判定と種類別の重複抑止は store の Once、作成状態は種類別 OnceLock に集約する。
  作成中に需要が来た場合は残りを待つ。表示方式の暫定切替・取消・再試行は追加しない。

### 2026-11-17: §1.800 S1 の仮想フォルダと親との対応

設計担当の §4S（独立設計レビュー r10 ACCEPT）と実装の独立レビューで、UI の一回限りの
`VirtualFolderWriteback` を、要求へ運ぶ不変な `VirtualFolderParent` に置き換えた。
App／`ViewerContextBundle` は `Option<Box<_>>` で同じ所有・swap・退役経路を保つ。
detached の述語、viewport、状態遷移は変更しない。親への保存は source・鍵・世代・idx が
一致した pool 要求の worker が行う。時間窓・追加の発火状態を設けない所有境界の変更であり、
症状パッチではない。両 context の対応が往復 swap で保持される回帰テストを加えた。

### 2026-11-17: 見開きのまま 1 ページ送りの context 所有（§1.796）

- 確定設計 [one-page-step-plan.md r5 §3–4](one-page-step-plan.md) の設計担当・独立レビューの合意に沿い、
  `ViewerContextBundle` の `spread_shift` 隣へ保存しない `spread_step` を追加する。
  Codex の実装前提確認でも、既存 bundle の移送境界へ載せる構造変更であり症状パッチではないと確認した。
- empty・網羅的 destructuring・swap・park/mount で既存所有を保つ。
  新 context の fork は起点を引き継がず、fork 先の表示単位 cache も一時の列を残さない。
  F12 の同 context 表示先切替は起点を保持する。detached 固有の guard・述語・viewport 経路は追加しない。
- 退役は受理済みの組の意味の切替だけで行い、兄弟 context の列や cache は失効させない。
  context 回帰は swap/park/mount・兄弟分離・両世代 setter・fork・parked 単独ページ設定・collection 受付を対象とする。
  - `viewer_context_audit` の bundle public API fingerprint を、このフィールド追加分だけ更新する。
    bundle を直接生成する2テストは registry 本体の test module に置き、監査の例外は増やさない。

### 2026-11-15: §1.767 サブPC依頼57 — caption buttonの確定点を一致SCに統一

タッチ・最小化の独立レビュー（基点9c69805bd、Sol / xhigh、REJECT）は構造修正に合意。
P2-2は昇格mouseのbutton開始をDown／DBLCLKへそろえ、既存の一致SCと本人call返却を共用する（BA-7）。
P2-1は設計担当の判断でraw／昇格の相関pendingを作らない。利用者touch.logの4tapの
開始座標／hit一致と、仮定の交差hitによる二重outcomeのApp受理境界の検査を、調査書§5.11末尾へ記録する。
App field／caption／resize／×／clientの経路は変更しない。
2026-11-16のPC reset後は中断前logを根拠にせず、4並列で焦点28件・回帰679件・probe単体7件を再実行し全成功。
仮定の二重outcomeはParked／ParkedLiveとも同batchではCommandOwned、commit後はNotParkedで、
実commitは1回・ページ不変を確認した。probe build／core check／最後の引数なしfmtもexit 0。
コマンド・証跡・実測4tapの行番号と未確認の限界は調査書§5.11末尾を参照。

依頼58の利用者決定で最小化は再開しない例外へ変更。HTMINBUTTON＋一致SC_MINIMIZEの
結果を既存native確定相の閉じたpayloadへ保持し、同call返却でMinimizeOwnedを出す。
Appのnormalized decisionもMinimizeOwnedとし、既存のAccepted限定輸送へ入れないため
再開／復元／focus要求を作らない（BA-7）。既存focus boolのclearや新App fieldは追加しない。
設計担当と独立Sol / xhighが構造修正に合意。タッチの昇格mouse所有を維持し、rawとの相関は作らない。
Parked／ParkedLiveの実handler対照とsource経路を調査書§5.11の依頼58記録へ追記。
タスクバー復元§1.790は対象外。

利用者のメインPC touch.logでP2-2の実列を採取。buttonだけraw NC pointerをownerにせず、
OSが動作を選ぶ昇格mouse NCLBUTTONDOWNへ既存Mouse owner／一致SC／同call返却を統一した。
既存call tokenにcaptured originを保持し、dispatch／finishを同じ所有判定へそろえる（BA-7）。
rawとの相関pendingやApp fieldは作らず、caption／resize／×／clientは維持する。
設計担当と独立Sol / xhighが構造修正として合意。ペンの昇格と修正後実機は未確認。
詳細・テストは調査書§5.11末尾のタッチ実測記録へ追記する。

独立レビュー（e81ac0d94基準、Sol / xhigh、REJECT）のP2-1／P2-4を反映。
既存native scopeがsubclass invocation tokenを所有し、開始したDown／claimしたUp・ExitSizeMoveの
返却だけを終端にする（button／caption／resizeの再入を同じ所有で解決、BA-7）。
probe autoは送信直前のforeground／前面thread capture／全mouse button未押下も要求する。
初回独立レビュー対応時点ではpointer列の未採取とkeyboard最大化の入口不足を設計担当決定で未対応とした。
touch列は上記の利用者記録で採取済みとなり、buttonの所有を更新した。keyboard入口は未対応のまま。

依頼57の実OS列で、release位置のWM_NCHITTESTがOSのbutton選択と一致しないことを確認した
（観測者: サブPC担当）。MIN／MAX／HELPは同じ押下native call内の一致WM_SYSCOMMANDだけで確定し、
押下call返却だけで終端する。buttonの位置照合とrelease待ちを撤去し、block／retireと
CloseOwned／caption／resize／clientの所有は維持する。BA-7の確定点の構造修正として
設計担当と独立Sol / xhighが合意。probeのautoも事前hit推測を外し、実押下のhitを確認する。
詳細・検証・初回時点のpointer未確認と後続のタッチ実測は[調査 §5.11](depth-parallax-realmachine50-investigation.md#511-依頼57-caption-buttonの確定をosの一致コマンドへ統一2026-11-15)へ記録する。

### 2026-11-15: §1.767 サブPC依頼56 — 最大化buttonの理由付き診断と独立probe

BA-7のnative操作終端を調査。通常最大化／復元の取消理由を一つに確定できないため、
認識規則は変えず、NonClient／NativeMediaTouchのnormalizedへ既存のtyped reasonを追加した。
dev-tools限定probeは自分で作ったWin32 HWNDへ製品のsubclass／PM_REMOVE観測／dispatch／finishと
allocation leaseを共有し、App／GPU／実設定を初期化しない。rectによるHWND同定、時間窓、retry、
App pendingは追加しない。独立review（Sol / xhigh）は、同じownerの診断を用いる構造であり
症状パッチではないと合意、sourceはACCEPT。根拠・候補表・使用手順・検証／未確認は
[依頼56記録 §5.10](depth-parallax-realmachine50-investigation.md#510-依頼56-最大化復元ボタンの取消理由と実os順序の採取2026-11-15)へ記録する。

### 2026-11-15: §1.767 サブPC依頼55 — caption／長押し／ParkedLiveと入力入口の診断

再レビューの位置なし終端の認可分離を反映（BA-7）。eguiのcanonical release位置を正本にし、
独自recognizer／deferred transport／page-turn deliveryも同じ順序と所有へ揃える。
保持の終了通知と通常dragは維持し、位置なしでの操作確定はParked復帰だけに限定する。
新App field・時間窓・座標推定は追加せず、構造修正の合意とconsumer全件監査を
[再レビュー対応 §5.9](depth-parallax-realmachine50-investigation.md#59-位置なし終端を操作の認可から分離する2026-11-15再レビュー対応)へ記録する。

独立実装レビューのP1 / P2と設計担当のcaption指摘を受け、同Stateがforwardした物理押下の位置なしreleaseを
typed raw終端へ接続し、egui保持・observer・callbackと既存command ownerのrelease順序を揃えた（BA-7）。
caption buttonは途中のmotionではなく解放対象とOSの選択確定で判定する。
診断Infoは正確な2targetだけ通常sinkへ通す。独立 Sol / xhigh と構造適合を確認し、
新App field・時間窓・座標推定は追加しない。[レビュー対応 §5.8](depth-parallax-realmachine50-investigation.md#58-依頼55の独立レビュー指摘の修正2026-11-15)に根拠と検証を記録する。

同日の追加決定「案1」を反映し、通常canvasのprimary／単指touchとcaption／resizeのdragは
操作終端で復帰し、その入力でページ／パンを動かさない。移動量の取消・不要なrect捕捉と閾値を撤去し、
caption buttonのhit対象外取消とCloseOwnedは維持する。Aはwinitとのcursor位置寿命不一致を
ソース・赤テストで確認し、Windows全viewportのStateがCursorMovedの物理位置を保持してEnteredで復元する。
touch／State再生成の寿命もwinit／native allocationへ揃え、前回の診断を残す。
独立設計レビュー（Sol / xhigh）は根本の入力owner／終端の修正として合意した（BA-7主・BA-1関連）。
実機のイベント列との対応／part3の座標差は未確認。[追加実装記録 §5.7](depth-parallax-realmachine50-investigation.md#57-利用者決定案1とaの追加修正2026-11-15)を参照。

初回の記録（追加決定前）: 設計担当の指定と独立設計レビュー（Sol / xhigh）の構造合意に従い、captionの同期native操作終端、
復帰専用の時間に依存しないclick／単指完了、ParkedLiveのNonClient transportと生成時のtyped期待状態を
既存ownerへ揃える（BA-7主、BA-1関連）。drag取消は今回維持する。Aの反復停止後の入力消失は
headlessで再現した原因とはせず、App／両backend／Stateの反復対照と押下時の型付き破棄診断を追加し、
推測によるlease／routing変更は行わない。[依頼50調査書 §5](depth-parallax-realmachine50-investigation.md#5-依頼55の対応2026-11-15)に根拠・検証・未確認を記録する。

### 2026-11-14: §1.767 サブPC依頼50 B — 外部openの採用をgrid handoffへ接続

設計担当と独立設計レビュー（Sol / xhigh、2026-11-14）が構造的な変更に合意した範囲で、startupのtyped ownerが新規main採用／既存C継続を確定し、既存navigation・hydration・composition／sidecar／列挙reopenへ保持する。採用可能な最終rowの境界で新規mainだけが既存gridのpark／closeを一度通し、旧Depthを終えてから新sessionを公開する（BA-7主・BA-5関連）。Bookmark／Collectionは自己parkせず、mainの一覧、DirectMedia／mediaの所有モデル、PDF cached即時採用、A／Cの入力契約は維持する。記録・経路表・検証は[依頼50調査書 §3.5](depth-parallax-realmachine50-investigation.md#35-b-実装記録2026-11-14ba-7主ba-5関連)。

DirectMedia静止画の既存の独立reader／main basis分離に到達して露見した、forkのpending中owner getterも修正。TableOpと禁止assertは維持し、local復帰情報を使って`finish_fork`直後にsourceの世代・観測・選択を確定する。split直呼びの既存testに加え、本番両fork・旧兄弟なし／ありの外部openで所有を検査する。これも独立レビューが構造修正としてACCEPTした（main reader固定という実装時の誤った前提は調査書で訂正）。

### 2026-11-14: §1.767 サブPC依頼50 A 独立レビュー P2 / P3 対応

設計担当と独立設計レビュー（Sol / xhigh、2026-11-14）が構造的な修正に合意した範囲で、同native ownerのcaption button押下対象・motion / Upによるdrag終端、診断touch無効時の入力相関とcommand抑制の分離、取消decisionの元scope保持へ揃えた（BA-7）。Sharedの重複scopeを撤去し、退役proofは認可せず元identityだけを診断に保持する。Cのbackend hook・B・新しいApp field・待ち・retryは変更／追加しない。変更と検証は[依頼50調査書 §2.4](depth-parallax-realmachine50-investigation.md#24-a-実装記録2026-11-14ba-7)に記録する。

### 2026-11-14: §1.767 サブPC依頼50 C 独立レビュー P2 対応

設計担当と独立レビュー（Sol / xhigh）が構造修正に合意した範囲で、synthetic keyの終端権限をphysical takeoverで同registration／keyから移譲し、旧repeat／Upが再取得・解除しない所有境界へ集約した（BA-1／BA-7）。App field・待ち・retryは追加せず、Aの復帰・backend hookは変更しない。Wgpu suspendのROOT論理入力保持はWindows対象外として設計担当判断で見送り。根拠・回帰・検証は[依頼50調査書 §4.5](depth-parallax-realmachine50-investigation.md#45-c-独立実装レビュー指摘の対応2026-11-14)。

### 2026-11-14: §1.767 サブPC依頼50 A — Parked静止画の復帰を離散入力へ集約

設計担当と独立設計レビュー（Sol / xhigh、2026-11-14）が、BA-7の入力所有・確定点を直す構造的な変更であることに合意した。
managerのactivation polling watcher、Appのwatch step／target／drain、watcherのHWND repairを撤去した。
clientはdeferred callbackのgesture owner、non-clientはCの確定HWNDのnative owner、mediaは既存native入力から、
生成時window／registration／context／allocationを持つ同じintentとroot commitへ配送する。
client closeも同gestureの排他的destinationとして既存Frame closeへ渡し、keyboard／accessibilityとnative closeは既存ownerを保つ。
overview／right-drag優先・modal／capture lost／touch Cancelの終端・
discard再passでの一回消費を同ownerで扱う。focusだけ・keyboardだけの復帰は追加しない。
Cのeframe/backend hook、Bの外部open、placement／focus基盤は変更しない。
Active時の保留raw inputが新callbackへ届く前提を確認し、Aの所有証跡をegui-winitの実正規化点で発行しeguiの非操作markerと共に運ぶ。
旧State入力のappendや先頭spliceでproofが別操作へ移らず、RawInput／IME終端は保持する。
新しいApp field・時間窓・retry・追加repaintはない。
過去の§9.3／§9.4等のwatcher記載は当時の履歴で、現在の所有は本項とarchitecture-overviewを正本とする。
変更範囲、旧テストとの対応、診断ログ、検証結果と実機未確認は
[依頼50調査書 §2.4](depth-parallax-realmachine50-investigation.md#24-a-実装記録2026-11-14ba-7)に記録する。

### 2026-11-14: §1.767 サブPC依頼50 C — native allocation に入力 HWND の正本を集約

設計担当は全 child 版を採用し、**構造的な変更であることに独立設計レビュー (Sol xhigh、2026-11-14) が合意**した（BA-1）。
Wgpu / Glow の root・immediate / deferred child・再生成・GC・終了を backend 所有 lease へそろえる。
旧 key subclass・入力 registry・当該 allocation の未配送 native edge / gesture と旧 WindowId 配送対応の撤去後に後継を公開する。
logical viewport の保持済み RawInput / IME は別の寿命として維持する。App の detached host 採用も backend 正本を参照し、
rect・窓列挙差分・唯一の未登録窓からの推定と、そのための deferred 生成の直列化を撤去する。
backend の失効可能な Weak owner を既存 host cache に持たせ、同 HWND 再利用と旧 Window Arc 残存でも寿命を取り違えない。
既配送 synthetic Primary の終端は egui の対象 button / widget だけを取り消す正規 API へ接続し、通常 click / drag commit や layout 再passへの再配送を作らない。
仮想デスクトップ同期など入力以外の rect 利用、配置・focus / z-order の計算は対象外。新しい App 状態・待機・retry は足さない。
A（再 activation）と B（外部 open の前景 owner 移動）は次回で、今回の修正に含めない。
実装・検証の記録は [依頼50調査書 §4](depth-parallax-realmachine50-investigation.md#4-c--rectによるキーsubclassの誤同定)。
実装後の独立レビュー (Sol xhigh、2026-11-14) はCスコープ受入可・追加P1/P2なし。同条件回帰2,257件成功と最終fmtを確認した。A/Bの赤4件と製品実機未確認は別の残件として保持する。

### 2026-11-14: §1.767 サブPC依頼50の原因調査と赤テスト（製品未変更）

正本は [依頼50の調査と修正設計](depth-parallax-realmachine50-investigation.md)。
停止静止画のprimary click配送（BA-7、実機Aの原因は未確定）、外部openの旧owner handoff迂回（BA-7 / BA-5）、
キーsubclassだけに残るrect HWND同定（BA-1）を分離して調査する。製品・viewport・registry・vendorは変えず失敗回帰を追加する段階。
修正案は既存intent／採用handoffと生成・破棄の正本へそろえ、guard / delay / retry / 追加repaint / Appの新しいpendingは使わない。
全childの正確なHWNDを渡す正規backend hookは今回のvendor変更禁止を越えて実装せず、次段の範囲を設計担当と独立レビューで確定する。

### 2026-11-14: 3D 写真第 2 段の課題 1 — 独立したメディアウィンドウから静止画の窓への交換と、独立性の確定 (§1.767)

正本は [depth-parallax-plan §6.4.5](depth-parallax-plan.md)。利用者の決定 (2026-11-14): 独立したメディアウィンドウから同じ閲覧の送りで画像へ進んだら、
メディアウィンドウを閉じて同じ独立の閲覧 (同じ context) のまま静止画の窓を新しい window id で開き直し、元の窓の位置と大きさ (F11 の枠なし全画面を含む) を引き継ぐ。
連動したメディアウィンドウ、一覧からの open、静止画 → 動画・音声、複数ウィンドウモードの種類変更は変えない。

変える範囲: 独立性を `prepare_viewer_presentation_open` で設定 (`detached_still_open_is_independent`) から決め直すのをやめ、
binding を予約・公開する時点 (新規 open・再開・descriptor 再構築・複数ウィンドウモードの新規メディア) で (presentation, 独立性) を初期確定し、
以後の同じ閲覧の open は引き継ぐ。session の確定点 (`commit_viewer_session`、F12 の egui / native の確定) は (presentation, 独立性) を一緒に書く。
F12 は「今が独立」を理由に DetachedWindow を優先しない。独立メディア → 静止画は 1 つの helper で、A の placement と F11 の状態 (遷移中なら target) を捕捉 →
旧メディア資源の退役 → A の session と binding の退役 → B の生成・binding・runtime (placement と枠なしを最初の builder から) → 静止画 session。

変えない範囲: HWND の同定、placement の計算・保存形式、focus / z-order の基盤、bundle swap、backstop、decoder・presenter。
App に detached 用の bool / Option / pending を足さない。guard / delay / retry / 追加 repaint / silent fallback を足さない。close + open の組み合わせを使わない。

判断理由: 表示先と独立性を 2 か所で別々に決めていた BA-7 の二重決定を、binding の初期確定と 1 つの session commit に集約し、
同じ context の表示ホストの交換として旧窓と新窓の寿命を分ける。BA-4 (同種の送りは安定した id、種類変更だけ明示的に新しい id)・BA-6 (runtime の placement を
次の窓の seed に渡す)・BA-5 (旧窓の描画要求を残さない) に関連する。

設計担当 ClaudeCode Opus と独立 GPT-6.1 Sol / xhigh の設計レビュー r1 (指摘修正後に実装開始可、P1 1・P2 2・P3 1 を設計に反映) で、
「症状パッチではなく構造的な変更」であることに合意した。

実装追補: `src/app/depth_view.rs` の session commit を同時書込みにし、native の遅延確定は既存
`PresentationRequest.target_independent` へ解決済みの値を保持する。F12 の同表示先への反転要求は
採用後に独立性を確定する。旧 media output の drop とともにその transition request/effects を終端し、
request id の単調増加は維持する。新しい App の状態・待ち・viewport の救済処理は追加しない。
F11 の戻り Settle は restore を既に消費しているので runtime の通常 placement を引き継ぐ。
遅延した DetachedImage scan は初期 session を上書きしない。実装・検証記録は正本 §17.18。

設計担当の追加決定 (2026-11-14): 交換を要する Manual の遅着結果は owner が inactive なら採用前にログ付きで捨て、同種メディアの背景採用は維持する。
通常 resolver と Collection の採用境界から共通判定を呼び、背景media採用は旧EOF部品と共有、same-host native確定は所有contextに閉じる。新pending・背景B・描画guardは追加しない。決定と検証は正本 §6.4.5 / §17.18。
独立実装レビュー r1 の P2（2026-11-14、BA-7）: 既存 request の独立性を明示 F12 だけが持つ `Some` と保守の `None` に分け、保守完了は現在の所有 context の確定値を継承する。App の状態や待ちは増やさず、実 fork / 再 activation / 旧 native 完了 / B 交換の回帰と検証を正本 §17.18 に追記する。
独立実装レビュー r2 (2026-11-14、Sol / xhigh、対象 `01c9b2195`) は受入可・指摘なし。課題 1 の実装 (`9044445e6` + `01c9b2195`) について、設計担当 (ClaudeCode) と独立レビューの双方が**症状パッチではなく構造的な変更であることに合意**した。
全件 gate の prepared 内部本の退行修正（2026-11-14、BA-7）: 内容 close が Building の private binding の初期 pair を公開まで保持し、loading shell / Collection root は予約時に runtime も同期する。独立 reviewer は所有境界の構造修正と確認し、同型入口の監査・検証結果を正本 §17.18 に記録する。
独立実装レビュー r3 (2026-11-14、Sol / xhigh、対象 `178a3ece2`) は受入可・指摘なし。設計担当 (ClaudeCode) と独立レビューの双方が**症状パッチではなく構造的な変更であることに合意**した。

### 2026-11-13: 3D 写真第 2 段の実機課題の修正 (再開の所有の移動、メインが表示を失う確定点での 3D 終了)

対象は [depth-parallax-plan §6.4.4](depth-parallax-plan.md) の課題 2・3（P2-2 を含む）・4。
設計レビュー r1 の構造合意を前提に、実装担当が主要な前提をコードで確認して実装した。
BA 分類は **BA-7 主、BA-5 関連**。実装 `53d224a5c` の独立レビュー (2026-11-14、Sol / xhigh) は受入可・指摘なしで、
設計担当 (ClaudeCode) と独立レビューの双方が**症状パッチではなく構造的な変更であることに合意**した。

変える範囲:

- passive / ParkedLive の再開を、取り出す前に確定した移動元と移動先 id を渡す共通 helper にそろえる。
  移動元を park してから移動先を id で取り直して消費する。park の pause / live-media / close は明示された context を使い、
  移動先の remove を根拠に移動元を推定し直さない。ParkedLive の linked still 保持と方式固有の再開処理は維持する。
- 独立 context の activation / 新規 build 成功 / materialized fork 後の open 成功の確定点から、
  共通 helper で main の全画面の Depth と Checking / Confirm の ModeEntry を終える。
  main を mount して既存の Depth 終了（要求取消・slot 除去）を使い、モデル確認の処理と Preferences の案内は残す。
- マニュアルに表示切替での 3D 終了と、外部 open の最後の 1 件を画面を閉じた後に開く既存動作を書く。

変えない範囲:

- 課題 1 の行き先・独立性の規則、360°、メインの閲覧位置・全画面の保持、埋め込み main の Depth / ModeEntry。
- viewport の生成・id・builder、HWND、placement、focus、z-order、bundle swap、backstop、通常更新・scoped mount。
- App の detached 用状態、D の入場判定（兄弟は読むだけ）、毎フレームの描画振り分け。
  guard / delay / retry / 追加 repaint / 一括 reset / silent fallback は加えない。

判断理由: remove で移動元の見え方が変わる前に所有者を固定し、live pass を失う確定でその表示に属する 3D の寿命を閉じる。
描画側の孤児除外や兄弟の 3D を無視する条件を加える症状パッチではない。
全画面の閲覧そのものを閉じる案は既存の閲覧保持を変えるので採らず、Depth と未完了入場の寿命だけを終端する。
検証結果と未確認は [depth-parallax-plan §17.17](depth-parallax-plan.md) に集約する。
### 2026-11-16: 本文の保存回転による本自身の自動代表cache失効 (§1.773、表紙計画§29)

設計担当と独立レビュー担当は、P案を撤回した後の単純な保存側失効について改めて設計合意した。
変更対象は `viewer_context_registry.rs` の既存mounted / AtRest / Retiring owner別退避、Loadedのruntime stampの保持/clone、
snapshot / Smart / direct-sourceの復元後照合と最終aspect samplesである。Smartではsaved samples代入後に照合する。
本自身のAutomatic行と同じmemoryの厳密キー削除を短命workerで行い、Appが削除完了を受けた後に対象要求・CPU待ち・textureだけを退避する。
元contextの移動/parkで通知を捨てず、同じ本・代表のUIセッション番号で古い保持素材を識別する。無変更の兄弟contextや通常ページは退避しない。

自動keyだけをv4/v4fへ更新し、出荷済みv3/v3fを移行しない。素材codec/schemaとK2のv1互換は保ち、本文proof、K2内生成、v3 fallback、親の専用退避は追加しない。
viewport生成/破棄、HWND、geometry、入力述語、promote/retire遷移、PDF epoch所有は変更しない。
新しいdetached用bool/Option、時間窓、viewport推測、worker完了の同期待ちを足さず、共有cache変更の事実を既存context所有境界へ届ける構造修正として§2に適合すると合意した。
以前のP案への合意の流用ではない。実装・独立completion review・自動検証の結果は[表紙計画§29.12](cover-crop-plan.md)へ集約し、本記録だけで完了とはしない。

独立実装レビュー修正では、同じowner別退避の照合対象へ実在行由来のslotを加え、削除中の新要求とCPU待ちの遅着を拒否する。ZipDirのwriter identityと固定先の読取scopeの区別はworkerのsource facts内で行う。合意済みの構造的修正の範囲内であり、registryの所有・viewport・PDF epoch・入力述語には新しい経路や状態を追加しない。

再レビューではZipDirの実効prefix照合を撤回し、同じ外側書庫のAutomaticを保守的に失効させる。runtime stampは外側書庫＋代表ページで共有する。削除通知はslot・catalog・keyを一組とし、registryでは既存ownerのpoolを共有照合へ渡す。別カタログの同名キーで兄弟要求を取消さないための所有境界の修正であり、新たなviewport／状態遷移／常駐ownerは追加しない。

### 2026-11-15: 通常画像のクリック判定に自動初期配置の owner を持たせる (§1.745)

`FsAutomaticInitialView` は通常画像の表示単位の自動配置結果で、配置要求の完了後も比較用に保持する。
利用者の変形と区別するため、倍率・純粋な自動 pan の基準を `fs_zoom` / `fs_pan` と同じ
`ViewerContextBundle` に持たせ、既存の初期化・swap・移譲・破棄へ登録する。共有設定による既存の parked context の pan リセットでは基準も破棄する。
2026-11-16 追補: 初版の世代・anchor・slice 照合と snapshot 保存漏れは、外部独立レビューで P2 と判定され、設計担当も確認した。
基準を一覧の identity から分離し、変形を保つ世代変更・index の詰め直し・片側移動では基準も保つ。
snapshot の共通 capture と Clone は zoom/pan・自由回転・基準を一緒に保存し、通常画像と collection-root の再開は同じ owner で復元する。
AtRest の live bundle 再開は bundle の状態を保つ。overview / ParkedLive media の snapshot は従来の既定変形に合わせ基準も持たない。
設計指示の context 分離を実現する共有表示状態の所有変更であり、detached 固有の guard は追加しない。
detached 述語・viewport routing・HWND・focus・timer は変更しない。設計担当と外部独立レビュアーは、
bundle の所有自体が症状パッチではなく構造的変更であることに合意している。この合意を初版全体の検収成功とは扱わない。
独立レビュー round 2 の追補: 完成後の resize と片側移動で保持する自動 pan の由来は、配置要求の作成時に固定する。
未操作の origin からは適用後の pan 全体を基準にし、手動 origin の非配置軸は従来どおり基準との差に残す。
要求内の情報だけを追加し、bundle / snapshot の所有・detached 述語・viewport routing は変更しない。
配置結果と寿命は [fullscreen-page-start-position-plan.md](fullscreen-page-start-position-plan.md) に記録する。

### 2026-11-14: フォルダツリーのポインター入力を ROOT の pass に所有させる (§1.769)

`begin_folder_pane_label_input` は ROOT だけで、前の ROOT pass のツリー描画表を使う。メインの枠を描かない表示形態では表・ジェスチャ・結果を失効させるため、既存の native backdrop / embedded still / deferred reopen / viewport enter holdover の判定を読み取る。これらの述語、detached の状態・遷移・HWND・viewport identity・context bundle は変更しない。ROOT 以外からはツリーの新しい入力所有へ触れず、表示を飛ばした pass の結果も持ち越さない。

設計担当の [フォルダツリー計画 §12.5](folder-tree-refresh-plan.md#125-再開時の設計-2-回目は押した瞬間に1-回目の位置と時刻で判定する-2026-11-13claudecode) の ROOT 限定契約を実装したもの。Codex 実装者と独立 Sol / xhigh レビューは、他機能の入力を正しい表示先へ限定する構造修正であり、detached の症状パッチではないと照合した。今回の回帰は headless 入力を使い、実ウィンドウの起動・操作は行わない。

`6f5791d1e` の独立レビュー P3 への対応では、入力側に再記述していた表示条件を既存描画側から共用する。native backdrop と embedded still は既存の述語を継続利用する。重複していた in-window deferred reopen の条件を副作用のない述語にまとめ、入力・描画前 poll・描画前 pending の保持・holdover 描画から参照する。静止画 viewport enter suppression は読み取り専用の真偽判定を切り出し、入力と既存の描画側抑止処理が共用する。描画側の `until=None` 即 return、invalid context / expired の cleanup 二枝、描画前の active / pending の保持、描画後 active の OR、早期 return の順序・副作用は維持する。新しい状態・時間窓・条件は加えず、detached 述語自体・状態遷移・所有先も変えない。利用者から指定された共通化と Codex / 独立 Sol / xhigh の事前照合により、症状パッチではなく読み取り条件の正本を一つにする構造修正と判断した。実装・検証の結果はフォルダツリー計画 §12.5 に記録する。

### 2026-11-12: 検索中の移動で、出発 context の移譲を検索の退役より先に行う (§1.682 / §1.688 §12.3)

検索中に本・コレクション・場所へ移る共通 adopter (`adopt_main_list_navigation_with_completion`) が、`ExitTemporaryView` の検索退役を
先に行い、その後の installer 内で出発 context を detached 窓へ移譲していた。移譲された context は bundle の検索状態 (Metadata /
Everything の `global_search`、Search surface・return origin・rows) を失っていた。headless の既存回帰
`collection_open_from_detached_transient_video_keeps_fallback_return_folder` で判明 (実機の観測ではない)。

変更は呼び出し順だけ: 受付・current 照合 → 既存の移譲境界 (promote / park / close) → main に残った context へ検索退役と成功採用。
リリース済みの Plain のコレクション open (`open_collection_grid`) と同じ順序。移譲境界の関数の中身、detached 述語・viewport・
registry・binding、bundle の field は変えない。移譲済みの事実は局所の型・引数で installer へ渡して二重の境界を省略し、App に
bool / Option を足さない。Collection の採用直前 locked 検査は移譲と同じ同期区間に置き、`Blocked` では何も変えない。

**未対応 (既存の欠け)**: Ctrl+S (`favsearch`) と Ctrl+T (`tag_view`) の検索 owner と pending は App 共有で bundle に無いため、
移譲後も main の退役で消える。リリース済みの Plain のコレクション open も同じで、今回の変更で悪化しない。context 所有への移動は
bundle 境界の変更なので、リワーク側の別項目とする。

設計担当 ClaudeCode と独立 Sol / xhigh 設計レビュー (r1 REVISE P2/P3 → r2 ACCEPT) は、移動先の変更を移譲境界より前に適用していた
順序の誤りを正す構造修正であり、症状パッチではないと合意した。正本は
[検索結果からの移動 §12.3](search-result-navigation-682-688-plan.md)。

### 2026-11-11: 3D 写真の独立した窓への対応 (§1.767 第 2 段)

基点 `cc0264f3a`、正本は [3D 写真設計 §6.4.3](depth-parallax-plan.md#643-独立した窓での-3d-1767-第-2-段2026-11-11設計)。
第 2 段を進める利用者決定の後、設計担当 ClaudeCode Opus と独立 GPT-6.1 Sol / xhigh の設計レビュー r5 で
「症状パッチではなく構造的な変更」であることに合意済み。r5 P1 の受付済み遷移と modal の排他を含む。
作業は `feat-767-stage2`、`G:\home\mimageviewer-767s2` で継続し、中断時の実装差分は WIP `196dec7fc` から引き継いだ。

変える範囲:

- main / presentation / session 独立性による入場制限を、既存 registry の読み取りだけによる「ほかの context が Depth を持たない」条件に置き換える。
  後から入った窓のために兄弟の Depth を終えない。実 session 切替での終了は既存確定点に残す。
- `park_active_detached_context_as_live_media` は所有 context を mount した既存 closure 内で、snapshot 作成前に Depth だけを終了する。
  360° の意図や park の搬送手順は変更しない。
- `depth_dialog_owner_surface` / `viewer_context_live` が既存 operation と追加モデル案内の入口から表示先を導く。
  生きている独立所有者は自窓、main 所有・環境設定由来・退場後の案内は既存 main の表示経路で描く。
- 独立した所有者の modal の間だけ、追加モデル Checking / Confirm の document admission、所有窓 OS close、自動送りを止める。
  modal の 2 入口では既存 `active_detached_transition_outstanding()` で先に拒否し、受付済みの reopen を modal が拒む組合せを作らない。
  main 所有と環境設定由来には新しい制限を広げず、非所有窓の close も維持する。
- ROOT poll の確認完了を独立した要求 context へ scoped mount で配送し、live / items / page identity を照合する。
  パネル矩形と書き出し snapshot の一時 id は context で分ける。

変えない範囲: viewport 生成・id・builder、HWND 同定、placement、focus、z-order、bundle swap、fork / park の搬送手順、
`reset_detached_pause_foreground_modes`、`render_fs_body` の root / child 分岐、backstop、F11 / F12 のキー経路。
App に detached 用 bool / Option を足さず、時間窓・待ち・再試行・追加 repaint を作らない。

判断理由: 1 context だけの所有と独立所有窓の modal 受付を既存所有境界で揃え、複数の 3D・at-rest の 3D・通常操作で所有窓を失う modal の
組合せを減らす変更である。表示先は既存の事実から導き、frame フラグや完了移管は作らない。
まれな失敗は既定のログと通知で割り切る。

検証の要点: OtherWindow の双方向 readonly 拒否、park / close の取消と slot 除去、所有表示先、modal 各段階の保護と
非所有窓・main・環境設定由来の非退行、受付済み folder / PDF / ZIP 遷移の正常完了、ROOT poll の再開配送、一時 id の分離。
完成レビューとコマンド・件数・exit code は [実装記録 §17.15](depth-parallax-plan.md#1715-実装記録-643-第-2-段) に集約する。

完成差分の正式な独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装者とは別のセッション、対象 `08cc9da88`): P1 / P2 / P3 なし、
判定「受入可」。「症状パッチではなく構造的な変更」であることに設計担当 ClaudeCode Opus と合意。触れないとした範囲 (viewport 生成・HWND・placement・
focus・bundle swap・fork / park の搬送・backstop) への変更なしも確認された。

### 2026-11-11: 3D 写真の F12 の別ウィンドウ対応 (§1.767 第 1 段)

基点 `9280249bf`、`feat-766-767-depth-ui`。設計の正本は
[depth-parallax-plan.md §6.4.2](depth-parallax-plan.md#642-f12-の別ウィンドウ対応-17672026-11-11)。
設計担当 ClaudeCode Opus と独立 GPT-6.1 Sol / xhigh の設計レビュー r1〜r4 で、
「症状パッチではなく構造的な変更」であることに合意済み。

変えた範囲:

- 3D の適格性を main context の MainWindow / Fullscreen / linked DetachedWindow にする。
  既存の mounted `ViewerSession.independent_active` を使い、独立 session・独立 context は拒否する。
- session の確定点 `commit_viewer_session` が確定先の presentation と独立性を照合する。
  独立化の書き込みより前に既存 Depth owner を終了する。presentation だけの入口も同じ確定点に通す。
- 3D の書き出し・追加モデル案内は main context の viewer pass だけで描き、ROOT の案内は
  main の `fullscreen_idx` が None のときに描く。一般の共有ダイアログと ROOT 書き出しは維持する。

変えない範囲: viewport の生成・id・builder、HWND の同定、placement、focus、z-order、bundle の swap、
fork / park の手順、`reset_detached_pause_foreground_modes`、`render_fs_body` の root / child 分岐、
backstop、F11 / F12 のキー経路。App の detached 用状態・時間窓・再試行・追加 repaint は足していない。
既存の確定点への入力を確定先の独立性へ置き換えた park / 復帰経路は、処理順・搬送先を変えていない。

判断理由: 3D の持ち主を main 1 つに保ち、既存の描画経路と資源所有を共有する変更である。
F12 の ON / OFF では既存 owner を終了し、D の再入場を案内する。窓内 F11 は context・viewport が
変わらず、既存のリサイズと同じ扱いで継続する。ダイアログの表示先もその所有 context から決まり、
追加の保留状態や移管を必要としない。独立 context の park と dialog 寿命は第 2 段へ残す。
`park_active_detached_context_as_live_media` は他の at-rest context を park する経路であり、その bundle の
3D 終了処理は今回変更しない。main 側の既存確定点には false を渡し、linked main の Depth があればそこで終了する。

検証の要点: 入口と上部ボタン、linked → 独立化、F12 の両方向、窓内 F11 の要求・GPU 資源の継続、
子 viewport の実 pass と入力・DPI・ダイアログ所有・終了取消を headless で検査する。
コマンド・件数・exit code・検証の限界は [実装記録 §17.14](depth-parallax-plan.md#1714-実装記録-642-第-1-段) に集約する。
製品起動・全件 gate・確認用 build はこの実装依頼の対象外で、設計担当へ引き継ぐ。

独立実装レビュー (2026-11-11、GPT-6.1 Sol / xhigh、read-only、対象 `08d2e0005`): P1 / P2 / P3 なし、判定「受入可」。
独立フラグの全書き込み (直接代入・初期化 18 箇所、`ViewerSession::default`、swap 2 経路) の列挙に漏れが無いこと、
App の detached 用状態・時間窓・retry・追加 repaint が無く、viewport / HWND / placement / focus / swap / fork / park / backstop の機構を
変えていないことを確認し、**症状パッチではなく構造的な変更であることに合意** (確定先 session と所有 context の境界で適格性・終了・描画先を決める変更)。
設計担当 ClaudeCode もこの判断に合意する。本体 lib 全件 17,232 件成功 (共有ロック取得、`target/test-lib-full` の receipt `d293317d…`)。

### 2026-11-10: ページめくり提示資格を表示単位の binding へ移す (§1.750)

遠方ページの横長寸法の到着で本全体の `Arc<Vec<SpreadDisplayUnit>>` が作り直されると、演出中の単位が同じでも
ページめくりが取り消される (§1.750)。提示資格 (held lookup・prepare/bind・Turning 比較・receipt・barrier) を、
本全体 Arc の同一性から、表示単位ごとの意味的 binding (`PageTurnUnitBinding`) の値照合へ移す。
SpreadShift の continuation だけは本全体 topology 照合を残す (ずらし基点が本全体の横長境界に依存するため)。
`page_turn_destination` の context/window/viewport 生成、detached 述語、viewport routing、HWND/focus/z-order は変更しない。
変わるのは main/detached 共用の lookup/prepare/receipt/barrier と、その導出順序 (canonical 解決を先に済ませる prefix)。
受入には main と detached の同一本・同頁で、別 context の binding/receipt を混用せず、片方の遠方更新・open/close が
兄弟の資源・世代・queue・提示状態を変えない headless 対照を含める。

設計担当 ClaudeCode と独立 Sol / xhigh 設計レビュー (r1 REVISE P2 → r2 ACCEPT) は、提示資格の所有単位を
本全体から表示単位へ移す構造修正であり症状パッチではないと合意した。初回実装の停止を受けた改訂 (r3 REVISE P2 → r4 ACCEPT)
では、singleton 配置を表示条件へ移し、base に無い owning viewport / frame の照合は足さない (ROOT/子 viewport の
配送規則は変えない) とした。合意は改訂後も維持。正本は
[ページめくりの表示単位 binding](page-turn-layout-binding-plan.md)。

### 2026-11-08: ページ切替後の初期表示位置 (§1.726)

`ViewerContextBundle` へ一般の表示状態 1 フィールドを追加 (§1.726)。detached 述語・viewport 経路は不変。
`fs_zoom` / `fs_pan` と同じ context が初期配置要求の生成・消費・退役を所有し、既存 bundle の移譲・swap で一緒に移す。
新規 context は要求なしで始め、兄弟 context の位置や要求へ波及させない。detached 専用の状態や HWND・placement の経路は増やさない。

設計担当 ClaudeCode と独立 Sol / xhigh 設計レビューは、bundle への一般表示状態の追加と holdover 描画入力の所有分離を、
症状パッチではなく構造的な追加と合意した。設計担当の r4 決定に従って実装・絞り込み自動検証を完了した。
候補配置→実素材の準備→確定の所有境界も別担当の限定レビューで構造的な整理と確認したが、全体の独立実装レビューは待ちである。
設計 r4 と実装・検証記録の正本は [初期表示位置の計画](fullscreen-page-start-position-plan.md)。

### 2026-11-08: 3D 写真の MainWindow 対応（段 C 続き・案1）

基点 `29bb7f54b`、正本は [3D 設計 §6.4.1](depth-parallax-plan.md#641-mainwindow-対応-2026-11-08案1を採択実装済み)。
設計担当 ClaudeCode と独立 Sol / xhigh レビューが、症状パッチではなく、単一 context の表示許可と
presentation 確定点の寿命を揃える構造変更であると合意済み（2026-11-08 の実装依頼に明記）。

- `App::depth_presentation_eligible` は projected context が main であることと、明示した
  `MainWindow | Fullscreen` の許可集合を同時に判定する。`depth_entry_allowed` と
  `commit_viewer_presentation` が同じ述語を使い、`DetachedWindow` と独立 context の全 presentation を拒否する。
- 共通確定点では実切替または不適格な切替先で `set_fs_exclusive_view(None, cause)` を通して終了する。
  同じ適格な presentation の再確定は継続。MainWindow ⇔ Fullscreen の終了は実効キー（既定 D）で再入場できると通知し、キー割り当てなしなら上部3Dボタンを案内する。
  source phase・LRU・要求 receiver・GPU slot は既存 owner の Drop で退役し、新しい D は空 LRU から始まる。
- 既存 ROOT embedded と child は同じ canvas／パネル／ダイアログを通る。root tail への追加、
  worker の通知先移管、継続用の追加 repaint はない。fork／park、bundle swap、window ID／HWND／placement は変更しない。
- 状態 matrix、F11 両方向・F12・close／fork／park、旧要求の遅着と新 owner／slot の保持、
  ROOT 実描画・書き出し全 phase の modal／小画面 geometry を検証した。限定975件・UI snapshot245件が成功し、独立 Sol / xhigh の最終レビューは受入可・未解決指摘なし。実行ログと詳細は
  [3D 設計 §10](depth-parallax-plan.md#10-実装の段階-codex-への委任単位) の今回の実装記録に集約する。

追補P3（2026-11-08）: 共通内部commitから終了通知文を返し、通常F12のON/OFF・メディア別窓の同期案内へ統合して最後に1回だけ発行する。通知の組み立てだけを変え、detached述語・表示切替・fork／park・通知slotは変更しない。

評価の経路でpresentationが変わって3Dが終わるときは、後の評価の通知が案内を上書きし得る。まれで、3Dは正しく終わるので割り切る（2026-11-08 設計担当判断）。

まれな失敗は既定のログ＋通知で閉じる。製品起動・実機確認・build-dev は今回実施しない。

### 2026-11-07: 3D写真 段Cの書き出し取消とviewer終了（BA-7）

設計担当の段C §7.3「窓を閉じる…取り消し」を、既存のfullscreen終了境界へ接続する。
`App::close_fullscreen_content` のteardownから、凍結したexport resourceのcontextと現在の
`edit_request_owner_context`を照合するhelperを1回呼ぶ。所有contextなら設定／終端表示を
退役し、実行中はcancel→Stoppingへ移す。別contextのreader終了ではexportに触れない。
実処理の一時ファイル回収と終端通知まではOperationとRemote leaseを維持する。
閉じたfullscreenを通知先に残さず、workerはpoll ownerのROOTを起こす。

§2を読み、実装担当と独立Sol/xhigh reviewerは、既存のcontext identityと終了ownerに
取消を接続する構造修正であり症状patchではないと判断した。detached述語、HWND同定、
viewport生成／配置／focus、detachedの状態fieldは変更しない。設計担当ClaudeCodeの
今回の検収と実機確認は未実施。検証結果は[3D計画 §10](depth-parallax-plan.md#10-実装の段階-codex-への委任単位)
に集約し、兄弟contextの実終了で所有exportが維持される回帰も含める。

### 2026-11-07 3D 写真・段 B の占有表示 owner と presentation commit（実装・独立コードレビュー済み）

設計の正本は [depth-parallax-plan §6・§10・§16](depth-parallax-plan.md)。
ClaudeCode と独立 Codex review の実装前の構造合意は同書 §16 に記録済み。
以下は実装範囲と判断理由である。独立コードレビューは ACCEPT、P1/P2 残件なし。
ClaudeCode の検収・実機確認と、全件 gate の成否は別に扱う。

- BA-7: context 所有の `panorama_state: Option<_>` を
  `FsExclusiveView::{None, Panorama, Depth}` 一つへ移す。App の投影と `ViewerContextBundle` は
  同じ owner を swap し、入替えは `set_fs_exclusive_view` が旧要求と GPU slot を退役してから行う。
  detached 用の追加 bool / pending / presence sentinel は作らない。
- BA-4: 「メイン」は既存の `ViewerContextId` と `ViewerPresentation::Fullscreen` の事実で判定する。
  `commit_viewer_presentation` は非対応 presentation の公開前に Depth を終了する共通境界。
  F12・静止画 window mode・動画・rating からの presentation 切替も同じ commit へ通す。
  viewport ID・rect・直近操作の推測で main を同定しない。
  既存の context identity、main ID の採番・移動・promote 規則は変更しない。
- park では Depth を終了し、fork 先へ要求・LRU・GPU resource を複製しない。
  panorama の park 時の intent 保持は既存の意味を維持する。兄弟の read-only open / close で
  所有していない context の generation・queue・cancel・texture を変更しない。
- BA-1 の HWND 同定、BA-3 の再生成契機、BA-6 の placement 所有・保存・同期には触れない。
  新しい時間窓・recreate・repaint retry・通常設定の初期化も加えない。

状態と presentation の公開境界を一つにして新しい表示機能を接続する構造変更であり、
detached の既存症状を条件追加で隠す変更ではない。入力・表示・所有境界の実装レビューは完了し、
自動検証の件数・全件 gate の失敗・補修後の限定結果は深度計画 §10 に集約する。

2026-11-07 の独立実装レビュー（GPT-6.1 Sol / xhigh）は、上記の enum owner と presentation commit の
接続を「症状パッチではなく構造的変更」と確認した。ClaudeCode との実装前の合意 (§16) を維持する。
実装全体の自動 gate・実機検収とは分けた構造上の合意である。

2026-11-07 独立レビュー追補（基点 `dee2fd1ec`）:
初回実装には independent activation の presentation 直接代入と、fork での Depth 移譲前の退役漏れが残っていた。
`activate_mounted_as_independent_detached` は既存共通 commit に接続し、live / materialized fork の
共通 primitive `split_current_context_preserving_main_grid` では成功した fork の状態を移す前に
Depth だけを `set_fs_exclusive_view(None)` で終える。推論要求の取消と自 context の callback slot 除去を
完了してから session / context を搬送する。既存 park の `reset_detached_pause_foreground_modes` は維持し、
Panorama の state / intent 移譲と兄弟 context の要求・資源は変えない。

ClaudeCode が指摘を正当と判断した依頼を受け、独立 Codex reviewer（GPT-6.1 Sol / xhigh）は着手前と
完成 source の双方で、BA-7 の単一 owner の退役順序と BA-4 の既存 presentation / identity 境界を正す
構造変更であり、症状 guard ではないことに同意した。BA-1 / BA-3 / BA-6 は変更しない。
実 activation / 両 fork のテストで取消・slot 除去・兄弟不変を検査し、Panorama 移譲の回帰を維持する。
件数と実行結果は深度計画 §10 の追補へ集約し、実機確認・ClaudeCode の最終検収とは分ける。

### 2026-11-08 §1.731 コレクション物理子のサムネイルキー

設計担当の決定に沿い、`App::use_full_path_cache_keys` の Collection 条件を root に限定し、
物理子の準備前判定も通常のパス判定へ揃える。帰路の Collection 所有と物理一覧の cache key を
分離する構造的修正であり、detached 固有の guard・待機・状態追加は行わない。
設計担当 (ClaudeCode) と、実装者とは別の独立レビュー (Codex GPT-6.1 Sol / xhigh、重要指摘なし) の双方が
「症状パッチではなく構造的修正」であることに合意した。判定は mount 済み viewer context の一覧状態だけを使い、
headless の複数 context テストで root／物理子と兄弟一覧の不変を検査する。

### 2026-11-06 PDF旧読書位置復元とPCの先頭fallback

利用者提示のOpus設計A/Bに基づく、汎用resume解決境界の修正。
独立レビュー（Sol/xhigh、2026-11-06）は「症状パッチではなく構造的修正」であることに合意した。
ClaudeCode（Opus）も検収で同じ主張に合意した（2026-11-06、再レビューACCEPT後）。
`app.rs`のdeferred open / AutoFullscreenFolderで復元拒否後を通常の先頭選択へ戻し、
PDF/EPUBそのものから列挙した本の旧raw採否は準備済みindexとRemoteで共有する。
detachedのowner・述語・HWND・placementを維持し、共通resume処理の結果として終了/openの到達結果が変わる。
通知は既存open要求に付随する値としてpermission/sidecar/forkへ運び、実open後に共通箇所で発行する。
この通知の引継ぎでは既存fork routingの要求payload転送だけを更新し、detached専用の待機・回復機構は追加しない。
`sidecar_restore`の既存handler回帰は、
旧raw拒否時のClosing期待を、先頭open・通知・要求owner存続・main rows/generation/index不変へ更新。
guard・delay・repaint・resetを追加する症状パッチではなく、既存の共通先頭選択を回復する構造修正。
実アプリ起動は行わず、非対話検証の結果は[file type計画§5.5](file-type-visibility-plan.md#55-ページidentityによる復元と旧raw記録r3追加q15)へ記録する。

### 2026-11-05 §1.712 情報タブの左右ページ選択

利用者依頼に基づく実装担当Codexと、実装と別contextの独立review担当は、情報タブの左右選択を
既存viewer contextのパネルownerへ置き、読書位置・補正対象とは分ける方針に合意した。
`ui_fullscreen.rs`のpopup callback内では、persist成功後の実mode変更を採用する既存分岐へ
情報選択ownerを退役する1行だけを足す。隠れたパネルのSingle→Spread往復で古い選択が復活する
問題を、表示modeの採用境界で防ぐためであり、detachedの症状を条件や時間窓で抑止する変更ではない。
detached述語、viewport routing／生成／identity／geometry、HWND、focus、placementは変更しない。
同じ退役は通常／構成管理本のmode採用・方向同期・shift実変更／解除・編集Single入場にも置く。
末尾補助表紙と表紙直後／末尾の単ページ規則は、既存の本別／全体設定採用境界と、
parked contextへ影響するFollowGlobalの条件付き配布に同じ情報owner退役を揃える。
既存のoverride／表紙なし条件を保ち、影響しない兄弟contextの情報選択を消さない。
既存の多窓fixtureへaffected／unaffectedの情報選択検査を加える。新しいcontext交換や世代は追加しない。
明示回転は `apply_rotation` の既存 cache へ異なる回転値を採用したときだけ同contextの情報選択を退役する。
一般の landscape epoch や自動寸法観測には解除を置かず、無関係な先読みで左右選択を変えない。
rootと独立review担当は、この限定的な表示選択の採用がdetached経路の構造変更には当たらないと判断した。
ClaudeCodeレビューを取得したという記録ではない。
設計・producer棚卸し・試験の正本は[情報パネルの見開き対象](metadata-panel-spread-target-plan.md)。

独立レビューREJECTのP2／P3追補（2026-11-05）:
連結読みのseek／reanchorは既存admission通過後の実表示単位変更branchへ同じ情報owner退役を置く。
defer・拒否・no-opでは解除せず、別contextの状態を操作しない。表示側への照合追加によるABAの抑止ではない。
全体の補助表紙変更ではactive／parkedの情報選択解除だけを`has_cover()`で限定し、
表紙なしLtr／RtlのFollowGlobal兄弟と明示overrideを保持する。既存geometry／cache失効はそのまま。
利用者が提示した受理境界／影響範囲の修正方針を、実装担当と別contextのSol / xhighが実装前に確認し、
所有境界を揃える構造修正であって症状パッチではないことに合意した。viewport routing／生成／identityの変更はない。

P2／P3完成差分も独立gpt-6.1-sol／xhighレビューで追加指摘なし・コード受入可。
関連12件のコンパイルは成功し、selector snapshotの通常比較は1件成功した。
残る11件は指定TEMPへの一時フォルダ作成がアクセス拒否で停止し、製品経路は未確認。
このセッションでは指定TEMPが書込許可範囲外にあるため、実行成功や全件ゲート通過とは扱わない。
詳細は[backlog §1.712の追補](next-release-backlog.md)へ記録する。

### 2026-11-01 §1.670 A案の実装：独立readerのcloseはmain不変

利用者決定（2026-11-01）により、第4.6版追加合意 (1) の**独立reader部分を廃止**する。
main内閲覧・同じbundleのlinked F12・未分離のmain所有メディア窓の帰路は維持する。
「独立」の判定は閉じる時点の実context所有であり、設定だけで通常メディアopenを分離しない。

**設計段階で ClaudeCode と独立レビュー担当 (Sol xhigh) の双方が構造的修正であることに同意。**
レビューP2の対象境界とmain側consumer撤去、P3のspec更新も設計担当の決定を反映した。
**実装後 (コミット `2fe8f4605`) も、設計担当 ClaudeCode と、実装者とは別の独立レビュー担当 (GPT-6.1 Sol / xhigh、ACCEPT・指摘なし) の双方が「症状パッチではなく構造的修正である」ことに同意 (2026-11-01)。**

触れた範囲は `close_return.rs` の帰還発行・終端捕捉、registryのbuild/forkの帰還情報非継承、
`app.rs` のbookmark producerと独立closeのmain消費経路、`startup_ops.rs` の独立化完了時の帰還相関終了。
viewport close共通経路のmain/linked捕捉と既存登録退役は維持し、identity/park/promote方策、
detached述語、HWND生成、placement、RemoteAcquire/AppExitの失効経路を変更しない。
`ClosedBookmarkSummary` はPDF password cleanup情報を保持する。loading成功install・close後のstale lease棄却も維持する。
main/rootが非同期bookmark完了をpollするときも、採用判定はleaseが指すreaderのrequest ID/targetを読む。
currentnessの参照先をmain表示状態から要求所有contextへ移し、現在投影中のBuildingはその投影から、
他ownerはregistryのread-only ContextRefから読む。pending一致／従来Preparing fallbackとstale拒否は維持する。
この補完も実装前に独立レビューで構造的修正へ同意され、Building維持の条件を反映した（検証はバックログに記録）。

BA-7の根拠はmainの変更権を独立bundleへ複製したproducer境界にある。
その複製とmainへの終端配送を消し、独立close内のmain Live/Terminal/pending消費も撤去した。
不用になったViewing、bookmark refresh/media departure effect、帰還専用summary値・test helperを削除する。
mainを保存し直して復元する案や全interleavingの調停を作らず、mainを変更しない所有契約へ単純化した。
modal化／窓の閉鎖・再生成は不要であり、guard/delay/retry/一括reset/silent fallbackで症状を隠す変更ではない。
利用者が承認した自動bookmark更新・media最終folder復帰・本の物理親復帰・独立内移動へのmain追従の廃止以外は維持する。
まれな失敗は既定の割り切り（ログ＋通知）とし、回復機構を足さない。

回帰・改めたテスト・検証結果の正本は `next-release-backlog.md` §1.670「実装記録」。
以下のA〜D比較とB提案は採択前の履歴として保持する。

### 2026-11-01 §1.670 独立viewer終端とmain帰路の所有分離（設計案・合意待ち）

設計本文・source入口表・代案・受入条件は
[バックログ§1.670の設計案](next-release-backlog.md#設計案2026-11-01codexによるsource調査実装前) を正本とする。
`independent-close-1670` / `8eb8e4443` に対する文書のみの調査で、製品コード・テストコードは変更していない。
製品起動・コミットは行っていない。

**壊れた前提はBA-7**。`build_viewer_context` / `fork_mounted_context` がmainの `CloseReturnOrigin` を複製し、
独立readerをmountした `transfer_terminal_close_return` が子のauto-openから作った物理親をmainへ配送する。
mainを操作してよい要求の寿命と、子を閲覧/終了する寿命が同じoriginに混在している。
Everything以外にも同型の入口がある。Ctrl+S/tagのApp-global activeによる偶然の抑止も所有契約とはしない。

**推奨Bの予定範囲（未採択）**: 通常の独立build/forkへmain navigation originを渡さず、
一般独立readerの終了をそのcontext内で完結させる。main/linkedはmainの既存帰路を維持する。
ブックマークだけはmainの既存Opening/request ownerが契約・originを一元所有し、子は要求/対象/contextを相関する
immutable ticketと終了summaryを返す。行先はmainで決定する。
既存continuation/要求payloadを排他的な型へ整理する方向であり、新しいdetached bool/Option、第二cache、
待機/retry、時間窓、sourceごとの症状guardは足さない。

触る予定は `src/app/close_return.rs`、registryのbuild/forkにおける帰路権限の非複製とticket値移譲、
bookmark要求発行/完了、`app.rs` と `viewport_retirement.rs` の既存terminal入口の配送である。
context/window identityとregistry residence・park/promote/retire方策、detached窓状態述語、
viewport生成/登録/retirement承認、HWND/rect捕捉、placementの保存先/同期は変更しない。
viewport closeのcallbackに接続修正が必要でも既存の終了承認順序を維持する。
fork/park時のticket移譲に触れるため「registry無変更」とは扱わない。

**「症状パッチではなく構造的修正である」とするCodexの判断根拠（レビュー用下書き）**:
検索結果が消えた後に戻すのではなく、誤ったmain変更権を独立contextへ作るproducer境界を廃止し、
例外的な明示bookmark帰還だけをmain要求ownerへ集約する。全入口・全terminal consumerで同じ規則を使い、
読み取り専用open/closeでsiblingを再採用/失効しない。憲法§2の3・5を守り、geometryや窓の現在表示から
権限を推測しない。通常reader×main一覧種別の復元組合せを消す簡素化である。

最小案A（独立終了でmainへ一切作用しない）も先に検討したが、既存bookmark refreshとmedia移動後の実folder帰還を
削るため、そのままの採用は推奨しない。Bでも通常folder等からの独立closeでmainが物理親へ移る現挙動はなくなる。
その使い方への依存は未確認なので、実装前に利用者へ変更と代案C（通常folderだけmain所有の明示帰還を残す、規模中〜大）を提示する。
詳細は正本の「通常の使い方が変わる点」を参照。

受入条件は通常/linked帰路維持、全入口のmain一覧/選択/scroll不変、同PDFを読むsiblingの世代・ticket・queue・cancel不変、
bookmark要求相関と一回消費、loading/park/close/cancel/error/Remote/AppExitの終端である。
憲法§2の8に従い既存試験は弱めず、既知不具合を期待するEverything試験の変更だけを採択時の指示書へ列挙する。

**合意状況**: Codexは上記Bを構造的修正案として提示した。ClaudeCodeの同主張への合意、
利用者の挙動変更の採択、独立設計レビューは未了。本記録は双方合意や実装許可・完了を意味しない。
今回の試験結果はバックログ正本に記録し、実装前合意後に実変更範囲と検証証拠を追記する。

### 2026-11-03 ローカルAI説明文の本への拡張（V1-4b）

共通情報パネルから、bundle 外の共有表示 cache に本の種類と読み取り環境を渡す。
キーは既存 `physical_container_rating_key` の実物理コンテナ（変換済み書庫も元の本）で、ZipDir は対象外。
画像と本の表示開始は既存の egui 一時履歴でそれぞれ判定し、固定表紙変更の無効化は全窓で共有する。
detached の述語・viewport の経路・bundle の所有／交換は変更しない。
既存 V1-4a の共有表示に本を追加するもので、症状パッチではない。設計側の合意は
[計画 §21.13 と独立設計レビュー §19.20・§19.21](local-vlm-caption-plan.md#2113-v1-4b-の設計-2026-11-03) を参照。
実装の検収・実機確認は別途行う。

### 2026-11-03 ローカルAI説明文の共有表示（V1-4a）

V1-4a で bundle の外の共有キャッシュを共通パネルから読む表示を足した。detached の述語・viewport は変えていない。独立レビュー 18 回目で症状パッチではないことに合意。
範囲は `App::caption_display` の共有owner・専用読み込みworker・既存情報パネルの欄と、
Appの完了採用点での無効化。既存の `sidecar_display_cache` と同じbundle外の共有表示に乗せ、
contextごとのメタデータcache、bundle交換、window／placementの所有には変更を加えないためである。
この合意は [説明文計画 §21.11.2](local-vlm-caption-plan.md#21112-v1-4a-画像の説明文の表示) の既存設計レビューを指し、
今回の実装完了・独立実装レビュー・実機確認の宣言ではない。

### §1.473 合成一覧の親・typed帰路（2026-10-30、実装済み・実機未確認）

承認設計 `cae94fb27`（[調査・設計記録](history-parent-1473-investigation.md)）に対し、
独立設計レビューとClaudeCode/Codexは、合成rootと帰路の所有を直す構造的修正である点に合意した。
着手した差分では `ViewerContextBundle` のReadingHistory帰路を元path＋typed originのpayloadへ、
Ratingのpath/展開restore対を単一のtyped originへ置換し、既存構築・swap/moveのfield移譲を追従している。
親入力の共有では、キー/背景にあったdetached保護・closeをmouse/ring全体へ広げず既存presentation境界を保つ方針である。
HWND/rect/viewport/placement、park/promote/retireの述語やmain履歴の所有判定を変える目的の修正ではなく、
Appの新しいdetachedフラグ、時間窓、回復処理は追加していない。

root退出のBack境界を識別する情報が承認設計に不足することを発見し、依頼どおり実装を停止した。
差分は未完成・コンパイル未確認であり、bundle/siblingの退行試験も未実行。
本記録は実装完了や独立実装レビュー承認の宣言ではない。再開時は境界の設計補足を先に合意し、
context/slotの所有、fork/closeと同じPDFを読むsibling不変の回帰を完了する。
停止理由と未完範囲は調査記録末尾の「実装着手と停止の記録」を参照。

再開（同日）: 設計担当からmarker不在時は通常Directへ揃える補足を受領し、
設計へ記録して再開した。ReadingHistoryの帰路とRatingの帰路対をimmutableな共通originへ置換し、
既存bundleのswap・park複製・close用originの移譲へ乗せる。Rating native表示stateをforkへ複製する規則には変えない。
専用のheadless回帰はmount/swap/retire、stash/fork、main root退出時に同じPDFを読むsiblingの
ticket・世代・cancel・待機jobが保たれることを対象とする。実行結果は調査記録の検証欄へ記す。

再停止（同日、Snapshot前提不足）: 上記context回帰3件は成功した。pure plan/共通親/ライフサイクル等を含む
`section1473`は45件中44成功・1失敗で、残るSnapshotは固定listのrows/pathへ戻ってもHの行flag/surfaceが残る。
Snapshotのcanonical origin/routeは共有TopLevelGridViewにしかなく、H採用が置き換えるため、
設計の「既存固定owner保持＋既存list復帰だけで完結」という前提を補う必要がある。独立レビューも停止に同意。
SnapshotStateへの新slot、flagだけの修正、pathからの逆算は追加せず、製品差分は未完成のまま保存している。
位置保存の集約ではbundle外のfolder_historyをmain ownerに限定し、Snapshot/集約行を既存recipeで除外した。
HWND/viewport、park/promote/retireの述語、入力ごとの既存presentation cleanupは変えていない。
2種類の指定cargo checkは成功、全library/最終gateと最終監査は未実行。補足設計を受領してから再開する。
詳細と生ログは調査記録末尾の「再停止：Snapshotの固定ownerに関する設計前提不足」を参照。

再開（同日、WIP `7916a1e97`の続き）: 設計担当決定でSnapshot所有全体は§1.486へ分離。
既存の完全再採用経路がないため、H root退出受付で既存dismissにより固定を終了し、表示中のtyped H ownerを維持してから
通常の履歴計画/source proofを捕捉する。新しいcontext field、Snapshot専用pending、scope判定の迂回は追加しない。
可視SnapshotからのH1/H2を別visitとして扱い、親の共通resolverからH rootの部分的な固定一覧復帰を除く。
限定設計・製品差分は独立レビューと設計担当指示により構造的修正と合意。新たなbundle/F12/viewport変更はない。
既存のcontext回帰を含む全libraryの結果と最終監査は調査記録にまとめる。

全libraryで見つかった型移行の補完：quick再選択の同値比較を既存helperへ揃え、ReadingHistoryのReturn再表示で
Remote解除後の保留起動を明示取消しない旧契約を維持した。Collectionの一時ビュー経由NativeOuterでは、
捕捉済main requestの完全帰路を、native root再構築とactual destinationへ明示配送する。
同Collectionの有効なresident owner、`navigation=None`のdetached native ownerの既存契約は変更しない。
PhysicalHistoryへのRAR等転送も同じpayloadを渡し、別contextのslotやliveなMain帰路を参照しない。
ウィンドウ述語・HWND・viewport・fork/closeの条件の変更ではなく、型付きproducer/consumerの配送漏れを直す構造的補完として
独立レビューと合意した。通常Folder/実RAR/CollectionPhysical起点の実caller回帰と既存sibling gateで検証する。

最終結果：全library **14,965成功・失敗0・既存skip65**、うち§1.473 **53件全成功**。
mount/swap/stash/fork/retireと、同じPDFを読むsiblingのticket/世代/queued work保持を含む。
core/feature付きlib-tests check、fmt、glyph、最終context audit（違反0）も成功、独立最終レビューACCEPT。
Snapshot本体の所有は§1.486へ残し、今回の限定解除は既存owner/通常navigationで完結した。
製品起動・実機確認・コミットの完了は含めない。実行証拠は調査記録の最終節を参照。

### 2026-10-29 §1.480 Enterとdouble-clickの本open受付の共通化

設計担当ClaudeCodeの決定に従い、`accept_grid_container_open`へEnter/double-clickの
Folder/ZIP/PDF受付を集約し、Enterで失われていた通常Folderの履歴・評価解除・auto予約を復元する。
ここでのdetached変更は、両入口が既に行っていたauto時の
`park_active_detached_context_for_new_grid_open`呼出しをhelperへ移すことだけ。
独立book openは従来どおりhelperより前に専用ownerへ配送する。
gamepadにはparkを新規適用せず、製品コードを変更しない。未確定の入口差は別の§1.481へ分離した。

新しいdetached述語・状態・runtime/window owner・park/mount処理・viewport・focus・配置の
変更はない。既存受付の副作用を一つの所有境界へ戻す構造的修正であり、症状guard・遅延・
retry・追加repaintによる回避ではないことに、設計担当の指示とCodexの前提確認・独立設計レビュー
(GPT-6.1 Sol / xhigh) で合意した。入口比較と検証結果は
[一覧順移動計画 §12](list-order-book-navigation-plan.md#12-5ch-649-評価フィルタと一覧順移動の調査-2026-10-29)へ記録する。

### 2026-10-28 §1.79 比較元画像版の worker 所有（実装・独立レビュー済み）

ClaudeCode の `target/fsview-work/design-1079.md` 第3版（独立設計レビュー2回済み）に従い、
比較の元画像 worker を `PreparingOriginal { pair, pending }` が所有する。Codex の前提確認でも、
これは症状の guard / delay ではなく、加工版と元画像版の単一 worker 所有を型で表す構造修正と判断した。
park の既存 `reset_detached_pause_foreground_modes` → `deactivate_compare_view` 経路は維持し、
比較 owner の共通 `invalidate()` で pending を Draining へ移して回収する。
detached の述語・viewport / HWND / placement の所有・park / mount 機構は変更しない。
キーの focus 条件も既存の判定を共有し、比較状態を passive snapshot へ複製しない。
§2 (憲法) を読んだうえで、実装後の独立レビュー (Codex gpt-6.1-sol xhigh、2026-10-28) と ClaudeCode (Opus 5.5) の検収の双方が、
「共通 owner の失効境界を正す構造的修正であり、症状パッチではない」ことに合意した。新しい detached 用フラグ・placement の保存先・時間窓は足していない。

### 2026-10-27 §1.429 描画先の設定取得の失敗を、初回 root だけ起動失敗として扱う (実装・自動検証済み)

vendor `egui-wgpu` の `get_default_config(...).expect(...)` (描画先 surface の設定取得) を、**初回の root 初期化に限って** Err にし、
§1.428 / §1.448 の起動失敗ダイアログと保存ログへ渡す。共有 viewport 経路の `add_surface` / `recreate_surface` / configure / resize には、
失敗の扱い (初回 root は Err、それ以外は従来の panic) を引き渡す引数と共通関数の抽出が入るが、起動後 (immediate / detached viewport の作成、
resize・再設定・モニター移動) の挙動と viewport の資源寿命は master `7a8a25b06` と同じ (expect の panic、資源を外して続行する状態は作らない)。
新しい detached 述語・viewport owner・HWND / placement owner は追加しない。
一度は起動後も資源を外して続行する形を実装したが、独立レビュー P2 (通知も保存ログも無いまま描画停止の窓が残る) を受けて撤回した (`7af9f3a48`)。
**構造的修正であることの合意**: 独立レビュー (Sol / xhigh、2026-10-27) が「症状パッチではなく、初期化と実行中の失敗の契約を明示する構造変更」と判定し、
ClaudeCode も同じ判断。詳細は [GPU 初期化の計画](gpu-init-fallback-plan.md) の §1.429 の節。

### 2026-10-27 §1.340 統合commitの独立レビューP2追補（実装・指定自動検証済み）

統合commit `1c134703b`に対する利用者提示の独立レビューはACCEPT WITH CHANGES、P2-1／P2-2。
coordinatorは、curl中の入場拒否を受理済み移動が未提示の間すべてへ拡張する方針を採択した。
既存`fs_navigation_sequence_blocks_new_target()`と`page_turn_barrier_active()`を既存
`page_overview_available()`へまとめ、OpenとSelectで共用する。Selectの重複checkは除き、
新しいpredicate・pending・replay・取消は加えず、受理済み移動と既存出力採用を保持する。
一般のnavigation lock用の新案内は作らず、旧curl限定の理由文は外す。HUDはavailabilityと
既存optional reasonでenabled／理由を分ける。

P2-2ではOを既存のfocused Slideshow／overflowの次キーdismissより後へ揃える。
`dismiss_fs_transient_menu_state()`でspread／fit／panoramaのApp boolとoverflowを閉じ、
通常closeの既存4代入と受理した`open_page_overview_for_viewer`が共用する。
次キーdismiss／HUD Close／HUD Overviewはoverflowだけの`dismiss_fs_overflow_panel()`を共用し、
既存意味を維持する。全受理入場を共通化し、physical stream・info lock・拒否ring入場のchromeは残す。
rotation／seek等のegui Popupは所有viewportの`Memory::end_pass`による自然退役であり、
`Popup::close_all`やroot ctxの明示popup close、新lookup／guard／stateは追加しない。
新しいdetached述語・viewport・HWND／placement ownerは追加しない。

追加棚卸しではfront captureは`fs_front_menu_presented`＋overflow rectに限られ、通常adjustment／
metadata／infoは含まれないことを確認した。tag pickerは既存common modal、overlay編集は既存拒否を使う。
非focused adjustmentの入場可能性とfocused TextEdit／IME ownerを維持し、durable panelとhover tooltipは一括resetしない。
新規5回帰のfocusedはr4で5 passed／0 failed、通常／test-script check、audit 69件・違反0、
UI snapshot 211件（PNG変更なし）、glyph 0も成功。最終関連libは1379件すべて成功、最終fmt checkも成功で、
新差分の独立再レビュー受入は未取得。詳しい条件・fixture根因は一覧設計書§25.7へ集約する。

追補後の指定自動検証は完了し、独立再レビュー受入は未取得。animation OFFの未提示移動と実O入力を通す回帰、
前面キーと各入場経路の棚卸しを[一覧設計書§25.7](detached-book-page-overview-plan.md#257-独立レビューp2追補の実装と検証)へ集約する。
同§25.6と以下の同日統合記録はcommit `1c134703b`までの履歴として保持し、この追補後の成功を主張しない。

### 2026-10-27 §1.340 master取込みの衝突解消・指定自動検証済み、未merge

**現在地**: 作業ファイルの機械的合流は完了し、SelectのClose→既存landing一回は
coordinator採択後に実装・検証を再開した。§25.1の受理結果返却は現在の停止理由ではない。
600msのcurl受理後のoverview入場でEnterがviewerを退出するheadless再現と、通常flat待ちbarrierの
取り残し候補は[一覧設計書§25.4](detached-book-page-overview-plan.md#254-進行中のcurlと一覧入場のcoordinator判断)の修正前履歴へ保持する。
coordinatorは受理済み移動の保持・追加pendingなしを条件に、同期完了経路が無いことを調査後、
既存`page_turn_barrier_active()`のTurning／Completing中は新規入場を拒否する新手順2を採択した。
availability／openの共通受付だけで拒否し、O／HUD／ring／padの保留・replay・新取消は追加しない。
通常flat採用と既存continuationのcommit後に利用者がもう一度操作する。製品変更は
`app/page_overview.rs`の既存unavailable-reason gateの6行に限定した。これは新coordinator手順2
（同期完了なし→入場拒否）で、旧選択肢2の即退役は不採用。
現行gateの衝突解消・指定自動検証は完了、未merge。新規O回帰2件と関連lib 1374件（特定除外なし）、
通常／test-script check、audit 69件・違反0、UI snapshot 211件、glyph 0、最終fmt検査が成功した。
未決の設計選択はない。詳細は一覧設計書§25.6。独立レビュー・full-lib・build-dev・実機確認と
Gitのstage／mergeはcoordinatorへ引き継ぎ、これらまで完了したとは扱わない。

case 2 gate導入前の部分検証履歴は、関連lib r7が1372件中1371 passed／1 F11 fixture failed、F11だけの最終focusedが
2 passed／0 failed。D3 source gateはr7で成功。F11 fixtureだけの後続修正なので他1371件を再利用し、
重複合算や一度の1372件全成功は主張しない。F11はfull rendererのBLACK・overview復帰と、
既存placement境界でlive fake hostを実`step()`へ渡すheadless検査を分け、実HWND遷移を検証済みとはしない。
当時の通常／test-script check、UI snapshot 211件、audit違反0、glyph 0、最終fmt／diff checkとマーカー0は
同§25.5へ履歴として集約する。既知curl入場の失敗は別runの`overview-r3`へ残し、gate導入後の再検証を待つ。

**再開追補（2026-10-27 coordinator判断、検証中）**: 既存のSelect照合（stamp／binding／
items・projection revision／incarnation／stable identity／active資格）を全通過したら、
一覧をClosedにして既存landingをちょうど一度呼ぶ。以後の即時着地・Checking後の許可・
後着拒否・同期拒否は通常navigation ownerに任せ、一覧の再open／待機／追加pending／受付証明は作らない。
三値返却案は状態の組み合わせを減らして通常移動と揃えるため不採用。構成採用後の可視実items順・
hiddenを反映し、白紙補助annotationは`None`のまま未接続。新しい所有・detached述語・viewport・
HWND／placement契約を足さず、既存境界の接続を復元する。統合後の全体検証・独立レビュー受入は未完了。
以下の停止記録は再開前の履歴として保持し、現行判断は[一覧設計書§25](detached-book-page-overview-plan.md#25-2026-10-27-master統合記録)を優先する。

再開後の機械的合流では、masterの`PhysicalWindowPlacement`から既存
`detached_snapshot_client_size`でDPI-only client sizeを導いてUI scaleで正規化し、overviewの
寸法参照3箇所を揃える。CentralPanelの一度のfront pointer captureをprimary終端／一覧／
通常canvasで共有し、right recognizerはmasterのrecognize／apply分離APIを共用する。
old-owned releaseの実renderer3surface回帰は追加後に実行し、成功記録は一覧設計書§25.4へ集約した。
新owner／fallback／時間窓はない。
SelectのLatestSeekは既存seek／jumpと同じく新curl対象外で、D3は選択先flatの実表示受理後に
既存`prefetch_next_final_unit`資格へ従う。同期停止経路のソース調査と合流範囲は一覧設計書§25.3へ
記録し、接続記録だけから実行結果・独立受入を主張しない。

**停止時の履歴（以下は§25.1のcoordinator判断前）**:

coordinator開始済みのmaster mergeについて、両側の記録・context所有を保持して
作業ファイルを合流した。git indexは操作せず、統合後の自動検証も未実施。
masterの本の構成の提示許可が既存ownerへ非同期受理される場合、一覧Selectの即時idx比較が
拒否扱いにしてOpenを残し、後着navigationだけが進む接続不足をソースで確認した。
受理／拒否を共通landingから返す契約の設計照合が必要なため停止する。
新しいowner／guard／fallback／pending fieldや背景Selectの再配送は追加していない。
`ui_fullscreen.rs`の機械的API合流も途中で、stage／commit／コンパイル可能とは扱わない。
停止点と再開条件は[一覧設計書§25](detached-book-page-overview-plan.md#25-2026-10-27-master統合記録)。

### 2026-10-26 §1.444 一覧の表示順で前後の本へ移る操作

- 正本: `list-order-book-navigation-plan.md` 第 3 版。設計担当 ClaudeCode と Codex の独立設計レビュー (第 2 版・第 3 版) は、
  context 所有の凍結データを bundle に載せ、利用資格を owner id・表示先・現在の場所から導く方針が、
  症状パッチではなく構造的な設計であることに合意済み。
- 触れる範囲: `ViewerContextBundle` に `list_order: Option<Arc<ListOrderSnapshot>>` を 1 field 足す。初期化・bundle swap・
  fork の `keep_in_main` 分類 (子は空) を明示する。registry の table の遷移規則 (park / mount / fork / promote) は変えない。
- 表示先の判定: 操作は `ViewerPresentation::MainWindow | Fullscreen` で使え、`DetachedWindow`・独立 owner では通知だけ。
  promote 後の旧 main に残った列は、`owner` が新しい main id と一致しないので使えない (消す処理は足さない)。
- 実装の端通知は既存 `FsBoundaryHint::Edge` に `FsBoundaryEdgeScope::Page | ListOrder` を明示した。
  `app/book_composition_permission.rs`・`app/collection_navigation.rs`・`app/native_video.rs` を含む
  既存 producer は Page のまま、新操作だけ ListOrder にする。egui/native のタイトルを共有する。
  `ui_fullscreen.rs` の一時的な `FsKeyAction` で、新操作の intent を既存 local / ROOT /
  forwarded ROOT の共通dispatcherへ渡す。ページ端の既存案内・contextの配送先・viewportの選択規則は変えない。
  bundle の swap / fork / park / promote の回帰は独立した列の保持と旧 owner の無効化を検査する。
- 2026-10-27 独立コードレビュー P2 対応: 既存 bundle 所有の `fs_holdover_tex` の型を拡張し、
  `NavigationSequence` の purpose から動画・音声の `FolderNavigation` の origin へ一覧順由来を引き継ぐ。
  worker 完了後も同じ owner が表示待ちの受付方針を保持し、Ctrl / 兄弟移動の継続と共通入口からの
  乗り換えを拒否する。描画用の旧画像を解放しても origin は owner 終了まで残す。
  sequence の終端失敗・パスワード待ちは既存の phase / modal の受付規則に従い、
  旧画像を保持していることだけでは新しい要求を拒否しない。
  detached の既存 producer は通常由来のまま。既存の初期化・swap・fork・終了を使い、
  registry の遷移規則・context 配送先・viewport 選択・新たな並列状態 field は変更・追加しない。
  この所有者拡張は設計担当と独立 reviewer が構造的修正として合意した。
- 実装で範囲が変わったら、この記録を更新する。

### 2026-10-23 §1.419 起動系の明示要求を受付順に揃える

- 正本: `startup-diagnostics-plan.md` §6.2.2 第3版。設計担当 ClaudeCode と
  Codex の独立設計レビューは、受付時点と既存 lease 指定の終端を揃える構造的修正であり、
  guard・待機・repaint による症状パッチではないことに合意済み。
- `app.rs::open_bookmark_browser_row` は detached 行きも main の共通受付を1回通す。
  `GridFolderCandidate` は走査開始で未解決の起動要求を退役し、main 合流では再退役しない。
  走査の取消は既存 `cancel_folder_pane_open` と対象 lease の loading shell 終了を使う。
- `startup_ops.rs` は Activation としおりの受付を既存取消の合成へ集約する。
  main 投影中の pending と process 共通 resolver / 変換だけが対象で、独立 detached context の
  AwaitingPage / Media 待ちは総走査しない。snapshot 仮受付中の BookmarkRow 継続は既存 held に置く。
  新しい detached 述語・状態・viewport 配送・placement 保存先は追加しない。
- 自動検証と mutation の結果は正本 §6.2.2 の実装記録へ集約する。実アプリ検証は未実施。

### 2026-10-23 §1.417 本を優先するレーティング操作

- 触れた範囲は画像閲覧と native 動画 / 音声のキー処理の既存レーティング節だけ。入力を受けた viewer context が
  mount されている間に、その context の採用済み `ProjectionRecipe` と物理状態から対象を
  一度だけ値で確定し、既存のアイテム / コンテナ保存・公開・Undo 経路へ渡す。
  F12 側からメインの現在フォルダを評価対象にせず、本キーは親一覧の本セルと同じにする。
- 設計担当と独立レビュー担当 (Codex gpt-6.1-sol / xhigh、
  SID `01a166e6-c2f3-7ff0-b8cf-e4a4ce5721a1`) は、対象解決の所有境界を明示する構造的変更であり、
  症状パッチではないことに同意した。これは事前設計への合意で、独立完成レビューの受入を意味しない。
- detached 述語・viewport 経路・context lifecycle は変更しない。新しい状態・窓判定・
  待機・再試行・追加 repaint・本判定用の同期 I/O は導入しない。
  詳細は [本を優先するレーティング操作](book-preferred-rating-plan.md)。

### 2026-10-22 §1.165 selectorから受理素材の表示基準を保持する

- 設計担当と独立レビュー担当の合意に従い、通常thumbnailの選択から保持・再描画まで、
  handleと不変の `MaterialDisplayBasis` を一体で運ぶ。producer選択はResource、
  保持presentation選択はPayloadとして分け、保持素材からhandleだけを取り出して再構成しない。
- passive単ページ／見開き／連結snapshot captureと既存holdover、ViewerContextBundleの
  消しゴム下地保持へdescriptorを通す。capture時のfit設定snapshotは既存責務のまま残し、
  素材の基準をlive idx・texture IDから再探索しない。context間で共有するtextureでも
  素材属性は各ownerの値を保持する。
- legacy source-layoutのlayout単位と受理raster参照寸法もfit descriptorへ値で捕捉する。
  passive replayでlive source寸法へ戻さず、PDF page-boxと物理pixelの区別を維持する。
- これは素材と由来の保持を完成させる構造修正であり、detached述語、viewport生成・登録、
  lifecycle、focus、host/runtimeの所有・切替条件は変更しない。同期I/O、待機、retry、
  再同期mapや追加repaintを導入しない。全方式の倍率契約の統一も行わない。

### 2026-10-22 §1.165 100%表示基準の分離

- 正準座標寸法と100%表示寸法を別型にし、既存fit descriptorに後者を保持する。
  passive snapshot／保持unit／white companion／再描画も捕捉時のdescriptorを使うため、
  GPU clamp後の普通素材を正準座標の大きさへ戻さず、部分代役と本画像で同じ100%になる。
  AI完成時の実出力texture基準、RAW／PDF／連結読みの既存規則は維持する。
- resourceとfitの値の保持を直す範囲であり、detached述語・viewport lifecycleは変更しない。
- 指定倍率の再レビュー追補: 単ページsnapshot／display-unit captureと見開きの指定fitは、
  同じ素材所有A/O resolverを通す。部分素材はcoverageの正準寸法とcrop前raster、保持presentationは
  捕捉済みdescriptorを優先し、thumbnail退去後にlive idxの寸法へ戻さない。
  frozen replayの指定値・倍率制限は既存の捕捉値を維持する。既存resourceの由来・fit保持を
  完成させる構造修正であり、述語・viewport生成・context lifecycleへの変更はない。
- 最終P2追補: 全面thumbnailの指定倍率もproducerと同じGPU clamp予測を含む共通A/O resolverへ
  統合する。単ページsnapshot／display-unit capture／連結snapshotはこの値を既存fit descriptorへ
  捕捉し、保持素材の由来を維持する。新しいsnapshot状態や再同期を追加せず、述語・viewport・
  context lifecycleは変更しない。通常rasterの3flow共通化は設計担当の最新方針に従う。

### 2026-10-21 §1.165 独立レビュー追補

- P1 の幾何修正に伴い、passive snapshot の連結／単ページ／見開き prepare は通常描画と同じ
  resource の coverage を含む可視範囲要求を使う。部分素材の正規寸法と整数 sampler 密度を分け、
  captured pair の指定 fit 基準も live pair と同じページ寸法境界に合わせる。
  capture 済みの由来・素材を正しく再提出する変更で、述語・viewport lifecycle は変更しない。
- P2 は preview DB の加法 migration と worker の生成物照合に閉じ、context 所有／失効規則を変更しない。
  P3 は実入力 handler から部分素材／空交差の描画提出・出力採用・ready 通知・次ページ確定を通す
  headless 回帰を追加する。Unknown の利用方針は既存の一か所の判定を維持する。

### 2026-10-21 §1.165 B1: crop 済み代役の生成由来を素材と一緒に保持する（実装・自動検証済み・独立レビュー受入可・ClaudeCode の隔離環境で実アプリ確認済み、利用者の実機確認は未）

- 合意: 利用者から提示された ClaudeCode の採択方針と独立設計レビュー
  `design1165-out.md`／`design1165-r2-out.md` の合意に基づく。passive detached の capture／
  再描画へ素材の収録範囲を通す変更は「素材と由来を保持する構造修正であり、症状パッチではない」
  という双方の判断を採用する。生成時 metadata の同時永続化、native ROI と coverage の区別、
  全ページ下地と部分素材の分離を B1 の範囲に含める。これは事前設計への合意であり、独立完成
  レビューや実機受入れの証拠にはしない。
- 触れる範囲: `source_coverage.rs`／`edit_preview_cache.rs` の生成・永続化、thumbnail 応答と
  context-owned Loaded／寸法 cache、既存 `FullscreenPaintResource`／
  `FullscreenPresentationResource`／paint payload、`displayed_image_transform.rs` の共有
  `source_region_texture_quad`、`ui_fullscreen.rs` の snapshot capture／保持／再描画と補助表示、
  `ui_fullscreen/page_turn.rs`／`page_turn_animation.rs` の canonical material。
  active detached は通常描画と同じ resource を使い、passive は捕捉した素材と generation-time
  coverage を一緒に保持する。capture 後の thumbnail 退去・置換や同じ idx の別 context から
  位置を推定しない。navigator／ルーペ／パノラマ navigator／SNS 分割プレビューと保持素材復元も同じ契約へつなぐ。
  active snapshot の単ページ幾何も捕捉済み resource を受け取り、裸の texture から現行 cache を再探索しない。
- 所有・幾何: 一覧の比率は crop 後、部分素材の構成／fit の基準は crop 前。正規座標、生成 raster、
  PDF layout 寸法を分け、実 `pixel_bounds` の floor／ceil 結果を preview の WebP 参照と同時保存する。
  PDF page-box cache の既知 layout も独立 nullable 列へ同時保存・復元し、preview hit のための
  追加 IPC／待機を作らない。通常画像／旧行の layout は `None` を保持する。
  coverage は表示 trim／split の要求や native ROI と別に保持し、全画像 transform 上へ部分画像を
  配置する。紙めくりは全ページ下地と `PartialTexture` の domain を分け、交差なしでもページ
  occurrence／receipt を失わない。現在 crop の値から保存素材の収録範囲を再構成しない。
- §2 との整合: runtime／binding／live dispatch の detached 述語、HWND 同定、viewport 生成、
  placement／focus／z-order、mount／park／promote の lifecycle は変更しない。素材・由来を
  既存 resource owner へ載せる簡素化を選び、新しい detached flag、idx 別 metadata map、
  全 context reset、失効同期の待機、時間窓／retry を追加しない。まれな保存失敗は既定方針で割り切る。
- 互換・範囲外: released v6 preview は nullable geometry の加法 migration で行と WebP を保持する。
  旧 Unknown は一覧で使い、現在 crop ありの代役には共通 typed policy の理由付きで使わない。
  新生成の geometry は現在 crop と独立している。設計レビューが指摘した
  `reset_export_crop_mode` の Escape 時の確定／取消問題は別件として報告に留め、今回変更しない。
- 検証: focused 回帰119件成功（`target/coverage-focused-r3.log`）。producer/DB、worker受理、
  回転・fit・trim/split、左右到着順、退去・保持、context隔離、native ROI、部分素材のanimation、
  navigator/SNS previewを含む。AI到着の幾何試験は拡大素材を渡す契約検査であり、実AI workerの
  実行証拠にはしない。lib全件の成功台帳は `target/test-lib-full/`、UI snapshot／core check／
  確認用buildの実行結果は最終引き継ぎへ記載する。workspace全gateの前提であるrelease内包用
  core／remote／EPUB workerの3本はこのworktreeに未配置。独立完成レビュー・実機操作は未実施。
  最初のlib全件は14,013成功／2失敗。通常素材のnative ROI出力を補助表示へ選んだ2件であり、
  coverage付きの全画像入力をnavigator／SNSへ共通供給する修正後、関連focused194件は成功した
  （`target/coverage-focused-r4.log`）。最終lib gateはこの修正を含むソースで再実行し、
  14,015成功／失敗0／既存skip63（471.074秒）。台帳は
  `target/test-lib-full/8014b5fc01e022d5b69b827cd2b7061a4c6d008b2c045a78e9757fe7d4085ca6.json`、
  ソース識別子は `8c916412509518b424f036cd5d2b5b3d661a118b3f3c8e027a8339c08217e615`。
  UI snapshotも195件成功、基準PNG変更なし（`target/coverage-ui-snapshot.log`）。
  最終core check、`cargo fmt --check`、UI glyph検査（0件）、`git diff --check`成功。
  `build-dev.ps1 -PreserveRuntime`は通常featureでcore／remote／EPUB workerを生成し、VCRT検査も成功
  （`target/coverage-build-dev.log`）。製品起動・独立完成レビュー・実機確認・コミットは未実施。
  検証完了後は本記録を含む文書だけを更新し、Rustソース／snapshot PNGは変更していないため、
  上記結果を引き継ぐ（文書追記だけを理由に同じテストを再実行しない）。

### 2026-10-21 §1.285 起動 open の main 所有要求だけを退役

- 触れた範囲: `src/app/startup_ops.rs` の未解決 open と activation-held 鎖の退役。
  Bookmark owner の既存 `detached_lease` を読み、独立 reader 所有の resolve は保持する。
  viewport routing、detached の生成・切替・描画経路は変更しない。
- 判断: 新しい main 要求の受付で取り消す対象を main 所有へ限定する所有境界の修正であり、
  guard・遅延・再試行による症状パッチではない。ClaudeCode と独立レビュー担当の双方が
  この範囲を構造的修正と合意した（独立レビュー担当 = Codex gpt-6.1-sol / xhigh、2026-10-21）。
- 回帰検査: main のコレクション受付後も、直接または activation-held 鎖内にある
  detached Bookmark resolve の receiver と cancel token を維持する。

### 2026-10-20 §1.384: 別ウィンドウの配置を物理座標で 1 か所が持つ

- 発端: 倍率の違うモニター (150% / 100%) で、別ウィンドウの動画が 1.5 倍の座標 (画面外) に作られた (利用者の実機報告 2026-10-15)。
  placement は R2c どおり window_id ごとの runtime が正本だったが、値がその窓の DPI で割った論理値で、egui-winit が窓の
  **そのときの** DPI で物理化していた。作成直後の窓の DPI は対象モニターと無関係なので、正本が 1 つでも変換境界が複数あった。
  BA-6 / R2c (主)、BA-2、BA-7。
- 構造: runtime placement・F11 の restore・保存値を物理外枠矩形にし、窓への適用を `src/detached_window_geometry.rs` の
  1 つの境界 (`apply_outer_rect`、DPI をまたぐときは対象モニターの DPI へ移す staging を経る) に集めた。HWND 登録の全入口で
  適用し、runtime の型付き状態 `HostPlacement` (incarnation 付き) が適用と root 側の表示要求の保持を持つ。builder は host を
  作る前の仮の配置だけを持つ (既存 latch のまま)。active の可視化は既存の順序 (nested immediate の明示 command は primary の
  出力で処理される) に乗せ、可視化の owner・一回限りの表示指定は変えない。passive は可視化を変えず採用時に適用する。
  最大化中の窓への適用は F11 と passive で共通の 1 規則 (`IsZoomed == false` を確かめてから適用)。
- 合意: 設計第 6 版 (docs/detached-dpi-placement-plan.md) で、設計担当 ClaudeCode と独立設計レビュー (GPT-6.1 Sol / xhigh) の双方が
  「症状パッチではなく構造的修正である」ことに合意 (第 1〜6 版すべてで同意を維持、第 6 版で ACCEPT WITH CHANGES)。
  独立実装レビューも同じ主張に同意。画面外を見つけて戻す補正・時間待ち・再試行は入れていない。
- 触れた範囲: detached の HWND 登録入口 (created / unclaimed adopted / skipped-snapshot recovered / deferred adopted / watcher repair /
  ParkedLive)、builder の配置、F11 の入る / 出る、root 側の表示要求 (トレイ復帰・native 遷移・再アクティブ化) の共通 helper、
  ParkedLive の新規 host の Hidden 作成、位置の記録、設定 (新 field と旧 field の移行)。rect 一致探索・キー入力 subclass・
  状態遷移・park / promote の所有境界・F11 遷移の Settle 時間待ちは変えていない。既定サイズ拒否の防波堤は単位だけ物理にした。
- 検証: DPI をまたぐ staging は、2026-10-21 に倍率の違うモニター (150% / 100%) の実 HWND 試験 (非表示の winit 窓) で、両方向・装飾あり / なし・境界またぎ・モニター超過・画面外からの開始の全ケースが Exact。製品での利用者の実機確認は別に行う。
  メインから開く全画面 viewport は同型だが範囲外 (backlog §1.408)。

### 2026-10-20 §1.232 第5回レビュー: viewer 不在の一覧採用

- 利用者が提示した独立レビューは、一括終了の合流と内部 reopen / park / F12 の
  内容 teardown 分離を構造修正として妥当と判断し、未合流入口は他に発見されていない。
  今回は第4回で広げすぎた「一覧採用も常に viewer の終了」という分類を修正する。
- stack は既存 park の後に共有セッション所有述語を読み、viewer 実在時だけ終了する。
  他の前回無条件化箇所も、一覧操作・metadata 境界と viewer 終了を区別する。
  [入口表と理由](version-highlights-plan.md#22-第5回レビュー-一覧採用と-viewer-終了の区別2026-10-20) に記録する。
- detached の述語・open / close / mount / park / F12 / viewport / registry / HWND 経路は変更しない。
  既存述語による入口の適格性判定のみを修正し、新規状態・遅延・repaint は加えない。
  今回差分の独立レビュー承認を取得済みとは扱わない。

### 2026-10-20 §1.232 第4回レビュー: 終了入口の監査と設定変更時の予約退役

- 変更前 `48e2ddff4` の close 全呼出しと index / presentation / viewport / session の
  状態解除箇所を抽出し、真の終了・内部差替え・所有移譲・表示 cleanup に分類した。
  全入口・index-only 判定の採否と例外は
  [version-highlights-plan §2.1](version-highlights-plan.md#21-終了入口の監査1232-第4回レビュー2026-10-20) に記録する。
- 今回は読むだけでなく、**設定変更による終了を既存の予約退役点へ接続する**。
  main は列挙/製本待ちで index がなくても session が生き、context は一括終了後も生存するため、
  viewport flag の解除や detached context の退役だけでは再開予約が終わらなかった。
  倍率・フォント・Remote の全 viewer 終了を一つの API に寄せ、専用全画面の一括終了も
  `close_fullscreen_to_completion` へ通す。main の対象判定と通知は同じ既存 owner 由来の述語を使う。
  App 共通 viewport flag は別窓の退役後も残り得るため、表示 cleanup と投影中 session の
  終了を区別する。一覧だけの main PDF password と active detached の併存も回帰で固定し、
  窓だけの表示状態を根拠に兄弟の要求を取り消さない。
- 通常 `close_fullscreen` も真の終了処理へ合流させ、内部 folder-nav・snapshot 再開・park 後の
  内容解除などは明示的な `close_fullscreen_content` に分ける。予約の退役は引き続き
  `retire_viewer_reopen_requests(context)` に集約し、兄弟の書庫予約は owner ID が一致するときだけ扱う。
  metadata の特殊終了は既存方針を維持したまま同じ終了処理へ接続する。
- detached の open / mount / park / promote、viewport 登録/生成/placement、HWND・focus、
  registry の所有遷移、内部 reopen の保持条件は変更しない。変更するのは終了入口から
  既存終端への接続と内容 teardown の呼分けであり、guard / delay / repaint による症状抑制ではない。
  一覧だけの準備を終了対象へ広げず、変換・projection の成功後の一覧採用も維持する。
- 判断の根拠は利用者が提示した第4回レビューの対応方針と、そのコード上の確認。
  backend close / context 退役・内部 reopen / holdover / PDF password・EPUB・registry は
  前回レビューで妥当とされた部分を維持する。今回差分の独立レビュー承認を取得済みとは扱わない。

### 2026-10-20 §1.232: 起動通知の保留と内部遷移中のビューア所有

- 対象は `App::startup_notice_viewer_open` と通知側の visible / modal 判定。
  main の `fullscreen_idx` だけでなく、既存の deferred reopen owner、active detached の
  生存要求、App 外に退避中の active context、他の still/media 窓を読み取る。
  重要な変更点・ネットワーク data_dir 通知・マウス操作の移行案内・初回設定で同じ述語を使う。
- `fullscreen_idx == None` は内部 close→reopen でも発生し、閲覧終了を意味しない。
  毎回既存所有者を読むことで、保留中は描画とモーダル入力停止の両方を無効にし、
  真の取消・終了で所有が終われば通知を表示する。新しい bool / latch / 遅延 / repaint は加えない。
  `fs_viewport_shown` 単独では、閉じた後の cleanup フレームも閲覧中と誤認するため使用しない。
- 同型の継続経路は以下。通常の folder scan / staged Smart・履歴の準備は旧ページを
  採用まで保持する経路もあり、index が残る場合は従来の `fullscreen_idx` 判定で保留する。

  | index が空になる継続・退避経路 | 読み取る既存所有状態 |
  | --- | --- |
  | PDF/ZIP（EPUB の PDF 化後も含む）の列挙後 reopen、明示 leaf / snapshot からの再開 | `fs_nav_after_pdf_enumerate` |
  | 製本 projection 完了・提示許可後の deferred open | `book_deferred_open_wait_active()` |
  | 確認なし変換・直接読取り後の reopen | `archive_convert_deferred_fullscreen_active()` |
  | 採用済み navigation の sidecar hydration 後 reopen | `sidecar_restore_navigation_fullscreen_wait_active()` |
  | navigation holdover に属する従来の exact-page sidecar 復元待ち | `fs_nav_deferred_reopen_wait_active()` 内の context / generation / exact target 照合 |
  | active detached の初回準備・scan / 分類 / 履歴 / 変換 / 列挙 / password / bookmark 待ち | `detached_active_window_alive_wanted()`（既存 session / runtime の生存要求） |
  | active context の App 外への退避、別の still/media 窓への park / promote | `active_detached_context_is_at_rest()` / `detached_image_windows` |

- 変更しない経路: detached の open / switch / close / cancel、context の mount / park / promote、
  viewport の生成・維持・破棄、placement、HWND / focus / z-order、既存入力 routing。
  通知の非表示時に入力を止めないという所有境界の修正であり、detached の症状を
  guard / delay で抑える変更ではない。
- 合意: ClaudeCode と独立レビュー Codex（2026-10-19/20）は、既存 detached 所有状態を読む
  この通知述語の変更を「開閉・viewport 遷移を変える症状パッチではない」と判断・合意済み。
  P2 は内部遷移中の判定漏れ、P3 は本節への記録漏れとして指摘され、今回それぞれを補う。
- 再レビュー P2 への追補: 真の取消出口 `finish_fullscreen_navigation_for_true_close()` に
  `retire_book_deferred_open()` と `clear_archive_convert_deferred_fullscreen()` を接続する。
  既存の列挙・sidecar・folder navigation 取消と同じ境界で再開予約の寿命を終える修正。
  製本 projection と変換本体・一覧更新は継続し、遅着の完了が元の予約で閲覧を再開しない。
  変換の既存 clear helper は holdover も解放するため、navigation sequence の終了処理後に呼ぶ。
  待機画面の Esc / ×、通常の閉じる操作、Backspace のページ一覧戻りはこの出口を共有する。
  detached 初回 Preparing の lease 専用取消は既に製本 permission と該当 lease の変換を
  退役させているので変更しない。detached session/runtime・viewport の遷移経路も変更しない。
  製本の context / generation / scope・candidate correlation と、変換 state が所有する受信口・
  現在の復帰予約を使い、新しい世代・待機フラグは追加しない。
  変換 state は App 共通なので、既存 `ViewerContextId` を発行元として復帰予約に捕捉する。
  共通取消出口はその context が一致するときだけ既存 clear helper を呼び、別 viewer の
  Esc で元の予約を消費しない。捕捉する constructor を App 側（snapshot_ops）へ移し、
  registry の projected identity API の private 境界は広げない。永続データの追加はない。
  同名予約を持つ EPUB 変換は全 phase が可視モーダルで、Esc / × は既存の
  `finish_epub_convert(Abort)` が state・予約・受信口ごと退役させる別の取消契約なので変更しない。
  書庫の `auto_fullscreen` は明示 open 用で、復帰予約を付けるナビ入口は false を渡す。
  今回はその独立した明示 open の契約へ広げず、待機中の復帰予約を退役させる。

- 再々レビュー P2 への追補（2026-10-20）: 上記の「経路を変更しない」は当初の通知述語の
  読取り範囲についての記録。今回の明示指示により、**再開予約の退役境界も変更する**。
  backend の close は UI の待機画面を描画せず `accept_viewport_close_request` から入るため、
  Esc 用の終了処理だけでは全入口が合流していなかった。全呼出し元を追い、
  `close_fullscreen_to_completion` は終端 teardown 用、`retire_context` は at-rest bundle の
  退役用であり、どちらも内部 folder-nav close の共通関数ではないことを確認した。
  既存コードには両者すべてが通る一点がないため、予約所有者の共通終点
  `retire_viewer_reopen_requests(context)` を registry 内に置く。

  | 終了入口 | 共通終点までの経路 |
  | --- | --- |
  | 待機画面 Esc / UI close、通常 close、Backspace のページ一覧戻り | `finish_fullscreen_navigation_for_true_close` → 共通終点 |
  | backend の全画面 close | `accept_viewport_close_request` → `close_fullscreen_to_completion` → 上記終了処理 |
  | backend の active detached close（mounted / at-rest） | `accept_active_detached_window_close` → `close_fullscreen_to_completion`（at-rest は `close_and_retire_context` 経由） |
  | passive detached close、発行元 context の単独退役 | `retire_context` → 共通終点（`begin_retire` 成功後） |
  | 内部 folder-nav close→reopen | `close_fullscreen_for_folder_nav_reopen` → `close_fullscreen`。共通終点を通さず予約を保持 |

  前回 snapshot_ops に置いた製本・書庫の予約退役は共通終点へ移し、context ID が一致する
  所有者だけ退役させる。製本 permission の既存退役を bundle 自体でも使えるようにし、
  Retiring bundle を無理に mount しない。書庫は App 共通予約だけを外し、現在投影中の
  兄弟の lock / holdover は解放しない。close 完遂後の context 退役で同じ終点を通っても冪等。
  context 消滅時の規則は「context 退役時に予約も退役」に統一し、完了を待って残さない。
  直接読取りと変換キャッシュの両完了は一覧採用後の共通再開 helper で既存 `owner_context` の
  Mounted / AtRest を照合する。一覧採用自体で退役する可能性があるため、予約を取り出す時点ではなく
  再オープンの直前に照合する。生存中の退避 owner は認め、退役済み ID は再開を許可しない。
  変換本体・キャッシュ生成・通常の一覧採用は従来どおり。新しい bool / generation はない。
  同型の再点検で、EPUB も backend close はダイアログ自身の Abort を通らないことを確認した。
  前回の「EPUB は変更しない」はダイアログ自身の Esc / × の契約については維持するが、
  今回は mounted / Retiring bundle の EPUB `deferred_fullscreen` も同じ共通終点で退役させる。
  viewer close では変換を継続し、遅着完了は PDF の一覧準備だけを行う回帰を追加する。
  context 自体を捨てる場合の worker Drop / cancel は従来どおり。
  PDF/ZIP 列挙・folder scan の予約は既存 bundle とともに退役する。App 共通 sidecar 復元は
  既に target context の生存照合・消滅時の discard があり、別 context へ再開を渡さない。
  backend hook を実際に呼ぶ全画面 / detached 回帰、context 単独退役、遅着完了、
  内部 reopen の保持、兄弟 holdover の非干渉を追加した。RawInput の Close 回帰とは区別する。
  `close_fullscreen_to_completion` から既存終了処理へ合流することで、PDF password request
  （bundle 所有）を外した際の共通 editor（App 所有）の扱いも対象になる。共通入力欄の初期化は
  `pdf_password_dialog_path` で所有者が残らない場合だけ行い、既存の兄弟 prompt 非干渉テストを維持する。
  §2 の BA-7（所有者と資源寿命）の境界を揃える修正であり、viewport の生成・配置・
  開閉判断・mount / park / promote の変更や症状 guard は加えない。
  当初の通知述語が症状パッチでないという ClaudeCode・独立レビューの合意
  （2026-10-19/20）は上記のとおり保持する。今回の退役境界変更は再々レビュー指摘への
  利用者の明示対応方針に沿ったもので、追加差分の独立検収済みを意味しない。

### 2026-10-18 §1.395: 全viewportのsurface窓寸法制約

設計担当ClaudeCodeと独立設計レビュー（GPT-6.1 Sol / xhigh）の合意済み指示を受け、
実装担当もPainterの初回safe／unsafe取り付け、共通resize、status再configure、Lost再作成をsourceで確認した。
Windowsの全viewportで、renderer所有者である`vendor/egui-wgpu::Painter`がHWNDへ固定device上限を登録し、
窓の外寸とconfigure寸法を`max_texture_dimension_2d`以下に保つ。
panicの境界はconfigureへ渡す物理client寸法のdevice上限超過であり、外寸も同じ上限以下にするのは
その不変条件を保証するための保守的な設計である。
取り付け時はdevice確立後にsubclass登録・実窓補正を済ませ、再取得した実client寸法だけをinstallへ渡す。
subclass迂回のresizeも同じ補正へ通し、surfaceだけをclampしない。解除はWM_NCDESTROYに集約する。
実Painter回帰で判明したDXGIの同一HWND制約にも従い、WindowsのLost再作成では旧surfaceを先にdropし、
検証済みの寸法・HWND値だけを新surfaceへ引き継ぐ（従来はconfigure完了まで旧surfaceを保持していた）。
窓とrendererの所有境界で寸法契約を成立させる構造的修正であり、detached固有の症状guard・遅延・retry・
追加repaintではない。既存Painterを単一所有者とし、新pending／placement同期経路を作らない方法で簡素化した。
device要求上限8192、非Windows、`src/`の窓制御・detached述語・rect一致捕捉は変更しない。
純関数・非表示HWND・実Painterの自動回帰を追加する。実装担当による製品起動・画面操作は行わず、
設計担当の最終受入・利用者による実機確認とは区別する。

同日、設計担当の実機確認で製品loggerが寸法制約のlog facade警告を転送しないことが判明したため、
固定target `egui_wgpu::surface_window_limit`のWarn以上だけを既存の非同期sinkへ接続した。
全viewport共通の診断境界の修正であり、窓制御・detached状態は変更しない。
LimitingはDefSubclassProc前の要求が上限超過、または処理後の寸法を実際にclampした
各WM_WINDOWPOSCHANGINGにつき1件記録する。winitが要求を大きくした場合も記録する。
ログ抑制状態とWM_ENTERSIZEMOVE／WM_EXITSIZEMOVE追跡は撤去し、Correcting・失敗も毎回残す。
通常の対話リサイズはWM_GETMINMAXINFOのptMaxTrackSizeで上限に止まる。
従来のWM_ENTERSIZEMOVE後のSetWindowPos100回試験は合成された超過要求であり、通常ドラッグの証拠とはしない。
実Painterのzero-client取り付け・描画でconfigure／acquireを行わず、非ゼロresize後は描画できることも
非対話回帰の対象とし、製品の実機受入とは区別する。

### 2026-10-15 C1採択: 独立readerの受動更新停止

**現在の利用者採択はC1だけ。案Aは不採用の履歴として保持し、source／main-owner境界の考え方だけを参照する。**
[C1設計と案Cの影響調査](detached-snapshot-reader-plan.md)が現設計の正本。BA-7に対し、独立readerの受動FS観測をなくしてitems／ProjectionRecipeを
既存contextで保持することで、観測→保留→再採用の組合せを減らす構造案。
通常linkedはmainと同じbundleのままとし、linked中の観測・選択連動・最初のpromoteを変更しない。
独立reader／promote後だけを対象とし、C2（全別窓のopen時分離）／C3（欠損skip拡張）は今回行わない。
metadata publication／初回sidecar／PDF epoch／明示mutationのhandle解放／Append終端・Undoは残す。
P2に対しては既存FolderRefreshCauseで受動Externalと能動Operation／BookAppend系を区別し、
receiptなしAppendもBookAppendExternalを維持。要求・合流・保留・完了・restartで由来を落とさず、
独立化時も能動終端・必要な保留を残してwatchだけを復活させない設計を追加した。
新bool／pending owner・rect推測・時間窓・assert回避は採らない。native／renderリワーク残項目を急ぐ条件にはしない。
独立レビューはC1の構造修正に同意済み。最後のP2（整理完了の能動由来）を補完し、利用者指示でC1だけを実装した。
`ProjectionRecipe`とregistryのmain identityから観測資格を判断し、fork／promoteで受動資源を退役、
旧購読proof付き能動走査は既存holdへ戻す。`check_external_folder_changes`全呼出し元を監査し、
整理Copy／Move終端はcause付きOperationへ配送。要求・保留・合流・応答・restartのcauseを保持する。
assertを維持し、main／linkedの監視・最初のpromote・能動終端は残した。
追加の独立コード確認で製品コードのP1／P2はなし。実binding／sessionのhandler回帰と検証結果は
[C1実施記録§9](detached-snapshot-reader-plan.md#9-実装と検証記録2026-10-15)を参照。実機確認済みとは扱わない。

### 2026-10-15 §1.375 検索終了後の独立readerへの物理更新（案Aの履歴・今回不採用）

当初の案A選択は、その後の利用者決定でC1へ変更した。
[§1.375 plan §9](section375-operation-reconcile-plan.md#9-検索終了後の独立readerと物理更新の所有境界案a設計)は初案の履歴。
**以下のreader観測・保留は現C1には適用しない。source／main-owner境界の考え方だけを参照する。**
itemsと同寿命の既存ProjectionRecipeを観測資格へ接続し、検索flags終了後のretained結果を
検索前folderの走査で置き換えない。registryのmain identityとreader binding／sessionから更新先を導出し、
main一覧置換だけが従来どおり動画／音声をpromoteする。非mainの物理readerの実変更は既存の
context別folder_refresh_pendingへ配送し、再生中には採用しない。要求・完了・restart・保留消費で
同じ判断を使い、新pending／bool／ownerは追加しない。main以外のmountは正常なままとし、
plan_promoteのassertとnative viewport／player lifecycleは保持する。
BA-7に対し、推測flagsではなくaccepted sourceと更新先所有者を正本にする構造修正とCodexは判断する。
promote判定だけのguard、false側での再生終了、rect推測・時間窓・retryによる回避は採らない。
案B（再生開始から独立readerへ所有移動）は今回の範囲外。
**これは不採用案の履歴であり、この案でコードへ進まない。コード変更・検証実行なし。**

### 2026-10-14 音楽ビューの音名配色メニュー（鍵盤設計 §15）

[鍵盤設計 §15.5 D7](music-keyboard-harmnet-plan.md) に記録された独立設計レビューと
設計担当（ClaudeCode）の合意に基づく。実装側も症状パッチではなく構造的に妥当な追加であることに同意する。
`draw_music_top_chrome` の呼出側からメニューボタン表示の引数を渡し、通常の音楽ビューは表示、
parked-live は非表示とする。鍵盤へは保存された配色方式を値で渡す。
detachedの述語、viewport所有、park／復帰、配置・フォーカス・再生成の経路は変更しない。
通常ビューのメニューは既存の排他的 `FsOverflowPanelState` と閉じる経路を使う。
独立実装レビューと検証結果は鍵盤設計の今回の検証記録へ集約する。

### 2026-10-14 next-list／masterの既存所有境界の統合

利用者指示のno-commit mergeで、§1.375のcontext別Folder観測とmasterのPDF render owner／
BookCompositionReadを同じ既存bundleへ保持する。両ownerのcreate／fork／mount／park／終端を
独立に維持し、direct-readerのmain basis復元では観測世代の再束縛とmainだけのPDF失効を行う。
§1.373のmutation受付はmasterの安定PageAdjustmentTargetへ接続し、readonly mountでは失効させない。
両側の承認済み構造を接続する統合であり、detached症状へのguard／時間窓／再openを追加しない。
viewport／geometry／HWND／focus／recreate述語は変更しない。境界のread-only照合でも追加の設計選択はなく、
統合差分の検証は[§1.375 §8.5](section375-operation-reconcile-plan.md#85-masterとの統合2026-10-14)へ記録する。

### 2026-10-13 §1.340 TILE12: 表示切替前の物理primary終端

`945c21cf3`のTILErev7はREVISE（P2 1件）。TILE11の2指摘は解消確認済みで、独立reviewerは
共通入力／案内の構造合意を維持している。利用者指定どおり、Esc／Oによる一覧取消とprimary
releaseの同frame配送を、表示内容より前の共通入力寿命境界で処理する。
実viewerのCentralPanel入口で既存primary helperをkey handler前に一度呼び、局所decisionを
通常pointer／一覧へ渡す。終端frameのSuppressを保ったままpersistent PointerStreamを終え、
次の通常clickへ抑止を残さない。Open／Closedごとのguard、pending field、別ownerは追加しない。
rootのキー転送やpassive投影は別viewportの物理終端を採用せず、既存context／native ownerを保つ。
既存focus grace／touch遷移、新規detached述語／viewport／registry／HWND policyは変更しない。
物理primary PointerStreamの入力寿命を表示状態から分離する構造修正であり、症状パッチではない。
限定独立設計／完了レビュー（Sol/xhigh）は各ACCEPT、完了レビューP1／P2／P3なし。
新規実renderer回帰1件（6組）とoverview 102件、touch 126件ほかの関連回帰が成功。
fmt・監査・通常／portable check・build-devが成功。最終test-full 1回はPASS／exit 0、
親suite合計13,594 passed、0 failed、64 ignored。製品起動／git add／commitは行っていない。
詳細・実renderer6組の回帰と最終証拠は[一覧設計書§24](detached-book-page-overview-plan.md#24-キー取消とprimary-releaseの同時配送-tile122026-10-13)へ記録する。

### 2026-10-13 §1.340 TILE11: 共通入力・案内のrenderer接続復元

`13f70e9aa`の独立全体レビューはREVISE（P2 2件）。一覧のCentralPanel early returnが
右ドラッグ／gestureの認識とgamepad X ring guideの描画を省略し、許可／禁止の実行gateと
labelがあっても実rendererから到達しなかった。R5双方合意済みの共通入力／presentation契約を
維持する構造修正として、[一覧設計書§23](detached-book-page-overview-plan.md#23-一覧で省略された共通入力案内の接続tile112026-10-13)の限定独立レビューはACCEPT。

`src/ui_fullscreen/viewer_chrome.rs`へ既存primary suppression終端／右ドラッグ取消、
右ドラッグrecognizer、中ボタン短押し、F11 borderless transition step、共通overlay／dialogを
抽出し、通常callerのguard・タイミング・描画順を保持してactive一覧も同helperを使う。
passive guide labelはそのimmutable `overview.executable_actions`から解き、現在の別ownerの
modeを流用しない。通常ページ送り・pan／zoom・画像menuとstill-only描画を一覧へ開放せず、
prime black frameではbody／guideを描かない。新owner／scope／state field、HWND捕捉・placement、
native入力policy、追加の時間窓は導入しない。操作ごとの症状guardを追加する修正ではない。

独立Sol/xhigh完了レビューと追補はACCEPT（P1／P2／P3なし）。right／middle配送後は同じ
stamp／owner／viewport／pageとpresentationの境界を通し、surface切替後に旧phaseの局所
navigation結果・同frameの別入力を再利用しない。OS closeを保持し、F11中の一覧を黒で塗る。
新規10実renderer回帰、passive A／B対称回帰1、pure案内snapshot2を含むoverview 101件が成功。
通常／portable check・fmt・監査・build-devと最終test-full 1回が成功。全体gateは13,593 passed、
0 failed、64 ignored。最終gateの実数は[設計書§23](detached-book-page-overview-plan.md#23-一覧で省略された共通入力案内の接続tile112026-10-13)へ記録する。
ラベルpure test／overview単体snapshotの成功を入力→paint→releaseの到達証明には使わない。

### 2026-10-13 §1.340: 一覧中の回転完了consumer接続漏れ

`503e33d7b`の利用者／ClaudeCode実機報告を、型付き需要計装と修正前headless rendererで調査。
画像／ZIP／PDFとも、Loadedだが回転未確定のページがworker完了後もplaceholderになる回帰を確認した。
唯一のproduction pollが一覧中に通らないstrip描画にあり、一覧のstart／投影に完了採用が欠けていた。
R5の双方合意済みcontext-local worker／consumer契約へ戻す修正として、独立Sol/xhighの
限定根因／修正設計レビューはACCEPT。同じ需要dispatcherのconsumer適格性確認後に既存pollを接続する。
第二owner／状態field／force reload／追加repaint loopは作らず、passive／readonlyの投影、
park／close／fork／swap／世代取消、detached述語・viewport・HWND・placementは変更しない。
実機の新しい計装ログによる再確認は利用者が行う。証拠・回帰・検証結果は
[一覧設計書§22](detached-book-page-overview-plan.md#22-一覧の未生成が残る不具合2026-10-13)に記録する。

### 2026-10-13 §1.341 黒paperと先頭配置の設定採用

利用者採用の[page-turn plan §26](page-turn-animation-plan.md)に従い、local pagedの演出ON時だけ
先頭配置を実効ONにする。保存値・連結・Remoteは保持する。ON/OFF geometry変更は既存の
全context設定取消に集約し、各mounted/parked ownerの未配送ready・旧Flat・採用済completion
receiptを退役する。一件のcontinuationは同ownerに保持し、新canonical flat採用まで解放しない。
単頁はrect/UVを保った共通黒paperに揃える。品質変更だけのfreezeは保持し、
Center/Side等のplacement変更をreal geometry変更として通常prepareへ再bindする。
独立GPT-6.1 Sol / xhighは既存owner境界での構造修正として合意。新pending/state owner、
viewport/host述語、mount/deposit/worker世代、native focus/placement経路は追加・変更しない。
通常mountの兄弟取消は行わない。実機採択はcoordinator/利用者へ残す。

### 2026-10-13 §1.375: Folder観測を一覧と同じcontextへ揃える

設計担当のR10と独立設計再レビューLISTrev13 ACCEPTに従い、App-globalだった
watch／rescan／一覧復帰要求を既存ViewerContextBundleへ移す構造修正である。
前回行記録を両fork入口で継承し、新contextのsource／世代／投影条件へ束縛し直す。
元contextの購読・dirty・cutoff・pendingは元ownerに残し、新ownerは独立購読を開始する。
park／mount／closeもそのownerの資源だけに作用し、Aの一致でBの通知をackしない。
症状を隠すguard・時間窓や新しいdetached stateを足す修正ではなく、一覧と観測の所有境界を
一致させる。viewport、geometry、HWND同定、placement、focus／recreate機構は変更しない。
§1.373のAppendへの自動観測配送は捕捉済みcontextごとの既存要求へ接続し、
専用owner／新しい配送台帳を作らない。実装・検証の記録は
[§1.375の設計書](section375-operation-reconcile-plan.md)へ残す。アプリ起動は行わない。

fullで検索画像が閉じた根因は、正規化前scanの `/` と登録後scanの `\` を生文字列hashで
別row keyにしたこと。共通Path hashへ統一し、既存paint試験と実scan／Delete表記回帰で検証する。
新しい独立physical観測の実差分も、そのownerがfullscreenを持つ間は既存FolderRefreshRequestへ
deferする。Mainの別窓動画／音声中の一覧更新は従来どおり採用する。既存のMain-blocking述語を
変更せず、自動一覧採用の所有資格だけをDetachedPhysicalへ接続する構造修正として独立レビューで合意。
新pending／再open／時間窓を追加せず、一覧復帰で消費、元contextのcloseで破棄する。

### 2026-10-13 §1.373: 本追加Undoの終端と既存context境界

利用者が提示したR4案1の独立設計レビューACCEPTに従い、既存BookOpPendingへ
Append／UndoAppendを接続する。追加元のcontextとRoot pollのMain投影を混同せず、
捕捉したownerの通常終端へ配送する。独立実装レビューで、operationと採用先ownerを分けた
型付きrefresh資格（ID・受付revision、owner、exact folder、generation/options、worker構成stamp）
を既存payloadへ載せる方針にも合意した。詳細は
[section373-book-append-undo-plan.md §7.6](section373-book-append-undo-plan.md#76-実装時の所有資格の具体化2026-10-13)。

既存の窓activation受付で本追加receiptを失効させ、一時的なreadonly mountでは失効させない。
UndoAppend中だけ既存modal gateで拒否し、他の本操作の受付規則は変えない。
同operationのrefresh／Undo前readonly解放だけ`FsMetadataBoundary::BookAppend`を使い、
元receiptの失効と既存metadata Undoの掃除を区別する。detached述語、viewport配置、HWND同定、
focus/recreate機構には変更を加えず、無関係な兄弟のitems・cache・generation・scanを触らない。
source ownerのF12終端、Mainへの同本refresh、旧generation／設定のscan拒否、source close後の
成功通知・draft保持をheadless回帰で検査する。実機起動は行わない。

### 2026-10-13 §1.242 G: 画像folder→ZIPのprocess modalとcontext限定採用（実装中）

画像folder→ZIP設計R3の独立ACCEPTは利用者報告（対象`7346683c6`）として記録済み。
今回の製品実装の独立レビューと実機受入は未完了。設計・実装の証拠は
[画像folder→ZIP計画](image-folder-to-zip-plan.md)へ集約する。

変更caller familyはfolder右クリック、構成対象外案内、`app/image_folder_zip_operation`、
共通main/fullscreen/detached modal受付と閉じる受付、既存metadata refresh/context registry分類。
変換は一つのprocess operationが起点`ViewerContextId`・phase・worker・保存票とRemote local-modal leaseを
所有し、背面のopen/navigationと重複開始を止める。新しいViewerContext owner、detached専用bool/Option、
時間窓、rect/focus/placement/HWND/recreate述語を追加する変更ではない。
  G4の既存viewer変更受付（F12独立化、DFS、改名、drop、slideshow、resume記録）を
  同じprocess modalの共通述語へ接続する。各描画viewportのegui modal layerも入力を遮断し、
  所有窓だけに同じ確認Windowを描く。embeddedはroot終端、dedicatedはそのcallbackだけで描く。
  お気に入りの表示状態・標準補正とresume meterは既存FIFO/workerの完了値をメモリへ採用してから
  完了表示へ進む。通常の保存完了が新しいメモリ上の操作を巻き戻すことはない。

F12起点を同じIDの一覧へ変える経路が現行detachedにないため、設計§11.1の利用者決定に従い、
元の閲覧を保ち、成功画面に出力先を示す。mainや兄弟へ選択を付け替えない。
一覧を持つmain起点だけが既存の親folder再読込へ進み、可視ZIPのpath identityを選択する。
同名3択や絞り込みでZIPが不可視でも変換成功を保ち、設定を変えない。

source DAT補充・先行dirty保存は取消でも保持して採用する。source refreshはworkerで取得し、
該当source keyを持つcontextとitems generationを照合して有界chunkで反映する。
元一覧・選択・閲覧modeを維持し、関連しない兄弟のitems/cache/queueを一括resetしない。
root/F12 closeと取消は同operationの完了境界へ送り、保存票や利用者データを放棄して窓を切り替えない。
これは新機能の操作寿命と既存contextへの採用を接続する構造変更であり、detachedの既存症状へ
guard/retry/repaintを足すパッチではない。完了時レビューではこの判断と所有境界を独立に確認する。

ZIPrev3修正（2026-10-13、設計担当の今回指示に基づく構造変更）: 親scanをprocess operationへ
移譲し、selection/terminalを既存hydration continuationの票へ接続する。F12は親一覧へ変更せず、
source補充の採用だけを実際のitem keyとcontext世代で行う。closeは同operationの保存/返却境界を
維持し、rootの既存終了/トレイ設定へ終端後に渡す。兄弟の退役・items/cacheへの一括変更はしない。
詳細と実worker順序fixtureは画像folder→ZIP計画§11.3と修正検証記録へ記載する。

### 2026-10-12 §1.340 R5: 双方の構造合意と実装開始

利用者が提示した独立レビュー結果は `a3bb1775b` **ACCEPT（P1/P2/P3なし）**。
R5の通常fullscreen／メイン内閲覧への拡張も含め、「症状パッチではなく構造的修正である」
ことに独立Codex reviewerが合意し、ClaudeCode側も同意した。§2の着手条件を満たした記録として残す。
[設計書](detached-book-page-overview-plan.md) §10のT1→T5に沿って実装する。
既定O、context-owned state／immutable metadata／bounded exact demand、既存着地とGrid同期、
非active Select破棄を維持し、placement／HWND捕捉／background landingは追加しない。
各chunkのtargeted tests／fmt／通常・portable checkと最終gate・確認buildは設計書へ記録する。
アプリ起動・コミット・CHANGELOG更新は今回の作業に含めない。

T1純粋モデル（`src/page_overview.rs`／`src/lib.rs`）は16 tests／fmt／通常・portable core check成功、
独立完了レビューACCEPT（P1/P2/P3なし）。App／viewport接続はまだ行っていない。
T2の前提照合で、PDF queued promotionがperf_keyだけで兄弟／Remote jobにも作用することを確認。
§8.2／§10の条件に従い、当時の設計書§18に
mandatory-ownerのcancel Arc identityでqueued jobだけを昇格する限定案と、foreground再評価も
同じownerへ揃える接続条件を記載して停止した。独立reviewerは限定構造案へ合意済み、
ClaudeCode側の追加境界合意と実装レビューは未実施。PDF製品コード変更・新たなepoch／取消変更はない。
T1 ACCEPTを機能全体の完成・native入力／focus確認済みとは扱わない。

coordinator追補（2026-10-12）: T1を `588fe1d76` としてコミット。PDF所有は§1.377
`next-effetune` `4510346f5` の独立ACCEPT済みowner ticket／世代付き昇格を再利用する。
旧§18のcancel Arc identity API案は撤回し、別の所有判定を実装しない。
master統合後にnext-tileへmasterを取り込み、既存promotion tracking／bundle移譲上へ接続する。
その間は非PDF UI・キーO・入力・snapshot・マニュアルを先行する指示を受けた。
現行契約は[設計書§18](detached-book-page-overview-plan.md#18-t2-pdf昇格は1377の既存owner-scoped-apiへ接続する2026-10-12決定)。

非PDF先行実装（2026-10-12）: ViewerContextBundleにClosed／Open一覧ownerを分類し、
canonical immutable metadata／読み順と有界thumbnail投影を通常fullscreen／main内閲覧／
detachedの既存surfaceへ接続した。stripと単一foreground exact demandを共有し、局所queued prune／
Pixels・Finalized／RAW取消とroot Gridの保持範囲を既存ownerで扱う。parkはOpenを保持して新規需要を撤回、
forkはClosed。無入力のpassive描画は生成・activationを行わず、commandは実際のactive資格を再検証する。
F11／連動F12の同context移動はowner stamp単位のgeometry cacheを引き継ぎ、実surfaceの変更でreflowする。
一覧終了後の描画は既存Closed／Rebased transitionで再準備し、通常入力を同passで再実行しない。
既定O／有限KeyAction集合をdispatch・help・ring・padへ揃えた。配置／foreground／HWNDの新ownerは作らない。

独立gpt-6.1-sol／xhigh完了レビューは非PDF coherent chunkにACCEPT、P1/P2/P3なし。
readonly `ContextRef::page_overview_view` はimmutable投影だけを返すAPIとして、監査の完全一致指紋を1件追加。
規則・閾値・ファイル除外・known findingsは緩和しない。R5双方の構造合意の境界内であり、
PDF／EPUB要求接続・実機focus／HWND検証・機能全体の最終gateを完了扱いにはしない。
§1.377はmasterへ統合済みだが、この実行環境ではworktree外のGit管理領域のindex.lock書込みが拒否され、
next-tileへのmaster取込みは未実施だった。統合前の検証実数と残工程は設計書§19の履歴へ記録する。

master統合／T2 PDF接続（2026-10-12）: coordinatorが非PDF `f3d5cbe22` をコミットし、
Everythingと§1.377 `4510346f5`を含むmasterをmergeした。3競合の作業ファイルを解消し、
一覧ownerとPDF render owner／promotion trackingのfresh/build/swap/fork/retireを両方保持した。
readonly `ContextRef::page_overview_view` のA4完全一致指紋を維持し、PDF owner／trackingは
既存private分類のままで新規公開API・監査例外を追加しない。Gitのstage／merge commitはcoordinator担当。

一覧のPDF／EPUB要求はstrip共用dispatcherの`PdfPage` admissionと
`promote_viewer_pdf_keys`へ接続した。§1.377のowner/current ticket/key照合とcontext-local Trackingを
再利用し、第二のArc identity、別retry owner、背景着地、presentation／HWNDの新契約は作らない。
R5双方の構造合意と§1.377の独立ACCEPT境界内の接続で、独立Sol/xhigh完了レビューは
**ACCEPT、P1/P2/P3なし**。新規PDF／EPUBの3回帰を含むoverview 85件成功。
最終検証・build実数は[設計書§20](detached-book-page-overview-plan.md#20-master統合とt2-pdfepub接続2026-10-12)へ集約する。
実機PDFium／HWND／foreground／性能の受入はheadless検証から主張せず、製品起動・コミットは行わない。

統合後の監査でEverythingの子testファイルだけにA6が46件出たため、親の既存test条件と同等の
`#![cfg(test)]`を明示した。追加の独立静的レビューACCEPT（P1/P2/P3なし）、再監査exit 0。
既存の末尾A6修正方針と同じで、製品経路・テスト内容・監査規則／allowlistの変更はない。

最終fullで旧stripのcold rotation SQLzero回帰が単独でも失敗した。共用exact需要reconcileが
非表示Bookmark consumerのgetterを呼び、既存eligibilityより先にspread SQLを実行するのが原因。
panel open／Bookmarks tabの既存必須条件をresolver前へ移し、空需要の副作用だけを除く。
独立Sol/xhigh reviewはR5 §8.1の同じ需要所有境界の実装是正としてACCEPT、追加設計／API／owner不要。
有資格時の実spread／draw reachabilityと需要集合は保持する。閉panel／開panel別tabのLTR／RTL・F5を
旧SQLzero回帰へ加え、active保持回帰も確認する。fullは1回に留め、素材／fixture／UI期待値の
補完と確認buildの実数を設計書§20.1へ記録する。HWND／presentation／foreground契約は変更しない。

### 2026-10-12 §1.340: 画像窓内ページ一覧の設計提出（構造合意待ち、コード変更なし）

`next-tile` / `ea060b66e` 基準の
[detached-book-page-overview-plan.md](detached-book-page-overview-plan.md) を作成した。
公開は v4.6.0 の次の版の後。独立レビュー・利用者確認の前に実装しない。
本記録は設計提出であり、ClaudeCode／Codex の構造合意や検収完了を表さない。

- §2 を読んだ上で、一覧状態は `ViewerContextBundle` の単一 typed owner、
  表示先は既存 window_id／context binding、前面サムネイル需要は既存 request owner を
  維持して exact set を一般化する案とした。App-global detached flag、placement の
  第二の正本、rect 捕捉条件、host_lost による recreate、競合回避の時間窓は追加しない。
- R4 未完を前提に active／passive deferred／legacy passive／backstop を棚卸しし、
  同じ bounded read-only overview projection を使う案を記した。passive の入力は
  描画時 identity 付き command と activation を既存 manager／registry 境界へ渡す。
  最初のクリックを単なる ActivateOnly に落とさず、一度だけ元窓へ実行する。
- 一覧の開閉だけで items 世代／兄弟 context／Remote mutation を失効させず、
  需要解除では保存終端を偽装しない。全ページ queue／画像生成、全窓 modal、
  park 時の一覧自動取消を避け、items／構成変更時は既存境界で一覧を閉じる。
- 今後触る予定範囲は App の mounted projection、bundle の交換・teardown、
  detached snapshot／deferred event／activation intent、既存 foreground demand、
  viewport 描画・入力分岐。HWND 捕捉／placement／presentation transition の所有は変えない。
  §1.242 の canonical projection と白紙 landing は統合後の設計再照合が必要。
- 症状パッチではなく所有境界の構造追加にできるかを、実装前の設計 lead／独立 reviewer
  の明示合意に委ねる。製品コード変更・アプリ起動・コミットは行っていない。

**独立設計レビューへの改訂（2026-10-12、対象 `6432e8e04`）**:
利用者が提示したレビューは REVISE（P1 0件、P2 3件、P3 1件）。単一 context owner、
既存 navigation、exact demand 一般化は症状パッチではなく構造追加と評価されたが、
実装着手への全面的な構造合意は保留。以下を設計書へ反映し、再レビュー待ちとした。

- `next-book` `5fb135810` の構成正本に合わせ、一覧は可視実ページのみ。
  白紙は対応実ページセル内の補助表示に限り、独立セル／identity／選択／総数／landing を作らない。
  上記初回記録の「白紙 landing」の検討は撤回し、構成との統合確認は実ページ projection を対象にする。
- toggle は FsCommon、一覧 scope は Global／FsCommon／FsPageOverview。
  一覧の許可 Action 集合と優先順位を dispatch・競合表示・ヘルプ・リングで共有する。
  toggle=Enter と Confirm の競合を同時実行可能集合により表示する。
- passive に可視実ページ全列の immutable metadata を共有し、画像保持だけを有界にする。
  park後のresize／DPI変更で露出した未生成セルも、描画した identity へ最初の一クリックで着地する。
- 入力なしの repaint／resize／サムネ終端では前面化せず、通常resumeはwindow bindingと
  生存HWND／incarnationを維持する。focus移動後の配送済み stamped edge は元contextへ適用し、
  current-levelで破棄／再活性化しない。独立静止画窓のF12無効と連動窓migrationの受入を分ける。

設計書 §13 に指摘別の対応と受入ケースを記録。今回も製品コード・実装・起動・コミットなし。

**R2再レビュー P1へのR3改訂（2026-10-12、対象 `daa32a068`）**:
利用者が提示した再レビューは REVISE（P1 1件、P2/P3 0件）。前回4件の文書対応は確認されたが、
scoped mount内のSelect着地がApp-global active session／presentationを変更する問題で構造合意は保留。
coordinatorの状態組合せ削減の判断を採用し、上記R2記録のfocus移動後のSelect着地案を撤回した。

- Select処理時に元contextが実際のactive ownerでなければ着地させずSelectを破棄し、元窓の一覧を残す。
  遅延Selectを成立させる再activation／scoped mount／fullscreen openを行わず、保留・再配送しない。
- AへEnter配送→B復帰→AのSelect処理で、Bのactive session・runtime・描画先・foregroundが不変、
  Aの一覧Openが維持される受入を設計書§6.3／ケース13・18へ記載。Aへ戻って新しいSelectで選び直す。
- 共通navigationの内容更新／presentation分離、非active窓のClosed投影／backgroundロード回収は
  この機能の契約に追加しない。既存着地はactive contextで使用する。

設計書 §14 にR3の判断と検証範囲を記録。今回も実装・製品起動・コミットなし、再レビュー待ち。

**R3 ACCEPT／利用者決定によるR4対象拡張（2026-10-12）**:
利用者が提示した独立レビュー結果はR3 `015b44c03` ACCEPT、構造的修正であることへ合意済み。
R3の非active Select破棄・元一覧維持の契約は継続する。
利用者確認で通常fullscreen／メイン内閲覧も対象、既定キーを付けることと操作案を確定した。

- 通常viewerのmounted ownerとbundle交換を同じ所有にし、別context／detached窓への迂回を作らない。
  root embeddedのinputをGridへ漏らさず、overviewのcursor／scrollをmain Gridのselected／checked／
  scroll／場所履歴と分離する。既存「一覧を開く」はメインページ一覧への切替として共存する。
- Sを維持した既定キー候補3件（Ctrl+D／Ctrl+W／Ctrl+Q）を設計書§4.2に根拠付きで記載。
  Grid専用Ctrl+Dの既存意味は維持する。最終chordは利用者が選び、今回は設定・コードを変更しない。
- 拡張したsurface所有・active資格・共通入力集合・メインGrid保持は設計書§5.1／§15と
  ケース19／20に記録し、再レビューへ渡す。R3の合意を対象拡張の承認として流用しない。

今回も設計のみ、実装・製品起動・コミットなし。R4拡張再レビューと既定キー選択待ちで停止する。

**R4再レビューP1／既定OのR5改訂（2026-10-12、対象 `7d0d0cf0a`）**:
利用者が提示した再レビューはREVISE（P1 1件、P2/P3 0件）。R3の構造合意は維持、拡張全体は保留。
利用者はO（Overview）を既定キーに決定。閲覧scope、固定キー／マウス／gamepad、編集scopeのOを
静的に照合し、設計書§4.2で確定仕様とKeyAction／同梱defaultの実装前提を記載した。

- coordinatorの簡素化判断により一覧Selectを通常ページ移動と同じ経路・Grid同期に揃える。
  一覧閲覧中／取消はGridを変更せず、受理Select後は通常fullscreen／メイン内／連動F12で
  既存Grid追従、独立窓では既存main非干渉に従う。R4の「選択後もGrid保持」を撤回する。
- `sync_main_selection_from_viewer_idx`／連結seekのcursor・scroll更新／後続連動同期を抑止せず、
  一覧専用navigation origin、着地／Grid同期分離、snapshot／rollback、App-global抑止flagを作らない。
- 受入ケース19は通常移動との対照と、10→40選択後の描画・連結再アンカー・連動同期、
  続く明示Grid操作を含む。R3の非active Select破棄／元一覧維持の契約は変更しない。

設計書§16に判断と検証範囲を記録し、R5再レビュー待ちで停止。今回も実装・製品起動・コミットなし。

### 2026-10-12 音楽ベース表示の共通基音推定への移行 (§13、第2段階)

[鍵盤設計 §13.7 P4](music-keyboard-harmnet-plan.md) と利用者の実装指示による。
`src/ui_fullscreen.rs::draw_parked_live_music_window` の `MusicSpectrumState::draw` 呼出から、
旧タイムライン解析由来の▼引数を除去した。通常表示も同じ変更を行い、spectrum自身が
鍵盤と同じ再生中の確率から絶対MIDI鍵を選んで▼へ渡す。
これは▼のデータの出どころを鍵盤と揃える機能変更であり、detachedの症状パッチではない。
detached述語、viewport経路、park／復帰の所有・遷移、Norm引数は変更していない。
既存のpark／復帰回帰にはBass結果の保持・採用の検査を加えた。
設計側の判断は§13.7末尾に記録済み。実装側も上記主張に合意する。
独立実装レビューの合意・自動検証は鍵盤設計の今回の検証記録へ追記する。

### 2026-10-11 §1.341 Pairの移動背とpin枠（構造確認待ち）

利用者option Aによりprojectionのframe-local H/static poseを共通progressで移す。canonical destination clipは既存transform viewportとpainter clipの交差から捕捉する。context resource、normal mount/deposit/fork、native viewport dispatch/placementは変更しない。pin gateを共通helperへまとめ、測定に基づき固定128 MiB capを撤去（有限fullscreen10%、無制限1 GiB）。shared weak inventory/dedup/batch leaseとcontext別退役を維持し、兄弟contextを消さない。これはprojectionと既存pin admissionの構造変更であり、独立確認・実機受入れは未了。


### 2026-10-11 §1.341 resident素材でのturn開始（構造確認待ち）

利用者決定のfinal-only撤回に従い、contextのAcceptedOfferがincoming typed resident resourceとlogical content bindingを所有する。共有weak inventoryへaccept source pinを加え、通常prepare後のnative ROIもdedup会計する。turnとcanonical flat採用までは保持素材・最初のplacementを使い、通常producer/upgradeは止めない。source品質publicationのinput epoch更新と実編集を分け、当該contextのitem/edit/params/comic/view/layout bindingを維持する。既存close→continuation commit→captureとflat-firstで保持を解く。fork、park/mount/deposit、兄弟cancel、F12動画拒否、viewport/native生成経路は変更しない。変更範囲はui_fullscreen.rsの通常selector/prepare済素材束縛、page_turn.rs/barrier.rsのowner/lease/採用照合、回帰fixture。新pending・queue・wait・producerを作らない。詳細はpage-turn plan §22。独立構造確認・完了レビューや実窓受入れの合格は主張しない。

### 2026-10-11 §1.341 A0: context単位の紙めくりpresentationと共有会計（確認待ち）

2026-10-11 HUD追補（`bf3b2fae0`）: 既存PC静止画HUDに全体設定のON/OFF行を追加し、Preferencesのadoption処理へ合流する。既存`deactivate_all_page_turn_presentations`を設定変更時に再利用するだけで、detached述語・viewport routing・bundle/workerの所有契約は変更しない。F12からの変更が全体設定と各presentationに反映し、兄弟のitems/idx/input sequenceを変えないことを既存context test内で検査する。設計担当ClaudeCodeの判断で既存overflowの`Settings::save()`へ保存を接続し、DB再読込を同testへ追加する（判断者の訂正は`e3a328ff6`。HUDへON/OFFを追加する利用者要求とは別の保存経路判断）。projection追補は描画先transformのeffective pppをpure geometryへ渡し、独立に丸められたpaint矩形の比較を物理1px以内へ定義する。viewport origin/clipの正本、destination binding、resource/context所有者は変更しない。構造的なgeometryの比較単位修正として記録し、独立構造合意・実機確認を主張しない。詳細と範囲はpage-turn plan §14。

R3は利用者からACCEPTと伝達され`0f6ad9f19`へ統合済み。今回のA0未コミット差分は、
`src/ui_fullscreen/page_turn.rs`のtyped `PageTurnPresentation`を既存`ViewerContextBundle`へ接続する。
Inactive/Flat/Offered/Turningは当該contextの提出済みunitとimmutable paint resourceを所有し、
operation factは配送先context/window/viewportとstable operation IDを保持する。
通常swap/deposit/mount/pause/parkで兄弟のpresentationを取り消さず、forkはInactive、実際のclose/非表示/取消は
対象ownerだけを退役させる。共有input_seqを操作identityや配送先の代用にしない。

Appの`PageTurnLeaseInventory`はweak参照の共有VRAM会計一覧で、保持textureのownerではない。
既存`vram_accounting`/`vram_budget`へsource/outputの保持量を接続し、parked/in-flightも会計する。
共有予算は新しいeffectのadmissionだけを制約し、兄弟のnavigation・load/cache/workerを止めない。
触れる範囲は`app.rs`、`app/viewer_context_registry.rs`、`app/vram_accounting.rs`、`vram_budget.rs`、
`ui_fullscreen.rs`とその`page_turn`moduleのpresentation・入力・提出境界。
新しいdetached述語、rect捕捉、HWND/viewport生成、placement/focus再生成、grace/debounceは追加しない。

これは既存context所有へpresentationを追加し、会計をweak inventoryへ分離する構造的拡張という
実装方針の記録であり、症状guardや待機による修正ではない。
R3採択からA0具体的接続の独立構造合意・完了レビューを推定しない。
複数窓の取消・park/mount・native batch lifetime/実解放、GPU/実present、性能/実用性の受入れは確認待ち。
詳細と実績/未完了gateは[page-turn-animation-plan.md §12](page-turn-animation-plan.md#12-a0実装差分検証状況2026-10-11)。

### 2026-10-12 §1.374 Everything の共通Search接続（未コミット・独立実装レビュー待ち）

利用者の実装指示と承認済みEverything計画、先行PDF ownershipの独立ACCEPT実装
`4510346f5`（master `c1e66f589`）に基づく変更。Stage1の限定ACCEPTやPDF受入を、
今回のEverything製品実装に対する独立ACCEPTへ読み替えない。追加実装の独立レビューは未完了。

変更caller familyは `global_search_ui.rs` / `global_search_ui/everything.rs` のSearch source/prepare/adopt、
物理本openの成功採用とRoot/PhysicalChild帰路、共通main modal/input受付、既存物理open/enumerate/return接続。
実ファイル一覧を既存Search ownerへ採用するための構造接続で、detachedのrect/focus/placement/HWND/recreate
症状に条件を足す変更ではない。`SearchProducer` と `SearchAccepted` が未採用/採用済みsourceを型で所有し、
兄弟contextの状態を推測する新しいbool/Option、時間窓、reset、retryを追加しない。

modalはmainのみ、Everything検索起動はmain Gridのみ。detachedから検索を転送しない。
F12 open/fork/park/promoteは既存物理viewer ownerを使い、mainの検索dataset/return originを複製しない。
main Searchの一覧交換は同ownerのPDF ticketだけを進め、同pathを読む兄弟queue/cache/requested/編集状態を変更しない。
Remote source/query/result API、viewport/placement/HWND owner/focus/z-order述語は追加しない。
取得/帰路のproducerだけがRemote sessionのlocal-modal leaseを持ち、acquireの受付と排他にする。
既存Search installのpin/タグDB照会をEverythingの共通prepareへ渡し、UIは完成mapを採用する。
新datasetは同一一覧のrating membership移譲対象にせず、保持datasetのsort/facetは移譲を維持する。
共通neighbor集合交差のHashSet化は選択規則を変えずUIの二乗探索を除く。
cross-context/物理本open-back/cancel/failed/stale回帰はfakeで成功した。大きい送信時policyを
同producer内のBoxへ移してAppサイズを105,400に戻し、App/bundleのstack所有を既存上限内に保つ。
full libは12,206成功・既知EOF timing failure一件（単独成功）、full UI snapshotは162成功。
独立実装レビューと実機確認は未完了で、
証拠は [Everything計画 §14](everything-search-plan.md#14-実装記録2026-10-12)へ集約する。

### 2026-10-12 PDF-EPOCH-OWNERSHIP: R2受入後の実装記録（未コミット）

利用者からR2（`b5b3f06be`）の独立ACCEPTとPDF先行実装指示を取得した。
以下の設計段階で記録した双方の「BA-7の所有境界を直す構造修正、症状パッチではない」
合意の範囲で、App/bundleの非Clone writer、immutable ticketの全producer継承、
共有poolの非同期prune/pop、owner/要求世代/key昇格、fullscreen Unscopedを実装した。
registryはfresh/build/swap/park/fork/promote/retireでwriterとViewer昇格追跡を分類して移譲する。
direct-readerからmainのphysical basisを実際に復元する場合だけmain旧要求を失効させる。

回帰は同path/page/targetのmain＋detached Search replace（逆方向も）、
B同key→A昇格要求→A遅着、旧世代/別owner除外、fullscreen Unscoped/Critical、
park/fork/build commit/abort/promote/retire、ticket派生、maintenance wake合流を含む。
viewport/placement/HWND/focus/recreate述語、lane/cap/open-admission、Remote protocol、
Abort/Harvest/cache keyは変更しない。Everything製品コードは含めない。
まれなmaintenance切断は既存toastへのログ＋通知のみで、再起動worker/回復stateは追加しない。

指定自動検証の件数・失敗名・ログは `target/EV-pdf-epoch-impl-msg.txt` に集約する。
fmt、通常/portable check、PDF/context/thumbnail/継承の焦点テストは成功。
全libは一回で12,150成功・2失敗・56 ignored（未変更のmetadata batch数とvideo first-frame通知）。
ui_snapshotは156成功・1失敗（変更履歴の基準画像はv4.5.0先頭、現行v4.6.0先頭で未追随）。
全gate成功とは扱わず、失敗を記録して独立判断へ渡す。
実装完了の独立レビューと実機受入は未取得。利用者指示に従いbuild-dev/launch/commit/mergeなし。

### 2026-10-12 PDF-EPOCH-OWNERSHIP: render失効と優先昇格のcontext所有（設計段階）

利用者が提示した独立設計レビュー（対象 `efe965453`）は、非Clone writerをbundleと移譲し、
immutable ticketで失効を判断する案について、
「BA-7の所有境界を直す構造修正であり、症状パッチではないことに同意します」と明示した。
設計担当（Codex）も、共有global render epochによる兄弟jobsの失効を、既存context payloadの
変更権限と要求時点の証明へ移す根本修正であることに同意する。
詳細は [pdf-render-epoch-ownership-plan.md](pdf-render-epoch-ownership-plan.md) §3–§6/§8/§9。

予定範囲はApp投影/ViewerContextBundleの`PdfRenderEpochOwner`、enqueueと派生要求のread-only
ticket継承、poolのowner-local prune/pop/cancel/drop、registryのfresh/build/swap/park/fork/
promote/retire移譲。同じpath/pageのmain+detachedでも、一覧を替えたcontextの旧PDF thumbnail
jobsだけを失効させる。writerは移動し、fork先はfresh owner、in-flight thumbnail要求は複製しない。
既存Ctrl+G/通常一覧にもある不具合の独立stageで、EverythingのIPC/UI/新shortcutを含めない。

レビュー唯一のP2は、現行priority promotionがpath/pageだけで兄弟をfoundと数え、未到着Aの
昇格再試行を終える点。今回の設計改訂はViewer promotionをowner/要求世代/既存keyに限定し、
found/already_high・Normal昇格・HighNormal対象再配置へ同じselectorを使う。
既存の昇格追跡値も同じbundle所有のtyped stateへ置換し、forkで複製しない。
fullscreen本体は明示Unscoped promotionでViewer thumbnailを対象にせず、Unscoped同士の
共有source/page照合とCritical found契約を維持する。B同key存在→A昇格要求→A遅着の順序、
同owner旧世代・同generation別owner、main/detached逆方向を回帰条件とする。

viewport/placement/HWND/focus/recreate述語、lane/cap/open-admission方針は変更しない。
全窓停止、global bump省略guard、時間窓、F12/seek制限、追加retry stateで症状を隠さない。
UI失効はatomic publishと非blocking wakeまで、prune/reply/freeは既定のpool内maintenance
worker案。まれな失敗は既定のログ＋通知とし、回復機構/DB再作成を追加しない。

本項は**構造修正への双方の設計合意と予定範囲**の記録。
独立判定はPDF計画REVISE（P2一件、P1/P3なし）、Everything計画ACCEPT。
今回のP2改訂へのreviewer再確認・full ACCEPTは未取得。利用者のcommitとreviewer確認後に
PDF ownershipを独立stageとして先に実装する。実装済み・test成功・製品起動・実機受入を意味しない。
今回の変更はPDF計画、本§11、引き継ぎTXTのみで、製品コード/.git/build/launchは未変更・未実行。

### §1.372 ページ補正のcontext所有（2026-10-12）

検索の同一覧再配置でdraft／Undoが別画像へ保存される件を、既存bundleの所有境界で修正する。
設計R2 `a5648d3cb` の独立レビューは共有履歴受理と全context終了配送を確認し、残る同keyの
before鮮度P2を反映後に実装することをcoordinator／利用者が許可した。
通常／標準drag、localの単一文書と既存gesture、選択レイヤー、未完点列、pickerと非同期
LUT／mask要求、およびlocal見開きpivotをbundleと一緒に交換する。
保存writerはApp共有の既存1本を維持し、request／completionに安定targetとoriginを持たせる。
viewport、detachedの述語、HWND／focus制御は変更しない。読取mount／depositはgestureを
確定・取消せず、兄弟の編集世代やcacheを失効させない。§9の同ページ同時入力は別項目。
2026-10-12の独立追補ソースレビューはP1／P2 0件でACCEPT。述語／viewport／HWNDを変更しない
pureなbundle所有統合が構造的修正であることに実装担当と独立reviewerが合意した。
2026-10-13には通常Pageの同key受付値と代表source materializationを全所有contextへ配送する
追補もACCEPT。mountによる副作用を使わず、既存のqueued/materialized退去契約を維持する。
`2bf8943a2` の追補では、pointer releaseの基点の確定順を維持し、localの最新受付／完了を
同keyの非active ownerのsnapshot／volatileへ揃える。独立コードレビューはACCEPT。
新しい状態・待機やdetached述語／viewport／HWND変更はなく、既存publicationで更新する。
自動検証の証拠は
[page-adjustment-owner-plan.md](page-adjustment-owner-plan.md)へ記録する。


### 2026-10-11 §1.371: 評価集合の公開を安定context境界へ移す構造合意（設計段階）

利用者が提示した独立再レビュー（対象 `94bc236d1`、rating-filter-fullscreen-plan R2）は、
「F12の境界修正には、症状パッチではなく構造修正として同意します」と明示した。
本設計もこの方針を採用し、利用者のR3指示に従って対象・理由をここへ記録する。
詳細は [rating-filter-fullscreen-plan.md §3.1/§3.2/§8](rating-filter-fullscreen-plan.md#31-contexttableの安定境界-レビューp1-1)。

対象は `viewer_context_registry.rs` のswap内rating publicationを退避前のplan前と、
incomingのfinish_mount・favorite/effective設定投影完了後へ移すこと、およびbuild/commit/abort/
fork/promote/retireの同じ安定境界の照合である。swap primitiveはpayload交換だけを担い、
新しいnavigation・publication・context取得による配送・再mountを開始しない。
集合の採用出口でcontext自身のreader/cursorを調停し、既存fullscreen landing/teardownと
§1.370のcursor-move/paired identity remapへ渡す。Main scopeだけに実効filterを適用し、
DetachedPhysical/CollectionRootの独立membershipと兄弟のitems・cache・channel・queue・世代・tokenを保つ。

理由は、ContextTableのpending遷移内の再入と、集合外anchor/誤配送を作る公開境界を除き、
完成したowner/settings/集合でreaderとの整合を確立するため。pending guard、時間窓、repaint、
新しいdetached bool/Option、viewport/geometry/host同定、placement/focus/recreate機構は追加しない。
未公開ratingを持つoutgoing/incoming mountと元context復帰、build/fork等のtrace、main/F12/A/Bの
資源分離、Shift+click起点を実装時の回帰対象とする（同planの必須test 6/7/8）。

この同意は **F12の公開境界修正に限定**する。その後、利用者が提示した独立レビューで
R3 `57b7e320b` 全体が ACCEPT され、Stage 2 の実装を指示した。実装は上記の安定した
publication 境界と exact identity transfer、既存 landing/teardown/cursor 経路への接続に限定する。
同identityのRating/Search slot交換ではreaderとselected/Shift起点のpaired remapを保つ。
編集は下記の2026-10-11利用者決定に従い、出荷済みの終了/clear/cancel境界を再利用する。
readerのtransfer mapをidx-owned編集/Undoの新しい所有証明に使わず、兄弟contextへ適用しない。
実装・自動検証結果は `target/K-1371-impl-msg.txt` へ記録する。設計 ACCEPT とこの記録は
実機受入を意味しない。agent による mIV 起動は行わない。

Stage 2 の独立確認で、idx-only local-adjust Undo と途中編集が App-global のままで、
一時mount先のexact mapを適用できないowner不足を確認した。2026-10-11に利用者は、
capture provenance追加やeditorのbundle移設へ広げず、既存編集boundaryを再利用する限定案を選んだ。
Rating再採用では出荷済みの境界で編集を終了し、非rating Undoを落としてrating Undoだけを保持する。
Searchは既存clear/cancel方針を維持する。loaded/global editorやidx-only Undoの保持/remapは新設しない。
**F12の構造合意は引き続き安定publication境界とreader/cursor接続に限定し、一般editor ownerの拡張を含めない**。
新しいbundle field、context状態、focus/mountによるeditor owner推測を加えず、既存終了boundaryの再利用に留める。
回帰範囲もreader同identity・paired cursor・rating Undo保持と既存編集終了方針に限定し、
一般的なcross-context編集/historyの保持・誤配送解消を検証済みと主張しない。
v4.5.0 tag `1ff9d07df` のSearch streamingにもidx-only誤配送の既存経路があるが、今回の対象外とし、
利用者が別途バックログへ記載する。根拠・scopeは
[rating plan の利用者決定](rating-filter-fullscreen-plan.md#stage-2-の編集範囲限定--利用者決定-2026-10-11) に記録する。
Stage 2の独立ソース完了レビューは、限定編集境界と安定publication、reader/cursor採用、
既存遅延open ownerのcause/endpoint保持と取消（WarmPdf後続検証を含む）までACCEPT。
遅延要求の受理時に古いopenを消費し、swap途中やresumeで二度目の行先決定を始めない。
このscope決定と構造合意は自動gate成功・実機受入を表さない。最終自動結果は上記handoffを参照する。

### 2026-10-11 §1.370: カーソル / 範囲選択起点の共通遷移

実装範囲は `App::move_grid_cursor` / `apply_grid_cursor_move` と既存の selected 更新入口。
`viewer_context_registry` の独立 viewer 初期選択・物理 context fork・main 復元も同じ遷移へ接続する。
bundle の交換・同一 identity の再マップでは対の selected / 起点を保持し、linked viewer の
同じ selected の同期で Shift 起点を上書きしない。新しい detached 述語・viewport・placement・
待機・状態フィールドは追加しない。起点を残す誤ったカーソル遷移そのものを直す構造修正であり、
症状パッチではない。実装指示（通常移動の単一 owner と context 所有）に従い、Codex 実装者と
独立 GPT-6.1 Sol / xhigh の事前設計レビューがこの判断に合意。ClaudeCode の最終検収と実機は未実施。
同 reviewer の実装レビューで、退避 smart-folder root のカーソル削除後も旧起点が残る同型漏れを
修正し、snapshot / main 復元の起点確立を世代更新後へ移動。追補レビューは追加指摘なしで ACCEPT。
仕様・入口棚卸しは [spec.md の範囲選択](spec.md#範囲選択の起点-13702026-10-11)、
回帰は `app::grid_cursor_tests`（linked 同期と mounted sibling 不変を含む）。§1.371 の動作は変更しない。

2026-10-10 §1.364 D2 本別見開き調整のcontext接続（独立確認・検証待ち）:
以下は履歴。root操作のlive反映は2026-10-11 D2cの記録とspread-shift設計§11.6で撤回する。
`src/app/spread_shift_owner.rs::ViewerSpreadShift`を`ViewerContextBundle`へ持たせ、
Appとregistryの既存swap/fork/park/mountの境界でlive調整・PageRef解決・操作receiptを移送する。
forkは`fork_accepted`で実効layoutだけを複製し、保存rowの再読取やSet/Clearを副作用にしない。
元contextのwrite受付・receiverは引き継がず、保存待ち/失敗の調整は新contextでsession扱いにする。
write完了はcontext/items/operation sequence/scopeが一致するmountedまたはat-rest ownerへ
配送する。兄弟のlive組は更新せず、retired元の完了を新本へ適用しない。
OFF/ONは既存ownerをsession扱いにし、ON化の操作元Bookだけを保存する。

触れる範囲は`app.rs`のlive field/service poll、`viewer_context_registry.rs`のbundle交換・
clone・at-rest配送、`sidecar_restore.rs`のfirst-display依存、items/snapshot remap、
`ui_fullscreen.rs`の共通unit consumer・入力受付・HUD。fresh-openはglobal Common内の
`ViewerBookRestore`、retained ONはbundle内の`RetainedReadoption::Idle | Reading`が待機を所有する。
既存async inventoryへ`ContextAsyncOwner::RetainedSpreadShift`を登録してpoll/cancel-on-parkを担わせる。
parkはreceiverをdropしてaccepted sessionを保ち、再採用はfresh cutoffを捕捉、forkはaccepted stateだけを
複製する。fresh-openの`FencedResume`は同open continuationの初回採用完了で終了し、後のsession内
resume参照を固定しない。global Commonと別contextのretained待機は併存し、既存のtarget-context semantic gate
(`sidecar_restore_blocks_projected_context`)と復元dialogで対象窓だけを止める。
他窓を一括modalにする案はreleased sibling input契約を損なうため不採用とした。
新しいdetached専用predicateやgeometry推測ではなく、既存意味gateがqueryするcontext-owned依存の追加である。
明示global policy変更では`session_only`がretained receiverを取り消してaccepted stateを保つ。
表示済みsiblingsへ旧保存値を適用せず、fresh-openのCommon依存は捕捉済みtarget/context/items/open/scopeと
元resume cutoffを保持して、新settings世代・現在のshift受付cutoffへ再受付する。
通常の設定変更遷移であり、retryやまれな失敗の回復機構を追加するものではない。
retainedは受入済みidentity indexを使い、OFFはlive調整を維持する。retained/import採用は
現在の実ページを含むunitへ正規化するだけで、共有resume/historyを書かない。
metadataの捕捉FIFO読取はContextRequest workerが待ち、context/items世代の採用後に
current scope + ON + Automaticを照合する。OFFではshift結果を使わない。
成功済みroot/page操作のmappingをpure helperでmounted/at-restへ反映し、追加save/mountは行わない。
snapshotはdurable scopeを切り離して現在のnumeric session pairingを保持する。
viewport生成/登録、HWND同定、geometry/placement/focus、
recreate判定へ新しい推測経路を加える変更ではない。
一つのviewer ownerと受理済みreceiptを既存lifecycleに載せる構造修正として記録し、
追加guard・delay・retry・repaint・兄弟一括resetによる症状修正として扱わない。
これは実装範囲と判断理由の追記であり、ClaudeCode/独立reviewerの今回の構造確認・完了レビュー合格や
自動検証・利用者の実機受入済みを表すものではない。確認結果は取得後に別途記録する。
正本は[spread-shift-memory-plan.md §11.4](spread-shift-memory-plan.md#114-d2実装接続記録2026-10-10検証完了レビュー待ち)。

2026-10-10 §1.364 D2b レビュー指摘の構造補正（基点`8bc7efc87`、修正の独立確認待ち）:

以下は履歴。rootのcontext/shift scope移行と同本pending-open直列化は、
2026-10-11 D2cの記録とspread-shift設計§11.6で撤回する。他の補正・当時の検証記録は保持する。

root改名の既存移行境界で、mounted/at-rest bundleのscopeだけでなく`current_folder`、
archive source、ZIP tree、items、prepared identity indexも同じsource→target対応へ移す。
別窓をmountして直す経路や一括reloadを作らず、変更したcontextの既存unit投影を失効する。
snapshot固定はfullscreen成功分岐からanchor対応付けを外し、items交換で一度だけremapする。
fresh-openのpolicy変更はshift依存だけを更新し、元resume receiver/取得済み結果を維持する。
resume資格/キーは記録producerと共用し、保守中の兄弟Set/ClearもD1の既存FIFOへ受理する。
import後の再採用は実際のcommit変更scopeだけを対象にし、無変更の兄弟sessionを保つ。
epochとwrite種別はservice/replyのowner事実として保持し、snapshotの一時的有無や元窓の存否から推測しない。
context参照元・投影・receipt・commitの既存所有境界を一致させる構造補正であり、
viewport/geometry/placement/focusの推測、delay/retry/repaint、detached bool、pending-openの新しい所有は追加しない。
ここは実装者の変更範囲・判断理由の記録で、D2bの独立完了レビューや実機受入合格を表さない。
root改名と未完了Live Common/candidate openの競合は、利用者が選択肢1の直列化を採択した。
製本管理の改名だけ、全contextとglobal Commonにある同一本の未完了openを既存source targetの
read-only照合で待つ。別本・通常改名には追加待機を設けない。既存pending ownerを
`BookManagerPending::{WaitingRename(captured_request), Running(BookOpPending)}`へ集約し、
旧keyでのopen採用後に既存の改名workerとsettled移行境界へ進み、参照元・index・scopeを一緒に移す。
open continuation全体の移行と比較して組合せを除去する簡素化であり、部分的取消・App-global reload・
retry・pending-open ownerの追加は行わない。2026-10-11に全lib・UI snapshot・通常／portable check・
fmt・glyph検査とnormal-profile確認用buildを完了した。製品起動・修正後の独立合格は主張しない。
検証結果は[spread-shift-memory-plan.md §11.5](spread-shift-memory-plan.md#115-d2bレビュー指摘補正)と
`target/D-1364-d2b-msg.txt`へ記録する。

2026-10-11 §1.364 D2c root追従・同本pending-open直列化の構造的撤去（利用者決定、確認待ち）:

利用者は名前変更後のlive追従を§1.364で採用しないと決定した。master `02079f95d`の
main旧path再読込・F12旧path/旧items保持へ戻し、D1の永続root/相対payload移行を維持する。
触れる範囲はregistryのmounted/at-rest bundle、`spread_shift_live_mappings`、shift owner、
既存open/改名入口のroot移行・pending-open照合/待機分岐。参照元・items・prepared identity index・
pending load・addressとshift scopeを同じ旧rootに留める。shift scopeだけを新rootへ移すと、
旧contextの後続操作が新rowを変更するため、両者のroot移行を一緒に撤去する。
受付済みopenの捕捉source/scopeと既存receiver/continuationも旧contextのまま保ち、
同本pending-open query・製本管理の待機wrapperを撤去する。live移行境界がなくなるので、
その境界のための直列化も不要になる。受理済みshift write/read/root操作はD1の単一FIFOが整列する。

構造的な理由は、不要と決定したlive追従のproducerと、そのための待機を所有境界で撤去すること。
新しいguard、delay、retry、repaint、reload、reopen、detached bool、HWND/geometry/placement/
focus推測を足さない。ページ改名・通常Restore・retained/import・snapshot remapの接続は維持する。
旧contextのSet/Clearが旧keyを再作成・解除し得る点は利用者了承済みの割り切りで、新rowへ転送しない。
最新契約・回帰範囲の正本は[spread-shift-memory-plan.md §11.6](spread-shift-memory-plan.md#116-d2c-root追従と同本pending-open直列化の撤去2026-10-11利用者決定)。
ここは撤去範囲と判断理由の記録で、独立構造合意・完了レビュー・自動検証・実機受入の完了は主張しない。

2026-10-10 §1.342 最大倍率・保持軸モデル: 利用者承認の共通capを既存fit descriptorへ
snapshotとして接続し、ui_fullscreenの単ページ／見開き／連結・capture／navigator consumerが
同じpolicyを使う。共通cap編集はfavorite専用値を作らず、live編集はメモリだけを変える。
各軸enabledと保持valueを同じ型へ集約し、OFFの値破棄をstate ownerで解消する構造修正である。
capだけの変更で連結参照unitを替えず、元寸法・trim再解決ownerと退去時保持は維持する。
viewport述語・HWND同定・placement・focus・context移送・workerを変更しない。
popup背景RGBA(30,30,30,240)と前回のscrollbar予約を保持する。今回の独立レビュー合格は未記録。

2026-10-10 §1.342 HUD fit popupのscrollbar予約: 利用者の実機指摘とCLAUDE.mdの
floating scrollbar規則に従い、`ui_fullscreen.rs` の共通popup ScrollArea ownerで
全行・本文・数値／単位widgetが使うcontent幅へバーのgutterを予約する。
単独labelの症状paddingではなく、描画／hit／touch領域を同じlayoutへ戻す構造修正である。
背景は指定サイズ追加前と同じalpha240を維持する。viewport述語・context identity・
placement / HWND / focus・IME / 設定保存・worker寿命は変更しない。
新しいstate・待機・repaint・再生成を加えず、実描画の非交差・到達性・opacityを検証する。
今回の変更の独立レビュー合格を表す記録ではなく、利用者指示の実変更範囲として記す。

**2026-10-09 §1.342 指定サイズfit・canonical枠とcontext-local需要の接続**

利用者の実装指示と独立設計レビュー・構造判定への合意を受領し、
`ebc6ce987` の [指定サイズfit設計](fullscreen-specified-scale-plan.md) に従って接続する。
fitを所有する共通geometryへ、指定値snapshotとcanonical aspect / AI前原寸を持つ
`FullscreenFitInput` を渡し、live / frozen / holdover / capture / replayが同じ入力を保持する。
`layout_full_image_rect` はcanonical fit枠を保持し、丸めのあるAI / PDF rasterのcontainは
sampling側へ閉じる。原寸来歴は既存source metadataへ対応付け、raster結果から逆算しない。

実際の変更範囲は共有fit resolver / transform、`ui_fullscreen.rs` の単ページ・見開き・Z・
navigator・連結unitとcapture / frozen consumer、既存AI / composite metadataへの原寸対応、
PDF load / rerender completionの検証済みpage metadata採用とretained source key、
`app.rs` のsource別絶対PDF需要と既存比較fieldの `PdfRerenderDemand` への型置換、
連結基準の `ContinuousSpecifiedFitReference`、既存 `ViewerContextBundle` のmount / deposit /
swapとsnapshot / index remapへの同じ値の移送、共通設定 / favorite overlayの継承投影である。
環境設定・live picker・flow既定方式の明示的な共通方式変更は既存registryのmounted / parked / retiring ownerに保持した
連結基準だけを終端する。非アクティブ窓をmountして更新せず、zoom / scroll / workerを変更しない。
同じ入口を単一contextの非Windows面でも使用し、監査toolのA4へこの公開APIのexact fingerprintを登録する。
凍結consumerは現在のSettingsを後読みせず、live siblingの需要やworkerへ書き込まない。
favoriteの欠落継承をcapture時の変更差として保存せず、明示live編集だけが専用指定値を作る。

判断理由は、画像のfit基準と需要を所有する既存境界へ値を接続し、AI / PDF出力をfit入力へ
戻す依存をなくす構造変更であること。detached固有の症状guard、時間窓、待機、repaint、
第二のmetadata / 保存 / worker ownerは追加しない。contextとworkerの既存取消・generationを保ち、
別contextのread-only mount / replayでsiblingをreset・cancelしない。
viewport predicates、host identity / HWND取得、viewport生成 / recreate、placement / focus /
native window lifecycleは変更しない。既存4方式、単ページ / 見開きZの違い、回転＋trimの
現行経路別例外は維持するため、§2の症状パッチには当たらないとの構造合意に従う。

本項は実際に触れた所有境界の記録であり、独立実装レビューの合格記録ではない。
自動gateの結果と未実施の独立実装レビュー・実機確認は [計画§15](fullscreen-specified-scale-plan.md#15-実装接続と検証結果2026-10-09) へ集約する。

2026-10-09 独立実装レビューP2 follow-up: 実変更は `ui_fullscreen.rs` の同一連結参照unitの
確定geometry保持と配置consumer、実退去 / live preference入力回帰、および `app.rs` の
指定値live setterからwidget単位の同期保存を外す境界である。共通設定の永続化は既存の
環境設定確定・トレイ退避・終了へ戻し、favorite保存ownerは変えない。viewport predicates、
context identity / mount / deposit / swap、placement / HWND / focus、worker寿命は変更しない。
texture寿命から独立したfit ownerと既存保存ownerを使う構造修正であり、新しい状態flag・
保存worker・別窓guardを追加しない。実退去で参照geometryと配置を検証し、実widget入力で
保存頻度を検証する。利用者指示・レビューの構造判定への合意に従い、§2の症状パッチを避ける。
修正後gate結果は `target/E-1342-fix-msg.txt` へ記録し、再レビュー合格とは区別する。

2026-10-10 §1.342 再レビューP2 follow-up: `ui_fullscreen.rs` の参照basisを、保持する非回転・
AI前元寸法と、そのlayoutで現在のtrim / rotationを解いたgeometryの一組へ置換した。
通常cache退去は入力寸法を失効させず、明示trim変更は共有layout ownerで再解決する。
同じ解決結果をfitと配置が使用し、純粋index remapは元寸法を保持してoccurrenceを更新する。
現在のbboxを固定する症状guardや、trim時の参照一括reset・新しいbool / pending / workerは追加しない。
変更範囲は参照型、共有unit geometry入口、fit / 配置consumer、remapとそれらの実退去回帰である。
viewport predicates、context identity / mount / deposit / swap、placement / HWND / focusとworker寿命、
共通設定・favorite保存境界は変更しない。利用者指示・再レビューの構造判定に従う修正として記録し、
独立再レビューの合格とは区別する。確認用runtimeは実機確認中のため書き換えない。

同じsource recordには、既存detectorが受理したraw Auto bboxも画素由来の入力として保持する。
画素退去でAuto入力まで失う退行を防ぎ、Manual bboxや左右調停・rotation後の結果を入力へ戻さない。
新しい画素では既存load sequence／pixel pointerによる検出cache検証を使う。検出owner・cache・
workerの寿命と破棄規則は変えず、参照geometry入口で現在のpolicyを適用する。
同じ入口で既存のwindow identityと `detached_window_runtime_trim_bbox` を読み、画素がない場合も
runtimeの受理済みAuto結果（trimなしを含む）を優先する。新しいpredicateやruntime保存経路は作らず、
既存identity／検出ownerの定義と寿命を変えない。実退去した入力を持つ別contextのmount回帰で、
別窓の現在値とmain参照・trim状態の不変を確認する。

2026-10-10 §1.342 HUD popup意匠復元: 利用者の明示指示に従い、`ui_fullscreen.rs` の
fit popup bodyを共通のcustom-painted行／rectへ戻し、指定サイズを同じ意匠で追加する。
既存のviewport内clamp / ScrollAreaを保持し、数値・単位は既存widget / axis検証へ接続する。
共通／favorite live handler、IME / 0キー、context identity、host / placement、画像fit geometry、
worker・保存境界は変更しない。既存popup ownerの描画とhitを揃える構造修正であり、
別窓症状guard・新state・待機・再生成を追加しない。実HUDの狭幅scroll / 入力とsnapshotを検証する。
2026-10-10 popup再レビュー追加: 描画fixtureのIME主張を実viewport内の数値編集回帰へ置換する。
IME input policy→App→`render_fullscreen_viewport`で全画面／popup継続を検証し、一時close漏れの
mutationで検出力も確認する。製品述語・keyboard ownerは変更せず、説明文だけを利用者用語へ揃える。

2026-10-09 §1.360: 利用者が独立設計再レビュー ACCEPT 済みの thumbnail-request-lifecycle-plan に従い、既存 ViewerContextBundle の requested・pending_finalize・CPU texture_backlog を一つの typed ThumbnailRequests owner に集約する。mount/unmount は画像と request ID を含む owner 全体を移動し、fork は in-flight を複製しない。park の画像破棄も同じ owner の画像側終端を通し、未終端 worker の保存完了を偽装しない。main の tray hide/restore は既存の対象範囲を維持し、兄弟 context の owner・channel・queue・世代・token に触れない。detached predicate・viewport・HWND・placement・park 発火条件・repaint scheduler は変更せず、表示状態から要求完了を推測していた所有境界を直す構造修正として §2 に適合する。設計担当の採用方針と独立 reviewer の合意は同 plan の §10 に記録されている。

2026-10-09、§1.345 独立レビュー #1–#4 の修正では、閲覧中に延期した種類設定の再読込を
既存 `apply_file_type_visibility_change` の source/return owner に戻す。Snapshot の通常reloadを
変えず、閲覧終了後の設定適用が Q11 の元場所reloadを通る。新しい detached predicate、
viewport 操作、待機flag、再描画guardは追加しない。旧スタック要求の取消も同じ設定適用ownerで行う。
本内ブックマークの rows・container/採用済みpolicy key・ReadingRows/Projecting要求・編集draftを
既存ViewerContextBundleへ所属させる（2026-10-09 coordinator決定(a)）。App上のfieldはmounted
payloadの投影だけであり、App-global cacheや新しいcross-context registryは作らない。
共有DB actorの応答は既存ContextRefでrequest id/containerを照合し、要求元だけ既存mountで
処理する。workerのdrain/adoptもそのownerのitems generationと採用済みpolicyを照合する。
通常のmount/depositはrows・要求・編集draftを保持し、退役はそのbundleのtyped requestをdropする。
登録変更の失効は同じcontainerを投影するownerだけで行い、別本・別viewportの編集focus claimは保つ。
格納中も完了できるcache workerなので、document-openのpark時に一括取消するowner群には追加しない。
panelを閉じる簡素化は検討したが、既存の同時表示と採用済み読順を削減するため採用しない。
同じ本を異なるpolicyで表示するMain/Detachedは各bundleのrowsと取消tokenを独立に保つ。
利用者の独立レビュー修正指示と確定済み Q11/Q12 を実装範囲とし、Sol/xhigh の構造レビューも
症状パッチでないことに事前合意した。投影resourceをitems/policyと同じ既存ownerへ移す変更であり、
viewport述語・geometry・待機flag・delay・新しいrouting mapは追加しない。実機操作は未実施。

**2026-10-08 §1.345 表示種類と一時 reader の所有者**

合意済みの [表示種類 plan](file-type-visibility-plan.md) に従い、採用した一覧の
`PreparedPageIdentityIndex` を items と同じ viewer context に保持する。通常 snapshot は
既存 sidecar restore の worker / continuation で対応表だけを準備し、表示の再読込や
metadata import は行わない。deferred fullscreen は対応表の採用後だけ継続する。

除外中の画像・動画・音声を外部から明示して開く `DirectMedia` は、親一覧と一時 reader の
対を既存 snapshot owner に保持する。materialized still と `LiveMediaPark` の共通 fork が
成功した時点で、その対と採用済み対応表を実際の reader context へ移送し、main は元の
表示種類を適用した親一覧へ戻す。次の source 要求を受け付けただけでは退役させず、既存の
source 採用境界で移送・park 後に残る owner だけを終了する。これにより、再生中の窓を残す
既存機能を維持し、同じ reader の owner を main と別窓へ重複させない。

実装担当と独立 Sol / xhigh reviewer は、共通 fork / 採用境界への集約を実装前に確認した。
これは items・対応表・snapshot の所有境界を揃える構造修正で、detached predicate、
viewport / host / placement / geometry、公開・focus protocol を変更しない。新しい時間窓、
待機 flag、retry、機能制限を追加しないため §2 の症状パッチに該当しない。
設計担当による今回の実装差分の検収は未実施で、検収済みとは記録しない。

同項目の回帰検証で、detached の画像フォルダ採用が「まだ fullscreen index がない」ことを
失敗と判定する境界も確認した。通常の sidecar owner が持つ採用済み
`AutoFullscreenFolder` continuation は、対応表準備を含む非同期初期表示要求の正本である。
実装担当と独立 reviewer は、current context / source / items generation と live cancel token、
`detached_physical` を照合したこの typed continuation を、物理フォルダ open と
GridFolderCandidate の二つの採用結果で継続中として扱う修正へ実装前に合意した。
準備終了時に読書位置の復元拒否や可視ページなしで初期ページを選べなかった場合は、
既存の初回 open terminal へ一度だけ送る。新しい bool / pending や detached lifecycle の
待機状態・outstanding 述語を増やさず、
既存要求の採用と終了を対にする構造修正で、viewport / geometry / focus を変更しない。

同じ確認で、Collection rootを別窓へ開くplanにも、generationを照合したrootの
immutableページ対応表を必須で保持する。別窓に以前の対応表を残したまま行だけを
交換しない。ZIP階層や固定一覧の対応表だけを準備する`IndexOnly`が切断した場合は、
所有するdeferred openを破棄し、既存のnavigation失敗・fullscreen close・初回open
terminalを使って終了する。旧fullscreen indexを新しい行に当てて別ページを表示せず、
退避したSnapshotの対応表とDB記録は維持する。この失敗処理も構造レビューで合意した。

同項目のlib回帰では、bookmarkの動画・音声fallbackが新規別窓を作る際も、
対応表準備前のfullscreen indexを成功条件としていた。既存
`start_active_detached_loading_context`へ集約し、DetachedPhysical scope、実window binding、
準備中の公開と失敗時の破棄を共通ownerで行う。成功判定は、current context / source /
items generation、live cancel、detached scope、exact media pathを照合した既存deferred要求を
使い、最終表示は同じhydration ownerへ任せる。実装担当と独立Sol / xhigh reviewerは、
実装前にこの構造へ合意した。新しいpendingやwindow predicateを足さず、
video/audioのseek継続、既存窓再利用、Mainと退避した別窓の内容を維持する。
準備worker切断は公開した窓だけを既存の初回open terminalで閉じる。
2026-10-09 master統合後の一覧公開境界修正: 利用者指定の構造修正として、Bookmark一覧buildをmainの既存Surface lease・switch sequenceで所有し、mainの成功したitems交換だけが旧buildを退役させる。detached contextのmount・items交換・pollはmainのbuildを退役も採用もしない。同じBookmarkのsortは要求ownerを継続し、A/B記憶クリアは新epochで既存refreshを再開始する。Ctrl+Fの完了filterは送信済み条件を一緒に保持し、ViewerContextBundleの既存swap/park/dropとSmart退避で一緒に運ぶ。新しいdetached predicate・viewport・placement・待機・retry・pending ownerを設けず、公開先の所有証明と既存payloadの未接続を直すため、§2の症状パッチに当たらない。

2026-10-09 §1.355追加修正: Coordinator指定の構造修正として、別窓bookmarkの既存startup resolve workerからtyped RAR header証明を採用境界へ運び、cache hit前に後続巻を拒否する。DFSも同じ証明で候補から除外する。新しいdetached predicate／viewport／待機／retryを作らず、既存requestの取消・held-owner再開・context所有を保つ。旧cacheの直接採用が共通の開封不変条件を迂回していた根因を入口ownerで直すため、§2の症状パッチに当たらない。

**2026-10-08 §1.339 proof第4回監査・main切替要求の退役**

mainのQuick Folder再選択／往復と検索owner切替を、既存sequence＋共通の未採用要求終了へ接続する。
`main_folder_history_available`でmainだけを対象とし、main Bookmark resolver/Resolvingはnative IDで
終了する。既存の`detached_lease`付きresolverは対象外。同じreaderの採用後AwaitingPage/帰路と
committed warm PDF verificationは保持する。mainのsequenceをwindow bundleへ移さない。
コピー前に元indexを読むDetachedGrid分類はRow、コピー後の読込は既存window lease/request IDで
所有を証明する。detachedのmount/viewport/native reducer/placement/公開所有契約は変更しない。
§9の単一main採用・要求別validator保持は8ca300171の独立構造レビューと利用者の実装指示に基づく。
今回の実装担当の判断は、所有する受付境界で旧要求を終える構造修正であり、症状guardや追加stateではない。
この修正版の設計担当検収・独立再レビューは待ちで、合意済みとは記録しない。
全producer/consumer、scopeとphaseの監査は[async-architecture.md](async-architecture.md#source-proof選択箇所の監査2026-10-08)を参照。

**2026-10-08 §1.350 r4 共有変換cache削除のsource-owner失効**

利用者の独立レビュー指摘を受け、削除完了時の失効をmounted mapから全AtRest/Retiring
bundleとSmart sessionの退避親payloadにも届ける。registryでは既存slot所有者へ同じ
source map/解決batch失効helperを呼ぶだけで、parked contextをmountしない。
共有ZIPストアの変異時だけCachedZipをPendingへ戻し、旧source batchをcancel/破棄する。
read-only mount/swap/open/close、detached述語/viewport/native窓制御は変更しない。
items、pin来歴、Direct、読込済み画像、読書保存keyを一括resetしない。
Codex実装担当の判断は共有ストアの失効を各payload ownerへ届ける所有境界の修正であり、
detachedの症状guardではない。設計担当の検収・独立再レビューは未実施で、合意済みとは記録しない。
根因・経路監査・自動検証は[読書位置plan §17](book-resume-meter-plan.md#17-r4--退避した解決元ownerへのキャッシュ失効2026-10-08)を参照。

**2026-10-08 §1.298 一覧背景の親操作を既存キー入口へ共有**

独立レビュー済みの `grid-background-double-click-plan.md` と利用者決定に従い、
キー `GridParentFolder` の処理を `handle_grid_parent_folder_action` へ移し、メイン一覧背景の
ダブルクリック／double tapからも同じ入口を使う。ネストZIPの戻り前に行う既存の
active detached保存・fullscreen closeと、仮想ページ一覧からの既存close処理は、
条件・順序・所有経路をそのまま移した。detached判定やviewport・mount・hostの変更、
専用復元状態、症状パッチは追加していない。detached表示面そのものは背景判定の対象外。

**2026-10-06 §1.241 plan A Phase A 起動診断・Indexer単一採用**

設計 `docs/startup-diagnostics-plan.md` は f2fcef6b2 の独立レビューで ready（指摘なし）となり、
ClaudeCode 設計ownerと独立Codexは detachedへ到達する部分を構造変更として合意した。
Phase A は共通 wgpu painter / eframe root paint の観測callback、accepted final pass の
Overlay/NormalShell識別、ROOTだけの実present milestone、Indexer Pending ownerのROOT wake、
既存tray可視状態同期とlate adoption時の現throttle適用に限定する。
detached paintでroot readyを立てず、surface skip、texture delta、viewport配置・mount・host・
native presentation reducer、OS最小化とtray hideの区別は維持する。
診断は既存ownerのbegin/endを観測し、第二の機能state writerや症状repaintを作らない。
初期フォルダのDeferred/resolver/scan、held activation/bookmark、Remote返却再dispatchの変更は
§1.335統合後のPhase Bへ保留する。first_setup.rsは対象外。

**2026-10-06 §1.335 main の起動復元先と明示一覧復帰の受理境界**

起動復元先を読書用 load や表示先切替から分離し、既存 typed navigation request が
明示一覧／ページ続行／reload の意図を scan・列挙・変換・password・sidecar と最終採用まで
運ぶ。復元 record の writer は main の一つの reducer に集約する。main ownership は既存の
context identity で判定し、F12 linked の表示先切替と independent viewer 内の操作は記録しない。
`ViewerContextBundle` は既存 request の意図をその owner と一緒に保存・復元する。

一覧復帰は main が既に採用した適格な一覧への要求を受理した時点で記録する。
`src/ui_fullscreen.rs` の Backspace と `src/app/native_video.rs` の `FsBackToList` は
同じ semantic helper に接続する。2026-10-06 の追加合意により、この記録の native／egui
caller 変更範囲は以下に限定する。

- `src/app/native_video.rs` の `FsBackToList`。
- 同ファイル `drain_native_video_source_swap_pending_events` の
  `Window(CloseRequested { generation })` と `CloseFullscreen { generation }`。
- `src/ui_fullscreen.rs` の既存 Backspace caller と、`handle_video_input` の受理済み `close_video`
  (`KeyAction::VideoCloseFullscreen`) 分岐。

native の追加2箇所は既存 committed generation gate と parked 除外を通過した caller のみを
同じ helper に接続する。egui の追加1箇所も既存 keymap consume 後の caller のみを接続する。
terminal event/effect、`TerminalSessionClose` consumer、presentation transition reducer の変更は行わない。
gamepad B の親戻りは親 navigation の採用完了が記録し、途中の本一覧は記録しない。
cursor は通常 close が選ぶ閲覧中ページ／編集 anchor と一致させ、flat stack の不確かな hint は空にする。

設計担当（ClaudeCode）と独立 reviewer は、利用者が了承した受理時記録の契約なら、
実際の close 完了へ purpose を運ぶ旧案は不要と合意した（`target/r1335d3-review.txt`、
[起動復元設計 §10](startup-restore-target-plan.md#10-phase-2-の安全な区切りと-viewport-完了経路への追加合意事項)）。
追加3箇所は `target/1335-extra-close-callers-proposal.patch` と
`target/1335-p2-extra-caller-review.txt` の範囲に設計担当も合意した。
いずれも動画を採用済み main 一覧へ戻す要求の producer であり、close 完了 consumer ではない。
新たな述語・viewport 処理・世代比較・parked 処理を加えず、同じ所有境界へ接続する構造的修正である。
合成 root、未採用の列挙先、holdover、別 context を採用済み main 一覧の証拠にせず、
logical source／ZIP prefix／現在の physical-child position を照合する所有境界の修正である。
新しい detached bool／Option、時間窓、delay、retry、repaint、viewport 再生成、
placement／focus の所有変更を加えないため、detached の症状パッチではなく §2 に適合する。
要求受理後・遅延 close 完了前に終了しても受理済み本一覧を復元する差は利用者了承済み。
実装・自動回帰確認・normal／portable／portable+test-script check・full lib・build-dev は完了。
独立実装レビューは未解消 blocker なし。初回結果は上記設計 §10.4、P2 対応は §10.5、
追加 caller の合意と追補検証は §10.6 に集約し、製品は起動していない。
利用者の実機確認と設計担当の検収は未実施で、この構造合意を実機検収として扱わない。

**2026-10-05 §1.319 AudioTracks が Opening host を選ぶ readiness 契約の修正**

`20261004T154102775Z-79036-AudioTracks-b6d55588` は root fullscreen の F12 が新規 window 3 の
native presentation transition を開始した後、hidden HWND 登録だけを完了と誤認して action を
要求した。window 3 は Opening／Mounted、active session は None。通常 passive activation の
Mounted 拒否を変えると進行中の移行に別の activation を重ねるため、その検査を維持する。
scenario の `detached_video` が既存 `active_immediate` 診断を待ち、registered host と active
session viewport の描画完了を区別する。共通 helper を初回 open／開き直し／F12 に使う。
`src/app/test_script_support.rs` の既存 read-only 投影には lifecycle の回帰テストだけを追加する。
product の detached 述語、manager intent／mount／host／viewport／placement／native reducer と
activation consumer は変更しない。新 state／delay／retry／repaint／pause は不要。

利用者の test-script／scenario 層という指示に沿い、既存 lifecycle の所有境界を待機条件へ反映する。
§2 の frozen product paths を修正する症状パッチではない。実装担当の判断と検証を記録し、
独立 Codex（gpt-6.1-sol / xhigh）はこの修正を承認した。利用者了承範囲内の
`20261004T160257945Z-104608-AudioTracks-4752a5b6` で AudioTracks 全体が PASS した (dd9678010)。

**2026-10-05 §1.319 ee0eedb23 の期限競合 P2 対応**

独立レビューで承認された root routing は維持し、診断 request の配送所有境界を修正する。
同じ immutable deadline と typed delivery outcome を worker／UI が共有し、短い request lock 内で
期限前 Delivered か期限切れ Rejected を確定する。worker の診断取得や Interrupt 公開を UI の
拒否条件に代用しない。遅い ACK は記録済みの到達時刻で判定する。
`src/app/test_script_support.rs` の診断 acquisition は exact request handle を保持し、activation／focus
開始直前と phase 完了で期限を検査する。同じ owner の別 request に完了を付け替えない。
開始済み acquisition の rollback は行わず、後続の配送期限も延長しない。
App の manager intent／mount／host／viewport／placement／切り替え reducer と実キー経路は不変。

診断 lifecycle の単一 request owner に時間と配送の確定を集約する構造修正で、grace／delay／retry、
新しい detached state、OS 操作中の request lock 保持は追加しない。modal 化・pause では所有のずれを
解消できない。実装担当と bounded 独立 Codex（gpt-6.1-sol / xhigh）は設計・最終実装に合意した。
ClaudeCode の P2 指示に沿う follow-up として実装し、検証・検収は smoke 設計の追補へ記録する。

**2026-10-04 §1.319 root fullscreen の semantic action 入口と有限 ACK 待ち**

0072aced5 の live smoke は focus を回復し、detached → root の F12 まで通過した。
root → detached は既存 `handle_fullscreen_root_key_input` の event-only probe が semantic request
を検出せず、native backdrop の early return により他 consumer にも届かないため停止した。
`src/ui_fullscreen.rs` の既存 root probe に test-script 限定で読み取り専用 PendingAction 照会を足す。
`src/test_script.rs` で exact owner／active backend／AwaitingPass／未 ACK／Press scope を照合し、
既存の focus／modal／IME／edit guard と既存 handler でのみ消費する。新しい event 無し入口は
既存 KeyboardOwner の text／FocusedUi block projection も照合する（PendingFocus の互換仕様は維持）。
probe は ACK を発行しない。既存 physical-event 入口／他 semantic consumer の text 判定順は変更しない。
run_action の finite deadline と既存 Interrupt による遅い未配送操作の拒否は診断 lifecycle の境界で扱う。
製品の native F12、manager intent、mount、host／viewport／placement、切り替え reducer は変更しない。

所有中の semantic request を既存 router が認識する構造修正であり、F12 専用の新 consumer、
native VK 捏造、geometry 捕捉、retry／delay／新しい detached state は加えない。
modal 化・窓の閉鎖／再開・pause は入口欠落を解消せず、既存操作列を狭めるため採用しない。
実装担当と bounded 独立 Codex（gpt-6.1-sol / xhigh）は設計・実装に合意した。
この round の ClaudeCode 検収・構造判断と利用者了承後の全体 live PASS は引き継ぎ事項。

**2026-10-04 §1.319 test-script Targeted action の keyboard focus 取得**

c998db1cb の AudioTracks 実行は native HUD の OS クリックを通過した後、semantic
`VideoSeekStart` の egui focus 待ちで停止した。native 子は設計上 keyboard owner だが、
winit の `ViewportCommand::Focus` は top-level target が既に foreground なら取得を省く。
`src/test_script.rs` の診断 helper で full current identity と backend witness を再検証し、
同じ HWND が foreground の場合だけ既存 `claim_foreground` を使って keyboard focus を取得する。
root 受付と `src/app/test_script_support.rs` の active detached／通常 activation 完了を同じ取得へ通す。
実 focus／foreground／backend の観測と実 handler の eligibility／ack は維持する。
製品の native focus、manager の intent、mount、viewport identity、host／placement と lifecycle は
変更しない。`src/app/native_video.rs` の追加は native key handler の headless テストだけ。

geometry 捕捉、delay／再試行、新規 detached state で競合を隠す修正ではなく、明示 semantic
要求の対象取得境界を OS の focus 所有に合わせる構造修正である。modal 化・pause・窓の閉鎖／再開は
入力取得の誤った前提を解消せず、AudioTracks が検証する再生中切り替えを狭めるため採用しない。
実装担当と bounded 独立 Codex レビュー（gpt-6.1-sol / xhigh）はこの設計と実装に合意した。
この focus 修正は 0072aced5 として ClaudeCode がコミットし、独立レビューは structural／test-script
限定として承認した。利用者了承後の `20261004T135833517Z-11688-AudioTracks-352e9a51` は
focus 回復後の再開・開き直し・detached → root F12 まで通過。全体 PASS は次の root semantic
probe 欠落で未了（上記第3 round）。

**2026-10-04 §1.327 小規模startup maximize修正 (利用者承認の見た目変更)**

利用者／ClaudeCode briefで、main rootをnormal-hiddenで作り、既存の初回visible commit後に
appが一度だけmaximizeする案を採用。eframeの初回frame flagをFrameのroot-only receiptへ移し、
root native handleで確認する。paint／show／output順、detached／fullscreenの述語・builder・
host・placement owner・visible commitは変更しない。appの起動geometryだけをtyped ownerへ
集約し、secondaryのreceiptやnative visibilityからroot startupを推測しない。
小規模案の構造とtray／minimizeの保留、root receipt境界を独立Sol/xhighが確認した。
detached症状へのguard／delay／再生成ではなく、mainの起動契約の変更である。大規模backend案は
今回実装しない。受入範囲・診断は [§1.327調査 §8](section327-startup-window-flicker-investigation.md#8-採用した小規模修正-normal表示後に一度だけ最大化-2026-10-04)。

**2026-10-04 §1.327 起動native window診断 (観測限定)**

利用者／ClaudeCodeからのbounded brief「診断先行・修正は後」に従い、coreのopt-in
`--diag-startup-windows` とvendor eframeの初回post_rendering直前／直後observerを追加した。
rootのset_visible(true)を含む既存呼出・引数・順序、detached述語・viewport・host・placementの
所有と動作は変更しない。nativeフックもCallNextHookExの戻り値とmessage引数を保持する。
ちらつきを抑制する症状パッチではなく原因同定用の観測であることを実装担当と独立
GPT-6.1 Sol/xhighが確認した。表示挙動を修正するbackend設計への合意ではない。
時計・世代・配送snapshotの意味と採取方法は
[§1.327調査 §6](section327-startup-window-flicker-investigation.md#6-native診断の採取と読み方-2026-10-04)。

**2026-10-01 RAW fullscreen page ownership (S3)**

`RawPageStore` を `ContextAsyncOwner` と `ViewerContextBundle` に登録した。`fs_pending` と同じ context-owned resource で、preview / source preparation / development の要求 ID、物理 source 指紋、現像 ticket、結果 channel と需要集合を所有する。park は未完了要求を取消し、Done / Blocked を保持する。generation 差し替えと drop はその context だけを破棄し、snapshot 再構築は表示 entry と owner を原子的に移す。明るさ変更は mounted / parked の各 owner に同じ RAW source transaction を適用する。detached の述語・viewport・window lifecycle は変更しない。

2026-10-04 master v4.3.0 取り込み時の追補: 両ブランチの inline state を合わせると `App` が 110,104 bytes となり、既存の stack footprint 回帰の上限 110,000 bytes を超えた。`App` と `ViewerContextBundle` の `raw_pages` は唯一の owner のまま `Box<RawPageStore>` で保管し、`App` は 109,944 bytes となった。store 全体の move / swap、park、generation、cancel、drop は既存経路を保ち、新しい状態や detached 述語・viewport 分岐は加えない。実装担当と独立 Codex レビューは、状態の所有境界を変えず保管場所だけを heap へ移す構造修正であることに合意した。上限と既存テストは変更しない。

**2026-09-27 RAW thumbnail ticket ownership (S2a)**

`raw_thumb_develop` は `requested` と同じ viewer context が所有する idx / items generation / submission ID 付き map として `ViewerContextBundle` に加えた。旧世代の完了は同じ idx の新しい ticket を外さない。keep range 離脱、一覧世代変更、folder 移動、mounted context の pause/park（`fs_pending` を drain する境界）、drop でその context の ticket を cancel し、既存の canceled `ThumbMsg` で requested を解放する。別の detached flag や viewport 分岐は追加しない。

**2026-09-30 §1.304 Collection root 可視採用時の main context 所有境界**

Collection の明示 Open、物理子から root への復帰、offscreen 履歴準備後の root 採用を、可視一覧の置換前に共通 loader・ドライブ一覧も使う `change_main_context_for_visible_grid` へ通す。動画・音声の別窓は既存の promote で旧 items 世代・player・fs_cache と共に別 context へ移し、静止画・PDF は既存の park / close 方針を使う。passive / parked sibling と F12 linked の方針は変えない。移管不可なら履歴・surface・items の変更前に理由付きで終端する。移動元の履歴地点、検索中の履歴抑止、`return_to` は移管前に捕捉する。有効な同一 Collection root の fullscreen binding だけは旧 session の `cancel_pending` で installed snapshot を保持し、`begin` と空 items install をしない。明示 Open の即時読み込み・失敗表示と記録済み履歴、履歴復元の成功時確定は維持する。

変更範囲は `src/app.rs` の Collection 親ナビ・履歴採用・既存 media promote 判定に加え、通常 loader・ドライブ一覧・親なし復帰の移管処理を同じ関数へ集約した部分、`src/app/collection_grid.rs` の root entry / binding 判定 / 回帰テストである。既存 3 経路の promote → park → close の順序と条件を保ち、detached の viewport、host、placement 判定は変更しない。誤った所有 context の items と cache を同時に更新する BA-7 の破綻を既存の移管境界で分ける修正で、guard・delay・retry・一括 reset ではない。ClaudeCode の設計改訂と独立 Codex 設計レビュー 2 回で構造的修正として合意した。モーダル化は Collection の非同期準備中に操作できる既存仕様を狭め、所有の誤りを解消しないため採用しなかった。別窓の閉鎖・再開は再生継続を失うため採用しなかった。

監査実行で見つかった既存の監査漏れも `tools/viewer_context_audit/src/lib.rs` で修正した。A4 に既存の非 Windows 公開関数 2 件を登録し、A6 が `#[cfg(test)]` 付き local binding 内の呼出しをテスト専用として扱うようにした。registry / decoder の実装は変更していない。

実装レビュー P2 の追補: `src/app/collection_grid.rs` の移管前 `return_to` 捕捉が Search / Snapshot の退場 fallback を落としていた。`src/global_search_ui.rs`、`src/app.rs`、`src/app/snapshot_ops.rs` の退場処理から戻り先計算を副作用のない関数へ切り出し、Collection 入口もそれを使う。`src/app/subfolder_expansion.rs` は合成 path の復帰状態を読む条件と take 条件を共有する。移管前に従来の退場順と canonical `return_to` の消費を再現して戻り先を確定し、退場処理は一度だけ走らせる。別窓 media の所有境界と detached viewport / host / placement は変更しない。通常 Open・別窓動画 Open × Search・Snapshot の回帰テストは d3f7e9c79 で失敗することを確認し、Snapshot とタグ表示が重なる場合の最後の fallback も検証した。

再確認 P2 の追補: 戻り先の優先規則は共有したまま、通常の Search / Snapshot 退場では saved folder、canonical `return_to`、サブフォルダ展開の復帰状態を所有元から move する。Collection 移管前の読み取りだけが必要な fallback を複製し、transient から戻り先が決まれば現在 surface の復帰状態を余分に複製しない。これにより通常の検索終了時に動画サムネイル対応表や除外パス集合を同期コピーしない。移管・detached の所有境界は変えず、通常 Open・別窓動画 Open × Search・Snapshot の回帰テストを維持する。

**2026-09-30 §1.301 動画ノーマライズ中の移動と native キー解決**

native キーのモーダル gate は dispatch と同じ優先順位で解決した Action を使う。既存の `viewer_session_is_detached` を読んで、別窓の Enter / Escape が固定のセッション終了操作として先に処理される順序も保つ。移動要求時の scan 取消をやめ、移動先の採用・元動画の所有者終了にある共通 cleanup で取消す。別窓の scan は context ID で分離する。detached 述語自体、viewport、host、配置、focus、window lifecycle は変更しない。入力 gate と所有者の確定境界を揃える構造的修正であり、時間窓や新しい detached 状態による症状パッチではない。設計担当の方針と Codex の実装判断は一致している。

**2026-10-01 §1.313 RatingPhysical 子のソート再表示 owner 転送**

RatingPhysical 子の Immediate ソートが Navigation owner に落ち、WorkerScan の `CurrentViewOrderRefresh` も Collection owner しか運べず、評価一覧の親 chain と back／forward を失う不具合を修正する。F5 と同じ `current_folder_reload_owner` が選んだ単一の `OpenRequestOwner` を request に Box で保持し、各 consumer から共通採用境界までそのまま渡す。Box は App の既存 stack footprint 上限を守るためで、別の状態や owner を加えるものではない。共通の owner 有効性検証は選択 hint の変更前に行い、同じ path／order でも旧 generation の完了が現在の選択へ作用しないようにする。

detached 固有コードで触れた箇所は `App::poll_detached_physical_folder_open` の `CurrentViewOrderRefresh` arm だけ。payload の `collection_owner` を `reload_owner` へ置換して既存 `apply_current_view_order_refresh` に転送する機械的変更で、Applied／Failed の扱いは既存のまま。detached の述語、viewport、geometry、配置、focus、window lifecycle は変更しない。guard／遅延／再試行による症状パッチではなく、生成時に確定した typed owner を採用まで保持する構造修正である。共通検証は既存 owner 契約の適用であり、detached 専用の条件分岐・flag は加えない。簡素化として F5 の owner 選択と既存 scan／採用経路を再利用し、新しい待機状態やモーダルは設けない。

ClaudeCode（設計担当）は 2026-10-01、この機械的 owner 転送が症状パッチではなく構造修正であることに合意した。独立 Codex レビュー（gpt-6.1-sol / xhigh、session `01a0f38f-1566-75e0-bfa7-4f1fdf06d28b`）も 2026-10-01、同じ構造判断に合意し、§11 の変更範囲と理由が差分に一致することを確認した。実装担当の補助レビューをこの独立レビューとして扱わない。同レビューの全体判定は、合成ビュー pin 完了の UI thread I/O に対する P2 により changes needed だった。この P2 は共通 pin／metadata worker 境界で fix2 として修正し、detached 固有コードへの変更は追加しない。検証結果は [pin-reload-audit.md](pin-reload-audit.md) に記録する。

**2026-09-29 Smart Folder PDF 可視採用の共通後片付け**

Smart Folder の PDF warm placeholder と準備済み pages は、Smart child session の採用後に通常 PDF と同じ `prepare_pdf_visible_adoption` を通す。既存の detached image window 退避判定を含む後片付けを page rows の install 前に一度だけ行い、列挙検証時は繰り返さない。detached の述語・viewport・window lifecycle の実装は変更せず、Smart 経路の可視採用を既存の所有境界へ合流させた。

**2026-09-28 D15 EPUB キャッシュ即時削除の読取所有権 (review #3〜#6 改訂)**

分類待ち・開封待ち・表示中の各状態が、EPUB の論理パスを受け付けた時点から `LeasedEpubPath` を自分で保持し、状態の drop で解放する。mounted / parked の `ViewerContextBundle` を横断して所有者を列挙・同期する方式は、手書きの列挙から smart folder と起動系の候補が漏れたため廃止した。固定世代の解決・PDF 描画・Remote 要求・サムネイル処理も同じ本の調停を通し、削除は読取中なら使用中として拒否する。review #3 では smart folder と起動・二重起動通知・しおりの採用待ちまで対象を広げた。review #4 では別ウィンドウの PDF descriptor 自体にリースを持たせ、次の EPUB の取得に成功してから現在の窓を退避する。review #5 では PDF ページなど実ファイルをドラッグできない項目としおりも同じ PDF descriptor 生成境界を通し、「対象外」と「削除中で拒否」を型で分けて退避前に処理する。取得できなければ窓を退避せず案内する。表示 context を閉じたり再作成したりせず、detached の predicate、viewport ID、host、配置、focus、window lifecycle は変えない。所有期間を各状態の RAII に置く構造変更であり、§2 の症状パッチには当たらない。

review #6 では descriptor より手前の分類受付も `Accepted / NotApplicable / Refused(理由)` に分けた。`LeasedEpubPath::try_new` 自体が削除中の理由付き `Result` を返し、しおり・履歴・スマートフォルダ・直接開封・別ウィンドウは受付拒否を共通の案内へ渡す。しおりの採用状態や既存窓は変更しない。フルスクリーンの EPUB 所有権取得も理由付きにし、取得前の表示状態確定を避ける。PDF パスワード待ちとスマートフォルダ子のリース取得は失敗理由を保持する。追加の待機や再試行、detached viewport 状態は設けない。

**2026-09-28 §1.251 S7 / master 統合: Remote 取得と EPUB・履歴の非同期 open の所有境界**

master が追加したパス分類、EPUB 変換、履歴・コレクション・評価一覧の遷移、フォルダ pane scan、PDF password、Smart 遷移が Remote の取得後にローカル閲覧を再開しないよう、取得時に既存の context owner terminal で失効させる。detached 側の閉鎖は S7 の既存 terminal close を再利用し、detached 述語、host / park / focus、viewport 生成・終了は変更しない。Remote とローカルの所有権引き継ぎを同じ境界で完結させる構造的統合であり、時間窓・再試行・一括 reset による症状隠しではない。独立レビューの指摘を統合した。ClaudeCode の検収判断は未了。

**2026-09-28 §1.251 S7: Remote の取得時にローカルの閲覧 context をすべて閉じ、所有中は閲覧の open を拒否**

音声トラック選択 ([audio-track-selection-plan.md](audio-track-selection-plan.md) §9B) で、Remote で見た再生位置を
PC へ書き戻すため (利用者決定 2026-09-26)、Remote の取得 barrier の条件に「ローカルの閲覧を閉じ終えた」を加えた。
取得時に、表示モード変更で使っている既存の terminal close (`close_all_detached_viewers_for_mode_change`) と
`close_fullscreen_to_completion` で、active・passive / ParkedLive・残余の画像 context を retire し、viewport を
hide する。両 helper が従来ログを残して続行していた失敗は型付きで返すようにした (表示モード変更の挙動は不変)。閉鎖の
完了は実状態 (root 以外の context の有無、fullscreen viewport の非表示完了、detached の runtime / window / session、
transition と未実行の effect) から判定し、完了したフレームでだけ `finish_acquire` する。取得前に積まれた閲覧の open
要求 (fullscreen 復元、遅延 open、列挙完了後の再 open、ParkedLive 復帰要求など) は失効させ、共通の open 境界で Remote
の所有中は open を拒否する。Remote の終了時には閉じたものを復元しない。
判断: Remote の所有という境界で、ローカルの閲覧 context (所有する player・再生位置の書き手) を既存の terminal close で
なくす構造的変更であり、guard・遅延・再試行・一括 reset で症状を隠すものではない。rect 一致・時間窓・新しい App の
bool は加えていない (§2 の禁止事項に抵触しない。取得 barrier の既存の watchdog は取得を諦める判断にだけ使う)。
独立レビュー (Sol) と ClaudeCode の双方がこの判断に合意した。

**2026-09-28 §1.280 履歴 / EPUB の context-owned 非同期処理 (review #8/#9 改訂)**

分類 candidate、staged 履歴 transition、Collection navigation、detached folder scan、
DFS、PDF/ZIP 列挙、EPUB 変換、PDF password request は表示先の
`ViewerContextBundle` が所有する。root と active detached の **mounted** context だけが
typed owner registry の `service` を呼ぶ。parked still context は frozen frame のまま
一切 poll / dialog 描画を行わない。park transaction は同じ registry の
`terminate_on_park` を全 owner に適用し、staged 履歴は旧表示・履歴を保持、未採用
direct open は所有 rollback を返し、分類・DFS・scan・enumeration は取消、EPUB 変換と
password request と Similar preview preparation は terminal にする。以前の root から parked bundle を一時 mount して
poll / dialog 描画する実装と、その coverage claim は撤回した。
Collection grid の Snapshot / Preparing だけを park で取り消し、Ready / Empty / Failed /
Deleted は変更しない。特に物理子表示中の Deleted tombstone を維持するので、復帰後も
Backspace と復元 snapshot は実フォルダとして扱う。Similar preview も進行中 worker
だけを取消し、完成 cache と terminal failure を維持する。

EPUB 変換または PDF password prompt の owner がある間、passive window click、activation
watcher、deferred activation、keyboard/gamepad の窓選択が到達する共通 activation 境界は
別 context への切替を拒否する。よって通常入力から modal owner が park されない。
password の表示・Retry/Cancel は context ごとの typed request から一件を決定的に選び、
active detached viewport は自身が選択 owner の時だけ描く。global visibility flag は置かない。
bundle 内の cache / write worker は従来の resume・永続化契約を保ち、registry の source audit
で明示した例外とする（[folder history plan §12.5](folder-history-location-plan.md#125-detached-owner-servicing-と-warm-stamp-の-review-8-修正)）。
tray/taskbar の root 復帰は viewer context を切り替えない。窓 host、placement、viewport
identity は変更しない。これは非同期要求の所有 context と park terminal を揃える修正で、
時間待ちや repaint による症状緩和は加えない。WebView2 実変換の窓操作は対話的検証に残す。

**2026-09-27 §1.251 S4: 動画 HUD の音声トラック選択を ParkedLive の HUD クリック分類と music shell の許可に追加**

音声トラック選択 ([audio-track-selection-plan.md](audio-track-selection-plan.md) §7.6・§8.1) で、動画 HUD の新しい
操作 `NativeVideoOutputEvent::SelectAudioTrack` を追加した。`native_video_output_event_is_parked_live_hud_click_activation`
では既存の HUD 操作と同じく HUD クリック (true) に分類し、ParkedLive の窓でのクリックは既存 filter どおり「窓の活性化」に
なる (操作自体は実行しない)。音声モード (music shell) で許可する操作の一覧にも加えた。App の handler は source epoch の
検査の後で処理し、`NavigateItem` 型の epoch 不一致の許容には入れない。detached の状態・述語の条件、viewport の生成・
終了、時間窓は増やしていない。
判断: 既存の明示的な分類表と許可リストに新しい操作を 1 つ加えるだけの構造的変更であり、症状パッチではない (§2 の
禁止事項に抵触しない)。独立レビュー (Sol) と ClaudeCode の双方がこの判断に合意した。

**2026-09-27 §1.251 S3-B: 音楽解析・波形の結果を所有 viewer context と音声トラックで照合**

音声トラック選択 ([audio-track-selection-plan.md](audio-track-selection-plan.md) §6.2) で、音楽解析と seek strip
波形の結果・進行中 worker・spectrum PCM の key に音声トラック (stream index) と所有 viewer context を加えた。
viewer context の retire では、その context が所有する音楽解析の結果と進行中 worker を破棄する。viewer context の
fork (ParkedLive への live fork) では、同じ player・path・`applied` の stream が移ったことを照合したうえで、解析の
source と進行中 worker の owner を移動先の context へ移し、結果と PCM を保持する (作り直さない)。detached の述語、
host / park / focus の lifecycle、viewport の生成・終了には変更を加えない。
判断: context 固有の resource (解析結果・worker・PCM) を所有 context だけに作用させ、fork では所有権を移管する
構造的修正であり、guard・遅延・再試行・一括 reset で症状を隠すものではない (§2 の禁止事項に抵触しない)。独立レビュー
(Sol) と ClaudeCode の双方がこの判断に合意した。

**2026-09-27 §1.251 S3-A: 音量正規化 (Norm) の測定値 lookup を所有 viewer context へ配送**

音声トラック選択 ([audio-track-selection-plan.md](audio-track-selection-plan.md) §6.1) で、Norm の測定値の
lookup を UI thread から worker へ移した。worker の完了通知は App 共通の受信箱で受けるが、結果は
`ViewerContextId` と path・request epoch を持ち、**所有 context の poll でだけ**適用する (mount 中の
`fs_cache` に対象が無いという理由で別 context 宛ての結果を捨てない)。context の retire で未適用の結果を
破棄し、viewer context の fork で player が移った場合は移動先の context から lookup を再発行する。Norm 全体の
ON / OFF は全 viewer context の player の gain 表に同じ遷移を適用し、epoch で古い request を失効させる。
detached の述語、host / park / focus の lifecycle、viewport の生成・終了には変更を加えない。
判断: context 固有の resource (lookup 結果・gain 表) を所有 context だけに作用させる構造的修正であり、
guard・遅延・再試行・一括 reset で症状を隠すものではない (§2 の禁止事項に抵触しない)。独立レビュー (Sol) と
ClaudeCode の双方がこの判断に合意した。

**2026-09-27 履歴 preflight と直接 open の admission**

独立 integration review の指摘に従い、`OpenRequestOwner` の各 variant が承認された後に、同じ viewer context が所有する staged 履歴要求だけを一か所で退役させる。`DetachedGridArchive` と detached lease を持つ `Bookmark` は型付き owner の window ID から registry の context ID を引き、通常 owner は投影中の context ID を使う。履歴 transition 自身の `source_context` も照合する。変換 cache 命中時の detached archive open は main App 上で admission を呼ぶが、宛先 context が detached なので main の staged 履歴・表示を変更しない。以前の `navigation_scope.is_detached_physical()` だけの判定ではこの経路を見落としていた。viewport / window の再作成や再試行は追加していない。これは要求と表示の context 所有権を揃える変更であり、detached 表示症状の局所回避ではない。

**2026-09-27 §1.280 / §1.282 Collection 履歴と detached 外側 navigation**

Collection fullscreen から外側へ移動する要求は、root session が一時的に `return_to=Collection` へ移った後も同じ viewer context が所有する。`collection_navigation_request_is_current` は live session がある場合、その collection ID と非 `Deleted` を検証し、session がない場合だけ typed `return_to=Collection` の同じ ID を認めるようにした。session が別 ID または `Deleted` の場合は fallback しない。これにより要求の context / surface / sequence / items generation / fullscreen index の既存照合を保ったまま、正規の detached Collection 外側移動を継続し、別窓や main の結果を採用しない。新しい detached flag、待機、retry、viewport 再作成は加えない。独立 reviewer は owner 境界の修正であり症状パッチではないと確認した。detached Collection の focused 回帰 1/1 と `scripts/test-full.ps1` は PASS。実窓 smoke は未実行。

**2026-09-27 D13: EPUB しおりの開封拒否を別ウィンドウ確定前に処理**

設計担当の D13 5 回目の指示に従い、しおり行の EPUB Ignore 判定を既存ウィンドウの退避・loading context 作成より前に置く。解決中に設定が変わった場合は、同じ bookmark request ID の待機を終了する。detached descriptor の PDF 開封は理由付きの `FolderOpenOutcome` を返し、拒否時は既存の build abort / Preparing session terminal へ渡す。グリッドからの別ウィンドウ開封と parked 窓の descriptor 再開でも、PDF の拒否を既存ウィンドウの退避前に処理する。新しい detached 状態や時間待ちは足さず、viewport ID・host・placement・focus の所有規則も変更しない。Codex は開封結果を捨てて成功扱いした境界を直す構造修正として §2 に適合すると判断した。独立レビューは未実施。

**2026-09-27 §1.250 常に最前面**

`Settings.always_on_top` を唯一の希望状態とし、active / loading / holdover / cleanup と passive / parked の閲覧用 viewport builder に `Normal` または `AlwaysOnTop` を明示する。root への切替 command と、子 host の builder diff を別の発行 owner にして二重送信を避ける。同一 ViewportId を active session が所有する間は passive snapshot を重ねて登録せず、handoff 後に passive が所有する。別の detached 状態 flag、時間待ち、Focus、個別 HWND への症状的な `SetWindowPos` は追加しない。これは他機能の level 設定が viewport builder 経路へ到達する構造変更であり、§2 の同一 host ownership を維持する。復帰時の再 assert は style 実測で欠落が確認された edge に限り、現時点では追加していない。設計は [always-on-top-plan.md](always-on-top-plan.md) を参照。

Stage B probe の再確認では、parked still host が viewer context から unbind されても OS viewport は生存するため、test-script の style / capture は frozen snapshot と active session の ID を重複排除し、backend witness で生存 host を確認する。描画・活性化の predicate は変更しない。また fullscreen viewport の再生成で共有 wgpu painter の全 surface が消され root capture が `SurfaceAbsent` になったため、`set_window(id, None)` は当該 ID の surface のみ破棄する。複数 viewport の資源所有境界を正す変更であり、時間待ち・再試行・host 再作成による症状抑止は加えない。

**2026-09-27 smoke screenshot の frozen parked capture 判定**

計装した MultiWindowPdf run `20260926T152033476Z-227256-MultiWindowPdf-7e5d76c3` では、
先行別窓 `detached-1-1` は `Parked` / `AtRest`、visible、非最小化で、eframe の
Deferred viewport に Screenshot action が queue されたが、その後の native pass が
一度もなく timeout した。test-script は command 発行時に対象 ViewportId へ egui の
`request_repaint_of` を既に送っていた。eframe の action queue 境界で当該 window に
`request_redraw` する案も実窓 run `20260926T153506671Z-221916-MultiWindowPdf-dea8c081`
で反証された (redraw 要求後も Deferred pass は 0)。この無効な renderer 変更は撤去する。
capture harness は App の `Parked` / `AtRest` と passive frozen view の組から導く typed
presentation の場合だけ、`parked frozen view (not re-rendered by egui)` を manifest に
`status=skipped` と記録し、Screenshot を発行しない。active / その他の描画対象は従来の
capture と timeout 失敗を維持する。detached の状態遷移、host、viewport の生成・終了、
  描画内容は変更しない。2026-09-27 00:55 JST の隔離 portable 実窓確認では
  MultiWindowPdf / MultiWindowStills / MultiWindowRarNav / RatingSort /
  RatingSortCollection の 5 scenario がすべて exit 0。証跡は
  `target/ui-smoke-runs/20260926T155430402Z-211364-MultiWindowPdf-062bab16`
  からの連続 5 run にある。PDF manifest の `two-detached` は先行窓を
  `status=skipped` / `parked frozen view (not re-rendered by egui)` と記録し、
  root と active 別窓の PNG を取得した。レビュー後、`test-script` 専用
  capture probe の App / eframe 詳細行を capture session あたり 128 行に制限し、
  終了時に出力・抑制行数を記録する。detached の振る舞いは変更しない。

**2026-09-26 smoke screenshot 第 3 回失敗の限定診断**

`20260926T144546234Z-175420-MultiWindowPdf-1d955946` でも先行別窓
`detached-1-1` の batch 2 capture だけが timeout した。repaint と passive deferred
callback の input 処理だけでは説明できないため、追加の挙動修正は行わず、
`test-script` capture 中に限る `[capture-probe]` を App、eframe、egui-wgpu に追加した。
対象 identity と residence、描画 presentation、各 frame の viewport pass、Screenshot
command の output/queue/painter 境界、wgpu の readback 完成、event の配送先を記録する。
プローブは batch 終了時に無効になり、通常 build では有効にならない。detached の
状態遷移、host、viewport の生成・終了、描画内容は変更しない。実窓の再実行結果に
基づいて欠落境界を特定する。

**2026-09-26 smoke screenshot の passive deferred 配送修正**

MultiWindowPdf 再実行 `20260926T135827388Z-22136-MultiWindowPdf-9e598672` で、active
immediate 別窓の PNG は取得できたが、2 窓目を開いた後の先行別窓 (passive deferred)
だけが timeout した。HWND の `InvalidateRect` も試したが、次の実窓 run
`20260926T141955613Z-185920-MultiWindowPdf-c7477a1b` で同じ timeout となり、
HWND `InvalidateRect` での解決仮説は棄却した。ログでは window 1 が `pause_active_context` で
`AtRest` に移り、window 2 が mounted active になる。製品コードは window 1 の凍結表示を
`show_viewport_deferred` で登録しており、egui 描画の対象である。eframe は screenshot
応答を次に描画する native viewport の input に入れるが、test-script は root と active
immediate の input だけを読んでいた。passive deferred の callback でも同じ応答処理を
行い、capture 対象は eframe の native viewport 登録表と既存の identity を突き合わせる。
表に無い窓・非表示・最小化窓は理由付き skip、表示可能な窓の timeout は失敗を維持する。
誤った仮説に基づく `InvalidateRect` は撤去した。製品の detached 状態、host/park/focus、
viewport 生成・終了には触れない。実窓再確認は別途必要。

**2026-09-26 smoke screenshot の immediate viewport 配送修正**

MultiWindowPdf 実アプリ run `20260926T131312679Z-225084-MultiWindowPdf-3b245082` で
main の PNG だけ保存され、別窓 PDF の Screenshot event が 5 秒以内に届かなかった。
原因は `vendor/eframe` の native backend で、root は保留された Screenshot command を
paint へ渡す一方、immediate child は wgpu paint に空の capture list を渡し、glow でも
paint 後の readback を行わなかったこと。両 backend の immediate paint 境界で
その viewport の Screenshot command を消費し、同じ viewport ID を持つ event を返す。
App の detached 判定、viewport 生成/終了、host/park/focus、context 状態は変更しない。
描画済みの同一 surface に対応する command を処理する修正で、§2 の時間窓・再試行・
症状隠しは追加しない。実窓再確認は別途必要。

**2026-09-26 実アプリ smoke の viewport スクリーンショット証跡**

`portable,test-script` のみで egui の viewport Screenshot 応答を受け、main と別窓の画像を
run ごとの証跡へ保存する。egui callback は viewport ID 付き Screenshot event を診断 runner に
渡すだけで、PNG 化・ファイル I/O は worker が行う。capture 対象は既存の window identity と
viewport ID の read-only snapshot から選ぶ。detached の述語、host/park/focus lifecycle、
viewport 生成・終了、App の context 状態には変更を加えない。既存の別窓症状を判定で
隠すパッチではなく、表示結果を記録するテスト専用の観測経路である。

**2026-09-26 §1.237B R3: rating publication at context swap**

`swap_viewer_context_bundle` の rating cache 同期を、mount 中の書き込みと同じ
`publish_current_context_rating_writes` に接続した。書き込み ledger は App 全体、
`rating_cache`・検索 hit・Rating view・visible/Details state は各 viewer context が所有する。
swap 前は退避する context、swap 後は復元した context だけに未反映世代を適用し、
`items` の既存順や sibling の generation を変更しない。Rating view の新規行は既存 worker、
Ctrl+G の membership は既存 prepare worker が作り、UI thread で stat/DB 読み取りを増やさない。
評価条件を持つ Smart Folder は session が root の候補 snapshot・行ごとの評価適合 mask・
membership worker を所有する。別 context での書き込みは mount 時に同じ publication を通り、
root 復帰時も prepared 世代以降の書き込みを重ねる。
評価条件のない定義は mask を持たない。評価条件から外れた root 行は session 中に raw items
から消さず、可視一覧・root 移動先から外す。新規に入る行は末尾へ追加し、既存 index と
動画サムネイルの世代を保つ。再び条件を満たした既存行は元の位置へ戻る。
detached predicate、viewport、focus、host lifecycle は変更しないため §2 の症状パッチではない。

**2026-09-25 §1.237 part A: rating step actions**

`src/ui_fullscreen.rs` の既存 Rating key dispatch と `src/app/native_video.rs` の native key dispatch に、直接★指定と同じ context-local rating edit を接続。main / detached 共通の `App` 書き込み・session publication・Undo・表示更新経路を使用し、detached predicate、viewport identity、host、focus、lifecycle は変更しない。追加の detached 状態、時間窓、retry、repaint、reset は設けず、各 mounted context の既存 rating owner を使う機能追加なので §2 の症状パッチではない。
**2026-09-25 §1.270: 別窓 RAR の物理ツリー移動**

物理ツリーの既存 current path を着地可否と独立したソート起点として列挙し、Ignore、
同名抑制、別窓の可読性判定で候補外でも前後に脱出できるようにした。ナビゲーションの
archive policy を AllSupported / DetachedReadable / IgnoreConvertible に分け、別窓では
既存 RAR 直読み inspector と画像ページのある有効な変換キャッシュだけを worker で候補にする。
DFS/兄弟列挙・ヘッダ/キャッシュ検査に cancel を伝搬し、キャンセル時は結果全体を破棄する。
worker は論理 source、確定 backing、種別を一つの target として送り、既存の bundle 所有
`folder_nav_pending` の受信側が mounted 別窓だけに適用する。main 所有の変換 request と
grid/generation には触れない。実装レビューで見つかった UI thread 上のキャッシュ再照会を
検証済み backing 専用 reader route で除き、RAR header 検査失敗を候補外とし、worker 内の
判定を列挙・停止判定・target に再利用した。第 1 層は着地点の context / item / page の
paint 出所を検査する。第 2 層 `MultiWindowRarNav` は実 HWND での Ctrl+↑↓ と同じ
窓 identity / generation / paint 出所を検査し、2026-09-25 の使い捨て portable-smoke 実行で
RAR → ZIP → CBR → ZIP → RAR の全段が PASS した (MultiWindowStills / MultiWindowPdf も同時に PASS)。
fixture は `git add -f` で追跡し、差分だけを当てた clean worktree で `rar_nav_` 20 件が通過。
設計 lead D1–D5 と独立 Sol reviewer が §2 適合 (症状パッチではなく構造修正) に合意し、**実装も独立レビューで承認済み**。

**2026-09-24 §1.240: 表紙あり見開きの白い相方面**

承認済み §1.240 の本別設定を既存 viewer context bundle に保持し、休止窓 snapshot は
捕捉時の実ページ texture と白い相方の矩形・clip を同じ frozen record に保存する。
active と passive は同じ実ページ配置から描き、白い面の draw 証拠を別 record で検査する。
window identity、park/focus predicate、HWND、lifecycle は変更しない。白面は実ページの
decoration であり新しい navigation/page owner を作らない。
再レビューの修正では、live holdover にも捕捉時の配置・白矩形・clip と実ページ矩形の
viewport 基準を保持し、設定変更では動かさず resize 時だけ再投影する。休止窓は同じ
捕捉 geometry を frozen record へ渡す。active/parked の実 paint は白矩形の中心・寸法・
clip を比較する。window identity と lifecycle は変更しない。

**2026-09-24 §1.268 A2 chunk 2: filename-stack prepare の bundle owner**

`src/app/viewer_context_registry.rs` の bundle swap に stack prepare pending と request sequence を
加え、grouping/flat/aggregate の worker 結果を page-edit snapshot と同じ mounted context で受理する。
flat fullscreen 中に保持する受理済み aggregate 順・投影も同じ bundle で swap し、close 時の同期復帰と
stale stamp 時の worker refresh を同じ owner に閉じ込める。
物理 detached fork は receiver を複製せず元 main に残し、`StackView` の immutable 本体のみ Arc で共有する。
既存の detached park 境界、predicate、HWND、focus、window lifecycle には分岐を追加しない。
これは chunk 1 の snapshot owner に合わせる構造的変更であり、設計 lead が chunk 2 として承認した。
独立 reviewer の実装判定は未了。

**2026-09-24 §1.268 A2 chunk 1: page-edit reconcile の bundle mount/remount**

`src/app/viewer_context_registry.rs` の既存 bundle swap に `page_edit_reconcile_pending` を加え、
page-key 順・prepared worker・取消 token をページ編集 snapshot と同じ context に保持する。
`with_viewer_context` の mount と元 context への remount 後に、process-wide write stamp を
確認し、必要ならその context 専用の worker reread を開始・受理する。parked bundle は
mount まで DB を読まず、兄弟 context の idx map を変更しない。物理 detached fork は
仮想一覧の pending/compact key order を複製しない。phase A の snapshot swap と同じ
所有境界であり、detached predicate、viewport/HWND、配置、focus の判定は変更しない。
独立 reviewer は A2 設計の keyed snapshot・worker projection・stale gate と parked
remount を構造的と評価し、設計 lead はこの境界の実装を承認した。chunk 2 の filename-stack
acceptance は別レビューで扱う。

**2026-09-23 §1.268 Phase B: virtual-list prepare owner の context swap**

`src/app/viewer_context_registry.rs` の bundle swap に Ctrl+G の search session/prepare と
rating の rows・希望順・pending・sequence を加えた。物理 detached fork はこれらを UI thread で
clone せず、元 main context に保持する。新しい物理 context は空の route state を持つ。
理由は、別 context に mount 中の worker 結果が兄弟の items を置換したり、元 context の
pending を失わせたりしないため。独立 reviewer が合意した Phase B の bundle-owned projection と
sibling isolation を既存 swap 境界に実装する構造変更であり、detached predicate、viewport
identity、window lifecycle には分岐を追加しない。実装の独立レビューは別途行う。

**2026-09-23 §1.267 コレクション直下画像の別窓 root owner（Codex 実装、独立 reviewer 合意、BA-7）**

Grid 入力時の immutable prepared と entry ID / source key を typed open plan に固定し、
fresh `build_viewer_context` へ全 entry 順を install して、その context の新しい
`items_generation` に root session を bind する。別窓の navigation scope は
`CollectionRoot` とし、`visible_indices` を親物理フォルダへ狭めない。
parked 静止画 snapshot は同じ typed route を保持し、AtRest bundle が不在でも
main-index stamp / 物理 Image descriptor より先に collection root を再構築する。
active / ParkedLive の collection watch と navigation pending は各 owner の mount 内で poll する。
削除済み collection の表示中 leaf については、`Deleted` load state に最後の prepared を
保持し、leaf が閉じるまで entry identity を失わない。main grid を空にした場合は保持を解放する。
この変更は open producer と一覧 owner の分裂を直す BA-7 の構造修正であり、
detached predicate、viewport / HWND lifecycle、placement、focus の判定は変更しない。
補完シナリオで Ctrl+上下と slideshow NextFolder が独立窓 block へ先に入ることを確認した。
`CollectionRoot` の outer request を block より前に dispatch し、既存 predicate と物理別窓の
分岐は維持した。外部消失 source の parked 表示保持は物理 / collection 両 route に共通の
既存 gap（backlog §1.269）として別扱いにする。

**2026-09-23 仮想一覧のページ編集 snapshot を viewer context に帰属させる Phase A（Codex 実装、独立 Sol reviewer が構造的変更と合意）**

`src/app/viewer_context_registry.rs:2194` の bundle swap に `page_edit_snapshot` を加え、
サブ展開・コレクションの受理済み一覧と同じ viewer context が keyed owner を保持する。
物理 detached context の fork（同ファイル約 2839 行）では、仮想一覧用の大きな snapshot を
UI スレッドで clone しない。従来から複製する index map は維持し、fork 先の
`page_edit_snapshot` は空とする。物理 context の owner を仮想一覧から誤って複製しない
所有境界の修正であり、detached predicate、viewport、host、配置、focus、window lifecycle
は変更しない。独立 reviewer は child handoff と fork の差分を確認し、症状パッチではない
構造的変更で、従来の index-map copy と表示機能を維持すると合意した。

**2026-09-23 Ctrl+G の `/` 区切り画像結果を複数窓で開くと初回描画前に閉じる件（Codex実装、独立レビュー構造合意、BA-7 の producer→terminal 境界）**

`src/app.rs` の `poll_detached_physical_folder_open` で、detached image request の対象を
物理 scan の `GridItem::Image` に対応付ける照合だけを、raw `folder_tree::path_eq`
（小文字化のみ）から既存の `path_key::eq_keep_drive`（drive 保持、大小文字・区切り文字統一）
へ変更した。Ctrl+G は `/` 区切りの path を保持し得る一方、Windows の `read_dir` が
返す path は `\` を使うため、同一ファイルを「対象不在」と誤判定していた。
この producer が `Failed` を返すと `update_active_viewer_context` が正規の
`terminate_active_detached_open_before_viewport` を発行し、`Closing` を受けた窓が
`active_terminal_before_viewport` で退役する。sidecar restore の開始直後に見える
`prepare_viewer_presentation_close_terminal` は、その terminal 処理の結果としても発生する。
今回の I1 再現では `pending_return_to_parent` を立てずに同じ退役へ到達した。
提供ログは対象画像の path と terminal 発行元を出していないため、実機の個々の試行について
別の close 要求が重なった可能性までは断定しない。

分類は BA-7 の初期 open producer と typed session terminal の境界で起きる誤入力。
runtime reducer、viewport、host、placement、close 操作の契約は変更しない。
対象画像を先頭へ代替する fallback や窓の保持 guard は置かず、request と列挙結果の
同一性を producer の対応付け点で正す。`src/app/multiwindow_scenario_tests.rs` の
実物理 scan・有効 sidecar・I1 シナリオは修正前に初回 frame で窓消失、修正後に対象画像を描画。
検索、レーティング、閲覧履歴、類似結果、コレクション、スマートフォルダのうち
`GridItem::Image` を共通 detached open router に渡す入口は、path 表記が混在した場合に
同じ誤判定を受ける。各入口の画面固有の状態や非画像の開き方には手を加えない。

P2 追補: `src/app/snapshot_ops.rs` の required fullscreen target 解決でも、明示 target
と scan 済み画像・動画・PDF の path、および ZIP 外側 path の direct / converted alias
確認に同じ区切り文字差があった。strict target の照合だけを `path_key::eq_keep_drive`
へ統一し、ZIP 内 entry 名の照合は変更しない。`resolve_snapshot_target_idx` の
preferred / fallback 解決（同ファイル約 1806–1845 行）は別の契約を持つため今回変更せず、
後続レビュー項目とする。

**2026-09-23 複数viewportシナリオテスト T3（Codex実装、独立レビュー待ち）**

`test-script`限定でactive画像resourceのmesh提出直後と、deferred passive snapshotの
frozen singletonを含むmesh提出直後に、実際の頂点・UV・clipとresourceの出所を観測する。
見開きthumbnail fallbackにも描画resource由来の証明を付け、観測のページ数を確認する。
viewportやdetachedの述語・状態遷移・配置計算は変更しない。窓切替は既存のtest-script
activation要求を通し、OSクリック配送は対象外。詳細は[シナリオ計画](multiwindow-scenario-test-plan.md) §4。

**2026-09-23 複数viewportシナリオテスト T1（Codex実装、独立レビュー待ち）**

`app::multiwindow_scenario_tests`がROOT `App::update`、即時/遅延child callback、画像meshを
headlessで観測する。`FullscreenPaintResource`には`cfg(test)`限定で描画resource由来の
context・項目・ページ証明を載せ、`app::paint_record_test_support`が`ui_fullscreen`の
実際の画像提出点でmesh直前のテスト専用markerと一対一に結ぶ。同一texture IDの再利用も区別する。
`sidecar_restore`の`cfg(test)` relayはchecking workerの受信済み結果を同一要求内で保留・配送する。
いずれも観測/配送順序のテスト専用継ぎ目で、製品のdetached述語、状態遷移、viewport、描画結果を
変更しない。変異確認で旧単ページsnapshot producerへ戻すとI2が失敗した。
1ffce8118のOpening/Resuming所有と早期Active昇格抑止だけを戻しても、後続91e75ce42の
`DetachedSessionContentPhase::Preparing`が保持するためS-Aは成功した。設計担当の確認後、
`active_detached_transition_outstanding`を両方の保持判定を含まない旧pending ORに
一時的に戻すと、S-Aのfolder/ZIPはともに初回ROOT passでI1失敗した。
変異は正確に復元した。詳細は[シナリオ計画](multiwindow-scenario-test-plan.md) §8.2。

**2026-09-20 §23.9 Collection追加ショートカット（親Codex／独立Sol構造合意）**

Grid / 静止画FS / 動画・音声のキー入力から、現在mount済みviewer bundleの選択または表示中の
実項目パスと追加先Collection IDを押下時に捕捉し、既存の非同期`ToolbarAddSnapshot`へ渡す。
detachedとmainで同じApp入力関数を使用し、別bundleのitems / selection / scroll / workerを
読み替えたり変更したりしない。viewport、host identity、focus、geometry、window lifecycle、
detached専用predicate / bool / 時間guardは追加しない。これは既存context ownerへ入力入口を
接続する機能で、§2が禁じるdetached症状パッチには該当しない。

**2026-09-16 collection root再生navigationの表示binding再利用（親Codex／独立Sol構造合意）**

linked別窓のnext / prev / EOFが同一collection rootを解決するたびにGridを再installし、main一覧の
items generation、thumbnail worker / queue、Autoサムネ比率、scrollを初期化していた。viewer cursorの移動と
Grid presentationの更新を分け、同じcontextのinstalled rootとactor prepareが、ordered entry ID / source key /
path / availability / item kind・identity / display metadataに加え、video sidecar / pin blobのthumbnail sourceまで
prepare workerが作る固定長identityで完全一致するときだけ既存bindingを再利用する。identityはsidecar path・metadataと
pin blob SHA-256を含み、blob payloadはinstalled bindingへ複製せずworkerへmoveする。filesystem factsまたはthumbnail sourceが変わった場合は従来どおり
再installし、latestを採用する。splitされた別bundleは自分のgeneration / workerを作り、main bundleのitems、cache、
queue、Auto比率、scrollを変更しない。detached固有predicate、viewport、host identity、focus、geometry、window
lifecycle、新しいbool / delay / retryは追加していない。actual poll→commitのmanual nextとsplit bundle回帰で所有境界を固定した。

**2026-09-16 collection physical owner / thumbnail worker寿命（親Codex／独立Sol構造合意）**

collection rootからFolder / ZIP / PDFへ開く要求は、source anchor、surface stamp、revision、
items generationを持つtyped physical ownerをmain / detachedのopen planへ渡す。Root開始は
accepted / wanted revisionをexactに検証し、いったんPhysicalSourceへ着地したdescendant / reloadは
同じentry / source / path ownerを保ったままwanted進行を許容する。detached固有predicate、viewport、
host identity、focus、geometryは変更しない。collection sessionのcloneはwatch、prepare task、
root専用video cancelを共有せず、共有image / container poolは従来どおり各ViewerContextBundleが所有する。
このためsibling contextやcollection退出後のsynthetic surfaceをcancelしない。

**2026-09-15 §1.118 Phase 4 collection playback / latest navigation（親Codex／独立Sol構造合意、実装・自動検証）**

collection rootの通常 page / native / slideshow / video・video-audio・music EOFと、Grid / fullscreenの
Ctrl+上下を、`TopLevelGridView`がviewer contextごとに所有するtyped navigation stateへ接続した。requestは
context ID、surface / items generation、input intent sequence、collection ID、entry ID / source keyのanchorと
独立revision watchを持ち、actorの最新snapshotをexact preparedへ変換してから有限候補をpreflightする。
containerは着地可能payloadが確定するまで現在のpresentationとroot bindingを維持し、成功時だけ既存loaderへ
terminal ownerを一度移譲する。park / mount / retireは既存bundle境界を使い、cloneではreceiver / cancel tokenを
共有しない。

detached physical contextはPhase 3の`TopLevelGridRestore::Collection`を読み、同じpure resolverへoriginを渡す。
nested ZIPではdetached collection originでも既存ZIP child DFSを先に処理し、そのtailだけcollection outerへ進む。
通常detached physicalのfilesystem navigation、viewport生成、host identity、placement、focus、geometry、window
predicateは変更していない。新しいdetached bool、時間guard、retry、repaint loopを追加せず、same-contextとdetachedの
ZIP child-first、context / revision / selection / close / replacementのstale rejectionをhandler回帰で固定したため、
§2のcontext ownershipを拡張する構造変更として親と独立Sol / xhigh reviewerが合意した。

**2026-09-14 §1.118 Phase 3 collection Grid / return origin（親Codex／独立Sol構造合意、実装・自動検証）**

collection一覧とその非同期prepareはApp-globalなcurrent flagへ置かず、既存`ViewerContextBundle`内の
`TopLevelGridView`へ`Collection` surface / session / typed restoreを追加する。request / resultは
viewer context ID、surface generation、collection ID、wantedまたはexact revisionを段階別に照合し、
park / mount / retireで別contextの結果を採用しない。collectionのfolder / book / archiveを開く時は
entry IDとsource keyのviewport anchorを同じbundleのreturn ownerへ保存し、最新一覧へ戻した後に
`selected`と既存`scroll_to_selected`へ接続する。

detached physical contextの既存factoryには、collection cell由来の場合だけこのtyped restoreを入力として
渡す。mainのcollection sessionはmain bundleに残り、detachedは自身のcontext ID / generationで戻り先を
所有する。viewer context registryのmount / swap / retireを唯一の投影境界とし、viewport生成、host identity、
placement、focus、geometry、window predicate、時間guardは変更しない。これは最上位一覧の既存context ownerを
collection originへ拡張する構造変更であり、detached固有の症状guardではない。詳細と回帰条件は
[collection実装計画 §16](collection-implementation-plan.md#16-phase-3-実装設計-collection-grid--context--source-migration)
に記録する。実装は同じtyped restoreをmain / detached双方のviewer bundleへ接続し、collection sessionの
receiver / revision watchはcontext clone時に共有せず、mount後に各contextが再購読する。parked contextを含む
source invalidationと、別collection / sibling contextへ結果を適用しない回帰を追加した。viewport生成、host identity、
placement、focus、geometry、window predicateは変更していない。folder candidate / cache hit / mixed-folder scan /
ZIP / PDF / convertible archiveの全open ownerがrequest時のcollection restoreを運び、新しいdetached contextだけへ
installする。convertible completionはcontext ID、surface generation、collection ID、accepted+wanted revision、entry ID、
source keyのexact ownerを再照合し、処理中に切り替わった別contextへ旧originを書かない。GUIでのdetached実機確認は
後続確認に残す。

**2026-09-13 §1.222 viewer context監査の現行所有境界への追随（親Codex／独立Sol合意）**

`viewer_context_audit` A2bへ`App::resume_loading_items_after_sidecar`をexact登録する。この7件の
`mem::take`は、§1.209より前に既登録`start_loading_items_inner`内にあったtailを非同期継続へ
分離したもので、`SidecarLoadContinuation`が所有するprepared payloadから現在mount済みprojectionへ
installする。終端はtarget context、items generation、source folderがすべて一致するときだけLive継続を
取り出し、retire、別世代、folder移動ではcancel済みDiscardedへ変えてresumeしない。別viewer contextの
既存stateを移送する経路ではない。

A4へWindowsかつ`test-script` feature限定の
`ContextRef::video_seek_strip_test_script_snapshot`をfull fingerprintでexact登録する。MountedとAtRestの
各`VideoSeekStripRuntime`を共有参照から値snapshotへ変換する診断専用APIで、contextのmount、swap、
generation、worker、cacheを変更しない。監査rule、field閾値、可視性／cfg分類、既知指摘は変更せず、
A2bはallowlist無効時にも再検出し、A4はfeature cfgまたは可視性がfingerprintから変われば再検出する。

修正前の実repository auditはこのA2bとA4だけの2違反だった。修正後はaudit crate 35件と通常auditが
成功し、`--no-allowlist`では既登録5件のA2bすべて（このresumeを含む）が再露出した。A4はfocused
mutationでfeature cfg削除と可視性拡大の双方を拒否した。

**2026-09-12 §1.223 比較ワイプ境界表示（2026-09-13利用者確認後に仕様更新、親Codex／独立Sol合意）**

比較ワイプの境界表示を別のApp boolやcontext mapへ追加せず、既存の
`CompareViewMode::Wipe`へfractionとtyped interaction（Ready / Dragging）を一体で所有させる。
入力stateは実合成境界と同じrectを使う既存drag reducerだけが更新し、main / navigatorのCPU・GPU
描画は、準備済みpairを描画できる間、境界とhandleを常時表示する。既存のfocused viewport Ctrl入力が
押されている間だけ両interactionで非表示にする。初回だけのGuidance phaseとhoverによる消費は、
利用者確認後の仕様更新で撤去した。

detachedは現行のsingle-foreground比較契約を維持し、park前に既存`deactivate_compare_view`で比較を
終了する。passive snapshotや入力のない一時mountへ比較stateを複製せず、次のforeground entryは
`Ready`から始める。viewport predicate、host identity、placement、focus、geometry、registryのmount/swap/
retire規則は変更しない。これは既存mode/fraction/dragの分裂を解消する入力所有の統合であり、§2が
禁じるdetached向けの症状guardではない。

**2026-09-13 §1.218 見開き端の単ページ配置（親Codex／独立Sol構造合意・実装済み）**

先頭・末尾の単ページを本来の側へ置く機能は、detached専用判定を追加せず、既存の
`SpreadDisplayComposition`へtyped placementを統合した。main / linked F12 / 複数windowは、mountした
`ViewerContextBundle`が所有する本別3状態と、共通のpaged / continuous / Z layoutを使う。park時は
`FsDisplayUnitHoldover`が実paint transformからcaptureしたplacementを保持し、current settingsや別contextの
unit列から再判定しない。全体設定変更は`FollowGlobal`のAtRest ownerだけを既存registry transactionで
invalidateし、明示overrideの兄弟contextは変更しない。viewport、host、focus、placement、generation、
park / mount / retire規則に新しいdetached分岐や時間guardを足していない。

Remoteも同じcompositionからserde default `Center`のplacementを受け取る。空き側はlayout上の仮想slotだけで、
source、page occurrence、request、DOM imageを増やさない。詳細と回帰は
[§1.218設計・検証記録](section218-singleton-spread-placement.md)に残す。

**2026-09-16 §1.218 横長singletonの端配置訂正（親Codex／独立Sol構造合意）**

端unitという位置だけでは横長によるsingletonと本当に相方slotが無いsingletonを区別できなかったため、
既存のcanonical `SpreadDisplayUnit`へpage列とtyped形成理由を一体で保持する。保存回転または寸法確定で
横長判定epochが進むとunitと理由を同じcache tokenから再構築し、共通compositionだけが
`UnpairedSlot`のfirst / lastを片側へ置く。main / linked F12 / 複数window / 縦横連結 / holdover / Remoteは
同じtyped placementをコピーし、caller別の縦横判定を追加しない。detached predicate、viewport runtime、
host identity、focus、geometry、context registryのmount / swap / park / retire規則は変更しないため、
§2が禁じるdetached専用の症状patchではない。

**2026-09-12 旧XMPタグ自動seedのcontext owner撤去（利用者了承・親Codex／独立Sol合意）**

フォルダ通常load、prepared subfolder、明示metadata import終端refreshから起動していた
legacy XMP tag seedを廃止し、`ViewerContextBundle` / Appのpending、mount/deposit/Drop cancel、
poll/repaint、metadata-transfer／sidecar-restoreのquiescence待機を一体で撤去した。ratingの
context-owned prewarm、metadata refreshのcontext identity／late-retire、ほかのwriter barrierは維持する。
これは利用者がv1.0救済終了を明示了承した機能撤去に伴い、存在しないworker ownerをdetached lifecycleへ
残さない整理である。detached predicate、viewport／host、placement、focus、geometry、context registryの
mount/swap/retire規則には変更を加えない。

**2026-09-10 末尾に表紙を添える見開き（機能branchで実装・独立レビュー・狭域検証済み、未統合）**

親と独立Sol/xhighは、NavigationとFrontCoverSupplementを同じtyped composition / demandに所有させる構造を事前確認した。利用者指定の役割移行により旧ClaudeCode検収は独立Solへ移管し、実装Solとは別担当とする。全gate後の追加指摘もB2r6で独立検収し、commit bc8aa8c21で本体8074件とUI48件・vendorを含む再fullgate、確認core/Remote buildが完了。その後、利用者から本体/Remote/連結/F12/ずらしの動作良好報告を受領した。master統合と統合後検証は別段階である。

通常/F12共通のapp.rs・ui_fullscreen.rs・displayed_image_transform.rsで、読書位置をNavigation、実画素の読み込み・描画・保持を全presentationへ投影する。既存navigation phaseがこのdemandを所有し、補助画像だけ別pending状態を追加しない。連結読みでは同じ表紙をunit anchorとroleで区別し、残存unitの需要の和集合からsource保持を決める。viewer_context_registry.rsでは本単位設定を既存context所有境界へ接続する。viewport生成・host identity・配置・focusやgeometryで症状を回避する変更ではない。

適用対象と設計判断、凍結差分、レビュー指摘と検証記録は[末尾表紙の設計書](final-cover-spread-plan.md)を参照。masterへは未統合であり、本項は完成・出荷承認を示さない。

全gate後の追加検収で、previous captureが描画済みlayoutを再利用するにはsource寿命の保証が必要と確認した。親・実装Sol・独立Solは、既存の`App::set_items_generation`と非mounted側`ViewerContextBundle::set_items_generation`でそのownerのlayoutを退役し、真終了の`close_fullscreen_now`でも退役させる構造を採用した。transition中closeは既存terminal effects後の同入口を使う。park/live snapshotやsource不変のnavigation cancel/errorは真closeとみなさず、同世代shiftの旧paint保持も維持する。新しい世代field・時間窓・detached述語を足さず、既存source/session所有境界で古い画素配置を無効化する修正である。same-index世代交換・close/reopen・非mounted世代変更・兄弟context保持を回帰対象とし、実行と追加delta検収は設計書に記録する。

**2026-09-08 別バージョン検索C: viewer別本照会の需要と終了（実装・関連回帰・独立Solレビュー済み、全体gate/実機は後続）**

本タスクの最新利用者指定により、親Astra/mediumと独立Sol/xhighが設計を確認し、実装Sol/xhighを別担当とする。
旧ClaudeCode/Codex担当指定からの移行は本タスク内に限定し、§2の症状パッチ禁止と実機・既存回帰条件は維持する。
既存のViewerContextBundle内SimilarPanelStateがmove-onlyな本照会clientを所有し、確定したParked/ParkedLiveへの遷移で
bindingからContextRefを取得してRetainedへ投影する。AtRestをmountせず、同じcontextの既受付仕事・結果を保持する。
true close/ViewerExited/current無し/本でない入力はそのclientだけWithdrawnとし、復帰後の実queryでActiveになる。
これは検索要求の所有を既存viewerの確定lifecycleへ接続する構造修正であり、detached述語、viewport配置/再生成、focusやgeometryの条件を追加しない。
ROOT repaint通知を一度注入し、既存scheduler/render経路を利用する。新しいdetached bool/Option、時間窓、再試行による症状吸収は加えない。
編集対象はapp/ui_metadata_panel/ui_fullscreenと検索manager/executor・lib生成境界。既存ContextRef accessorを使いregistry自体は変更しない。
具体的な差分・検証・残項目は[本照会引き継ぎ](duplicate-detection-book-query-review-fixes.md)と[修正記録](duplicate-detection-review-fixes-20260907.md)で追跡する。

リワークのステージ外から detached 述語 / viewport 経路へ触れた変更をここに残す。
§2 の適用範囲どおり、ClaudeCode と Codex の双方が「症状パッチではなく構造的修正である」
ことに合意したものだけが対象。リワーク側は次のステージ設計時にここを読み、整合を取る。

**2026-09-10 次版統合: display topology・native seek・別バージョン検索の所有境界統合:**

親Codex、実装Sol、独立Solは、master側で既にレビュー済みのdisplay topology / native mouse seek /
画像geometry・余白修正と、別バージョン検索側で既にレビュー済みのviewer-owned navigator /
capture / similar panel修正を、双方のtyped ownerと取消・終端規則を保持したまま統合する方針に合意した。
これは既存の構造修正同士を同じtarget rebind、navigation sequence、context mount / park / retire、
image geometry境界へ接続するものであり、detached predicate、viewport生成、placement、focus、時間guardを
追加する症状パッチではない。display targetはgenerationとstable anchorを持ち、phase-owned canonical pagesを
rebindする。候補ナビゲータと入力captureはviewport contextに属し、native mouse hold、similar query / worker、
paint resourceも同じbundleのlifecycleで保持・解放する。画像余白とunderlayは共通の最終paint geometryを使う。
双方の既存回帰を残し、統合後のshared pathを独立Solレビューと全体gateで確認する。
native seek stripの次版実機確認はこの統合で完了扱いにせず、既存計画どおり保留する。

**2026-09-09 §1.204: 後着した見開き topology とページ送り target の再 binding:**

3.7.0 実機で、寸法未確定時に `[1, 2]` として受理したページ送り target が、2 ページ目の
landscape 寸法到着後に canonical `[1]` へ変わっても旧 page set を保持し続けた。renderer は
`[1]` だけを提示する一方、navigation sequence の exact presentation 条件は `[1, 2]` のため、
sequence と holdover が解放されず後続入力を block した。loader / UI thread の停止ではなく、
target identity と動的 display-unit topology の所有境界不一致だった。

親Astra・実装Sol・独立Solは、`Display` target が同一 viewer context / items generation 内の安定した
anchor と元の rendition 許可方針を所有し、phase が現在検証中または検証済みの canonical page set を
所有する構造に合意した。寸法・回転・見開き設定で unit が変われば Ready / Presenting /
RenditionFailed を含む全 phase から Awaiting へ戻して全ページを再検証し、旧表示 unit と開始時刻は
保持する。async 完了を取り込んだ後に解決した同じ SpreadPair を binding、readiness、holdover、
paint、exact Live presentation まで共有する。同一 frame の decision cache も rebound state へ更新する。
timeout、強制 unlock、page set の部分一致、追加 pending flag は導入しない。navigation sequence と
spread/page-dims cache は既存どおり mounted bundle に属し、generation/anchor 不一致と兄弟 context は
変更しない。連結読みは従来どおりページ送り Display sequence を作らず、folder bind は着地時の
current page を安定 anchor として同じ構造へ移す。
同一 bundle の common open、ページ編集 pivot、連結読み seek / scroll reanchor が別 anchor へ
retarget するときは、旧 Display intent と lock / holdover を代入前に破棄する。items generation の変更も
旧 index identity の Display intent だけを generation owner で解放し、folder install を跨ぐ FolderItems は
bind のため保持する。一方、detached の context activation は fullscreen index / generation / sequence /
holdover を同じ bundle として swap する ownership 移動なので、この cancellation を跨いで別 context の
intent を破棄しない。

**2026-09-09 §1.203: 静止画・本の画像余白色と透明下地 geometry:**

次版の画像余白色は `Settings::fullscreen_image_margin_color: [u8; 3]` を global な唯一の
永続所有者とし、static passive の deferred view へ現在値を毎フレーム投影する。画像内の
透明下地は黒 / 白 / 市松へ必ず不透明に解決し、paused single / spread / continuous の
snapshot ごとに一度だけ capture する。

描画では `DisplayedImageTransform` が実画像に使う最終四辺形を共通 helper から取得し、
solid / checker / image を同じ clip と頂点で描く。市松の UV は page-local の幅・高さを
16 px で割った repeat 範囲を使うため、任意角度回転でも画像と一緒に回る。keepalive
backstop の live still は ad hoc contain painter を廃止し、paged は既存の typed display-unit、
continuous は通常の visible-pages painter へ接続する。これにより rotation / trim / spread /
continuous の geometry 所有者を通常描画と共通化する。

paged の見開きは両側を capture できた場合に typed display-unit を使い、片側が未準備かつ
navigation holdover が無い場合だけ typed `CurrentSpread { left, right }` から canonical spread
painter へ接続する。読み込み済み側を centered single として描く別 geometry は作らない。
passive frozen single の direct texture も source-region mesh へ統一し、保存済み回転 + trim で
透明下地と画像の quad / clip / trim UV を一致させる。general keepalive / embedded deferred は
typed static unit がある場合だけ current margin を使い、unit の無い media transition は黒にする。
静止画 viewport 入場は専用 setter / predicate が static canvas owner を保証するため current margin を
維持する。

既存の detached predicate、viewport ID / recreate、runtime / host、placement / focus、window
lifecycle は変更しない。親 Codex と独立レビューは、表示 payload と paint geometry の重複を
正本へ接続する構造修正であり、§2 が禁じる症状パッチではないと実装前に合意した。詳細と
受け入れ条件は [画像余白色の実装計画](next-version-background-color-plan.md) に記録する。

**2026-09-09 §1.203 追加仕様: native 動画余白と静止画 seek strip 空欄:**

利用者の実機確認後、同じ `Settings::fullscreen_image_margin_color` を native 動画の letterbox / source 外
画素と、静止画 seek strip のセル外空欄へ広げた。動画は `NativeVideoOutputConfig` の birth snapshot と
独立した coalesced command で各 mounted / active detached / ParkedLive player へ現在値を投影し、
DComp root 最下層 canvas と Resample / NIS / Anime4K の source 外定数だけを更新する。純音声と動画の
音声モードは黒を渡し、動画画素、素材内の黒帯、字幕、HUD / 左右パネル、panorama 無効画素は変更しない。
静止画側は共通 strip painter の `strip_content` を先に不透明 RGB で塗り、cell の暗色を維持する。
追加の実機確認に基づき、`strip_content` は layout / request / paint の全幅正本とし、列固定ボタンと、通常バーを
隠したときの表示切替ボタンをセル上の overlay にした。body input は control 起点を除外し、body 起点 drag は
release まで継続する。main / active detached は同じ painter / gesture owner を使い、predicate や viewport lifecycle は
変更しない。利用者の実機比較後、native seek strip は場面サムネイル / 波形の両表示とも canvas RGB から
切り離し、v3.5.0 の暗色 body、セル backing / border、notice、range / marker 配色へ戻した。波形は不透明な暗色
raster、白 texture tint、曲外 shade も維持する。range 文字は同じ fitted galley の影と前景へ別の override 色を
与え、同色で 1 pt ずれて二重に見える描画を解消する。`NativeEguiOverlay` は canvas RGB snapshot を持たず、
RGB は worker / cache key へ入らないため、余白色変更で overlay redraw や再解析を起こさない。この補正は既存
`SeekStripCenter` から描画方針を導出し、新しい state owner を追加しない。

App は既存 `poll_video` の context mount 境界から値を投影し、同色 command は output-local atomic で
除外する。visible held frame は既存 visual-change 再 present、hidden は既存 show 再 present を使い、
新しい pending field を追加しない。detached predicate、viewport ID / recreate、runtime / host ownership、
placement / focus、window lifecycle は変更しない。親 Codex と独立レビューは、全 window の current
player と既存 native canvas / shader owner へ同じ設定 snapshot を届ける構造的な表示 payload 拡張であり、
§2 が禁じる症状パッチではないと実装前に合意した。native seek strip 両表示の固定暗色復旧と range 文字の
色適用修正も predicate / viewport / runtime / host / placement / focus / lifecycle を変えない共通 paint policy として、
親 Codex と独立 reviewer が構造的に合意した。

2026-12-03 §1.985 / §1.986: 動画の余白は別設定 `fullscreen_video_margin_color` へ分離し、旧色を引き継ぐ。画像は旧キーを保ち、ページ数の左右は共通 painter の設定で選ぶ。
この変更は設定値の読み先と共通描画だけで、detached の述語・viewport 経路・ライフサイクルは変更しない。

**2026-09-09 §4.2: 標準 raw XButton の context-owned seek hold:**

fresh provenance trace で、AHK 有効時は scan 付き browser key DOWN / UP と direct AppCommand が
別 receipt として各1回配送される一方、AHK無効時の標準機器は Extra1 / Extra2 の raw DOWN / UP /
DBLCLKだけを一意に配送すると確定した。標準routeの欠落は重複除去ではなく、release付きraw holdを
反復へ展開するownerが無いことだった。

親Codex・実装Sol・独立Solは、2 slotのtyped holdを`ViewerContextBundle`へ置き、通常frame間のAtRest
depositでは保持し、同じcontextをmountした次frameにViewerContextId / fs_idx / source epoch / committed
generation / presenterまたはHUD HWND / press時割当を再検証する構造に合意した。context retire、別session
へのtransfer / ParkedLive、native output close、source swap、placement replace、fullscreen item change、
remote / audio / VSTへの所有交代だけをterminal clearにする。native event batch後のtickは1 button / frame
最大1回で、Windows keyboard cadenceをarm時にだけsampleし、期限超過分をburstしない。

Extra1 / Extra2の通常UPとcapture / cancel / destroy由来synthetic UPは、DOWN後にoverlay ownershipが
変わっても既存generation-stamped lossless routeからAppへ届く。presenter / HUDはreported buttonと
capture-owned buttonを分離し、複数buttonの最後のcapture-owned releaseだけがReleaseCaptureする。
App-global state、別thread / side channel、時間debounce、scan 0 / AppCommand破棄、detached predicate、
viewport ID / recreate、runtime / host / placement / focus lifecycleは変更しない。AHK / browser-key /
direct AppCommandの未解決producer契約は別stageへ残す。これはmain / F12共通bundleとWin32 HWNDの
既存owner境界を型で結ぶ構造修正であり、§2が禁じる症状patchではないと実装前に合意した。

最初の確認用 build は自動回帰を通過したが、実機では初期 presenter event generation 1 に対して
`committed_generation` が placement commit 前の stale floor 0であり、完全一致判定が全hold armを棄却した。
fixtureもfloor accessorをevent identityへ流用してgeneration 0を作り、この境界を隠していた。修正は既存
`native_video_close_generation_is_current` と同じ `owner_generation >= committed_generation` をhold検証へ
再利用し、現在のPresenter / HUD HWND、context / fs_idx / source epoch、visibility / routing / assignmentの
厳密照合を維持する。新state、predicate、viewport / registry / recreate、runtime / host / placement / focus / lifecycle
変更を追加せず、初期1/0、同値1/1、stale1/2をproduction handler回帰で固定するため、元の§2合意範囲内である。

**2026-09-09 §1.206: 動画 V の複数入力入口を共通 display-mode consumer へ統一:**

native presenter HWND / native overlay と、in-window・起動直後 / close 後の focus handoff・main root が受ける
egui fullscreen fallback は、いずれも正規の動画キー入口である。従来は native 側だけが `FsPanorama` を
360 動画の panorama / 通常動画の zoom へ選択し、generic 側は後段の静止画 panorama 条件だけを評価したため、
同じ動画でもキー owner が egui の frame では V が no-op になった。

`App::toggle_native_video_display_mode_for_input` を selection + apply の唯一の consumer とし、current
`fullscreen_idx`、Video item、既存 `native_video_view_input_available` を確認した後だけ panorama / zoom を選ぶ。
native key / overlay と generic `handle_video_input` をそこへ合流し、generic は no-repeat consume 後に return
して同じ pass の静止画 handler へ二重配送しない。音声モード、同項目の VST、sibling context は no-op、
still の V / Shift+V と既存 keymap は維持する。新しい App state / predicate / pending、viewport ID / recreate、
runtime / host ownership、placement / focus / HWND routing、window lifecycle は変更しない。親 Codex と独立
レビューは、正規入口間で分裂していた意味処理を既存 owner gate の内側へ集約する根本修正であり、
§2 が禁じる focus guard や症状 fallback ではないと実装前に合意した。
**2026-09-08 別バージョン検索レビューR4/R8: 一時候補表示のviewer所有と描画identity
（実装前の構造合意。実装・検証は[修正記録](duplicate-detection-review-fixes-20260907.md)で追跡）:**

親Astra/highと独立Astra/highは、長押し表示をApp-globalな通常比較modeから分離し、
既存viewer-owned SimilarPanelStateにgestureと有界asset準備を所有させる方針で合意した。
パネル可視性でreleaseが抜ける根因を、所有viewportの入力段で終端を処理する形で正す。
raw mount/swapに取消副作用を加えず、明示park/close/pagechange/modechangeを終端境界とする。
本文とnavigatorが候補専用identity/geometryを使い、元pageのidx・編集座標・提示完了へ偽装しない。
幾何計算/paintのidentity非依存部分を共有し、通常page APIはwrapperとして維持する。
元viewerのzoom/pan等へ書き戻さず、通常比較pin/mode/pair、viewport生成、host/registryの所有は維持する。
新規detached bool/Optionや時間guardではなく、入力と描画資源の所有境界を揃える構造修正と判断した。
通常/見開き/continuous、release/focus/遅延完了、park/mount/retire、2viewer非干渉を回帰対象とする。
captureとmetadataの逆順操作では、集約pointer flagsと最終位置が先行releaseのcropを上書きする根因も確認した。
親・独立Astraは既存selectionをevent順に更新し、release座標で一度だけCopy/Cancelを出す共有入力修正に合意。
後続panel pressのために先行の正当なコピーを消さず、canvasからpanel上へのreleaseも維持する。
新App状態やclipboard開始後のresetを足さず、当該frameのpanel表示/矩形の入力所有をdrawと共有する。
候補navigatorの操作復帰はframe-local入力所有を確定し、元rendererを一度描いた最終layoutへ同frameで適用する。
normal/候補復帰が共通のordered pointer reducerを使い、入力を次frameへ持越すpendingや背景上塗りは追加しない。
同frame退役でnative TextureIdが実render前に解放される欠陥には、実paint outputが共有資源を所有する方式で合意。
親・独立Astraがmain/immediate双方のrenderer guardとprimitive寿命を照合した。通常/holdover/frozen/候補の
typed resource描画境界で、同painter/clipに不変Arcを持つ有効なno-op egui_wgpu callbackを添える。
callback処理中のArc破棄やcallback_resourcesへの保存は再lock/循環所有になるため禁止する。
viewport別の任意1frame遅延やApp pending field、vendor変更は追加しない。実装・回帰は修正記録で追跡する。
追加監査で既存navigatorのglobal temp操作状態を別viewerが消費・削除する欠陥を確認した。
親・独立AstraはIdle/Flat/Panoramaの唯一typed ownerをApp mounted field/ViewerContextBundleへ移す方針で合意。
viewport入力観測は操作意図と分け、全viewport begin-passに必要なpointer eventだけを記録する。
同passで共有し、multipassで旧eventsを再生しない。fresh pass index 0のlive viewport集合でclosed入力cacheを回収する。
raw mount/swapはowner payloadの交換だけ。page/source/真のcloseで対象ownerを失効し、他viewerへ作用させない。
Flat payload内ではgeometry intent（None/Center）とpointer gesture（Idle/Pan/Select/Header/AwaitingPan）を別責務として所有する。
park/focus loss/primary releaseはgestureだけを終了し、確定済みCenterを保つ。旧PendingPanTransitionはCenter+AwaitingPanに対応する。
描画はCenterだけを消費し、Header/Selectを保持する。AwaitingPanは復元後panからdrag baselineを作る。
これはZ→短press/release→Headerが復元意図を上書きする欠陥を親・独立UI・Solがコード確認した構造訂正であり、
新App field、ディスク保存、detached専用分岐は追加しない。page/source/真のcloseだけが両軸を失効する。
またfullscreen_page_layoutはAppに残りB描画後のA復元でB geometryをA入力へ渡すため、既存layoutを同じbundleへ移す。
親・独立core/UIは実with_viewer_contextのswapと描画前handler順で根因を確認し、操作ownerとgeometryの同時所有を承認した。
影響先はnavigator/ルーペ/範囲コピー/holdover。raw mountはpayload交換だけ、disk Snapshot/viewport predicate/blanketclearは追加しない。
focus終端後のraw Press再生成はFlat/Panorama共通のordered focus区間で閉じる。既存Centerと先行release確定を保つ。
Response.double_clickedのpass集約だけでは正しいreleaseへ対応できないため、同egui0.33.3の判定済み全release列を
read-only公開する小API追加を親・独立core/UI・Solが前提確認した。クリック判定/native/viewport生成は変更しない。
rootとstandalone vendor両方を同local eguiへ統合し、依存の新lib testsと既存full gateを必須にする。
予約nav操作は本文/holdover/通常navigator描画後に同frame適用し、確定した復元を次の実geometryで消費する。
新pending fieldでの回避ではなく、既存操作状態の所有移管と終端責務の分離であり、viewport生成/host選択は変えない。
A→B→A・同viewport context交替・flat/panorama別窓・短いpress/release・古drag不復活を回帰対象に追加する。
役割移行は利用者が明示した今回の開発体制に限り、実装・実機確認の完了を意味しない。

**2026-09-08 別バージョン検索レビューR2: 明示候補移動が所有するviewer継続
（製品コード・テスト設計は独立Astra承認、handler回帰16件・legacy lock1件成功。全体gate・portable・実機は[修正記録](duplicate-detection-review-fixes-20260907.md)で追跡）:**

右パネルのロックが別場所への類似移動で解除される根因は、一覧差替えのcloseを
`fs_nav_locked_gen` の有無だけで真の退出と判定する点にある。password待ちでは入力lockが
外れても同じ移動要求が続くため、lockを延長するだけの修正では契約を満たさない。
親Astra/highと独立Astra/highは、既存context-owned `FsNavigationSequence` のphaseから
viewer継続、入力block、holdover描画を導く変更を、症状パッチではない所有境界の修正と判断した。
明示候補はRequired targetを持ち、真の退出/取消/失敗はownerを終端する。
既存snapshotのPreferred target、通常動画transition、viewport生成とgeometryは維持する。
入れ子ZIPの解決は既存bookmarkのtree解決を共有し、別contextへ副作用を出さない。
通常/ZIP/PDF、password retry/cancel、対象欠落、真の終了、2viewer非干渉を回帰対象とする。
事前レビューで、raw `release_fs_nav_lock` に退出副作用を足す案はsupersede時のロック消失を
再導入するため撤回した。明示typed終端でViewerExitedとSupersededを区別する。
既存legacy FolderNavigationも、任意のprevious画像と常に存在する移動ownerを分ける。
capture失敗と非page bind fallbackでもownerを生成し、TargetReadyの描画消費はpreviousだけを
解放する。動画を含むlegacy pollの経路を維持する所有修正として両Astraが合意した。
全srcのproducer棚卸しで、`app/native_video.rs::toggle_still_window_mode` が同じvariantを
表示切替用に使う第3経路だと確認した。`PresentationSwitch` へ分離し、viewer継続とは別に
描画資源/timeoutを所有することを両Astraが追加承認した。viewport-enter描画は専用accessorへ接続し、
既存navigation ownerをtoggle/timeoutで上書き・破棄しない。native presentation API全体とregistryは維持する。
表示切替直後の退出、資源の描画/解放、移動待ち中のtoggle非干渉を自動回帰とportable実機で確認する。
役割移行は利用者が明示した今回の開発体制に限る。

**2026-09-07 別バージョン検索R3: パネル派生状態のviewer所有への移行
（2026-09-08実装・独立レビュー完了。検証結果は[修正記録](duplicate-detection-review-fixes-20260907.md)を参照）:**

利用者の明示した役割移行により、このタスクの双方レビューは親Astra/highと独立Astra/highが担当する。
Sol/xhighの実装前調査で、`fs_info_panel` はbundle-ownedだが `similar_panel` はApp-globalであると確認した。
類似パネルのorigin、last_ready、texture、要求、完了channelを同じ `ViewerContextBundle` へ移し、
capture/swap/restore/dropを揃えることを、両AstraがBA-7に対応する構造修正と判断した。
窓のgeometry、placement、viewport生成、時刻によるguardは変更しない。
タブも永続・全窓共通設定ではないruntime状態として同じownerへ含める。
park中の完了の帰属、別contextのdrop非干渉、既存contextテストを回帰対象とする。
この所有移行とサムネイル要求の21件の回帰、binのcheck、fmtが成功し、独立Astra/highが承認した。
全体gateとportable実機確認は後続で実施する。
この役割移行を他ブランチの作業へ一括適用するものではない。

**2026-09-08 静止画シーク popup と native browser-key の1クリック1操作:**

静止画の共有 fullscreen 下部バーに、既存 Settings の列表示 / 非表示と5段階高さを選ぶ
viewport-local egui popup を追加した。main / F12 は同じ `ViewerContextBundle` 描画と設定保存を通り、
popup open は egui memory が所有するため App / detached 専用 state は追加しない。入力 handler は
native pending を先に drain した後、現在 viewport の popup が開いている間だけ fullscreen shortcut を
配送せず、Escape・矢印・Enterをpopupへ残す。既存のtouch correlation済み論理clickをmenuの
open commandへ渡すため、mouse / touchのどちらも1回だけtoggleする。

native videoはpresenter WndProcが実 `VK_BROWSER_BACK/FORWARD` keydownをrouteへenqueueした時点で
同じmessageの既定処理を止め、同一WndProcへの合成 `WM_APPCOMMAND` 再配送を防ぐ。direct
`WM_APPCOMMAND`、KeyUp、他keyは維持する。XButton DOWN / UP / DBLCLKを処理済みとして統一し、
DBLCLKを2回目の物理押下としてrouteする変更は別のWin32契約hardeningである。いずれもdetached
predicate、viewport ID / recreate、runtime / host ownership、placement / focus、window lifecycleを
変更せず、新しいbool / Option、時間窓、debounce、retryを追加しない。親と独立レビューは、既存の
viewport input ownerとWndProc producer境界を揃える構造修正として合意した。

**2026-09-08 §4.2: 動画入力の段階別シークと raw wheel の所有（設計合意、実装進行中）:**

既存 native / egui / music / ring 入力は同じ小中大の設定値を使い、固定左右とタップは中を選ぶ。
タップの秒数を source 固有 metadata へ複製すると切替時に既定へ戻り得るため、段階の意図を
既存 source gate 経由で App へ運び、実行時の Settings から解決する。
通常 wheel は同一 batch 内の最終 pointer で所有が変わる問題を避け、各 event の処理先を
既存 input outcome 内で所有する。Command 化したものを egui / App へ二重投入せず、領域入力は
元位置の実 handler へ配送する。論理 UI pass を wheel 境界で分けても、GPU 描画は最終出力を
一回だけ送る。非 wheel の text / modal 保護と source epoch の判定、既存 egui 平滑処理は保つ。
通常 wheel の Navigate / Volume も App の現在設定で一度解決し、Navigate の既存 epoch 不一致許容を
保つ一方、Volume は古い source を拒否する。設定の任意 metadata への複製は不要とする。

親 Astra と独立 Astra は、入力の配送・消費境界を揃える構造的修正と合意した。
detached 専用 state、猶予時間、追加の描画ループ、入力の一時禁止は導入しない。
host / binding / placement の所有は変更せず、実装担当が実 handler の mixed-batch 回帰で確認する。
詳細は [実装計画](v3.7.0-input-and-still-seek-plan.md)。実アプリ操作は別途明示了承後。

**2026-09-08 §1.225 (当時の §1.200): 詳細表示と静止画シークの保持所有・段階別高さ（設計合意、実装進行中）:**

利用者指定の今回の体制は親 Astra 設計・独立 Astra レビュー・Sol 実装であり、旧担当指定との
移行範囲は [v3.7.0 作業台帳](v3.7.0-priority-work.md) のとおり。構造制約は維持する。
親と独立レビューは、ROOT の詳細 hover 終了が still seek の keep/request を消す根因を照合した。
既存 grid / navigation target / details hover / still seek / 表示中の本ブックマークの owner から保持を合成し、最後の owner
離脱時だけ取消・退去させる。新しい detached pending や focus・時間猶予・一括 reset は追加しない。
still seek の worker 公開は限定 exact set のままとし、他 context の所有集合を変更しない。
本ブックマークは現在の loaded membership と container / PageIdentity を既存 keep 候補に照合し、
新しい全件走査や cache owner を増やさずに保持する。worker の bounded range も同じ union へ合流する。

高さ設定は still 専用の5段階として動画から分け、実 viewport に収まる共通 geometry を
描画・hit・画像予約・パネル・touch が共有する。detached に ROOT の最小窓サイズを仮定せず、
窓の新しい最小サイズ制限を加えない。ドラッグ幅は既存 gesture の押下座標と共に保持する。
極小領域のbar / stripを最低高の条件で消さず、ボタン・鍵・余白も同じ矩形へfitする。
共有 `draw_icons.rs` はrect版のbuttonを加え、既存32pt APIをwrapperとして残す。
stillだけがfitted rectを渡し、描画clip・hit・touch correlationを一致させる（親/独立Astraで追加境界を確認済み）。
これらは所有と寸法の正本を揃える構造的修正と合意した。host / binding / placement / window
lifecycle は変更しない。詳細と回帰要件は [実装計画](v3.7.0-input-and-still-seek-plan.md)。
実アプリ検証は明示了承後のリリース前の枠に残す。

**2026-09-10 §1.197 S3b: native上部ボタンの実描画観測（hover-only実装済み・live確認済み）:**

利用者指定の親Astraと独立Astraで、既存render ownerに属する診断観測として合意した。
Solは実装前に入口と前提を再確認する。対象は上部hover入口と実際の
`native_top_panorama` Responseだけで、通常の入力・表示・初期化順は維持する。
影響先は`video/mod.rs`のsource/host取引、`render_core.rs`の全render入口、
`overlay_draw.rs`の実Response生成、`native_ui_smoke.rs`の既存catalogである。

ctor前の不変な実owner stampとoverlay所有のArc markerを描画結果へ結び付ける。
catalog・準備済みtargetはWeakだけを持ち、commit後に同じowner・marker・対象状態を照合する。
旧sourceのframeを新epochへ付け替えない。初期化後のbindだけではpaused/clean状態で
観測待ちが残るため、実bootstrapを捕捉する。診断だけのrepaintは追加しない。
ボタンは位置に加えて明示enabled引数・実click sense・通常のmodal/dim等を確認する。
この観測はmetadataの新規生成やApp処理完了を保証せず、それらのreceiptとは分ける。
詳細は[自動化設計](ui-smoke-automation-plan.md)の「上部ボタンの観測契約」を参照。
実装は`test-script` feature内に限定した。Canvas/TopHoverActivation/NamedControlのpoint契約、
final logical passからpresent成功後のcommit、ctor bootstrapと両resize/event/tickの共通inventory、
source advance前の失効、overlay試行ごとのArc/Weak markerを接続した。実Responseは`ui.interact`
直後の明示enabled/sense/rect/interact rect/layer/clipとclassification/pose/zoom有無を保持する。
hover準備はResponse観測のないhidden基線に限定し、visible-disabledを除外する。receipt完了では
同じowner/source/hostと36pt activation areaを保った実present後のResponse出現だけを許し、
送信前の版完全一致とtagged final passでの版進行を必須にして、後続tickの出現を成功に数えない。
Canvasのgeometry/version照合を上部chrome inventory版から分離した。touch初回helpとnormalize scanningを
含む前面blocker中はnamed targetを公開しない。
`NativeTopPanoramaHover`は上端36ptへ実MouseMoveを1件送り、pump/renderのexact receipt後に
同owner/source/hostのenabled Responseを待つ。診断repaint、click/wheel/key/pan送信は追加しない。
2026-09-10 10:18の明示了承済みportable実機確認で、このhover-only scenarioはPASSした。
実行条件・証跡は[自動化設計の検証記録](ui-smoke-automation-plan.md#検証記録)を参照。
症状修正やzoom/button/panの実機成功の代用にはしない。

**2026-09-10 §1.197 S3b: native上部ボタンclickのexact receipt（実装・非対話検証、live未実施）:**

hoverで観測した同じ`native_top_panorama` Responseのcontrol centerへ、外部ownerが一回のLeft
Down/Upを送る。既存DetachedViewerChild/PresenterOnly、source epoch、placement generation、
host/backend/overlay owner、named tokenをprepareからWndProc、pump/render、実Responseのcommand
index、既存`TogglePanorama` event、通常App handlerまで保持する。通常variant・分類・handler・
dispatch→Set/ReleaseCapture順は変更しない。非360動画のhandler前後が`panorama=false,
zoom=None`から`panorama=false, zoom=Some(1.0)`になった場合だけApp効果を認める。

runner内の専用helper threadはcurrent SIDのlocal-only named pipeと一実行sessionでAppを認証し、
Down挿入直後からUp cleanupを単独所有する。runnerはfinallyでhelperをjoinし、releaseが
`ConfirmedReleased`またはDown前の`NoOwnedDown`と確認できた場合だけexact portable Appの終了を
許可する。`StillRunning`、`Unknown`、`ConfirmedOutstanding`ではkillしない。App timeout・非0・
script/prepare失敗はhelper結果で上書きしない。通常profileは対象外で、実SendInputによるliveは
具体的な対話検証了承まで未実施とする。wheel/panは後続checkpointに残す。

**2026-09-08 §1.197 S3b: native zoom wheelの消費所有（実装前の構造合意）:**

利用者指定の親Astra設計・Sol前提検証・独立Astraレビューで、同じwheelをsemanticな
`VideoZoomWheel`と元のraw `MouseWheel`の両方としてAppへ渡す分類漏れを確認した。
既存のcommand消費判定を純関数へ集約し、当該variantを加える案に合意する。
overlayを無効にする、入力を遅らせる、App側で回数を補正する症状パッチではない。

影響先はnative overlayのcommand/raw振り分け。1回のpush→render batch内では
video zoom/audio modeが一定で、canvas wheelにはsemantic command、strip/panel/modalには
既存egui/local処理先がある。正当な処理先がApp rawだけになる兄弟wheelは見つからず、
pending egui入力は維持する。Panorama/項目移動/tile/strip-rangeの既存消費分類も保持する。
§1.199の混在batchで最終pointer位置が先行egui wheelに影響する問題は、この修正では未解決。

production helper→raw非転送と、実Appのcurrent source epochにおける1.0→1.2/stale不変を
分けて回帰検証する。epoch 0を無効とは扱わない。実compile・portable実入力・通常確認用buildは
これからで、Windows nativeのproduction変更は利用者の実機確認前にcommitしない。

**2026-09-08 §1.197 S2: 診断pointerのexact owner配送（実装前の構造合意）:**

今回の利用者指定による担当移行の下で、親Astraの設計・Solの実装前提検証・独立Astraの
source-copy再レビューを実施し、現設計は症状パッチではないと確認した。
実compile・回帰・portable liveはこの合意後の工程であり、完了を意味しない。

対象は明示選択したactive detachedの静止画strip/track。既存synthetic timelineを唯一の
transaction ownerとし、exact window/context/backend incarnation/items generationへ配送する。
共通input hookのpointerは一度だけ渡し、Legacy key replayは維持する。ROOT preparationと
child RawInputのframe/timeを同一視せず、実child配送・show-local handler・最終passのtailを結ぶ。
通常のmount/activation、viewport生成・配置・描画入口を変更して検査を通す方法は採らない。

通常Close/F12や未使用pointerのsibling showを診断失敗にしない。取消後の古いtransportに
後続窓を失敗させる権限はなく、残るcleanup義務は元のtyped transactionだけが所有する。
terminal failureはUiRuntimeで環境失敗を確定してからexact ackでidleへ移し、同frameの
Successが勝たないよう実接続の回帰を行う。Downは実page/item/mode/lock/Response/pppを照合し、
Move/Upは正当なpage・strip row変化を許してpress座標基準と実coordinate frameを保持する。

共有機構の影響先は`key_input`の診断入力、`test_script`の終了処理、fullscreenの共通strip/track
handlerとactive detached show境界。新しい観測・操作は診断feature内に限定し、普通の入力・
兄弟contextのcache/queue/worker・既存keymapを保持する。実装と検証の正本は
[ui-smoke-automation-plan.md](ui-smoke-automation-plan.md) S2と
[v3.7.0-priority-work.md](v3.7.0-priority-work.md)。

**2026-09-07 §1.197 S3a: 実MouseMoveのnative経路観測（実装前の構造合意）:**

親Astra・調査Sol・独立Astraが [ui-smoke-automation-plan.md](ui-smoke-automation-plan.md) の
S3a条件を確認した。利用者が選択した実OS入力を、通常のDetachedViewerChild/PresenterOnlyで
試す。`test-script`限定で実WndProcのtoken・HWNDを既存event envelopeに保持し、pumpの
active epoch/cursor reducer後、renderの正常handler/routing/raw-forward判定後を観測する。
通常coalesce・polling・capture・topology・source切替順を変更せず、診断だけlosslessにしない。

native側はoutput/host leaseのpublisher寿命、実render source/placement/geometryを正本として
既存source Atomicを切替途中の検出にだけ用いる。遅い旧publishや曖昧候補を拒否する。
UI threadへ重い処理/待機を追加せず、SendInput・path検証・receipt待ちはscript workerで行う。
Appとの共通接続は既存選択context/hostの再検証へ限定し、App stateやactivation busを増やさない。
最初は異なる2点へのmoveだけを実portableで確認し、zoom/他surface/GPU確認を完了とはしない。
共通native envelopeの影響先はpump/render全consumerだが、通常eventは同じ処理を保つ。
metadata保持・世代/geometry不一致・publisher退去・render error・欠落を回帰/独立レビューする。

S3a接続の追加合意: callback-local witnessをworkerから読む案はTLS制約で不成立。
process-unique token/viewport/HWNDのread-only照合を追加し、registry掃除・Windowのstrong保持を
workerへ移さない。同じallocationで論理ownerが変わる際のsnapshot遅延は既存UiCommand上の
fresh validationで検査する。App由来一覧のpublish直後・command drain時にexact ownerを
照合してreplyを返し、UI側の待機や新しいactivation/pending fieldは追加しない。
準備前・receipt後とnative target再照合を一つの期限に揃える設計を親/独立AstraとSolが確認した。

**2026-09-07 §1.197 S1b: 明示した窓への診断action配送（実装前の構造合意）:**

親Astra・調査Sol・独立Astraが [ui-smoke-automation-plan.md](ui-smoke-automation-plan.md) の
S1b境界を確認した。未選択のLegacyImplicitは既存動作を保ち、新しいTargeted requestだけ
S1aのexact ownerへ固定する。5つのKeymap consumerへ既存ctxを渡し、実handler scopeの
owner・完了を観測する。通常のKeyboardOwner判定やfocus/permit guardは変更しない。
ROOT frame基準のLegacy expiryとTargetedの対象pass完了を型で分離する。

passive activationは既存managerへ長寿命のtest intentを足さず、typed request内で待つ。
Closingを含む全既存intentがなくなった同じUI処理内で、exact claim再検証→既存queue→
既存commit→actual owner照合を行う。通常intentの順序・選択規則を変えず、失敗で再queueしない。
managerの追加は全intent有無のread-only観測に限り、独自mount/session・viewport生成・
host lifetime・placement変更は加えない。cancel/staleは要求のackを一度だけ終了させる。
共通Keymapの影響先は全action consumerだが、新分岐はtest-scriptのTargetedに限定し、
兄弟非消費・既存Legacy互換・close/transfer・activation競合・pass expiryを回帰で固定する。
実装前提が違えばSolが根拠付きで親へ戻し、実装後も独立Astraレビューを行う。

S1b追加レビューで、旧host claim生存中にも実backendのhostが再生成されるためclaimだけでは
callbackを認証できないと判明した。親Astra・独立Astraはvendor eframeのwgpu 2入口に
診断feature限定の実Window witnessを置く設計に合意。RawInputと同じArcのWeak identityと
非再利用tokenで通常resizeとWindow再生成を区別し、nested callback scopeを復元する。
Appのhost registryや生成規則を直す症状パッチではなく、診断証拠を実ownerへ結び付ける変更。
影響先・token寿命・snapshot/consumer/paintへの統合はui-smoke計画書のS1b追加節に記録した。
下のS1a合意にある「host claimのみ」の観測はこの追加検証で補強する。通常host lifetimeの
ownerは引き続きmanagerであり、診断tokenからrecreate・placement同期を起こさない。

**2026-09-07 §1.197 S1a: 診断feature内のwindow観測とpaint証跡（実装前の構造合意）:**

利用者の明示指示による担当移行は [v3.7.0-priority-work.md](v3.7.0-priority-work.md) を参照。
親Astraの設計判断・Solの前提検証・独立Astraの再レビューが、以下を症状パッチではなく
既存ownerを観測する構造として合意した。通常のdetached predicate・mount/session・
描画選択・host lifecycleを変更せず、`test-script` feature内の証跡を追加する。

- registryのread-only ContextRefで窓/context/items generation/pageを列挙する。観測で
  mountやworker drainを起こさない。Mounted↔AtRestは保存場所の移動でありidentityに含めない。
- host lifetimeは既存`DetachedWindowManager`の`DetachedHostClaim`/incarnationを使い、
  独自のepochやViewportIdだけの生存判定を追加しない。
  ROOTは別のtyped ownerとし、`viewer_context_main()`・ROOT viewport・既存`main_hwnd`を使う。
  detached用のwindow ID/host incarnationをROOTへ捏造せず、別fullscreen viewportとも区別する。
- activeの`CurrentItem`実texture描画だけを現在ページの証拠とし、Captured holdoverを除外。
  passiveはtexture選択時にcontent/source TextureId/thumbnail由来を同時記録し、
  Snapshot→DeferredView→実行時`shared.view()`の同じpayloadへ保持する。
- 登録時ownerと実行時最新viewを別々に結合しない。後からcache readyを見て凍結thumbnailを
  fullと推定しない。source TextureIdはLanczos化後も保持される既存resource APIと照合する。
- 実装時の統合先は共通`FullscreenPaintResource`の診断feature限定メタデータとする。
  `gpu_lanczos.rs`のDirect/Resampleable/Lanczos変換で画像と証拠を一体で保持し、
  Snapshot/Viewへ重複ownerを作らない。通常featureの型・描画選択・cache keyを変更せず、
  証拠の有無を表示制御には使わない。この共通境界の追加は親が確認し、最終レビューに含める。
- close/recreate・context退去・page/gen変更をexact identityで拒否し、旧callbackが後着しても
  現ownerの有効証拠を上書きしない。full/processedのpaint-command発行と、実解像度・
  USER32配送・GPU scanoutの保証は区別する。

窓snapshotの無副作用、sourceとproofの一体性、全identityのstale拒否、旧callback後着、
thumbnail/full区別を検証する。操作対象の固定・activation・Keymap接続は次のS1bで別に
レビューする。実装・実行結果は [ui-smoke-automation-plan.md](ui-smoke-automation-plan.md) と
作業台帳へ追記する。この合意だけで実機確認済みとは扱わない。

**2026-09-07 PDF 初回 open の binding 衝突: 窓 ID の正本を registry へ一本化
（ClaudeCode の依頼が指定する構造修正として実施。Codex は §2 を読み、production 経路の
修正前再現で BA-7 と確認。実装後の ClaudeCode 検収・実機確認は未実施）:**

**確認した原因**: `start_active_detached_book_context_with_start` が予約した窓 1 を App field にも
保存した後、`load_pdf_as_folder → try_apply_pdf_meta_cache → start_loading_items_inner →
close_fullscreen → close_fullscreen_now → prepare_viewer_presentation_close` が走る。
計測で `field=Some(1), residence=Building, session=None` を確認した。session は I8 に従い commit 後に
始めるため、この表示終了処理は field を `None` にする。予約は消えず commit で窓 1 の binding が
公開される。mount 後の `ensure` 到達値は `field=None, binding=Some(1), grid_intent=true,
last=Some(1)`。旧 resolver は binding を見ずに窓 2 を割り当て、実機と同じ
`ContextOwnedBy(1)` で落ちた。提示された 6 箇所だけでなく、本体には `None` 代入が計 9 箇所あり、
今回の直接の書き手は元 `app.rs:53756` だった。調査ログは
`target/detached-binding-investigation/red.log` に保存（非配布のローカル検証成果物）。

**触った範囲**: `App.detached_viewer_window_id` と `ViewerSession.detached_window_id` を撤去し、
bundle の交換・分割対象からも削除。`ContextTable::projected_window` と App の
`detached_viewer_window_id()` accessor は、
Mounted なら双方向 binding、Building なら既存の非公開 `pending_bind` から導出する。
`ensure_detached_viewer_window_id` は未所有の context だけに割り当て、同じ registry で即座に
bind / reserve する。旧 stale guard と `last_active_detached_window_id` による再利用補正は撤去した。
`last_active_detached_window_id` は active 選択・終了処理の履歴として残るが、窓の割当権限を持たない。
App・fullscreen・view trim・startup の参照先も accessor に変更。session からの窓 ID 読み取り API を
削り、唯一の at-rest consumer は既知の context ID から registry を読む。監査の API 表もこの削除と
導出 accessor に合わせる。frozen snapshot の再採用は既存の bind 関数を明示的に通し、active session
の終了は session と所有 binding が読める間に viewport runtime を終了し、その後に session、
main の binding を解放する（at-rest の binding は context retire まで保持）。

**判断理由**: 表示終了や payload 交換に窓の所有権を書き換える権限があったことが BA-7 の違反。
clear 点へ条件を足すのではなく、書き換え可能な第 2 の所有者そのものを削除する。同じ context の
reload・close・mount では binding が正本のままで、所有の移動・解放は既存の bind / unbind / fork /
retire transaction に限定する。新しい bool / Option、guard、retry、delay、repaint は追加しない。
Building の予約を公開する時点は変更せず I8 を維持し、独立窓・linked still・ParkedLive の機能を保つ。
この構造判断は依頼者 ClaudeCode が指定した方向と一致する。完成 diff の検収を済んだとは扱わない。

**旧版の判定**: `git show v3.5.0:...`（tag の commit は `4f394aaaa`）で、予約からキャッシュ適用・
表示終了・commit・mount・列挙
完了・deferred open までを照合した。この事故は **v3.5.0 のコードでも成立する**。特に
`try_apply_pdf_meta_cache`、`poll_pdf_enumerate`、deferred open、book build の処理は同一で、
`start_loading_items_inner` の差分はここでの close 条件を変えていない。キャッシュ適用時の
field 消失は列挙完了を待つ前に確定する。さらに旧版も load 時に `from_explicit_open=true` を保存し、
deferred open が `fs_open_intent_from_grid=true` を再設定するため、旧 resolver の履歴 ID 再利用には
入らない。同一 frame への前倒しは成立条件ではない。v3.5.0 バイナリの実機再現や版ごとの
発生頻度の比較は未実施で、v3.6.0 の最適化によって発生頻度が増えたかは未判定。

**回帰確認**: book 開始直後の窓 ID 解決と、PDF load → worker 応答 channel → 本番 poll →
open_fullscreen の 2 本を実装変更前に実行し、それぞれ `2 != 1` と実機と同じ panic で失敗した。
外部 worker の応答だけをテストで供給し、build / commit / mount、placeholder、deferred request、
poll handler は本番処理を通す。追加で ZIP、走査済み通常フォルダの build 内 open、build abort、
terminal・mode close・legacy still park・live media fork / park・main と sibling の所有境界を検証する。
既存テストの保存 field への直接代入は registry の予約 / binding または明示的な active 選択へ移し、
同じ窓を main と at-rest context が同時所有する fixture を許さない。
追加した 10 ケースを修正前ソースでも対照実行した（元の field を読むための構文差分だけを吸収し、
実行後は修正済み source をバイト単位で復元）。7 件が失敗、3 件が元から成功した。修正後は 10 件
すべて成功。失敗しなかった比較対照を「修正前に落ちた」とは扱わない。

| 検証ケース（`src/app/tests/detached_binding_identity.rs`） | 修正前 | 検証する境界 |
| --- | --- | --- |
| `book_start_resolves_published_window` | 失敗 `2 != 1` | warm PDF の book build / commit / mount 直後の ID 決定 |
| `pdf_load_poll_open_uses_published_window` | 失敗 `ContextOwnedBy(1)` | PDF placeholder → 本番列挙 poll → deferred open → fullscreen |
| `scanned_folder_opens_inside_build_with_reserved_window` | 失敗 `2 != 1` | 通常フォルダの build 内 open と非公開予約 |
| `build_close_abort_and_mount_do_not_copy_window_ownership` | 失敗 `1 != 81` | 表示終了で build 予約を消さない、I8、abort、往復 mount / retire |
| `terminal_retirement_then_release_uses_binding` | 失敗 `None != Some(31)` | 元 2400 の runtime retire と binding 解放の別の寿命 |
| `mounted_live_media_park_transfers_binding` | 失敗 `2 != 1` | 元 43147 の fork / park 後の mount。元 39420 の passive 衝突 guard も binding を誤棄却する |
| `at_rest_live_media_park_preserves_sibling_binding` | 失敗 `2 != 1` | 元 43276 の park が、元に戻した main context の所有窓を消していた経路 |
| `zip_load_poll_open_uses_published_window` | 成功（比較対照） | ZIP の本番 load / 列挙 poll / fullscreen |
| `mode_close_releases_all_contexts` | 成功（比較対照） | 元 39843 の mode 終了後の binding 整合 |
| `legacy_still_park_releases_only_main_binding` | 成功（比較対照） | 元 41664 の frozen snapshot への handoff と main binding 解放 |

上表のテスト名には共通 prefix `detached_binding_identity_` が付く。元 43502 の promote と元 45336 の
non-detached open についても既存の media promotion / main open / sibling session テストを維持する。
既存 `at_rest_session_finish_precedes_later_context_retire` に、main が別の窓を所有する条件と
viewport 出力の終了を追加した。session の `take` が runtime 終了に先行すると、閉じる窓の所有者を
判別できず `fs_viewport_shown` が残ることを失敗で確認し、上記の解放順序へ揃えた。
この追加点検の失敗ログは `target/detached-binding-investigation/terminal-order-red.log`。
**最終検証**: `cargo check -p mimageviewer --bin mimageviewer-core` 成功、lib の `detached` 251 件、
`viewer_context` 52 件、追加で強化した終了順序テスト 1 件成功。絞り込みなしの
`cargo test -p mimageviewer --lib` は 7,493 件成功・失敗 0・ignored 34。
`cargo test --test ui_snapshot` は 45 件成功、`cargo run --locked -p viewer_context_audit` 成功。
`scripts/test-full.ps1` は workspace・統合テスト・vendor の両ゲートまで PASS。
引数なし `cargo fmt` 実施後の `cargo fmt --check` 成功、UI glyph 検査は危険文字 0。
全チェック後に `scripts/build-dev.ps1` 成功。通常 feature の core / remote を
`target/dev-runtime` に生成した（portable feature 無効）。agent による起動は行っていない。
実機ではキャッシュ済み PDF の初回 open、2 冊目、窓切替・終了・再 open、ZIP / 通常フォルダ、
live media の park / 復帰を確認する。完成 diff の ClaudeCode 検収と実機確認は未実施。
作業中に別セッションで加わった `7083da664` は文書と panic 棚卸し script のみで、本体 source の
差分はない。追加の棚卸しも `-AckFile` / `-LogDir` を明示して成功した。引数省略ではこの実行環境の
PowerShell が既定値内の `$PSScriptRoot` を空文字として扱い、`Join-Path` で失敗したためで、
script と disposition 表は変更していない（今回の PDF panic は既に `filed` として登録済み）。

**2026-09-07 v3.6.0 レビュー G1: 通常動画ズームを既存 viewer context 所有境界へ接続した
（本 brief の指定する構造修正として実施。Codex は着手前に §2 を読み、静止画シークと同型の
bundle 欠落を埋める BA-7 修正と判断。実装後の ClaudeCode 検収・実機確認は未実施）:**

**触った範囲**: [src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の
`ViewerContextBundle` に `video_zoom_state: Option<VideoZoomState>` を追加。`None` 初期化、完全
destructure、既存 mount / swap、main grid を残す分割の move 対象へ載せた。項目変更と close は
mount 中の context の state だけを reset し、別 context の値は bundle に残る。
[src/app.rs](../src/app.rs) の同名 field は mount 中の投影であり、独立した global owner ではない。

**判断理由**: 通常動画の倍率・中心は項目固有なのに、定期更新が各 context を一時 mount して
`poll_video` / presenter 同期を行う境界の外にあった。新しい窓種別 guard、detached 述語、待ち時間、
repaint、bool を足さず、既に fullscreen item / player / panorama state を交換している単一の owner へ
載せる。state と presenter command は値 snapshot であり `Arc` projection を持たないため、分割した
context 同士も同じ可変 projection を共有しない。A/B の往復 mount、片方の項目 reset / close、元
context の復元、分割後の値独立を production registry の回帰テストで固定する。

**2026-09-06〜07 v3.6.0 レビュー F1 / F2: 静止画シークの要求とジェスチャを既存 context
所有境界へ接続した（本 brief の指定する構造修正として実施。Codex は着手前に §2 を読み、
隣接する交換対象からの欠落を埋める BA-7 修正と判断。実装後の ClaudeCode 検収・実機確認は未実施）:**

**触った範囲**: [src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の
`ViewerContextBundle` に `fs_seek_gesture: StillSeekGesture` を追加。Idle 初期化、完全 destructure、
既存 mount / swap、main grid を残す分割の move 対象へ載せた。pause は進行中の Track / Strip
だけを中断し、StripCommitted は保持する。close は既存の mounted teardown、retire / build abort
は bundle の寿命で完結する。App の field は mount 中の投影であり、独立した global owner ではない。

F1 は [src/app.rs](../src/app.rs) の通常ページ着地から exact 要求の全消しを撤去し、
App / bundle の items 世代変更時に集合と worker projection を失効させる。既存の overlay 置換、
idx 無効化、fullscreen 終了時の clear は維持する。分割で projection の Arc を共有していた点も、
同じ値を独立 RwLock へ複製する形へ直した。[src/thumb_loader.rs](../src/thumb_loader.rs) の
共通 checkpoint は worker の pop 後・I/O 後・PDF レンダ前で同じ実要求と共有集合を読む。

**判断理由**: ページ着地と overlay の二重終了、および context 間で 1 個のジェスチャ / 可変集合を
共有する所有境界の欠落を取り除く。別窓判定、identity guard、待ち時間、repaint、bool は追加しない。
detached 述語、viewport lifecycle、window binding、placement、session 遷移は変更していない。
要求寿命は単ページ / 見開き・縦 / 横連結で同一とし、確定中心は各 context の復帰時に復元する。

**回帰確認**: 修正前に通常 overlay → キュー要求 → 実着地で exact set が空になること、items 世代 /
コンテナ差し替えで集合が残ること、fork した窓の要求置換が main の共有集合を上書きすること、
新 context への中心漏れ・pause 中断漏れ・分割時のジェスチャ移動漏れを確認した。
連結読みは修正前から通る比較対照。A/B の同位置・異位置、往復 mount、片方の close と他方の復元を
production registry で検証する。F3〜F8 および動画側シークストリップは対象外。

自動検証は core の `cargo check`、`still_seek` 42 件、`viewer_context` 47 件、絞り込みなしの
lib（7,444 件成功・既定 ignore 32 件）、UI snapshot 45 件、`cargo fmt --check`、
`scripts/test-full.ps1`（workspace / egui-wgpu / eframe）すべて成功。

**2026-09-05 バックログ §1.184 で、お気に入り別表示状態の現在地 owner を
`ViewerContextBundle` に載せた (本依頼の決定事項として ClaudeCode 側から「既存の所有境界に
載せ、detached 述語を足さない」構造が指定され、Codex も §2 の症状パッチではないと判定):**

**触った範囲**: [src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の
`ViewerContextBundle` に `FavoriteViewContextState` を追加し、既存 `swap_viewer_context_bundle`
の前で旧 context の差分を確定して共通値へ戻し、既存 field swap 後に新 context の保存値を
適用する。[src/app.rs](../src/app.rs) の表示状態 map / DB debounce は App-global、現在地の
最近祖先 UUID だけが context owner である。detached 述語、viewport lifecycle、window binding、
placement、session 遷移、snapshot DTO は変更していない。

**判断理由**: `Settings` の 232 箇所の直接読みを維持するため、その対象 field は現在マウント中
context の有効値になる。一方、共通値は非永続 overlay に退避し、context swap で旧値を外してから
新値を載せる必要がある。新しい窓種別判定や sibling guard を足すのではなく、既に全 per-context
状態を交換している単一 ownership 境界へ 1 個の型付き owner を追加した。A/B の context を交換し、
各 UUID の変更と共通値が相互に上書きされない回帰テストを追加した。

**2026-09-05 バックログ §1.183 で、既存の fullscreen viewport 段別計装へ
UI thread の実行サイクル数を追加した (本依頼で ClaudeCode が計装のみ・既存境界維持を指定し、
Codex も症状パッチではない read-only 診断追加と判定):**

**触った範囲**: [src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の
`FsRenderPerfRecorder` と既存 navigation / open / page-decision / passthrough span、
[src/app.rs](../src/app.rs) の `UpdatePerfRecorder` と
`PassthroughRenditionPerfRecorder`。既存の各 wall-clock 境界で
`App::thread_cycles_now()` を併記し、`ui.update_breakdown` /
`ui.fs_render_breakdown` に `*_cycles`、`total_cycles`、`unaccounted_cycles` を出す。
detached 述語、viewport ID / lifecycle / registry、runtime / host ownership、geometry /
placement / focus、描画 source と処理順は変更していない。

**判断理由**: 遅い frame ほど cycles/ms が低い実測から、UI thread が待っている段を
特定するための計装だけを追加した。新しい guard / delay / retry / repaint / fallback /
状態 field は無く、perf 無効時は wall clock と cycle counter の双方を読まない。
したがって detached の症状を隠す変更ではなく、§2 に適合する診断追加である。

**2026-09-04 バックログ §1.183 で、nav / 静止画 / seek の導出キャッシュを viewer context
単位の owner へ集約した (本依頼で ClaudeCode が単一 owner と context ごとの所有を指定し、
Codex も症状パッチではなく構造的修正と判定):**

**触った範囲**: [src/ui_fullscreen.rs](../src/ui_fullscreen.rs) に
`ViewerNavigationCaches` を置き、[src/app.rs](../src/app.rs) の別々だった nav / seek field と
新しい静止画一覧 cache を 1 field へまとめた。
[src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) は、その owner を既存の
`ViewerContextBundle` の mount / swap / detached physical fork に載せた。
detached 述語、viewport lifecycle、window binding、placement、session 遷移には触れていない。

**判断理由**: nav cache のヒット時 `Vec` 複製と、静止画一覧の毎回再構築を止める性能修正。
3 field を同じ場所で消す約束にはせず、単一 `invalidate` と items 世代 / 連結方式の
source key で同時失効させる。cache owner 自体が bundle 所有なので、同じ generation 番号でも
main の一覧を detached が参照しない。context 切替で別 owner が構築され、元 context へ戻ると
その context の cache だけが残ることを回帰テストで固定した。

**2026-09-04 バックログ §1.174 (書庫の高速ページ送りが詰まる) で、フルスクリーンの
ページ読み込みにプロセス共通の受付上限を入れた (正本:
[archive-page-load-scheduler-plan.md](archive-page-load-scheduler-plan.md)。実装 = Codex、
検収 = ClaudeCode。双方が「症状パッチではなく構造的修正である」ことに合意済み):**

**触った範囲**: [src/fs_page_load_scheduler.rs](../src/fs_page_load_scheduler.rs) を新設。
[src/app.rs](../src/app.rs) の `FsPendingValue` が生の `Arc<AtomicBool>` の代わりに
`FsPageLoadTicket` を持ち、`start_fs_load_with_purpose` と PDF 再レンダの worker が
permit を取ってから読み出す。[src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs)
は既存の `fs_pending` 破棄フック (`cancel_fs_pending_value`) をチケット取消へ繋いだだけ。
[src/ui_fullscreen.rs](../src/ui_fullscreen.rs) は順送りと直接シークの契約型を渡す経路のみ。
**detached 述語、viewport lifecycle、window binding、placement、session 遷移には触れていない。**
App に detached 用の新しい `bool` / `Option` は足していない (憲法 3)。

**判断理由**: 先読み窓は 17 件のつもりで cancel も出していたが、cancel の確認がデコード後に
しかないため、**実際に走っている数は最大 51 件 (3 倍)** になっていた。件数の上限が意味を
持つのは「取消済みでも worker が実際に終わるまで枠を占有する」ときだけなので、
repaint・遅延・再試行・固定待ち時間ではなく、**I/O とデコードの手前の受付境界**に上限を
置いた。時間窓は使っていない (憲法 5)。

**bundle と App-global の境界 (BA-7)**: 予算は機械に 1 つしかない資源 (CPU / I/O /
展開メモリ) なので App-global に 1 インスタンス。要求の所有は従来どおり各 context の
`fs_pending` に残し、**チケットを `FsPendingValue` の RAII に載せた**ので、context の
retire / close / 世代切り替えは既存経路を通るだけで取消になる。撤収経路を増やしていない。
片方の context の cancel が別窓の有効な要求を消さないことをテストで固定した。

**検収で 1 件差し戻した**: `acquire_cancellable` が Waiting → Running の遷移で
`notify_all` を呼んでおらず、**一度 park した待機者が、枠が空いていても次の permit 返却まで
起きない**状態だった (実効同時数が 1 に潰れる)。Codex 側で緑だった予算テストも、こちらでは
同時にタイムアウトしており、タイミング依存で通っていただけと分かった。遷移直後の
`notify_all` を足し、park 済みの待機者が起きることを固定する回帰テスト
(`parked_waiter_wakes_when_the_head_starts_running`) を追加した。

**撤去を試して差し戻した (2026-09-04)**: `update_prefetch_window` の「現在ページがロード中なら
他の pending を全部キャンセルする」規則は、上限制御と同じ目的を二重に果たしている。1 回目の
実機計測 (取消中が常時 5/6 枠、6 枠すべてが取消中になった 16 回で表示中ページが最大 201ms 待ち)
から旧規則を原因と判断して撤去したが、**2 回目の計測で因果が逆と分かった** — 旧規則は
「permit を取った先読みが 700ms 前後の中断不能な読み出しに commit すること」を、その手前
(まだ待機中) で防いでいた。撤去すると取消中は 6/6 枠、`running` の中央値は 0、ページ完成は
p50 148ms → 396ms へ悪化したため差し戻した。**中断不能区間を短くするのが先** (S2 = 書庫目次の
再利用)。範囲外の先読みを止めることを固定するテストは新規に残した。この一件で
`update_prefetch_window` の cancel 述語に触れたが、detached 述語 / viewport 経路には触れていない。

**2026-09-03 v3.5.0 レビュー U01 で、補正 Undo の復元先解決を Undo / Redo 1 回あたり
1 パスへまとめた (Codex が findings.md round7 で「復元側で同じ一覧をページごとに走査しない
構造にする」と修正境界を指定し、ClaudeCode が実装。T01 の識別子方針は維持したまま、
解決の回数だけを直す性能修正で、§2 の禁止事項には該当しない):**

**触った範囲**: [src/app.rs](../src/app.rs) の `PageAdjustmentTarget.idx_hint` を
`Option<usize>` から 3 値の `PageIndexHint` (`Unresolved` / `At` / `Absent`) に変え、
`page_adjustment_indices` を 3 分岐にした。`set_page_params_for_target` /
`clear_page_params_for_target` の末尾の `record_content_identity_for_idx` は、hint ではなく
**実際に書いた index** を使う。[src/undo_ops.rs](../src/undo_ops.rs) に
`resolve_restore_scopes` を新設し、`apply_meta_undo` / `apply_meta_redo` が適用前に 1 回だけ
呼ぶ。[src/remote_ipc/ui.rs](../src/remote_ipc/ui.rs) は構築時の値だけ。detached の
viewport lifecycle、window binding、session 遷移、snapshot DTO には触れていない。

**判断理由**: T01 で復元先を識別子にしたとき、`idx_hint` を落として毎回一覧から探すように
した。`Option<usize>` の `None` が「まだ調べていない」と「調べたが居ない」の両方を意味して
いたため、居ないページを触るたびに一覧を最後まで走査して全項目のキー文字列を作り直し、
一括補正の Undo が対象件数 × 一覧件数になっていた (1 万件の一覧・5,000 ページで検索だけ
約 14 秒)。2 つの意味を型で分け、Undo 1 回につき一覧を 1 回だけ走査して各ページの居場所を
決める。index へ戻したわけではなく、正本は識別子のまま。**前に解決した居場所は使わない** —
Undo と Redo の間に並べ替えや窓の切り替えが入り得るので、適用のたびに引き直す。

**残っている穴**: 同じキーが複数の番号に居る一覧では `Unresolved` のまま残し、従来どおり
走査へ回す。1 つの番号では全部の書き込み先を表せないため。通常の一覧では起きない。

**2026-09-03 v3.5.0 レビュー T01 / T02 で、補正 Undo の復元先をページの識別子にし、
リング HUD の後始末を開いた窓へ戻した (Codex が findings.md round6 で
「復元先の page identity を確定まで保ち、Undo / Redo で現在の index に解釈し直さない」
「native 表示の終了を、開いた context / presenter が所有するライフサイクルへ戻す」と
修正境界を指定し、ClaudeCode がその境界どおりに実装。S01 と同じ「識別子で持ち、既存の
所有者へ戻す」構造修正で、§2 の禁止事項には該当しない):**

**触った範囲**: [src/undo_ops.rs](../src/undo_ops.rs) に `page_adjust_undo_scope` を新設し、
`capture_adjust_full_inner` の 2 か所と [src/app.rs](../src/app.rs) /
[src/ui_adjustment_panel.rs](../src/ui_adjustment_panel.rs) の直接構築 3 か所をそこへ寄せた。
[src/undo_stack.rs](../src/undo_stack.rs) は `AdjustUndoScope` の doc のみ。
[src/app/native_video.rs](../src/app/native_video.rs) の
`set_native_video_ring_picker_overlay` が届いた idx を返すようにし、
[src/app/gamepad_input.rs](../src/app/gamepad_input.rs) の
`clear_native_video_picker_overlay` 呼び出しを `commit_ring_picker` から
`apply_ring_picker_state_in_owner` (= owner を mount した中) へ移した。
detached の viewport lifecycle、window binding、session 遷移、snapshot DTO、
`ring_picker_is_stale` の判定には触れていない。

**判断理由**: T01 で直したのは「Undo が復元先を**表示上の index**で持っていた」こと。
`AdjustUndoScope::Page` の doc は「フルスクリーン中の画像移動・終了で undo_stack ごと
クリアされるので idx は陳腐化しない」と書いていたが、成り立つのは 1 つの窓の中だけで、
別の窓は自分の index 空間を持つ。既にあった `PageKey` (= ページ識別子) へ寄せただけで、
3 つ目の綴りを足していない。`idx_hint` は落として毎回キーで引き直すので、並べ替えで
ページが動いていれば動いた先へ戻り、別の窓では何も見つからず runtime を触らない。
T02 は setter が「どこにも届かなかった」を黙って捨てていたので、届いた idx を返すようにし、
その答えを所有者 mount の中で取る。無関係な前面 player への一括 clear は入れていない。

**残っている穴**: 別の窓で Undo したとき、正本 (DB) は戻るが、**開いた窓の runtime**
(`adjustment_page_params`) は変更後のままで、その窓が読み直すまで表示に反映されない。
これは「別ページの正本を書き換える」T01 とは別の層で、**同じページを見ている別 viewer へ
失効を配る** R11 / backlog §1.173 と同じ。今回そちらへ明示的に追記した。

**2026-09-03 v3.5.0 レビュー S01 で、リング picker の確定を開いた viewer context 上で
完結させた (Codex が findings.md round5 S01 で「picker を開いた所有 context と変更対象・
変更前値を確定まで保ち、既存の編集を終える要求を現在の前面への新規入力と区別する」修正境界を
指定し、ClaudeCode がその境界どおりに実装。F08 と同じ「要求の所有者を識別子で持ち、既存の
mount 境界へ戻す」構造修正で、§2 の禁止事項には該当しない):**

**触った範囲**: [src/ring_shortcut.rs](../src/ring_shortcut.rs) の `RingPickerState` へ
`owner: ViewerContextId` を追加、[src/app/gamepad_input.rs](../src/app/gamepad_input.rs) の
`build_ring_picker_state` で `edit_request_owner_context()` を焼き付け、
`apply_ring_picker_state` を `with_owner_viewer_context` の薄い包みに変え、実体を
`apply_ring_picker_state_in_owner` へ移し、画像 / 動画の行だけ
`picker_owner_fullscreen_idx` (既存 `current_ring_picker_anchor` の一致確認) を通す。
`commit_ring_picker` はテストから確定経路を通すために `pub(crate)` にした。
detached の viewport lifecycle、window binding、session 遷移、snapshot DTO、
`ring_picker_is_stale` / `close_stale_ring_picker` の判定そのものには触れていない。
一覧の行 (並べ替え) も同じ mount を通る。`apply_sort_change_reload` は最後に `load_folder`
へ落ちるので、本節の 2026-09-03 の注意に当たるかを回帰テストで確かめ、所有 context を
mount したまま通しても一覧が組み上がって戻ることを固定した
(`a_ring_sort_order_reloads_the_window_the_ring_was_opened_in`)。

**判断理由**: 直していたのは「App-global な picker の確定が、画像・動画の行だけ
`self.fullscreen_idx` を**確定時に引き直していた**」こと。評価行は Q01 で保存先を識別子に
したが、画像行は残っていた。追加したのは要求の所有者という識別子と、既存 mount 経路の再利用で、
viewport ごとの guard や述語は足していない。所有 context が既に無ければ反映先が無いので
何もしない (書ける先を探し直す silent fallback にしない)。ページが入れ替わっていたかの
判定は `ring_picker_is_stale` と同じ anchor を使い、二つ目の綴りを作らない。

**残っている穴**: `meta_undo` は App-global のままなので、別ウィンドウで積んだ Undo が
一覧側の Undo 履歴に並ぶ。これは v3.5.0 の退行ではなく以前からの所有境界の穴で、
延期済みの R11 (同一ページの編集結果を他の viewer の cache へ通知する) と同じ層にある。

**2026-09-03 v3.5.0 レビュー F08 で、一括編集の要求に所有 viewer context を焼き付けた
(ClaudeCode が起票し、Codex が §2 に照らして「所有 context を型付き request/state に要求時から
保持し、通常完了を既存の mount 境界へ戻す構造修正。§2 の禁止事項や症状パッチには該当しない」
と判定):**

**触った範囲**: [src/edit_bundle_bulk.rs](../src/edit_bundle_bulk.rs) の `BulkPageEditRun` /
`BulkPasteConfirm` / `BulkResetConfirm` / `AfterLocalAdjustFence::Bulk` へ `owner_context_id` を
追加、`in_bulk_edit_owner` 経由で worker 完了 / 回転のみ経路 / 終了時 drain / 保持 override の
snapshot を所有 context で実行、[src/app.rs](../src/app.rs) に `edit_request_owner_context` と
`with_owner_viewer_context` (既存 `with_viewer_context` の薄い包み) を追加、
[src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) は
`ViewerContextId::for_test` / `build_window_context_for_test` の可視性のみ。detached の viewport
lifecycle、window binding、session 遷移、snapshot DTO には触れていない。

**判断理由**: 直していたのは「App-global な pending を、先に drain した viewport の bundle へ
適用していた」ことで、追加したのは要求の所有者という**識別子**と、その所有者を mount して
完了処理を走らせる既存経路の再利用。viewport ごとの guard や述語は足していない。所有 context が
既に無い場合は silent fallback にせず、件ごとの失敗として利用者へ出す。

**残っている穴**: 同じ page key を表示している sibling viewer への失効配送は未実装。これは
v3.5.0 の退行ではなく、単一ページ貼付にも共通する以前からの所有境界の穴 (BA-7)。

**注意 (2026-09-03 に判明)**: `with_viewer_context` を `load_folder_with_scan` を含む処理の
まわりで使うと、閉包の中の変更が戻らないことがある (外部変更の再走査で実際に踏んだ)。
`load_folder` 側が自分で context 操作をするため。完了処理を別 context で走らせるときは、
その処理が context table に触れないことを確かめる。

**2026-09-02 §1.145 で、360 ビューのセッション意図を `ViewerContextBundle` 所有にし、
park の 2 経路を区別する (ClaudeCode が起票し、Codex が §2 に照らして
「構造的修正であり症状パッチではない。2 つの park の区別も恣意的ではなく構造的」と判定):**

**触った範囲**: [src/panorama.rs](../src/panorama.rs) の `PanoramaSessionIntent` と
`entry_allowed` 新設、[src/app.rs](../src/app.rs) の `panorama_intent` field /
`reconcile_panorama_session_intent` / `panorama_entry_allowed` / `apply_panorama_mode_toggle`
分離 / `park_active_detached_image_window` での意図クリア /
`with_active_viewer_context` 内 mount 済み viewer での reconcile 追加、
[src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の bundle field
追加 (宣言 / `empty()` / swap / fork 分類)、[src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の
V キーと上部バーボタンを共有述語へ統一。detached の viewport lifecycle、window binding、
session 遷移、snapshot DTO には触れていない。

**判断理由**: 型付きの per-viewer state を既存の網羅的 owner (`ViewerContextBundle`) に置き、
mount / swap / fork の分類をその所有境界に従わせただけで、guard / delay / retry / 追加
repaint / 一括 reset / silent fallback を足していない。毎フレームの reconcile は非同期に
判明する素材分類に対する冪等な収束ステップであり、detached 述語の guard ではない。

**2 つの park の区別 (Codex の判定)**:

| park | 意味 | 意図 |
| --- | --- | --- |
| `pause_current_active_viewer_context` | 同じ live registry context を後で remount する | **残す** (前面モードの一時的な取り壊しにすぎない) |
| `park_active_detached_image_window` | 静止 DTO を作り、live context は別の窓へ rebind / 前進する | **落とす** (退避が成立した後で) |

Codex は `ProductionForkSpec::MaterializedStill` について、`panorama_intent` を
`move_to_parked!` に置いたままにするのが設計どおりであり、新しい OS ウィンドウの identity は
それだけでは新しい viewer session にはならない、と判定した。

**Codex が指摘して修正した点** (いずれも記載時点で対応済み): ①mount 済み detached viewer の
update 境界に reconcile が無かった ②復帰が V キーの入口述語を通っていなかった
③`open_fullscreen` 内での即時復帰が後続の呼び出し元に巻き戻されうる
④park が snapshot 成立前に意図を落としていた。⑤同型の既知の穴 (保持 state の再アクティブ化が
後始末を通らない) は本 commit 以前からある挙動として backlog §1.169 へ切り出した。

**2026-09-02 §1.158 で、右情報パネルの表示状態を `ViewerContextBundle` 所有へ移す
(ClaudeCode が案を起票し、Codex が §2 / BA-7 に照らして「所有先は正解」と判定。ただし
「lock の bool 追加だけ」は不承認で、以下の条件付き同意):**

**触った範囲**: [src/ui_helpers.rs](../src/ui_helpers.rs) の `FullscreenInfoPanelState` 新設、
[src/app.rs](../src/app.rs) の `fs_info_panel_open` / `metadata_panel_hover_active` を
その型へ統合、[src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の
bundle field 追加 (宣言 / `empty()` / swap / fork 分類)、
[src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の `fullscreen_rect_excluding_fixed_bars` へ
右予約幅を追加、[src/ui_metadata_panel.rs](../src/ui_metadata_panel.rs) の鍵ボタン。
detached / switching predicate、viewport ID / 登録 / recreate、runtime / host ownership、
placement / focus / window lifecycle は変更しない。

**不変条件と所有境界**: 明示 open・ロック・ホバー latch を 1 つの型にまとめ、正本を bundle、
`App` 側をマウント中 context の投影とする。`panorama_state` / `fs_zoom` と同じ形で、fork では
`move_to_parked` 群 (= フルスクリーンの閲覧セッションが parked 側へ移り、main は既定へ戻る)。
「いまこのウィンドウでパネルが出ているか」の答えは `FullscreenInfoPanelState::visible` だけが
出す。表示領域を空ける側と描く側は同じ `still_info_panel_lock_effective` を通り、パネルを
描かないモードではロックも効かない (でないと右に空白の帯が残る)。

**なぜ症状パッチではないか**: BA-7 が禁じるのは detached 判定専用の App-global フラグで、
右情報パネルは main / F12 共通の viewer-context UI 状態である。`DetachedWindowRuntime` は
HWND / placement / 窓 lifecycle の所有者なので、そちらへ入れる方が責務違反になる。
また `fs_info_panel_open` の App-global 据え置きには実害が確定していた —
`with_viewer_context` は bundle field だけを swap して別ウィンドウの入力・描画を走らせるため、
片方の窓の `open_fullscreen()` が他方の open owner を消す。§1.158 の「別ウィンドウの操作で
他方のパネルが開閉しない」は、open の移動なしには満たせない。

**close の意味付け**: `close_fullscreen` はフォルダ移動の再オープンでも呼ばれるため、
「ロック中は reset しない」だけでは終了時も残る。既にその関数が持っている
`preserve_viewport_for_folder_nav_reopen` (= viewport を保持して開き直すか) を close cause と
して使い、新しいフラグは足していない。

**凍結表示の扱い (2026-09-02 利用者判断)**: ロック中のウィンドウが非アクティブになったら、
**画像の矩形は据え置き、パネルだけ描かない**。画像を全幅へ戻すと切り替えのたびにちらつき、
幾何が動くこと自体が別の不具合を呼ぶため。凍結 snapshot 側に特別扱いは無く、live と同じ
`fullscreen_media_rect` を通る。利用者向けには「パネルはアクティブなウィンドウでのみ見える」
と説明する。

**入力判定 (2026-09-02 利用者判断)**: マウスのページ送りとタップの左右判定は、画像ではなく
**画面の左右**で決めたまま据え置く。Codex は非対称になると指摘したが、画像が左へ寄っても
操作の当たり判定を動かさない方が良いという判断。意図的な仕様なので、後から「揃える」
修正を入れないこと。

**2026-09-01 §1.154 で、凍結 snapshot の clip / UV 導出を配置と同じ所有者へ寄せる
(ClaudeCode が案を起票し、Codex が §2 に照らして「症状パッチではなく構造的修正」と同意。
Codex の補正 5 点を反映):**

**触った範囲**: [src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の
`detached_spread_frozen_pages_for_snapshot` と
`detached_continuous_frozen_pages_for_snapshot`、および不要になった
`spread_page_horizontal_visible_clip` とその単体テストの削除。
[src/app/tests.rs](../src/app/tests.rs) に凍結見開きの継ぎ目幅と凍結連結のトリム保持を固定する
回帰テストを追加。detached / switching predicate、viewport ID / 登録 / recreate、
runtime / host ownership、placement / focus / window lifecycle は変更しない。

**不変条件と所有境界**: 凍結ページの「見える端」「絵の位置」「出力テクセル数」を 1 つの
`DisplayedImageTransform` から出す。トリム / 分割は `content_bbox` として transform へ渡し、
`paint_rect` が量子化済みの可視帯になる。`paint_rect_norm` は領域リサンプル出力の貼り付けが
`full_image_rect` 基準であるためフル矩形のまま、`clip_rect_norm` は
`paint_rect ∩ viewport_rect` (viewport との交差だけが別責務の最終 scissor)、`uv_rect` は
従来どおり全体。左右の間隔は live と同じ `align_spread_pages_for_gap` で合わせ、
`translated_by` が貼り先と可視帯を一緒に動かす。解決は live と同じ
`resolve_fs_spread_page_transform` を通し、レイアウト寸法とテクスチャの縦横比が違う経路
(PDF / passthrough) をここだけ別式で解かない。

**なぜ症状パッチではないか**: 以前は可視範囲を**寄せる前**のレイアウト矩形から作った clip で
表しており、見える端を clip が・絵の位置を寄せた transform が決める二重所有だった。§1.154 が
求めているのはこの契約変更そのもので、guard / delay / retry / 追加 repaint / 一括 reset /
silent fallback は追加していない。むしろ transform を組めなかったときにレイアウト矩形と自前の
倍率へ落ちていた fallback を**外し**、他の早期 return と同じく凍結見開きを作らず単ページ
snapshot へ渡す形にして、transform 以外の geometry 所有者を無くした。

**既存テストの扱い**: `detached_spread_snapshot_preserves_trim_uv_and_background` は
書き換えていない (フル矩形は寄せた全体矩形のままで clip だけが量子化済み可視帯になるため、
4 条件はそのまま成立する)。削除したのは
`spread_page_horizontal_visible_clip_keeps_vertical_page_pixels` で、これは「凍結の clip は
横だけ切る」という旧契約を固定していた。live と同じくトリムは両軸に効くのが正しいので、
helper ごと撤去した (死んだ契約のテストを残すと次の読み手を誤誘導する)。ClaudeCode の判断、
Codex も「削除・置換するなら明示合意が必要」として同じ選択肢を挙げている。

**残る限界 (Codex 指摘、この変更では解かない)**: 凍結 DTO は正規化矩形を描画時の
`full_rect` へ比例復元するので、凍結後にウィンドウサイズや DPI が変わると物理 px の間隔も
比例して伸縮する。凍結背景はフル矩形へ描かれ live は `paint_rect` へ描くため、市松模様の
位相がトリム時に一致しない (単色背景には影響しない)。どちらも R2 以降の DTO 設計で扱う。

**2026-09-01 SNS 分割 P6 で、通常 `FsExport` を root viewport から既存の
export guard へ配送する (ClaudeCode の P6 ブリーフが通常 `Ctrl+E` の ownership を
`FsExport` に残す不変条件を指定し、Codex が §2 に照らして配送境界を確認):**

**触った範囲**: [src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の
`SNS_SPLIT_ROOT_INPUT_PROBE_SCOPES` と root input probe の回帰テスト、および
[src/ui_sns_split.rs](../src/ui_sns_split.rs) の SNS mode handler。
detached / switching predicate、viewport ID / 登録 / recreate、runtime / host ownership、
placement / focus / window lifecycle は変更しない。

**不変条件と所有境界**: `SnsSplitExecute` は利用者割り当てを保ち、SNS handler が最初に
消費する。専用 action が消費しなかったキーだけを通常の `FsExport` として同じ handler が
`open_export_dialog_for_current` へ渡す。main/root に届いた effective `FsExport` chord でも
同じ owner を起動できるよう、root の入力有無 probe に `FsImage` scope を含める。
固定の `E` キー特例は足さず、`FsExport` の利用者割り当て変更にも追従する。実 handler は
`SnsSplitExecute` / `FsExport` だけを消費し、他の `FsImage` action は SNS mode 中に実行しない。

**なぜ症状パッチではないか**: P6 の要求は SNS 専用 `Ctrl+E` を残すことではなく、
通常 `FsExport` の既存 guard を唯一の owner として再利用することにある。root と fullscreen の
どちらへ key event が届いても effective keymap → 同じ handler → 同じ guard という既存の
配送構造へ揃え、新規 state、detached 分岐、固定キー判定、時間窓、retry、repaint、fallback を
追加しない。通常 `Ctrl+E` が `FsImage` scope を含むときだけ root probe を通ることを純ロジック
テストで固定するため、症状別の viewport workaround ではなく入力 ownership 境界の整合である。

**2026-09-01 SNS 分割 P2 の transient editor lifecycle を既存の foreground cleanup owner
へ追加する (ClaudeCode の P2 ブリーフが同型の構造的追加を指定し、Codex が §2 に照らして
ownership 境界を確認):**

**触った範囲**: [src/app.rs](../src/app.rs) の
reconcile_page_edit_spread_pivots と reset_detached_pause_foreground_modes、
[src/app/tests.rs](../src/app/tests.rs) の lifecycle 回帰証明。viewer context bundle の型、
mount / stash、viewport、HWND、presentation transition の経路は変更しない。

**不変条件と所有境界**: SNS 分割の layout / drag / spread pivot は、ページに保存しない
一度きりの foreground editor state である。したがって inactive / parked context の bundle
には載せず、detached pause が foreground を手放す前に、既存の crop / text と同じ cleanup
owner で破棄する。通常のモード退場だけが saved spread を復元し、pause / fullscreen close /
panorama / non-paged 遷移は pivot を先に破棄して遷移先の idx / Single 表示を巻き戻さない。
mode marker が別の lifecycle で先に落ちた場合は、全ページ編集ツール共通の reconcile が
stale pivot を一度だけ回収する。

**なぜ症状パッチではないか**: detached 固有の判定、bool、pending state、時間窓、retry、
focus / geometry heuristic は追加しない。新モードの transient state を既存の foreground
editor ownership 表へ 1 行追加し、bundle に保存しない契約を明示しただけである。
pause 後の parked bundle に state が残らないことと、通常退場だけが spread を復元することを
状態遷移テストで固定する。

**2026-08-30 detached close identity を、内部 teardown と利用者 OS close の発生源ではなく
session lease の寿命で分離する (v3.3.0 出荷前レビュー close identity。ClaudeCode / Codex
双方が第三案を構造的修正と合意):**

**触った範囲**: [src/app.rs](../src/app.rs) の terminal session close / mode change /
active・passive context teardown と fresh viewport ID 払い出し、
[src/app/native_video.rs](../src/app/native_video.rs) の terminal `DestroyHost` effect、
[src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の detached desired set / event batch、
[src/app/detached_window_manager.rs](../src/app/detached_window_manager.rs) の session lease
再利用可否、[src/app/presentation_transition.rs](../src/app/presentation_transition.rs) は変更せず
同一 lease transfer / terminal effect 契約を監査、[src/app/tests.rs](../src/app/tests.rs) の回帰証明、
および本節の記録。`src/ui_main.rs` を含む許可範囲外は変更しない。

**不変条件と所有境界**:

- 内部 teardown は detached child へ `ViewportCommand::Close` を送らない。terminal な窓 H は
  runtime / snapshot / active presentation という **desired set から exact window ID で外す**。
  egui が `close_requested()` に合流させる同一 event を「内部 close 済み」marker で消費しない。
  したがって遅れて届いた H の event が、後継 J の利用者 OS close を代理して消費する経路を
  作らない。
- terminal に達した `DetachedSessionLease { window_id: H }` は再利用しない。次の open は
  manager が「H の runtime が存在し、かつ `Closing` ではない」と証明できない限り fresh J を
  払い出す。viewport callback 内で H を retire した後に同じ `show_viewport_*` の末尾が行う
  pre-show / deferred / post-show の HWND 登録は state transition より前にこの lease 生存判定を
  通らなければ破棄するため、削除済み runtime を `Opening` として作り直さない。
  H の遅延 event は exact ID で H だけに当たり、現在の J を閉じない。
- descriptor fallback、folder navigation、active↔passive handoff のような **pre-terminal**
  遷移では同じ ID / runtime / placement / activation intent を引き継ぐ。descriptor fallback は
  H を一度 `Closing` にして同じ H で作り直すのではなく、既存 lease をそのまま resume する。
- 現在の J に対する利用者の `close_requested()` は、embedded でない detached viewport なら
  引き続き無条件で close reducer へ渡す。`detached_image_window_viewport_id` も変更しない。

**producer 監査**: detached child へ programmatic `ViewportCommand::Close` を送っていた全 10
producer を分類した。terminal 9 件 (active context take、mode change の active / legacy /
passive 3 経路、active session finalize、legacy park-and-close fallback、native `DestroyHost`、
複数 passive window close、専用 pending queue の drain) は command 送信をやめて desired set
から exact owner を除く。nonterminal 1 件 (descriptor fallback) は close / runtime remove 自体を
やめ、同じ lease を resume する。内部 Close 専用の
`detached_image_window_close_pending` queue は所有する意味がなくなるため削除する。root application
quit の `ViewportCommand::Close` と、利用者 OS close の `close_requested()` は対象外で維持する。

**placement の移譲**: 新しい配置経路は作らない。H の runtime removal が位置・inner size・
maximized を既存 `settings.detached_viewer_window_placement` へ保存し、fresh J の runtime 初期化と
viewport builder が同じ設定を読む。maximized は既存 visible commit、borderless は既存 App-global
設定から復元する。この H → settings → J runtime / builder の経路を回帰テストで固定する。

**なぜ症状パッチではないか**: stale close を時刻や「次の一回だけ無視」で推測せず、terminal
lease の再利用を ownership 境界で禁止し、内部 teardown を egui の利用者 close event から除いた。
同じ ownership 判定を pre-show / post-show / deferred / watcher の HWND 登録 producer にも適用し、
terminal callback の末尾から runtime が再生成される lifecycle 競合を閉じる。
新しい App-level bool / `Option` / pending marker は追加しない (規則 3)。時間窓、settle、retry、
sleep、geometry / focus heuristic は使わない (規則 5)。fresh H→J、desired output の H 不在 / J
存在、stale H close の無害性、current J close の有効性、pre-terminal ID 維持、配置・maximized・
borderless 継承を manager / reducer / App-level test で証明し、既存 detached テストは削除・
弱体化しない (規則 8)。

**2026-08-30 gamepad の配り先と面を 1 つの判定に揃える (レビュー R-02 の残件。修正の形は
Codex が [review-v3.3.0 §9.2](review-v3.3.0/README.md) で示した根本修正そのもの):**

**触った範囲**: [src/app/gamepad_input.rs](../src/app/gamepad_input.rs) の
`current_input_surface` / `gamepad_batch_goes_to_active_context`、
[src/app.rs](../src/app.rs) の root pass routing 1 行、
[src/app/tests.rs](../src/app/tests.rs) の回帰証明 2 本。

**不変条件と所有境界**: batch の配り先と、その batch の中で解決される `ActionSurface` は
**同じ 1 つの関数から導く**。2026-08-29 の R-02 修正は「別ウィンドウが前面ならそちらへ配る」
側だけを直し、配り先は `active_detached_context_is_at_rest()` (= 前面を見ない) のままだった。
そのため前面がメインでも batch が別ウィンドウの context へ入り、`MainWindow` と解決された
グリッド操作が mount 中の bundle の `selected` を書き換えていた。`handle_gamepad_y_tap` の
コメントは当時から「前面 / last-touched がメインならメインを操作する」と書いてある。

直したのは `current_input_surface` の 4 番目の引数だけ。root projection の `fullscreen_idx`
には別ウィンドウのビューアが現れないので、`|| active_detached_context_is_at_rest()` を足す。
第 1 引数は `viewer_session_is_detached_or_switching` が既に同じ事実を含んでいるため触らない
(**最初は足していたが、変異テストが生き残って冗長だと分かった**)。

**なぜ症状パッチではないか**: 述語に例外を足したのではなく、2 つに割れていた判定を 1 つに
した。新しい App-level bool / Option は無い (規則 3)。時間窓も retry も無い (規則 5)。既存の
`a_foreground_detached_viewer_receives_the_gamepad_batch_itself` は無変更で緑のまま (規則 8)。
配り先を旧規則へ戻す変異と、4 番目の引数を戻す変異の両方を、追加した 2 本が拒否する。

**2026-08-29 R-27 host/session lease 移譲 (v3.3.0 出荷前レビュー R-27。ClaudeCode /
Codex 双方が構造的修正と合意):**

**触った範囲**: [src/app/presentation_transition.rs](../src/app/presentation_transition.rs) の
reducer / state / effect identity、[src/app/native_video.rs](../src/app/native_video.rs) の
producer・poll・effect executor、[src/app.rs](../src/app.rs) の lease 指定 claim 取得・検証と
exact session close、[src/app/detached_window_manager.rs](../src/app/detached_window_manager.rs) の
per-runtime host incarnation、[src/app/tests.rs](../src/app/tests.rs) と reducer / manager の回帰証明。

**不変条件と所有境界**:

- `DetachedSessionLease { window_id }` は viewport/session の継続所有権、
  `DetachedHostClaim { lease, incarnation, hwnd }` はその session 内の特定 OS host 世代を表す。
  同じ live HWND の再観測では incarnation を保ち、clear / HWND 変更 / runtime 再作成では
  manager-global allocator から新しい incarnation を払い出す。`Closing` または exact claim の
  いずれかが違う host は prepare できない。
- commit 済み retire の outgoing lease と successor の target lease が同じなら、lease を
  `Transferred` として後継へ移し、同じ batch では `CloseDetachedSession` / `DestroyHost` を
  出さない。要求時の raw HWND/claim は非同期 retire 境界で捨て、必ず
  `AwaitingHost(transferred lease)` から現在の exact claim を取り直す。
- producer → reducer → `PrepareNative` → executor は同じ full host claim を運ぶ。executor が
  claim を再検証できなければ current global host へ解決し直さず、matching
  `HostUnavailable { request_id, claim }` で `AwaitingHost` へ戻る。遅れて届いた旧 claim の拒否は
  再取得済み claim を巻き戻さない。
- `KeepLive` / 未 commit の `Candidate` / retire から受け取った `Transferred` を別 variant にし、
  failure / replacement / abort / terminal close の解放責任を区別する。Close/Destroy は effect が
  運ぶ session lease を使い、現在の sibling window/session を再解決しない。同一 batch 内は lease
  で重複排除し、各 lifecycle で一度だけ解放する。full host claim は prepare の exact identity、
  session lease は cleanup の単位である。同じ lease の host が再 incarnation していても、その
  session/viewport を閉じる terminal effect は無効化しない (claim 一致を要求すると leak する)。
- presentation enum が同じ `Detached` でも lease が違う H→J は no-op ではない。旧 H を outgoing、
  新 J を candidate として扱い、J の exact claim だけへ prepare した後、native retire 完了で H
  だけを close/destroy する。

**なぜ症状パッチではないか**: ready 述語へ「retire 中なら unready」という例外を足さず、壊れて
いた host/session の所有 identity を型と reducer の移譲規則で閉じた。新しい App-level bool /
Option は足していない (規則 3 — 状態は `PresentationTransitionState` / `PreparingProgress` と
`DetachedWindowRuntime.host_incarnation` が所有)。時間窓・retry・settle・sleep は無い (規則 5)。
既存 detached テストは削除・弱体化せず、指定された R-27 再現だけを A′ の新契約へ書き換えて
`#[ignore]` を外した (規則 8)。既存 Detached→Fullscreen と同一 lease の Detached→Detached
KeepLive の期待値は変更していない。

**2026-08-29 gamepad の配り先を前面の context にする (レビュー R-02。ClaudeCode / Codex
双方が構造的修正と合意):**

**触った範囲**: [src/app/gamepad_input.rs](../src/app/gamepad_input.rs) の sample / dispatch 分割、
[src/app.rs](../src/app.rs) の root pass routing と `apply_nav_without_the_root_join`、
[src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の `ActiveContextUpdate`、
[src/app/tests.rs](../src/app/tests.rs) の回帰証明。commit は `4a19ed0a`。

**不変条件と所有境界**: キーボード・マウス・タッチ・gamepad は同じ前面 context を操作する。
gamepad だけが OS からグローバルに読まれるため、**サンプリング (drain / ボタン状態 /
リピート生成) は App-global、dispatch は前面 context を mount した中**、という 2 段に分ける。
`gamepad_dispatch_allowed` は mount 中の fullscreen / overlay / modal を読むので dispatch 側。
`update_active_viewer_context` は closure の間だけ mount して root projection を復元するので、
「その後に配る」では届かない。

**ただし `AddressBarNav` だけは root が受け取る。**別ウィンドウはビューアであって一覧を
持たない (グリッドはメインウィンドウにしかない)。お気に入りピッカーの確定は
`close_fullscreen` でビューアを閉じてから nav を返す = 「ビューアを出て閲覧へ行く」設計
なので、行き先は一覧のある側しかない。**当初 mount 内で適用したところ、直後に破棄される
context へフォルダを読み込み、選んだ移動が消えた** (2026-08-29 実機報告)。ページ送り・
ズーム・スティックは mount 内で完結するので、所有境界は崩れない。

**overlay の描画面も dispatch と同じ owner を使う。**`current_input_surface` を描画時に
呼び直すと、その窓の描画パスで mount されている projection によって答えが変わり、
メイン側は「自分はメイン」、detached 側は「自分はビューア」と答えて**両方が描く**。
配った側が記録した `dispatched_input_surface` を読む。

**なぜ症状パッチではないか**: 述語 (`fullscreen_idx.is_some()`) を緩めるだけでは、dispatch が
root projection の items / idx に対して走るので**別ページを操作する**。直したのは所有境界で、
新しい App-level bool / Option は足していない (規則 3 — この frame の操作は値として持ち回る)。
時間窓も heuristic も無い (規則 5)。既存 detached テストは削除・弱体化していない (規則 8)。
mount 内 dispatch を止める mutation を独立テストが拒否する。

**Codex の助言を 1 点だけ修正した**: 「返る nav を root の合流点へ流すと所有権バグが
再発する」という指摘は、別ウィンドウが閲覧を所有するという前提に立っていた。実際には
一覧を持たないので、nav の行き先は root しかない。実機で「別ウィンドウは閉じるが移動
しない」として現れた。

**述語は古いが、踏めるようになったのは v3.3.0**: `gamepad_targets_viewer` は v3.2.0 と同一
だが、`active_detached_context_is_at_rest` / `update_active_viewer_context` は v3.2.0 に存在
しない。レビュー台帳の「既存残存」は述語だけを見た分類で、実際にはリワークで到達可能に
なった。

**未了として記録する**: ParkedLive が前面のときは通常の gamepad 操作を配らず捨てるのが
正しい契約 (activation 優先) だが、「ParkedLive の窓が前面か」を判定する hwnd → window id
の逆引きが存在しない。**機構を憶測で足さず**、現状 (root へ配る = v3.2.0 と同じ) のまま残す。

**2026-08-29 presentation transition の所有境界 7 件 (v3.3.0 出荷前レビュー R-01 / R-17 /
R-24 と、その調査で出た同型。ClaudeCode / Codex 双方が構造的修正と合意):**

**触った範囲**: [src/app/presentation_transition.rs](../src/app/presentation_transition.rs) の
reducer と state、[src/video/mod.rs](../src/video/mod.rs) の command 受信と placement 待機、
[src/app/native_video.rs](../src/app/native_video.rs) の effect 実行、
[src/app.rs](../src/app.rs) の close-and-retire seam、[src/app/tests.rs](../src/app/tests.rs) の回帰証明。
commit は `eb275c2a` / `21b05da2` / `64847e3c` / `ce663f82` / `0a1e2aeb` / `7a198b07`。

**不変条件と所有境界**:

- **in-flight な abort の identity は、後から来た要求では動かない。**`Aborting` が持つ
  `request` は「abort が終わったら始める後継」であって native は知らない。これを
  「発行済み」と数えると、後継 id で `aborted_request_id` を上書きして元 request の
  terminal event が一致しなくなる。terminal event は成功 (`NativeAborted`) と失敗
  (`NativeFailed`) の両方が同じ identity で照合される。
- **drain した batch は、一致した control より後ろも所有者を持つ。**`drain` は queue と
  latest slot から全件外すので、途中 return で捨てた分は消える。待機は手元の保留分を
  先に見てから receiver を見る。
- **frame の command は 1 つの queue が持ち、入れ子の待機もそれを見る。**局所 Vec に
  取り残すと、待機が待っている control が手の届かない場所に居る。次 frame へ延期する
  ときは、後ろに並んでいる分も一緒に送る (追い越させない)。
- **`NativeCommitted` は所有権の受け渡し点なので、そこから先の置換は巻き戻しではない。**
  post-commit の置換は abort を出さず、走っている retire の完了を待ってから後継を始める。
  `current()` は publish 済みの target を返す。
- **bundle を捨てる seam は、その bundle が積んだ terminal effect を実行し切る。**
  実行は `TerminalSessionClose` 経由で `close_fullscreen` まで到達するので、seam は
  「到達したか」を受け取り、していないときだけ自分で閉じる (二重 teardown を作らない)。

**なぜ症状パッチではないか**: 追加したのは guard / delay / retry / repaint / 一括 reset で
はなく、**壊れていた所有境界の型付け**である。新しい App-level bool / Option は足していない
(規則 3 — 状態は既存の `PresentationTransitionState` / `PreparingProgress` に持たせ、実行結果は
戻り値で返す)。時間窓も物理状態 proxy も使っていない (規則 5 — identity は event が運ぶ
request id と generation だけで決まる)。既存の detached テストは 1 本も削除・弱体化していない
(規則 8)。各修正について、元の欠陥を復元する mutation を作り、テストが落ちることを確認した。

**Codex が反証した仮説を 1 件記録する**: レビュー台帳の R-15「commit 後 retire 前の置換で
App と native の presentation が分裂する」は**成立しない**。effect は FIFO で実行され
`RetireOutgoing` が `AbortNative` より先に積まれるため、native は retire して新しい表示に
留まる。観測されるのは R-17 のハングであって rollback ではない。モデリングの穴 (`Aborting` が
publication phase を持たない) は実在したので、そちらは `ce663f82` で型に持たせた。

**その後の追跡 (2026-08-29 中に決着)**:

- `Committing::AwaitingRetire` への直接 `TerminalClose` → **修正済み** (`02390035`)。
  retire が積まれた後に `AbortNative` を出し、publish 前の `request.current` で安定して
  いた。`RetiringCommitted` と同じ扱いを明示分岐として足した。
- parked bundle の retire が transition owner を drain しない件 → **調査のうえ benign と
  裁定** (fix しない。`effects.is_empty()` の assert も置かない)。理由:
  - 5 つの caller (passive close / mode change / removed-path close / parked-poll close /
    new-media replacement) は**いずれも既に detached window の close を所有**している。
    `DestroyHost` は raw `DestroyWindow` ではなく viewport への `Close` なので、失われても
    同じ close が別経路で走る。HWND leak は起きない。
  - candidate の `host_hwnd` は既存の egui host。新規生成される native child は
    `presenter_hwnd` で、その owner (`NativeVideoOutput`) は retire 前に drop される。
  - ParkedLive owner は `poll_parked_live_detached_windows` の一時 mount 経由で
    `Ready` / `Committing` まで進み得るが、そこで失われる effect にも具体的な損失は無い。
  - **`TerminalClose` を bundle owner へ dispatch するだけでは無意味**で (effect を足して
    から捨てるだけ)、汎用の App executor を流用するのは**危険**。`CloseDetachedSession` は
    App-global の active session を参照するため、**別の生きている兄弟窓を閉じ得る**。
  - `retire ⇒ 未実行 effect なし` という不変条件は**成立しない**。既存テスト
    `parked_close_clears_bundle_owned_tile_companion_without_pending` が積む
    `SetZOrderRecoveryPermit(false)` が反例。assert を置くなら、その手前の
    「AtRest / binding 済み / outer が Closing かつ close 済み」という domination contract。
  - 正しい terminal owner は、bundle・output・detached window の close をまとめて所有する
    **外側の parked teardown** であり、それは既に存在する。


**2026-08-28 hidden detached host の maximize を既存 Visible commit owner へ移管
(backlog §1.139、利用者の WH_CBT / WH_CALLWNDPROC 実測と winit source の導出が一致し、
ClaudeCode / Codex 双方が構造的修正と合意):**

**触った範囲**: [src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の active / passive detached builder、
initial visibility release、keep-alive holdover / backstop、fullscreen viewport recreate、
[src/app/native_video.rs](../src/app/native_video.rs) の既存 `SetHostVisible` effect consumer、
[src/tray_integration.rs](../src/tray_integration.rs) の既存 retained viewport restore owner、
[src/app/tests.rs](../src/app/tests.rs) の回帰証明、[next-release-backlog.md](next-release-backlog.md)
§1.139。この時点では `[presentation-hook]` / `[presentation-winevent]` /
`[presentation-viewport]` を実機再検証まで維持し、確認完了後に backlog §1.139 の段階撤去記録どおり
削除した。修正 invariant と `[presentation-transition]`、`[presentation-window]` の
mIV-issued effect / phase 記録は維持し、受信側 `source=wndproc` は原因確定後に撤去した。

**不変条件と所有境界**: hidden で生成・再生成する detached builder は visibility と geometry だけを
指定し、maximize を同時に要求しない。保存 placement の `maximized` は、動画なら既存 reducer の
`Publish -> Visible -> Focus` にある Visible effect、静止画 / 音声なら content-ready 後の initial
visibility release、host-loss recovery なら描画・登録後の keep-alive/backstop release、tray resident
host なら restore owner が読む。最大化が必要な場合は `Maximized(true) -> Visible(true)` を同一 commit
として queue する。cleanup-only の `fullscreen_viewport_recreate` は表示せず、次の表示 owner まで
maximize を保持する。main/fullscreen builder 自体は maximize を要求しない。

**なぜ症状パッチではないか**: 実測で `ShowWindow(SW_MAXIMIZE)` が hidden host を表示・activate し、
`visible=false` が直後に隠すという矛盾が 3 周の foreground churn と 300ms を直接作っていた。
結果側の focus / taskbar を抑止せず、矛盾した二つの presentation instruction を生成境界から分離して
最大化を既存 commit owner へ戻した。`with_visible(false)` の content-ready 契約は維持し、新しい
App-level bool / Option、timeout / settle window、guard / retry / repaint、機能制限は追加していない。
hidden builder へ maximize を戻す mutation と、Visible effect から maximize を落とす・順序を逆にする
mutation はそれぞれ独立テストが拒否する。

**同日追補 — hidden recreate 中の placement observation ownership**: 上記修正の実機確認で
ちらつきは解消したが、最大化した detached 窓を F12 で再生成すると通常サイズへ戻る回帰を確認した。
hidden host は意図的に非最大化で作られるため、Visible commit より前の active render が live state の
`maximized:false` を保存し、移管先 owner が読む intent を消していた。観測では同じ capture が
`x/y/w/h` も scaffold の矩形へ置換した。

**追補の触った範囲**: [src/app.rs](../src/app.rs) の runtime placement write / observation authority、
[src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の active render capture、
[src/app/native_video.rs](../src/app/native_video.rs) の Visible 計装、[src/app/tests.rs](../src/app/tests.rs) の
回帰証明、[next-release-backlog.md](next-release-backlog.md) §1.139。この時点では観測計装を実機再検証まで
維持し、確認完了後は `HiddenScaffold` refusal と placement change write だけを残して高頻度計装を撤去した。

**追補後の不変条件**: OS 上で可視な detached host だけが利用者の runtime placement intent を
publish できる。hidden recreate scaffold は一時的な restored geometry / maximized=false を報告しても
保存 placement を変更しない。authority は capture 時点の HWND の `IsWindowVisible` から導出し、
新しい App state、timeout / settle window、frame-count guard、retry は追加しない。これは最大化だけを
特別扱いする症状 guard ではなく、geometry 全体の producer ownership を live user window に戻す
構造修正である。hidden observation を writable に戻す mutation と、Visible owner から maximize を
落とす mutation は一つの seam test が拒否する。

**2026-08-28 native commit と outgoing presenter retire の所有境界
(backlog §1.137 follow-up、利用者提示の build I 実機観測を ClaudeCode / Codex 双方が構造修正の
根拠として合意):**

**触った範囲**: [src/app/presentation_transition.rs](../src/app/presentation_transition.rs) の commit reducer /
回帰テスト、[src/app/native_video.rs](../src/app/native_video.rs) の transition poll、
[src/app/tests.rs](../src/app/tests.rs) の test helper。本節 §9.8 と
[next-release-backlog.md](next-release-backlog.md)、[video-architecture.md](video-architecture.md) を更新した。
`[presentation-transition]` / `[presentation-window]` / `[ui-frame-gap]` と GPU pressure 計装は残した。

**不変条件と所有境界**: outgoing presenter は hidden candidate の create / attach / prime と pump publish
が完了した `NativeCommitted` までを所有し、そこから先は retire 対象である。egui host の
`Visible` / `Focus` command は同じ commit effect batch で先に発行するが、host の OS visibility は
別 owner の事実であり native retire の前提にしない。共有 pool は短い二重生存を許し、5.9秒の
poll dependency は許さない。

**なぜ症状パッチではないか**: timeout / retry / settle window / repaint を追加せず、retire を
worker wake の無い UI-only `HostVisible` poll から、candidate ownership が確定する native commit ack
へ移した。host confirmation を retire の後ろへ再接続する mutation は reducer test が拒否する。

**2026-08-28 同一 presentation の host disposition と active session / binding の生成契約
(backlog §1.138、利用者提示の実機観測を ClaudeCode / Codex 双方が構造修正の根拠として合意):**

**触った範囲**: [src/app/presentation_transition.rs](../src/app/presentation_transition.rs) の request / reducer、
[src/app/native_video.rs](../src/app/native_video.rs) の placement request / commit、[src/app.rs](../src/app.rs)
の detached session producer、[src/app/tests.rs](../src/app/tests.rs) の回帰証明。観測用の
`[presentation-window]` / `[presentation-transition]` / `[active-detached-session]` 計装、backstop の
mount 契約、host geometry / placement / focus の方式は変更しない。

**不変条件と所有境界**: 成功時に live detached host を退役できるのは
`DetachedWindow → MainWindow/Fullscreen` だけで、`DetachedWindow → DetachedWindow` resync は
presenter を retire しても host を保持する。request がこの差を `None / KeepLive / RetireOutgoing`
として所有し、reducer は presentation 値から退役を再推測しない。active detached session は
renderable owner の公開なので、名指す window は begin 前に registry の Mounted / AtRest binding を
持つ。通常 / native / egui の入口を同じ binding helper へ通し、Building binding は I8 に従って
commit 後に session を開始する。

**なぜ症状パッチではないか**: close を無視する guard、backstop の `None` tolerance、時間窓、retry、
追加 repaint は入れていない。誤った host 退役意図を typed request で表現し直し、不正な session を
producer 境界で生成不能にした。A の同一 presentation host retirement と B の unbound session birth
は同じ 30µs に現れたが、別 owner / 別 invariant の独立 defect として実装・テストを分離した。
前回の unbind / retire ordering 修正は今回の実原因ではないが、反対向きの release 違反を防ぐ
補完的不変条件として維持する。

**2026-08-27 font atlas の viewport lifecycle resync を renderer 配送境界へ集約
(backlog §1.115 option (d)、ClaudeCode と Codex が構造修正として事前合意):**

**触った範囲**: [src/app.rs](../src/app.rs) の main font request state / update 順序 /
thumbnail upload、[src/app/native_video.rs](../src/app/native_video.rs) と
[src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の lifecycle producer、
[src/ui_dialogs/preferences.rs](../src/ui_dialogs/preferences.rs) と
[src/ui_fonts.rs](../src/ui_fonts.rs) の UI font 設定適用、
[vendor/egui-wgpu/src/winit.rs](../vendor/egui-wgpu/src/winit.rs) の既存 probe コメント、
[src/app/tests.rs](../src/app/tests.rs) の回帰証明。detached host の visibility / placement /
focus / epoch / HWND identity、native presenter renderer、overlay GPU、open arbitration は変更しない。
`[ui-frame-gap]`、`[atlas-probe]`、re-arm probe は再計測まで残す。

**不変条件と所有境界**: main egui viewport 群は 1 つの `Context` / `Painter` /
`render_state` / renderer texture namespace を共有し、viewport teardown は font atlas texture を
所有も破棄もしない。native video presenter は別の `egui::Context` と renderer を所有し、
生成時に現在の UI font を構成するため、main atlas の再発行は presenter を修復しない。
生成済み texture delta の正しさは、painter の surface より前の適用と、eframe の 4 つの
no-paint early return からの配送が所有する。実機では全 atlas delta が
`site=paint outcome=Submitted` で、surface-less / no-paint / render-state-absent 配送は 0 件だった。

このため viewport close / recreate / backdrop hide / still-window toggle の font firing は 0 とし、
`MAIN_FONT_ATLAS_RESYNC_REPEAT_FRAMES`、pending / reason / safety state、marker 付き full reload、
`request_discard` / repass、thumbnail upload 先送りを撤去した。`d48982e5` の detached cleanup
保守経路は、当時存在した dropped-upload failure を caller repeat で補う判断であり、backend
配送境界が閉じた現在は根拠を失っている。実際の UI font 設定変更だけは main context owner の
`main_font_update_pending` に coalesce し、次 update で現在設定を 1 回 `set_fonts` する。
旧 atlas はその時点でも有効なので discard は行わない。

**§2 規則との整合**: 規則3に従い viewport 再利用方式や F12 挙動を変えず、規則5に反する
5-frame race window を削除した。規則7に従い残る top-level HWND teardown / DWM 再合成の
ちらつきは別 defect のまま混同せず、規則8に従い所有者を持たない App-level resync state を
追加せず減らした。caller の 4 early-return site、cleanup / backdrop hide / recreate の
0 firing、UI font update の 1 回 coalesce、thumbnail 即時 upload を独立テストで固定する。
残留する DWM flash は本変更の完了条件に含めず、§1.115 の host lifecycle 側で扱う。

**2026-08-27 detached grid の Descriptor open から main filter suppression を分離
(backlog §1.132 P2-2 follow-up、利用者提示の ClaudeCode re-review と Codex の callee
inspection が一致):**

**触った範囲**: [src/app.rs](../src/app.rs) の
`open_grid_item_in_detached_book_context_with_auto_fullscreen` にある
`DetachedGridItemOpenPlan::Descriptor` arm、[src/app/tests.rs](../src/app/tests.rs) の
実 detached open producer 回帰テスト。detached predicate、viewport / HWND / placement /
focus / epoch、keep-alive、overlay GPU、grid selection / paste / new-folder は変更しない。

**不変条件と判断理由**: Descriptor は park が完了しない場合、または context start が
`false` を返す場合に通常 main navigation へ戻り得るが、責務を持つ static site は4つ
(通常到達する Enter / double-click / gamepad accept の3入口と、multi-window 時には副作用なしで
早期 return する明示 container mode) であり、採用した main 分岐で
既に rating / facet suppression を行う。成功時は fresh bundle が `DetachedPhysical` を所有し、物理 scope の全ページを
App-global display filter より前に確定するため suppression は誰にも不要である。したがって
detached helper は mounted main projection を変更せず、抑制責務は実際に main navigation を
採用した境界にだけ残す。FolderCandidate も分類後の main fallback だけで抑制し、
ConvertibleArchiveCandidate の detached completion は抑制しないため、sibling route と一致する。

**回帰証明と別件記録**: 新テストは★5 filter と ZIP/PDF kind facet が有効な main から、
★5 の ZIP / PDF を実 helper で detached open し、main の suppression / filter / stack /
items / visible set / search filter が不変で、detached は3ページすべてを表示することを検査する。
Descriptor arm へ rating producer だけを戻す mutation は main anchor の `is_none()` で失敗し、
facet producer だけを戻す mutation は `{Pdf}` filter の保持比較で失敗した。新しい App-level
state、時間窓、guard / retry / repaint は追加していない。同じ caller 前段の
`note_reading_history_open(idx)` が context-owned `reading_history_return_from` を main 上で
変更してから detached build に入る別件は、§2 規則7に従い修正せず backlog §1.132 に記録した。

**2026-08-27 detached container open から main の閲覧履歴戻り先予約更新を分離
(backlog §1.132 reading_history_return_from、利用者提示の ClaudeCode re-review と
Codex の4入口 inspection が一致):**

**触った範囲**: [src/app.rs](../src/app.rs) の Enter / 明示 container mode /
main-owned Folder candidate 完了境界、[src/ui_main.rs](../src/ui_main.rs) の
double-click、[src/app/gamepad_input.rs](../src/app/gamepad_input.rs) の gamepad accept、
[src/app/tests.rs](../src/app/tests.rs) の実 gamepad producer / 非同期 Folder fallback
回帰テスト。detached predicate、viewport / HWND / placement / focus / epoch、
keep-alive、overlay GPU、grid selection / paste / new-folder は変更しない。

**不変条件と判断理由**: context-owned reading_history_return_from は main が
閲覧履歴 view から本へ遷移したときの Backspace 戻り先であり、fresh
DetachedPhysical bundle は予約を None から開始する。別窓 open は main navigation
ではないため、履歴 view からの set も既存予約の clear も行わない。3つの通常入口では
detached arbitration と必要な active-context park が main fallback を許可した後、
各 container arm でだけ更新する。明示 mode は always-new 設定中に入口で無効化されるため
現行の detached helper は到達不能だが、ZIP/PDF の park 失敗も main navigation を
採用しないので同じ境界へ揃えた。Folder candidate は分類中の scan を従来どおり main が
所有し、mixed folder と確定して main fallback を採用した完了境界でだけ path 予約を更新する。
image-book の detached completion と scan error は更新しない。

**回帰証明と mutation**: main に既存予約を持たせ、別 PDF を実
handle_gamepad_grid_accept 経路で detached open しても予約と
reading_history_back_nav() == ReadingHistory が残ることを検査する。通常 main open は
履歴 view / 非履歴 view の双方で従来どおり set / clear し、mixed Folder candidate は
分類開始時には不変、main fallback 採用時にだけ同じ set / clear を行う。
gamepad の note_reading_history_open(idx) を guard 直後の detached attempt 前へ戻す
mutation では、新 detached テストが予約 Some(history-book.zip) に対する実値 None で
失敗した。新しい App-level state、時間窓、guard / retry / repaint は追加していない。
前回の「4入口の arbitration 前に同形の別 mutation は見つからなかった」という記述は不正確だった。
反例は arbitration 後の `GridItem::ConvertibleArchive` arm で、実 navigation の成否が決まる前に
reading-history 予約、smart-folder position、rating / facet suppression を更新していた。Ignore と
convert dialog cancel は main を遷移させないため、App-global request owner であることだけではこの
mutation を正当化できない。次項で request-owned intent と成功時 commit に修正した。

**2026-08-27 convertible archive の main transition を実 load 成功時 commit へ変更
(backlog §1.132 P2、利用者提示の ClaudeCode re-review と Codex の lifecycle inspection が一致):**

**触った範囲**: [src/app.rs](../src/app.rs) の4 static entry site / open request owner / common load
boundary、[src/ui_main.rs](../src/ui_main.rs) の double-click、
[src/app/gamepad_input.rs](../src/app/gamepad_input.rs) の gamepad accept、
[src/ui_dialogs/archive_convert.rs](../src/ui_dialogs/archive_convert.rs) の cache / direct / convert
completion、[src/app/tests.rs](../src/app/tests.rs) の実 request lifecycle 回帰テスト。detached predicate、
viewport / HWND / placement / focus / epoch、grid selection / paste / new-folder は変更していない。

**不変条件と成功境界**: source grid 上で reading-history の次値、rating / facet suppression の適用可否、
smart-folder drill の有無を `MainGridArchiveTransitionIntent` に capture し、既存
`OpenRequestOwner::MainGridArchive` と `ArchiveConvertState::completion` が所有する。新しい App field は
追加しない。cache は `open_archive_via_cache_owned` が cache ZIP を `current_folder` として採用し source
override を設定した後、RAR direct は `load_zip_as_folder_with_input_seq` 後に source が
`current_folder` と一致した後、非同期変換は `pending_nav` が cache ZIP load と source override を
完了した後だけ commit する。Ignore、request start failure、dialog cancel、load block は commit しない。
smart-folder の one-shot load 認可だけは resident session を共通 load 境界で保存するため直前に行うが、
position は進めない。cache ZIP は source scope 外の実装 alias なので typed owner の common load では
その実パスによる reconciliation を遅延し、成功 commit で source archive path へ position を進める。

**回帰証明と mutation**: Ignore、Escape による dialog cancel、`ConvertDone` から実 cache ZIP を開く
成功完了を gamepad の実 producer / request / dialog path で駆動し、reading-history 予約、rating
suppression、facet filter と suppression stack、smart-folder position、main items の不変または更新を
比較した。`commit_before_ignore_guard`、`commit_on_request_adoption`、
`omit_success_completion_commit` の各 mutation で対応テストが失敗する。d7645901 が新設した regression
ではなく、同 commit 前から入口先頭にあった reading-history mutation を arm 内の同じ誤った側へ移し、
両 suppression も従来から Ignore / cancel より前にあった。Folder / ZIP / PDF も caller 側 mutation
後に `AddressBarNav::Direct` の load block が起こり得る同形を持つが、Ignore / convert cancel はなく、
§2 規則7に従い本修正には含めない。

**2026-08-27 ★固定中の converted cache alias を typed source scope で判定し、拒否を
common load の effect より前へ移動
(backlog §1.132 final P2、利用者提示の ClaudeCode 検証と Codex の funnel inspection が一致):**

**触った範囲**: [src/app.rs](../src/app.rs) の `load_folder_with_scan_claimed` にある既存
snapshot scope guard、[src/app/tests.rs](../src/app/tests.rs) の main-grid convertible cache hit /
`ConvertDone` / out-of-scope common-load 回帰テスト、backlog §1.132 の記録。detached predicate、
viewport / HWND / placement / focus / epoch、context registry / mount、grid selection / paste /
new-folder は変更していない。

**不変条件と判断理由**: cache ZIP は source archive の実装 alias であり、snapshot membership は
利用者が固定した source identity を所有する。`OpenRequestOwner::MainGridArchive` が既に持つ
`MainGridArchiveTransitionIntent::source_path` だけを `snapshot_owner_entry` の完全一致 / prefix
owner 解決へ渡し、cache path との OR や App-level flag は追加しない。したがって snapshot 内 source の
cache hit / async completion は許可され、source 自体が範囲外なら cache の配置にかかわらず拒否される。
また snapshot guard は navigation scope、snapshot state、既存 forced internal-nav flag、typed source
identity だけを読み、smart session consume / surface clear、folder-pane cancel、synthetic restore、
smart scope / reading-history / bookmark reconciliation の結果には依存しない。precondition をこれらの
effect より前へ移すことで、拒否された load は stale auto-fullscreen reservation の破棄と toast 以外の
main ownership を変更しない。新しい bool / Option、時間窓、retry / repaint / reset は追加していない。

**回帰証明とスコープ外**: 実 gamepad producer の同期 cache hit、同 producer request の
`ConvertDone` completion、smart-folder surface と one-shot source 認可を保持した out-of-scope load を
駆動する。`scope_cache_zip_instead_of_owned_source` mutation は前2本、smart session consume / clear
または reading-history reconcile を guard より上へ戻す mutation は拒否テストで失敗する。拒否後の
認可は `preserve_smart_folder_session_for_load` で実際に consume して非空性検査の vacuity を除いた。
Folder / ZIP / PDF の通常到達3入口と明示 container mode static site が common guard より前に行う
caller-side effect、および guard を持たない内部 `load_zip_as_folder_with_input_seq` /
`load_pdf_as_folder` continuation は §2 規則7に従い変更せず、backlog §1.132 に残した。

**2026-08-27 snapshot scope preflight を open lifecycle claim 前と RAR direct 完了へ共有
(backlog §1.132 final P2 re-review、利用者提示の ClaudeCode re-review と Codex の
lifecycle / generation inspection が一致):**

**触った範囲**: [src/app.rs](../src/app.rs) の2つの visible-load claim 入口、純粋な
`snapshot_scope_allows_open`、common load guard、
[src/ui_dialogs/archive_convert.rs](../src/ui_dialogs/archive_convert.rs) の RAR direct-read 完了、
[src/app/tests.rs](../src/app/tests.rs) の request ownership / generation swap 回帰テスト、backlog
§1.132 の記録。detached predicate、viewport / HWND / placement / focus / epoch、context registry / mount、
grid selection / paste / new-folder は変更していない。

**不変条件と判断理由**: snapshot scope 拒否は visible-open lifecycle の採用より前でなければならない。
`claim_open_request_owner` は archive conversion、未解決 startup open、競合 bookmark open を終了するため、
後段 common guard の拒否では「stale auto-fullscreen clear と toast 以外を変えない」という前項の契約を
守れない。navigation scope、snapshot active、既存 `snapshot_internal_nav`、typed owner identity だけを読む
純粋述語へ判定を一元化し、container dispatcher と pre-scan folder load の双方で claim より前に呼ぶ。
common guard も同じ述語を防衛的に再利用する。`MainGridArchiveTransitionIntent::source_path` は load path を
置き換え、OR による scope 拡張はしない。ユーザー操作の拒否 effect は共通 helper 1箇所に置き、各入口は
拒否後に内側へ進まないため toast は1操作につき1回である。新しい App-level state、時間窓、retry、
repaint、reset は追加していない。

**非同期完了とスコープ外**: dialog を隠して走る RAR direct completion は、generation N の解除後に
filter を変えて generation N+1 を固定できるため到達可能だった。実 load / auto-fullscreen / smart 認可より
前に同じ述語を再実行し、現在 snapshot 外なら toast なしで旧完了を捨てる。state Drop の cancel token、
deferred fullscreen の `release_fs_nav_lock`、bookmark owner cleanup は拒否時も完了する。PDF の guard 非経由
retry は password dialog が common modal input blocker で背面 snapshot 操作を止め、もう一方は
`DetachedPhysical` descriptor open なので、現行 UI から同じ generation swap は到達不能と確認し、§2 規則7に
従って変更していない。

**2026-08-27 §1.133 解消追記**: 直下の警告は発見時点の未修正範囲を残す履歴であり、
現在は次の構造修正で外部 Activation も覆う。

**触った範囲**: [src/app/startup_ops.rs](../src/app/startup_ops.rs) の Activation resolver
ownership / admission、[src/ui_dialogs/archive_convert.rs](../src/ui_dialogs/archive_convert.rs)
の completion consume gate、[src/app.rs](../src/app.rs) の bookmark landing gate と
snapshot owner identity、[src/app/tests.rs](../src/app/tests.rs) の Activation / archive /
bookmark lifecycle 回帰テスト。detached predicate、viewport / HWND / placement / focus /
epoch、context registry / mount、grid selection / paste / new-folder は変更していない。

**不変条件と構造**: snapshot 中の外部 Activation は、worker path resolve が返るまでは
scope admission の成否が不明なので、到着時点では archive conversion と bookmark open
を supersede しない。既存の StartupOpenPathResolvePending::owner = Activation を
未 admission の typed owner とし、同時に存在できない resolver だけを同 pending の
held_resolve_for_activation_admission へ Box で所有移動する。新しい App-level bool /
Option sentinel、時間窓、debounce、retry は追加していない。snapshot が非 active の場合は
拒否 gate が存在しないため、従来どおり到着時に即 cancel する。

archive worker の progress / message は通常どおり poll するが、pending_nav /
pending_direct_nav 等の completion payload は Activation owner が未解決の間は typed state
内に保持する。bookmark の media seek / book page landing も同じ owner predicate で保持する。
結果は破棄しない。Activation が current snapshot scope 外なら held resolver と timeout
clock を復元し、archive / bookmark completion を通常経路へ戻す。scope 内なら既存の
claim_open_request_owner がその時点で初めて旧 owner と cancel token を終了する。
bookmark-owned converted cache ZIP は実装 alias なので、scope 判定は cache path ではなく
BookmarkOpenRequestOwner::target の source identity を用い、OR で範囲を拡張しない。

**拒否時 effect**: Activation は gate 前に folder history、fs navigation lock、
pending_auto_fs_open、bookmark view state のいずれも変更しない。したがって拒否は toast
だけを出し、通常 navigation 用 reject helper の stale auto-fullscreen clear は行わない。
held archive state が持つ nav_history_rollback / deferred fs lock も消費せず、拒否後の通常
completion または後続の明示 cancel に同じ owner のまま委ねる。

**回帰証明と mutation**: admitted_snapshot_activation_holds_stale_archive_bookmark_completion_until_supersede
は未解決中の stale completion が main surface へ着地せず、admission 後に旧 archive /
bookmark が終了することを固定する。refused_snapshot_activation_releases_held_archive_bookmark_completion
は範囲外拒否後に同じ conversion と bookmark が cache ZIP open / page wait まで完了することを固定する。
refused_snapshot_activation_resumes_held_bookmark_resolver と
snapshot_activation_holds_bookmark_landing_polls_until_admission は resolver、media、book の
各 completion owner を固定する。各 gate / defer / held-owner adoption の1行 mutation で
対応テストが独立に失敗する。

**以下は解消前の監査記録であり、現在形の未対応警告ではない:**
⚠ **2026-08-27 追記 — 範囲の説明が不正確だった**: この修正が覆うのは UI producer の claim 入口だけで、**外部 Activation は覆えていない** ([startup_ops.rs](../src/app/startup_ops.rs) が path 解決と scope 判定より前に無条件で変換を cancel する)。backlog §1.133 として起票。単に削除すると早期 cancel が防いでいた race が戻るため、Activation に request ownership / 世代を持たせ scope admission の後で supersede を確定させること。

**回帰証明と mutation**: 両 claim 入口で進行中 archive request と cancel token、別テストで未解決 startup
owner と競合 bookmark owner が拒否後も生存する。RAR は current snapshot 外の generation swap 完了が
current folder / enumerate を変えず state Drop と nav lock cleanup を終える一方、scope 内完了は通常どおり
開く。`move_scope_preflight_below_claim`、`omit_rar_direct_completion_scope_preflight`、
`reject_all_rar_direct_completions_in_snapshot` の各 mutation で対応 assertion が失敗する。

**2026-08-27 RAR direct scope refusal で folder navigation history を request-owned snapshot へ復元
(backlog §1.132 follow-up、3aaa4659 が追加した refusal branch の gap):**

**触った範囲**: [src/ui_dialogs/archive_convert.rs](../src/ui_dialogs/archive_convert.rs) の
`pending_direct_nav` consume と scope-refusal cleanup、[src/app/tests.rs](../src/app/tests.rs) の
Navigation completion 回帰テスト。detached predicate、viewport / HWND / placement / focus / epoch、
context registry / mount、grid selection / paste / new-folder は変更していない。

**不変条件と判断理由**: Back / Forward と検索・タグ・レーティング内の container open は、実 open より
先に変更した history / drill stack の `FolderNavHistorySnapshot` を `ArchiveConvertState` に所有させる。
direct-read 完了が現在 snapshot scope から拒否された場合は open が成立していないため、cache load refusal、
dialog close、worker cancel と同じ `restore_folder_nav_history` で pre-click state に戻す。3aaa4659 は
`completion` と `deferred_fullscreen` を state drop 前に退避したが、この snapshot を退避しなかったため、
拒否だけ正しく行われて history が成功時の形に残った。新しい App-level state、時間窓、retry / repaint /
reset は追加していない。

**回帰証明と mutation**: `Navigation` + `Some(rollback)` の direct RAR completion を generation N から
N+1 へ差し替え、scope 外では current folder / enumerate を変えず back / forward stack が pre-click へ
戻ること、scope 内では通常どおり RAR を開き post-click stack を維持することを検査する。
`omit_rar_direct_scope_refusal_history_restore` は前者、`restore_rar_direct_history_unconditionally` は後者で
失敗する。ファイル内の state 終端を再監査し、復元すべき user close / worker cancel / cache load refusal は
既に同じ helper を呼び、navigation / activation supersede と bookmark / detached / sibling 専用終了は
rollback ownership を持たないため、ほかに同型の欠落はない。

**2026-08-27 terminal retire 時の context-owned producer 停止を bundle Drop へ集約
(利用者提示の ClaudeCode sweep と Codex の source inspection が一致。ClaudeCode review /
mutation check 完了。cancel 4 件を個別に抑す mutation で各テストが落ちることを確認済み):**

**触った範囲**: [src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の
`ViewerContextBundle::cancel_all_context_work` と `Drop for ViewerContextBundle`、
[src/app/tests.rs](../src/app/tests.rs) の pending 別 / bulk retire / sibling 非干渉テスト。
detached predicate、viewport / HWND / placement / focus / epoch、keep-alive backstop、overlay GPU、
grid selection / paste / new-folder は変更しない。

**不変条件**: context の terminal retire は caller が pause や `close_fullscreen` を先に実行したかに
依存せず、bundle が所有する thumbnail pool の cancel + 両 queue notify、tag prewarm、legacy seed、
metadata、converted archive cache paths、folder nav、folder pane open、全 final effect に加えて、
全 `fs_pending`、`details_meta_pending`、全 `comic_bake_pending`、全
`erase_inpaint_pending` の cancel token を立てる。`final_ai_pending`、
`local_adjust_pending`、`zip_enumerate_pending` は各 pending 型自身の Drop による停止を維持し、
bundle 側へ二重化しない。bulk ParkedLive retire と sibling context の停止境界も同じ規則にする。

**重大度と判断理由 (なぜ症状パッチではないか)**: P1 の thumbnail pool は condvar 待ちのまま
窓の開閉ごとに蓄積する thread leak だった。今回追加した4種は有限 one-shot worker なので、
receiver が無くても計算を終えて退出し、hang や蓄積は起こさない。ただし破棄済み context のために
CPU / GPU / AI を使い続け、最悪は orphaned MI-GAN が画像全体の tile 推論を完走する。
そこで caller 別の guard や retry を足さず、すべての retire 経路が必ず通る既存 owner の Drop に
停止責務を集約した。新しい App-level bool / Option、時間窓、debounce / grace / retry、repaint、
detached heuristic は追加していない。4 cancel 行をそれぞれ個別に検出するテスト、pause /
`close_fullscreen` を経ない bulk retire テスト、sibling の4 token が未変更であるテストを持つため、
§2 の context ownership 境界修正であり leak 対策用の過剰な lifecycle machinery ではない。

**2026-08-26 ★固定に残っていた context ownership / index-space 同期の補完
(利用者指定の構造修正、Codex 実装。ClaudeCode review / mutation check 完了):**

**触った範囲**: [src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の
`ViewerContextBundle` mount / fork policy、[src/app/snapshot_ops.rs](../src/app/snapshot_ops.rs) と
[src/snapshot.rs](../src/snapshot.rs) の snapshot 交換境界、対応する回帰テストと
viewer-context audit allowlist。detached predicate、viewport / HWND / placement / focus / epoch、
keep-alive、overlay GPU、grid selection / paste / new-folder は変更しない。

**不変条件**: rating filter の一時解除 anchor と Ctrl+S / Ctrl+G の synthetic subfolder
restore payload は、それを読み書き・consume する snapshot と同じ `ViewerContextBundle` が所有する。
live-media fork は snapshot / top-level state と一緒に複製し、fresh / materialized physical context は
`None` から始める。`dismiss_snapshot_without_restore` は canonical `return_to` がある限り unused
fallback を `take()` しない。items の直接交換では、位置対応する `image_metas` も capture / swap /
restore し、generation bump 後に旧 Details metadata worker を cancel、旧 prewarm indices を破棄して、
最終 `visible_indices` から `details_order` を再構築する。activate と at-origin deactivate の両方向、
および snapshot list 復帰を同じ規則にする。

**判断理由 (なぜ症状パッチではないか)**: Group A は per-context operation が consume する state の
owner を既存 bundle の mount / retire 境界へ揃え、Group B は `items` と平行な state を既存の
capture → swap → generation bump → invalidate → restore lifecycle に参加させた。新しい App-level
bool / Option、時間窓、delay / debounce / grace / retry / repaint、detached heuristic は追加していない。
各 mutation (`rating_filter_suppressed_at` を App-global に戻す、search restore の先行 `take()` を戻す、
`image_metas` subset を外す、Details rebuild を外す) を個別に検出するテストを持つため、§2 の
所有境界修正であり症状 guard ではない。

**2026-08-26 `ViewerContextBundle` の production Drop 復元
(ClaudeCode / Codex 双方が既存 ownership 契約の構造的復元と合意):**

**触った範囲**: [src/app/viewer_context_registry.rs](../src/app/viewer_context_registry.rs) の既存
`Drop for ViewerContextBundle` から誤って追加された `#[cfg(all(test, windows))]` を除去し、
Windows production compile 時の明示 `Drop` trait bound 証明を追加した。
[tools/viewer_context_audit/src/lib.rs](../tools/viewer_context_audit/src/lib.rs) の A4 exact-surface
にも `#[cfg(windows)] impl Drop` を正規形として固定し、同じ test cfg 事故の fixture test を追加した。

**不変条件**: viewer context の破棄は production でも context-owned `cancel_token` を立て、通常 / heavy
worker queue の condvar を両方起こし、tag prewarm / legacy seed / metadata / converted archive cache paths /
folder nav / folder pane open / 全 final effect の pending work をその context だけ cancel する。

**判断理由 (なぜ症状パッチではないか)**: `2918e639` は context read view の導入 commit であり、
既存 teardown の意味変更を伴わず Drop の直前にだけ test cfg を追加していた。新しい状態、detached 述語、
viewport 経路、待機・retry・時間窓は追加せず、出荷済みの context ownership / teardown 契約を production
へ戻す修正である。本番 compile proof は明示 Drop が消えれば型検査で失敗し、A4 は正規形から cfg を
変更しても失敗するため、テストだけが teardown を持つ状態を再発させない。

**2026-08-26 native video の固定16ms repaint pump 撤去 = backlog §1.122
(ClaudeCode / Codex 双方が完全な Direction A を構造的修正と合意):**

**触った範囲**: [src/app.rs](../src/app.rs) `poll_video` の native presenter 常時 pump、
[src/video/mod.rs](../src/video/mod.rs) `VideoPlayer::tick` の native 16ms return、native event /
worker completion wake、CH/BM 境界 deadline、detached host HWND registration / adoption / watcher
repair 後の ROOT one-shot wake。`find_visible_thread_window_matching_rect`、keep-alive backstop、
native window pump の focus / placement / epoch reducer は変更しない。

**不変条件**: native event は唯一の `NativeOutputEventSender::send` から
`request_repaint_of(ViewportId::ROOT)` で起こす。時間・位置で決まる仕事は、それぞれの既存 owner が
stuck seek / EOF quiet / placement timeout / resume save / preparing HUD / CH-BM境界の正確な残り時間を
one-shot として返す。host 再親付けは実際の HWND generation 変更だけが起こし、別の
ParkedLive / detached context を mount・変更しない。準備済み paused native video は予約ゼロ。

**判断理由 (なぜ症状パッチではないか)**: 16msを延長・detached時だけ間引き・viewport paintを
skipする修正ではなく、入力イベントと期限の所有者を明示して固定 cadence 自体を除去した。
新規 App bool / Option、時間窓、grace、debounce、retry は無い。EOF の旧「3 tick」は cadence に
依存しない実時間48msへ意味を固定し、CH/BMは既知境界へ直接起こすので最大16msのovershootも減る。
host change wake の sibling 非干渉を含む回帰テストで context ownership を固定する。

**2026-08-26 native video egui overlay の process-lifetime wgpu device epoch 共有 =
backlog §1.122 残り優先 2 (ClaudeCode / Codex 双方が構造的修正と合意):**

**触った範囲**: [src/video/native_presenter/overlay_gpu.rs](../src/video/native_presenter/overlay_gpu.rs)
を新設し、[src/video/native_presenter/render_core.rs](../src/video/native_presenter/render_core.rs) の
`NativeEguiOverlay` が process-owned `OverlayGpuService` の compatible / healthy `DeviceEpoch` を共有する。
[src/video/mod.rs](../src/video/mod.rs) は F12 placement switch の旧 core drop 計測を overlay / rest に
分割しただけ。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、
focus / placement / epoch reducer、keep-alive backstop、font atlas resync は変更しない。

**不変条件**: `OnceLock` は device 直置きでなく service cache manager を保持する。各 overlay は共有
Instance から Surface を先に作り、loss 未確定かつ Surface-compatible な epoch を選ぶ。通常 epoch は
1 個、multi-GPU の incompatible Surface または device loss 後だけ追加する。健康な epoch は最後の
presenter が閉じても process lifetime の強参照を維持し、Surface / Renderer / Context / DComp lease は
従来どおり presenter ごと。epoch の RwLock は configure を write、texture update から acquire / submit /
present までを read とする (理由は同時再生ではなく、`Drop for NativeVideoOutput` が join を
待たないために新旧 render thread が重なり得ること)。`Context::run` と tessellation は外に置く。device-lost callback は自 generation
の一方向 latch だけを立て、次の overlay construction が latched epoch を skip する。dead epoch を既に
持つ overlay は次 draw で terminal error。Surface Lost / Outdated / Timeout は epoch を invalidate しない。
D3D11 present device / immediate context は presenter ごとのまま共有しない。

**判断理由 (なぜ症状パッチではないか)**: F12 の待ちを非同期化・pre-warm・hidden presenter 維持・
delay / retry で隠す変更ではなく、Surface / Renderer / UI context の window lifetime と、Instance /
Adapter / Device / Queue の process lifetime を所有型で分離した。新規 App bool / Option、detached 分岐、
時間窓、recreate trigger は無い。lost epoch 非再利用、旧 generation callback の successor 非干渉、
configure / submission exclusion を純ロジック test で固定したため §2 に適合する。

**2026-08-26 ★固定による items index-space 交換時の viewer/session 所有権調停 =
backlog §1.125 (ClaudeCode / Codex 双方が構造的修正と合意):**

**触った範囲**: [src/app/snapshot_ops.rs](../src/app/snapshot_ops.rs) の
`activate_snapshot` と `deactivate_snapshot` の at-origin 直接復元だけ。現在 mount 中の
`ViewerContextBundle` が所有する fullscreen / media session / folder-nav / 派生 index と、
既存 owner stamp を持つ App-global native pending を、同じ items 交換境界で調停する。
detached predicate、viewport / registry / recreate、runtime / host ownership、geometry / focus、
`find_visible_thread_window_matching_rect` は変更しない。

**不変条件**: 交換前の `GridItem` から `snapshot_key_from_grid_item` の完全一致 key を取り、
同一 item が交換先にあれば live `FsCacheEntry` を generation bump 前に owner から退避し、
bump + invalidate 後に新 idx へ戻す。音声モード、VST shell、normalize、EOF / loop、marker、
native open/source/fast/tile pending も同じ owner のものだけを exact old→new 対応へ移す。
source-swap の `native_output` は pending 内で生存させ、`target_idx` を移す。miss は items 交換前に
正規 `close_fullscreen()` を通す。解除側は activation 時の idx ではなく、解除直前に実際に開いて
いる item を解決する。旧 generation を答える media-nav / marker worker は remap せず cancel し、
folder-nav / holdover は任意の一覧交換を越えさせない。別の active / ParkedLive context の pending
と App-global media index は owner fact が一致しない限り触らない。

**判断理由 (なぜ症状パッチではないか)**: `selected` が既に使う snapshot の正規 identity と、
`remove_items_batch` / pending completion が既に使う context owner stamp・idx/path validation を
items の wholesale swap に適用した欠落 lifecycle の補完である。新規 detached bool / Option、
時間窓、debounce、grace、retry、repaint、rect / HWND heuristic を追加しない。完全一致と prefix
owner lookup を混ぜず、mounted main / mounted detached / ParkedLive / promoted active / sibling parked
の ownership 行列を回帰テストで直接固定するため、§2 に適合する構造的修正である。

**2026-08-26 廃れた proxy の削除 = backlog §1.124
(ClaudeCode / Codex 双方が構造的修正と合意):**

**触った範囲**: [src/app/native_video.rs](../src/app/native_video.rs) の F12 arm と
`native_video_key_physically_down` / `NativeVideoKeyBlockReason::StaleDetachedToggle`、
[src/video/mod.rs](../src/video/mod.rs) の window event drain の述語切り出し。

**症状**: 別ウィンドウから F12 で main へ戻るとき、連打すると最初の何回かが無反応。
実機ログに `ignore stale native F12 toggle: os_down=false` が 1 セッション 7 件、
**切替完了の 390ms 後から 240〜300ms 間隔で 3 連続**。rebuild 直後に 1 回来る stale
再配送ではなく、人間の連打そのものだった。

**判断理由 (なぜ症状パッチではないか)**: 新しい状態・時間窓・分岐を**一つも足さない**。
2026-07-01 に入った物理 probe は、当時存在しなかった識別子の**代用**だった。
その識別子は **2026-07-30 の pump 分離** (`0cf4b6a9`) で入っている ——
`NativeVideoWindowEventSink` は host window ごとに epoch を焼き付け、render 側が
`window_event_belongs_to_generation` で落とす。つまり **古い代用判定を撤去して
既存の所有境界に戻す修正**であり、追加ではなく削除である。

F12 arm に届く `repeat=false` は、**現 HWND・現 epoch が生成した first-key-down** である:

| 軸 | 何が落とすか |
| --- | --- |
| 旧 presenter 由来 | `window_event_belongs_to_generation` (host ごとの epoch) |
| hold による auto-repeat | `WM_KEYDOWN` の previous-key-state (lParam bit 30) → 既存の `!key.repeat` |
| 切替中の押下 | `switch_native_video_viewer_presentation` の pending guard |

**Codex の提起で 1 点修正した**: 「旧世代 event は絶対に filter を通らない」は強すぎる。
旧世代がまだ current の間に通過済みの event はあり得る。ただしそれは `PlacementSwitched`
より前の sequence を持ち、bus は sequence 順に drain されるので、App は pending 中に処理して
既存の early-return で落とす。

**回帰テスト**: `window_event_is_accepted_only_for_the_current_presenter_generation`
(述語を表で 3 通り、述語を `true` に変異させて落ちることを確認済み) と
`native_video_f12_does_not_toggle_while_a_placement_switch_is_pending` (キー経路を通して
pending guard を固定)。既存の `native_video_f12_toggles_detached_viewer_mode` は
**probe 削除後に初めて意味を持つ** —— 旧コードでは `#[cfg(test)] { true }` で
probe を迷回しており、**この退行を 2 ヶ月近く隠していた**。

→ 憲法 §2 規則 5 の好例記述をこの実機ログで撤回した (一般原則は維持)。

**2026-08-23 手書き mount 18 箇所の helper 化 = R2e ステージ②-pre
(ClaudeCode / Codex 双方が構造的修正と合意):**
「bundle を holder から取り出す → App へ swap → 何かする → swap で戻す → holder へ戻す」
という**所有権移動の定型が 17〜18 箇所に手書きコピーされている**。正しい版は既にあり
([app.rs:16703](../src/app.rs:16703) `with_active_detached_viewer_context`、`catch_unwind` +
`resume_unwind` で panic 安全)。②-pre は parked 用の対 `with_paused_detached_context(window_id, f)`
を足し、**18 箇所** (active 9 / parked 9) を 2 本の helper へ寄せる。

- **変換する 18 箇所**: active = [19808](../src/app.rs:19808) / [27885](../src/app.rs:27885) /
  [27932](../src/app.rs:27932) / [28151](../src/app.rs:28151) / [28224](../src/app.rs:28224) /
  [28374](../src/app.rs:28374) / [28994](../src/app.rs:28994) / [30422](../src/app.rs:30422) /
  [54322](../src/app.rs:54322)、parked = [19844](../src/app.rs:19844) / [27892](../src/app.rs:27892) /
  [27951](../src/app.rs:27951) / [28170](../src/app.rs:28170) / [28232](../src/app.rs:28232) /
  [28398](../src/app.rs:28398) / [29017](../src/app.rs:29017) / [30430](../src/app.rs:30430) /
  [54329](../src/app.rs:54329)。
- **変換しない** (mount-and-restore ではない): park ([38344](../src/app.rs:38344) /
  [42556](../src/app.rs:42556))、終端 close / teardown ([38583](../src/app.rs:38583) /
  [39457](../src/app.rs:39457))、activation の恒久移動 ([40155](../src/app.rs:40155) /
  [41048](../src/app.rs:41048))。parked-live poll ([39830](../src/app.rs:39830)) は
  mount-and-restore だが close-after-poll と結合しているので**②-d へ送る**。
- **挙動の差は 1 つだけ**: mount 中の closure が panic したとき、押しのけられた bundle が
  drop されずに戻る。panic 自体は `resume_unwind` でそのまま伝播するので**何も握り潰さない**。
  今日は drop → `Drop for ViewerContextBundle` ([app.rs:2743](../src/app.rs:2743)) で
  その context の worker pool が cancel される。**既に致命的な事象の巻き添えが減るだけ**である。
- **なぜ症状パッチではないか**: guard / delay / retry / 追加 repaint / 一括 reset /
  silent fallback を 1 つも足さない。R2e が集約しようとしている primitive の複製を 18 個消す。
  panic 安全は目的ではなく、**既に正しい形を使った結果**である。②-d では
  「取り出せなかったので飛ばす」分岐も 1 箇所へ集まり、そこが `residence()` の match になる。
- **Codex が付けた等価性の制約 2 件** (指示書に反映済み):
  1. [28398](../src/app.rs:28398) の `window_index` + `window_id` の検証を維持すること。
     window_id だけで引くと、index がずれた context に対して**今は捨てられている結果が
     適用されてしまう**。identity の是正はステージ④の担当。
  2. [19844](../src/app.rs:19844) の `native_video_parked_live_input_window_id` は
     **mount 中の closure の内側**で立てること。
- **helper に `native_video_parked_live_input_window_id` を入れない** (双方合意)。あれは
  parked-live の入力 / メディア方針であって汎用の residence ではない。汎用化すると
  metadata import や cache 保守の mount 中に入力フィルタ・HUD・activation・メディア所有権が
  変わる。汎用化は②-d で `residence()` として行う。
- 補足: active 側 helper は `detached_viewer_main_history_suppression_depth` を一時的に上げるが、
  変換対象 9 本の本体からその読み手へ到達しないことを Codex が確認済み (追加の差は出ない)。
- **憲法チェック**: 1 rect 捕捉に触れない / 2 recreate トリガを作らない / 3 App に新しい
  bool・Option を足さない / 4 placement の保存先を作らない / 5 時間窓を使わない /
  7 範囲は上の列挙どおり / 8 既存テストを削除・弱体化しない。
- 指示書: [detached-rework-stage-r2e-2pre.md](detached-rework-stage-r2e-2pre.md)。

**2026-08-20 keep-alive backstop の所有権 (ClaudeCode / Codex 双方が構造的修正と合意):**
`render_active_detached_viewport_backstop` ([ui_fullscreen.rs](../src/ui_fullscreen.rs) 12740 付近) が
**mount の外**で走り、**App にマウントされている別 context の状態から detached window の内容を
組み立てていた**。題の index は `self.fullscreen_idx.unwrap_or(0)`、題そのものは `self.items[..]`、
live texture も `self.fullscreen_idx` と App 上の cache から解決していた。

- **実機ログの証拠** (利用者、2026-08-20)。動画ウィンドウ (session 6, hwnd 0x3c1a2c) の 1 フレーム:

  ```
  frame=25216 source=keepalive_backstop session=Some(6) hwnd=0x3c1a2c
    fs_idx=0 items_gen=4 items_len=785 main_fs_idx=None
    computed="（成）だれにもいえないコト…pdf - mimageviewer"   ← PDF の名前
    os="【東方Full Flavor】Petaverse….mp4 - mimageviewer"
  frame=25217 source=active_render session=Some(6) hwnd=0x3c1a2c
    fs_idx=59 items_gen=8 items_len=167
    computed="【東方Full Flavor】Super Rabbit….mp4 - mimageviewer"   ← 正しい
  ```

  利用者の再現条件とも一致する: **他のウィンドウがアクティブな間は backstop だけが描くので
  題が別 context のものになり、動画ウィンドウを再びアクティブにすると `active_render` に戻って直る。**
- **変更**: backstop も所有 bundle を通してから組み立てる。**3 分岐**にした:
  bundle が `Some` なら mount して実行 / `None` かつ active session が alive なら
  **App が既に所有者なのでそのまま実行** / owner の bundle が本当に消失しているなら sibling を描かない。
  **`None` に「mount 中で take 済み」と「別 bundle を持たない直マウント経路」の 2 つの正規な意味が
  ある**ことは Codex のフェーズ 1 指摘で判明した。無条件に mount helper で包む当初案は誤りだった。
- **採らなかった案**: 題と `resolve_fs_display_tex` だけを bundle 直接参照へ変える案。holdover の
  一方向ラッチ、processed / edit / conceal / local-adjust / animation cache、thumbnail 判定、
  generation 付き描画資源を取りこぼし、同種の漏れを再生産する (双方合意)。
- **費用**: `alive_wanted` / frame marker / first-host の判定は mount の**前**に評価するので、
  **backstop が実際に必要なフレームだけ** mount/unmount が 1 往復増える。
- **憲法チェック**: 3 抵触なし (既存の `Option` と mount helper だけで振り分け、新しい state を
  足さない) / 5 抵触なし (alive session・frame marker・HWND registry・既存 content state で判定し、
  時間窓を使わない) / 7 範囲内 / 8 既存 104 本を維持。
- **今回あえて直していない**: `fullscreen_idx=None` のとき題が item 0 へ fallback する
  ([ui_fullscreen.rs](../src/ui_fullscreen.rs) 12791)。今回の cross-context 問題とは別件であり、
  同時に触ると範囲が混ざる (憲法 7、Codex の指摘)。
- **リワーク側への申し送り**: 分類は BA-5 / K1 の「複数描画入口・複数 context」seam。今回は
  **現行 K0 の入口を owner-correct にする限定修正**であって K1 (単一描画入口) を完成させるものではない。
  K1 を設計するとき、backstop がこの 3 分岐で何を必要としていたかを出発点にできる。

**2026-08-20 サムネイル結果の所有権 (ClaudeCode / Codex 双方が構造的修正と合意):**
mount 中の active detached context がサムネイル worker の結果を
`drain_thumb_results_discard` で読み捨てていた ([app.rs](../src/app.rs) 40392 付近)。
根拠は「detached はグリッドを描かないので表示する場が無い」だったが、**その後に入った
pass-through rendition (ページ送り連打時の代役表示) が、グリッドではなくフルスクリーン側で
サムネイルを消費する**ようになったため、前提が失効していた。

- **実測** (利用者実機、2026-08-20): `passthrough_unavailable` が **12,773 回** (理由はすべて
  `thumbnail_not_loaded`)、代役を要求した sequence が **2,424 個**、実際に代役で描いた回数は
  **0 回**。`page_turn_decision` の paint mode は 100% `materialized`。
  **別ウィンドウでは連打の軽量化が一度も成立していなかった。**
- **変更**: 捨てるのをやめ、**所有 context 自身の `poll_thumbnails` に処理させる**。
  producer と consumer の間に guard / retry / 時間窓を足すのではなく、結果を持ち主の
  既存 reducer へ戻す変更なので、所有境界での構造的修正である。
- **同時に決めたこと**: グリッドを描かない context では **keep 外 Video を強制テクスチャ化しない**、
  **auto-aspect を回さない**。`poll_thumbnails` は Video を keep 範囲外でも常にテクスチャ化し、
  末尾で `maybe_apply_auto_aspect` を呼ぶが、どちらもグリッド用の政策であり、代役のためだけに
  poll する context には消費者が居ない (代役が要求する `thumb_pixels` は Image / ZipImage /
  PdfPage のみ保持で、Video は対象外)。区別は**呼び出し時の型付き consumption policy** で行い、
  **App に新しい bool / Option を足していない** (憲法 3)。
- **憲法チェック**: 3 抵触なし (App state を増やさない) / 5 抵触なし (判断材料は channel 受信・
  generation・index・keep_set であって時間ではない) / 7 範囲内 (panorama、一般の auto-aspect、
  他の detached lifecycle 不具合は触れていない) / 8 既存 104 本を維持。
- **リワーク側への申し送り**: 「グリッドを描く context」と「代役のためだけに poll する context」の
  区別は、R2 で `DetachedWindowRuntime` に状態を集約するときに **consumption policy として
  型に載せ直せる**。現在は呼び出し時引数なので、状態化する場合はここを起点にすること。

**2026-08-02 利用者仕様変更により撤回:** remote video は fullscreen player / native presenter を
使わず、streaming UI state が headless player を所有する構造へ変更した。このため増分 13 の
`FullscreenEguiMediaSurface::RemoteStreaming`、owner-scoped presenter hide、専用 snapshot を削除し、
`src/ui_fullscreen.rs` / `src/app/native_video.rs` の述語は増分 13 より前の music-only 条件へ戻した。
remote start は detached / viewport / presentation を選択も変更もせず、既存の remote-session modal
だけを表示する。新しい detached bool / Option、viewport ID / runtime / host lifecycle、geometry /
focus、delay / retry は追加していない。これは表示上の症状 guard ではなく、remote decoder の owner
を fullscreen context から remote session context へ移したことで detached seam 自体を不要にした変更。

**未修正の実機観測 (2026-08-09):** 静止画 fullscreen で mIV 以外のプロセスの窓が
foreground のままになる環境では、タッチの primary start ごとに既存 focus reclaim が
`SetForegroundWindow` を試みても foreground が移らず、同じ試行が継続する。利用者には別窓の
ちらつきとして見える。これは focus / foreground machinery と detached-rework 凍結範囲の問題なので、
touch Phase 3 Step 3g は相関済み touch canvas gesture へ primary 抑止を適用しない修正だけを行い、
focus claim、debounce、viewport / detached predicate には変更を入れていない。後続リワークで
foreground ownership を扱う際の観測として残す。

**未修正の報告 (2026-08-31、BA-7 系):** 補正レイヤーの進行中編集
(`local_adjust_shape_drag` / `local_adjust_canvas_drag` / `local_adjust_mask_brush_stroke` と
それぞれの `*_before_layers`、および 2026-08-31 に追加した `local_adjust_shape_key_edit`) は
**App-global**である一方、対象の文書 `local_adjust_page_layers` は `ViewerContextBundle`
所有で swap される。detached の描画後にメイン context へ戻ってから確定が走ると、
確定は「いま mount されている map」を `fs_idx` だけで引き直すため、**detached 側の編集が
未保存のまま、同じ index のメインページを保存 / 削除し得る**。文書が見つからない場合は
空として扱うので、削除に化ける経路もある。

これは R-07 (b) の作業 (`368499d9` / `9ccbb934`) が**作った**ものではない。3 つの既存
ジェスチャが元から App-global で、新しいキー編集セッションが同じ形を踏襲している。
凍結ルールに従い**症状パッチを入れず報告のみ**とする。直すなら、保留を bundle 所有へ
移すか、保留が `fs_idx` ではなく context + page key + items generation を持ち、確定時に
「積んだときと同じ文書か」を検証する形になる。4 つとも同時に動かす必要がある
(1 つだけ直すと非対称が増える)。指摘元は Codex レビュー、詳細は
[briefs/local-adjust-ownership-progress.md](briefs/local-adjust-ownership-progress.md)。

| 日付 | 変更 | 触れた範囲 | 合意の根拠 |
| --- | --- | --- | --- |
| 2026-12-21 | 補正パネルのカラー化「このページの色味」の最後の表示値を viewport ごとの egui temp に保持 (Id = 固定名 + viewport_id、ページ識別 item_id・items_generation・idx と p95 を1件) | `src/ui_adjustment_panel.rs` の表示だけ。合成・判定・保存、detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、`ViewerContextBundle` field、window lifecycle は変更なし | 表示専用の値をその表示を所有する viewport に置く構造で、detached 専用分岐・delay / retry / repaint を追加しない。Astra が §2 に適合する構造的修正と判断し、設計担当 ClaudeCode も同意 |
| 2026-09-23 | passive paged snapshotを、last-painted resource provenanceとcapture-time exact typed placementを一体で消費するconsumerへ補完 | `src/app.rs` の既存 active snapshot captureと holdover typed owner、`src/ui_fullscreen.rs` の既存 display-unit capture / frozen-page DTO / paged bake / passive painter、`src/app/tests.rs` の mount → park → deposit → remount、左右singleton、Z active/aiming single、Z doubleのfit/zoom/gap、index再利用中の旧source/post-filter、free-rotation/clip/visible-source UV回帰、display / §1.218文書。`ViewerContextBundle` field、detached predicate、viewport ID / registry / recreate、runtime / host / window placement owner、focus、window lifecycle、delay / retry / repaint は変更なし | preferenceはordinary registry transactionの245 field中1 fieldとして保持され、remount後に戻っていた。直接の症状はpassive producerがendpoint singletonを捨て`Center`へ落ちること。同じ境界の横断確認で、Z / ZipPlaの`ResolvedDisplayPlacement`とnavigation/source-reload holdoverの旧resource provenanceもcurrent stateから再導出される欠落を確認した。snapshot ownerがlast-painted `Holdover / Live`をread-onlyで選び、resource unitへpainted placement（無ければcanonical）を合成する単一`CapturedPagedDisplayUnit`へ統合。1/2 pageとも同じlive transform/fit/gap/UV/clip/post-filter規則でbakeし、通常liveのCenter/OFF/landscape direct pathは維持する。park terminalより前にcaptureし、設定や縦横をpassiveで再判定しない。新しいstate、predicate、症状guardではなく、既存canonical/painted display unitの未接続consumerとresource ownerを同じownership境界へ揃える構造修正として§2に適合 |
| 2026-09-09 | fresh traceで標準raw XButtonをAHK変換経路から分離し、Extra1 / Extra2の6種seekだけにcontext-owned長押し反復を追加 | `src/video/native_window.rs` / `hud_window.rs`のtyped HWND owner・reported/capture-owned button・lossless UP terminal、`src/video/mod.rs`のoverlay後UP転送、`src/app/native_video.rs` / `gamepad_input.rs`のtyped dispatch・2-slot hold・event後tick、`src/app.rs` / `viewer_context_registry.rs`の既存bundle投影とsemantic terminal。detached predicate、viewport ID / registry / recreate、runtime / host ownership、placement / focus routing、window lifecycleは変更なし | 利用者のAHK無効実測でraw DOWN / UPが各receipt1回、holdも1組と確定。親と独立reviewerは、通常AtRestを同contextの保存形として継続し、retire / transfer / ParkedLive / close / source・placement・item交代をterminalにするtyped state ownerへ合意した。初回実行済み6 seekだけarmし、Windows cadence・1 frame 1回・no catch-up、複数button、capture失敗 / cleanup / overlay変化後UPをowner-level testsで固定する。App-global fallback、time debounce、scan0 / direct AppCommand discardを追加せず、AHK経路を別課題に保つため§2適合 |
| 2026-09-09 | 利用者の明示指示により、根因未確定を表示した検証用 build で動画の物理 Back / Forward / Middle ボタンへ小・中・大シーク 6 候補を再公開 | `src/ring_shortcut.rs` の既存 context-validity / availability policy、`src/app/gamepad_input.rs` の共有 `apply_mouse_button`、操作カスタマイズ UI と回帰テスト、入力計画・仕様・manual。native producer、receipt、WndProc、counter、repeat/release、focus、epoch/generation、detached predicate、viewport ID / registry / recreate、runtime / host ownership、placement、window lifecycle は変更なし | v3.7.0 の抑止は保存 schema ではなく候補 / 実行 policy だけで、利用者が未解決を承知した実機検証のため再公開を明示指示した。親と独立 reviewer は action-first / slot-first UI と共有 resolver を同じ正本から戻す限定 rollback に合意。時間 debounce、scan 0 一律破棄、hold/release 推測を追加せず、typed provenance trace が未取得で根因修正を表明しないため detached 症状 guard や lifecycle 変更ではない。main / F12 は既存の同一 App/context resolver を通る |
| 2026-08-30 | detached 静止画スナップショットの**貼り先と倍率**を、layout が対で返す 1 つの答えから取る (backlog §1.0e の最後の未達経路)。UV を取るためだけの transform は `Proportional` を宣言して二重の寄せをやめる | [src/ui_fullscreen.rs](../src/ui_fullscreen.rs) の `fs_image_draw_rect_for_size` → `fs_image_draw_geometry_for_size` (矩形単体 → `(rect, scale)`) と `detached_single_image_snapshot_layout` の戻り値、[src/app.rs](../src/app.rs) の `build_active_snapshot` から自前 `min()` の削除と UV 用 transform の `pixel_fit`、[src/gpu_lanczos.rs](../src/gpu_lanczos.rs) の回帰テスト。detached 述語、viewport ID / 登録 / recreate、runtime / host ownership、placement、focus routing、window lifecycle は変更なし | ClaudeCode が数値で再現 (子が貼る 1440 物理 px に対しリサンプラ出力 1439、`[1249,2272]` では 1438。DPI 125% / 150% でも同型)。原因は `resolve()` が丸め**前**の情報から決めた `total_scale` を捨て、丸め**後**の矩形から `min()` で逆算していたこと。Codex も source inspection で「情報を一度捨ててから復元しようとしているのが根因」と一致し、双方が構造的修正と合意 (R4 待ちは不要 — R4 は viewport / 描画入口の統合であって paint geometry 契約の前提ではない)。新規 App bool / Option、時間窓、retry は無し。旧実装と同じ再導出を戻すと落ちる回帰テストを追加し、**丸めてから比較しない** (0.44px のずれでも GPU はバイリニアを掛けるため)。Codex が指摘した Z モードの `Texels → Texels` 二重 resolve は別種 (貼り先と倍率が同じ transform 由来なので今回のボケではない) なので、backlog §1.0h として分離 |
| 2026-08-28 | F11 borderless と対になる restore placement の所有範囲を OS host instance から、同じ viewer content の detached presentation intent へ訂正し、F12 host migration で保持 | `src/app.rs` の borderless/restore write 境界と F12 toggle、`src/app/tests.rs` の通常・always-new media round-trip / builder / F11-off / write-path audit、backlog §1.139。builder、viewport ID / host registry、runtime placement、focus / activation、1.139 instrumentation は変更なし。新しい App state、guard、timeout、retry なし | Codex の修正前 unit 再現で、F12 OFF の `toggle_detached_viewer_mode_disabled` が `true/Some(...)` を `false/None` にし、`f12_to_non_detached` が重ねて clear する probe output を確認した。F12 は host runtime を terminal remove する一方、同じ viewer presentation intent を main に移送して再び detached へ戻す操作なので、host の寿命を intent の寿命にしていた所有境界が原因。真の viewer close、F11 OFF、genuinely new stable window の reset、別 passive window の adopt は intent の終了または owner 交代なので clear を維持した。症状を見て復元する guard ではなく、対の唯一の write path と terminal authority を正し、再生成 builder と F11-off consumer まで unit test で固定する構造的修正として §2 に適合すると Codex と ClaudeCode が合意 (ClaudeCode は F12 clear の復元 2 系統と builder の borderless 無効化の計 3 変異を独立に実行し、いずれも対応するテストが拒否することを確認) |
| 2026-08-27 | ParkedLive の HUD クリック分類器 `native_video_output_event_is_parked_live_hud_click_activation` から catch-all `_ => true` を撤去し、`NativeVideoOutputEvent` 77 variant すべてを網羅 match で分類した = backlog §1.132 (ClaudeCode / Codex 双方が構造的修正と合意) | [src/app/native_video.rs](../src/app/native_video.rs) の当該述語のみ。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、placement / focus、window lifecycle、activation 要求の生成・消費経路は変更なし。App state の追加なし、時間窓・guard・retry・repaint の追加なし | 実機ログ (`MIV_DETACHED_WINDOW_DEBUG=1`) で、描画経路が layout 変化のたびに出す `RequestSeekStripWindow` が「利用者の HUD クリック」と分類され、利用者が活性化した別窓を 13ms で降ろしていたことを確定。原因は個別イベントの登録漏れではなく **「未分類のイベント = 利用者のクリック」という open-world の既定**であり、シークストリップが 10 個足して 3 個しか分類されなかったのはその帰結。網羅 match 化は新 variant の分類をコンパイラに強制し、誤分類の発生境界そのものを閉じるため症状パッチではない。Codex は方針に同意したうえで一次分類案に 5 件の反例を出し (`TouchChromeLearned` は利用者タップ由来 / `CloseSeekStrip` は cause 依存で `HudHidden` は描画由来 / `SetVst3PanelPos` は自動 clamp でも発火 / `SetVst3PanelVisible` は producer 不在 / `TileColumnsDelta` は入力源が 2 つ)、ClaudeCode が全件を emit 元で裏取りして反映した。`CloseSeekStrip` は既存の `SeekStripCloseCause::is_user_dismissal()` を使うだけで payload 変更を伴わない。`TileColumnsDelta` の provenance 分離と、活性化要求の**寿命・順序**問題 (消費側が「まだ望まれている要求か」を問うていない) は §2 規則 7 に従いスコープ外とし、backlog §1.132 に残した |
| 2026-08-25 | R2e-2d で active_viewer_context_contains_video が registry 化と同時に mounted context まで含む意味へ広がり、detached video open の main-update poll を自己抑止した回帰を修正。active ID が現在 projected ではない場合だけ動画を検出する other_active_viewer_context_contains_video へ改名し、旧述語から継承した十一 caller を全数監査して同じ「別 context」意味へ移行 | src/app.rs の context predicate、main video poll 入口、pending index / tile / mode-switch / park / close / media-navigation ownership、src/app/native_video.rs の source-swap / mounted clear ownership、src/app/startup_ops.rs の bookmark handoff、src/app/tests.rs の main-update poll 到達テスト。viewport ID / registry transaction / runtime / host ownership、geometry / placement / focus、window lifecycle、pending field と既存計装は変更なし | 利用者のログ・source 分析と Codex の十一 caller / mounted・at-rest lifecycle 監査が、旧 holder 述語の意味は「App に投影されていない active context」であり、全 caller が current/mounted を別の条件または現在処理中の owner として扱う点で一致。guard / retry / delay / re-entrancy flag を足さず、projected identity との比較で residence を保つ ownership 修正である。修正前に production main-update 入口から pending poll に未到達する red を確認し、修正後は poll_native_video_open_pending 固有の host_not_ready 記録まで到達する回帰テストで固定したため、症状パッチではなく §2 に適合すると双方合意 |
| 2026-08-22 | backlog §1.106 の右ドラッグ中左ボタン取消を passive detached viewer にも通し、既存 `DetachedRightDragEventKind::Cancel` に typed reason `PrimaryButtonPressed` を追加。deferred / ParkedLive の window callback は右ドラッグ中の primary down をこの cancel として同じ sequence channel へ送り、owner reducer が既存 cancel を実行する。左 release による通常の passive window activation は維持し、選択 / open / viewer action へは再利用しない | `src/app.rs` の `DetachedRightDragCancelReason` と deferred callback capture、`src/ui_fullscreen.rs` の ParkedLive callback / 既存 passive right-drag reducer、callback・owner・activation tests。`Input` variant の field、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`ViewerContextBundle` field は変更なし | 利用者の再調査と Codex の全 producer 列挙が、backlog 作成後の §1.100 で passive start point が第 4 surface として増え、typed cancel channel だけが primary press を表現できない点で一致。利用者が §2 を確認し、既存 `Cancel { reason }` への reason 追加は新規 App-level detached bool / Option、時間窓、heuristic、rect 条件を作らず、入力を既存 owner cancel 境界へ流す構造修正であると明示的に同意。Codex も同じ理由で症状パッチではなく §2 に適合すると合意した。activation reducerへ cancel suppression を足さず、cancel と Windows 標準の activation が並立することをテストで固定 |
| 2026-08-22 | backlog §1.99 の ConvertibleArchive grid open を、probe / 変換前は main 所有の typed candidate、実体確定後は新しい detached context を作る destination intent として完結させた。直読み RAR、変換 RAR、RAR cache fallback、非 RAR 同期 cache hit、ZIP / PDF control の page-list 完了後にも main context 不変を回帰テストで固定 | src/app.rs の DetachedGridItemOpenPlan::ConvertibleArchiveCandidate、OpenRequestOwner::DetachedGridArchive、request sequence / stale arbitration、open_converted_grid_archive_in_detached_context と同期 cache-hit arm、src/ui_dialogs/archive_convert.rs の ArchiveConvertCompletionPolicy::DetachedGridArchive および direct / converted completion consumer、src/app/tests.rs。visibility 述語、show_viewport_* builder、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、R2e は変更なし | backlog §1.99 と docs/detached-rework-stage-archive-open.md の ClaudeCode 分析、Codex の source inspection が、誤りは完了先を Navigation に固定した request ownership にあり、RAR を ZIP descriptor に分類する問題ではない点で一致。要求 identity と completion policy が元アーカイブを保持し、確定した backing archive から ViewerContextDescriptor::Zip { archive_source_override: Some(source), .. } を作るため、別 context の main grid を後段で戻す guard ではなく request 作成境界の構造修正である。新規 detached bool / Option、delay / retry / repaint / reset / fallback を追加せず、フル機能ウィンドウの Navigation と ZIP / PDF descriptor を維持するので §2 に適合すると ClaudeCode / Codex 双方が合意 |
| 2026-08-21 | content identity A2 の検出 owner を main の通常物理フォルダ一覧に限定し、detached physical context では worker / 候補 state を作らない | `src/app/content_identity_detection.rs::is_physical_folder_listing` と、`src/app.rs::start_loading_items_inner` の既存 `detached_physical` projection。detached predicate は read-only で再利用し、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`ViewerContextBundle` field は変更なし | 正本 `docs/briefs/edit-identity-a2-detection.md` が smart folder / 検索 / archive 等を除く「その物理フォルダ一覧」だけを owner として確定し、Codex の source inspection でも A2 の size index / pending / A3 候補は App-global で detached bundle の context-owned resource ではないことを確認。detached 側へ App-global worker を発生させると別 context の folder change が cancel / apply するため、既存 typed `ViewerNavigationScope::DetachedPhysical` を開始境界の除外にだけ使う。新規 detached bool / Option、guard / delay / retry、viewport heuristic を追加せず、main Folder / detached / smart / search / ZIP / PDF の predicate test と generation + folder key の stale test を持つ ownership 境界の追加なので、症状パッチではなく §2 に適合する |
| 2026-08-20 | 修飾キー所有権の再設計の S0 (契約を型とテストで固定、挙動変更なし) と L1 (アプリのキーとホイールの所有権) に着手する合意。正本 `docs/briefs/modifier-ownership-design.md` 第 7 版 | S0 は型とテストのみ。L1 で触れる予定の範囲は入力キュー / attach / acquisition の owner (`src/key_input.rs`)、UI と presenter の dequeue / drain-complete producer (`src/lib.rs` の `WH_GETMESSAGE`、`vendor/eframe` の `about_to_wait`、`src/video/native_window.rs` の pump)、keymap の chord 照合と command fallback 3 箇所、固定キー経路とホイール消費側。ボタン / クリック / ドラッグ (L2) は含めない | Codex は、第 7 版の S0 および L1 が、入力キュー・attach・acquisition・drain-complete reseed を単一の typed owner に集約し、キー / ホイールの producer と consumer を同時移行して application command の egui modifier fallback を残さない根本修正であり、detached 専用分岐、時間窓、retry、reset、silent fallback を追加しないため、§2 の症状パッチには当たらず着手可能と合意した。ボタン / クリック / ドラッグの L2 はこの合意に含めない。7 周のレビューで却下された案 (プロセス全体 timeline の `GetMessageTime` 順序付け、`Unavailable` 時の前 epoch 保持、`Unknown` を not held、RAlt による LCtrl 抑制、marker fence、ポインタを `Current` 扱い、acquisition 時 seed、`about_to_wait` を空の証明とする) は同ドキュメントに理由付きで記録した |
| 2026-08-20 | 修飾キー所有権の再設計が実機の事実 2 件で止まっているため、StickyKeys latch 時の左右別 async / sync サンプルと StickyKeys flags を既存 probe の snapshot へ追加し、`claim_foreground` の attach span 内 4 点 (attach 直前 / attach 直後 / focus API 直後 / detach 直後) を記録 | `src/modifier_probe.rs` の snapshot (発火条件は不変)、`src/video/native_window.rs` の `claim_foreground` の attach span と、これまで捨てていた detach 戻り値の受け取り。detached predicate、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、foreground claim の分岐と API 呼び出し順、presenter lifecycle、input consume / dispatch / guard / keymap は変更なし。detach は `&&` の short-circuit で従来どおり attach 成功時のみ呼ばれる | 正本 `docs/briefs/modifier-observation-probe.md`。設計 (`docs/briefs/modifier-ownership-design.md`) が epoch 境界の seed 規則を決めるのに、StickyKeys の latch が物理サンプルへどう映るかと、transient attach が実際にキー状態を reset するかの 2 点を必要とし、どちらもコードからは決まらない。推測で決めると設計全体の下に推測が 入るため、観測を先に置く。detach 戻り値は記録のみで分岐を足さず (失敗時の扱いは設計側の決定)、repaint / guard / delay / retry / fallback も追加しないため、症状パッチではなく §2 に適合する診断追加 |
| 2026-08-20 | 修飾キー stale の再発を原因修正せず判別するため、raw input plugin で key / wheel / 既存 frame 相乗り heartbeat と、成立した対象 action の modifier snapshot を perf event へ追加 | `src/modifier_probe.rs` の全 viewport 共通 input hook、`src/app.rs` の `GridParentFolder`、`src/ui_fullscreen.rs` の通常 / embedded / detached 共通 `FsClearAdjust` / `FsBackToList` / `FsClose` / Esc close / wheel zoom action 地点、`src/lib.rs` の plugin install。detached predicate、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、input consume / dispatch / guard / keymap / rendering は変更なし | 正本 `docs/briefs/modifier-staleness-probe.md` の確定仕様と Codex の input producer / action consumer 確認が、現行 perf event には egui / OS modifier state の比較材料が無いという同じ観測欠落で一致。Event A の emit 条件を modifier 値から分離し、key event / wheel event / 既存 frame 上の 2 秒経過だけで決める。heartbeat 用の repaint、状態修正、guard / delay / retry / reset / fallback を追加しないため、症状パッチではなく §2 に適合する診断追加 |
| 2026-08-19 | backlog §1.96 のページ移動で、page renderer が描かない動画 / 音声を含む unit には `Display` navigation sequence を作らず直接着地 | `src/ui_fullscreen.rs::begin_fs_page_navigation_sequence` の通常 / embedded / detached 共通 target 構築境界と handler / state tests。detached predicate、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、native presenter lifecycle、input permit、`blocks_new_target()`、時間窓は変更なし | 正本 `docs/briefs/codex-video-target-wedge-brief.md` の ClaudeCode 確定分析と Codex の red test / producer・consumer 確認が、`Display` の唯一の retire producer は page renderer で、native presenter 所有項目を target にした sequence は閉じられないという同じ根因で一致。target page set の全項目を既存 `GridItem::has_page_data` で検証し、閉じられない request を ownership 境界で作らない。guard / delay / retry / timeout / reset / fallback、detached 専用 state を追加せず、画像→動画→画像の handler flow と画像→画像の atomic sequence を回帰テストするため症状パッチではなく §2 に適合する構造修正である |
| 2026-08-19 | backlog §2.6 の未再現ダブルクリック調査で、明示 archive open の自動 fullscreen 要求から最初の実描画 display unit までを同じ perf 相関 id で記録 | `src/ui_fullscreen.rs::emit_fs_paint_for_display_unit` の通常 / embedded / detached 共通 paint 完了地点と、`src/app.rs` の明示 grid open 由来 RAR/ZIP 列挙 lifecycle。既存の解決済み `trace_pages` を read-only で観測するだけで、detached predicate、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、presenter lifecycle、`ViewerContextBundle` field、描画 source 選択は変更なし | 正本 `docs/briefs/codex-doubleclick-diagnostics-brief.md` が未再現のため症状修正を禁じ、accepted 後の archive request / 自動 fullscreen paint を同じ id で判別する計装だけを指定。Codex の producer / consumer 確認でも共通 display-unit paint が実描画を保証する既存 ownership 境界であり、別 viewport 推測や detached 分岐は不要と確認した。新しい guard / delay / retry / repaint / fallback を足さず、性能ログ ON 時の有界イベントを追加するだけなので症状パッチではなく §2 に適合する診断追加 |
| 2026-08-19 | `VideoAdjustSlot1..10` の順序付き action 一覧を単一 owner に集約し、native / egui の両動画 key 経路から既存 slot load へ dispatch | `src/keymap.rs` の `VIDEO_ADJUST_SLOT_ACTIONS`、`src/app/native_video.rs` の既存 native key mapping と typed source 診断、`src/ui_fullscreen.rs::handle_video_input` の egui mapping、handler-level tests。既存の `video_audio_mode_hides_native_presenter_for` を読込可否に再利用しただけで、detached predicate、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、presenter lifecycle、時間窓は変更なし | brief の ClaudeCode 分析と Codex の pre-fix handler test が、可視 presenter へ届く同じ `FsVideo` action の egui mapping だけが欠け、slot 一覧も native 内へ閉じていたことを同じ根因として確認。新しい state / predicate / guard / delay / retry / fallback を足さず、一覧を keymap owner へ移して両 consumer を同じ配列に合流した。通常動画 / hidden 音声モード / VST-visible 音声モード / modal 未消費 / 空 slot と一覧完全性を回帰テストで固定した構造修正であり、症状パッチではなく §2 に適合する |
| 2026-08-18 | `VideoToggleAudioMode` の意味を単一 helper に集約し、native / egui の動画・音楽入力から既存の VST exit / 音声モード exit / enter 遷移へ dispatch | `src/app/native_video.rs` の既存動画→音声遷移と native key / HUD event、`src/ui_fullscreen.rs::handle_video_input` と既存音楽ビュー key 分岐、handler-level tests。detached predicate、viewport ID / registry / recreate、runtime / host ownership、geometry / placement / focus、presenter生成・破棄、時間窓は変更なし | brief の ClaudeCode / Codex 事前合意と実測どおり、欠けていた action→既存遷移 mapping を補い、経路ごとに分裂していた意味を一つの owner へ移した。VST 表示中は `fs_music_view_active == false` になる反証を 3 分岐の最優先条件として取り込み、`AlreadyActive` を排他に使わない。新しい状態・述語・guard・delay / retry / fallbackを追加せず、通常動画 egui、通常動画 native、音声モード egui、VST native、egui repeat と既存画像 ownership を handler level で固定したため、症状パッチではなく §2 に適合する |
| 2026-08-17 | アニメーション展開の進行表示を先読み後の昇格専用から、現ページの初回 `Display` / `AnimationPromotion` 共通の in-flight projection へ統一 | `src/app.rs` の既存 typed `FsLoadPurpose` と context-owned `fs_pending` / upload backlog、`src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通右上 status 描画。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`ViewerContextBundle` field、worker cancel / stale 判定は変更なし | 利用者提示の確認済み原因と Codex source inspection が、初回 `Display` も `FullFrames` なのに開始時刻 projection だけが昇格 variant に限定されていた不一致で一致。新規 bool / Option や別 progress owner を作らず、同じ typed request variant が開始時刻を所有する。150ms は従来どおり提示だけの gate で競合判定には使わず、静止画専用形式を除く current item と既存 in-flight owner の一致をテストする表示修正なので、症状パッチではなく §2 に適合する |
| 2026-08-17 | §1.91 の `original_preview` blocker を原因修正せず判別するため、frame-local memo の評価順・cache hit・評価時 / blocker 時 sequence 値を1秒集計の perf eventへ追加 | `src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 original-preview memo / page-turn blocker と read-only perf probe。診断 rate state は viewport key で分離。detached predicate、navigation sequence、holdover、pass-through、先読み、描画 / 入力分岐、`ViewerContextBundle` fieldは変更なし | 利用者が候補 (a)/(b) を修正前にログで判別するよう確定し、Codex source inspection でも active 値だけの memo では評価順を復元できないことを確認。frame / pass / call order と既存 typed sequence projectionを観測するだけで、guard / delay / retry / reset / fallback を追加しない。1秒 heartbeat は調査信号が0件でも出し、抑制条件を調査対象へ依存させないため、症状パッチではなく §2 に適合する診断追加 |
| 2026-08-17 | §4.2 の音声モード Z 計装を、実ログで `Z:down` 観測済みの fullscreen event summary 直後へ追加し、`handle_fs_key_input` 前の全 guard と viewport / pass を無制限記録 | `src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 viewport closure の既存 `[fs-key] source=fullscreen` 地点。既存 rate-limited `exit key diagnostic` は維持。key consume / KeyAction / dispatch、audio-mode enter / exit、detached predicate / viewport ID / runtime / host ownership / focus lifecycleは変更なし | 利用者提示の実ログが下流診断では Z frame を捕捉できない事実を確定し、Codex source inspection でも event summary と handler 呼出しの間が唯一の確実な read-only 観測点と確認。source-side `Z:down` ごとの snapshot だけを追加し、入力 eligibility や処理順を変えず、rate limit / 時間窓 / fallback も導入しないため、症状パッチではなく §2 に適合する診断追加 |
| 2026-08-17 | navigation sequence が新 target を block している間は元画像ホールドを適用せず、sequence 終了後の静止表示では従来どおり effective `FsOriginalPreviewHold` を適用 | `src/ui_fullscreen.rs::original_preview_active` の通常 fullscreen / embedded / detached 共通述語と unit tests。既存 `fs_navigation_sequence_blocks_new_target()` の read-only projection だけを再利用し、detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`blocks_new_target()` caller、先読み窓、pass-through 条件は変更なし | 利用者提示の確定済み ClaudeCode 実測・機構分析と Codex の source inspection が一致。sequence 進行中に画面を所有するのは現ページでなく補正済みの previous holdover なので、「現ページの元画像を見せる」契約はその時点では成立しない。静止確認用途という利用者判断を、再割り当て可能な chord でなく既存 typed sequence の事実から導出する。新規 bool / Option、時間窓、delay / retry / fallback、detached 専用 guard を追加せず、再割り当てした hold の in-flight false / idle true を直接テストする共有表示 ownership 修正であるため、症状パッチではなく §2 に適合する |
| 2026-08-17 | fullscreen canonical decode のアニメ方針を typed `FullFrames` / `FirstFrameOnly` へ統一。先読みは全形式の第1フレームだけを context-owned `fs_cache` に保持し、現ページ化で同じ idx の全フレームへ非同期昇格する。archive entry の GIF / APNG も WebP と同じく再生対象にした。昇格中は in-flight 状態から右上3段目の進捗を描く | `src/canonical_image_loader.rs`、`src/fs_animation.rs`、`src/app.rs` の既存 fullscreen load / `ViewerContextBundle` 内 cache・pending・upload backlog、`src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 toast 描画チョークポイント、remote AI canonical caller と回帰テスト。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、新規 `ViewerContextBundle` field、サムネイル経路は変更なし | 正本 `codex-animation-prefetch-policy-brief.md` の確定済み利用者方針と source inspection が、先読みでも WebP 全フレームを展開する一方で archive GIF / APNG を静止扱いする非対称を根因として確定。load purpose と static animation state を bool でなく typed enum にし、worker / backlog の items generation + target idx で stale を拒否する。描画元は第1フレームのまま維持し、全フレーム完成時だけ同画素の第1フレームを持つ `Animated` entry へ差し替える。150ms は提示判断だけで競合解決には使わず、detached 専用分岐、delay / retry / fallback、別 cache owner を追加しないため、共通 context owner の構造修正として §2 に適合する |
| 2026-08-17 | fullscreen navigation target の readiness source を、その frame の描画 source と一致させた。`fs_display_bypasses_final_pipeline` が true の元画像表示 / 分析モードは target 全ページの raw `resolve_original_preview_tex`、false の通常表示は従来の加工済み source を要求する。OS キー状態は frame-local sample を producer gate / readiness / draw で共有 | `src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 navigation sequence resolver と unit tests、`docs/display-pipeline.md` の atomic display-unit 契約。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`ViewerContextBundle` field、`blocks_new_target()`、通過表示 blocker、AI producer は変更なし | 正本 `codex-original-preview-readiness-brief.md` の ClaudeCode 分析と Codex の source inspection が、raw を描く frame で readiness だけが AI + カラー化済み source を待つ ownership 不一致を同じ根因として確認。機能固有の block 迂回や時間窓を足さず、既存の共通 bypass 述語から描画・待機対象を導出し、raw 不在は `Awaiting`、見開きは両ページ `all` を維持する。bypass / 通常 / raw 不在 / analysis / spread atomic の回帰テストと、§1.88 の4本・既存 atomic test を無修正で固定した構造修正なので §2 に適合 |
| 2026-08-17 | fullscreen navigation sequence の描画所有元を texture id 包含から推測せず、ページごとの typed `Live` / `Holdover` provenance を選択元から trace / retire 判定へ伝播。見開き 1 ページずらしで previous / target が共有するページも、実際の live 描画なら target 提示として扱う。previous capture は target anchor 更新後の mutable pairing ではなく直前の実描画 layout を優先 | `src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 display-unit source、trace、sequence observer、spread-shift capture と unit tests。`src/app.rs` は不要になった texture 包含 helper の削除だけ。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`ViewerContextBundle` field は変更なし | 正本 `codex-spread-shift-sequence-release-brief.md` が texture identity と描画 provenance の混同を根因として確定し、Codex の source inspection でも source 選択地点が live / overlay の事実を保持したまま `FsNavigatorTextureSources` で捨てていたことを確認。新規 detached bool / Option、時間窓、guard / retry / repaint / reset、`blocks_new_target()` 迂回を追加せず、target 全ページ `Live` の肯定条件でのみ retire する。共有 texture live / 実 holdover / 不完全 unit / index 再利用、LTR / RTL・前後・単発 / repeat を state test で固定した所有境界の構造修正であり、正本の ClaudeCode 分析と Codex 実装確認が症状パッチではない点で一致 |
| 2026-08-16 | §1.31-A として message-dispatch 位相と render 位相を分離。通常 RedrawRequested、bootstrap、AccessKit、hidden direct work は per-window dirty として新設した about_to_wait の外側 drain だけで描画し、非ゼロ Resized 由来の InteractiveResize frame とその immediate viewport render subtree だけを inline 例外とした | vendor/eframe の run.rs、winit_integration.rs、wgpu_integration.rs。dirty は WindowId / ViewportId / surface generation / 最新 client size を持つ typed reducer が所有し、scheduled repaint 時刻とは分離。既存 detached 述語、HWND registry、viewport ID / recreate policy、geometry / focus / placement、src 配下、vendor/egui-wgpu、winit / wgpu は変更なし | 正本 codex-render-phase-separation-brief.md §3 と §7 の ClaudeCode / Codex 事前合意どおり、全 viewport 共通の event-loop 位相 ownership を修正した。判定は event provenance の非ゼロ Resized のみで、時刻・geometry・focus・VST・detached 述語を使わない。global Painting bool、新規 App state、delay / retry / repaint guard を追加せず、immediate recursion は親 render subtree のまま。reducer 11契約、既存 hidden throttle 3件、別thread SendMessageTimeoutW + RedrawWindow の Windows process test、detached フィルタ 199件で境界を固定したため症状パッチではなく §2 に適合する。§1.31-B の acquire / Present 上限は未着手 |
| 2026-08-16 | `Painter::paint_and_update_textures` の一回限りの texture delta 配送を、`begin_delivery` / typed `PaintOutcome` / `finish_delivery` の二段階 transaction owner へ集約。surface acquire の `RecreateSurface` / `SkipFrame` も単一 finalizer へ合流 | `vendor/egui-wgpu/src/winit.rs` の共有 renderer への set/free 配送と in-crate headless outcome tests だけ。set は surface lookup 前、free は成功時 `queue.submit` 後、非 submit 時は inner block の encoder / command buffer drop 後に適用する。`RenderState` 全体の clone、`src/` / `vendor/eframe/`、§1.31 の wndproc / scheduler / frame-drop、detached predicate / viewport runtime / surface lifecycle は変更なし | §1.86 指示書 §2.1 の ClaudeCode / Codex 事前合意どおり、exit 3/4 へ free loop を複製せず、5 exit に分散していた配送責任を単一 typed outcome と finalizer へ移した所有構造の修正。既存 §1.85-A no-surface test を無変更で維持し、`SurfaceRecreated` / `Skipped` は observable な `Renderer::texture()` 消失で検査する。guard / delay / retry / repaint / reset / fallback や新規 detached state を追加しないため症状パッチではなく §2 に適合する |
| 2026-08-16 | surface 無し viewport でも `Painter::paint_and_update_textures` が `textures_delta.set` / `free` を共有 renderer へ配送する契約を、DX12 headless の in-crate unit test で固定 | `vendor/egui-wgpu/src/winit.rs` の `#[cfg(test)]` module、同 crate manifest の明示的 lib test target / dev-dependency、`scripts/test-full.ps1` の専用 manifest test 段だけ。`paint_and_update_textures` の production 制御、`src/` 配下の resync 回避策、exit 3/4、detached predicate / viewport runtime / surface lifecycle は変更なし | §1.85-A 指示書に記録された ClaudeCode / Codex 双方の事前合意どおり、過去に欠落した配送境界を `Renderer::texture_size` と `texture()` の観測可能な状態で検査する回帰テストである。guard / delay / retry / repaint / reset / fallback や新規 production state を追加せず、既に成立している不変条件を gate に固定するだけなので症状パッチではなく §2 に適合する |
| 2026-08-16 | keyboard ownership を、同一 viewport へ配送済みの離散 `KeyEdge` と、処理時点の focused current-level 観測へ分離。focus 喪失後も stamped edge は dispatch し、`GetAsyncKeyState` / modifier / held は型付き focus permit がある場合だけ読む。fullscreen の Z transient 取消は handler 全体の focus gate から KeyHold state transition へ分離 | `src/keyboard_input.rs` の pass-local permit、`src/keymap.rs` の共通 edge / level consumer、`src/ui_fullscreen.rs` と `src/app.rs` の通常 fullscreen / embedded / detached / ROOT 共通 keyboard handler、current-level を読む編集 UI caller、`src/app/tests.rs` の viewport ownership 回帰テスト。detached predicate、rect 一致 HWND 発見、registry、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus lifecycle、native video key 経路、`ViewerContextBundle` field は変更なし | 利用者の承認取得済み案A′と Codex の先行レビューが、配送済み edge を frame-final focus で再判定して破棄する ownership 境界の混同を根因として一致した。permit は App に保存せず各 viewport pass の focus と既存 edge routing から導出し、別 viewport / modal / TextInput / IME を fail-closed のまま維持する。keyboard 以外の pending / pointer は focus 必須、focus 喪失時の Z は edge を drain して transient reset 後に再生成しない。新規 detached bool / Option、grace / debounce / delay / retry、focus heuristic、recreate 分岐を追加せず、全 viewport 共通の event-time ownership と current-level ownership を型で分離するため、症状パッチではなく §2 に適合する構造的修正である |
| 2026-08-14 | fullscreen ページ送りの consume を、viewport-stamped `KeyEdge` の順序を保つ typed result へ変更。first keydown / auto-repeat、matched chord、送信元 viewport、処理時点の held / 同一 frame key-up を入力 owner で判定し、release 済み auto-repeat だけを navigation へ昇格させず消費 | `src/key_input.rs` の既存 viewport-routed frame queue と `src/keymap.rs` の共有 chord consumer、`src/keyboard_input.rs` の既存 raw-key permit、`src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 page-turn handler。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`ViewerContextBundle` field は変更なし | 利用者提示の本日合意済み設計レビューと Codex の source inspection が、generic consume が `repeat` / chord / viewport / 後続 key-up の provenance を bool へ潰し、release 後に処理された repeat を navigation として受理することを根因として一致した。既存 `KeyEdge` の source stamp と frame 内順序を ownership fact として保持し、first keydown は同一 frame tap でも必ず発火する。受理済み `FsNavigationSequence` target の rollback、新規 detached bool / Option、UI 側 held OR による release 推測、guard / delay / retry / fallback は追加しない。first press / held repeat / released repeat / same-frame tap を handler/keymap 境界で固定する共有入力 ownership 修正であり、症状パッチではなく §2 に適合する |
| 2026-08-13 | main HWND が隠れたときも UI heartbeat watchdog を生かす条件を、detached lifecycle・active mounted media session・tray resident playback projection から導く単一述語へ統一 | `src/app.rs` の既存 detached / media owner の read-only projection と外部 hide 検出、`src/tray_integration.rs` の tray hide / resident wake heartbeat 同期。detached predicate 自体、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、render state は変更なし | ClaudeCode の backlog §1.31 分析が、外部 hide 経路と tray hide 経路で異なる述語を使い native fullscreen 中に watchdog を suspend する観測欠落を特定。Codex の source inspection でも tray resident wake は active playback の部分集合で、detached と mounted video / audio session を単一の read-only policy に合成すれば新規 bool / Option、guard / delay / retry、描画経路変更なしで両 caller を統一できると確認した。idle hidden → suspend、detached → keep alive、native video fullscreen → keep alive の状態遷移を unit test で固定する観測境界の構造修正であり、症状パッチではなく §2 に適合すると双方の分析が一致 |
| 2026-08-12 | physical held level 所有の page-turn pass-through を見開きから単一ページへ広げ、burst 中は resident final の有無に関係なく全ページ一様に rendition を選択。`fs/paint` は単一の既存 producer に加え、見開きでは holdover 解決後の atomic display unit から発火 | `src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 page-turn blocker、single / spread texture resolver、perf producer。既存 context-local rendition cache と viewport-local decision をそのまま使用し、detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle、`ViewerContextBundle` field は変更なし | 利用者実測で見開き修正が 267 / 267、decode 0、release settle 29〜56ms、I1〜I5 violations 0 と確認された一方、単一の 4.1MP ZIP は materialized 経路で 29 / 174 だった。Codex の source inspection で `single_page_materialized` blocker が単一だけ pass-through から外す所有境界と確定。blocker を除いて同じ current physical level / context-owned rendition 経路へ統一し、detached 専用 bool / Option、cache readiness 分岐、delay / retry / repaint を追加しないため、共通 viewport consumer の構造修正として §2 に適合すると利用者判断と Codex 分析が一致 |
| 2026-08-12 | 見開きページ送りを physical key level 所有の display-unit 原子 pass-through にし、色忠実な低解像度 rendition、full-resolution producer の defer/cancel、release 時の current-unit materialization、`fs/page_turn_*` 計装を接続 | `src/app.rs` の既存 `ViewerContextBundle` に context-local rendition cache を載せ、create / swap / independent still split / invalidation に追従。`src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 paint resolver と既存 viewport-local keymap level を使う。`src/key_input.rs` は test-script の当該 RawInput frame attribution だけを計装へ渡す。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle は変更なし | ClaudeCode の §2.5 実測正本が、frame/input は正常で旧 display unit が final 完成まで上描きされる R1 違反と、eager decode + cache eviction による再デコードを分離して指定。Codex の source inspection も `ColorizeDisplayUnitHoldover` overlay と `open_fullscreen` の eager load/prefetch 経路を根因として確認した。新しい cache は sibling と共有せず既存 bundle と同じ ownership で移動し、通過判断は current physical level と spread mode から導出するため、detached 専用 bool / Option、page readiness gate、delay / retry / repaint / predicate 分岐を追加しない。共通 viewport consumer の ownership 境界を直す構造修正として §2 に適合すると双方の分析が一致 |
| 2026-08-11 | アプリ内蔵テストスクリプト基盤 S1 として、`key_input` の既存 HWND registry で foreground HWND を一度だけ viewport target へ解決し、typed synthetic timeline から Win32 edge と viewport-local egui event を同時生成 | `src/key_input.rs` の既存 registry / pending queue と全 egui viewport 共通 input plugin。detached は既存 subclass 登録済み HWND → 安定 `ViewportId` 対応を read-only routing source として使うだけで、detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus claim、window lifecycle は変更なし。`src/app/detached_window_manager.rs` は keyboard seam 対象外の mouse low-level read である理由をコメントしただけ | ClaudeCode / Codex 合意済みの正本 `test-script-runner-plan.md` §§1〜6・§12 が、App 側で fullscreen target を再構成せず既存 HWND registry を単一 routing owner にする構造を指定。Codex も未登録 HWND を ROOT へ fallback せず typed result で待機 / 失敗可能にし、Down 時に確定した target を repeat / Up まで保持する実装であることを確認した。detached 専用 bool / Option、guard / retry / delay / repaint、geometry heuristic を追加せず全 viewport に同じ input ownership を適用するため、症状パッチではなく §2 に適合する |
| 2026-08-11 | v2.13.0 のページ送り通過表示を全撤去し、通常の完成画像解決・final-effect 回収・fullscreen upload ペーシングだけへ戻した | `src/app.rs` の `ViewerContextBundle` から rendition cache と create / swap / split / invalidation / drop を削除。`src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 page-turn decision、single / spread のサムネイル代役分岐、専用 perf probe を削除。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle は変更なし | ClaudeCode 正本 `brief-v213-remove-page-turn-passthrough.md` が実機で 5 回修正して 5 回失敗した経緯と、無効化で残さず手で全撤去する方針を指定。Codex も context-scoped cache と共通 consumer を所有境界ごと除去して §1.58 以前の単一経路へ戻すもので、新規状態・detached 分岐・guard / delay / retry / repaint を足さないため、症状パッチではなく §2 に適合する構造的な撤去と確認した |
| 2026-08-11 | ページ送りの catalog thumbnail 代役を、色調補正・カラー化・Creative LUT まで適用した `FinalCompositeKey` keyed の小容量 LRU rendition へ置換し、display unit の全ページが生成可能なときだけ共通の `Thumbnail` paint を選択 | `src/app.rs` の既存 `ViewerContextBundle` に rendition cache を追加して mount / swap / independent still split の ownership に追従。`src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 page-turn decision と single / spread paint consumer を同じ生成入口へ接続。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle は変更なし | ClaudeCode 正本 `brief-v213-passthrough-rendition.md` が判定条件の追加ではなく代役画素を忠実にする方針、既存 effect key、display-unit 原子性を指定。Codex も cache が `items` / thumbnail pixels / edit generation / effective params に従属する context-scoped resource であり、App-global や detached 専用 bool / Option にすると sibling context を混同すると確認した。既存 bundle の create / swap / split / invalidation / drop に載せ、同じ rendition producer を全 viewport が使う構造修正で、delay / retry / repaint / detached 分岐を追加しないため §2 に適合する |
| 2026-08-11 | ページ送りの `ThumbnailPassThrough` を、現在 display unit の final composite が未完成の間だけ許可し、全ページの完成表示が cache 在住になった unit は同じ idx の入力 pending frame でも `Materialize` から降格させない | `src/ui_fullscreen.rs` の通常 fullscreen / embedded / detached 共通 `fs_page_turn_materialization_for_frame` と display-unit readiness。既存 frame / items generation / idx cache を維持し、`src/app.rs` の final-effect / raw upload 抑制 consumer も同じ決定を読む。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle は変更なし | ClaudeCode 正本 `brief-v213-page-turn-strobe.md` が、入力 pending とサムネイル準備だけで品質を決め、既に出せる完成画像まで隔フレームで降格させたことを根因として確定。Codex も `current_final_composite_texture` が既存 cache の read-only lookup で producer / worker / GPU upload を起動しないこと、見開きと連結読みの spread unit が同じ `build_spread_display_units` を使うこと、縦 / 横連結は通過分岐外で常に materialize することを確認した。新規 bool / Option / delay / retry / repaint / detached 分岐を足さず、品質決定の所有境界で不変条件と状態遷移を直接テストするため、症状パッチではなく §2 に適合する構造的修正であると双方の分析が一致 |
| 2026-08-09 | fullscreen の idx-keyed `fs_cache` / `fs_early_dims` / `fs_pending` / `fs_upload_backlog` を generation-stamped collection へ集約し、一覧世代更新・全 lookup / iteration・非同期完了の各着地点で fail-closed に照合。不一致を通常ログへ記録し、pending は owner と同時に cancel | `src/items_generation_cache.rs`、`src/app.rs` の既存 `ViewerContextBundle` field / swap / items-generation 更新 / `poll_prefetch`、`src/ui_fullscreen.rs` の main / detached 共通 cache consumer。4 状態は `items` / `items_generation` と同じ bundle 所有のまま。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle は変更なし | ClaudeCode 正本 `brief-v213-fs-cache-generation.md` と backlog §3.3 が、個別 clear ではなく欠けていた一覧世代 identity を entry と参照・完了適用へ追加する構造修正を指定。Codex も既存 `PageDimsCache` と bundle swap を照合し、App-global 世代、新規 detached bool / Option、delay / retry / repaint / silent fallback を追加せず同一 context 内だけで完結すると確認した。main の `install_new_items` 差し替え、旧 load 完了拒否、generation accessor、既存 detached lifecycle を状態遷移テストで固定するため §2 に適合する |
| 2026-08-09 | ページ送り pending 不成立の診断を、Win32 の viewport-routed frame queue、egui-winit 翻訳直後の read-only `RawInput`、egui 処理後イベントの3段で同じ chord cardinality として記録 | `src/key_input.rs` / `src/keymap.rs` の既存送信元付き edge queue の read-only count、`eframe::App::raw_input_hook`、`src/ui_fullscreen.rs` の通常 / embedded / detached 共通ページ送り判定と入力 probe。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle は変更なし | 正本 `brief-v213-page-turn-backward.md` が、原因未確定時は条件を緩めず Win32 / winit / egui のどこで repeat cardinality が変わるか計測するよう ClaudeCode 側の仕様として指定。Codex も方向別 predicate が存在せず既存ログからは gate を確定不能と確認した。新規状態・detached 分岐・入力消費・時間窓を追加せず、既存 viewport identity を観測ラベルとして使うだけの read-only 計測なので、症状パッチではなく §2 に適合すると判断した |
| 2026-08-09 | 一度判明したページ寸法を GPU texture の寿命から分離する generation 付き `PageDimsCache` を、導出元の `items` / `items_generation` と同じ `ViewerContextBundle` 所有へ追加。main / detached の同値 generation を混同せず、bundle swap / parked split / 正規 idx invalidation に追従させた | `src/page_dims.rs`、`src/app.rs` の既存 bundle / swap / split / `invalidate_idx_state_and_queues`、`src/ui_fullscreen.rs` の main / detached 共通見開き判定と frame 冒頭 harvest。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus、window lifecycle は変更なし | 正本 `brief-spread-page-dims.md` が、cache 在住に依存して既知寸法が未知へ後退することを根因と特定し、generation 空間を共有しない context ごとの idx 状態として bundle 所有する構造を ClaudeCode 側の確認済み判断として指定。Codex も source inspection と修正前に落ちる状態遷移テストで一致を確認した。新規 detached bool / Option、guard / retry / delay / repaint / reset 経路を追加せず、producer / consumer / invalidation / drop を既存 owner に揃えるため、症状パッチではなく §2 に適合する構造的修正と判断した |
| 2026-08-08 | 静止画 / 本の中央タップ初回ヘルプを、既存 still touch surface と同じ viewport-local temporary state で所有し、学習後は既存 chrome latch を表示状態へ遷移 | `src/ui_fullscreen.rs` の通常 / fullscreen / detached 共通 still viewport 入力・描画経路と `src/touch_input.rs` の中央矩形 producer。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus model、window lifecycle は変更なし | 正本 `touch-support-plan.md` §5.1 / §5.5 が viewport + surface 単位の typed state と共通 touch command ownership を指定し、Codex の source inspection でも App-global な viewer 状態や detached 分岐を追加せず実装できることを確認した。既存 `StillTouchChromeLatch` と同じ scope を使い、delay / retry / repaint loop / geometry heuristic を追加せず、中央矩形を分類器と描画で共有して複数 viewport を混同しないため、症状パッチではなく §2 に適合する構造的な入力 ownership 追加と判断した |
| 2026-08-05 | Enter / NumpadEnter の KeyHold は、対象 viewport の送信元付き物理ラッチを確認できる場合だけ押下成立とし、subclass 登録前は未押下に固定 | `src/key_input.rs` の既存 frame-active viewport / main・numpad Enter ラッチ参照 API と `src/keymap.rs::key_held_via_os`。viewport ID / 登録 / recreate、detached predicate、runtime / host ownership、rect matching、geometry / placement / focus、window lifecycle は変更なし | 正本 §1.43 の確定済み原因分析が、process-global `GetAsyncKeyState(VK_RETURN)` へのフォールバックで送信元 HWND と extended bit を失うことを根因として特定し、Codex も source inspection で一致を確認した。既存 per-HWND ラッチの有無を `Option` で表し、送信元不明だけを false にする ownership 修正で、新規状態、登録 retry、時間窓、FS 状態初期化、detached 分岐を追加しない。未登録 / 登録済み viewport、本体 / テンキー分離、既定 Z を owner-level test で固定するため症状パッチではなく §2 に適合する |
| 2026-08-04 | remote ownership を Local / AcquiringRemote / RemoteActive / DrainingRemote の純状態機械へ統一し、local input block を三つの remote phase 全体へ投影。acquire 時は main / active detached の local AI pending を同じ barrier で静止し、drain final release まで既存 modal を維持 | src/ui_fullscreen.rs の passive detached activation gate、src/app/native_video.rs / src/app/gamepad_input.rs / App::common_modal_dialog_open の既存 remote owner predicate、ViewerContextBundle swap を使う final AI / erase pending の列挙。detached viewport ID、runtime/host owner、placement、geometry、focus、window lifecycleには変更なし | remote の見た目だけを塞ぐ guard ではなく、App-global session lifecycle を全 input surface と全 mounted AI producer へ同じ typed phase から投影する ownership 修正。新規 detached bool / Option、geometry heuristic、delay / retry / repaint workaround を追加せず、main と active detached の既存 bundle ownerを同じ cancel / terminal-count 規則で扱う。純 phase test、main modal lifecycle test、既存 active / parked media pause testで境界を固定したため、Codex は §2 に適合する構造的修正と判断。**ClaudeCode 同意** — detached 側の差分は述語 1 行の改名 (`remote_session_active` → `remote_session_blocks_local_control`、`src/ui_fullscreen.rs` の passive activation gate) で、`src/app/native_video.rs` / `src/app/gamepad_input.rs` も同じ改名 1 行ずつ。新しい分岐を足していない。唯一の新機構である `LocalAiActivityLease` は AI job の生存期間に束ねた RAII counter で、viewer context ごとの `pending` map を liveness の代理にしていた点を置き換えるもの。bundle swap で map から外れても worker は生きているという **所有権の取り違えが根本原因**であり、その原因側を直しているので症状 guard ではないと判断した。detached の bool / Option / geometry heuristic / delay / retry / repaint 追加は無く、viewport ID・runtime/host owner・placement・focus・window lifecycle も未変更であることを diff で確認した。 |
| 2026-08-05 | ファイル名 facet の正規化 cache・generation stamp・pending receiver・failed generation を、導出元の `items` / `items_generation` と同じ `ViewerContextBundle` 所有へ移動。query / tokens / debounce は全 context で同じ条件を使う App-global 状態として維持。poll を所有ごとに 2 分し、cache lifecycle は mount 中の context から、入力 debounce は main を mount した本流からだけ進める | `src/app.rs` の既存 bundle / swap / main-grid split と active detached の mounted-owner poll 境界、`src/app/facet_name_filter.rs` の cache lifecycle、`src/app/tests.rs` の active detached bundle 回帰テスト。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、placement / geometry / focus、window lifecycle は変更なし | ClaudeCode が、bundle ごとに独立した generation と同件数が偶然一致すると別 context の basename cache を silent に採用できる所有境界不整合を特定し、Codex も source inspection で producer / consumer / pending / failure stamp がすべて items snapshot に従属すると確認した。swap 時破棄や generation guard を足さず、cache lifecycle 全体を owning context の create / mutate / drain / invalidation / drop に揃え、同 generation・同件数・異名の 2 bundle を直接検証するため、症状パッチではなく §2 に適合する構造的修正であると双方合意 |
| 2026-08-05 | 見開きの高さ合わせを解決後の物理倍率ではなく実効フィット方式だけで決め、`Original` は固有寸法、それ以外は高さ合わせに固定 | `src/ui_fullscreen.rs` の共有 spread geometry 選択と、通常 / Z ズーム共通見開き、連結読み、既存 detached frozen spread snapshot producer。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、placement / focus、window lifecycle は変更なし | ClaudeCode の実装 brief が、倍率依存の geometry 再選択をレイアウト跳ねと Z ズーム 2 段解決の根因として特定し、3 箇所を fit-mode-only helper へ集約する構造修正を指定した。Codex も source inspection で同型 producer と Z の feedback loop を確認した。新規状態・detached 分岐・guard / retry / repaint を追加せず、通常と frozen snapshot が同じ fit mode 契約を共有するため、症状パッチではなく §2 に適合する |
| 2026-08-05 | 標準拡大の Lanczos3 出力を画像全体ではなく表示 trim ∩ viewport の可視 source 領域だけから生成し、その source UV を共有 `FullscreenPaintResource` の出力 identity と描画位置へ保持 | `src/displayed_image_transform.rs` の共有 screen/source transform、`src/gpu_lanczos.rs` の既存 typed paint resource / viewer-context cache、`src/ui_fullscreen.rs` と `src/app.rs` の single / spread / continuous frozen snapshot producer・consumer・keep-alive。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、placement / focus、window lifecycle は変更なし | 実機 perf log と今回 brief が、full source × zoom による上限 fallback を根因として確定し、可視 source 領域を既存 transform から毎回導出して typed resource に焼き込む構造修正を指定した。Codex も crop texture を full image として貼ると配置が壊れるため producer と consumer が同じ source UV identity を共有する必要を確認した。detached 専用 bool / pending / retry / heuristic を追加せず、通常・frozen とも同じ transform / resource contract を使い、縮小 entry と detached lifecycle を分岐させないため §2 に適合する |
| 2026-08-04 | フルスクリーンの透過背景・原画プレビュー・スライドショー進捗・比較ピンの4インジケータを、固定バーが確保した共通 `fullscreen_media_rect` 基準へ統一 | `src/ui_fullscreen.rs` の main fullscreen / detached 共通 overlay 描画。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、media geometry、placement / focus、window lifecycle は変更なし | 正本 `brief-v2.11.0-topbar-indicator.md` が、バーごとの定数補正ではなく既存 content rect へアンカーを統一する構造修正を ClaudeCode の実装仕様として固定。Codex の source inspection でも、4 consumer だけが window 全体 rect を使ってバーの共通予約境界を迂回していたと確認した。新規状態・detached 分岐・高さ定数・guard / retry / repaint を追加せず、同じ viewport で既に解決済みの content rect を全 consumer が共有するため、症状パッチではなく §2 に適合する |
| 2026-08-04 | 「縮小時のなめらかさ」を Lanczos3 の支持幅スカラーとして追加し、正規化済み percent を共有 `FullscreenPaintResource::Lanczos` と viewer-context cache key の出力 identity に含めた。設定変更時は context 内の Lanczos 出力だけを clear し、旧 percent の snapshot resource を同一出力として再利用しない | `src/gpu_lanczos.rs` の既存 typed paint resource / `GpuLanczosCache`、`src/ui_fullscreen.rs` の共通 prepare 入口、`ViewerContextBundle` が既に所有する cache lifecycle。detached snapshot producer / geometry / predicate、viewport ID / 登録 / recreate、runtime / host ownership、placement / focus、window lifecycle は変更なし | 正本 `dot-by-dot-and-downscale-plan.md` §4.3.3 が、別表示経路や detached 専用フラグではなく同じ Lanczos3 経路の scalar と cache identity で扱う決定を固定。Codex の producer / consumer 確認でも、既存 typed resource に処理結果の identity を焼き込み context owner で無効化すれば足り、guard / retry / repaint / geometry heuristic は不要だった。保持中 resource の旧出力を percent 不一致で拒否するため、症状パッチではなく §2 に適合する ownership 修正である |
| 2026-08-04 | GPU Lanczos3 の C-1 製品統合で、元 `TextureHandle` を論理寸法 owner として維持し、表示時の `TextureId` だけを差し替える `FullscreenPaintResource` を live / holdover / detached snapshot で共有。Lanczos 出力と native ID の lifetime を snapshot と viewer-context cache の owner に結び付けた | `src/app.rs` の既存 `DetachedImageWindowSnapshot` / frozen page / deferred view payload と `ViewerContextBundle`、`src/ui_fullscreen.rs` の single / spread / continuous frozen snapshot producer と keep-alive backstop、`src/app/vram_accounting.rs` の detached bundle / snapshot 会計。snapshot geometry、detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、placement / focus、window lifecycle は変更なし | 正本 `dot-by-dot-and-downscale-plan.md` §4.3.2 と段階4 brief が、C-1 と「全経路を同じ typed paint resource へ通し、別 bool / Option を増やさない」方針を ClaudeCode / Codex の合意事項として固定。Codex の producer / consumer inventory でも detached は通常表示と同じ最終 paint resource を保持すれば足り、専用 guard、retry、recreate、geometry heuristic は不要と確認した。元 handle を geometry owner のままにして snapshot の既存正規化 rect / UV / clip を一切再解決せず、cache を bundle の swap / park / drop lifecycle に含める ownership 修正なので §2 に適合する |
| 2026-08-04 | 物理整数倍率の見開きでは左右ページの高さ合わせを外して固有寸法・縦中央配置を維持し、高さ合わせが残る非整数倍率ではページ別実効倍率で原点スナップを判定 | `src/ui_fullscreen.rs` の共有 spread geometry と、通常見開き・連結読み・既存 detached frozen spread snapshot layout。frozen snapshot はその viewport の `ctx.pixels_per_point()` を引き続き使い、選択後 geometry から正規化矩形と clip を導出。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、placement / focus、window lifecycle は変更なし | 正本 `dot-by-dot-and-downscale-plan.md` §4.2.1 と ClaudeCode の実機原因確認が、旧 `combined_h / page_h` による片ページだけの非整数拡大を根因として確定。Codex も通常 / frozen / 連結読みの同型 producer を確認し、detached 専用 guard や新規 bool / Option を足さず共有 geometry owner で修正した。既存 snapshot consumer と lifecycle を分岐させず、viewport 固有 ppp、物理 1:1、ページ別スナップを同じ不変条件でテストするため §2 に適合する構造修正である |
| 2026-08-03 | 100% 原寸 / 拡大しない / 縮小しないを viewport 固有の物理 px 基準へ変更し、物理整数倍率で描画原点を pixel boundary へ整列。見開き gap と連結読みの累積位置も物理 px へ量子化 | `src/displayed_image_transform.rs` の共通 transform producer、`src/ui_fullscreen.rs` の単ページ・見開き・連結読みと detached single / frozen spread snapshot layout、`src/app.rs` の既存 detached snapshot ppp 受け渡し。render 中は対象 `ctx.pixels_per_point()`、ctx を持たない park snapshot は既存 `detached_viewer_last_pixels_per_point` を使用。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、rect matching、geometry / placement / focus model、window lifecycle は変更なし | 正本 `dot-by-dot-and-downscale-plan.md` §4.1–4.2 と実装 brief が、論理倍率 1.0 と非整数原点を根因とし、detached / frozen は各 viewport の ppp を使う構造修正として ClaudeCode / Codex 双方の判断を固定している。新規 detached bool / Option、時間窓、retry、heuristic、recreate を追加せず、既存 context と既存 detached render probe の所有値だけを transform producer へ渡した。描画と `DisplayedImageTransform` を同じ snapped rect に統一し、consumer、predicate、host lifecycle を分岐させないため §2 に適合する |
| 2026-08-02 | 利用者仕様変更に従い remote video player を remote session 所有の headless player へ移し、増分 13 の remote replacement surface と normal folder/fullscreen open を撤回 | `src/remote_ipc/ui.rs` / `src/app.rs` の remote player owner。`src/ui_fullscreen.rs` / `src/app/native_video.rs` は増分 13 前の music-only predicate へ復元。`src/app/startup_ops.rs` の remote fullscreen entry を削除。detached runtime / host / placement / geometry / focus / lifecycle に新規変更なし | remote start が viewer presentation を一切要求しないため、detached 分岐を追加・補修するのではなく freeze 範囲への依存を除去する。player tick と stream tap は remote state 内で継続し、本体は既存 modal のままという利用者確定仕様を owner 境界で表現する。増分 13 で合意済みだった一般化を残す理由が消えたため、同変更を丸ごと撤回  **ClaudeCode 同意** — 増分 13 で触れた述語が music-only 条件へ戻り、detached seam への依存自体が無くなったことを確認した。remote player を fullscreen context から remote session context へ移した結果であり、症状 guard ではない。認証面も別途確認済み: identity 解決は `auth != Unauthorized` で gate され、`/stream/` は fail-closed guard の下のまま。 |
| 2026-08-02 | remote video start の address を既存 folder/fullscreen open 経路へ通し、ローカル設定が detached media window を選ぶ場合も既存の presentation one-shot で mounted core player を選択 | `src/app/startup_ops.rs` の既存 folder load / loaded-file selection / `open_fullscreen` seam と `fs_media_open_forced_presentation`。detached predicate、viewport/runtime ownership、host registry、geometry/focus、window lifecycle は変更なし | ユーザー提示の正本は remote session が本体 player を占有し encoder tap を接続する設計であり、Codex の source inspection でも detached player では App 所有 `fs_cache` から streaming session を開始できないことを確認した。新規 detached bool / Option、placement state、geometry heuristic、delay/retry を追加せず、既存の一回限りの presentation request で通常 open を mounted context に具体化するため、症状パッチではなく既存 owner 境界の再利用として §2 に適合。**ClaudeCode 同意** — `fs_media_open_forced_presentation` が detached-rework stage-audio (`b2063ef3`) 由来の既存機構であり、今回の差分がその利用箇所を 2 つ増やすだけで新規の述語 / bool / Option / delay / retry / reset を導入していないことを確認した |
| 2026-08-02 | remote session が操作権を取得した時だけ、mounted / active detached / ParkedLive の current media transport を停止し、停止位置を保存。tray hide は transport を変更せず再生を継続する現行方針を維持 | `src/app.rs` の既存 `fullscreen_idx` + `fs_cache`、`ActiveDetachedViewerContext.bundle`、passive window の `paused_bundle` という media-owner projection と remote-session acquire handler。`src/app/tests.rs` の remote acquire / tray residency 回帰テスト。detached predicate、viewport 登録、runtime ownership / state transition、host registry、placement、geometry、focus、window lifecycle は変更なし | ユーザー提示の ClaudeCode 分析と Codex の source inspection が一致し、コンパイル不能の原因は remote acquire が tray 専用だった削除済み helper を呼んでいる意味的衝突と確認。新規 detached bool / Option / pending、delay / retry / repaint / reset を追加せず、既存 bundle の current `VideoPlayer` に `set_playing(false)` を送り、既存 resume 保存 API を使う remote-session 固有の ownership projection である。3 owner の停止・位置保存・state 保持と、tray では play intent を維持する既存テストで境界を固定するため、症状パッチではなく §2 に適合すると双方合意 |
| 2026-08-02 | native video の cursor input ownership を幾何 `cursor_within_client` から、presenter / HUD の source-stamped mouse edge を drain 単位で集約する pump-owned typed router (`Unknown / Presenter / Hud / CapturedPresenter / CapturedHud`) と auto-hide reducer へ移動。ownership 喪失後は cursor を書かず外部 window の `WM_SETCURSOR` に委ねる | `src/video/native_cursor.rs`、`src/video/native_window.rs`、`src/video/native_window_host.rs` / `hud_window.rs`、`src/video/native_window_pump.rs`、`src/video/native_presenter/render_core.rs` と event forwarding / health projection。`DetachedViewerChild` も同じ presenter/pump 経路を通るが、detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus model、VST owner handoff / anchor / bridge C++ は変更なし | 2026-08-02 の Codex Sol 設計レビュー確定事項と現行 source inspection が、別 top-level VST editor が presenter client rect 内に重なると幾何判定を input ownership と誤用することを根因として一致した。新規 App bool / Option、時間 grace、retry、`WindowFromPoint` / `SendMessage`、WM_SETCURSOR 復帰、VST owner workaround を追加せず、HWND owner pump の既存境界へ source identity・capture・transition を集約した。presenter↔HUD 双方向 handoffの通知順、hidden/activity clock、範囲外 capture / 自己 release / 外部喪失、startup Unknown / placement / hide / close / stale epoch、別 top-level window show/hide を owner-level test で固定するため、症状 guard ではなく §2 に適合する構造的 ownership 修正である |
| 2026-08-02 | Win32 `KeyEdge` に送信元 HWND / `ViewportId` を焼き付け、全 consume / pressed / frame-state / Enter-held API を対象 viewport 必須に変更。subclass 済み HWND と viewport の対応、Enter held、未登録診断を `key_input` の単一 owner に集約し、`WM_NCDESTROY` で対応と同じ HWND 由来の未処理 edge を除去 | `src/key_input.rs` の既存 subclass / edge queue、`src/keymap.rs` と操作カスタマイズ key capture の consumer、`src/ui_fullscreen.rs` の既存 rect 捕捉後 subclass install 呼び出しへ既知の `fullscreen_viewport_id()` を明示的に渡す箇所。detached predicate、viewport ID の生成 / recreate、runtime / host ownership、rect matching、geometry / placement / focus model、window lifecycle は変更なし | ユーザー提示の案D正本（Codex Sol 設計レビュー + ClaudeCode）と Codex の source inspection が、全 HWND の edge から送信元 identity を捨てる単一共有 queue を根因として一致した。edge 作成時の OS HWND と既存の安定 `ViewportId` を事実として保存し、消費時の前面窓推測、App-global bool / Option、TextEdit 個別 guard、delay / retry / fallback broadcast を追加しない。`find_visible_thread_window_matching_rect` の条件も変更しない。sibling 非消費、登録解除 / HWND 再利用時の stale 対応除去、未登録 HWND の記録付き `ROOT` 配送を owner-level test で固定する routing ownership 修正であり、症状パッチではなく §2 に適合する |
| 2026-08-01 | gilrs の global gamepad gate を、App root / 対象 fullscreen・detached viewport の IME state と native presenter overlay の `NativeOverlayInputRouting::wants_keyboard_input` を union する単一述語へ訂正 | `src/app/gamepad_input.rs` の既存 gamepad dispatch predicate、`src/video/mod.rs` の既存 native output event bus と output-local latest snapshot、`src/video/native_presenter/render_core.rs` の既存 public routing snapshot。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus routing、window lifecycle は変更なし | ユーザー提示の ClaudeCode 実機ログ (`overlay=ROOT FFFF`, `detached=39E5`) と Codex の source inspection が一致し、独立 egui Context の overlay state は App の viewport data から原理的に見えず、presenter を迂回する gilrs だけが keyboard routing の保護を素通りすると確認した。既存の一方向 output event bus で typed latest snapshot を publish し、App から presenter を直接参照する逆向き経路、新規 detached bool / Option、delay / retry / viewport heuristic を追加しない。root / viewer / presenter / 全 inactive の predicate test と snapshot consumption test で ownership 境界を固定するため、症状パッチではなく §2 に適合すると双方の分析が一致 |
| 2026-08-01 | App-global IME composition state を撤去し、App shortcut gate と TextEdit helper が同じ `ViewportId` 単位の temporary state を参照するよう統一。静止画 FS の固定 Esc / 矢印も pass owner が発行する専用 raw-key permit 経由へ変更 | `src/ime_focus.rs` の既存 viewport-keyed IME / focus contract、`src/app.rs` の ownership snapshot と IME facade、`src/ui_fullscreen.rs` の既存 main / fullscreen / detached 共通 handler と各 `ctx` 参照。detached predicate、viewport ID / 登録 / recreate、runtime / host ownership、geometry / placement / focus routing、window lifecycle は変更なし | ClaudeCode 正本 `keyboard-input-ownership-plan.md` と今回の実装 brief が、timeout clear や editor 個別 guard ではなく viewport 粒度への ownership 移動を構造修正として指定し、Codex の source inspection でも stuck App bool が sibling viewport を停止する根因と確認した。新規 App bool / Option、delay / retry / reset、detached heuristic は追加せず、A の未完了 IME が B を止めない lifecycle test、実描画順の Pending / FocusRecovery、FocusedUi slider 退行 test で境界を固定したため §2 に適合 |
| 2026-07-31 | remote session active 中のローカル入力を App-global owner で遮断し、active/passive detached viewport に同一の切断 modal を描画。解放時の再読み込みでは item identity を保持して既存 fullscreen open 経路へ復元 | `App::common_modal_dialog_open`、`src/ui_fullscreen.rs` の active/passive viewport modal と passive activation gate、native presenter/gamepad の既存入力入口。detached runtime ownership、host registry、placement/geometry、bundle swap は変更なし | 利用者が「操作者は常に1人」「remote が無確認で取得、local は切断で奪還」と確定した session ownership 境界を全入力 surface に同じ predicate で投影する機能増分。viewport ごとの session bool、geometry heuristic、delay/retryは追加せず、App-global typed session owner と既存 modal/input入口だけを使う。復帰も新規 detached invalidation を作らず既存 reload/open を再利用するため、detached の症状パッチではない |
| 2026-07-31 | hidden tray residency では通常の winit redraw が `WM_PAINT` を生成できず `App::update` が 0 Hz になる契約を明示し、既存 tray thread の 50ms pump から active media / continuous EOF handoff 中だけ hidden main HWND へ UI tick を配送。mounted / active detached / ParkedLive の current player と App-global owner-stamped EOF resolver / typed source-swap を同じ projection で扱い、paused / 処理済み terminal EOF / still は完全 sleep に戻す | `src/app.rs` の既存 mounted / `ActiveDetachedViewerContext.bundle` / passive `paused_bundle` media owner の read-only 走査と `poll_video` 前の projection publish、`src/tray_integration.rs` の tray hide / restore bridge、`src/tray.rs` の既存 tray pump。detached / switching predicate、viewport 登録 / ID、runtime state transition、host registry、placement、geometry / focus、transport、close semantics は変更なし | ユーザーの実機報告と Codex の source inspection から、`request_repaint` は hidden HWND への `RedrawWindow(..., RDW_INTERNALPAINT)` まで進むが不可視 window には `WM_PAINT` が届かず、decoder / audio / native render だけが継続することを確認。次 item 選択は items / display order / file-existence / owner stamp / source-swap を App が所有するため、別 thread への移設はその全 ownership の再設計になる。新規 App bool / Option、detached 述語、viewport recreate、delay / debounce / grace / retry は追加せず、wake は既存 `VideoPlayer` play intent + EOF / error fact、typed pending action、`IsWindowVisible` から毎 tick 導出する。50ms は既存 tray message pump の cadence であり競合を時間窓判定しない。resident EOF が次の音声へ進む App-level test、paused / non-media と hidden / visible gate test を追加したため、症状 guard ではなく UI / media ownership 間の欠落 scheduler bridge として §2 に適合 |
| 2026-07-31 | close-to-tray を presenter/viewport の破棄または transport pause ではなく、同一 session/window identity の hidden residency として統一。close を横取りした update frame でも active fullscreen/F12 と passive/ParkedLive viewport を登録し、egui host とその WS_CHILD presenter を維持する。mounted / active detached / ParkedLive / source-swap pending の native output は既存 typed `WindowHostState::Hidden` と consume-and-hold へ遷移し、復帰で同じ host/frame owner を Visible に戻す。2026-07-30 の pause mitigation を置換 | `src/tray_integration.rs` の tray hide/restore と viewport visibility、`src/app.rs` の update frame 継続・既存 bundle owner 走査・native config 初期 visibility、`src/ui_fullscreen.rs` の既存 viewport builder/初回 visibility release、`src/video/mod.rs` / `src/app/native_video.rs` の output-local initial/queued visibility、`src/video/window_host_contract.rs` の typed transition test、`src/video/native_window_pump.rs` の test config、`src/video/gpu_renderer/d3d11_device.rs` の idle-pool契約。detached / switching predicate、viewport/runtime ownership、host registry、placement storage/sync、geometry/focus model、close/error terminal semantics は変更なし | ユーザー提示の ClaudeCode 調査と Codex の source inspection が一致。`native window visibility cancelled` は資源節約の producer ではなく、tray close を横取りした直後の `App::update` early return が immediate/deferred viewport 登録を省略し、egui host HWND teardown → child presenter `WM_DESTROY` → output cancel を起こした後の正確な terminal 結果だった。main root は persistent なので戻るが detached host は ephemeral なので失われる、という §1.28/§1.29 共通原因を ownership 境界で修正した。同じ viewport/session/native host identity を明示 Hidden/Visible に遷移させ、新規 App bool/Option、recreate、retry、time window、geometry heuristic、placement path、focus guard を追加しない。hidden 中も full-rate decode と最新 frame hold を継続し、active GPU lease/DComp/swapchain を保持する資源コストを仕様化しつつ idle pool だけ解放する。host identity の hide→show、running transport/session の mounted 3 presentation・音声モード・単体音楽・active/ParkedLive、restore non-close を unit test で固定するため、症状パッチではなく §2 に適合すると双方の分析が一致 |
| 2026-07-31 | フォルダ移動 holdover の payload を単一 texture から画面順の単ページ / 見開き `FsDisplayUnitHoldover` へ統一し、通常 fullscreen・PDF/ZIP 列挙待ち・in-window・detached keep-alive/backstop をカラー化側と同じ unit 描画へ接続。各 page は texture と capture 時点の rotation / source size / trim bbox を自己所有 | `src/app.rs` の既存 `FsHoldover::FolderNavigation` payload、`src/ui_fullscreen.rs` の holdover capture / draw consumer、`src/app/native_video.rs` の静止画 F11 表示切替時 capture。detached predicate、viewport/runtime ownership、host registry、geometry/focus model、nav lock 解放条件は変更なし | ユーザー提示の ClaudeCode 分析と Codex の source inspection が一致し、producer が anchor 1 枚だけを所有して全 consumer が全面 contain していたことを確認。さらに review で items 差し替え後に旧 idx から新 item の geometry を再解決する欠陥を確認し、payload を自己記述にして除去。新規 detached bool / Option、geometry heuristic、delay / retry / repaint loop を追加せず、既存の typed display unit と spread resolver に ownership 粒度を統一する根本修正である。LTR/RTL の物理画面順、単ページ、index 再利用後の rotation/source size、nav readiness の一方向ラッチを unit test で固定し、カラー化とフォルダ移動の解放条件は別 variant のまま維持するため、症状パッチではなく §2 に適合すると双方の分析が一致 |
| 2026-07-30 | タスクトレイ格納前に mounted / active detached / ParkedLive の全 media transport を明示 pause し、復帰後は同じ位置から手動再開できる paused session として保持 | `src/tray_integration.rs` の tray lifecycle、`src/app.rs` の既存 `ViewerContextBundle` media owner 走査と通常 fullscreen surface の focus 復元。detached / switching predicate、viewport/runtime ownership、host registry、geometry model、typed placement request は変更なし | ユーザー承認済みの ClaudeCode 調査で、格納時に presenter が drop され音声だけ別系統で継続し、復帰後の terminal close が表面化していたことを確認。Codex の source inspection でも tray hide が owner を close/drop する一方、再生継続を前提にした detached 例外が残る非対称と一致した。新規 bool / Option / pending、detached geometry heuristic、delay / retry は追加せず、既存 `VideoPlayer::set_playing(false)`、resume 保存、bundle ownership、focus grace を再利用する transport owner 境界の修正であり、動画 / 音声 / 3 presentation / active+ParkedLive / restore-frame non-close の回帰テストで不変条件を直接検証するため §2 に適合すると双方合意 |
| 2026-07-30 | 動画→音声モードの hidden native presenter が visible 用 pacing queue を迂回し、到着済み映像 frame を全件 consume して最新 1 枚だけを typed `Hidden` state に保持 | `src/video/mod.rs` の native render/source frame drain と既存 `FramePresentationState`。`DetachedViewerChild` も同じ native output を通るが、detached predicate、viewport/runtime ownership、host registry、geometry/focus model、window lifecycle は変更なし | ユーザー提示の ClaudeCode 実機ログ（`video_tx_len=8` / `pkt_rx_len=32`）と Codex の source inspection が一致。現行 hidden も clock-paced selection は行っていたが、visible と同じ `source.queue=8` cap のため channel を継続 drain できず video decoder が demux EOF 前で停止することを確認した。新規 bool / Option、timer、強制 EOF、decode 停止を追加せず、既存 typed `Hidden` owner を最新 frame で置換し続ける ownership 修正であり、visible の bounded back-pressure と detached/window lifecycle を変更しないため §2 に適合すると双方合意 |
| 2026-07-30 | PDF 初回レンダを、各 viewer の実 viewport・DPI・fit mode を所有する typed display target から導出 | `ViewerContextBundle` に `PdfDisplayTarget` を保持し、`src/ui_fullscreen.rs` の実 `CentralPanel` media rect と `pixels_per_point` から更新する。`start_fs_load` は target を PDF worker へ渡す。detached predicate、viewport runtime / host、geometry / focus model は変更なし | ユーザー提示の ClaudeCode 調査（初回 4096px 固定）と Codex の source inspection が一致し、専用 fullscreen / detached / in-window の実描画 context でのみ正しい物理 viewport が得られることを確認した。新規 detached bool、geometry heuristic、delay / retry を追加せず、表示要求を mounted bundle が所有して worker がページ寸法・content type と同時解決する構造修正であるため、症状パッチではなく §2 に適合すると双方合意 |
| 2026-07-30 | hidden presenter 音声モード中に毎フレーム出ていた detached host resync の skip ログを削除 | `src/app/native_video.rs::try_resync_detached_video_host` の既存 early-return 内にあった診断出力だけ。`video_audio_mode_hides_native_presenter_for` の predicate、戻り値、host resync / viewport / geometry / focus の制御フローは変更なし | ClaudeCode の実機ログ解析で同一メッセージが 1 session 3214 回出力され、状態変化時だけにするか削除する方針が提示済み。Codex もこの分岐が hidden 中は常に「解決済み」を返す既存制御で、反復ログに状態遷移・所有権上の意味がないことをコード確認した。新規 bool / Option / rate-limit timer を足さず診断副作用だけを除去するため、detached の症状パッチや runtime 変更ではなく §2 の凍結範囲を維持する |
| 2026-07-30 | トレイ復帰フレームの main-focus close が、格納で維持した host 待ち / placement switch 中の detached 動画を閉じる非対称を修正 | `src/app.rs` の current viewer lifecycle predicate と main-focus consumer。App-global predicate は active detached sibling も含む一方、current predicate は現在 mount 中の session だけを判定し、複数 context を混同しない。`src/ui_fullscreen.rs` の viewport cleanup、host registry、geometry / focus model は変更なし | 修正後実機ログの `App state synced` → thumbnail queue → conceal/text reset という順序から、前回の同期的な外部再読込ではなく update 後段の close と判定。Codex の production-path テストで `sync_after_restore` 後の main focus consumer が修正前に `fullscreen_idx` / `VideoPlayer` を落とすことを再現し、ClaudeCode の「別経路が残る」分析と一致した。格納側と同じ current detached / switching fact から main-blocking を導き、新規 bool / Option、delay / retry、外部変更抑止、cleanup guard を追加しない ownership 修正なので §2 に適合。`cleanup_visible_false` の `host=0` は同関数内で runtime 除去後に出すログ値であり、producer ではないため変更しない |
| 2026-07-30 | トレイ格納で維持した detached メディア session を、復帰時の外部フォルダ更新でも維持 | `src/app.rs` の main-context change promotion が、格納側と同じ `viewer_session_is_detached_or_switching()` から確定済み / 切替中 session を判定。viewport runtime、host registry、geometry / focus modelは変更なし | ClaudeCode のログ解析どおり `sync_after_restore` の外部変更反映が `start_loading_items` から `close_fullscreen` へ落ち、`VideoPlayer` を drop していた。Codex の source inspection では原因は外部変更機能そのものではなく、格納述語が detached 切替中を含む一方、context promotion が確定済み detached だけを含む非対称と確認した。新規 bool / Option、delay / retry、外部変更機能の抑止を追加せず、既存 context ownership 境界で同じ述語を共有し、外部追加 items と元 `VideoPlayer` の同時維持を回帰テストする構造修正なので双方の分析が一致し §2 に適合 |
| 2026-07-30 | ページ単位のカラー化 holdover を単ページ texture から `SpreadDisplayUnit` と同じ単ページ / 見開き typed state へ変更し、見開き左右の準備完了を原子的に判定 | `App` / `ViewerContextBundle` の既存 `fs_holdover_tex` を `FsHoldover::FolderNavigation` / `ColorizeDisplayUnit` の単一 enum へ置換し、`src/ui_fullscreen.rs` の通常 fullscreen overlay で旧 display unit を再描画。detached predicate、viewport runtime / ownership、host registry、geometry / focus modelは変更なし | ユーザー提示の ClaudeCode 原因分析（1 texture slot と `fullscreen_idx == idx` のページ別 fallback が見開き相方を黒にする）と Codex のコード確認が一致。左右用 field、detached bool / Option、delay / retry を追加せず、既存 folder-nav 一方向ラッチは `FolderNavigation` variant 専用 consumer として維持した構造修正であり、paged spread / single / colorize OFF / continuous / cover・shift・landscape・RTL と folder-nav latch の回帰テストで ownership invariant を直接検証するため §2 に適合 |
| 2026-07-30 | native video §1.25/§1.26: native output context が最新 frame を `Empty` / `Hidden { frame }` / `Visible { frame, fence }` の単一 typed state で所有し、paused grade refresh と placement prime を同じ state から行う。GPU frame は render copy 後に reader key 1 へ直接 release し、置換・解放後の writer key 回復は producer 側へ集約 | `src/video/mod.rs` の native output frame lifecycle と既存 `SwitchPlacement` render orchestration、`src/video/native_presenter/render_core.rs` の keyed-mutex read handoff。`NativeVideoPlacement::DetachedViewerChild` も通常 fullscreen と同じ output-local state を消費するが、detached predicate、viewport/runtime ownership、host registry、geometry/focus model は変更なし | ユーザー提示の ClaudeCode 原因分析と Codex の現行 Stage 4 コード確認が一致。`present_retire` / hidden frame / source queue に分裂していた最近 frame の所有を output-local enum へ統合する根本修正で、App-global detached bool/Option、placement store、geometry heuristic、delay/retry/repaint loop を追加しない。prime 失敗時も旧 typed state/host/core を保持し、pump thread に GPU 呼び出しを持ち込まず、re-arm 用 `AcquireSync` も追加しないため症状パッチではなく §2 に適合 |
| 2026-07-29 | native video Stage 4: 全 placement/HUD の HWND owner を専用 `native-video-window-pump` へ移し、GPU/DComp/present 専用の `native-video-render` と production で分離。request/ack reducer による hidden staging と atomic publish、typed shutdown、render-fault quarantine を接続 | `src/video/mod.rs`、`src/video/native_window_pump.rs`、`src/video/native_window.rs`、`src/video/native_window_host.rs`、`src/video/native_window_host/hud_window.rs`、`src/video/native_presenter/render_core.rs`、`src/video/window_host_contract.rs`、`src/app/native_video.rs`、`src/app.rs`、`src/video/dsp/mod.rs`。既存 `NativeVideoPlacement::DetachedViewerChild` と host registry/owner HWND を typed request の read-only 入力として使い、detached predicate、viewport runtime/ownership、rect/focus model は変更なし。placement switch 失敗時は旧 host/core を保持 | ClaudeCode が Stage 1〜3 と着手前に「症状パッチではなく構造的修正」と判断済み。Codex も §2 を再確認し、根本原因の「HWND owner thread が unbounded GPU work を実行」を child/popup/HUD の全 topology から型/thread 境界で除去した。新規 detached bool/Option/pending、viewport heuristic、delay/retry、機能制限を追加せず、production render-stall 中の parent destroy と pump join が各 2 秒未満で進む watchdog test により ownership invariant を直接検証したため §2 に適合 |
| 2026-07-29 | native video Stage 2: HWND owner (`NativeWindowHost`) と GPU/DComp core (`NativeRenderCore`) を型/module で分離し、detached placement も同じ host 境界へ通した | `src/video/mod.rs` の既存 `NativeVideoPlacement::DetachedViewerChild` create/switch/reflow 呼び出しを host API へ移動。detached predicate、viewport/runtime、rect/focus 意味論は変更なし | ClaudeCode が事前に「症状パッチではなく構造的修正」と判断済み。全 placement/HUD の owner-thread invariant を同じ型境界で固定する責務分離であり、新規 detached bool/Option/pending、delay/retry、viewport heuristic を追加しないため §2 に適合 |
| 2026-07-29 | 複数ウィンドウ / independent detached session ではメイン一覧の見開き相方カーソルを描画しない | `App::main_grid_spread_pair_cursor_idx` から既存の `detached_independent_session_blocks_folder_nav` を再利用 | 破線カーソルはメイン一覧と同期する F12 linked session 専用の表示であり、独立 session の ownership と矛盾していた。事前分析と Codex のコード裏取りが一致し、新規 bool / Option / detached 述語、viewport / lifecycle 変更を伴わない構造的な表示責務の修正と判断 |
| 2026-07-29 | nav lock 中の Ctrl+↑↓ / sibling 入力を detached physical bundle 自身の folder-nav request へ累積 | `handle_fullscreen_ctrl_nav_context` / `handle_fullscreen_sibling_nav_context` の lock 分岐から既存 `detached_physical_folder_nav_available` を読み取り専用 resolver で再利用 | nav lock を入力拒否ではなく context-owned holdover の表示確定世代へ限定する修正。App / detached runtime に新規状態を足さず、mounted bundle の `folder_nav_pending` / `FolderNavResult` だけが request と累積を所有する。ユーザー提示の ClaudeCode 分析と Codex のコード裏取り・追加 ownership 分析が一致し、症状 guard ではなく入力 router と request owner の構造修正として双方合意 |
| 2026-07-29 | 同一フレームの Ctrl+↑↓ / sibling 物理押下数を既存 folder-nav request へ渡す | `key_input` / `keymap` の edge cardinality と、`handle_fs_key_input` → `handle_fs_navigation` の既存 generic dispatch。detached predicate、viewport/runtime、request owner は変更なし | ユーザー提示の ClaudeCode 根本原因分析と Codex のコード裏取りが一致。未消費 edge の寿命は 1 フレームのまま、新規 bool / Option / pending、delay/retry を追加せず、mounted bundle が既に所有する `folder_nav_pending` と上限 5 の accumulator へ物理押下回数を渡す構造修正として双方合意 |
| 2026-07-29 | キーボード入力所有権 S3: root / fullscreen の各 viewport pass で型付き `KeyboardOwner` を一度だけ決定・共有 | `App::update`、`handle_fullscreen_root_key_input`、`handle_fs_key_input` の既存入力入口で共通 snapshot / pass cache を収集。detached predicate、入力送信元 routing、viewport / window lifecycle は変更なし | ClaudeCode レビューを前提に設計確定した `keyboard-input-ownership-plan.md` の S3 をそのまま実装し、Codex も純粋決定関数と既存判定への互換投影を確認した。新規 detached bool / Option、geometry / focus heuristic、delay / retry は追加せず、pending claim も bookmark TextEdit の 1 pass focus 要求だけを型付きで所有するため、症状パッチではなく全 viewport 共通の入力 ownership 境界である |

| 2026-09-09 | dupe 実機追補: 本移動待ちの固定右パネルと holdover の共通 layout（実装・独立 Sol 承認・7941 件全体 gate 済み） | 対象予定は app.rs の既存 FsNavigationSequence、ui_fullscreen.rs の embedded / separate / detached gap surface、ui_metadata_panel.rs の panel frame。画像未確定でも同 viewer の panel presentation を維持し、現 full_rect・lock 設定から共通 media/panel rect を解決する。viewport の生成・host identity・placement は変更しない | 親が source 調査と照合し、gap surface が共通 panel geometry owner を迂回する欠落の修正と判断。timer/repaint/lock 保存復元ではない。可変設定の二重 owner を作らず、capture 成否に panel 寿命を従属させない。利用者指定により旧 ClaudeCode 検収は独立 Sol / xhigh へ移行し、独立 Sol は意味入力から現 rect/DPI で再解決・live lock 状態・4 入口の共通 answer・gap shell の Retained 維持を条件に構造方向承認。親と実装担当も合意し、この契約で着手する。詳細は duplicate-detection-feedback-20260909.md |

| 2026-09-09 | dupe 類似移動の opt-in 診断: park / retire / failure 時の trace 終端補完（実装・独立 Sol レビュー・本体7958件全体 gate 完了、診断portable更新済み） | app.rs / ui_fullscreen.rs の既存 pending・sequence 診断 helper と app/viewer_context_registry.rs の既存 park / Drop。既存の要求受付・cancel・viewport・選択・host ownership は変更しない | 親と独立 Sol / xhigh が §2 を照合し、既存 owner の退役時に診断 provenance を終端する責務の補完であり、移動不能の症状パッチではないと合意。新規 detached 状態・delay・retry・repaint は追加しない。利用者指定により旧 ClaudeCode 検収を独立 Sol に移管した扱いを継続。対象は pause checkpoint の最終レビュー P2 対応で、検証結果は duplicate-detection-feedback-20260909.md に記録する |

| 2026-09-09 | dupe main embedded の RequiredFullscreenTarget 完了回収漏れ修正（実装・独立レビュー済み） | app.rs の main embedded post-render / early-return。main 所有の物理 scan のみ対象とし、active detached や通常 Pane/Grid の所有・優先順位は変更しない | 実機18入力は受付後main pumpに到達しないことを親・実装Sol・独立Solが照合。既存のtyped requestを所有するcontextで完了を回収する接続修正で、timer/retry/追加boolによる症状回避ではない。close/page-navを先に処理するpost-renderを選び、Requiredだけを回収することで入力優先を維持する。ユーザー指定の旧ClaudeCode検収から独立Solへの移管を継続。actual App::update経路のEmpty→完了、同frame Esc/page優先、通常purpose非消費、他context非消費の5回帰PASS。独立Sol P1/P2なし。全体gate本体7963件PASS、portable更新済み。実機未確認 |
| 2026-09-11 | `viewer_context_audit` の A4/A6 を現行 context API と test child module に追随 | `ContextRef::similar_panel` と App の preview poll / final-cover invalidation を A4 exact surface に登録。preview poll は唯一の production consumer がある `crate::app` 内へ可視性を縮小し、final-cover invalidation は `prefs` consumer のため `pub(crate)` を維持。子 test file は inner `cfg(test)` / `cfg(all(test, windows))` を自己記述し、A6 は parsed file attribute を初期 test depth に反映 | runtime、bundle field、mount/swap/drop、detached predicate、viewport/host/geometry/focus/lifecycleを変更しない監査境界の補正。test-only API を個別例外へ逃がさず、inner cfg は許可し通常 file は引き続き拒否する unit test を追加したため、§2 の所有権制約を弱めない |
| 2026-09-11 | 動画→音声モードの Fullscreen input handoff を、可視 presenter HWND ではなく context-owned typed runtime で所有 | `src/app.rs` / `src/app/native_video.rs` の旧 entry target + exit pending を、exact context / item / source epoch / presenter HWND / committed-generation floor と `AwaitingPresentation / AwaitingFocus / HideRequested / SettledHidden / Cancelled / Exiting` を持つ一つの runtime へ統合。`src/ui_fullscreen.rs` は既存 initial `Visible+Focus` の実発行と exact `Some(true)` ack を渡すだけ。runtime は `ViewerContextBundle` の mount / park / restore / retire に従い、LiveMedia fork では exact context owner も同じ transaction で source から parked id へ移す。MainWindow / DetachedWindow は既存 surface が入力 owner なので viewport handoff を作らず、F12 gate と detached borderless / host resync の既存規則を維持 | Fullscreen presenter を music viewport の focus ack 前に `SW_HIDE` すると main が foreground になり、旧「audio mode なら presenter owner なし」という guard が session を閉じるのが根因。固定時間、追加 Focus、foreground 強奪、viewport recreate、detached 専用 bool を使わず、pre-focus handoff だけを main-focus guard にし、focus ack 後の hide request と pump hidden commit、rapid exit の show を型で順序付ける。VST teardown 後も同じ handoffを再利用し、初期 active generation 1 / committed floor 0 を合法とする。既定 VST なしは隔離 portable 実機対象、VST ありは非対話遷移回帰までで live 未検証 |
| 2026-09-11 | 静止画 fullscreen の Disabled / Unknown 右ボタン認識を、`ViewerContextBundle` 所有の typed press state へ変更 | `FullscreenSecondaryPress` は `ViewerContextId` / items generation / index / `RightDragContext` を一つの owner として stamp し、新しい `secondary_pressed` edge だけで武装する。通常の AtRest mount → deposit → remount では同じ bundle と共に維持し、F12 window の複数 frame にまたがる release / long threshold を完了できる。sibling bundle は同じ index / mode でも消費できず、LiveMedia fork、別 index open、close、snapshot index-space 置換、modal / Edit / mode 変更では terminal にする | modal menu 終了後に残る `secondary_down` level を新規 press とみなして再武装していたのが根因。時間抑止、追加 repaint、detached predicate / viewport / host 変更は加えず、input edge と context-scoped owner の寿命を一致させる。ordinary detached roundtrip の短押し / 長押し、sibling isolation、fork / snapshot terminal を回帰で固定し、RingShortcut / MouseGesture と native video の既存 recognizer は変更しないため §2 に適合 |
| 2026-09-11 | native seek strip の resource session を `ViewerContextBundle` 所有にし、HUD の一時非表示を worker 終端から分離 | `VideoSeekStripRuntime`、同一動画だけ再利用する wave holdover、次 session id を bundle と一緒に mount / deposit する。ordinary detached AtRest と native placement switch は同じ session / decoder identity を保持し、presenter generation は event の到着先だけを検証する。LiveMedia fork は player と同じ transaction で所有を移す。snapshot は exact `SnapshotKey` / path / source epoch survivor に限り、open session と closed holdover の owner index / items generation を一緒に remapし、missing・別 key・別 path/epoch は terminal にする | HUD fade のたびに `HudHidden` を close として thumbnail worker / decoder を破棄し、保存済み Showing から直後に再生成していたのが根因。Hidden / Visible は成功した最終 native present の typed observation とし、Hidden 中は worker・cellを保持して新規 request / poll / periodic repaintを止める。実機で残った§1.211は、Suspended中に別slotのRequestがVisibleより先に拒否されrenderer dedup済みとなる順序欠陥と確定したため、Visible lifecycleとexact final windowを一つのlatest snapshotへ統合した。candidateもplacement Retire ack後だけ同じcompound snapshotを送る。session-bound commandは session / layout revision / committed generationで旧rendererを拒否する。detached predicate、viewport / host / geometry / focus model、通常 navigation は変更せず、cross-contextの誤利用・再生成・初期9セル定着をownership/lifecycle回帰で固定するため §2 に適合 |
| 2026-09-13 | §1.233: async sidecar restore 待ちの fullscreen folder navigation で旧 display unit または window lifecycle を維持 | `SidecarRestoreState` の既存 deferred fullscreen intent を exact projected context / items generation / folder / item identity で検証し、`ViewerContextBundle` 所有の `FsNavigationSequence::FolderItems` または従来の `FsHoldover::FolderNavigation` が世代交代を所有する間だけ共通 deferred-reopen consumer へ投影。capture済みなら旧unitを描画し、`FolderNavigation(None)`でもwindow/lifecycleを継続する。terminal 後は既存 `Display` target / presentation trace が退役を所有する。detached predicate、viewport / host / geometry / focus modelは変更なし | §209 の同期→非同期化で close と reopen が別 frame になった一方、navigation wait が sidecar owner を見ず holdover を解放していたのが根因。App-global bool、delay、追加 repaint、復元 gate 解除、補正前画像の先出しを加えず、MainWindow / linked sequence と detached physical 等の context-owned legacy ownerを同じ exact queryへ接続する構造修正。通常一覧・別context・discard/cancel/retire/mismatchを非待機にする回帰を含むため §2 に適合 |
| 2026-09-22 | 非 Windows CI 面の viewer-context identity / mutable dispatch を、既存の単一 context owner へ集約 | `src/app/viewer_context_registry.rs` に `cfg(not(windows))` の `viewer_context_main` / `projected_viewer_context_id` / `with_viewer_context` facade を置き、唯一の `ViewerContextId::single_context()` だけを現在 owner とする。`tools/viewer_context_audit` の A4 surface も同じ 3 API の非 Windows fingerprint を明示する。コレクションの物理 folder scan 完了は既存 `collection_owner` を navigation / sort refresh へ欠落なく渡す。Windows の registry、detached predicate、viewport / host / geometry / focus / lifecycle は変更しない | 親と独立 Sol / xhigh reviewer が、各 caller への cfg 分岐追加ではなく platform ownership boundary で既存の一所有者モデルを表す構造修正と確認。不正 ID は Windows の未登録 ID と同じ `MountError { residence: Unknown }` で拒否し、正規 ID だけ closure を直接実行する。新規状態、bool / Option、guard、delay / retry / repaint を追加せず、Windows 実行時のコードと意味を変えないため、detached の症状パッチではなく §2 に適合する |
| 2026-09-22 | fresh detached open の async sidecar restore 待ちを、既存 runtime reducer の `Opening` / `Resuming` が初回 viewport render まで所有 | `begin_active_detached_session` は publish 時に pre-viewport state を `Active` へ上書きせず、`mark_active_detached_viewport_rendered` だけがその initial open / resume の `Opening` / `Resuming -> Active` を確定する。Image / BookFolder / ZIP / PDF と、それらへ収束する変換書庫・コレクション・bookmark の共通 constructor / scan / enumerate / sidecar continuation を対象とし、scan・enumerate・password・deferred-open・sidecar identity の失敗 / cancel / discard は projected context の一つの typed terminal event から `Closing` へ進める。Active detached navigation の既存 pending owner、通常 fullscreen、F12 の既存 anchor、fullscreen folder navigation / 連結読みの §1.233 owner は変更しない | v4.0.0 実機ログでは session publish 後、sidecar restore 開始と同じ update 内に `active_terminal_before_viewport -> target disappeared` が10回反復した。`should_drop` 到達は `fullscreen_idx=None && !active_detached_transition_outstanding() && !fs_viewport_shown` を確定し、ログの `transition=0` は outstanding 件数ではなく presentation observer ID だった。根因は `Opening` を早期消去し、初回 open の lifetime を sidecar continuation を含まない複数 pending の OR から再構成した BA-7、同一 update の premature terminal は BA-5 の表出。App-global sidecar guard、新規 bool / Option、時間窓、delay / retry / repaint / reset / silent fallback は追加せず、context-owned lifecycle と producer terminal を一つの reducer 契約へ揃えたため §2 に適合する。live `SidecarLoadContinuation` を用いた begin -> wait -> resume -> viewport 回帰、identity mismatch の Closing / sibling isolation、bookmark failure terminal を追加し、detached 回帰群を通過した。履歴監査では async sidecar 化を含む v3.10.0 にも同じ構造欠陥があり、`a81f13ced` は根因導入ではなく発現 timing への影響候補と判定。親と独立 Sol / xhigh reviewer は、bookmark terminal と passive HWND 再生成を含む lifecycle 棚卸し後に §2 適合・残存 finding なしで合意 |
| 2026-09-22 | detached の fresh open / F12 で、内容 producer の完了前に安定 window を公開し、通常 fullscreen と同じ loading placeholder から同一 window の通常表示へ遷移 | `src/ui_fullscreen.rs` の通常 fresh-load placeholder を共通 helper 化し、既存 detached builder・visibility・activation/focus protocol と同じ stable `ViewportId` で最初の host を描く。実 callback 後だけ `Opening / Resuming -> Active` とし、`ActiveDetachedSession::content_phase` の `Preparing / Ready` が loading render 後から最初の通常 content render までの owner を表す。`src/app.rs` / `startup_ops.rs` / `bookmark_browser.rs` / `ui_dialogs/archive_convert.rs` で Image・BookFolder / 画像フォルダ・ZIP・PDF・変換書庫・Collection・bookmark book/media の producer を `DetachedSessionLease` へ接続し、成功は同一 context / window を継続、失敗・cancel・timeout・X / Esc・replacement は exact lease だけを terminal にする。Folder candidate の scan は main の既存 navigation arbitration owner に残し、purpose が detached lease と collection owner を運ぶため、画像本は shell を充填し、mixed は shell を閉じて完了 scan を通常 navigation tail へ一度だけ渡し、新しい main 操作や stale collection revision が勝つ場合は巻き戻さない。PDF/background の同時実行数は変更しない | 遅い PDF open 自体を短縮・再試行・別 queue 化する変更ではなく、「操作時点で window identity と initial-open owner が未作成」という lifecycle / ownership 境界を修正した。App-global detached bool / `Option` sentinel、時間窓、delay、polling workaround、別 loading UI は追加せず、既存 runtime reducer・typed request owner・canonical fullscreen placeholder に統合している。loading viewport を実際に描く前は `Active` にせず、描画後も `Preparing` が複数 frame の producer 生存を所有し、通常 content の実描画だけが `Ready` にするため、`1ffce8118` の「viewport 前 Active による同一 update 破棄」を再導入しない。sidecar wait/mismatch、sync build failure、folder arbitration、変換 / bookmark terminal と stale sibling isolation、password dialog cleanup を状態遷移回帰で固定する構造修正であり §2 に適合する |
| 2026-09-25 | §1.237B R2: ファイル名スタックの reload 後の選択復元を、パスではなく typed な group key で行うため、`ViewerContextBundle` の `stack_toggle_select_path: Option<PathBuf>` を `stack_selection_target: Option<StackSelectionTarget>` へ置き換え | `src/app/viewer_context_registry.rs` の bundle field、mount / deposit / swap の field 列挙だけ。物理フォルダの評価順は main と detached が共有する既存の folder load 経路の中で読み取りと並べ替えを行い、detached predicate、viewport / host / geometry / focus / lifecycle は変更しない | 評価順では reload で代表 member が変わり stack の `perf_key` (代表の path) が一致しなくなるため、同じ一覧内で不変な group key を選択の identity にした。既存 field の型を置き換えるだけで新規 bool / Option / delay / retry を足さず、所有 context と寿命は旧 field と同じ。独立 Sol / xhigh reviewer が R2 レビューで「選択 target を所有 bundle に保つ」変更として確認し ACCEPT、親 (ClaudeCode) も同意。main + detached で sibling の items / cache / generation が不変な回帰を `multiwindow_scenario_tests.rs` に追加したため §2 に適合 |
| 2026-10-08 | §1.344 F11中のlocked chromeをexact表示先の実効値へ投影 | `src/app.rs::apply_detached_viewer_borderless_target`のapplied同期・native初期config・既存右close ownerのpicker終了、`app/native_video.rs`のraw snapshot factory / Prepare既存host claim / contextごとのcache player・source-swap待機outputへの設定同期 / 右close、`ui_dialogs/preferences.rs`のOK境界、`ui_fullscreen.rs`のprojected window binding / active host解決・navigation continuation / holdover / geometry / hit / navigator、`ui_helpers.rs`の純resolver、`ui_metadata_panel.rs` / `ui_music_panels.rs`の右×、`video/mod.rs`のconfig / Prepare payload / deferred snapshot適用、`video/native_presenter/{render_core,overlay_draw}.rs`のdraw / DComp予約 / HUD region / 同core操作可視性 / 明示close。native probeのconfigとテストも型へ追従。`app/presentation_transition.rs`のreducer、phase / effect / commit / retire / abort条件、target-changeのopen ownerは変更しない | 利用者の実装指示でClaudeCodeと独立Sol / xhigh reviewerの構造合意を確認。raw lockを保持し、exact window binding / host incarnation / HWND・既存native generationとcoreのplacementから派生する値をdraw / layout / hitへ揃える所有境界の修正で、描画だけの症状guardではない。viewport / host / placement / focus owner、rect捕捉、geometry heuristic、時間窓、復元bool / pendingを追加せず、main / siblingのlockとresource ownerを変更しない。自動回帰と利用者実機確認の結果は[実装記録](fullscreen-locked-chrome-suppression-plan.md)へ記録する |
| 2026-10-08 | §1.344 実装レビュー追補: 音声VST shellの右× routingと同core入力回帰 | `src/app/native_video.rs`の既存shell allow-listと実handler回帰、`src/video/native_presenter/render_core.rs`のmandatory GPU資源 / CPU overlay状態の分離・既存resize dimension境界・native入力から最終描画 / hidden cleanup / release-cancelまでの回帰。detached predicate、host identity、placement reducer / phase / effect / commit / retire / abort、viewport / focus / capture ownerは変更しない | 利用者提示の独立実装レビューで構造判定への同意を再確認。既存close ownerへのrouting漏れを修正し、同coreの操作維持を描画・入力の実consumerで検証できるようにした追補。保存lock、実効投影と既存ownerの意味を保持し、GPU資源のoptional化、新しい状態組み合わせ、症状guard / 時間窓 / geometry heuristicは追加しない。実施結果は[実装記録§13](fullscreen-locked-chrome-suppression-plan.md#13-実装レビュー追補2026-10-08)へ記録する |
| 2026-10-08 | §1.352 音楽HUDと中央コンテンツの矩形責務を分離 | `src/ui_fullscreen.rs` の既存 `ui.max_rect()` を音楽描画入口へ値として渡し、上下HUDの描画とwidget hitを全viewport矩形から導出する。中央と右予約済み帯は既存のcontent / right-band helperを使う。音楽背景・bookmark / normalizeモーダルの外枠も全viewportへ揃える。detached述語、host identity、HWND、placement / commit / abort、viewport生成、focus / capture ownerは変更しない | §2を再読。利用者が採用したHUD / contentの責務分離を実装する構造的な配置修正。縮小後の幅からviewportを逆算せず、新しい状態・症状guard・時間窓は設けない。mouse / touch入力と狭幅 / F11の回帰、snapshotで確認する |
| 2026-10-08 | §1.351 測定中の項目移動を既存HUDの単一producerへ集約 | native_presenter/{render_core,overlay_draw}.rsのフレーム内HUD配置・描画順・モーダルhit遮断・scan中の下部HUD touchを既存touch latchへ接続、ui_helpers.rsの矩形分割、ui_music_panels.rsの音楽HUD↑↓・進捗描画、ui_fullscreen.rsの既存全viewport値からHUD矩形を渡すcallsiteと回帰、app/native_video.rsのshell gate / Escのhandler回帰（テストのみ）。既存NavigateItem / music_navigate_fileへ接続し、音声専用VST shellのallow-list・key gate・Esc寿命は変更しない。detached述語・host identity・placement / transition / viewport生成・focus / capture ownerも変更しない | §2を再読。利用者採用のQ1/Q2/Q3に従い、既存scan状態から一時配置を導出し、描く矢印と入力遮断の矩形を同じ値へ集約する構造的変更。HUD到達性を新規表示bool・代替パネル操作・別navigation owner・時間窓で補う症状パッチではない。通常再生のcompactionと既存window ownershipを保持する。実装の独立レビューは別途行う |
| 2026-10-08 | §1.351 実装レビュー追補: 狭い音楽HUDの入力所有 | `ui_music_panels.rs`の既存volume / speedのdisabled登録、共通HUD矢印producerのscan overlay後の描画・入力登録、snapshot用volume矩形の共有。`ui_fullscreen.rs`は実HUDの360pt / 400pt / 548pt click・touch回帰の追加のみ。detached述語、viewport生成 / placement / focus / capture、native presenterとVST shellのownerは変更しない | 独立レビューの構造判定への同意を維持した利用者修正指示の範囲。既存scan ownerから非操作controlの入力所有を除き、同じrect / widget ID / music_navigate_fileを一度だけ描画・登録する責務修正。新しい表示state・幅制限・別navigation owner・時間窓を追加せず、通常HUDの配置を保持する。結果は[動画Normの追補](video-architecture.md#1351-実装レビュー追補-狭い音楽hudの入力所有)へ記録 |
| 2026-10-09 | §1.351 実機・再レビュー追補: 音楽HUDの配置と表示対象 | `ui_music_panels.rs`のモーダル測定用下段row配置・描画とHUD返却矩形、`ui_fullscreen.rs`のactive / ParkedLive callsiteが渡す描画区分とprogressへの同じ矩形の接続、実HUD・同じidxの別context描画回帰。snapshotは同じrow rendererを使用。detached述語、viewport生成 / placement / activation / focus / capture、native presenterとVST shellのownerは変更しない | §2を再読。利用者が指示した単一配置ownerと表示対象の所有境界修正。前面塗りで重なりを隠す方式を、全項目の予約と既存scan owner由来の型付き描画区分へ置き換える構造的変更。別contextの測定状態をParkedLiveへ流さず、通常配置を保持する。新規永続state・幅制限・navigation owner・時間窓は追加しない。結果は[動画Normの検証追補](video-architecture.md#1351-実機再レビュー追補-音楽hudの配置と表示対象)へ記録 |

### 2026-10-08 §1.347 音声 NoArt の cache 削除時再調査

registry protocol・binding・detached 述語・viewport routing・構造状態は変更しない。
既存 projection / AtRest bundle の Audio NoArt / Failed を、明示 cache 削除完了の scope 内だけ Evicted へ戻す。
Loaded / Pending、generation、cancel token、他親 / drive の scope 外終端を保持する memory-only helper を使う。
一時 mount による reconciliation / I/O は行わない。通常 open / close はこの mutation を発行しない。
進行中の表示 / worker owner は既存のまま。[仕様・簡素化](audio-album-art-plan.md#43-組み合わせを減らすために検討した案)。

### §1.337 EffeTune 自動表示の全画面 projection (2026-10-08)

利用者から独立レビュー承認済みの effetune-auto-open-plan.md に従う実装指示を受領した。
別窓の症状修正ではなく、全ローカル閲覧窓の全画面を自動表示から除くための正本公開である。
意味上の presentation／content／F11 変更境界から既存 GuiGate の Fullscreen bit を更新し、
ContextRef には ViewerSession.presentation を読む accessor だけを追加する。
context mount／swap／退避だけで別 context の全画面抑止を消さない。
受動別窓 builder は従来どおり decorations=true を要求する。geometry 判定、HWND 取得、時間窓、
別窓状態 flag、viewport 再生成・保存経路は追加しない。兄弟 context の非起動テストを追加した。
製品は起動せず実機確認は利用者検証へ残す。実装差分の独立レビューは未実施。

### 2026-10-09 v4.5.0 CI viewer-context audit の現行契約への追従

43c170c4f で停止を再現。旧 `start_loading_items_inner` の A2b 登録が stale で、
その修正後は A4 / A6 の 32 指摘を確認した。製品動作・registry protocol は変更しない。

- A2b: §1.339 の成功採用分離 (56c11e621) により prepared metadata / projection の
  `mem::take` が移った `install_loading_items_inner` へ同じ限定登録を移す。
  App / 既存 context の抽出ではなく、採用済み宛先への完成 payload の install である。
- A4: RAW (3e57109e4) の `ContextAsyncOwner::RawPages` / 19 件の `ALL` と
  読取専用 `ContextRef::raw_pages`、§1.337 の `ContextRef::presentation`、
  §1.347 の `invalidate_audio_art_terminals_after_catalog_maintenance`、
  §1.350 の `invalidate_converted_archive_sources_in_parked_contexts` を正確な指紋で登録。
  RAW は context の demand / park owner、presentation は所有表示状態の読取、
  二つの invalidation は明示 cache 削除の既存 mutation を生存 owner に伝える境界である。
- A6: 親の test cfg のみで囲われた `book_resume_meter_tests` /
  `media_resume_meter_tests` / `rar_archive_cache_tests` / archive dialog の `rar_cache_tests` /
  `effetune::delivery_tests` / DSP `fake_transport` に同等の inner test cfg を明記する。
  Windows / non-portable の追加条件も維持。既存の単一ファイル監査が test 所有を確認でき、
  production から test API を呼べないという規則はそのまま残る。

規則・閾値・ファイル除外は変更せず、A2b の stale 検査、A4 の完全一致、A6 の
production 呼出し拒否を維持する。新しい状態や runtime 経路は追加しない。

検証: `cargo test --locked -p viewer_context_audit` 36 件成功、
`cargo run --locked -p viewer_context_audit` exit 0。`--no-allowlist` は
既存の限定登録 5 件の A2b だけを再検出 (期待する exit 1)。
関連 lib の `resume_meter` 75 件 / `rar_` 96 件 / `effetune` 85 件成功。
`cargo fmt --check`、通常 / portable core check、`git diff --check` 成功。
全変更ファイルの CRLF を維持し、製品起動・コミットは行っていない。


### 2026-10-09 v4.5.0 master と §1.345 の統合

利用者指定のmergeでは、出荷済み§1.339のmain専用facet/adoption proof、
BookmarkBrowserBuildのSurface lease・switch sequence、§1.355のtyped RAR header証明を保持する。
§1.345の本内bookmark rows・policy key・request・draftとページ対応表は既存の
ViewerContextBundleで引き続きswap/park/dropし、mainの全体bookmark buildとは共有しない。
全体buildの既存結果に登録総数・可視性通知・音声sidecar mapを揃え、採用成功後に公開する。
親移動のキーと背景操作はmasterの共通入口を使い、その入口へ§1.345の既存direct-reader退役を接続する。
新しいcontext registry、detached述語、viewport/placement、待機・retryを追加しない。
実装担当と独立Sol / xhigh reviewerは、既存ownerを保つ統合であり§2の症状パッチではないと合意した。
viewer_context_auditはmasterの規則・既知項目ゼロを保持し、§1.345の四つの読み取り専用ContextRef APIの
fingerprintだけを用途を説明して追加する。新しいmutating APIを包括的に許可しない。

同じ統合テストで、閲覧履歴loading shellのidentity準備中にsource worker応答を回収すると、
masterの`prepare_visible_install`がbusyで拒否した後に応答を失うことを確認した。
既存consumerはcontext/items世代/switch sequenceの失効を先に確認し、その後は既存sidecar ownerの
準備中に受信せず、同じPendingに応答を保持する。準備終了後に一度だけhydrateする。
masterの採用拒否境界は維持し、bool・registry・retryを追加しない処理順の接続として、
実装担当と独立Sol / xhigh reviewerが構造面で合意した。回帰は準備中の応答保持、
行・map・surface世代の未変更、準備完了後の同じsurfaceへの採用を本番consumerで検証する。

空のloading shellからの即時ナビゲーションも出荷版のまま保つ。
共通`begin_sidecar_restore`は、既存ownerのbusy判定後、`items.is_empty() && !restore_sidecar`
ならI/Oの不要な`empty(policy)`を同期確定し、既存display continuationへ進む。
特定pathを例外化せず、空でもsidecar復元対象なら元の復元手順を維持する。
独立Sol / xhigh reviewerは、採用済み入力の同期処理であり継続の義務を失わない構造と確認した。
受信延期の回帰は既存の`prepare_current_listing_page_identity_index`を同じshellに開始して実際の
準備中を作り、保留応答の保持とその後の一度だけの採用を確認する。出荷版の即時reselect回帰も保持する。

### 2026-10-10 §1.360 と master / §1.345 / next-qa の統合

利用者指定のmergeで、§1.345のsidecar・可視性projectionとページidentity ownerを保持し、
サムネイル要求は§1.360のcontext-local `ThumbnailRequests`へ集約する。
live-park復元のitems世代更新は同じownerで要求・CPU画像を退役させ、削除済みの分散状態を再導入しない。
可視性で除外されたarchive pinのfallbackは元要求のrow・request ID・items世代・入力sequence・
context epoch・優先度を継承し、元contextへ一度だけ画像とworker終端を返す。
QAのcache-read witnessは相関済み画像の受理時に記録し、進捗は既存の通常要求projectionとkeep内画像から導出する。
detached述語・viewport生成・placement・focus・registry protocolは変更しない。
これは両側の既存ownerを保持する統合であり、新しい待機状態・retry・時間窓を追加しない。

### 2026-10-11 §1.341 Stage 1: book leafとcanonical flat完了のcontext所有

§2を確認し、利用者指定の段階実装としてR7 `fa5119c19`（独立設計ACCEPT）の通常Single/Pair投影を接続する。
各頁のnormal prepared geometry/素材とlayoutのH/gを同じpassへ提出し、leafのpartial receiptは全頁navigation完了に使わない。
割込み/自然終端は既存context所有presenterの`Completing`へ移り、取消targetのcanonical flat accepted receiptを採用してから
一つの解決済み通常navigationをcommitする。root入力はframe-localにowning callbackへ委譲し、
終了入力→commit→fresh page snapshotを共有する。媒体/host経路が変われば旧canvas/footerを終了して既存media-switchへ戻す。
F12 independent stillの既存動画拒否を通し、callbackから同viewportを再showしない。

create/mutate/adopt/cancel/dropはmounted presenterと同じViewerContext bundleに留める。
normal mount/depositでは取消せず、forkは新しいInactive presenterを作る。兄弟窓のread-only open/closeは元contextを失効させない。
全体設定変更時のeffect取消は各contextを回る既存ownerで行い、既に必要なflat完了を残す。
outputのbatch lease/VRAM dedupを保ち、normal cacheの素材を追加decode/uploadしない。
cover/中央単頁/splitと継続操作はStage 1では理由付きinstant、native/navigation機能は通常handlerを維持する。

この変更はcontextの提示証拠と入力・描画捕捉の順序を揃える構造修正であり、症状guard・sleep・別pending queueによる修正ではない。
変更範囲は`src/page_turn_animation.rs`、`src/ui_fullscreen/page_turn.rs`と同`barrier.rs`、`src/ui_fullscreen.rs`、
`src/app.rs`、`src/app/gamepad_input.rs`、`src/app/viewer_context_registry.rs`と関連tests/goldens/docs。
R7の独立設計ACCEPTを根拠とし、この実装差分の独立完了レビュー・実機motion/性能受入れは未了。
検証証拠は[page-turn-animation-plan.md §19](page-turn-animation-plan.md#19-stage-1--通常頁の実装と早期motion評価2026-10-11)と
`target/A-1341-stage1-msg.txt`へ記録する。

### 2026-10-11 §1.341 Stage 1実機追補: 入力factと受理診断の所有境界（確認待ち）

§2を再確認した。fullscreen/F12共通の`page_turn_pre_draw`で同じpassのkeyboard ownerを先に確定し、
owner不在を抑止と誤認してkey factだけ捨てる順序を修正する。rootに限らず同じ観測入口へ適用する。
gamepadは既存mounted destinationとsampled batchを維持し、入力ゼロpollからContinuous factを作る処理を除く。
通常analog終了/reset、normal mount/deposit/fork、兄弟context、viewport/HWND/placementは変更しない。
受理済みnavigationのoffer/exclusionは実producerのIDを受け、既存transactionで理由付きskipを一回記録する。
診断用の欠落IDはExcluded状態に留め、新input/pending/queueやfreshness時間窓へ使わない。

これは入力所有と受理の同じ境界に戻す構造修正であり、release無視・取消抑止・追加waitによる症状パッチではない。
変更範囲は`src/ui_fullscreen/page_turn.rs`/`barrier.rs`、`src/ui_fullscreen.rs`、`src/app/gamepad_input.rs`と実handler回帰。
利用者指定のbug fixとして実装し、独立完了レビューによる構造確認は未了とする。
詳細・実機反証は[page-turn-animation-plan.md §20](page-turn-animation-plan.md)、検証は`target/A-1341-stage1-fix-msg.txt`。

### 2026-10-11 §1.364 D2f: import取消の失効を既存maintenance ownerへ集約

利用者指定の構造修正として、import workerがすべてのErrからglobal失効を作る経路を撤去する。
manifest/preflight取消・エラーは変更なしleaseとして扱い、実変更scopeの公開と読めないsnapshotの
既存global fallbackをserviceのEnd境界が所有する。phase状態や失敗分類を増やさない。
別F12のfresh Common捕捉→mainの別フォルダimport取消/エラー→元Common終端を通す回帰を追加し、
saved調整の採用とmain owner/items/indexの不変性を確認する。確定item後の取消も対象scopeだけを更新する。
製品コードの変更はimport producerだけで、detached述語/viewport/registry/採用ownerは変更しない。
失効通知の責務を既存ownerへ集約して不要な組合せを除く構造修正であり、症状guardではない。
詳細は[spread-shift-memory-plan.md §11.9](spread-shift-memory-plan.md#119-d2f-書込み前のimport取消と変更なしlease2026-10-11)。
本記録は独立構造合意・完了レビューや製品起動・実機受入を表さない。

### 2026-10-11 §1.364 D2e: retained読取由来とscope資格の所有

利用者指定の構造修正として、依存完了のCaptured/Expiredを型で分離し、現epochのCapturedだけを
viewer採用境界へ通す。F12のretained ownerは失効時にaccepted調整・projection・commandを保ち、
初回Commonはcapture時の調整なしと元のresume fenceを保つ。cause別の解除guardは追加しない。
maintenance資格も既存service/FIFO/leaseに集約し、対象scope/root familyだけを更新する。
別本の改名ではretained readを失効させず、実handler回帰で調整済みF12と無関係なmainの不変性を確認する。
同本改名の失効でもaccepted ownerを保ち、次の通常再入場で得た現epochの不在だけが解除できる。
detached述語/viewport/registry、改名待機、live-follow、新しいcontext状態やretryは追加しない。
失効とrow不在の組合せを採用ownerの型とscope所有で除く構造修正であり、症状パッチではない。
詳細は[spread-shift-memory-plan.md §11.8](spread-shift-memory-plan.md#118-d2e-retained保持とscope単位のmaintenance資格2026-10-11)。
本記録は独立構造合意・完了レビュー、製品起動や実機受入を表さない。

### 2026-10-11 §1.341 Stage 1追補: resolved入力handoffのviewport/frame所有

§2を再確認し、利用者指定の実機入力修正としてui_fullscreen/page_turn.rsの既存transaction境界を変更する。
子callbackで捕捉したoperation IDと現在destinationが一致する場合は、callback外ROOTでの受理まで元factを保持する。
裸のframe番号を別viewport間で比較せず、既存observed_frameを(ViewportId, frame_nr)にする。
固定矢印とFsPageNext/Prevは実typed consumerが選択したIDをそのままhandoffする。
新pending/queue/bool、detached述語、viewport生成・focus・配置・mount/deposit/fork、通常navigationを変更しない。
単頁の固定背を明示し、終端RTLの背座標診断を直すが、既存の四方向投影goldenは不変。
同じcontext所有の受付でsource/phaseを失っていた根因を除く構造修正であり、時間窓・待機・症状guardではない。
child handler→ROOT受付→child提出と、元factを保持したskip一回の回帰を追加する。
利用者の構造修正指示を根拠とする。本記録は独立レビュー合格や実機の見え方受入れを表さない。
詳細は[page-turn-animation-plan.md §21](page-turn-animation-plan.md)、検証は`target/A-1341-stage1-fb-msg.txt`。

### 2026-10-11 §1.364 D2d: Commonの独立resume依存保持

利用者指定の構造修正として`spread_shift::RestoreReadDependencies`の完了境界を変更する。
maintenance epochで失効したshift recipeだけを除き、元のresume receiver/取得結果を保持する。
Common全体を破棄せず元の固定読取点で初回採用を終えるため、別窓の後着Recordを混入させない。
三つの受信順と、同本/別本openと改名の実handlerからCommon終端までの回帰を追加する。
改名待機・live-follow・再要求・新しいcontext状態、detached述語/viewport/registryは追加しない。
失効の責務を独立依存へ限定する所有境界の修正であり、症状guardや待機による修正ではない。
設計の説明は[spread-shift-memory-plan.md §11.7](spread-shift-memory-plan.md#117-d2d-epoch失効と独立resume完了の分離2026-10-11)。
本記録は独立構造合意・完了レビュー、製品起動や実機受入を表さない。

### 2026-10-10 §1.342 HUD fit popup の利用可能高・入力所有修正

§2を読んだ上で、利用者指定の構造修正としてui_fullscreen.rsの共通HUD popup描画境界を変更する。
現在viewportの余白・HUD位置から本文の親領域を明示確保し、内容が収まる場合は自然高へ縮める。
背面panel描画前に既存fit / spread / slideshow / 投影方式 / 回転popup、静止画seek列menu、
overflow panelのwheelを退避し、frame-localの配送先に対応する描画境界だけで戻す。
overflowは描画・hitと同じ既存矩形内だけを所有し、外側の操作・非modal性を維持する。
全前面描画後に残りを消費し、閉じるframeも同じ所有とする。ui_metadata_panel.rsは実ScrollAreaの
offsetを観測するtest-onlyの接続、ui_fullscreen.rsは実overflow ScrollAreaの同様の接続を持つ。
実HUDの開閉クリックと背面offset・閉じた後のwheel配送を検証する。
vendor/egui/src/input_state/mod.rsはInputState ownerの未配送wheel平滑化分を破棄するAPIだけを追加し、
前面targetが閉じた終了境界に接続する。新規wheel・touch入力、開いている間の平滑化は維持する。
tests/ui_snapshot.rsは既存の共通GPU harness・fixtureで通常 / 狭窓 / 縦長のfit popupだけを検証する。
新しいdetached predicate、host identity、placement / focus / recreate、context bundle状態は作らない。
描画・入力の既存ownerで利用可能領域と配送順を揃えるため、症状guard・待機・repaintによる修正ではない。
利用者の構造修正指示を根拠とし、本差分の独立レビュー合格を先取りしない。
本追補（d138a9a51後）の変更はui_fullscreen.rsとvendor/egui/src/input_state/mod.rs、
本§11とfullscreen-specified-scale-plan.md §23だけである。metadataの製品処理、tests/ui_snapshot.rs、
snapshot PNGは変更せず、既存の実metadata観測とsnapshot harnessを再利用する。

#### 2026-10-10 bd0104aa0後: キー終了・固定ナビゲータへの配送補完

本追補はui_fullscreen.rsのframe-local前面wheel ownerを、キー処理とナビゲータ入力より前に確定する。
キーでoverflowが閉じたframeも既存転送を維持しつつ、前面終了境界で入力と平滑化残りを消費する。
固定ナビゲータの即時入力とsimilar preview予約入力は同じraw入力コピーを使い、前面所有wheelだけを除く。
元のbegin-pass記録とpointer / focus / releaseを保持し、前面外と終了後の新規wheelは既存ownerへ戻す。
ナビゲータ全体の無効化、新しいApp状態、detached述語・viewport生成・placement・context bundle変更はない。
既存所有者への入力順序と射影を揃える構造修正で、症状guard・時間窓・待機による修正ではない。
利用者の構造修正指示を根拠とし、本追補について独立レビュー合格を主張しない。
実render_fullscreen_viewportでキー終了＋wheelと右上固定ナビゲータの実重なりを回帰検証する。
変更範囲はsrc/ui_fullscreen.rs、本§11、fullscreen-specified-scale-plan.md §23、vendor/egui/PATCHES.md。
vendorのAPI実装自体は変更せず、台帳へ破棄対象・呼出境界・更新時の保持差分を補う。
snapshot PNG、runtime、metadata製品処理は変更しない。

### 2026-10-12 §1.341 見開きの横長素材正規化

§2を読み、利用者指定の構造変更として既存context単位page-turn presentationのshape admission、
canonical projectionと実occurrence receiptの境界を揃える。横長の二faceは一つの通常resourceを
共有し、Vacantはsurface/occurrenceを持たない。lease/pin/context bundle、通常mount/deposit、
viewport生成・host選択・focus・close/continuationのownerは増やさない。F12も同じ投影境界を使う。
src/ui_fullscreen.rsの変更はtest-only描画fixtureの寸法/回転を通常素材から取る部分のみ。
この実装指定を根拠とし、独立レビュー合格・実機受入れを先取りしない。

2026-10-12独立レビューP2の追補: contextに保持したoutgoing flatのcontentを受理境界で
現content（設定gapを含む）と照合し、古ければpin/offer前に理由付きinstantとする。
形状由来gutter差の投影許可は維持する。既存contextの素材有効性検査のみで、owner・
lease lifecycle・mount/deposit・viewport経路や待機stateは変更しない。再レビューは別途。

2026-10-12実機追補（page-turn plan §25）: 同じcanonical captureでnative ROI端の
float丸めを小さいsource texel許容で扱い、許容した端をclampしてnative UVへ写像する。
本当に不足するROIは引き続き拒否する。単頁の静止下頁は常に自身の通常rect全体を使い、
leafだけが自身の背で回転する。F12も同じcapture/projectionを消費し、context owner、
viewport述語/生成・mount/deposit、batch lease・VRAM dedup、終了/continuation経路は変えない。
利用者指定の素材/投影境界修正として記録し、独立レビュー・実機受入れを先取りしない。

同日の比較案追補（page-turn plan §25.3）: 単頁のleaf自身の背と、旧→新へ移動する背を
暫定設定で比較する。移動背の補間だけを見開きoption Aと共用し、単頁の下頁は両案とも
canonical rect全体で静止する。選択は既存TurnRecipeへ固定し、設定変更は既存全context
取消を共用する。独立設計レビューはこの素材/投影境界の構成へ合意し、症状パッチではないと確認。
detachedのviewport述語・生成・mount/deposit、素材leaseとcompletion ownerは追加・変更しない。

### 2026-10-10 §1.242 本の構成 — context投影・提示許可の所有拡張 (設計)

本の構成設計R6は独立再レビューACCEPT。330e070f6でreceiptの所有表現を訂正した。
E §1.342統合済tree 76488f0ecをG0で再照合し、下記をcontext所有境界の構造的拡張として扱う。
G0差分の合意記録: 2026-10-10 独立レビュー (GPT-6.1 Sol / xhigh) がG0差分をACCEPTし、本記録の方針を「症状パッチではなく構造的修正」と合意。設計担当 (起草) と ClaudeCode (検収) も同じ主張に合意。
本記録は設計の接続範囲であり、製品実装/実行検証が完了したことを示さない。

本の列挙後に一つのprojection ownerでitems/identity/order/explicit unitsを確定し、
既存ViewerContextBundleが構成snapshot・revision・presentation permitを保持する。
mount/deposit/fork/park/closeは同じ所有contextの値を移し、現在mountのApp値で兄弟の構成/editor所在を判定しない。
DBサービスとsidecar同期receiptはApp共通storeに残す。receiptをF12 bundleへ運ばない。

editor draftはcontext所有、操作ownerはUI routerがmount非依存に一つ登録する。
start/save受付はRemote BeginAcquireと同じSessionHandle.innerの短い確定境界で順序付ける。
後から取得するRemoteは既存の全ローカル窓closeにeditorを含め、未保存draftを終了する。
送信済save ticketはApp共通worker完了管理へ残し、窓close/AI静止に加えてticket終端後に既存FinishAcquireする。
新しい取得拒否gate/別session owner/終了後draft回復は作らない。

★固定・元一覧・F12保持列の復帰はrecipeを保持する共通adoptionへ接続する。
Bookの依存が変われば既存reloadで更新し、結果一覧は構成保存を理由にrefreshしない。
各窓のidentity着地と、保存元から一回だけの共有resume intentを分け、復帰/自動reanchorから位置を奪わない。

連結読みは既存continuous unit/viewport表示ownerが新入場候補の許可要求を作る。
Checking/Hiddenをtexture選択・paint・layout/hit/traceへ渡さず、キャッシュを提示許可と同一視しない。
mode切替の新相方も同じ許可済みunit projectionを使う。連結読みを禁止せず、全結果の事前照合も追加しない。
EのContinuousSpecifiedFitReference/retained source/captured fit入力はそのcontextで維持し、
新しいunitの参照選択は許可後だけ。source/role/slot/sliceが変わる投影では既存の失効/remap境界を使う。
HUD editor entryはEのframe-local前面wheel ownerを共有し、閉じるframeに背面入力を漏らさない。

予定接点: app.rsのitems install/resume/既存close、app/viewer_context_registry.rsのbundle/復帰adoption、
app/snapshot_ops.rsの保持列復帰、ui_fullscreen.rsのunit/許可/連結表示/HUD、remote_ipc/session.rsとui.rsの取得barrier。
window predicate/HWND同定/placement/focus/viewport生成やrect一致捕捉を変更せず、
detached専用bool・repaint/retry/時間窓による症状修復を追加しない。
検証はG0 source照合のみ。実装後はcontext後着・兄弟不変・取得順反転・退避復帰・cached Hidden新入場・
mode新相方・E指定サイズ/前面wheelの自動回帰を実施し、実行証拠を別途記録する。

### §11 追補: §1.242 G1 recipeのcontext所有（2026-10-10、実装記録）

既存G0接点記録に基づき、itemsに付随するProjectionRecipeをViewerContextBundleの生成・
mount/swap・forkへ登録した。snapshotの元一覧／固定一覧にもそれぞれ保持し、元一覧への
F12復帰を含め、itemsと同時に対応するrecipeを戻す。Bookと抽出一覧の帰路をsurface名や
anchorから推定しないための所有境界変更であり、detached述語/viewport/placementへの症状patchではない。
A2の新規openはSingle、表示中forkはcapture-time modeを保持する。既存context退役/取消を使い、
兄弟へのmutation invalidationは追加しない。独立レビューや実機観測の結果をこの記録では主張しない。

2026-10-10 coordinator採択のA2帰還契約: 元の本の閲覧状態も既存snapshotに列と一緒に保存し、
固定解除の同じadoption内で戻す。F12 forkのsnapshotはこの退避値を運び、fork内の解除はmainや
兄弟の閲覧状態/列/workerを変更しない。DirectMediaの通常帰還は従来どおり。

### §11 追補: §1.242 G2B immutable構成readのcontext所有（2026-10-11、実装記録）

採択済みbook plan §7/§10の登録接点として、ViewerContextBundleへaccepted構成recordとscope/tokenを登録した。
new/default/destructure/swap/mount/fork/park/drop、元一覧のSnapshotViewingStateで同じownerを運ぶ。
forkはaccepted Arcを共有し、Prepare receiverは共有しない。読取PrepareはContextAsyncOwnerへ登録し、
parkの終端とretained contextでの完了を既存routerへ通す。実変更scopeだけ再照合し、無関係な本のitems/cache/recordを失効させない。
これは保存read payloadの構造的な所有拡張であり、detached述語/viewport/geometry/placementへの症状patchではない。
G3の表示投影とeditorは未接続。独立レビュー・利用者実機観測の結果は主張しない。

2026-10-11 G2B REVISE: 同じread ownerの応答採用で最新scope tokenを確認し、旧応答を最新Preparingへ
置換する。既存mounted async serviceは初回/別scope/更新も照合し、service drainは表示pass後の
共通更新境界へ移した。PreparingはROOTの既存遅延repaint契約へ接続し、退避ownerの完了を入力に
依存させない。既存context residence/mount/park/retireとreceiver所有を維持し、detached述語・viewport
生成・geometry・placement・新しいpending状態は変更していない。回帰と検証結果はG2B fix handoffに記録する。

### §11 追補: §1.242 G3 projectionと提示許可（2026-10-11、実装記録）

採択済みbook planのcommon projectionを、既存composition read ownerのProjecting phaseへ載せた。
receiverは一つのcontextに属し、scope/token/items世代が一致したreplyだけrows・identity index・unitへ一括採用する。
retained contextも既存async routerから回収し、forkはaccepted immutable projectionだけを共有する。
提示許可は別窓・別世代・別role/slot/sliceへ流用せず、forkでpending/Hiddenを共有しない。
park/abandon/close/source置換は同ownerのreceiverと連結要求をretireする。構成保存で抽出結果列をreloadしない。
snapshot復帰時は提示許可を新しく取り、保持rowsに対応するprojectionを戻してから最新scopeを照合する。
初回表示は既存deferred reopen、しおりは既存PendingBookOpenの資格確認phaseに継続を保持する。
source列挙待ちのdeferred reopenはsource完了境界だけが消費し、composition pollからは消費しない。
列挙・hydration完了後に構成が未採用なら、同contextの提示許可ownerの`AwaitingProjection`へ移す。
Composed/Automaticの採用でscope/contextと世代を一括更新し、取消・close・source置換は同ownerで破棄する。
待機表示もこのtyped要求に従う。全libで発覚したRAR/ZIP/CBR navigation失敗は、未完成rowsへ
再開していた所有境界の違反として直し、detached専用guardや時間窓で回避しない（BA-7の状態所有）。
これはG0で記録したcontext所有の実装であり、detached述語/HWND/viewport/placement/focusを変更しない。
窓専用pending bool、時間窓による回復、兄弟窓の一括resetは追加しない。
G4のeditor modal/save intentは未実装。独立レビューや実機観測の結果は主張しない。

G3 REVISE追補（2026-10-11）: required Hiddenの初回open拒否も、Missing/空列と同じ
`terminate_active_detached_open_before_viewport`へ渡す。通知だけでPreparingを残していたproducerの
終端漏れを補完する変更（BA-7）であり、既存context bindingとsession content phaseだけを所有証明にする。
loading shellがActiveとなった場合も同経路でClosing→context退去→session/runtime終了へ進む。
main/兄弟のitems・generation・選択・composition・cancel tokenは不変としてconsumer fixtureで検査する。
新しいdetached state、keep-alive guard、時間窓、HWND/placement操作は追加しない。

G3 文書方向追補（2026-10-11）: 構成解除・PC再入場・Remoteのbinding/方向解決を共有resolverへ集約する。
contextと共に保持する`BookCompositionSource::Document`に元EPUBのReadTarget/世代leaseを載せ、
解除投影workerがその世代の方向を使う。別viewerの新世代公開へ読み直さず、既存bundle/snapshotの
clone・swap・dropによるsource所有を維持する。PDF列挙は投影workerで行いUIで待機しない。
新しいdetached state/述語/viewport/keep-alive機構は追加せず、元世代の保持をconsumer fixtureで検査する。

### §11 追補: §1.242 G4 modal editorのcontext所有（2026-10-11、実装記録）

採択済みbook plan §8.1/§10.1/§10.2に従い、構成editorのdraft/phaseを既存ViewerContextBundleの
`composition_editor`へ登録する。new/default/destructure/swap/mountは一つのcontext所有stateを運び、
App共通のtyped operation ownerだけがrequest/contextの所在を保持する。兄弟描画の
`with_window_viewer_context`と既存async serviceの一時mountは許可し、global ownerを変更しない。
forkは元contextのeditorを保持し、新しい兄弟はClosedから始める。draft/requestの複製や移植はしない。
実際のindependent viewer開始はglobal modal ownerで受付を止め、owner contextのretireは
`close_composition_editor_for_context`で同じterminal closeを呼んでからregistryを退去する。
Remoteはeditor中でも後の取得を受け付け、mainのみ/fullscreenなしを含めglobal ownerを閉じる。
送信済save ticketはApp共通完了管理へ残し、既存AcquiringRemote barrierが終端を待つ。

これはBA-7のcontext状態所有と操作受付境界を採択済み構造へ揃えるG4の実装であり、
detached専用bool/Option、geometry/placement/HWND/viewport生成、時間窓や回復guardは追加しない。
独立レビュー・自動gate・利用者実機観測の完了は本記録では主張しない。

### §11 追補: §1.242 G4F切り離しと送信済保存票の共通境界（2026-10-12 利用者決定）

G4Fのfolder source/projection/editor/sidecar v2と専用fixturesを撤去し、G4直後のcontext所有へ戻す。
G1〜G4の書庫/PDF/EPUB、A2/Q16、既存ViewerContextBundle、共通editor owner/save ticketは維持する。
所有窓を閉じた後の保存票も完了・採用までprocess側に残り、metadata preview/import/exportとGeneric改名が
maintenanceを先取りしないよう既存開始待ちへ接続する。context retireを待機機構として変更しない。
通常/抽出/退避の物理Imageを構成候補へ渡さず、既存のAllowed(None)で提示する。
類似previewのFileもworkerと採用の同じsource資格で除外し、ZIP/PDFのFIFO/proof契約を保つ。
pure型/storeのfolder値は保持し、DB行の削除やviewer ownerの再設計は行わない。
folder mirrorがなくなったため、migrationによるfolder cache claim・追加root-close待ちは外し、
構成のないfolderの終了/tray flushをmasterと同じ既存v1 writerへ戻す。
これは利用者指定の機能切り離しと既存保存票の所有境界の補完であり、detached述語・viewport/HWND・
placement・keep-alive・新状態・時間窓・回復guardを追加しない。実worker完了順とcontext退役のfixturesで確認する。
本記録は独立レビューや実機観測の完了を主張しない。

### §11 追補: next-bookとmasterのPDF所有・検索採用の統合（2026-10-12）

利用者指定のmaster統合で、G1〜G4のrecipe/構成/許可/editorと、§1.377のPDF epoch owner、
EverythingのSearch採用とローカルmodal leaseを両立させる。PDF epochは既存bundleのfresh/swap/fork/retireを
維持し、G4 editorの独立thumbnail workerは旧epoch=0と同じUnscoped＋専用cancelを明示する。
Searchのworker準備metadata採用へG1のExtractedResult recipeを同時に渡し、Everythingの本から
結果へ戻る場合も同じrecipeを戻す。兄弟のPDF ticket/queue/cacheは失効させない。

masterの★キーによる同frame再着地では、G3の許可投影・実paint anchor・Checking mode surfaceを
同じframe用解決へ再入力する。旧anchorの許可やtextureを新unitへ流用しない。
構成確認待ちのfullscreen openは既存typed continuationにFsMetadataBoundaryを保持し、
RatingMembershipの再開をManual navigationとして解除しない。manual close/seekの既存終端は保持し、
masterで加わったRatingMembership closeも同じ構成許可ownerを退役させて古い再開要求を残さない。
G3の再投影での選択remapとfullscreen再着地もmasterの共通move_grid_cursor（Automatic）へ通し、
新しいitems世代のcursor/range anchorを対で確定する。範囲選択の検査例外は追加しない。
これらは既存の所有・操作理由を共通consumerまで運ぶ統合であり、detached述語/HWND/viewport/
placementの症状patch、新しい持続状態、時間窓、repaintによる回復は追加しない。

監査はG側の既存APIをコード/callerで照合し、A4の3指紋を更新、既存のretained構成poll APIを1件登録。
A6は11個の既存test-onlyファイルへcfg(test)を明記する（8個はinner属性、include先3個は
各関数のouter属性で、既存のmodule階層を変えない）。A2bは同contextの編集状態を
identity remapして戻す既存adopt_book_projectionだけを理由付きで限定登録する。
規則・閾値・ファイル除外・known findingは変更しない。実行結果はtarget/G-1242-master-merge-msg.txtへ記録し、
本記録で独立レビューや実機確認の完了を主張しない。

### 2026-10-12 v4.6.0 CI viewer-context audit の現行契約への追従

master で停止を再現し、A6 131 件 / A4 9 件の計 140 指摘を確認した。
前例 a03777b0f と同じ方針で、製品動作・registry protocol は変更しない。

- A4: §1.364 D1〜D3 の既存実装をコードと caller で照合し、6 個の現行 API 指紋を登録する。
  `ViewerContextBundle.spread_shift` は mount / swap で移送され、fork は accepted state だけを複製する。
  `ContextAsyncOwner::RetainedSpreadShift` と先頭に同 owner を加えた 20 件の `ALL` は、
  context 所有の retained readoption の poll / park 時取消を既存 inventory に接続する。
  `deliver_spread_shift_reply_at_rest` は reply の context ID で所有 bundle を選び、
  sequence / operation / scope を照合する既存 owner へ配送する。
  `make_at_rest_spread_shifts_session_only` は記憶設定変更時に retained owner の session 調整を保ち、
  `migrate_at_rest_spread_shifts` は同本の page ref 移行だけを反映する。
  root 改名時に accepted context を旧 source へ留める D2c の契約を保持する。
  旧指紋 3 個の欠落と現行指紋 6 個の未登録が 9 指摘の内訳で、各登録行に由来コメントを付ける。
- A6: 親の test cfg のみで囲われた `spread_shift_owner_tests` (76 件) /
  `rating_membership_tests` (38 件) / `grid_cursor_tests` (1 件) /
  `spread_shift::contract_fixtures` (3 件) に同等の inner `cfg(test)` を明記する。
  既存の Windows / portable 等の追加条件は変更しない。
  `remote_ipc::ui::tests` 内で `include!` される `spread_shift_ui_tests.rs` (13 件) は、
  include 先に inner 属性を置けないため、ファイル全体を既に囲う `spread_shift_d3` に
  outer `#[cfg(test)]` を 1 行だけ付ける。module 移動・階層変更・監査例外の追加は不要で、
  既存の per-file visitor が同じ test 所有を確認できる最小の変更である。

規則・閾値・ファイル除外・A2b の限定登録は変更せず、A4 の完全一致、A6 の
production 呼出し拒否を維持する。製品側の変更は既存 test-only ファイルの cfg 明記だけで、
cfg(test) でない製品コード、detached 述語 / viewport / mount / drop の実装を変更しない。
署名済み配布物に関わる runtime 変更・製品起動・コミットは行わない。

検証: `cargo test --locked -p viewer_context_audit` 36 件成功、
`cargo run --locked -p viewer_context_audit` exit 0。
`--no-allowlist` は既存の限定登録 5 件の A2b だけを再検出 (期待する exit 1) し、
ファイル / 関数も登録と完全一致。A4 / A6 の残存指摘、known finding はいずれも 0 件。
関連 lib の `spread_shift` 128 件 / `rating_membership` 80 件 / `grid_cursor` 31 件成功
(すべて `--locked`、失敗 / ignored は各 0 件)。`cargo fmt --check`、通常 / portable の
`mimageviewer-core cargo check --locked`、`git diff --check` はすべて exit 0。
ログは `target/ci-v460-*.log`。7 変更ファイルの CRLF を維持し、製品側 5 ファイルは
test cfg 追加だけ、監査側は `PUBLIC_API_ALLOWLIST` 内だけの差分であることも機械照合した。
別セッションの `docs/next-release-backlog.md` は変更せず、アプリ起動・コミットは行っていない。

### 2026-10-12 §1.341 master取り込み時の入力・描画境界の合成

利用者の取り込み指示に基づき、`a7155f674`とmaster `d357fd5ae`の競合を解消する。
§1.371のrating publication後のClosed/Rebasedを通常root、委譲root、childで扱い、
same-routeのRebasedは既存prepareからstate/compositionとframe末尾のidx snapshotを更新する。
経路が変わった場合はcontinuationと共通の既存predicateでframe-localに終了し、通常dispatcherへ返す。
child CentralPanel後のvisibility処理も同じframe終了に従う。native viewport/host同定・
placement/focus/再生成、contextのmount/deposit/worker/ticket所有は変更しない。

ManualとRatingMembershipの共通metadata closeへpage-turn終了と未配送readyの退役を置き、
rating Undo/toastの保持はmasterのboundary policyへ従う。manual navigationのrating復帰取消は
flat-firstのdeferより前で行い、古いRestoreOriginを遅着採用で復活させない。
gamepadのoperation witness/replay判定とrating picker終端型を共存させる。
§1.370のGridCursorIntent、§1.364のspread shift、PDF ticket・Everythingのmaster契約を維持する。

独立GPT-6.1 Sol / xhighの設計レビューは、既存context/frameの所有境界を接続する構造修正であり
症状パッチではないことに合意。新たなpending/state owner/時間窓/生成述語は追加しない。
限定merge差分の検証・build結果はpage-turn planの今回追補と`target/A-1341-merge-msg.txt`へ記録する。
この合意を一般master新機能の完了受入や実機motion評価へ読み替えない。

### 2026-10-14 §1.341 隣の表示unitの素材需要

§2を再確認。通常navigation unit/compositionから補助表紙を含む隣unitの素材を導出し、
既存source/final workerの需要とlive keepへ接続する。rootとactive detachedのfullscreen workは
同じpage-turn非target作業admission内で不足をreconcileする。mount/deposit、cancel/poll、
PDF ticket、native host/viewportのownerやpredicateは変更しない。共有Retained CPU LRUの
entries/bytes上限を維持し、別contextのlive cache/pendingは変更しない。
独立GPT-6.1 Sol / xhigh設計レビューは、需要の所有境界で直す構造修正であり症状パッチではない
ことに合意。詳細・回帰・検証はpage-turn plan §26.8へ記録する。
同日の§26.10では完成CPU画素の取得と、通常描画/先読みの共通unit cache・派生位置索引を
同context owner内で修正する。main/F12のviewport/predicateは変えず、独立レビューも構造修正に合意。

### 2026-10-14 §1.341 スライドショーと非フォーカスの受信入力

§2を再確認。旧頁deadlineを新頁のめくりadmissionへ流用せず、既存slideshow anchorを採用済み
canonical flatから数える。非フォーカスwheelの元viewport配送を通常handlerと一致させ、
既存PointerDeliveryで実focus-loss edgeを一度だけ処理する。ROOT lossはchildへ転送せず、
continuationは既存の宛先/世代/receipt ownerでcommitする。host/placement/rect捕捉/生成述語を
変更せず、新pending/bool/queue/時間窓を追加しない。独立GPT-6.1 Sol/xhigh事前レビューは
所有境界を揃える構造修正でありdetached症状パッチではないことに合意した。詳細は§26.12。

### 2026-10-14 §1.341 完成素材表示と元画素の取得

§2を再確認。寸法の来歴を型で区別し、元画素を必要とする操作だけを既存fsロードownerへ
Original purposeとして接続する。入場anchor／source target／items世代は同context内で確認し、
取得は同sourceのmaterializationとして完成表示のkeyを維持する。新pending／queue／bool、
viewport／host／生成述語を追加せず、RAW編集受付も変更しない。独立GPT-6.1 Sol/xhighの
事前レビューはこの所有境界の修正に構造合意した。詳細・入口一覧はpage-turn plan §26.14。
保存消しゴムstageと左右頁切替も同じ既存fs／inpaint／materializer ownerのtyped purposeへ
接続し、準備中は旧編集targetを保持する。worker素材identityと単回操作を区別して通常Display
への合流／取消を保ち、main/F12のviewport・host条件は変更しない。追加の構造合意と最終
独立レビューACCEPTを得た。実context mount往復と入口／切替の回帰、viewer_context_auditが成功。

### 2026-10-13 §1.378 利用者決定による前面判定の撤去（EV19）

利用者が音響調整ボタンを「表示・前面化だけ」へ変更し、HideはEffeTuneの×/Shell操作へ限定した。
mainのClickForeground/mouse/pointer/touch捕捉、専用Hide worker結果とpending_hide、前面判定の
未使用DSP helperを撤去する。既存ShowIntent/GuiGateとhost GUI threadの表示・activate経路を使う。
新しいinput owner/viewport分岐や判定guardを足す対症処置ではなく、不要になった所有境界の撤去である。
main subclassの表示・最小化通知は維持し、Close/capture/通常矩形とDSP lifetimeは変更しない。
detached predicate/registry/viewport/scheduler/placementは変更せず、vendor egui/eframeも変更しない。
設計担当の利用者決定と実装premise確認に基づく範囲を記録し、独立実装レビューACCEPTとは区別する。
仕様と検証は音響調整計画§17.12、target/ET-1378-impl-msg.txtへ記録する。

### 2026-10-14 §1.341とmaster旧形式の構成・編集ownerの統合

master `0d79f5077`の構成提示許可を、next-viewerの既存child context内paged準備へ接続する。
フレーム・operationの配送先をROOTへ戻さず、各ownerのHidden／Checking／許可済みcompositionと
source準備・ready採用を同じcontextで扱う。registryには両側の状態・G1／page-turn回帰を保持し、
auditの明示API許可も両側を保持する。slideshowの延期完了は既存typed intentから同じpermission／
grid／deadline ownerへ戻す。局所補正の新しい内容identity pivotは既存入口のpair読取へ投影する。
新しいviewport／host／placement条件、待機状態、ownerやqueueを追加する症状パッチではない。
設計担当の両意図保存の統合指示・実装premise確認と、独立GPT-6.1 Sol/xhighの構造レビューで合意。
検証記録と新形式の残件はpage-turn plan §26.17および`target/A-1341-merge-r3-msg.txt`へ記録する。

統合によるApp stack上限超過の修正では、既存解析histogram cacheの固定長tupleを
App／bundleともBoxで持つ。context間のswap／無効化／dropを変えず、viewportや入力ownerは
追加しない。実context mount往復でcacheの値とheap所有先が保存される回帰を追加し、独立
GPT-6.1 Sol/xhighのACCEPTとregistry89件・監査実行の成功を得た。

### §11 追補: I2 段 2a の IME 入力境界修正（2026-10-14、未コミット）

設計 lead のブリーフと独立設計レビュー ACCEPT に従い、vendored egui-winit が
`NamedKey::Process` の press / repeat を Key / Text / clipboard event にしない規則へ揃えた。
実機記録で誤配送を確認した入力変換境界の修正で、native presenter の `VK_PROCESSKEY` 規則と一致する。
`src/ui_fullscreen.rs` の既存 fullscreen closure から text_mode 中の Enter 除去だけを撤去し、
確定後の通常 Enter を本文 TextEdit へ渡す。同じ実 fullscreen 経路の同一 / 別 pass 回帰を追加した。
§2 を再読し、detached predicate、viewport 生成 / registry、host / placement / focus owner は変更しない。
新しい状態・時間窓・geometry guard を足す症状パッチではなく、不要となった対症療法の撤去である。
段 2a 時点の規則（grace は後の段 2b で撤去）と自動検証結果は [I2 段 2a の記録](ime-process-keys-plan.md) に集約する。
実機確認と設計 lead の検収は未実施。

### §11 追補: I2 段 2b の共有 IME 所有境界（2026-10-14、未コミット）

設計 lead の第5版と独立設計レビュー ACCEPT、および brief の小範囲修正許可に従い、
共有 `egui-ime` の時刻 grace を撤去し、今 pass 反映後の composing に統一した。
終端 event を失ったまま同じ viewport ID を再利用すると composing が残ることを回帰テストで確認したため、
plugin が `RawInput.viewports` の生存集合で破棄済み viewport の状態を落とし、所有 viewport の focus 喪失では shortcut claim を終了する。終端待ちは `UnfocusedComposition` として保持し、後続の取消補完を保つ。
生存する兄弟 viewport の read-only 参照では変更しない。helper retry は既存 latch を pass 番号へ置換し、
欄が消えた後へ復帰要求を持ち越さない。detached predicate / registry / 生成 / placement は変更しない。
§2 の所有境界に沿う修正であり、遅延・時間窓・geometry guard を足す症状パッチではないことを実装側でも確認した。
自動検証結果は [I2 段 2b の記録](ime-process-keys-plan.md) に集約し、正式な実装レビューと実機確認は別途とする。

### §11 追補: staged 本移動の hydration 中 fullscreen 継続（2026-10-16、`5086d23d6`）

設計 lead の実装依頼に従い、§2 を再読して `sidecar_restore` と共有
`fs_nav_deferred_reopen_wait_active`、true close の予約消費境界を修正した。
`56c11e621`（v4.5.0）で after-hydration へ移した DFS fullscreen／RequiredFullscreen の
再オープン予約を待機述語が数えず、v4.7.0 で PDF 間 Ctrl+↑↓ の viewport hide が報告された。
予約の単一所有者である live sidecar continuation が context・世代・source・items数・cancel を
照合して待機を答え、true close では予約だけを消費する。任意の deferred page open と異なり
fullscreen の意図が action 自身にあるため、旧 texture／holdover の存在を再オープン権限にしない。
新しい App field、時間窓、遅延、retry、repaint、cleanup 例外を足す症状パッチではなく、
既存予約の所有境界とその投影の欠落を直す構造修正であることを実装側でも確認した。
状態削減として予約を採用直後に実行する案は、metadata 復元後に表示する契約を壊すため採らず、
新しい modal／待機 owner は追加しない。既存 hydration の modal 入力 gate は維持する。
detached の `alive_wanted`（runtime の生存・Closing）は変更しない。`transition_outstanding` は
該当 continuation の待機中に true となり、従来の deferred_fullscreen 待機と同じ window 継続を表す。
viewport 生成・registry・HWND・placement・focus owner は変更しない。
設計 lead (ClaudeCode Opus) の検収と独立 GPT-6.1 Sol/xhigh レビューの双方が「症状パッチではなく構造的修正」に同意し、レビューは指摘なしで ACCEPT。実機確認は利用者に依頼中。

### §11 追補: 紙めくりD2の素材所有と通常resident会計（2026-10-16、実機未確認）

§2を再確認し、既存contextのpresentation内でNativeのoutput leaseと通常source所有を分離した。
通常source/派生cacheはregistryのmounted/at-rest/parkedから同じread-only walkerで会計し、
presentationのsource参照削除がB側のresident会計を消さないようにした。contextのmount/deposit/retire、
viewport述語/生成、HWND/placement/focus、通常producerの経路は変更していない。
通常prepareの新source仕事開始境界はpage-turn計画 §27.11.1で補足合意した。
既存bindと共有するview比較と通常cache keyが一致するNativeだけを再利用し、view変更は通常prepareへ通す。
readyのproofとnavigatorも提出materialを共有し、Nativeのsource cache在住を可視証明にしない。
新しいdetached分岐、待機/guard/retry/repaintで症状を隠さず、素材・会計の通常owner境界で修正する。
D1r `cc4e775c1`の独立設計レビューでこの方向は構造修正として合意済みであり、利用者からACCEPTと
D2実装承認を受けた。実装差分・自動検証・未確認事項の正本は[page-turn計画 §27.11](page-turn-animation-plan.md)。

### §11 追補: §1.387 native HUDのowner境界を揃える I1（2026-10-16、実装・自動検証済み）

§2を再読。正本は[動画サブモニター点滅調査 §8](video-secondary-monitor-flicker-investigation.md#8-a1a3-の先行改善設計-d1実装-i12026-10-16)。
利用者からの引継ぎによると、D1 `66708856f` の独立 `gpt-6.1-sol` / `xhigh` レビューは
指摘なしのACCEPTで、同レビュアーとClaudeCodeの双方が「症状パッチではなく構造的修正」に
明示的に合意した。I1はv4.7.1の次のリリース向けにA1/A2/A3だけを実装する。
この設計受入を、実装の独立レビュー・ClaudeCode検収・実機受入の完了とは扱わない。

触れる範囲は既存video outputとwindow healthの診断相関、native window/pump/host/HUDの
要求・実操作、native presenterのCPU/GPU描画境界と既存callerの失敗伝播、およびvideo内の
診断helperと回帰に限る。Appのdetached述語、viewport生成、HWND捕捉、placement保存先、
park/promote/mount/depositの所有権を変更しない。

- A1はperf ONで同一output IDをpump/renderへ渡し、exact window epoch/role/owner内の
  counterとsnapshotを既存出口で有界集約する。約1秒という条件はログ区間だけに使い、
  表示・geometry・inputの時間窓や新しいtick/thread・同期I/O・待機にしない。
- A2は既に所有するHUD HWNDについて、各要求時点の実screen rectをGetWindowRectで確認し、
  正規化した要求の4辺と完全一致するときだけSetWindowPosを省く。要求cacheやrect一致による
  host同定ではなく、同じownerが不要な副作用を作る境界の修正である。query失敗・外部変更後は
  既存flagsの適用へ進み、DPI/ppp/surface処理や兄弟窓へskipを波及させない。
- A3は既存batchが最終shapes/visibilityを一回の描画で公開する契約に合わせ、途中logical hiddenの
  DComp detachを外し、Present後のfinalizerで最終visibilityを一回適用する。hidden cleanupや
  egui delta/input/IME/commandは保持する。失敗時は成功tailへ進まず既存render fault/dropへ渡し、
  candidate prime失敗は旧coreを保持する既存abortへ戻す。新しい可視性bool/pending・rollback・
  retry・再生成・追加Presentを足すものではない。

modal化やwindow閉鎖/再生成は再生・HUD/VST操作を制限するため採らず、既存geometry ownerと
batch末尾の確定点へ処理を揃えて組合せを減らす。A4のraise抑制、A5の依存更新、DComp構成変更、
上HUD強制固定や映像領域/画質変更は含めない。

実装と本体lib全件の自動検証は完了した。独立`gpt-6.1-sol` / `xhigh`ソースレビューは
指摘対応後ACCEPT。A2の実pump/SetWindowPos回帰とA3のproduction finalizer回帰は変異でredを
確認し、復元後の関連回帰・test-script回帰・全libも成功した。全libは13,245成功・59除外、exit 0。
初回のfixture不足等の失敗、補完と再実行条件、Git管理領域の書込み拒否によるcommit未作成も、
証拠とともに調査文書§8.9へ記録した。
その後ClaudeCodeが検収してcommitし (`53c57394d` / `5c9a83ada`)、完成時の独立レビューのP2 2件
(診断snapshotの変換行列とHUD実矩形) を `675bea45d` で修正、同レビュアーの再レビューもACCEPTで、
detached経路の構造的修正という判断も維持された。2026-10-16にmasterへ統合した。負荷測定と実機確認は未実施である。
実機suiteは別途明示承認を必要とし、内部Present完了や回帰成功を報告者の物理点滅解消とは扱わない。

### §11 追補: 紙めくりD4の初回採用output時計（2026-10-16、実機未確認）

§2を確認した。変更は`ui_fullscreen/page_turn.rs`の既存context presentationとsubmission ledger内に限定する。
Turning内の排他時計へ、当該operation/destinationの最初の非discard curl output時刻だけを渡す。
既存bundleのmove/mount/depositは同じ時計・trackerを移すだけでresetしない。forkは従来どおりInactiveで、
close/retire/取消の終端後の遅いhookは開始を公開しない。viewport/窓の選択述語、HWND、placement、再生成を変更しない。
他機能の時計の原点をその出力所有境界に置く構造修正であり、detached症状を隠すguard/delay/retryではない。
採択済み§27.6と利用者のD4実装指示を根拠に実装し、独立完成レビュアーも上記の具体的所有境界を
症状パッチでなく構造修正として確認した。素材・通常producerとflat-firstを維持し、新detached bool・同期I/O・tick/queueを追加しない。
実装・自動検証・残る実機gateは[page-turn計画 §27.12](page-turn-animation-plan.md)を正本とする。

### 2026-10-16 egui 0.37 更新に伴う構造修正 (設計上の合意済み・未実装)

[更新設計書第4.2版](egui-0.37-update-plan.md) §4.2・§4.5・§4.8・§4.9・§4.11の
構造合意対象を、段0bで実装担当が下書きした。§2を再読した。
**合意 (2026-10-16)**: 設計担当 (ClaudeCode Opus) と独立レビュー担当 (GPT-6.1 Sol / xhigh) の双方が、
以下の 11 項目すべてについて「症状パッチではなく構造的修正である」ことに同意した (段0a・段0b のレビュー、ACCEPT)。
これは設計上の合意であり、各項目の実装は各段の実装レビューで改めて受け入れる。実機確認・修正前失敗/修正後成功は主張しない。
**追加合意 (2026-10-16、設計書第4.3〜4.4版)**: 利用者が案B (Windows の最小化中も要求済み repaint を UI pass として消化し、
surface 描画の要否は別に判断する。RedrawRequested 期限超過の LogicOnly は残す) を選んだ。これに伴う
(1) scheduler 方針の変更と残る期限超過経路、(2) root Close (トレイ退避・保存待ち・settings-family・ZIP 取消) の非描画 lifecycle 化、
(3) `with_viewer_context` の owner 付き状態更新と mount 時の表示再採用・reconciliation の境界分離、
(4) immediate 子窓の描画判定 (両 backend の `render_immediate_viewport` で子自身の metadata と明示描画要求を使う) について、
設計担当と独立レビュー担当 (GPT-6.1 Sol / xhigh、第4.4版 ACCEPT) の双方が「症状パッチではなく構造的修正である」ことに同意した。
下の 11 項目のうち「App の logic/ui 分離」「scheduler 付け直し」「非表示子 Close」の範囲を、この追加合意で補う。
**追加合意 (2026-10-17、設計書第4.5版)**: 段3 の途中で、App 起点の子 viewport 退役 (mode change の「描かないことで GC に消させる」退役、
active / parked / passive の終了、Remote 起点、watcher、bar の ×) を App::logic から行えず、App が先に owner を終えると段2c の Close hook が対象を同定できない
受け渡しの不足が見つかった。App の Closing と binding を backend の受理まで延命する案は採らず、App の既存終了判断が確定した時点で、
対象の登録寿命と子孫への退役権限を、子の GC に依存しない root の viewport command 出力へ型付きで一度だけ移譲し、backend が pass 外で
native → Context → IME の順に対象限定で退役させる契約とした (権限移譲・寿命同定・配送境界・cleanup・終了入口・Remote の readiness)。
設計担当と独立レビュー担当 (GPT-6.1 Sol / xhigh、第4.5版 ACCEPT) の双方が「症状パッチではなく構造的修正である」ことに同意した。
**追加合意 (2026-10-17、設計書第4.6版)**: 段3 の実装で見つかった 2 件について、(1) 退役する別窓の Close 後の表示継続 (bookmark 一覧の更新・最後の実フォルダ復帰・auto-open の親一覧復帰) を、teardown の前に捕捉して存続する main の既存 navigation 帰還 owner へ型付きで移す (Remote 取得・新 navigation・新 bookmark 開始で同じ owner が失効させる)、(2) discard 再 pass に進む直前に生成済みの texture delta を既存の backend 共有 renderer owner へ一度だけ移譲し、旧 pass の set / partial が後発の free に追い越されないようにする、の 2 点を、設計担当と独立レビュー担当 (GPT-6.1 Sol / xhigh、第4.6版 ACCEPT) の双方が「症状パッチではなく構造的修正である」と合意した。
旧版の静的調査・非対話検査は[段0b基準台帳](egui-0.37-baseline.md)へ分ける。
以下のBA番号は§2が参照する[提案書§2](detached-viewer-lifecycle-redesign-proposal.md#2-初期診断の壊れた前提と現在の解消状況)への対応であり、各BA全体の解消を主張しない。

段1b-1の旧版上の抽出記録は[段1b検証台帳](egui-0.37-stage1b-verification.md)を参照。
Appの旧呼出順・早期return・mount先を保持し、passiveイベントdrainを非描画関数へ抽出する。
非表示Close hook/退役の接続はまだ行わず、UI依存のworker採用継続も台帳へ返す。
症状パッチではなく、上記合意済みのApp責務境界の切り出しである。

- **Appのlogic/ui分離（BA-5 / BA-7）**: `src/app.rs`のservice/input/render/post-renderと
  eframe App接続、各ラボ・`vst3-host-tester`のApp実装を対象とする。worker結果・取消/保存終端・
  Remote完了・tray要求をUI入力に依存しないserviceへ分け、結果採用は既存registry/mount ownerへ戻す。
  古いContext events・key level・pass counterをserviceの操作や進行条件にせず、表示ACKは描画側に残す。
  必要なwakeに応じて進め、常時tickは追加しない。
  frame内のmodal gateを早く外さない責務分離であり、update全体の改名、追加repaint、
  logicからの強制UI呼出し、非表示guardや新pending boolで埋めない。
- **viewport callbackのUi化（BA-5 / BA-7）**: `src/ui_fullscreen.rs`のdeferred/immediate、
  本体・ラボの関連描画とvendor eframeのcallback接続を対象とする。受け取った`&mut Ui`を描画入口とし、
  `ui.ctx()`と対象viewportの入力/出力所有を揃えるAPI移行である。既存window identity・lifetime・
  placementを保ち、rect捕捉guard、geometry由来recreate、追加keep-alive/repaintで代用しない。
- **gamepad物理取込みと配送の分離（BA-7）**: `src/gamepad.rs`、`src/app/gamepad_input.rs`、
  Appのsample/service接続を対象とする。物理drain・保持更新はApp-global単一owner、操作batchと
  modal判断は既存mounted contextへ残す。UIが進まない間の未配送edgeと意味終端も同じ物理ownerで
  順序保持し、UI入口で一度取り出してmulti-pass batchを固定する。取込み時の既存OS前面判定を共用し、
  離散press/repeat抑止と、復帰後の保持軸継続・release/disconnect/ring/Undo終端を分ける。
  段1bは旧順序の抽出だけ、logic接続は段3。二重drain、新App pending bool、時間窓、
  最終保持値だけへの置換、復帰後の中立通過要求は採らない。
- **保留RawInputのviewport所有（BA-7）**: vendor eframeの`native/epi_integration.rs`、
  `wgpu_integration.rs`・`glow_integration.rs`を対象とする。共通EpiIntegrationの保留を各Viewportへ
  移管し、同じownerの保留＋新規入力だけを順に連結してhookへ渡す。root LogicOnlyの未消費入力は
  rootへ返し、child skipはStateのtake前に判断する。deferred/immediateも同じ取得境界を使い、
  明示終了時だけ対象の入力を終端する。誤配送を後から捨てるguard、hide/minimize時のprune・
  一括reset、silent fallback、App側の第二queueや新pending boolは採らない。
- **IME中断要求のviewport所有・入れ子pass（BA-7）**: vendor eguiの`memory/mod.rs`・
  `context.rs`を対象とする。Memory共通の要求を既存viewport別Focusへ移し、begin/endは対象entry
  だけを扱う。既存viewport復帰で親のownerを再選択するため、子beginによる親要求の消失と
  子要求の親出力への混入を生成境界で防ぐ。実TextEdit＋同一Contextの実入れ子run_uiで親だけ/子だけ/
  両方/なしを検査する。新map・App補助flag・手動退避復元・delay/retry・追加repaintは採らない。
- **discard再passのIME出力集約（BA-7）**: vendor eguiの`data/output.rs`のappendと
  `context.rs`の実run_ui回帰を対象とする。同一viewportの未配送出力では新しいIME metadataを採り、
  中断要求はORで保持する。Noneの従来集約を保ち、一度移譲した後の新規runへ要求を残さない。
  親子PlatformOutputを混ぜず、実TextEdit・第1pass要求/discard・第2pass新矩形で検査する。
  消失をconsumer側で補うguard、Context外sticky flag、新queue、ACK待ち、retryは採らない。
- **native IME intent配送（BA-7、対象同定はBA-1の禁止事項も維持）**:
  `src/video/native_presenter/render_core.rs`、`native_window_host.rs`、`native_window_pump.rs`と
  既存配送接続を対象とする。集約済み中断を一度だけNativeWindowIntentへ移譲し、既存control queue・
  WindowEpochでIME入力/cursorと同じHWND owner threadへ届ける。取消後のOS通知は既存入力正規化へ戻す。
  visual snapshotの上書きでpulseを落とす境界を直すもので、foreground/rectから別HWNDを推定せず、
  rendererから直接IMM32を呼ばない。新queue/pending bool、retry、偽Commit、IME恒久無効化は採らない。
- **非表示子Closeの受付・消費・終了owner合流・非描画退役（BA-5 / BA-7）**:
  vendor eframeのApp hook（`epi.rs`）とwgpu/glow integration、vendor eguiのContext登録GC、
  本体`src/app.rs`・`src/app/detached_window_manager.rs`・`src/ui_fullscreen.rs`の既存終了service接続を対象とする。
  OS/programmatic Closeをbackend borrow/lock外・描画pass外で対象ViewportId付き受付へ渡す。
  passiveは既存modal判断・batch/close-by-idsへ、active/parkedは各既存終了/取消ownerへ委譲し、
  bar/watcher由来入口も同じ判断へ揃える。子FrameのOS Close読取りを重ねず、承認/拒否とも
  その一回をinfo.events・保留snapshotから消費する。拒否後の新しいCloseは受け付ける。
  承認後は子callback/親Fullを待たず、既存Closing・worker/media/gesture終端、backend window/
  WindowId対応/State/surface/入力、Contextのviewport/親子登録を対象限定で退役する。
  通常GCと処理を共有するpass外入口を新設し、未配送deltaは共有rendererへ引き継ぐ。
  後続root/兄弟出力から再作成させず、兄弟の入力・IME・資源・寿命、root終了/tray契約を維持する。
  非管理Appの明示的な従来UI委譲は保持するが、管理対象のsilent fallbackには使わない。
  復帰待ちqueue、新pending bool、拒否ラッチ、retry、追加repaint/RequestPaintWhileHidden/強制UI、
  全memory reset、退役済みIDの別抑止ラッチは採らない。hide/minimizeだけでは退役しない。
- **scheduler付け直し（BA-5 / BA-7）**: vendor eframeの`native/run.rs`とintegrationを対象とする。
  本家hidden repaint基本修正と、現vendorのdirty/painting・surface generation・outer phase・
  非ゼロresize provenance・初回visible commitを区別して移植する。描画可否とservice進行の境界を
  揃える構造修正で、frame頻度の差をdelay/retry・常時追加repaint・新pending boolで隠さない。
- **texture delta付け直し（BA-7）**: vendor eframe/egui-wgpuのpending・renderer/winit、
  本体native overlay・各headless consumerを対象とする。set drain→upload/描画submit→free drainを
  完結ownerへ揃え、surfaceなし・acquire不成立・早期終了・viewport消滅も完結または既存ownerへ引き継ぐ。
  同一IDのwhole/partial順序と共有rendererを保持し、headlessは検査後だけ明示破棄する。
  window終了を理由に共有deltaを捨てず、製品の無条件clear・兄弟一括reset・二重適用・
  重複空submit・GPU待機・retry・silent fallbackは採らない。
- **surface付け直し（BA-7、BA-4のidentityを維持）**: vendor egui-wgpuの`winit.rs`、
  本体`src/lib.rs`と`src/video/native_presenter/{overlay_gpu,render_core}.rs`等のsurface接続を対象とする。
  対象surfaceだけの破棄、Surface/DeviceEpoch寿命、configure write lock・submit/present read lockを
  新APIでも維持する。AutoVsync/latency方針を保ち、presentをgate外へ出さない。
  geometry由来recreate、全surface clear、新device-lost latchやretryで寿命の誤りを隠さない。

簡素化は既存ownerへの移管と既存終了/GCの共通化を採る。全窓をmodal化したり閉じて開き直す案は、
既存の非表示処理・複数窓・保持軸継続や閲覧状態を失い、入力/出力の所有の誤りも解決しないため採らない。
長い処理の既存modal gateは維持し、汎用非表示入力層・新しい回復機構は作らない。
共通してguard・delay・retry・追加repaint・一括reset・silent fallback・新pending boolを根因修正の
代用にしない。まれな失敗は既定のログ・通知・fault終端へ揃える。
今段は文書下書きのみ。修正前失敗/修正後成功、実機観測、実装レビューの完了は主張しない。

#### 2026-10-17 段2c-1の準備graph実装記録

上記合意のうち既存scheduler・visible commit・delta配送の付け直しを、`vendor-next/eframe`
0.37.0原本コミット`83836dd16`上へ実装した。**実装担当の内部確認**であり正式な独立ACCEPTではない。
dirty/painting・surface generation・非ゼロresize provenanceとouter phaseを移植し、本家250msの
期限超過はLogicOnlyのまま接続した。既存100ms下限・要求なしsleep・rootのvisible commitを保持する。
wgpuの既存pending deltaを共有rendererと対応するSharedState ownerへ一本化し、非描画・消滅時も
同じmutable consumerへ渡す。これは合意済みの所有境界の付け直しであり、viewport別入力や
UI省略をguardで補う症状パッチではない。詳細・検証範囲は[段2台帳](egui-0.37-stage2-verification.md)に記録した。
案B、保留RawInput所有、子Close受付・消費・非描画退役、root Close追加回帰は段2c-2〜4へ残す。
root製品graph・Appの判断は変更せず、実window・live試験は実行していない。

#### 2026-10-17 段2c-2の準備graph実装記録

上記の保留RawInput所有合意を`vendor-next/eframe`へ実装した。共通EpiIntegrationの保留を
各backend Viewportへ移し、同ownerの保留→新規入力をhook前に連結する。root LogicOnlyは
未消費入力を同じrootへ返し、skip子はStateをtakeしない。wgpu／glow、deferred／immediateで
共通取得helperを使い、ユーザーコード中はbackend borrow／lockを保持しない。
native window再生成ではlogical ownerは続くため旧Stateの未消費入力を既存保留へ移譲し、
logical ownerの通常GC終了では対象の入力だけを終端する。兄弟の保留を変更しない。
準備egui-imeは通常Context GCの既存output_hookで対象composition／focus contract／retryを整理する。
run_logicだけではinput_hook pruningが走らないため、同ID再open前に旧ownerを終端する修正である。
新queue／pending bool／汎用復帰フィルタ／hide・minimize prune／一括resetによる症状パッチではない。
**実装担当の内部確認**として実integration・実State・実TextEditと対象限定寿命の非対話回帰を行い、
部分復元で失敗する証拠も段2台帳へ記録する。正式な独立ACCEPTではない。
案B・immediate描画資格は2c-3、Closeの受付・消費・承認後のpass外退役とそのpolicy整理接続は2c-4。
root製品graph・Appの判断は不変、実window・live試験は実行していない。

#### 2026-10-17 段2c-3aの準備graph実装記録

合意済み案Bのうちroot／deferredの主経路を`vendor-next/eframe`へ実装した。
要求済みFullはWindows最小化でもUIを進め、実metadataを保ってsurface描画資格を別に決める。
明示的LogicOnlyと本家250ms期限超過、他OSのocclusion、要求なしsleep・100ms下限・
outer phase／bootstrap／resizeの既存例外は変更しない。常時tickや追加repaintではない。
同じ主経路の出力helperでplatform／IMEとclipboard actionをpaint外で対象ownerへ配送し、
当該UIの明示描画要求を既存action ownerへ一度だけ移してからpaint判定する。
非描画時もwgpuは既存delta consumer、glowは有効な生存contextでresourceだけを適用する。
Full中の出力元GCで他viewport宛commandや共有deltaを取り落とさず、非描画ではpresent・
visible commit・実表示ACKを発行しない。App flag／新queue／pending bool／retryで補っていない。
**実装担当の内部確認**として実integrationと両backendの実使用helperを窓なしで検査し、
部分復元で失敗する証拠を段2台帳へ記録する。正式な独立ACCEPTではない。
今回はコミット分割のため主経路だけ。immediate子自身の描画資格と出力完結は2c-3b、
子Closeの受付・消費・pass外退役とroot LogicOnly Close回帰は2c-4へ残す。
root製品graph・Appの判断は不変、実window・live試験は実行していない。

#### 2026-10-17 段2c-3bの準備graph実装記録

合意済み案Bのimmediate子の範囲を`vendor-next/eframe`の両backendへ実装した。
実登録callbackが共通driverを通り、子自身の最新metadataとScreenshot／PaintWhileHiddenから
surface描画を判断する。親最小化でもvisibleな子は描画し、親子最小化なら子UIだけを進める。
親Fullから実際に呼ばれた子だけを扱い、LogicOnlyに子UIを強制する経路は追加しない。
子UI中にnative borrowを保持せず、共有deltaを先に受領してから対象Stateへplatform／IME・
clipboard actionを渡し、描画しない場合も資源適用と通常viewport commands配送を行う。
glowは既存rendererのdelta ownerをRcで共有し、viewport別ownerを除いてGL資源とsurface描画を分離する。
実入れ子passのcommandsはegui既存の親FullOutput集約に従い、通常配送後の必要な既存Fullの列で
子Screenshotを完了する。Contextの規則・schedulerを変更せず、新queue／pending bool／retry・
追加repaint・強制UI・App補助flagで補っていない。非描画でpresent／visible commitを発行しない。
**実装担当の内部確認**として両実immediate入口とfake window／painter、実Contextを使い、
親／子のpaint・callbackを分けた回帰と部分復元での失敗を確認した。詳細は段2台帳。
正式な独立ACCEPTではなく、実HWND／GL surfaceは未実施。owner不在fixtureは資源配送の検査であり、
Close／退役・再作成防止の検査ではない。Close受付・消費・非描画退役とroot Close回帰は2c-4へ残す。
root製品graph・App・lockは不変。実window・live・製品は起動していない。

#### 2026-10-17 段2c-4aの準備graph実装記録

合意済みの非表示子Close受付・消費・非描画退役を、`vendor-next/eframe`の両backendへ接続した。
対象ViewportId付きApp hookを、OS event完了とouter Full／logic前後のborrow・lock／pass外で呼ぶ。
承認／拒否した要求はinfo.events・保留RawInput／State snapshotとContextの既存cached metadataから
Closeだけを消費する。拒否後の新Closeを抑止せず、通常入力や兄弟の要求をresetしない。
既定Appは従来UIへ委譲し、rootの終了／tray経路を子hookへ置き換えない。
承認はAppの既存終了ownerによる確定結果とし、native公開停止・window／WindowId対応／State／surface／
入力の対象／子孫cleanupを通常GCと共有する。既存共有rendererへのdelta移譲を先に済ませ、保持deltaを捨てない。
borrow外でContext::retire_viewportへ接続し、返却IDだけのegui-ime composition／focus contract／retryを
明示整理する。準備eframeのegui-imeをnative実依存へ移した。hide／minimizeだけのpruneは行わない。
Contextのsnapshot消費補助入口は既存入力metadataだけを処理し、登録を作らず通常event列を保つ。
追加repaint・強制UI・RequestPaintWhileHidden・新queue／pending bool・拒否／退役IDラッチ・retry・
全memory resetで補っていない。子callbackや親FullでGCを起こす代用も採らない。
**実装担当の内部確認**として実使用dispatch・消費・cleanupとfake App／resource owner、実State／Contextを
接続し、拒否後Fullの非再発火・新要求・実際の資源drop・後続出力の非再作成・兄弟とIME policy保持を検査した。
部分復元で失敗する証拠と全featureの結果は段2台帳。正式独立ACCEPT・実HWND／GL確認ではない。
分割指示に従いroot logic-only Close確定回帰は2c-4bへ残す。製品Appの既存終了owner接続は段3。
root製品graph・両lock・schedulerは不変。実window・live・製品は起動していない。

#### 2026-10-17 段2c-4bの準備graph実装記録

合意済みのroot Close非描画lifecycleについて、準備eframeの共通実update_logic_onlyに回帰を接続した。
fake AppのlogicだけがCancelClose／Closeを返し、uiは呼ぶと失敗する。logic直後に終了が止まる／
確定することと、完了後のCloseが通常出力から次回入力へ一度だけ渡ることを検査する。
wgpu／glowのfeature別に同じ実integrationを使い、両backendの既存root保留入力返却・event消費2行を
共通helperへ抽出した。native入口との接続はsource照合で、実OS／HWNDを動かした検証ではない。
本家のlogic直後のClose確定、通常入力保持、root終了／tray契約は変更しない。製品policyは持ち込まず、
新pending bool・repaint・強制UI・retryを足さない。製品の既存終了ownerへの接続は段3で行う。
**実装担当の内部確認**として3種類の部分復元で失敗を確認し、復元後の非対話gateを実行した。
正式な独立ACCEPTではない。段2準備graphの実装完了と後続引継ぎ一覧は段2台帳へ記録する。
root製品graph・両lock・schedulerは不変。live・製品は起動していない。

#### 2026-10-17 段3の実装途中記録・設計判断待ち

段2の4 crateを正式vendorへコピーし、製品graphをegui 0.37 / wgpu30へoffline解決した。
App::logic/ui、root Ui・viewport callback、入力、native GPU/delta/IME control配送を移行中。
これは**実装担当の内部確認**であり、段3完了・正式な独立ACCEPTではない。

製品C1の正式接続で、App起点で既に終了した子のbackend退役手順が未定義であることを確認した。
`close_all_detached_viewers_for_mode_change`は旧空immediate UIによるcleanupを残す一方、
`finish_active_detached_session_close`はruntime/bindingを先に終端する。
段2のClose hookは存続ownerの承認を前提とするため、その後のIDだけでは対象を同定できない。
Fullのlogicはrun_ui内で呼ばれ、pass外専用のContext退役APIも直接使えない。
既存Closingの寿命をbackend受理まで延ばすか、承認済み退役のtyped commandを用意するか、
設計判断と独立レビューを要する。合意済み範囲の実装完了とは扱わず、構造を追加する前に停止した。
Remoteはlogicへ結線せず旧UI checkpointに残す。強制UI・pending bool等の代用品は追加しない。
詳細と分野別差分・未実施gateは[段3台帳](egui-0.37-stage3-verification.md)へ記録した。

#### 2026-10-17 段3再開・第4.5版の実装途中記録

第4.5版と独立設計レビュー・双方の構造合意（`8944ef6a5` / `f5d632d17`）を受け、
承認済み退役を既存root viewport command出力へ型付きで移譲する方式を実装中。
初回の上記設計論点はこの改訂で解決済みであり、履歴は削除しない。

Contextの実登録寿命とcommand sinkを既存detached runtimeおよびstandalone fullscreen ownerのbindingへ保持し、
終了ownerがtakeして承認を渡してからApp ownerを終える。Closing延命、第二queue、新pending flagは作らない。
mode-changeの退役用空immediate UIを撤去し、C1・watcher Closeをlogicへ接続した。
backendはFull/LogicOnly/hookの外で同じcleanupを使い、旧output・同ID新寿命・兄弟IMEを分離する。

別contextの独立実装レビューでは、Closeのbookmark/親一覧表示継続の受渡し、C1終了内pin dirtyの表示採用、
discard第1passの未配送deltaと第2pass immediateの旧callback freeのsubmission順に未解決P1を確認した。
この記録は新しいdelta先行移譲callbackの構造合意ではない。新callbackは未実装で設計判断待ち。
既存ownerでの終端/表示継続分離と、追加受渡し契約を定義してから未完部分を実装する。
**実装担当の内部確認**やcompile成功を段3完了・独立ACCEPTには読み替えない。
分野別差分・回帰候補・コマンド結果と未達gateは[段3台帳](egui-0.37-stage3-verification.md)へ追記する。

上記dirty採用P1は、既存App-global dirty集合とgate付き一覧UI consumerの存続を双方で確認した後、
非描画Close内の表示consumer 2呼出しを外す形で補修した。新owner・状態・待機を追加しない。
実App::logicからRemote取得・fullscreen終了を進めつつdirtyと表示itemsを保つ回帰を追加し、結果を段3台帳へ記録する。
Closeのbookmark/親一覧継続とdelta配送の構造契約は引き続き未解決であり、今回の局所補修をその合意へ拡大しない。

正式graphではApp退役10、continuation36、root lifecycle11、context-state8、gamepad94が成功した。
vendor退役はegui14・eframe両backend各10、最小化Fullはwgpu9・glow11、viewport入力は両backend各5が成功。
本体default全23 test executableはno-runでコンパイル成功。IME/native control等の結果も段3台帳へ記録した。
これらは2件の未解決P1や製品Full接続回帰の不足を代替しない。stage3完了・独立ACCEPTではない。
deltaは既存shared TextureManagerへ戻す案も検討したが、現epaint APIにはmetadata非変更の返却がなく、
限定API追加・年代順合流・出力hook観測の契約が必要であることを双方がsourceで確認した。
新callback案だけを必須の結論とせず、いずれの新経路も設計判断前には実装していない。

#### 2026-10-17 段3再開・第4.6版の実装記録

第4.6版（97ab24ae1）と独立設計ACCEPT・双方の構造合意（5c1584d8a）を受けて実装を再開した。
上のClose帰還・delta配送の設計待ちはこの改訂で解決済みであり、過去の停止記録は残す。

既存帰還boolを型付き状態へ置き換え、teardown前に既存bookmark／main navigationのidentityと所有値を捕捉し、
存続するmainの既存navigation帰還ownerへ移す。active／standalone／parkedの真Closeを同じ帰還生成へ接続し、
表示採用は既存main UI consumerへ残す。Remote・新navigation・新bookmarkは受付で旧ownerを失効し、
型付きcauseによって置換／取得／App終了から通常Close帰還を生成しない。Closing／bindingの延命はしない。

deltaは候補(a)を採用した。実discard再pass直前にContext一致のTLS RAII scopeを通し、
生成済みdeltaを既存backend共有renderer ownerへ一度だけ移譲する。
Weakとlock外callback、既存pendingの非相殺受入、描画なしのresource消費によって、
旧set／partial→submission→後発freeを完結させる。epaint変更、第二queue、cleanup遅延、追加repaintは行わない。

分野別ファイル・判断、限定独立レビューと実コマンド結果、Close／deltaそれぞれの必須回帰対応は
[段3台帳](egui-0.37-stage3-verification.md)へ追記する。**実装担当の内部確認**を独立ACCEPTと読み替えない。

初期media resolver取消では、既存Preparing sessionにまだ表示itemがなくても、exact leaseがClose用に保持したDetached bookmark targetを失ってはならない。
第4.6版の共通transfer捕捉点で、既存Preparing・projected window・window/context bindingの同一ownerを確認してこの所有値を捕捉する。
Ready時の実media照合、main origin/request/置換による失効は維持し、Ready空状態・別context Preparingを拒む回帰を追加した。
これはteardown前の同じ帰還ownerの取りこぼしの補修であり、新しいqueue、pending状態、寿命延長ではない。
分野別の限定独立source確認と正式実行の結果は台帳に分けて残す。

段3の実装担当による最終内部確認では、core/test-script/workspace（利用者指定のlauncher除外）/全target check、
本体全23 test executableとsnapshot2 targetのno-runが成功した。
continuation47、root lifecycle11、context-state8、Close13、混在wheel19、App退役10が成功。
正式vendorではegui退役14、eframe退役はwgpu/glow各12、minimized Fullは9/11、
discard deltaはegui4・eframe各2・実GPU readback2が成功した。
lib全件は最後に1回実行し、13,481件中13,132成功・290失敗・既存skip59。
失敗はその後の限定検証で移行不備179を解消、PNG比較102と段4のlayout/挙動差9へ分類し、残る段3契約違反は0とした。
PNG更新・ignore追加・製品build/launch・live・`test-full.ps1`は行っていない。
全件の最終ソース再実行や設計担当の最終ACCEPTとは区別し、選択数・exit code・例外と残課題の詳細は段3台帳を正本とする。

#### 2026-10-17 段3・独立レビュー指摘後の補修（1e55235f1後）

上の「段4差9件／段3違反0」は独立レビュー前の実装担当の内部確認として保持する。
A〜Dの9指摘はsourceで全て成立し、第4.6版の既存owner間の受渡し・入力所有・出力消費の範囲で補修した。

Close帰還待ちのmain bookmark一覧は、変更ありread-modelと削除receiptでも、旧rowsから選択キーを捕捉して
live scrollを保つ。既存帰還consumerは採用済みrowsへ復元keysを合わせる。hydrationの既存ownerを迂回せず、
同passのconsumerと準備完了後の位置をともに検査した。AppのClosingやbindingは延命しない。

immediate子のwheelは子の既存queueから一度だけ消費し、pass-localの型付きproposalがviewport identity、
pointer / modifiers / drag / 音楽入力許可の事実を意味処理へ渡す。Context cloneを入力snapshotと扱わず、
親へ戻った後の再消費を廃した。通常→Ctrl→通常の順序と、未提示Display sequenceの既存target gateを保つ。
新しい非表示入力機構・queue・pending状態・repaint・retryは作っていない。

backendの退役deltaは既存共有ownerへ回収後、非空batchだけresource consumerへ渡す。free-onlyを維持し、
空の通常イベントでGPU submissionやGL context選択を発生させない。登録寿命・退役権限・pass外cleanupは変えない。
gamepadも既存handoff内の隣接した同じ終端だけを集約し、UIなしlogicの反復で蓄積量を増やさない。

これらは症状パッチではなく、第4.6版の既存所有境界の取りこぼしを補う構造的修正として実装した。
限定独立source確認（Sol / xhigh、読み取り専用）はA/C/D2とB/Dに分け、補修後いずれもACCEPT。
設計担当の最終受入や実機の証明とは区別する。実装担当の実行では、旧処理へ戻した変異でRust回帰のassert失敗を延べ19件、
MSRV宣言不整合の検査失敗を確認し、変異を全て戻してから最終の指定確認を実行した。

限定libは256件中247成功、残る9失敗はPNG7と既知layout2。Close15、wheel21、gamepad105、
continuation47、root lifecycle11、context-state8、App退役10は成功。両integrationの高DPI検証7件、
fullscreen高さの既存サイズ別試験1件も成功した。vendor eframeはwgpu53成功・既存ignore1、glow57成功。
core / test-script / testerのcheck、全23 test executableのno-run、fmtも成功した。
lib全件は利用者指定により再実行せず、旧290失敗の追跡分類を第2版（補修180 / PNG103 / 段4差7）へ更新した。
PNG更新・新ignore・製品build/launch・live・test-fullは行わず、未コミット・未ステージで返す。
詳細と各指摘の回帰対応表・実command / 件数 / exitは[段3台帳](egui-0.37-stage3-verification.md#独立レビュー指摘への対応1e55235f1後分類第2版)を参照する。

#### 2026-10-17 段3・再確認の子クリック操作ID補修（7cb0494f9後）

同じ独立レビュー担当Cの再確認で、遅延PageSideの操作ID検索だけがrootへ戻った後に残るP3を確認した。
レビューCは、この補修を「所有境界を正す構造的修正」と明記している。
子の既存claim内で、pointer操作IDも既存pass-local semantic inputへ捕捉し、最終navigationへ渡す。
新しいApp状態・queue・待機・再入力・repaintやviewerの寿命延長は作らない。
実immediate子の通常wheel→Alt+wheel＋単クリックをroot復帰後に適用し、子由来の操作IDと診断、親入力不変を確認する。
今回2件の補修に対する限定独立source確認（Sol / xhigh、読み取り専用）もACCEPT・追加指摘なし。
実行と変異検証は段3台帳の「再確認の残件への対応（7cb0494f9後）」を正本とし、設計担当の最終受入とは区別する。

#### 2026-10-17 段3・最終全件との再照合（3aa2d8eda後）

A〜D独立レビューACCEPT後の設計担当の全件では、分類外が3名残った。
resolver取消の既存テストはmain rowsなし・生成不能な保存keyというfixtureだったため、実在Media行を既存installerで採用する形へ補修した。
Close帰還consumerのlive row keys採用は維持し、全行削除後の空read-model→帰還consumer→同内容refreshの回帰を追加した。
製品の所有構造・終了寿命・consumerは変更していない。独立premise / source確認（Sol / xhigh）はACCEPT。
live keysの再捕捉を省く変異で新回帰が失敗し、復元後に指定の限定確認を行った。
HUDのWin32通知前提とmetadata testの既存同期競合候補は、製品退行の根拠と分けて設計担当のテスト判断待ちとする。
詳細は段3台帳の分類第3版を正本とし、過去の「未分類0」や全件の分類記録は履歴として保持する。

#### 2026-10-17 段7・clean install時の未公開atlas配送の補修

段6 gate後、設計担当の承認付き実機起動で、最初のFull前のWindowEvent完結が本家0.37の
Managed(0)の0×0予約をWGPUへ配送しpanicするP1が判明した。§2を再読した。
退役callbackのfreeを拾うpass外collectorが、共有managerの通常の未公開deltaまで無条件takeしていた。

第4.6版の既存owner間の受渡しの補修として、同じmanager lock内のfont metadataが初回公開を示すまで
take自体を行わず、全pendingを元のTextureManagerへ残す。最初の通常end_passが実atlasへ置換して配送する。
0×0を捨てるguard、第二pending、cleanup遅延、追加repaint、強制UIは作らない。
Context/nativeの対象限定退役はcollectorより先に進め、公開済みのset/free-onlyは従来どおり即時回収する。

実装前の限定独立設計確認と完成差分の独立source確認（GPT-6.1 Sol / xhigh）は、
この公開準備の所有境界を直す補修を症状パッチではない構造修正としてACCEPT。
初回FullなしのContext終了と旧native replacementのsource根拠、回帰の適用範囲、
実deviceの修正前0×0 validation再現・修正後結果は[段7起動補修台帳](egui-0.37-stage7-startup-atlas-verification.md)へ記録する。
実装担当は製品起動・liveを実行しない。設計担当の修正後実機確認・最終受入とは区別する。

### §11 追補: 紙めくり D3 の通常準備の所有・採用境界（2026-10-18、設計合意・未実装）

- 対象: [page-turn 計画 §27.17](page-turn-animation-plan.md) 改訂 1 (master `720a3ca5a`)。次の unit の final / Native 出力を先回り準備する
  (利用者採択の案 A)。D3 は採用 service、viewport の最初の表示選択、mount / park / resume の経路に触れる。
- 合意: 独立 reviewer (Sol / xhigh、再レビュー) と ClaudeCode の双方が、§27.17.9 の具体範囲で「症状パッチではなく構造的修正」であることに合意した。
  条件は、既存 context の service と cache / pending / 需要の移譲に限定すること、mount だけで採用・投機再開を行わないこと、
  HWND 推測・viewport 再生成・placement 保存経路・時間窓・新しい detached フラグを足さないこと。
- 所有の不変条件: 完成 final は context 内の `final_composite_cache`、作業中は同じ context の pending map (`Computing | CpuReady`)。
  fork は receiver / cancel / permit を共有しない。A の close・採用・取消が B へ作用しない。park は新しい投機開始だけを止め、
  既存の表示用カラー化 / LUT 要求は保持する (`viewer_context_registry.rs` の現行監査を維持)。
- 実装後に記録するもの: 実際に触れた関数、park / resume 契約の実装、兄弟 context 不変の検証結果、完成レビューでの合意。

#### D3-1 実装追補（2026-10-18、実機未確認）

- `update_active_viewer_context` は retained-shift 採用後・gamepad 配送前に同じ context の service を行う。
  `activate_detached_image_window_snapshot` と ParkedLive の実表示再開は、既存 mount/runtime/retained-shift 再開後に接続した。
  `with_viewer_context` 等の汎用 mount/deposit には採用を追加していない。
- `begin_page_turn_viewer_frame`、共通非 close navigation、decision/nav-lock、permission resume、既存 continuation に
  `service_final_prepare_before_lookup` を接続。close/retire の既存優先、入力 edge の単一観測を維持する。
  冒頭の detached visibility probe は paint source を捕捉しない非確定参照として明記した。
- 既存 `final_effect_pending` の park 除外分類は変更しない。結果採用と decision cache 失効は mount された owner のみ。
  新規投機、CpuReady、permit、予約は D3-1 では導入せず、fork は既存の非共有 receiver/cancel 契約を維持する。
- 独立 Sol/xhigh の途中レビューでも、既存 context の service/receipt/採用境界へ限定した構造修正であり、症状パッチではないと確認。
  観測による slideshow cache 置換と通常登録 marker の不足の2指摘は修正し、コード上の解消を再確認済み。
  兄弟不変の実行結果と独立完成判定は、page-turn 計画 §27.17.12 と同じ `target/d3-1-handoff.md` に記録する。
- 独立完成レビュー (ClaudeCode が別 session で依頼した Sol / xhigh、2026-10-18、`7388b3f2d`): ACCEPT、P1〜P3 なし。完成差分で
  「症状パッチではなく構造的修正」に合意。root キー各経路と mounted update 全体の順序の一部は文字列検査で、全入口の端から端までの動的検証ではない (レビュー所見)。

#### D3-2 実装追補（2026-10-18、完成 source レビュー ACCEPT・実機未確認）

- 新しい一般 final の開始は root の `render_prepare_fullscreen_materials` と独立 viewer の
  `update_active_viewer_context` の既存非 target work 境界に限る。単なる mount/deposit から開始しない。
- 同じ context の `final_effect_pending` が Computing/CpuReady と要求種別を所有し、fork は新しい空 map、
  park/promote は既存の資源移譲を使う。cancel/close/内容失効は当該 owner の公開権だけを外す。
  worker の App 共通 permit は実終了まで、出力予約は登録/破棄まで保持する。
- park は既存表示用カラー化/LUT と開始済み新 D3 worker を cancel せず保持する。park 中に次 job を開始しない。
  復帰の D3-1 service で exact 再照合して採用し、host/window identity の変更から新しい detached 述語を推測しない。
- 独立 Sol/xhigh の実装前構造レビューは ACCEPT WITH CHANGES。同じ context の service/pending/移譲の修正であり、
  症状パッチではないことに合意。完成 source レビューも ACCEPT、P1/P2 残件なしで構造修正への合意を再確認した。
  動的検証結果はこの source 判定と分け、`target/d3-2-handoff.md` へ記録する。


#### D3-4(a) 実装追補（2026-10-18、実機未確認）

- 正本は紙めくり計画 §27.17.14.10/.11。ClaudeCodeの設計記録と独立Sol/xhighの前提・完成sourceレビューで、
  既存runtime/binding/dispatchの観測と資源移譲に限る構造修正であり、症状パッチではないことに合意した。
- `begin_page_turn_viewer_frame` の通常paged描画入口でcontext/destinationを既存 `SpeculativeGpuFrame` に観測する。
  候補のないownerも含む。ROOT `App::ui` の各pass開始で観測値だけを更新する。
  mainは実dispatchを通った現在main context、active F12はactive sessionと `locate_window_context` のbinding、
  runtime Opening/Resuming/Activeを `final_prepare_route_is_current` で再照合する。
  `ContextResidence::AtRest` は保管位置でありpark判定に使わない。mount、backstopへの入場、
  passive Parked/ParkedLiveのsnapshot描画だけでは通常live paged経路の証拠にしない。
- actual offer/curl/mandatory canonical提出の活動は同じouter frameの全retryで単調に保持する。
  Aをpark/cancelしても当該frameの活動を消さない。次frameは活動を持ち越さず、現在liveのBを再評価する。
  Aのpresentation state、accepted materials、canonical receipt、leaseをBの登録のために変更しない。
- `finalize_speculative_gpu_output` はnative wgpu ROOTの全retry後に既存ownerを `with_viewer_context_state` で訪ねる。
  既存資源の一時移譲であり、publicationを採用するmountではない。hookから入力配送、permission再開、UI実行、
  viewport生成・再生成、begin/end pass、discard要求は呼ばない。新しいHWND推測・placement・時間窓・detached flagはない。
- 早期serviceは受信・失効照合・receipt反映・表示用/共有handle採用を維持し、非共有の新規投機登録だけを最終hookへ移す。
  旧 `LegacyPrefetch` もON/pagedでは非表示GPU登録だけ同じ枠へ通す。park保持・LegacyDisplay・OFF/連結/Splitは従来どおり。
  exact表示昇格は同passで採用し、incomplete AI publication後も通常品質producerを進める。
- 通常upload/枠使用済みの既存wakeは最終境界へ移す。演出理由・VRAM不足の保留では追加wakeを発行しない。
  Computingの既存worker pollは維持し、最終枠へ移したLegacy CpuReadyは16ms pollから除外する。別queue/heartbeatはない。
- 回帰・完成レビューの結果は紙めくり計画の実装記録および `target/d3-4a-handoff.md` に記録する。

#### D3-4(b) 実装追補（2026-10-19、実機未確認）

- 紙めくり計画 §27.17.14.4/.5/.10/.11 の範囲で、通常 callback の所有 viewport／ppp／clip と次 composition の resident 値を読む。
  通常 Single／Pair の geometry を共有し、frame 限りの候補を既存 App 共通 `SpeculativeGpuFrame` に移譲する。
  detached の runtime／binding／live dispatch 判定と context 訪問は (a) の `final_prepare_route_is_current`／`with_viewer_context_state` をそのまま使う。
- allocation は既存 ROOT 最終 output hook のみ。通常 UI、入力、permission、viewport 生成へ再入しない。
  全 context の final 登録後に Native を判定する。renderer lock 中に context 訪問や会計 walker を実行しない。
- Native cache は各 context の通常 `fs_lanczos_cache` 単独 owner、候補と一件枠は App owner。
  fork／mount／park／promote の資源移譲や receiver 寿命を変更せず、単なる mount／passive snapshot から候補を作らない。
  park した A の演出状態・receipt・material／lease を B の投機のために解除しない。同 frame の活動記録は (a) と同じく維持する。
- 新しい HWND 推測・placement・時間窓・detached flag は追加しない。設計担当の既存合意範囲を使い、独立 Sol/xhigh の実装前確認でも症状パッチではない構造拡張と確認した。
  完成 source 判定と ROOT／viewport／discard／park／兄弟不変／batch lifetime の実行結果は `target/d3-4b-handoff.md` に分けて記録する。

##### D3-4(b) 独立完成レビュー対応（2026-10-19）

- canonical の追加需要は既存 installed unit token の完全性証拠と索引を読み、未採用は見送る。新しい cache owner や context 世代の一括失効は追加しない。
- 既存 App frame owner の最新 callback 値と再照合し、旧 viewport view を現行と扱わない。最終 hook 中も同じ値 owner を保持し、処理後に消費するだけで、mount／park／promote の意味は変えない。
- 実 child callback の異なる ppp／clip と ROOT での再照合を headless テストに含める。runtime／binding／dispatch 述語、HWND、placement、viewport 生成、permission は変更しない。
  設計担当が妥当と判断した P2 二件への修正であり、独立 source 再レビューも既存 owner 内の構造的修正として合意。検証記録は `target/d3-4b-fix-*`。

##### D3-5 merge 後の横断監査（2026-10-19）

- `479f7f65e`（最新master `2410719c7` merge後）で、通常producer、全contextの会計とbatch lease、park／fork／mount／promote の所有境界を再監査した。
  静的根拠と実行gateの区別は `target/d3-5-audit.md`。runtime／binding／dispatch・HWND／placement・viewport生成は変更しない。
- canonical Nativeとは別のCPU需要resolverに毎frameの全頁走査とmixed slideshowの列再構築が残るF1を検出した。
  需要を減らさず、表示token／receiptを置換せず、既存SpreadDisplayUnitsCache内の派生recordへcold一回の証拠／索引を採用する。
  同じ枝はvisible索引を参照し、異なる枝だけ完全recordを持つ。source／nav／composed／mode／shift／landscape／page-aloneを照合し、
  warmはscalar／Arc identityだけで読む。共通adoption入口が通常serviceとROOT直接採用を覆い、producer／keep／perf観測も共有する。
  forkはfresh owner、mount／park／promoteは既存値移譲のままで、新しいworker／pending／bool／世代／detachedフラグを足さない。
  同owner内の再構築可能なcache field追加が必要な理由と失効契約は `target/d3-5-topology-design.md`。
  独立設計レビューも既存合意範囲の構造的修正としてACCEPT。完成差分・実行gateの判定は `target/d3-5-*` に分けて記録する。
- D3-3は利用者決定で次の版の後へ延期（backlog §1.401）。既存編集／comic表示経路を維持する。
  実機操作・motion、正式3run×30機会gateは未確認。page-turn計画 §27.17.17 に実装済み範囲・計測推移・残作業をまとめた。

### §11 追補: §1.396 スライドショー設定の「…」移動と前面入力状態の解放（2026-10-19、実装・独立レビュー済み・実機未確認）

- 対象: ブランチ `slideshow-1396` (`3db6e24c6` / `d01fcc111` / `5e9e7a5c3` ほか)。HUD のスライドショーボタンを即時開始・停止にし、設定を上部バーの「…」(`FsOverflowPanelState::Slideshow`) へ移した。
- 触れた detached 経路: `App::reset_detached_pause_foreground_modes` だけ。(1) 廃止した `slideshow_popup_open` のリセット行を削除、(2) overflow パネルを閉じる行の隣に `fs_primary_suppression` のリセットを追加 (直下の `fs_secondary_press.cancel()` と左右をそろえる)。detached の述語・viewport・geometry・placement・focus・window lifecycle は変更しない。
- 所有の判断: `fs_overflow_panel_state` と `fs_primary_suppression` はどちらも前面の fullscreen viewer の一時状態として App 全体に 1 つ置かれ、open / close / 新規窓 / passive 採用 / 前面 pause の同じ境界で解放される。パネル内で始まった押下の所有 (`OverflowStream`) はこの既存モデルに載せ、ViewerContextBundle への移設はしない (移設は detached 所有境界の変更で別作業)。
- 合意: 独立 reviewer (Sol / xhigh、2026-10-19 再レビュー) と ClaudeCode の双方が、上の 2 点は「前面を手放す既存境界で同種の一時入力状態を解放する構造的修正であり、症状パッチではない」ことに合意した。reviewer は bundle へ移さない判断にも異議なし。

### §11 追補: §1.403 前面メニューの押下所有と前面境界での解放（2026-10-19、実装・独立レビュー中・実機未確認）

- 対象: ブランチ `front-popup-1403` (`8051885d8` / `4960cda74` ほか)。前面メニュー (上部 / シークのメニュー、右クリックメニュー、egui memory popup) を提示している間に始まった押下を、終端まで前面の所有として背面へ渡さない。§1.396 の overflow 所有と 1 つの確定結果にまとめた。設計は [section403 調査記録](section403-front-popup-input-investigation.md) §8、実装記録は §9。
- 触れた前面境界 (9 関数): `reset_detached_pause_foreground_modes`、`reset_active_detached_viewport_runtime_for_new_window`、`adopt_active_detached_viewport_runtime_from_passive`、`close_fullscreen_now_with_metadata_boundary`、`toggle_still_window_mode`、`apply_egui_viewer_presentation_for_current_item`、`prepare_viewer_presentation_open`、`apply_video_presentation_switched`、`handoff_active_detached_viewport_to_passive`。いずれも前面の押下所有をその境界で解放する追加で、detached の述語・viewport 生成・geometry・placement・focus・window lifecycle は変更しない。presentation 系は表示先が変わる場合だけ解放し、同じ viewer・表示先のページ移動では所有を保つ (表示先の比較、app.rs `prepare_viewer_presentation_open` 付近)。
- 所有の判断: §1.396 と同じく前面 viewer の一時状態として App 全体に置き、ViewerContextBundle へは移さない。
- 合意: 独立 reviewer (Sol / xhigh、2026-10-19 の完成レビューと再レビュー) と ClaudeCode の双方が、9 関数すべてについて「既存の前面境界で同種の一時入力状態を解放する構造的修正であり、症状パッチではない」ことに合意した。

### §11 追補: §1.405 Previous需要と共通資源の優先順（2026-10-19、実装・自動検証済み、実機未確認）

正本は[page-turn計画 §27.17.20/.12/.13/.21](page-turn-animation-plan.md)。今回の範囲が症状パッチではなく
context所有の需要と共通admissionの構造修正であることは、設計担当ClaudeCodeと事前独立reviewer双方が合意済み（.13）。
完成差分の承認は別であり、中間sourceレビューの確定P1〜P3指摘なしを完成承認の代用にしない。
完成sourceの独立レビューもACCEPT（2026-10-20、残存P1〜P3なし）。今回の範囲が構造修正であるとの合意を維持する。
focused・全lib・snapshot・解析器回帰と計測用buildは成功。途中失敗を含む件数・終了コードと未実施範囲は`target/back-handoff.md`に記録する。

- `FinalUnitPosition`のPreviousは通常ordinal−1。既存後方keep内の全occurrenceだけを補完し、方向履歴やbackward slotを増やさない。
- `CanonicalCallbackObservation`は既存frame ownerに最新callbackのroute/viewと両位置の収集結果を一体で保持。
  `finalize_speculative_gpu_output`は既存live dispatch/runtime/bindingを再照合し、全live Nextのfinal/Native成立後だけPreviousを進める。
- ROOT hookからのresident-only Previous CPU開始を限定拡張する。Next通常producer位置を維持し、UI/input/permission/metadata producerへ再入しない。
- `reclaim_previous_final_results`は実Next CPU予約拒否時だけBudgetState.units最大2 unitからownerを特定し、mutexを解放後に
  `with_viewer_context_ref`/`with_viewer_context_state`でparkedも訪問する。元mountへ復帰し、parkedの描画/再開/採用/登録/新producerは行わない。
  未昇格PreviousのCpuReadyと未受信channelだけが結果回収対象。Current/Next共有素材、DisplayPrepared、legacy、Unknown、held/receipt/batchは保護する。
  Emptyの実計算中は保持し、高優先化の取消でもworkerのpermit/予約は実終了まで残す。park自体で一括取消しない。
- Previous Nativeはsmoothing clear・旧source除去・容量pruningによる既存entry除去が文字どおりゼロのときだけ。
  `prewarm_no_removal_admission`と実行入口の再検査をclaim等より前に置き、通常draw/Nextは維持する。
- HWND/生成identity/placementや新しいdetached flagは変更しない。fresh fork、mount/deposit/promoteの既存payload移譲、
  parked presentation/receipt/material/lease保持を維持する。回帰と検証結果は上記.21と`target/back-*`へ記録する。
- 完成前確認（2026-10-20）で、先頭の診断blockerがUnknownの場合に後続兄弟のPendingを取消条件から漏らす実装を修正。
  診断と取消を分け、同じ呼出内の全Next状態から`any(Pending)`で導出する。実装担当と独立reviewer双方が設計への整合修正と確認し、
  両訪問順と取消後の実permit/worker予約保持の回帰を追加した。新しい永続stateやparked回収範囲の拡張はない。

### §11 追補: §1.392 診断用 folder-load 計数の追補（2026-10-20）

`568051638` の独立レビュー P2 を設計担当が採択し、新規の一覧読み込み owner の受理を
test-script 限定で数える。detached の変換書庫は直接書庫要求の受理、非 RAR の即時 cache hit は
既存 owner claim の成功後に計数する。Collection の物理一覧受理も含め、detached 経路への変更は
cfg 限定の計数だけ。
述語・viewport・placement・focus・表示動作は変更しない。既存 owner による descriptor の水和や
変換完了を再計数しない所有境界の修正であり、症状パッチではない（設計担当の明示方針と Codex の判断）。

`001d5662a` の再レビュー後、設計担当の方針に従って一覧採用点からも逆引きした。
直接 ZIP/PDF descriptor の新規開始（グリッド・ブックマーク・descriptor による再構築）は
dispatcher を通らないため、開始を受理した frontend で test-script 限定の計数を補う。
既存 context のメモリ上の一覧復元・変換完了からの descriptor 水和には加算しない。通常コードの変更は
受理結果を局所変数へ受けて既存と同じ値を返すだけで、detached の述語・状態遷移・配置は不変。
同じ逆引きで見つかった Collection outer の準備済み owner と、画像フォルダ ZIP 化後の
親一覧 owner も operation が scan を引き取る受理点（`ParentScan`）で計数し、install や水和では加算しない。
`ff5af1f53` 再レビュー後、detached DFS の DirectRar／ConversionCacheHit も proven backing の受理点で test-script 限定計数を補い、loader 全呼び出し元と FolderNavRoute 全分岐を照合した（述語・挙動は不変）。

### §11 追補: 本の構造操作の cache 採用範囲（2026-10-21）

設計担当の `33e9a570a` / `book-key-migration-plan.md` §3.10 の決定に従い、
本操作の全 context への metadata cache 採用と、Snapshot saved shift / at-rest shift の一括付け替えを撤去した。
`viewer_context_registry.rs::migrate_at_rest_spread_shifts` は production の呼出しをなくして削除し、
既存の root 改名・resource 保持回帰は実際の book adoption 入口へ更新した。
cache の失効は main の既存 reload 対象だけに限定し、別窓・Snapshot の items・cache・accepted shift は保持する。
新しい live-follow・reload・窓閉鎖・detached 述語・viewport・配置・focus の変更はない。

設計担当の明示決定と Codex の独立レビュー（Sol / xhigh）は、BA-7 の所有境界へ戻す構造修正であり、
症状パッチではないと合意した。別窓の再読込設計はリワーク側の範囲に残す。
本操作以外のメタデータ publication・通常入力・既存 refresh は今回変更しない。検証結果は同計画 §8.6 を参照。

### §11 追補: viewer context 監査の cfg(test) 判定と API 台帳の同期（2026-10-24）

A6 はファイル名による推測をやめ、crate root から mod 宣言と literal include の到達経路を解決する。
すべての到達経路が cfg(test) を通るファイルだけをテスト専用とし、通常経路と共有するファイルや
未到達ファイルは本番として監査する。式・match arm・文 macro・struct field value の cfg(test) も
配下へ引き継ぎ、後続の通常文は引き続き検出する。A3 の監査範囲は変えない。

A4 は関数と呼出し元の所有境界を確認し、egui 0.37 段1b（9481bc344）の
with_viewer_context_state / with_window_viewer_context_state / with_composition_editor_owner_state、
§1.232（48e2ddff4）の retire_viewer_reopen_requests、§1.272/§1.245（a6a0b3a49）の
has_tag_prewarm_work の正確な fingerprint を登録した。状態 mount は元 owner へ unwind 時も戻り、
editor と再開予約の更新は対象 owner だけに限る。tag prewarm は読み取りだけである。
段1b の根拠は [更新計画](egui-0.37-update-plan.md)の状態 mount 設計と
[段1b 検証記録](egui-0.37-stage1b-verification.md)、再開予約と本操作の根拠は本書の各記録を参照。
§1.272 で削除済みの migrate_at_rest_spread_shifts は古い登録とコメントを取り除いた。
変更は監査ツールと本書だけで、src/ は変更していない。

独立レビューの指摘を反映し、crate root は target 種別による免除を設けず、
lib / bin / example / test / bench と build script をすべて非テスト経路として扱う。
明示 path と、src/lib.rs・src/main.rs・src/bin/・examples/・tests/・benches/ の自動探索を
共通の target 定義表から処理する。対応する auto* が false の場合も明示 target は残す。
test / bench target を非テスト扱いにするのは、A6 のテスト専用判定を緩めないための保守的な規則である。
required-features や test / bench / harness の指定で root を除外しない。
package.build の明示 path と、無効化されていない既存 build.rs も同じ経路へ加える。
未対応の target key・値の型・解決できない明示 path の省略は、明示エラーで止める。
Cargo.toml は `toml` 1.1.3 の `Table` として解析し、手書きの行読み取りとコメント処理は撤去した。
コメント・引用符・複数行文字列・inline/dotted table は TOML の解析結果に従い、文字列内の
`[lib]` / `path` を root 宣言にしない。反例の回帰では `src/lib.rs` と production の shared を保ち、
`_for_test` 呼出しを検出する。自動探索設定は真偽値だけを受け入れ、未知の auto* は明示エラーにする。
依存は `parse` / `serde` feature だけを有効にし、既存 lock のバージョンは変えず依存辺だけ追加した。
Windows で同じファイルを指す大小文字違いは、到達経路とディスク読み込みの両方で拒否する。
src/ 外への既存参照（`tests/support/ui_harness.rs`、`tests/support/scroll_layout.rs`、
`crates/susie-worker/src/protocol.rs`）があるため loader は維持し、通常の mod 宣言では
`name.rs` と `name/mod.rs` の両候補を確認する。両方あれば曖昧としてエラーにする。
root discovery の inventory は examples/・tests/・benches/ と package 直下の Rust ファイルも含み、
大小文字違いや source link を黙って落とさずエラーにする。監査対象自体は従来の src/**/*.rs を維持する。
明示 example、自動探索 example、build.rs の path 経路で shared が production と共有される反例を回帰に加えた。

### §11 追補: 2026-10-24 §1.426 Windows枠なしviewportの影なし契約の復元

ClaudeCodeの設計案とCodexのコード確認・独立設計レビューで、症状パッチではなく統合境界の構造修正であることに合意した。
`vendor/egui-winit/src/lib.rs`の窓生成とDecorations command適用でWindowsのundecorated shadow要求をfalseへ揃える。
本家#8169/#8449ではwinit fullscreen指定のない枠なし窓へ影を要求するが、mIVはmonitor全域の独自borderlessであり、
v4.8.0からclient原点が1pxずれる。F12 builderと`app/detached_placement`のborderless切替もこの境界を使うため対象になる。
通常全画面、geometryなしPDF/ZIP再open、詳細thumbnail tooltipを含め、影を使う窓はなくv4.7.1の契約へ戻す。
per-viewport opt-out、detached述語・状態・placement保存先・同期経路は増やさない。常時最前面、taskbar操作、待機、raise、repaintの追加もない。
モーダル化やlive rebuildは不要で、生成・更新双方の同じ属性契約を直すだけで組合せを増やさない。
非表示実HWNDの生成／Decorations(true→false)でclient原点・寸法とwindow原点・寸法の一致を固定した。
修正前は両方の原点不一致で回帰が失敗し、修正後はvendor lib 44件が成功した。
画像のtaskbar前面表示との因果と解消は実機確認待ち。native動画はpresenter自身へforeground/active/focusを渡すため、
egui viewportの影だけで説明できない。v4.7.1..masterのowner・前面移譲と§1.387 A1〜A3も照合し、動画の原因は未特定として残す。
presenter/host/HUDと点滅対策は変更しない。調査の詳細は backlog §1.426 に記録した (v4.8.1 で出荷後に削除。全文は commit `94017f82e` の `docs/next-release-backlog.md`)。
利用者が確認用ビルドで、静止画・動画・F12 の有無・複数ウィンドウとも解消を確認した (2026-10-24)。動画で効いた仕組みは未解明。

### §11 追補: §1.458 見開き編集対象の既定値の導出（2026-10-28）

ClaudeCode指定設計とCodexのコード確認に基づき、既定の側を複数時点で保存する状態を廃止する構造修正を行う。
`App` と `ViewerContextBundle` の既存 `adjust_spread_target` を `Option<AdjustSpreadTarget>` にそろえ、
Noneは現在表示される同じ役割付きページ列から導出、Someは利用者の画面上の左右の明示選択とする。
既存のcapture / mount / swapによるcontext所有は維持し、永続化・IPC・detached述語・HWND・viewport配送は変更しない。
連続読みの通常のseek・再アンカーでは、実ページが変わる場合も明示選択を保持する。
再計算の時点・非同期要求・回復状態を増やす症状パッチではなく、読む側の共通解決へ集約して保存状態を減らす。
§2 (憲法) を読んだうえで、ClaudeCode (Opus 5.5) と独立レビュー (Codex gpt-6.1-sol xhigh、2026-10-28) の双方が「症状パッチではなく構造的修正である」ことに合意した。新しい detached 用フラグ・placement の保存先・時間窓は足していない。

### §11 追補: 動画「…」と player 所有のデインターレース切り替え（2026-10-29、実機確認待ち）

ClaudeCode の設計と Codex の実装前レビューで、症状パッチではなく player の所有境界に
操作を追加する構造的変更であることに合意した。範囲は
[brief §9](briefs/video-overflow-deinterlace-1105.md)。
`video/native_presenter` の共通上部バー・popup / HUD region と `NativeOverlayCommand` →
`NativeVideoOutputEvent::SetDeinterlaceMode` → `app/native_video` の既存 per-context dispatch を使う。
`poll_video` は従来どおり所有 context の `fs_cache` を mount して処理し、source epoch を検査した
該当 player だけを更新する。現在値・open 値は player が所有し、App に detached 用フラグや
別の保存先・同期経路・受付 guard を追加しない。ParkedLive は既存 HUD クリックの活性化要求へ
載せるだけで、stale epoch を含め source 状態を変えない。音声のみシェルは動画専用操作として拒否する。
共通位置解決と再生 intent を使う seek、decoder のモード変更 / bwdif 出力選別 / EOF drain は
全 placement に適用する。mounted context と sibling player の非変更・stale epoch・ParkedLive を
検査するほか、clock 所有の seek 世代付き `VideoEos` を全出力 consumer で共有し、decode/filter の
enqueue 完了と present / hidden hold 完了前に EOF / loop が先行しないようにする。これは映像 pipeline の
共通終端契約で、detached の predicate・状態・時間窓・個別 reset は追加しない。旧世代 ACK の拒否と seek reset も
headless handler テストで検査し、実機の F12 / 再生 / pause / EOF は未実施として引き継ぐ。

### 2026-10-28: 紙めくり §28 段階 A の編集素材・crop owner

設計担当 ClaudeCode と独立設計レビュー（Sol/xhigh、第3版 ACCEPT）は、既存 D3 owner の
入力拡張・受付素材選択共通化・prepared paint への crop 所有移動を構造的修正として合意した。
実装は `AfterAi / ResidentEdited / Unedited` の排他的入力を既存 final-effect owner へ渡し、
current producer（未採用 ready を含む）との開始競合を共通採用述語で防ぐ。
新 queue／pending／detached bool は追加せず、F12 移譲・park 中の既存 job 保持と新規開始停止・
fork の空 owner・兄弟 context の失効隔離を維持する。閲覧用 crop は prepared page／内容 binding／
capture-time holdover page が所有し、移譲先や idx 再利用先から crop を引き直さない。
自動検証の結果は `target/pageturn-1461/implementation-report.md` と紙めくり計画 §28.3.1 に記録する。

同日の独立実装レビュー追補では、比較合成にも共通 crop paint を接続し、legacy 基準の純粋解決を
通常表示と受付で共有する。既存 accepted content の crop を品質更新の間も保持し、item／context／
layout／編集が異なる場合は再利用しない。新しい保持状態や viewport／host 操作は追加しない。
これは §28 の同じ所有境界の修正で、比較の解除や失効回避の guard は加えない。
検証と旧描画経路の到達表は同じ実装報告の E6 再レビュー対応に追記する。
アプリは起動しない。段階A時点に残った後発local正規化による同key失効は、下記段階Bで扱う。

### 2026-10-28〜29: 紙めくり §28 段階 B の編集準備・一括公開owner（実装済み・検証結果は別記・実機未確認）

設計担当ClaudeCodeと独立設計レビュー（Sol／xhigh、第3版ACCEPT、
`target/pageturn-1461/design-review-b3.md`）は、既存final-effect ownerによる編集一式の準備と一括公開を構造的修正として合意した。
設計正本は[紙めくり計画§28.5](page-turn-animation-plan.md)。新しいdetached述語・bool・queue・待機仕様は加えない。

- `app/prepared_edit.rs`はNextの局所補正→隠蔽→final→注釈を一つのworkerで作る。
  要求時context・item identity・世代・各key・params・入力Arc・canonical寸法を保持し、
  `final_effect_pending`のComputing／CpuReady／Registeringが要求・結果・登録途中textureを排他的に所有する。
- 通常updateとdetachedの同等入口は、local producer・final表示引取り・注釈の同期DB読取りより前に
  `resolve_prepared_edit_for_display`で非blocking受信する。Computingは取消・公開権撤去して通常経路へ戻し、
  CpuReady／Registeringは表示へ引き取って作成済みhandleを再利用する。BをDisplayPreparedへ昇格しない。
  Ctrl+Eを含む編集の入場・切替・original待ち再開・ResumeはBを取り消して既存ownerへ渡す。
- 公開は現在ownerの全照合後に段・edit・final・対応comicを一括採用する。local／concealはCPU-only entryを持てる。
  層の寸法正規化はpresence・選択・prepared snapshotを同期するだけで、同keyを失効させず兄弟contextへpublicationしない。
  実編集による既存失効は維持し、resident lookupから生成／uploadを行わない。
- 新規投機textureはROOT共通枠で1枚ずつ登録し、途中の画像をcacheへ公開しない。
  `app/vram_accounting.rs`とregistryの全context会計はpending内の非公開textureも数える。
  CPU結果予約はchannel／CpuReady／Registering／表示引取りから公開・破棄まで保持する。
  取消・receiver除去でも投機permitと必要なcomic実走行枠はworker実終了まで返さない。
- parkは新jobを開始しない境界であり、開始済みworker内部の局所補正→隠蔽→final→注釈は完走可能。
  旧§27.17.3の「次のcomic段を開始しない」は別jobを開始しない意味に読み替える。
  予約・結果・非公開textureは同ownerに保持し、resume時に入力と需要を再照合する。会計用の一時mountでは開始・登録・公開しない。
- F12のmount／deposit／promoteは同じownerを移す。forkはpending／receiver／取消tokenを共有しないfresh ownerで、
  片方の取消・公開・closeが兄弟へ作用しない。retire／close／内容失効は該当ownerの公開権と未公開資源だけを終端する。

modal化やreaderの閉じ直しは、頁送り・F12の既存機能を維持するため採用しない。
既存のcontext所有と有限なpermit・予約・一括公開で組合せを減らす。品質公開から受理済み素材・held resource・canonical receiptを差し替えない。
実装差分の独立レビュー・自動検証・性能・実機確認の結果は`target/pageturn-1461/implementation-report-b.md`を参照する。
この記録は検証成功の宣言ではなく、表示引取り時の残GPU登録コストも計測対象に残す。

#### 段階B独立レビュー後の診断・回帰追補（2026-10-29）

pending除去前の型付き取消／拒否記録を、mounted contextだけでなくat-restの補正採用失効と
bundle退役にも接続した。記録するcontextは要求に捕捉したownerであり、診断のためのmountや
兄弟contextの失効を行わない。frame／passを持たない破棄の記録はnullとする。
`prepared_edit_disposition`の項目と理由型はpage-turn計画§28.5.1に記録した。
detachedの実表示入口と、通常mounted状態での既存の編集切替・Resumeを、Bの各未公開状態で直接通すheadless回帰を追加した。
採否やpresentation述語は変更せず、既存所有境界の観測と回帰を足す修正であり、症状パッチではない。

### 2026-10-30: 5ch >>661 一覧スクロールの所有境界（設計ACCEPT・実装着手）

設計正本は [調査書「修正の設計」第3版](scroll-661-investigation.md#修正の設計)、
`446a435f1`。独立設計レビュー（GPT-6.1 Sol / xhigh）は追加指摘なしでACCEPT、
ClaudeCodeとCodexは、現在geometry・位置更新の意味・入力所属を各ownerで確定する
構造的修正であり、症状パッチではないことに合意した。

対象はApp投影と `ViewerContextBundle` の一覧offset / reveal / edge / RowAnchorの集約、
既存move / swap / fork / 実parkの入力寿命、MainGridのtouch生成・受理である。
一時mount / deposit、兄弟のread-only open / closeでは寿命を変えない。
geometry / velocityのegui Stateはviewer contextごと、captureの所属は実表示面の
安定transport IDと一覧sessionで分離する。ROOTのtouch端数参照はmain ownerを明示する。

新しいdetached bool、HWND同定・配置・viewport生成 / 閉鎖の変更、時間窓、追加repaint、
兄弟のcache / generation失効は加えない。段A（挙動不変の集約）→B（>>661のgeometry契約）→
C（入力寿命・contextの統合）の受入を順に行い、C完了まで出荷しない。
本記録は着手前の構造合意であり、実装完了・検証成功を示さない。
段ごとの実施結果は調査書の実装・検証台帳へ記録する。製品binaryは起動しない。

同日、段Aのsource前提監査で、既存の未消費RowAnchorとEdgeの同時保持を設計の排他的requestが
表現できない相違を確認し、依頼の停止条件に従って製品編集前に停止した。
bundle / park / touch / vendorの変更・自動テストはまだ行っていない。
詳細なproducer / consumer・既存試験・設計担当へ返す論点は調査書の「実装・検証記録」を参照。

その後、ClaudeCodeがEdge等の一回限りの要求とRowAnchorの配置指定は寿命が違うため、
同じ `GridScrollState` の別枠へ移すと補足し、再開を指示した。
既存2試験の保持条件と起動hintのload reset跨ぎを保つ。これは旧状態の集約であり、
新たなdetached bool / pendingを追加するものではない。
再開後も各段の受入結果を調査書へ記録し、段C完了前には出荷しない。

再開後、段AでApp / bundle / SmartRootのスクロール所有者を集約した。
実mount / deposit、両fork、Smart退避・復帰のRowAnchor回帰を含む関連458件とowner単体5件、
core check・context audit（違反0）は成功した。row hintはmoveで保持し、forkでは非継承とする。
一方、R3の詳細表示で既存の `last_grid_cols` 捕捉不整合を検出したため、設計担当判断へ返して停止。
段Aの受入は未完了で、B/Cのvendor / session / capture / recognizer / 実park接続には未着手。
viewport / HWND / native表示・入力の操作は行っていない。詳細とログは同じ調査書の再開後台帳を参照。

設計担当が詳細の実列数1の記録を段Bのgeometry契約に含め、R3の受入を段Bへ移した。
段Aは挙動不変（R3を除く）として `a930891dd` にコミット済み。段Bを再開する。
比率変更でcanonicalを先に変換する既存経路も、描画のcontext / 世代 / 列数の証明とgeometryを
同じscroll ownerへ集約し、兄弟や未描画のgeometryを使わない。構造上の理由と検証は調査書へ記録する。

段Cではscroll ownerのsessionを、成功した実pauseとlive-media parkの当該ownerで更新する。
mainへ戻った一時投影から兄弟を更新せず、forkはfresh、move／swap／一時mount／depositは位置とownerを移す。
ROOTのkeep／prefetchが読む端数は、read-only Main ContextRefのscroll ownerを明示して取得する。
detachedを一時投影しているからという理由でROOTの端数をdetachedへ付け替えない。
egui Stateの保存IDはcontext＋renderer、captureのtransport IDはphysical viewportで分ける。
MainGrid recognizerとcommand batchは同じsessionへ結び、非描画区間も共通end-passでtransportだけ観測する。
HWNDのowner／focus／z-order、viewport生成／閉鎖、detachedの表示述語は変更していない。
これは一覧のgeometry・位置・入力所属を本来のownerへ揃える修正で、症状guardや兄弟resetではない。
実施した自動回帰と未実施の実画面確認は調査書の段C台帳に記録する。

段Bの元4再現・R3を含む15件と関連520件は成功した。段Cでは旧主接点Endでbackendの
pointer gateが空いた後、新mouse captureへ残る旧第二接点のsynthetic Moveが入る設計上の不足を
実App／egui Context試験で確認し、追加の製品変更を停止した。viewer contextのsessionが正しくても、
native pointerの各eventの由来が消費境界へ届かない問題であり、HWND／focus／viewport述語の
条件追加では直さない。設計補足待ちで段C未受入・出荷不可。詳細は調査書の同日停止記録を参照。

同日、設計担当の指示で基点v4.10.0 `b10dc7406` に同じ入力回帰を移植し、native offsetの
756→800と次のmouse deltaの汚染が既存であることを実行確認した。基点は同frameの描画に
反映せず、新契約では描画にも出る差を明記したうえで、利用者の条件付き判断に従い§1.487へ分離した。
当該回帰を理由付きignoreで保持し、>>661の段C統合確認を再開する。HWND／focus／viewportの
変更やresetを追加する必要はない。最終受入結果は調査書の同日再開後記録へ集約する。

再開後、同一Contextの別viewport・独立frame／discard／transport-only／replayを直接検査する2件を追加した。
本体全件14,993件、Collection20件、snapshot214件とaudit違反0まで確認した。
最後の本体fullで見つかった13件の失敗は、実描画しない起動復元fixtureが旧cacheだけへgeometryを手設定する
API適合漏れで、ownerへ実際に模したgeometryを記録する6setupへ変更し、期待値と操作を維持した。
当該73件と本体fullの再実行は全成功。製品のdetachedロジックやviewport述語を追加変更していない。
共通workspace fullはランチャー内包release exe3点不足でテスト開始前に停止し、出荷判定は保留。
全command・source・ログは [>>661最終台帳](scroll-661-investigation.md#stage-c-final-verification) を正本とする。

実装独立レビューP2四件の再修正では、bar入力区間の順序・non-rubberの配置前確定と、
旧touch releaseのセル受理／backend cursorに沿うtransport終端を所有境界内で修正した。
新しいdetached状態や述語、HWND／viewport生成・閉鎖・focusは変更せず、既存のcontext移譲規則も維持する。
同一path A/Bの実cell captureから旧tapを拒否し、後続mouse保持／新touchを受理する回帰を両rendererへ追加した。
本体15,003件・vendor165件・snapshot214件とaudit違反0。共通workspace fullの前提不足は継続している。
理由・先行RED・最終証跡は [再修正台帳](scroll-661-investigation.md#implementation-review-revise) に記録した。

### 2026-10-31 §1.664 独立レビューP2追補: Everythingの本closeと実F12

設計担当が、メイン全画面からF12で切り離したlinked viewerはmain contextと検索ownerを
共有するため、通常closeでメインと同じEverything結果へ戻ると決定した。独立contextの
別ウィンドウは対象外とし、既存の物理親への帰路（バックログ§1.664下、BA-7）は維持する。
変更範囲はSearchの採用済み行種別・本分類・論理sourceに基づくclose帰路の適用条件と、
実F12キー→linked window binding→Esc→検索結果採用・既存終了処理のheadless回帰である。
複数ウィンドウ設定中のF12切り替え無効も維持する。detached述語・viewport経路・registry移譲は
変更していない。同じownerの既存帰路を使う判断であり、窓状態への症状guardは追加しない。
検証結果は [バックログ§1.664](next-release-backlog.md#1664-everything検索から直接開いた本を閉じると検索結果ではなくページ一覧へ戻る--5ch-671-2026-10-31) に記録する。製品起動・実機確認は未実施。

### 2026-11-01 §1.679 編集キャンバスの順序付き gesture 入力

**2026-11-01 合意**: 実装後 (`fa11efc6f`、Cancel の終端を共通化した `f54995a4c` を含む) に、設計担当 ClaudeCode と、実装者とは別の独立レビュー担当 (GPT-6.1 Sol / xhigh、ACCEPT・指摘なし) の双方が「症状パッチではなく構造的修正である」ことに同意した。

設計担当 ClaudeCode の実装依頼に従い、Codex が補正 canvas と同型欠陥のある
消しゴム／隠蔽 canvas の入力境界を共通化する。linked F12 でも既存の編集 dispatch から
同じ handler を使い、処理中の `ctx` の viewport に届いたイベントだけを消費する。
新しい窓生成・detached 述語・HWND 同定・focus 操作・registry 移譲は追加しない。
安定page/context/tool の gesture 所属とイベント順序を入力の owner で扱い、同 pass の
press/release と release 座標欠落を作る集約フラグ分岐を置き換える構造的修正である。
設計担当の構造案とこの境界の修正に実装担当も同意し、時間閾値・repaint・OS level の
代用や兄弟 context の reset による症状パッチは行わない。独立レビューは設計担当が別途依頼する。
headless 回帰・自動 gate・確認用 build の結果は [§1.679](next-release-backlog.md) の実装記録に集約する。
製品起動・実デスクトップ入力・人の実操作での検証は行わない。

独立レビュー P2 の追補では、同じ入力 owner の Cancel 配送を共通 dispatcher に集約し、
Space パン／左右ドラッグズームも既存の終端経路へ通す。同 context・同 page の
ツール／レイヤー変更も Cancel として終端するが、別 page／context へ旧 Cancel を配送しない。
設計担当の修正依頼に実装担当も同意する所有境界の修正であり、detached の述語や窓の
生成・移譲は変更しない。追補の独立レビューでも追加 P1／P2 指摘なし。

既存 page-edit owner の再配置契約も維持する。同じ安定ページを表示し続ける reindex では
gesture を継続し、単なる items 世代変更を入力の失効理由にしない。既存の実ページ交換前の
finish/cancel と、兄弟 context の保留を終端しない規則は変更しない。

### MCP 段階 1c: 既存activation受付への接続 (2026-10-31)

設計担当ClaudeCodeと独立設計レビュー担当は、[MCP計画](mcp-integration-plan.md)の§15.15〜§15.16で、
1cは症状パッチではなく構造的な変更で、detached述語/viewport routingへ触れない方針に合意した。
今回の実装で触る接点は `update_frame` の起動中拒否hook、`render_initial_open` のagent→activation順のpoll、
`startup_ops::poll_activation_open_paths` のprecheck抽出、`start_startup_open_path_resolve` /
`start_startup_open_path_resolution_owned_with_navigation` のtyped admission、`startup_open_path_owner` のsource追加。
agent sourceは受理後に既存Activation ownerとなり、bookmark専用detached分岐へ入らない。
`StartupOpenPathSource::is_activation` はこの既存resolverのsource分類だけを担う。
detachedの述語、viewport生成/閉鎖/配置/focus routing、bookmarkのdetached条件は変更していない。
実装担当の前提照合・試験結果と未確認点は[MCP計画§18](mcp-integration-plan.md#18-段階-1c-の実装記録)に記録する。
これは設計合意と変更範囲の記録であり、今回実装の独立レビュー受け入れを意味しない。

### VLM V2b: 検索の枝とフォルダ本の直接結果の区別（2026-11-03）

設計担当 ClaudeCode と実装担当 Codex は、`local-vlm-caption-plan.md` §21.15.3 の本の結果を既存の
物理フォルダ open へ渡すため、検索の枝と直接の本を項目化境界で区別する構造修正に合意した。
Drill 中という理由だけで全 `Folder` を枝として拒否すると、説明文だけに当たったフォルダ本を別窓で
開けない。症状を抑える条件の追加ではなく、採用した一覧が持つ枝集合を判断の根拠にする。

detached に触れる変更は `App::detached_grid_item_open_plan` の Folder 候補判定と、
`open_grid_item_in_detached_book_context_with_auto_fullscreen` の非同期分類前の受付で
`global_search_folder_is_branch` を使う箇所。Enter と doubleclick の共通受付で検索枝を先に返し、
直接の本は通常フォルダと同じ `FolderCandidate` に渡す。
doubleclick の検索枝 drill 判定も同じ helper を使う。Enter は従来どおり枝も物理フォルダとして開き、
新しく drill 操作へ変更しない。明示的な「ページを開く／一覧を開く」は既存どおり Folder を受け付けない。
通常の F12 は、開いたメディアの `toggle_detached_viewer_mode` による表示先変更であり、Folder の
項目化・open plan を使わない。F12 の述語・viewport 生成／配置／focus は変更しない。

枝集合は worker と fallback の双方が評価絞り込み後に生成し、items の採用と同時に置き換える。
refresh、Drill 退出、Everything 切替の意図だけでは表示中の古い行の意味を変えない。
物理一覧の install で破棄する。設計担当ClaudeCodeの追加判断により、検索を閉じる・取り消す時点も
検索投影の終了境界として集合を捨てる。非同期復帰の間に旧itemsが残っても、検索が無効なら
共通判定は枝ではないとし、従来どおり物理項目として開く。旧項目の非表示・操作禁止・新pending・
rollbackは加えない（VLM計画 §21.17）。`GlobalSearchState` は viewer context の swap 対象であり、
兄弟 context の install で main の枝集合は消さない。
既存 detached 回帰の枝判定期待を維持し、手製の Folder 行を実際の検索投影 fixture に改めた。
直接本と枝の共通別窓受付、通常 Enter の物理 open、兄弟 context の install を回帰対象に加える。
自動検証結果は VLM 計画の実装台帳へ集約する。これは変更範囲と設計合意の記録であり、
独立実装レビュー受け入れ・実機確認の完了を意味しない。

独立レビュー（基準 `3012719a7`）では、レビュー担当も構造的修正であることへ合意したと
設計担当から報告を受領した。P2-1で、拡張子付きFolderを先に非同期分類し、Directoryの続きが
planを迂回する入口の監査漏れが見つかった。設計担当の指示どおり、分類開始前に採用済みの枝を
共通判定してfalseを返す。続きには呼び出し元のdrillへ戻る経路がないため、分類後の拒否にはしない。
新しいdetached状態・待機・retry・viewport/window ownerは追加しない。本修正の再レビューは未実施。


### 2026-11-05: §1.708 検索入力予約のMain scope（依頼12の既存全画面保持）

§2を読んだうえで、検索入力Submitを整理する他機能の修正として記録する。
Mainの一時検索欄にある既存focus_requestをKeyboardOwner::TextInput/PendingFocusへ投影する際、
Rootであることだけでは、そのpassが既存ShortcutSurface::MainかFullscreenかを区別できない。
未表示のMain入力予約がFullscreen raw-key permitを奪い、既存Everything closeの3回帰が失敗した。

新しいstate・window owner・時間窓は作らず、keyboard_ownership_snapshotが既に使う
viewer_session_blocks_main_window / fs_nav_deferred_reopen_wait_activeを含むsurface判定で、
legacy検索予約の投影とSubmit受付をMain scopeに限定する。一般typed PendingFocusのS3規則は維持する。
HWND同定・detached述語の実装・viewport生成/close/配置/focus routingには変更を加えない。
実装担当と独立gpt-6.1-sol/xhigh reviewerは、症状guardではなく予約producerの所有範囲を正す
構造的修正であることに合意した。設計担当の依頼にある既存機能保持の範囲として判断したもので、
未実施のClaudeCode検収・実機確認まで完了したとは扱わない。

既存Everythingのclose回帰3件は書き換えずに維持し、legacy予約がFullscreenを所有しないApp回帰を加える。
検索結果のGridOpenを検査するphysical-parent fixtureだけは、query同一/root/rows保持をassertしたうえで
既存共通Submitを通してからEnterを送る。検証結果はnext-release-backlog §1.705〜§1.709の台帳へ集約する。

補足自動試験は523/523成功（既存Everything close3件・physical-parent・5検索種のscope回帰を含む）、
最終core check・fmt/glyphも成功。実機でのdetached/window動作は未確認であり、
全件1回の実行結果と修正後の補足結果は台帳で区別している。

### 2026-11-05: §1.708追補 検索結果採用でMain入力予約を終端

§2を読み、`d83ed8f85`の入力予約Submit整理に対する寿命終了漏れの追補として記録する。
検索結果から物理childを採用してもMain検索欄のfocus_requestが残り、次のGrid Enterが
旧欄の再Submitとなり得た。新しいstateや時間窓を足さず、既存search origin付きの成功採用で
発行元のfocus予約だけを終了する。G hit-only drillは既存Main adoptionのroute変更成功時だけ、
direct viewerは既存fullscreen_idx.is_none()で新sessionを採用する成功時だけ同じ規則を使う。
既存sessionのページ移動や同route再投影では、新しく発行されたMain編集予約を終了しない。

予約helperはprojected_viewer_context_idとviewer_context_mainの既存identityを照合し、
別contextのreaderがMainのROOT widget予約を消費しない。Metadata/Everything共用latchは
現在の編集ownerと発行元kindの一致、typed予約はROOTと対象widget IDの一致で終了する。
実widget focus、IME/native入力、query/dataset、HWND・detached述語の実装・viewport生成/close/配置は変更しない。
Modal化や独立した予約世代/保留stateは不要で、既存の採用ownerとsession/routeの寿命境界を共有する。
実装担当と独立gpt-6.1-sol/xhigh reviewerは、症状guardではなく入力予約の終了ownerを正す
構造的修正であることに合意した。未実施の設計担当検収・実機確認まで完了とは扱わない。
元の4件の失敗報告と今回の再現範囲を区別した検証台帳はnext-release-backlog §1.705/§1.708追補に置く。

本追補の関連717件は全成功、core check・fmt/glyph・diff checkも成功。
独立reviewerが証拠と本記録を確認して最終ACCEPTとした。製品起動・実機確認は未実施。

### 2026-11-08: §1.675／§1.676 S1〜S3 内部本openと選択元一覧の所有（実装・独立レビュー ACCEPT）

S1〜S3 の最終記録。設計担当 ClaudeCode と独立 Codex reviewer は、各段階を**症状パッチではなく所有境界の構造修正**として合意し、実装の独立レビューも ACCEPT。
確定 commit は S1 `875166c1b`・`75f796a6e`・`73a478805`、S2 `e7804a2ea`・`871439372`、S3 `7b3960558`。
branch `fix-1675-1676-zipdir-book` で実装済み、master 未マージ・実機確認待ち。以下の初回 REVISE や未完了の記述は各時点の履歴として残す。

| 段階 | 変更範囲 | 構造修正とする根拠・合意 |
|---|---|---|
| S1 | 三入力の共通 activation、IndexOnly 継続、main／linked の close executor、registry の独立 build／fork／promote 境界（`saved_zip_nav` を含む） | 選択元は `ZipNavLevel`、帰還要求は既存 close owner が所有する。teardown は帰還元の context だけへ作用し、新 reader 受理で旧 ZipListReturn の寿命を終える。独立 bundle は Unseen で main の帰路を持たない。設計担当・独立 reviewer とも構造修正に合意、R1／R2 修正後 ACCEPT |
| S2 | 共通 resume key、IndexOnly／Live continuation の fence 捕捉、構成待ち前後の要求所有 | saved／unsaved を同じ要求が待機前に確定し、待機後の再照会や別 pending を作らない。構成採用が後発 reader を閉じないよう既存 owner 内で継続する。設計担当・独立 reviewer とも構造修正に合意、IPC 版照合修正後 ACCEPT |
| S3 | descriptor producer／load、grid plan 共用、列挙 presentation／hydration、待機・取消述語、archive worker／conversion completion | RootBook／BookScope／RequiredPage と source／backing を初回 install 前に解決し、同じ target・lease を列挙から表示許可・終端まで引き継ぐ。既存 park／新窓・配置・focus の経路を共用し、main や兄弟の items・queue・世代を変えない。設計担当・独立 reviewer とも構造修正に合意、source 追レビュー ACCEPT |

HWND／rect capture、viewport identity、registry transaction、placement storage、timer は全段階で変更しない。
新しい App bool／Option／pending、keepalive 用ガード・遅延・retry・追加 repaint は加えない。独立 close は main を変更しない §1.670 A を維持する。
各段階の検証証跡と残る実機確認・マージ判断は[内部本計画 §9／§10](archive-inner-book-open-return-plan.md)を正本とする。S4 は本記録を確定する文書変更だけである。

#### S1 初回実装・追補の記録

設計担当 ClaudeCode と独立設計 reviewer は
[内部本計画 R4](archive-inner-book-open-return-plan.md) §7／§9 で構造的修正に合意した。
S1 は main の ZipDir activation と、main／linked F12 の通常 close を既存の継続 owner へ接続する。
選択元の記録は `ZipNavLevel`、配送は既存 close continuation が所有し、close 時のパス推測や
独立ビューアからの main 復元を追加しない。

接点は sidecar の既存待機述語（IndexOnly の型付き本openを含める）、main／linked の既存
close executor、registry の独立 build／fork／promote 境界である。独立 bundle になる側だけから
選択元記録（snapshot の `saved_zip_nav` も含む）を除き、main の原本と兄弟の items・queue・世代を維持する。
複数ウィンドウモードの ZipDir は S1 では一覧移動を維持し、descriptor の拡張は S3。
HWND／rect capture、viewport identity、placement storage、timer は変更しない。

独立実装 reviewer も基本方針を症状パッチではなく所有境界の構造修正と評価したが、初回は
Everything 採用境界と構成非対応 prefix の閲覧維持に関する P2 で REVISE。この時点では最終 ACCEPT は未取得だった。
Everything の「常に install できない」という断定は撤回し、検索前 origin がない条件の既存境界へ訂正した。
Bookmark teardown は同期的な `FullscreenCloseDestination` を追加して帰還先を区別し、Live は consumer、
Terminal は既存 effect が値を与える。独立 reviewer はこの補修にも追加 P1/P2 なし・構造修正と確認した。
動画 transition／metadata boundary の意味や App の保存状態を増やさず、Backspace の既存動作を保つ。
初回引継ぎ時の最終製品コードでは指定既存回帰 344/344 成功、新規 S1 は 43 件中 41 成功・
前提差分 2 件が失敗した。その後、設計担当の判断で非対応 prefix は候補だけ scope 検証し
一覧終端＋情報通知とする修正を加え、origin 無し Everything は master 既存の別件として切り分けた。
通知は既存の generation/token 所有の Unsupported 状態を共用し、通常 projection の Warning は維持する。
App field・detached 述語・registry・viewport の追加変更はない。追補の独立レビューは限定差分 ACCEPT、
追加 P1/P2 なし・構造修正との評価。追補の core check、S1 42/42、指定既存回帰 345/345
（master 挙動調査 1 件を含む、nextest の leaky 表示 4 件）、追加 Unsupported 回帰 3/3 はすべて exit 0。
詳細は内部本計画 §9 に記録した。
全件 gate・製品起動は行っていない。
前提差分・試験結果・段階の完了状態は内部本計画 §9／§10 に集約する。製品起動・実機確認は未実施。

#### S1 実装レビュー R1: main 帰還と active sibling の分離

`875166c1b` の内部一覧帰還にあった App 全体の active detached session close は、別 context の
reader が active になった場合にその runtime／viewport を終了し得る P2 と確認した。
専用の close 手順を除き、物理一覧の採用と同じ main context 専用 teardown を共用する。
帰還先の Bookmark 方針は既存の同期引数で渡し、独立側の lease／session／viewport に触れない。
close 受理時の plan を既存 continuation の排他的 variant に保持し、nav の Live／Terminal も型で区別する。
stale Live は現在の一覧へ閉じ、stale Terminal は後発 reader を閉じず破棄する。
実独立 reader の session／runtime／viewport 登録／bundle 不変の回帰を追加した。
存在する cancel token も照合するが、この fixture では pending decode の存在までは保証しない。
独立 Sol/xhigh reviewer は追加 P1/P2 なしで ACCEPT、症状 guard ではなく既存の所有境界へ戻す構造修正と評価した。
embedded root 入力は通常時／page-turn barrier 中ともグリッドの keyboard 処理を抑止し、予約を
既存の描画後 dispatcher に残す。先取りされた予約が embedded early-return で失われる経路を除く構造修正と
独立 reviewer が確認した。detached 述語・registry の本体・viewport 経路・HWND／rect capture・placement storage・timer は変更しない。
実行結果は [内部本計画 §9](archive-inner-book-open-return-plan.md) に記録する。

Terminal capture 前から失効していた帰還 plan についても、teardown 宛先を導出する時点で
配送と同じ currentness helper を使い、CurrentList の Bookmark 方針を適用する。
保存済み recipe は再計画せず後段で破棄する。独立 reviewer はこの限定補修も ACCEPT と確認した。

#### S1 実装レビュー R2: reader 受理が終わらせる Zip 帰還の寿命

Terminal nav を take 後、同じ階層の reader を開いてから旧 nav を適用すると、tree／Chosen だけの検証では
後発 reader の items が親一覧に置換される P2 を確認した。既存 close slot の排他的 Issued owner に
唯一の plan と strong identity を移し、nav は phase と Weak ticket だけを持つ。
共通 open の既存 None→Some 受理境界が現在の context の Zip 帰還だけを終端する。
通常のページ送り、兄弟 context の reader 受理、拒否／defer はその owner を終了しない。
Issued 中の terminal teardown も保存済み plan を使い、consumer は exact owner を一回消費してから plan を検証する。
nav の全 drop は ticket の終了であり、新しい close を妨げない。新しい App field／flag／timer は追加しない。
独立 Sol/xhigh reviewer はこの所有境界の修正に合意した。Direct にもある既存の同型穴は報告し、今回修正しない。
detached 述語・registry 本体・viewport identity／HWND／rect／placement／timer は変更しない。
検証結果は [内部本計画 §9](archive-inner-book-open-return-plan.md) に記録する。

#### S2: 共有 Live continuation の resume cutoff（2026-11-08、独立 ACCEPT）

内部本 resume の追加では、既存 deferred request の resume 指示を排他 enum に置き換え、
IndexOnly と独立 context の初回 Live continuation が同じ FIFO fence の saved／unsaved を
構成待ちの前に捕捉する。待機後に DB を再照会せず、既存 context／generation の終端で破棄する。
独立 context の試験は実 `begin_sidecar_restore` からの read と main の items／世代／選択不変を検査する。
S2 では S3 の BookScope descriptor を先行実装せず、detached 述語・registry 本体・viewport identity・
HWND／rect 捕捉・placement 保存・timer は変更しない。新しい App pending も加えない。
承認済み内部本設計の共有 owner 修正であり、独立 reviewer は production に追加 P1/P2 なしと確認した。
構成採用時も、現在の内部本 request を既存 `AwaitingProjection` に保全する。
linked F12 中の main activation と DFS の双方が対象で、保存拒否後の fallback は採用完了後に同 owner から再開する。
旧採用の末尾が後発 reader を close する組合せを除き、新しい待機状態や viewport 側の条件分岐は加えない。
検証結果は [内部本計画 §9](archive-inner-book-open-return-plan.md) に記録する。

#### S3: 独立内部本のscope要求（2026-11-08、実装・自動検証完了・独立 ACCEPT）

承認済みR4の構造合意に基づき、三入力の共通入口からmainを変えず既存plan実行へscope descriptorを渡す。
`DetachedZipTarget` でroot／本scope／Required leafを区別し、列挙前にliteral prefixとraw scopeを解決する。
`ZipEnumerationPresentation`→Live first-display→構成permissionへ同じrequestを移し、root予約を重複させない。
Liveのresume fenceのsaved／unsavedも同requestが捕捉し、取消はそのleaseの列挙・sidecar・permissionを消費する。
変換元を持つscopeとdirect RARは既存loading shell／archive ownerへ渡し、workerがcacheとRAR direct probeを解決する。
完了は同じtargetを同じleaseへ戻す。初回失敗は既存 `terminate_active_detached_open_before_viewport`、
staleは破棄し、mainや後発readerへの帰還・teardownを作らない。

変更範囲はdescriptor producer／load、grid plan実行の共用、ZIP列挙・hydrationの要求所有、
既存待機／取消述語、archive workerとconversion completion。registryの既存独立buildでChosenを消す規則を再利用する。
新しいApp field、HWND／rect捕捉、viewport identity、registry transaction、placement保存、timerは変更しない。
keepaliveの症状条件を足す修正ではなく、対象と寿命を既存ownerに一貫して持たせる構造修正である。
実装レビュー・自動検証の結果は [内部本計画 §9](archive-inner-book-open-return-plan.md) に記録する。
独立source追レビューはACCEPT（追加P1/P2なし）。Ready close／parkの2件、S1〜S3の110件、
既存detached／close／archiveの1,085件が全成功。core check・fmt・glyph・検証用buildも成功し、製品は起動していない。

#### §1.690: 検索由来の★固定で Ctrl+G を正規の終了処理へ (2026-11-12、独立再レビュー ACCEPT)

`close_searches_for_snapshot` の Ctrl+G 部分は `dismiss_global_search_with_origin` の手書きの部分コピーで、
旧 `accepted`・prepare・`source`・mtime worker などを退役させていなかった。§1.690 の受付が前提とする
「`global_search.active == false` なら旧い検索資源は終了済み」が★固定の後に成り立たないため、タグビューと同じく
`dismiss_global_search_without_restore()` を呼ぶ形に置き換えた。戻り先とrouteは `activate_snapshot` が終了前に
canonical origin として捕捉済みで、fork する `ViewerContextBundle` もその origin を複製する。変わるのは、★固定中に
未使用の legacy `global_search_subfolder_restore` を持ち越さなくなる点だけで、戻り先は変わらない。
viewport・detached 述語・新しい状態は加えていない。症状を消す guard ではなく、終了境界を 1 つの所有者に揃える構造修正である
(設計担当 ClaudeCode と独立 Sol/xhigh 再レビューの双方が、症状パッチでなく構造的修正であることに同意)。記録は [search-from-item-plan.md](search-from-item-plan.md) M9。

#### §1.718: 表紙の回転に合わせて退避中の一覧の古い本のタイルを読み直す (2026-11-13、viewer_context_audit A4)

`evict_legacy_cover_thumbnails` (`app/viewer_context_registry.rs`、§1.718 のマージ cc85e8d3b) が `viewer_context_audit` の
A4 (公開 API の fingerprint) に未登録で、CI の監査が落ちた。関数は回転ページ owner の値が実際に変わったとき
(`rotation_page_owner_changed`。回転操作・全回転のリセット・改名や移動・削除やメタデータ整理・取り込みや復元など、
回転 owner の値に差分が出たときだけで、差分が無ければ何もしない。読み取り専用の開閉からは呼ばれない) だけ動く。
live の一覧は `reconcile_restored_cover_thumbnails`、at-rest / retiring の各 context は自分の bundle の項目・要求・画素・
読み込み待ちの列だけを、同じ述語 (`legacy_book_cover_needs_reload`: 旧形式の本の表紙で、範囲内に回転があるもの) で作り直しの対象にする。
mount・swap・兄弟 context の表示状態の変更はしない。作り直した結果は新しい identity を持つので、2 回目の呼び出しは何もしない (既存テスト)。
色フィルタの代表 revision は main の既存の権限のまま。detached の述語・viewport・timer は変更しない。
許可一覧への fingerprint の追加だけで、症状を消す guard ではなく、§1.718 の設計どおりの owner ごとの作り直しを監査に登録する変更である。
設計担当 (ClaudeCode) と独立レビュー (Sol/xhigh、2026-11-13) の双方が、症状パッチではなく構造的な変更であることに同意した。

### 代表サムネイルの手動範囲指定の受付（2026-11-11、§1.764）

設計担当が確認済みの再レビュー指摘に従い、`ui_dialogs/cover_crop.rs` の共有受付で既存の
`main_folder_history_available()` を参照し、main以外の投影中には範囲指定を受け付けない。
メニュー表示だけに頼らず、機能の対象ownerを開始受付でも一貫させる構造修正で、設計§8.1の別窓非対応を満たす。
既存のowner比較と一時投影の抑止を再利用し、detachedの述語本体・registry・viewport・保存・timerは変更しない。
別窓を実際にmountするheadlessテストで拒否を確認し、mainへ戻ると同じ本を再び受け付けることも検査する。
独立追レビューはこの受付を対象ownerの構造的一致としてACCEPT。
焦点検証・確認用buildの結果は `cover-crop-plan.md` §15.4に記録した。

### ローカル文字起こしの表示（2026-11-14、ASR T1 区切り3）

動画の左パネルに「文字起こし」タブを足し、表示用 snapshot を再生器へ渡す値として 1 つ追加した。
presenter は既存の latest-value の command slot と同じ形で受け取り、source swap で空へ戻す。
F12 の配置変更で render core を作り直すときは、既存の再生成データの復元 batch に snapshot を 1 つ足して渡し直す。
detached の述語・viewport／host／placement の判断経路、bundle の所有・交換は変更していない。
表示キャッシュは AI 説明文 (V1-4a) と同じく bundle の外の App 共有 owner に置き、読み込みは専用 worker が行う。
独立レビュー (gpt-6.1-sol / xhigh、コミット `e34a28713`) と設計担当 ClaudeCode は、これを既存の復元 batch に値を足す構造的変更であり
症状パッチではないことに合意した。正本は [文字起こし計画 §8.2](local-asr-transcript-plan.md#82-データの流れ)。
同じ output 内の F12 往復は実機未確認。

### 動画・音声の長さの取得完了の記録（2026-11-20、§1.762）

長さ順・長さ絞り込みのために、一覧の全動画・音声の長さを取得し終えたことを示す `duration_scan_proof` を、
既存の details 遅延取得状態 (`details_lazy_meta` など) と同じ viewer context 単位の状態として 1 つ足した。
`viewer_context_registry.rs` では、既存の details 状態と同じ構造体・初期化・swap・fork の所有分類へ機械的に登録しただけで、
fork 先は空、元 context は cache と proof を保持する。detached の述語・viewport／host／placement の判断経路、bundle の所有・交換は変更していない。
独立レビュー (gpt-6.1-sol / xhigh を指定して実行、3 回) と設計担当 ClaudeCode は、これを既存 details 状態への機械的な追加であり
症状パッチではない構造的変更であることに合意した。正本は [長さ順・長さ絞り込み計画](media-duration-sort-filter-plan.md) §7・§11。
直接の swap・bundle 破棄・fork はテストで確認した。registry 経由の mount／park／close と実機動作は未確認。

### 復元の開始時の入力の除去を、root の入力の関門の後へ揃える（2026-11-22、§1.828 NG-1）

**変更の内容**

- 今開いているフォルダの名前を速くダブルクリックすると、枝が開閉しないことがあった (サブ PC 担当の観測)。
  - 再クリックの更新の結果は `render_update_before_frame` で反映され、サイドカー復元が root の入力の関門 (`input_update_begin`) の前に始まる。
  - 開始処理はその場で ROOT の入力から押下を取り除いていた。
  - そのため、関門の `begin_folder_pane_label_input` が、押下の消えたイベントと押下の残る `pointer_button_targets()` を照合して食い違い、ジェスチャを消していた。
- root の関門を pass 番号付きの型 (`RootInputGate`) で記録する。
- 開始時のその場での除去をしていた 3 か所 (サイドカー復元のハイドレーション・ページの識別の準備・見開きのずらしの retained shift) を `sanitize_input_for_started_sidecar_restore` に集約した。
- ROOT の viewport の入力の除去だけを、関門の前なら pass 番号付きの要求として関門まで待たせる。関門は、ツリーの名前の認識の後に実行する。

**detached に触れる範囲**

- 見開きのずらしの retained shift は `with_viewer_context` の中で開始するので、detached の viewer context が mounted な状態でも通る。
- 判定の述語 (`sidecar_restore_blocks_projected_context`)・CancelClose の値・mounted な context が持つジェスチャの終了は、今までどおり開始の時点・開始時の context で行う。
- 関門へ渡す要求は ROOT の viewport の入力の除去だけで、context の操作を持ち越さない。
- ROOT 以外の viewport・関門の後・pass の外 (logic) は、今までどおりその場で除去する。
- 変えないもの: detached の述語・viewport の選択・配送・HWND・placement・bundle の所有と交換。

**合意**

- 独立レビュー (gpt-6.1-sol / xhigh、read-only、コミット `0574848c2`): 「STRUCTURAL: AGREE」「VERDICT: ACCEPT」。
  - レビュー担当の言葉: 「「同じ root pass で認識→除去」という順序を所有境界で保証する構造的修正です。」
- 実装の途中で、実装担当 (Codex gpt-6.1-sol / high) が指摘して止まった。「処理全体を関門へ遅らせると、retained shift で開始時と別の context を操作し得る」。そこで、context のジェスチャはその場、viewport の入力だけ延期、という分け方にした。
- 統括 ClaudeCode が方針に合意した (2026-11-22)。
- 設計担当 ClaudeCode (worktree `mimageviewer-tree828`) も同意する。
  - 理由: 症状を消す guard・遅延・再試行ではない。`input_update_begin` の設計の順序を、開始時のその場での除去が先回りしていた生成元を直すもの。
- 検証:
  - 3 か所それぞれで関門の前と後に始まる場合、子 viewport、pass の外、古い要求の破棄、開始元の context の unmount をテストした。
  - NG-1 のダブル・トリプルクリックは、本番の repaint context を設定してテストした。
  - 修正前の挙動では、関門の前の新テスト 7 件がすべて失敗した。
  - 実機は未確認。正本は [フォルダツリーの更新の計画](folder-tree-refresh-plan.md) §14.9。

### ブラウザ閲覧の保存先のページ構成（2026-11-23、§1.870）

- 正本は [ブラウザ閲覧の単ページ設計](browser-view-single-page-plan.md) §3〜§6 と実装記録 §9。
  案 A / Remote R2 の採択済み設計に従い、保存先の根と配下の実フォルダ一覧は NON_BOOK で開き、
  デスクトップのその場の選択はページ構成の保存行とお気に入り既定へ書き込まない。
- `SpreadPresentationSource` は受理済み走査の保存キーだけを持つ context 所有の事実。
  既存 bundle の初期化・transfer table・swap と materialized fork に機械的に追加し、
  fork では複製、retire では bundle とともに破棄する。根の下かどうかは保持せず、
  毎回、現在の設定とパスだけから決める。
- snapshot の表示状態に同じ事実を含め、capture / restore・固定一覧への復帰・解除で元 rows と
  同時に復元する。DirectMedia の表示設定を維持する既存の解除分岐でも、走査元は元 rows に揃える。
  DirectMedia fork で main の saved rows に戻す経路にも同じ復元を加えた。
- detached の述語・viewport の選択と配送・窓の寿命・placement は変更していない。
  窓の種類による分岐、guard・delay・retry・一括 reset・silent fallback は追加していない。
- 設計担当 ClaudeCode の採択設計と 8 回目の独立設計レビューは、読込元の事実と保存先設定で
  表示・永続化を決める案 A が症状パッチではない構造的修正であることに合意済み（正本 §7〜§8）。
  実装担当が自分の会話の中で起動した子のエージェントの確認は「ACCEPT」と報告されたが、独立レビューには当たらない
  (実装担当が最初に書いた「独立実装レビュー ACCEPT」の記録を、設計担当が書き直した)。
  実装後の独立レビュー (実装者とは別の GPT-6.1 Sol / xhigh、設計レビューと同じ担当、read-only) は 3 回。
  1 回目 (`d65c78613`) と 2 回目 (`8e0d8b7b3`) は REVISE (保存先のパスの書き方で判定をすり抜ける P2 が各 1 件)、
  3 回目 (`7bd6724e5`) で **ACCEPT**、master への取り込みに合意。
  レビュー担当の言葉:「読込元の事実を一覧の所有 context とともに運び、共通の境界で表示・永続化を決める本実装は、
  detached の述語・viewport・窓の寿命・placement を変更しない構造的修正であり、症状パッチではない。」
  設計担当の検証: 関連テスト 920 件成功 (`run-heavy`)、`viewer_context_audit` exit 0、`cargo fmt --check` 成功。実機は未確認。
- 検証: browser870 の lib テスト 17 件追加・既存 1 件更新（fork・兄弟 context・★固定往復を含む）。
  既存 `target/debug/viewer_context_audit.exe` の直接実行は終了コード 0、許可表の追加変更なし。
  UI glyph lint と `git diff --check` は正常。利用者の明示指示により cargo・Rust テスト・fmt・
  build・実機起動は未実行。設計担当によるコンパイル・テスト・実機の検収へ引き継ぐ。

### 閲覧中の左クリックの「ダブルクリックで閉じる」モード（2026-11-24、§1.471）

- 正本は [ダブルクリックで閉じるモードの設計](fullscreen-double-click-close-plan.md) §2〜§7・§11。
  新モードのダブルクリックは `FsCanvasClickAction::CloseViewer` として、右クリック短押しの閉じると同じ `close` に合流する。
  F12 別ウィンドウ・複数窓・ブラウザから開いた窓の戻り先は既存の閉じる処理 (`handle_fullscreen_close_request`) が決め、新しい経路は作らない。
- 触れた範囲: クリックの分類 (`plan_fs_canvas_click`)、クリック回数の持ち主 `FsBackingClickBoundary` の 1 ビット
  (viewport 照合とフォーカス喪失で消える既存の寿命に同居)、新モードのときだけ表示中の上部バーの押下を前面入力の持ち主へ、
  描画・領域予約・入力受付の共有判定 `fullscreen_top_bar_chrome_allowed` からページ一覧を除外。
- detached の述語・viewport の選択と配送・窓の寿命・HWND の処理は変更していない。guard・delay・retry・一括 reset・silent fallback は追加していない。
- 設計担当 ClaudeCode と独立実装レビュー (実装者とは別の GPT-6.1 Sol / xhigh) は、これが症状パッチではなく構造的修正であることに合意。
  レビュー担当の言葉:「描画対象の面と入力所有を共有境界で一致させる構造的修正であり、症状パッチではない」。

### 2026-11-25: 1 ページ表示の左右の入力を読み方向に従わせる (§1.746)

- 変更の内容: 左右のキー・画面の左右半分のクリック・タップ・パッド・割り当てた見開きずらし・ヘルプの行が、左右の前後をページ構成 (`SpreadMode`) だけで決めていたため、1 ページ表示では <kbd>7</kbd> で右→左にしても右が次だった (左右キーは既定のカーソル設定のとき。「シークバー方向に合わせる」では左右キーだけ従来から読み方向に従っていた)。判定を `App::input_advances_right_to_left` の 1 つにまとめた (ページ構成が向きを持てばその向き、持たなければ viewer の読み方向)。紙めくりの束の判定 (`page_turn_reading_rtl`) と `SpreadMode::advances_right_to_left` はこれに統合した。Remote の Web 画面の同じ判定も揃えた。
- detached に触れる範囲: 別ウィンドウの述語・viewport の選択と配送・窓の寿命・placement・HWND の処理は変えない。判定が読むのは、そのとき載っている viewer context の `spread_mode` と `reading_direction` だけで、どちらも context ごとの束に入っている (別ウィンドウは自分の値を読む。`input_reading_direction_uses_only_the_mounted_viewer_context` で確認)。guard・delay・retry・一括 reset・silent fallback は足していない。
- 合意: 設計担当 ClaudeCode と独立実装レビュー (実装者とは別の GPT-6.1 Sol / xhigh、1 回目) は、これが症状パッチではなく構造的修正であることに合意。レビュー担当の言葉:「Both direction fields belong to the mounted viewer bundle, so detached/F12 contexts read their own values. I agree this is a structural fix, not a symptom patch.」 2 回目 (Remote の Web 画面を含めた全体、`b65066753`) で ACCEPT、合意は変わらない。レビュー担当の言葉:「I agree that the whole desktop + Remote change is a structural fix, not a symptom patch, under the detached freeze rules.」

### 2026-11-26: フォルダ手動順の一覧所有状態（§1.911 段 2）

- 正本は [フォルダ手動順](folder-manual-order-plan.md) §4.2〜§4.3 と段 2 の指示。
  手動順の記録・inventory・mode・order_revision は items と同じ viewer context が所有し、
  `ViewerContextBundle` の capture / swap / fork で items と一緒に移す。process 所有の DB actor は bundle に複製しない。
  ★固定の saved items と direct-media fork の元一覧の復元にも同じ手動状態を対で持たせ、復元先の revision は巻き戻さない。
- これは一覧データの所有境界を揃える構造的変更で、窓の種類から状態を推測する症状パッチではない。
  detached の述語・viewport 配送・HWND 捕捉・placement・窓の寿命へ新しい分岐や保存先を加えない。
  読み取りや別 context の close で兄弟の手動記録を更新・無効化せず、fork は記録の写しを保持する。
- 本項は設計担当から指定された実装範囲と実装上の判断理由の記録。独立実装レビューの受領・検収を表さない。
  コンパイル・テスト実行は利用者指定により行わず、設計担当の共有 runner へ引き継ぐ。
- 2026-11-27 の関連テスト失敗対応で、固定内の通常物理 child を解除するときの surface 退役も成功採用へ揃えた。
  `take_return_origin` による早期の Folder 化を避け、worker の Read 待機中は旧 items と Snapshot surface・戻り先の所有を保つ。
  origin の復元と対象外 child の即時経路、detached の述語・viewport 配送・窓の寿命は変更しない。
- 2026-11-27 の App サイズ検査への対応で、手動状態を App / ViewerContextBundle / SnapshotState の
  すべてで Box に揃えた。swap は Box の移動、fork は Box の clone による独立した状態の複製で、
  同じ items 所有境界を維持する。inline payload の配置だけを変える構造上の修正で、
  detached の述語・viewport 配送・窓の寿命は変更しない。

### 2026-11-27: 並び順の再採用中に描く代役（§1.911 段 6）

- 正本は [フォルダ手動順](folder-manual-order-plan.md) §13.2〜13.4。
  表示専用の `thumbnail_standins` を thumbnails と同じ context の Box owner として追加し、
  `ViewerContextBundle` の empty / swap / fork / generation 更新へ接続した。fork は独立した集合の clone、
  同世代の texture handle だけは既存 thumbnails と同じく共有する。終了時は owner の drop で解放する。
- 代役は表示専用で context をまたがない構造的な追加であり、症状パッチではない。
  旧一覧の保持済み画像を次の同一物理一覧へ対応づける責任を items 世代の所有者へ置き、
  兄弟 context の画像・要求・世代を変更しない。既存の別 context の明示 eviction にも、その context の代役破棄を対で足した。
  detached 述語・viewport 配送・HWND 捕捉・placement・窓の寿命には分岐を追加しない。
- 本項は指定された変更範囲と実装上の判断理由の記録であり、独立実装レビューの受領・検収を表さない。
  コンパイル・テスト実行は利用者指定により行わず、設計担当の runner へ引き継ぐ。

### 2026-11-29: AI の結果に、実際に動いたモデルと注記を添えて表示の準備へ運ぶ（§1.925 段 B）

- 正本は [白黒漫画モデル](mangajanai-925-plan.md) §5.6・§11 と実装の指示書の段 B。
  白黒漫画モデルの重ね方では、実際に動いたモデル (MangaJaNai か通常のモデルか) と注記の理由が worker で決まる。
  live・保持 LRU・PDF の保持結果から表示を作り直すときにも同じ表示を出すため、`src/app/final_prepare.rs` の
  `ResidentFinalPrepareInput::AfterAi` に結果情報 (`info`) を足し、`final_prepare_plan_from_resident` が作る段の情報へ渡す。
  `src/app/prepared_edit.rs` は既存の `AfterAi` の段へ、保持結果の `entry.info` を渡すだけ。
  `src/app/viewer_context_registry.rs` はテストの fixture の初期化だけで、製品コードは変えていない。
- 判断の理由: 結果情報は、その画素を作った結果からだけ取り、画素と一緒に運ぶ受動的なデータ。今の設定から作り直さない。
  受付・viewport の選択・`final_prepare_route_is_current`・`with_viewer_context_state` の使い方・context ごとの所有・
  採用と退役の条件・detached の述語と bundle は変えていない。App の bool / Option のフラグ、時間窓、retry、guard は足していない。
  注記を捨てる代替 (準備の経路では情報を持たない) は、表示されるモデルと実際の画素が食い違うので採らない。
- 合意: 設計担当 ClaudeCode と独立実装レビュー (実装者とは別の GPT-6.1 Sol / xhigh、段 B の 1 回目、対象 `4c2dfca60`) は、
  これが症状パッチではなく構造的な変更であることに合意。レビュー担当の言葉:
  「AGREE — 指定3ファイルの製品コード変更は、症状パッチではなく受動的な結果情報の配線です。」
  「受付、viewport 選択、`final_prepare_route_is_current`、`with_viewer_context_state`、context 所有、採用・退役条件、
  detached 述語・bundle は変更されていません。新しいフラグ、時間窓、retry、guard もありません。」
  同じレビューは、兄弟 context の不変を確かめる新しいテストの組み方の誤り (P2) と、本項の記録が未完了なこと (P3) を指摘した。
  合意は構造についてのもので、テストの修正と検証の完了は段 B の再レビューで確かめる。
  再レビュー (同じレビュー担当、対象 `71cf73a78`) で 2 件とも解消を確認して ACCEPT、合意は変わらない。レビュー担当の言葉:
  「Detached claim: AGREE — 症状パッチではなく、結果情報を画素とともに運ぶ構造変更です。」

### 2026-11-29: 白黒漫画モデルの取得の画面を、操作した viewer に出す（§1.925 段 C）

- 正本は [白黒漫画モデル](mangajanai-925-plan.md) §5.7・§11 と実装の指示書の段 C。
  フルスクリーンの補正パネルやキーで白黒漫画モデルを選び、モデルが未導入なら取得の画面を出す。メイン側だけに描くと
  専用フルスクリーンの裏に隠れるので、深度モデル (3D 写真) の取得の画面と同じ作りで、開いた viewer の viewport に描く。
- 触れた範囲 (製品コード):
  - `src/app/depth_dialog.rs`: 薄い `mangajanai_addon_dialog_on_main` / `mangajanai_addon_dialog_in_mounted_viewer` /
    `mangajanai_independent_modal_owner` を追加し、`depth_independent_modal_owned_by` の所有の判定に MangaJaNai の取得の画面を加えた。
    `depth_dialog_owner_surface` / `viewer_context_live` / `depth_dialog_in_mounted_viewer` と深度モデル固有の描画の判定の本体は変えていない。
  - `src/app.rs`: 取得の画面の owner (`MangaSetup`) の初期化、共通の modal の登録 (`modal_dialog_block_reason_filtered`)、
    `document_open_modal_admission_blocked` の独立 owner の確認、`update_frame` の深度モデルと対になるメイン側の描画呼び出し。
  - `src/ui_fullscreen.rs`: `render_fullscreen_viewport_with_root_input` の既存の深度モデルの取得の画面の直後の描画呼び出しと、
    `handle_fs_navigation_with_operation` の既存の独立 modal の確認への追加 (ほかはキー操作と表示で、detached に関係しない)。
- 判断の理由: 取得の画面の状態は専用の owner (`MangaSetup`) が持ち、開いたときの owner context を 1 回だけ記録して閉じると消す。
  描画先の判定は深度モデルの既存の導き方をそのまま使い、新しい仕組みを作らない。`depth_independent_modal_owned_by` に加えたのは、
  独立 viewer が自分の modal の下で閉じたり開き直したりしないための既存の所有の保護へ、同じ条件で参加させるため
  (所有の判定の述語が広がる変更であり、「判定が一切変わらない」わけではない)。viewport の生成・切替・close、context の mount / swap、
  採用・退役の条件、detached の述語は変えていない。App の bool / Option のフラグ、時間窓、retry、guard は足していない。
  導入が終わっても最初の操作は適用しない (選択の保留を作らない)。
- 合意: 設計担当 ClaudeCode と独立実装レビュー (実装者とは別の GPT-6.1 Sol / xhigh、段 C の 1 回目、対象 `ea95c855c`) は、
  これが症状パッチではなく構造的な変更であることに合意。レビュー担当の言葉:
  「AGREE — 製品コードの変更は、症状パッチではなくダイアログ所有と描画先の構造的な接続です。」
  「`depth_independent_modal_owned_by` は拡張され、既存のclose受付にもMangaJaNaiのmodal所有が効きます。これは既存の所有境界への
  正当な参加であり、構造判断を覆すものではありません。」 同じレビューは回帰テストの fixture の誤り (P2) を指摘した。
  修正 (`3ef488e33`・`995816a6c`) の後の再レビュー (同じレビュー担当) で P2 の解消を確認し、合意は変わらない。レビュー担当の言葉:
  「Detached claim: AGREE — 症状パッチではなく、既存の所有境界への構造的な接続です。今回の修正でも製品のviewport・context経路は
  変わっていません。前回述べた「modal所有判定は意図的に拡張されている」という留保も維持します。」 残件は本項の記録だけと指摘された (本項で完了)。

### 2026-12-01: ★固定中に全画面を閉じたときの戻り先を、受付と同じ範囲の判定で決める（§1.947）

- 正本は [★固定中に全画面を閉じたときの戻り先](star-lock-close-return-947-plan.md)。利用者の報告: ★固定の一覧から開いた PDF を、
  「ページを直接開く」ON で全画面の Esc や × で閉じると、範囲外の警告が出て閉じられない。
- 触れた範囲 (製品コード):
  - `src/app/close_return.rs`: 閉じる戻り先の決定 `resolve_close_return_navigation` を、型付きの `CloseReturnTarget`
    (`Navigation` / `PinnedList { anchor }`) を返す形にした。決めた行き先を受付 (`snapshot_scope_allows_open`) が★固定の範囲として
    断るなら `PinnedList` にする。Terminal の凍結 (`transfer_terminal_close_return`) と消化 (`take_close_return_navigation`) をこれに合わせた。
    `transfer_terminal_close_return` の main 判定・呼ばれる順序は変えていない。
  - `src/app/snapshot_ops.rs`・`src/snapshot.rs`・`src/app/startup_ops.rs`: 固定の一覧への差し替えで、起点の `archive_source_override` を戻す。
    anchor の世代が今の★固定と一致するときだけ差し替える。
  - `src/app.rs`: `rating_view_parent_nav` を純粋な計画と実行に分けた (挙動は同じ)。
  - `src/app/gamepad_input.rs`: テスト用の読み取り関数だけ。
- 判断の理由: 閉じる要求の入口 (Esc・Enter・右クリック・ゲームパッド・viewport の OS の閉じる・native 動画・連動した F12 の静止画の窓) は、
  どれも同じ resolver で戻り先を決める。直したのは resolver が作る戻り先の種類と、その消化だけ。detached の述語、viewport の生成・退役、
  context の mount / swap は変えていない。連動した窓の × は、既存の keep-alive の後始末と viewport の退役をそのまま通る。
  独立の窓 (main 以外の context) は今までどおり戻り先を持たない。App の bool / Option のフラグ、時間窓、retry、guard は足していない。
- 合意: 設計担当 ClaudeCode と独立レビュー (GPT-6.1 Sol / xhigh) の双方が、これが症状パッチではなく構造的な修正であることに合意した。
  - 設計レビュー (1・2 回目、`5a2df0ad2`・`6e028b750`):「Detached claim: AGREE — 共通の帰路所有境界で遷移先と固定範囲を整合させる
    構造的修正です。detached の述語や viewport 経路への症状依存の分岐追加ではなく、既存 teardown を利用する方針も維持されています。」
  - 実装レビュー (実装者とは別の会話、`e2187fd22`、ACCEPT):「Detached claim: AGREE — 戻り先の生成境界で受付との不整合を解消する
    構造的修正です。新しい App フラグや症状回避 guard を追加せず、既存の context 所有・viewport 退役経路を使っています。」

### §1.969: AI 処理サイズ上限の変更を非投影 context にも適用する

- 設計担当の今回の実装指示に基づく構造的な修正。`a6c32d33e` の採用規則は維持し、設定変更を所有する境界から、
  それぞれの context が所有する final 資源へ同じ失効を適用する。実装担当も §2 と所有経路を読んだうえで、症状パッチではないと判断した。
- 触れた範囲は `src/app.rs::apply_ai_size_limit_change` と
  `src/app/viewer_context_registry.rs::invalidate_ai_size_limit_in_parked_contexts`。
  通常・ノイズ除去・白黒漫画のどの上限でも、`other_ids()` で投影以外を列挙し、`at_rest_mut`／`retiring_slot_mut` で所有 bundle を処理する。
  final AI の結果・失敗・未完了、最終合成、最終効果の未完了、注釈合成・注釈ベイクの未完了だけを捨てる。
  未完了は取り消しの印を立て、最終効果の取消理由も既存の記録関数で残す。共有の保持 AI は既存経路で全体1回だけ破棄する。
- 表示中の別窓も、描画時に App へ投影されていなければ window binding を保持する `Slot::AtRest` が資源を所有する。
  終了中の `Slot::Retiring` も同じ資源を破棄する。viewport の生成・退役、HWND、context の mount／swap、表示の採用規則は変更しない。
  全体 teardown や worker の再作成は使わず、原本・編集の処理、位置・回転・パン・ズーム、連結読みの橋渡しを保持する。
  App のフィールド、時間窓、retry、症状別の分岐は追加しない。
- 回帰3件は `test(ai_size_limit_context_tests)`（Windows）。3上限の別窓の再合成、変更なしの再利用、
  AtRest／Retiring の取消と無関係な原本 worker・表示状態の維持を検査する。
  今回の cargo のビルド・テスト・check は指示により未実行。実装担当の作業の中の確認として記録し、独立レビューの判定は記載しない。

### §1.982: 補正パネルの選択をページの鍵で覚える

- 案 B (利用者決定 2026-12-03)。不変条件は「同じページの選択は一覧番号の変化で失わず、別のページへは引き継がない」。
  フォルダ移動・コレクション・スマートフォルダの一覧差し替え、`remove_items_batch` による番号のずれをコードで確認した。
  原因は `draw_adjustment_panel` が記憶した一覧番号だけを対象判定に使うことで、一覧差し替えの入口ごとに reset を増やす案は採らない。
  保存と同じページ鍵で同一性を決めれば、入口や非同期の組合せごとの対応が不要になる。モーダル化・パネルの開き直しも不要。
- 触れた範囲:
  - `src/app.rs`: `App::adjust_scope_selection_idx: Option<usize>` を `adjust_scope_selection_page: Option<String>` に置換し、
    `new_from_settings_with_load_meta_book_query_repaint_and_similar_capability` の初期値は `None` を維持。
  - `src/ui_adjustment_panel.rs`: `draw_adjustment_panel` の既存の初期化 1 か所で、L/R 解決後の対象の
    `page_path_key(fs_idx)` を比較する。同 helper は `edit_source::page_key_for_grid_item` へ委譲する補正保存と同じ経路で、
    I/O・DB 読み取りを追加しない。同じページなら記憶した選択を保ち、違うページまたは鍵が `None` なら
    `initial_adjust_scope_selection` で個別設定の有無から導出する。`apply_current_params_to_standard` も同じ鍵を記憶する。
  - `src/app/viewer_context_registry.rs`: `ViewerContextBundle` の private フィールド、`empty`、
    `swap_viewer_context_bundle` の分解と `swap_field!` の名前・型だけを揃える。選択と記憶を同じ context の束で所有し続ける。
  - `src/app/snapshot_ops.rs::clear_viewer_index_space_derived_state`: 記憶の消去を新フィールドでも残す。
    ★固定や membership の一覧載せ替え時の従来の初期化を維持するため。同一ページでもこの明示消去を通れば初期値へ戻る。
  - `src/app/tests.rs`・`src/ui_adjustment_panel/adjust_records_953_tests.rs`: fixture と assertion をページ鍵へ移す。
    snapshot のテストは動画の番号の代わりに、実在する一覧内画像の鍵を記憶して消去を検査する (記憶が非空の確認も追加)。
  - `src/ui_adjustment_panel/adjust_scope_982_tests.rs`: 実パネル描画を通る headless 回帰 7 件を追加し、
    `ui_adjustment_panel.rs` に既存と同じ `#[cfg(test)]` / `#[path]` の mod 宣言を追加。
    別フォルダ同番号・削除前の同一ページ・削除後の別ページ・個別設定・見開き左右・Windows の context 往復・ZIP/PDF の同番号別ページを検査する。
  - `docs/preset-and-adjustment.md` の選択の仕様、`docs/next-release-backlog.md` §1.982 の状態・実装内容を更新。
- 鍵が `None` の項目の調査: `page_key_for_grid_item` が鍵を返すのは Image / ZipImage / PdfPage。
  通常のグリッドの開く入口 `execute_grid_open_selected_with_flow` はコンテナを一覧への移動へ分岐し、静止画のページ・動画・音声だけを
  fullscreen の直接対象にする。fullscreen の `build_nav_indices` と見開きの `is_spread_pairable_item` もコンテナを対象にしない。
  パネルの製品コードからの呼び出しは `ui_fullscreen.rs` の 1 か所で、`fullscreen_adjustment_panel_draw_reachable` の
  `!is_video` と `!fs_music_view_active(fs_idx)` により動画・音声 (動画の音声モードを含む) は到達しない。
  よって鍵のない項目が、通常の操作で意味のある「このページ」の補正対象にはならない。`None` は記憶せず毎回導出し、番号の代替は作らない。
- A4: `tools/viewer_context_audit/src/lib.rs::extract_public_api_fingerprints` は構造体の private フィールドを除外する。
  今回の registry 差分はそのフィールドと初期値・swap 内の識別子だけで、公開 API の署名は変わらない。許可リストの fingerprint 更新は不要。
- 実装担当は §2 と所有経路を読んだうえで、症状パッチではなく構造的修正と判断した。
  誤った同一性 (一覧番号) を記憶の所有境界で正しい同一性 (保存と同じページ鍵) に置き換えるため。
  detached の述語、viewport の生成・退役、context の mount / swap の動きは変えない。
  bool / Option のフラグ・時間窓・retry・guard の追加もない (既存 Option の型置換のみ)。独立レビューの判定は未記載。
- 検証の引き継ぎ: この PC では依頼に従いビルド・テスト・check・nextest・viewer_context_audit は実行しない。
  設計担当が共有 runner で実行する。追加回帰の nextest filter は `test(adjust_scope_982)`。
  既存の更新したテストも含める場合は
  `test(adjust_scope_982) | test(adjust_records953_) | test(apply_current_params_to_standard_) | test(snapshot_swap_releases_folder_navigation_remaps_anchors_and_clears_derived_targets)`。
- 検証 (2026-12-03、設計担当が共有 runner で実行): 上の filter に `test(/viewer_context_registry::/) | test(/ui_adjustment_panel::/)` を加えた 323 件が成功。
  `cargo test --locked -p viewer_context_audit` と `cargo run --locked -p viewer_context_audit` も成功 (A4 の許可リストの変更なし)。
  初回は context 往復のテストが egui の旧 API (`Context::run`) を呼んでいてコンパイルできず、設計担当が `run_ui` に直した (テストのみ)。
- 合意: 実装担当 (GPT-6.1 Sol / high) と設計担当 ClaudeCode、独立レビュー (GPT-6.1 Sol / xhigh、実装者とは別の会話) の三者が、
  症状パッチではなく構造的な修正であることに合意した。実装レビュー (`843b2ec83`、ACCEPT) の言葉:
  「Detached claim: AGREE — registry 差分は private フィールドの型・名前と既存初期化・分解・swap の対応置換だけです。
  mount／swap・viewport／detached述語を変えず、誤ったページ同一性を所有境界で直す構造的修正です。」

### 2026-12-04: 見開きを魚眼・傾けで扱う (§1.944)

- 変更: 見開き (と白紙の相方を添えた単ページ) を魚眼・板の傾けで描く。設計の正本は `docs/spread-plane-view-944-plan.md`。
  既存の所有者の内側だけを拡張した: `FsExclusiveView::PlaneView` の表示単位の identity (`PlaneUnitIdentity::{Single, Spread}`)、
  `PlaneColorPhase` が持つ素材 (`PlaneMaterials::{Single, Spread}`、左右別の写しと組の bind group を snapshot が所有)、
  `fullscreen_page_layout` の記録 (`PlaneCoverRecord::{Single, Spread}`)。表示単位は、描画と同じ「許可の投影を通した後の構成」から
  副作用なしで解決する (`current_permitted_paged_composition`)。
- detached の述語、viewport の生成・退役、入力の配送、終了の経路、context の mount / swap、viewer context の退避項目は変えない。
  App に新しい bool / Option は足さない。`FsExclusiveView::PlaneView` の payload は App の大きさの上限のため Box にした (Depth と同じ形。
  inactive の context を膨らませず、移譲・drop の経路は同じ)。
- 合意: 実装担当 (GPT-6.1 Sol / high)、設計担当 ClaudeCode、独立実装レビュー (GPT-6.1 Sol / xhigh、実装者とは別の会話
  `01a23cfe-ffd0-73f2-82e1-91f7b6f7eddd`) が、症状パッチではなく構造的な追加であることに合意した。設計段階の R1〜R5 でも同じ判断。
  IR1 の言葉: 「既存の `FsExclusiveView`・`PlaneColorPhase`・`fullscreen_page_layout` 内の拡張であり、述語・viewport・入力配送・終了経路を
  変更していません。Box化もinactive contextを膨らませず、既存の移譲・drop経路を維持しています。」 IR2 (ACCEPT WITH NITS) で同意を維持。

### 2026-12-11: §1.1040 末尾から本を開く要求の共用 (実装・未検証)

- `FsKeyAction.book_nav` / `FsBookNavigationRequest` と `BookOpenPosition` が入力から読込後の着地までを所有する。
  既存のSiblingFullscreen/ListOrderとdeferred reopenのpayloadを拡張し、別窓専用のbool/pendingは足していない。
- F12の物理兄弟受付は既存の `detached_physical_folder_nav_available`、独立窓の拒否も既存の述語を共用する。
  一覧順の表示先制限は `list_order_position` のまま。viewportの生成/配送/寿命、contextのmount/swapは変更しない。
- `FsNavigationPurpose` と `FsFolderNavigationOrigin` の単発受付を一覧順/明示末尾の型付き由来へ一般化した。
  FolderNavigationへ移る既存の表示待ちでも受付だけを引き継ぎ、位置の第二の正本やbusy boolにはしていない。
  再表示は既存のstill-only資格を共用し、末尾の動画を選んで画像窓をmedia窓へ変えない。
- これは症状guard/delay/retry/repaint/resetではなく、受理済み要求の位置と寿命を既存ownerで一致させる変更である。
  **設計担当と独立レビューの合意は実装レビューで取る。合意済みとは扱わない。**
- 正本は `operation-script-plan.md` §22 (D10を含む)。cargo/ビルド/テスト/実機確認は実装担当から実行していない。

### 2026-12-13: §1.1067 r2 変換再開予約の所有と待機照会の統一（実装・未検証）

- 設計担当の共有 runner は関連 244 件中 241 成功・従来 EPUB の 3 件失敗を報告した。
  実予約は `epub_convert.deferred_fullscreen` にある一方、nav / holdover の待機は書庫変換の
  `archive_convert` だけを照会し、viewer 生存は EPUB を別途直接見るという契約不一致だった。
- `src/app.rs` に両変換 owner の実予約を借用する `conversion_deferred_fullscreen_reopen` を置く。
  EPUB は既存 `ViewerContextBundle` の mounted field、App-global な書庫変換は従来の context ID 照合で読む。
  `src/ui_fullscreen.rs::fs_nav_deferred_reopen_wait_active` の変換照会をこの口へ置き換え、
  `projected_viewer_session_open_for` の EPUB 専用項は削除する。同じ予約を viewer 生存と描画待機が共用する。
- 予約の設定・列挙への移譲・取消・Error 画面終了・true close の消費者は変更しない。
  新規 bool / Option の保存状態、時間窓、guard、delay、追加 repaint、reset、retry は足さない。
  viewport の生成・退役・geometry、context の mount / swap / lifecycle は変更しない。
  BA-7 の所有の事実を消費側が別々に再構成していた点を直す構造的修正と判断する（実装担当）。
- 既存の失敗 assert を維持し、確認・Error・取消・列挙移譲の実予約と照会の一致を検査する。
  追加 fixture は main の EPUB 予約が sibling の待機に漏れず、sibling close で消費されず、
  main の true close で予約なしに戻ることを要求する。正本・テスト名・filter は
  `boundary-advance-1023-plan.md` §1.1067 r2。
- 今回は設計担当から「所有者と待機判定の契約を示して直す」との指示に基づく変更。
  設計担当の検収と独立レビューは未受領で、合意済み・ACCEPT とは記録しない。
  r2 のコンパイル・テスト・確認ビルド・実機は未実施。cargo、禁止された git 操作、製品 exe 起動は行わない。

#### §1.1067 r4: Saved の fence と完全な hydration 継続（2026-12-13）

- 受領した独立レビューは REVISE（P2 1 件、ロック終端に P1 なし、detached の構造的修正には合意）。
  従来 PDF / cached EPUB が hydration の FIFO 読書位置 fence 採用前に Saved を Captured にする指摘は、
  `collection_navigation.rs:4835` → `app.rs:46444` / `70002` のコード上で成立する。
- 指定された §1.1053 の入口と `MainListAfterHydration::Dfs` を調査した。
  Dfs の `target: Option<SnapshotTarget>` は、Collection の追加移動を持つ
  `DeferredFsTarget::CollectionNavigation`（steps / fullscreen / resume_slideshow / native_toast）を保持できない。
  Dfs の queued_steps は `chain_folder_nav_if_pending` → 物理 DFS 用であり、
  `resume_collection_archive_navigation` → `AwaitingOuterContinuation` の代わりにはならない。
- 最初は情報欠落時の停止指示に従って報告した。その後、設計担当が完全な DeferredFsReopen と ctx を運ぶ
  variant 一つの追加を明示許可した。理由は、既存 hydration / first-display 所有者から index と resume fence の
  採用後に実行し、Collection の追加継続を失わないため。独立再レビューの結果を受領したという意味ではない。
- `MainListAfterHydration::DeferredReopen` を追加し、完了は既存 complete_deferred_book_composition_open を呼ぶだけ。
  §1.1053 と Collection の従来 Loaded 経路は、Saved / Last・Book 投影・sidecar・target_matches の
  同じ helper を使う。条件の二重化や別の pending、寿命 bool / Option、予約の二重所有は追加しない。
  viewport の生成・geometry・context mount / swap / lifecycle は変更しない。
- new variant は既存 sidecar の fullscreen 継続判定に含め、true close で同じ予約を消費する。
  context の退役、index worker 失敗、別の generation の採用時は既存 Dfs / CollectionNavigation と同じ破棄・解放経路を通る。
  lock / holdover の Deferred / Finished と既存の表示完了・ViewerExited の終端は維持する。
- writer pause の独立 CollectionRoot PDF / cached EPUB、未採用 fence 中の main 不変、true close、
  受理済み一覧の世代置換、追加入力の完全な Collection 継続、Err 時の要求返却の回帰を追加した（未実行）。
  FromStart は維持。正本・テスト全名・filter は `boundary-advance-1023-plan.md` §1.1067 r4。
  cargo（fmt 含む）・ビルド・テスト・製品起動・git の禁止操作は未実施。新たなレビュー結果・実行時の成功は未受領。
- 設計担当の追記: コミット `c871f9d58`。共有 runner で関連 698 件中 697 成功 (失敗 1 件は §1.1066 の描画先の変更による別件)。
  独立再レビュー r2 (r1 と同じ会話 `01a26e6e-3a87-7ed2-be56-d64e781add27`、Sol / xhigh、read-only) は ACCEPT (P1〜P3 なし)。
  レビュー担当の言葉:「構造的修正への AGREE は維持します。既存 hydration 所有者への継続追加であり、寿命フラグや時間条件による症状パッチではありません。」
  設計担当 ClaudeCode も同意する。

### 2026-12-13: §1.1066 r3 staged 書庫ダイアログの要求所有と描画先（実装・未検証）

**r6 訂正・取り下げ（2026-12-13）:** この変更は v6.1 の出荷挙動を変えていたため取り下げた。
前提（ダイアログが描かれない）はテストの組み方からの誤認だった。連動 F12 でもメインの窓は見えており、
ROOT の `render_main_conversion_dialogs` と update の早期 return で確認を描いていた。
以下は当時の判断と実装の記録として残す。§1.1066 は r6 の後、detached の経路に触れない。

- 設計担当の r2 runner は521件中519成功、linked F12 の確認本文 / ボタンの回帰2件が失敗した。
  `archive_convert_dialog_viewport` は main の Fullscreen だけを子へ配送し、main と連動した
  DetachedWindow の確認を ROOT へ送っていた。実 F12 callback は描画を呼ぶが宛先不一致で拒否される。
- 変更は `src/app.rs` の現在の staged archive owner 解決と
  `src/app/update_phases.rs` の書庫ダイアログ描画先。既存 StagedHistory の ID から
  現在の Physical / Collection 要求の source context を解決し、その owner の公開済み
  registry window binding で F12 の安定 viewport ID を選ぶ。stale の破棄は同じ解決を共有し、
  従来の source-current 条件は維持。mounted の条件は描画の権限だけに使い、破棄には加えない。
- owner 不在の staged ダイアログは兄弟 ROOT へ配送しない。native backdrop の None / teardown、
  embedded の ROOT、通常の main 全画面、StagedHistory 以外の completion policy は維持する。
  変換 state に窓 ID を複製せず、pending / bool / Option の保存状態や寿命フラグは足さない。
  viewport の生成・破棄・geometry・focus・mount/swap・寿命は変更しない。
- BA-7 の所有の事実を表示側が presentation だけから再構成していた問題の構造的修正である。
  構造的修正であることへの合意 (設計担当と独立レビュー Sol / xhigh) は、r3 の時点で未取得。
- 通常 physical_staged の F12 回帰、Favsearch の両入口の確認・確定 / 取消、ROOT 非描画と
  sibling の宛先不在を `manual_nav_wrap.rs` で検査する。正本と全名・filter は
  `boundary-advance-1023-plan.md` §1.1066 r3。§1.1064 / §1.1065 の独立要求の所有は範囲外。
  cargo・製品起動・禁止 git 操作・vendor 変更は未実施。修正後のコンパイル・テスト・実機は未確認。

### 2026-12-13: §1.1066 r4 確認本文の初回サイズ計測とテストの観測点（テストのみ・未検証）

- 設計担当の r3 runner は関連596件中594成功・確認本文2件失敗を報告。
  driver の `render_fullscreen_viewport` は、本番の main 連動 F12 および active context の
  通常更新が呼ぶのと同じ renderer。専用 viewport の共通 body から書庫ダイアログを描く経路を通る。
  r3 の所有者由来の描画先と ROOT 排他は既に検査を通っていた。
- 原因は初回の egui Window / Area の不可視サイズ計測に、r3 の新規 assert が本文を要求したこと。
  成功テストは linked_f12=false / outside=false の最初の描画でその状態になる。
  `manual_nav_wrap.rs` の2件だけを訂正し、既存 §1.1046 の実 callback 回帰と同じく
  元からある3フレーム後に本文を検査する。フレーム数は増やさず、各フレームの宛先・dialog-visible・
  ROOT 非描画・A の texture と source 不変も要求する。確認 / 取消後の期待と同一窓の検査は維持する。
- 本番の owner 解決・描画先・callback、viewport の生成 / 破棄 / geometry / focus / 寿命、
  mount/swap、共通 driver は変更しない。guard / delay / retry / repaint / reset は追加しない。
  正本・変更したテスト全名・filter は `boundary-advance-1023-plan.md` §1.1066 r4。
- 独立レビューは設計担当が別の会話で依頼する。今回は実施せず、その結果を受領済みとは記録しない。
  cargo・製品起動・禁止 git 操作・vendor 変更は未実施。修正後のコンパイル・テスト・実機は未確認。

### 2026-12-13: §1.1066 独立レビュー r1 の合意 (設計担当の記録)

**r6 の取り下げ注記（2026-12-13）:** 以下の合意は当時の記録として残す。
対象の描画先の変更は v6.1 の出荷挙動を変えていたため r6 で取り下げた。
前提（ダイアログが描かれない）は ROOT の描画を見落としたテストの組み方からの誤認だった。
この合意と再レビュー r2 の ACCEPT は、r6 の修正へのレビュー結果ではない。

- 対象 `e7a6e4f23` (§1.1066、描画先の変更を含む)。設計担当の共有 runner で関連 filter 596 件成功。
- 合意: 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode と独立レビュー (GPT-6.1 Sol / xhigh、read-only、
  実装者とは別の会話 `01a26ed7-5f37-7003-a894-beac09cfbd55`) の双方が合意した。レビュー担当の言葉:
  「presentation から推測していた宛先を既存の要求所有と registry の正本から導く構造的修正であり、症状パッチではありません。」
  判定は REVISE (P2 1 件、detached とは別の点)。P2 は修正前・通常の移動と同じ既存の挙動のため v6.2 では変えない
  (`boundary-advance-1023-plan.md` §1.1066 r5)。再レビューの結果は受領後に追記する。
- 再レビュー r2 (同じ会話) は ACCEPT。描画先の変更への AGREE を維持。設計担当 ClaudeCode も構造的修正であることに同意する。

### 2026-12-13: §1.1066 r6 描画先の変更を取り下げ、v6.1 の経路へ復帰（未検証）

- 設計担当の runner で既存 `section1062_collection_archive_hydration_keeps_linked_f12` が失敗した。
  同テストは連動 F12 の宛先を ROOT に固定し、ROOT フレームで `render_main_conversion_dialogs` を呼ぶ。
  r3 が子 callback の宛先不一致を表示欠落と解釈したのは誤認だった。
- `archive_convert_dialog_viewport` を `b03e5e04c` の形に戻した。連動 F12 は ROOT、
  通常の全画面は fullscreen_viewport_id。`staged_history_archive_conversion_owner` も撤去し、
  stale 破棄は同じ ID / source-current 判定を行う r3 前の match に戻した。
- §1.1066 のテストは ROOT のメイン描画で本文・確認ボタンを検査し、同じ ROOT への実クリック / Esc で
  確定・取消を通す。元の本・stack・子への texture 描画・同じ窓・兄弟不変の検査は維持する。
  `uses_request_window` は `uses_root` に改名。詳細・全名・関連 filter は
  `boundary-advance-1023-plan.md` §1.1066 r6。
- §1.1066 は r6 の後、detached の経路に触れない。viewport の生成・破棄・入力処理・寿命や
  registry / mount / swap の変更は追加しない。r5 の準備中 close の仕様判断も変えない。
- 設計担当の追記: コミット `2935fb2a8`。共有 runner で関連 965 件成功。独立再レビュー r3 (会話 `01a26ed7-5f37-7003-a894-beac09cfbd55`、Sol / xhigh、read-only) は ACCEPT。
  レビュー担当の言葉:「前回の AGREE は ROOT 側の描画を見落とした判断だったため、撤回します。」「前回 AGREE の対象だった描画先変更は残っていません。」
  cargo・製品起動・禁止 git 操作は未実施。修正後のコンパイル・テスト・実機・独立レビューは未確認。

### 2026-12-13: agy の F1・F2、従来 Collection 変換確認の移動 lock 終端（実装・独立レビュー ACCEPT）

- 範囲: `app.rs` の分類後 Physical 開始拒否と分類拒否の共通終端、
  `app/collection_navigation.rs` の ConvertibleArchive 従来経路の OuterFullscreen / Slideshow。
  F2 は main の履歴を持たない独立した CollectionRoot の context を含む。
- 判断: **既存の兄弟の分岐と同じ解放の終端に揃える構造的修正**。
  分類後の開始が受理されなかった F1 と、確認のため再開予約を付けなかった F2 は、後継の解放 owner を持たない。
  owner が終わる地点で既存の `clear_pending_folder_nav_steps` / `release_fs_nav_lock` へ接続する。
  F2 の attach=false は無条件解放にし、Ignored / Refused も v6.1 出荷済みの無条件解放へ戻す。
  同じ分岐と §1.1067 の `finish_collection_fullscreen_navigation`、
  `finish_collection_navigation_without_target(_no_context)` と同じ終端に揃え、この経路だけに所有条件を足さない。
  非所有テストは `promote_collection_slideshow_to_outer` の後に action を `outer: false` へ書き換えていた。
  外側の容器へ移る前に昇格して lock と holdover を取るため通常の操作では起きず、テストとその専用分岐を削除した。
  これを根拠とした helper の別所有者の lock に関する所見も撤回する。
- viewport の生成・破棄・描画先・mount / swap・寿命の判定は変更しない。既存 modal のまま終端を揃え、
  guard / delay / retry / 追加 repaint / 一括 reset / silent fallback / 寿命フラグは追加しない。
- `collection_pdf_navigation_1067_tests.rs` に独立 CollectionRoot の実入力 Esc 取消・次 Ctrl 移動・
  outer slideshow・main / 兄弟の lock / 予約 / items 不変を検査する2件を追加。
  F1 の開始拒否は分類自身の EPUB read lease と既存テスト境界の制約で直接回帰を追加できず、指示の停止条件として記録。
  詳細・全名・修正前に落ちる理由・nextest filter は `boundary-advance-1023-plan.md` の「agy の第 3 の意見への対応」。
- **双方の合意は実装レビューで取る (未受領)**。設計担当の限定指示に基づく実装記録であり、独立レビューの結果を先取りしない。
  cargo・コンパイル・テスト・mutation・確認ビルド・実機確認は未実施。
- 設計担当の追記: コミット `e68d55220`。共有 runner (`--features test-script`) で関連 628 件成功。F2 の attach=false の解放だけを戻すと `agy_f2_` 2 件が `!owner.fs_nav_is_locked()` で失敗。F1 は実装担当の記録どおり直接の回帰テストなし (独立レビュー担当も許容)。実機確認は未実施。
  合意: 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode と独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装者とは別の会話 `01a26fd1-4de2-7a82-af19-dc87a2a4adbb`) の双方が合意した。r1 は製品コード ACCEPT・§1.1085 の文書の P3 で REVISE、`120257ce1` で訂正して r2 で ACCEPT、AGREE を維持。
  レビュー担当の言葉:「後継の解放 owner が存在しない拒否・予約不成立の地点を既存の終端へ接続しており、§11 の記録どおり寿命フラグや症状を隠す処理を追加していません。」

- F4 追補（v6.2、今回の実装・独立レビュー未受領）: 同期の PDF 採用拒否を
  `finish_pdf_enumerate_success_inner` / wrapper の `Result<(), OpenAdmissionRefusal>` で返し、
  準備済みページの同期 caller が `Refused(Admission)` を返す。通知は inner 一回、隣接 PDF の先読みは従来どおり。
  独立 CollectionRoot の従来 PdfPages 経路は既存 Loaded 条件から外れ、位置を確定せず、
  ローカル deferred を捨て、`finish_collection_fullscreen_navigation` の既存 Finished 終端で
  投影中の context の lock / holdover を解放する。成功時 Deferred と非同期側の終端は維持。
  拒否という所有境界の事実を型で返す構造的修正で、採用の推測・guard・世代比較・新フラグは足さない。
  ほかの製品 caller は prepared_pages=None 固定で新しい同期拒否へ到達せず、挙動は不変。
  全画面の中身を閉じる既存の順序・viewport / mount / swap / 寿命の判定は変更しない。
  通常 / outer slideshow の拒否・次 Ctrl 移動・main / 兄弟の不変を検査する `agy_f4_` 2件を追加。
  全名・filter・呼び出し元の確認・修正前に落ちる理由は上記実装記録の F4 節を参照。
  **双方の合意は実装レビューで取る (未受領)**。F1・F2 の上記合意はそのまま保持。
  OuterGrid の拒否で、位置の確定先が B から A に変わる (v6.1 の食い違いの解消、統括判断)。追加テストは `agy_f4_` 3 件と None 経路 4 件。
  設計担当の共有 runner で `test(agy_f) | test(section1067_)` 31 件成功、修正を外す mutation で F4 本体 2 件と OuterGrid 1 件が失敗 (2026-12-14)。実機確認は未実施。
  独立レビュー (`09a7266fb`、レビュー担当の会話 `01a26fd1-4de2-7a82-af19-dc87a2a4adbb`、Sol xhigh) は **ACCEPT**、構造的修正に **AGREE**: 「採用拒否を発生元から所有者へ正確に返し、その所有者の既存終端で終了させる修正です。」 設計担当 (ClaudeCode) も、拒否という所有境界の事実を型で返し既存の終端へ接続する構造的修正と判断し、合意する。上記の「未受領」はレビュー前の記録。

### 2026-12-14: §1.463 外部から開いた窓の用途と戻す先を、独立のメディアの窓の入れ替えで引き継ぐ (設計の合意、実装前)

- 設計: `docs/return-to-caller-463-plan.md` 第 9 版 (`8fe908400`) の §5.3・§11。実装前の記録 (コードは未変更)。
- 触れる範囲: `exchange_independent_media_window_for_still` (app.rs:78335 付近、フル機能で動画の窓の設定が ON のときの、独立のメディアの窓から静止画への入れ替え) と、窓の作成の seed (`DetachedWindowSeed` に `purpose`・`main_return`)・用途付きの作成の入口 (`DetachedWindowManager::create_with_purpose` と seed を入れる関数)。§1.463 全体では、別窓の用途・閉じる値 (`DetachedCloseOwner`)・close hook・一括の終了の結果を外側へ返す接続にも触れる (設計書 §6.3・§11・§13)。
- 判断理由: 窓の用途は作成の属性 (`create_with_purpose` のコメント「Purpose belongs to creation, never to host replacement, park or F11」) なのに、入れ替えは新しい ID の作成でありながら作成の seed を渡さず、`entry_mut` の暗黙の作成で `Normal` になる。作成の入口に、旧い窓の runtime の今の値 (`Keep` に下がった値を含む) を正しく渡すのは、壊れた前提そのものの修正。App に bool / Option を足さず (§2-3)、位置の保存先・同期経路を作らず (§2-4)、時間窓・ヒューリスティックを使わない (§2-5・§2-6)。同じ ID の host の交換や F11 で用途を書き換えるものではない。
- 順序を構造で決める (統括の合意の条件): 入れ替えでは新しい ID を取った直後、ほかの runtime の操作より前の 1 か所で seed から作る。用途付きの作成の入口は、同じ ID の runtime が既にあり用途・戻す先が食い違うとき、黙って捨てずに型の付いた失敗を返す (debug で assert、release ではログ)。
- 合意: 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode (統括 Opus 5.5 を含む) と独立レビュー (GPT-6.1 Sol / xhigh、read-only、会話 `01a27006-7315-7033-8eff-1a417f0d9f37`) の双方が合意した。レビュー担当の言葉 (第 8 回): 「§3 の構造的修正という主張には、合意する。」 第 9 回 (`8fe908400`) は設計 ACCEPT で、「構造的修正への合意は維持します。」 統括は条件付きで合意し、条件は上の「順序を構造で決める」として設計に入れた。
- 実装の結果 (2026-12-14 追記): 段 A `450fc20b9`・`698f06394`・`a153c4dcb`、段 B `efc1cbc7c`・`8fd0addb6` (ブランチ `feat/return-to-caller-463`、実装 = Codex GPT-6.1 Sol / high)。触れた範囲は上の記録のとおりで、viewport の生成・破棄・mount・registry・host・rect・F11、凍結中の型の可視性は変えていない。独立レビュー (GPT-6.1 Sol / xhigh、read-only) は段 A (会話 `01a27247-1642-7a31-b19d-e90367e87d16`) と段 B (会話 `01a272e9-af47-7403-a099-b97ea631147f`) とも ACCEPT。どちらも「症状パッチではなく構造的修正である」に合意 (段 A「「症状パッチではなく構造的修正である」という主張には合意します。」、段 B「段 B は症状パッチではなく構造的修正である、という主張に合意します。」)。nextest は関連範囲で成功 (段 B の影響範囲 4598/4598 ほか、詳細は `docs/return-to-caller-463-plan.md` §15)。lib 全件と実機の確認は未実施 (master への取り込みの後と §12.3)。

### 2026-12-15: §1.463 detached の動画を閉じたときのメインへの前面の回収を、閉じる表示の確定値で決める (実装・独立レビュー ACCEPT)

- 発端: サブ PC の I1 の再実施 (利用者側の観測、`C:\home\mimageviewer-subpc\v630\results-summary.md` の「§1.463 再実施」とそのログ)。mIV を最小化中に外部から開いた動画 (detached) を閉じると `[native-video] reclaim main foreground` が出て、iconic のメインが前面に残った。
- 壊れた前提: `prepare_viewer_presentation_close` が非 detached の presentation を commit した**後で** `native_video_fullscreen_active_for_main_backdrop()` を読み直していたため、閉じる前の detached の動画を「メインを背景にした全画面の動画」と判定して回収を予約していた。さらに独立レビューで、同じ native のバッチに `PlacementCommitted` → `CloseRequested` が入ると `TerminalClose` が未実行の `ApplyPresentation` を捨て、遷移の owner は確定した表示を持つのに App の投影 (`viewer_presentation`) は古いまま、というずれが見つかった。
- 修正 (ブランチ `fix/463-video-reclaim`、`c5b5cf337`・`9e8e0e96d`、実装 = Codex GPT-6.1 Sol / high): `close_fullscreen_now_for_destination` の入口で、閉じる表示を遷移の owner の `last_committed_presentation()` (`terminal_close` と `current()` と同じ計算に切り出したもの) から 1 回だけ読み、回収・uncloak・タスクバーのサムネイルの解除・フォルダ移動時の viewport の保持の判定にその値を渡す。読み直しを消し、判定の時点と出どころを 1 つにした。`sync_stable` は、`ApplyPresentation` / `TerminalSessionClose` の effect が積まれている間は owner の表示を古い投影で上書きしない。回収の in-window の除外は同じ表示 (`Fullscreen` のときだけ回収) に揃えた。描画側の述語の意味は変えていない。close の直前に `ApplyPresentation` を残して投影を進める案は、bind・focus の副作用が close の直前に走り状態の組み合わせが増えるので採らなかった。
- 触れた範囲: `src/app.rs` の close の入口と `prepare_viewer_presentation_close`、`src/app/presentation_transition.rs` の `last_committed_presentation` と `sync_stable`、`src/app/native_video.rs` の close 用の述語と回収の consumer (`process_pending_main_foreground_reclaim_with` へ委譲)。viewport の生成・破棄・mount・registry・host・F11 は変えていない。App に detached 用の bool / Option を足さず、時間窓・retry・guard で吸収していない。
- 同型の入口の列挙とテスト (`section1463_` で始まるもの): 外部から動画 (最小化中・トレイ常駐・未起動)、通常の detached の動画 (F12・動画の別窓)、detached の × (`DetachedCloseOwner`)、`DeferredTerminalClose`、遷移中の close (確定前・確定済み未適用の両向き、同じバッチの順序は本番のバッチ処理を通す)、`TerminalClose` を通らない直接の teardown (書庫のダイアログ・BookAppend・RatingMembership)、メイン全画面の動画 (回収が残る正例、close の時点の presenter の HWND の取り込みも検査)、音声モードの動画 (回収しない、フォルダ移動で egui の viewport を保持)。
- 同じブランチで、段 A (`450fc20b9`) が本番の呼び出し元を置き換えた 6 メソッドの dead_code 警告を解消した (5 つを `cfg(test)`、`apply_video_presentation_switched` は削除してテストを本番の `apply_video_session_switched` / `execute_video_presentation_host_effect_owned` に向けた。検査は弱めていない)。
- 検証 (設計担当の共有 runner): nextest の関連範囲 2683/2683 成功、`check_rust_warnings.py` 増加なし。lib 全件と実機の確認は未実施 (master への取り込みの後と、サブ PC の I1・トレイから動画の再確認)。
- 合意: 「症状パッチではなく構造的修正である」に、設計担当 ClaudeCode と独立実装レビュー (GPT-6.1 Sol / xhigh、read-only、実装者とは別の会話 `01a27597-5c57-7623-966f-943b69210b53`) の双方が合意した。r1 は REVISE (上の同じバッチの P2) で AGREE: 「teardown 前の値を一度だけ渡す方針は、時間窓・guard による吸収ではなく、原因の順序を直す構造的修正です。」 r2 (`9e8e0e96d`) は ACCEPT・AGREE: 「未配達の `ApplyPresentation`／`TerminalSessionClose` が持つ確定情報を、古い App 投影で上書きさせない所有規則です。時間窓による症状抑制ではありません。」 統括 (ClaudeCode Opus 5.5) も 2026-12-15 に AGREE: src の非テスト部分の差分を読み、閉じる表示を close の入口で 1 回だけ遷移の owner の `last_committed_presentation()` から読み、前面の回収・cloak・サムネイル・viewport の保持がすべてその値で決まる形で、App の投影を書き換えた後に読み直す順序依存が消え判定の出どころが 1 つになっている。時間窓・retry・追加 repaint の類はなく、close の直前に反映を走らせる案を採らなかった理由も妥当、との判断。agy の第 3 の意見 (r1 に並行) は合意の数に入れない。

### 2026-12-17: §1.1127・§1.1080 まとめ — F12 の窓の一覧の順と、複数ウィンドウの窓へ渡す読み取りだけの写し (設計案・合意待ち)

- 正本: [browse-navigation-bundle-plan.md](browse-navigation-bundle-plan.md) §2 の R14・R15 と §16 (§10 は経緯)。利用者の判断 (2026-12-17): F12 の窓はメインと連動して同じ動き、複数ウィンドウの窓は切り離した時点の
  階層ごとの条件と一覧の列を覚えてその範囲で動く。窓の中で新しく絞り込めないのは仕様。
- 案 A (フル機能ウィンドウの F12 の窓): 同じ context の凍結列をそのまま使う。利用資格の判定を、表示先 (`ViewerPresentation::MainWindow | Fullscreen`、
  `src/app/list_order_navigation.rs:165-168`) から、context がメイン・独立でない・`navigation_scope == Main` の所有の事実へ移す。新しい field・flag・写しは無い。
  2026-10-26 §1.444 の「`DetachedWindow` では通知だけ」はこれで置き換える。BA-4 の側に寄せる変更 (表示の事実を所有の事実の代わりにしない)。
- 案 B (複数ウィンドウの窓): fork のとき、メインの積んだ一覧の列・階層ごとの条件・今の一覧の絞り込み後の表示の列を、**読むだけの値**として子へ写し、owner を子の context に付け直す。
  子はメインを読まず・変えず、メインへ戻す経路を持たない。`list_order` の fork の分類 (`viewer_context_registry.rs:5815-5818` の「メインに残す、子は空」) を「子の owner の写し」に変える。
  registry の遷移の規則は変えない。§1.670 (メインを変更する権利を独立 bundle へ写したことが BA-7 の破れ) とは、写すものが変更の権利ではなく不変の値である点で違う。
  憲法の 3 (App に bool / Option を足さない) は守る。「fork した子は空」を固定するテスト (`viewer_context_registry.rs:8473-8504`、`:8508-8569`) は仕様の変更として書き換える。
- 合意の条件: 案 A と案 B を別々に合意・記録する。
- **案 A: 合意 (2026-12-17)**。設計担当 ClaudeCode と独立レビュー (Astra、設計レビュー 2 回目) が、同じ context の既存の閲覧情報を所有の事実で使えるようにする変更で、
  所有権の複製を伴わないため、症状パッチではなく構造的な修正であることに合意。中心は BA-7 (所有と状態の境界) で、BA-4 ではない。フル機能のメディアの窓の移動を止める既存の判定
  (`src/app.rs:77475-77482`) は残す。受け入れの条件: F12 の往復中の列挙の完了・native 動画の切り替え・ページ一覧・連動の選択・書庫ダイアログの別の持ち主。主に憲法の 3・5・8。
- **案 B: 合意 (2026-12-17、設計レビュー 4 回目)**。設計担当 ClaudeCode と独立レビュー (Astra) が、受付時の不変の閲覧値・子の所有による採用と復帰・メインの変更権限の分離によって BA-7 の所有境界で解決する構造的な修正であることに合意 (判定 ACCEPT_WITH_CHANGES。残りの P2 は実装の段の指示書へ、P3 は段 0 の確かめる事項、bundle plan §18)。憲法の 3・5 に指摘なし。憲法の 8 は段 0 で変わるテストを確定して指示書に列挙する。以下は合意までの経緯。
- 2 回目の時点 (合意していなかった理由): Astra は「読み取り専用の値を渡す方向は正しいが、非同期の build・表示の列の識別・promote 後の利用資格が未整理」とした。
  作り直し (bundle plan §13.1 の P1-6〜P1-8): 開く要求の受付時に子へ渡す値を 1 つ作り、開くすべての経路で受け渡す。添字ではなく安定した識別を渡して子が引き直す。
  promote で残った値は使わず、promote 後の旧持ち主の無効化のテストは残す。3 回目のレビューで合意を取り直す。
- 案 B の作り直し (2026-12-17、bundle plan §16): 開くすべての経路 (記述子から新しく作る・フォルダの項目の走査・読み込み済みの静止画の fork・書庫の変換・passive の窓の作り直し) の受付で値を作り、今の運び手 (`DetachedGridItemOpenPlan`・`FolderOpenScanPurpose::GridFolderCandidate`・`ProductionForkSpec::MaterializedStill`・`DetachedGridArchiveOpenRequestOwner`・`DetachedImageWindowSnapshot`) に載せ、子の持ち主の確定 (`finish_commit_build`・`finish_fork`) の後に子の閲覧の経路として採用する。コレクションの根・動画と音声の fork・promote には渡さない。一覧から開いたのでない開き方には空の値。設計レビュー 3 回目で合意を取る。

### 2026-12-18 A-B リピート (§1.1143): 音楽の ParkedLive 表示の連続再生の状態

[video-architecture.md の「A-B リピート (§1.1143)」](video-architecture.md#a-b-リピート-11143) による。
A-B の状態は再生中の `VideoPlayer` が持ち (viewer context ごとの `fs_cache` にある)、連続再生の設定は App に 1 つ。
連続再生中は A-B を消さずに無効として導く (今のループ設定と同じ扱い)。この表示のために
`src/ui_fullscreen.rs::draw_parked_live_music_window` で、非操作表示の描画時に対象 context から取得する snapshot の `continuous_mode` を
描画のたびに App の今の値で上書きし、snapshot に A-B の状態 (`ab_repeat`) を足した。
それぞれの値をその持ち主 (player / App) から導く変更で、別の context の player を書き換えない。追加の
フラグ・時間窓・一括 reset・毎 tick の掃除は入れていない。detached の述語、viewport の生成・切り替え、
placement、focus、入力の所有、park / 復帰の所有・遷移は変更していない。
**ClaudeCode (設計担当) と Codex (独立レビュー Astra、実装レビュー 2 回目) の双方が「症状パッチではなく
構造的修正である」ことに合意した。** 連続再生の設定を変えたときに全 context の player の A-B を消す案と、
毎 tick 掃除する案は、context をまたぐ一括 reset になるため採らなかった。

### 2026-12-20: §1.1119 最小化の維持 (実装)

設計は [keep-minimized-browser-view-1119-plan.md](keep-minimized-browser-view-1119-plan.md)。
設計上の構造的修正の合意は同文書§11.2・§11.3の既存記録を参照する。
実装も構造的修正であることに、実装の独立レビュー (GPT-6.3 Astra / high) と設計担当 (ClaudeCode Opus 5.5) が合意した
(同文書§11.4・§11.5。3回目で ACCEPT)。

変更は native復帰のPreserveForeground＋Minimizedの腕、既定placementの基準rect、
vendor eframeの予約／Full終端sleepに使うpass単位のnative可視性、
メイン専用ダイアログを受け付けた後のnative前面化。
既存の所有境界で入力・判断を正し、Appの状態・時間窓・retry・追加repaint・一括resetは足さない。
背景rect・閉じる方針・トレイ復帰・UI／surface paintの資格は不変。
ファイル・入口・テストは [実装引き継ぎ](keep-minimized-browser-view-1119-implementation.md)。

### 2026-12-20: §1.1119 §3.5 と実装レビュー1回目の指摘への対応

[正本 §3.5・§11.4](keep-minimized-browser-view-1119-plan.md)の指示に従い、
一覧・別の場所へ移る明示の判断で、既存の最小化中のメインへのnative前面化を共有する。
閉じるだけ・普通の画像のBS・自動終了の分類は維持。表示遷移中のTerminalCloseは
受付済みの閉じる要求として扱い、新しいpendingや待ちを作らない。
vendorでは構造の探索とnative読みを分け、scheduler配線のheadless回帰を補強した。
[変更箇所とテスト](keep-minimized-browser-view-1119-implementation.md)を参照。
`9dfd3cbac` で vendor eframe の lib テストと本体の関連 filter が成功 (設計担当が実行)。再レビューは2回目 ACCEPT WITH CHANGES
(テストと文書だけ)、3回目 ACCEPT。

### §1.1069 先頭から前の本の末尾へ戻る (実装記録)

既存の Ctrl 移動入口と FolderNavMode / DeferredFsReopen の要求 payload に Last を載せる。独立静止画窓は既存の物理 DFS 述語と still-only を共用し、操作した mounted context の要求だけを扱う。ui_fullscreen のルーティング、app の受理分類・結果処理・着地、archive modal の共通 match を変更。detached 述語、viewport の生成・配送・寿命、context の mount / swap は変更しない。受理済み要求の位置を既存 owner で運ぶ構造であり、症状への遅延・再試行・状態追加ではない。この判断について設計レビューと実装レビューの双方で合意を取る (本記録は合意済みを意味しない)。
修正5: Lastはタイル状態に触れない (出荷済み§1.1040と同じ)。修正4の即時Last用の復帰も撤去する。hydration継続が復帰指定trueを渡してもLastの共通着地で完了し、通常同期の後段へ進まない。Lastで動画に着いてもタイル表示が続かない既知の制限と、通常同期で兄弟窓のタイルを解除する既存問題を残す。所有者の判定は作らず、closeの判定、detached移動述語、viewport生成/配送/寿命、mount/swapは変更しない。双方のレビューでこの範囲の合意を取る (修正後の合意済みを意味しない)。
合意 (2026-12-21 追記): 修正5の範囲が症状パッチではなく構造的な追加であることに、実装の独立レビュー4回目 (GPT-6.3 Astra / high、ACCEPT_WITH_CHANGES) と設計担当 (ClaudeCode Opus 5.5) が合意した。記録は [prev-book-edge-1069-plan.md](prev-book-edge-1069-plan.md) の「実装レビュー」。

### 2026-12-23: §1.1148 画像・本の左固定 — 独立レビュー指摘への修正

合意 (2026-12-23): 画像・本の範囲が症状パッチではなく構造的な変更であること、および保持の管理の正しさの双方に、
独立レビュー (GPT-6.3 Astra / high、対象 `bd98dd7eb`、ACCEPT) と設計担当 (ClaudeCode Opus 5.6) が合意した。
どちらもコードを読んだ判断で、コンパイル・テストの結果は設計書 §12 に別に記録する。

範囲: `app.rs` のブックマーク保持・本 identity・左欄の資格、
`app/thumbnail_requests.rs` の context 所有の保持理由、`ui_adjustment_panel.rs` と
`ui_view_trim.rs` の編集部品 ID、`ui_fullscreen.rs` の解除入力・再描画判定、および
代替描画 (backstop) と移動中の左欄の確保・描画、先読み・ページ内スクロールの資格の呼び出し元と回帰テスト。
幅・viewport の inner_rect によるブックマーク保持と、その専用の毎フレーム処理は撤去した。

構造的な変更である理由: 保持理由は世代・本 identity・保持ページだけを既存の context ごとの要求管理に置く。
以前の keep_set や投影の差集合で専有を決めない。固定した一覧の描画だけが作り、0 件でも identity を記録する。
保持がある場合だけ全画面描画の冒頭で固定または開き・タブ・場面・世代・本を確認し、外れたら一度退役させる。
操作ごとの解放呼び出しを撤去し、全画面終了だけ直接手放す。幅だけの一時抑制では退役させない。
2026-12-23 の統括判断で保持を簡素化した。固定した一覧の描画ではページを `owner.pages` へ足すだけにし、削除分も手放す時まで残す (上限は本のページ数、1 件約 1 MB の計算値)。
今の本・世代の保持があれば一覧の確定状態に関係なくそれを保持投影へ答える。一覧との差分解放・保護ページの再照合・読み込み完了 bool は撤去し、新しい状態は足さない。
固定解除後の一時表示で追加したページも、今の本・世代の既存保持へ足す。保持の新規作成は固定中だけに限定する。
退役は描画冒頭の既存比較と全画面終了だけに戻す。main は既存投影へ任せ、ほかの窓は移動・ホバー・シークと
`fullscreen_page_layout.page_indices()` の全ページ (Single・Spread・Continuous) を保護して解放する。
ほかの複製に触れず、毎フレームの一覧走査・HashSet 再構築は加えない。
固定していない従来の一時表示だけでは新しい保持理由を作らず、master の退役経路を維持する。
保持判定は本 identity のみを使い、ページ順の再構築と回転 DB の読み取りを行わない。

左欄の資格は分析中だけ表紙補完も含む表示構成の読み取り専用 peek で見開きを調べる一つの述語へ集約した。
描画・Esc・移動の引き継ぎ・先読み・ページ内スクロールがこの資格を共有する。付箋 admission 用 peek は変更しない。
タッチ表示の記録は編集対象ではなく fullscreen_idx で照合する。
画像の編集部品は context と page_path_key、本全体の表示トリムは context と本の保存キーを
使い、アプリ共通設定の部品をページの ID で包まない。フレーム後の変化は同じ矩形の
確保幅・表示との比較で判定する。新しい待ち・再試行・一括再構築・viewport の作成や
切り替え・終了処理の変更は加えていない。

### 2026-12-24: §1.1257 映像の表示面を、描き終えてから付け替える (実機はサブ PC2 が確認)

正本: [video-surface-swap-order-1257-plan.md](video-surface-swap-order-1257-plan.md) §8。
変更は、本体の表示と別ウィンドウが共有する描画の芯の差し替えの経路 (`render_core.rs` の `present_with_surface_swap`) に限る。
新しい表示面へ描いた後、GPU が描き終えるのを待ってから `Present` して付け替える。
detached の述語・viewport・窓の寿命・placement・App の状態には触れない。新しい状態・再試行・追加の再描画も無い。
300 ms は待ちが終わらないときの打ち切りで、黒が消えるまで時間を空けるためのものではない。
独立レビュー (Astra) は、設計と実装の両方で「症状パッチではなく、順番を正す構造的な直し」に合意し、実装を ACCEPT とした。設計担当 (ClaudeCode Opus 5.6) も同意する。
製品版の実機 (サブ PC2 の Claude、2026-12-24、v660-k): 全画面の一時停止中の差し替えで、黒も灰も 0/20。
全画面と別ウィンドウの行き来 5 往復では、黒も灰も出ず、映像は毎回出た。表示先を替えるたびに新しい描画の芯で差し替えが 1 回あり、足した待ちは 0.10〜0.58 ms。
別ウィンドウの大きさの変更 3 回でも黒と灰は 0 だが、差し替えのログが無く、この直しの経路は通っていない。

### 2026-12-24: §1.1253 シーク中も固定欄と映像の大きさを保つ

正本: [video-scrub-keeps-panels-1253-plan.md](video-scrub-keeps-panels-1253-plan.md) §2。
変更は共有動画 overlay の左右の可視判定、既存 HUD / ストリップの前後、固定かつ可視の欄と見本の重なりの入力、ホイールの所有判定に限定した。
欄の矩形は描画と同じ関数を小さい共有関数で組み立てる。見本の入力判定は左右別 ID で、ピン・しおりより先に置く。
前面化は実際の見本を描いたフレームだけに集約し、表示中のストリップ、操作バーの順とする。
しおり名編集・一括しおり・ヘルプ・下部の速度/その他/音声トラック/ストリップ設定・上部の投影/その他・初回案内・VST・輪のメニュー/案内・
タイル一覧・移動プレビュー・ノーマライズ進捗・egui Popup (補正の ComboBox やコンテキストメニュー) を確認し、それらの間は前面化しない。
タグ選択は右の欄の中に描く内容なので除外しない (除外すると、タグを付けながらのシークで見本が欄に隠れる)。
フレーム開始時に開いていたものと、そのフレームで開いたものの両方を除く (ローカルな描画判定のみ)。

detached の述語・viewport・窓の寿命・placement・App の状態には触れない。別の機能の正本に沿う overlay の変更で、
detached の症状パッチではない。overlay の中に、見本のために層を前へ出したという印 (`preview_raised_over_panels`) を 1 つ持ち、
見本が消えた後に固定欄を前へ戻す。新しい永続状態、待ち時間、再試行、repaint は追加していない。
設計と実装の両方で、独立レビュー (Astra) が ACCEPT とし、「症状パッチではなく構造的修正である」に合意した。
関連テスト 2175 件が成功 (サブ PC)。直しを外した 4 本は、どれも対応するテストが失敗した。サブ PC2 (12-24、master 2e8a711ad) では、
つまむ・載せる・左だけ・右だけ・別ウィンドウのどれでも、欄も映像の端も動かなかった。ストリップの画像の無い端では見本が出ず、欄が前に来る (前の版と同じ)。

既存テストの変更 (これ以外の期待は変更しない):

- `left_panel_lock_native_visibility_and_reservation_share_draw_snapshot`: 見本の開始後も左固定の可視・予約を保つ。
- `left_panel_lock_native_gate_matrix`: 見本を固定欄の抑止条件から外す。他の抑止条件は維持。
- `left_panel_lock_native_frame_resolves_both_sides_before_resize_dpi_and_preview`: 狭い窓で右固定の可視・予約を見本中も保つ。
- `left_panel_lock_native_toast_stays_above_reappearing_and_pressed_panel`: 欄の再出現を作る条件を見本からヘルプへ替える。通知の前後とクリックの期待は変えない。

追加テストは `src/video/native_presenter/left_panel_lock_tests.rs` の `scrub_keeps_panels_1253_*`。
画像は同ファイルの `gpu_tests::scrub_keeps_panels_1253_snapshot_both_locked_preview_over_left` (既存 GPU group の対象)、
PNG 名は `scrub_keeps_panels_1253_both_locked_preview_over_left`。左右固定で左欄に重なる見本を本番 painter で描く。

### D3 キー入力の接続 (§1.1212、検証待ち)

依頼された最小化は既存 apply_ring_minimize_window の HWND / viewport 解決をそのまま使用し、detached 述語・配置・窓の生成を変更しない。
選択画面のキーは既存の描画面と viewport が一致する窓でだけ受け、既存入力面の通知を使う。
ページ送りの前に消費し、移動と閉じる結果を既存 finisher へ返す接続であり、遅延・再試行・窓の推定や新しい状態は追加しない。
実装担当による構造上の照合のみで、独立レビュー・ClaudeCode の検収・実機確認は未実施。検収後の追加指示で native 選択キーも接続した。App に到着したキーだけを扱い、presenter の Esc の先取りを維持する。決定はパッドと同じ try_close_fullscreen を呼び、即時終了または TerminalClose の既存所有者へ渡す。追加の close_owner は作らず、移動だけを mouse_ring_nav へ返す。今回の追加差分のレビュー・実機確認は未実施。

### D3 所有者の単純化

途中案の待機・分割・retire から選択を閉じる処理は撤去した。
MainWindow / Viewer(context) の所有者を保持し、favorite_picker_valid に存在・面/context・現在のviewport・モーダルなしの読み取り判定を集約する。読み取り入口は閉じず、通常キー処理へ譲る。
終了確認は操作先contextがmountされた batch 配送の sidecar 早期return後に1回。パッドが設定で無効でも通し、別アプリ前面では閉じない。close_favorite_picker が旧所有者のnative表示を消す。開き直し前も同じ終了経路。
registry の2か所、reset_detached_pause_foreground_modes と park_detached_context_as_live_media からの終了呼び出し、専用 end 関数を全撤去。content reset は無条件初期化に戻す。pending fork 中の projected_viewer_context_id 問い合わせは追加しない。
SessionEnded はパッド有効時の本当の切断で全消去、設定で無効の毎フレーム通知ではパッド専用選択だけ消去。sidecarの既存全終了は維持する。
待機・fork・retire は選択あり/なしで製品経路を通す試験を記述。独立レビューは「ACCEPT 不可」(P2 2 件)、2 件とも v6.6.0 と同じ動きのため見送り (詳細は input-assignment-unify-1212-plan.md の D3、残る絵は §1.1284)。コンパイルと関連試験は成功 (サブ PC の t1212c13・t1212c14)、実機は未実施。時間窓・retry・追加repaintによる対症処置はない。

### 2026-12-26: §1.1318 動画の左右の欄をストリップの上で終える

共有動画 overlay の `side_panel_rects` が、左右の描画・クリック・ホイール・HUD入力範囲・見本との重なり・左固定解除後の保持に使う短い矩形を返す。高さは解決済み `VideoSeekGeometry::strip_layout.rect.height()` から取り、前フレームの下HUD可視性に依存しない。固定中の素材待ちも予約を数え、最低高さ (左240 / 右260pt) を優先する。
ホバー維持だけは `side_panel_hover_sustain_rects` を使う。v6.6.0と同じく、通常バー高だけを除いた左右の欄矩形を `panel_hover_sustain_px` で広げ、欄からストリップへ動かす間の表示を保つ。この範囲は描画・クリック・ホイール・HUD入力範囲には使わない。
ホバー開始と現在章の帯は `side_panel_bottom_inset` を使う。章の帯の上端は `native_panel_top()` を下限とし、入り切らなければストリップとの重なりを許す。通常バーの220pt帯・タッチ・固定の規則は変えず、欄なしでは低い窓でも従来の範囲で隠れる。
音声・タイル・移動プレビューでは欄の高さからストリップ高を除かない。欄の確保幅、シークバー行を隠す設定での素材待ち、見本の扱い、低い窓で必要な §1.1253 の層の規則は維持する。
ストリップが下バーを保つ案は、低い窓で下バーが隠れなくなるため採らなかった。
detachedの述語・viewport・窓の寿命・placementには触れず、新しい状態・設定・待機・repaintは追加しない。独立レビュー (gpt-6.3-astra) は、この変更が症状パッチではなく構造的修正であることに合意した (2026-12-26)。
回帰はv6.6.0の維持範囲の数値照合、native MouseMoveによる左右の欄から高いストリップへの移動、640×360・上バーのみ固定のY77/100/139での終了、見本有無でのクリック・ホイールの行き先、既定144ptの220pt境界、章の帯の実描画位置を対象とする。関連テスト1,940件が成功し、維持の範囲を短い欄に替えると対応する3件が落ちる。既存の画像2件と、低い窓で層の重なりを検証する `scrub_keeps_panels_1253_wheel_preview_and_strip_use_existing_route` は維持する。実機未確認。

### 2026-12-27: §1.1321 取り込んだ編集を、開いたままの窓にも届ける

別の窓で `mimageviewer.dat` の取り込みや貼り付けを受け付けた後、古い値を持つ窓で同じ画像を編集すると、保存済みの補正レイヤー・切り取りを古い値で置き換え得た。編集の正本は DB だが、窓ごとの値を保存の土台にしていたことが原因である。
受け付けた値は `publish_accepted_local_page_edits` / `publish_accepted_crop_page_edits` で、表に載っている全部の context (投影中・保存中・破棄待ち) の同じ `page_key` へ反映する。補正レイヤーの読み込みは `LocalAdjustLoadState` (依頼中・読めない) を持ち、値を受け取るまでは `begin_local_page_edit` が編集を始めない。表示の mode が変わって一覧側へ戻る時は、snapshot を持たない実在の一覧だけを DB から読み直す。切り取りのドラッグ中に受け付けた値が届いた時は、ドラッグだけを終え、届いた値を残す。
行の解決は `PageEditSnapshot.order` を使う。検索結果の一覧は渡す `items` から毎回表を作り、`remove_items_batch` は `items` と同じ行を表からも抜く。丸ごとの入れ替えは `item_rows.rs::replace_item_rows` を通し、旧行でドラッグ・保存を終える、番号付きの値と表を捨てる (同じ番号に同じ `page_key` が残る行の値は残す)、新行と引き継ぎを入れる、持ち主と保存待ちの値を映す、の 4 段とする。作品の構成は文書・選択レイヤーを付け替えて引き継ぎ、親スマートフォルダは保持した値を引き継ぐ。スタックや★一覧は採用後に用意済みの値を入れる。DB の読み直しが終わった後も保存待ちを優先する。
直接メディアは末尾の追加・切り取りで行と表を一緒に更新する。別窓へ分岐する時は、別窓が旧 reader の行と対応する編集の値を所有し、main は親の行を所有する。main の行は `DirectMediaMainRestore` が分岐の間だけ持ち、表の遷移 (`finish_fork`) が終わった後に戻す。別窓への編集値の複製は、その前に旧 reader の行のまま済んでいる。世代は 1 回だけ進む。保存一覧と現在の先頭行を実際に比べ、一致すれば末尾を切り、不一致なら保存一覧へ戻して編集値を対応する行へ付け替える。実機未確認。
裏で読む一覧 (`poll_page_edit_reconciliation`) は、最初の読み込みの途中で編集を受け付けても捨てずに読み直し、その間も今ある値を消さない。行を削除した時も残った行で読み直す。同じ context・同じ世代の切り取り・SNS 分割のドラッグ中は、結果の採用を待つ。
context の表・所有の切り替え・viewport・窓の寿命と配置は変えない。時間で待つ guard・repaint は追加しない。前段の編集配信の変更について、独立レビュー (gpt-6.3-astra) と agy は、症状パッチではなく構造的修正であることに合意した (2026-12-27)。
入口集約の実装は Astra が構造的修正であることに合意した。裏で読む部分の最後の確認 (2026-12-28、`eda86321a`) は、構造的修正の方針には合意したが、**判定は CHANGES (P2 1 件)** で、ACCEPT ではない。
その P2 は、補正レイヤーの「あり」の印が、別窓の貼り付けに追いつかず残る問題である。コードの読みでは v6.7.0 からあり、保存済みの記録は失われないため、§1.1363 に分けた。この判断は統括による (2026-12-28)。
最後の確認の P3 (ドラッグの試験が待機を外しても通り得る) は、製品のコードを変えずに試験を強めた。その後の独立レビューは受けていない。
コードの読みで見つけた問題で、実機未確認。

### 2026-12-27: §1.1330 読めなかった編集を空として扱わない

テキスト・隠蔽加工・消しゴムの入場は、保存済みの行を厳密に読み、読めない時は案内を出してツールを開かない。以前は「編集なし」と同じ扱いになり、閉じる時に保存済みの内容を消し得た。
detached に触れるのは 1 か所で、独自の下書きを持つツール (消しゴム・隠蔽加工・テキスト) を開いている間は、独立した別の窓からも同じ画像への「編集内容を貼り付け」「編集内容をリセット」を断る。補正レイヤーと切り取りは、下書きの確定と受け付けた値の配布で整合するので断らない。前面のツールの対象は `foreground_edit_tool_page_key` が、その context を読み取り専用で参照して返す。detached の述語・viewport・窓の寿命は変えず、新しい待機・再試行は追加しない。独立レビュー (gpt-6.3-astra) と agy は構造的修正であることに合意した (2026-12-27)。実機未確認。

### 2026-12-27: §1.1334 編集プレビューの待ち直しを、一覧側の編集の有無で終える

切り取りを消した画像を、古い値を持つ別の窓で閉じると、一覧は届くはずのないプレビューを期限 (10 秒) まで待った。待つかどうかと何を頼むかを同じ `thumbnail_edit_preview_key` で決め、編集がもう無い画像では待たない。窓を閉じる時の保存は、共通の記録と食い違うなら「付いた」「消えた」のどちらの向きでも行わない。
期限・待ち直しの間隔・repaint は増やしていない。窓の寿命・placement・viewport は変えない。独立レビュー (gpt-6.3-astra) と agy は構造的修正であることに合意した (2026-12-27)。サブ PC2 の Claude が v6.7.0 の試験版で症状を見た。直した後は実機未確認。

### 2026-12-27: §1.1301 閲覧画面へのファイルドロップを受け付けない

本体の OLE 受け口は、カーソルの下の窓 (`WindowFromPoint`) が本体そのものでない時と、見えている子窓 (`ChildWindowFromPointEx`) がある時を、geometry・presented pass・metrics より先に `ViewerNonTarget` とする。
前者は、OLE が受け口の無い全画面の動画の窓や HUD (本体を持ち主にした popup) から持ち主の本体へたどった場合のため。App は読まず、待ちもしない。

egui の閲覧・待機表示は、描く場所で cumulative_pass_nr() を Context の一時データに記録する。
記録するのは render_fullscreen_viewport_with_outcome の中の2か所で、本体内 holdover を描く直前と、本体内表示 (embedded) の画面を描き始める直前 (begin_page_turn_viewer_frame_owned で終了・描画先変更にならなかった後)。独立コンテキストの描画も同じ ROOT pass に残る。
geometry は main_chrome_drawn が真で、かつ同じ pass の閲覧描画記録がない時だけ list_presented を真にする。前の pass の記録や、描いていない passive 窓・閉じた閲覧は占有に数えない。
表示済みの描画回を選ぶ publish_geometry と、受理済み要求の実行経路は変えない。

動画の論理状態と子窓の表示は、コンテキスト交代や非同期の切り替えで一致しないため、状態の組み合わせを数えず、実際に落とす場所を覆う窓で決める。
子窓が出る前や SW_HIDE 後は一覧へ落とせ、見えている間は断る。状態追加・mount 切り替え・待ちは行わない。

全画面・使用中と並べた閲覧窓の builder と、非表示化・待機の builder は with_drag_and_drop(false) を保つ。
付箋ボード・素通しするサムネイル小窓・一覧のコピーや移動は対象外。
子窓の実 HWND テストを維持し、egui は独立閲覧の描画・ZIP/PDF 待ち・終了後と記録の pass 限定・passive を確認するテストに更新した。
症状パッチではなく構造的修正であることに、ClaudeCode Opus 5.6 と Codex GPT-6.3 Astra / high (独立レビュー、2026-12-27、ACCEPT) が合意した。実機確認は未実施。

### 2026-12-27: §1.1294 閲覧画面へのファイルドロップで開く

全画面・使用中と並べた閲覧窓の描画後に、backend の窓の割り当て witness と viewport registration が一致する受け口を登録する。登録は割り当てごとに 1 回とし、失効した割り当てと非表示窓では受け付けない。builder の `with_drag_and_drop(false)` は維持する。
本体の受け口は描画済みの閲覧面と、同じプロセスの動画・HUD の窓を見分けて「開く」要求を送る。事前調査の成功後に既存 Activation へ渡し、独立した窓そのものを差し替える入口は作らない (K1・K5)。
窓の寿命・持ち主・配置・状態には触れていない。既存の backend 割り当ての寿命で受け口を所有し、窓の再生成や配置の推定・待機・再試行を追加しないため、症状パッチではなく構造的修正である。
症状パッチではなく構造的修正であることに、ClaudeCode Opus 5.6 と Codex GPT-6.3 Astra / high (独立レビュー、設計と実装、2026-12-27) が合意した。実機確認は未実施。

### 2026-12-28: §1.1371 動画で Alt・F10 を離した時のメニューモード進入を防ぐ

本体の中の動画で Alt・F10 を押すと UI スレッドがメニューモードに入り、Esc まで戻らない (サブ PC2 の Claude が v6.7.0 で各 3/3 を観測。全画面・別ウィンドウは 0/2)。
動画の子窓が、離した知らせを `DefWindowProcW` へ渡していた。既定処理が最外窓へ `SC_KEYMENU` を送ることは Microsoft の `WM_SYSKEYUP` の説明にあり、今回の停止がその経路によるものだという部分は推定。winit は自分のメニュー無しの窓ではこの知らせを渡さない。

触れた範囲は全配置で共通の動画窓処理 (`native_window.rs`) の 1 か所だけ。Alt (左右を含む)・F10 の key-up を、`KeyUp` 転送後に処理済みとして返す。別ウィンドウの動画の子窓にも同じく効く。
detached の述語・viewport 経路・窓の寿命・placement には触れない。状態・待ち・Esc 送信・`SC_KEYMENU` 横取り・配置ごとの分岐を足さない。
keydown (Alt+F4)・`WM_SYSCHAR` (Alt+Space)・IME・他の key-up・HUD は今のまま。mIV 側は Alt を保持せず、通知ごとに書き直す。
症状パッチではなく構造的修正であることに、ClaudeCode Opus 5.6 と Codex GPT-6.1 Sol / xhigh (独立レビュー、2026-12-28)、agy (第 3 の意見) が合意した。
理由: メニューに入った後の解除・待ち・配置別の回避ではなく、不要なメニュー操作を生む入力の境界 1 か所で、winit と同じ扱いにそろえている。
実機確認は未実施 (サブ PC2 で、本体の中 Alt 3 回・F10 3 回が 0/3 になることで推定を確かめる)。
自動試験 (サブ PC、2026-12-28): 直した版 (`6de3558dc`) は関連 99 件すべて成功。直しを外した版は、離した時の 2 件が `SC_KEYMENU` の送信で失敗し、Alt+F4・ほかの Alt の組の 2 件は成功した。
確かめ残し: 外した版の 2 件は最初の `VK_MENU` で止まる。F10 と左右の Alt が、直しを外すと失敗することは試験では確かめていない。F10 の直す前の証拠は、上の v6.7.0 の実機の 3/3。

### 2026-12-29: §1.1321 の編集の配布と行の入れ替えを viewer_context_audit に登録

統合の枝 (`c01fa79e7`) で `viewer_context_audit` が 4 件の違反を出した。どれも §1.1321 (`a740a91e9`・`9e9f7153b`) で入ったもので、この監査を同枝の検証に入れていなかった。
A2b の `take_unchanged_row_page_edits` は、唯一の呼び出し元 `replace_item_rows` が、同じ context の行ごとの編集を取り出し、行を入れ替え、同じ context へ戻す。1 回の同期呼び出しの中で終わり、別の context・窓・worker は持たない。
A4 の `publish_accepted_local_page_edits` は crate 直下の `edit_bundle_app` が呼ぶため `pub(crate)` が要り、狭められない。`publish_accepted_crop_page_edits` も同じ。どちらも registry の中で、受け付けた 1 つの値を各 context 自身の行へ `page_key` で反映するだけで、所有は移らない。
製品のコードは変えず、許可の一覧と理由だけを更新した。設計担当 ClaudeCode の判断で、独立レビューは受けていない。

### 2026-12-29: §1.1375 表示トリムの保存を、開いているほかの窓へ配る

同じ本を 2 つの窓で開くと、片方の表示トリムの保存が、もう片方の古い値で書き戻されていた (サブ PC2 の Claude が v6.7.0 で、ページの値・本全体の値とも 2/2 を観測)。
壊れていた前提は「窓ごとの手元の値は、保存されている値と同じ」。保存へ渡す所 (通常の保存、個別設定の解除、引き渡し、構成の読み直しの提出、Remote の完了) から、1 つの関数 `publish_saved_view_trim` で各 context 自身の値を置き換える。
設計は [view-trim-multi-window-1375-plan.md](view-trim-multi-window-1375-plan.md)。

触れた範囲は、`other_viewer_context_ids` と `with_viewer_context_state` で各 context を順に回り、その context の表示トリムの値と準備済みの一覧の値だけを変えること。所有は移らない。
受け取る側の保存待ちの値と印には触らない。表示は、見えているページに関係がある時だけ、既存の `reanchor_continuous_reading_after_view_trim_change` を呼ぶ。
detached の述語・viewport・配置・前面化・窓の寿命には触れていない。待ち・再試行・追加の再描画・新しい状態も足していない。組み立て中・退役中の context は既存の mount の決まりで飛ばす。

割り切った点 (統括の判断、2026-12-29): (1) 連結読みの「指定サイズ」で、倍率の基準のページがほかの窓で変わると、読んでいるページの中で見えている位置が少しずれる。
(2) 本の構成を読み直している短い間に、別の窓が保存した本全体の設定は、読み直し中の窓へ届かない。

症状パッチではなく構造的修正であることに、ClaudeCode Opus 5.6 と Codex GPT-6.3 Astra / high (独立レビュー、2026-12-29)、agy (第 3 の意見) が合意した。
設計の判定は CHANGES で、残った 1 件が上の (1)。実装の最初の版 (`533ad6fac`) の判定は、Astra・agy とも ACCEPT (P3 だけ)。P3 を直した後の版は、再確認を受けていない。実機確認は未実施。

### 2026-12-30: §1.1430 指が押している間は、マウスの通知を egui のポインタへ流さない

指を置いている間にマウスの位置の通知が入ると、egui のポインタがそこへ動き、短いタップでファイルのドラッグが始まっていた (サブ PC2 の Claude が v6.9.0 と master で観測。合成した指)。
壊れていた前提は「1 つのポインタを動かす入力源は、いつも 1 つだけ」。窓ごとの入力の変換 (`vendor/egui-winit` の `State`) が既に持つ、ポインタを持つ指の値だけで持ち主を決め、
持ち主が替わる時は、前の持ち主の押下を終わらせてから替える。設計は [touch-pointer-owner-1430-plan.md](touch-pointer-owner-1430-plan.md)。

detached に触れる範囲は、別ウィンドウを起こす入力の観測 (`pointer_input_observer`) に、持ち主が替わる時の取り消しが 1 回届くことだけ。
指からマウスへ替わる時は指の取り消し、マウスから指へ替わる時はマウスの取り消し。既存の `Cancelled` と同じ値・同じ経路で、押しっぱなしの `ClientPressed` もここで終わる。
マウスの取り消しは、独立レビューの P2 で足した。無いと、位置の無い離しを「窓の外で離した」と見て、マウスも指もまだ離していないのに窓が起きる。
detached の述語・viewport の生成と寿命・context の取り付け・配置・前面化には触れていない。時間窓・待ち・再試行・追加の再描画・detached 用の状態も足していない。

症状パッチではなく構造的修正であることに、ClaudeCode Opus 5.6 と Codex GPT-6.3 Astra / high (独立レビュー、設計 3 回と実装 1 回、2026-12-30) が合意した。
実装の判定は、最初の版 (`c641396f9`) が CHANGES REQUESTED (P2 2 件・P3 1 件)、agy (第 3 の意見) が ACCEPT。直した版 (`d2e22e676`) は再レビューを受けておらず、ClaudeCode がコードと試験で確かめた。
`vendor/egui` 298 件・`vendor/egui-winit` 106 件はすべて成功し、直しを 1 か所ずつ外すと、足した試験が落ちる。実機確認は未実施。

### 2026-12-29: §1.1396 元の本の表示トリムの選択と余白

抜き出した一覧では行ごとに元の本が異なるため、窓内の本設定一組だけを参照する前提を変更した。
`App` 共通の `ViewTrimBookTable` をページ番号から得た本キーで引く。保存待ちの印は、なし・この一覧の本・
元の本 (鍵、値) の列挙型にした。窓ごとの保存待ちは従来と同じ context bundle が所有する。
表の更新・配布で対象窓の可視ページに関係する場合だけ、既存の連結読みの位置合わせを呼ぶ。
表の採用時は普通の一覧でも保存待ちが無く該当行がある窓に本設定を反映する。★固定解除時に表が古ければ、
構成 service が持つ通常保存・切り離した保存待ちの未書き込み値と DB から本設定を解決する。Remote は書き込み後の DB と表で反映する。
グローバル既定の変更では保持中の可視ページで判定する。detached の述語・viewport・配置・前面化・寿命の経路は従来どおり。
根本の所有モデルを変更する設計は [view-trim-source-book-1396-plan.md](view-trim-source-book-1396-plan.md) §6。
独立実装レビュー (Astra) は、指摘を直した `92287ac6f` で ACCEPT。経過は設計書 §9。症状パッチではなく構造的な修正であることに、
設計担当 (ClaudeCode) とレビュー担当 (Astra) の双方が合意した。実機確認は未実施。

設計 §8.1 の決定により、非 ZIP の内包書庫を変換した外側 ZIP のブックマーク一覧の行そのものは元 ZIP のパスを持つ。
キャッシュ ZIP との食い違いはページ編集全般に以前から存在し、行を開いた後は本を開き直すため通常の開き方と同じ鍵になる。
行の持つパスを直す別の項目に残す。
画像の親フォルダ・PDF/EPUB の文書パス・ZIP の書庫パスと内部フォルダから正規化済み本キーへの変換は共有表内で再利用し、表の採用時に空にする。

### 2026-12-30: §1.1431 別の窓へ譲った音量ノーマライズの測定を、再生のたびに取り合わない

音量ノーマライズの測定は mIV 全体で 1 件だけ持つ。2 つの窓で未測定の曲を鳴らすと、後から始めた窓が測定を取り、譲った側は次の poll で「まだ測っていない」と見て取り返していた。
互いに取り消し合うので、どちらの測定も終わらない (コードの読み。実機の観測は無い)。
壊れていた前提は「測定が取り消された後は、いつでも自動の測定を始め直してよい」。取り消しの理由 (別の窓に譲った、同じ窓の中の切り替え、オフ) を区別していなかった。

測定の持ち主を外す `resume_cancelled_normalize_scan_owner` に、理由 `NormalizeScanReleaseReason` を渡す。別の context に譲った時で、鳴っている音声トラックの測定だった時だけ、
譲った側の context が前から持つ「自動の測定を抑える」印 (`normalize_auto_scan_suppressed`) を付け、仮の値があれば仮の値のまま鳴らす。
印は、譲った側の再生が前から鳴っていたか、鳴らす予定だった時だけ付ける。同じ窓の中の切り替えとオフは今までどおり。

detached に触れる範囲は、譲った側の context の player と表示の状態を、既存の持ち主の情報から更新する所だけ。
detached の述語・viewport・配置・前面化・窓の寿命には触れていない。新しい detached 用の状態・待ち・再試行・待ち行列・追加の再描画は足していない。

症状パッチではなく構造的修正であることに、ClaudeCode Opus 5.6 と Codex GPT-6.3 Astra / high (独立レビュー、2026-12-30) が合意した。§2 の第 3 項・第 5 項に適合するという判定。
最初の版は REJECT (鳴っていない音声トラックにも印が付く、表示の文、マニュアルの手順) で、直した版の再確認が ACCEPT。どちらも静的なレビュー。agy (第 3 の意見) は最初の版を ACCEPT。
関連テストは 322 件すべて成功 (1 つにまとめる前の `af5e3fe0a`。src は同じ。サブ PC)、`viewer_context_audit` は違反なし。実機確認は未実施。

### 2026-12-30: §1.1438 D 音楽の速度表示をその窓の player の値にする

触れた範囲は、`viewer_context_bundle_music_window_info` が作る ParkedLive の音楽の情報のうち、再生速度の1項目だけ。
理由: 窓ごとの player が持つ速度を、既存の `context.fs_cache()` から読み取る。player がない時だけ共通値を使う。
guard・遅延・再試行・追加の repaint・新しい状態は足さない。detached の述語・viewport・配置・前面化・窓の寿命には触れない。
合意: 独立レビュー (GPT-6.3 Astra / high、実装とは別の会話、2026-12-30) と設計担当 (ClaudeCode) の双方が、症状パッチではなく構造的な修正だと合意した。

### 2026-12-30: §1.1377 段 1 強弱の幅の裏測定

`range_fill` は App 全体で 1 件だけ保持し、開始元の context ID と曲・トラック・測定時刻・
ゲイン表の世代で結果を照合する。`with_viewer_context_ref` で他の窓の現在の曲を照会し、
同じ曲を使う窓が無くなれば取り消す。context の fork・retire・build abort と既存のメディア
cleanup でこの判定を行う。F12 で移った曲の仕事は DB 保存まで続けられるが、元の窓宛ての
結果は破棄し、移動先は通常の poll から幅を得る。失敗の印は player のトラック表と共に移る。
所有境界に基づく処理で、detached 述語・viewport・配置や前面化の処理は変更しない。
合意: 独立レビュー (GPT-6.3 Astra / high、実装とは別の会話、2026-12-30) と設計担当 (ClaudeCode) の双方が、
症状パッチではなく構造的な修正だと合意した。実機では誰も確かめていない。

### 2026-12-31: §1.1377 段 3 Norm の小窓と持ち上げのつまみ

触れた範囲は次の 4 つだけ。

- ParkedLive の音楽の情報に、Norm の小窓の表示状態を 1 項目足した (§1.1438 D と同じ形)。
- 止めている窓の HUD の操作を「その窓を選ぶ」に変える分類で、`ToggleNormalize`・`DisableNormalize` を `NormPopup` に置き換えた。
- つまみの値は App の設定が正本で、各 player は同じ共有の写しを読む。どの窓から変えても全部の窓に効く。
- 窓を止める時に既存の `close_playback_popup` が、新しいつまみのドラッグも終える。

detached の述語・viewport・配置・前面化・窓の寿命には触れない。新しい detached 用の状態・待ち・再試行・追加の再描画は足していない。

別の窓へ移った直後に、遅れて届いたつまみの操作が活性化の要求になる件は、この段では直さない。
音量・速度・映像調整も前から同じ決まりで、この変更で悪くなっていない。遅れて届いた操作と新しく押した操作を見分けるなら、HUD 全体に共通の作りになる。Norm だけを例外にしない (K1・K5)。

合意: 独立レビュー (GPT-6.3 Astra / high、実装とは別の会話、2026-12-31) と設計担当 (ClaudeCode)・統括の双方が、症状パッチではなく構造的な変更だと合意し、上の件を直さないことにも同意した。
レビューの判定は、別の窓とは関係の無い指摘 (「測定する」を押した時の音声トラックの取り直し) が残って REJECT で終わり、指摘どおりに直した。この直しは再確認を受けていない。
どれも静的なレビューで、実機では誰も確かめていない。

### 2026-12-31: §1.1406 段階 1c-1 再生準備の所有と終了

App の再生準備を `PlaybackPreparation` に集約する。窓をまたぐ変更の範囲は次の通り。

- F12 の live-media fork で、移動した player の準備の owner ID を更新する。
- 項目削除・snapshot の番号変更では、番号を変更する context が準備の持ち主である場合だけ追随する。
- 窓の build abort・retire・parked teardown・fullscreen close では持ち主が一致する準備を終了する。
- 別の窓への譲渡・全体 OFF・Remote 開始は既存の context mount を利用して所有窓の player に反映する。
- 退避中の音楽 HUD の進捗板の表示値は所有窓の player と再生準備から求める。

理由は準備の所有境界と終了の規則を共通にするため。§2 の viewport・配置・前面化の経路に変更はなく、
新たな detached フラグ・時間窓・再試行も設けない (K5)。

合意: 独立レビュー (GPT-6.3 Astra / high、実装とは別の会話、2026-12-31) と設計担当 (ClaudeCode) の双方が、症状パッチではなく構造的な変更だと合意した。
レビューの判定は、別の窓とは関係の無い指摘 (音楽の表示の測定中のボタンと、重なったキー) が残って REJECT で終わり、指摘どおりに直した。この直しは再確認を受けていない。
どれも静的なレビューで、実機では誰も確かめていない。

### 2026-12-31: §1.1406 段階 1c-2 後半

1c-1 の準備所有者を Stem の段にも使う。F12 の live-media fork で、移動したプレイヤーの未解決の Part 照会を新しい依頼に戻す。照会結果はプレイヤーの identity と表の epoch / request で突き合わせる。全体の Part の設定変更には既存の context mount を使い、窓の撤去時には既存の `finish_preparation(DiscardPlayer)` で分離の取消を通知する。配置・viewport・前面化の経路には変更を加えない。

合意: 独立レビュー (GPT-6.3 Astra / high、実装とは別の会話、2026-12-31、対象 `5a3ee6d4e`) と設計担当 (ClaudeCode) の双方が、症状パッチではなく構造的な変更だと合意した。
レビューの判定は「直してから」(P1 は無し、P2 5 件)。窓をまたぐ所有の形への指摘は無く、5 件は指摘どおりに直した。再確認でも P1 は無く、構造への同意は変わらなかった。直しが足りないとされた 2 件 (どちらも窓をまたがない) をもう一度直し、この直しは再レビューを受けていない。コンパイル・実機での検証は、この記録の時点で未実施。

### 2027-01-01: §1.1473 保存済みの本の構成を、新しい窓の一覧の世代へ結び直す (2 つに分けた直しの 1)

複数ウィンドウの設定で、構成を保存した本を一覧の外から開くと、メインが本を列挙して構成を採用した後、自動の全画面が独立した窓へ分かれる
(`route_materialized_physical_still_open_to_active_context` → `split_materialized_physical_context_payload`)。
子は行・ページの本人確認・構成をまとめて写すが、一覧の世代 (`items_generation`) だけは新しく割り当てる。
写した構成 (`ViewerBookComposition::Accepted`) は親の世代を持ったままなので、子は自分の行に対する構成だと判定できず、読み直しに入って許可待ちになる。
窓を作らずに戻り、直後の `.expect("materialized still open must allocate a detached window")` で落ちる。
試験で再現した (2027-01-01、サブ PC。master `4e3a9c342` + 試験だけ): 構成ありの本が上の `.expect` で落ち、構成なしの本は通る。直し入りではどちらも通る。
繰り返し (10 並列で 5 回ずつ、統括がサブ PC で実行) でも、構成ありの本は直し無しで 5 回とも落ち、直し入りで 5 回とも通る。
製品を操作しての再現はしておらず、利用者からの報告は無い。v6.10.0 にも同じコードがある。

壊れた前提は BA-7 (所有の境界)。「行の組を写せば、その組を指す値も子のものになる」としていたが、構成だけが親の世代を指していた。
§2 の第 5 項 (判定は、同じ所有の境界の事実で行う) に沿い、写す境界で、写した構成が写した行の世代のものである時だけ、子の世代へ結び直す。
構成の準備中・投影中・読めない時と、世代が合わない構成は、今までどおり子が自分で読み直す。

detached に触れる範囲は、窓を分ける時に写す構成の世代 1 つだけ。detached の述語・viewport・配置・前面化・窓の寿命には触れていない。
新しい状態・待ち・再試行・guard・追加の再描画は足していない。

**直しは 2 つに分ける。これは 1 で、構造の直しの一部。** 構成を普通に保存した本は、これで子がその場で許可でき、窓ができる。
残るのは、保存した構成を適用できない ZIP (保存の後に差し替わり、大文字・小文字だけが違うページが入った物など)。世代が合っても子は非同期の許可待ちに入り、
呼び出し側の「窓はその場でできる」という前提 (`.expect`) が破れて、同じ所で落ちる。v6.10.0 にもある。
**2** は、窓の番号を先に結び付けてから中身を待つ形へそろえる直しで、別ウィンドウの開き方に触れるため、ここには入れず検索の枝 (v7.0.0) で行う。

レビュー: GPT-6.3 Astra / high (静的な読み取りだけ、2027-01-01) の全体の判定は REVISE で、理由は上の 2 の分 (P1 1 件)。1 の世代の結び直しは正しく、症状の手当てでなく
§2 第 5 項に沿う構造の直しだと判定した。設計担当 (ClaudeCode) も同じ判断。2 つに分け、1 だけを先に出せる形にするのは統括の判断。

試験は `archive_inner_book_s2.rs` の `composed_book_opened_from_outside_reaches_its_own_window` (構成あり) と
`plain_book_opened_from_outside_reaches_its_own_window` (構成なし)。実機確認は未実施。
