mod autostart;
mod clipboard;
pub(crate) mod replace;

use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::*};
use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};
use windows::core::w;

const CLASS: windows::core::PCWSTR = w!("Cliparcel.Tray.Window");
const TITLE: windows::core::PCWSTR = w!("Cliparcel");
const TRAY_MESSAGE: u32 = WM_APP + 1;
const QUIT: usize = 1;
const AUTOSTART: usize = 2;
const TIMEOUT_MS: u32 = 5000;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn running_window() -> Option<HWND> {
    unsafe { FindWindowW(CLASS, TITLE) }.ok()
}

pub(crate) fn start() -> Result<&'static str> {
    if running_window().is_some() {
        return Ok("Cliparcel is already running.");
    }
    let executable = std::env::current_exe()?;
    let path: Vec<_> = executable.as_os_str().encode_wide().chain([0]).collect();
    let mut command_line: Vec<_> = "cliparcel --background".encode_utf16().chain([0]).collect();
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        // Do not inherit the caller's redirected pipes or console handles.
        CreateProcessW(
            windows::core::PCWSTR(path.as_ptr()),
            windows::core::PWSTR(command_line.as_mut_ptr()),
            None,
            None,
            false,
            DETACHED_PROCESS,
            None,
            None,
            &STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            },
            &mut info,
        )?;
    }
    let child = Handle(info.hProcess);
    drop(Handle(info.hThread));
    let deadline = Instant::now() + Duration::from_millis(TIMEOUT_MS.into());
    loop {
        let exited = unsafe { WaitForSingleObject(child.0, 0) } == WAIT_OBJECT_0;
        if exited {
            let mut code = 0;
            unsafe { GetExitCodeProcess(child.0, &mut code)? };
            if code != 0 {
                return Err("Could not start the background instance or add its tray icon.".into());
            }
        }
        if let Some(window) = running_window() {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
            return Ok(if pid == info.dwProcessId {
                "Started Cliparcel."
            } else {
                "Cliparcel is already running."
            });
        }
        if Instant::now() >= deadline {
            return Err("Timed out waiting for the Cliparcel tray icon.".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(crate) fn set_autostart(enabled: bool) -> Result<&'static str> {
    autostart::set(enabled)?;
    Ok(if enabled {
        "Enabled Cliparcel login startup."
    } else {
        "Disabled Cliparcel login startup."
    })
}

pub(crate) fn stop() -> Result<&'static str> {
    let Some(window) = running_window() else {
        return Ok("Cliparcel is not running.");
    };
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = Handle(OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?);
        PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0))?;
        if WaitForSingleObject(process.0, TIMEOUT_MS) != WAIT_OBJECT_0 {
            return Err("Could not wait for Cliparcel to stop.".into());
        }
    }
    Ok("Stopped Cliparcel.")
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(crate) fn run() -> Result<()> {
    unsafe {
        // Keep the per-session named object alive until the message loop exits.
        let _instance = Handle(CreateMutexW(
            None,
            false,
            w!(r"Local\Cliparcel.Tray.Instance"),
        )?);
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let instance = GetModuleHandleW(None)?.into();
        if RegisterClassW(&WNDCLASSW {
            hInstance: instance,
            lpszClassName: CLASS,
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        }) == 0
        {
            return Err(windows::core::Error::from_win32().into());
        }
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )?;
        let mut icon = icon_data(window);
        icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        icon.uCallbackMessage = TRAY_MESSAGE;
        icon.hIcon = LoadIconW(None, IDI_APPLICATION)?;
        for (dest, src) in icon.szTip.iter_mut().zip("Cliparcel".encode_utf16()) {
            *dest = src;
        }
        if !Shell_NotifyIconW(NIM_ADD, &icon).as_bool() {
            return Err("Windows did not add the tray icon.".into());
        }
        icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let result = if Shell_NotifyIconW(NIM_SETVERSION, &icon).as_bool() {
            (|| -> Result<()> {
                let _listener = replace::Listener::install(window, instance)?;
                autostart::initialize()?;
                SetWindowTextW(window, TITLE)?;
                message_loop()
            })()
        } else {
            Err("Windows did not configure the tray icon.".into())
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &icon);
        let _ = DestroyWindow(window);
        result?;
    }
    Ok(())
}

unsafe fn message_loop() -> Result<()> {
    let mut message = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
            0 if replace::can_quit() => return Ok(()),
            0 => {}
            -1 => return Err(windows::core::Error::from_win32().into()),
            _ => unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

pub(crate) fn build_tray_menu(menu: HMENU) -> windows::core::Result<()> {
    let flags = match autostart::enabled() {
        Ok(true) => MF_CHECKED,
        Ok(false) => MF_UNCHECKED,
        Err(_) => MF_GRAYED,
    };
    unsafe {
        AppendMenuW(menu, MF_STRING | flags, AUTOSTART, w!("Start at login"))?;
        AppendMenuW(menu, MF_STRING, QUIT, w!("Quit"))
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if replace::message(window, message, wparam) {
        return LRESULT(0);
    }
    unsafe {
        match message {
            WM_CLOSE => {
                let _ = EndMenu();
                PostQuitMessage(0);
            }
            WM_COMMAND if wparam.0 == QUIT && lparam.0 == 0 => PostQuitMessage(0),
            WM_COMMAND if wparam.0 == AUTOSTART && lparam.0 == 0 => {
                let _ = autostart::toggle();
            }
            TRAY_MESSAGE if lparam.0 as u16 == WM_CONTEXTMENU as u16 => {
                if let Ok(menu) = CreatePopupMenu() {
                    let x = wparam.0 as i16 as i32;
                    let y = (wparam.0 >> 16) as i16 as i32;
                    if build_tray_menu(menu).is_ok() {
                        let _ = SetForegroundWindow(window);
                        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, x, y, 0, window, None);
                        let _ = PostMessageW(window, WM_NULL, WPARAM(0), LPARAM(0));
                    }
                    let _ = DestroyMenu(menu);
                }
            }
            _ => return DefWindowProcW(window, message, wparam, lparam),
        }
        LRESULT(0)
    }
}
