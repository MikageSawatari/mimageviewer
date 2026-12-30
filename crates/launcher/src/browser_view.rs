//! External viewer startup is terminal: a failed forward cannot activate/start a core.
use ipc::instance::{EXIT_TIMEOUT_MESSAGE, SettleError, SettledState};
use mimageviewer_browser_view_ipc as ipc;
use std::io;

pub(crate) fn decide(
    settle: impl FnOnce() -> Result<SettledState, SettleError>,
    forward: impl FnOnce() -> io::Result<()>,
) -> Result<ipc::StartupRoute, String> {
    let running = match settle() {
        Ok(state) => state == SettledState::Running,
        Err(SettleError::TimedOut) => {
            log("browser_view: waiting for exiting instance timed out");
            return Err(EXIT_TIMEOUT_MESSAGE.to_owned());
        }
        Err(SettleError::Probe(error)) => {
            log(&format!("browser_view: instance probe failed: {error}"));
            return Err(ipc::RESTART_MESSAGE.to_owned());
        }
    };
    ipc::route(running, forward).map_err(|error| {
        log(&format!("browser_view: forwarding failed: {error}"));
        ipc::RESTART_MESSAGE.to_owned()
    })
}
pub(crate) fn log(line: &str) {
    miv_startup::record_detail("browser_view", line);
    eprintln!("{line}");
}
#[cfg(windows)]
pub(crate) fn try_existing(request: &ipc::Request) -> Result<ipc::StartupRoute, String> {
    decide(super::settle_existing, || {
        let mut stream = ipc::transport::Stream::open(ipc::PIPE_NAME)?;
        ipc::deliver(&mut stream, request, log)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section1425_view_launcher_waits_before_one_forward_or_start_with_original_args() {
        use ipc::instance::{self, InstanceState};
        use std::cell::Cell;
        use std::time::Instant;

        for values in [
            vec!["--view", r"C:\images\external.png"],
            vec![
                "--browser-view",
                "0,0,800,600,0",
                "--",
                r"C:\images\browser.png",
            ],
        ] {
            let args: Vec<_> = values.into_iter().map(std::ffi::OsString::from).collect();
            let request = ipc::parse_cli(&args).unwrap().unwrap();
            for state in [InstanceState::Absent, InstanceState::Running] {
                let start = Instant::now();
                let clock = Cell::new(start);
                let sends = Cell::new(0);
                let route = decide(
                    || {
                        instance::settle(
                            start + instance::EXIT_TIMEOUT,
                            || {
                                assert_eq!(sends.get(), 0);
                                Ok(if clock.get() == start {
                                    InstanceState::Exiting
                                } else {
                                    state
                                })
                            },
                            || clock.get(),
                            |duration| {
                                assert_eq!(sends.get(), 0);
                                clock.set(clock.get() + duration);
                            },
                        )
                    },
                    || {
                        sends.set(sends.get() + 1);
                        assert_eq!(request, ipc::parse_cli(&args).unwrap().unwrap());
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(clock.get() - start, instance::POLL_INTERVAL);
                if state == InstanceState::Absent {
                    assert_eq!(sends.get(), 0);
                    assert_eq!(route, ipc::StartupRoute::StartCore);
                    let command =
                        super::super::core_command(std::path::Path::new("core.exe"), &args);
                    assert_eq!(
                        command.get_args().collect::<Vec<_>>(),
                        args.iter().map(|arg| arg.as_os_str()).collect::<Vec<_>>()
                    );
                } else {
                    assert_eq!(sends.get(), 1);
                    assert_eq!(route, ipc::StartupRoute::Forwarded);
                }
            }
        }
    }

    #[test]
    fn section1425_view_launcher_deadline_notice_differs_from_forward_failure() {
        use ipc::instance::{self, InstanceState};
        use std::cell::Cell;
        use std::time::Instant;
        let start = Instant::now();
        let clock = Cell::new(start);
        let timeout = decide(
            || {
                instance::settle(
                    start + instance::EXIT_TIMEOUT,
                    || Ok(InstanceState::Exiting),
                    || clock.get(),
                    |duration| clock.set(clock.get() + duration),
                )
            },
            || panic!("no forward during exit"),
        );
        assert_eq!(timeout.unwrap_err(), EXIT_TIMEOUT_MESSAGE);
        assert_eq!(clock.get() - start, instance::EXIT_TIMEOUT);
        let mut sends = 0;
        let failed = decide(
            || Ok(SettledState::Running),
            || {
                sends += 1;
                Err(io::Error::new(io::ErrorKind::TimedOut, "pipe failure"))
            },
        );
        assert_eq!(sends, 1);
        assert_eq!(failed.unwrap_err(), ipc::RESTART_MESSAGE);
        assert_eq!(
            decide(
                || Err(SettleError::Probe(io::Error::other("mutex access denied"))),
                || panic!("no forward after probe error")
            )
            .unwrap_err(),
            ipc::RESTART_MESSAGE
        );
    }

    #[cfg(windows)]
    #[test]
    fn section1463_cli_launcher_preserves_view_arguments_and_value_boundaries() {
        for flag in [
            "--view",
            "--browser-view",
            "--whatsnew-from",
            "--test-script",
            "--test-evidence-dir",
            "--settings-override",
            "--perf-log-path",
            "--miv-sound-migration-source",
            "--not-a-value-option",
        ] {
            assert_eq!(
                super::super::cli_flag_takes_value(flag),
                ipc::option_takes_value(flag),
                "{flag}"
            );
        }
        for values in [
            vec!["--view", "日本語.zip"],
            vec!["--view", "--", "--browser-view"],
            vec!["--data-dir", "isolated", "--view", "日本語.zip"],
        ] {
            let args: Vec<_> = values
                .iter()
                .map(|value| std::ffi::OsString::from(*value))
                .collect();
            let request = ipc::parse_cli(&args).unwrap().unwrap();
            assert_eq!(request.placement, None);
            let command = super::super::core_command(std::path::Path::new("core.exe"), &args);
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                args.iter().map(|arg| arg.as_os_str()).collect::<Vec<_>>()
            );
            assert!(super::super::mcp_launch::arguments(&args).is_none());
        }
        for value in ["--view", "--browser-view"] {
            let args = vec!["--perf-log-path".into(), value.into()];
            assert!(ipc::parse_cli(&args).unwrap().is_none());
            assert_eq!(super::super::parse_startup_open_path_arg_from(&args), None);
        }
        let args = vec!["--".into(), "--view".into()];
        assert!(ipc::parse_cli(&args).unwrap().is_none());
        assert_eq!(
            super::super::parse_startup_open_path_arg_from(&args),
            Some("--view".into())
        );
    }

    #[test]
    fn browser818_ipc_launcher_routes_once_without_legacy_or_spawn_fallback() {
        let mut sends = 0;
        assert_eq!(
            decide(
                || Ok(SettledState::Absent),
                || {
                    sends += 1;
                    Ok(())
                }
            )
            .unwrap(),
            ipc::StartupRoute::StartCore
        );
        assert_eq!(
            decide(
                || Ok(SettledState::Running),
                || {
                    sends += 1;
                    Ok(())
                }
            )
            .unwrap(),
            ipc::StartupRoute::Forwarded
        );
        for error in ["pipe missing", "version mismatch"] {
            assert!(
                decide(
                    || Ok(SettledState::Running),
                    || {
                        sends += 1;
                        Err(io::Error::other(error))
                    }
                )
                .is_err()
            );
        }
        assert_eq!(sends, 3);
        assert!(
            decide(
                || Err(SettleError::Probe(io::Error::other("mutex access denied"))),
                || panic!("no send after failed probe")
            )
            .is_err()
        );
    }
    #[cfg(windows)]
    #[test]
    fn browser818_cli_launcher_keeps_literal_delimiter_and_skips_rectangle_value() {
        let args: Vec<_> = ["--browser-view", "-800,0,0,600,0", "--", "日本語.png"]
            .into_iter()
            .map(std::ffi::OsString::from)
            .collect();
        let request = ipc::parse_cli(&args).unwrap().unwrap();
        assert_eq!(
            super::super::parse_startup_open_path_arg_from(&args),
            Some("日本語.png".into())
        );
        let command = super::super::core_command(std::path::Path::new("core.exe"), &args);
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            args.iter().map(|arg| arg.as_os_str()).collect::<Vec<_>>()
        );
        assert!(request.path.ends_with("日本語.png"));
        assert!(super::super::mcp_launch::arguments(&args).is_none());
    }
}
