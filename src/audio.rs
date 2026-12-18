use anyhow::{Context, Result, bail, ensure};
use cpal::{
    FromSample, SampleFormat, SizedSample, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::VecDeque,
    io::Write,
    process::ChildStdin,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const RATE: u32 = 48_000;
const BLOCK: usize = 480;
const PERIOD: Duration = Duration::from_millis(10);
const CAPACITY: usize = BLOCK * 20;
type Frame = [f32; 2];
type Queue = Arc<Mutex<VecDeque<Frame>>>;

pub struct Audio {
    streams: Vec<Stream>,
    stop: mpsc::Sender<()>,
    done: mpsc::Receiver<()>,
}

impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        self.streams.clear();
        // Let the caller terminate FFmpeg if it stopped reading its pipe.
        let _ = self.done.recv_timeout(Duration::from_millis(100));
    }
}

pub fn start(system: bool, mic: bool, input: ChildStdin) -> Result<Audio> {
    let host = cpal::default_host();
    let mut streams = Vec::new();
    let mut queues = Vec::new();
    for (loopback, enabled) in [(true, system), (false, mic)] {
        if !enabled {
            continue;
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
        let queue = Arc::new(Mutex::new(VecDeque::with_capacity(CAPACITY)));
        let stream = match config.sample_format() {
            SampleFormat::F32 => capture::<f32>,
            SampleFormat::I16 => capture::<i16>,
            SampleFormat::I32 => capture::<i32>,
            SampleFormat::U8 => capture::<u8>,
            SampleFormat::I64 => capture::<i64>,
            format => bail!("Unsupported capture format {format:?}"),
        }(&device, &config.config(), queue.clone())?;
        streams.push(stream);
        queues.push(queue);
    }
    for stream in &streams {
        stream.play()?;
    }
    let (stop, stopping) = mpsc::channel();
    let (finished, done) = mpsc::channel();
    thread::Builder::new()
        .name("audio-mix".into())
        .spawn(move || {
            mix(input, queues, stopping);
            let _ = finished.send(());
        })?;
    Ok(Audio {
        streams,
        stop,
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

fn mix(mut input: ChildStdin, queues: Vec<Queue>, stop: mpsc::Receiver<()>) {
    let mut deadline = Instant::now() + PERIOD;
    let gain = if queues.len() > 1 { 0.5 } else { 1.0 };
    loop {
        let wait = deadline.saturating_duration_since(Instant::now());
        if !matches!(
            stop.recv_timeout(wait),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
        deadline += PERIOD;
        let mut block = [[0.0f32; 2]; BLOCK];
        for queue in &queues {
            let Ok(mut frames) = queue.lock() else {
                continue;
            };
            let count = BLOCK.min(frames.len());
            for (out, frame) in block.iter_mut().zip(frames.drain(..count)) {
                out[0] += gain * frame[0];
                out[1] += gain * frame[1];
            }
        }
        let mut bytes = [0u8; BLOCK * 8];
        for (dst, sample) in bytes
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(block.into_iter().flatten())
        {
            dst.copy_from_slice(&sample.clamp(-1.0, 1.0).to_le_bytes());
        }
        if input.write_all(&bytes).is_err() {
            break;
        }
    }
}
