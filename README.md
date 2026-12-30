<img src="assets/still.png" alt="" width="76" align="right">

# Still

Still is a local screen recorder for Windows. Record a game, display, window or region to MP4. Set a replay length from 1 to 300 seconds. Recordings stay on your computer. No account or network connection is required to record.

Built with Rust, GPUI Kit, Windows Graphics Capture and FFmpeg. [Install Still](#install-on-windows) · [Shortcuts](#shortcuts) · [Performance](#performance)

[![Watch the one-minute Still showcase. See Game Capture, instant replay, the audio mixer and keyboard shortcuts.](assets/showcase.jpg)](https://lokidollar.github.io/Still/)

## Install on Windows

1. Download **[Still Setup for Windows x64](https://github.com/LokiDollar/Still/releases/latest/download/Still-Setup-x64.exe)** from the latest release.
2. Quit Still from the system tray if it is open. Run the installer, choose whether to create a desktop shortcut or start Still at sign-in, then click **Install**.
3. Click **Open Still** or select **Still** from the Start menu.

Setup bundles FFmpeg. Installation and recording work offline after you download the installer. The installer is unsigned, so Windows may show a SmartScreen prompt. A failed install displays a message and a Close button. Quit Still from the system tray and check your free disk space before retrying. Find the SHA-256 checksum on the [release page](https://github.com/LokiDollar/Still/releases/latest).

To uninstall, quit Still from the tray and remove it from **Settings → Apps → Installed apps**. Your recordings and preferences stay on your computer.

## Updates

Starting with v0.3.0, installed copies check [GitHub Releases](https://github.com/LokiDollar/Still/releases/latest) in the background at startup. Open **Settings** to see the installed version and **Check for updates** at the bottom. The button starts the same check and installs a newer stable release automatically.

Still downloads the Windows installer for that exact version over HTTPS and checks its SHA-256 hash against the release checksum before running it. Still waits for recording, Instant replay and pending saves to finish before it restarts. If you leave replay on, turn it off when you are ready to update. The installer preserves preferences, recordings, shortcuts and tray mode.

Recording works offline. If a check fails, reconnect and try the button again. Portable and development copies report new releases without changing your installation. If you use an older version without the updater, install v0.3.0 or later once to enable automatic updates.

## Start recording

1. **Choose a source.** Click the illustrated source panel to select a game, monitor, window or region. Drag across one monitor to select a region. Press Escape to cancel.
2. **Choose your audio.** Turn on **System audio** for game and app sound. Enable **Microphone** to add your voice. It starts off.
3. **Record a session.** Click Record or press **Alt + F10**. Press it again to stop and save. The pause button excludes the paused interval from the recording.
4. **Save a moment.** Enable Instant replay **before** the event. Check the buffered time next to Still. Click the time beside Instant replay to select a preset or enter a duration. Press **Alt + F8** or click **Save clip**. Both use the current duration. You can change it during capture. Longer durations need time to fill.
5. **Find your files.** Click the folder icon to open the Still folder inside your Windows Videos directory.

To record Still for a support request, select **Capture source ? Window ? Still**. Screenshots and display recordings also include the Still window and any visible notifications.

**Closing the window leaves capture running in the system tray.** Left-click the tray icon to reopen Still. Pausing a recording leaves replay active if you enabled it. To stop all capture, stop the recording and disable replay, or right-click the tray icon and choose Quit Still.

### Shortcuts

| Global shortcut | Action |
| --- | --- |
| Alt + F8 | Save a clip with the current replay length |
| Alt + F10 | Start a recording or stop and save |
| Unassigned | Pause or resume |
| Unassigned | Enable or disable replay |

Open **Settings → Keyboard shortcuts**. Select an action and press a key combination. Use Backspace to clear it or Escape to cancel. If Windows or another action uses that shortcut, choose a different combination. **Restore defaults** resets all four actions. Changes apply immediately, including during capture.

### Game capture

Select **Capture source → Game** and choose the game by its window title. To capture a fullscreen game, switch back to the game and press the record shortcut.

Game Capture starts with Windows Graphics Capture and follows the selected game window in windowed or fullscreen mode. Still checks the game’s size and display when you start recording or replay. It can sample the game more frequently than the output frame rate to smooth frame pacing. The encoder receives only the selected output rate, capped at the display refresh rate when known.

If Windows Graphics Capture fails at startup, Still can use DXGI Desktop Duplication on the display that contains the fullscreen game. This fallback includes overlays. It stops if the game loses focus, leaves fullscreen or moves to another display. **Entire display** capture can also use this fallback on the selected monitor. Protected content and some exclusive fullscreen games can block capture. Try borderless mode. Still does not inject code into games.

### Audio mixer

1. Enable **System audio** on the home screen. Enable **Microphone** if you want voice input.
2. Open **Settings → Audio mixer**. Use **System audio** for one combined level. Turn on **Adjust each app** for individual controls on Windows build 20348 or later.
3. Play audio in each app. Adjust its slider or select **Mute**. The original level is 100%. For a quiet game, try 200%. Still supports up to 400% and limits the mix to prevent clipping. Changes apply during capture and leave Windows volume unchanged.
4. Enable **Save separate tracks** before capture. Most players play the first track, the mix. Use a video editor to select individual tracks.

On Windows build 20348 or later, system capture includes sound from other playback devices such as a gaming headset. Older systems and the fallback use the default playback device. If a game does not appear in the mixer, turn off **Adjust each app** before capture to include all playback. This also includes apps muted in the per-app mixer.

With per-app audio off, separate tracks can contain the system sound and microphone. With it on, Still groups sessions from the same application and captures their process trees. Start audio before capture to reserve a named track. Still can assign up to three additional tracks to apps that start later. Extra apps share **Other apps**. The maximum is 29 app tracks, or 28 with a microphone. Process loopback can omit protected audio and system sounds without an accessible app session.

### Quality and manual settings

Still uses a fixed landscape window for recording and a portrait window for Settings. The windows adjust to the available screen space. Use the mouse wheel or touchpad to scroll through Settings.

Stop recording and disable replay before you change video settings or audio sources. Open **Settings → Quality** to choose the encoder, codec, rate control and encoder preset. These settings apply to recordings and replays. Changing the encoder preset keeps your resolution and frame rate. **Restore quality defaults** returns to automatic hardware selection, H.264, Fast, VBR at 10 Mbps and a 0.5-second keyframe interval.

**Output resolution** sets the maximum height of the saved video. Still preserves the source proportions and never upscales. For example, a 2560 × 1440 game records at 1920 × 1080 with **Up to 1080p**. A 1280 × 720 window stays at 1280 × 720. Select **Native** to keep the source size. Still rounds video dimensions down to even numbers.

The home screen has shortcuts for output resolution, frame rate and bitrate or quality level. Select a value or click the field and enter a whole number. Press Enter to save or Escape to cancel.

| Setting | Accepted values |
| --- | --- |
| Target and peak bitrate | 1–100 Mbps |
| CQP or CRF level | 1–51 |
| Frame rate | 1–120 fps |
| Maximum video height | Even numbers from 2 to 4320 pixels, or Native |
| Replay length | 1–300 seconds |

#### Choose a rate control mode

- **VBR** varies the bitrate with the scene. Set a target and a higher peak to give fast motion more room. Enter the target as the peak to make them change together. Intel Quick Sync chooses its own peak when both values match.
- **CBR** aims for a constant bitrate. Use this mode for more predictable file sizes. The actual rate can still vary.
- **CQP** sets the quantization level. Software AV1 uses **CRF** instead. Lower values retain more detail and can produce much larger files. These modes have no bitrate cap. The same number can give different results across codecs.

#### Choose an encoder preset

Automatic, AMD, Intel and software encoding offer **Fast**, **Balanced** and **Quality**. Choose **NVIDIA** for NVENC presets **P1** (fastest) through **P7** (most work). **Low latency** disables B-frames and lookahead. **High quality** enables the B-frame control. VBR and CBR also offer multipass and adaptive quantization, plus lookahead with High quality tuning. Extra passes and lookahead use more GPU resources.

For a first 1080p60 gameplay test on NVIDIA, try **H.264**, **CQP 20**, **P5**, **High quality**, **2 B-frames** and **1 s** between keyframes. Check motion and file size on your own system. If the game or recording stutters, try **P3** and **Low latency**. HEVC and AV1 require a compatible encoder and player.

Short keyframe intervals make replay cuts more precise. Longer intervals can improve compression. Still waits for a complete fragment when you save, pause or stop. A 2-second interval can add about 2 seconds of delay. At high bitrates, the default 128 MiB buffer can shorten clips. To keep more footage, stop replay and recording, then enable **Settings → Replay length → Use disk cache**.

| Bitrate in Still | Target video rate |
| ---: | ---: |
| 5 Mbps | 625 KB/s |
| 10 Mbps | 1,250 KB/s |
| 20 Mbps | 2,500 KB/s |
| 50 Mbps | 6,250 KB/s |

One KB is 1,000 bytes. Multiply Mbps by 125 to get KB/s. These targets exclude audio and MP4 overhead.

## Performance

Video rates use KB/s. The tables show CPU use as a percentage and memory in MiB. The tests did not measure disk throughput.

### Earlier fullscreen benchmark with audio

The v0.3.0 capture pipeline recorded a moving, fullscreen FFplay pattern and a quiet test tone in the tray. The test used 1080p60, DXGI Desktop Duplication, an RTX 4060, H.264 NVENC, a target video rate of 12,500 KB/s, separate app tracks and a muted microphone. The replay length started at 10 seconds and changed to 6 seconds during recording.

| Activity | Elapsed time | Average CPU | Mean working set | Peak sampled working set |
| --- | ---: | ---: | ---: | ---: |
| Replay filling | 3.87–13.48 s | 0.33% | 189 MiB | 224 MiB |
| Recording with a full replay buffer | 15.40–22.13 s | 0.32% | 232 MiB | 237 MiB |
| Combined capture interval | 3.87–29.81 s | 0.32% | 210 MiB | 237 MiB |

[Samples](docs/1080p60-game.csv) cover Still and its capture process. CPU is their change in processor time divided by wall time and 16 logical processors. The combined interval includes the two shorter intervals. These figures exclude FFplay, GPU memory and short-lived file finalization processes.

The two clips contained 600 and 360 frames. The recording contained 930 frames. FFmpeg detected no freezes of 100 ms or longer using `scale=256:144,freezedetect=n=-48dB:d=0.1`. The mix and app track had the same mean level. A synthetic scene does not establish performance under a game's GPU load.

### Earlier desktop benchmark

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
- **The GPU can handle the video pipeline.** The native NVENC paths pass D3D frames to the hardware encoder without an explicit download to system memory. Low-latency encoding disables lookahead and B-frames. Automatic mode probes NVENC, AMD AMF and Intel Quick Sync. The Intel and software paths include a frame download. Software encoding can increase CPU use substantially.
- **Replay keeps compressed video in RAM by default.** The [rolling buffer](src/buffer.rs) retains complete MP4 fragments and evicts old ones. With disk caching off, replay writes no temporary video files. At 1,250 KB/s, 30 seconds of video needs about 36 MiB before audio and overhead.
- **Saving avoids another encode.** The recorder shares references to buffered fragments, adjusts their timestamps and uses FFmpeg stream copy to finalize the MP4. This avoids another lossy compression pass.

**Optional disk cache** raises the rolling buffer limit to 512 MiB across RAM and disk. When more than 64 MiB is in memory, a background worker moves older fragments into the Windows temporary directory. Windows deletes the files when replay and all saves release them. At a sustained 100 Mbps, the buffer can hold about 42 seconds of video and write about 45 GB per hour. Slow storage can increase RAM usage. If a write fails or would leave less than 1 GiB free, new fragments stay in RAM for the rest of that replay session, within the 512 MiB limit.

The **default 128 MiB limit applies only to the rolling buffer**. It excludes the interface, FFmpeg, GPU memory and fragments still in use by saves. Still retains the selected duration plus the fragment that crosses the start time. At 1,250 KB/s, a 5-second replay needs about 6 MiB of video. At high bitrates the memory cap can shorten clips. At an actual video bitrate of 6,250 KB/s the cap holds roughly 21 seconds of video. At 12,500 KB/s it holds roughly 10 seconds before audio and container overhead. Clip boundaries follow keyframes and can differ slightly from the requested duration.

### How to interpret the measurements

The original benchmark predates per-app audio and game capture. One local run used Windows 11 build 26100, a Ryzen 7 7700X with 16 logical processors, an RTX 4060 and FFmpeg 9.1. A release-mode harness automated the recorder controls and redirected output to a test folder. It captured a moving FFplay test window at 1280 × 720, 60 fps, H.264 NVENC and 1,250 KB/s with audio off. The recorder window stayed open. The resulting 15.5-second recording decoded to 930 distinct frames.

[Raw one-second samples](docs/720p60.csv) include the recorder and its FFmpeg child. They exclude FFplay. Average CPU is the change in their combined CPU seconds divided by elapsed seconds and 16 logical processors, multiplied by 100. Working set is the sum of both processes at each sample and can count shared pages twice. Startup, finalization, GPU load, VRAM, gaming frame rates and live audio were outside the active measurement. Results on other hardware, resolutions and workloads will vary.

To compare on your PC, run the following command with FFplay on PATH. Select the StillPattern window in Still, use the settings above, enable replay and wait for the buffer to fill. Measure both Still and FFmpeg in Task Manager. Stop recording before closing the pattern window.

```powershell
ffplay -window_title StillPattern -noborder -f lavfi testsrc2=size=1280x720:rate=60
```

## Build on Windows

Use x64 Windows, [rustup](https://rustup.rs/) with the MSVC host, Visual Studio C++ Build Tools and the Windows SDK. Still uses [Forge v0.2.3](https://github.com/0xtlt/forge/tree/v0.2.3#windows) with Rust 1.100.1. Forge support for Windows x64 is experimental.

The first build downloads Forge into `.tools`, checks its SHA-256 hash and enables the Windows backend for this shell. Release builds fail if Forge cannot compile the target code. Cargo still manages dependencies. MSVC builds the installer plug-in.

1. Download and extract a [Windows FFmpeg build](https://www.gyan.dev/ffmpeg/builds/) with the gfxcapture filter. The tested version was 9.1 essentials.
2. In PowerShell, set the FFmpeg path below to your extracted directory.

```powershell
git clone https://github.com/LokiDollar/Still.git
Set-Location Still
$ffmpeg = 'C:\tools\ffmpeg-9.1-essentials_build'
$env:Path = "$ffmpeg\bin;$env:Path"
ffmpeg -hide_banner -h filter=gfxcapture
rustup show active-toolchain
.\Build-Still.ps1
$release = 'target\x86_64-pc-windows-msvc\release'
Copy-Item "$ffmpeg\bin\ffmpeg.exe" $release
& "$release\still.exe"
```

### Installer build

To publish an update, bump the version in `Cargo.toml`, refresh `Cargo.lock` and push a matching stable tag such as `v0.5.0`. A push to `main` alone does not distribute an update. The tag workflow checks the version and builds `Still-Setup-x64.exe` and `SHA256SUMS.txt` automatically. To build locally, install the x86 and x64 MSVC build tools and cargo-about 0.9.3. Run `./Build-Installer.ps1` in PowerShell. The script verifies the SHA-256 hashes of NSIS 3.11 and FFmpeg 9.1, builds the installer interface and bundles FFmpeg. To use cached tools, pass `-Compiler` with the path to `makensis.exe` in the full NSIS distribution and `-FFmpegArchive` with the path to the Gyan essentials ZIP.

For a portable developer build, `./Package.ps1 -FFmpegDirectory $ffmpeg` creates `dist/Still-Windows-x64.zip`. The `Install.ps1` script can add a Start menu shortcut for that folder.

Preferences are in `%LOCALAPPDATA%\Still\settings.json`. The installed app and Start menu shortcut are removed from **Settings → Apps → Installed apps**. Recordings and preferences stay in their own folders.

### Tests

```powershell
. .\Use-Forge.ps1
forge doctor
forge fmt --check
forge clippy --locked --all-targets -- -D warnings
forge test --locked --release --no-llvm-fallback --target x86_64-pc-windows-msvc
# Hardware tests require FFmpeg, FFplay and a compatible NVIDIA GPU.
# The release test downloads and verifies the public installer without running it.
forge test --locked --release --no-llvm-fallback --target x86_64-pc-windows-msvc -- --include-ignored --test-threads=1
```

Run `forge run -- --break-ui` for the debug-only UI lab. It simulates empty, single, duplicate and large source lists without recording or saving preferences. Add `--zoom`, `--light` or `--worst` to change the initial view.

## Troubleshooting and limitations

- **No encoder available.** Try H.264 and Automatic. If hardware encoding is unavailable, select Software explicitly.
- **Missing or frozen video.** A minimized or protected window can stop delivering frames. Try a visible window or use borderless mode for a game. If playback stutters, try another player with hardware decoding. A file can decode correctly and still contain repeated frames from capture. If the game or encoder is overloaded, try a lower frame rate or resolution. Region capture is limited to one display.
- **Interrupted recording.** Leave space for both the temporary file and the final MP4. Still attempts recovery on startup. The last incomplete fragment may be lost.
- **Compatibility.** The Windows installer is unsigned. Windows 10, AMD and Intel paths, long gaming sessions, device changes and crash recovery need broader testing. Make a short test recording before relying on it.

## License

Still source is available under the [MIT license](LICENSE). Inter is distributed under the [SIL Open Font License](assets/OFL.txt). The separate FFmpeg executable is not included in this repository. The tested Gyan essentials build uses GPL v3. Before redistributing a package, include the applicable notices and provide corresponding source as required by the licenses.
