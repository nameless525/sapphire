//! Allocating fixtures and independent controls. No simulation or device timing.
use crate::age::{Dense, Overflow, Pair, Plan};
use crate::reservation::{assess, Capture, Change, Route};
use crate::roster::{bind, verify_slots, Book, Row, Swap, CLEAN, HOT, RUN};
use crate::snapshot::{Cut, Stream, WINDOW};
use crate::{Check, BASE, COHORT, EDGES, EXT, K, LOG, MAX, MESO, MICRO, STRIPE, STRIPES, WIDE};

pub(crate) fn dense(n: usize) -> Dense {
    let mut d = Dense {
        population: n,
        base: vec![0; BASE],
        ext: vec![0; EXT],
        wide: [Overflow::default(); 128],
        used: 0,
    };
    for (i, b) in d.base[..MICRO].iter_mut().enumerate() {
        *b = (128 + i % 120) as u8;
    }
    for (i, b) in d.ext[..n].iter_mut().enumerate() {
        *b = (i % 121) as u8;
    }
    d
}
pub(crate) fn add_wide(d: &mut Dense, row: usize, hi: u16) {
    assert!(d.used == 0 || (d.wide[d.used - 1].index() as usize) < row);
    if row < BASE {
        d.base[row] = 255
    } else {
        d.ext[row - BASE] = 255
    }
    d.wide[d.used] = Overflow {
        hi,
        row: [0; 3],
        flags: (d.used % 4) as u8,
    }
    .moved(row as u32);
    d.used += 1;
}
pub(crate) fn pairs_for(d: &Dense, slots: &[usize], drop: &[usize], gain: &[usize]) -> Vec<Pair> {
    (0..slots.len())
        .map(|i| Pair {
            slot: (slots[i] + 1) as u16,
            base: d.base[slots[i]],
            ext: d.ext[drop[i]],
            drop: drop[i] as u32,
            gain: gain[i] as u32,
        })
        .collect()
}
// Naive identity oracle. Allocate a fresh ordered list, remove old ranks
// physically, insert gains in final rank order and follow every overflow ID.
pub(crate) fn scalar(d: &Dense, n: usize, pairs: &[Pair]) -> Dense {
    let mut v = d.clone();
    let mut src = (BASE..BASE + n).collect::<Vec<_>>();
    let mut rem = pairs.to_vec();
    rem.sort_by_key(|x| x.drop);
    for p in rem.iter().rev() {
        src.remove(p.drop as usize);
        v.base[p.slot as usize - 1] = d.ext[p.drop as usize];
    }
    rem.sort_by_key(|x| x.gain);
    for p in &rem {
        src.insert(p.gain as usize, p.slot as usize - 1);
    }
    let mut idx = if d.used > 0 {
        (0..(BASE + n) as u32).collect::<Vec<_>>()
    } else {
        vec![]
    };
    if d.used > 0 {
        for p in pairs {
            idx[BASE + p.drop as usize] = u32::from(p.slot) - 1;
        }
    }
    for (r, &s) in src.iter().enumerate() {
        if d.used > 0 {
            idx[s] = (BASE + r) as u32;
        }
        v.ext[r] = if s < BASE { d.base[s] } else { d.ext[s - BASE] };
    }
    for s in &mut v.wide[..v.used] {
        *s = s.moved(idx[s.index() as usize]);
    }
    v.wide[..v.used].sort_by_key(Overflow::index);
    v
}
pub(crate) fn runrows(ids: &[u32], max_len: usize, kind: u8) -> Vec<Row> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < ids.len() {
        let mut j = i + 1;
        while j < ids.len()
            && j - i < max_len
            && ids[j] == ids[j - 1] + 1
            && ids[j] / COHORT == ids[i] / COHORT
        {
            j += 1;
        }
        out.push(Row {
            first: ids[i],
            len: (j - i) as u16,
            kind,
            mask: CLEAN,
        });
        i = j;
    }
    out
}
pub(crate) fn book(rows: &[Row]) -> Book<'_> {
    Book { rows, masks: &[] }
}
pub(crate) fn draw(x: &mut u64) -> usize {
    *x = x
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*x >> 32) as usize
}
pub(crate) fn sample(n: usize, k: usize, seed: &mut u64) -> Vec<usize> {
    assert!(k <= n);
    let mut a = Vec::new();
    while a.len() < k {
        let t = draw(seed) % n;
        if !a.contains(&t) {
            a.push(t)
        }
    }
    a
}
pub(crate) struct Trace {
    pub d: Dense,
    pub a: Vec<Row>,
    pub b: Vec<Row>,
    pub ma: Vec<[u64; 16]>,
    pub mb: Vec<[u64; 16]>,
    pub ops: Vec<Swap>,
}
impl Trace {
    pub fn books(&self) -> (Book<'_>, Book<'_>) {
        (
            Book {
                rows: &self.a,
                masks: &self.ma,
            },
            Book {
                rows: &self.b,
                masks: &self.mb,
            },
        )
    }

    pub fn bind(&self) -> Plan {
        let (a, b) = self.books();
        let p = bind(a, b, &self.ops, &self.d).unwrap();
        assert_eq!(p.population(), MAX);
        p
    }
}
pub(crate) fn straight(full: bool, wide: bool) -> Trace {
    // Initially all 25K Micro slots are held by Meso-addressed
    // people from another cohort. No ID is reused, renumbered or fabricated.
    let mut d = dense(MAX);
    let ids = (MESO..MESO + MAX as u32).collect::<Vec<_>>();
    let hot = (MESO + 3 * COHORT..MESO + 3 * COHORT + MICRO as u32).collect::<Vec<_>>();
    let a = [runrows(&ids, 1024, RUN), runrows(&hot, 1024, HOT)].concat();
    let k = if full { K } else { 1 };
    let mut ops = Vec::new();
    let mut br = ids.clone();
    let mut hr = hot.clone();
    for i in 0..k {
        let drop = if k == 1 { 0 } else { i * 7393 };
        let slot = if k == 1 { 0 } else { i * 2687 };
        ops.push(Swap {
            incoming: br[drop],
            outgoing: hr[slot],
            slot: slot as u32 + 1,
        });
        std::mem::swap(&mut br[drop], &mut hr[slot]);
    }
    br.sort_unstable();
    hr.sort_unstable();
    let mut b = [runrows(&br, 1024, RUN), runrows(&hr, 1024, HOT)].concat();
    b.sort_unstable_by_key(|r| r.first);
    if wide {
        for i in 0..k {
            add_wide(&mut d, i * 2687, 256 + i as u16);
        }
        for i in 0..128 - k {
            add_wide(&mut d, BASE + i * 631, 255 + i as u16);
        }
    }
    Trace {
        d,
        a,
        b,
        ma: vec![],
        mb: vec![],
        ops,
    }
}
pub(crate) fn near_masks(seed: u64) -> Trace {
    let mut seed = seed;
    let mut ma = vec![[0u64; 16]; 64];
    let mut mb = ma.clone();
    let mut r = Vec::new();
    let mut ops = Vec::new();
    let mut n = 0;
    for i in 0..64 {
        let start = MESO + i * 1024;
        let m = i as usize;
        let holes = sample(1024, 8, &mut seed);
        for &v in &holes {
            ma[m][v / 64] |= 1u64 << (v % 64);
        }
        mb[m] = ma[m];
        if i < K as u32 {
            let mut x = draw(&mut seed) % 1024;
            while holes.contains(&x) {
                x = (x + 1) % 1024;
            }
            let y = holes[0];
            mb[m][x / 64] |= 1u64 << (x % 64);
            mb[m][y / 64] &= !(1u64 << (y % 64));
            ops.push(Swap {
                slot: i + 1,
                incoming: start + x as u32,
                outgoing: start + y as u32,
            });
        }
        r.push(Row {
            first: start,
            len: 1024,
            kind: RUN,
            mask: i as u8,
        });
        n += 1016;
    }
    // Push the sorted index to 1024 rows using short, differently funded
    // descriptors. This stresses the age reader only (WS1 admission separate).
    let mut cursor = MESO + 65536;
    for left in (1..=960).rev() {
        let size = (MAX - n) / left;
        r.push(Row {
            first: cursor,
            len: size as u16,
            kind: RUN,
            mask: CLEAN,
        });
        cursor += size as u32;
        n += size;
    }
    assert_eq!(n, MAX);
    Trace {
        d: dense(MAX),
        a: r.clone(),
        b: r,
        ma,
        mb,
        ops,
    }
}
pub(crate) fn far_masks(seed: u64) -> Trace {
    let mut t = near_masks(seed);
    t.mb = t.ma.clone();
    t.ops.clear();
    for (i, r) in t.a.iter_mut().enumerate() {
        if (32..64).contains(&i) {
            r.first += 32768;
        }
        if i >= 64 {
            r.first -= 32768;
        }
    }
    t.a.sort_by_key(|r| r.first);
    t.b = t.a.clone();
    for i in 0..K {
        let a = i;
        let b = 63 - i;
        let active = (0..1024)
            .find(|&x| t.ma[a][x / 64] >> (x % 64) & 1 == 0)
            .unwrap();
        let masked = (0..1024)
            .rfind(|&x| t.ma[b][x / 64] >> (x % 64) & 1 != 0)
            .unwrap();
        t.mb[a][active / 64] |= 1u64 << (active % 64);
        t.mb[b][masked / 64] &= !(1u64 << (masked % 64));
        t.ops.push(Swap {
            incoming: t.a[a].first + active as u32,
            outgoing: t.a[1023 - i].first + masked as u32,
            slot: (i + 1) as u32,
        });
    }
    t
}

pub(crate) fn valley_rows(remote: &[u32], residents: &[u32]) -> Vec<Row> {
    let mut by_id = residents.to_vec();
    by_id.sort_unstable();
    let mut rows = runrows(remote, 1024, RUN);
    rows.extend(runrows(&by_id, 1024, HOT));
    rows.sort_unstable_by_key(|row| row.first);
    rows
}

/// Allocating host control. Compare every effective row with an independently
/// supplied owner partition. Individual residents may lack a HOT descriptor.
pub(crate) fn audit(owners: &[u32], remote: &[u32], book: Book<'_>, d: &Dense) -> Check<()> {
    demand!(owners.len() == MICRO && remote.len() <= MAX, "owner extent");
    book.validate()?;
    d.opening(remote.len())?;
    let mut sorted = Vec::with_capacity(MICRO);
    for (&id, &age) in owners.iter().zip(&d.base) {
        demand!(id != u32::MAX && (id != 0 || age == 0), "vacancy or poison");
        if id != 0 {
            sorted.push(id);
        }
    }
    sorted.sort_unstable();
    demand!(
        sorted.windows(2).all(|pair| pair[0] != pair[1]),
        "duplicate owner"
    );
    let (mut resident, mut rank) = (0, 0);
    for &r in book.rows {
        for offset in 0..usize::from(r.len) {
            if r.mask != CLEAN
                && book.masks[usize::from(r.mask)][offset / 64] >> (offset % 64) & 1 != 0
            {
                continue;
            }
            let id = r.first + offset as u32;
            while resident < sorted.len() && sorted[resident] < id {
                resident += 1;
            }
            demand!(
                (sorted.get(resident) == Some(&id)) == (r.kind == HOT),
                "resident class"
            );
            if r.kind != HOT {
                demand!(remote.get(rank) == Some(&id), "remote class");
                rank += 1;
            }
        }
    }
    demand!(rank == remote.len(), "missing nonresident");
    Ok(())
}

/// Independent million-address owner oracle. The first 100,000 addresses
/// represent exactly the scheduled set. No other address may be reached.
fn verify_owners(
    opening: &Dense,
    live: &Dense,
    residents: &[u32],
    remote: &[u32],
    seen: &mut [bool],
) {
    seen.fill(false);
    let high = MESO + 3 * COHORT;
    for (ids, bytes) in [(residents, &live.base), (remote, &live.ext)] {
        for (&id, &byte) in ids.iter().zip(bytes) {
            let (index, value) = if id < MESO {
                let i = (id - 1) as usize;
                assert!(i < MICRO - K);
                (i, opening.base[i])
            } else if id >= high {
                let i = MICRO - K + (id - high) as usize;
                assert!(i < MICRO);
                (i, opening.base[i])
            } else {
                let i = (id - MESO) as usize;
                assert!(i < MAX);
                (MICRO + i, opening.ext[i])
            };
            assert!(!seen[index]);
            seen[index] = true;
            assert_eq!(byte, value);
        }
    }
    assert!(seen[..MICRO + MAX].iter().all(|&x| x));
    assert!(seen[MICRO + MAX..].iter().all(|&x| !x));
}

/// Shared host replay. In this fresh opening the final ten slots already
/// hold Meso IDs. The untouched Valley roster cannot use this fast path.
fn valley_opening() -> (Dense, Vec<u32>, Vec<u32>) {
    let high = MESO + 3 * COHORT;
    let resident = (1..=(MICRO - K) as u32)
        .chain(high..high + K as u32)
        .collect::<Vec<_>>();
    let remote = (MESO..MESO + MAX as u32).collect::<Vec<_>>();
    let mut ages = dense(MAX);
    for (i, b) in ages.base[..MICRO].iter_mut().enumerate() {
        *b = u8::from(i % 3 == 0);
    }
    for (i, b) in ages.ext[..MAX].iter_mut().enumerate() {
        *b = u8::from(i % 2 == 0);
    }
    add_wide(&mut ages, MICRO - 1, 257);
    add_wide(&mut ages, BASE, 256);
    add_wide(&mut ages, BASE + MAX - 1, 511);
    (ages, resident, remote)
}

fn valley_step(edge: usize, resident: &[u32], remote: &[u32]) -> (Vec<Swap>, Vec<u32>, Vec<u32>) {
    let mut next = remote.to_vec();
    let mut after = resident.to_vec();
    let mut ops = Vec::new();
    for i in 0..K {
        let slot = MICRO - K + i;
        let rank = (edge * 1031 + i * 7393) % MAX;
        ops.push(Swap {
            incoming: remote[rank],
            outgoing: resident[slot],
            slot: slot as u32 + 1,
        });
        std::mem::swap(&mut next[rank], &mut after[slot]);
    }
    next.sort_unstable();
    (ops, after, next)
}

#[cfg(not(test))]
pub(crate) fn valley_trace() -> Trace {
    let (d, resident, remote) = valley_opening();
    let (ops, after, next) = valley_step(0, &resident, &remote);
    Trace {
        d,
        a: valley_rows(&remote, &resident),
        b: valley_rows(&next, &after),
        ma: vec![],
        mb: vec![],
        ops,
    }
}

pub(crate) fn replay() -> Vec<u8> {
    const EPOCH: u64 = 107;
    let (mut ages, mut resident, mut remote) = valley_opening();
    let opening = ages.clone();
    let mut save = crate::snapshot::Frozen::empty();
    let mut cut = Cut::start(&mut ages, MAX, EPOCH, &mut save).unwrap();
    let mut stage = [Overflow::default(); WIDE];
    let mut history = Vec::new();
    // Local pressure controls only. Other systems keep their own grants.
    assert_eq!(
        assess(Change::Held, 0, 16, None, Capture::Idle),
        Ok(Route::Held)
    );
    assert_eq!(
        assess(Change::Incompatible, 0, 16, None, Capture::Shared),
        Ok(Route::Drain)
    );
    let mut output = Vec::new();
    let mut owners = vec![false; 1_000_000];
    for edge in 0..EDGES {
        let (ops, after, next) = valley_step(edge, &resident, &remote);
        let old = valley_rows(&remote, &resident);
        let new = valley_rows(&next, &after);
        audit(&resident, &remote, book(&old), cut.live()).unwrap();
        verify_slots(&resident, &after, &ops, true).unwrap();
        let plan = bind(book(&old), book(&new), &ops, cut.live()).unwrap();
        if edge == 0 {
            let mut low = ops.clone();
            low[0].outgoing = low[0].slot;
            assert!(bind(book(&old), book(&new), &low, cut.live()).is_err());
        }
        let mut wire = [0; LOG];
        assert_eq!(plan.encode(&mut wire).unwrap(), LOG);
        let available = Capture::Dedicated {
            depth: cut.validate(EPOCH).unwrap(),
            other: 8,
        };
        let used = cut.live().used;
        assert_eq!(
            assess(Change::Paired(&plan), used, 7168, None, available),
            Ok(Route::Inverse {
                record: LOG,
                writes: plan.writes(used).unwrap()
            })
        );
        let expected = scalar(cut.live(), MAX, plan.pairs());
        cut.advance(&plan, EPOCH, edge as u64 + 1, &mut stage, None)
            .unwrap();
        let live = cut.live();
        assert!(live == &expected);
        audit(&after, &next, book(&new), live).unwrap();
        verify_owners(&opening, live, &after, &next, &mut owners);
        output.extend_from_slice(&wire);
        output.extend_from_slice(&live.base);
        output.extend_from_slice(&live.ext);
        for e in &live.wide {
            output.extend_from_slice(&e.hi.to_le_bytes());
            output.extend_from_slice(&e.row);
            output.push(e.flags);
        }
        history.push(Plan::decode(&wire, &plan).unwrap());
        resident = after;
        remote = next;
    }
    let mut window = [0; WINDOW];
    let mut image = vec![0; BASE + EXT];
    Stream::default().emit(&cut, EPOCH, &mut image).unwrap();
    assert!(image[..BASE] == opening.base && image[BASE..] == opening.ext);
    assert!(cut.overflow() == (&opening.wide, opening.used));
    for i in 0..STRIPES {
        let mut out = [0; STRIPE];
        cut.stripe(EPOCH, i, &mut window, &mut out).unwrap();
        assert_eq!(out, image[i * STRIPE..(i + 1) * STRIPE]);
    }
    for (i, p) in history.iter().enumerate().rev() {
        cut.retreat(p, EPOCH, i as u64 + 1, &mut stage).unwrap();
    }
    assert!(cut.live() == &opening);
    output
}
