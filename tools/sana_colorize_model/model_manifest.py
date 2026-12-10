"""Pinned Sana INT8 assets; verified against the local research originals and DML copies."""
from pathlib import Path
import json
MODEL_ID = "sana-colorize-v1-int8-dml"
LICENSE = "Apache-2.0"
UPSTREAM_REVISION = "4ce79a17ba0d7d18936c6f444ad072ddb79a51d7"
SOURCE_REVISION = "f2ac5248c547f37df8846e6f774771b8b992b0e6"
MODELS = {
    "encode.onnx": (1684246, "36406fa7e566523132c909d2c2227b9889d5773ae14db551f1276c490e33a8ad"),
    "encode.onnx.data": (619772608, "c07cdc3be569c456351fbcc8daef4621bfd8a71fac8f4a27eca6693022841422"),
    "head.onnx": (63090112, "341859d3ae92965ea753410e789227b77c12b1a078b134e96a91179b0f04c5d5"),
    "blocks.onnx": (1377207205, "a8d97706ad9dfdb57e3f3b72f31cad64fa2fa303faaa5682a848105c6ae2477a"),
    "out.onnx": (153479, "cbed3ec81262bbff1aa8c7ea103087db4a4238194821c99a0f3501cf5ba93317"),
    "decode.onnx": (1652808, "2e5efe4f86ffea2bce1cd36e7141644a713f735ac0f6ff0f37797801be992a53"),
    "decode.onnx.data": (636892672, "2774d47d643e4c0c4ca7088c723e264c1e5332cf87134e65ca3284a08847fc58"),
}
PATCHES = json.loads(Path(__file__).with_name("directml_patches.json").read_text(encoding="utf-8"))
PATCHED_MODELS = {name: (size, PATCHES[name]["sha256"] if name in PATCHES else sha) for name, (size, sha) in MODELS.items()}
LICENSE_FILE = (10850, "8173d5c29b4f956d532781d2b86e4e30f83e6b7878dce18c919451d6ba707c90")
