//! In-memory host boundary for delivery regressions. No child or native window is created.
#![cfg(test)]

use super::*;

pub(crate) struct FakeHostEvents {
    event_tx: crossbeam_channel::Sender<std::io::Result<Event>>,
    visibility_tx: crossbeam_channel::Sender<GuiVisibilitySignal>,
    bypass_tx: crossbeam_channel::Sender<u64>,
    pending: PendingGuiRequests,
    state_pending: PendingStateQueries,
    sound_pending: PendingSoundRequests,
    sound_released: crossbeam_channel::Sender<SoundLockRelease>,
    sound_locked: Arc<AtomicBool>,
}

impl FakeHostEvents {
    pub(crate) fn emit(&self, event: Event) {
        // Keep the event schema and ordered GUI/ACK router used by the stdout pump.
        let event: Event = serde_json::from_slice(&serde_json::to_vec(&event).unwrap()).unwrap();
        if route_sound_event(
            &event,
            &self.sound_pending,
            &self.sound_released,
            &self.sound_locked,
            None,
        ) {
            return;
        }
        match event {
            Event::PluginState {
                request_id: Some(id),
                state,
                error,
                ..
            } => route_concurrent_state_result(&self.state_pending, id, Some(state), error),
            Event::GuiVisibilityResult { .. }
            | Event::GuiUserHidden { .. }
            | Event::GuiNormalRect { .. }
            | Event::GuiWarning { .. }
            | Event::GuiBypassToggle { .. } => route_gui_event(
                &event,
                &self.visibility_tx,
                &self.bypass_tx,
                None,
                &self.pending,
            ),
            other => self.event_tx.send(Ok(other)).unwrap(),
        }
    }
}

impl Bridge {
    /// Bind in-process editor HWNDs to this fake host without changing the
    /// default zero-PID transport used by existing tests.
    pub(crate) fn fake_host_with_process_id_for_test(
        pid: u32,
    ) -> (
        Arc<Self>,
        std::sync::mpsc::Receiver<serde_json::Value>,
        FakeHostEvents,
    ) {
        let (mut host, commands, events) = Self::fake_host_for_test();
        Arc::get_mut(&mut host).unwrap().fake_process_id = Some(pid);
        (host, commands, events)
    }

    pub(crate) fn fake_host_for_test() -> (
        Arc<Self>,
        std::sync::mpsc::Receiver<serde_json::Value>,
        FakeHostEvents,
    ) {
        let (commands, command_rx) = std::sync::mpsc::channel();
        let (event_tx, event_rx) = crossbeam_channel::bounded(64);
        let (_, reset_ack_rx) = crossbeam_channel::bounded(8);
        let (visibility_tx, gui_visibility_rx) = crossbeam_channel::unbounded();
        let (bypass_tx, gui_bypass_toggle_rx) = crossbeam_channel::bounded(64);
        let pending_gui_requests = Arc::new(Mutex::new(HashMap::new()));
        let pending_state_queries = Arc::new(Mutex::new(HashMap::new()));
        let pending_sound_requests = Arc::new(Mutex::new(HashMap::new()));
        let (sound_released, sound_released_rx) = crossbeam_channel::unbounded();
        let sound_locked = Arc::new(AtomicBool::new(false));
        let events = FakeHostEvents {
            event_tx,
            visibility_tx,
            bypass_tx,
            pending: Arc::clone(&pending_gui_requests),
            state_pending: Arc::clone(&pending_state_queries),
            sound_pending: Arc::clone(&pending_sound_requests),
            sound_released,
            sound_locked: Arc::clone(&sound_locked),
        };
        (
            Arc::new(Self {
                environment: HostEnvironment::UserVst,
                shutdown_sent_at: std::sync::OnceLock::new(),
                child: None,
                stdin: Mutex::new(None),
                fake_commands: Some(commands),
                fake_process_id: None,
                fake_command_threads: Mutex::new(Vec::new()),
                event_rx,
                sync_call_mutex: Mutex::new(()),
                cached_latency_samples: Arc::new(AtomicU32::new(0)),
                cached_latency_by_slot: Arc::new(Mutex::new(HashMap::new())),
                reset_ack_rx,
                gui_visibility_rx,
                gui_bypass_toggle_rx,
                next_reset_id: AtomicU64::new(0),
                next_request_id: AtomicU64::new(0),
                pending_state_queries,
                pending_gui_requests,
                pending_sound_requests,
                sound_released_rx,
                sound_locked,
                sound_transport_closed: Arc::new(AtomicBool::new(false)),
                #[cfg(windows)]
                shm: None,
                #[cfg(windows)]
                sig_in: None,
                #[cfg(windows)]
                sig_out: None,
            }),
            command_rx,
            events,
        )
    }
}
