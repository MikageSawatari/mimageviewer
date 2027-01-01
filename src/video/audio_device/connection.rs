//! FIFO-owned negotiation; only physical opens differ between production and tests.
use super::*;
pub(in crate::video) struct Target {
    pub endpoint: String,
    pub label: String,
    pub rate: u32,
    pub mix_sample_rate: Option<u32>,
}

#[derive(Debug)]
pub(in crate::video) enum OpenError<E = String> {
    NotStarted(E),
    Failed(E),
}
impl<E> OpenError<E> {
    pub(super) fn map_reason<F>(self, map: impl FnOnce(E) -> F) -> OpenError<F> {
        match self {
            Self::NotStarted(reason) => OpenError::NotStarted(map(reason)),
            Self::Failed(reason) => OpenError::Failed(map(reason)),
        }
    }
}
impl OpenError {
    pub(super) fn into_reason(self) -> String {
        match self {
            Self::NotStarted(reason) | Self::Failed(reason) => reason,
        }
    }
}
impl<E> From<E> for OpenError<E> {
    fn from(reason: E) -> Self {
        Self::Failed(reason)
    }
}
impl From<&str> for OpenError {
    fn from(reason: &str) -> Self {
        Self::Failed(reason.into())
    }
}

pub(in crate::video) fn open(
    ledger: &mut ledger::Ledger,
    request: &Arc<AudioOutputRequest>,
    selection: &OutputSelection,
    target: Target,
    source: &Arc<Mutex<crate::video::audio::AudioBuffer>>,
    mut make_source: impl FnMut(BackendKind) -> feed::Source,
    mut physical: impl FnMut(
        BackendKind,
        &Target,
        Arc<feed::Feed>,
        u64,
    ) -> Result<(PhysicalStream, OpenedFormat), OpenError>,
) -> Result<ledger::Opened, String> {
    use ledger::Owner;
    ledger.clean();
    if request.ended() {
        return Err("audio output request ended".into());
    }
    let same_endpoint = |output: &ledger::OpenOutput| output.format.endpoint_id == target.endpoint;
    let in_use = |output: &ledger::OpenOutput| !matches!(output.owner, Owner::Standby { .. });
    if ledger
        .outputs
        .iter()
        .any(|o| same_endpoint(o) && in_use(o) && o.format.backend == BackendKind::WasapiExclusive)
    {
        let reason = format!(
            "ほかの画面で {} を排他で再生中のため、音声を出せません",
            target.label
        );
        request.fail_initial(OutputFailure::Unavailable(reason.clone()));
        return Err(reason);
    }
    let wants_exclusive = selection.mode == crate::settings::AudioOutputMode::WasapiExclusive;
    let shared_in_use = ledger
        .outputs
        .iter()
        .any(|o| same_endpoint(o) && in_use(o) && o.format.backend == BackendKind::SharedCpal);
    let kind = if wants_exclusive && !shared_in_use {
        BackendKind::WasapiExclusive
    } else {
        BackendKind::SharedCpal
    };
    let sibling_reason =
        (wants_exclusive && shared_in_use).then(|| "mIV のほかの画面が共有で使用中".to_owned());

    // Select the newest compatible standby. Prefer actual exclusive over a shared fallback.
    let selection_time = ledger.now();
    let candidate = ledger
        .outputs
        .iter()
        .enumerate()
        .filter_map(|(index, o)| {
            let Owner::Standby { since, .. } = o.owner else {
                return None;
            };
            if !same_endpoint(o) || selection_time >= since + ledger.timing.standby {
                return None;
            }
            let priority = if o.format.backend == kind {
                1
            } else if kind == BackendKind::WasapiExclusive
                && o.format.backend == BackendKind::SharedCpal
                && o.exclusive_failure.is_some()
            {
                0
            } else {
                return None;
            };
            Some(((priority, since), index))
        })
        .max_by_key(|(key, _)| *key)
        .map(|(_, index)| index);
    if let Some(index) = candidate {
        let output = &ledger.outputs[index];
        crate::video::audio::fresh_candidate_buffer(source, target.rate);
        if output
            .feed
            .attach(make_source(output.format.backend), output.stream_id)
        {
            let now = ledger.now();
            let output = &mut ledger.outputs[index];
            ledger::standby_end(output, now, "reused", Some(request.id()));
            let mut format = output.format.clone();
            format.label = target.label.clone();
            format.mix_sample_rate = if format.backend == BackendKind::SharedCpal {
                target.mix_sample_rate
            } else {
                None
            };
            let reason = sibling_reason.as_ref().or_else(|| {
                if wants_exclusive {
                    output.exclusive_failure.as_ref()
                } else {
                    None
                }
            });
            format.fallback_notice =
                reason.and_then(|reason| selection.fallback_notice(&target.label, reason));
            output.owner = Owner::InUse(request.clone());
            return Ok(ledger::Opened {
                format,
                stream_id: output.stream_id,
                reused: true,
            });
        }
        ledger.discard_standby(index, "ended", None);
    }

    let conflicts = |output: &ledger::OpenOutput| {
        same_endpoint(output)
            && (kind == BackendKind::WasapiExclusive
                || output.format.backend == BackendKind::WasapiExclusive)
    };
    let deadline = ledger
        .outputs
        .iter()
        .filter_map(|o| match o.owner {
            Owner::Standby { since, .. } if conflicts(o) => Some(since + ledger.timing.mode_change),
            _ => None,
        })
        .max();
    if let Some(deadline) = deadline {
        let remaining = deadline.saturating_duration_since(ledger.now());
        if !remaining.is_zero() {
            (ledger.timing.wait)(remaining);
        }
        if request.ended() {
            return Err("audio output request ended".into());
        }
        ledger.clean();
        let mut index = 0;
        while index < ledger.outputs.len() {
            let output = &ledger.outputs[index];
            if matches!(output.owner, Owner::Standby { .. }) && conflicts(output) {
                ledger.discard_standby(index, "other_mode", Some(request.id()));
            } else {
                index += 1;
            }
        }
    }
    if request.ended() {
        return Err("audio output request ended".into());
    }

    let mut attempt = |kind| {
        crate::video::audio::fresh_candidate_buffer(source, target.rate);
        let source = make_source(kind);
        let diagnostics = source.diagnostics().clone();
        let feed = Arc::new(feed::Feed::new(source));
        let stream_id = crate::video::audio_diagnostics::AudioDiagnostics::allocate_stream_id();
        physical(kind, &target, feed.clone(), stream_id).map(|(stream, format)| {
            diagnostics.publish_stream_id(stream_id);
            (stream, feed, format, stream_id)
        })
    };
    let mut exclusive_failure = None;
    if kind == BackendKind::WasapiExclusive {
        let result = match attempt(kind) {
            Err(OpenError::NotStarted(_)) if !request.ended() => {
                let reopened = attempt(kind);
                let outcome = match &reopened {
                    Ok(_) => "ready",
                    Err(OpenError::NotStarted(_)) => "not_started",
                    Err(OpenError::Failed(_)) => "failed",
                };
                event(
                    "exclusive_reopen",
                    request.id(),
                    &[("outcome", crate::perf_value!(outcome))],
                );
                crate::log!(
                    "exclusive reopen: request_id={}, outcome={outcome}",
                    request.id()
                );
                reopened
            }
            result => result,
        };
        match result {
            Ok((stream, feed, format, stream_id)) => {
                return Ok(ledger.insert(stream, feed, format, stream_id, None, request));
            }
            Err(error) => {
                let failure_kind = match &error {
                    OpenError::NotStarted(_) => "not_started",
                    OpenError::Failed(_) => "failed",
                };
                let error = error.into_reason();
                event(
                    "exclusive_open_failed",
                    request.id(),
                    &[
                        ("reason", crate::perf_value!(error)),
                        ("failure_kind", crate::perf_value!(failure_kind)),
                    ],
                );
                exclusive_failure = Some(error);
            }
        }
    }
    if request.ended() {
        return Err("audio output request ended".into());
    }
    let (stream, feed, mut format, stream_id) =
        attempt(BackendKind::SharedCpal).map_err(OpenError::into_reason)?;
    format.mix_sample_rate = target.mix_sample_rate;
    format.fallback_notice = sibling_reason
        .as_ref()
        .or(exclusive_failure.as_ref())
        .and_then(|reason| selection.fallback_notice(&target.label, reason));
    Ok(ledger.insert(stream, feed, format, stream_id, exclusive_failure, request))
}

#[cfg(test)]
mod tests;
