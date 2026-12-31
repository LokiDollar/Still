use crate::{
    game,
    source::{PhysicalPixels, Source},
};
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

thread_local! {
    static BANNER: Cell<HWND> = const { Cell::new(null_mut()) };
}

unsafe extern "system" fn banner_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_TIMER => {
                DestroyWindow(hwnd);
                0
            }
            WM_NCDESTROY => {
                if BANNER.get() == hwnd {
                    BANNER.set(null_mut());
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut rect = RECT::default();
                GetClientRect(hwnd, &mut rect);
                let bg = CreateSolidBrush(0x24201d);
                FillRect(dc, &rect, bg);
                DeleteObject(bg);
                let height = rect.bottom;
                let font = CreateFontW(
                    -height * 3 / 8,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    ANTIALIASED_QUALITY as u32,
                    0,
                    w!("Segoe UI"),
                );
                let old = SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                let flags = DT_SINGLELINE | DT_CENTER | DT_VCENTER;
                let mut mark = RECT {
                    right: height,
                    ..rect
                };
                SetTextColor(dc, 0xa4dc38);
                DrawTextW(dc, w!("✓"), -1, &mut mark, flags);
                rect.left = height * 2 / 3;
                rect.right -= height / 4;
                SetTextColor(dc, 0xffffff);
                DrawTextW(dc, w!("Clip saved"), -1, &mut rect, flags);
                SelectObject(dc, old);
                DeleteObject(font);
                EndPaint(hwnd, &paint);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// Only the UI thread owns this window. Repeated saves refresh one timer.
pub fn show(source: &Source) -> Option<HWND> {
    let _dpi = PhysicalPixels::enter();
    unsafe {
        let foreground = GetForegroundWindow();
        let monitor = MonitorFromWindow(foreground, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut window = RECT::default();
        if monitor.is_null()
            || GetMonitorInfoW(monitor, &mut info) == 0
            || GetWindowRect(foreground, &mut window) == 0
            || foreground == GetShellWindow()
        {
            return None;
        }
        let screen = info.rcMonitor;
        let fullscreen = window.left <= screen.left
            && window.top <= screen.top
            && window.right >= screen.right
            && window.bottom >= screen.bottom;
        if !fullscreen && !game::focused(source) {
            return None;
        }
        let (mut dpi, mut vertical) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) < 0 {
            dpi = 96;
        }
        let scale = |n| n * dpi as i32 / 96;
        let (width, height, margin) = (scale(150), scale(44), scale(20));
        let x = info.rcWork.right - margin - width;
        let y = info.rcWork.bottom - margin - height;
        let mut hwnd = BANNER.get();
        if hwnd.is_null() {
            let instance = GetModuleHandleW(null());
            let class = w!("StillClipBanner");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(banner_proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return None;
            }
            hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                class,
                w!("Clip saved"),
                WS_POPUP,
                x,
                y,
                width,
                height,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            BANNER.set(hwnd);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        let radius = scale(22);
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius, radius);
        if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region);
        }
        if SetLayeredWindowAttributes(hwnd, 0, 250, LWA_ALPHA) == 0
            || SetTimer(hwnd, 1, 2100, None) == 0
            || SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            ) == 0
        {
            DestroyWindow(hwnd);
            return None;
        }
        UpdateWindow(hwnd);
        Some(hwnd)
    }
}
