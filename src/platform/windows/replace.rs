use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

use super::super::{
    replace::{Delivery, PrepareError},
    trigger::{self, Candidate, Decision},
    ui::Capsules,
};

use super::clipboard::{Clipboard, Data};

const READY: u32 = WM_APP + 2;
const TIMER: usize = 1;
const OUR_INPUT: usize = 0x4350_4152;
const LIMIT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Target {
    foreground: HWND,
    focus: HWND,
}

type Caret = (HWND, RECT);

#[derive(Default)]
struct State {
    window: HWND,
    target: Target,
    revision: u64,
    candidate: Candidate,
    tab: Option<Lookup>,
    tab_held: bool,
    lookup: Option<Lookup>,
    paste: Option<Paste>,
    retained_files: Vec<tempfile::TempDir>,
    closing: bool,
    capsules: Option<Capsules>,
}

impl State {
    fn retire(&mut self, paste: Paste) {
        // CF_HDROP transfers paths, not contents. Keep files until tray shutdown.
        if paste.files_exposed {
            self.retained_files.push(paste.directory);
        }
    }

    fn is_current(&self, target: Target, revision: u64) -> bool {
        self.target == target && self.revision == revision
    }

    fn cancel(&mut self) {
        self.candidate.clear();
        self.revision = self.revision.wrapping_add(1);
    }
}

enum Action {
    Complete(String), // An empty suffix keeps the current candidate unchanged.
    Replace(Result<Delivery, PrepareError>),
}

struct Lookup {
    result: Receiver<Action>,
    name: String,
    target: Target,
    revision: u64,
    caret: Option<Caret>,
}

impl Lookup {
    fn active(&self) -> bool {
        active(self.target, self.revision) && caret(self.target) == self.caret
    }
}

struct Paste {
    target: Target,
    revision: u64,
    saved: Vec<Data>,
    current: Data,
    next: Option<Data>,
    directory: tempfile::TempDir,
    zip: bool,
    files_exposed: bool,
    sequence: u32,
    read: bool,
    dispatched: bool,
    deadline: Instant,
}

thread_local! { static STATE: RefCell<State> = RefCell::default(); }

pub(super) struct Listener(HHOOK, HHOOK, HWINEVENTHOOK, HWINEVENTHOOK);
impl Listener {
    pub(super) fn install(window: HWND, instance: HINSTANCE) -> windows::core::Result<Self> {
        STATE.with_borrow_mut(|state| state.window = window);
        unsafe {
            let mut hooks = Self(
                HHOOK::default(),
                HHOOK::default(),
                HWINEVENTHOOK::default(),
                HWINEVENTHOOK::default(),
            );
            hooks.0 = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), instance, 0)?;
            hooks.1 = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), instance, 0)?;
            hooks.2 = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(focus_changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            hooks.3 = SetWinEventHook(
                EVENT_OBJECT_FOCUS,
                EVENT_OBJECT_FOCUS,
                None,
                Some(focus_changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            if hooks.2.is_invalid() || hooks.3.is_invalid() {
                return Err(windows::core::Error::from_win32());
            }
            Ok(hooks)
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.0);
            let _ = UnhookWindowsHookEx(self.1);
            let _ = UnhookWinEvent(self.2);
            let _ = UnhookWinEvent(self.3);
        }
        let (window, paste, capsules, _files) = STATE.with_borrow_mut(|state| {
            (
                state.window,
                state.paste.take(),
                state.capsules.take(),
                std::mem::take(&mut state.retained_files),
            )
        });
        if let Some(mut paste) = paste
            && let Some(lock) = Clipboard::open(window)
            && owned(window, paste.sequence)
        {
            lock.restore(&mut paste.saved);
        }
        if let Some(capsules) = capsules {
            capsules.stop();
        }
    }
}

fn gui_info(window: HWND) -> Option<GUITHREADINFO> {
    let thread = unsafe { GetWindowThreadProcessId(window, None) };
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    (thread != 0 && unsafe { GetGUIThreadInfo(thread, &mut info) }.is_ok()).then_some(info)
}

fn target() -> Target {
    let foreground = unsafe { GetForegroundWindow() };
    gui_info(foreground).map_or_else(Target::default, |info| Target {
        foreground,
        focus: info.hwndFocus,
    })
}

fn caret(target: Target) -> Option<Caret> {
    let info = gui_info(target.foreground)?;
    (!info.hwndCaret.is_invalid()).then_some((info.hwndCaret, info.rcCaret))
}

fn active(expected: Target, revision: u64) -> bool {
    !expected.focus.is_invalid()
        && target() == expected
        && !modifiers()
        && !down(VK_SHIFT)
        && STATE.with_borrow(|state| state.is_current(expected, revision))
}

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

fn modifiers() -> bool {
    [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(down)
}

fn character(event: &KBDLLHOOKSTRUCT, window: HWND) -> Option<char> {
    let mut keys = [0; 256];
    if down(VK_SHIFT) {
        keys[VK_SHIFT.0 as usize] = 0x80;
    }
    keys[VK_CAPITAL.0 as usize] = unsafe { GetKeyState(VK_CAPITAL.0.into()) as u8 & 1 };
    let mut result = [0; 8];
    let len = unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(window, None));
        // Do not alter the target keyboard layout's dead-key state.
        ToUnicodeEx(event.vkCode, event.scanCode, &keys, &mut result, 4, layout)
    };
    (len == 1)
        .then(|| char::from_u32(result[0].into()))
        .flatten()
}

unsafe extern "system" fn focus_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // WinEvents are queued: focus may already be back at the original target.
    STATE.with_borrow_mut(State::cancel);
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(
            w.0 as u32,
            WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_XBUTTONDOWN
        )
    {
        STATE.with_borrow_mut(State::cancel);
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        if event.dwExtraInfo != OUR_INPUT && key(event, w.0 as u32) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn key(event: &KBDLLHOOKSTRUCT, message: u32) -> bool {
    let key = VIRTUAL_KEY(event.vkCode as u16);
    STATE.with_borrow_mut(|state| {
        if matches!(message, WM_KEYUP | WM_SYSKEYUP) {
            if key == VK_TAB && std::mem::take(&mut state.tab_held) {
                if unsafe { PostMessageW(state.window, READY, WPARAM(0), LPARAM(0)) }.is_err() {
                    state.tab = None;
                }
                return true;
            }
            return false;
        }
        let current = target();
        if current != state.target {
            state.cancel();
            state.target = current;
        }
        if key == VK_TAB && state.tab_held && !down(VK_SHIFT) {
            return true;
        }
        state.revision = state.revision.wrapping_add(1);
        if current.focus.is_invalid()
            || modifiers()
            || matches!(
                key,
                VK_CONTROL
                    | VK_LCONTROL
                    | VK_RCONTROL
                    | VK_MENU
                    | VK_LMENU
                    | VK_RMENU
                    | VK_LWIN
                    | VK_RWIN
                    | VK_LEFT
                    | VK_RIGHT
                    | VK_UP
                    | VK_DOWN
                    | VK_HOME
                    | VK_END
                    | VK_PRIOR
                    | VK_NEXT
                    | VK_DELETE
                    | VK_INSERT
            )
        {
            state.candidate.clear();
        } else if key == VK_TAB {
            if let Some(name) = state.candidate.tab()
                && !down(VK_SHIFT)
                && !state.closing
                && state.tab.is_none()
                && state.lookup.is_none()
                && state.paste.is_none()
            {
                let initial_caret = caret(current);
                if let Some(result) = resolve(&name) {
                    state.tab = Some(Lookup {
                        name,
                        target: current,
                        revision: state.revision,
                        caret: initial_caret,
                        result,
                    });
                    state.tab_held = true;
                    return true;
                }
            }
        } else if key == VK_BACK {
            state.candidate.backspace();
        } else if !matches!(key, VK_SHIFT | VK_LSHIFT | VK_RSHIFT) {
            if let Some(c) = character(event, current.foreground) {
                state.candidate.typed(c);
            } else {
                state.candidate.clear();
            }
        }
        false
    })
}

fn pair(key: VIRTUAL_KEY) -> [INPUT; 2] {
    [input(key, false), input(key, true)]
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
                dwExtraInfo: OUR_INPUT,
                ..Default::default()
            },
        },
    }
}

fn paste_keys() -> [INPUT; 4] {
    [
        input(VK_CONTROL, false),
        input(VK_V, false),
        input(VK_V, true),
        input(VK_CONTROL, true),
    ]
}

fn send(inputs: &[INPUT]) -> bool {
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) as usize == inputs.len() }
}

fn owned(window: HWND, sequence: u32) -> bool {
    unsafe { GetClipboardOwner() == Ok(window) && GetClipboardSequenceNumber() == sequence }
}

enum Failure {
    Preparation(PrepareError),
    ZipDispatch,
}

// Presentation seam: report only confirmed local errors, never a read timeout.
fn report(target: Target, failure: Failure) {
    let text = match &failure {
        Failure::Preparation(PrepareError::Configuration(_)) => {
            "Invalid Cliparcel configuration. Check config.toml."
        }
        Failure::Preparation(PrepareError::Zip(_)) | Failure::ZipDispatch => "Can't past .zip",
        Failure::Preparation(PrepareError::Inline(_)) => "Can't prepare Skill",
    };
    match failure {
        Failure::Preparation(error) => eprintln!("cliparcel: {error}"),
        Failure::ZipDispatch => eprintln!("cliparcel: {text}"),
    }
    STATE.with_borrow_mut(|state| {
        if !state.closing {
            if state.capsules.is_none() {
                state.capsules = Capsules::start().ok();
            }
            if let Some(capsules) = &state.capsules {
                capsules.show(target.foreground, target.focus, caret(target), text);
            }
        }
    });
}

fn resolve(name: &str) -> Option<Receiver<Action>> {
    let home = PathBuf::from(std::env::var_os("USERPROFILE")?);
    let prefix = name.to_owned();
    let (resolved, decision) = std::sync::mpsc::sync_channel(0);
    let (sender, result) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let skills = super::super::skills::snapshot(&home);
            let decision = trigger::decide(&prefix, skills.iter().map(|skill| &skill.name));
            if decision == Decision::Pass || resolved.send(()).is_err() {
                return;
            }
            let action = match decision {
                Decision::Keep => Action::Complete(String::new()),
                Decision::Complete(suffix) => Action::Complete(suffix),
                Decision::Replace => {
                    let skill = skills.iter().find(|skill| skill.name == prefix).unwrap();
                    Action::Replace(super::super::replace::prepare(
                        &home,
                        skill,
                        open_skill_file,
                    ))
                }
                Decision::Pass => unreachable!(),
            };
            let _ = sender.send(action);
        })
        .ok()?;
    // Keep the original Tab in order on a miss or a slow discovery probe.
    decision.recv_timeout(Duration::from_millis(35)).ok()?;
    Some(result)
}

pub(crate) fn open_skill_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Storage::FileSystem::{GetFinalPathNameByHandleW, VOLUME_NAME_DOS};

    let file = std::fs::File::open(path)?;
    let mut buffer = vec![0; 32768];
    let count = unsafe {
        GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buffer, VOLUME_NAME_DOS)
    } as usize;
    if count == 0
        || count >= buffer.len()
        || std::path::Path::new(&std::ffi::OsString::from_wide(&buffer[..count])) != path
    {
        return Err(std::io::Error::other("Skill file moved"));
    }
    Ok(file)
}

fn complete(lookup: Lookup, suffix: &str) {
    let inputs: Vec<_> = suffix
        .encode_utf16()
        .flat_map(|unit| {
            [false, true].map(|up| {
                let mut event = input(VIRTUAL_KEY(0), up);
                unsafe {
                    event.Anonymous.ki.wScan = unit;
                    event.Anonymous.ki.dwFlags |= KEYEVENTF_UNICODE;
                }
                event
            })
        })
        .collect();
    if lookup.active() && (inputs.is_empty() || send(&inputs)) {
        STATE.with_borrow_mut(|state| {
            if state.is_current(lookup.target, lookup.revision) {
                state.candidate.resume(lookup.name, suffix);
            }
        });
    }
}

fn stage(window: HWND, lookup: &Lookup, delivery: Delivery) -> Result<Option<Paste>, ()> {
    if !lookup.active() {
        return Ok(None);
    }
    let zip = matches!(delivery, Delivery::Zip(_));
    let (current, next, directory) = match delivery {
        Delivery::Inline(inline) => (
            Data::text(&inline.manifest).ok_or(())?,
            Some(Data::files(&inline.files).ok_or(())?),
            inline.directory,
        ),
        Delivery::Zip(archive) => (
            Data::files(&[archive.path()]).ok_or(())?,
            None,
            archive.into_directory(),
        ),
    };
    let lock = Clipboard::open(window).ok_or(())?;
    let mut saved = lock.snapshot().ok_or(())?;
    if !lookup.active() {
        return Ok(None);
    }
    if !lock.publish_delayed(current.format) {
        if unsafe { GetClipboardOwner() } == Ok(window) {
            lock.restore(&mut saved);
        }
        return Err(());
    }
    drop(lock); // Windows commits the new clipboard sequence on close.
    let sequence = unsafe { GetClipboardSequenceNumber() };
    Ok(Some(Paste {
        target: lookup.target,
        revision: lookup.revision,
        saved,
        current,
        next,
        directory,
        zip,
        files_exposed: false,
        sequence,
        read: false,
        dispatched: false,
        deadline: Instant::now() + LIMIT,
    }))
}

fn begin(window: HWND, lookup: Lookup, delivery: Delivery) -> Result<(), ()> {
    let Some(paste) = stage(window, &lookup, delivery)? else {
        return Ok(());
    };
    let sequence = paste.sequence;
    STATE.with_borrow_mut(|state| state.paste = Some(paste));
    let inputs: Vec<_> = (0..=lookup.name.len())
        .flat_map(|_| pair(VK_BACK))
        .chain(paste_keys())
        .collect();
    let is_active = lookup.active();
    if is_active && dispatch(window, sequence, &inputs) {
        return Ok(());
    }
    expire();
    if is_active { Err(()) } else { Ok(()) }
}

fn dispatch(window: HWND, sequence: u32, inputs: &[INPUT]) -> bool {
    if !owned(window, sequence) {
        return false;
    }
    let staged = STATE.with_borrow_mut(|state| {
        state.paste.as_mut().is_some_and(|paste| {
            paste.dispatched = true;
            true
        })
    });
    staged && send(inputs)
}

fn expire() {
    STATE.with_borrow_mut(|state| {
        if let Some(paste) = &mut state.paste {
            paste.deadline = Instant::now();
        }
    });
}

fn advance(window: HWND, paste: &mut Paste) -> bool {
    let expired = Instant::now() >= paste.deadline
        || target() != paste.target
        || !STATE.with_borrow(|state| state.is_current(paste.target, paste.revision));
    if !paste.read && !expired {
        return true;
    }
    // Opening successfully here establishes that the renderer's client released the clipboard.
    let Some(lock) = Clipboard::open(window) else {
        return true;
    };
    if !owned(window, paste.sequence) {
        return false; // Never empty a newer user copy.
    }
    if paste.read
        && active(paste.target, paste.revision)
        && let Some(next) = paste.next.take()
        && lock.publish_delayed(next.format)
    {
        paste.current = next;
        drop(lock);
        paste.sequence = unsafe { GetClipboardSequenceNumber() };
        paste.read = false;
        paste.dispatched = false;
        paste.deadline = Instant::now() + LIMIT;
        return true;
    }
    lock.restore(&mut paste.saved);
    false
}

// Let the timer finish queued preparation and restore the clipboard on shutdown.
// Exiting while the worker writes an archive would skip its temp-dir cleanup.
pub(super) fn can_quit() -> bool {
    STATE.with_borrow_mut(|state| {
        state.closing = true;
        state.cancel();
        if let Some(tab) = state.tab.take() {
            state.lookup = Some(tab);
            unsafe { SetTimer(state.window, TIMER, 10, None) };
        }
        if let Some(paste) = &mut state.paste {
            paste.deadline = Instant::now();
        }
        state.lookup.is_none() && state.paste.is_none()
    })
}

pub(super) fn message(window: HWND, message: u32, w: WPARAM) -> bool {
    match message {
        WM_DESTROYCLIPBOARD => {
            // A new owner emptied the clipboard. Drop our obsolete transaction
            // immediately, so another Tab need not wait for its deadline.
            STATE.with_borrow_mut(|state| {
                if let Some(paste) = state.paste.take() {
                    state.retire(paste);
                }
            });
        }
        READY => {
            STATE.with_borrow_mut(|state| {
                if let Some(tab) = state.tab.take() {
                    state.lookup = Some(tab);
                }
            });
            unsafe { SetTimer(window, TIMER, 10, None) };
        }
        WM_TIMER if w.0 == TIMER => {
            if let Some(lookup) = STATE.with_borrow_mut(|state| state.lookup.take()) {
                match lookup.result.try_recv() {
                    Ok(Action::Replace(Ok(delivery))) => {
                        let zip = matches!(delivery, Delivery::Zip(_));
                        let target = lookup.target;
                        if begin(window, lookup, delivery).is_err() && zip {
                            report(target, Failure::ZipDispatch);
                        }
                    }
                    Ok(Action::Replace(Err(error))) if lookup.active() => {
                        report(lookup.target, Failure::Preparation(error));
                    }
                    Ok(Action::Complete(suffix)) => complete(lookup, &suffix),
                    Err(TryRecvError::Empty) => {
                        STATE.with_borrow_mut(|state| state.lookup = Some(lookup))
                    }
                    _ => {}
                }
            }
            if let Some(mut paste) = STATE.with_borrow_mut(|state| state.paste.take()) {
                let was_file_pending = paste.next.is_some();
                let paste = if advance(window, &mut paste) {
                    Some(paste)
                } else {
                    STATE.with_borrow_mut(|state| state.retire(paste));
                    None
                };
                let send_file = paste
                    .as_ref()
                    .is_some_and(|paste| was_file_pending && paste.next.is_none());
                let expected = paste
                    .as_ref()
                    .map(|paste| (paste.target, paste.revision, paste.sequence));
                STATE.with_borrow_mut(|state| state.paste = paste);
                if send_file
                    && let Some((target, revision, sequence)) = expected
                    && (!active(target, revision) || !dispatch(window, sequence, &paste_keys()))
                {
                    expire();
                }
            }
            if STATE.with_borrow(|state| state.lookup.is_none() && state.paste.is_none()) {
                let _ = unsafe { KillTimer(window, TIMER) };
                if STATE.with_borrow(|state| state.closing) {
                    unsafe { PostQuitMessage(0) };
                }
            }
        }
        WM_RENDERFORMAT => {
            let reader = unsafe { GetOpenClipboardWindow() }.unwrap_or_default();
            let reader_root = unsafe { GetAncestor(reader, GA_ROOT) };
            let failed = STATE.with_borrow_mut(|state| {
                if let Some(paste) = &mut state.paste
                    && paste.dispatched
                    && paste.current.format as usize == w.0
                {
                    // An identified observer must not consume the delayed render.
                    let expected_reader = if reader.is_invalid() {
                        target() == paste.target && state.revision == paste.revision
                    } else {
                        reader == paste.target.focus || reader_root == paste.target.foreground
                    };
                    if !expected_reader {
                        return None;
                    }
                    if paste.current.render() {
                        paste.sequence = unsafe { GetClipboardSequenceNumber() };
                        paste.read = true;
                        paste.files_exposed |= paste.current.format == super::clipboard::FILES;
                    } else if paste.zip && !paste.files_exposed {
                        paste.deadline = Instant::now();
                        return Some(paste.target);
                    }
                }
                None
            });
            if let Some(target) = failed {
                report(target, Failure::ZipDispatch);
            }
        }
        _ => return false,
    }
    true
}

#[test]
fn delayed_lookup_is_stale_after_cancellation_or_target_change() {
    let original = HWND::default();
    let other = HWND(std::ptr::dangling_mut());
    let mut state = State {
        target: Target {
            foreground: original,
            focus: original,
        },
        ..Default::default()
    };
    let (target, revision) = (state.target, state.revision);
    assert!(state.is_current(target, revision));
    state.target.focus = other;
    assert!(!state.is_current(target, revision));
    state.cancel();
    state.target = target;
    assert!(!state.is_current(target, revision));
}
