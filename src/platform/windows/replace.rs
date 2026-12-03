use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

use super::super::{
    replace::{Archive, Delivery, PrepareError},
    trigger::{self, Candidate, Decision},
    ui::Capsules,
};

use super::clipboard::{Clipboard, Data};

const READY: u32 = WM_APP + 2;
const TIMER: usize = 1;
const OUR_INPUT: usize = 0x4350_4152;
const LIMIT: Duration = Duration::from_secs(2);

type Target = (HWND, HWND);

#[derive(Default)]
struct State {
    window: HWND,
    target: Target,
    revision: u64,
    candidate: Candidate,
    tab: Option<(String, Target, u64)>,
    tab_held: bool,
    lookup: Option<Lookup>,
    paste: Option<Paste>,
    retained_archives: Vec<(Instant, Archive)>,
    closing: bool,
    capsules: Option<Capsules>,
}

impl State {
    fn retire(&mut self, paste: Paste) {
        // CF_HDROP transfers paths, not contents. Keep exposed files after
        // clipboard release so the receiver has time to open them.
        if paste.archive_exposed
            && let Some(archive) = paste.archive
        {
            self.retained_archives
                .push((Instant::now() + LIMIT, archive));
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
    Pass,
    Complete(String), // An empty suffix keeps the current candidate unchanged.
    Replace(Result<Delivery, PrepareError>),
}

struct Lookup {
    result: Receiver<Action>,
    name: String,
    target: Target,
    revision: u64,
}

struct Paste {
    target: Target,
    revision: u64,
    saved: Vec<Data>,
    current: Data,
    next: Option<Data>,
    archive: Option<Archive>,
    archive_exposed: bool,
    sequence: u32,
    read: bool,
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
        let (window, paste, capsules) = STATE
            .with_borrow_mut(|state| (state.window, state.paste.take(), state.capsules.take()));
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

fn target() -> Target {
    unsafe {
        let window = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(window, None);
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if thread != 0 && GetGUIThreadInfo(thread, &mut info).is_ok() {
            (window, info.hwndFocus)
        } else {
            (HWND::default(), HWND::default())
        }
    }
}

fn active(expected: Target, revision: u64) -> bool {
    !expected.1.is_invalid()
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
        if current.1.is_invalid()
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
                state.tab = Some((name, current, state.revision));
                state.tab_held = true;
                return true;
            }
        } else if key == VK_BACK {
            state.candidate.backspace();
        } else if !matches!(key, VK_SHIFT | VK_LSHIFT | VK_RSHIFT) {
            if let Some(c) = character(event, current.0) {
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
                capsules.show(target.0, text);
            }
        }
    });
}

fn prepare() {
    let Some((name, target, revision)) = STATE.with_borrow_mut(|state| state.tab.take()) else {
        return;
    };
    if !active(target, revision) {
        return;
    }
    let prefix = name.clone();
    let (sender, result) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().spawn(move || {
        let action = std::env::var_os("USERPROFILE").map_or(Action::Pass, |home| {
            let home = PathBuf::from(home);
            let skills = super::super::skills::snapshot(&home);
            match trigger::decide(&prefix, skills.iter().map(|skill| &skill.name)) {
                Decision::Pass => Action::Pass,
                Decision::Keep => Action::Complete(String::new()),
                Decision::Complete(suffix) => Action::Complete(suffix),
                Decision::Replace => skills
                    .iter()
                    .find(|skill| skill.name == prefix)
                    .map_or(Action::Pass, |skill| {
                        Action::Replace(super::super::replace::prepare(&home, skill))
                    }),
            }
        });
        let _ = sender.send(action);
    });
    STATE.with_borrow_mut(|state| {
        state.lookup = Some(Lookup {
            result,
            name,
            target,
            revision,
        })
    });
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
    if active(lookup.target, lookup.revision) && (inputs.is_empty() || send(&inputs)) {
        STATE.with_borrow_mut(|state| {
            if state.is_current(lookup.target, lookup.revision) {
                state.candidate.resume(lookup.name, suffix);
            }
        });
    }
}

fn begin(window: HWND, lookup: Lookup, delivery: Delivery) -> Option<()> {
    if !active(lookup.target, lookup.revision) {
        return Some(());
    }
    let (current, next, archive) = match delivery {
        Delivery::Inline(inline) => (
            Data::text(&inline.manifest)?,
            Some(Data::files(&inline.files)?),
            None,
        ),
        Delivery::Zip(archive) => (Data::files(&[archive.path()])?, None, Some(archive)),
    };
    let lock = Clipboard::open(window)?;
    let mut saved = lock.snapshot()?;
    if !active(lookup.target, lookup.revision) {
        return Some(());
    }
    if !lock.publish_delayed(current.format) {
        if unsafe { GetClipboardOwner() } == Ok(window) {
            lock.restore(&mut saved);
        }
        return None;
    }
    drop(lock); // Windows commits the new clipboard sequence on close.
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let paste = Paste {
        target: lookup.target,
        revision: lookup.revision,
        saved,
        current,
        next,
        archive,
        archive_exposed: false,
        sequence,
        read: false,
        deadline: Instant::now() + LIMIT,
    };
    STATE.with_borrow_mut(|state| state.paste = Some(paste));
    let inputs: Vec<_> = (0..=lookup.name.len())
        .flat_map(|_| pair(VK_BACK))
        .chain(paste_keys())
        .collect();
    let is_active = active(lookup.target, lookup.revision);
    if !is_active || !owned(window, sequence) || !send(&inputs) {
        STATE.with_borrow_mut(|state| state.paste.as_mut().unwrap().deadline = Instant::now());
        return (!is_active).then_some(());
    }
    Some(())
}

fn advance(window: HWND, paste: &mut Paste) -> bool {
    let expired = Instant::now() >= paste.deadline;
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
        state.tab = None;
        if let Some(paste) = &mut state.paste {
            paste.deadline = Instant::now();
        }
        state.lookup.is_none() && state.paste.is_none() && state.retained_archives.is_empty()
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
            prepare();
            unsafe { SetTimer(window, TIMER, 10, None) };
        }
        WM_TIMER if w.0 == TIMER => {
            if let Some(lookup) = STATE.with_borrow_mut(|state| state.lookup.take()) {
                match lookup.result.try_recv() {
                    Ok(Action::Replace(Ok(delivery))) => {
                        let zip = matches!(delivery, Delivery::Zip(_));
                        let target = lookup.target;
                        if begin(window, lookup, delivery).is_none() && zip {
                            report(target, Failure::ZipDispatch);
                        }
                    }
                    Ok(Action::Replace(Err(error))) if active(lookup.target, lookup.revision) => {
                        report(lookup.target, Failure::Preparation(error));
                    }
                    Ok(Action::Complete(suffix)) => complete(lookup, &suffix),
                    Ok(Action::Pass) | Err(TryRecvError::Disconnected)
                        if active(lookup.target, lookup.revision) =>
                    {
                        send(&pair(VK_TAB));
                    }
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
                    && (!active(target, revision)
                        || !owned(window, sequence)
                        || !send(&paste_keys()))
                {
                    STATE.with_borrow_mut(|state| {
                        state.paste.as_mut().unwrap().deadline = Instant::now()
                    });
                }
            }
            if STATE.with_borrow_mut(|state| {
                let now = Instant::now();
                state
                    .retained_archives
                    .retain(|(deadline, _)| *deadline > now);
                state.lookup.is_none()
                    && state.paste.is_none()
                    && state.retained_archives.is_empty()
            }) {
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
                    && paste.current.format as usize == w.0
                {
                    if paste.current.render() {
                        paste.sequence = unsafe { GetClipboardSequenceNumber() };
                        paste.read = reader == paste.target.1 || reader_root == paste.target.0;
                        paste.archive_exposed = paste.archive.is_some();
                    } else if paste.archive.is_some() && !paste.archive_exposed {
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
        target: (original, original),
        ..Default::default()
    };
    let (target, revision) = (state.target, state.revision);
    assert!(state.is_current(target, revision));
    state.target = (original, other);
    assert!(!state.is_current(target, revision));
    state.cancel();
    state.target = target;
    assert!(!state.is_current(target, revision));
}
