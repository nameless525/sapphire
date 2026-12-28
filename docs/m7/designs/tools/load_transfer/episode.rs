//! A finite example of two independent clocks/producers. Receipts come from
//! a one-object inventory. Stage owns one transform and zero inventory writes.
use crate::certify::{Closure, Fault};
use crate::dynamics::{produce, Candidate};
use crate::math::{V, Y, Z};
use crate::scene::*;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Maren,
    Resident,
    Counter,
}
use Owner::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub object: u64, // disclosed nonzero u48
    pub incarnation: u32,
    pub mass_g: u32,
    pub mu: [u16; 2],
    pub run: u64,
    pub group: u32,
    pub members: [u64; 2], // 12-bit era and nonzero u32 per resident
    pub rig: [u32; 2],
    pub floor: u32,
    pub counter: u32,
    pub geometry: u32,
    pub slots: [u32; 8], // 4 feet, 2 hands, elbow and table
    pub permit: u32,
}
pub fn fixture(route: Route) -> Binding {
    Binding {
        object: 0x0001_0000_0031,
        incarnation: 7,
        mass_g: 2000,
        mu: [500, if route == Route::Table { 250 } else { 500 }],
        run: 3,
        group: 2,
        members: [0x0001_0000_0042, 0x0001_0000_0043],
        rig: [5, 8],
        floor: 63,
        counter: 47,
        geometry: 3,
        slots: [1, 2, 3, 4, 5, 6, 7, 8],
        permit: 9,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Stale,
    Revoked,
    Missing,
    Order,
    Inventory,
    Attachment,
    Support,
    Geometry,
    Unverified(Fault),
}
impl From<Fault> for Stop {
    fn from(value: Fault) -> Self {
        Self::Unverified(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub item: u64,
    pub incarnation: u32,
    pub from: Owner,
    pub to: Owner,
    pub sequence: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inventory {
    pub place: Owner,
    pub custodian: Owner,
    pub count: [u8; 3],
    pub sequence: u16,
}
impl Inventory {
    pub const START: Self = Self { place: Maren, custodian: Maren, count: [1, 0, 0], sequence: 0 };
    pub fn move_one(self, b: Binding, cmd: Transfer) -> Result<Self, Stop> {
        let src = cmd.from as usize;
        let dst = cmd.to as usize;
        if (cmd.item, cmd.incarnation) != (b.object, b.incarnation)
            || !(1..1 << 48).contains(&cmd.item)
            || cmd.incarnation == 0
            || cmd.from != self.place
            || self.count[src] != 1
            || self.count[dst] != 0
            || self.count.iter().map(|&n| u16::from(n)).sum::<u16>() != 1
            || self.sequence.checked_add(1) != Some(cmd.sequence)
        {
            return Err(Stop::Inventory);
        }
        let mut next = self;
        next.count[src] = 0;
        next.count[dst] = 1;
        next.place = cmd.to;
        if cmd.to != Counter {
            next.custodian = cmd.to;
        }
        next.sequence = cmd.sequence;
        Ok(next)
    }
}

// Three independently recorded control tapes. The wet service and cancellation
// are separate player choices. A failed presentation can never edit the tape.
fn command(t: u16, route: Route, b: Binding) -> Option<Transfer> {
    let (from, to, sequence) = match (t, route) {
        (131, Route::Direct) => (Maren, Resident, 1),
        (209, Route::Direct) => (Resident, Counter, 2),
        (209, Route::Table) => (Maren, Counter, 1),
        _ => return None,
    };
    Some(Transfer { item: b.object, incarnation: b.incarnation, from, to, sequence })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Live {
    pub binding: Binding,
    pub granted: bool,
    pub evidence_complete: bool,
    pub broken_slot: Option<u8>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub tick: u16,
    pub live: Live,
    pub decision: Option<Route>,
    pub inventory: Inventory,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ledger {
    next: u16,
    binding: Binding,
    tape: Route,
    pub inventory: Inventory,
}
impl Ledger {
    pub fn new(route: Route) -> Self {
        Self { next: 0, binding: fixture(route), tape: route, inventory: Inventory::START }
    }
    pub fn confirm(&mut self, route: Route) -> Result<Receipt, Stop> {
        if self.next > LAST || self.binding != fixture(route) || (self.tape != route && self.next != 126) {
            return Err(Stop::Order);
        }
        if let Some(cmd) = command(self.next, route, self.binding) {
            self.inventory = self.inventory.move_one(self.binding, cmd)?;
        }
        let live = Live { binding: self.binding, granted: true, evidence_complete: true, broken_slot: None };
        self.tape = route;
        let decision = (self.next == 126).then_some(route);
        let r = Receipt { tick: self.next, live, decision, inventory: self.inventory };
        self.next += 1;
        Ok(r)
    }
}

// D4 load ownership: exact mass, no impulse or contact-strength conversion.
// Units are gram / LOAD_DEN. Independent rigid terminals receive every split.
pub const LOAD_DEN: u64 = 2 * DEN * D;
pub type Loads = [u64; 6];
fn pending(t: i32, s: &Schedule) -> Result<Loads, Stop> {
    if s.shares.iter().any(|&x| x > DEN) || s.shares.iter().sum::<u64>() != DEN {
        return Err(Stop::Support);
    }
    let [a, b, c] = s.shares.map(|x| 2000 * x);
    let elbow = 2000 * LOAD_DEN;
    let maren = (58000 * DEN + a) * D;
    let swing = (60000 * DEN + b) * smooth((t - 30).clamp(0, 9) as u64);
    let out = [maren, maren, (60000 * DEN + b) * 2 * D - swing, swing, elbow, c * 2 * D];
    if out.iter().sum::<u64>() != 122000 * LOAD_DEN {
        return Err(Stop::Support);
    }
    Ok(out)
}

// Conservative capsule tests against the rectangular counter. The outer
// slab is expanded per arm segment. The braced elbow touches its own patch.
fn blocked(a: V, b: V, radius: f64) -> bool {
    slab(a, b, radius, V(0.31, 0.03, 0.36), 0.99) || slab(a, b, radius, V(0.075, 0.48, 0.25), 0.48)
}
fn slab(a: V, b: V, radius: f64, size: V, y: f64) -> bool {
    let mut lo: f64 = 0.;
    let mut hi: f64 = 1.;
    for (x, d, h) in [(a.0, b.0 - a.0, size.0), (a.1 - y, b.1 - a.1, size.1), (a.2, b.2 - a.2, size.2)] {
        let size = h + radius;
        if d == 0. {
            if x.abs() >= size {
                return false;
            }
        } else {
            let u = (-size - x) / d;
            let v = (size - x) / d;
            lo = lo.max(u.min(v));
            hi = hi.min(u.max(v));
        }
    }
    lo < hi
}

fn geometry(now: Sample, s: &Schedule, t: i32, grip: &[Pads; 2]) -> Result<(), Stop> {
    if now.cup.p.1 - HALF.1 < TABLE - 1e-12
        || (s.units[2] > 0
            && ((now.cup.p.1 - TABLE - HALF.1).abs() > 1e-12
                || now.cup.p.0.abs() > 0.24
                || now.cup.p.2.abs() > 0.29))
    {
        return Err(Stop::Geometry);
    }
    for (k, actor) in now.actors.iter().enumerate() {
        let j = actor.joint;
        if j.iter().any(|p| !p.bounded(2.)) {
            return Err(Stop::Geometry);
        }
        for (i, length, radius) in [
            (3, 0.32, 0.043),
            (4, 0.27, 0.038),
            (7, 0.32, 0.043),
            (8, 0.27, 0.038),
            (11, 0.445, 0.060),
            (12, 0.435, 0.045),
            (15, 0.445, 0.060),
            (16, 0.435, 0.045),
        ] {
            if ((j[i + 1] - j[i]).norm() - length).abs() > 1e-9 || blocked(j[i], j[i + 1], radius) {
                return Err(Stop::Geometry);
            }
        }
        let sole = actor.soles();
        if sole[0].1 != 0. || (k == 1 && t < 30 && sole[1].1 < 0.) || ((k == 0 || t >= 30) && sole[1].1 != 0.)
        {
            return Err(Stop::Support);
        }
        if k == 0 && (j[4] - Y * 0.05 - BRACE).norm2() > 1e-24 {
            return Err(Stop::Support);
        }
        // The table and the box are checked independently of the load
        // solver. Refuse a closing sweep if even one measured pad pierces.
        let inv = now.cup.inverse();
        for i in 0..2 {
            let a = grip[k].hinges[i];
            let b = grip[k].centers[i * 2 + 1 - k];
            if blocked(a, b, PAD_RADIUS) || slab(inv.at(a), inv.at(b), PAD_RADIUS - 1e-12, HALF, 0.) {
                return Err(Stop::Geometry);
            }
            if s.units[k] == FULL {
                for lane in 0..2 {
                    let pos = grip[k].centers[2 * i + lane];
                    let side = if i == 0 { -1. } else { 1. };
                    let material = inv.at(pos) - Z * (side * PAD_RADIUS);
                    let target = V(if lane == 0 { -PATCH } else { PATCH }, grip_offset(k).1, side * HALF.2);
                    if (material - target).norm2() > 1e-24 {
                        return Err(Stop::Geometry);
                    }
                }
            }
        }
        if s.units[k] > 0 {
            let sign = if k == 0 { 1. } else { -1. };
            let wanted =
                Transform { p: now.cup.at(grip_offset(k)), c: now.cup.c * sign, s: now.cup.s * sign };
            if !actor.socket.matches(wanted) || !actor.socket.matches(Transform { p: j[9], ..actor.socket }) {
                return Err(Stop::Attachment);
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub tick: u16,
    pub inventory: Inventory,
    pub schedule: Schedule,
    pub pose: Sample,
    pub pads: [Pads; 2],
    pub owner: Owner,
    pub surface: Loads,
    pub pending: Loads,
    pub field: Candidate,
    pub proof: Closure,
    pub joint: crate::dynamics::Moments,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub route: Route,
    pub next: u16,
    pub owner: Owner,
    pub local: Transform,
    pub previous: Transform,
    pub current: Transform,
    pub units: [u32; 3],
    pub shares: [u64; 3],
    pub pending: Loads,
    pub inventory: Inventory,
    pub visible: bool,
    pub cut: bool,
}

impl Stage {
    pub fn bind(route: Route) -> Result<Self, Stop> {
        let now = sample(0, route).ok_or(Stop::Geometry)?;
        let plan = schedule(0, route);
        // Standing grips and the brace have already been established by
        // pre-roll. The resident enters ungrouped on one foot until landing.
        Ok(Self {
            route,
            next: 0,
            owner: Maren,
            local: now.actors[0].socket.inverse().compose(now.cup),
            previous: now.cup,
            current: now.cup,
            units: plan.units,
            shares: plan.shares,
            pending: pending(0, &plan)?,
            inventory: Inventory::START,
            visible: false,
            cut: false,
        })
    }

    // Also called with no owed tick. A cut stays latched until an explicit
    // rebind, even if the original grant is restored before the next tick.
    pub fn refresh(&mut self, live: Live) -> Result<(), Stop> {
        let fault = if !live.granted {
            Stop::Revoked
        } else if !live.evidence_complete {
            Stop::Missing
        } else if live.broken_slot.is_some() {
            Stop::Support
        } else if self.cut || live.binding != fixture(self.route) {
            Stop::Stale
        } else {
            return Ok(());
        };
        self.cut = true;
        self.visible = false;
        Err(fault)
    }

    pub fn advance(&mut self, r: Receipt) -> Result<Frame, Stop> {
        self.advance_impl(r, None)
    }

    fn advance_impl(&mut self, r: Receipt, cache: Option<&mut Window>) -> Result<Frame, Stop> {
        self.refresh(r.live)?;
        let t = i32::from(r.tick);
        let draft = (|| {
            // The dry tape can fork only on the released decision at 126.
            // A change rebuilds the controls, never a pose from the other branch.
            let mut selected = *self;
            if let Some(choice) = r.decision {
                if r.tick != 126 || fixture(choice) != r.live.binding {
                    return Err(Stop::Stale);
                }
                selected.route = choice;
            }
            let read = |i| sample(i, selected.route).ok_or(Stop::Geometry);
            let [a, b] = match cache.as_deref().and_then(|w| w.warm.as_ref()) {
                Some((accepted, pair)) if *accepted == selected && self.next == r.tick => *pair,
                _ => [read(t - 1)?, read(t)?],
            };
            let c = read(t + 1)?;
            let (next, frame) = selected.draft(r, [a, b, c])?;
            if let Some(w) = cache {
                w.warm = Some((next, [b, c]));
            }
            Ok((next, frame))
        })();
        match draft {
            Ok((next, frame)) => {
                *self = next;
                Ok(frame)
            }
            Err(e) => {
                self.visible = false;
                self.cut = true;
                Err(e)
            }
        }
    }

    // The two neighboring samples are cooked controls, without access to
    // predicted inventory or a future simulation receipt.
    pub(crate) fn draft(self, r: Receipt, samples: [Sample; 3]) -> Result<(Self, Frame), Stop> {
        let mut next = self;
        next.refresh(r.live)?;
        if r.tick != self.next || r.tick > LAST || r.decision != (r.tick == 126).then_some(self.route) {
            return Err(Stop::Order);
        }
        let t = i32::from(r.tick);
        let plan = schedule(t, self.route);
        // Check the read-only receipt against the sealed occurrence. This is
        // an independent expectation, never a call to the inventory mutator.
        let expected = match (self.route, r.tick) {
            (Route::Direct, 209..) => {
                Inventory { place: Counter, custodian: Resident, count: [0, 0, 1], sequence: 2 }
            }
            (Route::Direct, 131..) => {
                Inventory { place: Resident, custodian: Resident, count: [0, 1, 0], sequence: 1 }
            }
            (Route::Table, 209..) => {
                Inventory { place: Counter, custodian: Maren, count: [0, 0, 1], sequence: 1 }
            }
            _ => Inventory::START,
        };
        if r.inventory != expected {
            return Err(Stop::Inventory);
        }
        for i in 0..3 {
            let a = self.units[i];
            let b = plan.units[i];
            if a > FULL
                || b > FULL
                || a.abs_diff(b) > STEP
                || (a != FULL && plan.shares[i] != 0)
                || (b != FULL && self.shares[i] != 0)
            {
                return Err(Stop::Support);
            }
        }
        let now = samples[1];
        let pads = std::array::from_fn(|i| pads(t, self.route, i, now.actors[i].socket));
        geometry(now, &plan, t, &pads)?;
        let sockets =
            [now.actors[0].socket, now.actors[1].socket, Transform { p: Y * TABLE, ..Transform::IDENTITY }];
        let old = self.owner as usize;
        let world = sockets[old].compose(self.local);
        if plan.units[old] != FULL || !world.matches(now.cup) {
            return Err(Stop::Attachment);
        }
        // Reserve at Step 3. The old socket still moves the object this tick.
        // Switch only after the receiver is accepted and the old share is zero.
        let owner = match (self.route, r.tick) {
            (Route::Direct, 132) => Resident,
            (Route::Direct | Route::Table, 210) => Counter,
            _ => self.owner,
        };
        if owner != self.owner {
            let id = owner as usize;
            if r.inventory.place != owner
                || plan.units[id] != FULL
                || plan.shares[id] != DEN
                || plan.shares[old] != 0
            {
                return Err(Stop::Attachment);
            }
            next.local = sockets[id].inverse().compose(world);
            next.owner = owner;
            // One-sided discrete velocity as well as position must agree.
            // A matching socket at the cut can conceal an incorrect tangent.
            for neighbor in [samples[0], samples[2]] {
                let socket = [neighbor.actors[0].socket, neighbor.actors[1].socket, sockets[2]];
                if !socket[old].compose(self.local).matches(neighbor.cup)
                    || !socket[id].compose(next.local).matches(neighbor.cup)
                {
                    return Err(Stop::Attachment);
                }
            }
        }
        let rebuilt = sockets[owner as usize].compose(next.local);
        if !rebuilt.matches(world) {
            return Err(Stop::Attachment);
        }
        let field = produce(samples, t, &plan, r.live.binding.mu)?;
        let (proof, joint) = field.verify_motion(&plan, &samples, &crate::dynamics::LIMITS)?;
        next.next += 1;
        next.previous = self.current;
        next.current = rebuilt;
        next.inventory = r.inventory;
        next.units = plan.units;
        next.shares = plan.shares;
        next.pending = pending(t, &plan)?;
        next.visible = true;
        let frame = Frame {
            tick: r.tick,
            inventory: r.inventory,
            schedule: plan,
            pose: now,
            pads,
            owner,
            surface: self.pending,
            pending: next.pending,
            field,
            proof,
            joint,
        };
        Ok((next, frame))
    }
}

// Optional two-sample history, only for this immutable fixed-rate clip.
// Reuse the *controls*, never solutions. Recheck every receipt and force.
// No decoder or external mutable input is modeled here.
#[derive(Default)]
pub struct Window {
    warm: Option<(Stage, [Sample; 2])>,
}
impl Window {
    pub fn advance(&mut self, stage: &mut Stage, r: Receipt) -> Result<Frame, Stop> {
        stage.advance_impl(r, Some(self))
    }
}
