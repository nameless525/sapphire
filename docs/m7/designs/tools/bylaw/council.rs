//! Least permissive maximizer for the disclosed request slate.
//! Input and output mask order is (this season, standing).
//! Vertices 0..63 represent standing access. Bit 6 means this season.
const N: usize = 24;
const NEW: u8 = N as u8;
const SOURCE: u8 = NEW + 1;

// Separate endpoints even for two equal requests. All positives at the
// front, all negatives at the back. The unused middle has no edges.
#[repr(C)]
struct Cut {
    paid: [u8; N * N / 4],
    remaining: [u8; N],
    at: [u8; N],
    parent: [u8; N],
    queue: [u8; N],
}
const _: () = assert!(std::mem::size_of::<Cut>() == 240);

impl Cut {
    // Search the residual network from every still profitable request.
    // All forward implications remain open. To retract an earlier payment,
    // a reverse edge must carry actual flow.
    fn path(&mut self, pos: usize, neg: usize) -> Option<usize> {
        self.parent.fill(NEW);
        let mut tail = 0;
        for i in 0..pos {
            if self.remaining[i] != 0 {
                self.parent[i] = SOURCE;
                self.queue[tail] = i as u8;
                tail += 1;
            }
        }
        let mut head = 0;
        while head < tail {
            let i = self.queue[head] as usize;
            head += 1;
            if i < pos {
                for j in neg..N {
                    if self.parent[j] == NEW && self.at[i] & self.at[j] == self.at[i] {
                        self.parent[j] = i as u8;
                        if self.remaining[j] != 0 {
                            return Some(j);
                        }
                        self.queue[tail] = j as u8;
                        tail += 1;
                    }
                }
            } else {
                for j in 0..pos {
                    if self.parent[j] == NEW && self.paid[(i - neg) * pos + j] != 0 {
                        self.parent[j] = i as u8;
                        self.queue[tail] = j as u8;
                        tail += 1;
                    }
                }
            }
        }
        None
    }

    fn augment(&mut self, sink: usize, pos: usize, neg: usize) -> u16 {
        let mut sent = self.remaining[sink];
        let mut v = self.parent[sink] as usize;
        while self.parent[v] != SOURCE {
            let w = self.parent[v] as usize;
            sent = sent.min(self.paid[(w - neg) * pos + v]);
            v = self.parent[w] as usize;
        }
        sent = sent.min(self.remaining[v]);
        self.remaining[v] -= sent;
        self.remaining[sink] -= sent;
        let mut w = sink;
        loop {
            let v = self.parent[w] as usize;
            self.paid[(w - neg) * pos + v] += sent;
            if self.parent[v] == SOURCE {
                break;
            }
            w = self.parent[v] as usize;
            self.paid[(w - neg) * pos + v] -= sent;
        }
        u16::from(sent)
    }
}

fn closed(word: u64) -> bool {
    for (shift, lower) in [
        (1, 0x5555_5555_5555_5555),
        (2, 0x3333_3333_3333_3333),
        (4, 0x0f0f_0f0f_0f0f_0f0f),
        (8, 0x00ff_00ff_00ff_00ff),
        (16, 0x0000_ffff_0000_ffff),
        (32, 0x0000_0000_ffff_ffff),
    ] {
        if ((word & lower) << shift) & !word != 0 {
            return false;
        }
    }
    true
}

fn supersets(profile: u8) -> u64 {
    let x = profile & 63;
    let mut result = 1u64 << x;
    for bit in [1, 2, 4, 8, 16, 32] {
        if bit & x == 0 {
            result |= result << bit;
        }
    }
    result
}

pub type Payments = [u8; N * N / 4];
pub type Outcome = ((u64, u64), u16);

enum Mode<'a> {
    Direct,
    Unseeded,
    Prepare(&'a mut Payments),
    Check(&'a Payments),
}

/// Each request contributes (exact profile, this season, later seasons).
/// Scores are in -127..=127. An impossible benefit can never pay for a cost.
pub fn recommend(legal: (u64, u64), requests: &[(u8, i8, i8)]) -> Option<Outcome> {
    solve(legal, requests, Mode::Direct)
}

/// Paired control with identical inputs and no initial direct payments.
pub fn unseeded(legal: (u64, u64), requests: &[(u8, i8, i8)]) -> Option<Outcome> {
    solve(legal, requests, Mode::Unseeded)
}

/// Optional worker result. Keep payments private and discard on any error.
pub fn prepare(
    legal: (u64, u64),
    requests: &[(u8, i8, i8)],
    out: &mut Payments,
) -> Option<Outcome> {
    solve(legal, requests, Mode::Prepare(out))
}

/// Independently certify the optimum from current authorized inputs. Identity
/// and revision matching are separate owner checks even on an identical result.
pub fn verify(legal: (u64, u64), requests: &[(u8, i8, i8)], proof: &Payments) -> Option<Outcome> {
    solve(legal, requests, Mode::Check(proof))
}

#[inline(always)]
fn solve(legal: (u64, u64), requests: &[(u8, i8, i8)], mode: Mode<'_>) -> Option<Outcome> {
    let (summer, standing) = legal;
    if requests.len() > N / 2 || standing & !summer != 0 || !closed(summer) || !closed(standing) {
        return None;
    }
    let mut cut = Cut {
        at: [0; N],
        remaining: [0; N],
        paid: [0; N * N / 4],
        parent: [NEW; N],
        queue: [0; N],
    };
    let (mut pos, mut neg, mut score) = (0, N, 0);
    let (mut common, mut any_cost) = (127u8, 0u8);
    for &(x, now, later) in requests {
        if x >= 64 || now == i8::MIN || later == i8::MIN {
            return None;
        }
        for (v, w, envelope) in [(x | 64, now, summer), (x, later, standing)] {
            if w == 0 || envelope >> x & 1 == 0 {
                continue;
            }
            let i = if w > 0 {
                common &= v;
                pos += 1;
                score += w as u16;
                pos - 1
            } else {
                any_cost |= v;
                neg -= 1;
                neg
            };
            cut.at[i] = v;
            cut.remaining[i] = w.unsigned_abs();
        }
    }
    // No cost is forced if every benefit requires a bit absent from every cost.
    if !matches!(mode, Mode::Unseeded) && (pos == 0 || neg == N || common & !any_cost != 0) {
        if let Mode::Check(proof) = mode {
            if *proof != [0; N * N / 4] {
                return None;
            }
        }
        if let Mode::Prepare(out) = mode {
            *out = cut.paid;
        }
        cut.parent[..pos].fill(SOURCE);
    } else if let Mode::Check(proof) = mode {
        let used = pos * (N - neg);
        if proof[used..] != [0u8; N * N / 4][used..] {
            return None;
        }
        cut.paid = *proof;
        for w in neg..N {
            for v in 0..pos {
                let payment = proof[(w - neg) * pos + v];
                if payment != 0 {
                    if cut.at[v] & cut.at[w] != cut.at[v] {
                        return None;
                    }
                    cut.remaining[v] = cut.remaining[v].checked_sub(payment)?;
                    cut.remaining[w] = cut.remaining[w].checked_sub(payment)?;
                    score -= u16::from(payment);
                }
            }
        }
        if cut.path(pos, neg).is_some() {
            return None;
        }
    } else {
        // Exhaust the shortest paths once in row order. The following
        // residual search must still reroute payments when needed.
        let seed = !matches!(mode, Mode::Unseeded);
        let opening = score;
        if seed {
            for w in neg..N {
                for v in 0..pos {
                    if cut.remaining[v] != 0 && cut.at[v] & cut.at[w] == cut.at[v] {
                        let sent = cut.remaining[v].min(cut.remaining[w]);
                        cut.paid[(w - neg) * pos + v] = sent;
                        cut.remaining[v] -= sent;
                        cut.remaining[w] -= sent;
                        score -= u16::from(sent);
                        if cut.remaining[w] == 0 {
                            break;
                        }
                    }
                }
            }
        }
        if seed && score == opening {
            // No pair was comparable. Every positive stays reachable.
            cut.parent[..pos].fill(SOURCE);
        } else if score != 0 || !seed {
            // When the seed used every positive, parent is already empty.
            while let Some(j) = cut.path(pos, neg) {
                score -= cut.augment(j, pos, neg);
            }
        }
        if let Mode::Prepare(out) = mode {
            *out = cut.paid;
        }
    }
    let (mut now, mut later) = (0, 0);
    for i in 0..pos {
        if cut.parent[i] != NEW {
            let x = cut.at[i];
            let up = supersets(x);
            now |= up;
            if x < 64 {
                later |= up;
            }
        }
    }
    Some(((now, later), score))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Literal subset enumeration over all positive generators.
    fn enumerate(legal: (u64, u64), rows: &[(u8, i8, i8)]) -> ((u64, u64), u16) {
        let mut items = Vec::new();
        for &(x, near, far) in rows {
            for (i, w, mask) in [(x, far, legal.1), (x + 64, near, legal.0)] {
                if w > 0 && (mask >> x) & 1 != 0 {
                    let mut closure = 0u128;
                    for j in 0..128u8 {
                        if j & i == i {
                            closure |= 1u128 << j;
                        }
                    }
                    items.push(closure);
                }
            }
        }
        let (mut best, mut value) = (0u128, 0i32);
        for bits in 0..1usize << items.len() {
            let mut open = 0u128;
            for (j, mask) in items.iter().enumerate() {
                if bits >> j & 1 != 0 {
                    open |= mask;
                }
            }
            let mut v = 0;
            for &(x, near, far) in rows {
                if open >> x & 1 != 0 {
                    v += i32::from(far);
                }
                if open >> (x + 64) & 1 != 0 {
                    v += i32::from(near);
                }
            }
            if v == value {
                best &= open;
            } else if v > value {
                value = v;
                best = open;
            }
        }
        (((best >> 64) as u64, best as u64), value as u16)
    }

    #[test]
    fn malformed_domains_and_all_bits() {
        let all = u64::MAX;
        for x in 0..64 {
            assert!(closed(supersets(x)));
            assert_eq!(closed(1 << x), x == 63);
            assert!(recommend((all, all), &[(x, 127, 127)]).is_some());
        }
        assert!(recommend((0, all), &[]).is_none());
        assert!(recommend((2, 0), &[]).is_none());
        assert!(recommend((all, 1), &[]).is_none());
        assert!(recommend((0, 0), &[(0, 0, 0); 13]).is_none());
        for row in [(64, 0, 0), (0, -128, 0), (0, 0, -128)] {
            assert!(recommend((0, 0), &[row]).is_none());
        }
    }

    #[test]
    fn rerouting_and_tie() {
        // Profile 0 initially pays profile 3. Only it can pay profile 1.
        // Profile 2 must take its place. No positive net gain remains.
        let all = (u64::MAX, u64::MAX);
        let requests = [(0, 4, 0), (2, 4, 0), (1, -4, 0), (3, -4, 0)];
        assert_eq!(recommend(all, &requests), Some(((0, 0), 0)));
        assert_eq!(recommend(all, &[(2, -127, 127)]), Some(((0, 0), 0)));
        let tray = (supersets(2), supersets(2));
        assert_eq!(recommend(all, &[(2, -126, 127)]), Some((tray, 1)));
        assert_eq!(recommend(all, &[(0, 127, 127); 12]), Some((all, 3048)));
        assert_eq!(recommend(all, &[(2, -127, 127); 12]), Some(((0, 0), 0)));
    }

    #[test]
    fn certificate_checks_every_byte_and_allows_other_maximum_flows() {
        let all = (u64::MAX, u64::MAX);
        let jobs = [(0, -127, 127); 12];
        let mut proof = [0; 144];
        let result = prepare(all, &jobs, &mut proof);
        assert_eq!(result, Some(((0, 0), 0)));
        for i in 0..144 {
            for bit in 0..8 {
                let mut wrong = proof;
                wrong[i] ^= 1 << bit;
                assert!(verify(all, &jobs, &wrong).is_none());
            }
        }
        proof.reverse();
        proof.rotate_left(12);
        assert_eq!(verify(all, &jobs, &proof), result);
        assert!(verify((0, 0), &jobs, &proof).is_none());
        let mut one = [0; 144];
        one[0] = 5;
        assert_eq!(verify(all, &[(3, 5, 0), (2, -5, 0)], &one), None);
        assert_eq!(verify(all, &[(2, 5, 0), (3, -5, 0)], &one), result);
        one[143] = 1;
        assert_eq!(verify(all, &[(2, 5, 0), (3, -5, 0)], &one), None);
    }

    #[test]
    fn against_subset_search() {
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        for _ in 0..8192 {
            let now = supersets(next() & 3);
            let later = now & supersets(next() & 5);
            let mask = next() & 63;
            let mut rows = [(0, 0, 0); 6];
            for row in &mut rows {
                let x = next() & mask;
                *row = (x, (next() % 7) as i8 - 3, (next() % 7) as i8 - 3);
            }
            let law = (now, later);
            let expected = enumerate(law, &rows);
            assert_eq!(unseeded(law, &rows), Some(expected));
            assert_eq!(recommend(law, &rows), Some(expected));
            let mut proof = [255; 144];
            assert_eq!(prepare(law, &rows, &mut proof), Some(expected));
            assert_eq!(verify(law, &rows, &proof), Some(expected));
            rows.reverse();
            assert_eq!(recommend(law, &rows), Some(expected));
        }
    }
}
