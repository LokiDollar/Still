use crate::{
    audio,
    buffer::{self, Ring},
    dxgi, game, shortcuts,
    source::Source,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::Instant,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub fps: u32,
    pub height: u32,
    pub mbps: u32,
    pub quality: crate::encoding::Quality,
    pub seconds: u32,
    pub codec: usize,
    pub encoder: usize,
    pub cursor: bool,
    pub system: bool,
    pub mic: bool,
    pub light: bool,
    pub notifications: bool,
    pub monitor: String,
    pub shortcuts: shortcuts::Bindings,
    pub mixer: audio::Settings,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            fps: 60,
            height: 1080,
            mbps: 10,
            quality: Default::default(),
            seconds: 30,
            codec: 0,
            encoder: 0,
            cursor: true,
            system: true,
            mic: false,
            light: false,
            notifications: true,
            monitor: String::new(),
            shortcuts: Default::default(),
            mixer: Default::default(),
        }
    }
}
pub const CODECS: [&str; 3] = ["H.264", "HEVC", "AV1"];
pub const ENCODERS: [&str; 5] = ["Automatic", "NVIDIA", "AMD", "Intel", "Software · CPU"];
#[cfg(test)]
pub fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("still-test-videos-{}", std::process::id()))
}
#[cfg(not(test))]
pub fn folder() -> PathBuf {
    let dirs = directories::UserDirs::new().unwrap();
    dirs.video_dir().unwrap_or(dirs.home_dir()).join("Still")
}
#[cfg(test)]
fn prefs() -> PathBuf {
    std::env::temp_dir().join(format!(
        "still-prefs-{}-{}.json",
        std::process::id(),
        chrono::Local::now().format("%Y%m%d")
    ))
}
#[cfg(not(test))]
fn prefs() -> PathBuf {
    directories::BaseDirs::new()
        .unwrap()
        .data_local_dir()
        .join("Still")
        .join("settings.json")
}
impl Config {
    pub fn load() -> Self {
        let mut c: Self = fs::read(prefs())
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default();
        if c.encoder >= ENCODERS.len()
            || c.codec >= CODECS.len()
            || !(1..=120).contains(&c.fps)
            || !(1..=100).contains(&c.mbps)
            || c.height > 4320
            || !c.height.is_multiple_of(2)
            || !(1..=300).contains(&c.seconds)
        {
            return Self::default();
        }
        c.quality.normalize(c.mbps);
        c
    }
    pub fn save(&self) -> Result<()> {
        #[cfg(debug_assertions)]
        if crate::stress::enabled() {
            return Ok(());
        }
        let p = prefs();
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(p, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
    pub fn dimensions(&self, s: &Source) -> (u32, u32) {
        self.output_size(s.width, s.height)
    }
    fn output_size(&self, width: u32, height: u32) -> (u32, u32) {
        let h = if self.height == 0 {
            height
        } else {
            height.min(self.height)
        }
        .max(2)
            & !1;
        let w = (width as u64 * h as u64 / height.max(1) as u64) as u32;
        (w.max(2) & !1, h)
    }
}
fn ff() -> Command {
    let local = std::env::current_exe()
        .unwrap()
        .with_file_name("ffmpeg.exe");
    let mut c = Command::new(if local.is_file() {
        local
    } else {
        "ffmpeg.exe".into()
    });
    c.creation_flags(0x08000000)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    c
}
fn encoder(c: &Config) -> Result<String> {
    let codec = ["h264", "hevc", "av1"][c.codec];
    if c.encoder == 4 {
        return Ok(["libx264", "libx265", "libaom-av1"][c.codec].into());
    }
    for i in 1..=3 {
        let name = format!("{codec}_{}", ["", "nvenc", "amf", "qsv"][i]);
        if c.encoder == i {
            return Ok(name);
        }
        if c.encoder == 0
            && ff()
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    "color=size=640x480",
                    "-frames:v",
                    "1",
                    "-c:v",
                    &name,
                    "-f",
                    "null",
                    "-",
                ])
                .output()
                .context("Install FFmpeg beside Still")?
                .status
                .success()
        {
            return Ok(name);
        }
    }
    anyhow::bail!("No hardware encoder. Select Software in Settings.")
}
fn capture(
    c: &Config,
    s: &Source,
    synthetic: bool,
    backend: game::Backend,
    plan: &audio::Plan,
) -> Result<(Child, Option<dxgi::Duplication>)> {
    let enc = encoder(c)?;
    let _dpi = crate::source::PhysicalPixels::enter();
    // Display handles and client dimensions can change between selection
    // and the replay hotkey, especially after a game switches video mode.
    let current;
    let s = if let Some(id) = &s.display_id {
        current = crate::source::displays()
            .into_iter()
            .find(|display| display.display_id.as_ref() == Some(id))
            .context("The selected display disconnected. Choose a display again.")?;
        &current
    } else {
        s
    };
    let target = game::is_game(s)
        .then(|| game::target(s, backend))
        .transpose()?;
    let (width, height) = target.as_ref().map_or((s.width, s.height), |t| t.client);
    let (w, h) = c.output_size(width, height);
    let rate = target.as_ref().map_or(c.fps, |t| t.rate(c.fps));
    let mut cmd = ff();
    // FFmpeg otherwise creates a CPU-sized filter pool for each stereo output.
    cmd.args(["-filter_threads", "1", "-filter_complex_threads", "1"]);
    let mut duplication = None;
    let mut graph = if synthetic {
        format!("testsrc2=size={w}x{h}:rate={rate}")
    } else if backend == game::Backend::Display {
        let monitor = match &target {
            Some(target) => target.monitor,
            None => s
                .display_handle()
                .context("Select an entire display for desktop duplication.")?,
        };
        let output = dxgi::Duplication::open(monitor)?;
        let resize = ((width, height) != (w, h)).then_some((w, h));
        let graph = output.graph(&mut cmd, rate, c.cursor, resize, &enc);
        duplication = Some(output);
        graph
    } else {
        dxgi::bind_graphics_capture(&mut cmd, &enc);
        let graph = if let Some(target) = &target {
            game::graph(s, target, w, h, rate, c.cursor)?
        } else {
            format!(
                "gfxcapture={}:capture_cursor={}:width={w}:height={h}:max_framerate={rate}:output_fmt=bgra",
                s.filter, c.cursor as u8
            )
        };
        dxgi::graphics_capture(graph, &enc)
    };
    plan.input(&mut cmd);
    graph.push_str("[video]");
    cmd.args(["-filter_complex", &graph, "-map", "[video]"]);
    plan.output(&mut cmd);
    if synthetic {
        cmd.args(["-t", "34"]);
    }
    c.encoding_args(&mut cmd, &enc, rate);
    cmd.args([
        "-r",
        &rate.to_string(),
        "-fps_mode",
        "cfr",
        "-video_track_timescale",
        "90000",
        "-movflags",
        "+empty_moov+frag_keyframe+default_base_moof+skip_trailer",
        "-flush_packets",
        "1",
        "-f",
        "mp4",
        "pipe:1",
    ]);
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Cannot launch FFmpeg")
        .map(|child| (child, duplication))
}

pub enum Action {
    Start(Config, Source, bool),
    Replay(bool),
    Record,
    Pause,
    Discard,
    Clip,
    Duration(u32),
    Mixer(audio::Settings),
    Install(crate::update::Installer, bool),
    Quit,
}
#[derive(Clone, Default, PartialEq)]
pub struct State {
    pub active: bool,
    pub replay: bool,
    pub recording: bool,
    pub paused: bool,
    pub elapsed: u64,
    pub buffered: u32,
}
pub enum Event {
    Update(crate::update::Phase),
    Status(State),
    Note(String),
    ClipSaved(String),
    Error(String),
    Exit,
    Show,
    Folder,
    Key(Action),
    Region(Option<Source>),
}
pub type Notify = async_channel::Sender<Event>;
type Data = Arc<Vec<u8>>;
struct Process {
    child: Child,
    _job: Option<std::os::windows::io::OwnedHandle>,
    audio: Option<audio::Audio>,
    readers: Vec<thread::JoinHandle<()>>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.audio.take();
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }
}
struct Recording {
    from: Option<Instant>,
    file: File,
    path: PathBuf,
    clock: buffer::Timeline,
}
fn new_file(kind: &str) -> Result<(File, PathBuf)> {
    let dir = folder();
    fs::create_dir_all(&dir)?;
    ensure!(
        fs2::available_space(&dir)? > 256 * 1024 * 1024,
        "Low disk space"
    );
    let path = dir.join(format!(
        "{kind} {}.partial",
        chrono::Local::now().format("%Y-%m-%d %H-%M-%S-%3f")
    ));
    Ok((File::create_new(&path)?, path))
}
fn finalize(path: &Path, tracks: &[String]) -> Result<String> {
    let out = path.with_extension("mp4");
    let tmp = path.with_extension(format!(
        "{}.working",
        chrono::Local::now().timestamp_millis()
    ));
    let mut command = ff();
    command
        .args(["-n", "-protocol_whitelist", "file", "-f", "mov"])
        .arg("-i")
        .arg(path);
    if tracks.is_empty() {
        command.args(["-map", "0"]);
    } else {
        command.args(["-map", "0:v:0"]);
        for (out, (input, name)) in tracks
            .iter()
            .enumerate()
            .filter(|(_, n)| !n.is_empty())
            .enumerate()
        {
            command.args([
                "-map",
                &format!("0:a:{input}"),
                &format!("-disposition:a:{out}"),
                if out == 0 { "default" } else { "0" },
                &format!("-metadata:s:a:{out}"),
                &format!("handler_name={name}"),
            ]);
        }
    }
    let result = command
        .args(["-c", "copy", "-f", "mp4"])
        .arg(&tmp)
        .output()?;
    ensure!(result.status.success(), "Recovery file kept in Videos");
    ensure!(!out.exists(), "Output exists");
    fs::rename(tmp, &out)?;
    fs::remove_file(path)?;
    Ok(format!(
        "Saved · {:.1} MB",
        fs::metadata(out)?.len() as f64 / 1e6
    ))
}
fn notify(tx: &Notify, res: Result<String>) {
    let _ = tx.try_send(match res {
        Ok(v) => Event::Note(v),
        Err(e) => Event::Error(e.to_string()),
    });
}

#[derive(Debug)]
struct CaptureFailure(String);

impl std::fmt::Display for CaptureFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CaptureFailure {}

// FFmpeg emits a complete fragment only at the next keyframe. A stalled
// source can later fill an entire gap with CFR duplicates, so time the wait
// for media, not the MP4 header or the number of frames in a saved file.
fn media_timeout(c: &Config, started: bool) -> std::time::Duration {
    let frame_ms = 1000u64.div_ceil(u64::from(c.fps));
    let gop = u64::from(c.quality.keyframe_ms).max(frame_ms);
    let allowance = if started { 600 } else { 900 };
    std::time::Duration::from_millis(gop + allowance + 2 * frame_ms)
}

fn capture_error(log: &str) -> anyhow::Error {
    // A second capture API cannot fix an unavailable encoder or audio device.
    let line = log
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let detail = line.rsplit_once("] ").map_or(line, |(_, message)| message);
    let detail: String = detail.chars().take(150).collect();
    let lower = line.to_ascii_lowercase();
    if [
        "_nvenc",
        "_amf",
        "_qsv",
        "libx264",
        "libx265",
        "libaom",
        "error opening encoder",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
    {
        return anyhow::anyhow!("Encoder failed. {detail}. Check Settings → Quality.");
    }
    if lower.contains("aac @") || lower.contains("audio encoder") {
        return anyhow::anyhow!("Audio encoding failed. {detail}");
    }
    CaptureFailure(format!("Capture failed. {detail}")).into()
}

struct Session {
    // Disconnect the bounded pipe before Process joins its reader threads.
    rx: mpsc::Receiver<Result<(Instant, Data)>>,
    recycle: mpsc::SyncSender<Vec<u8>>,
    process: Process,
    duplication: Option<dxgi::Duplication>,
    game_display: Option<Source>,
    retry: Option<(Config, Source)>,
    first_failure: Option<String>,
    last_fragment: Instant,
    replay_from: Option<Instant>,
    has_media: bool,
    last_clip: Option<Instant>,
    fragment_wait: std::time::Duration,
    game: bool,
    init: Option<Data>,
    ring: Ring,
    seconds: u32,
    rec: Option<Recording>,
    state: State,
}
impl Session {
    fn start(
        c: Config,
        s: Source,
        replay: bool,
        backend: game::Backend,
        events: &Notify,
    ) -> Result<Self> {
        let plan = audio::Plan::new(c.system, c.mic, &c.mixer)?;
        let (child, duplication) = capture(&c, &s, false, backend, &plan)?;
        let mut process = Process {
            child,
            audio: None,
            readers: Vec::new(),
            _job: None,
        };
        process._job = Some(crate::lifetime::link_lifetime(&process.child)?);
        let child = &mut process.child;
        if let Some(stdin) = child.stdin.take() {
            process.audio = Some(audio::start(plan, stdin, events.clone())?);
        }
        let out = child.stdout.take().unwrap();
        let mut err = child.stderr.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(4);
        let (recycle, spare) = mpsc::sync_channel(1);
        let (diagnostics, messages) = mpsc::channel();
        process.readers.push(thread::spawn(move || {
            let mut msg = String::new();
            let _ = err.by_ref().take(8192).read_to_string(&mut msg);
            let _ = std::io::copy(&mut err, &mut std::io::sink());
            let _ = diagnostics.send(msg);
        }));
        process.readers.push(thread::spawn(move || {
            let result = buffer::read_stream(
                out,
                || spare.try_recv().unwrap_or_default(),
                |v| {
                    tx.send(Ok((Instant::now(), Arc::new(v))))
                        .map_err(|_| anyhow::anyhow!("Stopped"))
                },
            );
            let msg = messages
                .recv_timeout(std::time::Duration::from_millis(100))
                .unwrap_or_default();
            let error = if msg.trim().is_empty() {
                CaptureFailure(
                    result
                        .err()
                        .map_or_else(|| "Source closed.".into(), |e| e.to_string()),
                )
                .into()
            } else {
                eprintln!("{msg}");
                capture_error(&msg)
            };
            let _ = tx.send(Err(error));
        }));
        let seconds = c.seconds;
        let fragment_wait = std::time::Duration::from_millis(
            u64::from(c.quality.keyframe_ms.max(1000 / c.fps)) + 150,
        );
        let game = game::is_game(&s);
        let can_retry = (game || s.display_id.is_some()) && backend == game::Backend::Auto;
        let mut ses = Self {
            process,
            rx,
            recycle,
            game_display: (game && duplication.is_some()).then(|| s.clone()),
            duplication,
            retry: can_retry.then_some((c, s)),
            first_failure: None,
            last_fragment: Instant::now(),
            replay_from: None,
            has_media: false,
            last_clip: None,
            fragment_wait,
            game,
            init: None,
            ring: Ring::new(seconds),
            seconds,
            rec: None,
            state: State {
                active: true,
                replay,
                ..Default::default()
            },
        };
        if !replay {
            ses.begin(None)?;
        }
        Ok(ses)
    }
    fn tracks(&self) -> Vec<String> {
        self.process
            .audio
            .as_ref()
            .map(audio::Audio::tracks)
            .unwrap_or_default()
    }
    fn begin(&mut self, from: Option<Instant>) -> Result<()> {
        let (mut file, path) = new_file("Recording")?;
        if let Some(init) = &self.init {
            file.write_all(init)?;
        }
        self.rec = Some(Recording {
            from,
            file,
            path,
            clock: Default::default(),
        });
        self.state.recording = true;
        Ok(())
    }
    fn finish(&mut self, discard: bool) -> Result<Option<PathBuf>> {
        self.state.recording = false;
        self.state.paused = false;
        self.state.elapsed = 0;
        let Some(Recording {
            file, path, clock, ..
        }) = self.rec.take()
        else {
            return Ok(None);
        };
        drop(file);
        if discard || clock.seconds() == 0.0 {
            fs::remove_file(path)?;
            if !discard {
                anyhow::bail!("Too short to save")
            }
            return Ok(None);
        }
        Ok(Some(path))
    }
    fn check_display(&self) -> Result<()> {
        let Some(output) = &self.duplication else {
            return Ok(());
        };
        output.validate()?;
        if let Some(target) = &self.game_display {
            ensure!(
                game::still_foreground(target, output.monitor()),
                "Game lost fullscreen focus. Capture stopped."
            );
        }
        Ok(())
    }
    fn chunk(&mut self, (received, v): (Instant, Data)) -> Result<()> {
        self.check_display()?;
        if self.init.is_none() {
            if let Some(rec) = &mut self.rec {
                rec.file.write_all(&v)?;
            }
            self.init = Some(v);
            return Ok(());
        }
        // The previous completed fragment marks the start of this one.
        // A command can arrive mid-fragment or behind already queued media.
        let boundary = self.last_fragment;
        self.last_fragment = received;
        self.has_media = true;
        self.first_failure = None;
        if let Some(rec) = &mut self.rec
            && !self.state.paused
            && rec.from.is_none_or(|start| boundary >= start)
        {
            ensure!(
                fs2::available_space(rec.path.parent().unwrap())? > 128 * 1024 * 1024,
                "Disk almost full"
            );
            rec.clock.write(&mut rec.file, &v)?;
            self.state.elapsed = rec.clock.seconds() as u64;
        }
        let spare = if self.state.replay && self.replay_from.is_none_or(|start| boundary >= start) {
            let evicted = self.ring.push(v);
            self.state.buffered = self.ring.duration().round() as u32;
            evicted
        } else {
            Some(v)
        };
        if let Some(bytes) = spare.and_then(buffer::recycle) {
            // The reader can hold at most one spare. Never block capture.
            let _ = self.recycle.try_send(bytes);
        }
        Ok(())
    }
}
pub fn instance() -> std::io::Result<File> {
    let dir = prefs().parent().unwrap().to_owned();
    fs::create_dir_all(&dir)?;
    let lock = File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join("session.lock"))?;
    lock.try_lock()?;
    Ok(lock)
}
fn recover(tx: &Notify) {
    let Ok(entries) = fs::read_dir(folder()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|s| s == "partial")
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with("Recording ") || s.starts_with("Clip "))
            && entry.file_type().is_ok_and(|t| t.is_file())
            && entry.metadata().is_ok_and(|m| m.len() > 0)
            && !path.with_extension("mp4").exists()
        {
            notify(
                tx,
                finalize(&path, &[]).map(|_| "Recovered an interrupted video".into()),
            );
        }
    }
}
enum CutEvent {
    Header,
    Media(Instant),
    Timeout,
}

// Queued fragments belong to the recording, but only new media completes a cut.
fn drain_to_boundary(
    requested: Instant,
    deadline: Instant,
    mut receive: impl FnMut(std::time::Duration) -> Result<CutEvent>,
) -> Result<()> {
    loop {
        let timeout = deadline.saturating_duration_since(Instant::now());
        if timeout.is_zero() {
            break;
        }
        match receive(timeout)? {
            CutEvent::Timeout => break,
            CutEvent::Media(time) if time >= requested => break,
            _ => {}
        }
    }
    Ok(())
}

// Timestamp at submission. While one save waits for its keyframe, more
// shortcuts may arrive for the very same fragment.
pub struct Commands(mpsc::Sender<(Instant, Action)>);

impl Commands {
    pub fn channel() -> (Self, mpsc::Receiver<(Instant, Action)>) {
        let (tx, rx) = mpsc::channel();
        (Self(tx), rx)
    }

    pub fn send(&self, action: Action) -> Result<(), ()> {
        self.0.send((Instant::now(), action)).map_err(|_| ())
    }
}

pub fn worker(rx: mpsc::Receiver<(Instant, Action)>, tx: Notify) {
    let mut session: Option<Session> = None;
    let recovery_tx = tx.clone();
    let recovery = thread::spawn(move || recover(&recovery_tx));
    let mut jobs: Vec<thread::JoinHandle<()>> = vec![recovery];
    loop {
        jobs.retain(|j| !j.is_finished());
        let cmd = if session.is_none() {
            Some(rx.recv().unwrap_or_else(|_| (Instant::now(), Action::Quit)))
        } else {
            match rx.try_recv() {
                Ok(a) => Some(a),
                Err(mpsc::TryRecvError::Disconnected) => Some((Instant::now(), Action::Quit)),
                _ => None,
            }
        };
        let (requested, cmd) = match cmd {
            Some((time, action)) => (time, Some(action)),
            None => (Instant::now(), None),
        };
        if let Some(Action::Install(installer, tray)) = cmd {
            use crate::update::Phase;
            // A hotkey can start capture between the UI check and this command.
            // The worker owns the session and is the final authority on idleness.
            if let Some(current) = &session {
                let _ = tx.try_send(Event::Status(current.state.clone()));
                let _ = tx.try_send(Event::Update(Phase::Ready(installer)));
                continue;
            }
            for job in jobs.drain(..) {
                let _ = job.join();
            }
            if installer.start(tray).is_ok() {
                let _ = tx.try_send(Event::Exit);
                break;
            }
            let _ = tx.try_send(Event::Update(Phase::Failed(
                "Couldn’t verify or start setup. Try again.",
            )));
            continue;
        }
        let quit = matches!(cmd, Some(Action::Quit));
        let mut fatal = false;
        let mut stalled = false;
        let mut skip_status = false;
        let mut result = (|| -> Result<()> {
            if let Some(Action::Start(c, s, replay)) = cmd {
                if session.is_none() {
                    ensure!(replay || jobs.len() < 3, "Please wait for previous saves");
                    session = Some(Session::start(c, s, replay, game::Backend::Auto, &tx)?);
                }
                return Ok(());
            }
            let Some(s) = &mut session else { return Ok(()) };
            if let Some(target) = &s.game_display
                && !game::focused(target)
            {
                s.retry = None;
                fatal = true;
                anyhow::bail!("Game lost fullscreen focus. Capture stopped.");
            }
            let clip = matches!(cmd, Some(Action::Clip));
            if clip {
                if !s.state.replay || s.last_clip.is_some_and(|time| requested <= time) {
                    return Ok(());
                }
                ensure!(jobs.len() < 3, "Please wait for previous saves");
            }
            let stopping = s.state.recording
                && !s.state.paused
                && matches!(cmd, Some(Action::Record | Action::Pause | Action::Quit));
            if (clip || stopping) && (s.init.is_none() || s.last_fragment < requested) {
                let mut deadline = requested + s.fragment_wait;
                if s.init.is_none() {
                    deadline += std::time::Duration::from_secs(1);
                }
                fatal = true;
                drain_to_boundary(requested, deadline, |timeout| {
                    let fragment = match s.rx.recv_timeout(timeout) {
                        Ok(data) => data?,
                        Err(mpsc::RecvTimeoutError::Timeout) => return Ok(CutEvent::Timeout),
                        Err(mpsc::RecvTimeoutError::Disconnected) => anyhow::bail!("Capture ended"),
                    };
                    let media = s.init.is_some();
                    let received = fragment.0;
                    s.chunk(fragment)?;
                    Ok(if media {
                        CutEvent::Media(received)
                    } else {
                        CutEvent::Header
                    })
                })?;
                fatal = false;
            }
            match cmd {
                Some(Action::Replay(on)) if on != s.state.replay => {
                    s.replay_from = (on && s.init.is_some()).then_some(requested);
                    s.state.replay = on;
                    s.ring = Ring::new(s.seconds);
                    s.state.buffered = 0;
                }
                Some(Action::Duration(seconds)) => {
                    s.seconds = seconds;
                    s.ring.resize(seconds);
                    s.state.buffered = s.ring.duration().round() as u32;
                    if let Some((c, _)) = &mut s.retry {
                        c.seconds = seconds;
                    }
                }
                Some(Action::Mixer(settings)) => {
                    if let Some((c, _)) = &mut s.retry {
                        c.mixer = settings.clone();
                    }
                    if let Some(audio) = &s.process.audio {
                        audio.update(settings);
                    }
                }
                Some(Action::Clip) => {
                    let pieces = s.ring.snapshot(s.seconds);
                    ensure!(!pieces.is_empty(), "Replay is warming up");
                    s.last_clip = Some(s.last_fragment);
                    let header = s.init.clone().unwrap();
                    let tracks = s.tracks();
                    let tx = tx.clone();
                    jobs.push(thread::spawn(move || {
                        let saved = (|| {
                            let (mut file, path) = new_file("Clip")?;
                            file.write_all(&header)?;
                            let mut clock = buffer::Timeline::default();
                            clock.write_snapshot(&mut file, pieces)?;
                            drop(file);
                            finalize(&path, &tracks)
                        })();
                        let _ = tx.try_send(match saved {
                            Ok(message) => Event::ClipSaved(message),
                            Err(error) => Event::Error(error.to_string()),
                        });
                    }));
                }
                Some(Action::Pause) => {
                    if let Some(rec) = &mut s.rec {
                        s.state.paused = !s.state.paused;
                        if !s.state.paused {
                            rec.from = Some(requested);
                        }
                    }
                }
                Some(Action::Record) if !s.state.recording => {
                    ensure!(jobs.len() < 3, "Please wait for previous saves");
                    s.begin(s.init.is_some().then_some(requested))?;
                }
                Some(Action::Record | Action::Discard | Action::Quit) => {
                    if let Some(path) = s.finish(matches!(cmd, Some(Action::Discard)))? {
                        let tx = tx.clone();
                        let tracks = s.tracks();
                        jobs.push(thread::spawn(move || notify(&tx, finalize(&path, &tracks))));
                    }
                }
                None => match s.rx.recv_timeout(std::time::Duration::from_millis(50)) {
                    Ok(data) => {
                        let before = s.state.clone();
                        fatal = true;
                        s.chunk(data?)?;
                        fatal = false;
                        skip_status = s.state == before;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let gap = s.last_fragment.elapsed();
                        stalled = s.retry.as_ref().is_some_and(|(config, source)| {
                            gap > media_timeout(config, s.has_media)
                                && (!s.game || game::can_duplicate(source))
                        });
                        if stalled
                            || ((s.game || s.retry.is_some() || s.duplication.is_some())
                                && gap > std::time::Duration::from_secs(6))
                        {
                            fatal = true;
                            return Err(CaptureFailure(format!(
                                "No video fragment arrived for {:.1} seconds.",
                                gap.as_secs_f32()
                            ))
                            .into());
                        }
                        skip_status = true;
                        return Ok(());
                    }
                    Err(_) => {
                        fatal = true;
                        anyhow::bail!("Capture ended")
                    }
                },
                _ => {}
            }
            Ok(())
        })();
        if skip_status {
            continue;
        }
        if fatal
            && !quit
            && let Err(first) = &result
            && first.is::<CaptureFailure>()
            && let Some((c, source)) = session
                .as_mut()
                .filter(|s| !s.has_media || stalled)
                .and_then(|s| s.retry.take())
        {
            let mut previous = session.take().unwrap();
            let state = previous.state.clone();
            // The new encoder has its own MP4 header. Keep any completed
            // recording as a separate playable file before starting it.
            if let Ok(Some(path)) = previous.finish(!previous.has_media) {
                let tracks = previous.tracks();
                let tx = tx.clone();
                jobs.push(thread::spawn(move || notify(&tx, finalize(&path, &tracks))));
            }
            drop(previous);
            let retry = Session::start(c, source, state.replay, game::Backend::Display, &tx)
                .and_then(|mut next| {
                    if state.recording && state.replay {
                        next.begin(None)?;
                    }
                    next.state.paused = state.paused;
                    Ok(next)
                });
            match retry {
                Ok(mut next) => {
                    next.first_failure = Some(first.to_string());
                    let _ = tx.try_send(Event::Status(next.state.clone()));
                    session = Some(next);
                    let _ = tx.try_send(Event::Note(
                        "Using desktop duplication on the selected display.".into(),
                    ));
                    continue;
                }
                Err(e) => {
                    let _ = tx.try_send(Event::Error(format!("{first} {e}")));
                    let _ = tx.try_send(Event::Status(State::default()));
                    continue;
                }
            }
        }
        if fatal {
            if let Some(first) = session.as_mut().and_then(|s| s.first_failure.take())
                && let Err(error) = &result
            {
                result = Err(anyhow::anyhow!(
                    "{first} Desktop duplication failed. {error}"
                ));
            }
            if let Some(s) = &mut session
                && let Ok(Some(p)) = s.finish(false)
            {
                let tx = tx.clone();
                let tracks = s.tracks();
                jobs.push(thread::spawn(move || notify(&tx, finalize(&p, &tracks))));
            }
            session = None;
        }
        if session
            .as_ref()
            .is_some_and(|s| !s.state.recording && !s.state.replay)
        {
            session = None;
        }
        if let Err(e) = result {
            let _ = tx.try_send(Event::Error(e.to_string()));
        }
        if quit {
            drop(session);
            for j in jobs {
                let _ = j.join();
            }
            let _ = tx.try_send(Event::Exit);
            break;
        }
        let _ = tx.try_send(Event::Status(
            session
                .as_ref()
                .map(|s| s.state.clone())
                .unwrap_or_default(),
        ));
    }
}

#[cfg(test)]
mod display_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn watchdog_allows_the_gop_but_catches_five_second_stalls() {
        let mut c = Config::default();
        for ms in [500, 1000, 2000] {
            c.quality.keyframe_ms = ms;
            for fps in [1, 30, 60, 120] {
                c.fps = fps;
                let first = media_timeout(&c, false);
                let ongoing = media_timeout(&c, true);
                assert!(ongoing.as_millis() > u128::from(ms.max(1000 / fps)));
                assert!(ongoing < first && first.as_secs_f32() < 5.0);
                if fps == 60 && ms == 500 {
                    assert!(first.as_millis() < 1500);
                }
            }
        }
    }

    #[test]
    fn cuts_skip_headers_and_backlog_and_stop_at_first_new_fragment() {
        let now = Instant::now();
        let deadline = now + std::time::Duration::from_secs(1);
        let mut queue = [
            CutEvent::Header,
            CutEvent::Media(now - std::time::Duration::from_millis(1)),
            CutEvent::Media(now),
            CutEvent::Timeout,
        ]
        .into_iter();
        drain_to_boundary(now, deadline, |_| Ok(queue.next().unwrap())).unwrap();
        assert_eq!(queue.len(), 1);
        drain_to_boundary(now, now, |_| panic!("expired cut waited")).unwrap();
    }

    #[test]
    fn cut_preserves_completed_media_on_timeout_and_propagates_capture_errors() {
        let now = Instant::now();
        let deadline = now + std::time::Duration::from_secs(1);
        let mut queue = [
            CutEvent::Media(now - std::time::Duration::from_millis(1)),
            CutEvent::Timeout,
            CutEvent::Media(now),
        ]
        .into_iter();
        drain_to_boundary(now, deadline, |_| Ok(queue.next().unwrap())).unwrap();
        assert_eq!(queue.len(), 1);
        let error = drain_to_boundary(now, deadline, |_| {
            Err(CaptureFailure("Source closed".into()).into())
        })
        .unwrap_err();
        assert!(error.is::<CaptureFailure>());
    }

    #[test]
    fn capture_retries_only_video_source_failures() {
        let source = capture_error(
            "[Parsed_gfxcapture_0 @ 0x1234] Failed to setup graphics capture for monitor (0x80070057)\nOther error",
        );
        assert!(source.is::<CaptureFailure>());
        assert!(source.to_string().contains("0x80070057"));
        let encoder = capture_error("[h264_nvenc @ 0x1234] No capable devices found");
        assert!(!encoder.is::<CaptureFailure>());
        assert!(encoder.to_string().contains("No capable devices found"));
        assert!(!capture_error("[aac @ 0x1234] Audio error").is::<CaptureFailure>());
    }
    #[test]
    fn manual_preferences_survive_reload() -> Result<()> {
        let path = prefs();
        ensure!(!path.exists(), "Test file already exists");
        let config = Config {
            fps: 59,
            mbps: 17,
            seconds: 47,
            height: 1018,
            quality: crate::encoding::Quality {
                rate: crate::encoding::RateControl::Cqp,
                qp: 18,
                keyframe_ms: 2000,
                nv_preset: 5,
                b_frames: 2,
                high_quality: true,
                ..Default::default()
            },
            ..Default::default()
        };
        config.save()?;
        let loaded = Config::load();
        fs::remove_file(path)?;
        assert_eq!(loaded.quality, config.quality);
        let legacy: Config = serde_json::from_str(r#"{"disk_cache":true,"seconds":47}"#)?;
        assert_eq!(legacy.seconds, 47);
        assert!(!serde_json::to_string(&legacy)?.contains("disk_cache"));
        assert_eq!(
            (loaded.fps, loaded.mbps, loaded.seconds, loaded.height),
            (59, 17, 47, 1018)
        );
        Ok(())
    }
    #[test]
    fn scale_preserves_aspect_and_never_upscales() {
        let mut s = Source {
            display_id: None,
            width: 3840,
            height: 2160,
            label: String::new(),
            filter: String::new(),
        };
        let c = Config::default();
        assert_eq!(c.dimensions(&s), (1920, 1080));
        s.width = 800;
        s.height = 600;
        assert_eq!(c.dimensions(&s), (800, 600));
    }
    #[test]
    #[ignore = "requires FFmpeg, NVENC, and an NVIDIA GPU"]
    fn encode_replay_and_decode() -> Result<()> {
        check_replay(Config {
            fps: 30,
            mbps: 3,
            ..Default::default()
        })
    }

    #[test]
    #[ignore = "requires FFmpeg and NVIDIA NVENC"]
    fn high_quality_replay_and_pause() -> Result<()> {
        use crate::encoding::{Quality, RateControl};
        for rate in [RateControl::Vbr, RateControl::Cbr, RateControl::Cqp] {
            check_replay(Config {
                encoder: 1,
                fps: 30,
                mbps: 3,
                quality: Quality {
                    rate,
                    peak_mbps: 5,
                    nv_preset: 5,
                    keyframe_ms: 2000,
                    high_quality: true,
                    b_frames: 2,
                    multipass: 1,
                    lookahead: true,
                    spatial_aq: true,
                    ..Default::default()
                },
                ..Default::default()
            })?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires FFmpeg and NVIDIA NVENC"]
    fn high_bitrate_replay_and_pause() -> Result<()> {
        check_replay(Config {
            encoder: 1,
            fps: 60,
            mbps: 30,
            quality: crate::encoding::Quality {
                rate: crate::encoding::RateControl::Cbr,
                ..Default::default()
            },
            ..Default::default()
        })
    }

    fn check_replay(c: Config) -> Result<()> {
        let interval = c.quality.keyframe_ms as f64 / 1000.;
        let s = Source {
            display_id: None,
            width: 640,
            height: 360,
            label: String::new(),
            filter: String::new(),
        };
        let plan = audio::Plan::new(c.system, c.mic, &c.mixer)?;
        let (mut child, _) = capture(&c, &s, true, game::Backend::Auto, &plan)?;
        let mut input = child.stdin.take().unwrap();
        let feeder = thread::spawn(move || {
            let _ = input.write_all(&vec![0; 48000 * 8 * 35]);
        });
        let output = child.wait_with_output()?;
        feeder.join().unwrap();
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut ring = Ring::new(30);
        let mut init = None;
        let mut all = vec![];
        buffer::read_stream(output.stdout.as_slice(), Vec::new, |v| {
            if init.is_none() {
                init = Some(v)
            } else {
                let piece: Data = v.into();
                ring.push(piece.clone());
                all.push(piece)
            }
            Ok(())
        })?;
        ensure!(
            (29.99..30.01 + interval).contains(&ring.duration()),
            "Ring duration {}",
            ring.duration()
        );
        let init = init.unwrap();
        for (name, pieces, expected) in [
            ("clip15", ring.snapshot(15), 15.),
            ("clip30", ring.snapshot(30), 30.),
            (
                "pause",
                all.into_iter()
                    .enumerate()
                    .filter_map(|(i, v)| (!(2..6).contains(&i)).then_some(v))
                    .collect(),
                34. - 4. * interval,
            ),
        ] {
            let path = std::env::temp_dir().join(format!(
                "still-{}-{}-{}-{}-{name}.partial",
                std::process::id(),
                c.encoder,
                c.codec,
                c.quality_label()
            ));
            let mut file = File::create_new(&path)?;
            file.write_all(&init)?;
            let mut timeline = buffer::Timeline::default();
            timeline.write_snapshot(&mut file, pieces)?;
            drop(file);
            ensure!(
                (expected - 0.1
                    ..expected
                        + if name == "pause" {
                            0.1
                        } else {
                            interval + 0.01
                        })
                    .contains(&timeline.seconds()),
                "{}: {}",
                name,
                timeline.seconds()
            );
            finalize(&path, &[])?;
            let mp4 = path.with_extension("mp4");
            let decoded = ff()
                .arg("-xerror")
                .arg("-i")
                .arg(&mp4)
                .args(["-map", "0:v", "-map", "0:a", "-f", "null", "-"])
                .output()?;
            ensure!(
                decoded.status.success(),
                "{}",
                String::from_utf8_lossy(&decoded.stderr)
            );
            fs::remove_file(mp4)?;
        }
        Ok(())
    }
}
#[cfg(test)]
#[test]
#[ignore = "requires FFplay and hardware encoder"]
fn windows_capture_moving_fixture() -> Result<()> {
    moving_capture(false, 10, Default::default())
}

#[cfg(test)]
#[test]
#[ignore = "requires FFplay and NVIDIA NVENC"]
fn game_capture_high_bitrate_moving_fixture() -> Result<()> {
    moving_capture(true, 100, Default::default())
}

#[cfg(test)]
#[test]
#[ignore = "requires FFplay and NVIDIA NVENC"]
fn game_capture_high_quality_moving_fixture() -> Result<()> {
    moving_capture(
        true,
        10,
        crate::encoding::Quality {
            rate: crate::encoding::RateControl::Cqp,
            high_quality: true,
            nv_preset: 5,
            keyframe_ms: 2000,
            b_frames: 2,
            ..Default::default()
        },
    )
}

#[cfg(test)]
#[test]
#[ignore = "requires interactive Windows, FFplay and NVIDIA NVENC"]
fn burst_saves_share_a_boundary_and_release_capture() -> Result<()> {
    use std::time::Duration;
    // Never run recovery or save clips in the user's Videos folder.
    let dir = folder();
    fs::create_dir(&dir)?;
    with_moving_fixture(false, |source| {
        let (commands, rx) = Commands::channel();
        let (tx, events) = async_channel::unbounded();
        let worker = thread::spawn(move || worker(rx, tx));
        let config = Config {
            system: false,
            encoder: 1,
            fps: 30,
            quality: crate::encoding::Quality {
                keyframe_ms: 1000,
                ..Default::default()
            },
            ..Default::default()
        };
        let run = (|| -> Result<()> {
            commands.send(Action::Start(config, source, true)).unwrap();
            let start = Instant::now();
            let mut burst = None;
            let mut saves = 0;
            let mut idle = false;
            while start.elapsed() < Duration::from_secs(9) {
                match events.try_recv() {
                    Ok(Event::Error(message)) => anyhow::bail!(message),
                    Ok(Event::Status(s)) if s.buffered >= 2 && burst.is_none() => {
                        burst = Some(Instant::now());
                        for _ in 0..4 {
                            commands.send(Action::Clip).unwrap();
                        }
                        commands.send(Action::Replay(false)).unwrap();
                    }
                    Ok(Event::Status(s)) if !s.active && burst.is_some() => idle = true,
                    Ok(Event::ClipSaved(_)) => saves += 1,
                    Err(async_channel::TryRecvError::Empty) => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    _ => {}
                }
                if idle && saves > 0 {
                    ensure!(saves == 1 && burst.unwrap().elapsed() < Duration::from_secs(3));
                    return Ok(());
                }
            }
            anyhow::bail!("Capture did not save and return to idle")
        })();
        let _ = commands.send(Action::Quit);
        worker.join().unwrap();
        run
    })?;
    let files = fs::read_dir(&dir)?.collect::<std::io::Result<Vec<_>>>()?;
    ensure!(files.len() == 1);
    let path = files[0].path();
    ensure!(path.extension().is_some_and(|ext| ext == "mp4"));
    let decoded = ff()
        .args(["-xerror", "-i"])
        .arg(&path)
        .args(["-f", "null", "-"])
        .output()?;
    ensure!(
        decoded.status.success(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    fs::remove_file(path)?;
    fs::remove_dir(dir)?;
    Ok(())
}

#[cfg(test)]
fn with_moving_fixture(game_source: bool, run: impl FnOnce(Source) -> Result<()>) -> Result<()> {
    let title = format!(
        "Still fixture {}-{:?}",
        std::process::id(),
        thread::current().id()
    );
    let mut player = Command::new("ffplay.exe");
    if game_source {
        player.arg("-fs");
    }
    let mut player = player
        .args([
            "-window_title",
            &title,
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            if game_source {
                "testsrc2=size=1920x1080:rate=120"
            } else {
                "testsrc2=size=640x360:rate=30"
            },
            "-t",
            "12",
        ])
        .spawn()?;
    let result = (|| -> Result<()> {
        let s = (0..40)
            .find_map(|_| {
                thread::sleep(std::time::Duration::from_millis(100));
                let sources = if game_source {
                    game::games()
                } else {
                    crate::source::sources()
                };
                sources.into_iter().find(|s| s.label == title)
            })
            .context("Missing FFplay window")?;
        run(s)
    })();
    let _ = player.kill();
    let _ = player.wait();
    result
}

#[cfg(test)]
fn moving_capture(game_source: bool, mbps: u32, quality: crate::encoding::Quality) -> Result<()> {
    with_moving_fixture(game_source, |s| {
        let config = Config {
            fps: if game_source { 60 } else { 30 },
            mbps,
            quality,
            encoder: usize::from(game_source),
            system: false,
            mic: false,
            ..Default::default()
        };
        let mut session = Session::start(
            config,
            s,
            true,
            game::Backend::Auto,
            &async_channel::unbounded().0,
        )?;
        while session.ring.duration() < if game_source { 6. } else { 2. } {
            let blob = session
                .rx
                .recv_timeout(std::time::Duration::from_secs(4))??;
            session.chunk(blob)?;
        }
        ensure!(
            session.ring.duration() >= if game_source { 5.5 } else { 1.5 },
            "Not enough frames"
        );
        ensure!(
            !game_source || session.game_display.is_none(),
            "Game Capture should start with Windows Graphics Capture"
        );
        // A constant frame count alone can hide a stalled capture. Decode a
        // replay of the moving test pattern and look for repeated images.
        let mut replay = session.init.as_ref().unwrap().as_ref().clone();
        let mut clock = buffer::Timeline::default();
        clock.write_snapshot(
            &mut replay,
            session.ring.snapshot(if game_source { 6 } else { 2 }),
        )?;
        if !game_source {
            // Reuse a real encoded fragment with controlled arrival times.
            // Recording and replay may join the live stream independently.
            let piece = session.ring.snapshot(1).pop().unwrap();
            let session_time = session.last_fragment;
            let at = |ms| session_time + std::time::Duration::from_millis(ms);
            let path =
                std::env::temp_dir().join(format!("still-boundary-{}.partial", std::process::id()));
            session.rec = Some(Recording {
                from: Some(at(250)),
                file: File::create_new(&path)?,
                path,
                clock: Default::default(),
            });
            session.ring = Ring::new(2);
            session.replay_from = Some(at(750));
            session.chunk((at(500), piece.clone()))?;
            ensure!(session.rec.as_ref().unwrap().clock.seconds() == 0.);
            session.chunk((at(1000), piece.clone()))?;
            ensure!(session.rec.as_ref().unwrap().clock.seconds() > 0.);
            ensure!(session.ring.duration() == 0.);
            session.chunk((at(1500), piece))?;
            ensure!(session.ring.duration() > 0.);
            session.finish(true)?;
        }
        drop(session);
        let mut decoder = ff()
            .args([
                "-loglevel",
                "info",
                "-xerror",
                "-i",
                "pipe:0",
                "-vf",
                "scale=256:144,freezedetect=n=-48dB:d=0.2",
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut input = decoder.stdin.take().unwrap();
        let writer = thread::spawn(move || input.write_all(&replay));
        let decoded = decoder.wait_with_output()?;
        writer.join().unwrap()?;
        let log = String::from_utf8_lossy(&decoded.stderr);
        ensure!(
            decoded.status.success() && !log.contains("freeze_start"),
            "{log}"
        );
        Ok(())
    })
}
