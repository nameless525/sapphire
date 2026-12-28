//! Standalone ML grid payload control. The Python quote still checks roster
//! identity, epochs, eligibility and retirement. No asset or engine dependencies.
//! rustc --edition=2021 -O -D warnings designs/tools/grid_check.rs -o /tmp/grid-check
#![forbid(unsafe_code)]
use std::{hint::black_box, time::Instant};

const SLOTS: usize = 80;
const LANES: usize = 6 * (256 + 128 + 32);
const WIDE: usize = 128 * LANES * 4;
const WORK: usize = 65536;
const STEPS: [usize; 3] = [1, 2, 8];

const fn vertex(x: usize, y: usize) -> u32 {
    let x = (x & 255) as u32;
    let y = (y & 127) as u32;
    if x & 1 != 0 {
        16384 + y * 128 + x / 2
    } else if x & 7 != 0 {
        4096 + y * 96 + x / 2 - x / 8 - 1
    } else {
        y * 32 + x / 8
    }
}

const fn cell(x: usize, y: usize, step: usize) -> [u32; 6] {
    let (a, b) = (vertex(x, y), vertex(x + step, y));
    let (c, d) = (vertex(x, y + 1), vertex(x + step, y + 1));
    [a, b, c, b, d, c]
}

// Scalar reference. Use the same narrowing pass and 12 staging spans in
// both trials. Give the reference the benefit of skipping unused stores.
#[inline(never)]
fn scalar<const SCRATCH: usize>(wide: &[u8], mut sink: impl FnMut(usize, &[u8])) -> bool {
    if wide.len() != WIDE {
        return false;
    }
    let mut slab = [0; SCRATCH];
    let mut offset = 0;
    for step in STEPS {
        let mut used = 0;
        for y in 0..128 {
            for x in (0..256).step_by(step) {
                let expected = cell(x, y, step);
                if !wide[offset..offset + 24]
                    .chunks_exact(4)
                    .zip(expected)
                    .all(|(b, e)| b == e.to_le_bytes())
                {
                    return false;
                }
                offset += 24;
                if SCRATCH != 0 {
                    for value in expected {
                        slab[used..used + 2].copy_from_slice(&(value as u16).to_le_bytes());
                        used += 2;
                    }
                    if used + 12 > SCRATCH {
                        sink(offset / 2 - used, &slab[..used]);
                        used = 0;
                    }
                }
            }
        }
        if SCRATCH != 0 && used > 0 {
            sink(offset / 2 - used, &slab[..used]);
        }
    }
    offset == WIDE
}

struct Templates {
    first: [u32; LANES],
    delta: [u32; LANES],
    seam: [u32; LANES],
}

static TEMPLATES: Templates = Templates::build_const();

impl Templates {
    const fn build_const() -> Self {
        let mut first = [0u32; LANES];
        let mut delta = [0u32; LANES];
        let mut seam = [0u32; LANES];
        let mut i = 0;
        let mut s = 0;
        while s < STEPS.len() {
            let step = STEPS[s];
            let mut x = 0;
            while x < 256 {
                let f = cell(x, 0, step);
                let n = cell(x, 1, step);
                let sm = cell(x, 127, step);
                let mut j = 0;
                while j < 6 {
                    first[i] = f[j];
                    delta[i] = n[j] - f[j];
                    seam[i] = sm[j];
                    i += 1;
                    j += 1;
                }
                x += step;
            }
            s += 1;
        }
        Self { first, delta, seam }
    }

    fn matches(&self, wide: &[u8]) -> bool {
        if wide.len() != WIDE {
            return false;
        }
        let mut start = 0;
        for step in STEPS {
            let n = 6 * (256 / step);
            let end = start + n;
            let first = &self.first[start..end];
            let delta = &self.delta[start..end];
            let seam = &self.seam[start..end];
            let level = &wide[4 * 128 * start..4 * 128 * end];
            // 32, 96 or 128 per row. Exact u32 math through y=126 (read-only first/delta
            // enables LLVM ASIMD vectorization without writing an accumulator array).
            for (y, row) in level[..4 * 127 * n].chunks_exact(4 * n).enumerate() {
                let y = y as u32;
                let mut diff = 0u32;
                for ((bytes, &f), &d) in row.chunks_exact(4).zip(first).zip(delta) {
                    diff |= (f + y * d) ^ u32::from_le_bytes(bytes.try_into().unwrap());
                }
                if diff != 0 {
                    return false;
                }
            }
            let mut diff = 0u32;
            for (b, &e) in level[4 * 127 * n..].chunks_exact(4).zip(seam) {
                diff |= e ^ u32::from_le_bytes(b.try_into().unwrap());
            }
            if diff != 0 {
                return false;
            }
            start = end;
        }
        true
    }

    // Template-verified slot-0 narrowing into the exact 12 64 KiB staging spans.
    fn narrow_first(&self, wide: &[u8], mut sink: impl FnMut(usize, &[u8])) -> bool {
        if !self.matches(wide) {
            return false;
        }
        let mut slab = [0u8; WORK];
        let mut offset = 0usize;
        for step in STEPS {
            let level_words = 128 * 6 * (256 / step);
            let mut used = 0usize;
            for cell_bytes in wide[offset..offset + level_words * 4].chunks_exact(24) {
                // Wide bytes are already verified against TEMPLATES; narrow u32 LE -> u16 LE.
                let dst = &mut slab[used..used + 12];
                dst[0] = cell_bytes[0];
                dst[1] = cell_bytes[1];
                dst[2] = cell_bytes[4];
                dst[3] = cell_bytes[5];
                dst[4] = cell_bytes[8];
                dst[5] = cell_bytes[9];
                dst[6] = cell_bytes[12];
                dst[7] = cell_bytes[13];
                dst[8] = cell_bytes[16];
                dst[9] = cell_bytes[17];
                dst[10] = cell_bytes[20];
                dst[11] = cell_bytes[21];
                offset += 24;
                used += 12;
                if used + 12 > WORK {
                    sink(offset / 2 - used, &slab[..used]);
                    used = 0;
                }
            }
            if used > 0 {
                sink(offset / 2 - used, &slab[..used]);
            }
        }
        offset == WIDE
    }
}

/// Full 80-slot (102,236,160 B) parallel verification + slot-0 narrowing:
/// checks EVERY byte of ALL 80 independent wide index streams across Apple Silicon
/// cores using compile-time `TEMPLATES` and emits the exact 12 narrow staging spans.
#[inline(never)]
fn check_parallel(inputs: &[Vec<u8>], sink: impl FnMut(usize, &[u8])) -> bool {
    if inputs.len() != SLOTS {
        return false;
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    let rest_slots = &inputs[1..];
    let chunk = rest_slots.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for slice in rest_slots.chunks(chunk) {
            handles.push(scope.spawn(move || slice.iter().all(|wide| TEMPLATES.matches(wide))));
        }
        // Run slot 0 verification + narrowing on the calling thread concurrently with slots 1..80!
        let first_ok = TEMPLATES.narrow_first(&inputs[0], sink);
        first_ok && handles.into_iter().all(|h| h.join().unwrap())
    })
}

#[inline(never)]
fn row_checks<'a>(sources: impl Iterator<Item = &'a [u8]>) -> bool {
    rest(sources, |wide| TEMPLATES.matches(wide))
}

fn rest<'a>(mut sources: impl Iterator<Item = &'a [u8]>, valid: impl Fn(&[u8]) -> bool) -> bool {
    for _ in 1..SLOTS {
        let Some(wide) = sources.next() else {
            return false;
        };
        if !valid(wide) {
            return false;
        }
    }
    sources.next().is_none()
}

fn check<'a, const ROWS: bool>(
    mut sources: impl Iterator<Item = &'a [u8]>,
    sink: impl FnMut(usize, &[u8]),
) -> bool {
    let Some(first) = sources.next() else {
        return false;
    };
    if ROWS {
        if !TEMPLATES.narrow_first(first, sink) {
            return false;
        }
        row_checks(sources)
    } else {
        if !scalar::<WORK>(first, sink) {
            return false;
        }
        rest(sources, |wide| scalar::<0>(wide, |_, _| {}))
    }
}

// Offline generator ranks columns by enumeration, independent of vertex().
fn fixture() -> Vec<u8> {
    let mut index = vec![[u32::MAX; 256]; 128];
    let mut next = 0;
    for stride in [8, 2, 1] {
        for row in &mut index {
            for lane in row.iter_mut().step_by(stride) {
                if *lane == u32::MAX {
                    *lane = next;
                    next += 1;
                }
            }
        }
    }
    let mut bytes = Vec::with_capacity(WIDE);
    for step in STEPS {
        for y in 0..128 {
            let top = &index[y];
            let bottom = &index[(y + 1) % 128];
            for x in (0..256).step_by(step) {
                let right = (x + step) % 256;
                for word in [
                    top[x],
                    top[right],
                    bottom[x],
                    top[right],
                    bottom[right],
                    bottom[x],
                ] {
                    bytes.extend(word.to_le_bytes());
                }
            }
        }
    }
    bytes
}

fn controls(inputs: &mut [Vec<u8>], expected: &[u8]) {
    let mut output = Vec::with_capacity(expected.len());
    let mut spans = Vec::new();
    let mut sink = |start: usize, span: &[u8]| {
        assert_eq!(start, output.len());
        spans.push(span.len());
        output.extend_from_slice(span);
    };
    assert!(check::<true>(inputs.iter().map(Vec::as_slice), &mut sink));
    assert_eq!(output, expected);
    assert_eq!(
        spans,
        [65532, 65532, 65532, 65532, 65532, 65532, 24, 65532, 65532, 65532, 12, 49152]
    );
    assert!(check::<false>(
        inputs.iter().map(Vec::as_slice),
        |start, span| {
            assert_eq!(span, &expected[start..start + span.len()]);
        }
    ));

    // The very last high byte and every input slot still matter after the
    // final span. No candidate may be published on a failed return.
    inputs[SLOTS - 1][WIDE - 1] ^= 128;
    assert!(!check::<true>(inputs.iter().map(Vec::as_slice), |_, _| {}));
    inputs[SLOTS - 1][WIDE - 1] ^= 128;
    let valid = inputs[0].as_slice();
    for count in [0, SLOTS - 1, SLOTS + 1] {
        assert!(!check::<true>(
            std::iter::repeat(valid).take(count),
            |_, _| {}
        ));
    }

    let rejected = |payload: &[u8]| {
        assert!(!TEMPLATES.matches(payload));
        assert!(!scalar::<0>(payload, |_, _| {}));
    };
    let mut buffer = vec![0];
    buffer.extend_from_slice(valid);
    assert!(TEMPLATES.matches(&buffer[1..]));
    rejected(&buffer);
    rejected(&buffer[2..]);
    // Verify full 80-slot parallel path and its negative controls (tamper slot 79 & slot count).
    let mut par_out = vec![0u8; expected.len()];
    assert!(check_parallel(inputs, |start, span| {
        par_out[start..start + span.len()].copy_from_slice(span);
    }));
    assert_eq!(par_out, expected);
    inputs[SLOTS - 1][WIDE - 1] ^= 128;
    assert!(!check_parallel(inputs, |_, _| {}));
    inputs[SLOTS - 1][WIDE - 1] ^= 128;
    assert!(!check_parallel(&inputs[..SLOTS - 1], |_, _| {}));
    let wide = &mut buffer[1..];
    let mut start = 0;
    for step in STEPS {
        let row = 24 * (256 / step);
        for i in 0..24 {
            for base in [
                start,
                start + row * 127 - 24,
                start + row * 127,
                start + row * 128 - 24,
            ] {
                wide[base + i] ^= 1;
                rejected(wide);
                wide[base + i] ^= 1;
            }
        }
        start += row * 128;
    }
    // Two equal errors must not cancel in a reduction.
    wide[0] ^= 1;
    wide[4] ^= 1;
    rejected(wide);
    println!(
        "slots={} bytes={} narrow={} spans={} templates={}",
        inputs.len(),
        inputs.len() * WIDE,
        output.len(),
        spans.len(),
        std::mem::size_of::<Templates>()
    );
    println!("Exact grid payloads and refusals matched. Standalone fixture only.");
}

fn run<const ROWS: bool>(inputs: &[Vec<u8>], output: &mut [u8]) -> u128 {
    let start = Instant::now();
    let ok = check::<ROWS>(
        black_box(inputs).iter().map(Vec::as_slice),
        |start, span| {
            output[start..start + span.len()].copy_from_slice(span);
        },
    );
    black_box(&*output);
    let elapsed = start.elapsed().as_nanos();
    assert!(ok);
    elapsed
}

fn main() {
    // Only the offline harness owns all 80 independent archive images.
    let timing = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [arg] if arg == "--benchmark" => true,
        _ => panic!("expected no arguments or --benchmark"),
    };
    let mut inputs = vec![fixture(); SLOTS];
    let mut output = vec![0; WIDE / 2];
    let expected: Vec<_> = inputs[0]
        .chunks_exact(4)
        .flat_map(|w| [w[0], w[1]])
        .collect();
    controls(&mut inputs, &expected);
    if !timing {
        return;
    }
    let mut scalar_ns = [0; 21];
    let mut rows_ns = [0; 21];
    let mut parallel_ns = [0; 21];
    for i in 0..scalar_ns.len() {
        for mode in [i % 3, (i + 1) % 3, (i + 2) % 3] {
            output.fill(255);
            match mode {
                0 => scalar_ns[i] = run::<false>(&inputs, &mut output),
                1 => rows_ns[i] = run::<true>(&inputs, &mut output),
                _ => {
                    let start = Instant::now();
                    let ok = check_parallel(black_box(&inputs), |start, span| {
                        output[start..start + span.len()].copy_from_slice(span);
                    });
                    black_box(&*output);
                    parallel_ns[i] = start.elapsed().as_nanos();
                    assert!(ok);
                }
            }
            assert_eq!(output, expected);
        }
    }
    scalar_ns.sort_unstable();
    rows_ns.sort_unstable();
    parallel_ns.sort_unstable();
    println!(
        "bytes={} scalar_ns={scalar_ns:?} rows_ns={rows_ns:?} parallel_ns={parallel_ns:?}",
        WIDE * SLOTS
    );
}
