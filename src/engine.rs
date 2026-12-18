use crate::{
    audio,
    buffer::{self, Ring},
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
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub fps: u32,
    pub height: u32,
    pub mbps: u32,
    pub seconds: u32,
    pub codec: usize,
    pub encoder: usize,
    pub cursor: bool,
    pub system: bool,
    pub mic: bool,
    pub light: bool,
    pub notifications: bool,
    pub monitor: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            fps: 60,
            height: 1080,
            mbps: 10,
            seconds: 30,
            codec: 0,
            encoder: 0,
            cursor: true,
            system: true,
            mic: false,
            light: false,
            notifications: true,
            monitor: String::new(),
        }
    }
}
pub const CODECS: [&str; 3] = ["H.264", "HEVC", "AV1"];
pub const ENCODERS: [&str; 5] = ["Automatic", "NVIDIA", "AMD", "Intel", "Software · CPU"];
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
        let c: Self = fs::read(prefs())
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
    fn dimensions(&self, s: &Source) -> (u32, u32) {
        let h = if self.height == 0 {
            s.height
        } else {
            s.height.min(self.height)
        }
        .max(2)
            & !1;
        let w = (s.width as u64 * h as u64 / s.height.max(1) as u64) as u32;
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
        return Ok(["libx264", "libx265", "libsvtav1"][c.codec].into());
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
fn capture(c: &Config, s: &Source, synthetic: bool) -> Result<Child> {
    let enc = encoder(c)?;
    let (w, h) = c.dimensions(s);
    let mut cmd = ff();
    let audio = c.system || c.mic;
    if audio {
        cmd.args([
            "-probesize",
            "128",
            "-f",
            "f32le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            "pipe:0",
        ])
        .stdin(Stdio::piped());
    }
    let fps = c.fps.to_string();
    let mut graph = if synthetic {
        format!("testsrc2=size={w}x{h}:rate={fps}")
    } else {
        format!(
            "gfxcapture={}:capture_cursor={}:width={w}:height={h}:max_framerate={fps}:output_fmt=bgra",
            s.filter, c.cursor as u8
        )
    };
    if !synthetic && (c.encoder == 4 || enc.ends_with("qsv")) {
        graph.push_str(",hwdownload,format=bgra,format=yuv420p");
    }
    graph.push_str("[video]");
    cmd.args(["-filter_complex", &graph, "-map", "[video]"]);
    if audio {
        cmd.args(["-map", "0:a", "-c:a", "aac", "-b:a", "160k"]);
    }
    if synthetic {
        cmd.args(["-t", "34"]);
    }
    if c.encoder == 4 {
        cmd.args(["-preset", if c.codec == 2 { "10" } else { "ultrafast" }]);
    }
    cmd.args([
        "-c:v",
        &enc,
        "-b:v",
        &format!("{}M", c.mbps),
        "-g",
        &(c.fps / 2).max(1).to_string(),
        "-bf",
        "0",
        "-r",
        &fps,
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
}

pub enum Action {
    Start(Config, Source, bool),
    Replay(bool),
    Record,
    Pause,
    Discard,
    Clip(u32),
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
    Status(State),
    Note(String),
    Error(String),
    Exit,
    Show,
    Folder,
    Key(Action),
    Region(Option<Source>),
}
pub type Notify = async_channel::Sender<Event>;
type Data = Arc<[u8]>;
struct Process {
    child: Child,
    _job: Option<std::os::windows::io::OwnedHandle>,
    _audio: Option<audio::Audio>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
struct Recording {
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
fn finalize(path: &Path) -> Result<String> {
    let out = path.with_extension("mp4");
    let tmp = path.with_extension(format!(
        "{}.working",
        chrono::Local::now().timestamp_millis()
    ));
    let result = ff()
        .args(["-n", "-protocol_whitelist", "file", "-f", "mov"])
        .arg("-i")
        .arg(path)
        .args(["-map", "0", "-c", "copy", "-f", "mp4"])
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
struct Session {
    _process: Process,
    rx: mpsc::Receiver<Result<Data>>,
    init: Option<Data>,
    ring: Ring,
    seconds: u32,
    rec: Option<Recording>,
    state: State,
}
impl Session {
    fn start(c: Config, s: Source, replay: bool) -> Result<Self> {
        let mut process = Process {
            child: capture(&c, &s, false)?,
            _audio: None,
            _job: None,
        };
        process._job = Some(crate::lifetime::link_lifetime(&process.child)?);
        let child = &mut process.child;
        if let Some(stdin) = child.stdin.take() {
            process._audio = Some(audio::start(c.system, c.mic, stdin)?);
        }
        let out = child.stdout.take().unwrap();
        let mut err = child.stderr.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(4);
        let diagnostic = thread::spawn(move || {
            let mut msg = String::new();
            let _ = err.by_ref().take(8192).read_to_string(&mut msg);
            let _ = std::io::copy(&mut err, &mut std::io::sink());
            msg
        });
        thread::spawn(move || {
            let r = buffer::read_stream(out, |v| {
                tx.send(Ok(v.into()))
                    .map_err(|_| anyhow::anyhow!("Stopped"))
            });
            if r.is_err() && !diagnostic.is_finished() {
                let _ = tx.send(Err(anyhow::anyhow!(
                    "Capture interrupted. Check source and encoder."
                )));
                return;
            }
            let msg = diagnostic.join().unwrap_or_default();
            if !msg.trim().is_empty() {
                eprintln!("{msg}");
                let _ = tx.send(Err(anyhow::anyhow!(
                    "Capture failed. Check source, codec and encoder."
                )));
                return;
            }
            let _ = tx.send(Err(r
                .err()
                .unwrap_or_else(|| anyhow::anyhow!("Source closed"))));
        });
        let seconds = c.seconds.max(30);
        let mut ses = Self {
            _process: process,
            rx,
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
            ses.begin()?;
        }
        Ok(ses)
    }
    fn begin(&mut self) -> Result<()> {
        let (mut file, path) = new_file("Recording")?;
        if let Some(init) = &self.init {
            file.write_all(init)?;
        }
        self.rec = Some(Recording {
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
        let Some(Recording { file, path, clock }) = self.rec.take() else {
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
    fn chunk(&mut self, v: Data) -> Result<()> {
        if self.init.is_none() {
            if let Some(rec) = &mut self.rec {
                rec.file.write_all(&v)?;
            }
            self.init = Some(v);
            return Ok(());
        }
        if let Some(rec) = &mut self.rec
            && !self.state.paused
        {
            ensure!(
                fs2::available_space(rec.path.parent().unwrap())? > 128 * 1024 * 1024,
                "Disk almost full"
            );
            rec.clock.write(&mut rec.file, &v)?;
            self.state.elapsed = rec.clock.seconds() as u64;
        }
        if self.state.replay {
            self.ring.push(v);
            self.state.buffered = self.ring.duration().round() as u32;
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
                finalize(&path).map(|_| "Recovered an interrupted video".into()),
            );
        }
    }
}
pub fn worker(rx: mpsc::Receiver<Action>, tx: Notify) {
    let mut session: Option<Session> = None;
    let recovery_tx = tx.clone();
    let recovery = thread::spawn(move || recover(&recovery_tx));
    let mut jobs: Vec<thread::JoinHandle<()>> = vec![recovery];
    loop {
        jobs.retain(|j| !j.is_finished());
        let cmd = if session.is_none() {
            Some(rx.recv().unwrap_or(Action::Quit))
        } else {
            match rx.try_recv() {
                Ok(a) => Some(a),
                Err(mpsc::TryRecvError::Disconnected) => Some(Action::Quit),
                _ => None,
            }
        };
        let quit = matches!(cmd, Some(Action::Quit));
        let mut fatal = false;
        let mut timed_out = false;
        let result = (|| -> Result<()> {
            if let Some(Action::Start(c, s, replay)) = cmd {
                if session.is_none() {
                    session = Some(Session::start(c, s, replay)?);
                }
                return Ok(());
            }
            let Some(s) = &mut session else { return Ok(()) };
            // Include the fragment in flight when a save or stop key is pressed.
            if (matches!(cmd, Some(Action::Clip(_)))
                || (s.state.recording
                    && !s.state.paused
                    && matches!(cmd, Some(Action::Record | Action::Pause | Action::Quit))))
                && let Ok(Ok(fragment)) = s.rx.recv_timeout(std::time::Duration::from_millis(650))
            {
                fatal = true;
                s.chunk(fragment)?;
                fatal = false;
            }
            match cmd {
                Some(Action::Replay(on)) => {
                    s.state.replay = on;
                    s.ring = Ring::new(s.seconds);
                    s.state.buffered = 0;
                }
                Some(Action::Clip(n)) => {
                    ensure!(jobs.len() < 3, "Please wait for previous saves");
                    let pieces = s.ring.snapshot(n);
                    ensure!(!pieces.is_empty(), "Replay is warming up");
                    let header = s.init.clone().unwrap();
                    let tx = tx.clone();
                    jobs.push(thread::spawn(move || {
                        notify(
                            &tx,
                            (|| {
                                let (mut file, path) = new_file("Clip")?;
                                file.write_all(&header)?;
                                let mut clock = buffer::Timeline::default();
                                for p in pieces {
                                    clock.write(&mut file, &p)?;
                                }
                                drop(file);
                                finalize(&path)
                            })(),
                        )
                    }));
                }
                Some(Action::Pause) => {
                    if s.state.recording {
                        s.state.paused = !s.state.paused;
                    }
                }
                Some(Action::Record) if !s.state.recording => s.begin()?,
                Some(Action::Record | Action::Discard | Action::Quit) => {
                    if let Some(path) = s.finish(matches!(cmd, Some(Action::Discard)))? {
                        let tx = tx.clone();
                        jobs.push(thread::spawn(move || notify(&tx, finalize(&path))));
                    }
                }
                None => match s.rx.recv_timeout(std::time::Duration::from_millis(50)) {
                    Ok(data) => {
                        fatal = true;
                        s.chunk(data?)?;
                        fatal = false;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        timed_out = true;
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
        if timed_out {
            continue;
        }
        if fatal {
            if let Some(s) = &mut session
                && let Ok(Some(p)) = s.finish(false)
            {
                let tx = tx.clone();
                jobs.push(thread::spawn(move || notify(&tx, finalize(&p))));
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
mod tests {
    use super::*;
    #[test]
    fn manual_preferences_survive_reload() -> Result<()> {
        let path = prefs();
        ensure!(!path.exists(), "Test file already exists");
        let config = Config {
            fps: 59,
            mbps: 17,
            seconds: 47,
            height: 1018,
            ..Default::default()
        };
        config.save()?;
        let loaded = Config::load();
        fs::remove_file(path)?;
        assert_eq!(
            (loaded.fps, loaded.mbps, loaded.seconds, loaded.height),
            (59, 17, 47, 1018)
        );
        Ok(())
    }
    #[test]
    fn scale_preserves_aspect_and_never_upscales() {
        let mut s = Source {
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
        let c = Config {
            fps: 30,
            mbps: 3,
            ..Default::default()
        };
        let s = Source {
            width: 640,
            height: 360,
            label: String::new(),
            filter: String::new(),
        };
        let mut child = capture(&c, &s, true)?;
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
        buffer::read_stream(output.stdout.as_slice(), |v| {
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
            (29.99..30.6).contains(&ring.duration()),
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
                32.,
            ),
        ] {
            let path =
                std::env::temp_dir().join(format!("still-{}-{name}.partial", std::process::id()));
            let mut file = File::create_new(&path)?;
            file.write_all(&init)?;
            let mut timeline = buffer::Timeline::default();
            for v in pieces {
                timeline.write(&mut file, &v)?;
            }
            drop(file);
            ensure!(
                (timeline.seconds() - expected).abs() < 0.1,
                "{}: {}",
                name,
                timeline.seconds()
            );
            finalize(&path)?;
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
    let title = format!("Still fixture {}", std::process::id());
    let mut player = Command::new("ffplay.exe")
        .args([
            "-window_title",
            &title,
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "testsrc2=size=640x360:rate=30",
            "-t",
            "12",
        ])
        .spawn()?;
    let result = (|| -> Result<()> {
        let s = (0..40)
            .find_map(|_| {
                thread::sleep(std::time::Duration::from_millis(100));
                crate::source::sources()
                    .into_iter()
                    .find(|s| s.label == title)
            })
            .context("Missing FFplay window")?;
        let config = Config {
            fps: 30,
            system: false,
            mic: false,
            ..Default::default()
        };
        let mut session = Session::start(config, s, true)?;
        for _ in 0..5 {
            let blob = session
                .rx
                .recv_timeout(std::time::Duration::from_secs(4))??;
            session.chunk(blob)?;
        }
        ensure!(session.ring.duration() >= 1.5, "Not enough frames");
        Ok(())
    })();
    let _ = player.kill();
    let _ = player.wait();
    result
}
