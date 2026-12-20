//! Stable inference identity; display mixing deliberately does not belong here.
use super::input::SanaInput;
use super::tags::AiColorizeTags;
use sha2::{Digest, Sha256};

pub const LIGHT_V6_SAMPLER_ID: &str = "light-v6-gen-zero-sam-zero-wd14-v1";

pub const SAMPLER_ID: &str = "sana-v1-s20-cfg2-shift3-seed0-cache0.15";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AiColorizeKey(pub [u8; 32]);

impl AiColorizeKey {
    pub fn new(input: &SanaInput, tags: AiColorizeTags, model_id: &str) -> Self {
        Self::new_with_sampler(
            input,
            tags,
            model_id,
            match input.kind {
                super::input::AiColorizeInputKind::Sana => SAMPLER_ID,
                super::input::AiColorizeInputKind::LightV6 => LIGHT_V6_SAMPLER_ID,
            },
        )
    }

    pub fn new_with_sampler(
        input: &SanaInput,
        tags: AiColorizeTags,
        model_id: &str,
        sampler: &str,
    ) -> Self {
        let mut hash = Sha256::new();
        // The sampler and model ID are fixed versioned identifiers.
        hash.update(sampler.as_bytes());
        hash.update(model_id.as_bytes());
        let tags = match input.kind {
            super::input::AiColorizeInputKind::Sana => tags,
            super::input::AiColorizeInputKind::LightV6 => AiColorizeTags::default(),
        };
        hash.update(tags.ids());
        hash.update(input.digest);
        Self(hash.finalize().into())
    }

    pub fn hex(self) -> String {
        use std::fmt::Write;
        let mut text = String::with_capacity(64);
        for byte in self.0 {
            write!(&mut text, "{byte:02x}").expect("String write");
        }
        text
    }
}

#[cfg(test)]
mod sana_colorize_key_tests {
    use super::*;
    #[test]
    fn light_v6_preserves_released_sana_key_and_tag_identity() {
        let input = SanaInput {
            kind: crate::ai::sana_colorize::input::AiColorizeInputKind::Sana,
            w: 32,
            h: 32,
            luma: vec![1; 1024],
            digest: [3; 32],
        };
        let tags = AiColorizeTags::default();
        let key = AiColorizeKey::new(&input, tags, "model");
        assert_eq!(key, AiColorizeKey::new(&input, tags, "model"));
        // Independent hashlib fixture for sampler || model || tags || digest.
        assert_eq!(
            key.hex(),
            "99e0ba1f173cc04bdb3b9b4ebad89ad225ffd9407b817732f313af870b6b728c"
        );
        assert_eq!(key.hex().len(), 64);
        assert!(
            key.hex()
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        for index in 0..5 {
            let mut values = [0; 5];
            values[index] = 1;
            let changed = AiColorizeTags {
                mood: values[0],
                time_of_day: values[1],
                lighting: values[2],
                saturation: values[3],
                palette: values[4],
            };
            assert_ne!(key, AiColorizeKey::new(&input, changed, "model"));
        }
        assert_ne!(key, AiColorizeKey::new(&input, tags, "other"));
        assert_ne!(
            key,
            AiColorizeKey::new_with_sampler(&input, tags, "model", "other")
        );
        let changed = SanaInput {
            digest: [4; 32],
            ..input
        };
        assert_ne!(key, AiColorizeKey::new(&changed, tags, "model"));
        // There is no mix argument: all display mix values share this identity.
    }

    #[test]
    fn light_v6_key_ignores_tags_and_constructor_has_no_compose_argument() {
        let input = SanaInput::from_edit_result_with_kind(
            &eframe::egui::ColorImage::filled([1, 1], eframe::egui::Color32::WHITE),
            super::super::input::AiColorizeInputKind::LightV6,
        );
        let default = AiColorizeTags::default();
        let changed = AiColorizeTags {
            mood: 1,
            time_of_day: 1,
            lighting: 1,
            saturation: 1,
            palette: 1,
        };
        let key = AiColorizeKey::new(&input, default, crate::light_v6_colorize_addon::MODEL_ID);
        assert_eq!(
            key,
            AiColorizeKey::new(&input, changed, crate::light_v6_colorize_addon::MODEL_ID)
        );
        assert_eq!(
            key,
            AiColorizeKey::new_with_sampler(
                &input,
                changed,
                crate::light_v6_colorize_addon::MODEL_ID,
                LIGHT_V6_SAMPLER_ID
            )
        );
        // Pin the stage A API: only input, tags and model ID participate.
        // Actual compose-mode switching belongs to stage B integration tests.
        let constructor: fn(&SanaInput, AiColorizeTags, &str) -> AiColorizeKey = AiColorizeKey::new;
        assert_eq!(
            key,
            constructor(&input, default, crate::light_v6_colorize_addon::MODEL_ID)
        );
        assert_ne!(
            key,
            AiColorizeKey::new_with_sampler(
                &input,
                default,
                crate::light_v6_colorize_addon::MODEL_ID,
                SAMPLER_ID
            )
        );
    }
}
