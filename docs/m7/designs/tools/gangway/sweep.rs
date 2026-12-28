//! Independent continuous clearance check. Reconstruct each rider's knots
//! directly from every launch ahead of them, without the phase search.
use crate::motion::{CLEAR, HALF, LENGTH, Q, STEP};
use crate::plan::{Gate, Hold, Launch, Plan, Rider, Tick, N};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Event {
    Start(Launch),
    Stop(Hold),
}

/// Accept requests in time order, with holds winning ties. The player
/// contract closes at the last launch. Unconsumed inputs are outside it.
pub fn run(plan: &Plan<'_>, requests: &[(Tick, Tick)]) -> Result<Vec<Event>, &'static str> {
    drive(plan.start().ok_or("no guaranteed schedule")?, requests)
}

pub fn drive<S: crate::plan::Source>(
    mut gate: Gate<S>,
    requests: &[(Tick, Tick)],
) -> Result<Vec<Event>, &'static str> {
    let mut requests = requests.iter().copied().peekable();
    let mut events =
        Vec::with_capacity(gate.offer().shape().iter().sum::<usize>() + gate.offer().holds);
    while let Some(next) = gate.peek() {
        if let Some((at, d)) = requests.next_if(|&(t, _)| t <= next.start) {
            events.push(Event::Stop(gate.request(at, d)?));
        } else {
            gate.commit(next)?;
            events.push(Event::Start(next));
        }
    }
    Ok(events)
}

/// Replay in a private owner. Refuse omitted, reordered, stale or forged
/// actions. A valid prefix may be resumed, including in the middle of a hold.
pub fn replay<'a>(
    plan: &'a Plan<'a>,
    events: &[Event],
) -> Result<Gate<&'a Plan<'a>>, &'static str> {
    let mut gate = plan.start().ok_or("no guaranteed schedule")?;
    for &event in events {
        match event {
            Event::Start(l) => gate.commit(l)?,
            Event::Stop(h) => {
                let duration = h.end.checked_sub(h.begin).ok_or("invalid interval")?;
                if h != gate.request(h.request, duration)? {
                    return Err("incorrect drain");
                }
            }
        }
    }
    Ok(gate)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Knot {
    at: Tick,
    x: Tick,
    v: Tick,
}

fn trajectory(people: &[Rider], starts: &[Tick], j: usize, out: &mut Vec<Knot>) {
    out.clear();
    let mut add = |at, x, v| {
        let q = Knot { at, x, v };
        if let Some(k) = out.last() {
            if k == &q {
                return;
            }
            let dt = at - k.at;
            assert!(dt > 0 && (v - k.v).abs() <= 2 * dt && (v - k.v) % (2 * dt) == 0);
            assert_eq!(2 * (x - k.x), (k.v + v) * dt);
        }
        out.push(q);
    };
    let mut x = -(j as Tick) * Q;
    add(0, x, 0);
    let mut delay: Tick = people[..=j].iter().skip(1).map(|p| p.lag).sum();
    for r in 0..j {
        let step = starts[r] + delay;
        add(step, x, 0);
        add(step + HALF, x + Q / 2, STEP);
        x += Q;
        add(step + STEP, x, 0);
        delay -= people[r + 1].lag;
    }
    assert_eq!((x, delay), (0, 0));
    let distance = LENGTH + (people.len() - j) as Tick;
    let start = starts[j];
    let end = start + (distance + 1) * HALF;
    add(start, 0, 0);
    add(start + HALF, Q / 2, STEP);
    add(end - HALF, distance * Q - Q / 2, STEP);
    add(end, distance * Q, 0);
}

fn at(track: &[Knot], i: usize, t: Tick) -> Knot {
    let k = track[i];
    let dt = t - k.at;
    let a = track.get(i + 1).map_or(0, |l| (l.v - k.v) / (l.at - k.at));
    let v = k.v + a * dt;
    Knot {
        at: t,
        x: k.x + (k.v + v) * dt / 2,
        v,
    }
}

// On one overlap with constant accelerations, separation is a quadratic.
// Test a strict interior minimum using only the two endpoint derivatives.
fn clear(a: Knot, b: Knot) -> bool {
    if a.x < Q || b.x < Q {
        return false;
    }
    if a.v >= 0 || b.v <= 0 {
        return true;
    }
    2 * i64::from(a.x - Q) * i64::from(b.v - a.v) >= i64::from(a.v).pow(2) * i64::from(b.at - a.at)
}

fn adjacent(leader: &[Knot], follower: &[Knot]) -> Result<usize, &'static str> {
    let gap = |i, j, t| {
        let a = at(leader, i, t);
        let b = at(follower, j, t);
        Knot {
            at: t,
            x: a.x - b.x,
            v: a.v - b.v,
        }
    };
    let (mut i, mut j, mut count) = (0, 0, 0);
    let mut prev = gap(0, 0, 0);
    while i + 1 < leader.len() || j + 1 < follower.len() {
        let end = |track: &[Knot], pos: usize| track.get(pos + 1).map_or(Tick::MAX, |k| k.at);
        let (l, r) = (end(leader, i), end(follower, j));
        let t = l.min(r);
        i += usize::from(l == t);
        j += usize::from(r == t);
        let next = gap(i, j, t);
        if !clear(prev, next) {
            return Err("adjacent bodies overlap");
        }
        prev = next;
        count += 1;
    }
    Ok(count)
}

#[derive(Debug, Default, Clone, Copy, Eq, PartialEq)]
pub struct Audit {
    pub launches: usize,
    pub holds: usize,
    pub turns: usize,
    pub spans: usize,
    pub rest: Tick,
}

pub fn check(plan: &Plan<'_>, events: &[Event]) -> Result<Audit, &'static str> {
    let gate = replay(plan, events)?;
    if gate.peek().is_some() {
        return Err("incomplete crossing");
    }

    let mut result = Audit::default();
    let mut starts = [[0; N]; 2];
    let mut prev: Option<Launch> = None;
    let mut reopen = 0;
    let mut clear = 0;
    for &e in events {
        match e {
            Event::Start(l) => {
                if l.start < reopen {
                    return Err("closed");
                }
                if prev.is_some_and(|p| p.side != l.side) {
                    if l.start < clear {
                        return Err("opposing traffic");
                    }
                    result.turns += 1;
                }
                starts[l.side][l.rank] = l.start;
                clear = l.start + CLEAR;
                prev = Some(l);
                result.rest = result.rest.max(l.finish);
                result.launches += 1;
            }
            Event::Stop(h) => {
                if h.begin < reopen.max(clear) {
                    return Err("undrained hold");
                }
                reopen = h.end;
                result.holds += 1;
            }
        }
    }
    let mut leader = Vec::with_capacity(3 * N + 2);
    let mut follower = Vec::with_capacity(3 * N + 2);
    for (side, line) in plan.offer().lines.into_iter().enumerate() {
        for j in 0..line.len() {
            trajectory(line, &starts[side], j, &mut follower);
            // Everyone is at least d beyond the far mouth by CLEAR.
            let t = starts[side][j] + CLEAR;
            let i = follower.partition_point(|k| k.at <= t) - 1;
            if at(&follower, i, t).x < (LENGTH + 1) * Q {
                return Err("turn still occupied");
            }
            if j > 0 {
                result.spans += adjacent(&leader, &follower)?;
            }
            std::mem::swap(&mut leader, &mut follower);
        }
    }
    Ok(result)
}

#[cfg(test)]
pub fn interior_counterexample() {
    // x_front = Q + t², x_back = 2t − t² for t in [0,1]. Both endpoints
    // have gap Q, but at t=1/2 the gap is Q - 1/2.
    let a = Knot { at: 0, x: Q, v: -2 };
    let b = Knot { at: 1, x: Q, v: 2 };
    assert!(!clear(a, b));
    assert!(clear(Knot { x: Q + 1, ..a }, Knot { x: Q + 1, ..b }));
}
