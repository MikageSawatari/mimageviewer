//! Nightly observations. These values never own or advance product work.
use super::*;
use std::collections::BTreeSet;
use std::io::Write;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SurfaceIdentity {
    pub(crate) context_serial: u64,
    pub(crate) viewport_id: egui::ViewportId,
    pub(crate) hwnd: u64,
    pub(crate) backend_token: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PageIdentity {
    pub(crate) context_serial: u64,
    pub(crate) items_generation: u64,
    pub(crate) page_index: usize,
    pub(crate) item_identity: String,
}

impl From<&TestScriptContentProof> for PageIdentity {
    fn from(proof: &TestScriptContentProof) -> Self {
        Self {
            context_serial: proof.context_serial,
            items_generation: proof.items_generation,
            page_index: proof.page_index,
            item_identity: proof.item_identity.clone(),
        }
    }
}

impl PageIdentity {
    fn to_map(&self) -> Map {
        Map::from_iter([
            (
                "context_serial".into(),
                saturating_rhai_int(self.context_serial).into(),
            ),
            (
                "items_generation".into(),
                saturating_rhai_int(self.items_generation).into(),
            ),
            (
                "page_index".into(),
                optional_rhai_usize(Some(self.page_index)),
            ),
            ("item_identity".into(), self.item_identity.clone().into()),
        ])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DrawKind {
    Content(TestScriptPaintSourceKind),
    Loading,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PageDraw {
    pub(crate) identity: PageIdentity,
    pub(crate) kind: DrawKind,
    pub(crate) ops_done_at_draw: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrameDraw {
    pub(crate) surface: SurfaceIdentity,
    pub(crate) root_pass: u64,
    pub(crate) holdover: bool,
    pub(crate) pages: Vec<PageDraw>,
    pub(crate) ops_done_at_draw: u64,
}

impl FrameDraw {
    pub(super) fn new(
        surface: SurfaceIdentity,
        root_pass: u64,
        holdover: bool,
        pages: Vec<PageDraw>,
    ) -> Self {
        let ops_done_at_draw = pages.iter().map(|p| p.ops_done_at_draw).min().unwrap_or(0);
        Self {
            surface,
            root_pass,
            holdover,
            pages,
            ops_done_at_draw,
        }
    }

    fn to_map(&self) -> Map {
        Map::from_iter([
            (
                "unit".into(),
                if self.holdover { "holdover" } else { "current" }.into(),
            ),
            (
                "root_pass".into(),
                saturating_rhai_int(self.root_pass).into(),
            ),
            (
                "ops_done_at_draw".into(),
                saturating_rhai_int(self.ops_done_at_draw).into(),
            ),
            (
                "pages".into(),
                Dynamic::from_array(
                    self.pages
                        .iter()
                        .map(|page| {
                            let mut map = Map::new();
                            map.insert("identity".into(), page.identity.to_map().into());
                            let (kind, source) = match page.kind {
                                DrawKind::Content(source) => ("content", source.as_str()),
                                DrawKind::Loading => ("loading", ""),
                                DrawKind::Error => ("error", ""),
                            };
                            map.insert("kind".into(), kind.into());
                            map.insert("source".into(), source.into());
                            map.insert(
                                "ops_done_at_draw".into(),
                                saturating_rhai_int(page.ops_done_at_draw).into(),
                            );
                            map.into()
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct View {
    pub(crate) spread_mode: String,
    pub(crate) reading_flow: String,
    pub(crate) reading_direction: String,
    pub(crate) fit_mode: String,
    pub(crate) specified_scale: crate::settings::FullscreenSpecifiedScale,
    pub(crate) zoom: f64,
    pub(crate) rotations: Vec<(PageIdentity, i32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SurfaceSnapshot {
    pub(crate) surface: Option<SurfaceIdentity>,
    pub(crate) pages: Vec<PageIdentity>,
    pub(crate) blockers: Vec<String>,
    pub(crate) page_load: Vec<(PageIdentity, String)>,
    pub(crate) items_error: String,
    pub(crate) input_idle: bool,
    pub(crate) foreground: bool,
    pub(crate) view: View,
    pub(crate) draw: Option<FrameDraw>,
}

impl SurfaceSnapshot {
    pub(super) fn extend_map(&self, map: &mut Map) {
        map.insert(
            "surface".into(),
            self.surface
                .as_ref()
                .map(|s| {
                    Dynamic::from_map(Map::from_iter([
                        (
                            "context_serial".into(),
                            saturating_rhai_int(s.context_serial).into(),
                        ),
                        ("viewport".into(), format!("{:?}", s.viewport_id).into()),
                        ("hwnd".into(), format!("0x{:x}", s.hwnd).into()),
                        (
                            "backend_token".into(),
                            saturating_rhai_int(s.backend_token).into(),
                        ),
                    ]))
                })
                .unwrap_or(Dynamic::UNIT),
        );
        map.insert(
            "pages".into(),
            Dynamic::from_array(self.pages.iter().map(|p| p.to_map().into()).collect()),
        );
        map.insert(
            "blockers".into(),
            Dynamic::from_array(self.blockers.iter().cloned().map(Dynamic::from).collect()),
        );
        map.insert(
            "page_load".into(),
            Dynamic::from_array(
                self.page_load
                    .iter()
                    .map(|(p, state)| {
                        let mut map = Map::new();
                        map.insert("identity".into(), p.to_map().into());
                        map.insert("state".into(), state.clone().into());
                        map.into()
                    })
                    .collect(),
            ),
        );
        map.insert("items_error".into(), self.items_error.clone().into());
        map.insert("input_idle".into(), self.input_idle.into());
        map.insert("foreground".into(), self.foreground.into());
        let v = &self.view;
        map.insert(
            "view".into(),
            Dynamic::from_map(Map::from_iter([
                ("spread_mode".into(), v.spread_mode.clone().into()),
                ("reading_flow".into(), v.reading_flow.clone().into()),
                (
                    "reading_direction".into(),
                    v.reading_direction.clone().into(),
                ),
                ("fit_mode".into(), v.fit_mode.clone().into()),
                (
                    "specified_scale".into(),
                    Dynamic::from_map({
                        let axis = |s: crate::settings::SpecifiedScaleAxisSetting| {
                            let (unit, value) = match s.value {
                                crate::settings::SpecifiedScaleAxis::PercentTenths(n) => {
                                    ("PercentTenths", n)
                                }
                                crate::settings::SpecifiedScaleAxis::LogicalPixels(n) => {
                                    ("LogicalPixels", n)
                                }
                            };
                            Dynamic::from_map(Map::from_iter([
                                ("enabled".into(), s.enabled.into()),
                                ("unit".into(), unit.into()),
                                ("value".into(), i64::from(value).into()),
                            ]))
                        };
                        Map::from_iter([
                            ("width".into(), axis(v.specified_scale.width)),
                            ("height".into(), axis(v.specified_scale.height)),
                        ])
                    }),
                ),
                ("zoom".into(), v.zoom.into()),
                (
                    "rotations".into(),
                    Dynamic::from_array(
                        v.rotations
                            .iter()
                            .map(|(p, rotation)| {
                                let mut map = p.to_map();
                                map.insert("rotation".into(), i64::from(*rotation).into());
                                map.into()
                            })
                            .collect(),
                    ),
                ),
            ])),
        );
        map.insert(
            "draw".into(),
            self.draw
                .as_ref()
                .map(|d| Dynamic::from_map(d.to_map()))
                .unwrap_or(Dynamic::UNIT),
        );
    }
}

#[derive(Default)]
pub(super) struct OperationsDone {
    pub(super) contiguous: u64,
    out_of_order: BTreeSet<u64>,
}

impl OperationsDone {
    pub(super) fn mark(&mut self, op: u64) {
        if op <= self.contiguous {
            return;
        }
        self.out_of_order.insert(op);
        while self.out_of_order.remove(&(self.contiguous + 1)) {
            self.contiguous += 1;
        }
    }
}

pub(super) struct TraceWriter {
    writer: Box<dyn Write + Send>,
    bytes: usize,
}

impl TraceWriter {
    #[cfg(test)]
    pub(super) fn for_test(writer: Box<dyn Write + Send>, bytes: usize) -> Self {
        Self { writer, bytes }
    }
    pub(super) fn open(canonical_directory: &Path) -> Result<Self, String> {
        let writer = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(canonical_directory.join("trace.jsonl"))
            .map_err(|e| format!("cannot create trace.jsonl: {e}"))?;
        Ok(Self {
            writer: Box::new(writer),
            bytes: 0,
        })
    }

    pub(super) fn write(&mut self, value: serde_json::Value) -> Result<(), String> {
        let mut line =
            serde_json::to_vec(&value).map_err(|e| format!("cannot encode trace: {e}"))?;
        line.push(b'\n');
        if self.bytes.saturating_add(line.len()) > 16 * 1024 * 1024 {
            return Err("trace.jsonl exceeds 16 MiB".into());
        }
        self.writer
            .write_all(&line)
            .and_then(|_| self.writer.flush())
            .map_err(|e| format!("cannot write trace.jsonl: {e}"))?;
        self.bytes += line.len();
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct WorkerObservation {
    pub(super) last_op: u64,
    pub(super) trace: Option<TraceWriter>,
}

pub(super) fn dynamic_json(value: Dynamic) -> Result<serde_json::Value, String> {
    if value.is_unit() {
        return Ok(serde_json::Value::Null);
    }
    if value.is::<bool>() {
        return Ok(value.cast::<bool>().into());
    }
    if value.is::<rhai::INT>() {
        return Ok(value.cast::<rhai::INT>().into());
    }
    if value.is::<rhai::FLOAT>() {
        return Ok(serde_json::json!(value.cast::<rhai::FLOAT>()));
    }
    if value.is_string() {
        return Ok(value.cast::<ImmutableString>().to_string().into());
    }
    if value.is_array() {
        return value
            .cast::<rhai::Array>()
            .into_iter()
            .map(dynamic_json)
            .collect::<Result<Vec<_>, _>>()
            .map(serde_json::Value::Array);
    }
    if value.is_map() {
        return value
            .cast::<Map>()
            .into_iter()
            .map(|(k, v)| Ok((k.to_string(), dynamic_json(v)?)))
            .collect::<Result<serde_json::Map<_, _>, String>>()
            .map(serde_json::Value::Object);
    }
    Err("trace accepts only JSON values".into())
}

thread_local! {
    static PAGE_DRAWS: RefCell<HashMap<egui::ViewportId, Vec<PageDraw>>> = RefCell::new(HashMap::new());
}

pub(crate) fn begin_draw(ctx: &egui::Context) {
    PAGE_DRAWS.with(|draws| {
        draws.borrow_mut().insert(ctx.viewport_id(), Vec::new());
    });
}

pub(crate) fn record_page(ctx: &egui::Context, identity: PageIdentity, kind: DrawKind) {
    let ops_done_at_draw = runtime()
        .lock()
        .ok()
        .and_then(|r| r.as_ref().map(|r| r.operations.contiguous))
        .unwrap_or(0);
    PAGE_DRAWS.with(|draws| {
        if let Some(pages) = draws.borrow_mut().get_mut(&ctx.viewport_id()) {
            let page = PageDraw {
                identity,
                kind,
                ops_done_at_draw,
            };
            // A later submission of the same page replaces an earlier, obscured one.
            pages.retain(|p| p.identity != page.identity);
            pages.push(page);
        }
    });
}

pub(crate) fn finish_draw(ctx: &egui::Context, surface: Option<SurfaceIdentity>, holdover: bool) {
    let pages = PAGE_DRAWS.with(|d| {
        d.borrow_mut()
            .remove(&ctx.viewport_id())
            .unwrap_or_default()
    });
    let Some(surface) = surface else {
        return;
    };
    if let Ok(mut guard) = runtime().lock()
        && let Some(runtime) = guard.as_mut()
    {
        let frame = FrameDraw::new(
            surface.clone(),
            ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT),
            holdover,
            pages,
        );
        runtime.surface_draws.insert(surface, frame);
    }
}

/// Called only after the final input phase actually enters a RawInput queue.
pub(crate) fn input_released(op: u64) {
    if op == 0 {
        return;
    }
    if let Ok(mut guard) = runtime().lock()
        && let Some(runtime) = guard.as_mut()
    {
        runtime.input_ops_at_tail.push(op);
    }
}

#[cfg(all(test, windows, feature = "test-script"))]
pub(crate) fn with_input_release_observer_for_test(run: impl FnOnce(&dyn Fn() -> Vec<u64>)) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            runtime().lock().unwrap().take();
        }
    }
    assert!(
        runtime()
            .lock()
            .unwrap()
            .replace(super::tests::local_runtime())
            .is_none()
    );
    let _reset = Reset;
    run(&|| {
        runtime()
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .input_ops_at_tail
            .clone()
    });
}

pub(crate) fn input_idle() -> bool {
    crate::key_input::synthetic_input_is_idle() && !widget_click_in_progress()
}

pub(crate) fn record_demand(
    surface: Option<SurfaceIdentity>,
    key: String,
    pages: Vec<PageIdentity>,
) {
    if let Some(surface) = surface
        && let Ok(mut guard) = runtime().lock()
        && let Some(runtime) = guard.as_mut()
    {
        runtime.surface_demands.insert(surface, (key, pages));
    }
}

pub(crate) fn demand_pages(surface: &SurfaceIdentity, key: &str) -> Option<Vec<PageIdentity>> {
    let guard = runtime().lock().ok()?;
    let (recorded_key, pages) = guard.as_ref()?.surface_demands.get(surface)?;
    (recorded_key == key).then(|| pages.clone())
}
