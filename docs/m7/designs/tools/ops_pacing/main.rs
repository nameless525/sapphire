#![forbid(unsafe_code)]
//! Local D40 pacing fixture. Compile with test_m7_ops_pacing.py.
//! The optional dump is a test trace for Python, never a wire format.
pub mod pacer;
use ops_core::studio_coop_ops::BoundedPacer416;
use pacer::{page_root, Owner, Pin, Sender, Ticket, Wide, Window, FRAMING};
use std::hint::black_box;
use std::io::{self, IoSlice, Write};
use std::mem::size_of;
use std::time::Instant;

const MODES: [&str; 6] = ["wide416", "stage256", "stage360", "lend360", "lend416", "one416"];
const GENERATION: [u8; 32] = [71; 32]; // already approved, synthetic fixture

fn owners() -> [Owner; 3] {
    std::array::from_fn(|i| Owner { run: 31, epoch: 7, slot: i as u8 + 1, incarnation: 1001 + i as u64 })
}

fn request(page: [u8; 32], have: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity(37);
    data.extend_from_slice(&page);
    data.push(u8::from(have != 0));
    if have != 0 { data.extend_from_slice(&have.to_le_bytes()); }
    data
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Stats {
    count: usize,
    partial: usize,
    bytes: usize,
    lent: usize,
    max_staged: usize,
    max_sent: usize,
    parts: usize,
    max_split: usize,
}

fn drain<W: Window, const LEND: bool>(
    pin: &Pin<'_>, requests: &[Vec<u8>; 3], budget: usize, grant: usize, gather: bool,
    mut sink: impl FnMut(Ticket, [&[u8]; 3]) -> io::Result<u32>,
) -> io::Result<Stats> {
    let mut sender = Sender::<W, LEND>::new(pin, owners(), budget).unwrap();
    for (owner, packet) in owners().into_iter().zip(requests) {
        sender.admit(owner, 1, &GENERATION, packet, true).unwrap();
    }
    let mut stats = Stats::default();
    while let Some(t) = sender.issue(false, grant, gather).unwrap() {
        let pieces = sender.slices(t).unwrap();
        let accepted = sink(t, pieces)?;
        if accepted == 0 { return Err(io::ErrorKind::WriteZero.into()); }
        let n = t.size as usize;
        let lent = pieces[1].len();
        stats.count += 1;
        stats.partial += usize::from(accepted < t.size);
        stats.bytes += accepted as usize;
        stats.lent += lent;
        stats.max_staged = stats.max_staged.max(n - lent);
        stats.max_sent = stats.max_sent.max(n);
        // Adverse model if the adapter frames each nonempty piece separately.
        let parts = pieces.iter().filter(|p| !p.is_empty()).count();
        stats.parts += parts;
        stats.max_split = stats.max_split.max(n + parts * FRAMING);
        assert!(sender.retire(t, accepted).unwrap());
    }
    assert!(sender.drained());
    Ok(stats)
}

fn run(
    mode: &str, pin: &Pin<'_>, requests: &[Vec<u8>; 3], grant: usize,
    sink: impl FnMut(Ticket, [&[u8]; 3]) -> io::Result<u32>,
) -> io::Result<Stats> {
    match mode {
        "wide416" => drain::<Wide, false>(pin, requests, 416, grant, false, sink),
        "stage256" => drain::<BoundedPacer416, false>(pin, requests, 256, grant, false, sink),
        "stage360" => drain::<BoundedPacer416, false>(pin, requests, 360, grant, false, sink),
        "lend360" => drain::<BoundedPacer416, true>(pin, requests, 360, grant, true, sink),
        "lend416" => drain::<BoundedPacer416, true>(pin, requests, 416, grant, true, sink),
        "one416" => drain::<BoundedPacer416, true>(pin, requests, 416, grant, false, sink),
        _ => panic!("unknown local mode"),
    }
}

fn benchmark() {
    let rows: Vec<_> = (0..32u8).map(|i| vec![i; 65_536]).collect();
    let page = page_root(&rows).unwrap();
    let pin = Pin::new(&rows, page, GENERATION).unwrap();
    println!("sizes {} {} {} {} {} {} {} {} {}",
        size_of::<Wide>(), size_of::<BoundedPacer416>(),
        size_of::<Sender<'_, Wide, false>>(), size_of::<Sender<'_, BoundedPacer416, false>>(),
        size_of::<Sender<'_, BoundedPacer416, true>>(), size_of::<Pin<'_>>(),
        size_of::<Ticket>(), size_of::<[&[u8]; 3]>(), size_of::<Vec<u8>>());
    for (misses, repeats) in [(0, 4096), (2, 64), (32, 4)] {
        let requests = std::array::from_fn(|i| {
            let stale = (((1u64 << misses) - 1) as u32).rotate_left(i as u32 * 5);
            request(page, !stale)
        });
        let trial = |mode| {
            run(mode, black_box(&pin), black_box(&requests), 512, |ticket, pieces| {
                black_box((ticket, pieces));
                Ok(ticket.size)
            }).unwrap()
        };
        let controls = MODES.map(trial);
        // Reverse each successive pair and rotate the first arm. Keep the
        // timing records separate so the median of per-round ratios is visible.
        for round in 0..24 {
            for step in 0..MODES.len() {
                let order = if round % 2 == 0 { step } else { MODES.len() - 1 - step };
                let i = (order + round / 2) % MODES.len();
                let mode = MODES[i];
                let start = Instant::now();
                let mut seen = Stats::default();
                for _ in 0..repeats { seen = black_box(trial(mode)); }
                let ns = start.elapsed().as_nanos() / repeats;
                assert_eq!(seen, controls[i]);
                assert_eq!(seen.bytes, 3 * misses * 65_544);
                println!("run {round} {misses} {mode} {} {} {} {} {} {} {} {ns}",
                         seen.count, seen.bytes, seen.lent, seen.max_staged, seen.max_sent,
                         seen.parts, seen.max_split);
            }
        }
    }
}

// Capture each dispatch independently, including its application offset.
// Body bytes vary by region and offset to expose incorrect resume positions.
fn dump(mode: &str, sizes: &str, masks: &str, grant: &str) -> io::Result<()> {
    let grant: usize = grant.parse().unwrap();
    assert!(grant > FRAMING);
    let sizes: Vec<usize> = sizes.split(',').map(|n| n.parse().unwrap()).collect();
    assert!(sizes.len() <= 32 && sizes.iter().all(|&n| n <= 65_536));
    let rows: Vec<Vec<u8>> = sizes.iter().enumerate().map(|(i, &n)| {
        (0..n).map(|k| (i * 83 + k * 17 + (k >> 8)) as u8).collect()
    }).collect();
    let page = page_root(&rows).unwrap();
    let pin = Pin::new(&rows, page, GENERATION).unwrap();
    let requests: [Vec<u8>; 3] = masks.split(',').map(|m| request(page, m.parse().unwrap()))
        .collect::<Vec<_>>().try_into().unwrap();
    let mut stream = io::BufWriter::new(io::stdout().lock());
    run(mode, &pin, &requests, grant, |ticket, pieces| {
        stream.write_all(&[ticket.owner.slot])?;
        stream.write_all(&(ticket.size as u16).to_le_bytes())?;
        stream.write_all(&(pieces[1].len() as u16).to_le_bytes())?;
        stream.write_all(&(ticket.offset as u32).to_le_bytes())?;
        for piece in pieces { stream.write_all(piece)?; }
        Ok(ticket.size)
    })?;
    stream.flush()
}

// Test the transport adapter contract with actual vectored writes to three
// fresh temporary files. This is neither a network test nor a durability test.
fn file_sink(mode: &str, directory: &str) -> io::Result<()> {
    let rows: Vec<_> = (0..32u8).map(|i| vec![i; 65_536]).collect();
    let page = page_root(&rows).unwrap();
    let pin = Pin::new(&rows, page, GENERATION).unwrap();
    let requests = [0, !(3 << 5), u32::MAX].map(|mask| request(page, mask));
    let mut files = Vec::new();
    for slot in 1..=3 {
        let name = std::path::Path::new(directory).join(format!("peer-{slot}"));
        files.push(std::fs::OpenOptions::new().write(true).create_new(true).open(name)?);
    }
    let stats = run(mode, &pin, &requests, 512, |ticket, pieces| {
        let file = &mut files[ticket.owner.slot as usize - 1];
        let written = if mode == "one416" {
            let piece = pieces.into_iter().find(|s| !s.is_empty()).unwrap();
            assert_eq!(piece.len(), ticket.size as usize);
            file.write(piece)?
        } else {
            file.write_vectored(&pieces.map(IoSlice::new))?
        };
        Ok(written as u32)
    })?;
    for file in &mut files { file.flush()?; }
    println!("{} {} {}", stats.count, stats.partial, stats.bytes);
    Ok(())
}

fn main() -> io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [flag] if flag == "--bench" => { benchmark(); Ok(()) }
        [flag, mode, root] if flag == "--files" => file_sink(mode, root),
        [flag, mode, sizes, masks, grant] if flag == "--dump" => dump(mode, sizes, masks, grant),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "use test_m7_ops_pacing.py")),
    }
}
