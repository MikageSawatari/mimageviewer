# 担当とレビューの分担

モデルの分担・引き継ぎ・レビューの粒度の正本。

> 下の各節は、CLAUDE.md と AGENTS.md の節を 2027-01 (段階 2 の日付に直す) に**原文のまま**移したもの (§1.1457)。要約だけが CLAUDE.md と AGENTS.md に残る。決まりを変える時は、この文書を直してから、要約を合わせる。
> 本文の「下の〜」「本書」は、移す前の CLAUDE.md と AGENTS.md の中の位置を指す。

# 1. ClaudeCode 向け (CLAUDE.md から)

## 開発・公開担当とレビューの既定

モデル分担と調整の正本は [AGENTS.md の Model Roles And Coordination](../AGENTS.md#model-roles-and-coordination)。
新規の開発タスク、途中の担当変更、独立レビューではこの節を読む。
旧ClaudeCode/Codex担当名は同節の役割へ読み替え、過去の合意・検証記録は保持する。
**2026-09-23決定 (Codex の実装のモデルは 2026-12-29、ClaudeCode のモデルは 2026-12-23 更新): 管理・設計・作業指示・検収は ClaudeCode Opus 5.6 / high、
実装・テストは Codex GPT-6.2 Sol / high (2026-12-29 から)、独立レビューは実装者とは別の GPT-6.3 Astra / high (2026-12-16 から)。**
(2026-09-30 より前は実装・レビューとも GPT-6 Sol / xhigh。GPT-6.1 Sol は high で GPT-6 Sol の最高設定を上回るため実装は high、
レビューは見落としの手戻りが高くつくので 1 段上の xhigh。利用者決定。
2026-12-16、§1.1094・§1.1031・§1.1113 の 1 回目のレビューで Sol / xhigh と GPT-6.3 Astra / high を同じ依頼文で比べ、
Sol だけの指摘が 0 件・Astra は Sol の指摘を全部含めてさらに多く (§1.1113 では Sol が見落とした P1 も) 見つけたため、
利用者の了承「はい。頼んでOKです」で独立レビューを Astra / high に替えた。時間とトークンはほぼ同じ。
2026-12-29、§1.1381 と §1.1375 で GPT-6.1 Sol と 6.2 Sol (どちらも high) に同じ指示書で実装させて比べ、2 件とも 6.2 Sol の版を採用した
(6.1 の版はどちらもテストがコンパイルできなかった。時間とトークンはほぼ同じ)。利用者決定で実装を 6.2 Sol に替えた。)
**2026-12-24 から Astra の独立レビューは重要なものに絞り、再確認は原則 1 回にする (2026-12-23 利用者決定、開始は 12-24 に「今から絞る」で前倒し)。** 範囲は [docs/codex-cli-usage.md](codex-cli-usage.md) の「Astra のレビューを絞る」。
Opusは指摘と検証結果を確認して検収する。Opus自身の確認だけで独立レビューを代替しない。
Claude の枠の節約 (2026-12-19 利用者決定): 指摘の真偽の下調べは agy、手順どおりの作業は Sonnet の下請けに回す。詳細は [docs/agy-cli-usage.md](agy-cli-usage.md) §21。
重要な所有境界・非同期・複数ウィンドウの設計は、実装前にもAstraの独立レビューを受ける。
実装者は指示の主要な前提をコードで確認し、矛盾があれば設計担当へ返す。
難しい構造設計、原因未解明の不具合、設計担当とレビュー担当の重要な見解相違に限り、
GPT-6 Astra / mediumへ論点を絞った追加確認を依頼する。常設の親役や毎回の追加レビューにはしない。
Opusのhigh超・Astraのmedium超への自動昇格、Fableへの自動切替は行わない。
Fable の横断レビューは、Claude の使用量が 2 倍のキャンペーン中で週の枠に余裕がある時だけ、大きな変更の取り込み前に 1 回まで (2026-12-29 利用者決定)。それ以外は、その都度利用者に聞く。
公開準備・公開作業は引き続き **ClaudeCode Opus 5.6 / high** が主導する (担当範囲は2026-09-09決定を継続)。
公開時は [リリース手順チェックリスト](release-checklist.md) と [担当・引き継ぎ](release-operations.md#開発と公開の担当・引き継ぎ) に従う。
明示された別の担当指定を優先する。文書だけではGUIのモデル設定や起動済みの担当は変わらない。
進行中の担当は安全な区切りで変更し、対象差分・判断根拠・未解決指摘・有効な検証結果を引き継ぐ。
Codexへの実装委任とレビュー依頼は別の担当・会話で扱い、レビューは指示への適合だけでなく設計自体を確認する。
検証の集約・再実行条件は [開発ビルドとテスト](development-build-and-test.md#検証の担当と結果の再利用) を参照。

# 2. 共通の詳細 (AGENTS.md から、英語のまま)

## Model Roles And Coordination

- Default development roles (2026-09-23 decision, implementer model updated 2026-12-29):
  ClaudeCode Opus 5.6 / `high` leads overall management, design, task assignment,
  and acceptance; Codex `gpt-6.2-sol` / `high` implements and tests; a separate
  `gpt-6.3-astra` / `high` reviewer independently checks design and implementation
  (user decision 2026-12-16 after a 3-case Sol/Astra comparison; before that the
  reviewer was `gpt-6.1-sol` / `xhigh`).
  (Before 2026-09-30 both used `gpt-6-sol` / `xhigh`; rationale in CLAUDE.md
  "開発・公開担当とレビューの既定".) Opus verifies findings and acceptance
  evidence; its own review does not replace the independent reviewer. Later
  explicit user instructions override these defaults.
- Every first independent implementation review of Codex work also gets a read-only agy third opinion run in parallel by the implementation owner (user decision 2026-12-15); it never replaces the Astra review. See `docs/agy-cli-usage.md` (実装レビューに毎回付ける第 3 の意見).
- From 2026-12-24 (user decision 2026-12-23, usage saving) Astra reviews are limited
  to important changes, with normally one re-review; other changes are reviewed by a
  separate Sol / `xhigh` plus agy. Scope and acceptance rules:
  `docs/codex-cli-usage.md` (Astra のレビューを絞る).
- Use `gpt-6-astra` / `medium` only for bounded second opinions on difficult
  structural designs, unresolved root causes, or material disagreements between
  the design lead and reviewer. State the unresolved question and provide the
  relevant code, findings, and evidence. Astra is not a standing coordinator or
  an automatic extra review gate. Do not automatically raise Opus above `high`
  or Astra above `medium`, or substitute Fable, during this usage-saving trial.
- Release preparation and publishing remain led by ClaudeCode Opus 5.6 / `high`
  (the 2026-09-09 split): changelog/version updates through distribution builds,
  signing, GitHub Release, website updates, and distribution-channel submissions.
  See [the release handoff](release-operations.md#開発と公開の担当・引き継ぎ).
  Routine release operations need no Codex coordinator, subagent team, or
  automatic Codex review; Opus follows the release gates and user approvals,
  reusing valid development evidence. Product-code fixes, dependency upgrades,
  and build/signing/deployment logic changes found during release work return
  to the development workflow; routine version, changelog, and release-metadata
  edits stay with the release lead.
- This policy authorizes bounded subagents for substantial implementation and
  independent review. Handle simple questions and minor documentation changes
  locally; do not create a team solely to satisfy the role table.
- Codex implementation/review tasks execute bounded handoffs from the design
  lead; do not create an additional Astra parent solely to coordinate them.
  When substantial work is delegated inside Codex, use the implementer/reviewer settings above
  and keep implementation and independent review in separate contexts.
- Instructions do not change the running model; the user selects the parent in
  the GUI. Use explicit model/effort overrides where supported, with a bounded
  handoff rather than full-history inheritance. Report a mismatch or unavailable
  override without claiming it is active; do not silently change personal
  config or substitute a more expensive model.
- At a role change, finish the current safe checkpoint and hand off the diff,
  rationale, open findings, and valid verification evidence. Reconfigure the
  reviewer if supported, otherwise use a new one with the requested settings.
  Do not repeat completed work or keep assigning work to the old role.
- The design lead defines scope, invariants, acceptance criteria, and file
  ownership once per coherent chunk. Implementers verify key premises and make
  routine decisions within that scope; report contradictions, scope changes, and
  blockers. One writer owns each shared file. Do not require approval for every
  small edit.
- Review important ownership/asynchronous/multi-window designs before substantial
  implementation, and review coherent changes at completion. Check the design
  itself, not just compliance with the brief. Follow-up review focuses on
  findings and their affected paths; broaden when new evidence warrants it. Do
  not waive important defects or cap necessary correction rounds.
- Keep internal messages to decisions, material discoveries, blockers, handoffs,
  and completion; no repeated status queries or unchanged acknowledgements;
  continue useful independent work or wait. Keep user-facing progress updates.
- Assign verification ownership and reuse valid results under
  [the build/test policy](development-build-and-test.md#検証の担当と結果の再利用).
  Required regression/full gates, verification builds, interactive approval,
  real-data protection, and feature preservation remain mandatory.
- Historical ClaudeCode design/acceptance and Codex implementation/review duties
  map to the roles above (also for explicit Codex-led tasks: the requested lead
  and independent reviewer; do not infer an Astra coordinator). Required
  structural agreement means agreement between the design lead and independent
  reviewer, with premise checks by the implementer. Preserve historical records,
  detached plan constraints, and decision recording.
