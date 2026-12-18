<img src="assets/still.png" alt="" width="76" align="right">

# Still

Still is a local screen recorder for Windows. Record a display, window or region to MP4, or press a shortcut to save the last 15 or 30 seconds. Recordings stay on your computer. No account or network connection is required to record.

Built with Rust, GPUI Kit, Windows Graphics Capture and FFmpeg. [Install Still](#install-on-windows) · [Shortcuts](#shortcuts) · [Performance](#performance)

## Install on Windows

1. Download **[Still Setup for Windows x64](https://github.com/LokiDollar/Still/releases/latest/download/Still-Setup-x64.exe)** from the latest release.
2. Run the installer. It downloads and verifies FFmpeg, installs Still for your Windows account and adds a Start menu shortcut.
3. Open **Still** from the Start menu or launch it from the installer.

Setup needs an internet connection to download and verify FFmpeg. Recording works offline after installation. The installer is unsigned, so Windows may show a SmartScreen prompt. You can find the SHA-256 checksum on the [release page](https://github.com/LokiDollar/Still/releases/latest).

To uninstall, quit Still from the tray and remove it from **Settings → Apps → Installed apps**. Your recordings and preferences stay on your computer.

## Start recording

1. **Choose a source.** Click the display name to select a monitor, a window or a region. Drag across one monitor to select a region. Press Escape to cancel.
2. **Choose your audio.** Click System audio or Microphone to toggle the default Windows devices. The microphone starts off.
3. **Record a session.** Click Record or press **Alt + F9**. Press it again to stop and save. The pause button excludes the paused interval from the recording.
4. **Save a moment.** Enable Instant replay **before** the event. Check the buffered time next to Still. Press **Alt + F8** for the last 15 seconds or **Alt + F10** for the last 30. To use a different duration, click the time beside Instant replay and then use Save clip.
5. **Find your files.** Click the folder icon to open the Still folder inside your Windows Videos directory.

**Closing the window leaves capture running in the system tray.** Left-click the tray icon to reopen Still. Pausing a recording leaves replay active if you enabled it. To stop all capture, stop the recording and disable replay, or right-click the tray icon and choose Quit Still.

### Shortcuts

| Global shortcut | Action |
| --- | --- |
| Alt + F8 | Save the last 15 seconds |
| Alt + F9 | Start recording or stop and save |
| Alt + F10 | Save the last 30 seconds |
| Alt + F11 | Pause or resume the recording |

Another app may already use a shortcut. If registration fails, use the buttons in Still or free the shortcut and restart Still.

### Quality and manual settings

Stop recording and disable replay before changing capture settings. Choose a quality preset in Settings or click a value under the source. Choose **Manual**, enter a whole number and press Enter to save or Escape to cancel.

| Setting | Accepted values |
| --- | --- |
| Bitrate | 1–100 Mbps |
| Frame rate | 1–120 fps |
| Maximum video height | Even numbers from 2 to 4320 pixels, or Native |
| Replay length | 1–300 seconds |

The recorder preserves the source aspect ratio and avoids upscaling. Selecting a quality preset replaces the height, frame rate and bitrate together.

| Preset | Maximum height | Frame rate | Target bitrate | Estimated video per minute |
| --- | ---: | ---: | ---: | ---: |
| Eco | 720p | 30 fps | 5 Mbps | 37.5 MB |
| Balanced (default) | 1080p | 60 fps | 10 Mbps | 75 MB |
| High | 1440p | 60 fps | 20 Mbps | 150 MB |
| Ultra | Native | 60 fps | 50 Mbps | 375 MB |

These decimal MB estimates exclude audio and container overhead. Actual bitrate varies. Start with Eco for desktop tutorials or Balanced for motion. H.264 is the default. HEVC and AV1 require compatible encoders and playback software.

## Performance

**Still and FFmpeg together averaged 0.21% of total CPU capacity and 183 MiB of working set during one minute of 720p60 capture.** Replay ran for the full minute. Manual recording ran during the last part of the same test. The main trade-off is memory use while replay is enabled.

| Measured state | Sample window | Average CPU | Mean working set | Peak sampled working set |
| --- | ---: | ---: | ---: | ---: |
| Idle, recorder window open | 2–12 s | Below counter resolution | 67 MiB | 68 MiB |
| Replay, including buffer fill | 15–60 s | 0.27% | 179 MiB | 192 MiB |
| Replay with a full 30-second buffer | 47–60 s | 0.47% | 191 MiB | 192 MiB |
| Replay and manual recording together | 63–75 s | Under 0.1% | 192 MiB | 193 MiB |
| Entire active minute | 15–75 s | 0.21% | 183 MiB | 193 MiB |

The rows overlap. Windows reported very little CPU time during the short simultaneous recording interval. Use the full-minute average for comparison. The short sample does not establish that adding a recording reduces CPU use.

### What keeps CPU and storage use low

- **One encoder serves both modes.** Replay and manual recording consume the same compressed stream. Turning on recording while replay runs does not start a second video encoder. See the [capture session](src/engine.rs).
- **The GPU can handle the video pipeline.** The tested NVENC path passes Windows Graphics Capture frames to the hardware encoder without an explicit download to system memory. Automatic mode probes NVENC, AMD AMF and Intel Quick Sync. The Intel and software paths include a frame download. Software encoding can increase CPU use substantially.
- **Replay keeps compressed video in RAM.** The [rolling buffer](src/buffer.rs) retains complete MP4 fragments and evicts old ones. Replay alone does not continuously write a video file. At 10 Mbps, 30 seconds of video needs about 36 MiB before audio and overhead.
- **Saving avoids another encode.** The recorder shares references to buffered fragments, adjusts their timestamps and uses FFmpeg stream copy to finalize the MP4. This avoids another lossy compression pass.

The **128 MiB limit applies only to the rolling buffer**. It excludes the interface, FFmpeg, GPU memory and fragments still in use by saves. Still targets at least 30 seconds of history for the fixed shortcuts, even if Save clip is set to 15 seconds. At high bitrates the memory cap can shorten clips. At 50 Mbps the cap holds roughly 21 seconds of video. Clip boundaries follow keyframes and can differ slightly from the requested duration.

### How to interpret the measurements

One local run used Windows 11 build 26100, a Ryzen 7 7700X with 16 logical processors, an RTX 4060 and FFmpeg 9.1. A release-mode harness automated the recorder controls and redirected output to a test folder. It captured a moving FFplay test window at 1280 × 720, 60 fps, H.264 NVENC and 10 Mbps with audio off. The recorder window stayed open. The resulting 15.5-second recording decoded to 930 distinct frames.

[Raw one-second samples](docs/720p60.csv) include the recorder and its FFmpeg child. They exclude FFplay. Average CPU is the change in their combined CPU seconds divided by elapsed seconds and 16 logical processors, multiplied by 100. Working set is the sum of both processes at each sample and can count shared pages twice. Startup, finalization, GPU load, VRAM, gaming frame rates and live audio were outside the active measurement. Results on other hardware, resolutions and workloads will vary.

To compare on your PC, run the following command with FFplay on PATH. Select the StillPattern window in Still, use the settings above, enable replay and wait for the buffer to fill. Measure both Still and FFmpeg in Task Manager. Stop recording before closing the pattern window.

```powershell
ffplay -window_title StillPattern -noborder -f lavfi testsrc2=size=1280x720:rate=60
```

## Build on Windows

Use x64 Windows, [Rust stable with the MSVC toolchain](https://rustup.rs/), Visual Studio C++ Build Tools and the Windows SDK. The tested build used Rust 1.100.1, GPUI Kit 0.7.0 and GPUI 0.3.7.

1. Download and extract a [Windows FFmpeg build](https://www.gyan.dev/ffmpeg/builds/) with the gfxcapture filter. The tested version was 9.1 essentials.
2. In PowerShell, set the FFmpeg path below to your extracted directory.

```powershell
git clone https://github.com/LokiDollar/Still.git
Set-Location Still
$ffmpeg = 'C:\tools\ffmpeg-9.1-essentials_build'
$env:Path = "$ffmpeg\bin;$env:Path"
ffmpeg -hide_banner -h filter=gfxcapture
cargo build --release --locked
Copy-Item "$ffmpeg\bin\ffmpeg.exe" target\release
.\target\release\still.exe
```

### Installer build

Tagged GitHub releases build `Still-Setup-x64.exe` and `SHA256SUMS.txt` automatically. To build the installer locally, use stable Rust, Inno Setup 7, and cargo-about 0.9, then run `./Build-Installer.ps1 -Compiler "C:\path\to\ISCC.exe"`. The installer downloads the pinned, checksum-verified FFmpeg release during setup.

For a portable developer build, `./Package.ps1 -FFmpegDirectory $ffmpeg` creates `dist/Still-Windows-x64.zip`. The `Install.ps1` script can add a Start menu shortcut for that folder.

Preferences are in `%LOCALAPPDATA%\Still\settings.json`. The installed app and Start menu shortcut are removed from **Settings → Apps → Installed apps**. Recordings and preferences stay in their own folders.

### Tests

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
# Hardware tests require FFmpeg, FFplay and a compatible NVIDIA GPU.
cargo test --locked -- --include-ignored
```

Run `cargo run -- --break-ui` for the debug-only UI lab. It simulates empty, single, duplicate and large source lists without recording or saving preferences. Add `--zoom`, `--light` or `--worst` to change the initial view.

## Troubleshooting and limitations

- **No encoder available.** Try H.264 and Automatic. If hardware encoding is unavailable, select Software explicitly.
- **Missing or frozen video.** A minimized or protected window can stop delivering frames. Try a visible window or use borderless mode for a game. Region capture is limited to one display.
- **Interrupted recording.** Leave space for both the temporary file and the final MP4. Still attempts recovery on startup. The last incomplete fragment may be lost.
- **Compatibility.** This is an unsigned development build. Windows 10, AMD and Intel paths, long gaming sessions, device changes and crash recovery need broader testing. Make a short test recording before relying on it.

## License

Still source is available under the [MIT license](LICENSE). Inter is distributed under the [SIL Open Font License](assets/OFL.txt). The separate FFmpeg executable is not included in this repository. The tested Gyan essentials build uses GPL v3. Before redistributing a package, include the applicable notices and provide corresponding source as required by the licenses.
