use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    sync::Arc,
};

const MAX_BYTES: usize = 128 * 1024 * 1024;
const TIMESCALE: u64 = 90_000;

fn header(input: &mut impl Read, bytes: &mut [u8; 16]) -> Result<(usize, usize)> {
    input.read_exact(&mut bytes[..8])?;
    let size = u32::from_be_bytes(bytes[..4].try_into().unwrap());
    let (len, size) = if size == 1 {
        input.read_exact(&mut bytes[8..])?;
        (16, u64::from_be_bytes(bytes[8..].try_into().unwrap()))
    } else {
        (8, u64::from(size))
    };
    ensure!(
        (len as u64..=MAX_BYTES as u64).contains(&size),
        "invalid MP4 box size {size}"
    );
    Ok((len, size as usize))
}

// A normal 2-second GOP at 100 Mbps is about 25 MB. Reuse that storage
// for the next read, but do not pin exceptional spikes or copy live saves.
pub fn recycle(data: Arc<Vec<u8>>) -> Option<Vec<u8>> {
    if data.capacity() > MAX_BYTES / 4 {
        return None;
    }
    Arc::try_unwrap(data).ok()
}

pub fn read_stream(
    input: impl Read,
    mut spare: impl FnMut() -> Vec<u8>,
    mut emit: impl FnMut(Vec<u8>) -> Result<()>,
) -> Result<()> {
    let mut input = BufReader::new(input);
    let mut bytes = [0; 16];
    let mut pending = Vec::new();
    let mut used = 0;
    let mut initialized = false;
    while !input.fill_buf()?.is_empty() {
        let (len, size) = header(&mut input, &mut bytes)?;
        let complete = match (&bytes[4..8], initialized, used == 0) {
            (b"ftyp", false, true) => false,
            (b"moof", true, true) => {
                // Wait for the next header before checking for a returned buffer.
                // Keep initialized bytes so large payloads need no second zero fill.
                pending = spare();
                false
            }
            (b"moov", false, false) | (b"mdat", true, false) => true,
            (b"ftyp" | b"moov" | b"moof" | b"mdat", _, _) => bail!("unexpected MP4 box order"),
            _ => {
                let skip = (size - len) as u64;
                ensure!(
                    std::io::copy(&mut input.by_ref().take(skip), &mut std::io::sink())? == skip,
                    "truncated MP4 box"
                );
                continue;
            }
        };
        let end = used + size;
        ensure!(end <= MAX_BYTES, "MP4 fragment exceeds buffer capacity");
        if complete && pending.capacity() > end.saturating_mul(2).max(256 * 1024) {
            // Do not pin a large action scene's allocation through an idle scene.
            pending.truncate(used);
            pending.shrink_to(end);
        }
        if pending.len() < end {
            pending.reserve_exact(end - pending.len());
            pending.resize(end, 0);
        }
        pending[used..used + len].copy_from_slice(&bytes[..len]);
        input.read_exact(&mut pending[used + len..end])?;
        used = end;
        if complete {
            pending.truncate(used);
            emit(std::mem::take(&mut pending))?;
            used = 0;
            initialized = true;
        }
    }
    ensure!(initialized && used == 0, "incomplete fragmented MP4 stream");
    Ok(())
}

fn next_box<'a>(input: &mut &'a [u8]) -> Option<([u8; 4], &'a [u8])> {
    let mut bytes = [0; 16];
    let (len, size) = header(input, &mut bytes).ok()?;
    let payload = input.split_off(..size - len)?;
    Some((bytes[4..8].try_into().ok()?, payload))
}

fn word(data: &mut &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(data.split_off(..4)?.try_into().ok()?))
}

fn run_ticks(mut run: &[u8], default: Option<u32>) -> Option<u64> {
    let flags = word(&mut run)?;
    let count = word(&mut run)?;
    if flags & 0x100 == 0 {
        return Some(u64::from(count) * u64::from(default?));
    }
    // Optional data offset and first sample flags precede the sample table.
    run = run.get(4 * (flags & 0x5).count_ones() as usize..)?;
    let stride = 4 * (flags & 0xf00).count_ones() as usize;
    let samples = run.get(..stride.checked_mul(count as usize)?)?;
    samples
        .chunks_exact(stride)
        .try_fold(0u64, |sum, mut sample| {
            sum.checked_add(u64::from(word(&mut sample)?))
        })
}

fn video_ticks(mut fragment: &[u8]) -> Option<u64> {
    let (kind, mut moof) = next_box(&mut fragment)?;
    if &kind != b"moof" {
        return None;
    }
    let mut ticks = 0u64;
    while !moof.is_empty() {
        let (kind, mut traf) = next_box(&mut moof)?;
        if &kind != b"traf" {
            continue;
        }
        let (kind, mut tfhd) = next_box(&mut traf)?;
        if &kind != b"tfhd" || tfhd.len() < 8 {
            return None;
        }
        let flags = word(&mut tfhd)?;
        if word(&mut tfhd)? != 1 {
            continue;
        }
        let default = if flags & 8 != 0 {
            // base_data_offset (64 bits), then sample_description_index (32 bits).
            tfhd = tfhd.get((8 * (flags & 1) + 4 * ((flags >> 1) & 1)) as usize..)?;
            Some(word(&mut tfhd)?)
        } else {
            None
        };
        while !traf.is_empty() {
            let (kind, payload) = next_box(&mut traf)?;
            if &kind == b"trun" {
                ticks = ticks.checked_add(run_ticks(payload, default)?)?;
            }
        }
    }
    (ticks > 0).then_some(ticks)
}

#[derive(Default)]
pub struct Ring {
    limit: u64,
    ticks: u64,
    bytes: usize,
    fragments: VecDeque<(u64, Arc<Vec<u8>>)>,
}

impl Ring {
    pub fn new(seconds: u32) -> Self {
        Self {
            limit: u64::from(seconds) * TIMESCALE,
            ..Self::default()
        }
    }

    pub fn resize(&mut self, seconds: u32) {
        self.limit = u64::from(seconds) * TIMESCALE;
        self.trim();
    }

    pub fn push(&mut self, fragment: Arc<Vec<u8>>) -> Option<Arc<Vec<u8>>> {
        if self.limit == 0 || fragment.len() > MAX_BYTES {
            return None;
        }
        let ticks = video_ticks(&fragment)?;
        self.ticks = self.ticks.checked_add(ticks)?;
        // Recycled buffers can retain spare capacity after a large fragment.
        self.bytes += fragment.capacity();
        self.fragments.push_back((ticks, fragment));
        self.trim()
    }

    fn trim(&mut self) -> Option<Arc<Vec<u8>>> {
        let mut spare = None;
        // Keep the whole fragment that crosses the requested start time.
        while let Some((oldest, _)) = self.fragments.front() {
            if self.bytes <= MAX_BYTES && self.ticks - oldest < self.limit {
                break;
            }
            let (ticks, data) = self.fragments.pop_front().unwrap();
            self.ticks -= ticks;
            self.bytes -= data.capacity();
            spare = Some(data);
        }
        spare
    }

    pub fn snapshot(&self, seconds: u32) -> Vec<Arc<Vec<u8>>> {
        let mut remaining = u64::from(seconds) * TIMESCALE;
        let mut result = Vec::new();
        for (ticks, data) in self.fragments.iter().rev() {
            if remaining == 0 {
                break;
            }
            result.push(Arc::clone(data));
            remaining = remaining.saturating_sub(*ticks);
        }
        result.reverse();
        result
    }

    pub fn duration(&self) -> f64 {
        self.ticks as f64 / TIMESCALE as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = (8 + payload.len() as u32).to_be_bytes();
        [&size[..], kind, payload].concat()
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|n| n.to_be_bytes()).collect()
    }

    fn fragment(duration: u32) -> Arc<Vec<u8>> {
        let tfhd = atom(b"tfhd", &words(&[0x20008, 1, duration]));
        let trun = atom(b"trun", &words(&[1, 2, 100]));
        let traf = atom(b"traf", &[tfhd, trun].concat());
        [atom(b"moof", &traf), atom(b"mdat", &[1])].concat().into()
    }

    #[test]
    fn emits_complete_pairs_and_skips_metadata() {
        let init = [atom(b"ftyp", b"isom"), atom(b"moov", &[])].concat();
        let media = fragment(45000);
        let free = atom(b"free", &[0; 10]);
        let stream = [&init[..], &free, &media, &media, &atom(b"mfra", &[])].concat();
        let mut output = Vec::new();
        read_stream(&stream[..], Vec::new, |data| {
            output.push(data);
            Ok(())
        })
        .unwrap();
        assert_eq!(output, [init, media.to_vec(), media.to_vec()]);
        for cut in [1, 8, stream.len() - 9] {
            assert!(read_stream(&stream[..cut], Vec::new, |_| Ok(())).is_err());
        }
        assert!(read_stream(&stream[..], Vec::new, |_| bail!("stop")).is_err());
    }

    #[test]
    fn reused_storage_never_emits_stale_or_truncated_bytes() {
        let init = [atom(b"ftyp", b"isom"), atom(b"moov", &[])].concat();
        let media = fragment(45000);
        let mut stream = [&init[..], &media].concat();
        let mut spare = vec![0xaa; 4096];
        let start = spare.as_ptr();
        let mut output = Vec::new();
        read_stream(
            &stream[..],
            || std::mem::take(&mut spare),
            |data| {
                output.push(data);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(output[1].as_ptr(), start);
        assert_eq!(output, [init, media.to_vec()]);
        stream.pop();
        assert!(read_stream(&stream[..], || vec![0xaa; 4096], |_| Ok(())).is_err());
    }

    #[test]
    fn contiguous_timestamps_write_once_and_gaps_are_rebased() {
        let build = |start: u64| {
            let tfhd = atom(b"tfhd", &words(&[0x20008, 1, 45000]));
            let tfdt = atom(b"tfdt", &[&[1, 0, 0, 0][..], &start.to_be_bytes()].concat());
            let trun = atom(b"trun", &words(&[0, 2]));
            atom(b"moof", &atom(b"traf", &[tfhd, tfdt, trun].concat()))
        };
        #[derive(Default)]
        struct Output(Vec<u8>, usize);
        impl std::io::Write for Output {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.extend_from_slice(buf);
                self.1 += 1;
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut clock = Timeline::default();
        let mut output = Output::default();
        clock.write(&mut output, &build(0)).unwrap();
        assert_eq!(output.1, 1);
        clock.write(&mut output, &build(180000)).unwrap();
        assert_eq!(output.0, [build(0), build(90000)].concat());
        assert_eq!(clock.seconds(), 2.);
    }

    #[test]
    fn sums_video_runs_with_overrides_and_ignores_audio() {
        let audio = atom(b"traf", &atom(b"tfhd", &words(&[0, 2])));
        let tfhd = atom(b"tfhd", &words(&[11, 1, 0, 0, 1, 3000]));
        let fixed = atom(b"trun", &words(&[0, 2]));
        let variable = atom(
            b"trun",
            &words(&[0xb05, 2, 100, 0, 2000, 50, 0, 4000, 60, 0]),
        );
        let video = atom(b"traf", &[tfhd, fixed, variable].concat());
        let data = atom(b"moof", &[audio, video].concat());
        assert_eq!(video_ticks(&data), Some(12000));
        assert_eq!(video_ticks(&data[..data.len() - 1]), None);
    }

    #[test]
    fn day_of_rolling_replay_keeps_snapshots_stable_and_bounds_storage() {
        // Two half-second fragments per second. Check logical time without a real-time wait.
        let mut ring = Ring::new(30);
        let sample = fragment(22500);
        let mut saved: Vec<Arc<Vec<u8>>> = Vec::new();
        let mut spare = None;
        for i in 0..(24 * 60 * 60 * 2u32) {
            if i % 1200 == 0 {
                ring.resize(if i % 2400 == 0 { 30 } else { 15 });
            }
            let mut bytes = spare.take().unwrap_or_else(|| sample.to_vec());
            *bytes.last_mut().unwrap() = i as u8;
            spare = ring.push(Arc::new(bytes)).and_then(recycle);
            assert!(ring.bytes <= MAX_BYTES && ring.ticks <= ring.limit);
            if i % 120 == 119 {
                if let Some(previous) = saved.last() {
                    assert_eq!(previous.last(), Some(&((i - 120) as u8)));
                }
                saved = ring.snapshot(15);
                assert_eq!(saved.len(), 30);
                for (offset, frame) in saved.iter().rev().enumerate() {
                    assert_eq!(frame.last(), Some(&((i - offset as u32) as u8)));
                }
            }
        }
        ring.resize(0);
        assert_eq!((ring.bytes, ring.ticks, ring.fragments.len()), (0, 0, 0));
    }

    #[test]
    fn high_bitrate_reuses_evictions_without_exceeding_the_ram_cap() {
        let mut ring = Ring::new(30);
        let mut spare = None;
        let mut allocations = 0;
        for _ in 0..100 {
            // Reserve 100 Mbps x 2 seconds without filling 25 MB of dummy video.
            let data = spare.take().unwrap_or_else(|| {
                allocations += 1;
                let mut data = Vec::with_capacity(25_000_000);
                data.extend_from_slice(&fragment(90000));
                data
            });
            spare = ring.push(Arc::new(data)).and_then(recycle);
            assert!(ring.bytes <= MAX_BYTES);
        }
        assert_eq!(allocations, 6);
        assert_eq!(ring.duration(), 10.);
        let save = ring.snapshot(10);
        assert!(
            ring.push(Arc::new(spare.unwrap()))
                .and_then(recycle)
                .is_none()
        );
        assert_eq!(save.len(), 5);
    }

    #[test]
    fn recycled_capacity_counts_toward_budget_and_saved_frames_stay_shared() {
        let mut ring = Ring::new(1);
        let mut padded = Vec::with_capacity(4096);
        padded.extend_from_slice(&fragment(45000));
        assert!(ring.push(Arc::new(padded)).is_none());
        assert_eq!(ring.bytes, 4096);
        let saved = ring.snapshot(1);
        let next = fragment(45000);
        let spare = ring.push(next.clone()).unwrap();
        assert!(Arc::ptr_eq(&saved[0], &spare));
        assert!(Arc::try_unwrap(spare).is_err());
        assert_eq!(ring.bytes, next.capacity());
        drop(next);
        assert!(Arc::try_unwrap(ring.push(fragment(45000)).unwrap()).is_ok());
    }

    #[test]
    fn retains_whole_fragments_and_shares_chronological_snapshots() {
        let mut ring = Ring::new(2);
        let a = fragment(67500);
        let b = fragment(45000);
        ring.push(a.clone());
        ring.push(b.clone());
        assert_eq!(ring.duration(), 2.5);
        assert!(ring.snapshot(0).is_empty());
        assert_eq!(ring.snapshot(1), std::slice::from_ref(&b));
        let saved = ring.snapshot(2);
        assert!(Arc::ptr_eq(&saved[0], &a));
        ring.push(b.clone());
        assert_eq!(ring.duration(), 2.0);
        assert_eq!(ring.snapshot(10), [b.clone(), b.clone()]);
        ring.resize(1);
        assert_eq!(ring.duration(), 1.);
        ring.resize(4);
        assert_eq!(ring.duration(), 1.);
        ring.push(b.clone());
        assert_eq!(ring.duration(), 2.);
        ring.resize(0);
        assert_eq!(ring.bytes, 0);
        assert_eq!(saved, [a, b]);
    }
}

#[derive(Default)]
pub struct Timeline {
    ticks: [u64; 32],
}
impl Timeline {
    pub fn seconds(&self) -> f64 {
        self.ticks[0] as f64 / TIMESCALE as f64
    }
    pub fn write_snapshot(
        &mut self,
        out: &mut impl Write,
        pieces: Vec<Arc<Vec<u8>>>,
    ) -> Result<()> {
        let mut writer = std::io::BufWriter::with_capacity(32 * 1024, out);
        for piece in pieces {
            self.write(&mut writer, &piece)?;
        }
        writer.flush()?;
        Ok(())
    }

    pub fn write(&mut self, out: &mut impl std::io::Write, fragment: &[u8]) -> Result<()> {
        let mut boxes = fragment;
        let (_, mut moof) = next_box(&mut boxes).context("Missing movie fragment")?;
        let mut pos = 0;
        while !moof.is_empty() {
            let (kind, mut traf) = next_box(&mut moof).context("Invalid movie fragment")?;
            if &kind != b"traf" {
                continue;
            }
            let (_, mut head) = next_box(&mut traf).context("Missing track")?;
            let flags = word(&mut head).context("Missing flags")?;
            let id = word(&mut head).context("Missing track id")?;
            ensure!(
                (1..=self.ticks.len() as u32).contains(&id),
                "Unexpected track"
            );
            let tick = &mut self.ticks[(id - 1) as usize];
            let default = if flags & 8 != 0 {
                head = head
                    .get((8 * (flags & 1) + 4 * ((flags >> 1) & 1)) as usize..)
                    .context("Invalid track")?;
                word(&mut head)
            } else {
                None
            };
            while !traf.is_empty() {
                let (kind, data) = next_box(&mut traf).context("Invalid sample run")?;
                if &kind == b"tfdt" {
                    ensure!(
                        data.len() == 12 && data[0] == 1,
                        "Expected 64-bit timestamps"
                    );
                    // An uninterrupted recording normally starts at zero. Leave
                    // matching timestamps in place for a single contiguous write.
                    if data[4..] == tick.to_be_bytes() {
                        continue;
                    }
                    let start = data.as_ptr() as usize - fragment.as_ptr() as usize + 4;
                    out.write_all(&fragment[pos..start])?;
                    out.write_all(&tick.to_be_bytes())?;
                    pos = start + 8;
                } else if &kind == b"trun" {
                    *tick += run_ticks(data, default).context("Missing sample duration")?;
                }
            }
        }
        out.write_all(&fragment[pos..])?;
        Ok(())
    }
}
