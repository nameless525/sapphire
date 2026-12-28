use super::*;
use crate::{owners, request, GENERATION};
use ops_core::SplitMix64;

fn rows(sizes: &[usize]) -> Vec<Vec<u8>> {
    sizes.iter().enumerate().map(|(i, &n)| {
        (0..n).map(|j| (i * 23 + j * 175 + j / 256) as u8).collect()
    }).collect()
}

// Independent, fully materialized ordinal stream, without positions or grants.
fn whole(data: &[Vec<u8>], have: u32) -> Vec<u8> {
    let mut result = Vec::new();
    for (i, bytes) in data.iter().enumerate() {
        if have & (1 << i) == 0 {
            result.extend_from_slice(&(i as u32).to_le_bytes());
            result.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            result.extend_from_slice(bytes);
        }
    }
    result
}

fn ready<'a, W: Window, const L: bool>(
    pin: &'a Pin<'a>, budget: usize, have: [u32; 3],
) -> Sender<'a, W, L> {
    let mut sender = Sender::new(pin, owners(), budget).unwrap();
    for (owner, mask) in owners().into_iter().zip(have) {
        sender.admit(owner, 1, &GENERATION, &request(pin.page, mask), true).unwrap();
    }
    sender
}

#[test]
fn source_admission_rechecks_owner_generation_frame_and_bounds() {
    type S<'a> = Sender<'a, BoundedPacer416, false>;
    assert!(page_root(&rows(&[65_537])).is_err());
    assert!(page_root(&rows(&[1; 33])).is_err());
    let mut data = rows(&[0, 32, 4096]);
    let page = page_root(&data).unwrap();
    data.swap(0, 2);
    assert!(Pin::new(&data, page, GENERATION).is_err());
    data.swap(0, 2);
    data[1][31] ^= 1;
    assert!(Pin::new(&data, page, GENERATION).is_err());
    data[1][31] ^= 1;
    let pin = Pin::new(&data, page, GENERATION).unwrap();
    for budget in [0, 361, usize::MAX] { assert!(S::new(&pin, owners(), budget).is_err()); }
    let mut bad = owners();
    bad.swap(0, 1);
    assert!(S::new(&pin, bad, 360).is_err());
    let mut bad = owners();
    bad[1].epoch += 1;
    assert!(S::new(&pin, bad, 360).is_err());
    let mut s: S = ready(&pin, 360, [0; 3]);
    let a = owners()[0];
    let req = request(page, 0);
    for owner in [
        Owner { run: 2, ..a }, Owner { epoch: 5, ..a }, Owner { slot: 0, ..a },
        Owner { slot: 255, ..a }, Owner { incarnation: 71, ..a },
    ] {
        assert!(s.admit(owner, 2, &GENERATION, &req, true).is_err());
        assert!(s.revoke(owner, 1).is_err());
    }
    assert!(s.admit(a, 2, &GENERATION, &req, false).is_err());
    assert!(s.admit(a, 2, &[9; 32], &req, true).is_err());
    for malformed in [
        vec![], page.to_vec(), request([4; 32], 0), request(page, 8),
        [&page[..], &[1, 0, 0, 0, 0]].concat(), [&page[..], &[2]].concat(),
        [&page[..], &[1, 1]].concat(), [&page[..], &[0, 0]].concat(),
    ] {
        assert!(s.admit(a, 2, &GENERATION, &malformed, true).is_err());
    }
    assert!(s.admit(a, 1, &GENERATION, &req, true).is_err());
    assert!(s.revoke(a, 2).is_err());
    let t = s.issue(false, 512, true).unwrap().unwrap();
    assert_eq!((t.owner, t.attempt, t.size), (a, 1, 360));
}

#[test]
fn exact_release_only_across_96_replacements_and_withdrawal() {
    let data = rows(&[99, 65536, 87]);
    let page = page_root(&data).unwrap();
    let pin = Pin::new(&data, page, GENERATION).unwrap();
    let mut sender = ready::<BoundedPacer416, true>(&pin, 416, [0; 3]);
    let mut other = ready::<BoundedPacer416, true>(&pin, 416, [0; 3]);
    let foreign = other.issue(false, 512, true).unwrap().unwrap();
    for attempt in 1..=32 {
        for a in owners() {
            let t = sender.issue(false, 512, true).unwrap().unwrap();
            assert_eq!((t.owner, t.attempt, t.offset), (a, attempt, 0));
            let saved = sender.slices(t).unwrap().concat();
            assert_eq!(saved, whole(&data, 0)[..416]);
            if attempt % 2 == 0 { sender.revoke(a, attempt).unwrap(); }
            sender.admit(a, attempt + 1, &GENERATION, &request(page, 0), true).unwrap();
            assert!(sender.revoke(a, attempt).is_err());
            assert!(sender.retire(t, t.size + 1).is_err());
            for wrong in [
                foreign, Ticket { owner: Owner { run: 0, ..a }, ..t },
                Ticket { owner: Owner { epoch: 0, ..a }, ..t },
                Ticket { owner: Owner { slot: 0, ..a }, ..t },
                Ticket { owner: Owner { incarnation: 0, ..a }, ..t },
                Ticket { attempt: attempt + 1, ..t }, Ticket { serial: t.serial - 1, ..t },
                Ticket { offset: 1, ..t }, Ticket { size: 0, ..t }, Ticket { lease: 0, ..t },
            ] {
                assert!(sender.retire(wrong, 0).is_err());
                assert!(sender.slices(wrong).is_err());
                assert!(sender.issue(false, 512, true).unwrap().is_none());
                assert_eq!(sender.slices(t).unwrap().concat(), saved);
            }
            assert!(!sender.retire(t, t.size).unwrap());
            assert!(sender.retire(t, t.size).is_err());
            assert!(sender.slices(t).is_err());
        }
    }
    let t = sender.issue(false, 512, true).unwrap().unwrap();
    assert_eq!((t.attempt, t.serial, t.offset), (33, 97, 0));
    sender.close();
    assert!(!sender.drained());
    assert_eq!(sender.slices(t).unwrap().concat(), whole(&data, 0)[..416]);
    assert!(sender.admit(t.owner, 34, &GENERATION, &request(page, 0), true).is_err());
    assert!(!sender.retire(t, 19).unwrap());
    assert!(sender.drained() && sender.issue(false, 512, true).unwrap().is_none());
    assert!(other.retire(foreign, foreign.size).unwrap());
}

#[test]
fn attempt_serial_and_lease_exhaustion_never_reuse_ids() {
    let counter = AtomicU64::new(u64::MAX - 1);
    assert_eq!(lease_id(&counter), Ok(u64::MAX - 1));
    assert!(lease_id(&counter).is_err() && lease_id(&counter).is_err());
    let data = rows(&[65536]);
    let page = page_root(&data).unwrap();
    let pin = Pin::new(&data, page, GENERATION).unwrap();
    let mut s = ready::<BoundedPacer416, true>(&pin, 416, [0; 3]);
    let a = owners()[0];
    s.admit(a, u64::MAX, &GENERATION, &request(page, 0), true).unwrap();
    assert!(s.admit(a, 0, &GENERATION, &request(page, 0), true).is_err());
    s.serial = u64::MAX - 1;
    let t = s.issue(false, 512, true).unwrap().unwrap();
    assert_eq!((t.serial, t.attempt), (u64::MAX, u64::MAX));
    assert!(s.retire(t, t.size).unwrap());
    let before = s.positions;
    assert!(s.issue(false, 512, true).is_err());
    assert_eq!(before, s.positions);
    assert!(s.pending.is_none());
}

#[test]
fn every_short_write_across_three_slices_resumes_at_exact_byte() {
    let data = rows(&[101, 397, 55]);
    let pin = Pin::new(&data, page_root(&data).unwrap(), GENERATION).unwrap();
    let want = whole(&data, 0);
    for accepted in 0..=416 {
        let mut s = ready::<BoundedPacer416, true>(&pin, 416, [0, 7, 7]);
        let t = s.issue(false, 512, true).unwrap().unwrap();
        assert_eq!(s.slices(t).unwrap().map(|b| b.len()), [8, 101, 307]);
        let mut out = s.slices(t).unwrap().concat()[..accepted].to_vec();
        assert_eq!(s.retire(t, accepted as u32), Ok(accepted != 0));
        while let Some(next) = s.issue(false, 512, true).unwrap() {
            assert_eq!(next.offset as usize, out.len());
            for b in s.slices(next).unwrap() { out.extend_from_slice(b); }
            assert!(s.retire(next, next.size).unwrap());
        }
        assert_eq!(out, want);
        assert!(s.drained());
    }
}

fn compare<W: Window, const L: bool>(pin: &Pin<'_>, have: [u32; 3], cap: usize, seed: u64) {
    let mut rng = SplitMix64::new(seed);
    let mut sender = ready::<W, L>(pin, cap, have);
    let want = have.map(|m| whole(pin.rows, m));
    let mut offsets = [0; 3];
    let mut turn = 0;
    let mut calls = 0;
    while let Some(k) = (0..3).map(|i| (turn + i) % 3).find(|&k| offsets[k] < want[k].len()) {
        calls += 1;
        assert!(calls <= 100_000);
        assert!(sender.issue(true, 512, true).unwrap().is_none());
        assert!(sender.issue(false, FRAMING, true).unwrap().is_none());
        let grant = FRAMING + 1 + (rng.next_u32() as usize % 512);
        let gather = calls % 2 == 0;
        let ticket = sender.issue(false, grant, gather).unwrap().unwrap();
        assert_eq!(ticket.owner, owners()[k]);
        assert_eq!(ticket.offset as usize, offsets[k]);
        assert!(sender.issue(false, 512, true).unwrap().is_none());
        let slices = sender.slices(ticket).unwrap();
        if !gather { assert_eq!(slices.iter().filter(|s| !s.is_empty()).count(), 1); }
        let n = ticket.size as usize;
        let available = (want[k].len() - offsets[k]).min(cap).min(grant - FRAMING);
        assert!(n >= available.min(W::WIDTH) && n <= available && n > 0);
        assert!(n - slices[1].len() <= W::WIDTH);
        assert_eq!(slices.concat(), want[k][offsets[k]..offsets[k] + n]);
        let accepted = match calls % 7 {
            0 => 0, 1 => 1, 2 => n / 2, _ => n,
        };
        assert_eq!(sender.retire(ticket, accepted as u32), Ok(accepted != 0));
        offsets[k] += accepted;
        turn = (k + 1) % 3;
    }
    assert!(sender.drained());
    assert!(sender.issue(false, 512, true).unwrap().is_none());
}

#[test]
fn unequal_masks_grants_retries_and_short_writes_match_materialized_oracle() {
    let mut rng = SplitMix64::new(0x13ab_65ff);
    for count in 0..=32 {
        let sizes: Vec<_> = (0..count).map(|i| match i % 7 {
            0 => 0, 1 => 1, 2 => 4096, _ => rng.next_u32() as usize % 32769,
        }).collect();
        let data = rows(&sizes);
        let pin = Pin::new(&data, page_root(&data).unwrap(), GENERATION).unwrap();
        let all = ((1u64 << count) - 1) as u32;
        for masks in [[0; 3], [all, all / 2, 0], std::array::from_fn(|_| rng.next_u32() & all)] {
            let seed = rng.next_u64();
            compare::<Wide, false>(&pin, masks, 416, seed);
            compare::<BoundedPacer416, false>(&pin, masks, 256, seed);
            compare::<BoundedPacer416, false>(&pin, masks, 360, seed);
            compare::<BoundedPacer416, true>(&pin, masks, 360, seed);
            compare::<BoundedPacer416, true>(&pin, masks, 416, seed);
        }
    }
}
