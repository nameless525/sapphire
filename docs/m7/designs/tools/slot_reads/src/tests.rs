use super::*;
use fixture::{Case::*, build, checksum, pin, reseal};
use std::io::Write;

// Retained, then bounded with each kind of witness.
const ARMS: [(bool, Writers); 3] =
    [(false, Writers::OwnProcess), (true, Writers::OwnProcess), (true, Writers::Others)];

fn both(data: &[u8], e: &Expected, want: Result<()>) {
    let mut lease = pin(data);
    for (bounded, writers) in ARMS {
        let mut stage = Staging::new(lease.n, bounded, writers).unwrap();
        assert_eq!(validate(&mut lease, &mut stage, e), want);
    }
}

#[test]
fn raw_lz4_and_partial_tail() {
    for case in [Compact, Mixed, Stress] {
        let (b, e) = build(case);
        both(&b, &e, Ok(()));
    }
}

#[test]
fn framing_survives_a_fresh_seal() {
    let (bytes, e) = build(Mixed);
    for (at, word, error) in [
        (136, u64::MAX, "extent"),
        (136, 896, "layout"),
        (144, LIMIT as u64, "range"),
        (152, LIMIT as u64, "output cap"),
        (112, 0, "trailer"),
        (8, 42, "identity"),
        (bytes.len() - 56, 42, "seal fields"),
    ] {
        let mut b = bytes.clone();
        b[at..at + 8].copy_from_slice(&word.to_le_bytes());
        reseal(&mut b);
        both(&b, &e, Err(error));
    }
    let mut b = bytes.clone();
    let fill = 768 + u64_at(&b, 144) as usize;
    assert!(fill < u64_at(&b, 200) as usize);
    b[fill] = 1;
    reseal(&mut b);
    both(&b, &e, Err("alignment"));
    let mut b = bytes.clone();
    b.insert(b.len() - TRAILER, 0);
    let n = b.len();
    b[24..32].copy_from_slice(&((n - 40) as u64).to_le_bytes());
    b[n - 40..n - 32].copy_from_slice(&(n as u64).to_le_bytes());
    reseal(&mut b);
    both(&b, &e, Err("trailer"));
}

#[test]
fn independent_integrity_checks() {
    let (bytes, e) = build(Mixed);
    let mut b = bytes.clone();
    b[32] ^= 1;
    both(&b, &e, Err("checksum"));
    let mut b = bytes.clone();
    let n = b.len();
    b[n - 1] ^= 1;
    checksum(&mut b);
    both(&b, &e, Err("seal"));
    for (at, error) in [
        (1000, "section hash"),
        (n - TRAILER, "summary"),
        (n - 65, "summary"),
        (128, "id"),
        (134, "schema or codec"),
        (448 + 2, "inactive"),
    ] {
        let mut b = bytes.clone();
        b[at] ^= 2;
        reseal(&mut b);
        both(&b, &e, Err(error));
    }
}

fn mixed_with_first_output_length(declared: u32) -> (Lease, Expected) {
    let (mut b, e) = build(Mixed);
    // The unchanged compressed payload still expands to 65,536 bytes.
    assert_eq!(u32::from_le_bytes(field(&b, 772)), 65_536);
    b[772..776].copy_from_slice(&declared.to_le_bytes());
    let hash = blake3::hash(&b[768..768 + u64_at(&b, 144) as usize]);
    b[160..192].copy_from_slice(hash.as_bytes());
    reseal(&mut b);
    (pin(&b), e)
}

#[test]
fn oversized_declaration_fails_before_writing() {
    let (mut lease, e) = mixed_with_first_output_length(65_537);
    for (bounded, writers) in ARMS {
        let mut stage = Staging::new(lease.n, bounded, writers).unwrap();
        stage.output.fill(0xab);
        assert_eq!(validate(&mut lease, &mut stage, &e), Err("frame extent"));
        assert!(stage.output.iter().all(|&b| b == 0xab));
    }
}

#[test]
fn lz4_overflow_preserves_the_byte_outside_the_destination() {
    let (mut lease, e) = mixed_with_first_output_length(65_535);
    for (bounded, writers) in ARMS {
        let mut stage = Staging::new(lease.n, bounded, writers).unwrap();
        stage.output[65_535] = 0xab;
        assert_eq!(validate(&mut lease, &mut stage, &e), Err("lz4"));
        // The decoder may have written a prefix inside the failed destination.
        assert_eq!(stage.output[65_535], 0xab);
    }
}

#[test]
fn interrupted_and_changed_rereads() {
    for writers in [Writers::OwnProcess, Writers::Others] {
        changed_rereads(writers);
    }
}

fn changed_rereads(writers: Writers) {
    let (bytes, e) = build(Mixed);
    for (at, error) in [
        (PREFIX, "changed window"),
        (PREFIX + WINDOW + 1, "changed window"),
        (bytes.len() - TRAILER - 1, "changed window"),
        (bytes.len(), "short read"),
    ] {
        // Deliberately keep an uncooperative writer open, unlike pin().
        let mut writer = tempfile::NamedTempFile::new().unwrap();
        writer.write_all(&bytes).unwrap();
        let mut lease = Lease {
            file: File::open(writer.path()).unwrap(),
            n: bytes.len(),
            read: 0,
        };
        let mut stage = Staging::new(bytes.len(), true, writers).unwrap();
        let entries = verify(&mut lease, &mut stage, &e).unwrap();
        assert!(stage.output.iter().all(|&v| v == 0));
        if at == bytes.len() {
            writer
                .as_file()
                .set_len((PREFIX + WINDOW - 1) as u64)
                .unwrap();
        } else {
            writer.seek(SeekFrom::Start(at as u64)).unwrap();
            writer.write_all(&[bytes[at] ^ 0x80]).unwrap();
        }
        assert_eq!(decode(&mut lease, &mut stage, &e, entries), Err(error));
        if at <= PREFIX || at == bytes.len() {
            assert!(stage.output.iter().all(|&v| v == 0));
        }
    }
}

#[test]
fn independently_expected_cut_and_root() {
    let (b, mut e) = build(Compact);
    e.first += 1;
    both(&b, &e, Err("cut"));
    e.first -= 1;
    e.root = blake3::hash(b"another manifest");
    both(&b, &e, Err("root"));
}

#[test]
fn resource_caps_and_edited_projection() {
    for n in [0, PREFIX + TRAILER - 1, LIMIT + 1, usize::MAX] {
        assert!(matches!(Staging::new(n, true, Writers::OwnProcess), Err("size")));
    }
    let (mut b, mut e) = build(Mixed);
    // Rewrite a raw Section 5 including its directory hash, summary, seal and XXH3.
    // Even passing the edited section digest leaves a distinct pre-encode witness.
    let start = u64_at(&b, 392) as usize;
    b[start + 128] ^= 1;
    let hash = blake3::hash(&b[start..start + u64_at(&b, 400) as usize]);
    b[416..448].copy_from_slice(hash.as_bytes());
    let summary = b.len() - TRAILER;
    b[summary + 128..summary + 160].copy_from_slice(hash.as_bytes());
    reseal(&mut b);
    both(&b, &e, Err("summary"));
    e.decoded[4] = hash;
    both(&b, &e, Err("saved commitment"));
}

#[test]
fn fault_after_consuming_first_window() {
    for writers in [Writers::OwnProcess, Writers::Others] {
        fault_after_first_window(writers);
    }
}

fn fault_after_first_window(writers: Writers) {
    let (bytes, e) = build(Mixed);
    let mut writer = tempfile::NamedTempFile::new().unwrap();
    writer.write_all(&bytes).unwrap();
    let mut lease = Lease {
        file: File::open(writer.path()).unwrap(),
        n: bytes.len(),
        read: 0,
    };
    let mut stage = Staging::new(bytes.len(), true, writers).unwrap();
    verify(&mut lease, &mut stage, &e).unwrap();
    lease.seek(PREFIX).unwrap();
    let mut payload = Payload {
        lease: &mut lease,
        data: &mut stage.data,
        witnesses: &stage.witnesses,
        at: 0,
        filled: 0,
        next: 0,
    };
    for offset in [0, BLOCK] {
        assert_eq!(
            payload.take(BLOCK).unwrap(),
            &bytes[PREFIX + offset..PREFIX + offset + BLOCK]
        );
    }
    let at = PREFIX + WINDOW + 35;
    writer.seek(SeekFrom::Start(at as u64)).unwrap();
    writer.write_all(&[bytes[at] ^ 1]).unwrap();
    // Even a request for only the first byte must verify the whole window first.
    assert_eq!(payload.take(1), Err("changed window"));
}

#[test]
fn invalid_seal_never_calls_the_decoder() {
    let (mut bytes, e) = build(Mixed);
    *bytes.last_mut().unwrap() ^= 1;
    checksum(&mut bytes);
    let mut lease = pin(&bytes);
    for (bounded, writers) in ARMS {
        let mut stage = Staging::new(lease.n, bounded, writers).unwrap();
        stage.output.fill(0xa5);
        assert_eq!(validate(&mut lease, &mut stage, &e), Err("seal"));
        assert!(stage.output.iter().all(|&v| v == 0xa5));
    }
}

#[test]
fn immutable_lease_matches_full_validation_and_rejects_faults() {
    for case in [Compact, Mixed, Stress] {
        let (b, e) = build(case);
        let mut lease = pin(&b);
        let mut stage = Staging::new(lease.n, true, Writers::OwnProcess).unwrap();
        assert_eq!(validate_immutable_lease(&mut lease, &mut stage, &e), Ok(()));
    }
    let (mut b, mut e) = build(Stress);
    e.first += 1;
    {
        let mut lease = pin(&b);
        let mut stage = Staging::new(lease.n, true, Writers::OwnProcess).unwrap();
        assert_eq!(validate_immutable_lease(&mut lease, &mut stage, &e), Err("cut"));
    }
    e.first -= 1;
    *b.last_mut().unwrap() ^= 1;
    checksum(&mut b);
    {
        let mut lease = pin(&b);
        let mut stage = Staging::new(lease.n, true, Writers::OwnProcess).unwrap();
        stage.output.fill(0xa5);
        assert_eq!(validate_immutable_lease(&mut lease, &mut stage, &e), Err("seal"));
        assert!(stage.output.iter().all(|&v| v == 0xa5));
    }
}

#[test]
fn witness_sizes_and_thread_counts() {
    for (case, threads) in [(Compact, [1, 1, 1]), (Mixed, [10, 2, 2]), (Stress, [10, 3, 3])] {
        let (b, e) = build(case);
        let mut lease = pin(&b);
        for (i, (bounded, writers)) in ARMS.into_iter().enumerate() {
            let mut stage = Staging::new(lease.n, bounded, writers).unwrap();
            validate(&mut lease, &mut stage, &e).unwrap();
            assert_eq!(stage.threads, threads[i], "{case:?} arm {i}");
            let bytes = if stage.stream() { [0, 2048, 4096][i] } else { 0 };
            assert_eq!(stage.witnesses.bytes(), bytes, "{case:?} arm {i}");
        }
    }
}

#[test]
fn witness_key_is_random_for_each_process() {
    const CHILD: &str = "M7_SLOT_READS_WITNESS_CHILD";
    let witness = || {
        let mut keyed = Witnesses::Keyed(witness_secret().unwrap(), vec![0]);
        keyed.record(0, b"one fixed window");
        let Witnesses::Keyed(_, values) = keyed else { unreachable!() };
        format!("witness {:032x}", values[0])
    };
    if std::env::var_os(CHILD).is_some() {
        println!("{}", witness());
        return;
    }
    let child = || {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::witness_key_is_random_for_each_process", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        let at = text.find("witness ").unwrap();
        text[at..at + 40].to_owned()
    };
    let (first, second) = (child(), child());
    assert!(first != second && first != witness() && second != witness());
    assert_eq!(witness(), witness()); // one key for the whole process
    // No fallback key when the OS source fails.
    assert_eq!(draw_secret(|_| false), Err("random source"));
}

#[test]
fn a_sleeping_wait_ends_without_a_wake_up() {
    let ready = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(5));
            ready.store(true, Ordering::Release); // no unpark
        });
        let mut polls = 0u32;
        wait_until(|| {
            polls += 1;
            ready.load(Ordering::Acquire)
        });
        assert!(polls > SPINS, "the wait never reached the timed park");
    });
}
