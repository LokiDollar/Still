use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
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

pub fn read_stream(input: impl Read, mut emit: impl FnMut(Vec<u8>) -> Result<()>) -> Result<()> {
    let mut input = BufReader::new(input);
    let mut bytes = [0; 16];
    let mut pending = Vec::new();
    let mut initialized = false;
    while !input.fill_buf()?.is_empty() {
        let (len, size) = header(&mut input, &mut bytes)?;
        let complete = match (&bytes[4..8], initialized, pending.is_empty()) {
            (b"ftyp", false, true) | (b"moof", true, true) => false,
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
        let end = pending.len() + size;
        ensure!(end <= MAX_BYTES, "MP4 fragment exceeds buffer capacity");
        pending.extend_from_slice(&bytes[..len]);
        let start = pending.len();
        pending.resize(end, 0);
        input.read_exact(&mut pending[start..])?;
        if complete {
            emit(std::mem::take(&mut pending))?;
            initialized = true;
        }
    }
    ensure!(
        initialized && pending.is_empty(),
        "incomplete fragmented MP4 stream"
    );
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

    pub fn push(&mut self, fragment: Arc<Vec<u8>>) {
        if self.limit == 0 || fragment.len() > MAX_BYTES {
            return;
        }
        let Some(ticks) = video_ticks(&fragment) else {
            return;
        };
        let Some(total) = self.ticks.checked_add(ticks) else {
            return;
        };
        self.ticks = total;
        self.bytes += fragment.len();
        self.fragments.push_back((ticks, fragment));
        self.trim();
    }

    fn trim(&mut self) {
        // Keep the whole fragment that crosses the requested start time.
        while let Some((oldest, _)) = self.fragments.front() {
            if self.bytes <= MAX_BYTES && self.ticks - oldest < self.limit {
                break;
            }
            let (ticks, data) = self.fragments.pop_front().unwrap();
            self.ticks -= ticks;
            self.bytes -= data.len();
        }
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
        read_stream(&stream[..], |data| {
            output.push(data);
            Ok(())
        })
        .unwrap();
        assert_eq!(output, [init, media.to_vec(), media.to_vec()]);
        for cut in [1, 8, stream.len() - 9] {
            assert!(read_stream(&stream[..cut], |_| Ok(())).is_err());
        }
        assert!(read_stream(&stream[..], |_| bail!("stop")).is_err());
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
