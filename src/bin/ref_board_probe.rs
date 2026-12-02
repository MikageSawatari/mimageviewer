//! Disposable S1-S4 Win32 probe. No mimageviewer library, settings or data directory.
//! Fixed hotkeys belong to this standalone experiment, outside the product keymap.
//! Only the log file is written. API observations are not pass/fail assertions.

#[cfg(windows)]
#[path = "ref_board_probe/host.rs"]
mod host;

fn main() {
    #[cfg(windows)]
    if let Err(error) = host::run() {
        eprintln!("ref_board_probe: {error}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    {
        eprintln!("ref_board_probe requires Windows");
        std::process::exit(1);
    }
}
