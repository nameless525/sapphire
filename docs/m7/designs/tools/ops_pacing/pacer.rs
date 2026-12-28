//! D40 three-peer region response experiment on the actual OpsStudio control.
//! Run via ../test_m7_ops_pacing.py. Local completions are all-or-none and
//! grant no gameplay credit. Caller owns authentication, priority and expiry.
use ops_core::{blake3_256, studio_coop_ops::BoundedPacer416};
use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicU64, Ordering};

pub const FRAMING: usize = 96;
const PEERS: usize = 3;
const MAX_ROWS: usize = 32;
const MAX_BODY: usize = 65_536;
const FULL: usize = 416;
const _: () = assert!(size_of::<BoundedPacer416>() == FULL);
const _: () = assert!(offset_of!(BoundedPacer416, window_buf) == 56);

/// The previous pressure model gave the writer all 416 bytes. Charge its
/// matching controls separately rather than pretending they also fit.
#[repr(C, align(8))]
pub struct Wide {
    chunk_budget: u32,
    peer_count: u32,
    in_flight: [u32; 4],
    cursor: [u64; 4],
    window_buf: [u8; FULL],
}
const _: () = assert!(size_of::<Wide>() == 472);

pub trait Window {
    const WIDTH: usize;
    fn new(budget: u32) -> Self;
    fn budget(&self) -> usize;
    fn bytes(&self) -> &[u8];
    fn writer(&mut self) -> &mut [u8];
    fn offset(&self, k: usize) -> u64;
    fn set_offset(&mut self, k: usize, at: u64);
    fn held(&self, k: usize) -> u32;
    fn hold(&mut self, k: usize, bytes: u32);
}
macro_rules! window {
    ($type:ty, $width:literal) => {
        impl Window for $type {
            const WIDTH: usize = $width;
            fn new(budget: u32) -> Self {
                Self {
                    chunk_budget: budget, peer_count: PEERS as u32,
                    in_flight: [0; 4], cursor: [0; 4], window_buf: [0; $width],
                }
            }
            fn budget(&self) -> usize { self.chunk_budget as usize }
            fn bytes(&self) -> &[u8] { &self.window_buf }
            fn writer(&mut self) -> &mut [u8] { &mut self.window_buf }
            fn offset(&self, k: usize) -> u64 { self.cursor[k] }
            fn set_offset(&mut self, k: usize, at: u64) { self.cursor[k] = at; }
            fn held(&self, k: usize) -> u32 { self.in_flight[k] }
            fn hold(&mut self, k: usize, bytes: u32) { self.in_flight[k] = bytes; }
        }
    };
}
window!(BoundedPacer416, 360);
window!(Wide, 416);

type Digest = [u8; 32];
type Result<T> = std::result::Result<T, &'static str>;

/// Same ordered projection as the Python pressure oracle. The library
/// provides BLAKE3 here. Python checks the application bytes independently
/// with its own 32-byte stand-in. No digest crosses between them.
pub fn page_root(rows: &[Vec<u8>]) -> Result<Digest> {
    if rows.len() > MAX_ROWS || rows.iter().any(|b| b.len() > MAX_BODY) {
        return Err("page limits");
    }
    let mut manifest = [0u8; 4 + 40 * MAX_ROWS];
    manifest[..4].copy_from_slice(&(rows.len() as u32).to_le_bytes());
    for (i, row) in rows.iter().enumerate() {
        let at = 4 + 40 * i;
        manifest[at..at + 4].copy_from_slice(&(i as u32).to_le_bytes());
        manifest[at + 4..at + 8].copy_from_slice(&(row.len() as u32).to_le_bytes());
        manifest[at + 8..at + 40].copy_from_slice(&blake3_256(row));
    }
    Ok(blake3_256(&manifest[..4 + 40 * rows.len()]))
}

pub struct Pin<'a> {
    rows: &'a [Vec<u8>],
    page: Digest,
    generation: Digest,
}

impl<'a> Pin<'a> {
    // The host supplies the expected page bound to an already admitted
    // generation. No permission is cached in this immutable source.
    pub fn new(rows: &'a [Vec<u8>], expected: Digest, generation: Digest) -> Result<Self> {
        if page_root(rows)? != expected { return Err("wrong source"); }
        Ok(Self { rows, page: expected, generation })
    }

    fn missing(&self, generation: &Digest, request: &[u8]) -> Result<u32> {
        if generation != &self.generation || request.get(..32) != Some(&self.page[..]) {
            return Err("wrong generation or page");
        }
        let have = match &request[32..] {
            [0] => 0,
            [1, a, b, c, d] if [*a, *b, *c, *d] != [0; 4] => u32::from_le_bytes([*a, *b, *c, *d]),
            _ => return Err("invalid request"),
        };
        let all = ((1u64 << self.rows.len()) - 1) as u32;
        if have & !all != 0 { return Err("unknown region"); }
        Ok(all ^ have)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Owner {
    pub run: u64,
    pub epoch: u64,
    pub incarnation: u64,
    pub slot: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub owner: Owner,
    lease: u64,
    pub attempt: u64,
    pub serial: u64,
    pub offset: u64,
    pub size: u32,
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
struct Position {
    missing: u32, // low set bit is the current region
    local: u32,   // includes the 8-byte header
}

#[derive(Clone, Copy, Default)]
struct Body {
    index: u32,
    start: u32,
    size: u16,
    before: u16,
}

struct Pending {
    ticket: Ticket,
    next: Position,
    body: Body,
}

/// Fill one contiguous staging area with a prefix and a suffix. When allowed,
/// splice one borrowed run of body bytes between them. A run of at least
/// limit - window.len() guarantees the rest of the dispatch fits. If no
/// eligible run appears, stop at the window boundary and resume next time.
fn fill<const LEND: bool>(
    rows: &[Vec<u8>], mut pos: Position, limit: usize, window: &mut [u8], gather: bool,
) -> (usize, Position, Body) {
    let mut total = 0;
    let mut staged = 0;
    let mut body = Body::default();
    while pos.missing != 0 && total < limit {
        let i = pos.missing.trailing_zeros();
        let data = &rows[i as usize];
        let local = pos.local as usize;
        let header = (u64::from(i) | (data.len() as u64) << 32).to_le_bytes();
        let src = if local < 8 { &header[local..] } else { &data[local - 8..] };
        let mut n = src.len().min(limit - total);
        // A one-slice adapter may borrow a complete dispatch directly
        // within one region. At crossings, stage at most 360 bytes.
        let fits = if gather {
            n >= limit.saturating_sub(window.len())
        } else {
            total == 0 && (n == limit || pos.missing.is_power_of_two())
        };
        if LEND && local >= 8 && body.size == 0 && fits {
            body = Body { index: i, start: pos.local - 8, size: n as u16, before: staged as u16 };
        } else {
            n = n.min(window.len() - staged);
            if n == 0 { break; }
            window[staged..staged + n].copy_from_slice(&src[..n]);
            staged += n;
        }
        total += n;
        pos.local += n as u32;
        if pos.local as usize == 8 + data.len() {
            pos.local = 0;
            pos.missing &= pos.missing - 1;
        }
    }
    (total, pos, body)
}

// A process-local counter names a live writer. It cannot be restored from
// a file, borrowed from another sender or wrapped onto an existing lease.
static NEXT_LEASE: AtomicU64 = AtomicU64::new(1);

fn lease_id(counter: &AtomicU64) -> Result<u64> {
    let mut id = counter.load(Ordering::Relaxed);
    loop {
        let next = id.checked_add(1).ok_or("lease exhausted")?;
        match counter.compare_exchange_weak(id, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Ok(id),
            Err(now) => id = now,
        }
    }
}

pub struct Sender<'a, W: Window, const LEND: bool> {
    window: W,
    pin: &'a Pin<'a>,
    owners: [Owner; PEERS],
    high: [u64; PEERS],
    positions: [Position; PEERS],
    lease: u64,
    serial: u64,
    turn: usize,
    pending: Option<Pending>,
    closed: bool,
}

impl<'a, W: Window, const LEND: bool> Sender<'a, W, LEND> {
    // This experiment interprets chunk_budget as an application-byte cap.
    // A gathered dispatch can exceed the size of its private staging area.
    pub fn new(pin: &'a Pin<'a>, owners: [Owner; PEERS], budget: usize) -> Result<Self> {
        if budget == 0 || budget > FULL || (!LEND && budget > W::WIDTH) {
            return Err("invalid budget");
        }
        for (k, owner) in owners.iter().enumerate() {
            if owner.slot as usize != k + 1 || owner.run != owners[0].run || owner.epoch != owners[0].epoch {
                return Err("owner mismatch");
            }
        }
        let lease = lease_id(&NEXT_LEASE)?;
        Ok(Self {
            window: W::new(budget as u32), pin, owners, high: [0; PEERS],
            positions: [Position::default(); PEERS], lease, serial: 0, turn: 0,
            pending: None, closed: false,
        })
    }

    fn slot(&self, owner: Owner) -> Result<usize> {
        let k = owner.slot.wrapping_sub(1) as usize;
        if self.owners.get(k) != Some(&owner) { return Err("wrong owner"); }
        Ok(k)
    }

    pub fn admit(
        &mut self, owner: Owner, attempt: u64, generation: &Digest, request: &[u8], approved: bool,
    ) -> Result<()> {
        let k = self.slot(owner)?;
        if self.closed || !approved || attempt <= self.high[k] { return Err("unapproved attempt"); }
        let missing = self.pin.missing(generation, request)?;
        self.high[k] = attempt;
        self.positions[k] = Position { missing, local: 0 };
        self.window.set_offset(k, 0);
        Ok(())
    }

    pub fn revoke(&mut self, owner: Owner, attempt: u64) -> Result<()> {
        let k = self.slot(owner)?;
        if attempt == 0 || self.high[k] != attempt { return Err("stale revocation"); }
        self.positions[k] = Position::default();
        Ok(())
    }

    /// Expiry or generation replacement closes this writer. Its old lease
    /// remains busy until the actual transport stops reading it.
    pub fn close(&mut self) {
        self.positions.fill(Position::default());
        self.closed = true;
    }

    pub fn drained(&self) -> bool {
        self.pending.is_none() && self.positions.iter().all(|p| p.missing == 0)
    }

    /// The outer scheduler must reserve priority through the last downstream
    /// queue. Each new borrow consumes a fresh grant, including its framing.
    /// Enable gather only when the adapter commits all slices as one frame.
    pub fn issue(&mut self, critical: bool, wire_grant: usize, gather: bool) -> Result<Option<Ticket>> {
        if self.closed || critical || self.pending.is_some() || wire_grant <= FRAMING {
            return Ok(None);
        }
        let limit = self.window.budget().min(wire_grant - FRAMING);
        for step in 0..PEERS {
            let k = (self.turn + step) % PEERS;
            if self.positions[k].missing == 0 { continue; }
            let serial = self.serial.checked_add(1).ok_or("serial exhausted")?;
            let (size, next, body) = fill::<LEND>(
                self.pin.rows, self.positions[k], limit, self.window.writer(), gather,
            );
            let ticket = Ticket {
                owner: self.owners[k], lease: self.lease, attempt: self.high[k],
                serial, offset: self.window.offset(k), size: size as u32,
            };
            self.window.hold(k, ticket.size);
            self.pending = Some(Pending { ticket, next, body });
            self.serial = serial;
            self.turn = (k + 1) % PEERS;
            return Ok(Some(ticket));
        }
        Ok(None)
    }

    fn outstanding(&self, ticket: Ticket) -> Result<&Pending> {
        let pending = self.pending.as_ref().ok_or("missing borrow")?;
        if ticket != pending.ticket || self.window.held(ticket.owner.slot as usize - 1) != ticket.size {
            return Err("wrong borrow");
        }
        Ok(pending)
    }

    pub fn slices(&self, ticket: Ticket) -> Result<[&[u8]; 3]> {
        let body = self.outstanding(ticket)?.body;
        let buf = self.window.bytes();
        if body.size == 0 { return Ok([&buf[..ticket.size as usize], &[], &[]]); }
        let before = body.before as usize;
        let start = body.start as usize;
        let len = body.size as usize;
        Ok([
            &buf[..before],
            &self.pin.rows[body.index as usize][start..start + len],
            &buf[before..ticket.size as usize - len],
        ])
    }

    /// The transport releases every slice together and reports the exact
    /// prefix accepted. A zero-byte failure can retry. Unknown progress
    /// requires transport resolution or closure, never a guessed count.
    pub fn retire(&mut self, ticket: Ticket, accepted: u32) -> Result<bool> {
        let mut next = self.outstanding(ticket)?.next;
        if accepted > ticket.size { return Err("overreported completion"); }
        let k = self.slot(ticket.owner)?;
        self.pending = None;
        self.window.hold(k, 0);
        if accepted == 0 || self.high[k] != ticket.attempt || self.positions[k].missing == 0 {
            return Ok(false);
        }
        if accepted != ticket.size {
            next = self.positions[k];
            let mut left = accepted;
            while left != 0 {
                let row = &self.pin.rows[next.missing.trailing_zeros() as usize];
                let room = 8 + row.len() as u32 - next.local;
                if left < room {
                    next.local += left;
                    break;
                }
                next.local = 0;
                next.missing &= next.missing - 1;
                left -= room;
            }
        }
        self.positions[k] = next;
        self.window.set_offset(k, ticket.offset + u64::from(accepted));
        Ok(true)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
