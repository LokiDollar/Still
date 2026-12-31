use super::*;
use crate::{
    encoding::{Quality, RateControl},
    source,
};
use std::time::Duration;
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

// Exercise the actual monitor handles and DXGI indices on the test PC.
// Display one moving pattern at a time so a recording of the other screen fails.
#[test]
#[ignore = "requires interactive Windows, FFplay and NVENC"]
fn replay_on_connected_displays() -> Result<()> {
    let _dpi = source::PhysicalPixels::enter();
    let displays = source::displays();
    let required = std::env::var("STILL_TEST_DISPLAYS")
        .unwrap_or_else(|_| "1".into())
        .parse::<usize>()?;
    ensure!(
        displays.len() >= required,
        "Expected {required} active displays, found {}",
        displays.len()
    );
    for display in displays {
        let handle = display.display_handle().context("Missing monitor handle")?;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        ensure!(unsafe { GetMonitorInfoW(handle as HMONITOR, &mut info) } != 0);
        let bounds = info.rcMonitor;
        let title = format!("Still display test {}-{handle}", std::process::id());
        let pattern = format!(
            "testsrc2=size={}x{}:rate=60,scroll=horizontal=0.01,drawbox=y=0:h=ih/4:color=red:t=fill,drawbox=y=ih*3/4:h=ih/4:color=blue:t=fill",
            display.width, display.height
        );
        let mut player = Command::new("ffplay.exe")
            .args([
                "-loglevel",
                "error",
                "-noborder",
                "-x",
                &display.width.to_string(),
                "-y",
                &display.height.to_string(),
                "-window_title",
                &title,
                "-f",
                "lavfi",
                &pattern,
                "-t",
                "30",
            ])
            .spawn()?;
        let result = (|| -> Result<()> {
            let window = (0..50)
                .find_map(|_| {
                    thread::sleep(Duration::from_millis(100));
                    source::windows()
                        .into_iter()
                        .find(|window| window.pid == player.id() && window.source.label == title)
                })
                .context("FFplay did not open a window")?;
            unsafe {
                ensure!(
                    SetWindowPos(
                        window.hwnd,
                        HWND_TOP,
                        bounds.left,
                        bounds.top,
                        bounds.right - bounds.left,
                        bounds.bottom - bounds.top,
                        SWP_SHOWWINDOW
                    ) != 0
                );
                SetForegroundWindow(window.hwnd);
            }
            // FFplay can publish its window before SDL finishes sizing it.
            // Wait for the actual capture preconditions without stealing focus again.
            let game = (0..50)
                .find_map(|_| {
                    thread::sleep(Duration::from_millis(100));
                    game::games()
                        .into_iter()
                        .find(|s| s.label == title && game::still_foreground(s, handle))
                })
                .with_context(|| format!("Fixture must be focused and fill {}", display.label))?;
            for backend in [game::Backend::Auto, game::Backend::Display] {
                for src in [&game, &display] {
                    eprintln!("{} / {} / {backend:?}", display.label, src.label);
                    check_replay(src, backend, handle)?;
                    if backend == game::Backend::Auto && game::is_game(src) {
                        check_save_notification(window.hwnd, src)?;
                    }
                }
            }
            Ok(())
        })();
        let _ = player.kill();
        let _ = player.wait();
        result?;
    }
    Ok(())
}

fn check_save_notification(hwnd: windows_sys::Win32::Foundation::HWND, src: &Source) -> Result<()> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    let focused = || unsafe { GetForegroundWindow() == hwnd && IsIconic(hwnd) == 0 };
    ensure!(focused(), "Game lost focus before notification");
    let banner = crate::clip_banner::show(src).context("Missing clip banner")?;
    unsafe {
        let mut rect = RECT::default();
        ensure!(GetWindowRect(banner, &mut rect) != 0 && IsWindowVisible(banner) != 0);
        ensure!(
            MonitorFromWindow(banner, MONITOR_DEFAULTTONULL)
                == MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL)
        );
        let point = POINT {
            x: (rect.left + rect.right) / 2,
            y: (rect.top + rect.bottom) / 2,
        };
        ensure!(
            WindowFromPoint(point) == hwnd,
            "Banner intercepted game input"
        );
        let styles = GetWindowLongW(banner, GWL_EXSTYLE) as u32;
        let required = WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        ensure!(styles & required == required);
    }
    let start = Instant::now();
    let mut refreshed = false;
    while start.elapsed() < Duration::from_secs(4) {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, banner, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
                if IsWindow(banner) == 0 {
                    break;
                }
            }
        }
        ensure!(focused(), "Notification interrupted fullscreen playback");
        if !refreshed && start.elapsed() >= Duration::from_millis(800) {
            unsafe {
                let mut above = GetWindow(hwnd, GW_HWNDPREV);
                while !above.is_null() && above != banner {
                    above = GetWindow(above, GW_HWNDPREV);
                }
                ensure!(above == banner, "Banner was behind the fullscreen game");
                let mut rect = RECT::default();
                GetClientRect(banner, &mut rect);
                let dc = GetDC(banner);
                let mut text_pixels = 0;
                for y in 0..rect.bottom {
                    for x in rect.right / 3..rect.right {
                        if GetPixel(dc, x, y) == 0xffffff {
                            text_pixels += 1;
                        }
                    }
                }
                ReleaseDC(banner, dc);
                ensure!(text_pixels > 10, "Missing clip confirmation text");
            }
            ensure!(crate::clip_banner::show(src) == Some(banner));
            refreshed = true;
        }
        if unsafe { IsWindow(banner) } == 0 {
            ensure!(
                refreshed && start.elapsed() >= Duration::from_millis(2750),
                "Banner disappeared early"
            );
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
    anyhow::bail!("Banner did not dismiss")
}

fn check_replay(src: &Source, backend: game::Backend, handle: usize) -> Result<()> {
    let config = Config {
        height: 0,
        encoder: 1,
        system: false,
        cursor: false,
        quality: Quality {
            rate: RateControl::Cqp,
            qp: 16,
            nv_preset: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut session = Session::start(
        config,
        src.clone(),
        true,
        backend,
        &async_channel::unbounded().0,
    )?;
    if backend == game::Backend::Display {
        ensure!(session.duplication.as_ref().map(dxgi::Duplication::monitor) == Some(handle));
    }
    while session.ring.duration() < 2.0 {
        let blob = session.rx.recv_timeout(Duration::from_secs(5))??;
        session.chunk(blob)?;
    }
    let mut replay = session.init.as_ref().unwrap().as_ref().clone();
    let mut timeline = buffer::Timeline::default();
    timeline.write_snapshot(&mut replay, session.ring.snapshot(1))?;
    drop(session);
    ensure!(timeline.seconds() >= 1.);
    // Decode the replay in memory. Check both the aspect and the colored
    // bands, so a sideways, inverted or unrelated desktop cannot pass.
    let mut decoder = ff()
        .args([
            "-loglevel",
            "info",
            "-xerror",
            "-i",
            "pipe:0",
            "-vf",
            "scale=256:144,freezedetect=n=-48dB:d=0.2,scale=8:8",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = decoder.stdin.take().unwrap();
    let writer = thread::spawn(move || input.write_all(&replay));
    let decoded = decoder.wait_with_output()?;
    writer.join().unwrap()?;
    ensure!(
        decoded.status.success(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    let dimensions = format!("{}x{}", src.width & !1, src.height & !1);
    let log = String::from_utf8_lossy(&decoded.stderr);
    ensure!(!log.contains("freeze_start"), "Replay stalled. {log}");
    ensure!(
        log.lines()
            .any(|line| line.contains("Video:") && line.contains(&dimensions)),
        "Expected {dimensions} in the replay. {log}"
    );
    let (frames, remainder) = decoded.stdout.as_chunks::<{ 8 * 8 * 3 }>();
    ensure!(remainder.is_empty() && frames.len() > 1);
    for frame in frames {
        let bottom = 7 * 8 * 3;
        ensure!(
            frame[0] > 160 && frame[2] < 80 && frame[bottom] < 80 && frame[bottom + 2] > 160,
            "Incorrect monitor or orientation"
        );
    }
    Ok(())
}
