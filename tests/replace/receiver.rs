use std::cell::RefCell;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Ole::*};
use windows::Win32::UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*};
use windows::core::w;

use super::Paste;

const TEXT: u32 = CF_UNICODETEXT.0 as u32;
const FILES: u32 = CF_HDROP.0 as u32;
const EM_GETSEL: u32 = 0xb0;
const EM_SETSEL: u32 = 0xb1;
const EM_REPLACESEL: u32 = 0xc2;

#[derive(Default)]
struct Observations {
    pastes: Vec<Paste>,
    tabs: usize,
    submissions: usize,
    copy_during_paste: bool,
    snapshot_attempted: bool,
    ignore_next_paste: bool,
    ignored_paste: bool,
    anonymous_paste: bool,
    next_paste_delay: Duration,
    move_caret_during_snapshot: bool,
}
thread_local! { static OBSERVED: RefCell<Observations> = RefCell::default(); }

pub(super) struct Receiver {
    window: HWND,
    edit: HWND,
}

impl Receiver {
    pub(super) fn open() -> Self {
        unsafe {
            let instance = GetModuleHandleW(None).unwrap().into();
            let class = w!("Cliparcel.Acceptance.Receiver");
            assert_ne!(
                RegisterClassW(&WNDCLASSW {
                    hInstance: instance,
                    lpszClassName: class,
                    lpfnWndProc: Some(window_proc),
                    ..Default::default()
                }),
                0
            );
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("Cliparcel receiver"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                40,
                40,
                480,
                160,
                None,
                None,
                instance,
                None,
            )
            .unwrap();
            let edit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!(""),
                WS_VISIBLE | WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                8,
                8,
                430,
                30,
                window,
                None,
                instance,
                None,
            )
            .unwrap();
            assert!(SetWindowSubclass(edit, Some(edit_proc), 1, 0).as_bool());
            assert!(SetForegroundWindow(window).as_bool());
            let _ = SetFocus(edit);
            let result = Self { window, edit };
            result.wait(|| GetForegroundWindow() == window && GetFocus() == edit);
            result.reset();
            result
        }
    }

    pub(super) fn reset(&self) {
        self.reset_before("left");
    }

    pub(super) fn reset_before(&self, left: &str) {
        let text = windows::core::HSTRING::from(format!("{left}RIGHT"));
        let caret = left.encode_utf16().count();
        unsafe {
            SetWindowTextW(self.edit, &text).unwrap();
            SendMessageW(self.edit, EM_SETSEL, WPARAM(caret), LPARAM(caret as isize));
        }
        OBSERVED.with_borrow_mut(|state| state.pastes.clear());
        self.wait(|| self.selection() == (caret as u32, caret as u32));
    }

    pub(super) fn text(&self) -> String {
        let mut buffer = [0; 512];
        let len = unsafe { GetWindowTextW(self.edit, &mut buffer) };
        String::from_utf16(&buffer[..len as usize]).unwrap()
    }

    pub(super) fn selection(&self) -> (u32, u32) {
        let mut start = 0;
        let mut end = 0;
        unsafe {
            SendMessageW(
                self.edit,
                EM_GETSEL,
                WPARAM((&mut start as *mut u32) as usize),
                LPARAM((&mut end as *mut u32) as isize),
            );
        }
        (start, end)
    }

    pub(super) fn wait(&self, predicate: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            unsafe {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            if predicate() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "receiver timed out (capsule {:?}, tabs {}): {:?} {:?}",
                self.capsule(),
                self.tabs(),
                self.text(),
                self.pastes()
            );
            unsafe {
                MsgWaitForMultipleObjects(None, false, 15, QS_ALLINPUT);
            }
        }
    }

    fn send(&self, inputs: &[INPUT]) {
        unsafe {
            assert_eq!(GetForegroundWindow(), self.window);
            assert_eq!(GetFocus(), self.edit);
            assert_eq!(
                SendInput(inputs, size_of::<INPUT>() as i32) as usize,
                inputs.len()
            );
        }
    }

    pub(super) fn type_text(&self, text: &str) {
        let layout = unsafe { GetKeyboardLayout(0) };
        for c in text.encode_utf16() {
            let code = unsafe { VkKeyScanExW(c, layout) };
            assert!(code >= 0 && code >> 8 <= 1);
            let key = VIRTUAL_KEY(code as u8 as u16);
            if code >> 8 == 1 {
                self.send(&[
                    input(VK_SHIFT, false),
                    input(key, false),
                    input(key, true),
                    input(VK_SHIFT, true),
                ]);
            } else {
                self.send(&[input(key, false), input(key, true)]);
            }
        }
    }

    pub(super) fn tab(&self) {
        self.keys(&[VK_TAB]);
    }

    pub(super) fn keys(&self, keys: &[VIRTUAL_KEY]) {
        let inputs: Vec<_> = keys
            .iter()
            .flat_map(|&key| [input(key, false), input(key, true)])
            .collect();
        self.send(&inputs);
    }

    pub(super) fn shift_tab(&self) {
        self.send(&[
            input(VK_SHIFT, false),
            input(VK_TAB, false),
            input(VK_TAB, true),
            input(VK_SHIFT, true),
        ]);
    }

    pub(super) fn paste(&self) {
        self.send(&[
            input(VK_CONTROL, false),
            input(VK_V, false),
            input(VK_V, true),
            input(VK_CONTROL, true),
        ]);
    }

    pub(super) fn seed(&self, text: &str, number: u32) {
        let _lock = Open::clipboard(self.edit).unwrap();
        put(text, number);
    }

    pub(super) fn clipboard_text(&self) -> Option<String> {
        // Do not render Cliparcel's delayed data by observing the clipboard between pastes.
        let _lock = Open::clipboard(self.edit)?;
        if unsafe { IsClipboardFormatAvailable(number_format()) }.is_err() {
            return None;
        }
        read_text()
    }

    pub(super) fn anonymous_paste(&self, anonymous: bool, delay: Duration) {
        OBSERVED.with_borrow_mut(|state| {
            state.anonymous_paste = anonymous;
            state.next_paste_delay = delay;
        });
    }

    pub(super) fn move_caret_during_snapshot(&self) {
        self.seed_unrenderable_format();
        OBSERVED.with_borrow_mut(|state| {
            state.snapshot_attempted = false;
            state.move_caret_during_snapshot = true;
        });
    }

    pub(super) fn replace_clipboard_during_next_paste(&self) {
        OBSERVED.with_borrow_mut(|state| state.copy_during_paste = true);
    }

    pub(super) fn seed_unrenderable_format(&self) {
        let _lock = Open::clipboard(self.edit).unwrap();
        put("untouched", 3);
        unsafe {
            let _ = SetClipboardData(unrenderable_format(), HANDLE::default());
            IsClipboardFormatAvailable(unrenderable_format()).unwrap();
        }
    }

    pub(super) fn capsule(&self) -> Option<String> {
        let mut previous = HWND::default();
        unsafe {
            // GPUI's native top-level window class, observed from the receiver process.
            while let Ok(hwnd) = FindWindowExW(None, previous, w!("Zed::Window"), None) {
                if IsWindowVisible(hwnd).as_bool() {
                    let mut title = [0; 128];
                    let len = GetWindowTextW(hwnd, &mut title);
                    return Some(String::from_utf16(&title[..len as usize]).unwrap());
                }
                previous = hwnd;
            }
        }
        None
    }

    pub(super) fn ignore_next_paste(&self) {
        OBSERVED.with_borrow_mut(|state| {
            state.ignore_next_paste = true;
            state.ignored_paste = false;
        });
    }

    pub(super) fn ignored_paste(&self) -> bool {
        OBSERVED.with_borrow(|state| state.ignored_paste)
    }

    pub(super) fn snapshot_attempted(&self) -> bool {
        OBSERVED.with_borrow(|state| state.snapshot_attempted)
    }

    pub(super) fn tabs(&self) -> usize {
        OBSERVED.with_borrow(|state| state.tabs)
    }
    pub(super) fn submissions(&self) -> usize {
        OBSERVED.with_borrow(|state| state.submissions)
    }
    pub(super) fn pastes(&self) -> Vec<Paste> {
        OBSERVED.with_borrow(|state| state.pastes.clone())
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        if let Some(_lock) = Open::clipboard(self.edit)
            && unsafe { GetClipboardOwner() } == Ok(self.edit)
        {
            let _ = unsafe { EmptyClipboard() };
        }
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}

unsafe extern "system" fn edit_proc(
    edit: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if message == WM_RENDERFORMAT && w.0 == unrenderable_format() as usize {
            let move_caret = OBSERVED.with_borrow_mut(|state| {
                state.snapshot_attempted = true;
                std::mem::take(&mut state.move_caret_during_snapshot)
            });
            if move_caret {
                SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(0));
                write_data(unrenderable_format(), b"rendered");
            }
            return LRESULT(0);
        }
        if message == WM_KEYDOWN && w.0 == VK_TAB.0 as usize {
            OBSERVED.with_borrow_mut(|state| state.tabs += 1);
            return LRESULT(0);
        }
        if message == WM_KEYDOWN && w.0 == VK_RETURN.0 as usize {
            OBSERVED.with_borrow_mut(|state| state.submissions += 1);
            return LRESULT(0);
        }
        if message == WM_KEYDOWN && w.0 == VK_V.0 as usize && GetKeyState(VK_CONTROL.0.into()) < 0 {
            if OBSERVED.with_borrow_mut(|state| {
                if std::mem::take(&mut state.ignore_next_paste) {
                    state.ignored_paste = true;
                    true
                } else {
                    false
                }
            }) {
                return LRESULT(0);
            }
            let observed = receive(edit);
            if let Paste::Text(text, _) = &observed {
                let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
                SendMessageW(
                    edit,
                    EM_REPLACESEL,
                    WPARAM(1),
                    LPARAM(wide.as_ptr() as isize),
                );
            }
            OBSERVED.with_borrow_mut(|state| state.pastes.push(observed));
            return LRESULT(0);
        }
        // TranslateMessage can post the control character even when we consumed the keydown.
        if message == WM_CHAR && matches!(w.0, 9 | 13 | 22) {
            return LRESULT(0);
        }
        DefSubclassProc(edit, message, w, l)
    }
}

fn receive(edit: HWND) -> Paste {
    let (anonymous, delay) = OBSERVED.with_borrow_mut(|state| {
        (
            state.anonymous_paste,
            std::mem::take(&mut state.next_paste_delay),
        )
    });
    if !delay.is_zero() {
        {
            let _observer = Open::clipboard(unsafe { GetDesktopWindow() }).unwrap();
            assert!(
                read_text().is_none(),
                "unrelated reader consumed the delayed render"
            );
        }
        std::thread::sleep(delay);
    }
    let Some(_lock) = Open::clipboard(if anonymous { HWND::default() } else { edit }) else {
        return Paste::Unreadable;
    };
    let observed = if let Some(text) = read_text() {
        Paste::Text(
            text,
            read_data(number_format())
                .map(|data| u32::from_le_bytes(data[..4].try_into().unwrap())),
        )
    } else if let Ok(files) = unsafe { GetClipboardData(FILES) } {
        let drop = HDROP(files.0);
        let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
        let files = (0..count)
            .map(|i| {
                let len = unsafe { DragQueryFileW(drop, i, None) } as usize;
                let mut path = vec![0; len + 1];
                unsafe {
                    DragQueryFileW(drop, i, Some(&mut path));
                }
                let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..len]));
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        Paste::Files(files)
    } else {
        Paste::Unreadable
    };
    if OBSERVED.with_borrow_mut(|state| std::mem::take(&mut state.copy_during_paste)) {
        put("newer", 7);
    }
    observed
}

fn number_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Cliparcel.Acceptance.Number")) }
}

fn unrenderable_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Cliparcel.Acceptance.Unrenderable")) }
}

fn read_text() -> Option<String> {
    let data = read_data(TEXT)?;
    let units: Vec<_> = data
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16(&units).ok()
}

fn read_data(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let src = GlobalLock(memory).cast::<u8>();
        if src.is_null() {
            return None;
        }
        let data = std::slice::from_raw_parts(src, GlobalSize(memory)).to_vec();
        let _ = GlobalUnlock(memory);
        Some(data)
    }
}

fn put(text: &str, number: u32) {
    let text: Vec<_> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    unsafe {
        EmptyClipboard().unwrap();
        for (format, bytes) in [
            (TEXT, text.as_slice()),
            (number_format(), &number.to_le_bytes()),
        ] {
            write_data(format, bytes);
        }
    }
}

fn write_data(format: u32, bytes: &[u8]) {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
        let dest = GlobalLock(memory).cast::<u8>();
        assert!(!dest.is_null());
        dest.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        let _ = GlobalUnlock(memory);
        SetClipboardData(format, HANDLE(memory.0)).unwrap();
    }
}

struct Open;
impl Open {
    fn clipboard(owner: HWND) -> Option<Self> {
        unsafe { OpenClipboard(owner) }.ok().map(|()| Self)
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn input(key: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                ..Default::default()
            },
        },
    }
}
