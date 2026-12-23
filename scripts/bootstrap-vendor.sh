#!/usr/bin/env bash
# vendor/ ファイル一括セットアップスクリプト
#
# 新規 clone / vendor/ 配下が消失した直後の復旧で 1 コマンドで全部揃える。
# 各サブシステムの個別 setup-*.sh を順に呼ぶラッパー。
#
# 使い方:
#   bash scripts/bootstrap-vendor.sh           # 不足分と固定モデルの不一致を復旧
#   bash scripts/bootstrap-vendor.sh --force   # 既存ファイルも再取得 (デバッグ用)
#
# 前提:
#   - gh (GitHub CLI) 認証済み
#   - rustup target add i686-pc-windows-msvc 済み (susie 32bit ワーカー用)
#   - LIBCLANG_PATH 環境変数登録済み (FFmpeg の bindgen 用、CLAUDE.md 参照)
#   - ツリー外の models バックアップがあること (MIV_MODEL_BACKUP で指定可能)
#     固定モデルは src/ai/embedded_model_pins.rs の SHA-256 と照合する。
#   - python (固定値表の読み取り用)
#
# **vst3-host/mimageviewer-vst3-host.exe について**:
#   このスクリプトは触らない。ビルド済み exe を別 worktree や前回のビルド結果から
#   コピーするか、CLAUDE.md「VST3 host bridge 管理」節に従って
#     bash scripts/setup-vst3-sdk.sh
#     cmake -S crates/vst3-host -B crates/vst3-host/build -G "Visual Studio 18 2026" -A x64
#     cmake --build crates/vst3-host/build --config Release
#     cp crates/vst3-host/build/Release/mimageviewer-vst3-host.exe vendor/vst3-host/
#   を手動で実行する。SDK 取得が ~490 MB なので bootstrap には混ぜない。

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

FORCE=0
if [[ "${1:-}" == "--force" ]]; then
    FORCE=1
fi

run_step() {
    local label="$1"
    local check_path="$2"
    local cmd="$3"
    echo "============================================================"
    echo "[$label]"
    if [[ $FORCE -eq 0 && -e "$check_path" ]]; then
        echo "  既に存在: $check_path (スキップ)"
        return 0
    fi
    echo "  実行: $cmd"
    eval "$cmd"
}

run_step "PDFium" "vendor/pdfium/bin/pdfium.dll" \
    "bash scripts/setup-pdfium.sh"

run_step "LibRaw 0.22.3 and zlib" "vendor/libraw/VERSION" \
    "bash scripts/setup-libraw.sh"

# setup validates VERSION and every output; VERSION alone cannot prove completeness.
echo "============================================================"
echo "[libavif + dav1d + libyuv]"
if [[ $FORCE -eq 1 ]]; then
    bash scripts/setup-libavif.sh --force
else
    bash scripts/setup-libavif.sh
fi

# ORT alone may predate the DirectML sidecar distribution. Check the whole set.
ort_files=(onnxruntime.dll onnxruntime_providers_shared.dll VERSION
    DirectML.dll DirectML-LICENSE.txt DirectML-ThirdPartyNotices.txt DIRECTML_VERSION)
ort_missing=0
for name in "${ort_files[@]}"; do
    if [[ ! -f "vendor/ort/$name" ]]; then
        ort_missing=1
    fi
done
if [[ $FORCE -eq 1 || $ort_missing -eq 1 ]]; then
    bash scripts/setup-ort.sh
else
    echo "[ONNX Runtime + DirectML] Already present (skip)"
fi

run_step "FFmpeg LGPL shared" "vendor/ffmpeg/bin/avcodec-61.dll" \
    "bash scripts/setup-ffmpeg.sh"

run_step "Susie 32bit worker" "vendor/susie-worker/mimageviewer-susie32.exe" \
    "bash scripts/setup-susie-worker.sh"

# 絵文字スタンプ (Twemoji SVG)。build.rs が vendor/twemoji/svg/*.svg を exe に同梱する。
# 未配置でもビルドは通る (スタンプはアセット導入後に有効) が、リリースには必要。
run_step "Twemoji emoji (stamps)" "vendor/twemoji/svg" \
    "bash scripts/setup-twemoji.sh"

# ONNX originals: restore real files from the external development backup.
echo "============================================================"
echo "[ONNX models]"
MODEL_BACKUP="${MIV_MODEL_BACKUP:-C:/home/mimageviewer_vendor_backup/models}"
MODELS_NEEDED=(
    realesrgan_x4plus.onnx
    realesrgan_x4plus_anime_6b.onnx
    realesr_general_x4v3.onnx
    realcugan_4x_conservative.onnx
    4x_NMKD-Siax_200k.onnx
    dejpg_realplksr_otf.onnx
    migan.onnx
)
mkdir -p vendor/models
missing_models=()
# One pin table shared with build.rs and the Rust tests. Reject malformed tables.
pin_rows=$(python - "src/ai/embedded_model_pins.rs" <<'PY' | tr -d '\r'
import re
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text(encoding="utf-8")
rows = re.findall(r'filename:\s*"([^"]+)",\s*bytes:\s*([\d_]+),\s*sha256:\s*"([0-9a-f]{64})"', text)
if len(rows) != 4 or len({row[0] for row in rows}) != len(rows):
    sys.exit("ERROR: invalid embedded_model_pins.rs")
for name, size, sha in rows:
    print(name, sha)
PY
)
declare -A MODEL_PINS
while read -r name sha; do
    MODEL_PINS["$name"]="$sha"
done <<< "$pin_rows"
model_errors=0
for m in "${MODELS_NEEDED[@]}"; do
    if [[ $FORCE -eq 0 && -f "vendor/models/$m" ]]; then
        if [[ -z "${MODEL_PINS[$m]:-}" ]] || \
            echo "${MODEL_PINS[$m]}  vendor/models/$m" | sha256sum --check --status -; then
            continue
        fi
        echo "  Pin mismatch, restoring: $m"
    fi
    src="$MODEL_BACKUP/$m"
    if [[ -f "$src" ]]; then
        if [[ -n "${MODEL_PINS[$m]:-}" ]] && \
            ! echo "${MODEL_PINS[$m]}  $src" | sha256sum --check --status -; then
            echo "  ERROR: backup pin mismatch: $src" >&2
            if [[ "$m" == "realcugan_4x_conservative.onnx" ]]; then
                echo "  python scripts/patch_realcugan_onnx.py \"$MODEL_BACKUP/realcugan_4x_conservative.original-pad.onnx\" \"$src\"" >&2
            fi
            model_errors=1
            continue
        fi
        cp "$src" "vendor/models/"
        echo "  copied: $m"
    else
        missing_models+=("$m")
        if [[ -n "${MODEL_PINS[$m]:-}" ]] && {
            [[ ! -f "vendor/models/$m" ]] ||
            ! echo "${MODEL_PINS[$m]}  vendor/models/$m" | sha256sum --check --status -;
        }; then
            echo "  ERROR: pinned model unavailable: $m (no matching vendor file or backup)" >&2
            model_errors=1
        fi
    fi
done
if [[ ${#missing_models[@]} -gt 0 ]]; then
    echo "  Missing model originals in $MODEL_BACKUP:"
    for m in "${missing_models[@]}"; do
        echo "    - vendor/models/$m"
    done
    echo "  Restore the pinned originals from backup; see docs/native-dependencies.md."
fi

# YuNet is fetched directly (not from the installed profile). Verify even reused files.
YUNET_MODEL="vendor/models/face_detection_yunet_2026may.onnx"
YUNET_SHA256="${MODEL_PINS[face_detection_yunet_2026may.onnx]}"
if [[ $FORCE -eq 1 || ! -f "$YUNET_MODEL" ]] || \
    ! echo "$YUNET_SHA256  $YUNET_MODEL" | sha256sum --check --status -; then
    curl -fsSL "https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models/face_detection_yunet/face_detection_yunet_2026may.onnx" -o "$YUNET_MODEL.tmp"
    echo "$YUNET_SHA256  $YUNET_MODEL.tmp" | sha256sum --check -
    mv "$YUNET_MODEL.tmp" "$YUNET_MODEL"
else
    echo "$YUNET_SHA256  $YUNET_MODEL" | sha256sum --check -
fi
cp YUNET-LICENSE.txt vendor/models/face_detection_yunet_LICENSE.txt

echo "============================================================"
echo "[VLM worker backup]"
if [[ -e "vendor/vlm-worker/mimageviewer-vlm.exe" ]]; then
    echo "  Already present: vendor/vlm-worker/mimageviewer-vlm.exe"
else
    # Candidate copy -> source identity gate -> atomic publication. No CMake,
    # model download, APPDATA import, or unverified backup publication here.
    if ! powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass \
        -File "$SCRIPT_DIR/vlm-worker-identity.ps1" -RestoreBackupRepo "$REPO_ROOT"; then
        echo "  VLM backup was not published. See scripts/setup-llama-cpp.ps1, scripts/setup-whisper-cpp.ps1 and crates/vlm-worker/README.md."
    fi
fi

# vst3-host exe: bootstrap の対象外 (上のヘッダコメント参照)
echo "============================================================"
echo "[VST3 host bridge]"
if [[ -f "vendor/vst3-host/mimageviewer-vst3-host.exe" ]]; then
    echo "  既に存在: vendor/vst3-host/mimageviewer-vst3-host.exe"
else
    echo "  ⚠️  vendor/vst3-host/mimageviewer-vst3-host.exe が未配置。"
    echo "      他 worktree やバックアップに既存ビルド済み exe があればコピー、"
    echo "      無ければ CMake で再ビルド (CLAUDE.md「VST3 host bridge 管理」節参照)。"
fi

echo "============================================================"
if [[ $model_errors -ne 0 ]]; then
    echo "ERROR: pinned model recovery failed; see docs/native-dependencies.md." >&2
    exit 1
fi
echo "完了。残っている警告があれば対応した上で:"
echo "  bash scripts/build-release.sh   (または PowerShell scripts/build-release.ps1)"
