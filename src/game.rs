//! Game capture uses only public Windows capture APIs. Desktop duplication
//! captures everything on the output, including overlays and later focus changes.
use crate::source::{self, PhysicalPixels, Source};
use anyhow::{Context, Result, ensure};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(hwnd: HWND, attr: u32, value: *mut u32, size: u32) -> i32;
}

struct Target {
    fullscreen: bool,
    hz: Option<u32>,
    size: (u32, u32),
}

impl Target {
    fn rate(&self, requested: u32) -> u32 {
        self.hz.map_or(requested, |hz| requested.min(hz))
    }

    fn use_display(&self, foreground: bool, backend: Backend) -> Result<bool> {
        let eligible = self.fullscreen && foreground;
        if backend == Backend::Display {
            ensure!(
                eligible,
                "Bring the game fullscreen on the primary display to use desktop duplication."
            );
        }
        Ok(eligible && backend != Backend::Window)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Backend {
    Auto,
    Window,
    Display,
}

fn identity(source: &Source) -> Result<(HWND, u32)> {
    let (handle, pid) = source
        .filter
        .strip_prefix("game:")
        .and_then(|s| s.split_once(':'))
        .context("Select a game again.")?;
    Ok((handle.parse::<usize>()? as HWND, pid.parse()?))
}

fn inspect(hwnd: HWND, pid: u32) -> Result<Target> {
    unsafe {
        let mut owner = 0;
        ensure!(
            !hwnd.is_null()
                && GetWindowThreadProcessId(hwnd, &mut owner) != 0
                && owner == pid
                && hwnd != GetShellWindow(),
            "Choose a running game again."
        );
        let mut cloaked = 0;
        const DWMWA_CLOAKED: u32 = 14;
        ensure!(
            IsWindowVisible(hwnd) != 0
                && IsIconic(hwnd) == 0
                && DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked, 4) >= 0
                && cloaked == 0,
            "Restore the game on this desktop before recording."
        );
        let mut affinity = 0;
        ensure!(
            GetWindowDisplayAffinity(hwnd, &mut affinity) == 0 || affinity == WDA_NONE,
            "This game blocks screen capture."
        );
        let mut client = RECT::default();
        let mut origin = POINT::default();
        ensure!(
            GetClientRect(hwnd, &mut client) != 0
                && client.right >= 2
                && client.bottom >= 2
                && ClientToScreen(hwnd, &mut origin) != 0,
            "The game has no usable capture area."
        );
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        ensure!(
            !monitor.is_null() && GetMonitorInfoW(monitor, &mut info.monitorInfo) != 0,
            "Move the game onto a connected display."
        );
        let bounds = info.monitorInfo.rcMonitor;
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        ensure!(
            origin.x < bounds.right
                && origin.y < bounds.bottom
                && origin.x.saturating_add(client.right) > bounds.left
                && origin.y.saturating_add(client.bottom) > bounds.top,
            "Move the game onto a connected display."
        );

        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let known =
            EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0;
        let hz = (known && mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency);
        // DXGI output zero on the default adapter is the primary display.
        // EnumDisplayMonitors order is not a DXGI output index.
        let fullscreen = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0
            && origin.x == bounds.left
            && origin.y == bounds.top
            && client.right == width
            && client.bottom == height
            && known
            && mode.dmPelsWidth == width as u32
            && mode.dmPelsHeight == height as u32
            && mode.Anonymous1.Anonymous2.dmDisplayOrientation == DMDO_DEFAULT
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_LAYERED | WS_EX_TRANSPARENT) == 0;
        Ok(Target {
            fullscreen,
            hz,
            size: (width as u32, height as u32),
        })
    }
}

pub fn games() -> Vec<Source> {
    let _dpi = PhysicalPixels::enter();
    source::windows()
        .into_iter()
        .filter_map(|window| {
            let source::Window {
                hwnd,
                pid,
                mut source,
            } = window;
            inspect(hwnd, pid).ok()?;
            source.filter = format!("game:{}:{pid}", hwnd as usize);
            Some(source)
        })
        .collect()
}

pub fn is_game(s: &Source) -> bool {
    s.filter.starts_with("game:")
}

pub fn focused(s: &Source) -> bool {
    identity(s).is_ok_and(|(hwnd, _)| unsafe { GetForegroundWindow() == hwnd })
}

pub fn still_foreground(s: &Source) -> bool {
    let _dpi = PhysicalPixels::enter();
    let Ok((hwnd, pid)) = identity(s) else {
        return false;
    };
    unsafe { GetForegroundWindow() == hwnd && inspect(hwnd, pid).is_ok_and(|t| t.fullscreen) }
}

pub fn graph(
    s: &Source,
    w: u32,
    h: u32,
    fps: u32,
    cursor: bool,
    encoder: &str,
    backend: Backend,
) -> Result<String> {
    ensure!(
        w >= 2 && h >= 2 && w.is_multiple_of(2) && h.is_multiple_of(2) && fps > 0,
        "Invalid game recording dimensions or frame rate."
    );
    let _dpi = PhysicalPixels::enter();
    let (hwnd, pid) = identity(s)?;
    let target = inspect(hwnd, pid)?;
    let foreground = unsafe { GetForegroundWindow() } == hwnd;
    // Windows Graphics Capture can scale in its own D3D pipeline. Prefer
    // that path for downscaling instead of starting a second scaling filter
    // that some duplication surfaces do not support.
    let display = target.use_display(foreground, backend)?
        && (backend == Backend::Display || target.size == (w, h));
    Ok(chain(
        hwnd as usize,
        display,
        (w, h),
        target.size,
        target.rate(fps),
        cursor,
        encoder,
    ))
}

fn chain(
    hwnd: usize,
    display: bool,
    (w, h): (u32, u32),
    native: (u32, u32),
    fps: u32,
    cursor: bool,
    encoder: &str,
) -> String {
    let mouse = cursor as u8;
    let mut graph = if display {
        format!("ddagrab=output_idx=0:draw_mouse={mouse}:framerate={fps}:output_fmt=bgra")
    } else {
        format!(
            "gfxcapture=hwnd={hwnd}:capture_cursor={mouse}:width={w}:height={h}:resize_mode=scale_aspect:max_framerate={fps}:output_fmt=bgra"
        )
    };
    if encoder.ends_with("_nvenc") || encoder.ends_with("_amf") {
        if display && native != (w, h) {
            graph.push_str(&format!(",scale_d3d11=width={w}:height={h}:format=nv12"));
        }
    } else {
        graph.push_str(",hwdownload,format=bgra");
        if display && native != (w, h) {
            graph.push_str(&format!(",scale={w}:{h}"));
        }
        graph.push_str(if encoder.ends_with("_qsv") {
            ",format=nv12"
        } else {
            ",format=yuv420p"
        });
    }
    graph
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_requires_foreground_and_full_coverage() {
        let mut target = Target {
            fullscreen: true,
            hz: Some(60),
            size: (1920, 1080),
        };
        assert!(target.use_display(true, Backend::Auto).unwrap());
        assert!(!target.use_display(true, Backend::Window).unwrap());
        assert!(!target.use_display(false, Backend::Auto).unwrap());
        assert!(target.use_display(true, Backend::Display).unwrap());
        assert!(target.use_display(false, Backend::Display).is_err());
        target.fullscreen = false;
        assert!(target.use_display(true, Backend::Display).is_err());
        assert!(!target.use_display(true, Backend::Auto).unwrap());
    }

    #[test]
    fn respects_known_refresh_rate() {
        let mut target = Target {
            fullscreen: false,
            hz: Some(60),
            size: (1920, 1080),
        };
        assert_eq!(target.rate(120), 60);
        assert_eq!(target.rate(30), 30);
        target.hz = None;
        assert_eq!(target.rate(120), 120);
    }

    #[test]
    fn window_is_bound_to_handle() {
        let g = chain(123, false, (1280, 720), (1920, 1080), 60, false, "h264_qsv");
        assert!(g.starts_with("gfxcapture=hwnd=123:capture_cursor=0:width=1280:height=720"));
        assert!(g.ends_with(",hwdownload,format=bgra,format=nv12"));
        assert!(!g.contains("monitor"));
    }

    #[test]
    fn duplication_scales_after_capture() {
        let native = chain(
            123,
            true,
            (1920, 1080),
            (1920, 1080),
            60,
            true,
            "h264_nvenc",
        );
        assert!(!native.contains("scale") && !native.contains("hwdownload"));
        let g = chain(123, true, (1280, 720), (1920, 1080), 30, true, "h264_nvenc");
        assert!(g.starts_with("ddagrab=output_idx=0:draw_mouse=1:framerate=30"));
        assert!(g.ends_with(",scale_d3d11=width=1280:height=720:format=nv12"));
        let g = chain(123, true, (1280, 720), (1920, 1080), 30, true, "libx264");
        assert!(g.ends_with(",hwdownload,format=bgra,scale=1280:720,format=yuv420p"));
    }
}
