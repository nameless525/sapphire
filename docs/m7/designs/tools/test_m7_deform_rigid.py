"""D4 exact integer-grid reader. Same L22 inputs as test_m7_deform_dense."""
from copy import copy
from pathlib import Path
import random
import struct
import sys
import unittest

if sys.flags.isolated and not __package__:
    sys.path.append(str(Path(__file__).resolve().parent))
if __package__:
    from . import test_m7_deform_dense as control
    from .test_m7_skinning import pack_velocity
else:
    import test_m7_deform_dense as control
    from test_m7_skinning import pack_velocity

d = control.d
N = 1344
C = range(d.C_FIRST, d.C_FIRST + len(d.C_BLOCKS))
ROW = struct.Struct("<4I4f3f5I")
POSITIONS = struct.Struct("<1344I")
STEP, SCALE = 2**-12, 1/16
# Fixture flags. Allocate a reflected discriminator before enabling in an engine.
VALID, GRID = 1, 2


def template(patches):
    """Cook only these two ordered patches. Retain the first packed position + shade."""
    if type(patches) is not tuple or len(patches) != 2:
        raise ValueError("source count")
    for part, pair in enumerate(patches):
        if (type(pair) is not tuple or len(pair) != 2 or any(type(p) is not bytes for p in pair)
                or pair[1] != bytes(2*N)
                or pair[0] != POSITIONS.pack(*(i%42 | (i//42 << 10) | ((1+part) << 21)
                                              for i in range(N)))):
            raise ValueError("source order, position or normal")
    return b"".join(patches[0])


SOURCES = tuple(tuple(d._c_planes(p, d.LocalSample(17, 0, 0))[:2]) for p in (0, 1))
BODY = template(SOURCES)


def layout(compact):
    """Rebuild the same mixed placement. Optional mode overlays the first private C span."""
    cursor = d.ALIGNMENT
    out = []
    for i, r in enumerate(d._Placement(True, limit=0).ranges):
        if i == C.start:
            base = cursor
        if compact and i in C:
            out.append(None)
            if i == C.start:
                cursor += len(BODY)
            continue
        size = r.end-r.start - (0 if r.pairs else d.HEADER.size)
        out.append(r._replace(start=cursor, end=cursor+size))
        cursor += size
    return tuple(out), base, cursor + d.PRESSURE


def descriptor(part, sample, offset, grid):
    """Tag before interpreting the last two fields. Absolute words on ordinary jobs."""
    pos = offset // 4
    if grid:
        adjust = (sample.current_y << 10) | (part << 21)
        motion = pack_velocity((0, (sample.current_y-sample.held_y)*STEP, 0), SCALE, (4, 5, 4), 3)
    else:
        adjust = motion = pos + 3*N//2
    return ROW.pack(part*N, N, pos, VALID | (GRID if grid else 0), 0, 0, 0, SCALE,
                    STEP, STEP, STEP, 0, pos, pos+N, adjust, motion)


def read(pool, index):
    """CPU equivalent of the tagged draw pull, after validating the two pinned mirrors."""
    if pool.reader is None or type(index) is not int or index not in C:
        raise ValueError("no reader")
    j = index-C.start
    actor, part = d.C_BLOCKS[j]
    start = j*ROW.size
    row = pool.draw[start:start+ROW.size]
    offset = pool.base if pool.grid else pool.ranges[index].start
    if (row != pool.compute[start:start+ROW.size] or
            row != descriptor(part, pool.pending[actor-9], offset, pool.grid)):
        raise ValueError("descriptor mismatch")
    fields = ROW.unpack(row)
    pos, shade, extra, vel = fields[-4:]
    if fields[3] & GRID:
        p = POSITIONS.pack(*(word+extra for word in POSITIONS.unpack_from(pool.data, 4*pos)))
        v = struct.pack("<H", vel)*N
    else:
        p = pool.data[4*pos:4*shade]
        v = pool.data[4*vel:4*vel+2*N]
    return p + pool.data[4*shade:4*shade+2*N] + v


class RigidCut:
    """Single retired generation. A separately authorized compact cook may omit private C."""
    def __init__(self, held, *, compact=False, limit=d.LIMIT):
        if (type(compact) is not bool or type(limit) is not int or type(held) is not tuple
                or len(held) != 51 or any(type(y) is not int or not 0 <= y <= 2016 for y in held)):
            raise ValueError("initial history or placement")
        self.compact, self.held = compact, held
        self.ranges, self.base, size = layout(compact)
        if size > min(limit, d.LIMIT):
            raise BufferError("no backing")
        self.data = bytearray(d.POISON)*size
        for r in self.ranges:
            if r and r.pairs:
                d.HEADER.pack_into(self.data, r.start, r.n, r.pairs, r.width, 3)
        self.reader = self.pending = self.draw = self.compute = None
        self.grid = False

    def _preflight(self, samples, seed, birth):
        if (type(samples) is not tuple or len(samples) != 51 or type(seed) is not int
                or type(birth) is not bool or type(self.held) is not tuple or len(self.held) != 51):
            raise ValueError("invalid snapshot")
        for s, held in zip(samples, self.held):
            if (type(s) is not d.LocalSample or len(s) != 3 or any(type(v) is not int for v in s)
                    or type(held) is not int or not 0 <= held <= 2016
                    or not 0 < s.revision < 1 << 64 or s.held_y != held
                    or not 0 <= s.current_y <= 2016 or abs(s.current_y-held) > 256):
                raise ValueError("sample or predecessor")
        if type(self.compact) is not bool or type(self.grid) is not bool:
            raise ValueError("placement selector")
        expected, base, size = layout(self.compact)
        if (type(self.base) is not int or self.base != base or type(self.data) is not bytearray
                or len(self.data) != size or type(self.ranges) is not tuple
                or len(self.ranges) != len(expected)):
            raise ValueError("range drift")
        # Tuple equality alone admits float offsets and integer flag aliases.
        for r, target in zip(self.ranges, expected):
            if type(r) is not type(target):
                raise ValueError("range type")
            if r is None:
                continue
            if (len(r) != len(target) or any(type(x) is not type(y) for x, y in zip(r, target))
                    or r != target):
                raise ValueError("range drift")
            if r.pairs and d.HEADER.unpack_from(self.data, r.start) != (r.n, r.pairs, r.width, 3):
                raise ValueError("stale header")

    def submit(self, samples, seed, *, birth=False, enabled=True):
        if self.reader is not None:
            raise BufferError("unretired reader")
        if type(enabled) is not bool:
            raise ValueError("invalid selector")
        self._preflight(samples, seed, birth)
        # Only revision 17 carries the cook proof in this closed fixture.
        grid = enabled and all(s.revision == 17 for s in samples)
        if self.compact and not grid:
            raise BufferError("private placement required")
        if self.grid and memoryview(self.data)[self.base:self.base+len(BODY)] != BODY:
            raise ValueError("stale template")
        rows = b"".join(descriptor(part, samples[actor-9], self.base if grid else self.ranges[i].start, grid)
                        for i, (actor, part) in enumerate(d.C_BLOCKS, C.start))
        upload = 0
        if grid and not self.grid:
            upload = len(BODY)
            self.data[self.base:self.base+upload] = BODY
        rng = random.Random(seed)
        written = upload
        for i, r in enumerate(self.ranges):
            if i in C:
                if grid:
                    continue
                actor, part = d.C_BLOCKS[i-C.start]
                planes = d._c_planes(part, samples[actor-9])
            else:
                planes = d._inputs(rng, r.n, r.pairs, r.width, r.split, not (r.swap and birth))
            payload = d._store(planes, r.pairs, reserve_velocity=True)[d.HEADER.size:]
            start = r.start + (d.HEADER.size if r.pairs else 0)
            self.data[start:start+len(payload)] = payload
            written += len(payload)
        self.draw, self.compute = rows, memoryview(rows).tobytes()
        self.reader, self.pending, self.grid = object(), samples, grid
        return written, upload

    def retire(self, token, *, presented):
        # This oracle waits for BOTH final retirement and an explicit presentation outcome.
        if token is None or token is not self.reader or type(presented) is not bool:
            raise BufferError("stale retirement")
        if presented:
            self.held = tuple(s.current_y for s in self.pending)
        self.reader = self.pending = self.draw = self.compute = None


def prior(samples):
    return tuple(s.held_y for s in samples)


def replay(pool, samples, seed, **kwargs):
    """Independent private placement generates every word, even for elided writers."""
    private = d.DenseCut()
    before, written, _, _ = private.submit(samples, seed, birth=kwargs.get("birth", False), scratch=0)
    if before != written:
        raise AssertionError("private writer was elided")
    after, upload = pool.submit(samples, seed, **kwargs)
    for i, p in enumerate(private.ranges):
        if i in C:
            actual = read(pool, i)
        else:
            r = pool.ranges[i]
            actual = pool.data[r.start:r.end]
        valid = p.end - p.start - (2*p.n if kwargs.get("birth", False) and p.swap else 0)
        if actual[:valid] != private.data[p.start:p.start+valid]:
            raise AssertionError(f"draw mismatch at range {i}")
    return before, after, upload


class ExactGrid(unittest.TestCase):
    def test_full_roster_and_capacity(self):
        samples = control.roster(92, 4)
        self.assertEqual((len(BODY), ROW.size, len(C)), (8064, 64, 88))
        for compact, size in ((False, 3388088), (True, 2449976)):
            pool = RigidCut(prior(samples), compact=compact, limit=size)
            self.assertEqual(len(pool.data), size)
            with self.assertRaises(BufferError):
                RigidCut(prior(samples), compact=compact, limit=size-1)
            self.assertEqual(replay(pool, samples, 92, birth=True), (3059840, 2121728, 8064))
            self.assertEqual(len(pool.draw)+len(pool.compute), 11264)
            for j in (9, 10):
                end = pool.ranges[j].end
                self.assertEqual(pool.data[end-96000:end], d.POISON*96000)
            pool.retire(pool.reader, presented=True)
            for tick in (94, 96):
                self.assertEqual(replay(pool, control.roster(tick, 4), tick), (3251840, 2305664, 0))
                pool.retire(pool.reader, presented=True)

    def test_distinct_poses_and_boundary_motion(self):
        for row in (control.distinct_history(), control.roster(1500, 51),
                    tuple(d.LocalSample(17, 0, 256) if i%2 else d.LocalSample(17, 2016, 1760)
                          for i in range(51))):
            pool = RigidCut(prior(row), compact=True)
            self.assertEqual(replay(pool, row, 1), (3251840, 2313728, 8064))
            pool.retire(pool.reader, presented=False)
            changed = tuple(s._replace(current_y=s.held_y) for s in row)
            self.assertEqual(replay(pool, changed, 2), (3251840, 2305664, 0))
        for delta in range(-256, 257):
            sample = d.LocalSample(17, 512+delta, 512)
            code = ROW.unpack(descriptor(1, sample, 0, True))[-1]
            self.assertEqual(struct.pack("<H", code)*N, d._c_planes(1, sample)[3])

    def test_revision_miss_disabled_and_reentry(self):
        row = control.roster(150, 51)
        # Independent storage required if any source loses authorization.
        different = row[:-1]+(row[-1]._replace(revision=18),)
        for compact in (False, True):
            pool = RigidCut(prior(row), compact=compact)
            self.assertEqual(replay(pool, row, 3), (3251840, 2313728, 8064))
            pool.retire(pool.reader, presented=False)
            for samples, enabled in ((different, True), (row, False)):
                if compact:
                    before = bytes(pool.data)
                    with self.assertRaises(BufferError):
                        pool.submit(samples, 4, enabled=enabled)
                    self.assertEqual(pool.data, before)
                else:
                    self.assertEqual(replay(pool, samples, 4, enabled=enabled), (3251840, 3251840, 0))
                    pool.retire(pool.reader, presented=False)
            self.assertEqual(replay(pool, row, 5), (3251840, 2305664, 0) if compact else
                             (3251840, 2313728, 8064))

    def test_loss_repair_and_descriptor_mismatch(self):
        accepted = control.roster(110, 4)
        pool = RigidCut(prior(accepted))
        pool.submit(accepted, 1)
        old = pool.reader
        pool.retire(old, presented=True)
        lost = control.roster(112, 4)
        pool.submit(lost, 2)
        retry = tuple(s._replace(current_y=120) for s in lost)
        stale = control.roster(114, 4)
        with self.assertRaises(BufferError):
            pool.submit(retry, 3)
        with self.assertRaises(BufferError):
            pool.retire(old, presented=True)
        pool.retire(pool.reader, presented=False)
        before = bytes(pool.data)
        for bad in (stale, retry[:-1]+(lost[-1]._replace(current_y=True),),
                    retry[:-1]+(lost[-1]._replace(current_y=2017),),
                    retry[:-1]+(lost[-1]._replace(current_y=370),)):
            with self.assertRaises(ValueError):
                pool.submit(bad, 3)
            self.assertEqual(pool.data, before)
        self.assertEqual(replay(pool, retry, 3), (3251840, 2305664, 0))
        restored = RigidCut(pool.held)
        self.assertEqual(replay(restored, retry, 3), (3251840, 2313728, 8064))
        with self.assertRaises(BufferError):
            restored.retire(pool.reader, presented=True)
        for i in C:
            self.assertEqual(read(pool, i), read(restored, i))
        saved = pool.draw
        for field in range(0, ROW.size, 4):
            at = len(saved)-ROW.size+field
            pool.draw = saved[:at]+bytes([saved[at]^1])+saved[at+1:]
            for pool.compute in (saved, pool.draw):
                with self.assertRaises(ValueError):
                    read(pool, C.stop-1)

    def test_stale_or_edited_payload(self):
        for part in range(2):
            for plane in range(2):
                pair = list(SOURCES[part])
                pair[plane] = pair[plane][:-1]+bytes([pair[plane][-1]^1])
                changed = list(SOURCES)
                changed[part] = tuple(pair)
                with self.assertRaises(ValueError):
                    template(tuple(changed))
        row = control.roster(211, 4)
        pool = RigidCut(prior(row))
        pool.submit(row, 1)
        pool.retire(pool.reader, presented=False)
        for at in (pool.base+len(BODY)-1, pool.ranges[5].start):
            pool.data[at] ^= 1
            before = bytes(pool.data)
            with self.assertRaises(ValueError):
                pool.submit(row, 2)
            self.assertEqual(pool.data, before)
            pool.data[at] ^= 1


def replay_per_actor(pool, samples, seed, **kwargs):
    """Independent private emission oracle for PerActorCut (pulls every C draw from BODY + descriptor)."""
    private = d.DenseCut()
    before, written, _, _ = private.submit(samples, seed, birth=kwargs.get("birth", False), scratch=0)
    if before != written:
        raise AssertionError("private writer was elided")
    after, upload = pool.submit(samples, seed, **kwargs)
    for i, p in enumerate(private.ranges):
        if i in C:
            actual = pool.pull(i)
        else:
            r = pool.ranges[i]
            actual = pool.data[r.start:r.end]
        valid = p.end - p.start - (2 * p.n if kwargs.get("birth", False) and p.swap else 0)
        if actual[:valid] != private.data[p.start:p.start + valid]:
            raise AssertionError(f"per-actor draw mismatch at range {i}")
    return before, after, upload


def comparison_rows():
    initial = control.roster(93, 4)
    pool = RigidCut(prior(initial))
    gpu_pool = d.GpuPullPlacement(True)
    yield ("D4 L22 locked rigid placement", "reserved bytes", len(pool.data),
           gpu_pool.reserved,
           "Private materialized spans vs unadopted GPU-pull experiment placement (welded cloth planes + SkinWord4V2 TRS bone palettes for Hero/Wide/Swap/AB + rigid C template).")
    for name, row in (("four pose pairs", initial), ("distinct histories", control.distinct_history())):
        previous = tuple(d.LocalSample(17, s.held_y, s.held_y - 1) for s in row)
        pool = PerActorCut(prior(previous))
        cold = replay_per_actor(pool, previous, 93)
        pool.retire(pool.reader, presented=True)
        before, warm, _ = replay_per_actor(pool, row, 94)
        if cold != (before, warm + len(BODY), len(BODY)):
            raise AssertionError("cold template cost")
        _, gpu_written = gpu_pool.submit(random.Random(94), False)
        yield ("D4 L22 grid " + name, "plane bytes written", before, gpu_written,
               f"Materialized planes vs unadopted GPU-pull experiment (welded cloth planes + SkinWord4V2 TRS palettes + C BODY descriptor pull; C-only warm verified at {warm:,} B).")
    changed = initial[:-1] + (initial[-1]._replace(revision=18),)
    previous_miss = tuple(d.LocalSample(s.revision, s.held_y, s.held_y - 1) for s in changed)
    pool = PerActorCut(prior(previous_miss))
    cold_miss = replay_per_actor(pool, previous_miss, 94)
    pool.retire(pool.reader, presented=True)
    before, warm_miss, _ = replay_per_actor(pool, changed, 95)
    _, gpu_miss = gpu_pool.submit(random.Random(95), False, revision_miss_spans=1)
    yield ("D4 L22 grid revision miss", "plane bytes written", before, gpu_miss,
           f"Unadopted GPU-pull experiment with per-actor rigid fallback: one unqualified actor materializes its 10,752 B plane while 50/51 C + all non-cloth spans stay GPU-pulled (C-only warm {warm_miss:,} B).")


class PerActorCut(RigidCut):
    """Optional placement only. Keep a retired template while its host still qualifies."""
    anchor = None

    def submit(self, samples, seed, *, birth=False):
        if self.reader is not None or self.compact:
            raise BufferError("need retired private placement")
        self._preflight(samples, seed, birth)
        anchor = None
        if self.anchor is not None:
            if type(self.anchor) is not int or self.anchor not in C:
                raise ValueError("template address")
            actor, part = d.C_BLOCKS[self.anchor-C.start]
            old = self.ranges[self.anchor].start
            if part or memoryview(self.data)[old:old+len(BODY)] != BODY:
                raise ValueError("stale template")
            if samples[actor-9].revision == 17:
                anchor = self.anchor

        rows = bytearray(len(C)*ROW.size)
        for i, (actor, part) in enumerate(d.C_BLOCKS, C.start):
            sample = samples[actor-9]
            grid = sample.revision == 17
            if grid and anchor is None:
                anchor = i
            offset = self.ranges[anchor if grid else i].start
            start = (i-C.start)*ROW.size
            rows[start:start+ROW.size] = descriptor(part, sample, offset, grid)
        draw, compute = bytes(rows), bytes(rows)
        del rows
        upload = 0
        if anchor is not None and self.anchor != anchor:
            start = self.ranges[anchor].start
            upload = len(BODY)
            self.data[start:start+upload] = BODY
        written = upload
        rng = random.Random(seed)
        for i, r in enumerate(self.ranges):
            if i in C:
                actor, part = d.C_BLOCKS[i-C.start]
                sample = samples[actor-9]
                if sample.revision == 17:
                    continue
                planes = d._c_planes(part, sample)
            else:
                planes = d._inputs(rng, r.n, r.pairs, r.width, r.split, not (r.swap and birth))
            payload = d._store(planes, r.pairs, reserve_velocity=True)[d.HEADER.size:]
            start = r.start + (d.HEADER.size if r.pairs else 0)
            self.data[start:start+len(payload)] = payload
            written += len(payload)
        self.draw, self.compute = draw, compute
        self.anchor, self.pending, self.reader = anchor, samples, object()
        return written, upload

    def pull(self, i):
        if self.reader is None or type(i) is not int or i not in C:
            raise ValueError("no reader")
        # Supply the existing reader with this owner's expected mode, never the wire tag.
        view = copy(self)
        view.grid = self.pending[d.C_BLOCKS[i-C.start][0]-9].revision == 17
        if view.grid:
            view.base = self.ranges[self.anchor].start
        return read(view, i)


class PerActorFallback(unittest.TestCase):
    def test_reject_equal_layout_aliases_and_malformed_samples_before_writing(self):
        row = control.roster(93, 4)
        for cls, compact in ((RigidCut, False), (RigidCut, True), (PerActorCut, False)):
            pool = cls(prior(row), compact=compact)
            pool.submit(row, 1)
            pool.retire(pool.reader, presented=False)
            before = bytes(pool.data)
            ranges = pool.ranges
            r = ranges[-1]  # Non-C tail, written after all optional blocks.
            for alias in (r._replace(start=float(r.start)), r._replace(swap=0), tuple(r)):
                pool.ranges = ranges[:-1] + (alias,)
                self.assertEqual(pool.ranges, ranges)
                with self.assertRaises(ValueError):
                    pool.submit(row, 2)
                self.assertEqual(pool.data, before)
            pool.ranges = ranges
            for fields in (row[-1][:-1], (*row[-1], 0)):
                bad = tuple.__new__(d.LocalSample, fields)
                with self.assertRaises(ValueError):
                    pool.submit(row[:-1]+(bad,), 2)
                self.assertEqual(pool.data, before)
            self.assertIsNone(pool.reader)
            self.assertIsNone(pool.pending)
            self.assertEqual(pool.held, prior(row))
            self.assertEqual(pool.submit(row, 2), (2305664, 0))

    def compare(self, old, pool, samples, seed, *, birth=False):
        # The old selector itself replays against independent full private emission.
        self.assertEqual(old.held, pool.held)
        _, baseline, _ = replay(old, samples, seed, birth=birth)
        written, upload = pool.submit(samples, seed, birth=birth)
        for i, r in enumerate(pool.ranges):
            if i in C:
                self.assertEqual(pool.pull(i), read(old, i))
            else:
                end = r.end - (2*r.n if birth and r.swap else 0)
                self.assertEqual(pool.data[r.start:end], old.data[r.start:end])
        return baseline, written, upload

    def test_final_revision_miss_and_unrelated_histories(self):
        for row in (control.roster(93, 4), control.distinct_history()):
            samples = row[:-1]+(row[-1]._replace(revision=18),)
            old = RigidCut(prior(samples))
            pool = PerActorCut(prior(samples), limit=3388088)
            self.assertEqual(self.compare(old, pool, samples, 95), (3251840, 2324480, 8064))
            self.assertEqual(pool.anchor, C.start)
            old.retire(old.reader, presented=True)
            pool.retire(pool.reader, presented=True)
            moved = tuple(s._replace(current_y=s.current_y+2, held_y=s.current_y) for s in samples)
            self.assertEqual(self.compare(old, pool, moved, 96), (3251840, 2316416, 0))
        with self.assertRaises(BufferError):
            PerActorCut(prior(samples), limit=3388087)

    def test_relocation_loss_and_full_fallback(self):
        row = control.roster(150, 51)
        old = RigidCut(prior(row))
        pool = PerActorCut(prior(row))
        private = tuple(s._replace(revision=18) for s in row)
        mixed = tuple(private[i] if i%2 else s for i, s in enumerate(row))
        for samples, costs in (
                (row, (2313728, 2313728, 8064)), (row, (2305664, 2305664, 0)),
                (private[:1]+row[1:], (3251840, 2335232, 8064)),
                (row, (2313728, 2305664, 0)),
                (private[:22]+row[22:], (3251840, 2786816, 8064)),
                (private[:-1]+row[-1:], (3251840, 3249152, 8064)),
                (private, (3251840, 3251840, 0)),
                (mixed, (3251840, 2776064, 8064)),
                (row, (2313728, 2305664, 0))):
            self.assertEqual(self.compare(old, pool, samples, 7), costs)
            token = pool.reader
            with self.assertRaises(BufferError):
                pool.submit(row, 2)
            old.retire(old.reader, presented=False)
            pool.retire(token, presented=False)
            self.assertEqual(pool.held, prior(row))
        with self.assertRaises(BufferError):
            pool.retire(token, presented=True)

    def test_reject_corruption_before_relocating(self):
        row = control.roster(93, 4)
        samples = (row[0]._replace(revision=18),)+row[1:]
        old = RigidCut(prior(row))
        pool = PerActorCut(prior(row))
        self.assertEqual(self.compare(old, pool, samples, 1, birth=True), (3059840, 2143232, 8064))
        self.assertEqual(pool.anchor, C.start+2)
        for i in (9, 10):
            end = pool.ranges[i].end
            self.assertEqual(pool.data[end-96000:end], d.POISON*96000)
        for i in (C.start, C.stop-1):
            at = (i-C.start)*ROW.size+12
            saved = pool.draw
            pool.draw = pool.compute = saved[:at]+bytes([saved[at]^GRID])+saved[at+1:]
            with self.assertRaises(ValueError):
                pool.pull(i)
            pool.draw = pool.compute = saved
        pool.retire(pool.reader, presented=False)
        with self.assertRaises(BufferError):
            PerActorCut(prior(row), compact=True).submit(row, 2)
        for at in (pool.ranges[pool.anchor].start+len(BODY)-1, pool.ranges[5].start):
            pool.data[at] ^= 1
            before = bytes(pool.data)
            with self.assertRaises(ValueError):
                pool.submit(row, 2)
            self.assertEqual(pool.data, before)
            pool.data[at] ^= 1
        for bad in (dict(held_y=0), dict(revision=False), dict(current_y=2017)):
            before = bytes(pool.data)
            with self.assertRaises(ValueError):
                pool.submit(row[:-1]+(row[-1]._replace(**bad),), 2)
            self.assertEqual(pool.data, before)


if __name__ == "__main__":
    unittest.main()
