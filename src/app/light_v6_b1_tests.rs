//! Headless B1 key, settings and proxy regression tests.
use super::*;
use crate::colorize::{ColorizeMethod, ColorizeMode};

#[test]
fn light_v6_method_serde_and_helpers_preserve_released_values() {
    use crate::ai::sana_colorize::{compose::AiCompose, input::AiColorizeInputKind};
    for (method, name, model, compose) in [
        (ColorizeMethod::Lut, "lut", None, None),
        (
            ColorizeMethod::Ai,
            "ai",
            Some(AiColorizeInputKind::Sana),
            Some(AiCompose::Chroma),
        ),
        (
            ColorizeMethod::LightV6Chroma,
            "light_v6_chroma",
            Some(AiColorizeInputKind::LightV6),
            Some(AiCompose::Chroma),
        ),
        (
            ColorizeMethod::LightV6Rgb,
            "light_v6_rgb",
            Some(AiColorizeInputKind::LightV6),
            Some(AiCompose::Rgb),
        ),
        (ColorizeMethod::Unknown, "unknown", None, None),
    ] {
        let json = serde_json::to_string(&method).unwrap();
        assert_eq!(json, format!("\"{name}\""));
        assert_eq!(
            serde_json::from_str::<ColorizeMethod>(&json).unwrap(),
            method
        );
        assert_eq!(method.ai_model(), model);
        assert_eq!(method.ai_compose(), compose);
        assert_eq!(method.is_ai(), model.is_some());
    }
    assert_eq!(
        serde_json::from_str::<ColorizeMethod>("\"future_method\"").unwrap(),
        ColorizeMethod::Unknown
    );
    assert_eq!(
        crate::colorize::ColorizeParams::default().method,
        ColorizeMethod::Lut
    );
}

#[test]
fn light_v6_final_ai_key_separates_models_but_shares_compose_variants() {
    let app = App::default();
    let mut params = crate::adjustment::AdjustParams::default();
    let snapshot = app.mangajanai_addon.snapshot();
    let key = |params: &crate::adjustment::AdjustParams| {
        hash_adjust_color_ai_params(
            params,
            app.settings.ai_feature_mode,
            &snapshot,
            app.ai_size_limit_key(params),
        )
    };
    let lut = key(&params);
    params.colorize.method = ColorizeMethod::Ai;
    let sana = key(&params);
    params.colorize.method = ColorizeMethod::LightV6Chroma;
    let chroma = key(&params);
    params.colorize.method = ColorizeMethod::LightV6Rgb;
    assert_eq!(chroma, key(&params));
    assert_ne!(lut, sana);
    assert_ne!(sana, chroma);
    assert_ne!(lut, chroma);
    let rgb_final = app.final_composite_params_hash(&params);
    params.colorize.method = ColorizeMethod::LightV6Chroma;
    assert_ne!(rgb_final, app.final_composite_params_hash(&params));
}

#[test]
fn light_v6_rendition_uses_the_shared_compositor_for_both_modes() {
    use crate::ai::sana_colorize::{AiColorizeResult, compose::compose_ai};
    let base = egui::ColorImage::new([2, 2], vec![egui::Color32::from_gray(120); 4]);
    let result = AiColorizeResult {
        w: 2,
        h: 2,
        rgb: vec![210, 50, 90].repeat(4),
    };
    for method in [ColorizeMethod::LightV6Chroma, ColorizeMethod::LightV6Rgb] {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.mode = ColorizeMode::AllImages;
        params.colorize.method = method;
        params.colorize.ai_mix = 70;
        let rendition =
            build_passthrough_rendition_pixels(&base, &params, None, None, Some(&result));
        let expected = compose_ai(method.ai_compose().unwrap(), &base, &result, 70);
        assert_eq!(rendition.pixels.unwrap().pixels(), expected.pixels());
    }
}
