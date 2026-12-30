//! Scheduling observations, independent of enumeration and image IO.
use super::decision::{DriveProblem, Observation, Power};
use crate::activity_gate::ActivityGate;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

pub(crate) trait Conditions: Send + Sync + 'static {
    fn last_input_elapsed(&self) -> Option<Duration>;
    fn power(&self) -> Power;
    fn free_bytes(&self, drive: &Path) -> std::io::Result<u64>;
    fn wall_ms(&self) -> i64;
}

pub(crate) struct SystemConditions {
    activity: Arc<ActivityGate>,
}

impl SystemConditions {
    pub(crate) fn new(activity: Arc<ActivityGate>) -> Self {
        Self { activity }
    }
}

fn tick_elapsed(now: u32, last: u32) -> Duration {
    Duration::from_millis(u64::from(now.wrapping_sub(last)))
}

fn newer_input(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(windows)]
fn windows_input_elapsed() -> Option<Duration> {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut input = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        GetLastInputInfo(&mut input)
            .as_bool()
            .then(|| tick_elapsed(GetTickCount64() as u32, input.dwTime))
    }
}

#[cfg(not(windows))]
fn windows_input_elapsed() -> Option<Duration> {
    None
}

#[cfg(windows)]
fn windows_power() -> Power {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return Power::Unknown;
    }
    match status.ACLineStatus {
        0 => Power::Battery,
        1 => Power::Ac,
        _ => Power::Unknown,
    }
}

#[cfg(not(windows))]
fn windows_power() -> Power {
    Power::Unknown
}

impl Conditions for SystemConditions {
    fn last_input_elapsed(&self) -> Option<Duration> {
        newer_input(
            windows_input_elapsed(),
            self.activity.elapsed_since_activity(),
        )
    }
    fn power(&self) -> Power {
        windows_power()
    }
    fn free_bytes(&self, drive: &Path) -> std::io::Result<u64> {
        crate::video::upscale::disk::free_bytes_available(drive)
    }
    fn wall_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64)
    }
}

fn drive_root(path: &Path) -> PathBuf {
    if path.has_root() {
        path.ancestors().last().unwrap_or(path).to_path_buf()
    } else {
        path.to_path_buf()
    }
}

pub(crate) fn observe(
    conditions: &dyn Conditions,
    now: Instant,
    quiet: Duration,
    min_bytes: u64,
    cache_dir: &Path,
    data_dir: &Path,
) -> Observation {
    let elapsed = conditions.last_input_elapsed().unwrap_or(Duration::MAX);
    let cache = drive_root(cache_dir);
    let data = drive_root(data_dir);
    let drives = if crate::path_key::eq_keep_drive(&cache, &data) {
        vec![cache]
    } else {
        vec![cache, data]
    };
    let drive_problem = drives
        .into_iter()
        .find_map(|drive| match conditions.free_bytes(&drive) {
            Ok(bytes) if bytes >= min_bytes => None,
            Ok(_) => Some(DriveProblem::LowSpace(drive)),
            Err(_) => Some(DriveProblem::Missing(drive)),
        });
    Observation {
        idle_until: now + quiet.saturating_sub(elapsed),
        power: conditions.power(),
        drive_problem,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_prepare_tick_wrap_and_latest_operation() {
        assert_eq!(tick_elapsed(20, u32::MAX - 9), Duration::from_millis(30));
        assert_eq!(newer_input(None, None), None);
        assert_eq!(
            newer_input(Some(Duration::from_secs(5)), Some(Duration::from_secs(1))),
            Some(Duration::from_secs(1))
        );
        let gate = ActivityGate::new(99);
        gate.set_paused(true);
        assert_eq!(gate.elapsed_since_activity(), None);
        gate.bump();
        assert!(gate.elapsed_since_activity().is_some());
    }

    #[test]
    fn idle_prepare_quiet_boundary_and_no_operation() {
        struct Fake(Option<Duration>);
        impl Conditions for Fake {
            fn last_input_elapsed(&self) -> Option<Duration> {
                self.0
            }
            fn power(&self) -> Power {
                Power::Ac
            }
            fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
                Ok(u64::MAX)
            }
            fn wall_ms(&self) -> i64 {
                0
            }
        }
        let now = Instant::now();
        let quiet = Duration::from_secs(180);
        for (elapsed, waiting) in [
            (None, Duration::ZERO),
            (Some(quiet), Duration::ZERO),
            (
                Some(quiet - Duration::from_millis(1)),
                Duration::from_millis(1),
            ),
        ] {
            let obs = observe(
                &Fake(elapsed),
                now,
                quiet,
                10,
                Path::new("Q:/fiction/cache"),
                Path::new("R:/fiction/data"),
            );
            assert_eq!(obs.idle_until, now + waiting);
            assert_eq!(obs.drive_problem, None);
        }
    }

    #[test]
    fn idle_prepare_checks_both_destination_drives_and_reports_the_blocker() {
        struct Fake {
            second: Option<u64>,
            calls: std::sync::Mutex<Vec<PathBuf>>,
        }
        impl Conditions for Fake {
            fn last_input_elapsed(&self) -> Option<Duration> {
                None
            }
            fn power(&self) -> Power {
                Power::Unknown
            }
            fn free_bytes(&self, drive: &Path) -> std::io::Result<u64> {
                self.calls.lock().unwrap().push(drive.to_owned());
                if crate::path_key::eq_keep_drive(drive, Path::new("Q:/")) {
                    Ok(20)
                } else {
                    self.second
                        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
                }
            }
            fn wall_ms(&self) -> i64 {
                0
            }
        }
        let now = Instant::now();
        for (second, expected) in [
            (None, Some(DriveProblem::Missing(PathBuf::from("R:/")))),
            (Some(19), Some(DriveProblem::LowSpace(PathBuf::from("R:/")))),
            (Some(20), None),
        ] {
            let fake = Fake {
                second,
                calls: std::sync::Mutex::new(Vec::new()),
            };
            let obs = observe(
                &fake,
                now,
                Duration::ZERO,
                20,
                Path::new("Q:/fiction/cache"),
                Path::new("R:/fiction/data"),
            );
            assert_eq!(obs.drive_problem, expected);
            assert_eq!(obs.power, Power::Unknown);
            assert_eq!(fake.calls.lock().unwrap().len(), 2);
        }
    }
}
