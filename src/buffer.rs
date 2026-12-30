use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, Write},
    os::windows::fs::OpenOptionsExt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

const MAX_BYTES: usize = 128 * 1024 * 1024;
const REPLAY_BYTES: usize = 512 * 1024 * 1024;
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

const HOT_BYTES: usize = 64 * 1024 * 1024;
type Data = Arc<Vec<u8>>;

#[derive(Clone)]
pub enum Piece {
    Memory(Data),
    Disk(Arc<Mutex<File>>, usize),
}

impl Piece {
    fn read_into<'a>(&'a self, scratch: &'a mut Vec<u8>) -> Result<&'a [u8]> {
        match self {
            Self::Memory(data) => Ok(data),
            Self::Disk(file, len) => {
                // Keep the largest initialized buffer across reads of varying sizes.
                if scratch.len() < *len {
                    scratch.reserve_exact(*len - scratch.len());
                    scratch.resize(*len, 0);
                }
                let bytes = &mut scratch[..*len];
                let mut file = file.lock().unwrap();
                file.rewind()?;
                file.read_exact(bytes)?;
                Ok(bytes)
            }
        }
    }

    #[cfg(test)]
    fn read(&self) -> Result<Data> {
        match self {
            Self::Memory(data) => Ok(data.clone()),
            Self::Disk(..) => Ok(Arc::new(self.read_into(&mut Vec::new())?.to_vec())),
        }
    }
}

fn cache_file(data: &[u8]) -> Result<File> {
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir();
    ensure!(
        fs2::available_space(&dir)? > 1024 * 1024 * 1024 + data.len() as u64,
        "Low disk space"
    );
    let path = dir.join(format!(
        "still-{}-{}.cache",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)?;
    file.write_all(data)?;
    Ok(file)
}

// At most one write is outstanding. Capture never waits for the cache.
struct Cache {
    tx: mpsc::SyncSender<Data>,
    rx: mpsc::Receiver<(Data, Result<File>)>,
    busy: bool,
}

impl Cache {
    fn start() -> std::io::Result<Self> {
        let (tx, work) = mpsc::sync_channel::<Data>(1);
        let (done, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("replay-cache".into())
            .spawn(move || {
                while let Ok(data) = work.recv() {
                    let result = cache_file(&data);
                    if done.send((data, result)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            tx,
            rx,
            busy: false,
        })
    }
}

#[derive(Default)]
pub struct Ring {
    limit: u64,
    ticks: u64,
    bytes: usize,
    fragments: VecDeque<(u64, usize, Piece)>,
    resident: usize,
    cache: Option<Cache>,
    cache_failed: bool,
    disk_cache: bool,
}

impl Ring {
    pub fn new(seconds: u32, disk_cache: bool) -> Self {
        Self {
            disk_cache,
            limit: u64::from(seconds) * TIMESCALE,
            ..Self::default()
        }
    }

    pub fn reset(&mut self, seconds: u32) {
        *self = Self::new(seconds, self.disk_cache);
    }

    fn budget(&self) -> usize {
        if self.disk_cache {
            REPLAY_BYTES
        } else {
            MAX_BYTES
        }
    }

    pub fn resize(&mut self, seconds: u32) {
        self.limit = u64::from(seconds) * TIMESCALE;
        self.trim(self.budget());
    }

    pub fn push(&mut self, fragment: Arc<Vec<u8>>) -> Option<Arc<Vec<u8>>> {
        if self.limit == 0 || fragment.len() > MAX_BYTES {
            return None;
        }
        let ticks = video_ticks(&fragment)?;
        self.ticks = self.ticks.checked_add(ticks)?;
        // Recycled vectors may have spare capacity beyond the encoded payload.
        self.bytes += fragment.capacity();
        self.resident += fragment.capacity();
        self.fragments
            .push_back((ticks, fragment.capacity(), Piece::Memory(fragment)));
        let spare = self.finish_write();
        let evicted = self.trim(self.budget());
        self.schedule_write();
        evicted.or(spare)
    }

    fn finish_write(&mut self) -> Option<Data> {
        let cache = self.cache.as_mut()?;
        if !cache.busy {
            return None;
        }
        let (data, result) = cache.rx.try_recv().ok()?;
        cache.busy = false;
        let Ok(file) = result else {
            // Keep the originals in memory for the rest of this replay session.
            self.cache_failed = true;
            self.cache = None;
            return None;
        };
        if let Some((_, size, piece)) = self
            .fragments
            .iter_mut()
            .find(|(_, _, p)| matches!(p, Piece::Memory(v) if Arc::ptr_eq(v, &data)))
        {
            *piece = Piece::Disk(Arc::new(Mutex::new(file)), data.len());
            self.resident -= *size;
            // Files contain the payload only. Release unused vector capacity.
            self.bytes -= *size - data.len();
            *size = data.len();
        }
        Some(data)
    }

    fn schedule_write(&mut self) {
        if !self.disk_cache || self.cache_failed || self.resident <= HOT_BYTES {
            return;
        }
        if self.cache.is_none() {
            self.cache = Cache::start().ok();
        }
        let Some(cache) = self.cache.as_mut() else {
            self.cache_failed = true;
            return;
        };
        if !cache.busy
            && let Some(data) = self.fragments.iter().find_map(|(_, _, p)| match p {
                Piece::Memory(data) => Some(data.clone()),
                Piece::Disk(..) => None,
            })
        {
            cache.busy = cache.tx.try_send(data).is_ok();
        }
    }

    fn trim(&mut self, budget: usize) -> Option<Data> {
        let mut spare = None;
        while let Some((oldest, _, _)) = self.fragments.front() {
            if self.bytes <= budget && self.ticks - oldest < self.limit {
                break;
            }
            let (ticks, size, piece) = self.fragments.pop_front().unwrap();
            self.ticks -= ticks;
            self.bytes -= size;
            if let Piece::Memory(data) = piece {
                self.resident -= size;
                spare = Some(data);
            }
        }
        spare
    }

    pub fn snapshot(&self, seconds: u32) -> Vec<Piece> {
        let mut remaining = u64::from(seconds) * TIMESCALE;
        let mut result = Vec::new();
        for (ticks, _, data) in self.fragments.iter().rev() {
            if remaining == 0 {
                break;
            }
            result.push(data.clone());
            remaining = remaining.saturating_sub(*ticks);
        }
        result.reverse();
        result
    }

    #[cfg(test)]
    fn contents(&self, seconds: u32) -> Vec<Data> {
        self.snapshot(seconds)
            .iter()
            .map(|p| p.read().unwrap())
            .collect()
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
    fn ram_only_never_starts_a_cache_and_reset_preserves_the_choice() {
        let mut ring = Ring::new(30, false);
        let mut data = Vec::with_capacity(HOT_BYTES + 1);
        data.extend_from_slice(&fragment(45000));
        ring.push(Arc::new(data));
        assert!(ring.cache.is_none());
        assert_eq!(ring.budget(), MAX_BYTES);
        ring.reset(15);
        assert!(!ring.disk_cache);
        let mut ring = Ring::new(30, true);
        ring.reset(15);
        assert_eq!(ring.budget(), REPLAY_BYTES);
    }

    #[test]
    fn background_cache_preserves_bytes_across_reset() {
        let mut ring = Ring::new(30, true);
        let original = fragment(45000);
        let mut padded = Vec::with_capacity(HOT_BYTES + 1);
        padded.extend_from_slice(&original);
        ring.push(Arc::new(padded));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while ring.finish_write().is_none() {
            assert!(!ring.cache_failed && std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let saved = ring.snapshot(30);
        assert!(matches!(saved[0], Piece::Disk(..)));
        ring.reset(30);
        assert_eq!(saved[0].read().unwrap(), original);
    }

    #[test]
    fn cached_fragment_charges_only_the_written_payload() {
        let mut padded = Vec::with_capacity(4096);
        padded.extend_from_slice(&fragment(45000));
        let size = padded.len();
        let mut ring = completed_cache_write(Ok(cache_file(&padded).unwrap()), Arc::new(padded));
        assert_eq!(ring.bytes, size);
        ring.resize(0);
        assert_eq!((ring.bytes, ring.resident), (0, 0));
    }

    fn completed_cache_write(result: Result<File>, data: Data) -> Ring {
        let mut ring = Ring::new(1, true);
        ring.push(data.clone());
        let (tx, _work) = mpsc::sync_channel(1);
        let (done, rx) = mpsc::channel();
        done.send((data, result)).unwrap();
        ring.cache = Some(Cache { tx, rx, busy: true });
        ring.finish_write();
        ring
    }

    #[test]
    fn cache_reads_reuse_storage_and_reject_truncation() {
        let mut scratch = Vec::new();
        let file = Arc::new(Mutex::new(cache_file(&[7; 4096]).unwrap()));
        let large = Piece::Disk(file.clone(), 4096);
        let small = Piece::Disk(file.clone(), 16);
        let ptr = large.read_into(&mut scratch).unwrap().as_ptr();
        let bytes = small.read_into(&mut scratch).unwrap();
        assert_eq!(bytes, &[7; 16]);
        assert_eq!(ptr, bytes.as_ptr());
        file.lock().unwrap().set_len(4).unwrap();
        assert!(small.read_into(&mut scratch).is_err());
    }

    #[test]
    fn cached_snapshot_survives_eviction_and_concurrent_saves() {
        let first = fragment(45000);
        let mut ring = completed_cache_write(Ok(cache_file(&first).unwrap()), first.clone());
        assert_eq!(ring.resident, 0);
        let saved = ring.snapshot(1);
        ring.push(fragment(90000));
        drop(ring);
        let second = saved[0].clone();
        let reader = std::thread::spawn(move || second.read().unwrap());
        assert_eq!(saved[0].read().unwrap(), first);
        assert_eq!(reader.join().unwrap(), first);
    }

    #[test]
    fn failed_cache_write_keeps_replay_in_memory() {
        let first = fragment(45000);
        let ring = completed_cache_write(Err(anyhow::anyhow!("disk full")), first.clone());
        assert!(ring.cache_failed);
        assert_eq!(ring.resident, first.capacity());
        assert_eq!(ring.contents(1), [first]);
    }

    #[test]
    fn replay_counts_allocated_capacity_and_returns_only_evicted_storage() {
        let mut ring = Ring::new(30, false);
        let mut padded = Vec::with_capacity(4096);
        padded.extend_from_slice(&fragment(45000));
        assert!(ring.push(Arc::new(padded)).is_none());
        let saved = ring.contents(1);
        let latest = fragment(45000);
        ring.push(latest.clone());
        let old = ring.trim(4096).unwrap();
        assert!(Arc::ptr_eq(&saved[0], &old));
        assert!(Arc::try_unwrap(old).is_err());
        assert_eq!(ring.bytes, latest.capacity());
        assert_eq!(ring.contents(30), [latest]);
        drop(saved);
        ring.resize(1);
        let spare = ring.push(fragment(45000)).unwrap();
        assert!(Arc::try_unwrap(spare).is_ok());
    }

    #[test]
    fn retains_whole_fragments_and_shares_chronological_snapshots() {
        let mut ring = Ring::new(2, false);
        let a = fragment(67500);
        let b = fragment(45000);
        ring.push(a.clone());
        ring.push(b.clone());
        assert_eq!(ring.duration(), 2.5);
        assert!(ring.contents(0).is_empty());
        assert_eq!(ring.contents(1), std::slice::from_ref(&b));
        let saved = ring.contents(2);
        assert!(Arc::ptr_eq(&saved[0], &a));
        ring.push(b.clone());
        assert_eq!(ring.duration(), 2.0);
        assert_eq!(ring.contents(10), [b.clone(), b.clone()]);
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
    pub fn write_snapshot(&mut self, out: &mut impl Write, pieces: Vec<Piece>) -> Result<()> {
        let mut scratch = Vec::new();
        // Coalesce timestamp patches while allowing large payloads to bypass the buffer.
        let mut writer = std::io::BufWriter::with_capacity(32 * 1024, out);
        for piece in pieces {
            self.write(&mut writer, piece.read_into(&mut scratch)?)?;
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
