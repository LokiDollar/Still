use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{SetCapture, VK_ESCAPE},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

#[derive(Clone, Debug)]
pub struct Source {
    // Only whole displays can fall back to desktop duplication.
    pub display_id: Option<String>,
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub filter: String,
}

impl Source {
    pub fn display_handle(&self) -> Option<usize> {
        self.display_id.as_ref()?;
        self.filter.strip_prefix("hmonitor=")?.parse().ok()
    }
}

// gfxcapture expects physical pixels even on mixed-DPI desktops.
#[link(name = "user32")]
unsafe extern "system" {
    fn SetThreadDpiAwarenessContext(context: isize) -> isize;
}

pub(crate) struct PhysicalPixels(isize);

impl PhysicalPixels {
    pub(crate) fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(-4) }) // PER_MONITOR_AWARE_V2
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Monitor {
    handle: HMONITOR,
    bounds: RECT,
    primary: bool,
}

fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(handle, &mut info) } != 0 {
            unsafe { &mut *(data as *mut Vec<Monitor>) }.push(Monitor {
                handle,
                bounds: info.rcMonitor,
                primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            });
        }
        1
    }

    let mut list = Vec::<Monitor>::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(collect), &raw mut list as LPARAM);
    }
    list.sort_by_key(|m| !m.primary);
    list
}

pub(crate) struct Window {
    pub hwnd: HWND,
    pub pid: u32,
    pub source: Source,
}

unsafe extern "system" fn collect_window(hwnd: HWND, data: LPARAM) -> i32 {
    unsafe {
        let mut pid = 0;
        let mut rect = RECT::default();
        if IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
            || GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
            || GetClientRect(hwnd, &mut rect) == 0
            || rect.right < 2
            || rect.bottom < 2
        {
            return 1;
        }
        let mut title = [0u16; 1024];
        let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        if len > 0 {
            let title = String::from_utf16_lossy(&title[..len as usize]);
            if !title.trim().is_empty() {
                (&mut *(data as *mut Vec<Window>)).push(Window {
                    hwnd,
                    pid,
                    source: Source {
                        display_id: None,
                        label: title.trim().to_owned(),
                        width: rect.right as u32,
                        height: rect.bottom as u32,
                        filter: format!("hwnd={}", hwnd as usize),
                    },
                });
            }
        }
        1
    }
}

pub(crate) fn windows() -> Vec<Window> {
    let mut list = Vec::new();
    unsafe {
        EnumWindows(Some(collect_window), &raw mut list as LPARAM);
    }
    list
}

pub fn missing() -> Source {
    Source {
        display_id: None,
        label: "Choose a source".into(),
        width: 0,
        height: 0,
        filter: String::new(),
    }
}
fn display_id(handle: HMONITOR) -> Option<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut device = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetMonitorInfoW(handle, &mut info.monitorInfo) == 0 {
            return None;
        }
        // The interface path survives changes to monitor order, DPI and rotation.
        let path = if EnumDisplayDevicesW(
            info.szDevice.as_ptr(),
            0,
            &mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        ) != 0
            && device.DeviceID[0] != 0
        {
            &device.DeviceID[..]
        } else {
            &info.szDevice[..]
        };
        let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        Some(String::from_utf16_lossy(&path[..len]))
    }
}

pub fn displays() -> Vec<Source> {
    let _dpi = PhysicalPixels::enter();
    let mut list = Vec::new();
    for (index, monitor) in monitors().into_iter().enumerate() {
        let r = monitor.bounds;
        let width = (r.right - r.left) as u32;
        let height = (r.bottom - r.top) as u32;
        list.push(Source {
            display_id: display_id(monitor.handle),
            label: format!("Display {} · {width} × {height}", index + 1),
            width,
            height,
            filter: format!("hmonitor={}", monitor.handle as usize),
        });
    }
    list
}

pub fn saved_display(list: &[Source], saved: &str) -> Source {
    // Versions through 0.6.0 stored the label. Do not silently switch a
    // missing saved display to a different monitor or an unrelated window.
    list.iter()
        .find(|s| {
            s.display_id
                .as_ref()
                .is_some_and(|id| saved.is_empty() || id == saved || s.label == saved)
        })
        .cloned()
        .unwrap_or_else(missing)
}

#[cfg(test)]
#[test]
fn restore_display_after_reorder_or_rotation() {
    let display = |id: &str, label: &str, handle: usize| Source {
        display_id: Some(id.into()),
        label: label.into(),
        width: 1080,
        height: 1920,
        filter: format!("hmonitor={handle}"),
    };
    let displays = [
        display("Dell", "Display 1", 7),
        display("Acer", "Display 2", 5),
    ];
    assert_eq!(saved_display(&displays, "").display_handle(), Some(7));
    assert_eq!(
        saved_display(&displays, "Display 2").display_handle(),
        Some(5)
    );
    let reordered = [
        display("Acer", "Display 1", 9),
        display("Dell", "Display 2", 10),
    ];
    assert_eq!(saved_display(&reordered, "Acer").display_handle(), Some(9));
    assert!(saved_display(&reordered[1..], "Acer").filter.is_empty());
}

pub fn sources() -> Vec<Source> {
    let _dpi = PhysicalPixels::enter();
    let mut list = displays();
    list.extend(windows().into_iter().map(|window| window.source));
    list
}

fn selection(monitor: Monitor, start: POINT, end: POINT) -> RECT {
    let b = monitor.bounds;
    RECT {
        left: start.x.min(end.x).max(b.left),
        top: start.y.min(end.y).max(b.top),
        right: (start.x.max(end.x) + 1).min(b.right),
        bottom: (start.y.max(end.y) + 1).min(b.bottom),
    }
}

fn cropped(monitor: Monitor, area: RECT) -> Option<Source> {
    let b = monitor.bounds;
    let width = (area.right - area.left) as u32;
    let height = (area.bottom - area.top) as u32;
    if width < 2 || height < 2 {
        return None;
    }
    Some(Source {
        display_id: None,
        label: format!("Region · {width} × {height}"),
        width,
        height,
        filter: format!(
            "hmonitor={}:crop_left={}:crop_top={}:crop_right={}:crop_bottom={}",
            monitor.handle as usize,
            area.left - b.left,
            area.top - b.top,
            b.right - area.right,
            b.bottom - area.bottom,
        ),
    })
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                0
            }
            WM_CLOSE | WM_CANCELMODE | WM_CAPTURECHANGED => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Run on a dedicated thread. Escape or right-click cancels the selection.
pub fn region() -> Option<Source> {
    let _dpi = PhysicalPixels::enter();
    let displays = monitors();
    let first = displays.first()?.bounds;
    let desktop = displays.iter().fold(first, |r, m| RECT {
        left: r.left.min(m.bounds.left),
        top: r.top.min(m.bounds.top),
        right: r.right.max(m.bounds.right),
        bottom: r.bottom.max(m.bounds.bottom),
    });

    unsafe {
        let instance = GetModuleHandleW(null());
        let class = w!("StillRegionPicker");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("Select region"),
            WS_POPUP,
            desktop.left,
            desktop.top,
            desktop.right - desktop.left,
            desktop.bottom - desktop.top,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        let result = if SetLayeredWindowAttributes(hwnd, 0, 96, LWA_ALPHA) != 0 {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            InvalidateRect(hwnd, null(), 0);
            pick(hwnd, desktop, &displays)
        } else {
            None
        };
        DestroyWindow(hwnd);
        result
    }
}

unsafe fn pick(hwnd: HWND, desktop: RECT, displays: &[Monitor]) -> Option<Source> {
    let mut drag = None;
    let mut highlight = None;
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, hwnd, 0, 0) > 0 {
            match msg.message {
                WM_CLOSE | WM_RBUTTONDOWN => return None,
                WM_KEYDOWN if msg.wParam == VK_ESCAPE as usize => return None,
                WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
                    let p = POINT {
                        x: desktop.left + msg.lParam as i16 as i32,
                        y: desktop.top + (msg.lParam >> 16) as i16 as i32,
                    };
                    if msg.message == WM_LBUTTONDOWN {
                        let monitor = displays.iter().find(|m| PtInRect(&m.bounds, p) != 0)?;
                        drag = Some((*monitor, p));
                        SetCapture(hwnd);
                    }
                    if let Some((monitor, start)) = drag {
                        let mut area = selection(monitor, start, p);
                        if msg.message == WM_LBUTTONUP {
                            return cropped(monitor, area);
                        }
                        OffsetRect(&mut area, -desktop.left, -desktop.top);
                        highlight = Some(area);
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                WM_PAINT => {
                    let mut paint = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut paint);
                    FillRect(dc, &paint.rcPaint, GetStockObject(BLACK_BRUSH));
                    if let Some(area) = highlight {
                        FillRect(dc, &area, GetStockObject(WHITE_BRUSH));
                    }
                    EndPaint(hwnd, &paint);
                }
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
    }
    None
}
