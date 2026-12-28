//! Independent exhaustive, direct interval and malformed-input controls.
use super::*;
use solver::{Deadlines, Method, Window};

fn choice(resident: u32, first: u32, last: u32) -> Choice {
    Choice {
        resident,
        first,
        last,
    }
}

// Tiny oracle. Scan original lists for each window, without sorting,
// incremental starts, a tree or the maximum-weight packing recurrence.
fn windows(cap: &[u32], choices: &[Choice]) -> Vec<Window> {
    let mut rows = Vec::new();
    for last in 0..cap.len() {
        for first in 0..=last {
            let mut mask = 0_u64;
            for c in choices {
                if c.first as usize >= first && c.last as usize <= last {
                    mask |= 1 << c.resident;
                }
            }
            rows.push(Window {
                first: first as u32,
                last: last as u32,
                demand: mask.count_ones(),
                seats: cap[first..=last].iter().map(|&n| u64::from(n)).sum(),
            });
        }
    }
    rows
}

fn span(w: Window) -> std::ops::RangeInclusive<usize> {
    w.first as usize..=w.last as usize
}

fn in_window(v: &[u32], w: Window) -> i64 {
    v[span(w)].iter().map(|&x| i64::from(x)).sum()
}

// Fill every violated constraint individually in (end, start) order.
// A positive edit simulates newly available public seats, a negative
// one charges a fixed ticket, including at a bell with no public seats.
fn repair(n: usize, rows: &[Window], j: usize, edit: i64) -> (Vec<u32>, Vec<Window>) {
    let mut extra = vec![0; n];
    let mut cause = vec![None; n];
    for &w in rows {
        let mut short = w.deficit() - in_window(&extra, w);
        if span(w).contains(&j) {
            short -= edit;
        }
        if short > 0 {
            extra[w.last as usize] += short as u32;
            cause[w.last as usize] = Some(w);
        }
    }
    let mut k = n;
    let mut chain = Vec::new();
    while k > 0 {
        k -= 1;
        if let Some(w) = cause[k] {
            chain.push(w);
            k = w.first as usize;
        }
    }
    chain.reverse();
    (extra, chain)
}

fn verify(cap: &[u32], residents: u32, choices: &[Choice], exhaustive: bool) {
    let n = cap.len();
    let automatic = sensitivity(cap, residents, choices).unwrap();
    for method in [Method::Histogram, Method::Tree] {
        assert_eq!(
            solver::sensitivity_with(cap, residents, choices, Some(method)).unwrap(),
            automatic
        );
    }
    let (report, effects) = automatic;
    let rows = windows(cap, choices);
    let mut peak = rows[0];
    for &w in &rows {
        if w.deficit() > peak.deficit() {
            peak = w;
        }
    }
    assert_eq!(report.peak, peak);
    let (extra, chain) = repair(n, &rows, n, 0);
    assert_eq!(report.added, extra);
    assert_eq!(report.packing, chain);
    assert_eq!(report.minimum, extra.iter().sum());
    assert!(chain.windows(2).all(|pair| pair[0].last < pair[1].first));
    assert!(chain.iter().all(|w| w.deficit() > 0));
    assert_eq!(
        i64::from(report.minimum),
        chain.iter().map(Window::deficit).sum()
    );

    let mut safe = vec![true; n];
    for &w in &rows {
        let slack = in_window(&extra, w) - w.deficit();
        assert!(slack >= 0);
        if slack == 0 {
            safe[span(w)].fill(false);
        }
    }
    assert!(report.safe_bells().eq(safe.iter().copied()));
    for w in &rows {
        assert_eq!(
            report.ticket(w.first, w.last).unwrap(),
            span(*w).find(|&b| safe[b]).map(|b| b as u32)
        );
    }
    if exhaustive {
        all_repairs(&rows, &report, &effects);
    } else {
        for (j, e) in effects.iter().enumerate() {
            for k in [-1_i64, 1, 2, i64::from(residents) + 1] {
                let (alt, _) = repair(n, &rows, j, k);
                let expected = if k < 0 {
                    e.with_ticket
                } else {
                    report.minimum - e.useful.min(k as u32)
                };
                assert_eq!(expected, alt.iter().sum());
            }
        }
    }
}

// Two residents on three bells. No minimal plan needs more than three
// seats at a date, even with one new ticket. Enumerate all 4^3 repairs.
// Coupons at date j pay for up to k seats at j in any feasible repair.
fn all_repairs(rows: &[Window], report: &Report, effects: &[Effect]) {
    let mut least = u32::MAX;
    let mut ticket = [u32::MAX; 3];
    let mut coupon = [[u32::MAX; 3]; 3];
    'plans: for i in 0..64_u32 {
        let x = [i & 3, (i >> 2) & 3, i >> 4];
        let mut safe = [true; 3];
        for &w in rows {
            match in_window(&x, w).cmp(&w.deficit()) {
                std::cmp::Ordering::Less => continue 'plans,
                std::cmp::Ordering::Equal => safe[span(w)].fill(false),
                _ => (),
            }
        }
        let cost = x.iter().sum::<u32>();
        least = least.min(cost);
        for j in 0..3 {
            if safe[j] {
                ticket[j] = ticket[j].min(cost);
            }
            for k in 1..=3 {
                coupon[j][k - 1] = coupon[j][k - 1].min(cost - x[j].min(k as u32));
            }
        }
    }
    assert_eq!(report.minimum, least);
    for (j, e) in effects.iter().enumerate() {
        assert_eq!(e.with_ticket, ticket[j]);
        for k in 1..=3 {
            assert_eq!(least - e.useful.min(k as u32), coupon[j][k - 1]);
        }
    }
}

#[cfg_attr(test, test)]
fn all_menus() {
    // Every ordered pair of subsets of all six nonempty windows.
    for mask in 0..4096_u32 {
        let mut choices = Vec::new();
        let mut bit = 1;
        for r in 0..2 {
            for first in 0..3 {
                for last in first..3 {
                    if mask & bit != 0 {
                        choices.push(choice(r, first, last));
                    }
                    bit *= 2;
                }
            }
        }
        for c in 0..27 {
            verify(&[c % 3, c / 3 % 3, c / 9], 2, &choices, true);
        }
    }
}

// Assignment oracle may see the future. It tries every legal seat.
fn assign(profile: &[Choice], cap: &mut [u32]) -> bool {
    let Some((c, tail)) = profile.split_first() else {
        return true;
    };
    for b in c.first as usize..=c.last as usize {
        if cap[b] > 0 {
            cap[b] -= 1;
            let ok = assign(tail, cap);
            cap[b] += 1;
            if ok {
                return true;
            }
        }
    }
    false
}

// EDF gets only this bell's arrivals. It never edits an earlier grant.
fn online(profile: &[Choice], cap: &[u32]) -> bool {
    use std::cmp::Reverse;
    let mut pending = std::collections::BinaryHeap::new();
    for (b, &seats) in cap.iter().enumerate() {
        for c in profile.iter().filter(|c| c.first as usize == b) {
            pending.push(Reverse((c.last, c.resident)));
        }
        for _ in 0..seats {
            if pending.pop().is_none() {
                break;
            }
        }
        if pending
            .peek()
            .is_some_and(|Reverse((deadline, _))| *deadline as usize <= b)
        {
            return false;
        }
    }
    pending.is_empty()
}

#[cfg_attr(test, test)]
fn arrivals() {
    let dates = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];
    for mut i in 0..343 {
        let mut profile = Vec::new();
        for r in 0..3 {
            if let Some(&(a, b)) = dates.get(i % 7) {
                profile.push(choice(r, a, b));
            }
            i /= 7;
        }
        for c in 0..64 {
            let cap = [c & 3, (c >> 2) & 3, c >> 4];
            let mut available = cap;
            let possible = assign(&profile, &mut available);
            assert_eq!(online(&profile, &cap), possible);
            assert_eq!(analyze(&cap, 3, &profile).unwrap().minimum == 0, possible);
        }
    }
}

#[cfg_attr(test, test)]
fn seeded() {
    let mut x = 0x073a_b16e_f835_c459_u64;
    let mut draw = |limit: u32| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 32) as u32 % limit
    };
    for i in 0..2048 {
        let n = draw(23) + 1;
        let residents = draw(32) + 1;
        let cap = (0..n).map(|_| draw(1 + i % 5)).collect::<Vec<_>>();
        let mut choices = Vec::new();
        for _ in 0..draw(6 * residents + 1) {
            let (a, b) = (draw(n), draw(n));
            let c = choice(draw(residents), a.min(b), a.max(b));
            choices.push(c);
            if draw(4) == 0 {
                choices.push(c);
            }
        }
        verify(&cap, residents, &choices, false);
        let expected = analyze(&cap, residents, &choices).unwrap();
        choices.reverse();
        assert_eq!(analyze(&cap, residents, &choices).unwrap(), expected);
        assert_eq!(
            solver::analyze_with(&cap, residents, &choices, Some(Method::Tree)).unwrap(),
            expected
        );
    }
}

#[cfg_attr(test, test)]
fn distinctions() {
    // Different hostile choices in each of three disjoint intervals.
    let c = [choice(0, 0, 0), choice(0, 1, 1), choice(0, 2, 2)];
    let r = analyze(&[0; 3], 1, &c).unwrap();
    assert_eq!(r.peak.deficit(), 1);
    assert_eq!(r.minimum, 3);
    assert_eq!(r.packing.len(), 3);

    // Last increment is one. Its backpointer pays for both increments.
    let c = [choice(0, 0, 0), choice(1, 0, 1)];
    let r = analyze(&[0, 0], 2, &c).unwrap();
    assert_eq!(r.added, [1, 1]);
    assert_eq!(r.packing, [r.peak]);
    assert_eq!(r.peak.deficit(), 2);

    // Repositioning the single extra seat allows a ticket at zero.
    let c = [choice(0, 0, 1), choice(0, 1, 2)];
    let (r, e) = sensitivity(&[1, 0, 0], 1, &c).unwrap();
    assert_eq!(r.added, [0, 0, 1]);
    assert_eq!(r.ticket(0, 2).unwrap(), None);
    assert_eq!(
        e[0],
        Effect {
            useful: 0,
            with_ticket: 1
        }
    );
    assert_eq!(
        e[1],
        Effect {
            useful: 1,
            with_ticket: 2
        }
    );
    assert_eq!(e[2], e[1]);

    // Either seat is disposable in isolation. Issuing both would fail.
    let c = [choice(0, 0, 1)];
    let r = analyze(&[1, 1], 1, &c).unwrap();
    assert_eq!(r.ticket(0, 1).unwrap(), Some(0));
    assert_eq!(r.ticket(1, 1).unwrap(), Some(1));
    assert_eq!(analyze(&[0, 0], 1, &c).unwrap().minimum, 1);

    // A tight tie with the carry matters even without a positive repair.
    let c = [choice(0, 0, 1), choice(1, 0, 1)];
    let (r, e) = sensitivity(&[1, 1], 2, &c).unwrap();
    assert!(r.packing.is_empty());
    assert_eq!(r.ticket(0, 1).unwrap(), None);
    assert_eq!(
        e,
        [Effect {
            useful: 0,
            with_ticket: 1
        }; 2]
    );

    let r = analyze(&[u32::MAX; 5], 0, &[]).unwrap();
    assert_eq!(r.peak.first, 0);
    assert_eq!(r.peak.last, 0);
    assert_eq!(r.peak.deficit(), -i64::from(u32::MAX));
    assert!(r.safe_bells().all(|s| s));
}

#[cfg_attr(test, test)]
fn sparse() {
    let ids = [1023, 2047, 1024, 0, MAX_RESIDENTS as u32 - 1];
    let mut dense = vec![
        choice(4, 1, 3),
        choice(1, 2, 2),
        choice(3, 0, 4),
        choice(0, 1, 3),
        choice(1, 1, 2),
        choice(2, 3, 3),
        choice(0, 1, 3),
        choice(4, 0, 1),
    ];
    let cap = [0, 1, 1, 0, 1];
    verify(&cap, 5, &dense, false);
    let expected = sensitivity(&cap, 5, &dense).unwrap();
    for c in &mut dense {
        c.resident = ids[c.resident as usize];
    }
    let n = MAX_RESIDENTS as u32;
    assert_eq!(sensitivity(&cap, n, &dense).unwrap(), expected);
    let counters = |choices: &[Choice]| {
        let due = Deadlines::new::<false>(5, n, choices).unwrap();
        due.select(None).unwrap().1.len()
    };
    assert_eq!(counters(&dense), 5);
    assert_eq!(counters(&[]), 0);
}

#[cfg_attr(test, test)]
fn dispatch() {
    use Method::{Histogram, Tree};
    // 128 bells give 8,256 cells at 42 per tree descent. The cutoff
    // needs 69 strict advances after accounting for the openings.
    let cap = (0..128).map(|i| u32::from(i % 11 == 0)).collect::<Vec<_>>();
    let mut c = (0..69).map(|i| choice(0, i, 127)).collect::<Vec<_>>();
    let pick = |choices: &[Choice]| {
        let due = Deadlines::new::<false>(128, 1, choices).unwrap();
        let (method, scratch) = due.select(None).unwrap();
        assert!(scratch.iter().all(|&x| x == 0));
        method
    };
    assert_eq!(pick(&c[..68]), Tree);
    assert_eq!(pick(&c), Histogram);
    let back = Deadlines::new::<true>(128, 1, &c).unwrap();
    assert_eq!(back.select(None).unwrap().0, Tree);
    let expected = sensitivity(&cap, 1, &c).unwrap();
    for method in [Tree, Histogram] {
        assert_eq!(
            solver::sensitivity_with(&cap, 1, &c, Some(method)).unwrap(),
            expected
        );
        assert!(solver::analyze_with(&cap, 0, &c, Some(method)).is_err());
        assert!(solver::analyze_with(&[], 1, &[], Some(method)).is_err());
    }
    c.reverse();
    c.extend([choice(0, 0, 127); 1024]);
    assert_eq!(pick(&c), Tree);
    assert_eq!(sensitivity(&cap, 1, &c).unwrap(), expected);

    // Largest triangular scan below 2^26 cells. The bounded selector
    // must still take the tree on a long, empty calendar.
    let edge = Deadlines::new::<false>(11584, 0, &[]).unwrap();
    assert_eq!(edge.select(Some(Histogram)).unwrap().0, Histogram);
    let over = Deadlines::new::<false>(11585, 0, &[]).unwrap();
    assert_eq!(over.select(None).unwrap().0, Tree);
    assert!(over.select(Some(Histogram)).is_err());
    assert!(solver::analyze_with(&vec![0; 11585], 0, &[], Some(Histogram)).is_err());

    // Uneven horizons exercise padded tree boundaries and both orientations.
    for n in [63, 64, 65, 127, 129, 255, 257, 511, 513, 1025] {
        let cap = (0..n).map(|i| (i * 53) % 5).collect::<Vec<_>>();
        let requests = (0..n * 4)
            .map(|i| {
                let a = (i * 29 + 7) % n;
                let b = (i * 43 + 13) % n;
                choice(i % 97, a.min(b), a.max(b))
            })
            .collect::<Vec<_>>();
        let expected = sensitivity(&cap, 97, &requests).unwrap();
        for method in [Histogram, Tree] {
            assert_eq!(
                solver::sensitivity_with(&cap, 97, &requests, Some(method)).unwrap(),
                expected
            );
        }
    }
}

#[cfg_attr(test, test)]
fn protocol() {
    let sample = "m7-bells 1 2\r\n3 1 2\n1 0 0\n0 0 1\n0 1 2\n01 0 0\n4294967295";
    for detailed in [false, true] {
        let rows = batch(sample, detailed).unwrap();
        let mut out = Vec::new();
        for row in rows {
            row.write(&mut out).unwrap();
        }
        let first = "1 1 2 1 0 1 0 0 1 1 1 2 1 000";
        let second = "-4294967295 0 0 0 4294967295 0 0 0 1";
        let expected = if detailed {
            format!("{first} 0 1 1 2 1 2\n{second} 0 0\n")
        } else {
            format!("{first}\n{second}\n")
        };
        assert_eq!(out, expected.as_bytes());
    }
    let read_sample = |limit| read(io::BufReader::with_capacity(3, sample.as_bytes()), limit);
    assert_eq!(read_sample(sample.len()).unwrap(), sample.as_bytes());
    assert!(read_sample(sample.len() - 1).is_err());
    for bad in [
        "",
        "m7-bells 1",
        "m7-bells 2 1",
        "m7-bells 1 1 0",
        "m7-bells 1 0",
        "m7-bells 1 65537",
        "m7-bells 1 +1\n1 0 0\n1",
        "m7-bells 1 1\n1 0 0\n１",
        "m7-bells 1 1\n1 0 0\n1\n\n",
        "m7-bells 1 2\n1 0 0\n1\n1 0 0\n-1",
        "m7-bells 1 2\n1 1048576 0\n0\n1 1 0\n0",
        "m7-bells 1 2\n1 0 0\n0\n262144 0 0\n0",
    ] {
        assert!(batch(bad, false).is_err(), "{bad:?}");
    }
    for bad in [
        "",
        "0 0 0",
        "1 0 0 0\n1",
        "1 0 0\n4294967296",
        "1 0 0\n-0",
        "1 0 0\n+0",
        "1 0 0\n1.0",
        "1 0 0\n2 1",
        "2 0 0\n1",
        "1 1 1\n1",
        "1 0 0\n1\n0 0 0",
        "1 0 1\n1\n0 0 0",
        "1 1 1\n0\n1 0 0",
        "1 1 1\n1\n0 0 1",
        "2 1 1\n1 1\n0 1 0",
        "1 1 1\n1\n0 0 0 0",
        "1 1 1\n1\n0 0",
        "262145 0 0",
        "1 1048577 0",
        "1 1 2097153",
        "1 1 4294967295",
    ] {
        assert!(
            batch(&format!("m7-bells 1 1\n{bad}"), true).is_err(),
            "{bad:?}"
        );
    }
    assert!(analyze(&[], 0, &[]).is_err());
    assert!(analyze(&[0], u32::MAX, &[]).is_err());
    assert!(sensitivity(&[1], 1, &[choice(0, 0, u32::MAX)]).is_err());
    let r = analyze(&[1], 0, &[]).unwrap();
    assert!(r.ticket(1, 0).is_err());
    assert!(r.ticket(0, 1).is_err());
}

// Keep the two allocation-limit cases out of the small no-argument check.
#[cfg(test)]
#[test]
fn longest_calendar() {
    let n = MAX_BELLS;
    let choices = (0..n as u32)
        .rev()
        .map(|i| choice(0, i, i))
        .collect::<Vec<_>>();
    let (r, e) = sensitivity(&vec![0; n], 1, &choices).unwrap();
    assert_eq!(r.peak.deficit(), 1);
    assert_eq!(r.minimum as usize, n);
    assert_eq!(r.packing.len(), n);
    assert!(e
        .iter()
        .all(|x| x.useful == 1 && x.with_ticket == n as u32 + 1));
    let r = analyze(&vec![u32::MAX; n], 1, &choices).unwrap();
    assert_eq!(r.peak.deficit(), 1 - i64::from(u32::MAX));
    assert_eq!(r.ticket(0, n as u32 - 1).unwrap(), Some(0));
    assert!(analyze(&vec![0; n + 1], 0, &[]).is_err());
}

#[cfg(test)]
#[test]
fn most_choices() {
    let r = MAX_RESIDENTS as u32;
    let mut choices = Vec::with_capacity(MAX_OPTIONS + 1);
    for i in 0..r {
        choices.extend([choice(i, 0, 0); 2]);
    }
    assert_eq!(choices.len(), MAX_OPTIONS);
    let result = analyze(&[0], r, &choices).unwrap();
    assert_eq!(result.peak.demand, r);
    assert_eq!(result.minimum, r);
    choices.push(choice(0, 0, 0));
    assert!(analyze(&[0], r, &choices).is_err());
}

pub(super) fn check() {
    distinctions();
    sparse();
    dispatch();
    protocol();
    all_menus();
    arrivals();
    seeded();
    println!("bells ok: 110592 menus and calendars, 21952 arrival cases, 2048 seeded cases");
}
