#!/usr/bin/env python3
"""
mimageviewer パフォーマンスイベントログ (perf_events.jsonl) の解析ツール。

`mimageviewer.exe --perf-log` で起動すると
`%APPDATA%\\mimageviewer\\logs\\v2\\perf_events.jsonl` が作成される。
このスクリプトでそれを読み込み、入力→表示レイテンシやサムネイル優先度違反を分析する。

使い方:
    python scripts/analyze_perf.py <path/to/perf_events.jsonl> <subcommand> [options]

サブコマンド:
    summary             全イベントの件数とカテゴリ別 breakdown を表示
    metadata-search     Ctrl+F メタ検索の Pass 1 / Pass 2 時間・読取量を表示
    latency             seq ごとに input → *.ready / *.paint のレイテンシを集計
    page-turn [--check] キーリピート中の通過/実体化ページ数を集計。
                        --check でページ送りの不変条件を検査
    page-turn-animation [--check] 紙めくりの開始率・完走率・可視提示・保持量を集計
    page-turn-d3        操作別のcurlコマ数・間隔とD3準備/提出イベントを参考集計
    test-script-input [--check]
                        合成 hold の振動・repeat 蓄積の観測事実を検査
    priority            可視サムネイルが未 decode のうちに非可視が先に処理された違反を検出
    dump <seq>          指定 seq に紐づく全イベントを時系列で列挙
    timeline [seq]      ガントチャート (matplotlib が必要)。seq 指定可
    thumbs              サムネイル decode と可視セル補正生成の時間分布
    remote-page         mIV Remote のページ生成を段・同時本数・lock 待ち別に集計
    colorize            カラー化 / final effect の段階別時間を解像度・方式別に集計
    ai-colorize         AI 着色のページ別経路・推論・明示的な worker idle 区間を参考集計
    nav                 Ctrl+↑↓ ナビの区間別 wall time (DFS / apply / load_folder /
                        start_loading_items / close_fullscreen) を集計
    pre-grid            App::update のグリッド直前区間を要素別に集計
    dialog-frames       設定ダイアログのページ別 FPS・描画時間と前フレーム update 時間
    collection          コレクション読取 lease を session + request_id で相関し、
                        旧イベントは段別時間・outcome・未相関件数だけを集計
    hitches [--ms N]    遅い update / フレーム間隔と logger・UI・thumb 区間、
                        全カテゴリのイベント空白を表示 (デフォルト 33ms)
    idle-health         静止区間の update 頻度、repaint 理由の継続、同一 work の
                        反復を検査し、閾値超過時に終了コード 1 を返す
    startup             起動時間のフェーズ別 breakdown (data_dir / models /
                        susie_worker / settings / icon / fonts / theme / app_default /
                        creator_enter/exit / first_frame) を表示
    memory              core の起動後 60 秒のプロセスメモリ時系列 (MiB) を表示
    av_drift [--plot]   動画再生中の音声・映像同期 (A/V drift) と audio underrun /
                        audio_pts_jump / Norm 操作 を時系列で集計する。
                        --plot で matplotlib グラフを開く

依存:
    標準ライブラリのみ必須。timeline は matplotlib、latency 詳細統計は任意で pandas。
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from collections import Counter, defaultdict
from datetime import datetime, timezone
from pathlib import Path
from statistics import median


# -----------------------------------------------------------------------
# ロード
# -----------------------------------------------------------------------

class PerfEvents(list):
    """Parsed reference events plus evidence failures that cannot be skipped by gates."""

    def __init__(self):
        super().__init__()
        self.evidence_errors: list[str] = []


def load_events(path: Path) -> list[dict]:
    """Keep readable legacy metrics, but retain malformed/truncated evidence for gates."""
    events = PerfEvents()
    with path.open("r", encoding="utf-8", errors="replace") as source:
        raw = source.read()
    if "\ufffd" in raw:
        events.evidence_errors.append("Invalid JSONL UTF-8")
    if raw and not raw.endswith("\n"):
        events.evidence_errors.append("Incomplete JSONL tail")
    for lineno, line in enumerate(raw.splitlines(), 1):
        if not line.strip():
            continue
        try:
            event = json.loads(line)
            if not isinstance(event, dict):
                raise ValueError("event must be an object")
            event["_line"] = lineno
            events.append(event)
        except (json.JSONDecodeError, ValueError) as error:
            events.evidence_errors.append(f"JSONL line {lineno}: {error}")
            print(f"warning: line {lineno}: {error}", file=sys.stderr)
    return events


DELIVERY_CHECKPOINT_FIELDS = (
    "schema", "session_id", "pid", "process_start_unix_ms", "request_id", "purpose",
    "coverage_t", "ticket_cutoff", "settled_watermark", "written_watermark",
    "normal_status", "perf_status", "normal_dropped_total", "perf_dropped_total",
    "diagnostic_dropped_total", "normal_written_bytes", "perf_written_bytes",
)


def validate_delivery(
    events: list[dict], *, checkpoint_id: str | None = None,
    coverage_end_t: float | None = None, expected_pid: int | None = None,
    ack: dict | None = None,
) -> dict:
    """Require stored flush evidence; absence of a drop summary never proves zero."""
    reasons = list(getattr(events, "evidence_errors", []))
    sessions = [e for e in events if (e.get("cat"), e.get("kind")) == ("session", "start")]
    if len(sessions) != 1:
        reasons.append("Expected exactly one session")
    session = sessions[0] if len(sessions) == 1 else {}
    if session.get("log_delivery_schema") != 1 or not session.get("session_id"):
        reasons.append("Legacy log or missing delivery schema/session ID")
    checkpoints = [e for e in events if (e.get("cat"), e.get("kind")) == ("log", "drain_checkpoint")]
    if ack is not None:
        checkpoint_id = checkpoint_id or ack.get("request_id")
    if checkpoint_id is None:
        checkpoints = [e for e in checkpoints if e.get("purpose") == "shutdown"]
        if checkpoints and events[-1] is not checkpoints[-1]:
            reasons.append("Unconfirmed tail after shutdown checkpoint")
    else:
        checkpoints = [e for e in checkpoints if e.get("request_id") == checkpoint_id]
    checkpoint = checkpoints[0] if len(checkpoints) == 1 else {}
    if len(checkpoints) != 1:
        reasons.append("Missing stored checkpoint for the requested nonce")
    if any(field not in checkpoint for field in DELIVERY_CHECKPOINT_FIELDS):
        reasons.append("Unknown checkpoint counter/status/watermark")
    if checkpoint.get("schema") != 1:
        reasons.append("Checkpoint schema mismatch")
    for field in ("session_id", "request_id", "purpose"):
        if not isinstance(checkpoint.get(field), str) or not checkpoint[field]:
            reasons.append(f"Missing checkpoint {field}")
    for field in ("pid", "process_start_unix_ms"):
        if type(checkpoint.get(field)) is not int or checkpoint[field] <= 0:
            reasons.append(f"Invalid checkpoint {field}")
    for field in ("session_id", "pid", "process_start_unix_ms"):
        if field not in session or session.get(field) != checkpoint.get(field):
            reasons.append(f"Checkpoint {field} does not match session")
    if expected_pid is not None and session.get("pid") != expected_pid:
        reasons.append("Checkpoint PID does not match measured process")
    coverage = checkpoint.get("coverage_t")
    if type(coverage) not in (float, int) or not math.isfinite(coverage) or coverage < 0:
        reasons.append("Unknown checkpoint coverage")
    elif coverage_end_t is not None and coverage < coverage_end_t:
        reasons.append("Checkpoint coverage does not reach measurement end")
    elif checkpoint_id is not None and coverage_end_t is None:
        reasons.append("Specify measurement coverage end")
    for field in ("ticket_cutoff", "settled_watermark", "written_watermark",
                  "normal_written_bytes", "perf_written_bytes"):
        if type(checkpoint.get(field)) is not int or checkpoint[field] < 0:
            reasons.append(f"Unknown {field}")
    cutoff = checkpoint.get("ticket_cutoff")
    if type(cutoff) is int and any(
        type(checkpoint.get(field)) is int and checkpoint[field] < cutoff
        for field in ("settled_watermark", "written_watermark")
    ):
        reasons.append("Delivery before cutoff is incomplete")
    for field in ("normal_status", "perf_status"):
        if checkpoint.get(field) != "ready":
            reasons.append(f"{field} is not ready")
    for field in ("normal_dropped_total", "perf_dropped_total", "diagnostic_dropped_total"):
        count = checkpoint.get(field)
        if type(count) is not int or count < 0:
            reasons.append(f"Unknown {field}")
        elif count:
            reasons.append(f"{field}={count} (cumulative session drops)")
    for event in events:
        if event.get("cat") == "log" and event.get("kind") in ("records_dropped", "diagnostic_dropped"):
            reasons.append(f"{event.get('kind')}: count={event.get('count', '?')} total={event.get('total', '?')}")
    if ack is not None and any(ack.get(field) != checkpoint.get(field) for field in DELIVERY_CHECKPOINT_FIELDS):
        reasons.append("ACK does not match stored checkpoint")
    return {"status": "CannotJudge" if reasons else "complete", "reasons": reasons,
            "checkpoint": checkpoint, "coverage_end_t": coverage_end_t}


def print_delivery(report: dict) -> None:
    if report["reasons"]:
        print("CannotJudge: 参考値・証拠不完全")
        for reason in report["reasons"]:
            print(f"  {reason}")
    else:
        print("log delivery: complete (stored/flushed checkpoint)")


def fmt_key(key: str | None, maxlen: int = 60) -> str:
    if key is None:
        return "-"
    if len(key) > maxlen:
        return "…" + key[-(maxlen - 1) :]
    return key


# -----------------------------------------------------------------------
# summary
# -----------------------------------------------------------------------

def cmd_summary(events: list[dict]) -> None:
    if not events:
        print("(イベント 0 件)")
        return

    t_min = min(e.get("t", 0.0) for e in events)
    t_max = max(e.get("t", 0.0) for e in events)
    print(f"イベント件数: {len(events)}")
    print(f"計測時間    : {t_max - t_min:.2f} 秒")
    print()

    # カテゴリ × 種別
    counts: dict[tuple[str, str], int] = defaultdict(int)
    for e in events:
        counts[(e.get("cat", "?"), e.get("kind", "?"))] += 1

    print(f"{'cat':<8} {'kind':<20} count")
    print("-" * 40)
    for (cat, kind), c in sorted(counts.items()):
        print(f"{cat:<8} {kind:<20} {c}")
    print()

    # seq 数
    seqs = {e.get("seq") for e in events if e.get("seq", 0) > 0}
    print(f"ユニーク input_seq 数: {len(seqs)}")

    # フレーム数
    frame_count = sum(1 for e in events if e.get("cat") == "frame" and e.get("kind") == "begin")
    if frame_count:
        duration = t_max - t_min
        fps = frame_count / duration if duration > 0 else 0.0
        print(f"フレーム数           : {frame_count} (平均 {fps:.1f} fps)")


def cmd_metadata_search(events: list[dict]) -> None:
    rows = [
        e
        for e in events
        if e.get("cat") == "search" and e.get("kind") == "metadata_filter_done"
    ]
    if not rows:
        print("(search.metadata_filter_done 0 件)")
        return

    print(
        f"{'t':>9} {'pass1':>9} {'pass2':>9} {'total':>9} "
        f"{'scan':>11} {'reads':>7} {'MiB':>9} {'hits':>6} {'cancel':>7}"
    )
    print("-" * 91)
    for event in rows:
        print(
            f"{event.get('t', 0.0):9.3f} "
            f"{event.get('pass1_ms', 0.0):9.1f} "
            f"{event.get('pass2_ms', 0.0):9.1f} "
            f"{event.get('total_ms', 0.0):9.1f} "
            f"{event.get('items_scanned', 0):>5}/{event.get('items_total', 0):<5} "
            f"{event.get('pass2_file_reads', 0):7d} "
            f"{event.get('bytes_read', 0) / (1024 * 1024):9.3f} "
            f"{event.get('matches', 0):6d} "
            f"{str(bool(event.get('cancelled', False))):>7}"
        )

    totals = [float(event.get("total_ms", 0.0)) for event in rows]
    pass2 = [float(event.get("pass2_ms", 0.0)) for event in rows]
    bytes_read = [int(event.get("bytes_read", 0)) for event in rows]
    print()
    print(
        f"total ms: n={len(rows)} min={min(totals):.1f} "
        f"median={median(totals):.1f} max={max(totals):.1f}"
    )
    print(
        f"pass2 ms: min={min(pass2):.1f} median={median(pass2):.1f} max={max(pass2):.1f}"
    )
    print(
        f"bytes: total={sum(bytes_read) / (1024 * 1024):.3f} MiB "
        f"median/search={median(bytes_read) / (1024 * 1024):.3f} MiB"
    )
    unmeasured = sum(int(event.get("unmeasured_video_reads", 0)) for event in rows)
    if unmeasured:
        print(
            f"note: FFmpeg 内部の実 read byte 数を取得できない動画 read {unmeasured} 件は "
            "bytes に含まれません"
        )


# -----------------------------------------------------------------------
# latency
# -----------------------------------------------------------------------

def cmd_latency(events: list[dict]) -> None:
    """seq ごとに input.* から *.ready / *.paint / thumb.ready までのレイテンシを算出。"""
    # seq → input.t
    input_t: dict[int, tuple[float, str]] = {}
    # seq → list of (cat.kind, t)
    downstream: dict[int, list[tuple[str, float]]] = defaultdict(list)

    for e in events:
        seq = e.get("seq", 0)
        if not seq:
            continue
        cat = e.get("cat", "")
        kind = e.get("kind", "")
        t = e.get("t", 0.0)
        if cat == "input":
            # 最初の input イベントだけ採用
            input_t.setdefault(seq, (t, kind))
        else:
            if kind in ("ready", "paint", "job_ready", "decode_end"):
                downstream[seq].append((f"{cat}.{kind}", t))

    print(f"{'seq':>6} {'input_kind':<16} {'fs.ready (ms)':>14} {'fs.paint (ms)':>14} {'thumb.first (ms)':>18} {'ai.job_ready (ms)':>18}")
    print("-" * 105)

    fs_ready = []
    fs_paint = []
    thumb_first = []
    ai_ready = []

    for seq in sorted(input_t.keys()):
        t0, kind = input_t[seq]
        downs = downstream.get(seq, [])
        fs_r = next((t for ck, t in downs if ck == "fs.ready"), None)
        fs_p = next((t for ck, t in downs if ck == "fs.paint"), None)
        thumbs = [t for ck, t in downs if ck == "thumb.ready"]
        thumb_t = min(thumbs) if thumbs else None
        ai_r = next((t for ck, t in downs if ck == "ai.job_ready"), None)

        def d(x):
            return f"{(x - t0) * 1000:>14.1f}" if x is not None else f"{'-':>14}"

        def d18(x):
            return f"{(x - t0) * 1000:>18.1f}" if x is not None else f"{'-':>18}"

        print(f"{seq:>6} {kind:<16} {d(fs_r)} {d(fs_p)} {d18(thumb_t)} {d18(ai_r)}")

        if fs_r is not None: fs_ready.append((fs_r - t0) * 1000)
        if fs_p is not None: fs_paint.append((fs_p - t0) * 1000)
        if thumb_t is not None: thumb_first.append((thumb_t - t0) * 1000)
        if ai_r is not None: ai_ready.append((ai_r - t0) * 1000)

    def stats(name: str, xs: list[float]) -> None:
        if not xs:
            print(f"  {name:<18} n=0")
            return
        xs_sorted = sorted(xs)
        n = len(xs)
        p50 = xs_sorted[n // 2]
        p95 = xs_sorted[min(n - 1, int(n * 0.95))]
        p99 = xs_sorted[min(n - 1, int(n * 0.99))]
        print(
            f"  {name:<18} n={n:<4} min={min(xs):>6.1f} p50={p50:>6.1f} "
            f"p95={p95:>7.1f} p99={p99:>7.1f} max={max(xs):>7.1f} ms"
        )

    print()
    print("レイテンシ統計:")
    stats("fs.ready", fs_ready)
    stats("fs.paint", fs_paint)
    stats("thumb.first_ready", thumb_first)
    stats("ai.job_ready", ai_ready)


# -----------------------------------------------------------------------
# page-turn
# -----------------------------------------------------------------------

PAGE_TURN_ANIMATION_PROFILES = (
    "single", "spread_ltr", "spread_rtl", "f12_single", "f12_spread_ltr", "f12_spread_rtl",
)
PAGE_TURN_ANIMATION_KINDS = {
    "opportunity", "offered", "start", "skip", "cancel", "finish",
    "first_visible", "fully_visible", "frame", "material",
}


def _animation_number(value) -> float | None:
    return float(value) if type(value) in (float, int) and math.isfinite(value) and value >= 0 else None


def _context_or_window(value) -> str | None:
    if type(value) is int and value >= 0:
        return str(value)
    return value if isinstance(value, str) and value else None


def _animation_identity(event):
    return (_context_or_window(event.get("context")), _context_or_window(event.get("window")), event.get("operation_id"))


def analyze_page_turn_animation(
    events: list[dict], *, profile: str | None = None, run_id: str | None = None,
    required_profiles: tuple[str, ...] = PAGE_TURN_ANIMATION_PROFILES,
    delivery: dict | None = None,
) -> dict:
    """Separate usability evidence from the existing page-turn I1--I5 gate.

    A replay does not create another operation: context/window/operation_id/style
    own one set of lifecycle receipts. Older logs without style describe curl.
    run_id is a measurement label, never input_seq.
    Profiles absent from a trace remain required unless explicitly scoped by CLI.
    """
    rows = [e for e in events if e.get("cat") == "page_turn_animation"]
    delivery = delivery if delivery is not None else validate_delivery(events)
    incomplete = list(delivery["reasons"])
    failures = []
    # Delivery identities are globally minted at the input owner. Destination
    # is bound later; input_seq and the accepted-navigation timestamp cannot
    # reconstruct an arrival. Replay retains the first original ingress.
    ingress = {}
    for event in events:
        if event.get("cat") != "input" or event.get("kind") != "key_edge_ingress":
            continue
        operation_id = event.get("operation_id")
        timestamp = _animation_number(event.get("t"))
        if not isinstance(operation_id, str) or not operation_id or timestamp is None:
            incomplete.append("Missing finite application-ingress timestamp/operation_id")
            continue
        if event.get("phase") == "release":
            continue
        ingress[operation_id] = min(timestamp, ingress.get(operation_id, timestamp))
    operations = {}
    for event in rows:
        kind = event.get("kind")
        if kind not in PAGE_TURN_ANIMATION_KINDS:
            incomplete.append(f"Unknown animation event kind: {kind}")
            continue
        if _animation_number(event.get("t")) is None:
            incomplete.append("Missing finite animation event timestamp")
            continue
        identity = _animation_identity(event)
        if any(not isinstance(value, str) or not value for value in identity):
            incomplete.append("Missing context/window/operation_id correlation")
            continue
        style = event.get("style", "curl")
        if style not in ("curl", "slide"):
            incomplete.append(f"Unknown animation style: {style}")
            continue
        identity += (style,)
        operation = operations.setdefault(identity, {"events": defaultdict(list)})
        operation["events"][kind].append(event)

    groups = {}
    excluded = Counter()
    for identity, operation in operations.items():
        phases = operation["events"]
        opportunity = phases.get("opportunity", [])
        if not opportunity:
            if phases.get("start"):
                incomplete.append(f"{identity}: start without opportunity")
            for event in phases.get("skip", [])[:1]:
                reason = event.get("reason")
                excluded[reason if isinstance(reason, str) and reason else "unknown"] += 1
                if not isinstance(reason, str) or not reason:
                    incomplete.append(f"{identity}: excluded skip without reason")
            continue
        first = opportunity[0]
        operation_profile = first.get("profile", profile)
        operation_run = first.get("run_id", run_id)
        if not isinstance(operation_profile, str) or not operation_profile:
            incomplete.append(f"{identity}: missing measurement profile")
            operation_profile = "unknown"
        if not isinstance(operation_run, str) or not operation_run:
            incomplete.append(f"{identity}: missing measurement run_id")
            operation_run = "unknown"
        group_key = (operation_profile, identity[0], identity[1], identity[3])
        group = groups.setdefault(group_key, {
            "profile": operation_profile, "context": identity[0], "window": identity[1],
            "style": identity[3],
            "counts": Counter(), "runs": Counter(), "skip_reasons": Counter(),
            "metrics": defaultdict(list), "material_snapshots": [],
        })
        counts = group["counts"]
        group["runs"][operation_run] += 1
        counts["opportunities"] += 1
        for kind, label in (("offered", "offered"), ("start", "started"), ("finish", "finished"),
                            ("cancel", "cancelled"), ("skip", "skipped")):
            counts[label] += bool(phases.get(kind))
        started, finished, cancelled, skipped = [bool(phases.get(kind)) for kind in ("start", "finish", "cancel", "skip")]
        if started and not (finished or cancelled):
            failures.append(f"{identity}: unfinished start")
        if finished and cancelled or skipped and started:
            failures.append(f"{identity}: conflicting terminal receipts")
        if started:
            start_t = min(event["t"] for event in phases["start"])
            if phases.get("offered") and min(event["t"] for event in phases["offered"]) > start_t:
                failures.append(f"{identity}: start before offered receipt")
            terminal = phases.get("finish", []) + phases.get("cancel", [])
            if terminal:
                terminal_t = min(event["t"] for event in terminal)
                if terminal_t < start_t:
                    failures.append(f"{identity}: terminal before start")
                if any(event["t"] > terminal_t for event in phases.get("frame", [])):
                    failures.append(f"{identity}: animation frame after terminal")
        if (finished or cancelled) and not started:
            incomplete.append(f"{identity}: terminal receipt without start")
        if not (started or skipped or cancelled):
            incomplete.append(f"{identity}: opportunity without admission outcome")
        if started and not phases.get("offered"):
            incomplete.append(f"{identity}: start without offered receipt")
        if finished and any(not phases.get(kind) for kind in ("first_visible", "fully_visible")):
            incomplete.append(f"{identity}: finish without both visibility receipts")
        if skipped:
            reason = phases["skip"][0].get("reason")
            if not isinstance(reason, str) or not reason:
                incomplete.append(f"{identity}: skip without reason")
                reason = "unknown"
            group["skip_reasons"][reason] += 1

        # D2 allocation observations are optional diagnostics, not another
        # performance or clock gate. Replay must not count a prepared snapshot twice.
        seen_materials = set()
        for event in phases.get("material", []):
            material_key = json.dumps(event, sort_keys=True)
            if material_key in seen_materials:
                continue
            seen_materials.add(material_key)
            allocations = []
            for side in ("outgoing", "incoming"):
                pages = event.get(f"{side}_materials", [])
                if not isinstance(pages, list):
                    continue
                for page in pages:
                    if not isinstance(page, dict) or not isinstance(page.get("allocation"), dict):
                        continue
                    allocation = page["allocation"]
                    allocations.append({
                        "side": side, "idx": page.get("idx"), "occurrence": page.get("occurrence"),
                        **{field: allocation.get(field) for field in (
                            "kind", "source_texture_id", "paint_texture_id", "logical_size",
                            "paint_size", "source_handle_retained", "retained_bytes", "source_uv_domain",
                        )},
                    })
            snapshot = {"operation_id": identity[2], "reason": event.get("reason"),
                        "allocations": allocations}
            for metric in ("pin_bytes", "pin_limit_bytes"):
                value = _animation_number(event.get(metric))
                snapshot[metric] = value
                if value is not None:
                    group["metrics"][metric].append(value)
            group["material_snapshots"].append(snapshot)

        # Lifecycle timings are counted once per operation. Frame timings use the
        # emitted frame identity, or exact timestamp for older diagnostic builds.
        ready = _animation_number(first.get("resource_ready_t", first.get("t")))
        for kind in ("first_visible", "fully_visible"):
            if phases.get(kind):
                receipt = phases[kind][0]
                visible = _animation_number(receipt.get("t"))
                elapsed = None
                if ready is not None and visible is not None:
                    # Output-hook receipt time is the submission boundary.
                    # Runtime elapsed_ms starts at accepted navigation, so it
                    # must never override known ready/submission timestamps.
                    if visible >= ready:
                        elapsed = (visible - ready) * 1000
                elif receipt.get("clock_origin") == "resource_ready":
                    elapsed = _animation_number(receipt.get("elapsed_ms"))
                elif ready is None and receipt.get("clock_origin") is None:
                    # Older ready-relative diagnostic receipts without an
                    # original timestamp remain compatible. An explicitly
                    # accepted-navigation origin is never a ready duration.
                    elapsed = _animation_number(receipt.get("elapsed_ms"))
                if elapsed is None:
                    incomplete.append(f"{identity}: missing {kind} timing")
                else:
                    group["metrics"][f"ready_to_{kind}_ms"].append(elapsed)
        accepted = _animation_number(first.get("accepted_t", first.get("t")))
        if accepted is not None and ready is not None and ready >= accepted:
            group["metrics"]["accepted_to_resource_ready_ms"].append((ready - accepted) * 1000)
        input_t = ingress.get(identity[2])
        if input_t is None or ready is None or ready < input_t:
            incomplete.append(f"{identity}: missing valid application-ingress-to-ready timing")
        else:
            group["metrics"]["application_ingress_to_resource_ready_ms"].append((ready - input_t) * 1000)
            for kind in ("first_visible", "fully_visible"):
                if phases.get(kind):
                    visible = _animation_number(phases[kind][0].get("t"))
                    if visible is None or visible < input_t:
                        incomplete.append(f"{identity}: missing valid application-ingress-to-{kind} timing")
                    else:
                        group["metrics"][f"application_ingress_to_{kind}_ms"].append((visible - input_t) * 1000)
        frame_rows = phases.get("frame", [])
        # D4 explicitly separates preparation latency from the accepted-output
        # motion clock. Keep older schemas valid and never turn these optional
        # observations into proof of backend submission / OS presentation.
        motion_rows = [event for kind in ("frame", "finish", "fully_visible")
                       for event in phases.get(kind, [])
                       if event.get("clock_origin") == "first_accepted_curl"]
        for metric in ("accept_to_first_curl_ms", "motion_frames", "motion_max_gap_ms",
                       "motion_elapsed_ms", "output_motion_elapsed_ms"):
            values = [_animation_number(event.get(metric)) for event in motion_rows]
            values = [value for value in values if value is not None]
            if values:
                group["metrics"][metric].append(max(values))
        if motion_rows:
            first_curl = next((event for event in phases.get("start", [])
                               if event.get("clock_origin") == "first_accepted_curl"), None)
            progress = _animation_number(first_curl.get("progress")) if first_curl else None
            if progress is not None:
                group["metrics"]["first_curl_progress"].append(progress)
        seen_frames = set()
        samples = []
        for event in frame_rows:
            frame_key = event.get("frame_id", event.get("n", event.get("t")))
            if not isinstance(frame_key, (str, int, float)):
                incomplete.append(f"{identity}: frame without identity/time")
                continue
            if frame_key in seen_frames:
                continue
            seen_frames.add(frame_key)
            samples.append(event)
        if not samples:
            samples = phases.get("start", [])[:1]
        for event in samples:
            for metric in ("mesh_cpu_ms", "retain_bytes"):
                value = _animation_number(event.get(metric))
                if value is None:
                    incomplete.append(f"{identity}: missing {metric}")
                else:
                    group["metrics"][metric].append(value)

    profiles_present = {key[0] for key in groups}
    for required in required_profiles:
        if required not in profiles_present:
            incomplete.append(f"Missing required warm profile: {required}")
        reader_windows = {(key[1], key[2]) for key in groups if key[0] == required}
        if required.startswith("f12_") and len(reader_windows) < 2:
            incomplete.append(f"{required}: requires two reader contexts/windows")
    reports = []
    for key, group in sorted(groups.items()):
        counts = {label: group["counts"][label] for label in
                  ("opportunities", "offered", "started", "finished", "cancelled", "skipped")}
        opportunities, started = counts["opportunities"], counts["started"]
        start_ratio = started / opportunities
        finish_ratio = counts["finished"] / started if started else None
        if not started or not counts["finished"]:
            failures.append(f"{key}: no actual start/finish (all-skip is not success)")
        if start_ratio < 0.90 or finish_ratio is not None and finish_ratio < 0.95:
            failures.append(f"{key}: start/finish ratio below 90%/95%")
        complete_runs = [run for run, count in group["runs"].items() if run != "unknown" and count >= 30]
        if len(complete_runs) < 3:
            incomplete.append(f"{key}: need three runs with at least 30 opportunities each")
        if any(count < 30 for count in group["runs"].values()):
            incomplete.append(f"{key}: a measured run has fewer than 30 opportunities")
        reports.append({
            "profile": group["profile"], "context": group["context"], "window": group["window"],
            "style": group["style"],
            **counts, "started_ratio": start_ratio, "finished_ratio": finish_ratio,
            "runs": dict(group["runs"]),
            "skip_reasons": {reason: {"count": count, "ratio": count / opportunities}
                             for reason, count in sorted(group["skip_reasons"].items())},
            "material_diagnostics": {
                "snapshots": group["material_snapshots"],
                "allocation_kinds": dict(Counter(
                    allocation["kind"] for snapshot in group["material_snapshots"]
                    for allocation in snapshot["allocations"]
                    if isinstance(allocation.get("kind"), str)
                )),
            },
            "metrics": {metric: {"samples": len(values), "p50": percentile(values, .50),
                                  "p95": percentile(values, .95), "p99": percentile(values, .99),
                                  "max": max(values)}
                        for metric, values in group["metrics"].items()},
        })
    if not groups:
        incomplete.append("No animation opportunities")
    # Incomplete delivery cannot prove an unfinished product operation; proven
    # lifecycle/usability failures otherwise take precedence over sample coverage.
    status = "CannotJudge" if delivery["reasons"] else "fail" if failures else "CannotJudge" if incomplete else "pass"
    return {"status": status, "profiles": reports, "excluded_reasons": dict(excluded),
            "failures": failures, "incomplete": list(dict.fromkeys(incomplete)),
            "required_profiles": list(required_profiles), "delivery": delivery,
            "input_time_basis": "application_ingress",
            "visibility_time_basis": "accepted_egui_output_submission_not_os_present"}


def cmd_page_turn_animation(events: list[dict], args, delivery: dict | None = None) -> int:
    report = analyze_page_turn_animation(events, profile=args.profile, run_id=args.run_id,
                                        required_profiles=tuple(args.required_profile or PAGE_TURN_ANIMATION_PROFILES),
                                        delivery=delivery)
    print(f"page-turn-animation: status={report['status']}")
    print("  timing: application ingress -> accepted egui output submission (not hardware input/OS present)")
    for group in report["profiles"]:
        print(f"  {group['profile']} context={group['context']} window={group['window']} style={group['style']}: "
              + " ".join(f"{key}={group[key]}" for key in
                         ("opportunities", "offered", "started", "finished", "cancelled", "skipped")))
        print(f"    started/opportunities={group['started_ratio']:.1%} "
              + (f"finished/started={group['finished_ratio']:.1%}" if group['finished_ratio'] is not None else "finished/started=N/A")
              + f" runs={group['runs']}")
        print(f"    skips={group['skip_reasons']} metrics={group['metrics']}")
        material = group["material_diagnostics"]
        if material["snapshots"]:
            print(f"    D2 material snapshots={len(material['snapshots'])} "
                  f"allocations={material['allocation_kinds']} (details in JSON report)")
    print(f"  excluded (outside opportunity denominator): {report['excluded_reasons']}")
    for reason in report["failures"] + report["incomplete"]:
        print(f"  {reason}")
    if args.json_out is not None:
        args.json_out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return (2 if report["status"] == "CannotJudge" else 1 if report["status"] == "fail" else 0) if args.check else 0


def analyze_page_turn_d3(events: list[dict]) -> dict:
    """Reference diagnostics, independent of the formal animation usability gate.

    Submission is not GPU completion or OS presentation. Preparation observations
    have no operation identity (and native lookups have no viewer context), so
    never attribute them to the nearest navigation or count them as its readiness.
    """
    warnings = list(getattr(events, "evidence_errors", []))
    grouped = defaultdict(list)
    observations = []
    stages = (
        "cpu_ready", "registered", "texture_delivery_submitted",
        "native_submitted", "native_lookup", "gpu_deferred",
    )
    counts = Counter({stage: 0 for stage in stages})
    lookups = Counter({outcome: 0 for outcome in ("hit", "miss", "not_needed")})
    deferred = Counter()
    positions = {position: Counter() for position in ("next", "previous", "current", "unknown")}
    requested = {position: Counter() for position in positions}
    pressure = Counter()
    blockers = Counter()
    lifecycle = Counter()
    extra_stages = ("cpu_started", "worker_finished", "cpu_pressure")
    def position(value):
        return value if isinstance(value, str) and value in positions else "unknown"
    def resolved_directions(value):
        if not isinstance(value, dict):
            return set()
        flags = {value[field] for field in ("resolved_forward", "forward") if type(value.get(field)) is bool}
        for child in value.values():
            if isinstance(child, dict):
                flags.update(resolved_directions(child))
        return flags
    native_positions = defaultdict(set)
    texture_positions = defaultdict(set)
    def resource_key(event, texture_field):
        renderer, texture = event.get("renderer"), event.get(texture_field)
        return (renderer, texture) if type(renderer) in (str, int) and isinstance(texture, str) and texture else None
    for event in events:
        if event.get("cat") != "fs":
            continue
        table, field = (native_positions, "native_key") if event.get("kind") == "final_prepare_native_submitted" else (texture_positions, "texture")
        if event.get("kind") not in ("final_prepare_native_submitted", "final_prepare_registered"):
            continue
        key = resource_key(event, field)
        if key is not None:
            table[key].add(position(event.get("requested_position")))
    for event in events:
        if event.get("cat") == "page_turn_animation":
            identity = _animation_identity(event)
            if any(not isinstance(value, str) or not value for value in identity):
                warnings.append("Animation event without context/window/operation_id")
            elif _animation_number(event.get("t")) is None:
                warnings.append(f"{identity}: invalid animation timestamp")
            else:
                grouped[identity].append(event)
        stage = None
        if event.get("cat") == "fs":
            kind = event.get("kind", "")
            if isinstance(kind, str) and kind.startswith("final_prepare_"):
                stage = kind.removeprefix("final_prepare_")
        elif (event.get("cat"), event.get("kind")) == ("gpu", "texture_delivery_submitted"):
            stage = "texture_delivery_submitted"
        if stage not in stages + extra_stages:
            continue
        if stage in stages:
            counts[stage] += 1
        else:
            lifecycle[stage] += 1
        demand_position, requested_position = position(event.get("demand_position")), position(event.get("requested_position"))
        inferred = set()
        if stage == "native_lookup":
            inferred = native_positions.get(resource_key(event, "native_key"), set())
        elif stage == "texture_delivery_submitted":
            inferred = texture_positions.get(resource_key(event, "texture"), set())
        # Resource identity proves preparation origin, not the role at lookup or
        # delivery time (a prepared Previous can already be Current by then).
        if len(inferred) == 1 and requested_position == "unknown":
            requested_position = next(iter(inferred))
        positions[demand_position][stage] += 1
        requested[requested_position][stage] += 1
        if stage == "cpu_pressure":
            pressure[(str(event.get("reason", "unknown")), str(event.get("location", "unknown")))] += 1
        if event.get("blocker_context") is not None:
            blockers[(str(event["blocker_context"]), str(event.get("blocker_reason", "unknown")))] += 1
        # Preserve exact key/renderer/texture/context fields for source correlation.
        observations.append({key: value for key, value in event.items() if key not in ("_line", "tid")})
        if stage == "native_lookup":
            outcome = event.get("outcome")
            lookups[outcome if isinstance(outcome, str) and outcome else "unknown"] += 1
        elif stage == "gpu_deferred":
            reason = event.get("reason")
            route = event.get("stage", "final")
            deferred[(route if isinstance(route, str) else "unknown",
                      reason if isinstance(reason, str) and reason else "unknown")] += 1

    operations = []
    for identity, rows in sorted(grouped.items(), key=lambda pair: (min(e["t"] for e in pair[1]), pair[0])):
        rows = sorted(rows, key=lambda event: event["t"])
        phases = Counter(event.get("kind") for event in rows)
        curls = {}
        # start repeats the first frame, sometimes with a different logging t.
        # Prefer frame receipts even in legacy traces without frame identities.
        curl_rows = [event for event in rows if event.get("kind") == "frame"
                     and event.get("reason") == "curl_submitted"]
        if not curl_rows:
            curl_rows = [event for event in rows if event.get("kind") == "start"
                         and event.get("reason") == "curl_submitted"][:1]
        for event in curl_rows:
            frame_id = next((event[field] for field in ("frame_id", "frame", "n")
                             if type(event.get(field)) in (str, int)), event["t"])
            curls.setdefault(frame_id, event)
        samples = sorted(curls.values(), key=lambda event: event["t"])
        output_times = [_animation_number(event.get("output_motion_elapsed_ms")) for event in samples]
        precise = bool(samples) and all(value is not None for value in output_times)
        if precise and any(b < a for a, b in zip(output_times, output_times[1:])):
            warnings.append(f"{identity}: nonmonotonic output motion clock; using event timestamps")
            precise = False
        sample_times = output_times if precise else [event["t"] * 1000 for event in samples]
        intervals = [b - a for a, b in zip(sample_times, sample_times[1:])]
        accepted = next((event for event in rows if event.get("kind") == "opportunity"), None)
        latency = next((_animation_number(event.get("accept_to_first_curl_ms")) for event in samples
                        if _animation_number(event.get("accept_to_first_curl_ms")) is not None), None)
        latency_basis = "recorded_accept_to_first_curl_ms" if latency is not None else None
        if latency is None and samples and accepted is not None:
            accept_t = _animation_number(accepted.get("accepted_t", accepted["t"]))
            if accept_t is not None and samples[0]["t"] >= accept_t:
                latency = (samples[0]["t"] - accept_t) * 1000
                latency_basis = "opportunity_to_first_curl_event_t"
        terminal = [event for event in rows if event.get("kind") in ("finish", "cancel", "skip")]
        reported_gaps = [_animation_number(event.get("motion_max_gap_ms")) for event in rows]
        reported_gaps = [value for value in reported_gaps if value is not None]
        directions = set().union(*(resolved_directions(row) for row in rows))
        direction = ("forward" if True in directions else "backward") if len(directions) == 1 else "unknown"
        operations.append({
            "direction": direction,
            "context": identity[0], "window": identity[1], "operation_id": identity[2],
            "opportunity": bool(phases["opportunity"]), "started": bool(phases["start"]),
            "finished": bool(phases["finish"]), "cancelled": bool(phases["cancel"]),
            "skipped": bool(phases["skip"]),
            "terminal_reasons": sorted({str(event.get("reason", "unknown")) for event in terminal}),
            "curl_frames": len(samples), "accept_to_first_curl_ms": latency,
            "accept_latency_basis": latency_basis,
            "curl_interval_basis": "output_motion_elapsed_ms" if precise else "event_t_ms",
            "curl_intervals_ms": intervals,
            "curl_interval_max_ms": max(intervals) if intervals else None,
            "curl_interval_p95_ms": percentile(intervals, .95),
            "reported_motion_max_gap_ms": max(reported_gaps) if reported_gaps else None,
        })
    if not operations:
        warnings.append("No correlated animation operations")
    # Correlation is exact only: request identity, then renderer + TextureId,
    # then renderer + native key. No operation/time-nearness attribution.
    by_request = defaultdict(list)
    deliveries = defaultdict(list)
    natives = defaultdict(list)
    lookups_by_key = defaultdict(list)
    finishes = defaultdict(list)
    for row in observations:
        kind = row.get("kind")
        if kind == "final_prepare_cpu_ready": by_request[(row.get("request_id"), row.get("context"))].append(row)
        elif kind == "texture_delivery_submitted": deliveries[resource_key(row, "texture")].append(row)
        elif kind == "final_prepare_native_submitted": natives[resource_key(row, "source_texture_id")].append(row)
        elif kind == "final_prepare_native_lookup": lookups_by_key[resource_key(row, "native_key")].append(row)
        elif kind == "final_prepare_worker_finished": finishes[(row.get("request_id"), row.get("context"))].append(row)
    chains = []
    for registration in observations:
        if registration.get("kind") != "final_prepare_registered": continue
        request_id = registration.get("request_id")
        cpu = by_request.get((request_id, registration.get("context")), []) if request_id not in (None, 0) else []
        key = resource_key(registration, "texture")
        delivery = deliveries.get(key, []) if key is not None else []
        native = natives.get(key, []) if key is not None else []
        lookup = []
        for item in native:
            native_key = resource_key(item, "native_key")
            if native_key is not None: lookup.extend(lookups_by_key.get(native_key, []))
        chains.append(dict(request_id=request_id, demand_position=position(registration.get("demand_position")),
                           registered=registration, cpu_ready=cpu, delivery=delivery, native=native, lookup=lookup))
    cancellation = []
    for cancel in observations:
        if cancel.get("reason") != "cancelled_for_next" or cancel.get("request_id") in (None, 0): continue
        for finish in finishes.get((cancel["request_id"], cancel.get("context")), []):
            if (_animation_number(finish.get("t")) is not None
                    and _animation_number(cancel.get("t")) is not None and finish["t"] >= cancel["t"]):
                cancellation.append(dict(request_id=cancel["request_id"], cancel_to_finish_ms=(finish["t"]-cancel["t"])*1000))
    return {
        "status": "reference", "delivery": validate_delivery(events),
        "timing_boundary": "accepted_egui_output_submission_not_gpu_completion_or_os_present",
        "interval_scope": "successive_unique_curl_submitted_frames_excludes_final_canonical",
        "diagnostic_scope": "whole_log_observed_event_counts_not_operation_attribution",
        "counts_are": "observed_records_absence_does_not_prove_zero_work_or_instrumentation",
        "operations": operations, "d3_event_counts": dict(counts),
        "native_lookup_outcomes": dict(sorted(lookups.items())),
        "gpu_deferred_reasons": [{"stage": stage, "reason": reason, "count": count}
                                 for (stage, reason), count in sorted(deferred.items())],
        "events_by_demand_position": {key: dict(value) for key, value in positions.items()},
        "events_by_requested_position": {key: dict(value) for key, value in requested.items()},
        "cpu_lifecycle_counts": dict(lifecycle),
        "cpu_pressure_reasons": [dict(reason=reason, location=location, count=count) for (reason, location), count in sorted(pressure.items())],
        "previous_blockers": [dict(context=context, reason=reason, count=count) for (context, reason), count in sorted(blockers.items())],
        "preparation_chains": chains, "cancel_to_finish": cancellation,
        "d3_observations": observations, "warnings": list(dict.fromkeys(warnings)),
    }


def cmd_page_turn_d3(events: list[dict], args) -> int:
    report = analyze_page_turn_d3(events)
    print("page-turn-d3: reference (not a formal performance/usability verdict)")
    print_delivery(report["delivery"])
    print("  timing: accepted egui curl output submission; not GPU completion / OS present")
    print("  intervals: unique curl frames only; final canonical output excluded")
    def metric(value):
        return "N/A" if value is None else f"{value:.3f}"
    for operation in report["operations"]:
        print(f"  context={operation['context']} window={operation['window']} operation={operation['operation_id']} direction={operation['direction']}")
        print(f"    curl_frames={operation['curl_frames']} "
              f"accept_to_first_curl_ms={metric(operation['accept_to_first_curl_ms'])} "
              f"interval_max_ms={metric(operation['curl_interval_max_ms'])} "
              f"interval_p95_ms={metric(operation['curl_interval_p95_ms'])} "
              f"finished={operation['finished']} cancelled={operation['cancelled']} skipped={operation['skipped']} "
              f"reasons={operation['terminal_reasons']}")
    print(f"  D3 whole-log observed records: {report['d3_event_counts']}")
    print(f"  demand positions: {report['events_by_demand_position']}")
    print(f"  requested positions: {report['events_by_requested_position']}")
    print(f"  cpu pressure: {report['cpu_pressure_reasons']} blockers={report['previous_blockers']}")
    print(f"  exact preparation chains={len(report['preparation_chains'])} cancel_to_finish={report['cancel_to_finish']}")
    print(f"  native_lookup: {report['native_lookup_outcomes']}")
    print(f"  gpu_deferred: {report['gpu_deferred_reasons']}")
    print("  missing records do not prove zero work / instrumentation; preparation is not attributed to operations")
    for warning in report["warnings"]:
        print(f"  warning: {warning}")
    if args.json_out is not None:
        args.json_out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return 0


def analyze_page_turn(events: list[dict]) -> dict:
    """Group pass-through readiness events into keyboard-hold bursts.

    Runtime coalescing never uses timestamps. Timestamps are used here only to
    report the ready-to-ready intervals that were already recorded.
    """
    ready = sorted(
        (
            e for e in events
            if e.get("cat") == "fs"
            and e.get("kind") == "page_turn_ready"
            and e.get("mode") in ("pass_through", "materialized")
        ),
        key=lambda e: float(e.get("t", 0.0)),
    )
    counts = {"pass_through": 0, "materialized": 0}
    holds: list[dict] = []
    active: list[dict] = []
    active_generation = None

    def finish(complete: bool) -> None:
        nonlocal active, active_generation
        if not active:
            return
        intervals_ms = [
            (float(cur.get("t", 0.0)) - float(prev.get("t", 0.0))) * 1000.0
            for prev, cur in zip(active, active[1:])
        ]
        holds.append({
            "complete": complete,
            "events": list(active),
            "indices": [event.get("idx") for event in active],
            "pass_through": sum(
                event.get("mode") == "pass_through" for event in active
            ),
            "materialized": sum(
                event.get("mode") == "materialized" for event in active
            ),
            "intervals_ms": intervals_ms,
        })
        active = []
        active_generation = None

    for event in ready:
        mode = event["mode"]
        counts[mode] += 1
        generation = event.get("items_generation")
        if active and generation != active_generation:
            finish(False)
        if mode == "pass_through":
            if not active:
                active_generation = generation
            active.append(event)
        elif active:
            active.append(event)
            finish(True)
    finish(False)

    decisions = sorted(
        (
            e for e in events
            if e.get("cat") == "fs" and e.get("kind") == "page_turn_decision"
        ),
        key=lambda e: float(e.get("t", 0.0)),
    )
    winit_probes_by_frame: dict[int, list[dict]] = defaultdict(list)
    egui_probes_by_frame: dict[int, list[dict]] = defaultdict(list)
    for event in events:
        if event.get("cat") != "fs":
            continue
        kind = event.get("kind")
        if kind == "page_turn_winit_input":
            winit_probes_by_frame[int(event.get("frame_nr", -1))].append(event)
        elif kind == "page_turn_egui_input":
            frame = int(event.get("frame_nr", event.get("n", -1)))
            egui_probes_by_frame[frame].append(event)

    diagnostic_decisions = []
    for decision in decisions:
        frame = int(decision.get("frame_nr", decision.get("n", -1)))
        matching_edges = int(decision.get("win32_matching_page_turn_edge_count", 0))
        winit_probes = winit_probes_by_frame.get(frame, [])
        egui_probes = egui_probes_by_frame.get(frame, [])
        if matching_edges == 0 and not winit_probes and not egui_probes:
            continue
        diagnostic_decisions.append({
            "decision": decision,
            "winit_probes": winit_probes,
            "egui_probes": egui_probes,
        })
    decision_reasons = dict(Counter(
        row["decision"].get("reason", "unknown")
        for row in diagnostic_decisions
    ))

    return {
        "counts": counts,
        "holds": holds,
        "decision_reasons": decision_reasons,
        "diagnostic_decisions": diagnostic_decisions,
        "intervals_ms": [
            interval
            for hold in holds
            for interval in hold["intervals_ms"]
        ],
    }


def cmd_page_turn(events: list[dict]) -> None:
    report = analyze_page_turn(events)
    counts = report["counts"]
    print(
        "page-turn ready: "
        f"pass_through={counts['pass_through']} "
        f"materialized={counts['materialized']}"
    )
    diagnostic = report["diagnostic_decisions"]
    if diagnostic:
        reasons = " ".join(
            f"{reason}={count}"
            for reason, count in sorted(report["decision_reasons"].items())
        )
        print(f"page-turn decision reasons (input frames): {reasons}")
        signatures = Counter()
        for row in diagnostic:
            decision = row["decision"]
            winit_probes = row["winit_probes"]
            egui_probes = row["egui_probes"]
            winit_count = max(
                (int(probe.get("winit_page_turn_event_count", 0)) for probe in winit_probes),
                default=0,
            )
            winit_repeats = max(
                (int(probe.get("winit_page_turn_repeat_count", 0)) for probe in winit_probes),
                default=0,
            )
            egui_count = max(
                (int(probe.get("egui_page_turn_event_count", 0)) for probe in egui_probes),
                default=0,
            )
            egui_repeats = max(
                (int(probe.get("egui_page_turn_repeat_count", 0)) for probe in egui_probes),
                default=0,
            )
            winit_viewports = ",".join(sorted({
                str(probe.get("viewport", "?")) for probe in winit_probes
            }))
            winit_chords = ",".join(sorted({
                str(probe.get("winit_page_turn_chords", ""))
                for probe in winit_probes
                if probe.get("winit_page_turn_chords")
            }))
            egui_sources = ",".join(sorted({
                str(probe.get("source", "?")) for probe in egui_probes
            }))
            egui_chords = ",".join(sorted({
                str(probe.get("egui_page_turn_chords", ""))
                for probe in egui_probes
                if probe.get("egui_page_turn_chords")
            }))
            signature = (
                str(decision.get("reason", "unknown")),
                str(decision.get("ordinary_blocker", "none")),
                int(decision.get("win32_pending_page_turn_edge_count", 0)),
                int(decision.get("win32_pending_page_turn_repeat_count", 0)),
                int(decision.get("win32_matching_page_turn_edge_count", 0)),
                winit_count,
                winit_repeats,
                egui_count,
                egui_repeats,
                str(decision.get("win32_matching_page_turn_chords", "")),
                winit_viewports,
                winit_chords,
                egui_sources,
                egui_chords,
            )
            signatures[signature] += 1
        print("input-stage signatures:")
        print(
            " count reason / blocker | Win32 pending/repeat/matching | "
            "winit press/repeat | egui press/repeat | chords"
        )
        for signature, count in signatures.most_common():
            (reason, blocker, pending, win_repeat, matching, winit_count,
             winit_repeat, egui_count, egui_repeat, win_chords,
             winit_viewports, winit_chords, sources, egui_chords) = signature
            print(
                f" {count:>5} {reason} / {blocker} | "
                f"{pending}/{win_repeat}/{matching} | "
                f"{winit_count}/{winit_repeat} | {egui_count}/{egui_repeat} | "
                f"win32={win_chords or '-'} "
                f"winit[{winit_viewports or '-'}]={winit_chords or '-'} "
                f"egui[{sources or '-'}]={egui_chords or '-'}"
            )
    if not report["holds"]:
        print("(pass_through を含むキーリピート区間なし)")
        return

    print()
    print(f"{'hold':>4} {'status':<10} {'pass':>5} {'final':>5} {'indices':<24} ready→ready (ms)")
    print("-" * 90)
    for number, hold in enumerate(report["holds"], 1):
        status = "complete" if hold["complete"] else "incomplete"
        indices = ",".join(str(idx) for idx in hold["indices"])
        intervals = ", ".join(f"{ms:.1f}" for ms in hold["intervals_ms"]) or "-"
        print(
            f"{number:>4} {status:<10} {hold['pass_through']:>5} "
            f"{hold['materialized']:>5} {indices:<24} {intervals}"
        )

    intervals = report["intervals_ms"]
    if intervals:
        ordered = sorted(intervals)
        print()
        print(
            f"ready→ready: n={len(ordered)} min={ordered[0]:.1f} "
            f"p50={ordered[len(ordered) // 2]:.1f} max={ordered[-1]:.1f} ms"
        )


PAGE_TURN_BURST_GAP_SECS = 0.300
# How long after a hold's key-up the landing page may take to materialize (R4).
# Measured settles are 29-56ms; this is generous but bounded so a page that
# never settles still fails.
PAGE_TURN_SETTLE_WINDOW_SECS = 1.500
PAGE_TURN_BURST_GAP_EPSILON = 1e-9
PAGE_TURN_INVARIANT_SOURCES = ("final_composite", "thumbnail")


def _positive_hold_id(event: dict) -> int | None:
    for field in ("script_hold_id", "hold_id"):
        value = event.get(field)
        if isinstance(value, int) and not isinstance(value, bool) and value > 0:
            return value
    return None


def _test_script_page_hold_ids(
    events: list[dict],
) -> tuple[bool, dict[int, int]]:
    """Map page-turn event ordinals to the enclosing Down/Up hold."""
    active_hold_ids: list[int] = []
    page_hold_ids: dict[int, int] = {}
    hold_event_seen = False
    for ordinal, event in enumerate(events):
        if event.get("cat") == "test_script":
            hold_id = _positive_hold_id(event)
            if hold_id is None:
                continue
            kind = event.get("kind")
            if kind == "hold_begin":
                hold_event_seen = True
                active_hold_ids = [
                    active for active in active_hold_ids if active != hold_id
                ]
                active_hold_ids.append(hold_id)
            elif kind == "hold_end":
                hold_event_seen = True
                active_hold_ids = [
                    active for active in active_hold_ids if active != hold_id
                ]
            continue

        if (
            event.get("cat") == "fs"
            and event.get("kind") == "page_turn_ready"
        ):
            explicit = _positive_hold_id(event)
            if explicit is not None:
                page_hold_ids[ordinal] = explicit
            elif active_hold_ids:
                page_hold_ids[ordinal] = active_hold_ids[-1]
    return hold_event_seen, page_hold_ids


def analyze_test_script_input(events: list[dict]) -> dict:
    """Report synthetic-input observations without making app-side judgments."""
    frames = [
        event
        for event in events
        if event.get("cat") == "test_script"
        and event.get("kind") == "frame_input"
        and _positive_hold_id(event) is not None
    ]
    by_hold: dict[int, list[dict]] = defaultdict(list)
    for event in frames:
        by_hold[_positive_hold_id(event)].append(event)

    vibration_hold_ids: list[int] = []
    for hold_id, hold_frames in sorted(by_hold.items()):
        held_with_edge = any(
            event.get("held") is True
            and int(event.get("edge_count", 0)) > 0
            for event in hold_frames
        )
        held_without_edge = any(
            event.get("held") is True and int(event.get("edge_count", 0)) == 0
            for event in hold_frames
        )
        if held_with_edge and held_without_edge:
            vibration_hold_ids.append(hold_id)

    accumulated_frames = [
        event
        for event in frames
        if int(event.get("materialized_in_frame", 0)) > 1
    ]
    level_reads = [
        event
        for event in events
        if event.get("cat") == "test_script"
        and event.get("kind") == "level_read"
        and event.get("reader") == "Keymap::key_held_chord"
        and _positive_hold_id(event) is not None
        and isinstance(event.get("frame_nr"), int)
    ]
    level_reads_by_frame: dict[tuple[int, int], list[dict]] = defaultdict(list)
    for event in level_reads:
        level_reads_by_frame[
            (_positive_hold_id(event), int(event["frame_nr"]))
        ].append(event)
    required_level_reads = {
        (_positive_hold_id(event), int(event["frame_nr"]))
        for event in frames
        if event.get("held") is True and isinstance(event.get("frame_nr"), int)
    }
    missing_level_reads = sorted(
        pair for pair in required_level_reads if pair not in level_reads_by_frame
    )
    false_level_reads = sorted(
        pair
        for pair in required_level_reads
        if pair in level_reads_by_frame
        and not all(event.get("held") is True for event in level_reads_by_frame[pair])
    )
    level_established = (
        bool(required_level_reads)
        and not missing_level_reads
        and not false_level_reads
    )
    # A frame only absorbs several repeats when it outlasts the repeat
    # interval. A healthy fast run never produces one -- a real 2.5s hold on the
    # grid ran at ~166fps and accumulated nothing -- so demanding it everywhere
    # would report a working harness as broken. It is required only where it
    # carries meaning: a page-turn measurement, whose whole subject is the slow
    # frames of docs/display-pipeline.md 2.5.
    page_turn_measured = any(
        event.get("cat") == "fs" and event.get("kind") == "page_turn_ready"
        for event in events
    )
    failures: list[str] = []
    if not vibration_hold_ids:
        failures.append(
            "no hold observed both held=true/edge>0 and held=true/edge=0 frames"
        )
    if missing_level_reads:
        failures.append(
            "production keymap level read missing for held synthetic input frames"
        )
    if false_level_reads:
        failures.append(
            "production keymap level read returned held=false for held synthetic input frames"
        )
    # Accumulation is reported, never required. It only happens when a frame
    # outlasts the repeat interval, which is a property of how heavy the book
    # is, not of whether the harness works: a 1.6MP folder renders at ~6ms and
    # can never pile repeats up, so gating on it fails correct runs. That the
    # timeline can deliver piled-up repeats is covered by the key_input unit
    # test that advances a synthetic clock by 460ms.
    return {
        "status": "pass" if not failures else "not-established",
        "hold_ids": sorted(by_hold),
        "frame_count": len(frames),
        "vibration_hold_ids": vibration_hold_ids,
        "accumulated_frames": accumulated_frames,
        "level_read_count": len(level_reads),
        "level_established": level_established,
        "missing_level_reads": missing_level_reads,
        "false_level_reads": false_level_reads,
        "page_turn_measured": page_turn_measured,
        "failures": failures,
    }


def _print_test_script_input_report(report: dict) -> None:
    vibration = "yes" if report["vibration_hold_ids"] else "no"
    level = "yes" if report["level_established"] else "no"
    if report["accumulated_frames"]:
        accumulation = "yes"
    elif report["page_turn_measured"]:
        accumulation = "no"
    else:
        accumulation = "no (not required: no page-turn measurement)"
    print(
        "test-script input: "
        f"status={report['status']} holds={len(report['hold_ids'])} "
        f"frames={report['frame_count']} vibration={vibration} "
        f"level={level} level_reads={report['level_read_count']} "
        f"accumulation={accumulation}"
    )
    for failure in report["failures"]:
        print(f"  not-established: {failure}")


def cmd_test_script_input(events: list[dict], check: bool) -> int:
    report = analyze_test_script_input(events)
    _print_test_script_input_report(report)
    return 1 if check and report["status"] != "pass" else 0


def _hold_release_time(events: list[dict], hold_id: object) -> float | None:
    """Return when the script released the key for this hold, if it is known."""
    if hold_id is None:
        return None
    for event in events:
        if (
            event.get("cat") == "test_script"
            and event.get("kind") == "hold_end"
            and event.get("hold_id") == hold_id
        ):
            return float(event.get("t", 0.0))
    return None


def _page_turn_check_bursts(events: list[dict]) -> list[dict]:
    """Split page_turn_ready events into trace-check bursts.

    This is intentionally separate from ``analyze_page_turn``. The latter is
    the long-standing aggregation used without --check, while the invariant
    gate uses test-script hold boundaries when present. Legacy/manual logs
    retain the brief's 300 ms / items_generation boundaries.
    """
    hold_split, page_hold_ids = _test_script_page_hold_ids(events)
    ready = sorted(
        (
            (ordinal, event)
            for ordinal, event in enumerate(events)
            if event.get("cat") == "fs"
            and event.get("kind") == "page_turn_ready"
            and isinstance(event.get("idx"), int)
            and (not hold_split or ordinal in page_hold_ids)
        ),
        key=lambda item: (float(item[1].get("t", 0.0)), item[0]),
    )
    bursts: list[dict] = []
    active: list[dict] = []
    active_hold_id: int | None = None

    def finish() -> None:
        nonlocal active, active_hold_id
        if not active:
            return
        indices = [int(event["idx"]) for event in active]
        nondecreasing = all(
            previous <= current
            for previous, current in zip(indices, indices[1:])
        )
        nonincreasing = all(
            previous >= current
            for previous, current in zip(indices, indices[1:])
        )
        if nondecreasing and any(
            previous < current
            for previous, current in zip(indices, indices[1:])
        ):
            direction = "forward"
        elif nonincreasing and any(
            previous > current
            for previous, current in zip(indices, indices[1:])
        ):
            direction = "backward"
        else:
            direction = "unknown"
        bursts.append({
            "events": list(active),
            "indices": indices,
            "items_generation": active[0].get("items_generation"),
            "direction": direction,
            "start_t": float(active[0].get("t", 0.0)),
            "end_t": float(active[-1].get("t", 0.0)),
            "hold_id": active_hold_id,
            "split_mode": "hold_id" if hold_split else "time_gap",
        })
        active = []
        active_hold_id = None

    for ordinal, event in ready:
        hold_id = page_hold_ids.get(ordinal) if hold_split else None
        if active:
            gap = (
                float(event.get("t", 0.0))
                - float(active[-1].get("t", 0.0))
            )
            generation_changed = (
                event.get("items_generation")
                != active[-1].get("items_generation")
            )
            hold_changed = hold_split and hold_id != active_hold_id
            legacy_gap = not hold_split and gap > (
                PAGE_TURN_BURST_GAP_SECS + PAGE_TURN_BURST_GAP_EPSILON
            )
            if generation_changed or hold_changed or legacy_gap:
                finish()
        if not active:
            active_hold_id = hold_id
        active.append(event)
    finish()
    return bursts


def _page_turn_source_sequence(events: list[dict]) -> list[tuple[int, str]]:
    return [
        (int(event["idx"]), str(event.get("source", "?")))
        for event in events
    ]


def _nearest_page_turn_burst(
    decision: dict,
    bursts: list[dict],
) -> dict | None:
    """Find the burst that supplies context for an I5 decision."""
    decision_t = float(decision.get("t", 0.0))
    generation = decision.get("items_generation")
    candidates: list[tuple[float, dict]] = []
    for burst in bursts:
        if burst["items_generation"] != generation:
            continue
        if decision_t < burst["start_t"]:
            distance = burst["start_t"] - decision_t
        elif decision_t > burst["end_t"]:
            distance = decision_t - burst["end_t"]
        else:
            distance = 0.0
        if distance <= PAGE_TURN_BURST_GAP_SECS + PAGE_TURN_BURST_GAP_EPSILON:
            candidates.append((distance, burst))
    return min(candidates, key=lambda item: item[0])[1] if candidates else None


def _page_turn_decision_reason_for_ready(
    ready: dict,
    events: list[dict],
) -> str | None:
    """Return the closest same-page decision that explains a ready event."""
    ready_t = float(ready.get("t", 0.0))
    candidates: list[tuple[bool, float, dict]] = []
    for event in events:
        if (
            event.get("cat") != "fs"
            or event.get("kind") != "page_turn_decision"
            or event.get("idx") != ready.get("idx")
            or event.get("items_generation")
            != ready.get("items_generation")
        ):
            continue
        event_t = float(event.get("t", 0.0))
        distance = abs(ready_t - event_t)
        if distance <= PAGE_TURN_BURST_GAP_SECS + PAGE_TURN_BURST_GAP_EPSILON:
            # A decision normally precedes its ready probe. Prefer that side of
            # the timestamp when equally close synthetic or coarse logs exist.
            candidates.append((event_t > ready_t, distance, event))
    if not candidates:
        return None
    return str(min(candidates, key=lambda item: (item[0], item[1]))[2].get("reason"))


def analyze_page_turn_invariants(events: list[dict]) -> dict:
    """Check the page-turn trace invariants I1--I5 from the v2.13 brief."""
    bursts = _page_turn_check_bursts(events)

    violations: list[dict] = []
    for burst in bursts:
        burst_events = burst["events"]
        sources_by_idx: dict[int, list[str]] = defaultdict(list)
        for event in burst_events:
            sources_by_idx[int(event["idx"])].append(
                str(event.get("source", "?"))
            )

        # I1: once a page has reached final_composite, it must not regress to
        # thumbnail within the same keyboard-hold burst.
        for idx, sources in sorted(sources_by_idx.items()):
            saw_final = False
            regressed = False
            for source in sources:
                if source == "final_composite":
                    saw_final = True
                elif source == "thumbnail" and saw_final:
                    regressed = True
                    break
            if regressed:
                violations.append({
                    "id": "I1",
                    "burst": burst,
                    "idx": idx,
                    "sources": list(sources),
                })

        # I2 concerns the two explicitly named display paths. Other sources,
        # such as fs_cache, stay visible in diagnostics but are neutral here.
        invariant_source_events = [
            event
            for event in burst_events
            if event.get("source") in PAGE_TURN_INVARIANT_SOURCES
        ]
        source_counts = Counter(
            str(event["source"])
            for event in invariant_source_events
        )
        source_indices = {
            source: {
                int(event["idx"])
                for event in invariant_source_events
                if event.get("source") == source
            }
            for source in PAGE_TURN_INVARIANT_SOURCES
        }
        mixes_across_pages = any(
            final_idx != thumbnail_idx
            for final_idx in source_indices["final_composite"]
            for thumbnail_idx in source_indices["thumbnail"]
        )
        mixed_final_events = [
            event
            for event in invariant_source_events
            if event.get("source") == "final_composite"
            and any(
                int(event["idx"]) != thumbnail_idx
                for thumbnail_idx in source_indices["thumbnail"]
            )
        ]
        rendition_unavailable_exception = (
            bool(mixed_final_events)
            and all(
                _page_turn_decision_reason_for_ready(event, events)
                == "passthrough_rendition_unavailable"
                for event in mixed_final_events
            )
        )
        if mixes_across_pages and not rendition_unavailable_exception:
            violations.append({
                "id": "I2",
                "burst": burst,
                "source_counts": source_counts,
                "thumbnail_indices": [
                    int(event["idx"])
                    for event in invariant_source_events
                    if event.get("source") == "thumbnail"
                ],
            })

        # I3 applies only when the burst has an unambiguous direction.
        if burst["direction"] != "unknown":
            first_idx = burst["indices"][0]
            last_idx = burst["indices"][-1]
            present = set(burst["indices"])
            missing = sorted(
                set(range(min(first_idx, last_idx), max(first_idx, last_idx) + 1))
                - present
            )
            if missing:
                violations.append({
                    "id": "I3",
                    "burst": burst,
                    "idx": last_idx,
                    "missing_indices": missing,
                })

        # I4: the page a burst lands on must end up materialized. R4 is about
        # what happens *after* the key comes up, so the settle is looked for in
        # a window following the burst rather than inside it. Measured settles
        # land 29-56ms after release; a hold-scoped burst ends at the Up itself,
        # so requiring the last in-burst event to be materialized reports every
        # correct run as a violation.
        last_event = burst_events[-1]
        last_idx = burst["indices"][-1]
        # Ordinary moving bursts settle after key-up, so anchor their upper
        # bound there rather than at the last pass-through ready event. An
        # endpoint no-op may materialize earlier while the key is still held;
        # the lower bound at burst end accepts that structurally earlier settle.
        settle_anchor = max(
            burst["end_t"],
            _hold_release_time(events, burst.get("hold_id")) or burst["end_t"],
        )
        settled = last_event.get("mode") == "materialized" or any(
            event.get("cat") == "fs"
            and event.get("kind") == "page_turn_ready"
            and event.get("mode") == "materialized"
            and event.get("idx") == last_idx
            and event.get("items_generation") == burst["items_generation"]
            and burst["end_t"]
            <= float(event.get("t", 0.0))
            <= settle_anchor + PAGE_TURN_SETTLE_WINDOW_SECS
            for event in events
        )
        if not settled:
            violations.append({
                "id": "I4",
                "burst": burst,
                "idx": last_idx,
                "mode": str(last_event.get("mode", "?")),
            })

    # I5 is a decision-frame invariant rather than a ready-burst invariant.
    decisions = sorted(
        (
            event
            for event in events
            if event.get("cat") == "fs"
            and event.get("kind") == "page_turn_decision"
        ),
        key=lambda event: float(event.get("t", 0.0)),
    )
    for decision in decisions:
        work_admission = decision.get("ui_work_admission")
        reason = decision.get("reason")
        paint_source = decision.get("mode")
        if paint_source is None and reason in {"materialized", "pass_through"}:
            paint_source = reason
        expected_admission = {
            "materialized": "navigation_target_materialization_only",
            "pass_through": "deferred",
        }.get(paint_source)
        admission_follows_paint_source = (
            work_admission == expected_admission
            if work_admission is not None
            else decision.get("defer_ui_uploads") is True
        )
        sequence_decision = decision.get("passthrough_rendition_ready") is True
        if work_admission is not None:
            sequence_decision = (
                sequence_decision or reason == "passthrough_rendition_unavailable"
            )
        if (
            sequence_decision
            and reason != "pending_zero"
            and not admission_follows_paint_source
        ):
            violations.append({
                "id": "I5",
                "burst": _nearest_page_turn_burst(decision, bursts),
                "idx": decision.get("idx"),
                "decision": decision,
            })

    return {
        "bursts": bursts,
        "burst_split": (
            "hold_id" if _test_script_page_hold_ids(events)[0] else "time_gap"
        ),
        "violations": violations,
        "violation_counts": dict(Counter(
            violation["id"] for violation in violations
        )),
    }


def _page_turn_burst_label(burst: dict | None, fallback_event: dict) -> str:
    if burst is None:
        t = float(fallback_event.get("t", 0.0))
        idx = fallback_event.get("idx", "?")
        return f"burst t={t:.3f}..{t:.3f} unknown idx={idx}..{idx}"
    return (
        f"burst t={burst['start_t']:.3f}..{burst['end_t']:.3f} "
        f"hold_id={burst['hold_id'] if burst['hold_id'] is not None else '-'} "
        f"{burst['direction']} "
        f"idx={burst['indices'][0]}..{burst['indices'][-1]}"
    )


def _print_page_turn_sources(burst: dict | None) -> None:
    if burst is None:
        print("  source sequence: (no matching page_turn_ready burst)")
        return
    sequence = ", ".join(
        f"{idx}:{source}"
        for idx, source in _page_turn_source_sequence(burst["events"])
    )
    print(f"  source sequence: {sequence or '(none)'}")


def cmd_page_turn_check(events: list[dict]) -> int:
    # v2.13.0 does not emit page-turn events after the pass-through experiment
    # was removed. Keep invariant coverage and harness-input coverage separate:
    # this combined gate reports zero checked bursts as not exercised, while
    # the test-script-input command can validate the harness facts alone.
    report = analyze_page_turn_invariants(events)
    input_report = analyze_test_script_input(events)
    if report["burst_split"] == "hold_id":
        print(
            "page-turn burst split: hold_id "
            "(test_script Down/Up; unscoped ready ignored; "
            "items_generation boundary retained)"
        )
    else:
        print(
            "page-turn burst split: time_gap "
            f"(legacy {PAGE_TURN_BURST_GAP_SECS * 1000:.0f}ms; "
            "items_generation boundary retained)"
        )
    for violation in report["violations"]:
        invariant = violation["id"]
        burst = violation["burst"]
        fallback = (
            violation.get("decision")
            or (burst["events"][0] if burst is not None else {})
        )
        label = _page_turn_burst_label(burst, fallback)
        if invariant == "I1":
            print(
                f"I1 violation: {label} idx={violation['idx']} "
                "final_composite -> thumbnail"
            )
            print(
                f"  actual sources at idx={violation['idx']}: "
                + " -> ".join(violation["sources"])
            )
            _print_page_turn_sources(burst)
        elif invariant == "I2":
            counts = violation["source_counts"]
            thumbnail_indices = ",".join(
                str(idx) for idx in violation["thumbnail_indices"]
            )
            print(f"I2 violation: {label}")
            print(
                "  mixed sources: "
                f"final_composite x{counts['final_composite']}, "
                f"thumbnail x{counts['thumbnail']} "
                f"(thumbnail at idx={thumbnail_indices})"
            )
            _print_page_turn_sources(burst)
        elif invariant == "I3":
            missing = ",".join(
                str(idx) for idx in violation["missing_indices"]
            )
            print(f"I3 violation: {label} missing idx={missing}")
            _print_page_turn_sources(burst)
        elif invariant == "I4":
            print(
                f"I4 violation: {label} idx={violation['idx']} "
                f"ended mode={violation['mode']}"
            )
            _print_page_turn_sources(burst)
        elif invariant == "I5":
            decision = violation["decision"]
            print(
                f"I5 violation: {label} idx={violation['idx']} "
                f"decision t={float(decision.get('t', 0.0)):.3f} "
                f"reason={decision.get('reason', '?')} "
                f"defer_ui_uploads={decision.get('defer_ui_uploads', '?')} "
                f"ui_work_admission={decision.get('ui_work_admission', '?')}"
            )
            _print_page_turn_sources(burst)

    print(
        f"checked bursts={len(report['bursts'])} "
        f"violations={len(report['violations'])}"
    )
    if report["bursts"]:
        invariant_status = "fail" if report["violations"] else "pass"
    else:
        invariant_status = "not-exercised"
    print(f"page-turn invariants: status={invariant_status}")
    _print_test_script_input_report(input_report)
    return 1 if (
        report["violations"]
        or not report["bursts"]
        or input_report["status"] != "pass"
    ) else 0


# -----------------------------------------------------------------------
# priority
# -----------------------------------------------------------------------

def cmd_priority(events: list[dict]) -> None:
    """優先度違反: 可視 priority=True な thumb が未 decode のうちに、
    非 priority な thumb が先にデコード完了した件数を検出する。

    手順:
      1. thumb.enqueue イベントから idx → priority の最新状態を追跡
      2. thumb.decode_begin を時系列に並べ、同じ seq 範囲内で
         priority=False が priority=True より先に begin したケースを数える
    """
    enqueue_priority: dict[int, bool] = {}  # idx → 最新の priority
    violations: list[dict] = []

    # idx → 最後の enqueue 時刻と priority
    last_enqueue: dict[int, tuple[float, bool]] = {}
    # 現在 priority=True なキューに積まれていて未 decode_begin な idx のセット
    pending_hi: set[int] = set()

    for e in events:
        if e.get("cat") != "thumb":
            continue
        kind = e.get("kind")
        idx = e.get("idx")
        t = e.get("t", 0.0)

        if kind == "enqueue":
            pri = bool(e.get("priority", False))
            enqueue_priority[idx] = pri
            last_enqueue[idx] = (t, pri)
            if pri:
                pending_hi.add(idx)
            else:
                pending_hi.discard(idx)

        elif kind == "decode_begin":
            cur_pri = enqueue_priority.get(idx, False)
            if not cur_pri and pending_hi:
                # 高優先度が残っているのに低優先度が先に入った → 違反
                violations.append({
                    "t": t,
                    "lo_idx": idx,
                    "pending_hi": sorted(pending_hi),
                })
            pending_hi.discard(idx)  # これ以降はこの idx は処理中

        elif kind in ("decode_end", "skip"):
            pending_hi.discard(idx)

    print(f"検出された優先度違反: {len(violations)} 件")
    print()
    for v in violations[:30]:
        print(
            f"  t={v['t']:>8.3f}s  lo_idx={v['lo_idx']:>4}  "
            f"pending_hi={v['pending_hi'][:8]}{'...' if len(v['pending_hi']) > 8 else ''}"
        )
    if len(violations) > 30:
        print(f"  ... 他 {len(violations) - 30} 件")


# -----------------------------------------------------------------------
# dump <seq>
# -----------------------------------------------------------------------

def cmd_dump(events: list[dict], seq: int, include_frames: bool) -> None:
    hit = [e for e in events if e.get("seq", 0) == seq]
    if not hit:
        print(f"(seq={seq} に紐づくイベントなし)")
        return
    # 入力→描画の可読性のため frame.begin は既定で除外 (--with-frames で表示)
    filtered = [
        e for e in hit
        if include_frames or e.get("cat") != "frame"
    ]
    t0 = hit[0].get("t", 0.0)
    suppressed = len(hit) - len(filtered)
    print(f"seq={seq} イベント {len(hit)} 件  (frame.begin {suppressed} 件を非表示)")
    for e in filtered:
        dt = (e.get("t", 0.0) - t0) * 1000
        extras = {
            k: v
            for k, v in e.items()
            if k not in {"t", "tid", "cat", "kind", "key", "seq"}
        }
        extras_str = " ".join(f"{k}={v}" for k, v in extras.items())
        print(
            f"  +{dt:>7.1f}ms  [t{e.get('tid', '?'):>2}] "
            f"{e.get('cat', '?'):<6}.{e.get('kind', '?'):<14} "
            f"{fmt_key(e.get('key'), 50):<52} {extras_str}"
        )


# -----------------------------------------------------------------------
# thumbs
# -----------------------------------------------------------------------

def analyze_thumb_adjustment_frames(events: list[dict]) -> dict:
    """Session and update-frame scoped visible adjustment work; prefetch is separate."""
    session = 0
    frames: dict[tuple[int, int], list[dict]] = defaultdict(list)
    prefetch: list[dict] = []
    legacy = 0
    for event in events:
        if event.get("cat") == "session" and event.get("kind") == "start":
            session += 1
        if event.get("cat") != "thumb" or event.get("kind") != "adjustment_build":
            continue
        origin = event.get("origin")
        n = event.get("n")
        if origin == "visible" and isinstance(n, int):
            frames[(session, n)].append(event)
        elif origin == "prefetch":
            prefetch.append(event)
        else:
            legacy += 1
    return {"frames": frames, "prefetch": prefetch, "legacy": legacy}


def cmd_thumbs(events: list[dict]) -> None:
    """サムネイル decode と可視セル補正生成の時間分布を表示。"""
    # idx → 最後の priority (enqueue から取る)
    idx_priority: dict[int, bool] = {}
    buckets: dict[tuple[str, bool], list[float]] = defaultdict(list)

    for e in events:
        if e.get("cat") != "thumb":
            continue
        kind = e.get("kind")
        if kind == "enqueue":
            idx_priority[e.get("idx")] = bool(e.get("priority", False))
        elif kind == "decode_end":
            idx = e.get("idx")
            pri = idx_priority.get(idx, False)
            from_cache = bool(e.get("from_cache", False))
            ms = e.get("ms", 0.0)
            key = ("H" if pri else "L", from_cache)
            buckets[key].append(ms)

    def stats(label: str, xs: list[float]) -> None:
        if not xs:
            print(f"  {label:<28} n=0")
            return
        xs_sorted = sorted(xs)
        n = len(xs)
        p50 = xs_sorted[n // 2]
        p95 = xs_sorted[min(n - 1, int(n * 0.95))]
        print(
            f"  {label:<28} n={n:<5} "
            f"min={min(xs):>6.1f} p50={p50:>6.1f} p95={p95:>7.1f} "
            f"max={max(xs):>7.1f} ms"
        )

    print("サムネイル decode 時間分布 (priority / キャッシュ別):")
    for pri in ("H", "L"):
        for cached in (True, False):
            label = f"priority={pri}  from_cache={cached}"
            stats(label, buckets.get((pri, cached), []))

    adjustment_by_size: dict[tuple[str, int, int], list[dict]] = defaultdict(list)
    for event in events:
        if event.get("cat") == "thumb" and event.get("kind") == "adjustment_build":
            adjustment_by_size[(event.get("origin", "legacy"), event.get("width", 0), event.get("height", 0))].append(event)
    print("補正生成 (可視/先読み・画像寸法別、GPU 転送時間は含まない):")
    for (origin, width, height), rows in sorted(adjustment_by_size.items()):
        print(f"  {origin} {width}x{height}: {len(rows)} 件、total 合計={sum(row.get('total_ms', 0.0) for row in rows):.1f} ms")
        for field in ("apply_ms", "texture_ms", "total_ms"):
            stats(field, [row.get(field, 0.0) for row in rows])

    report = analyze_thumb_adjustment_frames(events)
    frame_rows = [
        (session, n, len(rows), sum(row.get("apply_ms", 0.0) for row in rows),
         sum(row.get("texture_ms", 0.0) for row in rows),
         sum(row.get("total_ms", 0.0) for row in rows))
        for (session, n), rows in report["frames"].items()
    ]
    print("可視セル補正生成の 1 フレーム合計 (同一 session / n、先読み除外):")
    stats("visible total/frame", [row[5] for row in frame_rows])
    for session, n, count, apply_ms, texture_ms, total_ms in sorted(
        frame_rows, key=lambda row: row[5], reverse=True
    )[:5]:
        print(f"  session={session} n={n} cells={count} apply={apply_ms:.1f}ms texture={texture_ms:.1f}ms total={total_ms:.1f}ms")
    print(f"  prefetch={len(report['prefetch'])} 件、旧形式/相関なし={report['legacy']} 件")


# -----------------------------------------------------------------------
# remote-page
# -----------------------------------------------------------------------

REMOTE_PAGE_STAGE_ORDER = (
    "resolve",
    "source",
    "compose",
    "trim",
    "resize",
    "jpeg",
    "total",
)


def percentile(values: list[float], quantile: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    position = max(0.0, min(float(len(ordered) - 1), (len(ordered) - 1) * quantile))
    lower = math.floor(position)
    upper = math.ceil(position)
    if lower == upper:
        return ordered[lower]
    weight = position - lower
    return ordered[lower] * (1.0 - weight) + ordered[upper] * weight


def analyze_remote_page(events: list[dict]) -> dict:
    rows = [
        event
        for event in events
        if event.get("cat") == "remote_page" and event.get("kind") == "stage"
    ]
    by_stage: dict[str, list[dict]] = defaultdict(list)
    by_stage_and_others: dict[tuple[str, int], list[dict]] = defaultdict(list)
    outcomes: Counter = Counter()
    for row in rows:
        stage = str(row.get("stage", "unknown"))
        others = int(row.get("active_others", 0))
        by_stage[stage].append(row)
        by_stage_and_others[(stage, others)].append(row)
        outcomes[(stage, str(row.get("outcome", "unknown")))] += 1
    return {
        "rows": rows,
        "by_stage": by_stage,
        "by_stage_and_others": by_stage_and_others,
        "outcomes": outcomes,
    }


def remote_page_stages(report: dict) -> list[str]:
    known = [stage for stage in REMOTE_PAGE_STAGE_ORDER if stage in report["by_stage"]]
    unknown = sorted(set(report["by_stage"]) - set(REMOTE_PAGE_STAGE_ORDER))
    return known + unknown


def remote_page_ok(rows: list[dict]) -> list[dict]:
    return [row for row in rows if row.get("outcome") in ("ok", "success")]


def fmt_stat(value: float | None) -> str:
    return "-" if value is None else f"{value:.3f}"


def cmd_remote_page(events: list[dict]) -> None:
    report = analyze_remote_page(events)
    if not report["rows"]:
        print("(remote_page.stage イベント 0 件)")
        return

    print("Remote page stages (outcome=ok; ms/MP は各イベントの値を集計):")
    print(
        f"{'stage':<10} {'n':>5} {'p50 ms':>10} {'p90 ms':>10} "
        f"{'p50 ms/MP':>12} {'p90 ms/MP':>12} {'wait p50':>10} {'wait p90':>10}"
    )
    print("-" * 88)
    for stage in remote_page_stages(report):
        rows = remote_page_ok(report["by_stage"][stage])
        durations = [float(row.get("ms", 0.0)) for row in rows]
        waits = [float(row.get("wait_ms", 0.0)) for row in rows]
        per_mpixel = [
            float(row.get("ms", 0.0)) * 1_000_000.0 / float(row["pixels"])
            for row in rows
            if float(row.get("pixels", 0.0)) > 0.0
        ]
        print(
            f"{stage:<10} {len(rows):>5} "
            f"{fmt_stat(percentile(durations, 0.5)):>10} "
            f"{fmt_stat(percentile(durations, 0.9)):>10} "
            f"{fmt_stat(percentile(per_mpixel, 0.5)):>12} "
            f"{fmt_stat(percentile(per_mpixel, 0.9)):>12} "
            f"{fmt_stat(percentile(waits, 0.5)):>10} "
            f"{fmt_stat(percentile(waits, 0.9)):>10}"
        )

    print()
    print("Stage outcomes:")
    for stage in remote_page_stages(report):
        counts = {
            outcome: count
            for (row_stage, outcome), count in report["outcomes"].items()
            if row_stage == stage
        }
        values = " ".join(f"{outcome}={count}" for outcome, count in sorted(counts.items()))
        print(f"  {stage:<10} {values}")

    print()
    print("Stage duration by active_others (outcome=ok):")
    print(
        f"{'stage':<10} {'others':>6} {'n':>5} {'p50 ms':>10} "
        f"{'p90 ms':>10} {'wait p50':>10} {'wait p90':>10}"
    )
    print("-" * 70)
    stage_rank = {stage: index for index, stage in enumerate(REMOTE_PAGE_STAGE_ORDER)}
    buckets = sorted(
        report["by_stage_and_others"].items(),
        key=lambda item: (stage_rank.get(item[0][0], len(stage_rank)), item[0][0], item[0][1]),
    )
    for (stage, others), bucket_rows in buckets:
        rows = remote_page_ok(bucket_rows)
        if not rows:
            continue
        durations = [float(row.get("ms", 0.0)) for row in rows]
        waits = [float(row.get("wait_ms", 0.0)) for row in rows]
        print(
            f"{stage:<10} {others:>6} {len(rows):>5} "
            f"{fmt_stat(percentile(durations, 0.5)):>10} "
            f"{fmt_stat(percentile(durations, 0.9)):>10} "
            f"{fmt_stat(percentile(waits, 0.5)):>10} "
            f"{fmt_stat(percentile(waits, 0.9)):>10}"
        )

    print()
    print("Instrumented lock wait by stage (outcome=ok):")
    print(f"{'stage':<10} {'n':>5} {'positive':>9} {'p50 ms':>10} {'p90 ms':>10} {'max ms':>10}")
    print("-" * 61)
    for stage in remote_page_stages(report):
        rows = remote_page_ok(report["by_stage"][stage])
        waits = [float(row.get("wait_ms", 0.0)) for row in rows]
        positive = sum(wait > 0.001 for wait in waits)
        print(
            f"{stage:<10} {len(waits):>5} {positive:>9} "
            f"{fmt_stat(percentile(waits, 0.5)):>10} "
            f"{fmt_stat(percentile(waits, 0.9)):>10} "
            f"{fmt_stat(max(waits) if waits else None):>10}"
        )


# -----------------------------------------------------------------------
# colorize / final effect
# -----------------------------------------------------------------------

def cmd_colorize(events: list[dict]) -> None:
    """final_effect_worker を解像度・カラー化設定別に集計する。"""
    rows = [
        e
        for e in events
        if e.get("cat") == "fs" and e.get("kind") == "final_effect_worker"
    ]
    if not rows:
        print("(fs.final_effect_worker イベントなし)")
        return

    has_stage_detail = any("colorize_apply_ms" in e for e in rows)
    groups: dict[tuple, list[dict]] = defaultdict(list)
    for e in rows:
        key = (
            int(e.get("w", 0)),
            int(e.get("h", 0)),
            e.get("colorize_mode", "legacy"),
            e.get("tone_method", "unknown"),
            e.get("colorize_applied", "unknown"),
            e.get("tone_radius", "unknown"),
            e.get("effective_tone_radius", "unknown"),
        )
        groups[key].append(e)

    print(f"final effect 件数: {len(rows)}")
    if not has_stage_detail:
        print(
            "注: このログには段階別フィールドがありません。"
            "worker_ms / upload_ms のみ集計します。"
        )
    print()

    for (width, height, mode, method, applied, radius, effective_radius), group in sorted(
        groups.items(),
        key=lambda item: (
            item[0][0] * item[0][1],
            str(item[0][3]),
            str(item[0][4]),
            str(item[0][5]),
        ),
    ):
        megapixels = width * height / 1_000_000.0
        prefetch_count = sum(bool(e.get("prefetch", False)) for e in group)
        complete_count = sum(bool(e.get("complete", False)) for e in group)
        print(
            f"{width}x{height} ({megapixels:.1f}MP) "
            f"mode={mode} tone={method} applied={applied} "
            f"n={len(group)} prefetch={prefetch_count} complete={complete_count} "
            f"radius={radius} effective={effective_radius}"
        )

        def show(label: str, field: str, extra_field: str | None = None) -> None:
            values = []
            for event in group:
                if field not in event:
                    continue
                value = float(event[field])
                if extra_field is not None:
                    value += float(event.get(extra_field, 0.0))
                values.append(value)
            if values:
                print(
                    f"  {label:<18} "
                    f"p50={_percentile(values, 50):7.1f}ms "
                    f"p95={_percentile(values, 95):7.1f}ms "
                    f"max={max(values):7.1f}ms"
                )

        show("worker", "worker_ms")
        if has_stage_detail:
            show("colorize total", "colorize_check_ms", "colorize_apply_ms")
            show("adjust", "adjust_ms")
            show("sharpen", "sharpen_ms")
            show("creative LUT", "creative_lut_ms")
            show("post filter", "post_filter_ms")
        show("upload/prepare", "upload_ms")
        if has_stage_detail:
            show("clamp/copy", "clamp_ms")
            show("load_texture", "load_texture_ms")
        print()


# -----------------------------------------------------------------------
# AI colorize (explicit page/request/idle identities)
# -----------------------------------------------------------------------


def analyze_ai_colorize(events: list[dict]) -> dict:
    """Describe observed AI work, joining only explicit session-local identities.

    Completion routes come from final adoption receipts, never from cache misses,
    inference timings, or nearby page events. Idle is an instrumented worker wait,
    not the gap between two inference completions (which can contain setup/I/O).
    """
    warnings = list(getattr(events, "evidence_errors", []))
    annotated = []
    display_events = []
    colorize_outputs = []
    texture_transforms = []
    session = None
    session_count = 0
    for order, event in enumerate(events):
        if (event.get("cat"), event.get("kind")) == ("session", "start"):
            session = session_count
            session_count += 1
        elif event.get("cat") == "ai_colorize":
            annotated.append((session, order, event))
        elif event.get("cat") == "fs" and event.get("kind") in ("paint", "continuous_draw"):
            display_events.append((session, order, event))
        elif (event.get("cat"), event.get("kind")) == ("fs", "final_effect_worker"):
            colorize_outputs.append((session, order, event))
        elif event.get("kind") == "lanczos_regenerate" and event.get("cat") == "gpu":
            texture_transforms.append((session, order, event))
    if annotated and any(segment is None for segment, _, _ in annotated):
        warnings.append("AI events without session.start: identities belong to a partial capture")

    def number(value):
        return float(value) if type(value) in (int, float) and math.isfinite(value) and value >= 0 else None

    def identity(value):
        return value if type(value) is int and value > 0 else None

    def timed(event):
        value = number(event.get("t"))
        return value if value is not None else math.inf

    def texture_identity(event, field="texture_id"):
        value = event.get(field)
        if isinstance(value, str) and value:
            return value
        kind = event.get("texture_kind")
        if type(value) is int and value >= 0 and kind in ("managed", "user"):
            return f"{kind.title()}({value})"
        return None

    def observation(segment, event):
        return {"session": segment, **{key: value for key, value in event.items()
                                       if key not in ("cat", "_line")}}

    def stats(values):
        return {"n": len(values), "p50_ms": percentile(values, .5),
                "p90_ms": percentile(values, .9), "p95_ms": percentile(values, .95),
                "max_ms": max(values) if values else None}

    page_kinds = {"page_request", "display_begin", "display_end", "page_complete", "submit"}
    page_auxiliary_kinds = {"cache", "display_wait", "ready_to_finish"}
    page_groups = defaultdict(list)
    unattributed = Counter()
    for segment, order, event in annotated:
        if event.get("kind") not in page_kinds | page_auxiliary_kinds:
            continue
        trace = identity(event.get("trace_id"))
        context = _context_or_window(event.get("context"))
        if trace is None or context is None:
            if event.get("kind") in page_kinds:
                unattributed[str(event.get("kind"))] += 1
            continue
        page_groups[(segment, context, trace)].append((order, event))

    pages = []
    subscribers = defaultdict(list)
    waits = []
    waits_by_route = defaultdict(list)
    waits_by_outcome = defaultdict(list)
    for (segment, context, trace), group in page_groups.items():
        group.sort(key=lambda item: (timed(item[1]), item[0]))
        rows = [event for _, event in group]
        requests = [event for event in rows if event.get("kind") == "page_request"]
        completions = [event for event in rows if event.get("kind") == "page_complete"]
        indices = {event["idx"] for event in rows if type(event.get("idx")) is int and event["idx"] >= 0}
        valid = len(requests) == 1 and len(completions) == 1 and len(indices) == 1
        if len(requests) != 1:
            warnings.append(f"Page {segment}/{context}/{trace}: expected one page_request")
        if len(completions) > 1 or len(indices) != 1:
            warnings.append(f"Page {segment}/{context}/{trace}: ambiguous completion/page identity")
        if any(number(event.get("t")) is None for event in rows):
            warnings.append(f"Page {segment}/{context}/{trace}: missing or invalid event timestamp")
        completion = completions[0] if len(completions) == 1 else {}
        route = completion.get("route", "unknown")
        outcome = completion.get("outcome", "unknown")
        request_ids = sorted({request_id for event in rows
                              if (request_id := identity(event.get("request_id"))) is not None})
        intervals = []
        opened = None
        completion_display_start = None
        for event in rows:
            if event.get("kind") == "display_begin":
                if opened is not None:
                    warnings.append(f"Page {segment}/{context}/{trace}: overlapping display intervals")
                    intervals.append({"start_t": number(opened.get("t")), "end_t": None,
                                      "ms": None, "complete": False})
                opened = event
            elif event.get("kind") == "display_end":
                intervals.append({"start_t": number(opened.get("t")) if opened else None,
                                  "end_t": number(event.get("t")),
                                  "ms": number(event.get("ms")), "complete": opened is not None})
                if opened is None:
                    warnings.append(f"Page {segment}/{context}/{trace}: display_end without begin")
                opened = None
            elif event is completion:
                completion_display_start = number(opened.get("t")) if opened else None
        if opened is not None:
            # Adoption ends the measured wait, not necessarily the display subscription.
            intervals.append({"start_t": number(opened.get("t")), "end_t": None,
                              "ms": None, "complete": False})
        display_ms = number(completion.get("display_ms"))
        page = {"session": segment, "context": context, "trace_id": trace,
                "idx": next(iter(indices)) if len(indices) == 1 else None,
                "key": completion.get("key") or next((event.get("key") for event in rows if event.get("key")), None),
                "request_ids": request_ids,
                "requested_t": number(requests[0].get("t")) if len(requests) == 1 else None,
                "completed_t": number(completion.get("t")),
                "texture_id": texture_identity(completion),
                "items_generation": completion.get("items_generation"),
                "display_requested_t": completion_display_start if display_ms is not None else None,
                "first_display_requested_t": next((number(event.get("t")) for event in rows
                                                   if event.get("kind") == "display_begin"), None),
                "first_display_t": None, "display_observation_status": "unknown", "display_observations": [],
                "route": route, "outcome": outcome, "complete": valid,
                "applied": valid and outcome == "applied" and route in ("infer", "disk", "memory"),
                "request_ms": number(completion.get("request_ms")), "display_ms": display_ms,
                "reason": completion.get("reason"), "display_intervals": intervals,
                "timeline": [observation(segment, event) for event in rows]}
        pages.append(page)
        for request_id in request_ids:
            subscribers[(segment, request_id)].append({"context": context, "trace_id": trace, "idx": page["idx"]})
        if valid and display_ms is not None:
            waits.append(display_ms)
            waits_by_route[str(route)].append(display_ms)
            waits_by_outcome[str(outcome)].append(display_ms)
    pages.sort(key=lambda page: (page["session"] if page["session"] is not None else -1,
                                 page["requested_t"] if page["requested_t"] is not None else math.inf,
                                 page["context"], page["trace_id"]))

    # These existing draw receipts have an exact bridge to the adopted source
    # texture. A repeated idx, nearby time, or a Sana digest is never a bridge.
    materials = defaultdict(list)
    for page in pages:
        if page["applied"] and isinstance(page["texture_id"], str) and page["texture_id"]:
            materials[(page["session"], page["context"], page["idx"], page["texture_id"])].append(page)
    displayed = {}
    display_unknown = Counter()
    for segment, _, event in display_events:
        context, idx = _context_or_window(event.get("context")), event.get("idx")
        texture = texture_identity(event, "source_texture_id" if "source_texture_id" in event else "texture_id")
        generation = event.get("items_generation")
        held = event.get("from_holdover") is True or event.get("source") == "holdover"
        valid_identity = (isinstance(context, str) and bool(context) and type(idx) is int and idx >= 0
                          and isinstance(texture, str) and bool(texture))
        matches = materials.get((segment, context, idx, texture), []) if valid_identity else []
        target = None
        status = "unknown_identity"
        timestamp = number(event.get("t"))
        if segment is None:
            status = "missing_session"
        elif valid_identity:
            if len(matches) > 1:
                status = "ambiguous_material"
            elif len(matches) == 1:
                candidate = matches[0]
                page_generation = candidate["items_generation"]
                if (type(generation) is not int or type(page_generation) is not int
                        or generation < 0 or page_generation < 0):
                    status = "missing_generation"
                elif generation != page_generation:
                    status = "generation_mismatch"
                elif timestamp is None or candidate["completed_t"] is None:
                    status = "missing_timestamp"
                elif timestamp < candidate["completed_t"]:
                    status = "before_completion"
                else:
                    status = "held" if held else "observed"
                    target = candidate
            else:
                status = "no_matching_completion"
        # Keep the first/last receipt and count, not thousands of continuous
        # frames. Held material is visible evidence, not a current-demand entry.
        trace = target["trace_id"] if target else None
        bucket = (segment, str(context), str(idx), str(texture), str(generation),
                  str(event.get("kind")), str(event.get("source")), held, status, trace,
                  str(event.get("paint_texture_id")), str(event.get("paint_path")))
        if bucket not in displayed:
            displayed[bucket] = {"session": segment, "context": context, "idx": idx,
                                 "texture_id": texture, "items_generation": generation,
                                 "source_texture_id": event.get("source_texture_id"),
                                 "paint_texture_id": event.get("paint_texture_id"),
                                 "paint_path": event.get("paint_path"),
                                 "kind": "display_observed", "source_kind": event["kind"],
                                 "source": event.get("source"), "held": held, "status": status,
                                 "trace_id": trace, "t": timestamp, "last_t": timestamp, "observations": 0}
        record = displayed[bucket]
        record["observations"] += 1
        if timestamp is not None:
            record["t"] = min(record["t"], timestamp) if record["t"] is not None else timestamp
            record["last_t"] = max(record["last_t"], timestamp) if record["last_t"] is not None else timestamp
        if target is None:
            display_unknown[status] += 1
    for record in displayed.values():
        if record["trace_id"] is None:
            continue
        target = materials[(record["session"], record["context"], record["idx"], record["texture_id"])][0]
        target["display_observations"].append(record)
        target["timeline"].append(dict(record))
        if record["status"] == "observed":
            previous = target["first_display_t"]
            target["first_display_t"] = min(previous, record["t"]) if previous is not None else record["t"]
            target["display_observation_status"] = "observed"
        elif target["display_observation_status"] != "observed":
            target["display_observation_status"] = "held_only"
    for page in pages:
        page["timeline"].sort(key=timed)
    if display_unknown:
        warnings.append("Some draw receipts cannot be joined uniquely by session/context/idx/source texture/generation")

    # This measures the colorization stage, not the later filters or the pixels
    # ultimately presented. Never attach legacy worker rows using idx/time alone.
    remaining_color = []
    for segment, _, event in colorize_outputs:
        row = observation(segment, event)
        samples = event.get("colorize_samples")
        samples = samples if type(samples) is int and 0 <= samples <= 65536 else None
        metrics = {}
        for field, maximum in (("colorize_mean_saturation", 255),
                               ("colorize_colored_fraction", 1),
                               ("colorize_midtone_fraction", 1)):
            value = number(event.get(field))
            metrics[field] = value if value is not None and value <= maximum else None
        measurement = ("zero_valid_samples" if samples == 0 else
                       "measured" if samples is not None and all(value is not None for value in metrics.values())
                       else "unknown")
        if measurement != "measured":
            metrics = {field: None for field in metrics}
        method = event.get("colorize_method")
        ai_state = event.get("colorize_ai_state")
        row.update(colorize_samples=samples, **metrics,
                   colorize_method=method if method in ("ai", "lut") else None,
                   colorize_ai_state=ai_state if ai_state in ("applied", "pending", "skipped", "failed", "not_applicable") else None,
                   colorize_lut_applied=event.get("colorize_lut_applied") if type(event.get("colorize_lut_applied")) is bool else None,
                   measurement_status=measurement,
                   measurement_stage="after_colorize_before_creative_lut_and_post_filter",
                   trace_id=None, page_join_status="unknown_identity")
        context = _context_or_window(event.get("colorize_context", event.get("context")))
        row["page_context"] = context
        idx, texture = event.get("idx"), texture_identity(event)
        generation = event.get("items_generation")
        valid_identity = (isinstance(context, str) and bool(context) and type(idx) is int and idx >= 0
                          and isinstance(texture, str) and bool(texture)
                          and type(generation) is int and generation >= 0)
        if segment is None:
            row["page_join_status"] = "missing_session"
        elif valid_identity:
            candidates = [page for page in materials.get((segment, context, idx, texture), [])
                          if page["items_generation"] == generation]
            # If both producers expose an additional pipeline/key identity it
            # must agree too. A Sana content digest is not a composite key.
            candidates = [page for page in candidates if all(
                field not in event or not any(field in item for item in page["timeline"])
                or all(item[field] == event[field] for item in page["timeline"] if field in item)
                for field in ("pipeline", "composite_key"))]
            row["page_join_status"] = ("matched" if len(candidates) == 1 else
                                       "ambiguous_material" if candidates else "no_matching_completion")
            if len(candidates) == 1:
                row["trace_id"] = candidates[0]["trace_id"]
        remaining_color.append(row)
    if any(row["page_join_status"] != "matched" for row in remaining_color):
        warnings.append("Remaining-color worker observations without exact session/context/idx/output texture/generation remain unjoined")

    infer_rows = []
    idle_groups = defaultdict(list)
    legacy_waits = []
    stage_rows = []
    for segment, _, event in annotated:
        kind = event.get("kind")
        if kind == "infer":
            row = observation(segment, event)
            request_id = identity(event.get("request_id"))
            row["subscribers"] = subscribers.get((segment, request_id), []) if request_id else []
            row["ms"] = number(event.get("ms"))
            row["t"] = number(event.get("t"))
            row["start_t"] = (max(0.0, row["t"] - row["ms"] / 1000.0)
                              if row["t"] is not None and row["ms"] is not None else None)
            row["start_t_basis"] = "event_t_minus_ms"
            if request_id is None or not row["subscribers"]:
                warnings.append("Inference without a matched page subscription (legacy, export, or partial capture)")
            if row["ms"] is None:
                warnings.append("Inference without a finite nonnegative duration")
            infer_rows.append(row)
        elif kind in ("worker_idle_begin", "worker_idle_end"):
            idle_id = identity(event.get("idle_id"))
            if idle_id is None:
                unattributed[str(kind)] += 1
            else:
                idle_groups[(segment, idle_id)].append(event)
        elif kind == "display_wait":
            # New traced completion receipts supersede these samples; do not count twice.
            if identity(event.get("trace_id")) is None:
                value = number(event.get("ms"))
                if value is not None:
                    legacy_waits.append(value)
        elif kind in ("session_load", "session_release", "cache"):
            stage_rows.append(observation(segment, event))
    infer_rows.sort(key=lambda row: (row["session"] if row["session"] is not None else -1,
                                    row["t"] if row["t"] is not None else math.inf))
    idle_intervals = []
    for (segment, idle_id), rows in idle_groups.items():
        begins = [event for event in rows if event.get("kind") == "worker_idle_begin"]
        ends = [event for event in rows if event.get("kind") == "worker_idle_end"]
        begin = begins[0] if len(begins) == 1 else {}
        end = ends[0] if len(ends) == 1 else {}
        start_t, end_t, duration = number(begin.get("t")), number(end.get("t")), number(end.get("ms"))
        complete = (len(begins) == len(ends) == 1 and start_t is not None
                    and end_t is not None and end_t >= start_t and duration is not None)
        if not complete:
            warnings.append("Unmatched, malformed, or open worker idle interval; duration is unknown")
        idle_intervals.append({"session": segment, "idle_id": idle_id, "start_t": start_t,
                               "end_t": end_t, "ms": duration if complete else None,
                               "state": begin.get("state", "unknown"), "reason": end.get("reason", "unknown"),
                               "request_id": end.get("request_id"), "complete": complete})
    if unattributed:
        warnings.append("Unattributed AI events lack an explicit page/idle identity; no timeline join was guessed")
    if legacy_waits:
        warnings.append("Legacy display_wait samples are unattributed and excluded from traced wait distribution")
    return {"schema": 1, "status": "reference", "event_counts": dict(Counter(str(e.get("kind")) for _, _, e in annotated)),
            "summary": {"pages": len(pages), "completed": sum(page["complete"] for page in pages),
                        "applied": sum(page["applied"] for page in pages),
                        "display_observed": sum(page["first_display_t"] is not None for page in pages),
                        "unmatched_display_observations": dict(display_unknown),
                        "routes": dict(Counter(str(page["route"]) for page in pages)),
                        "outcomes": dict(Counter(str(page["outcome"]) for page in pages)),
                        "unattributed_events": dict(unattributed)},
            "pages": pages, "infer_rows": infer_rows, "idle_intervals": idle_intervals,
            "display_observations": list(displayed.values()),
            "remaining_color": {"observations": remaining_color,
                                "measurement_statuses": dict(Counter(row["measurement_status"] for row in remaining_color)),
                                "page_join_statuses": dict(Counter(row["page_join_status"] for row in remaining_color))},
            "texture_transforms": [observation(segment, event) for segment, _, event in texture_transforms],
            "idle_distribution": stats([row["ms"] for row in idle_intervals if row["complete"]]),
            "stage_rows": stage_rows,
            "wait_distribution": {**stats(waits), "by_route": {route: stats(values) for route, values in sorted(waits_by_route.items())},
                                  "by_outcome": {outcome: stats(values) for outcome, values in sorted(waits_by_outcome.items())},
                                  "legacy_unattributed": stats(legacy_waits)},
            "warnings": list(dict.fromkeys(warnings))}


def cmd_ai_colorize(events: list[dict], json_out: Path | None = None) -> None:
    report = analyze_ai_colorize(events)
    print("ai-colorize: reference (observed adoption, inference, and explicit worker idle)")
    print(f"  pages={report['summary']['pages']} completed={report['summary']['completed']} "
          f"applied={report['summary']['applied']} display_observed={report['summary']['display_observed']} "
          f"routes={report['summary']['routes']} outcomes={report['summary']['outcomes']}")
    print("  first_display_t: exact source-texture draw receipt; held material excluded; not GPU completion / OS present")
    for page in report["pages"]:
        print(f"  page session={page['session']} context={page['context']} trace={page['trace_id']} idx={page['idx']} "
              f"requests={page['request_ids']} route={page['route']} outcome={page['outcome']} complete={page['complete']} "
              f"request_ms={fmt_stat(page['request_ms'])} display_ms={fmt_stat(page['display_ms'])} "
              f"display_requested_t={fmt_stat(page['display_requested_t'])} "
              f"first_display_requested_t={fmt_stat(page['first_display_requested_t'])} first_display_t={fmt_stat(page['first_display_t'])} "
              f"display_observation={page['display_observation_status']}")
        for event in page["timeline"]:
            print(f"    t={fmt_stat(_animation_number(event.get('t')))} {event['kind']} request_id={event.get('request_id', '-')} "
                  f"display={event.get('display', '-')} priority={event.get('priority', '-')} "
                  f"coalesced={event.get('coalesced', '-')} source={event.get('source', '-')}")
    for row in report["infer_rows"]:
        print(f"  infer session={row['session']} request_id={row.get('request_id', '-')} t={fmt_stat(row['t'])} "
              f"{row.get('w', '?')}x{row.get('h', '?')} full={row.get('full_steps', '?')} skipped={row.get('skipped_steps', '?')} "
              f"ms={fmt_stat(row['ms'])} priority={row.get('priority', 'unknown')} "
              f"queued_display={row.get('queued_display', '?')} queued_background={row.get('queued_background', '?')} "
              f"subscribers={row['subscribers']}")
    for interval in report["idle_intervals"]:
        print(f"  worker idle session={interval['session']} id={interval['idle_id']} "
              f"start={fmt_stat(interval['start_t'])} end={fmt_stat(interval['end_t'])} "
              f"ms={fmt_stat(interval['ms'])} reason={interval['reason']} complete={interval['complete']}")
    for row in report["stage_rows"]:
        if row["kind"] in ("session_load", "session_release"):
            print(f"  {row['kind']} session={row['session']} t={fmt_stat(_animation_number(row.get('t')))} "
                  f"ms={fmt_stat(_animation_number(row.get('ms')))} "
                  f"success={row.get('success', '-')} reason={row.get('reason', '-')}")
    print("  remaining color: sampled after colorize, before Creative LUT/post filter; not final painted color")
    for row in report["remaining_color"]["observations"]:
        print(f"    session={row['session']} context={row['page_context']} idx={row.get('idx', '-')} "
              f"texture={row.get('texture_id', '-')} method={row['colorize_method']} ai_state={row['colorize_ai_state']} "
              f"lut_applied={row['colorize_lut_applied']} samples={row['colorize_samples']} "
              f"measurement={row['measurement_status']} mean_saturation={fmt_stat(row['colorize_mean_saturation'])} "
              f"colored_fraction={fmt_stat(row['colorize_colored_fraction'])} "
              f"midtone_fraction={fmt_stat(row['colorize_midtone_fraction'])} page_join={row['page_join_status']}")
    for row in report["display_observations"]:
        if row["paint_path"] is not None or row["paint_texture_id"] is not None:
            print(f"  paint path={row['paint_path']} source_texture={row['texture_id']} "
                  f"paint_texture={row['paint_texture_id']} status={row['status']}")
    for row in report["texture_transforms"]:
        print(f"  lanczos session={row['session']} input_texture={row.get('input_texture_id', '-')} "
              f"output_texture={row.get('output_texture_id', '-')}")
    wait = report["wait_distribution"]
    print(f"  display wait n={wait['n']} p50={fmt_stat(wait['p50_ms'])}ms "
          f"p95={fmt_stat(wait['p95_ms'])}ms max={fmt_stat(wait['max_ms'])}ms")
    for route, values in wait["by_route"].items():
        print(f"    route={route} n={values['n']} p50={fmt_stat(values['p50_ms'])}ms "
              f"p95={fmt_stat(values['p95_ms'])}ms max={fmt_stat(values['max_ms'])}ms")
    for warning in report["warnings"]:
        print(f"  warning: {warning}")
    if json_out is not None:
        json_out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

# -----------------------------------------------------------------------
# timeline
# -----------------------------------------------------------------------


def cmd_timeline(events: list[dict], only_seq: int | None) -> None:
    try:
        import matplotlib.pyplot as plt
    except ImportError:
        print("matplotlib が未インストールです: pip install matplotlib", file=sys.stderr)
        sys.exit(1)

    # スレッド × 時刻で色分けして散布 + カテゴリ別に色
    # (ガントではなく散布 — スパン構造を正式に作ってないので)
    if only_seq is not None:
        events = [e for e in events if e.get("seq", 0) == only_seq]
        if not events:
            print(f"(seq={only_seq} のイベントなし)", file=sys.stderr)
            sys.exit(1)

    cats = sorted({e.get("cat", "?") for e in events})
    cat_color = {c: f"C{i}" for i, c in enumerate(cats)}

    fig, ax = plt.subplots(figsize=(14, 6))
    tids = sorted({e.get("tid", 0) for e in events})
    tid_y = {t: i for i, t in enumerate(tids)}

    for e in events:
        t = e.get("t", 0.0)
        y = tid_y[e.get("tid", 0)]
        cat = e.get("cat", "?")
        ax.plot(t, y, ".", color=cat_color[cat], markersize=4)

    ax.set_yticks(list(tid_y.values()))
    ax.set_yticklabels([f"t{t}" for t in tids])
    ax.set_xlabel("time (s)")
    ax.set_title(
        f"perf_events timeline"
        + (f" (seq={only_seq})" if only_seq is not None else "")
    )
    legend_handles = [
        plt.Line2D([0], [0], marker="o", linestyle="", color=cat_color[c], label=c)
        for c in cats
    ]
    ax.legend(handles=legend_handles, loc="upper right")
    ax.grid(True, axis="x", alpha=0.3)
    plt.tight_layout()
    plt.show()


# -----------------------------------------------------------------------
# nav
# -----------------------------------------------------------------------

def cmd_nav(events: list[dict]) -> None:
    """Ctrl+↑↓ ナビの区間別 wall time 統計。

    対象イベント (src/app.rs で emit):
      nav.dfs_begin / dfs_end             — DFS スレッド (UI ブロックせず)
      nav.apply_begin / apply_end         — DFS 結果の UI 適用区間
      nav.load_folder_begin / _end        — load_folder 全体 (UI ブロック)
      nav.lf_{scan,sort,dup_filter,auto_index}  — load_folder 内の小区間
      nav.sli_begin / sli_end             — start_loading_items 全体
      nav.sli_{sidecar_flush,prewarm_rating,sidecar_import,adjustment_db,
               mask_db,catalog_open,catalog_prepare,catalog_delete_missing,
               virtual_seed,video_pin_seed,
               spawn_workers,settings_save}  — 内訳
      nav.sli_catalog_load_all            — 旧版の全行読込 (別区間として比較)
      nav.close_fullscreen_begin/_end     — close_fullscreen 区間
    """
    buckets: dict[str, list[float]] = defaultdict(list)

    for e in events:
        if e.get("cat") != "nav":
            continue
        kind = e.get("kind", "")
        ms = e.get("ms")
        if kind == "startup_resolve_scan":
            for field, label in (("resolve_ms", "startup_resolve"), ("scan_ms", "startup_scan")):
                value = e.get(field)
                if isinstance(value, (int, float)) and not isinstance(value, bool):
                    buckets[label].append(float(value))
            if ms is None:
                phases = [e.get(field) for field in ("resolve_ms", "scan_ms")]
                if all(isinstance(value, (int, float)) and not isinstance(value, bool) for value in phases):
                    ms = sum(phases)
        if ms is None:
            continue
        # "dfs_end" -> "dfs" のように集約
        if kind.endswith("_end"):
            label = kind[: -len("_end")]
        else:
            label = kind
        buckets[label].append(float(ms))

    def stats(label: str, xs: list[float]) -> None:
        if not xs:
            return
        xs_sorted = sorted(xs)
        n = len(xs)
        p50 = xs_sorted[n // 2]
        p95 = xs_sorted[min(n - 1, int(n * 0.95))]
        p99 = xs_sorted[min(n - 1, int(n * 0.99))]
        print(
            f"  {label:<32} n={n:<4} min={min(xs):>6.1f} p50={p50:>6.1f} "
            f"p95={p95:>7.1f} p99={p99:>7.1f} max={max(xs):>7.1f} ms"
        )

    # 親区間 → 子区間の階層で表示する
    groups: list[tuple[str, list[str]]] = [
        ("DFS (別スレッド)", ["dfs"]),
        ("Folder open scan (worker)", ["folder_open_scan"]),
        ("Startup resolve / scan (worker)", ["startup_resolve_scan", "startup_resolve", "startup_scan"]),
        ("apply_folder_nav_result (UI)", ["apply"]),
        ("load_folder 全体 (UI)", ["load_folder"]),
        ("  load_folder 内訳", ["lf_scan", "lf_sort", "lf_dup_filter", "lf_auto_index"]),
        ("close_fullscreen (UI)", ["close_fullscreen"]),
        ("start_loading_items 全体 (UI)", ["sli"]),
        ("  sli 内訳", [
            "sli_sidecar_flush", "sli_prewarm_rating", "sli_sidecar_import",
            "sli_adjustment_db", "sli_mask_db",
            "sli_catalog_open", "sli_catalog_prepare", "sli_catalog_load_all",
            "sli_catalog_delete_missing",
            "sli_virtual_seed", "sli_video_pin_seed",
            "sli_spawn_workers", "sli_settings_save",
        ]),
    ]

    print("Ctrl+↑↓ ナビ区間の wall time:")
    for title, labels in groups:
        print(f"\n[{title}]")
        found = False
        for lab in labels:
            if buckets.get(lab):
                stats(lab, buckets[lab])
                found = True
        if not found:
            print("  (イベントなし)")

    print_startup_resolve_scans(events)

    print("\n[Folder open scan: purpose / owner / intent / auto_fs / origin / after / slideshow / rescan]")
    scan_groups: dict[tuple[str, ...], list[float]] = defaultdict(list)
    for event in events:
        if event.get("cat") != "nav" or event.get("kind") != "folder_open_scan":
            continue
        ms = event.get("ms")
        if not isinstance(ms, (int, float)) or isinstance(ms, bool):
            continue
        # Older logs and purposes without a continuation omit these extras.
        key = tuple(str(event.get(field, "-")) for field in
                    ("purpose", "owner", "intent", "auto_fs", "origin", "after", "slideshow", "rescan"))
        scan_groups[key].append(float(ms))
    for key, values in sorted(scan_groups.items()):
        stats(" / ".join(key), values)
    if not scan_groups:
        print("  (イベントなし)")

    print("\n[catalog seed の DB 読み]")
    for kind in ("sli_virtual_seed", "sli_video_pin_seed"):
        rows = [e for e in events if e.get("cat") == "nav" and e.get("kind") == kind]
        counts = [e.get("catalog_reads", e.get("reads")) for e in rows]
        counts = [n for n in counts if isinstance(n, (int, float)) and not isinstance(n, bool)]
        if counts:
            print(f"  {kind}: events={len(rows)} measured={len(counts)} reads={sum(counts):g} max={max(counts):g}")
        elif rows:
            print(f"  {kind}: events={len(rows)} (読み件数なし)")
    writebacks = [e for e in events if e.get("kind") == "virtual_writeback"]
    if writebacks:
        print("\n[virtual_writeback (worker)]")
        stats("virtual_writeback", [float(e["ms"]) for e in writebacks if isinstance(e.get("ms"), (int, float))])
        copied = sum(e.get("copied") is True for e in writebacks)
        skipped = sum(e.get("copied") is False for e in writebacks)
        print(f"  events={len(writebacks)} copied={copied} skipped={skipped} unknown={len(writebacks) - copied - skipped}")

    # DFS 由来の input_seq ごとの End-to-End レイテンシ
    # input.grid_ctrl_nav / fs_ctrl_nav から nav.apply_end までの経過
    print("\n[End-to-End: input → apply_end (同一 seq)]")
    input_t: dict[int, tuple[float, str]] = {}
    apply_end_t: dict[int, float] = {}
    for e in events:
        seq = e.get("seq", 0)
        if not seq:
            continue
        cat = e.get("cat", "")
        kind = e.get("kind", "")
        if cat == "input" and kind in ("grid_ctrl_nav", "fs_ctrl_nav"):
            input_t.setdefault(seq, (e.get("t", 0.0), kind))
        elif cat == "nav" and kind == "apply_end":
            # 同一 seq で apply が複数回走る (連鎖 DFS) 場合は最後を採用
            apply_end_t[seq] = e.get("t", 0.0)

    e2e: list[float] = []
    for seq, (t0, _) in input_t.items():
        if seq in apply_end_t:
            e2e.append((apply_end_t[seq] - t0) * 1000.0)
    if e2e:
        stats("input → apply_end (ms)", e2e)
    else:
        print("  (相関できる seq が見つからなかった — input.grid_ctrl_nav / fs_ctrl_nav と nav.apply_end の対が必要)")


# -----------------------------------------------------------------------
# startup — 起動時間のフェーズ別 breakdown
# -----------------------------------------------------------------------

def cmd_memory(events: list[dict]) -> None:
    """Core PROCESS_MEMORY_COUNTERS_EX samples; keep stage and PID visible."""
    samples = sorted(
        (e for e in events if e.get("cat") == "process_memory"),
        key=lambda e: e.get("t", 0.0),
    )
    if not samples:
        print("(process_memory イベントなし — 初回起動から --perf-log で採取してください)")
        return
    session = next((e for e in events if e.get("cat") == "session" and e.get("kind") == "start"), {})
    has_clock = "wall_unix_ms" in session and "wall_t" in session

    def utc_time(unix_ms: float) -> str:
        return datetime.fromtimestamp(unix_ms / 1000, timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")

    print("core プロセスメモリ時系列 (MiB; private = commit、pagefile = commit charge):")
    if has_clock:
        print(f"session pid={session.get('pid', '?')} wall={utc_time(session['wall_unix_ms'])} at t={session['wall_t']:.6f}s")
        if "process_start_unix_ms" in session:
            print(f"core process creation (UTC): {utc_time(session['process_start_unix_ms'])}")
    else:
        print("(UTC 対応情報なし — 旧ログは相対時刻のみ表示)")
    utc_heading = f"{'UTC':<24} " if has_clock else ""
    print(f"{utc_heading}{'t(s)':>8} {'pid':>7} {'private':>10} {'working':>10} {'peak WS':>10} {'pagefile':>10}  kind / stage")
    for event in samples:
        values = [
            f"{float(event[field]) / (1024 * 1024):10.2f}" if field in event else f"{'-':>10}"
            for field in ("private_bytes", "working_set_bytes", "peak_working_set_bytes", "pagefile_bytes")
        ]
        detail = f"{event.get('kind', '?')} / {event.get('stage', '?')}"
        if event.get("kind") == "query_failed":
            detail += f" (Win32 error={event.get('error', '?')})"
        utc_prefix = ""
        if has_clock:
            unix_ms = session["wall_unix_ms"] + (event.get("t", 0.0) - session["wall_t"]) * 1000
            utc_prefix = utc_time(unix_ms) + " "
        print(f"{utc_prefix}{event.get('t', 0.0):8.3f} {str(event.get('pid', '-')):>7} {' '.join(values)}  {detail}")


def print_startup_resolve_scans(events: list[dict]) -> None:
    """Startup resolver attempts; scan continuations keep their own rows."""
    rows = sorted(
        (e for e in events if e.get("cat") == "nav" and e.get("kind") == "startup_resolve_scan"),
        key=lambda e: e.get("t", 0.0),
    )
    if not rows:
        return
    print("\n[startup_resolve_scan (worker)]")
    print(f"{'source':<12} {'outcome':<14} {'resolve ms':>10} {'scan ms':>10} {'folders':>8} {'media':>8}")
    for event in rows:
        times = [
            f"{float(event[field]):10.1f}" if isinstance(event.get(field), (int, float)) else f"{'-':>10}"
            for field in ("resolve_ms", "scan_ms")
        ]
        print(
            f"{event.get('source', '?'):<12} {event.get('outcome', '?'):<14} {' '.join(times)} "
            f"{str(event.get('folders', '-')):>8} {str(event.get('media', '-')):>8}"
        )


def cmd_startup(events: list[dict]) -> None:
    """main() 入口から first_frame までの各フェーズ経過時間を表示する。

    emit 側 (main.rs / app.rs) から打たれるイベント:
      - data_dir_init / models_extract / susie_worker_extract /
        settings_load / load_icon / before_run_native / creator_enter /
        setup_fonts / apply_theme / app_default / creator_exit / first_frame

    `ms` はそのフェーズ単体の所要時間、`total_ms` は main() 入口からの累計。
    """
    startup_events = [e for e in events if e.get("cat") == "startup"]
    if not startup_events:
        print("(startup イベントなし — --perf-log 有効で再測定してください)")
        print_startup_resolve_scans(events)
        return

    # 出力順は emit 順を尊重する (t 昇順 = main() の実行順)
    startup_events.sort(key=lambda e: e.get("t", 0.0))

    print("起動時間フェーズ別 breakdown:")
    print(f"{'step':<26} {'phase ms':>10} {'total ms':>10}")
    print("-" * 50)
    prev_total = 0.0
    for e in startup_events:
        step = e.get("kind", "?")
        ms = e.get("ms")
        total = e.get("total_ms")
        # total_ms だけで ms がないマーカーは、差分を計算して表示する
        if ms is None and total is not None:
            ms_str = f"{total - prev_total:>10.1f}"
        elif ms is not None:
            ms_str = f"{float(ms):>10.1f}"
        else:
            ms_str = f"{'-':>10}"
        total_str = f"{float(total):>10.1f}" if total is not None else f"{'-':>10}"
        print(f"{step:<26} {ms_str} {total_str}")
        if total is not None:
            prev_total = float(total)

    # 最後の first_frame の total_ms を起動時間として明示
    final = next(
        (e for e in reversed(startup_events) if e.get("kind") == "first_frame"),
        None,
    )
    if final and final.get("total_ms") is not None:
        print()
        print(f"=> 起動から初回フレームまで: {float(final['total_ms']):.0f} ms")

    print_startup_resolve_scans(events)


# -----------------------------------------------------------------------
# pre-grid — App::update のグリッド直前区間
# -----------------------------------------------------------------------

PRE_GRID_COMPONENTS: list[tuple[str, str]] = [
    ("search_bar_ms", "render_search_bar"),
    ("favsearch_bar_ms", "render_favsearch_bar"),
    ("global_search_bar_ms", "render_global_search_bar"),
    ("tag_view_bar_ms", "render_tag_view_bar"),
    ("facet_filter_bar_ms", "render_facet_filter_bar"),
    ("details_lazy_status_bar_ms", "render_details_lazy_status_bar"),
    ("selection_info_bar_ms", "render_selection_info_bar"),
    ("folder_pane_ms", "render_folder_pane"),
    ("checked_selection_overlay_ms", "render_checked_selection_overlay"),
    ("details_column_menu_check_ms", "details_column_menu_check"),
    ("popup_wheel_suppression_ms", "suppress_popup_wheel_before_grid"),
    ("folder_pane_scroll_guard_ms", "folder_pane_scroll_guard"),
    ("process_scroll_ms", "process_scroll"),
    ("stack_reconcile_ms", "stack_reconcile_after_fullscreen_close"),
]


def cmd_pre_grid(events: list[dict], min_ms: float = 0.0) -> None:
    """ui.pre_grid_breakdown を要素別に集計する。"""
    all_samples = [
        event
        for event in events
        if event.get("cat") == "ui"
        and event.get("kind") == "pre_grid_breakdown"
    ]
    if not all_samples:
        print("(ui.pre_grid_breakdown イベントなし — --perf-log 有効で再測定してください)")
        return

    samples = [
        event
        for event in all_samples
        if float(event.get("total_ms", 0.0)) >= min_ms
    ]
    if not samples:
        print(
            f"(pre_grid total >= {min_ms:.1f}ms のイベントなし; "
            f"全イベント {len(all_samples)} 件)"
        )
        return

    totals = [float(event.get("total_ms", 0.0)) for event in samples]
    total_component_ms = sum(totals)
    print(
        f"pre_grid breakdown: frames={len(samples)} / {len(all_samples)} "
        f"(total >= {min_ms:.1f}ms)"
    )
    print(
        f"total: mean={sum(totals) / len(totals):.2f}ms "
        f"p50={_percentile(totals, 50):.2f}ms "
        f"p95={_percentile(totals, 95):.2f}ms max={max(totals):.2f}ms"
    )
    print()
    print(
        f"{'component':<42} {'n':>5} {'mean':>9} {'p50':>9} "
        f"{'p95':>9} {'max':>9} {'share':>8}"
    )
    print("-" * 102)

    rows: list[tuple[float, str, list[float]]] = []
    for field, label in PRE_GRID_COMPONENTS:
        values = [float(event[field]) for event in samples if field in event]
        if values:
            rows.append((sum(values), label, values))
    for component_sum, label, values in sorted(rows, key=lambda row: -row[0]):
        share = (
            component_sum / total_component_ms * 100.0
            if total_component_ms > 0.0
            else 0.0
        )
        print(
            f"{label:<42} {len(values):>5} "
            f"{sum(values) / len(values):>8.2f}ms "
            f"{_percentile(values, 50):>8.2f}ms "
            f"{_percentile(values, 95):>8.2f}ms "
            f"{max(values):>8.2f}ms {share:>7.1f}%"
        )

    print("\nslowest frames (top 10):")
    for event in sorted(samples, key=lambda item: -float(item.get("total_ms", 0.0)))[:10]:
        dominant = sorted(
            (
                (label, float(event[field]))
                for field, label in PRE_GRID_COMPONENTS
                if field in event
            ),
            key=lambda item: -item[1],
        )[:2]
        top = ", ".join(f"{label}={value:.2f}ms" for label, value in dominant)
        print(
            f"  n={event.get('n', '?'):>6} t={float(event.get('t', 0.0)):>8.3f}s "
            f"total={float(event.get('total_ms', 0.0)):>7.2f}ms  {top}"
        )


# -----------------------------------------------------------------------
# idle-health — 静止状態での高速 repaint / work 再投入ループ検出
# -----------------------------------------------------------------------

IDLE_HEALTH_WORK_KINDS = {
    "enqueue",
    "idle_upgrade_enqueue",
    "idle_upgrade_ineligible",
}

# A 500 ms split misses a 1.5 Hz repaint loop even though it wakes the application forever.
# Static release scenarios have no legitimate periodic work, so keep the same-reason run
# connected across gaps up to one second.
IDLE_HEALTH_REASON_STREAK_GAP_SECS = 1.0


def analyze_idle_health(
    events: list[dict],
    start_t: float,
    end_t: float,
    *,
    target_update_rate: float = 2.0,
    max_update_rate: float = 10.0,
    max_reason_streak_secs: float = 2.0,
    max_same_work: int = 3,
    max_input_events: int = 0,
    expected_pid: int | None = None,
    allow_sleeping_window: bool = False,
    require_work_key: str | None = None,
    checkpoint_id: str | None = None,
    delivery_ack: dict | None = None,
) -> dict:
    """静止測定区間を解析し、JSON 化可能な report を返す。

    App が正しく sleep すると区間内イベントが 0 件になる。通常は窓ずれと区別するため
    FAIL にし、外部 sampler が同一 process/session を検証した場合だけ
    ``allow_sleeping_window`` で明示的に許可する。
    """
    duration = end_t - start_t
    if not all(math.isfinite(value) for value in (start_t, end_t)) or duration <= 0.0:
        raise ValueError("end_t は start_t より大きくしてください")
    # 空文字はあらゆる key に部分一致するため、ゲートが常に通る「嘘の PASS」になる。
    # 判定を無効化したい場合は None を渡すこと。
    if require_work_key is not None and not require_work_key.strip():
        raise ValueError(
            "require_work_key が空です。判定を無効化するなら None を渡してください"
        )

    selected = [
        e
        for e in events
        if start_t <= float(e.get("t", 0.0)) <= end_t
    ]
    selected.sort(key=lambda e: float(e.get("t", 0.0)))

    frame_events = [
        e
        for e in selected
        if e.get("cat") == "frame" and e.get("kind") == "begin"
    ]
    tail_events = [
        e
        for e in selected
        if e.get("cat") == "ui" and e.get("kind") == "tail_repaint"
    ]
    # A passive modifier snapshot records an existing frame, not user activity.
    # Match its exact no-input shape; missing fields and wheel=0 are not evidence
    # of a heartbeat. Focus and modifier levels do not affect this classification.
    input_events = [
        e
        for e in selected
        if e.get("cat") == "input"
        and not (
            e.get("kind") == "modifier_probe"
            and e.get("trigger") == "heartbeat"
            and e.get("keys") == []
            and e.get("wheel") is False
        )
    ]

    action_counts: dict[str, int] = defaultdict(int)
    reason_counts: dict[str, int] = defaultdict(int)
    cause_counts: dict[str, int] = defaultdict(int)
    for event in tail_events:
        action_counts[str(event.get("action", "?"))] += 1
        for reason in event.get("reasons", []) or []:
            reason_counts[str(reason)] += 1
        for cause in event.get("prev_frame_causes", []) or []:
            cause_counts[str(cause)] += 1

    # 同じ理由が短い frame gap で連続する時間を測る。1 秒を超えて次の frame が来た
    # 場合は、継続 repaint ではなく sleep 後の別 run とみなす。
    active_reasons: dict[str, tuple[float, float]] = {}
    max_reason_streaks: dict[str, float] = defaultdict(float)
    for event in tail_events:
        t = float(event.get("t", 0.0))
        present = {str(reason) for reason in (event.get("reasons", []) or [])}
        for reason in list(active_reasons):
            run_start, last_t = active_reasons[reason]
            if reason not in present or t - last_t > IDLE_HEALTH_REASON_STREAK_GAP_SECS:
                max_reason_streaks[reason] = max(
                    max_reason_streaks[reason],
                    last_t - run_start,
                )
                del active_reasons[reason]
        for reason in present:
            if reason in active_reasons:
                run_start, _ = active_reasons[reason]
                active_reasons[reason] = (run_start, t)
            else:
                active_reasons[reason] = (t, t)
    for reason, (run_start, last_t) in active_reasons.items():
        max_reason_streaks[reason] = max(
            max_reason_streaks[reason],
            last_t - run_start,
        )

    work_counts: dict[tuple[str, str, str, str], int] = defaultdict(int)
    for event in selected:
        if event.get("cat") != "thumb" or event.get("kind") not in IDLE_HEALTH_WORK_KINDS:
            continue
        kind = str(event.get("kind"))
        idx = str(event.get("idx", "-"))
        key = str(event.get("key") or f"idx:{idx}")
        generation = str(event.get("items_gen", event.get("seq", 0)))
        work_counts[(kind, key, idx, generation)] += 1

    repeated_work = [
        {
            "kind": identity[0],
            "key": identity[1],
            "idx": identity[2],
            "generation": identity[3],
            "count": count,
        }
        for identity, count in sorted(
            work_counts.items(),
            key=lambda pair: (-pair[1], pair[0]),
        )
        if count > 1
    ]
    max_work_count = max(work_counts.values(), default=0)
    update_rate = len(frame_events) / duration

    failures: list[str] = []
    warnings: list[str] = []
    load_folder_events = [
        e
        for e in events
        if float(e.get("t", 0.0)) <= end_t
        and e.get("cat") == "nav"
        and e.get("kind") == "load_folder_begin"
    ]
    if load_folder_events:
        evidence_floor_t = max(
            float(event.get("t", 0.0)) for event in load_folder_events
        )
        evidence_floor_basis = "last_load_folder_begin"
    else:
        evidence_floor_t = 0.0
        evidence_floor_basis = "session_start"
    matched_evidence: list[dict] = []
    if require_work_key is not None:
        required_key = require_work_key.casefold()
        matched_evidence = [
            e
            for e in events
            if evidence_floor_t <= float(e.get("t", 0.0)) <= end_t
            and e.get("cat") == "thumb"
            and required_key in str(e.get("key") or "").casefold()
        ]
        matched_evidence.sort(key=lambda e: float(e.get("t", 0.0)))
    matched_kinds: dict[str, int] = defaultdict(int)
    for event in matched_evidence:
        matched_kinds[str(event.get("kind", "?"))] += 1

    session_events = [
        e
        for e in events
        if e.get("cat") == "session" and e.get("kind") == "start"
    ]
    matching_session_events = [
        e
        for e in session_events
        if expected_pid is not None and int(e.get("pid", -1)) == expected_pid
    ]
    failure_kinds = []

    def fail(message, kind="measurement"):
        failures.append(message)
        failure_kinds.append(kind)

    def performance_fail(message):
        fail(message, "performance")

    if expected_pid is not None and not matching_session_events:
        observed_pids = sorted(
            {int(e.get("pid", -1)) for e in session_events if "pid" in e}
        )
        fail(
            f"perf log の session PID が測定対象 PID {expected_pid} と一致しません "
            f"(observed={observed_pids})"
        )
    if not selected:
        if not allow_sleeping_window:
            fail(
                "測定区間に perf event が無く、窓ずれと sleep を区別できません"
            )
        elif expected_pid is None:
            fail(
                "空の測定区間を許可するには同一 session の expected PID が必要です"
            )
        else:
            warnings.append(
                "測定区間は完全に sleep しており perf event は 0 件です "
                "(外部 sampler が同一プロセスを確認済みとして渡した測定です)"
            )
    if require_work_key is not None:
        if not matched_evidence:
            fail(
                f'対象タイル (key に "{require_work_key}" を含む) の thumbnail work が'
                "evidence 下限から測定終了までに無く、keep 範囲へ入った証拠がありません"
            )
        elif not any(
            event.get("kind")
            in {"idle_upgrade_enqueue", "idle_upgrade_ineligible"}
            for event in matched_evidence
        ):
            warnings.append(
                "対象タイルの thumbnail work はありましたが、idle_upgrade_enqueue / "
                "idle_upgrade_ineligible が無く、アイドル高画質化パスがこのタイルを"
                "評価していません。ピン作成直後のサムネイルは "
                "from_cache=false で対象にならないため、キャッシュから読み直される状態 "
                "(アプリ再起動後など) で測り直してください"
            )
    if not any(e.get("cat") == "frame" and e.get("kind") == "begin" for e in events):
        fail("perf log に frame.begin が無く、測定が有効か確認できません")
    if not any(e.get("cat") == "ui" and e.get("kind") == "tail_repaint" for e in events):
        fail("perf log に ui.tail_repaint が無く、対応ビルドか確認できません")
    if len(input_events) > max_input_events:
        fail(
            f"測定区間に input event が {len(input_events)} 件あります "
            f"(上限 {max_input_events})"
        )
    if update_rate > max_update_rate:
        performance_fail(
            f"静止中の update rate が {update_rate:.2f}/s です "
            f"(上限 {max_update_rate:.2f}/s)"
        )
    elif update_rate > target_update_rate:
        warnings.append(
            f"静止中の update rate が目標 {target_update_rate:.2f}/s を超えています: "
            f"{update_rate:.2f}/s"
        )
    for reason, streak in sorted(max_reason_streaks.items()):
        if streak > max_reason_streak_secs:
            performance_fail(
                f"repaint reason `{reason}` が {streak:.2f}s 継続しました "
                f"(上限 {max_reason_streak_secs:.2f}s)"
            )
    if max_work_count > max_same_work:
        performance_fail(
            f"同一 thumbnail work が最大 {max_work_count} 回発生しました "
            f"(上限 {max_same_work} 回)"
        )

    top_causes = [
        {"cause": cause, "count": count}
        for cause, count in sorted(
            cause_counts.items(),
            key=lambda pair: (-pair[1], pair[0]),
        )[:10]
    ]
    delivery = validate_delivery(events, checkpoint_id=checkpoint_id, coverage_end_t=end_t,
                                 expected_pid=expected_pid, ack=delivery_ack)
    return {
        "status": "CannotJudge" if delivery["reasons"] else ("fail" if failures else "pass"),
        "delivery": delivery,
        "window": {
            "start_t": start_t,
            "end_t": end_t,
            "duration_secs": duration,
        },
        "metrics": {
            "events": len(selected),
            "frames": len(frame_events),
            "update_rate_per_sec": update_rate,
            "tail_repaint_events": len(tail_events),
            "input_events": len(input_events),
            "max_same_work": max_work_count,
            "matching_session_events": len(matching_session_events),
        },
        "thresholds": {
            "target_update_rate_per_sec": target_update_rate,
            "max_update_rate_per_sec": max_update_rate,
            "max_reason_streak_secs": max_reason_streak_secs,
            "max_same_work": max_same_work,
            "max_input_events": max_input_events,
            "expected_pid": expected_pid,
            "allow_sleeping_window": allow_sleeping_window,
            "require_work_key": require_work_key,
        },
        "setup_evidence": {
            "require_work_key": require_work_key,
            "evidence_floor_t": evidence_floor_t,
            "evidence_floor_basis": evidence_floor_basis,
            "matched_events": len(matched_evidence),
            "matched_kinds": dict(sorted(matched_kinds.items())),
            "first_match_t": (
                float(matched_evidence[0].get("t", 0.0))
                if matched_evidence
                else None
            ),
            "last_match_t": (
                float(matched_evidence[-1].get("t", 0.0))
                if matched_evidence
                else None
            ),
        },
        "action_counts": dict(sorted(action_counts.items())),
        "reason_counts": dict(sorted(reason_counts.items())),
        "max_reason_streaks_secs": dict(sorted(max_reason_streaks.items())),
        "repeated_work": repeated_work[:20],
        "top_repaint_causes": top_causes,
        "warnings": warnings,
        "failures": failures,
        "failure_kinds": failure_kinds,
    }


def cmd_idle_health(
    events: list[dict],
    start_t: float | None,
    end_t: float | None,
    window_secs: float,
    target_update_rate: float,
    max_update_rate: float,
    max_reason_streak_secs: float,
    max_same_work: int,
    max_input_events: int,
    json_out: Path | None,
    expected_pid: int | None = None,
    allow_sleeping_window: bool = False,
    require_work_key: str | None = None,
    checkpoint_id: str | None = None,
    delivery_ack: dict | None = None,
) -> int:
    if not events:
        print("ERROR: perf event が 0 件です", file=sys.stderr)
        return 2
    if end_t is None:
        checkpoints = [e for e in events if (e.get("cat"), e.get("kind")) == ("log", "drain_checkpoint")]
        end_t = float(checkpoints[-1].get("coverage_t", 0.0)) if checkpoints else max(float(e.get("t", 0.0)) for e in events)
    if start_t is None:
        start_t = max(0.0, end_t - window_secs)
    try:
        report = analyze_idle_health(
            events,
            start_t,
            end_t,
            target_update_rate=target_update_rate,
            max_update_rate=max_update_rate,
            max_reason_streak_secs=max_reason_streak_secs,
            max_same_work=max_same_work,
            max_input_events=max_input_events,
            expected_pid=expected_pid,
            allow_sleeping_window=allow_sleeping_window,
            require_work_key=require_work_key,
            checkpoint_id=checkpoint_id, delivery_ack=delivery_ack,
        )
    except ValueError as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 2

    print_delivery(report["delivery"])
    metrics = report["metrics"]
    window = report["window"]
    print("=== idle health ===")
    print(
        f"測定区間: t={window['start_t']:.3f}..{window['end_t']:.3f} "
        f"({window['duration_secs']:.2f}s)"
    )
    print(
        f"events={metrics['events']} frames={metrics['frames']} "
        f"update_rate={metrics['update_rate_per_sec']:.2f}/s "
        f"tail_repaint={metrics['tail_repaint_events']} "
        f"input={metrics['input_events']} max_same_work={metrics['max_same_work']}"
    )
    if report["action_counts"]:
        print("tail actions:")
        for action, count in report["action_counts"].items():
            print(f"  {action}: {count}")
    if report["reason_counts"]:
        print("repaint reasons (count / max streak):")
        for reason, count in report["reason_counts"].items():
            streak = report["max_reason_streaks_secs"].get(reason, 0.0)
            print(f"  {reason}: {count} / {streak:.2f}s")
    setup = report["setup_evidence"]
    if setup["require_work_key"] is not None:
        kinds = ", ".join(f"{k}={v}" for k, v in setup["matched_kinds"].items())
        print(
            f"setup evidence: key={fmt_key(setup['require_work_key'])} "
            f"floor={setup['evidence_floor_t']:.3f} "
            f"basis={setup['evidence_floor_basis']} "
            f"matched={setup['matched_events']}"
            + (f" ({kinds})" if kinds else "")
        )
    if report["repeated_work"]:
        print("repeated thumbnail work (top 20):")
        for work in report["repeated_work"]:
            print(
                f"  {work['kind']} count={work['count']} idx={work['idx']} "
                f"gen={work['generation']} key={fmt_key(work['key'])}"
            )
    for warning in report["warnings"]:
        print(f"WARNING: {warning}")
    for failure in report["failures"]:
        print(f"FAIL: {failure}")
    print(f"判定: {str(report['status']).upper()}")

    if json_out is not None:
        json_out.parent.mkdir(parents=True, exist_ok=True)
        json_out.write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        print(f"JSON report: {json_out}")
    return 2 if report["status"] == "CannotJudge" else (1 if report["failures"] else 0)


# -----------------------------------------------------------------------
# hitches — update / フレーム間隔と待ち先の区間相関
# -----------------------------------------------------------------------

def _hitch_number(event: dict, field: str) -> float | None:
    value = event.get(field)
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value) if math.isfinite(value) else None
    return None


def _hitch_interval(event: dict) -> tuple[float, float] | None:
    """Explicit times survive deferred emission; legacy spans end at event t."""
    end = _hitch_number(event, "end_t")
    if end is None:
        end = _hitch_number(event, "t")
    start = _hitch_number(event, "start_t")
    if start is None:
        ms = _hitch_number(event, "total_ms")
        if ms is None or ms < 0 or end is None:
            return None
        start = end - ms / 1000.0
    if end is None or end < start:
        return None
    return start, end


def _hitch_overlaps(a: tuple[float, float], b: tuple[float, float]) -> bool:
    return max(a[0], b[0]) < min(a[1], b[1])


def _hitch_measurements(event: dict, fields: list[str]) -> str:
    parts = []
    for field in fields:
        ms = _hitch_number(event, field + "_ms")
        if ms is None:
            continue
        cycles = _hitch_number(event, field + "_cycles")
        cycle_text = "cycles=n/a" if cycles is None else f"cycles={cycles:.0f}"
        if cycles is not None and ms > 0:
            cycle_text += f" ({cycles / ms:.0f}/ms)"
        parts.append(f"{field}={ms:.1f}ms {cycle_text}")
    return ", ".join(parts) or "(段階別フィールドなし)"


def _print_hitch_context(events: list[dict], interval: tuple[float, float]) -> None:
    logger_rows = []
    thumb_rows = []
    for event in events:
        cat_kind = (event.get("cat"), event.get("kind"))
        if cat_kind not in {("log", "slow_io"), ("thumb", "load_phases")}:
            continue
        span = _hitch_interval(event)
        if span is not None and _hitch_overlaps(span, interval):
            (logger_rows if cat_kind[0] == "log" else thumb_rows).append((event, span))
    print(f"    logger 重複区間: {len(logger_rows)} 件")
    for event, span in sorted(logger_rows, key=lambda row: row[1][0])[:10]:
        print(
            f"      [{span[0]:.3f}, {span[1]:.3f}]s "
            f"logger={event.get('logger', '?')} tid={event.get('tid', '?')} "
            f"io_owner={event.get('io_owner', 'legacy_producer')} "
            f"operation={event.get('operation', '?')} acquired_t={event.get('acquired_t', '?')} "
            f"site={event.get('call_site', '?')} "
            f"holder(snapshot)={event.get('holder_tid')}/{event.get('holder_site')} "
            + _hitch_measurements(event, ["wait", "hold", "write", "flush", "auxiliary", "rotation", "diagnostics"])
        )
    if logger_rows:
        print("      write/flush/auxiliary は hold の内訳。holder は best-effort snapshot。writer I/O重複はUIの待機を意味しません。")
    print(f"    thumb.load_phases 重複区間: {len(thumb_rows)} 件")
    for event, span in sorted(thumb_rows, key=lambda row: -(row[1][1] - row[1][0]))[:10]:
        print(
            f"      [{span[0]:.3f}, {span[1]:.3f}]s tid={event.get('tid', '?')} "
            f"idx={event.get('idx', '?')} key={fmt_key(event.get('key'))} "
            + _hitch_measurements(event, [
                "total", "decode", "display", "send_display", "cache_encode",
                "cache_save", "cache_map", "offer_raster", "stats", "normal_log", "perf_log",
                "prefill_db", "unaccounted",
            ])
        )
        raw_async_ms = _hitch_number(event, "raw_async_decode_ms")
        if raw_async_ms is not None:
            print(
                f"        区間外: raw_async_decode={raw_async_ms:.1f}ms "
                "(先行する executor 待機/現像; 上記の区間・total・cycles に含まない)"
            )
    if thumb_rows:
        print("      prefill_db は offer_raster の内訳 (重複加算しない)。区間重複だけでは待ち先は確定しない。")


def cmd_hitches(events: list[dict], threshold_ms: float) -> None:
    """Correlate wall time / cycles by frame n and intervals, not JSONL order."""
    dropped = sum(
        _hitch_number(e, "count") or 0 for e in events
        if e.get("cat") == "log" and e.get("kind") == "diagnostic_dropped"
    )
    if dropped:
        print(f"logger 診断欠落: {dropped:.0f} 件 (queue 競合/飽和等、待ち先の証拠は不完全)")
    frames = sorted(
        [e for e in events if e.get("cat") == "frame" and e.get("kind") == "begin"
         and _hitch_number(e, "t") is not None],
        key=lambda e: e["t"],
    )
    gaps = [(previous["t"], current["t"]) for previous, current in zip(frames, frames[1:])
            if (current["t"] - previous["t"]) * 1000.0 >= threshold_ms]
    print(f"フレーム数: {len(frames)}  間隔 >= {threshold_ms}ms のヒッチ: {len(gaps)} 件")
    if len(frames) < 2:
        print("(frame.begin が 2 件未満)")
    if gaps:
        gap_ms = sorted((end - start) * 1000.0 for start, end in gaps)
        n = len(gap_ms)
        print(
            f"ヒッチ間隔: min={min(gap_ms):.1f} p50={gap_ms[n // 2]:.1f} "
            f"p95={gap_ms[min(n - 1, int(n * 0.95))]:.1f} max={max(gap_ms):.1f} ms"
        )
    nav_ends = [e for e in events if e.get("cat") == "nav" and e.get("kind", "").endswith("_end")]
    print("\n最も大きいヒッチ 10 件:")
    for start, end in sorted(gaps, key=lambda row: -(row[1] - row[0]))[:10]:
        nearby = [e for e in nav_ends if start - 0.5 <= e.get("t", 0.0) <= end]
        nearby.sort(key=lambda e: -float(e.get("ms", 0.0)))
        tags = [f"{e.get('kind')}={float(e.get('ms', 0.0)):.1f}ms" for e in nearby[:3]]
        tags_str = ", ".join(tags) if tags else "(nav イベントなし)"
        print(f"  [{start:.3f}, {end:.3f}]s gap={(end - start) * 1000.0:.1f}ms 直前 nav: {tags_str}")
        _print_hitch_context(events, (start, end))

    inner_updates = [e for e in events if e.get("cat") == "ui" and e.get("kind") == "update_breakdown"]
    outer_updates = []
    # The current begin reports the previous outer App::update, including work
    # outside update_frame and end-of-frame perf writes. Keep the previous n;
    # an inner breakdown measures only a portion of that same update.
    for previous, current in zip(frames, frames[1:]):
        ms = _hitch_number(current, "prev_update_ms")
        if ms is not None:
            start = _hitch_number(current, "prev_update_start_t")
            end = _hitch_number(current, "prev_update_end_t")
            approximate = start is None or end is None or end < start
            if approximate:
                # Legacy/missing endpoints: begin.t is recorded after update
                # starts, so this fallback and its overlap evidence are approximate.
                start, end = previous["t"], previous["t"] + ms / 1000.0
            outer_updates.append({
                "n": previous.get("n"), "start_t": start,
                "end_t": end, "total_ms": ms,
                "total_cycles": current.get("prev_update_cycles"),
                "outside_ms": current.get("prev_outside_ms"),
                "interval_approximate": approximate,
            })
    outer_by_number = {e["n"]: e for e in outer_updates if e.get("n") is not None}
    inner_numbers = {e["n"] for e in inner_updates if e.get("n") is not None}
    updates = [
        {"inner": e, "outer": outer_by_number.get(e.get("n"))}
        for e in inner_updates
    ]
    updates.extend(
        {"inner": None, "outer": e}
        for e in outer_updates if e.get("n") is None or e["n"] not in inner_numbers
    )

    def update_ms(row: dict) -> float:
        return max(
            (_hitch_number(e, "total_ms") or 0)
            for e in (row["outer"], row["inner"]) if e is not None
        )

    slow_updates = [row for row in updates if update_ms(row) >= threshold_ms]
    print(f"\nupdate >= {threshold_ms}ms: {len(slow_updates)} 件 (上位 10 件)")
    if not updates:
        print("  (update 計測なし: フレーム間隔は idle/present 等も含む)")
    subevents = [e for e in events if e.get("cat") == "ui"
                 and e.get("kind") == "other_worker_polls_breakdown"]
    for row in sorted(slow_updates, key=lambda row: -update_ms(row))[:10]:
        outer, inner = row["outer"], row["inner"]
        event = outer if outer is not None else inner
        span = _hitch_interval(event)
        span_text = f"[{span[0]:.3f}, {span[1]:.3f}]s" if span else "[区間不明]"
        scope = "outer App::update" if outer is not None else "inner update_frame のみ (部分計測; outer 未計測)"
        if outer is not None and outer["interval_approximate"]:
            scope += "; 区間と logger/thumb 重複判定は概算 (frame.begin 起点)"
        print(f"  n={event.get('n', '?')} {span_text} " + _hitch_measurements(event, ["total"]) + f" ({scope})")
        if outer is not None and _hitch_number(outer, "outside_ms") is not None:
            print("    フレーム間の update 外: " + _hitch_measurements(outer, ["outside"]))
        if outer is not None and inner is not None:
            inner_span = _hitch_interval(inner)
            inner_text = f"[{inner_span[0]:.3f}, {inner_span[1]:.3f}]s" if inner_span else "[区間不明]"
            print("    inner update_frame " + inner_text + " " + _hitch_measurements(inner, ["total"]))
        stage_event = inner if inner is not None else {}
        stages = [field[:-3] for field in stage_event if field.endswith("_ms") and field != "total_ms"]
        stages.sort(key=lambda field: -(_hitch_number(stage_event, field + "_ms") or 0))
        print("    update 段 (上位 3): " + _hitch_measurements(stage_event, stages[:3]))
        matching = [e for e in subevents if event.get("n") is not None and e.get("n") == event["n"]]
        if not matching:
            print("    (other_worker_polls 内訳なし: 旧ログまたは未計測)")
        for detail in matching:
            detail_span = _hitch_interval(detail)
            detail_text = f"[{detail_span[0]:.3f}, {detail_span[1]:.3f}]s " if detail_span else ""
            print("    other_worker_polls " + detail_text + _hitch_measurements(detail, [
                "total", "details_meta", "global_search_events", "search_debounce",
                "prepared_adoption", "tag_prewarm", "video_pin_fetch", "other",
            ]))
            print("      UI 段は排他的計測 (tag_prewarm/video_pin_fetch も独立、重複なし)。")
        if span:
            _print_hitch_context(events, span)

    timestamps = sorted({e["t"] for e in events if _hitch_number(e, "t") is not None})
    log_gaps = [(start, end) for start, end in zip(timestamps, timestamps[1:])
                if (end - start) * 1000.0 >= threshold_ms]
    print(f"\n全カテゴリイベント時刻の空白 >= {threshold_ms}ms: {len(log_gaps)} 件 (上位 10 件)")
    for start, end in sorted(log_gaps, key=lambda row: -(row[1] - row[0]))[:10]:
        print(f"  [{start:.3f}, {end:.3f}]s gap={(end - start) * 1000.0:.1f}ms")
    print(
        "注: 空白/同時停止だけでは OS paging・プロセス停止・logger 待ちを断定できない。"
        "未計装/idle/遅延記録もあり、待機スタック・ディスク I/O・hard fault は OS trace で確認する。"
    )


# -----------------------------------------------------------------------
# spike-context -- native presenter spike の前後イベントを見る
# -----------------------------------------------------------------------

def _percentile(values: list[float], pct: float) -> float:
    """単純な百分位 (リスト未ソート可、pct=50 なら中央値)。"""
    if not values:
        return 0.0
    s = sorted(values)
    if len(s) == 1:
        return s[0]
    rank = (pct / 100.0) * (len(s) - 1)
    lo = int(rank)
    hi = min(lo + 1, len(s) - 1)
    frac = rank - lo
    return s[lo] * (1.0 - frac) + s[hi] * frac


def cmd_av_drift(events: list[dict], plot: bool) -> None:
    """A/V sync drift 解析。

    対象イベント:
      video.av_drift                  — drift サンプル (1Hz + edge)
      video.norm_apply_begin/_end     — Norm 操作の前後 snapshot
      audio_out.snapshot              — pump 1Hz: underrun_active / silence_ms_last_sec
      audio_out.underrun_begin/_end   — silence 区間の begin/end edge
      audio_out.audio_pts_jump        — 大ジャンプ (>5ms or cap 乖離)
      audio_out.buffer_clear          — clear_audio_output_buffer (Norm/seek/etc)

    判定基準は **時系列対応**を主とする:
      norm_apply_begin → audio_out.buffer_clear → underrun_begin → underrun_end →
      audio_out.audio_pts_jump がこの順で並ぶか確認する。
    """
    # drift sample: (t, drift_ms, av_offset_ms_or_None, audio_lead_ms, big_edge)
    drifts: list[tuple[float, float, float | None, float, bool]] = []
    snapshots: list[tuple[float, bool, float, float]] = []  # (t, underrun, silence_ms, processed)
    underrun_begins: list[float] = []
    underrun_ends: list[float] = []
    pts_jumps: list[tuple[float, float, float]] = []  # (t, requested_delta_ms, applied_delta_ms)
    buffer_clears: list[tuple[float, float, float, float]] = []  # (t, processed, raw, tx_queued)
    norm_begins: list[tuple[float, str, float]] = []  # (t, reason, gain_db)
    norm_ends: list[tuple[float, float]] = []  # (t, now)

    # ログ schema 判定 (Codex P3 ① 反映): `av_offset_ms` キーが av_drift event に
    # 一度も現れなければ legacy log (新メトリクス導入前のビルドで取得)。
    # 新ログでは audio inactive 区間の av_offset_ms は明示的に `null` として出るので、
    # キー存在の有無で legacy / 新を区別できる。
    has_av_offset_field = False
    has_audio_lead_field = False

    for e in events:
        t = e.get("t", 0.0)
        cat = e.get("cat", "")
        kind = e.get("kind", "")
        if cat == "video" and kind == "av_drift":
            if "av_offset_ms" in e:
                has_av_offset_field = True
            if "audio_lead_ms" in e:
                has_audio_lead_field = True
            offset_raw = e.get("av_offset_ms")
            offset = (
                float(offset_raw)
                if isinstance(offset_raw, (int, float))
                else None
            )
            drifts.append(
                (
                    t,
                    float(e.get("drift_ms", 0.0)),
                    offset,
                    float(e.get("audio_lead_ms", 0.0)),
                    bool(e.get("big_edge", False)),
                )
            )
        elif cat == "video" and kind == "norm_apply_begin":
            norm_begins.append(
                (t, str(e.get("reason", "?")), float(e.get("gain_db", 0.0)))
            )
        elif cat == "video" and kind == "norm_apply_end":
            norm_ends.append((t, float(e.get("now", 0.0))))
        elif cat == "audio_out" and kind == "snapshot":
            snapshots.append(
                (
                    t,
                    bool(e.get("underrun_active", False)),
                    float(e.get("silence_ms_last_sec", 0.0)),
                    float(e.get("processed_secs", 0.0)),
                )
            )
        elif cat == "audio_out" and kind == "underrun_begin":
            underrun_begins.append(t)
        elif cat == "audio_out" and kind == "underrun_end":
            underrun_ends.append(t)
        elif cat == "audio_out" and kind == "audio_pts_jump":
            pts_jumps.append(
                (
                    t,
                    float(e.get("requested_delta_ms", 0.0)),
                    float(e.get("applied_delta_ms", 0.0)),
                )
            )
        elif cat == "audio_out" and kind == "buffer_clear":
            buffer_clears.append(
                (
                    t,
                    float(e.get("processed_secs_before", 0.0)),
                    float(e.get("raw_pending_secs_before", 0.0)),
                    float(e.get("audio_tx_queued_before", 0.0)),
                )
            )

    # ── テキスト統計 ──
    legacy_log = (not has_av_offset_field) and (not has_audio_lead_field) and bool(drifts)
    if drifts:
        drift_values = [d[1] for d in drifts]
        offset_values = [d[2] for d in drifts if d[2] is not None]
        lead_values = [d[3] for d in drifts]

        print("=== A/V 同期 統計 ===")
        print(f"  サンプル数: {len(drifts)}")
        print(f"  期間:       t={drifts[0][0]:.2f}s 〜 t={drifts[-1][0]:.2f}s")
        if legacy_log:
            print(
                "  schema:     LEGACY (av_offset_ms / audio_lead_ms 未記録のビルドで取得)"
            )
            print(
                "              -> A/V offset / audio lead は表示できない。代わりに"
                " audio_pts_jump の `requested_delta_ms` を見ること"
            )
        print()

        # PRIMARY: av_offset_ms = video_pts − audio_audible_pts (= 体感の音映像差)
        # 注: legacy log では offset_values が空、audio_lead_ms が全て 0 になる。
        if legacy_log:
            print("  >>A/V offset / audio lead: 旧 schema のため未記録")
        elif offset_values:
            abs_off = [abs(v) for v in offset_values]
            print("  >>A/V offset (= ユーザー体感の音映像差、video_pts − audio_audible_pts)")
            print(
                f"    範囲:  min={min(offset_values):+.1f}ms  max={max(offset_values):+.1f}ms"
                f"  mean={sum(offset_values)/len(offset_values):+.1f}ms"
            )
            print(
                f"    |off|: p50={_percentile(abs_off, 50):.1f}"
                f"  p95={_percentile(abs_off, 95):.1f}"
                f"  p99={_percentile(abs_off, 99):.1f}"
                f"  max={max(abs_off):.1f}ms"
            )
            # 1 秒超のズレが続いている期間を検出 (= バグ濃厚)
            long_desync = [(t, off) for t, _, off, _, _ in drifts if off is not None and abs(off) > 1000.0]
            if long_desync:
                print(
                    f"    ! |offset| > 1000ms が {len(long_desync)} サンプル"
                    f" (= 体感で明確にズレているはず)"
                )
                for t, off in long_desync[:5]:
                    print(f"      t={t:>8.2f}s  offset={off:+8.1f}ms")
                if len(long_desync) > 5:
                    print(f"      ... (+{len(long_desync) - 5} 件省略)")
        else:
            print("  >>A/V offset: (audio inactive 区間のみ - 動画 only か音声起動失敗)")
        print()

        # SECONDARY: audio_lead_ms = audio_audible_pts − master_clock (= clock 乖離)
        if not legacy_log:
            abs_lead = [abs(v) for v in lead_values]
            print("  >>audio lead (= audio が master clock から先行している量、post-apply)")
            print(
                f"    範囲:  min={min(lead_values):+.1f}ms  max={max(lead_values):+.1f}ms"
                f"  mean={sum(lead_values)/len(lead_values):+.1f}ms"
            )
            print(
                f"    |lead|: p50={_percentile(abs_lead, 50):.1f}"
                f"  p95={_percentile(abs_lead, 95):.1f}"
                f"  p99={_percentile(abs_lead, 99):.1f}"
                f"  max={max(abs_lead):.1f}ms"
            )
            big_lead = [(t, l) for t, _, _, l, _ in drifts if abs(l) > 100.0]
            if big_lead:
                print(
                    f"    ! |lead| > 100ms が {len(big_lead)} サンプル"
                    f" (= clock が audio に追従できていない可能性)"
                )
            print()

        # TERTIARY: video pacing health (av_drift_ms = video_pts − master_clock)
        abs_drift = [abs(v) for v in drift_values]
        print("  >>video pacing (= video_pts − master_clock、video が clock に追従しているか)")
        print(
            f"    |drift|: p50={_percentile(abs_drift, 50):.2f}"
            f"  p95={_percentile(abs_drift, 95):.2f}"
            f"  p99={_percentile(abs_drift, 99):.2f}"
            f"  max={max(abs_drift):.2f}ms"
        )
        big_edges = [d for d in drifts if d[4]]
        if big_edges:
            print(f"    big_edge: {len(big_edges)} 件 (= 体感 |offset|>30ms にしきい値跨ぎ)")
            for t, drift, off, lead, _ in big_edges[:10]:
                off_str = f"{off:+.1f}" if off is not None else "n/a"
                print(
                    f"      t={t:>8.2f}s  offset={off_str}ms"
                    f"  lead={lead:+.1f}ms  drift={drift:+.2f}ms"
                )
        print()
    else:
        print("(video.av_drift イベントなし — perf-log 取得時に動画再生していなかった可能性)")
        print()

    # ── underrun 区間 ──
    if underrun_begins or underrun_ends:
        print("=== underrun 区間 (audio_out.underrun_begin / underrun_end) ===")
        # begin/end をペアリング (begin の後に最初に来る end を相方とする)
        ends_iter = iter(sorted(underrun_ends))
        next_end: float | None = next(ends_iter, None)
        rows: list[tuple[float, float, float]] = []
        for b in sorted(underrun_begins):
            while next_end is not None and next_end < b:
                next_end = next(ends_iter, None)
            if next_end is None:
                rows.append((b, float("nan"), float("nan")))
            else:
                duration_ms = (next_end - b) * 1000.0
                rows.append((b, next_end, duration_ms))
                next_end = next(ends_iter, None)
        for begin, end, dur in rows[:20]:
            if isinstance(end, float) and end != end:  # NaN check
                print(f"  begin={begin:>8.2f}s  end=(none)")
            else:
                print(f"  begin={begin:>8.2f}s  end={end:>8.2f}s  duration={dur:>6.1f}ms")
        if len(rows) > 20:
            print(f"  ... (+{len(rows) - 20} 件省略)")
        print()
    else:
        print("(audio_out.underrun_begin/end イベントなし — silence 区間検出なし)")
        print()

    # ── audio_pts_jump 一覧 ──
    if pts_jumps:
        print("=== audio_pts_jump (requested_delta vs applied_delta、cap 検出含む) ===")
        for t, req, applied in pts_jumps[:20]:
            cap_diverge = abs(req - applied) > 1.0
            mark = "  [CAP]" if cap_diverge else ""
            print(
                f"  t={t:>8.2f}s  requested={req:+8.2f}ms  applied={applied:+8.2f}ms{mark}"
            )
        if len(pts_jumps) > 20:
            print(f"  ... (+{len(pts_jumps) - 20} 件省略)")
        print()
    else:
        print("(audio_out.audio_pts_jump イベントなし)")
        print()

    # ── buffer_clear 一覧 ──
    if buffer_clears:
        print("=== audio_out.buffer_clear ===")
        for t, processed, raw, tx in buffer_clears[:20]:
            print(
                f"  t={t:>8.2f}s  processed={processed:>5.3f}s  raw_pending={raw:>5.3f}s"
                f"  audio_tx_queued={tx:>5.3f}s"
            )
        if len(buffer_clears) > 20:
            print(f"  ... (+{len(buffer_clears) - 20} 件省略)")
        print()

    # ── Norm 操作一覧 ──
    if norm_begins or norm_ends:
        print("=== Norm 操作 (video.norm_apply_begin / norm_apply_end) ===")
        for t, reason, gain in norm_begins[:30]:
            print(f"  begin t={t:>8.2f}s  reason={reason:>12}  gain_db={gain:+5.2f}")
        if len(norm_begins) > 30:
            print(f"  ... (+{len(norm_begins) - 30} 件省略)")
        print()

    # ── matplotlib プロット (オプション) ──
    if not plot:
        print("(--plot を付けると drift / underrun / norm を時系列グラフで表示)")
        return

    try:
        import matplotlib.pyplot as plt
    except ImportError:
        print("matplotlib が未インストールです: pip install matplotlib", file=sys.stderr)
        return

    if not drifts:
        print("(プロット対象なし)")
        return

    fig, ax = plt.subplots(figsize=(14, 6))
    times = [d[0] for d in drifts]
    drift_ms = [d[1] for d in drifts]
    offset_ms = [d[2] if d[2] is not None else float("nan") for d in drifts]
    lead_ms = [d[3] for d in drifts]
    ax.plot(
        times,
        offset_ms,
        color="tab:cyan",
        linewidth=1.4,
        label="A/V offset = video − audio (ms)",
    )
    ax.plot(
        times,
        lead_ms,
        color="tab:orange",
        linewidth=0.9,
        alpha=0.7,
        label="audio lead = audio − master_clock (ms)",
    )
    ax.plot(
        times,
        drift_ms,
        color="tab:gray",
        linewidth=0.6,
        alpha=0.5,
        label="video pacing = video − master_clock (ms)",
    )
    ax.axhline(0.0, color="gray", linestyle=":", linewidth=0.5)
    ax.set_xlabel("time (s)")
    ax.set_ylabel("ms (signed)")
    ax.set_title("A/V sync over time (offset = perceived A/V mismatch)")

    # underrun 区間を橙色背景で
    ends_sorted = sorted(underrun_ends)
    ends_iter = iter(ends_sorted)
    next_end = next(ends_iter, None)
    for b in sorted(underrun_begins):
        while next_end is not None and next_end < b:
            next_end = next(ends_iter, None)
        end = next_end if next_end is not None else times[-1]
        ax.axvspan(b, end, alpha=0.2, color="orange", label="_underrun")
        if next_end is not None:
            next_end = next(ends_iter, None)

    # norm_apply_begin を縦線で
    for t, reason, _ in norm_begins:
        ax.axvline(t, color="tab:green", linestyle="--", linewidth=0.7, alpha=0.7)
        ax.text(t, ax.get_ylim()[1] * 0.95, f"norm:{reason}", rotation=90, fontsize=7,
                verticalalignment="top")

    # audio_pts_jump をマーカーで
    if pts_jumps:
        ax.scatter(
            [j[0] for j in pts_jumps],
            [0.0] * len(pts_jumps),
            marker="x",
            color="tab:red",
            s=40,
            label="pts_jump",
        )

    ax.grid(True, alpha=0.3)
    ax.legend(loc="upper left")
    plt.tight_layout()
    plt.show()


def _compact_event(e: dict) -> str:
    cat = e.get("cat", "?")
    kind = e.get("kind", "?")
    t = float(e.get("t", 0.0) or 0.0)
    line = int(e.get("_line", 0) or 0)
    parts = [f"L{line}", f"t={t:.3f}", f"{cat}/{kind}"]
    for key in (
        "pts",
        "path",
        "queue_len",
        "copy_ms",
        "keyed_mutex_ms",
        "keyed_mutex_acquire_ms",
        "keyed_mutex_cast_ms",
        "fence_wait_ms",
        "open_shared_ms",
        "copy_call_ms",
        "total_ms",
        "present_waitable_ms",
        "present_call_ms",
        "present_ms",
        "sync_interval",
        "late_ms",
        "gap_ms",
        "pool_len",
        "shared_handle",
        "dropped_full",
        "scale_ms",
        "decode_wait_ms",
        "send_wait_ms",
    ):
        if key in e:
            value = e.get(key)
            if isinstance(value, float):
                parts.append(f"{key}={value:.3f}")
            else:
                parts.append(f"{key}={value}")
    return "  ".join(parts)


def cmd_spike_context(
    events: list[dict],
    metric: str,
    threshold_ms: float,
    window_ms: float,
    limit: int,
    all_events: bool,
) -> None:
    spikes = [
        e
        for e in events
        if e.get("cat") == "native_presenter"
        and e.get("kind") == "fullscreen_present"
        and isinstance(e.get(metric), (int, float))
        and float(e.get(metric, 0.0)) >= threshold_ms
    ]
    spikes.sort(key=lambda e: float(e.get(metric, 0.0)), reverse=True)
    if limit > 0:
        spikes = spikes[:limit]

    print(
        f"native_presenter/fullscreen_present spikes: metric={metric} "
        f">= {threshold_ms:.1f}ms, window=+/-{window_ms:.0f}ms, count={len(spikes)}"
    )
    if not spikes:
        return

    window_s = window_ms / 1000.0
    relevant_cats = {"native_presenter", "video", "demux", "ui"}
    relevant_ui_kinds = {"frame_gap", "slow_frame_breakdown"}
    for i, spike in enumerate(spikes, 1):
        t0 = float(spike.get("t", 0.0) or 0.0)
        lo = t0 - window_s
        hi = t0 + window_s
        context = []
        for e in events:
            t = float(e.get("t", 0.0) or 0.0)
            if not (lo <= t <= hi):
                continue
            if not all_events:
                cat = e.get("cat")
                kind = e.get("kind")
                if cat not in relevant_cats:
                    continue
                if cat == "ui" and kind not in relevant_ui_kinds:
                    continue
            context.append(e)

        print()
        print(f"#{i} spike")
        print(_compact_event(spike))
        print(f"context events: {len(context)}")
        for e in context:
            marker = ">>" if e is spike else "  "
            print(f"{marker} {_compact_event(e)}")


# -----------------------------------------------------------------------
# main
# -----------------------------------------------------------------------

def cmd_scroll(events: list[dict]) -> None:
    """scroll_settle / visible_thumb_first_ready / visible_thumb_all_ready を join して
    可視サムネ表示の latency を集計する。

    出力:
      seq, t_rel, visible_first_idx, target_count (completion endpoint 時点), already_loaded,
      first_ready_ms, all_ready_ms, pool snapshot 抜粋
    """
    if not events:
        print("(イベント 0 件)")
        return
    t0 = min(e.get("t", 0.0) for e in events)

    # settle / first_ready / all_ready を seq でインデックス化
    settles: dict[int, dict] = {}
    firsts: dict[int, dict] = {}
    alls: dict[int, dict] = {}
    promotes: list[dict] = []
    suppresses: list[dict] = []
    for e in events:
        if e.get("cat") != "ui" and e.get("cat") != "pdf":
            continue
        k = e.get("kind")
        if k == "scroll_settle":
            seq = e.get("settle_seq", 0)
            settles[seq] = e
        elif k == "visible_thumb_first_ready":
            seq = e.get("settle_seq", 0)
            firsts[seq] = e
        elif k == "visible_thumb_all_ready":
            seq = e.get("settle_seq", 0)
            alls[seq] = e
        elif k == "pool_promote_visible":
            promotes.append(e)
        elif k == "prefetch_suppressed":
            suppresses.append(e)

    if not settles:
        print("(scroll_settle イベントなし — --perf-log で取得し直してください)")
        return

    print(f"=== Scroll settle latency ({len(settles)} settle events) ===")
    print(
        f"{'seq':>4}  {'t_rel':>8}  {'vis_first':>9}  "
        f"{'target':>6}  {'preload':>7}  {'first_ms':>8}  "
        f"{'all_ms':>8}  pool"
    )
    print("-" * 100)
    for seq in sorted(settles.keys()):
        s = settles[seq]
        rel = s.get("t", 0.0) - t0
        first = firsts.get(seq)
        all_ev = alls.get(seq)
        # 計測中に種類アイコン表示へ切り替えると画像待ち target が減る。
        # 完了後は endpoint の実際の母数を表示し、未完了なら開始時の母数を使う。
        target_count = (all_ev or {}).get("target_count", s.get("visible_target_count", "?"))
        first_ms = f"{first.get('latency_ms', 0):.0f}" if first else "-"
        all_ms = f"{all_ev.get('latency_ms', 0):.0f}" if all_ev else "-"
        pool_str = (
            f"hn={s.get('pool_high_normal', '?')} "
            f"n={s.get('pool_normal', '?')} "
            f"if={s.get('pool_in_flight', '?')}"
        )
        print(
            f"  {seq:>3}  {rel:6.2f}s  {s.get('visible_first_idx', '?'):>9}  "
            f"{target_count:>6}  "
            f"{s.get('already_loaded', '?'):>7}  {first_ms:>8}  {all_ms:>8}  {pool_str}"
        )

    # promote イベントの集計
    if promotes:
        print()
        print(f"=== pool_promote_visible: {len(promotes)} events ===")
        total_promoted = sum(p.get("promoted", 0) for p in promotes)
        total_already = sum(p.get("already_high", 0) for p in promotes)
        total_not_found = sum(p.get("not_found", 0) for p in promotes)
        print(f"  合計 promoted={total_promoted}  already_high={total_already}  not_found={total_not_found}")

    # prefetch_suppressed イベントの集計
    if suppresses:
        print()
        print(f"=== prefetch_suppressed: {len(suppresses)} events ===")
        starts = [s for s in suppresses if s.get("transition") == "start"]
        ends = [s for s in suppresses if s.get("transition") == "end"]
        conts = [s for s in suppresses if s.get("transition") == "continue"]
        total_supp_reg = sum(s.get("suppressed_regular", 0) for s in suppresses)
        total_supp_heavy = sum(s.get("suppressed_heavy", 0) for s in suppresses)
        total_pruned_reg = sum(s.get("pruned_regular", 0) for s in suppresses)
        total_pruned_heavy = sum(s.get("pruned_heavy", 0) for s in suppresses)
        backstop_hits = sum(1 for s in suppresses if s.get("backstop_hit"))
        print(
            f"  start={len(starts)} continue={len(conts)} end={len(ends)} backstop_hit={backstop_hits}"
        )
        print(
            f"  suppressed (new enqueue): regular={total_supp_reg} heavy={total_supp_heavy}"
        )
        print(
            f"  pruned (existing queue):  regular={total_pruned_reg} heavy={total_pruned_heavy}"
        )
        # 各 settle 時点の suppression 状態を関連付け
        # Codex P3-3: end だけでなく start/continue も拾い、settle 時点で suppression が
        # active かどうか (= 直前イベントが start/continue で end が来てない) を表示。
        print()
        print(
            f"{'settle':>6}  {'t_rel':>8}  {'sup@settle':>12}  {'last_event':>10}  "
            f"{'visible_pending':>15}  {'allow_reason':>30}"
        )
        print("-" * 100)
        # suppresses は時系列順に並んでいる前提 (perf logger は append-only)
        for seq in sorted(settles.keys()):
            s = settles[seq]
            s_t = s.get("t", 0.0)
            # settle 直前 (= 過去 2 秒以内) の prefetch_suppressed イベントを全種類拾う
            prior = [
                ev for ev in suppresses if 0.0 < (s_t - ev.get("t", 0.0)) < 2.0
            ]
            if not prior:
                continue
            last = prior[-1]
            last_trans = last.get("transition", "?") or "?"
            # active at settle: 直前イベントが start/continue なら active、end なら inactive
            sup_active = last_trans in ("start", "continue")
            sup_label = "ACTIVE" if sup_active else "inactive"
            vis_pending = last.get("visible_pending", "?")
            ar = last.get("allow_reason") or "-"
            rel = s_t - t0
            print(
                f"  {seq:>4}  {rel:6.2f}s  {sup_label:>12}  {last_trans:>10}  "
                f"{vis_pending:>15}  {ar:>30}"
            )

    # latency 分布
    first_latencies = [firsts[k].get("latency_ms", 0) for k in firsts]
    all_latencies = [alls[k].get("latency_ms", 0) for k in alls]
    if first_latencies:
        first_latencies.sort()
        n = len(first_latencies)
        print()
        print(
            f"first_ready latency: n={n} min={first_latencies[0]:.0f}ms "
            f"p50={first_latencies[n // 2]:.0f}ms "
            f"p95={first_latencies[int(n * 0.95) - (0 if n == 1 else 1)]:.0f}ms "
            f"max={first_latencies[-1]:.0f}ms"
        )
    if all_latencies:
        all_latencies.sort()
        n = len(all_latencies)
        print(
            f"all_ready   latency: n={n} min={all_latencies[0]:.0f}ms "
            f"p50={all_latencies[n // 2]:.0f}ms "
            f"p95={all_latencies[int(n * 0.95) - (0 if n == 1 else 1)]:.0f}ms "
            f"max={all_latencies[-1]:.0f}ms"
        )


def cmd_display_integrity(events: list[dict], check: bool) -> int:
    """Report pages presented from a materialized source that were never decoded.

    A page reaches the screen from a materialized source (`final_composite`, `fs_cache`,
    `edit_result`) only after it has been produced. Production is normally `fs/ready` for that
    key, but a retained PDF page can also be materialized from a store keyed by a stable item key
    without decoding again in this session, so that counts as evidence too. `holdover` and
    `thumbnail` are the intended transitional sources and are exempt.

    The state that answers "is this page already loaded?" is keyed by index alone and carries no
    item identity, so an entry left behind by a different document under the same index suppresses
    the load and the previous document's page stays on screen. That is invisible to a human until
    they notice the picture is wrong, and invisible in the log unless this is checked - which is
    why it survived a release cycle. Validated against the 2026-08-14 report: this flags exactly
    the reported failure out of 86 paints in that session.
    """
    ready: set[str] = set()
    violations: list[dict] = []
    painted = 0
    for e in events:
        if e.get("cat") != "fs":
            continue
        kind = e.get("kind")
        if kind == "ready" or "retain" in str(e.get("source", "")) or "retain" in kind:
            ready.add(e.get("key"))
        elif kind == "paint":
            painted += 1
            if e.get("source") in ("final_composite", "fs_cache", "edit_result"):
                if e.get("key") not in ready:
                    violations.append(e)

    # Continuous reading draws several page slots at once. Each slot names the document its
    # texture belongs to, so a slot drawing another document's page is visible directly - which
    # single-page paints cannot show, because there the wrong page is simply the whole screen.
    continuous: list[dict] = []
    current_doc: str | None = None
    for e in events:
        if e.get("cat") != "fs":
            continue
        key = str(e.get("key") or "")
        if "doc_kind" in e:
            doc = e.get("doc") if e.get("doc_kind") == "pdf" else None
        elif key.startswith("pdf::"):
            doc = key[len("pdf::") :].rsplit("#", 1)[0].lower()
        else:
            continue
        if e.get("kind") == "paint":
            current_doc = doc
        elif e.get("kind") == "continuous_draw" and doc is not None:
            # A holdover slot is an intended transitional source and may legitimately hold the
            # previous document for a moment.
            if current_doc and doc != current_doc and not e.get("from_holdover"):
                continuous.append(e)

    print(f"display integrity: {painted} paints, {len(violations)} presented without a decode")
    if continuous:
        print(
            f"continuous reading: {len(continuous)} page slots drew a document that is not the "
            "one on screen"
        )
        for e in continuous[:20]:
            print(
                f"  t={e.get('t'):.3f} slot idx={e.get('idx')} "
                f"items_generation={e.get('items_generation')} texture={e.get('texture_id')} "
                f"key={e.get('key')}"
            )
    for e in violations:
        print(
            f"  t={e.get('t'):.3f} items_generation={e.get('items_generation')} "
            f"seq={e.get('seq')} texture={e.get('texture_id')} key={e.get('key')}"
        )
    if violations:
        print(
            "\nEach line is a page shown from a cache that was never filled for it in this "
            "session: the viewer decided the page was already loaded and issued no load. Expect "
            "the previous document's page to have been on screen until the user navigated away "
            "and back."
        )
    if check:
        return 1 if (violations or continuous) else 0
    return 0


# -----------------------------------------------------------------------
# collection — bounded read lease correlation and legacy stage summaries
# -----------------------------------------------------------------------

COLLECTION_LEASE_PROGRESS_OUTCOMES = {
    "begin",
    "phase",
    "wait",
    "pause",
    "resume",
    "deadline_elapsed",
}

COLLECTION_LEASE_TERMINAL_OUTCOMES = {
    "adopted",
    "cancelled",
    "closed",
    "disconnected",
    "error",
    "failed",
    "not_found",
    "prepare_error",
    "ready",
    "rejected",
    "replaced",
    "retired",
    "shutdown",
    "timeout",
    "unavailable",
    "worker_spawn_error",
}


def _collection_duration_stats(values: list[float]) -> dict:
    return {
        "n": len(values),
        "p50_ms": percentile(values, 0.50),
        "p95_ms": percentile(values, 0.95),
        "max_ms": max(values) if values else None,
    }


def _positive_request_id(event: dict) -> int | None:
    value = event.get("request_id")
    if isinstance(value, bool):
        return None
    try:
        request_id = int(value)
    except (TypeError, ValueError):
        return None
    return request_id if request_id > 0 else None


def analyze_collection(events: list[dict]) -> dict:
    """Analyze collection events without guessing joins from UUIDs or timestamps.

    A request identity is valid only inside one explicit `session.start` segment. The
    read-lease begin may precede viewer binding, so an absent context/surface may become
    assigned later; once assigned, contradictory values exclude the request. Missing,
    partial, future, and unterminated records remain diagnostic counts and are never
    classified as success or as a hang.
    """
    session_index: int | None = None
    session_count = 0
    annotated: list[tuple[tuple[str, int], bool, int, dict]] = []
    for order, event in enumerate(events):
        if event.get("cat") == "session" and event.get("kind") == "start":
            session_index = session_count
            session_count += 1
            continue
        if session_index is None:
            session_key = ("partial", 0)
            marked = False
        else:
            session_key = ("session", session_index)
            marked = True
        annotated.append((session_key, marked, order, event))

    groups: dict[tuple[tuple[str, int], int], list[tuple[int, dict]]] = defaultdict(list)
    malformed_lease_events = 0
    for session_key, _marked, order, event in annotated:
        if event.get("cat") != "collection" or event.get("kind") != "read_lease":
            continue
        request_id = _positive_request_id(event)
        if request_id is None:
            malformed_lease_events += 1
            continue
        groups[(session_key, request_id)].append((order, event))

    completed_requests: list[dict] = []
    correlated_keys: dict[
        tuple[tuple[str, int], int], tuple[str, object | None, object | None]
    ] = {}
    terminal_outcomes: Counter[str] = Counter()
    phase_outcomes: Counter[tuple[str, str, str]] = Counter()
    incomplete_requests = 0
    partial_session_requests = 0
    unknown_terminal_requests = 0
    conflicting_scope_requests = 0
    unmatched_requests = 0

    for key, rows in groups.items():
        session_key, request_id = key
        rows.sort(key=lambda row: row[0])
        owner: str | None = None
        context: object | None = None
        surface: object | None = None
        scope_conflict = False
        begins: list[tuple[int, dict]] = []
        terminals: list[tuple[int, dict]] = []
        unknown: list[tuple[int, dict]] = []

        for order, event in rows:
            outcome = str(event.get("outcome", ""))
            if outcome == "begin":
                begins.append((order, event))
            elif outcome in COLLECTION_LEASE_TERMINAL_OUTCOMES:
                terminals.append((order, event))
            elif outcome not in COLLECTION_LEASE_PROGRESS_OUTCOMES:
                unknown.append((order, event))

            if "owner" in event:
                candidate_owner = str(event.get("owner", ""))
                if not candidate_owner:
                    scope_conflict = True
                elif owner is None:
                    owner = candidate_owner
                elif owner != candidate_owner:
                    scope_conflict = True
            elif owner is not None:
                # Production lease events always carry owner. Once observed, its
                # disappearance is a malformed identity record, not a new request.
                scope_conflict = True

            has_context = "context" in event
            has_surface = "surface_generation" in event
            if has_context != has_surface:
                scope_conflict = True
                continue
            if has_context:
                candidate_context = event.get("context")
                candidate_surface = event.get("surface_generation")
                if context is None and surface is None:
                    context = candidate_context
                    surface = candidate_surface
                elif context != candidate_context or surface != candidate_surface:
                    scope_conflict = True

        if owner is None:
            scope_conflict = True
            owner = "?"
        for _order, event in rows:
            phase_outcomes[
                (owner, str(event.get("phase", "?")), str(event.get("outcome", "?")))
            ] += 1

        marked = session_key[0] == "session"
        if not marked:
            partial_session_requests += 1
            continue
        if scope_conflict:
            conflicting_scope_requests += 1
            continue
        if unknown:
            unknown_terminal_requests += 1
            continue
        if len(begins) != 1:
            unmatched_requests += 1
            continue
        if not terminals:
            incomplete_requests += 1
            correlated_keys[key] = (owner, context, surface)
            continue
        if len(terminals) != 1 or terminals[0][0] < begins[0][0]:
            unmatched_requests += 1
            continue
        terminal_order, terminal = terminals[0]
        if any(order > terminal_order for order, _event in rows):
            unmatched_requests += 1
            continue

        outcome = str(terminal.get("outcome"))
        active_ms = terminal.get("active_ms")
        wall_ms = terminal.get("wall_ms")
        active_value = float(active_ms) if isinstance(active_ms, (int, float)) else None
        wall_value = float(wall_ms) if isinstance(wall_ms, (int, float)) else None
        request = {
            "session": session_key[1],
            "request_id": request_id,
            "owner": owner,
            "context": context,
            "surface_generation": surface,
            "outcome": outcome,
            "active_ms": active_value,
            "wall_ms": wall_value,
        }
        completed_requests.append(request)
        terminal_outcomes[outcome] += 1
        correlated_keys[key] = (owner, context, surface)

    active_values = [
        request["active_ms"]
        for request in completed_requests
        if request["active_ms"] is not None
    ]
    wall_values = [
        request["wall_ms"]
        for request in completed_requests
        if request["wall_ms"] is not None
    ]
    by_owner: dict[str, dict] = {}
    for owner in sorted({request["owner"] for request in completed_requests}):
        owner_rows = [request for request in completed_requests if request["owner"] == owner]
        by_owner[owner] = {
            "count": len(owner_rows),
            "outcomes": dict(Counter(request["outcome"] for request in owner_rows)),
            "active": _collection_duration_stats(
                [request["active_ms"] for request in owner_rows if request["active_ms"] is not None]
            ),
            "wall": _collection_duration_stats(
                [request["wall_ms"] for request in owner_rows if request["wall_ms"] is not None]
            ),
        }

    legacy_stages: dict[str, dict] = {}
    legacy_matched = 0
    legacy_unmatched = 0
    legacy_scope_conflicts = 0
    for session_key, marked, _order, event in annotated:
        if event.get("cat") != "collection" or event.get("kind") == "read_lease":
            continue
        kind = str(event.get("kind", "?"))
        detail = event.get("stage", event.get("operation"))
        label = f"{kind}/{detail}" if detail not in (None, "", kind) else kind
        stage = legacy_stages.setdefault(label, {"count": 0, "outcomes": Counter(), "ms": []})
        stage["count"] += 1
        if "outcome" in event:
            stage["outcomes"][str(event.get("outcome"))] += 1
        if isinstance(event.get("ms"), (int, float)):
            stage["ms"].append(float(event["ms"]))

        request_id = _positive_request_id(event)
        key = (session_key, request_id) if request_id is not None else None
        if not marked or key not in correlated_keys:
            legacy_unmatched += 1
            continue
        owner, context, surface = correlated_keys[key]
        if (
            ("owner" in event and str(event.get("owner")) != owner)
            or (context is not None and "context" in event and event.get("context") != context)
            or (
                surface is not None
                and "surface_generation" in event
                and event.get("surface_generation") != surface
            )
        ):
            legacy_scope_conflicts += 1
            legacy_unmatched += 1
            continue
        legacy_matched += 1

    rendered_legacy: dict[str, dict] = {}
    for label, stage in sorted(legacy_stages.items()):
        rendered_legacy[label] = {
            "count": stage["count"],
            "outcomes": dict(stage["outcomes"]),
            "duration": _collection_duration_stats(stage["ms"]),
        }

    return {
        "sessions": session_count,
        "lease": {
            "completed": len(completed_requests),
            "completed_requests": completed_requests,
            "terminal_outcomes": dict(terminal_outcomes),
            "active": _collection_duration_stats(active_values),
            "wall": _collection_duration_stats(wall_values),
            "by_owner": by_owner,
            "phase_outcomes": {
                f"{owner}/{phase}/{outcome}": count
                for (owner, phase, outcome), count in sorted(phase_outcomes.items())
            },
            "incomplete": incomplete_requests,
            "partial_session": partial_session_requests,
            "unknown_terminal": unknown_terminal_requests,
            "scope_conflict": conflicting_scope_requests,
            "unmatched": unmatched_requests,
            "malformed_events": malformed_lease_events,
        },
        "legacy": {
            "stages": rendered_legacy,
            "matched_by_request_id": legacy_matched,
            "unmatched": legacy_unmatched,
            "scope_conflict": legacy_scope_conflicts,
        },
    }


def _format_collection_stats(stats: dict) -> str:
    if not stats["n"]:
        return "n=0"
    return (
        f"n={stats['n']} p50={stats['p50_ms']:.2f}ms "
        f"p95={stats['p95_ms']:.2f}ms max={stats['max_ms']:.2f}ms"
    )


def cmd_collection(events: list[dict]) -> None:
    report = analyze_collection(events)
    lease = report["lease"]
    legacy = report["legacy"]
    print(f"collection sessions: {report['sessions']}")
    print(
        "read lease: "
        f"completed={lease['completed']} incomplete={lease['incomplete']} "
        f"partial={lease['partial_session']} unknown_terminal={lease['unknown_terminal']} "
        f"scope_conflict={lease['scope_conflict']} unmatched={lease['unmatched']} "
        f"malformed_events={lease['malformed_events']}"
    )
    print(f"  terminal outcomes: {lease['terminal_outcomes']}")
    print(f"  active: {_format_collection_stats(lease['active'])}")
    print(f"  wall  : {_format_collection_stats(lease['wall'])}")
    for owner, owner_report in lease["by_owner"].items():
        print(
            f"  owner={owner} count={owner_report['count']} "
            f"outcomes={owner_report['outcomes']} "
            f"active[{_format_collection_stats(owner_report['active'])}] "
            f"wall[{_format_collection_stats(owner_report['wall'])}]"
        )
    print(
        "legacy collection events (explicit request_id only): "
        f"matched={legacy['matched_by_request_id']} unmatched={legacy['unmatched']} "
        f"scope_conflict={legacy['scope_conflict']}"
    )
    for label, stage in legacy["stages"].items():
        print(
            f"  {label}: count={stage['count']} outcomes={stage['outcomes']} "
            f"ms[{_format_collection_stats(stage['duration'])}]"
        )
    print(
        "note: incomplete/partial/unknown records are diagnostic only; this command does not "
        "infer success or a hang from missing events, UUIDs, or nearby timestamps."
    )


def analyze_dialog_frames(events: list[dict]) -> dict:
    """Reference measurements, joined strictly by capture segment and frame n.

    The same-n begin's prev_update_ms belongs to the *previous* App::update.
    Keep the requested same-frame join, but never call that value current update
    time. FPS uses begin timestamps only across consecutive same-group frames;
    observed missing records, page switches and session boundaries break intervals.
    A close/reopen or idle gap between consecutive n cannot be identified here.
    """
    def number(event: dict, field: str) -> float | None:
        value = event.get(field)
        if type(value) not in (int, float) or not math.isfinite(value) or value < 0:
            return None
        return float(value)

    segment = 0
    sessions = resets = 0
    last_n = None
    begins: dict[tuple[int, int], list[dict]] = defaultdict(list)
    dialogs = []
    malformed = 0
    partial = 0
    for event in events:
        category = (event.get("cat"), event.get("kind"))
        if category == ("session", "start"):
            segment += 1
            sessions += 1
            last_n = None
        elif category in (("frame", "begin"), ("ui", "dialog_frame")):
            n = event.get("n")
            if type(n) is not int or n < 0:
                malformed += 1
                continue
            if category == ("frame", "begin"):
                # A truncated/concatenated legacy capture can omit session.start.
                # Never reuse n across an observed counter restart.
                if last_n is not None and n < last_n:
                    segment += 1
                    resets += 1
                last_n = n
                begins[(segment, n)].append(event)
            else:
                dialog, page, tab = event.get("dialog"), event.get("page"), event.get("tab", "-")
                search_results = event.get("search_results", False)
                if (dialog not in ("preferences", "operation_customize")
                        or not isinstance(page, str) or not page
                        or not isinstance(tab, str) or not tab
                        or type(search_results) is not bool
                        or (dialog == "operation_customize" and tab == "-")):
                    malformed += 1
                    continue
                dialogs.append((segment, n, (dialog, tab, page, search_results), event))
                if not sessions:
                    partial += 1

    groups = {}
    previous = {}
    duplicate_dialogs = Counter((seg, n, key) for seg, n, key, _ in dialogs)
    for seg, n, key, event in dialogs:
        group = groups.setdefault(key, {
            "dialog": key[0], "tab": key[1], "page": key[2], "frames": 0,
            "search_results": key[3],
            "missing_begin": 0, "ambiguous_begin": 0, "duplicate_dialog": 0,
            "missing_dialog_ms": 0, "missing_prev_update_ms": 0, "missing_timestamp": 0,
            "dialog_values": [], "update_values": [], "intervals": [],
        })
        group["frames"] += 1
        dialog_ms = number(event, "dialog_ms")
        if dialog_ms is None:
            group["missing_dialog_ms"] += 1
        else:
            group["dialog_values"].append(dialog_ms)
        matches = begins.get((seg, n), [])
        if len(matches) != 1:
            group["missing_begin" if not matches else "ambiguous_begin"] += 1
            previous.pop(key, None)
            continue
        begin = matches[0]
        update_ms = number(begin, "prev_update_ms")
        if update_ms is None:
            group["missing_prev_update_ms"] += 1
        else:
            group["update_values"].append(update_ms)
        timestamp = number(begin, "t")
        if timestamp is None:
            group["missing_timestamp"] += 1
            previous.pop(key, None)
            continue
        if duplicate_dialogs[(seg, n, key)] != 1:
            group["duplicate_dialog"] += 1
            previous.pop(key, None)
            continue
        prior = previous.get(key)
        if prior is not None and prior[0] == seg and prior[1] + 1 == n and prior[2] < timestamp:
            group["intervals"].append(timestamp - prior[2])
        previous[key] = (seg, n, timestamp)

    def stats(values: list[float]) -> dict:
        return {"n": len(values), "median_ms": percentile(values, .5), "p90_ms": percentile(values, .9)}

    rows = []
    for key, group in sorted(groups.items()):
        intervals = group.pop("intervals")
        group["fps_intervals"] = len(intervals)
        group["fps"] = len(intervals) / sum(intervals) if intervals else None
        interval_fps = [1.0 / interval for interval in intervals]
        group["fps_median"] = percentile(interval_fps, .5)
        group["fps_p90"] = percentile(interval_fps, .9)
        group["dialog_ms"] = stats(group.pop("dialog_values"))
        group["lagged_prev_update_ms"] = stats(group.pop("update_values"))
        rows.append(group)
    return {
        "sessions": sessions, "inferred_restarts": resets,
        "partial_session_frames": partial, "malformed_events": malformed,
        "evidence_errors": list(getattr(events, "evidence_errors", [])),
        "drop_reports": sum(1 for event in events if event.get("cat") == "log"
                            and event.get("kind") in ("records_dropped", "diagnostic_dropped")),
        "groups": rows,
    }


def cmd_dialog_frames(events: list[dict]) -> None:
    report = analyze_dialog_frames(events)
    print(f"dialog frames: sessions={report['sessions']} inferred_restarts={report['inferred_restarts']} "
          f"partial_session_frames={report['partial_session_frames']} malformed_events={report['malformed_events']}")
    print("参考値: FPS は同一 session・連続 n の frame.begin 時刻による update 頻度（present FPS ではありません）。")
    print("FPS は有効区間全体の平均、FPS_interval median/p90 は各有効区間の 1/秒間隔の分位値です。")
    print("lagged_prev_update_ms = 前フレームの App::update 時間（同一 n の frame.begin と結合）。")
    print(f"log drop reports={report['drop_reports']} parse errors={len(report['evidence_errors'])}; "
          "ログ配送の完全性は検証しません。観測できた欠落・ページ切替・session 境界は FPS 区間から除外します。")
    print("連続 n の間にある未記録の閉じ開き・idle は区別できず、その経過時間も FPS に含まれます。")

    def format_stats(stats: dict) -> str:
        if not stats["n"]:
            return "n=0 median=- p90=-"
        return f"n={stats['n']} median={stats['median_ms']:.3f}ms p90={stats['p90_ms']:.3f}ms"

    for group in report["groups"]:
        fps = f"{group['fps']:.2f}" if group["fps"] is not None else "-"
        print(f"{group['dialog']}/tab={group['tab']}/page={group['page']}: "
              f"search_results={group['search_results']} "
              f"frames={group['frames']} FPS={fps} intervals={group['fps_intervals']}")
        fps_median = f"{group['fps_median']:.2f}" if group["fps_median"] is not None else "-"
        fps_p90 = f"{group['fps_p90']:.2f}" if group["fps_p90"] is not None else "-"
        print(f"  FPS_interval: median={fps_median} p90={fps_p90}")
        print(f"  dialog_ms: {format_stats(group['dialog_ms'])}")
        print(f"  lagged_prev_update_ms: {format_stats(group['lagged_prev_update_ms'])}")
        print("  " + " ".join(f"{field}={group[field]}" for field in (
            "missing_begin", "ambiguous_begin", "duplicate_dialog", "missing_dialog_ms",
            "missing_prev_update_ms", "missing_timestamp")))
    if not report["groups"]:
        print("(ui.dialog_frame イベントなし)")


def main() -> None:
    parser = argparse.ArgumentParser(
        description="mimageviewer perf_events.jsonl analyzer"
    )
    parser.add_argument("jsonl", type=Path, help="perf_events.jsonl のパス")
    subs = parser.add_subparsers(dest="cmd", required=True)
    subs.add_parser("summary")
    subs.add_parser("metadata-search")
    subs.add_parser("latency")
    p_page_turn = subs.add_parser("page-turn")
    p_page_turn.add_argument(
        "--check",
        action="store_true",
        help="ページ送りのトレース不変条件 I1-I5 を検査する",
    )
    p_animation = subs.add_parser("page-turn-animation")
    p_animation.add_argument("--check", action="store_true", help="失敗は1、証拠不足は2を返す")
    p_animation.add_argument("--profile", default=None, help="ログにprofileがない場合の測定条件名")
    p_animation.add_argument("--run-id", default=None, help="ログにrun_idがない場合の測定run名")
    p_animation.add_argument("--required-profile", action="append", default=None,
                             help="明示する評価範囲（複数指定可）。省略時は全必須warm profile")
    p_animation.add_argument("--json-out", type=Path, default=None)
    p_d3 = subs.add_parser("page-turn-d3", help="操作別curl/D3準備・提出の参考診断（正式gateではない）")
    p_d3.add_argument("--json-out", type=Path, default=None)
    p_test_script_input = subs.add_parser("test-script-input")
    p_test_script_input.add_argument(
        "--check",
        action="store_true",
        help="振動・repeat 蓄積の証拠が揃わなければ終了コード 1 を返す",
    )
    subs.add_parser("priority")
    subs.add_parser("thumbs")
    subs.add_parser("remote-page")
    subs.add_parser("colorize")
    p_ai_colorize = subs.add_parser("ai-colorize", help="AI 着色のページ経路・推論・worker idle の参考診断")
    p_ai_colorize.add_argument("--json-out", type=Path, default=None)
    subs.add_parser("nav")
    p_startup = subs.add_parser("startup")
    subs.add_parser("memory")
    subs.add_parser("collection")
    subs.add_parser("dialog-frames", help="設定ダイアログのページ別 FPS・時間の参考集計")
    p_pre_grid = subs.add_parser("pre-grid")
    p_pre_grid.add_argument(
        "--min-ms",
        type=float,
        default=0.0,
        help="pre_grid total の下限 (ms、既定 0.0)",
    )
    p_hit = subs.add_parser("hitches")
    p_hit.add_argument("--ms", type=float, default=33.0, help="ヒッチ閾値 (ms、既定 33.0)")
    p_perf_smoke = subs.add_parser("perf-smoke", help="isolated release-check verdict / JSON")
    from release_check_analysis import add_perf_arguments, perf_smoke_cli
    add_perf_arguments(p_perf_smoke)
    p_idle = subs.add_parser("idle-health")
    p_idle.add_argument("--start-t", type=float, default=None, help="測定開始 t (秒)")
    p_idle.add_argument("--end-t", type=float, default=None, help="測定終了 t (秒)")
    p_idle.add_argument(
        "--window-secs",
        type=float,
        default=15.0,
        help="start-t 省略時に end-t から遡る秒数 (既定 15)",
    )
    p_idle.add_argument("--target-update-rate", type=float, default=2.0)
    p_idle.add_argument("--max-update-rate", type=float, default=10.0)
    p_idle.add_argument("--max-reason-streak-secs", type=float, default=2.0)
    p_idle.add_argument("--max-same-work", type=int, default=3)
    p_idle.add_argument("--max-input-events", type=int, default=0)
    p_idle.add_argument("--expected-pid", type=int, default=None)
    p_idle.add_argument("--allow-sleeping-window", action="store_true")
    p_idle.add_argument(
        "--require-work-key",
        type=str,
        default=None,
        help=(
            "測定終了以前の最後の nav.load_folder_begin 以降に、"
            "key が指定文字列を含む thumbnail work を要求"
        ),
    )
    p_idle.add_argument("--json-out", type=Path, default=None)
    p_avd = subs.add_parser("av_drift")
    p_avd.add_argument(
        "--plot",
        action="store_true",
        help="matplotlib で時系列プロット (drift + underrun 帯 + norm 縦線 + pts_jump マーカー)",
    )
    p_spike = subs.add_parser("spike-context")
    p_spike.add_argument("--metric", default="keyed_mutex_acquire_ms")
    p_spike.add_argument("--ms", type=float, default=16.0, help="spike 閾値 (ms、既定 16.0)")
    p_spike.add_argument("--window-ms", type=float, default=100.0, help="前後 window (ms、既定 100)")
    p_spike.add_argument("--limit", type=int, default=10, help="表示する spike 数 (0 なら全件)")
    p_spike.add_argument("--all-events", action="store_true", help="audio 等を含む全イベントを表示")
    p_dump = subs.add_parser("dump")
    p_dump.add_argument("seq", type=int)
    p_dump.add_argument("--with-frames", action="store_true", help="frame.begin も表示する")
    p_tl = subs.add_parser("timeline")
    p_tl.add_argument("seq", type=int, nargs="?", default=None)
    p_scroll = subs.add_parser("scroll")
    for gate_parser in (p_startup, p_scroll, p_hit, p_idle, p_animation):
        gate_parser.add_argument("--checkpoint-id", default=None)
        gate_parser.add_argument("--coverage-end-t", type=float, default=None)
        gate_parser.add_argument("--delivery-ack", type=Path, default=None)
        gate_parser.add_argument("--delivery-manifest", type=Path, default=None)
    p_display = subs.add_parser("display-integrity")
    p_display.add_argument(
        "--check",
        action="store_true",
        help="表示されたページが必ずデコードされていることを検査する",
    )

    args = parser.parse_args()

    if args.cmd == "perf-smoke":
        sys.exit(perf_smoke_cli(args))

    if not args.jsonl.is_file():
        print(f"ファイルが見つかりません: {args.jsonl}", file=sys.stderr)
        if args.cmd in ("idle-health", "hitches", "scroll", "startup", "page-turn-animation"):
            print("CannotJudge: missing perf evidence")
            sys.exit(2)
        sys.exit(1)

    events = load_events(args.jsonl)
    delivery = None
    delivery_ack = None
    if args.cmd in ("idle-health", "hitches", "scroll", "startup", "page-turn-animation"):
        if args.delivery_manifest is not None:
            try:
                manifest = json.loads(args.delivery_manifest.read_text(encoding="utf-8-sig"))
                if args.delivery_ack is not None:
                    raise ValueError("Specify either delivery ACK or manifest")
                if manifest.get("schema") != 1 or manifest.get("evidence_status") != "complete":
                    events.evidence_errors.append("Manifest evidence is incomplete or unsupported")
                perf_snapshot = manifest.get("snapshots", {}).get("perf") or {}
                if type(perf_snapshot.get("length")) is not int or perf_snapshot["length"] != args.jsonl.stat().st_size:
                    events.evidence_errors.append("Manifest perf prefix length mismatch")
                delivery_ack = manifest["checkpoint"]
                if not isinstance(delivery_ack, dict):
                    raise ValueError("Manifest checkpoint must be an object")
                args.checkpoint_id = args.checkpoint_id or delivery_ack.get("request_id")
                if args.cmd == "idle-health":
                    args.end_t = args.end_t if args.end_t is not None else delivery_ack.get("coverage_t")
                else:
                    args.coverage_end_t = args.coverage_end_t if args.coverage_end_t is not None else delivery_ack.get("coverage_t")
            except (OSError, ValueError, KeyError, AttributeError, TypeError) as error:
                events.evidence_errors.append(f"Invalid delivery manifest: {error}")
                delivery_ack = None
        if args.delivery_ack is not None:
            try:
                delivery_ack = json.loads(args.delivery_ack.read_text(encoding="utf-8-sig"))
                if not isinstance(delivery_ack, dict):
                    raise ValueError("ACK must be an object")
                offset = delivery_ack.get("perf_end_offset")
                if type(offset) is not int or args.jsonl.stat().st_size != offset:
                    events.evidence_errors.append("ACK prefix length mismatch")
                if not delivery_ack.get("perf_file_identity"):
                    events.evidence_errors.append("ACK file identity is missing")
            except (OSError, ValueError) as error:
                events.evidence_errors.append(f"Invalid delivery ACK: {error}")
                delivery_ack = None
        delivery = validate_delivery(
            events, checkpoint_id=args.checkpoint_id,
            coverage_end_t=(args.end_t if args.cmd == "idle-health" else args.coverage_end_t),
            expected_pid=(args.expected_pid if args.cmd == "idle-health" else None), ack=delivery_ack,
        )
        if args.cmd != "idle-health":
            checkpoint = delivery["checkpoint"]
            if checkpoint:
                events = [event for event in events[:events.index(checkpoint) + 1]
                          if event.get("cat") == "session" or
                          float(event.get("t", 0.0)) <= (args.coverage_end_t if args.coverage_end_t is not None else checkpoint.get("coverage_t", 0.0))]
            if args.cmd == "startup" and not any(
                event.get("cat") == "startup" and event.get("kind") == "first_frame" for event in events
            ):
                delivery["reasons"].append("Missing startup.first_frame endpoint evidence")
            if args.cmd == "scroll":
                settles = [event for event in events if event.get("kind") == "scroll_settle"]
                ready = {event.get("settle_seq") for event in events if event.get("kind") == "visible_thumb_all_ready"}
                if not settles or any(event.get("settle_seq") not in ready for event in settles):
                    delivery["reasons"].append("Missing scroll completion endpoint evidence")
            print_delivery(delivery)

    if args.cmd == "summary":
        cmd_summary(events)
    elif args.cmd == "metadata-search":
        cmd_metadata_search(events)
    elif args.cmd == "latency":
        cmd_latency(events)
    elif args.cmd == "page-turn":
        cmd_page_turn(events)
        if args.check:
            sys.exit(cmd_page_turn_check(events))
    elif args.cmd == "page-turn-animation":
        sys.exit(cmd_page_turn_animation(events, args, delivery))
    elif args.cmd == "page-turn-d3":
        sys.exit(cmd_page_turn_d3(events, args))
    elif args.cmd == "display-integrity":
        sys.exit(cmd_display_integrity(events, args.check))
    elif args.cmd == "test-script-input":
        sys.exit(cmd_test_script_input(events, args.check))
    elif args.cmd == "priority":
        cmd_priority(events)
    elif args.cmd == "thumbs":
        cmd_thumbs(events)
    elif args.cmd == "remote-page":
        cmd_remote_page(events)
    elif args.cmd == "colorize":
        cmd_colorize(events)
    elif args.cmd == "ai-colorize":
        cmd_ai_colorize(events, args.json_out)
    elif args.cmd == "nav":
        cmd_nav(events)
    elif args.cmd == "startup":
        cmd_startup(events)
    elif args.cmd == "memory":
        cmd_memory(events)
    elif args.cmd == "collection":
        cmd_collection(events)
    elif args.cmd == "dialog-frames":
        cmd_dialog_frames(events)
    elif args.cmd == "pre-grid":
        cmd_pre_grid(events, args.min_ms)
    elif args.cmd == "hitches":
        cmd_hitches(events, args.ms)
    elif args.cmd == "idle-health":
        sys.exit(
            cmd_idle_health(
                events,
                args.start_t,
                args.end_t,
                args.window_secs,
                args.target_update_rate,
                args.max_update_rate,
                args.max_reason_streak_secs,
                args.max_same_work,
                args.max_input_events,
                args.json_out,
                args.expected_pid,
                args.allow_sleeping_window,
                args.require_work_key,
                args.checkpoint_id,
                delivery_ack,
            )
        )
    elif args.cmd == "av_drift":
        cmd_av_drift(events, args.plot)
    elif args.cmd == "spike-context":
        cmd_spike_context(events, args.metric, args.ms, args.window_ms, args.limit, args.all_events)
    elif args.cmd == "dump":
        cmd_dump(events, args.seq, args.with_frames)
    elif args.cmd == "timeline":
        cmd_timeline(events, args.seq)
    elif args.cmd == "scroll":
        cmd_scroll(events)

    if delivery is not None and delivery["reasons"]:
        sys.exit(2)


if __name__ == "__main__":
    main()
