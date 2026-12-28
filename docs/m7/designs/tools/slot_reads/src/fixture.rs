use super::*;
use std::io::Write;
use std::time::Instant;

#[derive(Debug, Copy, Clone, PartialEq)]
pub enum Case {
    Compact,
    Mixed,
    Stress,
}

pub fn checksum(data: &mut [u8]) {
    let mut c = Xxh3::new();
    c.update(&data[..32]);
    c.update(&data[40..]);
    data[32..40].copy_from_slice(&c.digest().to_le_bytes());
}

// Independent contiguous encoding. Avoid sharing the reader's offsets or hash partitions.
pub fn reseal(data: &mut [u8]) {
    let stop = data.len() - 32;
    data[32..40].fill(0);
    data[stop..].fill(0);
    let hash = Hasher::new().update(DOMAIN).update(data).finalize();
    data[stop..].copy_from_slice(hash.as_bytes());
    checksum(data);
}

pub fn build(case: Case) -> (Vec<u8>, Expected) {
    let mut e = Expected {
        generation: 17,
        first: 42,
        cursor: 843,
        profile: blake3::hash(b"fixture profile"),
        base: blake3::hash(b"synthetic Day-1"),
        root: blake3::hash(b"synthetic manifest for confirmed tick 842"),
        decoded: [Hash::from([0; 32]); 6],
        projection: Hash::from([0; 32]),
    };
    let mut saved = Hasher::new();
    saved.update(b"SlotReadProbe/Saved/1");
    let mut file = vec![0; 768];
    file[..8].copy_from_slice(b"SPSL\x02\0\0\0");
    file[8..16].copy_from_slice(&e.generation.to_le_bytes());
    file[16] = 3;
    file[40..48].copy_from_slice(&842u64.to_le_bytes());
    file[48..80].copy_from_slice(e.profile.as_bytes());
    file[80..112].copy_from_slice(e.base.as_bytes());
    for id in 1..=10 {
        file[128 + 64 * (id - 1)] = id as u8;
    }
    let mut summary = [0u8; 16384];
    summary[320..322].copy_from_slice(&0x21fu16.to_le_bytes());
    let sizes = match case {
        Case::Compact => [16384, 16384, 32768, 32768, 6144, 1024],
        Case::Mixed => [131072, 131072, 131072, 131072, 32768, 4096],
        Case::Stress => [
            2 << 20,
            2 << 20,
            4 << 20,
            6 << 20,
            1 << 20,
            (1 << 20) - 17216,
        ],
    };
    for (i, id) in IDS.into_iter().enumerate() {
        let lz4 = case == Case::Mixed && id <= 4;
        let mut row = vec![0u8; sizes[i]];
        row[0] = id as u8;
        row[4..8].copy_from_slice(&[1, 0, 3, 0]);
        row[8..16].copy_from_slice(&((sizes[i] - 64) as u64).to_le_bytes());
        let mut rng = Hasher::new().update(&[id as u8]).finalize_xof();
        rng.fill(&mut row[64..]);
        if lz4 {
            for block in row.chunks_mut(65536) {
                block[45000..].fill(0);
            }
        }
        if id == 1 {
            row[64..72].copy_from_slice(&e.first.to_le_bytes());
            row[72..80].copy_from_slice(&e.cursor.to_le_bytes());
        } else if id == 10 {
            row[64..96].copy_from_slice(e.root.as_bytes());
        }
        saved.update(&(row.len() as u64).to_le_bytes()).update(&row);
        e.decoded[i] = blake3::hash(&row);
        summary[32 * (id - 1)..32 * id].copy_from_slice(e.decoded[i].as_bytes());
        file.resize(file.len().next_multiple_of(128), 0);
        let start = file.len();
        if lz4 {
            for block in row.chunks(65536) {
                let compressed = lz4_flex::block::compress(block);
                file.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
                file.extend_from_slice(&(block.len() as u32).to_le_bytes());
                file.extend_from_slice(&compressed);
            }
        } else {
            file.extend_from_slice(&row);
        }
        let hash = blake3::hash(&file[start..]);
        let size = file.len() - start;
        let off = 128 + 64 * (id - 1);
        let entry = &mut file[off..off + 64];
        entry[2..7].copy_from_slice(&[1, 0, 3, 0, lz4 as u8]);
        entry[8..16].copy_from_slice(&(start as u64).to_le_bytes());
        entry[16..24].copy_from_slice(&(size as u64).to_le_bytes());
        entry[24..32].copy_from_slice(&(sizes[i] as u64).to_le_bytes());
        entry[32..64].copy_from_slice(hash.as_bytes());
    }
    e.projection = saved.finalize();
    let end = file.len() as u64;
    let n = end + 16384 + 64;
    file[24..32].copy_from_slice(&(n - 40).to_le_bytes());
    file[112..120].copy_from_slice(&end.to_le_bytes());
    file.extend_from_slice(&summary);
    file.extend_from_slice(b"SPSL2END");
    file.extend_from_slice(&17u64.to_le_bytes());
    file.extend_from_slice(&842u64.to_le_bytes());
    file.extend_from_slice(&n.to_le_bytes());
    file.extend_from_slice(&[0; 32]);
    reseal(&mut file);
    if case == Case::Stress {
        assert_eq!(file.len(), 16 << 20);
    }
    (file, e)
}

pub fn pin(data: &[u8]) -> Lease {
    let mut source = tempfile::NamedTempFile::new().unwrap();
    source.write_all(data).unwrap();
    let path = source.into_temp_path(); // close the sole writer
    let file = File::open(&path).unwrap();
    file.try_lock_shared().unwrap();
    path.close().unwrap(); // unlink the private source
    Lease {
        file,
        n: data.len(),
        read: 0,
    }
}

pub fn run(case: Case) {
    let (bytes, expected) = build(case);
    let mut lease = pin(&bytes);
    let n = bytes.len();
    println!("{case:?} n={n} digest={}", blake3::hash(&bytes));
    drop(bytes);
    // Retained, bounded with the private key, bounded with BLAKE3 against other writers.
    let arm = |i: usize| {
        let writers = if i == 2 { Writers::Others } else { Writers::OwnProcess };
        Staging::new(n, i != 0, writers).unwrap()
    };
    let mut arms = [0, 1, 2].map(arm);
    for (i, s) in arms.iter_mut().enumerate() {
        validate(&mut lease, s, &expected).unwrap();
        let extra = if s.stream() { n - PREFIX - TRAILER } else { 0 };
        assert_eq!(lease.read, n + extra);
        println!(
            "  arm={i} threads={} buffer={} witnesses={} output={} read={}",
            s.threads,
            s.data.capacity(),
            s.witnesses.bytes(),
            s.output.capacity(),
            lease.read
        );
    }
    // Each of the six arm orders runs twice. All paths have a warm file and reusable storage.
    let order = |round: usize| {
        let mut order = [0, 1, 2];
        order.rotate_left(round % 3);
        if round % 2 == 1 {
            order.reverse();
        }
        order
    };
    let print = |round: usize, ns: [u128; 3], cpu: [u128; 3]| {
        println!("  {round} {} {} {} cpu {} {} {}", ns[0], ns[1], ns[2], cpu[0], cpu[1], cpu[2]);
    };
    println!("  reused");
    for round in 0..12 {
        let (mut ns, mut cpu) = ([0u128; 3], [0u128; 3]);
        for i in order(round) {
            let (start, before) = (Instant::now(), cpu_ns());
            validate(&mut lease, &mut arms[i], &expected).unwrap();
            (ns[i], cpu[i]) = (start.elapsed().as_nanos(), cpu_ns() - before);
        }
        print(round, ns, cpu);
    }
    drop(arms);
    println!("  fresh");
    for round in 0..12 {
        let (mut ns, mut cpu) = ([0u128; 3], [0u128; 3]);
        for i in order(round) {
            let (start, before) = (Instant::now(), cpu_ns());
            let mut stage = arm(i);
            validate(&mut lease, &mut stage, &expected).unwrap();
            drop(stage);
            (ns[i], cpu[i]) = (start.elapsed().as_nanos(), cpu_ns() - before);
        }
        print(round, ns, cpu);
    }
}
