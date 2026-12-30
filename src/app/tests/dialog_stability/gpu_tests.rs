//! §1.1277 review PNGs. Use the existing inert App scenes on both sides of the fix.
//! No fixed-product helpers or new production IDs belong in this module.
use super::*;
use egui::accesskit::Role;
use egui_kittest::TestRenderer;
use std::path::{Path, PathBuf};

struct ReviewFrames {
    // Keep the disposable profile and output-directory guards until GPU teardown.
    renderer: egui_kittest::LazyRenderer,
    output: Option<egui::FullOutput>,
    harness: Harness,
    case: Case,
}

impl ReviewFrames {
    fn new(name: &str) -> Self {
        let case = cases()
            .into_iter()
            .find(|case| case.name == name)
            .unwrap_or_else(|| panic!("missing review scene {name}"));
        let mut harness = Harness::new(Screen {
            size: [1600.0, 900.0],
            scale: 1.0,
        });
        harness.configure_display_defaults(&case);
        (case.open)(&mut harness.env.app, &harness.ctx);
        Self {
            renderer: egui_kittest::LazyRenderer::new(|| {
                crate::test_gpu_group::assert_gpu_test_group();
                egui_kittest::wgpu::WgpuTestRenderer::from_setup(crate::test_ui::wgpu_setup())
            }),
            output: None,
            harness,
            case,
        }
    }

    fn tick(&mut self, events: Vec<egui::Event>) {
        let h = &mut self.harness;
        let (dt, time) = h.fixed_clock.step();
        h.frame += 1;
        let mut output = h.backend.update(
            &mut FixtureApp {
                app: &mut h.env.app,
                prepare: self.case.before_frame,
                time,
                dt: dt as f32,
            },
            h.screen.input(events),
        );
        h.snapshot = probe::Snapshot::capture(&h.ctx, &output, (self.case.area)());
        self.renderer.handle_delta(&mut output.textures_delta);
        self.output = Some(output);
    }

    fn steps(&mut self, count: usize) {
        for _ in 0..count {
            self.tick(vec![]);
        }
    }

    fn widgets(&self) -> Vec<probe::Widget> {
        let h = &self.harness;
        let output = self.output.as_ref().expect("render a frame first");
        let layers = h
            .ctx
            .viewport(|viewport| viewport.prev_pass.widgets.layer_ids().collect::<Vec<_>>());
        layers
            .into_iter()
            .flat_map(|layer| {
                let snapshot = probe::Snapshot::capture_layer(&h.ctx, output, layer);
                snapshot.widgets.into_iter().chain(snapshot.invisible)
            })
            .collect()
    }

    fn click(&mut self, role: Role, label: &str) {
        let mut widget = self
            .widgets()
            .into_iter()
            .find(|w| w.role == role && w.text == label && w.enabled && w.clickable)
            .unwrap_or_else(|| panic!("{}: missing {role:?} {label}", self.case.name));
        if widget.clipped || !widget.interact.is_positive() {
            self.tick(vec![scroll_event(widget.id)]);
            self.steps(12);
            widget = self
                .widgets()
                .into_iter()
                .find(|w| w.id == widget.id && w.interact.is_positive())
                .unwrap_or_else(|| panic!("{}: cannot reveal {label}", self.case.name));
        }
        self.press(widget);
    }

    fn press(&mut self, widget: probe::Widget) {
        assert!(widget.interact.is_positive(), "{}", widget.text);
        let point = widget.interact.center();
        self.tick(vec![egui::Event::PointerMoved(point)]);
        assert_eq!(self.harness.ctx.layer_id_at(point), Some(widget.layer));
        for pressed in [true, false] {
            self.tick(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        self.steps(6);
    }

    fn combo(&mut self, label: &str, value: &str) {
        let popup = self
            .widgets()
            .iter()
            .find(|w| w.role == Role::ComboBox && w.text == label)
            .unwrap_or_else(|| panic!("{}: missing combo {label}", self.case.name))
            .id
            .with("popup");
        self.click(Role::ComboBox, label);
        let widget = self
            .widgets()
            .into_iter()
            .find(|w| {
                w.layer.id == popup
                    && w.text == value
                    && w.enabled
                    && w.clickable
                    && w.interact.is_positive()
            })
            .unwrap_or_else(|| panic!("{}: missing {label} item {value}", self.case.name));
        self.press(widget);
        assert!(!egui::Popup::is_any_open(&self.harness.ctx));
        assert!(self.widgets().iter().any(|widget| {
            widget.role == Role::ComboBox && widget.text == label && widget.value == value
        }));
    }

    fn phase(&mut self, index: usize) {
        let phase = &self.case.phases[index];
        (phase.apply)(&mut self.harness.env.app, &self.harness.ctx);
        self.steps(8);
    }

    fn save(&mut self, dir: &Path, prefix: &str, name: &str) {
        assert!(
            self.harness.snapshot.rect.is_some(),
            "missing review window {name}"
        );
        let image = self
            .renderer
            .render(
                &self.harness.ctx,
                self.output.as_ref().expect("render a frame first"),
            )
            .unwrap();
        assert_eq!(image.dimensions(), (1600, 900));
        image
            .save(dir.join(format!("{prefix}_{name}.png")))
            .unwrap();
    }
}

#[test]
#[ignore = "review PNGs; requires MIV_REVIEW_IMAGES_DIR and an offscreen GPU renderer"]
fn dialog_stability_1277_review_images() {
    let dir = PathBuf::from(
        std::env::var_os("MIV_REVIEW_IMAGES_DIR").expect("set MIV_REVIEW_IMAGES_DIR"),
    );
    let prefix = std::env::var("MIV_REVIEW_IMAGES_PREFIX").expect("set MIV_REVIEW_IMAGES_PREFIX");
    assert!(matches!(prefix.as_str(), "before" | "after"));
    std::fs::create_dir_all(&dir).unwrap();

    {
        let mut f = ReviewFrames::new("export_batch");
        f.steps(12);
        f.click(Role::RadioButton, "フォルダ");
        f.save(&dir, &prefix, "export_batch_folder");
        f.click(Role::RadioButton, "元と同じフォルダ");
        f.save(&dir, &prefix, "export_batch_source_folder");
    }
    {
        let mut f = ReviewFrames::new("image_combine_grid_labels_output");
        f.steps(12);
        f.combo("全体の比率", "固定しない");
        f.save(&dir, &prefix, "image_combine_grid_unconstrained");
        f.combo("全体の比率", "1:1");
        f.save(&dir, &prefix, "image_combine_grid_square");
        f.combo("形式", "PNG");
        f.save(&dir, &prefix, "image_combine_png");
        f.combo("形式", "JPEG");
        f.save(&dir, &prefix, "image_combine_jpeg");
        f.click(Role::RadioButton, "指定のフォルダ");
        f.save(&dir, &prefix, "image_combine_specified_folder");
    }
    {
        let mut f = ReviewFrames::new("export_dialog");
        f.steps(12);
        f.combo("形式", "PNG");
        f.save(&dir, &prefix, "fullscreen_export_png");
        f.combo("形式", "JPEG 95");
        f.save(&dir, &prefix, "fullscreen_export_jpeg");
    }
    for (scene, stem) in [
        ("folder_targets", "folder_targets"),
        ("auto_tag_remove", "auto_tag_remove"),
        ("transcript_delete", "transcript_delete"),
    ] {
        let mut f = ReviewFrames::new(scene);
        f.steps(12);
        f.save(&dir, &prefix, &format!("{stem}_counting"));
        f.phase(0);
        f.save(&dir, &prefix, &format!("{stem}_confirm"));
    }
    {
        let mut f = ReviewFrames::new("epub_convert");
        f.steps(12);
        f.save(&dir, &prefix, "epub_convert_confirm");
        f.phase(0);
        f.save(&dir, &prefix, "epub_convert_running");
    }
    {
        let mut f = ReviewFrames::new("metadata_transfer");
        f.steps(12);
        f.save(&dir, &prefix, "metadata_export_ready");
        f.phase(0);
        f.save(&dir, &prefix, "metadata_export_running");
        f.phase(1);
        f.save(&dir, &prefix, "metadata_export_complete");
    }
    {
        let mut f = ReviewFrames::new("preferences_transfer_exporting");
        f.steps(12);
        f.save(&dir, &prefix, "preferences_export_running");
        f.phase(0);
        f.save(&dir, &prefix, "preferences_export_complete");
    }
    {
        let mut f = ReviewFrames::new("subfolder_expansion_dialog");
        f.steps(12);
        f.combo("サイズ:", "すべて");
        f.save(&dir, &prefix, "subfolder_expansion_all");
        f.combo("サイズ:", "範囲指定");
        f.save(&dir, &prefix, "subfolder_expansion_range");
    }
    {
        // Preserve the real single-item Area memory before reopening with 120 items.
        let mut f = ReviewFrames::new("delete_confirm");
        f.steps(12);
        f.save(&dir, &prefix, "delete_confirm_single");
        f.harness.env.show_delete_confirm = false;
        f.harness.env.delete_targets.clear();
        f.harness.env.delete_confirm_label = None;
        f.steps(2);
        f.case = cases()
            .into_iter()
            .find(|case| case.name == "delete_confirm_many")
            .unwrap();
        (f.case.open)(&mut f.harness.env.app, &f.harness.ctx);
        let mut visible = false;
        for _ in 0..12 {
            f.tick(vec![]);
            if f.harness.snapshot.marker(f.case.marker) {
                visible = true;
                break;
            }
        }
        assert!(visible, "120-item confirmation must become visible");
        f.save(&dir, &prefix, "delete_confirm_many_first_visible");
        f.steps(12);
        f.save(&dir, &prefix, "delete_confirm_many");
        assert_eq!(f.harness.env.delete_targets.len(), 120);
        assert!(f.harness.env.delete_pending.is_none());
    }
}
