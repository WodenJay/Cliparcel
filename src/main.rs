#[cfg(windows)]
#[path = "platform/windows/mod.rs"]
mod windows;

#[cfg(any(windows, test))]
mod replace;
#[cfg(any(windows, test))]
mod skills;
#[cfg(any(windows, test))]
mod trigger;

use std::process::ExitCode;

const HELP: &str = "Control Cliparcel on the Windows desktop.

Usage: cliparcel <command>

Commands:
  start  Start one background instance with a tray icon
  stop   Stop the background instance and remove its tray icon

Options:
  -h, --help  Show help

Run cliparcel <command> --help for details.";

const START_HELP: &str = "Start one background instance with a native tray icon.

Usage: cliparcel start

Options:
  -h, --help  Show help

Run on an interactive Windows desktop. The instance stays running when you
close the terminal. Running start again leaves the existing instance running.
To stop it, run cliparcel stop or right-click Cliparcel in the Windows notification
area and choose Quit. Look in the overflow area if the icon is hidden.

From a source checkout, run the Windows lifecycle check with Cliparcel stopped.
The check uses no mouse or keyboard input.

Examples:
  cliparcel start
  cargo test --test lifecycle -- --ignored";

const STOP_HELP: &str = "Stop the background instance and remove its tray icon.

Usage: cliparcel stop

Options:
  -h, --help  Show help

If no instance is running, stop succeeds without doing anything.

Examples:
  cliparcel stop";

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|arg| arg.to_str().unwrap_or("")).collect();
    let result = match args.as_slice() {
        [] | ["-h" | "--help"] => Ok(HELP),
        ["start", "-h" | "--help"] => Ok(START_HELP),
        ["stop", "-h" | "--help"] => Ok(STOP_HELP),
        #[cfg(windows)]
        ["start"] => windows::start(),
        #[cfg(windows)]
        ["stop"] => windows::stop(),
        #[cfg(windows)]
        ["--background"] => windows::run().map(|()| ""),
        #[cfg(not(windows))]
        ["start" | "stop"] => Err("Cliparcel requires Windows.".into()),
        _ => Err("Invalid command. Run cliparcel --help.".into()),
    };
    match result {
        Ok(message) => {
            if !message.is_empty() {
                println!("{message}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("cliparcel: {error}");
            ExitCode::FAILURE
        }
    }
}
