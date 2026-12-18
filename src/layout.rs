use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub fn home_size() -> Size<Pixels> {
    size(px(512.), px(432.))
}

#[derive(Default)]
pub struct Shape {
    portrait: bool,
    home: Option<Size<Pixels>>,
    scale: f32,
}

impl Shape {
    pub fn sync(&mut self, page: Page, window: &Window, cx: &mut App) {
        let portrait = !matches!(page, Page::Home | Page::Discard | Page::Sources);
        if (self.portrait == portrait && self.scale == window.scale_factor())
            || window.is_maximized()
            || window.is_fullscreen()
        {
            return;
        }
        self.portrait = portrait;
        self.scale = window.scale_factor();
        let home = *self.home.get_or_insert_with(|| {
            #[cfg(debug_assertions)]
            if crate::stress::enabled() {
                return window.viewport_size();
            }
            home_size()
        });
        let target = if portrait {
            size(px(386.), px(626.))
        } else {
            home
        };
        // Resize after layout. Keep the window centered on its current monitor
        // and account for the native caption and resize borders at this DPI.
        fit(window, target, cx);
    }
}

fn fit(window: &Window, target: Size<Pixels>, cx: &App) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return;
    };
    let hwnd = raw.hwnd.get() as _;
    let mut frame = RECT::default();
    let mut client = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if IsZoomed(hwnd) != 0
            || IsIconic(hwnd) != 0
            || GetWindowRect(hwnd, &mut frame) == 0
            || GetClientRect(hwnd, &mut client) == 0
            || GetMonitorInfoW(monitor, &mut info) == 0
        {
            return;
        }
        let work = info.rcWork;
        let scale = window.scale_factor();
        // Keep the proportions on small displays and at high DPI.
        let available_width = work.right - work.left - (frame.right - frame.left - client.right);
        let available_height = work.bottom - work.top - (frame.bottom - frame.top - client.bottom);
        let scale = scale
            .min(available_width as f32 / f32::from(target.width))
            .min(available_height as f32 / f32::from(target.height));
        let axis = |start: i32, end: i32, content: i32, goal: Pixels, low: i32, high: i32| {
            let length =
                ((f32::from(goal) * scale).round() as i32 + end - start - content).min(high - low);
            let origin = (start + (end - start - length) / 2).clamp(low, high - length);
            (origin, length)
        };
        let (x, width) = axis(
            frame.left,
            frame.right,
            client.right,
            target.width,
            work.left,
            work.right,
        );
        let (y, height) = axis(
            frame.top,
            frame.bottom,
            client.bottom,
            target.height,
            work.top,
            work.bottom,
        );
        if width == frame.right - frame.left
            && height == frame.bottom - frame.top
            && x == frame.left
            && y == frame.top
        {
            return;
        }
        // WM_SIZE re-enters GPUI. Dispatch outside the current app update,
        // just like the Windows implementation of Window::resize.
        cx.foreground_executor()
            .spawn(async move {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            })
            .detach();
    }
}

// Route the caption button through the same tray cleanup as Alt+F4.
pub fn close(window: &Window) {
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(raw) = handle.as_raw()
    {
        unsafe {
            PostMessageW(raw.hwnd.get() as _, WM_CLOSE, 0, 0);
        }
    }
}
