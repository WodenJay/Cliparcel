#[cfg(windows)]
#[path = "../src/main.rs"]
mod app;

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    native::main()
}

#[cfg(windows)]
mod native {
    use std::os::windows::ffi::OsStrExt;
    use std::process::{Command, ExitCode, Output};
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows::Win32::Foundation::*;
    use windows::Win32::System::{Registry::*, Threading::*};
    use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};
    use windows::core::w;

    fn tray_owner() -> Option<HWND> {
        unsafe { FindWindowW(w!("Cliparcel.Tray.Window"), w!("Cliparcel")) }.ok()
    }

    fn owns_window(window: HWND) -> bool {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let mut image = [0u16; 261];
            let mut len = image.len() as u32;
            let queried = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(image.as_mut_ptr()),
                &mut len,
            );
            CloseHandle(process).unwrap();
            queried.is_ok()
                && std::env::current_exe()
                    .unwrap()
                    .as_os_str()
                    .encode_wide()
                    .eq(image[..len as usize].iter().copied())
        }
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

    const SANDBOX: &str = "CLIPARCEL_LIFECYCLE_TEST_REGISTRY";
    const RUN_KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");

    struct Sandbox {
        path: windows::core::HSTRING,
        key: HKEY,
    }

    impl Sandbox {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = windows::core::HSTRING::from(format!(
                r"Software\CliparcelAcceptance-{}-{nonce}",
                std::process::id()
            ));
            let mut key = HKEY::default();
            unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    &path,
                    0,
                    None,
                    REG_OPTION_NON_VOLATILE,
                    KEY_ALL_ACCESS,
                    None,
                    &mut key,
                    None,
                )
            }
            .ok()
            .unwrap();
            Self { path, key }
        }

        fn cli(&self, args: &[&str]) -> Output {
            Command::new(std::env::current_exe().unwrap())
                .env(SANDBOX, self.path.to_string_lossy())
                .args(args)
                .output()
                .unwrap()
        }

        fn run(&self, args: &[&str], expected: &str) {
            let output = self.cli(args);
            assert!(output.status.success(), "{output:?}");
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), expected);
        }

        fn registration(&self) -> Option<String> {
            let mut data = [0u16; 261];
            let mut bytes = size_of_val(&data) as u32;
            let status = unsafe {
                RegGetValueW(
                    self.key,
                    RUN_KEY,
                    w!("Cliparcel"),
                    RRF_RT_REG_SZ,
                    None,
                    Some(data.as_mut_ptr().cast()),
                    Some(&mut bytes),
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return None;
            }
            status.ok().unwrap();
            assert_eq!(data[bytes as usize / 2 - 1], 0);
            Some(String::from_utf16(&data[..bytes as usize / 2 - 1]).unwrap())
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let stopped = tray_owner()
                .filter(|&window| owns_window(window))
                .map(|_| self.cli(&["stop"]));
            unsafe {
                RegCloseKey(self.key).ok().unwrap();
                RegDeleteTreeW(HKEY_CURRENT_USER, &self.path).ok().unwrap();
            }
            if let Some(stopped) = stopped {
                assert!(stopped.status.success(), "{stopped:?}");
            }
        }
    }

    pub(super) fn main() -> ExitCode {
        if let Ok(path) = std::env::var(SANDBOX) {
            // Override HKCU in each CLI invocation, including its detached child.
            // The real login key is never opened by application code under test.
            let mut key = HKEY::default();
            unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    &windows::core::HSTRING::from(path),
                    0,
                    KEY_ALL_ACCESS,
                    &mut key,
                )
                .ok()
                .unwrap();
                RegOverridePredefKey(HKEY_CURRENT_USER, key).ok().unwrap();
            }
            if std::env::args().nth(1).as_deref() == Some("--inspect-tray-menu") {
                let menu = unsafe { CreatePopupMenu() }.unwrap();
                super::app::windows::build_tray_menu(menu).unwrap();
                let state = unsafe { GetMenuState(menu, 2, MF_BYCOMMAND) };
                unsafe { DestroyMenu(menu) }.unwrap();
                assert_ne!(state, u32::MAX, "missing Start at login menu item");
                assert_eq!(state & MF_GRAYED.0, 0, "Start at login is unavailable");
                println!("{}", state & MF_CHECKED.0 != 0);
                return ExitCode::SUCCESS;
            }
            return super::app::main();
        }
        if std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
            desktop_lifecycle();
            explicit_disable();
            println!("desktop_lifecycle passed");
        } else {
            println!(
                "desktop_lifecycle skipped: run with --ignored on an interactive Windows desktop"
            );
        }
        ExitCode::SUCCESS
    }

    fn desktop_lifecycle() {
        assert!(
            tray_owner().is_none(),
            "Stop Cliparcel before running this test"
        );
        let sandbox = Sandbox::new();
        let run = |action, expected| sandbox.run(&[action], expected);
        let expected = format!("\"{}\" start", std::env::current_exe().unwrap().display());
        assert_eq!(sandbox.registration(), None);
        run("stop", "Cliparcel is not running.");
        run("start", "Started Cliparcel.");
        assert_eq!(sandbox.registration().as_deref(), Some(expected.as_str()));
        let window = tray_owner().expect("Cliparcel tray owner window");
        assert!(registered_icon(window));
        run("start", "Cliparcel is already running.");
        assert_eq!(tray_owner(), Some(window));
        assert!(registered_icon(window));
        run("stop", "Stopped Cliparcel.");
        assert_eq!(sandbox.registration().as_deref(), Some(expected.as_str()));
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
        assert_eq!(sandbox.registration().as_deref(), Some(expected.as_str()));
        run("start", "Started Cliparcel.");
        run("stop", "Stopped Cliparcel.");
        assert_eq!(sandbox.registration().as_deref(), Some(expected.as_str()));
    }

    fn explicit_disable() {
        let sandbox = Sandbox::new();
        sandbox.run(
            &["autostart", "disable"],
            "Disabled Cliparcel login startup.",
        );
        sandbox.run(&["start"], "Started Cliparcel.");
        assert_eq!(sandbox.registration(), None);
        sandbox.run(&["stop"], "Stopped Cliparcel.");
        sandbox.run(&["start"], "Started Cliparcel.");
        assert_eq!(sandbox.registration(), None);
        let window = tray_owner().unwrap();
        sandbox.run(&["--inspect-tray-menu"], "false");
        sandbox.run(&["autostart", "enable"], "Enabled Cliparcel login startup.");
        assert!(sandbox.registration().is_some());
        sandbox.run(&["--inspect-tray-menu"], "true");
        assert_eq!(tray_owner(), Some(window));
        toggle_tray(window);
        assert_eq!(sandbox.registration(), None);
        sandbox.run(&["--inspect-tray-menu"], "false");
        toggle_tray(window);
        assert!(sandbox.registration().is_some());
        sandbox.run(&["--inspect-tray-menu"], "true");
        sandbox.run(&["stop"], "Stopped Cliparcel.");
        sandbox.run(&["start"], "Started Cliparcel.");
        sandbox.run(&["--inspect-tray-menu"], "true");
        sandbox.run(
            &["autostart", "disable"],
            "Disabled Cliparcel login startup.",
        );
        sandbox.run(&["--inspect-tray-menu"], "false");
        sandbox.run(&["stop"], "Stopped Cliparcel.");
        assert_eq!(sandbox.registration(), None);
    }

    fn toggle_tray(window: HWND) {
        // Deliver the same WM_COMMAND as the tray menu without displaying it.
        let result = unsafe {
            SendMessageTimeoutW(
                window,
                WM_COMMAND,
                WPARAM(2),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                2000,
                None,
            )
        };
        assert_ne!(result.0, 0, "tray toggle did not return");
    }
}
