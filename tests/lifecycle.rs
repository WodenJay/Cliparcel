#![cfg(windows)]

use std::process::{Command, Output};

use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};
use windows::core::w;

fn tray_owner() -> Option<HWND> {
    unsafe { FindWindowW(w!("Cliparcel.Tray.Window"), w!("Cliparcel")) }.ok()
}

fn registered_icon(window: HWND) -> bool {
    unsafe {
        Shell_NotifyIconGetRect(&NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: window,
            uID: 1,
            ..Default::default()
        })
    }
    .is_ok()
}

struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = cli("stop");
    }
}

fn cli(action: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cliparcel"))
        .arg(action)
        .output()
        .unwrap()
}

fn run(action: &str, expected: &str) {
    let output = cli(action);
    assert!(output.status.success(), "{:?}", output);
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected);
}

#[test]
#[ignore = "requires an interactive Windows desktop without a running Cliparcel"]
fn desktop_lifecycle() {
    assert!(
        tray_owner().is_none(),
        "Stop Cliparcel before running this test"
    );
    let _cleanup = Cleanup;
    run("stop", "Cliparcel is not running.");
    run("start", "Started Cliparcel.");
    let window = tray_owner().expect("Cliparcel tray owner window");
    assert!(registered_icon(window));
    run("start", "Cliparcel is already running.");
    assert_eq!(tray_owner(), Some(window));
    assert!(registered_icon(window));
    run("stop", "Stopped Cliparcel.");
    assert!(!registered_icon(window));
    run("stop", "Cliparcel is not running.");
    run("start", "Started Cliparcel.");
    let window = tray_owner().expect("Cliparcel tray owner window");
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid).unwrap();
        // Deliver the notification the native menu sends for Quit. This does
        // not open a menu, change focus, or inject mouse or keyboard input.
        let posted = PostMessageW(window, WM_COMMAND, WPARAM(1), LPARAM(0));
        let exit = WaitForSingleObject(process, 2000);
        CloseHandle(process).unwrap();
        posted.unwrap();
        assert_eq!(exit, WAIT_OBJECT_0, "tray Quit did not exit");
    }
    assert!(!registered_icon(window));
    run("start", "Started Cliparcel.");
    run("stop", "Stopped Cliparcel.");
}
