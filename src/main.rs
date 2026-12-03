#[cfg(windows)]
#[path = "platform/windows/mod.rs"]
pub(crate) mod windows;

#[cfg(windows)]
mod ui;

#[cfg(windows)]
pub(crate) mod replace;
#[cfg(windows)]
pub(crate) mod skills;
#[cfg(any(windows, test))]
mod trigger;

use std::process::ExitCode;

const HELP: &str = "Control Cliparcel on the Windows desktop.

Usage: cliparcel <command>

Commands:
  start      Start one background instance with a tray icon
  stop       Stop the background instance and remove its tray icon
  autostart  Control whether Cliparcel starts at Windows login

Options:
  -h, --help  Show help

Run cliparcel <command> --help for details.";

const START_HELP: &str = "Start one background instance with a native tray icon.

Usage: cliparcel start

Options:
  -h, --help  Show help

Run on an interactive Windows desktop. The instance stays running when you
close the terminal. Running start again leaves the existing instance running.
The first start enables login startup unless you have already disabled it.
Run cliparcel autostart --help to change this preference.
To stop it, run cliparcel stop or right-click Cliparcel in the Windows notification
area and choose Quit. Look in the overflow area if the icon is hidden.

In your message, type a colon and a Skill name, such as :review, then press Tab.
Use 1–64 lowercase ASCII letters, digits, or hyphens for the name.
Tab replaces an exact match. Otherwise it adds only the characters shared by all
matching names, or leaves the name unchanged when they share no more characters.
An unknown name leaves Tab available to the focused app. You decide when to send.

Set delivery mode in %USERPROFILE%\\.cliparcel\\config.toml. Cliparcel reads it
on each replace. Without a setting, inline pastes a manifest and the files.
Use \"zip\" to paste one archive instead. Per-Skill mode overrides default_mode:

  default_mode = \"inline\"
  [skills.review]
  mode = \"zip\"

Invalid configuration leaves the trigger and clipboard unchanged.

Examples:
  cliparcel start

Verification:
  From a source checkout with Cliparcel stopped, run the Windows lifecycle check.
  The check uses no mouse or keyboard input.
  cargo test --test lifecycle -- --ignored";

const STOP_HELP: &str = "Stop the background instance and remove its tray icon.

Usage: cliparcel stop

Options:
  -h, --help  Show help

If no instance is running, stop succeeds without doing anything.
Stopping does not change the login startup preference.

Examples:
  cliparcel stop";

const AUTOSTART_HELP: &str = "Control whether Cliparcel starts at Windows login.

Usage: cliparcel autostart <enable|disable>

Arguments:
  enable   Start Cliparcel automatically at login
  disable  Do not start Cliparcel automatically at login

Options:
  -h, --help  Show help

Applies only to the current Windows user. The tray's Start at login toggle
controls the same setting. Neither action starts or stops the current session.

Examples:
  cliparcel autostart disable
  cliparcel autostart enable";

pub(crate) fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|arg| arg.to_str().unwrap_or("")).collect();
    let result: Result<&str, Box<dyn std::error::Error>> = match args.as_slice() {
        [] | ["-h" | "--help"] => Ok(HELP),
        ["start", "-h" | "--help"] => Ok(START_HELP),
        ["stop", "-h" | "--help"] => Ok(STOP_HELP),
        ["autostart", "-h" | "--help"] => Ok(AUTOSTART_HELP),
        #[cfg(windows)]
        ["autostart", action @ ("enable" | "disable")] => {
            windows::set_autostart(*action == "enable")
        }
        #[cfg(not(windows))]
        ["autostart", "enable" | "disable"] => Err("Cliparcel requires Windows.".into()),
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
