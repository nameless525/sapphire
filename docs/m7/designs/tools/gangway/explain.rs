//! Optional author diagnostic. For each possible next head, show either a
//! missed deadline or a legal adversary reply leading to another losing cut.
use crate::motion::{CLEAR, STEP};
use crate::plan::{Offer, Plan, Tick, CELLS, EMPTY, HORIZON};
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Eq, PartialEq, Ord, PartialOrd, Clone, Copy, Default)]
struct Key {
    taken: [usize; 2],
    spent: usize,
    last: Option<usize>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Reply {
    Late,
    Pass,
    Preempt,
}

struct Node {
    // Empty gate at this tick or later, or a previous launch at this
    // tick or later. Later starts cannot improve either continuation.
    lower: Tick,
    replies: [Option<Reply>; 2],
}

type Proof = BTreeMap<Key, Node>;

impl Key {
    fn earliest(self, o: Offer<'_>, lower: Tick, side: usize) -> Tick {
        let head = o.lines[side][self.taken[side]];
        let gap = match self.last {
            None => 0,
            Some(p) if side == p => STEP + head.lag,
            Some(_) => CLEAR,
        };
        head.release.max(lower + gap)
    }

    fn after(mut self, side: usize) -> Self {
        self.taken[side] += 1;
        self.last = Some(side);
        self
    }

    fn child(self, o: Offer<'_>, lower: Tick, side: usize, r: Reply) -> Option<(Self, Tick)> {
        let t = self.earliest(o, lower, side);
        match r {
            Reply::Late => None,
            Reply::Pass => Some((self.after(side), t)),
            Reply::Preempt => {
                let begin = if self.last.is_some() {
                    t.max(lower + CLEAR)
                } else {
                    t
                };
                let key = Key {
                    spent: self.spent + 1,
                    last: None,
                    ..self
                };
                Some((key, begin + o.duration))
            }
        }
    }
}

// Keys increase lexicographically for every edge, so a shared child has
// received every incoming lower bound before its replies are chosen.
fn defeat(plan: &Plan<'_>) -> Proof {
    let o = plan.offer();
    let mut proof = Proof::new();
    let mut pending = BTreeMap::from([(Key::default(), 0)]);
    while let Some((key, lower)) = pending.pop_first() {
        let mut replies = [None; 2];
        for (side, slot) in replies.iter_mut().enumerate() {
            let Some(head) = o.lines[side].get(key.taken[side]) else {
                continue;
            };
            let t = key.earliest(o, lower, side);
            let k = o.holds - key.spent;
            let after = plan.bounds(key.after(side).taken, k).unwrap();
            // Prefer direct evidence from a forced drain when available.
            let drain_loses = key.last.is_some()
                && k > 0
                && t.max(lower + CLEAR) + o.duration > plan.bounds(key.taken, k - 1).unwrap()[0];
            let reply = if t > head.deadline {
                Reply::Late
            } else if drain_loses || t <= after[side + 1] {
                Reply::Preempt
            } else {
                Reply::Pass
            };
            if let Some((child, at)) = key.child(o, lower, side, reply) {
                let value = pending.entry(child).or_insert(at);
                *value = at.min(*value);
            }
            *slot = Some(reply);
        }
        proof.insert(key, Node { lower, replies });
    }
    proof
}

// No planner, table lookup or search. Check both FIFO heads at each
// supplied node. Each child either consumes a hold or launches a rider,
// and the terminal is forbidden. All paths must end in a missed window.
fn valid(o: Offer<'_>, proof: &Proof) -> bool {
    if proof.get(&Key::default()).is_none_or(|n| n.lower != 0) {
        return false;
    }
    for (&key, node) in proof {
        if key.spent > o.holds
            || key.taken == o.shape()
            || !(0..=3 * HORIZON + CLEAR).contains(&node.lower)
            || key.taken.iter().zip(o.shape()).any(|(&i, n)| i > n)
            || key.last.is_some_and(|s| s > 1 || key.taken[s] == 0)
        {
            return false;
        }
        for (side, choice) in node.replies.into_iter().enumerate() {
            let Some(head) = o.lines[side].get(key.taken[side]) else {
                if choice.is_some() {
                    return false;
                }
                continue;
            };
            let Some(reply) = choice else {
                return false;
            };
            let t = key.earliest(o, node.lower, side);
            if (reply == Reply::Late) != (t > head.deadline)
                || (reply == Reply::Preempt && key.spent == o.holds)
            {
                return false;
            }
            if let Some((child, at)) = key.child(o, node.lower, side, reply) {
                if proof.get(&child).is_none_or(|n| n.lower > at) {
                    return false;
                }
            }
        }
    }
    true
}

fn largest(o: Offer<'_>) -> Option<Tick> {
    let mut cells = vec![EMPTY; CELLS];
    let mut fits = |offer: Offer<'_>| offer.compile(&mut cells).unwrap().start().is_some();
    if !fits(Offer { holds: 0, ..o }) {
        return None;
    }
    let (mut low, mut high) = (0, HORIZON + 1);
    while low + 1 < high {
        let duration = (low + high) / 2;
        if fits(Offer { duration, ..o }) {
            low = duration;
        } else {
            high = duration;
        }
    }
    Some(low)
}

pub fn describe(p: &Plan<'_>) -> String {
    let o = p.offer();
    let mut text = String::new();
    let admitted = p.start().is_some();
    write!(
        text,
        "{} | hold count {} | requested duration {}",
        if admitted { "ADMIT" } else { "DENY" },
        o.holds,
        o.duration
    )
    .unwrap();
    if o.holds > 0 && o.shape() != [0, 0] {
        match largest(o) {
            None => text.push_str(" | misses even without a hold"),
            Some(c) => write!(text, " | largest supported duration {c}").unwrap(),
        }
    }
    if let Some(mut gate) = p.start() {
        text.push_str("\nUninterrupted launches, ticket@tick");
        while let Some(l) = gate.peek() {
            write!(text, " {}@{}", l.ticket, l.start).unwrap();
            gate.commit(l).unwrap();
        }
        return text;
    }
    let proof = defeat(p);
    assert!(valid(o, &proof));
    let ids: BTreeMap<_, _> = proof.keys().enumerate().map(|(i, &k)| (k, i)).collect();
    for (&key, node) in &proof {
        let kind = match key.last {
            None => "empty",
            Some(0) => "last A",
            _ => "last B",
        };
        write!(
            text,
            "\n#{} | launched A={} B={} | remaining holds {} | {kind} at or after {}",
            ids[&key],
            key.taken[0],
            key.taken[1],
            o.holds - key.spent,
            node.lower
        )
        .unwrap();
        for (side, reply) in node.replies.into_iter().enumerate() {
            let Some(reply) = reply else {
                continue;
            };
            let person = o.lines[side][key.taken[side]];
            let t = key.earliest(o, node.lower, side);
            write!(
                text,
                "\n  {} ticket {} earliest {}",
                ["A", "B"][side],
                person.ticket,
                t
            )
            .unwrap();
            if let Some((child, at)) = key.child(o, node.lower, side, reply) {
                if reply == Reply::Preempt {
                    write!(text, " | preempt at launch, reopen at or after {at}").unwrap();
                } else {
                    text.push_str(" | allow launch");
                }
                write!(text, " -> #{}", ids[&child]).unwrap();
            } else {
                write!(text, " | misses deadline {}", person.deadline).unwrap();
            }
        }
    }
    text
}

#[cfg(test)]
pub fn counterchecks(p: &Plan<'_>) {
    let o = p.offer();
    let mut proof = defeat(p);
    assert!(valid(o, &proof));
    let root = Key::default();
    let replies = proof[&root].replies;
    for side in 0..2 {
        proof.get_mut(&root).unwrap().replies[side] = None;
        assert!(!valid(o, &proof));
        proof.get_mut(&root).unwrap().replies = replies;
    }
    let child = *proof.keys().nth(1).unwrap();
    proof.get_mut(&child).unwrap().lower = HORIZON;
    assert!(!valid(o, &proof));
    proof.remove(&child);
    assert!(!valid(o, &proof));
}
