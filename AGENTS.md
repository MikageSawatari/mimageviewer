# mimageviewer - Codex Instructions

This file is the compact entry point for Codex (and other agents that read
`AGENTS.md`, such as the Antigravity CLI). `CLAUDE.md` contains the broader
project context and operational notes; read only the sections relevant to the
current task instead of treating the whole file as always-active guidance.
Keep this file under 23,000 bytes as checked out (CRLF): the Antigravity CLI
truncates rule files past about 24,000 bytes (`docs/agy-cli-usage.md`). Move
detail into linked documents instead of growing it.

## User Reports And Forum Replies

- Never open, fetch, or save a 5ch thread, and do not keep its URL (user decision
  2026-12-29: threads may contain planted harmful posts). The user pastes the
  posts that matter; if an earlier post is missing, ask the user for it.
- Before drafting a reply (especially for 5ch), read the pasted conversation
  from the initial report through the latest response. Track answered
  questions, reported test results, local findings, and remaining unknowns;
  never ask again for information already supplied.
- Minimize the reporter's effort. Investigate source, existing logs, and local
  test options first. Do not ask them to "try it just in case" or exhaust a
  speculative test matrix. Request another check only when its result would
  materially change the next investigation or decision; explain that purpose
  and keep the request small. After repeated checks, prefer acknowledging the
  evidence and taking the investigation back to the developer.
- Reassess hypotheses against all reported results before proposing a test.
  Distinguish a confirmed cause, a code defect candidate, and an unverified
  explanation; do not turn a plausible mechanism into a diagnosis.
- Keep 5ch replies brief, appreciative, and free of unnecessary internal detail.
  Do not promise a fix or imply ongoing investigation unless it is underway.
  State completed work, current limits, and the next step accurately,
  preserving who observed each runtime result.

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
  See [the release handoff](docs/release-operations.md#開発と公開の担当・引き継ぎ).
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
  [the build/test policy](docs/development-build-and-test.md#検証の担当と結果の再利用).
  Required regression/full gates, verification builds, interactive approval,
  real-data protection, and feature preservation remain mandatory.
- Historical ClaudeCode design/acceptance and Codex implementation/review duties
  map to the roles above (also for explicit Codex-led tasks: the requested lead
  and independent reviewer; do not infer an Astra coordinator). Required
  structural agreement means agreement between the design lead and independent
  reviewer, with premise checks by the implementer. Preserve historical records,
  detached plan constraints, and decision recording.

## Before Editing

- Identify the affected area and read the matching docs from `docs/README.md`;
  for architecture-sensitive changes also read `docs/architecture-overview.md`.
  For display, fullscreen, thumbnail loading, folder scanning, virtual folders,
  presets, adjustments, AI features, or UI responsiveness, read the document
  listed in CLAUDE.md "作業開始時に必読".
- `CLAUDE.md` keeps only always-active rules and their summaries. Procedures
  and reference details live in task-specific documents listed in its
  "作業の種類ごとに読む文書" table (coding conventions, native dependencies,
  build/test for native verification, git workflow, public wording, release
  checklist, Codex CLI usage). When a task matches a row, read that document
  in full; the CLAUDE.md summary alone is not enough. Old references to a
  `CLAUDE.md` section that no longer exists resolve through its
  "移した節の行き先" table.
- If a task touches keyboard shortcuts, key events, or shortcut documentation,
  read `docs/keymap-spec.md` and `docs/key-customization-impl-plan.md`. New
  keyboard operations go through `KeyAction` / keymap helpers unless the
  operation is intentionally fixed and documented as outside keymap scope.
- The detached viewer (F12 separate window / multiple windows) is under a
  structural rework. Read `docs/detached-rework-plan.md` §2 before touching
  detached predicates or viewport paths. Symptom patches there are prohibited;
  a structurally correct fix, or another feature's fix that reaches into those
  paths, is allowed once ClaudeCode and Codex both agree it is not a symptom
  patch, and the change is recorded in that plan's §11. See CLAUDE.md
  "Detached viewer リワーク中のルール".
- PowerShell 5.1 may mojibake BOM-less UTF-8; use `Get-Content -Encoding UTF8`.
- Check the current git status before editing. Do not revert or overwrite
  unrelated user changes.
- In separate worktrees, do not create junctions, symlinks, or other reparse
  point links for `vendor/`, `target/`, or runtime dependency directories; copy
  the real files or run the setup scripts there. Before removing a worktree or
  copied dependency directory, verify the target path and do not recurse
  through reparse points.

## Core Engineering Rules

- Keep the UI thread free of synchronous I/O, heavy decoding, folder scans, GPU
  uploads, and blocking waits. No `try_lock` + `sleep` waiting: use a worker,
  channels, or explicit state transitions.
- Preserve thumbnail, fullscreen, ZIP/PDF virtual folder, preset/adjustment, and
  AI workflows when changing shared data structures.
- Treat path handling, archive extraction, external tools, and metadata writes
  as security-sensitive. Do not trust archive paths or user-provided paths
  without validation.
- Follow existing Rust, egui, and module patterns before adding abstractions.
- No temporary workarounds for correctness-sensitive behavior. Choose a design
  that can be made fundamentally correct; if it is larger than expected,
  document the scope and proceed in coherent steps, not a stopgap.
- Do not remove, disable, delay, or degrade existing user-facing functionality as
  a bug fix or workaround without explicit user approval. If a correct fix seems
  to require a behavior change, explain the trade-off and ask before editing.

## Design Simplicity And Regression Consultation

- Before designing machinery that handles every interleaving of asynchronous
  work (rollback, supersession, resume), first ask whether the combinations can
  be removed instead. Prefer making long or inconsistency-prone flows
  (conversion, saving, password prompts) modal so other opens, navigation,
  history and window switches cannot start meanwhile; prefer closing or
  reloading a shown window/panel through an existing path when a setting
  changes, rather than adding a dedicated live-rebuild path. Record in the
  design document which simplification was considered and why it was or was
  not used. (User direction 2026-09-28; see CLAUDE.md "設計の簡素化".)
- Rare failures that ordinary use almost never hits (disk/DB write failures,
  disk full, abrupt termination mid-operation) are handled crudely **by
  default, without asking**: do not design retry loops, preserved partial
  states, typed failure taxonomies, multi-step recovery or completion waits.
  Log, notify the user, and where possible offer one simple recovery entry
  (e.g. rebuild on next start); rebuildable data (indexes, caches) is rebuilt.
  Never delete or recreate stored data because of such a failure. Raise to the
  design owner/user only when (1) data the user created (settings, tags,
  collections, book compositions, bookmarks) would be lost or corrupted, or
  (2) the case is not rare but reachable in ordinary use (e.g. reopening
  before a save completes, ordering of rapid inputs), which must be handled
  structurally. Never add handling for a failure inside a recovery path. As a
  reviewer, do not ask for machinery for rare-failure combinations; note them
  as covered by the default crude policy unless they fall under (1) or (2).
  (User direction 2026-10-02, made the default 2026-10-10; see CLAUDE.md
  "まれな失敗は既定で割り切る".)
- If a new feature or fix would make ordinary use slower, add steps, or remove
  released behavior, stop before implementing and ask the design owner/user
  with the options and costs. Do not choose the behavior-removing option on
  your own; check in code what released behavior an option would remove.

## Bug Fix Policy

- Before changing code for a bug, identify the observed failure, the expected
  invariant, and the code path that violates it. Use logs, traces, tests, and
  source inspection to confirm the root cause instead of patching the most
  visible symptom.
- When a bug crosses shared state, multiple input entry points, asynchronous
  completion paths, or multiple viewer contexts, do not stop at the reproduced
  path. Inventory equivalent producers, consumers, and the
  open/switch/close/cancel/error lifecycle, then check sibling routes for the
  same broken invariant before editing.
- Fix the root cause at the ownership boundary where the incorrect state or
  transition is created. No guards, delays, retries, extra repaints, blanket
  resets, or silent fallbacks unless they are part of the root cause fix with
  documented invariants.
- Do not add another bool, `Option`, pending field, or field-presence sentinel
  to represent a mutually exclusive state that is already split across fields.
  Prefer one typed request/state owner and route equivalent entry points through
  it. If that restructuring is larger than the current scope, stop and report
  the architectural boundary instead of adding another branch.
- For context-scoped resources such as items, caches, textures, queues,
  channels, generations, cancellation tokens, and workers, verify that create,
  mutate, drain, cancel, invalidation, and drop affect only the owning context.
  Read-only open/close must not publish mutation-style invalidation or reset an
  unchanged sibling context. Add cross-context regression coverage when these
  boundaries change.
- If the correct fix is larger than the current scope, stop and explain the
  trade-off to the user (options: the architectural fix, reviewed phases, or an
  explicit specification change) before editing further.
- Do not land a temporary behavior change, feature restriction, or partial
  workaround just to pass one manual smoke test without explicit user approval;
  for an approved mitigation, document what remains and how the final fix
  replaces it.
- Add regression coverage at the level of the bug whenever practical:
  state-transition tests for state bugs, handler-level tests for input routing,
  and focused integration or log-based checks for lifecycle and multi-window
  behavior that unit tests cannot reproduce.

## UI And Tests

- For display, scroll, fullscreen, dialog, or layout changes, check
  `docs/coding-conventions.md` (UI/scroll behavior, `egui::Window` dialogs,
  panels, UI responsiveness review points) as needed.
- Preserve Japanese IME behavior. For text input changes, read the IME
  section of `docs/coding-conventions.md` first.
- Changes that affect visible UI should include or update snapshot coverage
  when practical (`docs/ui-snapshot-policy.md`).
- UI-change reviews look at the snapshot images first: `docs/ui-review-checklist.md`.
- Before deciding or reviewing user-visible behavior, read `docs/behavior-principles.md`; cite the principle (K1-K5).
  If none decides it, propose a principle change, not a one-off answer.
- Run the narrowest relevant tests first, then broaden when the change touches
  shared behavior. During iteration use `scripts/test-focused.ps1` or an
  explicit filter (`cargo check -p mimageviewer --bin mimageviewer-core`,
  `cargo test -p mimageviewer --lib <filter>`, a specific `--test <name>`); do
  not default to `cargo test --workspace`.
- Run the unfiltered main-library suite through `scripts/test-lib-full.ps1`
  (nextest), not direct unfiltered `cargo test -p mimageviewer --lib`.
  Reviewers reuse a successful ledger entry for the same source and conditions;
  do not rerun it. Run `.\scripts\test-full.ps1` (nextest for workspace and
  vendor graphs, doctests separately with `cargo test --doc`) for cross-cutting
  shared changes, final verification, release preparation, or when the user
  explicitly requests the full gate. See `docs/development-build-and-test.md`
  for the command matrix.
- Allow enough command time: a build or initial test compile can take five
  minutes or more. Use at least a 10-minute timeout for `cargo check`,
  `cargo build`, and release builds, at least 15 minutes for broad or full
  `cargo test` runs, more for cold or clean builds; shorter only for a narrow
  test whose dependencies are already built.
- `BrokenPipe`, channel-send, or harness errors after the runner timed out are
  not product test failures. Confirm the timeout interrupted the process, then
  rerun once with a sufficient timeout; do not retry with the same limit.

## Verification Build Handoff

- Interactive application tests belong in a planned pre-release verification
  session. Before a live test launches the app, switches foreground windows, or
  sends input into a running UI, present the concrete scenarios, duration,
  desktop/input use, and disposable data scope, then wait for the user's
  explicit approval for that run or suite (an announcement, silence, an earlier
  input-method choice, or a general request to continue is not approval). Stay
  inside the approved scope; continue noninteractive checks and builds
  (headless unit, snapshot, fake-input tests) and record live checks as pending.
  `scripts/ui-smoke.ps1 -InteractiveApproved` asserts that approval, it does not
  obtain it; keep desktop-interactive tests out of `test-full.ps1` and build
  gates. Details, including the release idle/perf run (`ui-smoke.ps1 -Scenario
  ReleaseChecks`, on the sub-PC from a verified kit since 2026-11-21):
  `docs/interactive-release-verification.md`, `docs/release-checklist.md`
  Phase 2 9.6/9.7, `docs/release-check-automation-plan.md`.
- After a user-requested app or runtime behavior change passes its automated
  checks, build a verification binary with `.\scripts\build-dev.ps1` before the
  final handoff; do not stop at checks or tests when the user could confirm the
  result in the app (not needed for docs/test/build-script-only changes, when the
  user declines, or without prerequisites; report why if an expected build was
  not produced). Give `Start-Process -FilePath
  .\target\dev-runtime\mimageviewer-core.exe`, warn that it uses and may update
  the real `%APPDATA%\mimageviewer` profile, tell the user to close the
  installed/tray mIV first (shared single-instance mutex), and list the scenario
  to verify. `dev-runtime` is only a Cargo profile; do not enable `portable`.
  Only if an isolated run is explicitly needed, pass
  `--data-dir .\target\dev-runtime\data` instead of changing the build flavor.
- Launcher, release-only cfg/optimization, exact release performance,
  embedded-asset extraction, changed VST3 bridge, signing, or packaging use
  `.\scripts\build-release.ps1` (incremental, not `build-dist.ps1`) and
  `Start-Process -FilePath .\target\release\mimageviewer.exe` with the same warning.

## Verification Builds (Windows native features)

Details: `docs/development-build-and-test-native.md`.

- **Never launch** `target\dev-runtime\mimageviewer-core.exe`,
  `target\release\mimageviewer.exe`, `target\release\mimageviewer-core.exe`, an
  installed mImageViewer, or `%APPDATA%\mimageviewer\runtime\*` for agent-driven
  UI or Computer Use verification: they open the real `%APPDATA%\mimageviewer`
  and may migrate, rotate, quarantine, or rewrite `settings.db` just by
  starting. Building and handing them over is allowed.
- Agent-driven UI verification uses only `target\portable-smoke\mimageviewer.exe`
  from `.\scripts\prepare-portable-smoke.ps1`, with data in
  `target\portable-smoke\data` (verify it); never the user's portable install or
  settings. If a scenario needs the real configuration, stop after building and
  give manual steps. Never reset, rename, restore, or edit normal settings for tests.
- Windows-native core behavior that unit tests cannot cover (native video
  presenter, fullscreen, video->audio mode, unchanged-bridge VST, D3D11, HWND
  owner/focus/z-order, real IME, multi-monitor DPI): build as above and hand
  over; do not merely ask the user to verify.
- Prerequisite: `cargo build` / `cargo test` green, `cargo fmt --check` clean,
  and (for UI strings) `python scripts/check_ui_glyphs.py` at zero. Never build
  a verification binary on a non-compiling tree.
- Do not append `*>&1` when calling `build-release.ps1` from a tool (cargo
  stderr becomes a terminating error); call it plainly, or run its cargo build
  stages directly. It auto-stops a resident mIV to avoid LNK1104.
- For these native features, you may commit on a branch before real-hardware
  confirmation once the relevant automated tests pass; say in the commit
  message that real-hardware confirmation is pending (`docs/git-workflow.md`).

## Documentation And Release Notes

- When behavior, architecture, user-facing UI, setup, or release procedures
  change, update the matching docs alongside the code
  (`docs/public-wording-policies.md`, "コード修正時のドキュメント同時更新").
- For dependency DLLs, PDFium, ONNX Runtime, FFmpeg, Susie, VST3, distribution,
  or release work, consult `docs/native-dependencies.md` and the release
  documents before editing or building.
- For release tasks, follow `docs/release-checklist.md` rather than memory.

## Git

- Keep commits focused and do not include unrelated untracked files.
- When the user asks to commit, make the requested commit and make sure it is
  merged into the local `master` branch as part of the same task, unless the
  user explicitly asks to leave it on a feature/worktree branch or the merge is
  blocked by conflicts or unrelated dirty worktree changes. Do not push or open
  a PR unless explicitly requested.
- Prefer committing completed, coherent chunks promptly, even before the user
  starts manual verification, when the change has been implemented and the
  relevant automated checks pass. This keeps rollback points easy to identify.
- For long-running work, avoid letting many unrelated fixes accumulate in the
  working tree; split them into focused commits as soon as each piece is safe.
- Follow `docs/git-workflow.md` when a task involves review, release, or
  multi-step coordination.
