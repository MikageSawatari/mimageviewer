//! Diagnostic ownership only: page identity never participates in scheduling.
use mimageviewer_safe_log::{SafeFields, SafeValue};
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;

type Fields = Vec<(&'static str, SafeValue)>;
static NEXT_TRACE_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn emit(kind: &str, fields: &[(&str, SafeValue)]) {
    crate::perf_event!(
        "ai_colorize",
        kind,
        seq = 0,
        SafeFields::from_pairs(fields.iter().cloned())
    );
}

pub(super) struct PageTrace {
    id: u64,
    idx: usize,
    items_generation: u64,
    context: u64,
    composite_key: String,
    requested_at: Instant,
    state: Mutex<PageState>,
}

struct PageState {
    request_id: u64,
    key: Option<String>,
    texture_id: Option<egui::TextureId>,
    route: &'static str,
    display_since: Option<Instant>,
    completed: bool,
}

impl PageTrace {
    pub(super) fn new(
        idx: usize,
        context: u64,
        composite_key: String,
        items_generation: u64,
        display: bool,
        now: Instant,
    ) -> Self {
        Self {
            id: NEXT_TRACE_ID.fetch_add(1, Ordering::Relaxed),
            idx,
            context,
            composite_key,
            items_generation,
            requested_at: now,
            state: Mutex::new(PageState {
                request_id: 0,
                key: None,
                texture_id: None,
                route: "unknown",
                display_since: display.then_some(now),
                completed: false,
            }),
        }
    }

    fn fields(&self, state: &PageState) -> Fields {
        let mut fields = vec![
            ("trace_id", crate::perf_value!(self.id)),
            ("idx", crate::perf_value!(self.idx)),
            (
                "items_generation",
                crate::perf_value!(self.items_generation),
            ),
            ("context", crate::perf_value!(self.context)),
            (
                "composite_key",
                crate::perf_value!(self.composite_key.as_str()),
            ),
            ("request_id", crate::perf_value!(state.request_id)),
            ("display", crate::perf_value!(state.display_since.is_some())),
        ];
        if let Some(key) = &state.key {
            fields.push(("key", crate::perf_value!(key)));
        }
        if let Some(texture_id) = &state.texture_id {
            let (kind, id) = match texture_id {
                egui::TextureId::Managed(id) => ("managed", *id),
                egui::TextureId::User(id) => ("user", *id),
            };
            fields.push(("texture_id", crate::perf_value!(id)));
            fields.push(("texture_kind", crate::perf_value!(kind)));
        }
        fields
    }

    pub(super) fn perf_fields(&self) -> Fields {
        self.fields(&self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(super) fn request(&self) {
        let fields = self.perf_fields();
        emit("page_request", &fields);
        if self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .display_since
            .is_some()
        {
            emit("display_begin", &fields);
        }
    }

    pub(super) fn display(&self, display: bool, now: Instant) {
        self.display_with(display, now, emit);
    }

    fn display_with(
        &self,
        display: bool,
        now: Instant,
        emit: impl FnOnce(&str, &[(&str, SafeValue)]),
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.completed || state.display_since.is_some() == display {
            return;
        }
        let previous = state.display_since;
        state.display_since = display.then_some(now);
        let mut fields = self.fields(&state);
        if let Some(started) = previous {
            fields.push((
                "ms",
                crate::perf_value!(now.saturating_duration_since(started).as_secs_f64() * 1000.0),
            ));
        }
        drop(state);
        emit(
            if display {
                "display_begin"
            } else {
                "display_end"
            },
            &fields,
        );
    }

    pub(super) fn source(&self, key: String, route: &'static str, request_id: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.key = Some(key);
        state.route = route;
        state.request_id = request_id;
    }

    pub(super) fn adopted_texture(&self, texture_id: egui::TextureId) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .texture_id = Some(texture_id);
    }

    pub(super) fn submitted(
        &self,
        key: String,
        request_id: u64,
        coalesced: bool,
        priority: &'static str,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.key = Some(key);
        state.request_id = request_id;
        let mut fields = self.fields(&state);
        fields.push(("coalesced", crate::perf_value!(coalesced)));
        fields.push(("priority", crate::perf_value!(priority)));
        drop(state);
        emit("submit", &fields);
    }

    pub(super) fn complete(&self, outcome: &'static str, reason: Option<&str>) {
        self.complete_with(outcome, reason, Instant::now(), emit);
    }

    fn complete_with(
        &self,
        outcome: &'static str,
        reason: Option<&str>,
        now: Instant,
        emit: impl FnOnce(&str, &[(&str, SafeValue)]),
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.completed {
            return;
        }
        state.completed = true;
        let request_ms = now
            .saturating_duration_since(self.requested_at)
            .as_secs_f64()
            * 1000.0;
        let display_ms = state
            .display_since
            .map(|started| now.saturating_duration_since(started).as_secs_f64() * 1000.0);
        let mut fields = self.fields(&state);
        fields.extend([
            (
                "route",
                crate::perf_value!(if outcome == "applied" {
                    state.route
                } else {
                    outcome
                }),
            ),
            ("outcome", crate::perf_value!(outcome)),
            ("request_ms", crate::perf_value!(request_ms)),
            ("ms", crate::perf_value!(display_ms.unwrap_or(request_ms))),
            ("display_ms", crate::perf_value!(display_ms)),
        ]);
        if let Some(reason) = reason {
            fields.push(("reason", crate::perf_value!(reason)));
        }
        drop(state);
        emit("page_complete", &fields);
    }
}

impl Drop for PageTrace {
    fn drop(&mut self) {
        if crate::perf::is_enabled() {
            self.complete("cancelled", Some("page_owner_dropped"));
        }
    }
}

#[derive(Default)]
pub(super) struct WorkerIdle {
    next_id: u64,
    started: Option<(u64, Instant)>,
}

impl WorkerIdle {
    pub(super) fn begin(&mut self, now: Instant, emit: impl FnOnce(&str, &[(&str, SafeValue)])) {
        if self.started.is_some() {
            return;
        }
        self.next_id += 1;
        self.started = Some((self.next_id, now));
        emit(
            "worker_idle_begin",
            &[
                ("idle_id", crate::perf_value!(self.next_id)),
                ("state", crate::perf_value!("loaded")),
            ],
        );
    }

    pub(super) fn end(
        &mut self,
        now: Instant,
        reason: &'static str,
        request_id: Option<u64>,
        emit: impl FnOnce(&str, &[(&str, SafeValue)]),
    ) {
        let Some((id, started)) = self.started.take() else {
            return;
        };
        emit(
            "worker_idle_end",
            &[
                ("idle_id", crate::perf_value!(id)),
                ("reason", crate::perf_value!(reason)),
                ("request_id", crate::perf_value!(request_id)),
                (
                    "ms",
                    crate::perf_value!(
                        now.saturating_duration_since(started).as_secs_f64() * 1000.0
                    ),
                ),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::time::Duration;

    #[test]
    fn ai_colorize_page_complete_records_three_sources_failure_and_cancellation_once() {
        let now = Instant::now();
        let mut context_number = None;
        for (route, outcome) in [
            ("infer", "applied"),
            ("disk", "applied"),
            ("memory", "applied"),
            ("infer", "failed"),
            ("infer", "cancelled"),
            ("unknown", "unavailable"),
        ] {
            let trace = PageTrace::new(7, 0, "composite".into(), 17, false, now);
            trace.source("sana-key".into(), route, 42);
            if outcome == "applied" {
                trace.adopted_texture(egui::TextureId::Managed(5));
            }
            trace.display_with(true, now + Duration::from_millis(10), |_, _| {});
            let mut events = Vec::new();
            trace.complete_with(
                outcome,
                None,
                now + Duration::from_millis(35),
                |kind, fields| {
                    events.push((
                        kind.to_owned(),
                        fields
                            .iter()
                            .map(|(k, v)| (k.to_string(), v.as_value().clone()))
                            .collect::<Vec<_>>(),
                    ))
                },
            );
            trace.complete_with(
                outcome,
                None,
                now + Duration::from_millis(80),
                |kind, fields| {
                    events.push((
                        kind.to_owned(),
                        fields
                            .iter()
                            .map(|(k, v)| (k.to_string(), v.as_value().clone()))
                            .collect::<Vec<_>>(),
                    ))
                },
            );
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].0, "page_complete");
            let fields: serde_json::Map<String, Value> = events[0]
                .1
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect();
            assert_eq!(fields["idx"], 7);
            assert_eq!(fields["items_generation"], 17);
            assert_eq!(fields["request_id"], 42);
            assert_eq!(fields["context"], 0);
            if let Some(previous) = &context_number {
                assert_eq!(previous, &fields["context"]);
            }
            context_number = Some(fields["context"].clone());
            let other = PageTrace::new(7, 1, "composite".into(), 17, false, now);
            let other_context = other
                .perf_fields()
                .into_iter()
                .find(|(key, _)| *key == "context")
                .unwrap()
                .1;
            assert_ne!(&fields["context"], other_context.as_value());
            if outcome == "applied" {
                assert_eq!(fields["texture_id"], 5);
                assert_eq!(fields["texture_kind"], "managed");
            }
            assert_eq!(
                fields["route"],
                if outcome == "applied" { route } else { outcome }
            );
            assert!((fields["ms"].as_f64().unwrap() - 25.0).abs() < 1e-6);
            assert!((fields["request_ms"].as_f64().unwrap() - 35.0).abs() < 1e-6);
        }
    }

    #[test]
    fn ai_colorize_page_trace_restarts_display_interval_without_frame_duplicates() {
        let now = Instant::now();
        let trace = PageTrace::new(9, 1, "key".into(), 18, false, now);
        trace.source("cached".into(), "memory", 0);
        let mut events = Vec::new();
        trace.display_with(true, now + Duration::from_millis(10), |kind, _| {
            events.push(kind.to_owned())
        });
        trace.display_with(true, now + Duration::from_millis(20), |_, _| {
            panic!("same-value frame update")
        });
        trace.display_with(false, now + Duration::from_millis(30), |kind, _| {
            events.push(kind.to_owned())
        });
        trace.display_with(true, now + Duration::from_millis(50), |kind, _| {
            events.push(kind.to_owned())
        });
        trace.complete_with(
            "applied",
            None,
            now + Duration::from_millis(75),
            |kind, fields| {
                events.push(kind.to_owned());
                let ms = fields
                    .iter()
                    .find(|(name, _)| *name == "display_ms")
                    .unwrap()
                    .1
                    .as_value()
                    .as_f64()
                    .unwrap();
                assert!((ms - 25.0).abs() < 1e-6);
            },
        );
        trace.display_with(false, now + Duration::from_millis(80), |_, _| {
            panic!("terminal trace")
        });
        assert_eq!(
            events,
            [
                "display_begin",
                "display_end",
                "display_begin",
                "page_complete"
            ]
        );
    }

    #[test]
    fn ai_colorize_worker_idle_records_only_transitions_and_exact_gap() {
        let now = Instant::now();
        let mut idle = WorkerIdle::default();
        let mut events = Vec::new();
        idle.end(now, "request", Some(1), |_, _| {
            panic!("not loaded/idle yet")
        });
        idle.begin(now, |kind, fields| {
            events.push((
                kind.to_owned(),
                fields
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.as_value().clone()))
                    .collect::<Vec<_>>(),
            ))
        });
        idle.begin(now + Duration::from_millis(10), |_, _| {
            panic!("duplicate begin")
        });
        idle.end(
            now + Duration::from_millis(75),
            "request",
            Some(42),
            |kind, fields| {
                events.push((
                    kind.to_owned(),
                    fields
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.as_value().clone()))
                        .collect::<Vec<_>>(),
                ))
            },
        );
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].0, "worker_idle_end");
        let ms = events[1]
            .1
            .iter()
            .find(|(name, _)| name == "ms")
            .unwrap()
            .1
            .as_f64()
            .unwrap();
        assert!((ms - 75.0).abs() < 1e-6);
        assert!(events[1].1.contains(&("request_id".to_owned(), 42.into())));
        idle.begin(now + Duration::from_millis(100), |_, _| {});
        idle.end(
            now + Duration::from_millis(160),
            "release",
            None,
            |kind, fields| {
                assert_eq!(kind, "worker_idle_end");
                assert!(fields.contains(&("idle_id", crate::perf_value!(2))));
                assert!(fields.contains(&("reason", crate::perf_value!("release"))));
            },
        );
    }
}
