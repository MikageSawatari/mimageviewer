//! Test-script-only bridge from native wait evidence to the perf time base.

use super::*;
use eframe::miv_test_script_wait_witness::{self as witness, WaitCause, WaitRecord};

pub(super) fn install() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        witness::install(Box::new(|record| {
            let extras = fields(record, program_start());
            crate::perf_event!("eventloop", "wait", extras);
        }));
    });
}

fn fields(record: WaitRecord, origin: Option<Instant>) -> mimageviewer_safe_log::SafeFields {
    let seconds = |instant: Instant| {
        origin
            .and_then(|start| instant.checked_duration_since(start))
            .map(|duration| duration.as_secs_f64())
    };
    crate::perf_fields!(
            "cause":
            match record.cause {
                WaitCause::Cancelled => "cancelled",
                WaitCause::ResumeTimeReached => "resume_time_reached",
            },
        "wait_start_t": seconds(record.start),
        "wait_end_t": seconds(record.end),
        "requested_resume_t": record.requested_resume.and_then(seconds),
        "callback_during_wait": record.callback_during_wait,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_precision_times_and_absent_deadline() {
        let origin = Instant::now();
        let record = WaitRecord {
            cause: WaitCause::Cancelled,
            start: origin + Duration::from_nanos(123_456_789),
            end: origin + Duration::from_nanos(234_567_891),
            requested_resume: None,
            callback_during_wait: false,
        };
        let fields = fields(record, Some(origin));
        let values = fields.as_value();
        assert_eq!(values.as_object().unwrap().len(), 5);
        assert_eq!(values["wait_start_t"], 0.123456789);
        assert_eq!(values["wait_end_t"], 0.234567891);
        assert_eq!(values["requested_resume_t"], Value::Null);
        assert_eq!(values["cause"], "cancelled");
        assert_eq!(values["callback_during_wait"], false);
    }

    #[test]
    fn before_origin_and_missing_origin_are_null() {
        let before = Instant::now();
        let origin = before + Duration::from_secs(1);
        let record = WaitRecord {
            cause: WaitCause::ResumeTimeReached,
            start: before,
            end: origin,
            requested_resume: Some(origin + Duration::from_secs(2)),
            callback_during_wait: true,
        };
        let actual = fields(record, Some(origin));
        let values = actual.as_value();
        assert_eq!(values.as_object().unwrap().len(), 5);
        assert_eq!(values["cause"], "resume_time_reached");
        assert_eq!(values["wait_start_t"], Value::Null);
        assert_eq!(values["wait_end_t"], 0.0);
        assert_eq!(values["requested_resume_t"], 2.0);
        assert_eq!(values["callback_during_wait"], true);
        let missing = fields(record, None);
        for name in ["wait_start_t", "wait_end_t", "requested_resume_t"] {
            assert_eq!(missing.as_value().get(name), Some(&Value::Null));
        }
    }
}
