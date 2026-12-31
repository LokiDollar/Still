use crate::{
    engine::{Event, Notify},
    process_audio::{self, App, Target},
};
use anyhow::{Context, Result, bail, ensure};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    process::{ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

pub const MAX_GAIN: u32 = 400;
const RATE: u32 = 48_000;
const BLOCK: usize = 480;
const PERIOD: Duration = Duration::from_millis(10);
pub(crate) const CAPACITY: usize = BLOCK * 20;
type Frame = [f32; 2];
pub(crate) type Queue = Arc<Mutex<VecDeque<Frame>>>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Gain {
    pub volume: u32,
    pub muted: bool,
}

impl Default for Gain {
    fn default() -> Self {
        Self {
            volume: 100,
            muted: false,
        }
    }
}

impl Gain {
    fn scale(self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.volume.min(MAX_GAIN) as f32 / 100.0
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub separate: bool,
    pub apps: BTreeMap<String, Gain>,
    pub microphone: Gain,
    pub system: Gain,
}

// A fragmented MP4 has a fixed stream table throughout recording and replay.
pub struct Plan {
    system: bool,
    mic: bool,
    settings: Settings,
    initial: Option<Vec<App>>,
    names: Vec<String>,
    apps: BTreeMap<String, usize>,
    other: usize,
    microphone: usize,
}

impl Plan {
    pub fn new(system: bool, mic: bool, settings: &Settings) -> Result<Self> {
        let initial = if system && settings.enabled {
            ensure!(
                process_audio::supported(),
                "This version of Windows does not support per-app audio"
            );
            // Only separate tracks need the session list for the MP4 header.
            // Discover apps for a single mix in parallel with video startup.
            settings
                .separate
                .then(|| process_audio::sessions(false))
                .transpose()?
        } else {
            None
        };
        Ok(Self::layout(system, mic, settings.clone(), initial))
    }

    fn layout(system: bool, mic: bool, settings: Settings, initial: Option<Vec<App>>) -> Self {
        let mut names = Vec::new();
        if system || mic {
            names.push("Mix".into());
        }
        let mut apps = BTreeMap::new();
        let mut other = 0;
        let mut microphone = 0;
        if settings.separate && system && (mic || initial.is_some()) {
            if let Some(sessions) = &initial {
                // Allow for video, mix, other apps and optional microphone within 32 tracks.
                for app in sessions
                    .iter()
                    .filter(|app| app.active)
                    .take(29 - usize::from(mic))
                {
                    apps.insert(app.key.clone(), names.len());
                    names.push(app.name.clone());
                }
            }
            // MP4 fixes the stream count at startup. Reserve three silent stereo pairs
            // for apps that open later. The final remux omits unassigned pairs.
            if initial.is_some() {
                names.resize((names.len() + 3).min(30 - usize::from(mic)), String::new());
            }
            other = names.len();
            names.push(
                if initial.is_some() {
                    "Other apps"
                } else {
                    "System"
                }
                .into(),
            );
            if mic {
                microphone = names.len();
                names.push("Microphone".into());
            }
        }
        Self {
            system,
            mic,
            settings,
            initial,
            names,
            apps,
            other,
            microphone,
        }
    }

    fn assign(&mut self, key: &str) -> bool {
        if !self.settings.separate || self.apps.contains_key(key) {
            return false;
        }
        let track = self
            .names
            .iter()
            .position(String::is_empty)
            .unwrap_or(self.other);
        if track == self.other {
            return false;
        }
        self.names[track] = std::path::Path::new(key)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.apps.insert(key.to_owned(), track);
        true
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn input(&self, cmd: &mut Command) {
        if self.names.is_empty() {
            return;
        }
        cmd.args([
            "-probesize",
            "128",
            "-f",
            "f32le",
            "-ar",
            &RATE.to_string(),
            "-ac",
            &(self.names.len() * 2).to_string(),
            "-i",
            "pipe:0",
        ])
        .stdin(Stdio::piped());
    }

    pub fn output(&self, cmd: &mut Command) {
        if self.names.is_empty() {
            return;
        }
        // Each output uses a simple filter, leaving the video filter graph independent.
        for (i, name) in self.names().iter().enumerate() {
            cmd.args(["-map", "0:a:0"]);
            if self.names.len() > 1 {
                cmd.args([
                    format!("-filter:a:{i}"),
                    format!("pan=stereo|c0=c{}|c1=c{}", 2 * i, 2 * i + 1),
                ]);
            }
            cmd.args([format!("-metadata:s:a:{i}"), format!("handler_name={name}")]);
        }
        cmd.args(["-c:a", "aac", "-b:a", "160k"]);
    }
}

enum Kind {
    System,
    Mic,
    App(String),
}

struct Source {
    queue: Queue,
    kind: Kind,
}

fn new_queue() -> Queue {
    Arc::new(Mutex::new(VecDeque::with_capacity(CAPACITY)))
}

type Sources = Arc<Mutex<BTreeMap<u32, Source>>>;

pub struct Audio {
    streams: Vec<Stream>,
    loopback: Option<process_audio::Capture>,
    tracks: Arc<Mutex<Vec<String>>>,
    changes: Arc<Mutex<Option<Settings>>>,
    stop: mpsc::Sender<()>,
    refresh: Option<mpsc::Sender<()>>,
    done: mpsc::Receiver<()>,
}

impl Audio {
    pub fn tracks(&self) -> Vec<String> {
        self.tracks.lock().unwrap().clone()
    }

    pub fn update(&self, settings: Settings) {
        *self.changes.lock().unwrap() = Some(settings);
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        self.refresh.take();
        self.streams.clear();
        self.loopback.take();
        // Process terminates the child before dropping Audio, which releases blocked writes.
        let _ = self.done.recv();
    }
}

pub fn start(mut plan: Plan, input: ChildStdin, tx: Notify) -> Result<Audio> {
    let host = cpal::default_host();
    let mut streams = Vec::new();
    let mut devices = Vec::new();
    let mut loopback_capture = None;
    for (loopback, enabled) in [
        (true, plan.system && !plan.settings.enabled),
        (false, plan.mic),
    ] {
        if !enabled {
            continue;
        }
        // Process exclusion spans all render devices, including a game routed
        // to a headset other than the default Windows playback device.
        if loopback && process_audio::supported() {
            let queue = new_queue();
            match process_audio::capture(Target::System, queue.clone()) {
                Ok(handle) => {
                    loopback_capture = Some(handle);
                    devices.push(Source {
                        queue,
                        kind: Kind::System,
                    });
                    continue;
                }
                Err(_) => {
                    let _ = tx.try_send(Event::Note(
                        "Capturing the default playback device only.".into(),
                    ));
                }
            }
        }
        // WASAPI enables loopback when an input stream targets a render endpoint.
        let (device, config) = if loopback {
            let device = host
                .default_output_device()
                .context("No default playback device")?;
            let config = device.default_output_config()?;
            (device, config)
        } else {
            let device = host
                .default_input_device()
                .context("No default microphone")?;
            let config = device.default_input_config()?;
            (device, config)
        };
        let queue = new_queue();
        let stream = match config.sample_format() {
            SampleFormat::F32 => capture::<f32>,
            SampleFormat::I16 => capture::<i16>,
            SampleFormat::I32 => capture::<i32>,
            SampleFormat::U8 => capture::<u8>,
            SampleFormat::I64 => capture::<i64>,
            format => bail!("Unsupported capture format {format:?}"),
        }(&device, &config.config(), queue.clone())?;
        streams.push(stream);
        devices.push(Source {
            queue,
            kind: if loopback { Kind::System } else { Kind::Mic },
        });
    }
    for stream in &streams {
        stream.play()?;
    }
    // Each worker drops its sender when it exits.
    let (finished, done) = mpsc::channel();
    let apps = Sources::default();
    let refresh = if plan.system && plan.settings.enabled {
        let initial = plan.initial.take();
        let (shutdown, stop) = mpsc::channel();
        let sources = apps.clone();
        let sessions_done = finished.clone();
        thread::Builder::new()
            .name("audio-sessions".into())
            .spawn(move || {
                refresh_sessions(initial, sources, stop, tx);
                drop(sessions_done);
            })?;
        Some(shutdown)
    } else {
        None
    };
    let changes = Arc::new(Mutex::new(None));
    let pending = changes.clone();
    let tracks = Arc::new(Mutex::new(plan.names.clone()));
    let labels = tracks.clone();
    let (stop, stopping) = mpsc::channel();

    thread::Builder::new()
        .name("audio-mix".into())
        .spawn(move || {
            mix(input, plan, devices, apps, pending, stopping, labels);
            drop(finished);
        })?;
    Ok(Audio {
        tracks,
        streams,
        loopback: loopback_capture,
        changes,
        stop,
        refresh,
        done,
    })
}
fn capture<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    queue: Queue,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    ensure!(
        channels > 0 && rate > 0,
        "Invalid audio device configuration"
    );
    let mut previous = None;
    let mut phase = 0u64;
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _| {
            let Ok(mut frames) = queue.lock() else { return };
            for samples in data.chunks_exact(channels) {
                let left = samples[0].to_sample::<f32>();
                let mut current = [left, samples.get(1).map_or(left, |s| s.to_sample::<f32>())];
                // Windows surround layouts start with front L/R, center, then LFE.
                if channels > 2 {
                    for (index, sample) in samples.iter().enumerate().skip(2) {
                        let value = sample.to_sample::<f32>() * 0.707;
                        if index == 2 && channels != 4 {
                            current[0] += value;
                            current[1] += value;
                        } else if index != 3 || channels == 4 {
                            current[index % 2] += value;
                        }
                    }
                }
                let last = previous.replace(current).unwrap_or(current);
                // Keep fractional position across callbacks, including non-integer rate ratios.
                while phase < u64::from(RATE) {
                    let fraction = phase as f32 / RATE as f32;
                    if frames.len() == CAPACITY {
                        frames.pop_front();
                    }
                    frames.push_back(std::array::from_fn(|i| {
                        last[i] + (current[i] - last[i]) * fraction
                    }));
                    phase += u64::from(rate);
                }
                phase -= u64::from(RATE);
            }
        },
        |error| eprintln!("Audio capture error: {error}"),
        None,
    )?)
}

fn refresh_sessions(
    initial: Option<Vec<App>>,
    sources: Sources,
    stop: mpsc::Receiver<()>,
    tx: Notify,
) {
    struct Running {
        key: String,
        stream: process_audio::Capture,
        last_active: Instant,
    }
    let mut captures: BTreeMap<u32, Running> = BTreeMap::new();
    let mut warned = false;
    let mut sessions = initial.unwrap_or_else(|| {
        process_audio::sessions(false).unwrap_or_else(|error| {
            eprintln!("Audio session discovery failed: {error:#}");
            let _ = tx.try_send(Event::Note("App audio unavailable. Retrying...".into()));
            Vec::new()
        })
    });
    loop {
        let wanted: BTreeMap<_, _> = sessions
            .iter()
            .flat_map(|app| {
                app.pids
                    .iter()
                    .map(move |&pid| (pid, (&app.key, app.active)))
            })
            .collect();
        captures.retain(|pid, running| {
            // Menus and device switches can briefly deactivate a session.
            // Release long-idle clients and drop closed or replaced PIDs at once.
            if let Some((key, active)) = wanted.get(pid)
                && running.key == **key
                && !running.stream.ended()
            {
                if *active {
                    running.last_active = Instant::now();
                }
                if running.last_active.elapsed() < Duration::from_secs(3) {
                    return true;
                }
            }
            sources.lock().unwrap().remove(pid);
            false
        });
        let mut failed = false;
        for (pid, (key, active)) in wanted {
            if !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                return;
            }
            if !active || captures.contains_key(&pid) {
                continue;
            }
            let queue = new_queue();
            match process_audio::capture(Target::App(pid), queue.clone()) {
                Ok(handle) => {
                    sources.lock().unwrap().insert(
                        pid,
                        Source {
                            kind: Kind::App(key.clone()),
                            queue,
                        },
                    );
                    captures.insert(
                        pid,
                        Running {
                            key: key.clone(),
                            stream: handle,
                            last_active: Instant::now(),
                        },
                    );
                }
                Err(error) => {
                    eprintln!("Cannot capture process {pid}: {error:#}");
                    failed = true;
                }
            }
        }
        if failed && !warned {
            let _ = tx.try_send(Event::Note(
                "Some app audio is unavailable. Retrying...".into(),
            ));
        }
        warned = failed;
        if !matches!(
            stop.recv_timeout(Duration::from_millis(750)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            return;
        }
        // Retain working captures through a transient enumeration failure.
        match process_audio::sessions(false) {
            Ok(next) => sessions = next,
            Err(error) => eprintln!("Audio session refresh failed: {error:#}"),
        }
    }
}

fn add_source(plan: &Plan, source: &Source, block: &mut [Frame]) {
    let (track, gain) = match &source.kind {
        Kind::Mic => (plan.microphone, plan.settings.microphone.scale()),
        Kind::System => (plan.other, plan.settings.system.scale()),
        Kind::App(key) => (
            plan.apps.get(key).copied().unwrap_or(plan.other),
            plan.settings
                .apps
                .get(key)
                .copied()
                .unwrap_or_default()
                .scale(),
        ),
    };
    // Keep sources at unity when the mic is enabled. The linked limiter
    // below reduces the mix only when the actual sum would overload.
    let Ok(mut frames) = source.queue.lock() else {
        return;
    };
    let count = BLOCK.min(frames.len());
    // Drain even muted sources so unmuting cannot play back stale samples.
    if count == 0 || gain == 0.0 {
        frames.drain(..count);
        return;
    }
    // Release the queue before mixing.
    let mut samples = [[0.0; 2]; BLOCK];
    let (front, back) = frames.as_slices();
    let first = count.min(front.len());
    samples[..first].copy_from_slice(&front[..first]);
    samples[first..count].copy_from_slice(&back[..count - first]);
    frames.drain(..count);
    drop(frames);
    for (out, &frame) in block
        .chunks_exact_mut(plan.names.len())
        .zip(&samples[..count])
    {
        for (channel, sample) in frame.into_iter().enumerate() {
            if sample.is_finite() {
                out[0][channel] += gain * sample;
                if track != 0 {
                    out[track][channel] += gain * sample;
                }
            }
        }
    }
}

fn mix(
    mut input: ChildStdin,
    mut plan: Plan,
    devices: Vec<Source>,
    apps: Sources,
    changes: Arc<Mutex<Option<Settings>>>,
    stop: mpsc::Receiver<()>,
    labels: Arc<Mutex<Vec<String>>>,
) {
    let mut deadline = Instant::now() + PERIOD;
    let mut block = vec![[0.0; 2]; BLOCK * plan.names.len()];
    let mut levels = vec![1.0f32; plan.names.len()];
    let mut peaks = vec![0.0f32; plan.names.len()];
    loop {
        let wait = deadline.saturating_duration_since(Instant::now());
        if !matches!(
            stop.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
        deadline += PERIOD;
        if let Some(next) = changes.lock().unwrap().take() {
            plan.settings = next;
        }
        block.fill([0.0; 2]);
        for source in &devices {
            add_source(&plan, source, &mut block);
        }
        if plan.settings.enabled && plan.system {
            for source in apps.lock().unwrap().values() {
                if let Kind::App(key) = &source.kind
                    && plan.assign(key)
                {
                    labels.lock().unwrap().clone_from(&plan.names);
                }
                add_source(&plan, source, &mut block);
            }
        }
        // One linked stereo limiter per track. Attenuate before overload and release gradually.
        peaks.fill(0.);
        for sample in block.chunks_exact(plan.names.len()) {
            for (frame, peak) in sample.iter().zip(&mut peaks) {
                *peak = peak.max(frame[0].abs()).max(frame[1].abs());
            }
        }
        if input
            .write_all(limited_pcm(&mut block, &mut levels, &peaks))
            .is_err()
        {
            break;
        }
    }
}

fn limited_pcm<'a>(block: &'a mut [Frame], levels: &mut [f32], peaks: &[f32]) -> &'a [u8] {
    let mut unity = true;
    for (level, peak) in levels.iter_mut().zip(peaks) {
        *level = (*level + 0.025).min(1.0 / peak.max(1.0));
        unity &= *level == 1.0;
    }
    // The peak pass already established that unity-gain tracks fit in [-1, 1].
    if unity {
        bytemuck::cast_slice(block)
    } else {
        pcm(block, levels)
    }
}

fn pcm<'a>(block: &'a mut [Frame], levels: &[f32]) -> &'a [u8] {
    for (frame, level) in block.iter_mut().zip(levels.iter().cycle()) {
        frame[0] = (frame[0] * level).clamp(-1.0, 1.0);
        frame[1] = (frame[1] * level).clamp(-1.0, 1.0);
    }
    // Windows uses little-endian floats. The interleaved block already has
    // FFmpeg's f32le layout, including when separate tracks are enabled.
    bytemuck::cast_slice(block)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unity_and_limiter_release_match_full_sample_pass() {
        let mut levels = [1., 1.];
        let mut expected = levels;
        for peak in [0.5, 2., 0.9]
            .into_iter()
            .chain(std::iter::repeat_n(0.6, 45))
        {
            let mut block = [[peak, -peak], [0.75, -0.5]];
            let mut reference = block;
            let peaks: [f32; 2] = [peak, 0.75];
            for (level, peak) in expected.iter_mut().zip(peaks) {
                *level = (*level + 0.025_f32).min(1.0 / peak.max(1.0));
            }
            assert_eq!(
                limited_pcm(&mut block, &mut levels, &peaks),
                pcm(&mut reference, &expected)
            );
            assert_eq!(levels, expected);
        }
    }

    #[test]
    fn pcm_is_interleaved_limited_and_reuses_the_mix() {
        let mut block = [[3., -3.], [0.25, -0.5], [-1., 0.5], [0.5, -1.]];
        let start = block.as_ptr().cast::<u8>();
        let bytes = pcm(&mut block, &[0.5, 1.]);
        assert_eq!(bytes.as_ptr(), start);
        let expected = [1., -1., 0.25, -0.5, -0.5, 0.25, 0.5, -1.];
        assert_eq!(bytes, expected.map(f32::to_le_bytes).as_flattened());
    }

    fn source(kind: Kind, frame: Frame) -> Source {
        let queue = new_queue();
        queue.lock().unwrap().push_back(frame);
        Source { kind, queue }
    }

    fn app(name: &str) -> App {
        App {
            key: name.into(),
            name: name.into(),
            pids: vec![],
            icon: None,
            active: true,
        }
    }

    #[test]
    fn live_gains_and_stereo_routing() {
        let settings = Settings {
            enabled: true,
            separate: true,
            ..Default::default()
        };
        let mut plan = Plan::layout(true, true, settings, Some(vec![app("Music")]));
        assert_eq!(
            plan.names(),
            ["Mix", "Music", "", "", "", "Other apps", "Microphone"]
        );
        assert!(plan.assign("Late"));
        assert!(!plan.assign("Late"));
        plan.settings.apps.entry("Music".into()).or_default().volume = 50;
        let mut block = [[0.0; 2]; 7];
        let music = source(Kind::App("Music".into()), [1.0, -1.0]);
        add_source(&plan, &music, &mut block);
        add_source(
            &plan,
            &source(Kind::App("Late".into()), [0.25, 0.0]),
            &mut block,
        );
        add_source(&plan, &source(Kind::Mic, [0.25, 0.5]), &mut block);
        assert_eq!(
            block,
            [
                [1.0, 0.0],
                [0.5, -0.5],
                [0.25, 0.0],
                [0.0; 2],
                [0.0; 2],
                [0.0; 2],
                [0.25, 0.5]
            ]
        );
        plan.settings.apps.get_mut("Music").unwrap().muted = true;
        music.queue.lock().unwrap().push_back([1.0; 2]);
        block.fill([0.0; 2]);
        add_source(&plan, &music, &mut block);
        assert_eq!(block, [[0.0; 2]; 7]);
        assert!(music.queue.lock().unwrap().is_empty());
    }

    #[test]
    fn video_only_has_no_audio_pipe_or_mapping() {
        let plan = Plan::new(false, false, &Settings::default()).unwrap();
        let mut cmd = Command::new("ffmpeg");
        plan.input(&mut cmd);
        plan.output(&mut cmd);
        assert!(plan.names().is_empty());
        assert_eq!(cmd.get_args().len(), 0);
    }

    #[test]
    fn silent_microphone_does_not_attenuate_system_audio() {
        let mut plan = Plan::new(true, true, &Settings::default()).unwrap();
        for (volume, expected) in [(100, 0.1), (200, 0.2), (999, 0.4)] {
            plan.settings.system.volume = volume;
            let mut block = [[0.0; 2]];
            add_source(&plan, &source(Kind::System, [0.1; 2]), &mut block);
            add_source(&plan, &source(Kind::Mic, [0.0; 2]), &mut block);
            assert_eq!(block, [[expected; 2]]);
        }
    }

    #[test]
    fn game_gain_matches_mix_with_silent_mic() {
        let mut plan = Plan::layout(
            true,
            true,
            Settings {
                enabled: true,
                separate: true,
                ..Default::default()
            },
            Some(vec![app("Game")]),
        );
        let mut block = [[0.0; 2]; 7];
        plan.settings.apps.entry("Game".into()).or_default().volume = 250;
        add_source(
            &plan,
            &source(Kind::App("Game".into()), [0.1, -0.2]),
            &mut block,
        );
        add_source(&plan, &source(Kind::Mic, [0.0; 2]), &mut block);
        assert_eq!(block[0], [0.25, -0.5]);
        assert_eq!(block[1], block[0]);
    }

    #[test]
    fn simple_mode_preserves_original_balance() {
        let plan = Plan::new(true, true, &Settings::default()).unwrap();
        assert_eq!(plan.names(), ["Mix"]);
        let mut block = [[0.0; 2]; 2];
        add_source(&plan, &source(Kind::System, [1.0, 0.0]), &mut block);
        add_source(&plan, &source(Kind::Mic, [0.0, -1.0]), &mut block);
        assert_eq!(block, [[1.0, -1.0], [0.0, 0.0]]);
    }
}
