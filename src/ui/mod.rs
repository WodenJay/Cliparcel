use std::thread::{self, JoinHandle};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, App, Context, DisplayId, QuitMode, Render, Styled, Window,
    WindowBackgroundAppearance, WindowKind, WindowOptions, div, ease_out_quint, prelude::*, px,
    rgb,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*};

const WIDTH: i32 = 400;
const HEIGHT: i32 = 52;
const SLIDE: Duration = Duration::from_millis(240);
const VISIBLE: Duration = Duration::from_millis(2400);

pub(crate) struct Capsules {
    sender: async_channel::Sender<Notice>,
    thread: JoinHandle<()>,
}

struct Notice {
    monitor: usize,
    text: &'static str,
}

impl Capsules {
    pub(crate) fn start() -> std::io::Result<Self> {
        let (sender, receiver) = async_channel::bounded::<Notice>(1);
        let thread = thread::Builder::new()
            .name("capsule".into())
            .spawn(move || {
                gpui_platform::application()
                    .with_quit_mode(QuitMode::Explicit)
                    .run(move |cx| {
                        cx.spawn(async move |cx| {
                            let mut previous = None::<gpui::WindowHandle<Capsule>>;
                            while let Ok(notice) = receiver.recv().await {
                                if let Some(window) = previous.take() {
                                    let _ =
                                        window.update(cx, |_, window, _| window.remove_window());
                                }
                                previous = cx.update(|cx| show(notice, cx));
                            }
                            cx.update(|cx| cx.quit());
                        })
                        .detach();
                    });
            })?;
        Ok(Self { sender, thread })
    }

    pub(crate) fn show(
        &self,
        foreground: HWND,
        focus: HWND,
        caret: Option<(HWND, RECT)>,
        text: &'static str,
    ) {
        let monitor = unsafe {
            if let Some((window, rect)) = caret {
                let mut point = POINT {
                    x: rect.left,
                    y: rect.bottom,
                };
                if ClientToScreen(window, &mut point).as_bool() {
                    MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST)
                } else {
                    MonitorFromWindow(focus, MONITOR_DEFAULTTONEAREST)
                }
            } else {
                MonitorFromWindow(
                    if focus.is_invalid() {
                        foreground
                    } else {
                        focus
                    },
                    MONITOR_DEFAULTTONEAREST,
                )
            }
        };
        let _ = self.sender.force_send(Notice {
            monitor: monitor.0 as usize,
            text,
        });
    }

    pub(crate) fn stop(self) {
        self.sender.close();
        let _ = self.thread.join();
    }
}

struct Capsule(&'static str);

impl Render for Capsule {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // Animate inside a stationary transparent window: moving the native window
        // above the work area could draw over a taskbar or an adjacent display.
        div().size_full().overflow_hidden().child(
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded_b(px(22.))
                .bg(rgb(0x26232d))
                .text_color(rgb(0xffffff))
                .text_size(px(15.))
                .child(self.0)
                .with_animation(
                    "capsule-enter",
                    Animation::new(SLIDE).with_easing(ease_out_quint()),
                    |div, progress| div.top(px((progress - 1.) * HEIGHT as f32)),
                ),
        )
    }
}

fn show(notice: Notice, cx: &mut App) -> Option<gpui::WindowHandle<Capsule>> {
    let monitor = HMONITOR(notice.monitor as _);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = 96;
    unsafe {
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut 0);
    }
    let handle = cx
        .open_window(
            WindowOptions {
                kind: WindowKind::PopUp,
                titlebar: None,
                display_id: Some(DisplayId::from(notice.monitor as u64)),
                focus: false,
                show: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            |_, cx| cx.new(|_| Capsule(notice.text)),
        )
        .ok()?;
    let shown = handle
        .update(cx, |_, window, _| {
            window.set_window_title(notice.text);
            match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(raw) => Some(HWND(raw.hwnd.get() as _)),
                _ => None,
            }
        })
        .ok()
        .flatten()
        .is_some_and(|hwnd| {
            let work = info.rcWork;
            let width = (WIDTH * dpi as i32 / 96).min(work.right - work.left);
            let height = HEIGHT * dpi as i32 / 96;
            unsafe {
                let flags = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetLastError(WIN32_ERROR(0));
                if SetWindowLongPtrW(hwnd, GWL_EXSTYLE, flags | WS_EX_NOACTIVATE.0 as isize) == 0
                    && GetLastError() != WIN32_ERROR(0)
                {
                    return false;
                }
                SetWindowSubclass(hwnd, Some(passive), 1, 0).as_bool()
                    && SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        work.left + (work.right - work.left - width) / 2,
                        work.top,
                        width,
                        height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    )
                    .is_ok()
            }
        });
    if !shown {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        return None;
    }
    let timer = cx.background_executor().timer(VISIBLE);
    cx.spawn(async move |cx| {
        timer.await;
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    })
    .detach();
    Some(handle)
}

unsafe extern "system" fn passive(
    hwnd: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if message == WM_MOUSEACTIVATE {
            return LRESULT(MA_NOACTIVATEANDEAT as isize);
        }
        if message == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(passive), id);
        }
        DefSubclassProc(hwnd, message, w, l)
    }
}
