//! 同梱モデルの固定値。build.rs と model_manager の検査で共有する。
// Before changing a pin, run:
// python scripts/patch_realcugan_onnx.py --check-pads <file>
// DirectML can return zeros for negative Pad widths; crops must use Slice.

pub struct EmbeddedModelPin {
    pub filename: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

pub const EMBEDDED_MODEL_PINS: &[EmbeddedModelPin] = &[
    EmbeddedModelPin {
        filename: "realesr_general_x4v3.onnx",
        bytes: 4_871_181,
        sha256: "09b757accd747d7e423c1d352b3e8f23e77cc5742d04bae958d4eb8082b76fa4",
    },
    EmbeddedModelPin {
        filename: "realcugan_4x_conservative.onnx",
        bytes: 5_649_435,
        sha256: "479e71ae87f5cdb4510b132e915674f29f4c1170fd40f154c4e5dfe7d75b8196",
    },
    EmbeddedModelPin {
        filename: "migan.onnx",
        bytes: 29_541_096,
        sha256: "bb7189b2523b8485d9dd6baa2e7e8bccce4493760daa33ffcd432f667945bf62",
    },
    EmbeddedModelPin {
        filename: "face_detection_yunet_2026may.onnx",
        bytes: 229_738,
        sha256: "ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0",
    },
];
