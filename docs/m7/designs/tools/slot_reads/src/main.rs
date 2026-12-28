//! A deliberately small SPSL v2 profile. No game state or publication.
//! Sapphire Luau v5.0 optimization: window witnesses (16 B keyed Xxh3-128, or 32 B BLAKE3 when
//! another process can write the file) +
//! std::thread::scope parallel BLAKE3 (seal || section_hash || speculative projection)
//! over one shared window buffer (0 extra buffers, 0 unsafe).
use blake3::{Hash, Hasher};
use lz4_flex::block::{decompress_into, get_maximum_output_size};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant};
use xxhash_rust::xxh3::{Xxh3, xxh3_128_with_secret};

mod fixture;
#[cfg(test)]
mod tests;

const LIMIT: usize = 16 << 20;
const WINDOW: usize = 128 << 10;
const BLOCK: usize = 64 << 10;
const CARRY: usize = get_maximum_output_size(BLOCK);
const PREFIX: usize = 768;
const SUMMARY: usize = 16384;
const TRAILER: usize = SUMMARY + 64;
const DOMAIN: &[u8] = b"Sapphire/SPSL/2";
const IDS: [usize; 6] = [1, 2, 3, 4, 5, 10];
const MASK: u16 = 0x21f;
// Key of the Xxh3-128 window witnesses. Each process draws it once from the OS random source.
// Without that source the bounded arm does not start. Never log, store or reuse it.
static WITNESS_SECRET: OnceLock<[u8; 192]> = OnceLock::new();

fn draw_secret(fill: impl FnOnce(&mut [u8]) -> bool) -> Result<[u8; 192]> {
    let mut secret = [0; 192];
    if fill(&mut secret) { Ok(secret) } else { Err("random source") }
}

fn witness_secret() -> Result<&'static [u8; 192]> {
    if let Some(secret) = WITNESS_SECRET.get() {
        return Ok(secret);
    }
    let secret = draw_secret(|bytes| getrandom::fill(bytes).is_ok())?;
    Ok(WITNESS_SECRET.get_or_init(|| secret))
}

type Result<T> = std::result::Result<T, &'static str>;

fn field<const N: usize>(bytes: &[u8], offset: usize) -> [u8; N] {
    // Only used on fixed records, after checking the complete record fits.
    bytes[offset..offset + N].try_into().unwrap()
}
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(field(bytes, at))
}
fn bounded(bytes: &[u8], at: usize) -> Result<usize> {
    let n = u64_at(bytes, at);
    if n == 0 || n > LIMIT as u64 {
        return Err("extent");
    }
    Ok(n as usize)
}
fn zeros(bytes: &[u8]) -> bool {
    // Word-wide zero check for fast alignment fill verification.
    let (prefix, words, suffix) = unsafe_free_chunks(bytes);
    prefix.iter().all(|&b| b == 0)
        && words.iter().all(|w| u64::from_ne_bytes(*w) == 0)
        && suffix.iter().all(|&b| b == 0)
}
fn unsafe_free_chunks(bytes: &[u8]) -> (&[u8], &[[u8; 8]], &[u8]) {
    let (chunks, rem) = bytes.as_chunks::<8>();
    (&[], chunks, rem)
}

/// Who can write the file between the two passes.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Writers {
    /// Only this process. Xxh3-128 with a private random key finds accidental changes.
    OwnProcess,
    /// Another process, or the file came from the network. Use BLAKE3.
    Others,
}

/// One digest for each window of the first pass, checked before the second pass uses it.
enum Witnesses {
    None,
    Keyed(&'static [u8; 192], Vec<u128>),
    Blake3(Vec<[u8; 32]>),
}

impl Witnesses {
    fn bytes(&self) -> usize {
        match self {
            Self::None => 0,
            Self::Keyed(_, v) => v.capacity() * size_of::<u128>(),
            Self::Blake3(v) => v.capacity() * size_of::<[u8; 32]>(),
        }
    }
    fn record(&mut self, window: usize, bytes: &[u8]) {
        match self {
            Self::None => {}
            Self::Keyed(secret, v) => v[window] = xxh3_128_with_secret(bytes, *secret),
            Self::Blake3(v) => v[window] = *blake3::hash(bytes).as_bytes(),
        }
    }
    fn check(&self, window: usize, bytes: &[u8]) -> Result<()> {
        let same = match self {
            Self::None => None,
            Self::Keyed(secret, v) => v.get(window).map(|w| *w == xxh3_128_with_secret(bytes, *secret)),
            Self::Blake3(v) => v.get(window).map(|w| blake3::hash(bytes) == *w),
        };
        if same.ok_or("window")? { Ok(()) } else { Err("changed window") }
    }
}

const SPINS: u32 = 4096;

/// Spin briefly, then sleep. A slow read must not keep the other cores busy. The other side
/// unparks a sleeper at once, and the timeout alone also guarantees progress.
fn wait_until(mut ready: impl FnMut() -> bool) {
    let mut spins = 0;
    while !ready() {
        if spins < SPINS {
            spins += 1;
            std::hint::spin_loop();
        } else {
            thread::park_timeout(Duration::from_micros(50));
        }
    }
}

struct Expected {
    generation: u64,
    first: u64,
    cursor: u64,
    profile: Hash,
    base: Hash,
    root: Hash,
    decoded: [Hash; 6],
    projection: Hash,
}
impl Expected {
    fn tick(&self) -> u64 {
        if self.cursor == self.first {
            u64::MAX
        } else {
            self.cursor - 1
        }
    }
}

#[derive(Default, Copy, Clone)]
struct Section {
    start: usize,
    end: usize,
    decoded: usize,
    lz4: bool,
    encoded_hash: [u8; 32],
}

fn directory(h: &[u8], n: usize, expected: &Expected) -> Result<[Section; 6]> {
    if &h[..8] != b"SPSL\x02\0\0\0" || u64_at(h, 16) != 3 || u64_at(h, 24) != (n - 40) as u64 {
        return Err("header");
    }
    if expected.first > expected.cursor
        || u64_at(h, 8) != expected.generation
        || u64_at(h, 40) != expected.tick()
        || &h[48..80] != expected.profile.as_bytes()
        || &h[80..112] != expected.base.as_bytes()
    {
        return Err("identity");
    }
    let mut sections = [Section::default(); 6];
    let mut end = PREFIX;
    let mut remaining = LIMIT;
    for (i, e) in h[128..].as_chunks::<64>().0.iter().enumerate() {
        let id = i + 1;
        if u16::from_le_bytes(field(e, 0)) as usize != id {
            return Err("id");
        }
        let Ok(slot) = IDS.binary_search(&id) else {
            if !zeros(&e[2..]) {
                return Err("inactive");
            }
            continue;
        };
        if e[2..6] != [1, 0, 3, 0] || e[7] != 0 || !(e[6] == 0 || (e[6] == 1 && id <= 4)) {
            return Err("schema or codec");
        }
        let start = bounded(e, 8)?;
        let stored = bounded(e, 16)?;
        let decoded = bounded(e, 24)?;
        if start != end.next_multiple_of(128)
            || decoded % 64 != 0
            || decoded < 128
            || (e[6] == 0 && stored != decoded)
        {
            return Err("layout");
        }
        remaining = remaining.checked_sub(decoded).ok_or("output cap")?;
        end = start
            .checked_add(stored)
            .filter(|&v| v <= n - TRAILER)
            .ok_or("range")?;
        sections[slot] = Section {
            start,
            end,
            decoded,
            lz4: e[6] == 1,
            encoded_hash: field(e, 32),
        };
    }
    if end != n - TRAILER || u64_at(h, 112) != end as u64 || u64_at(h, 120) != 0 {
        return Err("trailer");
    }
    Ok(sections)
}

// A single read-only descriptor, shared lock and externally fixed identity span both passes.
// Keep the original lease alive outside validate. A count includes only successful read_exact bytes.
struct Lease {
    file: File,
    n: usize,
    read: usize,
}

impl Lease {
    fn extent(&self) -> Result<()> {
        if self.file.metadata().map_err(|_| "metadata")?.len() != self.n as u64 {
            return Err("changed extent");
        }
        Ok(())
    }
    fn seek(&mut self, at: usize) -> Result<()> {
        self.file
            .seek(SeekFrom::Start(at as u64))
            .map_err(|_| "seek")?;
        Ok(())
    }
    fn fill(&mut self, b: &mut [u8]) -> Result<()> {
        self.file.read_exact(b).map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                "short read"
            } else {
                "read"
            }
        })?;
        self.read += b.len();
        Ok(())
    }
}

struct Staging {
    data: Vec<u8>,
    witnesses: Witnesses,
    output: Vec<u8>,
    speculative_projection: Option<Hash>,
    threads: usize, // used by the last verification, with the caller
}

impl Staging {
    fn new(n: usize, bounded: bool, writers: Writers) -> Result<Self> {
        if !(PREFIX + TRAILER..=LIMIT).contains(&n) {
            return Err("size");
        }
        fn reserve<T: Clone>(n: usize, zero: T) -> Result<Vec<T>> {
            let mut buffer = Vec::new();
            buffer.try_reserve_exact(n).map_err(|_| "allocation")?;
            buffer.resize(n, zero);
            Ok(buffer)
        }
        let stream = bounded && n > WINDOW + CARRY;
        Ok(Self {
            data: reserve(if stream { WINDOW + CARRY } else { n }, 0)?,
            witnesses: match (stream, writers) {
                (false, _) => Witnesses::None,
                (_, Writers::OwnProcess) => Witnesses::Keyed(witness_secret()?, reserve(LIMIT / WINDOW, 0)?),
                (_, Writers::Others) => Witnesses::Blake3(reserve(LIMIT / WINDOW, [0; 32])?),
            },
            output: reserve(BLOCK, 0)?,
            speculative_projection: None,
            threads: 1,
        })
    }
    fn stream(&self) -> bool {
        !matches!(self.witnesses, Witnesses::None)
    }
    fn load(&mut self, lease: &mut Lease, start: usize, len: usize) -> Result<&[u8]> {
        if self.stream() {
            lease.fill(&mut self.data[..len])?;
            Ok(&self.data[..len])
        } else {
            Ok(&self.data[start..start + len])
        }
    }
}

// Feed a contiguous chunk [start..stop) into the active section_hash and alignment checker.
fn feed_sections(
    chunk: &[u8],
    start: usize,
    stop: usize,
    sections: &[Section; 6],
    section_hash: &mut Hasher,
    id: &mut usize,
) -> Result<()> {
    let mut at = start;
    while at < stop {
        let entry = sections[*id];
        if at < entry.start {
            let fill = entry.start.min(stop);
            if !zeros(&chunk[at - start..fill - start]) {
                return Err("alignment");
            }
            at = fill;
            if at == stop {
                break;
            }
        }
        let right = entry.end.min(stop);
        section_hash.update(&chunk[at - start..right - start]);
        at = right;
        if at == entry.end {
            if section_hash.finalize().as_bytes() != &entry.encoded_hash {
                return Err("section hash");
            }
            section_hash.reset();
            *id += 1;
        }
    }
    Ok(())
}

// Feed a contiguous chunk [start..stop) into a private speculative projection hasher (raw sections only).
// Never writes to stage.output and is discarded if verify() fails.
fn feed_speculative_projection(
    chunk: &[u8],
    start: usize,
    stop: usize,
    sections: &[Section; 6],
    proj: &mut Hasher,
    sec_idx: &mut usize,
    header_emitted: &mut bool,
) {
    let mut at = start;
    while at < stop && *sec_idx < sections.len() {
        let entry = sections[*sec_idx];
        if at < entry.start {
            at = entry.start.min(stop);
            if at == stop {
                break;
            }
        }
        if !*header_emitted {
            proj.update(&(entry.decoded as u64).to_le_bytes());
            *header_emitted = true;
        }
        let right = entry.end.min(stop);
        proj.update(&chunk[at - start..right - start]);
        at = right;
        if at == entry.end {
            *sec_idx += 1;
            *header_emitted = false;
        }
    }
}

// Parallel retained verification (for !stream large buffers) on nine spawned threads: runs seal, 6 independent section hashes,
// XXH3-64 checksum, and speculative raw projection concurrently via std::thread::scope.
fn verify_retained_parallel(
    data: &[u8],
    sections: &[Section; 6],
    all_raw: bool,
) -> Result<(u64, Hash, Option<Hash>)> {
    let n = data.len();
    let payload_end = n - TRAILER;
    let mut xx_digest = 0u64;
    let mut seal_hash = Hash::from([0; 32]);
    let mut sec_res: Result<()> = Ok(());
    let mut spec_proj: Option<Hash> = None;

    thread::scope(|scope| {
        let t_seal = scope.spawn(|| {
            let mut seal = Hasher::new();
            seal.update(DOMAIN)
                .update(&data[..32])
                .update(&[0; 8])
                .update(&data[40..n - 32])
                .update(&[0; 32]);
            seal.finalize()
        });
        let t_xx = scope.spawn(|| {
            let mut xx = Xxh3::new();
            xx.update(&data[..32]);
            xx.update(&data[40..]);
            xx.digest()
        });
        let t_proj = scope.spawn(|| {
            if !all_raw {
                return None;
            }
            let mut proj = Hasher::new();
            proj.update(b"SlotReadProbe/Saved/1");
            for entry in sections {
                proj.update(&(entry.decoded as u64).to_le_bytes());
                proj.update(&data[entry.start..entry.end]);
            }
            Some(proj.finalize())
        });

        // Verify alignment zeros and 6 independent section hashes concurrently in sub-scope.
        let mut cursor = PREFIX;
        let mut align_ok = true;
        for entry in sections {
            if cursor < entry.start && !zeros(&data[cursor..entry.start]) {
                align_ok = false;
                break;
            }
            cursor = entry.end;
        }
        if !align_ok {
            sec_res = Err("alignment");
        } else {
            // Hash larger sections across worker threads in parallel!
            let sec_handles: Vec<_> = sections
                .iter()
                .map(|entry| {
                    let slice = &data[entry.start..entry.end];
                    let expected_h = entry.encoded_hash;
                    scope.spawn(move || blake3::hash(slice).as_bytes() == &expected_h)
                })
                .collect();
            for h in sec_handles {
                if !h.join().unwrap() {
                    sec_res = Err("section hash");
                    break;
                }
            }
        }
        let _ = payload_end;
        seal_hash = t_seal.join().unwrap();
        xx_digest = t_xx.join().unwrap();
        spec_proj = t_proj.join().unwrap();
    });

    sec_res?;
    Ok((xx_digest, seal_hash, spec_proj))
}

// Parallel streaming verification in exact 128 KiB WINDOW chunks (128 reads, 0 extra buffers,
// 0 unsafe) using 3 threads in total, or 2 when a section is compressed:
//   - Main thread: read_exact(128 KiB) -> BLAKE3 seal + XXH3-64 checksum
//   - Worker 1: window witness + BLAKE3 section_hash + alignment check
//   - Worker 2: private speculative BLAKE3 projection (only when all_raw)
// An idle thread spins at most SPINS times, then sleeps until it is woken or 50 us pass.
fn verify_stream_parallel(
    lease: &mut Lease,
    s: &mut Staging,
    header: &[u8; PREFIX],
    sections: &[Section; 6],
    all_raw: bool,
    record_witnesses: bool,
) -> Result<(u64, Hash, Option<Hash>)> {
    let n = lease.n;
    let payload_end = n - TRAILER;

    let mut seal = Hasher::new();
    seal.update(DOMAIN)
        .update(&header[..32])
        .update(&[0; 8])
        .update(&header[40..]);

    let buf = RwLock::new(&mut s.data[..WINDOW]);
    let witnesses = &mut s.witnesses;

    let job_epoch = AtomicUsize::new(0);
    let job_start = AtomicUsize::new(0);
    let job_stop = AtomicUsize::new(0);
    let job_win = AtomicUsize::new(0);
    let job_done_workers = AtomicUsize::new(0);
    let stop_flag = AtomicBool::new(false);

    let mut sec_result: Result<()> = Ok(());
    let mut proj_final: Option<Hash> = None;
    let mut xx_digest = 0u64;
    let mut read_err: Option<&'static str> = None;

    let wait_workers = |done: &AtomicUsize, target: usize| {
        wait_until(|| done.load(Ordering::Acquire) >= target);
    };

    let worker_wait = |ep_atom: &AtomicUsize, stop: &AtomicBool, seen: usize| -> Option<usize> {
        wait_until(|| ep_atom.load(Ordering::Acquire) != seen || stop.load(Ordering::Acquire));
        let ep = ep_atom.load(Ordering::Acquire);
        (ep != seen).then_some(ep)
    };

    let main_thread = thread::current();
    let num_workers = if all_raw { 2usize } else { 1usize };

    thread::scope(|scope| {
        let w_sec = scope.spawn(|| {
            let mut section_hash = Hasher::new();
            let mut id = 0usize;
            let mut res: Result<()> = Ok(());
            let mut seen = 0usize;
            while let Some(ep) = worker_wait(&job_epoch, &stop_flag, seen) {
                seen = ep;
                let start = job_start.load(Ordering::Relaxed);
                let stop = job_stop.load(Ordering::Relaxed);
                let widx = job_win.load(Ordering::Relaxed);
                let guard = buf.read().unwrap();
                let chunk = &guard[..stop - start];
                if record_witnesses {
                    witnesses.record(widx, chunk);
                }
                if res.is_ok() {
                    res = feed_sections(chunk, start, stop, sections, &mut section_hash, &mut id);
                }
                job_done_workers.fetch_add(1, Ordering::Release);
                main_thread.unpark();
            }
            res
        });

        let w_proj = all_raw.then(|| {
            scope.spawn(|| {
                let mut proj = Hasher::new();
                proj.update(b"SlotReadProbe/Saved/1");
                let mut sec_idx = 0usize;
                let mut header_emitted = false;
                let mut seen = 0usize;
                while let Some(ep) = worker_wait(&job_epoch, &stop_flag, seen) {
                    seen = ep;
                    let start = job_start.load(Ordering::Relaxed);
                    let stop = job_stop.load(Ordering::Relaxed);
                    let guard = buf.read().unwrap();
                    let chunk = &guard[..stop - start];
                    feed_speculative_projection(
                        chunk,
                        start,
                        stop,
                        sections,
                        &mut proj,
                        &mut sec_idx,
                        &mut header_emitted,
                    );
                    job_done_workers.fetch_add(1, Ordering::Release);
                    main_thread.unpark();
                }
                proj.finalize()
            })
        });

        let wake = || {
            w_sec.thread().unpark();
            if let Some(worker) = &w_proj {
                worker.thread().unpark();
            }
        };

        let mut xx = Xxh3::new();
        xx.update(&header[..32]);
        xx.update(&header[40..]);

        let mut epoch = 0usize;
        for (widx, start) in (PREFIX..payload_end).step_by(WINDOW).enumerate() {
            let stop = (start + WINDOW).min(payload_end);
            let len = stop - start;

            let fill_res = {
                let mut wguard = buf.write().unwrap();
                lease.fill(&mut wguard[..len])
            };
            if let Err(e) = fill_res {
                read_err = Some(e);
                break;
            }

            job_done_workers.store(0, Ordering::Relaxed);
            job_start.store(start, Ordering::Relaxed);
            job_stop.store(stop, Ordering::Relaxed);
            job_win.store(widx, Ordering::Relaxed);
            epoch += 1;
            job_epoch.store(epoch, Ordering::Release);
            wake();

            {
                let rguard = buf.read().unwrap();
                let chunk = &rguard[..len];
                seal.update(chunk);
                xx.update(chunk);
            }

            wait_workers(&job_done_workers, num_workers);
        }

        stop_flag.store(true, Ordering::Release);
        wake();
        sec_result = w_sec.join().unwrap();
        proj_final = w_proj.map(|h| h.join().unwrap());

        if read_err.is_none() {
            let mut tail_guard = buf.write().unwrap();
            if let Err(e) = lease.fill(&mut tail_guard[..TRAILER]) {
                read_err = Some(e);
            } else {
                let tail = &tail_guard[..TRAILER];
                xx.update(tail);
                seal.update(&tail[..TRAILER - 32]).update(&[0; 32]);
                xx_digest = xx.digest();
            }
        }
    });

    if let Some(e) = read_err {
        return Err(e);
    }
    sec_result?;
    Ok((xx_digest, seal.finalize(), proj_final))
}

// Read, seal and verify all encoded bytes before delivering any to a decoder.
fn verify(lease: &mut Lease, s: &mut Staging, expected: &Expected) -> Result<[Section; 6]> {
    verify_inner(lease, s, expected, true)
}

fn verify_inner(
    lease: &mut Lease,
    s: &mut Staging,
    expected: &Expected,
    record_witnesses: bool,
) -> Result<[Section; 6]> {
    s.speculative_projection = None;
    s.threads = 1;
    let n = lease.n;
    if !(PREFIX + TRAILER..=LIMIT).contains(&n) || (!s.stream() && s.data.len() != n) {
        return Err("size");
    }
    lease.extent()?;
    lease.read = 0;
    lease.seek(0)?;
    let stream = s.stream();
    if !stream {
        lease.fill(&mut s.data)?;
    }
    let h_slice = s.load(lease, 0, PREFIX)?;
    let sections = directory(h_slice, n, expected)?;
    let legacy = u64_at(h_slice, 32);
    let mut header = [0u8; PREFIX];
    header.copy_from_slice(h_slice);

    let all_raw = sections.iter().all(|sec| !sec.lz4);
    let (xx_digest, seal_hash, spec_proj, tail_is_at_zero) = if stream && n - PREFIX - TRAILER >= WINDOW {
        let (xx_d, seal_h, proj_h) =
            verify_stream_parallel(lease, s, &header, &sections, all_raw, record_witnesses)?;
        s.threads = if all_raw { 3 } else { 2 };
        (xx_d, seal_h, proj_h, true)
    } else if !stream && n >= (256 << 10) {
        let (xx_d, seal_h, proj_h) = verify_retained_parallel(&s.data, &sections, all_raw)?;
        s.threads = 10;
        (xx_d, seal_h, proj_h, false)
    } else {
        // Small files (Compact 122 KiB): single-thread avoids thread-spawn overhead.
        let mut xx = Xxh3::new();
        xx.update(&header[..32]);
        xx.update(&header[40..]);
        let mut seal = Hasher::new();
        seal.update(DOMAIN)
            .update(&header[..32])
            .update(&[0; 8])
            .update(&header[40..]);
        let mut section_hash = Hasher::new();
        let mut id = 0;
        let mut proj = Hasher::new();
        proj.update(b"SlotReadProbe/Saved/1");
        let mut p_idx = 0;
        let mut p_hdr = false;
        for (i, start) in (PREFIX..n - TRAILER).step_by(WINDOW).enumerate() {
            let stop = (start + WINDOW).min(n - TRAILER);
            let chunk = s.load(lease, start, stop - start)?;
            xx.update(chunk);
            seal.update(chunk);
            feed_sections(chunk, start, stop, &sections, &mut section_hash, &mut id)?;
            if all_raw {
                feed_speculative_projection(chunk, start, stop, &sections, &mut proj, &mut p_idx, &mut p_hdr);
            }
            if stream && record_witnesses {
                s.witnesses.record(i, &s.data[..stop - start]);
            }
        }
        let tail = s.load(lease, n - TRAILER, TRAILER)?;
        xx.update(tail);
        seal.update(&tail[..TRAILER - 32]).update(&[0; 32]);
        (
            xx.digest(),
            seal.finalize(),
            if all_raw { Some(proj.finalize()) } else { None },
            stream,
        )
    };

    let tail = if tail_is_at_zero {
        &s.data[..TRAILER]
    } else {
        &s.data[n - TRAILER..n]
    };
    if xx_digest != legacy {
        return Err("checksum");
    }
    if seal_hash.as_bytes() != &tail[TRAILER - 32..] {
        return Err("seal");
    }
    if &tail[SUMMARY..SUMMARY + 8] != b"SPSL2END"
        || u64_at(tail, SUMMARY + 8) != expected.generation
        || u64_at(tail, SUMMARY + 16) != expected.tick()
        || u64_at(tail, SUMMARY + 24) != n as u64
    {
        return Err("seal fields");
    }
    // This profile has no churn hints. Require independent commitments, then
    // recompute each from decoded data. Never use a summary to skip a section.
    for id in 1..=10 {
        let hash = IDS
            .binary_search(&id)
            .map_or([0; 32], |i| *expected.decoded[i].as_bytes());
        if tail[(id - 1) * 32..id * 32] != hash {
            return Err("summary");
        }
    }
    if tail[320..322] != MASK.to_le_bytes() || !zeros(&tail[322..SUMMARY]) {
        return Err("summary");
    }
    lease.extent()?;
    s.speculative_projection = spec_proj;
    Ok(sections)
}

// The only reread range is [768, summary). Carry a split frame across one
// boundary. Copy at most CARRY bytes, and hash the new chunk before use.
struct Payload<'a> {
    lease: &'a mut Lease,
    data: &'a mut [u8],
    witnesses: &'a Witnesses,
    at: usize,
    filled: usize,
    next: usize,
}

impl Payload<'_> {
    fn take(&mut self, len: usize) -> Result<&[u8]> {
        if len > CARRY {
            return Err("stored cap");
        }
        if self.filled - self.at < len {
            let start = PREFIX + self.next * WINDOW;
            let count = WINDOW.min((self.lease.n - TRAILER).saturating_sub(start));
            let keep = self.filled - self.at;
            if keep + count < len {
                return Err("missing bytes");
            }
            self.data.copy_within(self.at..self.filled, 0);
            self.lease.fill(&mut self.data[keep..keep + count])?;
            self.witnesses.check(self.next, &self.data[keep..keep + count])?;
            self.at = 0;
            self.filled = keep + count;
            self.next += 1;
        }
        self.at += len;
        Ok(&self.data[self.at - len..self.at])
    }
}

fn decode(
    lease: &mut Lease,
    s: &mut Staging,
    expected: &Expected,
    sections: [Section; 6],
) -> Result<()> {
    let stream = s.stream();
    if stream {
        lease.seek(PREFIX)?;
    }
    let use_speculative = s.speculative_projection.is_some() && sections.iter().all(|sec| !sec.lz4);
    let mut reader = Payload {
        at: if stream { 0 } else { PREFIX },
        filled: if stream { 0 } else { lease.n - TRAILER },
        data: &mut s.data,
        lease,
        witnesses: &s.witnesses,
        next: 0,
    };
    let mut projection = Hasher::new();
    if !use_speculative {
        projection.update(b"SlotReadProbe/Saved/1");
    }
    let mut end = PREFIX;
    for (i, entry) in sections.iter().enumerate() {
        reader.take(entry.start - end)?;
        end = entry.end;
        let mut remaining = entry.end - entry.start;
        let mut decoded = 0;
        // Raw encoded == decoded. Reuse the already verified entry digest.
        if !entry.lz4 && &entry.encoded_hash != expected.decoded[i].as_bytes() {
            return Err("raw summary");
        }
        if !use_speculative {
            projection.update(&(entry.decoded as u64).to_le_bytes());
        }
        let mut digest = Hasher::new();
        while remaining != 0 {
            let bytes = if entry.lz4 {
                remaining = remaining.checked_sub(8).ok_or("short frame header")?;
                let header = reader.take(8)?;
                let size = u32::from_le_bytes(field(header, 0)) as usize;
                let out = u32::from_le_bytes(field(header, 4)) as usize;
                if size == 0
                    || size > remaining
                    || out == 0
                    || out > BLOCK.min(entry.decoded - decoded)
                {
                    return Err("frame extent");
                }
                remaining -= size;
                let dst = &mut s.output[..out];
                if decompress_into(reader.take(size)?, dst).map_err(|_| "lz4")? != out {
                    return Err("lz4 length");
                }
                &*dst
            } else {
                let size = BLOCK.min(remaining);
                remaining -= size;
                reader.take(size)?
            };
            // The synthetic owner has one canonical TLV. Its first block
            // contains the header and control fields. Payloads are 64 B padded.
            if decoded == 0 {
                let id = IDS[i];
                if bytes.len() < 128
                    || u32::from_le_bytes(field(bytes, 0)) as usize != id
                    || bytes[4..8] != [1, 0, 3, 0]
                    || u64_at(bytes, 8) != (entry.decoded - 64) as u64
                    || !zeros(&bytes[16..64])
                {
                    return Err("TLV");
                }
                if id == 1
                    && (u64_at(bytes, 64) != expected.first || u64_at(bytes, 72) != expected.cursor)
                {
                    return Err("cut");
                }
                if id == 10 && &bytes[64..96] != expected.root.as_bytes() {
                    return Err("root");
                }
            }
            if entry.lz4 {
                digest.update(bytes);
            }
            if !use_speculative {
                projection.update(bytes);
            }
            decoded += bytes.len();
        }
        if decoded != entry.decoded || (entry.lz4 && digest.finalize() != expected.decoded[i]) {
            return Err("projection");
        }
    }
    if reader.at != reader.filled {
        return Err("unconsumed");
    }
    let final_proj = if let Some(sp) = s.speculative_projection.filter(|_| use_speculative) {
        sp
    } else {
        projection.finalize()
    };
    if final_proj != expected.projection {
        return Err("saved commitment");
    }
    reader.lease.extent()
}

fn validate(lease: &mut Lease, s: &mut Staging, expected: &Expected) -> Result<()> {
    let sections = verify(lease, s, expected)?;
    decode(lease, s, expected, sections)
}

// D24 verified immutable OS lease arm: single-pass streaming (203 KiB buffer, 0 witnesses, 0 second read),
// overlapping 64 KiB I/O with parallel BLAKE3 (seal || section_hash || projection) + TLV/cut/root check.
fn validate_immutable_lease(lease: &mut Lease, s: &mut Staging, expected: &Expected) -> Result<()> {
    let sections = verify_inner(lease, s, expected, false)?;
    // If all sections are raw, check TLV/cut/root by seeking only to each section's first 128 B (6 * 128 B = 768 B!),
    // otherwise fall back to full streaming decode (re-recording witnesses).
    if sections.iter().all(|sec| !sec.lz4) {
        let mut hdr = [0u8; 128];
        for (i, entry) in sections.iter().enumerate() {
            if &entry.encoded_hash != expected.decoded[i].as_bytes() {
                return Err("raw summary");
            }
            lease.seek(entry.start)?;
            lease.fill(&mut hdr)?;
            let id = IDS[i];
            if u32::from_le_bytes(field(&hdr, 0)) as usize != id
                || hdr[4..8] != [1, 0, 3, 0]
                || u64_at(&hdr, 8) != (entry.decoded - 64) as u64
                || !zeros(&hdr[16..64])
            {
                return Err("TLV");
            }
            if id == 1 && (u64_at(&hdr, 64) != expected.first || u64_at(&hdr, 72) != expected.cursor)
            {
                return Err("cut");
            }
            if id == 10 && &hdr[64..96] != expected.root.as_bytes() {
                return Err("root");
            }
        }
        let proj = s.speculative_projection.ok_or("saved commitment")?;
        if proj != expected.projection {
            return Err("saved commitment");
        }
        lease.extent()
    } else {
        validate(lease, s, expected)
    }
}

/// CPU time of every thread in this process, in ns.
fn cpu_ns() -> u128 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    t.tv_sec as u128 * 1_000_000_000 + t.tv_nsec as u128
}

fn bench_immutable_lease_stress() {
    let (bytes, expected) = fixture::build(fixture::Case::Stress);
    let mut lease = fixture::pin(&bytes);
    let n = bytes.len();
    drop(bytes);
    let mut stage = Staging::new(n, true, Writers::OwnProcess).unwrap();
    validate_immutable_lease(&mut lease, &mut stage, &expected).unwrap();
    println!(
        "StressImmutableLease n={n} threads={} buffer={} witnesses={} unused output={} read={}",
        stage.threads,
        stage.data.capacity(),
        stage.witnesses.bytes(),
        stage.output.capacity(),
        lease.read
    );
    let mut times = [0u128; 12];
    let mut cpu = [0u128; 12];
    for (t, c) in times.iter_mut().zip(&mut cpu) {
        let (start, before) = (Instant::now(), cpu_ns());
        validate_immutable_lease(&mut lease, &mut stage, &expected).unwrap();
        (*t, *c) = (start.elapsed().as_nanos(), cpu_ns() - before);
    }
    let median = |mut x: [u128; 12]| {
        x.sort();
        (x[5] + x[6]) / 2
    };
    println!("  immutable_lease_median_ns={} cpu_median_ns={}", median(times), median(cpu));
}

fn main() {
    for case in [
        fixture::Case::Compact,
        fixture::Case::Mixed,
        fixture::Case::Stress,
    ] {
        fixture::run(case);
    }
    bench_immutable_lease_stress();
}
