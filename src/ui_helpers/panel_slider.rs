//! All sliders in the main crate share stable identity and rail-only reset behavior.
//! Numeric editing is delegated intact to egui (including the §1.445 get/set fix).
use eframe::egui::{self, Widget};
use std::ops::RangeInclusive;
use std::panic::Location;

type Formatter<'a> = Box<dyn Fn(f64, RangeInclusive<usize>) -> String + 'a>;
type Parser<'a> = Box<dyn Fn(&str) -> Option<f64> + 'a>;

enum SliderValue<'a, N> {
    Stored(&'a mut N),
    GetSet(Box<dyn FnMut(Option<f64>) -> f64 + 'a>),
}

impl<N: egui::emath::Numeric> SliderValue<'_, N> {
    fn get(&mut self) -> N {
        match self {
            Self::Stored(value) => **value,
            Self::GetSet(value) => N::from_f64(value(None)),
        }
    }
    fn set(&mut self, new_value: N) {
        match self {
            Self::Stored(value) => **value = new_value,
            Self::GetSet(value) => {
                value(Some(new_value.to_f64()));
            }
        }
    }
}

#[must_use = "add the slider to a Ui"]
pub(crate) struct PanelSlider<'a, N: egui::emath::Numeric> {
    value: SliderValue<'a, N>,
    range: RangeInclusive<N>,
    source: &'static Location<'static>,
    id_salt: Option<egui::Id>,
    text: egui::WidgetText,
    accessibility_label: Option<String>,
    reset_to: Option<N>,
    logarithmic: bool,
    smart_aim: bool,
    step: Option<f64>,
    decimals: Option<usize>,
    suffix: String,
    formatter: Option<Formatter<'a>>,
    parser: Option<Parser<'a>>,
    clamping: egui::SliderClamping,
    show_value: bool,
    integer: bool,
    update_while_editing: bool,
}

impl<'a, N: egui::emath::Numeric> PanelSlider<'a, N> {
    #[track_caller]
    pub(crate) fn new(value: &'a mut N, range: impl Into<RangeInclusive<N>>) -> Self {
        Self::with_value(SliderValue::Stored(value), range.into(), Location::caller())
    }

    fn with_value(
        value: SliderValue<'a, N>,
        range: RangeInclusive<N>,
        source: &'static Location<'static>,
    ) -> Self {
        Self {
            value,
            range,
            source,
            id_salt: None,
            text: Default::default(),
            accessibility_label: None,
            reset_to: None,
            logarithmic: false,
            smart_aim: true,
            step: None,
            decimals: None,
            suffix: String::new(),
            formatter: None,
            parser: None,
            clamping: egui::SliderClamping::Always,
            show_value: true,
            integer: false,
            update_while_editing: true,
        }
    }

    pub(crate) fn id_salt(mut self, salt: impl egui::AsIdSalt) -> Self {
        self.id_salt = Some(egui::Id::new(salt));
        self
    }
    pub(crate) fn text(mut self, text: impl Into<egui::WidgetText>) -> Self {
        self.text = text.into();
        self
    }
    pub(crate) fn accessibility_label(mut self, label: impl Into<String>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }
    pub(crate) fn reset_to(mut self, value: N) -> Self {
        self.reset_to = Some(value);
        self
    }
    pub(crate) fn logarithmic(mut self, value: bool) -> Self {
        self.logarithmic = value;
        self
    }
    pub(crate) fn smart_aim(mut self, value: bool) -> Self {
        self.smart_aim = value;
        self
    }
    pub(crate) fn step_by(mut self, value: f64) -> Self {
        self.step = Some(value);
        self
    }
    pub(crate) fn fixed_decimals(mut self, value: usize) -> Self {
        self.decimals = Some(value);
        self
    }
    pub(crate) fn suffix(mut self, value: impl Into<String>) -> Self {
        self.suffix = value.into();
        self
    }
    pub(crate) fn custom_formatter(
        mut self,
        value: impl Fn(f64, RangeInclusive<usize>) -> String + 'a,
    ) -> Self {
        self.formatter = Some(Box::new(value));
        self
    }
    pub(crate) fn custom_parser(mut self, value: impl Fn(&str) -> Option<f64> + 'a) -> Self {
        self.parser = Some(Box::new(value));
        self
    }
    pub(crate) fn clamping(mut self, value: egui::SliderClamping) -> Self {
        self.clamping = value;
        self
    }
    pub(crate) fn show_value(mut self, value: bool) -> Self {
        self.show_value = value;
        self
    }
    pub(crate) fn integer(mut self) -> Self {
        self.integer = true;
        self
    }

    /// Defer only keyboard numeric edits; rail/knob dragging remains immediate.
    pub(crate) fn update_while_editing(mut self, update: bool) -> Self {
        self.update_while_editing = update;
        self
    }
}

impl<'a> PanelSlider<'a, f64> {
    #[track_caller]
    pub(crate) fn from_get_set(
        range: RangeInclusive<f64>,
        value: impl FnMut(Option<f64>) -> f64 + 'a,
    ) -> Self {
        Self::with_value(
            SliderValue::GetSet(Box::new(value)),
            range,
            Location::caller(),
        )
    }
}

impl<N: egui::emath::Numeric> Widget for PanelSlider<'_, N> {
    fn ui(mut self, ui: &mut egui::Ui) -> egui::Response {
        let label = self
            .accessibility_label
            .as_deref()
            .unwrap_or_else(|| self.text.text())
            .to_owned();
        // Labels distinguish repeated controls at one callsite; source identity
        // distinguishes equal labels in the same scope. Never use the auto counter.
        let salt = self.id_salt.unwrap_or_else(|| {
            egui::Id::new((
                self.source.file(),
                self.source.line(),
                self.source.column(),
                &label,
            ))
        });
        let id = ui.make_persistent_id(("adjustment_panel_slider", salt));
        let width = ui.spacing().slider_width;
        let height = ui
            .text_style_height(&egui::TextStyle::Body)
            .max(ui.spacing().interact_size.y);
        #[cfg(test)]
        let sample = RECORDS.with_borrow(|records| records.is_some()).then(|| {
            sample_input::<N>(
                &self.range,
                self.step,
                self.decimals,
                self.parser.as_deref(),
            )
        });
        let (response, _rail_rect, _handle_rect) = ui
            .scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
                let rail_rect =
                    egui::Rect::from_min_size(ui.next_widget_position(), egui::vec2(width, height));
                let mut slider = match &mut self.value {
                    SliderValue::Stored(value) => {
                        egui::Slider::new(&mut **value, self.range.clone())
                    }
                    SliderValue::GetSet(value) => egui::Slider::from_get_set(
                        self.range.start().to_f64()..=self.range.end().to_f64(),
                        value.as_mut(),
                    ),
                }
                .text(self.text)
                .logarithmic(self.logarithmic)
                .smart_aim(self.smart_aim)
                .clamping(self.clamping)
                .update_while_editing(self.update_while_editing)
                .show_value(self.show_value);
                if self.integer {
                    slider = slider.integer();
                }
                if let Some(step) = self.step {
                    slider = slider.step_by(step);
                }
                if let Some(decimals) = self.decimals {
                    slider = slider.fixed_decimals(decimals);
                }
                if !self.suffix.is_empty() {
                    slider = slider.suffix(self.suffix);
                }
                if let Some(formatter) = self.formatter {
                    slider = slider.custom_formatter(formatter);
                }
                if let Some(parser) = self.parser {
                    slider = slider.custom_parser(parser);
                }
                #[cfg(test)]
                let paint_start = sample.as_ref().map(|_| {
                    ui.ctx().graphics(|graphics| {
                        graphics
                            .get(ui.layer_id())
                            .map_or(0, |list| list.next_idx().0)
                    })
                });
                let mut response = ui.add(slider);
                #[cfg(test)]
                let handle_rect =
                    paint_start.and_then(|start| painted_handle_rect(ui, start, rail_rect));
                #[cfg(not(test))]
                let handle_rect = ();
                // A click-only owner ABOVE the drag-only rail preserves both hits
                // (egui::hit_test_on_close). It is non-focusable and excludes the
                // number editor. SliderCore::desired_size defines this rail size.
                let reset = self
                    .reset_to
                    .map(|_| ui.interact(rail_rect, id.with("rail_reset"), egui::Sense::CLICK));
                if let (Some(reset), Some(default)) = (reset, self.reset_to)
                    && reset.double_clicked()
                    && self.value.get() != default
                {
                    let previous = self.value.get();
                    self.value.set(default);
                    if self.value.get() != previous {
                        response.mark_changed();
                    }
                }
                if !label.is_empty() {
                    super::set_accessibility_label(&response, &label);
                }
                (response, rail_rect, handle_rect)
            })
            .inner;
        #[cfg(test)]
        if let Some(sample) = sample {
            record(PanelSliderRecord {
                id,
                label,
                rect: response.rect,
                rail_rect: _rail_rect,
                handle_rect: _handle_rect,
                range: self.range.start().to_f64()..=self.range.end().to_f64(),
                value: self.value.get().to_f64(),
                step: self
                    .step
                    .or_else(|| (N::INTEGRAL || self.integer).then_some(1.0)),
                integral: N::INTEGRAL || self.integer,
                reset_to: self.reset_to.map(|value| value.to_f64()),
                enabled: ui.is_enabled(),
                update_while_editing: self.update_while_editing,
                source_file: self.source.file(),
                source_line: self.source.line(),
                custom_parser: sample.2,
                sample_input: sample.0,
                sample_value: sample.1,
            });
        }
        response
    }
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct PanelSliderRecord {
    pub(crate) id: egui::Id,
    pub(crate) label: String,
    pub(crate) rect: egui::Rect,
    pub(crate) rail_rect: egui::Rect,
    pub(crate) handle_rect: Option<egui::Rect>,
    pub(crate) range: RangeInclusive<f64>,
    pub(crate) value: f64,
    pub(crate) step: Option<f64>,
    pub(crate) integral: bool,
    pub(crate) reset_to: Option<f64>,
    pub(crate) enabled: bool,
    pub(crate) update_while_editing: bool,
    pub(crate) source_file: &'static str,
    pub(crate) source_line: u32,
    pub(crate) custom_parser: bool,
    pub(crate) sample_input: String,
    pub(crate) sample_value: f64,
}

#[cfg(test)]
thread_local! {
    static RECORDS: std::cell::RefCell<Option<Vec<PanelSliderRecord>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn begin_panel_slider_recording() {
    RECORDS.with_borrow_mut(|records| *records = Some(Vec::new()));
}
#[cfg(test)]
pub(crate) fn take_panel_slider_records() -> Vec<PanelSliderRecord> {
    RECORDS.with_borrow_mut(|records| records.take().unwrap_or_default())
}
#[cfg(test)]
fn record(value: PanelSliderRecord) {
    RECORDS.with_borrow_mut(|records| {
        if let Some(records) = records {
            records.push(value);
        }
    });
}

/// Inspect only this slider's fresh paint commands, before tessellation. egui's
/// default handle is Rect, and themes can also select Circle. Neither the thin
/// rail/fill nor the number field is a handle. Tests consume this geometry instead
/// of assuming a particular shape in the frame's combined output.
#[cfg(test)]
fn painted_handle_rect(ui: &egui::Ui, start: usize, rail: egui::Rect) -> Option<egui::Rect> {
    fn collect(shape: &egui::Shape, rail: egui::Rect, handles: &mut Vec<egui::Rect>) {
        let rect = match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, rail, handles);
                }
                return;
            }
            egui::Shape::Circle(shape) => {
                egui::Rect::from_center_size(shape.center, egui::Vec2::splat(2.0 * shape.radius))
            }
            egui::Shape::Rect(shape) => shape.rect,
            _ => return,
        };
        if rail.contains(rect.center())
            && rect.height() > rail.height() * 0.5
            && rect.width() < rail.height() * 2.0
        {
            handles.push(rect);
        }
    }
    ui.ctx().graphics(|graphics| {
        let mut handles = Vec::new();
        if let Some(list) = graphics.get(ui.layer_id()) {
            for shape in list.all_entries().skip(start) {
                collect(&shape.shape, rail, &mut handles);
            }
        }
        assert!(
            handles.len() <= 1,
            "ambiguous slider handle paint: {handles:?}"
        );
        handles.pop()
    })
}

#[cfg(test)]
fn sample_input<N: egui::emath::Numeric>(
    range: &RangeInclusive<N>,
    step: Option<f64>,
    decimals: Option<usize>,
    parser: Option<&(dyn Fn(&str) -> Option<f64> + '_)>,
) -> (String, f64, bool) {
    let min = range.start().to_f64().min(range.end().to_f64());
    let max = range.start().to_f64().max(range.end().to_f64());
    let candidates = [
        100.0, 25.0, 50.0, 2.0, 0.25, 0.5, 1.0, 0.1, 0.0, -1.0, -2.0, min, max,
    ];
    let allowed = |value: &f64| {
        *value >= min
            && *value <= max
            && (!N::INTEGRAL || value.fract() == 0.0)
            && step.is_none_or(|step| {
                let steps = (*value - min) / step;
                (steps - steps.round()).abs() < 1e-5
            })
            && decimals.is_none_or(|decimals| {
                let scaled = *value * 10_f64.powi(decimals as i32);
                (scaled - scaled.round()).abs() < 1e-5
            })
    };
    let target = candidates
        .into_iter()
        .find(|value| *value > min && *value < max && allowed(value))
        .or_else(|| candidates.into_iter().find(allowed))
        .unwrap_or(min);
    let mut text = target.to_string();
    // A leading zero would publish 0 before the decimal point is entered. Some
    // released callers enforce a sibling-dependent lower bound AFTER Slider,
    // which is a real external edit and correctly replaces DragValue's text.
    // Start fractional inputs with '.' so their first parsed prefix is nonzero.
    if text.starts_with("0.") {
        text.remove(0);
    } else if text.starts_with("-0.") {
        text.remove(1);
    }
    if text.contains('.') {
        while text.chars().filter(|ch| ch.is_ascii_digit()).count() < 3 {
            text.push('0');
        }
    } else if let Some(number) = text.strip_prefix('-') {
        text = format!("-{number:0>3}");
    } else {
        text = format!("{text:0>3}");
    }
    if let Some(parser) = parser {
        // The current percent editor accepts display units (100 means 1.0).
        for input in ["100", "025", "001"] {
            if let Some(value) = parser(input)
                && value >= min
                && value <= max
            {
                return (input.into(), N::from_f64(value).to_f64(), true);
            }
        }
    }
    (text, N::from_f64(target).to_f64(), parser.is_some())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod general_tests;

#[cfg(test)]
mod input_test;
#[cfg(test)]
pub(crate) use input_test::assert_numeric_commit_transitions;
#[cfg(test)]
pub(crate) use input_test::assert_numeric_entry_survives_conditional_rows;

#[cfg(test)]
pub(crate) mod source_audit;
