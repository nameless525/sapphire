"""Qualifying 100h-300h-10,000h Living Campaign Chronicle & Multi-Year Soak Verification (D31/D44).

Fulfills the qualifying chronicle soak contract cited by `m7-d31`, `m7-d44`, and `m7-life-trials.md`:
  1. Exact integer Brent cycle-skip (`advance_exact_cycle_skip`) bit-exact parity vs full scalar
     stepping across 1-yr, 10-yr (`A decade away`), and 18-yr (`Growing up`) IM4 skips on both
     `OB4` Q16.16 price decay (exposing why naive `floor(x * alpha^N)` diverges!) and `BS1`
     4-species coupled discrete Lotka-Volterra / Beverton-Holt ecology (fixed points & cycles).
  2. `LogChronicleTree`: at most floor(log2 T) + 1 levels, holding 1 / 2 / 4 blocks at 4 / 12 / 408
     months, and the exact `64 B` `ChronicleIvmState64` with retroactive withdrawals beyond 192 shifts,
     compared with a full history oracle. Saved bytes and touched elements are measured against two day
     bitsets and a counter: the blocks keep every day, so the tree is slightly larger and touches more.
     What it adds is a tail hash over the block hashes, a content hash of the saved bytes of every level, the
     live totals, the milestones and the flags. A reload checks it. A block or total from another save and a
     changed day column, witness slot or level header are refused. The content hash is not saved, so the
     save bytes do not grow.
  3. Exact `48 B` `RepetitionRing20` dialogue scorer (`0.0%` FP across 10,000 beats / 300h soak,
     contrasted with legacy rotating `2 x u32` Bloom's >45% FP saturation collapse).
  4. Lossless `44 B` `Lc5Cohort44` exact-`u24` cohort layout (`912 B` page, `CAP <= 255*Q`,
     `season <= 65,535` since founding, `cover < 3`, `NonMaxU16` realm, `CompactHhTwR16` `hhtw_slot`) +
     exact Hamilton largest-remainder apportionment (`apportion_hamilton_4`; ties rotate with the
     saved census step, so equal weights get equal totals over 4 steps).
  5. Markovian `ColdBioChain` determinism & `S110` cross-epoch continuity (immutable birth anchor
     `splitmix64_hash(world_seed, cid, 0)` + sparse `8 B` life-event rows for full 32-bit ids: no
     resurrection, 0 B for unchanged cold citizens, the same lives after a reload of the packed rows).
"""
from __future__ import annotations

from dataclasses import dataclass, replace
import hashlib
import math
from pathlib import Path
import struct
import sys
import tracemalloc
import unittest
from unittest import mock

if sys.flags.isolated and not __package__:
    sys.path.append(str(Path(__file__).resolve().parent))

if __package__:
    from .m7_lc5 import CAP_U24_MAX, LC5_COHORT44_STRUCT, pack_lc5_cohort44, unpack_lc5_cohort44
else:
    from m7_lc5 import CAP_U24_MAX, LC5_COHORT44_STRUCT, pack_lc5_cohort44, unpack_lc5_cohort44

MASK64 = (1 << 64) - 1
Q16 = 1 << 16
U24_MAX = (1 << 24) - 1


def splitmix64_next(state: int) -> tuple[int, int]:
    state = (state + 0x9E3779B97F4A7C15) & MASK64
    z = state
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
    z = (z ^ (z >> 31)) & MASK64
    return state, z


def splitmix64_hash(*vals: int) -> int:
    acc = 0x5A99410E00074431
    for v in vals:
        acc ^= (v & MASK64)
        _, acc = splitmix64_next(acc)
    return acc


# ---------------------------------------------------------------------------
# 1. Exact Integer Brent Cycle-Skip Integrator (IM4 Multi-Year Skips)
# ---------------------------------------------------------------------------

def advance_exact_cycle_skip(state, steps: int, step_fn):
    """Exact Brent cycle detection + fixed-point absorption; returns (final_state, evals_used)."""
    if steps <= 0:
        return state, 0
    power = 1
    lam = 1
    tortoise = state
    hare = step_fn(state)
    evals = 1
    rem_steps = steps - 1
    while rem_steps > 0 and tortoise != hare:
        if power == lam:
            tortoise = hare
            power <<= 1
            lam = 0
        hare = step_fn(hare)
        evals += 1
        lam += 1
        rem_steps -= 1
    if tortoise == hare and rem_steps > 0:
        tail = rem_steps % lam
        cur = hare
        for _ in range(tail):
            cur = step_fn(cur)
            evals += 1
        return cur, evals
    return hare, evals


def ob4_price_step(price_q16: int, target_q16: int, alpha_q16: int) -> int:
    """Discrete Q16.16 mean-reverting hourly price step with integer floor truncation."""
    diff = price_q16 - target_q16
    if diff >= 0:
        decayed = (diff * alpha_q16) // Q16
    else:
        decayed = -(((-diff) * alpha_q16) // Q16)
    return target_q16 + decayed


def bs1_4lane_ecology_step(pop: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    """Coupled 4-species discrete nonlinear Beverton-Holt / Lotka-Volterra recurrence (Q8)."""
    p0, p1, p2, p3 = pop
    # Deterministic integer bounded ecology with predator-prey coupling.
    n0 = ((p0 * 300) // (256 + (p0 >> 2) + (p1 >> 2))) + 12
    n1 = ((p1 * 288 + (p0 * 36)) // (256 + (p1 >> 1) + (p2 >> 2)))
    n2 = ((p2 * 276 + (p1 * 40)) // (256 + (p2 >> 1) + (p3 >> 2)))
    n3 = ((p3 * 268 + (p2 * 32)) // (256 + (p3 >> 1) + 48))
    return (
        min(511, max(0, n0)),
        min(511, max(0, n1)),
        min(511, max(0, n2)),
        min(511, max(0, n3)),
    )


def bs1_limit_cycle_step(state: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    """Discrete 4-species seasonal predator-prey oscillator with a genuine non-trivial limit cycle."""
    a, b, c, d = state
    # Bounded 4-species cyclic predator-prey transfer (0..31 quantized trophic densities).
    na = (a + (4 if d < 16 else -4)) & 0x1F
    nb = (b + (4 if a >= 16 else -4)) & 0x1F
    nc = (c + (4 if b >= 16 else -4)) & 0x1F
    nd = (d + (4 if c >= 16 else -4)) & 0x1F
    return (na, nb, nc, nd)


# ---------------------------------------------------------------------------
# 2. 64 B ChronicleIvmState64 & O(log T) LogChronicleTree (D44 LC4)
# ---------------------------------------------------------------------------

CHRONICLE_IVM_STRUCT = struct.Struct("<16sQQQIIIHHII")
assert CHRONICLE_IVM_STRUCT.size == 64

# A witness is a slot of the owner's roster. The owner row maps slot -> PersistentNpcId.
WITNESS_ROSTER_SLOTS = 64
NO_WITNESS = 0xFF

# Saved level: level, start and end epoch, first day, day count, supported, paid, repairs, hash. Then the
# independent bits, the witnessed bits, and 6 bits of roster slot for each witnessed day.
CHRONICLE_LEVEL_STRUCT = struct.Struct("<BIIIIIIH16s")
MAX_LEVEL = 15  # 32,768 months
MAX_MONTHS = (2 << MAX_LEVEL) - 1  # levels 0 to MAX_LEVEL together
MAX_MONTH_DAYS = 31
# `flags_and_ver`: bits 0 and 1 are set together by a breach with an apology. Version 1 starts at bit 2.
STATE_VERSION_1 = 1 << 2
STATE_BREACH = 0b11


def lc_hash(domain: str, body: bytes) -> bytes:
    """128-bit hash with a domain. The format uses BLAKE3, which the standard library lacks. BLAKE2s stands in."""
    return hashlib.blake2s(f"sapphire.lc.{domain}.v1".encode() + body, digest_size=16).digest()


def pack_bits(values, width: int) -> bytes:
    # A level can have 31 * 2^15 days. Never shift a growing level-sized integer.
    if type(width) is not int or width not in (1, 6):
        raise ValueError("bad day-column width")
    out = bytearray()
    acc = count = 0
    for v in values:
        if type(v) not in (int, bool) or not 0 <= v < 1 << width or (width == 6 and type(v) is bool):
            raise ValueError("bad day-column value")
        acc |= v << count
        count += width
        if count >= 8:
            out.append(acc & 255)
            acc >>= 8
            count -= 8
    if count:
        out.append(acc)
    return bytes(out)


def unpack_bits(raw: bytes, count: int, width: int) -> list[int]:
    if (type(width) is not int or width not in (1, 6) or type(count) is not int or count < 0
            or len(raw) != (count * width + 7) // 8):
        raise ValueError("bad day-column size")
    used = count * width % 8
    if used and raw[-1] >> used:
        raise ValueError("level has nonzero padding bits")
    out = []
    acc = bits = 0
    incoming = iter(raw)
    mask = (1 << width) - 1
    for _ in range(count):
        if bits < width:
            acc |= next(incoming) << bits
            bits += 8
        out.append(acc & mask)
        acc >>= width
        bits -= width
    return out


@dataclass(frozen=True)
class EpochBlock:
    """Two adjacent blocks of one level merge into one of the next. Every day stays: a withdrawal needs it."""

    level: int
    start_epoch: int
    end_epoch: int
    first_day: int
    total_paid: int
    repair_count: int
    merkle: bytes
    independent: tuple[bool, ...]
    slots: bytes  # roster slot of each day's witness, NO_WITNESS if none or withdrawn

    def supported_slots(self) -> list[int]:
        return [slot for ind, slot in zip(self.independent, self.slots) if ind and slot != NO_WITNESS]

    def withdrawn(self, index: int) -> EpochBlock:
        return replace(self, slots=self.slots[:index] + bytes([NO_WITNESS]) + self.slots[index + 1:])

    def rehashed(self, key: int) -> EpochBlock:
        return replace(self, merkle=lc_hash("wdr", self.merkle + struct.pack("<I", key)))

    def save(self) -> bytes:
        witnessed = [slot for slot in self.slots if slot != NO_WITNESS]
        head = CHRONICLE_LEVEL_STRUCT.pack(
            self.level, self.start_epoch, self.end_epoch, self.first_day, len(self.slots),
            len(self.supported_slots()), self.total_paid, self.repair_count, self.merkle,
        )
        bits = pack_bits(self.independent, 1) + pack_bits((slot != NO_WITNESS for slot in self.slots), 1)
        return head + bits + pack_bits(witnessed, 6)

    @classmethod
    def load(cls, raw: bytes) -> tuple[EpochBlock, bytes]:
        """One level and the bytes after it. Every size is checked before the bytes it covers are unpacked."""
        head = CHRONICLE_LEVEL_STRUCT.size
        if len(raw) < head:
            raise ValueError("level header is cut off")
        level, start, end, first_day, days, supported, paid, repairs, merkle = CHRONICLE_LEVEL_STRUCT.unpack_from(raw)
        if level > MAX_LEVEL or end - start + 1 != 1 << level:
            raise ValueError("level does not hold 2^level months")
        n = (days + 7) // 8
        if days > MAX_MONTH_DAYS << level or head + 2 * n > len(raw):
            raise ValueError("level has more days than its months or its bytes")
        if first_day + days > 1 << 32:
            raise ValueError("level days exceed u32")
        witness_bits = raw[head + n:head + 2 * n]
        count = sum(bin(b).count("1") for b in witness_bits)
        stop = head + 2 * n + (count * 6 + 7) // 8
        if stop > len(raw):
            raise ValueError("level has more witnesses than its bytes")
        independent = tuple(bit == 1 for bit in unpack_bits(raw[head:head + n], days, 1))
        witnessed = unpack_bits(witness_bits, days, 1)
        slot = iter(unpack_bits(raw[head + 2 * n:stop], count, 6))
        slots = bytes(next(slot) if w else NO_WITNESS for w in witnessed)
        block = cls(level, start, end, first_day, paid, repairs, merkle, independent, slots)
        if len(block.supported_slots()) != supported:
            raise ValueError("level count does not match its days")
        return block, raw[stop:]


class ChronicleIvmState64:
    """Exact 64-byte live state, 64 live counts and an O(log T) power-of-2 LogChronicleTree.

    `merkle_tail` covers the ordered block hashes, a content hash of the saved bytes of each block, the live
    totals, `trait_milestones` and `flags_and_ver`. It is recomputed by `flush_epoch`, by a breach and by every
    withdrawal, so `verify` holds after each of them. `load` also checks the size of each level, the epoch
    ranges, the day ranges and the paid sum of the headers, the version and that no month is open.
    """

    def __init__(self) -> None:
        self.reopened_occ: int = 0
        self.repair_after_occ: int = 0
        self.active_witness_filter: int = 0  # bit set: the slot has a supported day that is not withdrawn
        self.supported_independent: int = 0
        self.total_paid: int = 0
        self.epoch_id: int = 0
        self.repair_count: int = 0
        self.l0_len: int = 0
        self.trait_milestones: int = 0
        self.flags_and_ver: int = STATE_VERSION_1

        self.active_witness_counts: list[int] = [0] * WITNESS_ROSTER_SLOTS
        # Current month (day, independent, slot) + O(log T) merged power-of-2 archive levels
        self._l0: list[tuple[int, bool, int]] = []
        self._l0_paid: int = 0
        self._l0_repairs: int = 0
        self.levels: list[EpochBlock | None] = []
        self.elements_touched: int = 0
        self.merkle_tail: bytes = self.compute_tail()

    def pack(self) -> bytes:
        return CHRONICLE_IVM_STRUCT.pack(
            self.merkle_tail,
            self.reopened_occ,
            self.repair_after_occ,
            self.active_witness_filter,
            self.supported_independent,
            self.total_paid,
            self.epoch_id,
            self.repair_count,
            self.l0_len,
            self.trait_milestones,
            self.flags_and_ver,
        )

    @classmethod
    def unpack(cls, raw: bytes) -> tuple:
        if len(raw) != 64:
            raise ValueError(f"ChronicleIvmState64 must be 64 B, got {len(raw)}")
        return CHRONICLE_IVM_STRUCT.unpack(raw)

    def blocks(self) -> list[EpochBlock]:
        """Live blocks in ascending start epoch: the highest level is the oldest."""
        return [blk for blk in reversed(self.levels) if blk is not None]

    def save(self) -> bytes:
        """State and levels at an epoch boundary."""
        if self._l0:
            raise ValueError("flush the month before a save")
        return self.pack() + b"".join(blk.save() for blk in self.blocks())

    @classmethod
    def load(cls, raw: bytes) -> ChronicleIvmState64:
        state = cls()
        (state.merkle_tail, state.reopened_occ, state.repair_after_occ, state.active_witness_filter,
         state.supported_independent, state.total_paid, state.epoch_id, state.repair_count, state.l0_len,
         state.trait_milestones, state.flags_and_ver) = cls.unpack(raw[:64])
        if state.l0_len or state.flags_and_ver not in (STATE_VERSION_1, STATE_VERSION_1 | STATE_BREACH):
            raise ValueError("state is not a version 1 save at an epoch boundary")
        rest, epochs, paid, oldest, days_end = raw[64:], 0, 0, MAX_LEVEL + 1, None
        while rest:
            blk, rest = EpochBlock.load(rest)
            if (blk.start_epoch, blk.end_epoch) != (epochs, epochs + (1 << blk.level) - 1):
                raise ValueError("level epochs do not follow each other")
            if blk.level >= oldest:
                raise ValueError("levels do not fall")  # so a save has at most MAX_LEVEL + 1 of them
            if blk.slots:
                if days_end not in (None, blk.first_day):
                    raise ValueError("level days do not follow each other")
                days_end = blk.first_day + len(blk.slots)
            oldest, epochs, paid = blk.level, blk.end_epoch + 1, paid + blk.total_paid
            state.levels += [None] * (blk.level + 1 - len(state.levels))
            state.levels[blk.level] = blk
            for slot in blk.supported_slots():
                state.active_witness_counts[slot] += 1
        if (epochs, paid) != (state.epoch_id, state.total_paid):
            raise ValueError("levels do not add up to the state")
        if not state.verify():
            raise ValueError("chronicle tail does not match its blocks")
        repairs = sum(blk.repair_count for blk in state.blocks())
        if not state.repair_count <= repairs <= 0xFFFF:
            raise ValueError("levels disagree with repair limits")
        return state

    def compute_tail(self) -> bytes:
        blocks = self.blocks()
        body = struct.pack("<B", len(blocks)) + b"".join(
            struct.pack("<B16s16s", b.level, b.merkle, lc_hash("level", b.save())) for b in blocks)
        words = (self.supported_independent, self.total_paid, self.repair_count, self.reopened_occ,
                 self.repair_after_occ, self.trait_milestones, self.flags_and_ver)
        return lc_hash("tail", body + struct.pack("<IIHQQII", *words))

    def verify(self) -> bool:
        # Total and occupancy alone confuse e.g. [2, 1] with [1, 2]. Rebuild the
        # full per-slot histogram from the day columns before trusting withdrawals.
        exact = [0] * WITNESS_ROSTER_SLOTS
        for b in self.blocks():
            if len(b.independent) != len(b.slots):
                return False
            for independent, slot in zip(b.independent, b.slots):
                if slot != NO_WITNESS and slot >= WITNESS_ROSTER_SLOTS:
                    return False
                if independent and slot != NO_WITNESS:
                    exact[slot] += 1
        for _, independent, slot in self._l0:
            if independent and slot != NO_WITNESS:
                exact[slot] += 1
        return (
            exact == self.active_witness_counts
            and all(type(n) is int for n in self.active_witness_counts)
            and self.compute_tail() == self.merkle_tail
            and sum(self.active_witness_counts) == self.supported_independent
            and self.active_witness_filter == sum(1 << s for s, n in enumerate(self.active_witness_counts) if n)
        )

    def record_day(self, day: int, *, paid: bool, independent: bool, witness: int | None, repair: bool) -> None:
        if (type(day) is not int or not 0 <= day < 1 << 32
                or any(type(x) is not bool for x in (paid, independent, repair))):
            raise ValueError("invalid chronicle day")
        if witness is not None and (type(witness) is not int or not 0 <= witness < WITNESS_ROSTER_SLOTS):
            raise ValueError(f"witness slot {witness} is not in the roster")
        if paid and self.total_paid >= 0xFFFF_FFFF:
            raise ValueError("paid count is full")
        if paid:
            self.total_paid += 1
            self._l0_paid += 1
        if independent and witness is not None:
            self.supported_independent += 1
            self.active_witness_counts[witness] += 1
            self.active_witness_filter |= 1 << witness
        if repair and day > self.repair_after_occ:
            self.repair_count += 1
            self._l0_repairs += 1
        self._l0.append((day, independent, NO_WITNESS if witness is None else witness))
        self.l0_len += 1

    def trigger_breach_and_apology(self, breach_day: int, apology_day: int) -> None:
        if any(type(n) is not int or not 0 <= n <= MASK64 for n in (breach_day, apology_day)):
            raise ValueError("invalid chronicle occurrence")
        self.repair_after_occ = apology_day
        self.reopened_occ = breach_day
        self.repair_count = 0
        self._l0_repairs = 0
        self.flags_and_ver |= STATE_BREACH
        self.merkle_tail = self.compute_tail()

    def _drop_support(self, slot: int, count: int) -> None:
        self.supported_independent -= count
        self.active_witness_counts[slot] -= count
        if self.active_witness_counts[slot] == 0:
            self.active_witness_filter &= ~(1 << slot)

    def withdraw_day(self, day: int) -> bool:
        """Withdraws the witness of one day. A day outside every block costs one range check per block."""
        if type(day) is not int or not 0 <= day < 1 << 32:
            raise ValueError("invalid chronicle day")
        for i, (l0_day, independent, slot) in enumerate(self._l0):
            self.elements_touched += 1
            if l0_day == day:
                if slot == NO_WITNESS:
                    return False
                self._l0[i] = (day, independent, NO_WITNESS)
                self._drop_support(slot, int(independent))
                self.merkle_tail = self.compute_tail()
                return True
        for level, blk in enumerate(self.levels):
            if blk is None:
                continue
            self.elements_touched += 1  # range check
            index = day - blk.first_day
            if not 0 <= index < len(blk.slots):
                continue
            slot = blk.slots[index]
            if slot == NO_WITNESS:
                return False
            self.levels[level] = blk.withdrawn(index).rehashed(0x8000_0000 | day)
            self._drop_support(slot, int(blk.independent[index]))
            self.merkle_tail = self.compute_tail()
            # Two day columns, the count, the block hash, and each block hash read by the tail.
            self.elements_touched += 4 + self.active_block_count()
            return True
        return False

    def withdraw_witness(self, slot: int) -> int:
        """Withdraws every supported day of one roster slot and returns how many there were."""
        if type(slot) is not int or not 0 <= slot < WITNESS_ROSTER_SLOTS:
            raise ValueError(f"witness slot {slot} is not in the roster")
        removed = self.active_witness_counts[slot]
        if removed == 0:
            return 0
        for i, (day, independent, s) in enumerate(self._l0):
            if independent and s == slot:
                self._l0[i] = (day, independent, NO_WITNESS)
        for level, blk in enumerate(self.levels):
            if blk is None:
                continue
            # Copy each changed level once, even if the same witness filled every day.
            updated = None
            for index, (independent, s) in enumerate(zip(blk.independent, blk.slots)):
                if independent and s == slot:
                    if updated is None:
                        updated = bytearray(blk.slots)
                    updated[index] = NO_WITNESS
            if updated is not None:
                self.levels[level] = replace(blk, slots=bytes(updated)).rehashed(slot)
        self._drop_support(slot, removed)
        self.merkle_tail = self.compute_tail()
        return removed

    def flush_epoch(self) -> None:
        """Fold the L0 month into the binary carry chain. A month that `load` would refuse changes nothing."""
        if self.epoch_id >= MAX_MONTHS:
            raise ValueError("the log is full")
        if len(self._l0) > MAX_MONTH_DAYS:
            raise ValueError("a month has at most 31 days")
        # A breach resets the count of the state, not those of the blocks, so their sum bounds both.
        if sum(blk.repair_count for blk in self.blocks()) + self._l0_repairs > 0xFFFF:
            raise ValueError("the repair count is full")
        first_day = self._l0[0][0] if self._l0 else 0
        if [d for d, _, _ in self._l0] != list(range(first_day, first_day + len(self._l0))):
            raise ValueError("a month records consecutive days")
        days_end = next((b.first_day + len(b.slots) for b in reversed(self.blocks()) if b.slots), None)
        if self._l0 and days_end not in (None, first_day):
            raise ValueError("a month starts on the day after the last one")
        rows = b"".join(struct.pack("<IBB", day, independent, slot) for day, independent, slot in self._l0)
        head = struct.pack("<IIHH", self.epoch_id, self._l0_paid, self._l0_repairs, len(self._l0))
        carry = EpochBlock(
            level=0,
            start_epoch=self.epoch_id,
            end_epoch=self.epoch_id,
            first_day=first_day,
            total_paid=self._l0_paid,
            repair_count=self._l0_repairs,
            merkle=lc_hash("leaf", head + rows),
            independent=tuple(independent for _, independent, _ in self._l0),
            slots=bytes(slot for _, _, slot in self._l0),
        )
        lvl = 0
        while True:
            if lvl >= len(self.levels):
                self.levels.append(carry)
                break
            existing = self.levels[lvl]
            if existing is None:
                self.levels[lvl] = carry
                break
            # Merge two adjacent 2^lvl epoch blocks into one 2^(lvl+1) block
            self.levels[lvl] = None
            carry = EpochBlock(
                level=lvl + 1,
                start_epoch=existing.start_epoch,
                end_epoch=carry.end_epoch,
                first_day=existing.first_day if existing.slots else carry.first_day,
                total_paid=existing.total_paid + carry.total_paid,
                repair_count=existing.repair_count + carry.repair_count,
                merkle=lc_hash("node", struct.pack("<B", lvl + 1) + existing.merkle + carry.merkle),
                independent=existing.independent + carry.independent,
                slots=existing.slots + carry.slots,
            )
            lvl += 1

        self.epoch_id += 1
        self._l0.clear()
        self._l0_paid = 0
        self._l0_repairs = 0
        self.l0_len = 0
        self.merkle_tail = self.compute_tail()

    def active_block_count(self) -> int:
        return sum(1 for blk in self.levels if blk is not None)


# ---------------------------------------------------------------------------
# 3. 48 B RepetitionRing20 (0.0% FP) vs Legacy Rotating 2x u32 Bloom
# ---------------------------------------------------------------------------

REPETITION_RING20_STRUCT = struct.Struct("<20HBB2xI")
assert REPETITION_RING20_STRUCT.size == 48


class RepetitionRing20:
    def __init__(self) -> None:
        self.families: list[int] = [0] * 20
        self.cursor: int = 0
        self.length: int = 0
        self.stale_bits: int = 0

    def push_and_score(self, family: int, excused: bool = False) -> tuple[bool, int]:
        hit = any(self.families[i] == family for i in range(self.length))
        is_stale = hit and not excused
        slot = self.cursor
        self.families[slot] = family & 0xFFFF
        if is_stale:
            self.stale_bits |= 1 << slot
        else:
            self.stale_bits &= ~(1 << slot)
        self.cursor = 0 if slot + 1 == 20 else slot + 1
        if self.length < 20:
            self.length += 1
        return is_stale, bin(self.stale_bits).count("1")

    def pack(self) -> bytes:
        return REPETITION_RING20_STRUCT.pack(*self.families, self.cursor, self.length, self.stale_bits)


# ---------------------------------------------------------------------------
# 4. 44 B Lc5Cohort44 & Exact Hamilton Apportionment (D44 LC5)
# ---------------------------------------------------------------------------

assert LC5_COHORT44_STRUCT.size == 44


def apportion_hamilton_4(amount: int, weights: tuple[int, int, int, int], step: int) -> tuple[int, int, int, int]:
    """Largest remainder. Equal remainders are served in the order `(index - step) mod 4`."""
    if (type(weights) not in (list, tuple) or len(weights) != 4
            or any(type(x) is not int or not 0 <= x < 1 << 32 for x in (amount, step, *weights))):
        raise ValueError("invalid Hamilton inputs")
    total = sum(weights)
    if total == 0:
        raise ValueError("Hamilton weights need positive sum")
    base = [0, 0, 0, 0]
    rem = [0, 0, 0, 0]
    for i in range(4):
        num = amount * weights[i]
        base[i] = num // total
        rem[i] = num % total
    left = amount - sum(base)
    for i in sorted(range(4), key=lambda i: (-rem[i], (i - step) % 4))[:left]:
        base[i] += 1
    return (base[0], base[1], base[2], base[3])


def apportion_legacy_index0(amount: int, weights: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    """Legacy bloom.cpp:88 style remainder dump onto index 0 (biases featured vs ordinary)."""
    total = sum(weights)
    if amount == 0 or total == 0:
        return (0, 0, 0, 0)
    shares = [(amount * w) // total for w in weights]
    shares[0] += amount - sum(shares)
    return (shares[0], shares[1], shares[2], shares[3])


# ---------------------------------------------------------------------------
# 5. Markovian ColdBioChain (S110 Cross-Epoch Determinism)
# ---------------------------------------------------------------------------

# `local_kind`: bits 0-14 the low 15 bits of the citizen id, bits 15-17 the kind, the rest zero. Then the
# epoch and the target. The bucket is `cid >> 15`, so the full 32-bit id is known.
COLD_BIO_DELTA8_STRUCT = struct.Struct("<IHH")
assert COLD_BIO_DELTA8_STRUCT.size == 8
# In a save, before the rows of a bucket: the bucket and its row count.
COLD_BIO_BUCKET_STRUCT = struct.Struct("<II")

EVT_MOVE = 1
EVT_JOB = 2
EVT_MARRY = 3
EVT_DEATH = 4
# Number of legal targets per kind: district, occupation, kin group, and 0 for a death.
EVT_TARGETS = {EVT_MOVE: 256, EVT_JOB: 64, EVT_MARRY: 1024, EVT_DEATH: 1}


@dataclass(frozen=True)
class ColdBioState:
    cid: int
    home_district: int
    occupation: int
    kin_group: int
    alive: bool
    death_epoch: int | None


class ColdBioChain:
    """Birth-anchored identity `splitmix64_hash(world_seed, cid, 0)` + sparse 8 B life-event rows.

    The rows of one bucket of 32,768 ids are sorted by (local id, epoch, kind). There is one row for each key
    and none after a death.
    """

    def __init__(self, world_seed: int) -> None:
        if type(world_seed) is not int or not 0 <= world_seed <= MASK64:
            raise ValueError("invalid world seed")
        self.world_seed = world_seed
        self.buckets: dict[int, list[bytes]] = {}

    @property
    def total_delta_bytes(self) -> int:
        return sum(len(raw) for rows in self.buckets.values() for raw in rows)

    def save(self) -> bytes:
        return b"".join(
            COLD_BIO_BUCKET_STRUCT.pack(b, len(rows)) + b"".join(rows) for b, rows in sorted(self.buckets.items()))

    @classmethod
    def load(cls, world_seed: int, raw: bytes) -> ColdBioChain:
        """Every count is checked before a row is read, and every row before it is kept."""
        chain = cls(world_seed)
        at, last_bucket = 0, -1
        while at < len(raw):
            if len(raw) - at < COLD_BIO_BUCKET_STRUCT.size:
                raise ValueError("bucket header is cut off")
            bucket, count = COLD_BIO_BUCKET_STRUCT.unpack_from(raw, at)
            at += COLD_BIO_BUCKET_STRUCT.size
            if not last_bucket < bucket < 1 << 17:
                raise ValueError("buckets do not rise or are past the last id")
            if not 1 <= count <= (len(raw) - at) // COLD_BIO_DELTA8_STRUCT.size:
                raise ValueError("bucket has no rows or more rows than its bytes")
            rows, last = [], (-1, 0, 0)
            for _ in range(count):
                row = raw[at:at + COLD_BIO_DELTA8_STRUCT.size]
                at += len(row)
                key = cls._row_key(row)
                cls._check_row(row)
                if key <= last:
                    raise ValueError("life rows do not rise")
                if key[0] == last[0] and last[2] == EVT_DEATH:
                    raise ValueError("life row after a death")
                rows.append(row)
                last = key
            chain.buckets[bucket] = rows
            last_bucket = bucket
        return chain

    @staticmethod
    def _row_key(raw: bytes) -> tuple[int, int, int]:
        local_kind, epoch, _ = COLD_BIO_DELTA8_STRUCT.unpack(raw)
        return local_kind & 0x7FFF, epoch, local_kind >> 15

    @staticmethod
    def _check_row(raw: bytes) -> None:
        local_kind, _, target = COLD_BIO_DELTA8_STRUCT.unpack(raw)
        if target >= EVT_TARGETS.get(local_kind >> 15, 0):
            raise ValueError(f"life row {raw.hex()} has a reserved bit, an unknown kind or a bad target")

    @classmethod
    def _lower_bound(cls, rows, key):
        """Search the ordered bytes directly. Do not build a key list for the entire bucket."""
        lo, hi = 0, len(rows)
        while lo < hi:
            mid = (lo + hi) // 2
            if cls._row_key(rows[mid]) < key:
                lo = mid + 1
            else:
                hi = mid
        return lo

    def _events(self, cid: int):
        if type(cid) is not int or not 0 <= cid < 1 << 32:
            raise ValueError("invalid citizen")
        rows = self.buckets.get(cid >> 15, ())
        first = self._lower_bound(rows, (cid & 0x7FFF, 0, 0))
        for i in range(first, len(rows)):
            raw = rows[i]
            local_kind, epoch, target = COLD_BIO_DELTA8_STRUCT.unpack(raw)
            if local_kind & 0x7FFF != cid & 0x7FFF:
                break
            self._check_row(raw)
            yield epoch, local_kind >> 15, target

    def rows_of(self, cid: int) -> list[tuple[int, int, int]]:
        """(epoch, kind, target) of one citizen in epoch order."""
        return list(self._events(cid))

    def birth_identity(self, cid: int) -> ColdBioState:
        if type(cid) is not int or not 0 <= cid < 1 << 32:
            raise ValueError("invalid citizen")
        h = splitmix64_hash(self.world_seed, cid, 0)
        return ColdBioState(
            cid=cid,
            home_district=h & 0xFF,
            occupation=(h >> 8) & 0x3F,
            kin_group=(h >> 14) & 0x3FF,
            alive=True,
            death_epoch=None,
        )

    def append_event(self, cid: int, epoch: int, kind: int, target: int) -> None:
        """A second event of one kind in one epoch replaces the target. A death removes the later rows."""
        # Guard against mutating or resurrecting a dead resident!
        if type(kind) is not int or type(target) is not int or not 0 <= target < EVT_TARGETS.get(kind, 0):
            raise ValueError(f"target {target} is out of range for life event {kind}")
        cur = self.resolve(cid, epoch)
        if not cur.alive:
            return
        raw = COLD_BIO_DELTA8_STRUCT.pack(cid & 0x7FFF | kind << 15, epoch, target)
        rows = self.buckets.setdefault(cid >> 15, [])
        key = self._row_key(raw)
        at = end = self._lower_bound(rows, key)
        if kind == EVT_DEATH:
            end = self._lower_bound(rows, (key[0] + 1, 0, 0))
        elif at < len(rows) and self._row_key(rows[at]) == key:
            end = at + 1
        rows[at:end] = [raw]

    def resolve(self, cid: int, at_epoch: int) -> ColdBioState:
        if type(at_epoch) is not int or not 0 <= at_epoch < 1 << 16:
            raise ValueError("invalid life epoch")
        st = self.birth_identity(cid)
        home, occ, kin, alive, death_ep = st.home_district, st.occupation, st.kin_group, True, None
        for ep, kind, target in self._events(cid):
            if ep > at_epoch:
                break
            if not alive:
                break
            if kind == EVT_MOVE:
                home = target
            elif kind == EVT_JOB:
                occ = target
            elif kind == EVT_MARRY:
                kin = target
            elif kind == EVT_DEATH:
                alive = False
                death_ep = ep
        return ColdBioState(cid, home, occ, kin, alive, death_ep)


class ChronicleSoakTests(unittest.TestCase):
    def test_im4_brent_cycle_skip_10yr_and_18yr_bit_exact_vs_scalar(self):
        # 1. Prove why naive Q16.16 floor(x * alpha^N) fails on integer truncation!
        x = 10
        alpha = 65535
        scalar = x
        for _ in range(10):
            scalar = (scalar * alpha) // Q16
        naive_pow = int(x * ((alpha / Q16) ** 10))
        self.assertEqual(scalar, 0)
        self.assertEqual(naive_pow, 9, "counterexample must expose naive exponentiation divergence")

        # 2. OB4 price decay: 1-yr (8,760h), 10-yr (87,600h), and 18-yr (157,680h) skips!
        for steps, max_ratio in ((8_760, 0.15), (87_600, 0.02), (157_680, 0.01)):
            start_price = 18 * Q16 + 777
            target = 10 * Q16
            step_fn = lambda p: ob4_price_step(p, target, 64_880)
            fast_val, evals = advance_exact_cycle_skip(start_price, steps, step_fn)
            # Scalar oracle (verify exact fixed-point absorption matches Brent)
            ref = start_price
            for _ in range(min(steps, 12_000)):
                nxt = step_fn(ref)
                if nxt == ref:
                    break
                ref = nxt
            self.assertEqual(fast_val, ref, f"OB4 mismatch at {steps}h")
            self.assertLess(
                evals,
                steps * max_ratio,
                f"expected >={(1.0 - max_ratio) * 100:.0f}% skip reduction at {steps}h (evals={evals})",
            )

        # 3. BS1 coupled 4-species discrete ecology (fixed point AND non-trivial limit cycle)
        init_eco = (120, 90, 60, 40)
        fast_eco, evals_eco = advance_exact_cycle_skip(init_eco, 87_600, bs1_4lane_ecology_step)
        ref_eco = init_eco
        for _ in range(87_600):
            nxt = bs1_4lane_ecology_step(ref_eco)
            if nxt == ref_eco:
                break
            ref_eco = nxt
        self.assertEqual(fast_eco, ref_eco, "BS1 ecology 10-yr skip diverged from scalar oracle")
        self.assertLess(evals_eco, 1_000)

        init_cyc = (3, 11, 19, 27)
        self.assertNotEqual(bs1_limit_cycle_step(init_cyc), init_cyc)
        for steps in (8_760, 87_600, 157_680):
            fast_cyc, evals_cyc = advance_exact_cycle_skip(init_cyc, steps, bs1_limit_cycle_step)
            ref_cyc = init_cyc
            for _ in range(steps):
                ref_cyc = bs1_limit_cycle_step(ref_cyc)
            self.assertEqual(fast_cyc, ref_cyc, f"BS1 limit-cycle mismatch at {steps}h")
            self.assertLess(evals_cyc, 200, f"cycle skip used too many evals: {evals_cyc}")

    @staticmethod
    def _soak_day(month: int, day_in_month: int) -> dict:
        h = splitmix64_hash(0xCAFE_0001, month, day_in_month)
        paid = (h & 7) != 0
        return {
            "paid": paid,
            "independent": paid and ((h >> 3) & 3) != 0,
            "witness": (h >> 11) & 63 if paid and ((h >> 5) & 7) != 0 else None,
            "repair": paid and ((h >> 8) & 7) == 0,
        }

    def _soaked_chronicle(self, months: int) -> ChronicleIvmState64:
        ivm = ChronicleIvmState64()
        for m in range(months):
            for d in range(30):
                ivm.record_day(1 + m * 30 + d, **self._soak_day(m, d))
            ivm.flush_epoch()
        return ivm

    def test_100h_300h_10000h_log_chronicle_tree_and_64b_ivm_parity(self):
        self.assertEqual(CHRONICLE_IVM_STRUCT.size, 64)

        # Soak across 100h (4 mo), 300h (12 mo), and 10,000h (408 mo = 34 yrs)
        measured = {}
        for label, months, blocks in (("100h", 4, 1), ("300h", 12, 2), ("10000h", 408, 4)):
            ivm = ChronicleIvmState64()
            # Full O(T) scalar reference oracle
            oracle_indep: set[int] = set()
            oracle_wit: dict[int, int] = {}
            oracle_paid = 0
            oracle_repairs = 0
            oracle_repair_after = 0

            day = 1
            for m in range(months):
                for d_in_m in range(30):
                    row = self._soak_day(m, d_in_m)
                    if m == 1 and d_in_m == 10:
                        ivm.trigger_breach_and_apology(day - 1, day)
                        oracle_repair_after = day
                        oracle_repairs = 0

                    ivm.record_day(day, **row)
                    oracle_paid += row["paid"]
                    if row["independent"]:
                        oracle_indep.add(day)
                    if row["witness"] is not None:
                        oracle_wit[day] = row["witness"]
                    if row["repair"] and day > oracle_repair_after:
                        oracle_repairs += 1
                    day += 1
                ivm.flush_epoch()
                self.assertTrue(ivm.verify(), f"{label} month {m}")

            # At most floor(log2 T) + 1 levels; the carry chain holds popcount(T) blocks.
            self.assertEqual(ivm.active_block_count(), blocks, label)
            self.assertEqual(blocks, bin(months).count("1"))
            self.assertLessEqual(len(ivm.levels), months.bit_length(), label)

            # Saved bytes, with everything a withdrawal needs. The base stores the same three day columns
            # in one piece and a u32 counter; the tree adds a header per block.
            days = months * 30
            columns = 2 * ((days + 7) // 8) + (len(oracle_wit) * 6 + 7) // 8
            tree_bytes = len(ivm.save()) - 64
            header_bytes = blocks * CHRONICLE_LEVEL_STRUCT.size
            self.assertGreater(tree_bytes, columns + 4, "the tree saves no bytes")
            self.assertLessEqual(tree_bytes - columns - header_bytes, 3 * blocks, "padding only")

            # Perform 16 retroactive withdrawals spread across compacted history (well past shift #192!)
            sample_days = sorted(oracle_wit)
            stride = max(1, len(sample_days) // 16)
            touched = 0
            for wd in sample_days[::stride][:16]:
                before = ivm.elements_touched
                self.assertTrue(ivm.withdraw_day(wd), f"{label}: failed to withdraw witnessed day {wd}")
                touched += ivm.elements_touched - before
                self.assertFalse(ivm.withdraw_day(wd), "a second withdrawal finds nothing")
                self.assertTrue(ivm.verify())
                del oracle_wit[wd]
            # The base reads two day bits and the counter. The tree checks up to one range per block and
            # hashes the changed block and the tail.
            per_withdrawal = touched / 16
            self.assertGreater(per_withdrawal, 3, "the tree saves no reads")
            self.assertLessEqual(per_withdrawal, 2 * blocks + 4)
            measured[label] = (days, columns + 4, tree_bytes, per_withdrawal)

            # A day outside every block is rejected by range: one check per block.
            before = ivm.elements_touched
            self.assertFalse(ivm.withdraw_day(day + 1_000))
            self.assertEqual(ivm.elements_touched - before, blocks)

            # Verify exact IVM parity vs full O(T) oracle (including >192 shifts!)
            supported = [slot for d, slot in oracle_wit.items() if d in oracle_indep]
            self.assertEqual(ivm.supported_independent, len(supported), f"{label} supported_independent drift")
            self.assertEqual(ivm.active_witness_counts, [supported.count(s) for s in range(64)])
            self.assertEqual(ivm.total_paid, oracle_paid, f"{label} total_paid drift")
            self.assertEqual(ivm.repair_count, oracle_repairs, f"{label} repair_count drift")
            if months >= 12:
                self.assertGreater(len(supported), 192, "soak must exceed legacy 192-bit bitset cap")

            # Verify exact 64 B serialization round-trip
            packed = ivm.pack()
            self.assertEqual(len(packed), 64)
            unpacked = ChronicleIvmState64.unpack(packed)
            self.assertEqual(unpacked[4], len(supported))
            self.assertEqual(unpacked[5], oracle_paid)

        # Days, bytes of the plain columns, bytes of the tree levels, elements per withdrawal (base 3).
        self.assertEqual(
            measured,
            {
                "100h": (120, 98, 137, 6.0),
                "300h": (360, 295, 378, 7.75),
                "10000h": (12240, 10056, 10225, 11.6875),
            },
        )

    def test_chronicle_withdraws_a_roster_slot_before_and_after_a_reload(self):
        live = self._soaked_chronicle(12)
        loaded = ChronicleIvmState64.load(live.save())
        self.assertEqual((loaded.save(), loaded.active_witness_counts), (live.save(), live.active_witness_counts))
        slot = max(range(64), key=lambda s: live.active_witness_counts[s])
        had, supported = live.active_witness_counts[slot], live.supported_independent
        self.assertGreater(had, 1)
        for ivm in (live, loaded):
            self.assertEqual(ivm.withdraw_witness(slot), had)
            self.assertEqual(ivm.withdraw_witness(slot), 0)
            self.assertEqual(ivm.supported_independent, supported - had)
            self.assertEqual(ivm.active_witness_filter >> slot & 1, 0)
            self.assertTrue(ivm.verify())
        self.assertEqual(loaded.save(), live.save())

        # Slots 64 apart used to share a count. They are refused, and nothing changes.
        before = live.save()
        for bad in (64, slot + 64, -1, 255, True, 1.0):
            with self.assertRaises(ValueError):
                live.withdraw_witness(bad)
            with self.assertRaises(ValueError):
                live.record_day(361, paid=True, independent=True, witness=bad, repair=False)
        for bad in (-1, 1 << 32, True, 1.0):
            with self.assertRaises(ValueError):
                live.withdraw_day(bad)
        for bad in (-1, 1 << 64, True, 1.0):
            with self.assertRaises(ValueError):
                live.trigger_breach_and_apology(0, bad)
            with self.assertRaises(ValueError):
                ColdBioChain(bad)
        self.assertEqual(live.save(), before)

        small = ChronicleIvmState64()
        for day, witness in enumerate((0, 63, 0)):
            small.record_day(day, paid=True, independent=True, witness=witness, repair=False)
        small.flush_epoch()
        good = small.save()
        small.active_witness_counts[0], small.active_witness_counts[63] = 1, 2
        self.assertFalse(small.verify())
        rebuilt = ChronicleIvmState64.load(good)
        self.assertEqual(rebuilt.withdraw_witness(0), 2)
        self.assertEqual(rebuilt.withdraw_witness(63), 1)
        self.assertTrue(rebuilt.verify())

        for width in (1, 6):
            # Independent, short whole-integer reference includes every padding length.
            for n in range(65):
                values = [(i * 7 + 9) % (1 << width) for i in range(n)]
                word = sum(v << (width * i) for i, v in enumerate(values))
                raw = word.to_bytes((n * width + 7) // 8, "little")
                self.assertEqual(pack_bits(values, width), raw)
                self.assertEqual(unpack_bits(raw, n, width), values)
            for bad in (-1, 1 << width, 0.0):
                with self.assertRaises(ValueError):
                    pack_bits([bad], width)
            for bad in (b"", b"\xff", b"\x00\x00"):
                with self.assertRaises(ValueError):
                    unpack_bits(bad, 1, width)

    def test_chronicle_tail_rejects_a_restored_block_and_changed_totals(self):
        ivm = self._soaked_chronicle(12)
        old_levels, old_tail = list(ivm.levels), ivm.merkle_tail
        wd = next(d for d in range(1, 361) if ivm.withdraw_day(d))
        self.assertNotEqual(ivm.merkle_tail, old_tail)
        good = ivm.save()
        changed = next(i for i, (a, b) in enumerate(zip(old_levels, ivm.levels)) if a != b)
        ivm.levels[changed] = old_levels[changed]
        self.assertFalse(ivm.verify(), f"the block from before day {wd} was withdrawn")
        with self.assertRaises(ValueError):
            ChronicleIvmState64.load(ivm.save())
        # Totals, the filter, the milestones and the flags are covered too (offsets in the 64 B state).
        for offset in (0, 16, 24, 32, 40, 44, 52, 56, 60):
            bad = bytearray(good)
            bad[offset] ^= 1
            with self.assertRaises(ValueError, msg=f"byte {offset}"):
                ChronicleIvmState64.load(bytes(bad))
        self.assertTrue(ChronicleIvmState64.load(good).verify())

    def test_chronicle_load_checks_level_headers_and_day_columns(self):
        """One level of a 12-month save is changed; the stored block hash and the tail stay as they were."""

        def reload(**change) -> ChronicleIvmState64:
            ivm = self._soaked_chronicle(12)
            level, blk = next((i, b) for i, b in enumerate(ivm.levels) if b is not None)
            good = ivm.save()
            ivm.levels[level] = replace(blk, **change)
            self.assertNotEqual(ivm.save(), good)
            return ChronicleIvmState64.load(ivm.save())

        ivm = self._soaked_chronicle(12)
        self.assertEqual([b.level for b in ivm.blocks()], [3, 2])
        blk = ivm.levels[2]
        for change in (
            {"start_epoch": blk.start_epoch + 1},
            {"end_epoch": blk.end_epoch + 1},
            {"level": blk.level + 2},
            {"total_paid": blk.total_paid + 100},
        ):
            with self.assertRaises(ValueError, msg=str(change)):
                reload(**change)
        state = bytearray(ivm.save())
        state[48] ^= 1  # epoch_id, which the tail does not cover
        with self.assertRaises(ValueError):
            ChronicleIvmState64.load(bytes(state))

        # A supported day loses its evidence, which would lower the count: refused.
        witnessed = [i for i, slot in enumerate(blk.slots) if slot != NO_WITNESS]
        on = next(i for i in witnessed if blk.independent[i])
        off = next(i for i in witnessed if not blk.independent[i])
        dropped = tuple(bit and i != on for i, bit in enumerate(blk.independent))
        with self.assertRaises(ValueError):
            reload(independent=dropped)

        # These changes keep every count. Only the content hash in the tail refuses them.
        moved = tuple(i == off or bit for i, bit in enumerate(dropped))
        slots = bytearray(blk.slots)
        slots[on], slots[off] = slots[off], slots[on]
        other = blk.slots[:off] + bytes([(blk.slots[off] + 1) % WITNESS_ROSTER_SLOTS]) + blk.slots[off + 1:]
        for change in (
            {"independent": moved, "slots": bytes(slots)},
            {"slots": other},
            {"first_day": blk.first_day + 7},
            {"repair_count": blk.repair_count + 1},
        ):
            with self.assertRaises(ValueError, msg=str(change)):
                reload(**change)
        good = self._soaked_chronicle(12).save()
        for at in range(CHRONICLE_IVM_STRUCT.size, len(good)):  # any changed byte of any level
            with self.assertRaises(ValueError, msg=f"byte {at}"):
                ChronicleIvmState64.load(good[:at] + bytes([good[at] ^ 0x80]) + good[at + 1:])

    def test_chronicle_load_refuses_every_flipped_bit_at_a_small_cost(self):
        """A damaged save must not make the loader unpack more than the save holds."""
        real = unpack_bits
        for months, blocks in ((12, 2), (7, 3)):
            good = self._soaked_chronicle(months).save()
            self.assertEqual(len(ChronicleIvmState64.load(good).blocks()), blocks)
            counts, peak = [], 0

            def counted(raw: bytes, count: int, width: int) -> list[int]:
                self.assertLessEqual(count * width, 8 * len(raw))
                counts.append(count)
                return real(raw, count, width)

            tracemalloc.start()
            try:
                with mock.patch.object(sys.modules[__name__], "unpack_bits", counted):
                    for bit in range(8 * len(good)):
                        bad = bytearray(good)
                        bad[bit >> 3] ^= 1 << (bit & 7)
                        bad = bytes(bad)
                        tracemalloc.reset_peak()
                        before = tracemalloc.get_traced_memory()[0]
                        with self.assertRaises(ValueError, msg=f"bit {bit}"):
                            ChronicleIvmState64.load(bad)
                        peak = max(peak, tracemalloc.get_traced_memory()[1] - before)
            finally:
                tracemalloc.stop()
            self.assertLessEqual(max(counts), 4 * len(good))  # two bits a day
            self.assertLess(peak, 4 << 20)

            for cut in range(len(good)):
                with self.assertRaises(ValueError, msg=f"cut to {cut} B"):
                    ChronicleIvmState64.load(good[:cut])
            with self.assertRaises(ValueError):
                ChronicleIvmState64.load(good + b"\0")

    def test_chronicle_load_checks_sizes_before_it_unpacks(self):
        good = self._soaked_chronicle(12).save()
        days_at = CHRONICLE_IVM_STRUCT.size + struct.calcsize("<BIII")
        first = struct.unpack_from("<I", good, days_at)[0]
        self.assertEqual((days_at, first), (77, 240))
        # Bit 7 of byte 139 is a witness bit. It adds six slot bits, so the next header is read one byte late.
        with self.assertRaises(ValueError):
            ChronicleIvmState64.load(good[:139] + bytes([good[139] ^ 0x80]) + good[140:])
        # Every count past its limit is refused before anything is unpacked.
        level = CHRONICLE_IVM_STRUCT.size
        cut = level + CHRONICLE_LEVEL_STRUCT.size + 2 * 30
        for bad, why in (
            (good[:80] + bytes([good[80] ^ 1]) + good[81:], "more days"),  # 16,777,456 days
            (good[:days_at] + struct.pack("<I", 0xFFFF_FFFF) + good[days_at + 4:], "more days"),
            (good[:days_at] + struct.pack("<I", 8 * MAX_MONTH_DAYS + 1) + good[days_at + 4:], "more days"),
            (good[:level] + b"\x0f" + good[level + 1:], "2\\^level"),
            (good[:level] + b"\xff" + good[level + 1:], "2\\^level"),
            (good[:level] + struct.pack("<BII", 16, 0, 65_535) + good[level + 9:], "2\\^level"),
            (good[:cut - 1], "more days"),
            (good[:cut], "more witnesses"),
        ):
            with mock.patch.object(sys.modules[__name__], "unpack_bits", side_effect=AssertionError("unpacked")):
                with self.assertRaisesRegex(ValueError, why):
                    ChronicleIvmState64.load(bad)
        # Two blocks of one level cover two months but are not a chronicle.
        one = self._soaked_chronicle(1).levels[0]
        twice = ChronicleIvmState64()
        with self.assertRaisesRegex(ValueError, "do not fall"):
            ChronicleIvmState64.load(twice.pack() + one.save() + replace(one, start_epoch=1, end_epoch=1).save())

    def test_chronicle_tail_covers_the_milestones_and_the_breach(self):
        ivm = self._soaked_chronicle(12)
        calm = ivm.save()
        ivm.trigger_breach_and_apology(361, 362)
        self.assertTrue(ivm.verify())
        broken = ivm.save()
        loaded = ChronicleIvmState64.load(broken)
        self.assertEqual((loaded.save(), loaded.flags_and_ver), (broken, STATE_VERSION_1 | STATE_BREACH))
        self.assertEqual(len(broken), len(calm))
        # Both breach bits together keep a known version. Only the tail refuses the change, in either direction.
        for save in (calm, broken):
            with self.assertRaisesRegex(ValueError, "tail does not match"):
                ChronicleIvmState64.load(save[:60] + bytes([save[60] ^ STATE_BREACH]) + save[61:])
        ivm.trait_milestones = 0x0101
        self.assertFalse(ivm.verify())
        ivm.merkle_tail = ivm.compute_tail()
        self.assertEqual(ChronicleIvmState64.load(ivm.save()).trait_milestones, 0x0101)

    def test_chronicle_flush_refuses_what_the_load_refuses(self):
        def refused(ivm: ChronicleIvmState64, reason: str) -> None:
            before = (ivm.pack(), ivm.blocks(), list(ivm._l0), ivm._l0_paid, ivm._l0_repairs)
            with self.assertRaisesRegex(ValueError, reason):
                ivm.flush_epoch()
            self.assertEqual((ivm.pack(), ivm.blocks(), ivm._l0, ivm._l0_paid, ivm._l0_repairs), before)

        def log(months: int, repairs: int) -> ChronicleIvmState64:
            """Months without a day, one block for each set bit. The oldest block has all the repairs."""
            ivm, start = ChronicleIvmState64(), 0
            ivm.levels = [None] * months.bit_length()
            for level in reversed(range(months.bit_length())):
                if months >> level & 1:
                    end = start + (1 << level)
                    ivm.levels[level] = EpochBlock(level, start, end - 1, 0, 0, 0, bytes(16), (), b"")
                    start = end
            ivm.levels[-1] = replace(ivm.levels[-1], repair_count=repairs)
            ivm.epoch_id, ivm.repair_count = months, repairs
            ivm.merkle_tail = ivm.compute_tail()
            return ivm

        # 65,535 months fill the levels 0 to 15. One more would need a level that a load refuses.
        full = log(65_534, 0)
        full.flush_epoch()
        self.assertEqual((full.epoch_id, full.active_block_count()), (65_535, 16))
        self.assertEqual(ChronicleIvmState64.load(full.save()).save(), full.save())
        full.record_day(1, paid=True, independent=False, witness=None, repair=True)
        refused(full, "the log is full")
        rich = log(1, 0)
        rich.total_paid = 0xFFFF_FFFF
        rich.levels[0] = replace(rich.levels[0], total_paid=rich.total_paid)
        rich.merkle_tail = rich.compute_tail()
        image = rich.save()
        with self.assertRaises(ValueError):
            rich.record_day(1, paid=True, independent=True, witness=0, repair=True)
        self.assertEqual(rich.save(), image)
        excessive = log(3, 0xFFFF)
        excessive.levels[0] = replace(excessive.levels[0], repair_count=1)
        excessive.merkle_tail = excessive.compute_tail()
        with self.assertRaises(ValueError):
            ChronicleIvmState64.load(excessive.save())

        for days in (31, 32):
            ivm = ChronicleIvmState64()
            for day in range(1, days + 1):
                ivm.record_day(day, paid=True, independent=True, witness=day, repair=False)
            if days == 32:
                refused(ivm, "at most 31 days")
            else:
                ivm.flush_epoch()
                self.assertTrue(ChronicleIvmState64.load(ivm.save()).verify())

        # The repair counts are 16 bits. The archive keeps the repairs that a breach takes from the state.
        for repairs in (65_534, 65_535):
            for breach in (False, True):
                ivm = log(2, repairs)
                if breach:
                    ivm.trigger_breach_and_apology(0, 0)
                ivm.record_day(1, paid=False, independent=False, witness=None, repair=True)
                if repairs == 65_535:
                    if breach:
                        refused(ivm, "repair count is full")
                    else:
                        with self.assertRaisesRegex(ValueError, "repair count is full"):
                            ivm.flush_epoch()
                        self.assertEqual((ivm.epoch_id, len(ivm._l0), ivm.active_block_count()), (2, 1, 1))
                else:
                    ivm.flush_epoch()
                    self.assertTrue(ChronicleIvmState64.load(ivm.save()).verify())

    def test_chronicle_load_refuses_a_gap_between_the_levels(self):
        """The tail is computed again, so only the check of the level epochs can refuse this save."""
        ivm = self._soaked_chronicle(12)
        blk = ivm.levels[2]
        self.assertEqual((blk.start_epoch, blk.end_epoch), (8, 11))
        self.assertTrue(ChronicleIvmState64.load(ivm.save()).verify())
        ivm.levels[2] = replace(blk, start_epoch=58, end_epoch=61)
        ivm.epoch_id += 50
        ivm.merkle_tail = ivm.compute_tail()
        self.assertTrue(ivm.verify())
        with self.assertRaisesRegex(ValueError, "level epochs do not follow each other"):
            ChronicleIvmState64.load(ivm.save())

    def test_chronicle_days_follow_each_other_across_months(self):
        """A block finds a day by its distance from `first_day`, so no month may leave a gap or an overlap."""
        def month(ivm, first, days=30):
            for day in range(first, first + days):
                ivm.record_day(day, paid=True, independent=True, witness=day % 7, repair=False)

        ivm = ChronicleIvmState64()
        ivm.flush_epoch()  # a month without a day
        month(ivm, 100)
        ivm.flush_epoch()
        self.assertTrue(ivm.withdraw_day(110))
        for first in (120, 131):
            bad = ChronicleIvmState64()
            month(bad, 100)
            bad.flush_epoch()
            month(bad, first)
            with self.assertRaisesRegex(ValueError, "day after the last one"):
                bad.flush_epoch()
        ivm = ChronicleIvmState64()
        for m in range(3):
            month(ivm, 30 * m)
            ivm.flush_epoch()
        ivm.levels[0] = replace(ivm.levels[0], first_day=5)
        ivm.merkle_tail = ivm.compute_tail()
        with self.assertRaisesRegex(ValueError, "level days do not follow each other"):
            ChronicleIvmState64.load(ivm.save())

    def test_repetition_ring20_zero_fp_vs_32bit_bloom_300h_soak(self):
        self.assertEqual(REPETITION_RING20_STRUCT.size, 48)
        ring = RepetitionRing20()
        window: list[int] = []
        stale_flags: list[bool] = []
        bloom_curr = 0
        bloom_prev = 0
        bloom_fp = 0
        bloom_neg = 0

        for beat in range(10_000):
            # 10,000 beats (~300h dialogue stream) mixing fresh and repeated families
            family = (beat * 73 + (beat // 25)) % 512
            if beat % 19 == 0 and beat > 0:
                family = window[-5] if len(window) >= 5 else family
            excused = (beat % 37 == 0)

            expected_hit = family in window
            expected_stale = expected_hit and not excused

            is_stale, stale_cnt = ring.push_and_score(family, excused=excused)
            self.assertEqual(is_stale, expected_stale, f"RepetitionRing20 FP/FN at beat {beat}")

            if len(window) == 20:
                window.pop(0)
                stale_flags.pop(0)
            window.append(family)
            stale_flags.append(expected_stale)
            self.assertEqual(stale_cnt, sum(stale_flags), f"sliding stale count mismatch at beat {beat}")

            # Contrast with legacy rotating 2 x u32 Bloom (k=1)
            bit = 1 << (splitmix64_hash(family, 0xB100) & 31)
            if not expected_hit and beat >= 20:
                bloom_neg += 1
                if ((bloom_curr | bloom_prev) & bit) != 0:
                    bloom_fp += 1
            bloom_curr |= bit
            if (beat + 1) % 20 == 0:
                bloom_prev = bloom_curr
                bloom_curr = 0

        self.assertEqual(len(ring.pack()), 48)
        fp_rate = bloom_fp / max(1, bloom_neg)
        self.assertGreater(fp_rate, 0.45, f"expected legacy 32-bit Bloom FP > 45%, got {fp_rate:.2%}")

    def test_hamilton_lc5_cohort44_layout_and_100_season_soak(self):
        self.assertEqual(LC5_COHORT44_STRUCT.size, 44)
        # 10 habitats x 2 sides x 44 B + 32 B header = 912 B. The campaign save around it dirties `8` of the
        # `15` mobile CoW shadows (stripes 184-191), up to `12` with at most 4 stripes of the Slice 3 market
        # table, before any other writer.
        self.assertEqual(10 * 2 * LC5_COHORT44_STRUCT.size + 32, 912)

        # Counterexample proving legacy bloom.cpp index-0 bias vs Hamilton exactness
        self.assertEqual(apportion_legacy_index0(1, (1, 0, 2, 0)), (1, 0, 0, 0))
        self.assertEqual(apportion_hamilton_4(1, (1, 0, 2, 0), 0), (0, 0, 1, 0))
        for bad in ((1, (0,) * 4, 0), (1, (1,) * 3, 0), (True, (1,) * 4, 0), (1, (1,) * 4, -1)):
            with self.assertRaises(ValueError):
                apportion_hamilton_4(*bad)

        # Equal weights: the odd unit moves with the step, so four steps give everyone the same. The fixed
        # index order gave all four units to index 0.
        for first in (0, 1, 7, (1 << 32) - 4):
            for amount in (1, 2, 3, 5):
                outs = [apportion_hamilton_4(amount, (9, 9, 9, 9), first + k) for k in range(4)]
                self.assertEqual([sum(col) for col in zip(*outs)], [amount] * 4)
        self.assertEqual(apportion_hamilton_4(1, (9, 9, 9, 9), 2), (0, 0, 1, 0))

        # 300-season soak verifying exact integer conservation, Hamilton optimality,
        # and zero asymmetric bias on all non-tied mirror pairs!
        non_tied_pairs = 0
        legacy_bias_cases = 0
        for season in range(300):
            amt = 1 + (season % 17)
            w_a = (3 + (season % 5), 2 + (season % 3), 5 + (season % 7), 4 + (season % 4))
            w_b = (w_a[2], w_a[3], w_a[0], w_a[1])
            out_a = apportion_hamilton_4(amt, w_a, season)
            out_b = apportion_hamilton_4(amt, w_b, season)
            self.assertEqual(sum(out_a), amt)
            self.assertEqual(sum(out_b), amt)

            # Verify exact Hamilton largest-remainder optimality: every remainder-winner has
            # remainder >= every non-winner, and a tie goes to the lower `(index - season) mod 4`.
            total_w = sum(w_a)
            rems = [(amt * w) % total_w for w in w_a]
            bases = [(amt * w) // total_w for w in w_a]
            winners = [i for i in range(4) if out_a[i] > bases[i]]
            losers = [i for i in range(4) if out_a[i] == bases[i]]
            for wi in winners:
                for li in losers:
                    self.assertGreaterEqual(rems[wi], rems[li])
                    if rems[wi] == rems[li]:
                        self.assertLess((wi - season) % 4, (li - season) % 4)

            if len(set(rems)) == 4:
                non_tied_pairs += 1
                self.assertEqual(
                    (out_a[0], out_a[1], out_a[2], out_a[3]),
                    (out_b[2], out_b[3], out_b[0], out_b[1]),
                    f"Hamilton broke symmetry on non-tied remainders at season {season}",
                )
            if apportion_legacy_index0(amt, w_a) != out_a:
                legacy_bias_cases += 1

            # Pack a valid 44 B cohort record using CompactHhTwR16 hhtw_slot (supports >18.2h stagger!)
            raw = pack_lc5_cohort44(
                lanes_u24=[season, 1, 100 * Q16] * 4,
                realm=7,
                habitat_key=season % 10,
                cover=season % 3,
                pollinated=(season % 2 == 0),
                season=season,
                page_base_season=0,
                hhtw_slot=season % 10,
            )
            self.assertEqual(len(raw), 44)
            decoded = unpack_lc5_cohort44(raw, [CAP_U24_MAX] * 4, realm=7, key=season % 10,
                                          hhtw_slot=season % 10, season=season)
            self.assertEqual(decoded, (((155 * Q16 - season - 1, season, 100 * Q16, 1),) * 4,
                                       season % 3, season % 2 == 0))

        self.assertGreater(non_tied_pairs, 100)
        self.assertGreater(legacy_bias_cases, 50)

        # Negative guards: CAP > 255*Q, cover == 3, season == u32::MAX, realm == 0xFFFF must all fail!
        with self.assertRaises(ValueError):
            pack_lc5_cohort44([CAP_U24_MAX + 1] + [0] * 11, 7, 0, 1, False, 1, 0, 0)
        with self.assertRaises(ValueError):
            pack_lc5_cohort44([0] * 12, 7, 0, 3, False, 1, 0, 0)
        with self.assertRaises(ValueError):
            pack_lc5_cohort44([0] * 12, 7, 0, 1, False, (1 << 32) - 1, 0, 0)
        with self.assertRaises(ValueError):
            pack_lc5_cohort44([0] * 12, 0xFFFF, 0, 1, False, 1, 0, 0)
        # Slot nine and season 65,535 must remain distinct. Shared with the regional and W15 readers.
        values = [1, 2, 0x012345, 0, 0, 1, 256, 3, 0, 0, 8 * Q16, 0]
        self.assertEqual(pack_lc5_cohort44(values, 7, 255, 2, True, 65535, 0, 9).hex(),
                         "0100000200004523010000000000000100000001000300000000000000000000080000000700ff82ffff0900")
        for field, bad in ((0, [CAP_U24_MAX, 1] + [0] * 10), (0, [True] * 12), (1, False),
                           (2, -1), (2, 256), (3, 2.0), (4, 1), (5, 65536), (6, 1), (7, 10),
                           (7, -1), (7, True), (7, 65536)):
            args = [values, 7, 255, 2, True, 65535, 0, 9]
            args[field] = bad
            with self.assertRaises(ValueError):
                pack_lc5_cohort44(*args)

    def test_cold_bio_birth_golden_values(self):
        """The same three lives as `eval_cold_bio_chain` in polities_society_camp.rs."""
        seed = 0x5A99_410E_0007_4431
        for cid, h, home, occ, kin in (
            (42, 0xB46E_C5E8_F3EC_E91F, 31, 41, 947),
            (0x0100_0001, 0xD2C6_DCF5_22A5_42B6, 182, 2, 661),
            (0x8000_0001, 0x79D4_17C4_8B98_98B7, 183, 24, 610),
        ):
            self.assertEqual(splitmix64_hash(seed, cid, 0), h)
            self.assertEqual(ColdBioChain(seed).resolve(cid, 9), ColdBioState(cid, home, occ, kin, True, None))

    def test_cold_bio_rows_keep_32_bit_ids_apart_and_refuse_bad_rows(self):
        chain = ColdBioChain(7)
        # A 24-bit id field merged these: equal low 24 bits, equal low 15 bits, a Meso id and live-born ids.
        cids = [5, 5 + (1 << 15), 0x0100_0005, 0x8000_0005, 0xFFFF_FFFF]
        chain.append_event(0x8000_0005, 3, EVT_DEATH, 0)
        chain.append_event(0x0100_0005, 2, EVT_MOVE, 200)
        chain.append_event(0xFFFF_FFFF, 1, EVT_MARRY, 1023)
        for cid in cids:
            st, born = chain.resolve(cid, 9), chain.birth_identity(cid)
            self.assertEqual(st.alive, cid != 0x8000_0005, hex(cid))
            self.assertEqual(st.home_district, 200 if cid == 0x0100_0005 else born.home_district)
            self.assertEqual(st.kin_group, 1023 if cid == 0xFFFF_FFFF else born.kin_group)
        too_high = ((EVT_MOVE, 256), (EVT_JOB, 64), (EVT_MARRY, 1024), (EVT_DEATH, 1))
        for kind, target in (*too_high, (0, 0), (5, 0), (EVT_MOVE, -1)):
            with self.assertRaises(ValueError):
                chain.append_event(5, 1, kind, target)
        with self.assertRaises(ValueError):
            chain.append_event(1 << 32, 1, EVT_MOVE, 0)
        for bad in ((True, 1, EVT_MOVE, 0), (1, 65536, EVT_JOB, 0), (1, 0, True, 0), (1, 0, 1, False)):
            with self.assertRaises(ValueError):
                chain.append_event(*bad)
        self.assertEqual(chain.total_delta_bytes, 24)
        # A row with a reserved bit is refused when it is read.
        bad = ColdBioChain(7)
        bad.buckets[0] = [COLD_BIO_DELTA8_STRUCT.pack(5 | EVT_MOVE << 15 | 1 << 18, 1, 3)]
        with self.assertRaises(ValueError):
            bad.resolve(5, 9)

    def test_cold_bio_writer_keeps_one_row_a_key_and_none_after_a_death(self):
        chain = ColdBioChain(7)
        for epoch, kind, target in ((4, EVT_JOB, 3), (4, EVT_MOVE, 9), (6, EVT_MOVE, 11), (4, EVT_MOVE, 10)):
            chain.append_event(5, epoch, kind, target)
        self.assertEqual(chain.rows_of(5), [(4, EVT_MOVE, 10), (4, EVT_JOB, 3), (6, EVT_MOVE, 11)])
        chain.append_event(6, 1, EVT_MOVE, 2)
        chain.append_event(5, 5, EVT_DEATH, 0)
        self.assertEqual(chain.rows_of(5), [(4, EVT_MOVE, 10), (4, EVT_JOB, 3), (5, EVT_DEATH, 0)])
        self.assertEqual(chain.rows_of(6), [(1, EVT_MOVE, 2)], "the next citizen keeps its rows")
        for epoch in (5, 9):  # dead at that epoch
            chain.append_event(5, epoch, EVT_MOVE, 12)
        self.assertEqual(len(chain.rows_of(5)), 3)
        self.assertEqual(ColdBioChain.load(7, chain.save()).save(), chain.save())
        # A lookup in a 32,768-citizen bucket needs at most 16 key comparisons.
        dense = ColdBioChain(7)
        dense.buckets[0] = [COLD_BIO_DELTA8_STRUCT.pack(k | EVT_JOB << 15, 3, k & 63)
                            for k in range(1 << 15)]
        with mock.patch.object(ColdBioChain, "_row_key", wraps=ColdBioChain._row_key) as probe:
            self.assertEqual(dense.resolve(217, 3).occupation, 217 & 63)
            self.assertLessEqual(probe.call_count, 16)

    def test_cold_bio_load_refuses_damage_at_a_small_cost(self):
        chain = ColdBioChain(7)
        for cid, epoch, kind, target in (
            (5, 2, EVT_MOVE, 200), (5, 2, EVT_JOB, 9), (9, 3, EVT_DEATH, 0),
            ((1 << 15) + 5, 1, EVT_MARRY, 700), (0xFFFF_FFFF, 1, EVT_MOVE, 3), (0xFFFF_FFFF, 4, EVT_DEATH, 0),
        ):
            chain.append_event(cid, epoch, kind, target)
        good = chain.save()
        self.assertEqual((len(good), sorted(chain.buckets)), (3 * 8 + 6 * 8, [0, 1, 0x1FFFF]))
        self.assertEqual(ColdBioChain.load(7, good).buckets, chain.buckets)
        self.assertEqual(ColdBioChain.load(7, b"").buckets, {})

        accepted = 0
        tracemalloc.start()
        try:
            for bit in range(8 * len(good)):
                bad = bytearray(good)
                bad[bit >> 3] ^= 1 << (bit & 7)
                try:
                    loaded = ColdBioChain.load(7, bytes(bad))
                except ValueError:
                    continue
                accepted += 1  # another legal value, such as another epoch: the rows carry no hash
                self.assertEqual(loaded.save(), bytes(bad), f"bit {bit}")
            self.assertLess(tracemalloc.get_traced_memory()[1], 1 << 20)
        finally:
            tracemalloc.stop()
        self.assertGreater(accepted, 0)
        # Only a cut between two buckets leaves a whole save.
        ends = {0, 32, 48, 72}
        for cut in range(len(good) + 1):
            if cut in ends:
                self.assertEqual(ColdBioChain.load(7, good[:cut]).save(), good[:cut])
            else:
                with self.assertRaises(ValueError, msg=f"cut to {cut} B"):
                    ColdBioChain.load(7, good[:cut])

        head, row = COLD_BIO_BUCKET_STRUCT.pack, lambda local, epoch, kind, target=0: COLD_BIO_DELTA8_STRUCT.pack(
            local | kind << 15, epoch, target)
        one = row(5, 2, EVT_MOVE, 3)
        with mock.patch.object(ColdBioChain, "_row_key", side_effect=AssertionError("read a row")):
            for bad, why in (
                (head(0, 0), "no rows"),
                (head(0, 2) + one, "more rows"),
                (head(0, 1 << 20 | 1) + one, "more rows"),
                (head(0, 0xFFFF_FFFF) + one, "more rows"),
                (head(0, 1) + one[:5], "more rows"),
                (head(1 << 17, 1) + one, "past the last id"),
                (head(0, 1)[:4], "cut off"),
            ):
                with self.assertRaisesRegex(ValueError, why):
                    ColdBioChain.load(7, bad)
        for bad, why in (
            (head(0, 1) + one + b"\0" * 4, "cut off"),
            (head(3, 1) + one + head(3, 1) + one, "do not rise"),
            (head(3, 1) + one + head(2, 1) + one, "do not rise"),
            (head(0, 2) + one + one, "rows do not rise"),
            (head(0, 2) + one + row(5, 2, EVT_MOVE, 4), "rows do not rise"),
            (head(0, 2) + row(5, 2, EVT_JOB, 3) + one, "rows do not rise"),
            (head(0, 2) + row(6, 1, EVT_MOVE) + one, "rows do not rise"),
            (head(0, 2) + row(5, 1, EVT_DEATH) + one, "after a death"),
            (head(0, 1) + row(5, 1, EVT_DEATH, 1), "bad target"),
            (head(0, 1) + row(5, 1, 5), "unknown kind"),
            (head(0, 1) + row(5, 1, EVT_MOVE | 1 << 3, 3), "reserved bit"),
        ):
            with self.assertRaisesRegex(ValueError, why):
                ColdBioChain.load(7, bad)

    def test_markovian_cold_bio_chain_s110_determinism_and_continuity(self):
        self.assertEqual(COLD_BIO_DELTA8_STRUCT.size, 8)
        seed = 0x5A99_410E_D440_0110
        chain = ColdBioChain(seed)

        # 1,000 cold residents over 20 epochs (~300h generational soak): city, Meso and live-born ids.
        # Each epoch 4 of 256 draws are an event, so about 27% of the residents have one.
        cids = list(range(1, 601)) + list(range(0x8000_0000, 0x8000_0000 + 200)) + list(range(1 << 24, (1 << 24) + 200))
        last: dict[tuple[int, int], int] = {}
        dead_cids: dict[int, int] = {}
        kinds = {0: (EVT_MOVE, 0xFF), 1: (EVT_JOB, 0x3F), 2: (EVT_DEATH, 0), 3: (EVT_MARRY, 0x3FF)}
        for epoch in range(1, 21):
            for cid in cids:
                h = splitmix64_hash(seed, cid, epoch)
                if (h & 0xFF) in kinds:
                    kind, mask = kinds[h & 0xFF]
                    target = (h >> 8) & mask
                    chain.append_event(cid, epoch, kind, target)
                    if cid not in dead_cids:
                        last[cid, kind] = target
                        if kind == EVT_DEATH:
                            dead_cids[cid] = epoch
        self.assertEqual({kind for _, kind in last}, {EVT_MOVE, EVT_JOB, EVT_MARRY, EVT_DEATH})

        # Attempt illegal post-mortem move/resurrection on every dead citizen (must be ignored!)
        for cid, d_ep in dead_cids.items():
            chain.append_event(cid, d_ep + 1, EVT_MOVE, 99)

        # A reload sees only the packed bytes.
        saved = chain.save()
        loaded = ColdBioChain.load(seed, saved)
        self.assertEqual(loaded.save(), saved)

        unchanged_count = 0
        for cid in cids:
            st, born = chain.resolve(cid, 25), chain.birth_identity(cid)
            for epoch in (0, 7, 20, 25):
                self.assertEqual(loaded.resolve(cid, epoch), chain.resolve(cid, epoch), f"reload changed cid={cid}")

            if not chain.rows_of(cid):
                unchanged_count += 1
                # Unchanged residents MUST retain 100% identical identity across all epochs at 0 B cost
                self.assertEqual(chain.resolve(cid, 0), st)
                self.assertEqual(chain.resolve(cid, 10), st)
                self.assertEqual(chain.resolve(cid, 20), st)

            self.assertEqual(st.home_district, last.get((cid, EVT_MOVE), born.home_district))
            self.assertEqual(st.occupation, last.get((cid, EVT_JOB), born.occupation))
            self.assertEqual(st.kin_group, last.get((cid, EVT_MARRY), born.kin_group))
            self.assertEqual((st.alive, st.death_epoch), (cid not in dead_cids, dead_cids.get(cid)))
            if cid in dead_cids:
                # State frozen permanently after death epoch
                self.assertEqual(chain.resolve(cid, dead_cids[cid]), st)

        self.assertGreater(unchanged_count, 700, "majority of cold citizens should cost 0 B delta storage")
        self.assertGreater(len(dead_cids), 10)
        self.assertLess(chain.total_delta_bytes, 4096, "sparse 8 B life deltas must stay tiny")


if __name__ == "__main__":
    unittest.main()
