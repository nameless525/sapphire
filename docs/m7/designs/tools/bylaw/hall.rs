//! M7 street hearing. The owner supplies a complete, authorized docket.
//! This finite calculation neither verifies a witness nor enacts an ordinance.
#![forbid(unsafe_code)]

const PROFILE_COUNT: usize = 64;
const ROW_LIMIT: usize = 12;

// Bit x of UP[p] says that x supplies every safeguard of trial p.
const UP: [u64; PROFILE_COUNT] = {
    let mut words = [0; PROFILE_COUNT];
    let mut p = 0;
    while p < PROFILE_COUNT {
        let mut x = 0;
        while x < PROFILE_COUNT {
            if x & p == p {
                words[p] |= 1u64 << x;
            }
            x += 1;
        }
        p += 1;
    }
    words
};

#[derive(Default)]
struct Thresholds {
    single: [[u64; 2]; 3],
    pair: [[u64; 3]; 3],
    all: [u64; 4],
}
const _: () = assert!(std::mem::size_of::<Thresholds>() == 19 * 8);

// t[i] holds profiles with at least i + 1 distinct witnesses in this union.
// Descending updates ensure this witness contributes at most once.
#[inline(always)]
fn add<const N: usize>(t: &mut [u64; N], profiles: u64) {
    for i in (1..N).rev() {
        t[i] |= t[i - 1] & profiles;
    }
    t[0] |= profiles;
}

impl Thresholds {
    #[inline(always)]
    fn witness(&mut self, [a, b, c]: [u64; 3]) {
        add(&mut self.single[0], a);
        add(&mut self.single[1], b);
        add(&mut self.single[2], c);
        add(&mut self.pair[0], a | b);
        add(&mut self.pair[1], a | c);
        add(&mut self.pair[2], b | c);
        add(&mut self.all, a | b | c);
    }

    fn proposals(&self, barred: u64) -> (u64, u64) {
        // Hall's condition for every nonempty set S of frontages.
        // Requiring |S|+1 instead of |S| survives any one witness loss.
        let mut seasonal = self.all[2] & !barred;
        let mut standing = self.all[3] & !barred;
        for i in 0..3 {
            seasonal &= self.single[i][0] & self.pair[i][1];
            standing &= self.single[i][1] & self.pair[i][2];
        }
        (seasonal, standing)
    }
}

#[inline(always)]
fn valid(prev: (u32, u8, u8), row: (u32, u8, u8)) -> bool {
    row.0 != 0 && row.1 < 3 && row.2 < 64 && row >= prev
}

/// Takes at most twelve rows in total. Favorable rows are nondecreasing
/// (positive witness ID, frontage 0..=2, safeguards 0..=63). Adverse rows
/// are safeguards 0..=63 in any order. Equal tuples may describe separate
/// cases and have identical effect. The owner checks case identities first.
///
/// Returns (seasonal, standing), each with bit x for safeguard profile x.
/// Invalid input fails the entire calculation, even on a fully barred street.
pub fn compile(positive: &[(u32, u8, u8)], adverse: &[u8]) -> Option<(u64, u64)> {
    if positive.len() > ROW_LIMIT || adverse.len() > ROW_LIMIT - positive.len() {
        return None;
    }
    let mut barred = 0;
    for &h in adverse {
        if h >= 64 {
            return None;
        }
        // x is a subset of h iff (63-x) contains (63-h).
        barred |= UP[usize::from(63 - h)].reverse_bits();
    }

    if barred == u64::MAX || positive.len() < 3 {
        let mut prev = (0, 0, 0);
        for &row in positive {
            if !valid(prev, row) {
                return None;
            }
            prev = row;
        }
        return Some((0, 0));
    }

    // Coverage can fail for the entire street. With one common protection
    // profile, the full graph and the empty graph are the only possibilities.
    let first = positive[0].2;
    let mut same = true;
    let mut prev = (0, 0, 0);
    let mut bit = 1u64;
    let mut neighbors = 0u64;
    for &row @ (id, g, p) in positive {
        if !valid(prev, row) {
            return None;
        }
        bit <<= u32::from(id != prev.0); // at most twelve distinct witnesses
        neighbors |= bit << (16 * g);
        prev = row;
        same &= p == first;
    }
    let a = neighbors as u16;
    let b = (neighbors >> 16) as u16;
    let c = (neighbors >> 32) as u16;
    if a == 0 || b == 0 || c == 0 || bit < 8 {
        return Some((0, 0));
    }
    if same {
        let pairs = (a | b)
            .count_ones()
            .min((a | c).count_ones())
            .min((b | c).count_ones());
        let singles = a.count_ones().min(b.count_ones()).min(c.count_ones());
        let word = UP[usize::from(first)] & !barred;
        return Some((
            if pairs >= 2 { word } else { 0 },
            if singles >= 2 && pairs >= 3 && bit >= 16 {
                word
            } else {
                0
            },
        ));
    }

    let mut t = Thresholds::default();
    let mut prior = positive[0].0;
    let mut frontages = [0u64; 3];
    for &(id, g, p) in positive {
        if prior != id {
            t.witness(frontages);
            frontages = [0; 3];
        }
        frontages[usize::from(g)] |= UP[usize::from(p)];
        prior = id;
    }
    t.witness(frontages);
    Some(t.proposals(barred))
}

#[cfg(test)]
mod tests {
    use super::compile;
    type Row = (u32, u8, u8);

    // Direct assignment, without Hall inequalities, lookup masks or sorting.
    fn exists(rows: &[Row], x: u8, absent: u32) -> bool {
        let usable = |&(w, g, p): &Row, frontage| w != absent && g == frontage && p & x == p;
        for ra in rows.iter().filter(|r| usable(r, 0)) {
            for rb in rows.iter().filter(|r| usable(r, 1)) {
                if ra.0 != rb.0
                    && rows
                        .iter()
                        .any(|rc| usable(rc, 2) && rc.0 != ra.0 && rc.0 != rb.0)
                {
                    return true;
                }
            }
        }
        false
    }

    fn oracle(rows: &[Row], adverse: &[u8]) -> (u64, u64) {
        let mut seasonal = 0;
        let mut standing = 0;
        for x in 0..64 {
            if adverse.iter().any(|&h| x & h == x) || !exists(rows, x, 0) {
                continue;
            }
            seasonal |= 1u64 << x;
            if rows.iter().all(|r| exists(rows, x, r.0)) {
                standing |= 1u64 << x;
            }
        }
        (seasonal, standing)
    }

    fn check(positive: &[Row], adverse: &[u8]) -> (u64, u64) {
        let (seasonal, standing) = compile(positive, adverse).unwrap();
        assert_eq!(
            (seasonal, standing),
            oracle(positive, adverse),
            "rows {positive:?}, adverse {adverse:?}"
        );
        assert_eq!(standing & !seasonal, 0);
        for word in [seasonal, standing] {
            for x in 0..64 {
                if word & (1u64 << x) != 0 {
                    for i in 0..6 {
                        assert_ne!(word & (1u64 << (x | (1 << i))), 0);
                    }
                }
            }
        }
        (seasonal, standing)
    }

    const TIGHT: [Row; 6] = [
        (1, 0, 0),
        (1, 1, 0),
        (2, 0, 0),
        (2, 1, 0),
        (3, 2, 0),
        (4, 2, 0),
    ];
    const SURPLUS: [Row; 6] = [
        (1, 0, 0),
        (1, 2, 0),
        (2, 0, 0),
        (2, 1, 0),
        (3, 1, 0),
        (4, 2, 0),
    ];

    #[test]
    fn equal_marginals_distinct_laws() {
        assert_eq!(check(&TIGHT, &[]), (u64::MAX, 0));
        assert_eq!(check(&SURPLUS, &[]), (u64::MAX, u64::MAX));
        for lost in 1..=4 {
            let left: Vec<_> = SURPLUS.into_iter().filter(|r| r.0 != lost).collect();
            assert_eq!(check(&left, &[]), (u64::MAX, 0));
            let left: Vec<_> = TIGHT.into_iter().filter(|r| r.0 != lost).collect();
            assert_eq!(check(&left, &[]).0 != 0, lost > 2);
        }
    }

    #[test]
    fn malformed_terms_refuse_whole_batch() {
        for malformed in [(0, 0, 0), (1, 3, 0), (1, 255, 0), (1, 1, 64), (1, 1, 255)] {
            assert_eq!(compile(&[malformed], &[63]), None);
            let mut batch = SURPLUS.to_vec();
            batch.push(malformed);
            batch.sort_unstable();
            assert_eq!(compile(&batch, &[]), None);
        }
        for smaller in [(1, 2, 63), (2, 0, 63), (2, 1, 6)] {
            assert_eq!(compile(&[(2, 1, 7), smaller], &[]), None);
            assert_eq!(
                compile(&[(1, 0, 0), (2, 1, 7), smaller, (3, 2, 0)], &[]),
                None
            );
        }
        for bad in [64, 127, 128, 255] {
            assert_eq!(compile(&SURPLUS, &[63, bad]), None);
        }
        assert_eq!(compile(&[(1, 0, 0); 13], &[]), None);
        assert_eq!(compile(&[], &[0; 13]), None);
        assert_eq!(compile(&SURPLUS, &[0; 7]), None);
    }

    #[test]
    fn empty_extremes_orders_and_repeated_rows() {
        assert_eq!(check(&[], &[]), (0, 0));
        assert_eq!(check(&[], &[0; 12]), (0, 0));
        assert_eq!(check(&[(1, 1, 0); 12], &[]), (0, 0));
        assert_eq!(check(&[(1, 0, 0), (1, 1, 0), (1, 2, 0)], &[]), (0, 0));
        let mut repeated = SURPLUS.repeat(2);
        repeated.sort_unstable();
        assert_eq!(check(&repeated, &[]), (u64::MAX, u64::MAX));
        let wide =
            SURPLUS.map(|(w, g, _)| ([1, 65_537, 1 << 31, u32::MAX][(w - 1) as usize], g, 63));
        assert_eq!(check(&wide, &[62, 0, 1, 0, 36, 1]), (1 << 63, 1 << 63));
        assert_eq!(check(&wide, &[63]), (0, 0));
        assert_eq!(check(&SURPLUS, &[0]), (!1, !1));
        assert_eq!(check(&SURPLUS, &[32, 13]), check(&SURPLUS, &[13, 32]));
    }

    #[test]
    fn every_three_by_four_graph() {
        let mut histogram = [0u32; 3];
        let mut groups = std::collections::BTreeMap::new();
        for graph in 0..4096u16 {
            let mut rows = Vec::new();
            for edge in 0..12 {
                if graph & (1 << edge) != 0 {
                    rows.push((edge / 3 + 1, (edge % 3) as u8, 0));
                }
            }
            let (seasonal, standing) = check(&rows, &[]);
            let tier = usize::from(seasonal != 0) + usize::from(standing != 0);
            histogram[tier] += 1;
            let varied: Vec<_> = rows
                .iter()
                .enumerate()
                .map(|(i, &(w, g, _))| (w, g, 1u8 << (i % 6)))
                .collect();
            check(&varied, &[]);
            let mut degrees = [0u8; 7];
            for (w, g, _) in rows {
                degrees[usize::from(g)] += 1;
                degrees[2 + w as usize] += 1;
            }
            groups.entry(degrees).or_insert([0u32; 3])[tier] += 1;
        }
        assert_eq!(histogram, [971, 2116, 1009]);
        assert_eq!(groups.len(), 1856);
        // Count unordered pairs with the same seven named degrees.
        let pairs = groups
            .values()
            .map(|&[a, b, c]| {
                let n = a + b + c;
                [n * (n - 1) / 2, a * b, a * c, b * c]
            })
            .fold([0u32; 4], |sum, row| {
                std::array::from_fn(|i| sum[i] + row[i])
            });
        assert_eq!(pairs, [6864, 216, 0, 360]);
    }

    #[test]
    fn every_pair_of_positive_and_adverse_profiles() {
        for p in 0..64 {
            let rows = SURPLUS.map(|(w, g, _)| (w, g, p));
            for h in 0..64 {
                check(&rows, &[h]);
            }
        }
    }

    #[test]
    fn mixed_dockets() {
        let mut state = 27u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 8
        };
        for _ in 0..4096 {
            let mut rows = Vec::new();
            let mut adverse = Vec::new();
            let n = next() % 13;
            let witnesses = 1 + next() % 12;
            for _ in 0..n {
                if next() % 7 == 0 {
                    adverse.push((next() % 64) as u8);
                } else {
                    rows.push((
                        1 + next() % witnesses,
                        (next() % 3) as u8,
                        ((next() & next()) % 64) as u8,
                    ));
                }
            }
            rows.sort_unstable();
            check(&rows, &adverse);
        }
    }
}
