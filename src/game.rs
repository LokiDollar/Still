//! Game capture uses only public Windows capture APIs. Desktop duplication
//! captures everything on the output, including overlays and later focus changes.
use crate::source::{self, PhysicalPixels, Source};
use anyhow::{Context, Result, ensure};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(hwnd: HWND, attr: u32, value: *mut u32, size: u32) -> i32;
}

pub struct Target {
    pub monitor: usize,
    pub client: (u32, u32),
    fullscreen: bool,
    hz: Option<u32>,
}

impl Target {
    pub fn rate(&self, requested: u32) -> u32 {
        self.hz.map_or(requested, |hz| requested.min(hz))
    }

    fn display_eligible(&self, foreground: bool) -> bool {
        self.fullscreen && foreground
    }

    fn sample_rate(&self, fps: u32) -> u32 {
        // A capture cap equal to the output rate can skip a whole slot when
        // Windows delivers a frame late. Sample up to twice as often, then
        // select frames on the output clock before they reach the encoder.
        self.rate(fps.saturating_mul(2))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backend {
    Auto,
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
        let fullscreen = origin.x == bounds.left
            && origin.y == bounds.top
            && client.right == width
            && client.bottom == height
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_LAYERED | WS_EX_TRANSPARENT) == 0;
        Ok(Target {
            fullscreen,
            hz,
            monitor: monitor as usize,
            client: (client.right as u32, client.bottom as u32),
        })
    }
}

pub fn games() -> Vec<Source> {
    let _dpi = PhysicalPixels::enter();
    source::windows()
        .into_iter()
        // Still can record its own UI as a window, but it is not a game.
        .filter(|window| window.pid != std::process::id())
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

pub fn can_duplicate(s: &Source) -> bool {
    focused(s) && target(s, Backend::Auto).is_ok_and(|t| t.fullscreen)
}

pub fn still_foreground(s: &Source, monitor: usize) -> bool {
    let _dpi = PhysicalPixels::enter();
    let Ok((hwnd, pid)) = identity(s) else {
        return false;
    };
    unsafe {
        GetForegroundWindow() == hwnd
            && inspect(hwnd, pid).is_ok_and(|t| t.fullscreen && t.monitor == monitor)
    }
}

pub fn target(s: &Source, backend: Backend) -> Result<Target> {
    let _dpi = PhysicalPixels::enter();
    let (hwnd, pid) = identity(s)?;
    let mut target = inspect(hwnd, pid)?;
    if backend == Backend::Display {
        // A click on Still gives focus to Still. Only return focus when we
        // own it, and only for the fullscreen fallback requested by the user.
        unsafe {
            let mut foreground_pid = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut foreground_pid);
            if target.fullscreen && foreground_pid == std::process::id() {
                SetForegroundWindow(hwnd);
                target = inspect(hwnd, pid)?;
            }
            ensure!(
                target.display_eligible(GetForegroundWindow() == hwnd),
                "For display capture, focus the fullscreen game and use the replay or recording shortcut."
            );
        }
    }
    Ok(target)
}

pub fn graph(
    s: &Source,
    target: &Target,
    w: u32,
    h: u32,
    fps: u32,
    cursor: bool,
) -> Result<String> {
    let (hwnd, _) = identity(s)?;
    let sample_rate = target.sample_rate(fps);
    Ok(format!(
        "gfxcapture=hwnd={}:capture_cursor={}:width={w}:height={h}:resize_mode=scale_aspect:max_framerate={sample_rate}:output_fmt=bgra,fps={fps}",
        hwnd as usize, cursor as u8
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_requires_foreground_and_full_coverage() {
        let mut target = Target {
            fullscreen: true,
            hz: Some(60),
            monitor: 2,
            client: (1920, 1080),
        };
        assert!(target.display_eligible(true));
        assert!(!target.display_eligible(false));
        target.fullscreen = false;
        assert!(!target.display_eligible(true));
    }

    #[test]
    fn respects_known_refresh_rate() {
        let mut target = Target {
            fullscreen: false,
            hz: Some(60),
            monitor: 2,
            client: (1920, 1080),
        };
        assert_eq!(target.rate(120), 60);
        assert_eq!(target.rate(30), 30);
        target.hz = None;
        assert_eq!(target.rate(120), 120);
    }

    #[test]
    fn game_sampling_headroom_respects_display_refresh() {
        let mut target = Target {
            fullscreen: false,
            hz: Some(319),
            monitor: 2,
            client: (1920, 1080),
        };
        assert_eq!(target.sample_rate(60), 120);
        target.hz = Some(75);
        assert_eq!(target.sample_rate(60), 75);
        assert_eq!(target.sample_rate(target.rate(120)), 75);
    }
}
