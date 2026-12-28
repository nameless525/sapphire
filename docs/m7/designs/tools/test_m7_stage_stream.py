"""D43 PX2. Compare two private landing buffers for one ordered producer."""
import sys
import tracemalloc
import unittest
from fractions import Fraction
from functools import partial
from itertools import zip_longest
from math import gcd
from pathlib import Path
from struct import Struct
from typing import NamedTuple

if __package__:
    from . import test_m7_audio_plants as ref
    from . import test_m7_carrier as carrier
    from .test_m7_transition_owner import Player
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_audio_plants as ref
    import test_m7_carrier as carrier
    from test_m7_transition_owner import Player


RUN = Struct("<10QqII")  # pinned context, first loop, exclusive end, reserved
WORD = Struct("<Q")


def extent(count, runs):
    # Same counts, cursors, cues, deadlines, voices and status bytes as PX2.
    common = (ref.extent(count, runs, True) - ref.align(count * ref.ROW.size)
              - ref.align(runs * ref.SCOPE.size))
    return common + ref.align(count * WORD.size) + ref.align(runs * RUN.size)


def grid(width, a, b, n):
    """Return a shared reduced numerator origin, stride and denominator."""
    if (any(type(x) is not int for x in (width, a, b, n))
            or not width > 0 or not 0 <= a < b <= n):
        raise ValueError("expected a positive owner span")
    start, step, den = a * width, b - a, n * width
    scale = gcd(start, step, den)
    if den // scale > ref.MAX or b * width // scale > 65535:
        raise ValueError("requires wider clock fields")
    return start // scale, step // scale, den // scale


def encode(rows, count, runs, available, bounds=(-8192, 8191)):
    """Model a private write into prequalified capacity. Publish only on success."""
    if (type(count) is not int or not 0 <= count < 2**32 or
            type(runs) is not int or not 0 <= runs <= 256 or
            type(available) is not int or available < ref.align(extent(count, runs), ref.PAGE)):
        raise BufferError("landing reservation")
    table, body = bytearray(), bytearray()
    previous = None
    for i, (s, p) in enumerate(rows):
        if i >= count:
            raise BufferError("landing count")
        ref.validate(s, p)
        if s != previous:
            if previous is not None:
                table.extend(RUN.pack(*previous, base, i, 0))
            if len(table) == runs * RUN.size:
                raise BufferError("run count")
            previous, base = s, p.loop
        delta = p.loop - base
        if not -8192 <= delta <= 8191 or not bounds[0] <= delta <= bounds[1]:
            raise ValueError("requires full loops")
        body.extend(WORD.pack(p.numerator | p.sample << 16 | p.marker << 26
                              | p.foot << 42 | p.surface << 46 | (delta & 16383) << 50))
    if previous is not None:
        table.extend(RUN.pack(*previous, base, len(body) // WORD.size, 0))
    return bytes(table), bytes(body)


def walk(table, body):
    """Walk the immutable producer stream before the D11 merge."""
    if len(table) % RUN.size or len(table) > 256 * RUN.size or len(body) % WORD.size:
        raise ValueError("landing extent")
    start = 0
    for *fields, base, end, reserved in RUN.iter_unpack(table):
        if reserved or not start < end <= len(body) // WORD.size:
            raise ValueError("run extent")
        scope = ref.Scope(*fields)
        for i in range(start, end):
            word, = WORD.unpack_from(body, i * WORD.size)
            delta = (word >> 50) - ((word >> 63) << 14)
            if i == start and delta:
                raise ValueError("wrong first loop")
            yield scope, ref.Landing(base + delta, word & 65535, word >> 16 & 1023,
                                     word >> 26 & 65535, word >> 42 & 15, word >> 46 & 15)
        start = end
    if start * WORD.size != len(body):
        raise ValueError("trailing landings")


def decode(table, body):
    return ref.verified(walk, table, body)


def prepare(rows, count, runs, available, bounds=None):
    """Choose from admitted maxima before consuming any producer input."""
    if (type(count) is not int or not 0 <= count < 2**32
            or type(runs) is not int or not 0 <= runs <= 256):
        raise BufferError("wave reservation")
    fits = (type(bounds) is tuple and len(bounds) == 2
            and all(type(x) is int for x in bounds)
            and -8192 <= bounds[0] <= 0 <= bounds[1] <= 8191)
    if fits and ref.align(extent(count, runs), ref.PAGE) < ref.align(
            ref.extent(count, runs, True), ref.PAGE):
        return walk, encode(rows, count, runs, available, bounds)
    return ref.walk, ref.pack(rows, count, runs, available)


class Cursor:
    """One ordered producer in an otherwise empty D11 merge."""
    def __init__(self, ledger, reader, image, spans=5):
        if (type(spans) is not int or not 1 <= spans <= 5
                or ledger.next + spans * 800 > ref.MAX
                or ledger.now + spans * 800 - 1 + 3840 > ref.MAX):
            raise ValueError("mix horizon")
        self.ledger = ledger
        self.stop = ledger.next + spans * 800
        drain = self.stop - 800

        def owners(*buffers):
            # A fresh onset in the drain can round to the same sample as an
            # owed edge. Check the opening of each owner, not just the stamp.
            for s, p in reader(*buffers):
                if s.origin >= drain or (drain - s.origin) % 800:
                    raise ValueError("outside owner grid")
                yield s, p

        self.rows = ref.verified(owners, *image, window=(ledger.next, drain + 1))
        self.head = next(self.rows, None)

    def retire(self):
        self.rows.close()
        self.rows = self.head = None

    def span(self):
        if self.rows is None:
            raise ValueError("retired wave")
        while self.head is not None:
            s, p = self.head
            if s.origin + p.sample >= self.ledger.next + 800:
                break
            self.head = next(self.rows, None)
            yield s, p

    def pump(self, controls):
        if self.rows is None:
            raise ValueError("retired wave")
        if (type(controls) is not int or not 0 <= controls <= 4
                or self.ledger.next + controls * 800 > self.stop):
            raise ValueError("release budget")
        out = []
        for _ in range(controls):
            out.extend(self.ledger.release_verified(self.span()))
        return out


def decisions(rows):
    ledger = ref.Ledger(rows[0][0])
    out = []
    for _ in range(5):  # four controls and a final right-edge drain
        out.extend(ledger.release((s, p) for s, p in rows
                                  if ledger.next <= s.origin + p.sample < ledger.next + 800))
    assert len(out) == len(rows)
    return out


def cases():
    s, p = next(ref.wave(3202))
    yield "lone foot", [(s, p)], 1
    yield "twelve feet", list(ref.wave(384)), 9
    yield "rapid wraps", list(ref.wave(3202)), 9
    # Same four releases, but each positive owner interval has a single plant.
    churn = [(s._replace(origin=ref.BASE + c*800, control=c+1, interval=i, denominator=40),
              p._replace(loop=i + 40*c, numerator=i, sample=i*20))
             for c in range(4) for i in range(1, 41)]
    yield "one foot per interval", churn, 160


DELTA_SCOPE_FAST = Struct("<BBH")    # 0x80|ctrl_delta, flags, interval (4 B)
DELTA_SCOPE_GEN = Struct("<H")         # 10-bit changed-field mask (2 B) + 8 B per changed field
DELTA_RUN_META = Struct("<IIB")        # run_len: u32, step: u32, lane_flags: u8 (9 B)
DELTA_LANDING_FULL = Struct("<qHHHBB") # full landing (16 B)
DELTA_LANDING_COMP = Struct("<hH")     # loop_delta: i16, numerator: u16 (4 B)
RLE_SURFACE = Struct("<HB")            # run_len: u16, surface: u8 (3 B)


def _encode_scope_delta(buf, prev, cur, *, extra_flag=0):
    if prev is None:
        buf.extend(ref.SCOPE.pack(*cur))
        return
    ctrl_d = cur.control - prev.control
    if (0 <= ctrl_d <= 7
            and cur.origin - prev.origin == ctrl_d * 800
            and 0 <= cur.interval <= 65535
            and (cur.run, cur.roster, cur.actor, cur.generation, cur.clip, cur.denominator, cur.binding)
            == (prev.run, prev.roster, prev.actor, prev.generation, prev.clip, prev.denominator, prev.binding)):
        buf.extend(DELTA_SCOPE_FAST.pack(1 | (ctrl_d << 1) | (extra_flag << 4), 0, cur.interval))
        return
    mask = 0
    changed = []
    for idx, (a, b) in enumerate(zip(prev, cur)):
        if a != b:
            mask |= 1 << idx
            changed.append(b)
    buf.extend(DELTA_SCOPE_GEN.pack((mask << 1) | (extra_flag << 11)))
    for val in changed:
        buf.extend(WORD.pack(val))


def _decode_scope_delta(buf, pos, prev):
    """Read one scope change. Accept only the bytes that the encoder writes for it."""
    cur, extra, end = _read_scope_delta(buf, pos, prev)
    if prev is not None:
        expected = bytearray()
        _encode_scope_delta(expected, prev, cur, extra_flag=extra)
        if cur == prev or buf[pos:end] != expected:
            raise ValueError("non-canonical scope")
    return cur, extra, end


def _read_scope_delta(buf, pos, prev):
    if prev is None:
        if pos + ref.SCOPE.size > len(buf):
            raise ValueError("truncated scope")
        fields = ref.SCOPE.unpack_from(buf, pos)
        return ref.Scope(*fields), 0, pos + ref.SCOPE.size
    if pos >= len(buf):
        raise ValueError("truncated scope")
    if buf[pos] & 1:
        if pos + DELTA_SCOPE_FAST.size > len(buf):
            raise ValueError("truncated fast scope")
        b0, _, interval = DELTA_SCOPE_FAST.unpack_from(buf, pos)
        ctrl_d = (b0 >> 1) & 7
        extra = (b0 >> 4) & 0xF
        cur = prev._replace(control=prev.control + ctrl_d,
                            origin=prev.origin + ctrl_d * 800,
                            interval=interval)
        return cur, extra, pos + DELTA_SCOPE_FAST.size
    if pos + DELTA_SCOPE_GEN.size > len(buf):
        raise ValueError("truncated general scope")
    header, = DELTA_SCOPE_GEN.unpack_from(buf, pos)
    pos += DELTA_SCOPE_GEN.size
    mask = (header >> 1) & 0x3FF
    extra = (header >> 11) & 0xF
    vals = list(prev)
    for idx in range(10):
        if (mask >> idx) & 1:
            if pos + WORD.size > len(buf):
                raise ValueError("truncated scope field")
            vals[idx], = WORD.unpack_from(buf, pos)
            pos += WORD.size
    return ref.Scope(*vals), extra, pos


def _encode_surfaces(surfaces):
    if not surfaces:
        return b"\x00"
    rle = bytearray(b"\x01")  # mode 1 = RLE
    cur, run = surfaces[0], 1
    for s in surfaces[1:]:
        if s == cur and run < 65535:
            run += 1
        else:
            rle.extend(RLE_SURFACE.pack(run, cur))
            cur, run = s, 1
    rle.extend(RLE_SURFACE.pack(run, cur))
    nibble_len = 1 + (len(surfaces) + 1) // 2
    if len(rle) <= nibble_len:
        return bytes(rle)
    # Fallback mode 2 = 4-bit packed nibbles (strictly <= ceil(N/2)+1 B).
    out = bytearray(b"\x02")
    for i in range(0, len(surfaces), 2):
        lo = surfaces[i] & 0xF
        hi = (surfaces[i + 1] & 0xF) if i + 1 < len(surfaces) else 0
        out.append(lo | (hi << 4))
    return bytes(out)


def _decode_surfaces(buf, count):
    """The caller has checked count against the reservation of the wave."""
    out = _read_surfaces(buf, count)
    if _encode_surfaces(out) != buf:
        raise ValueError("non-canonical surfaces")
    return out


def _read_surfaces(buf, count):
    if not buf:
        raise ValueError("empty surface stream")
    mode = buf[0]
    if mode == 0:
        if count != 0 or len(buf) != 1:
            raise ValueError("bad empty surface stream")
        return []
    if mode == 1:
        out = []
        pos = 1
        while pos < len(buf):
            if pos + RLE_SURFACE.size > len(buf):
                raise ValueError("truncated surface RLE")
            run, surf = RLE_SURFACE.unpack_from(buf, pos)
            pos += RLE_SURFACE.size
            if not run or surf >= 16:
                raise ValueError("invalid surface RLE entry")
            if len(out) + run > count:
                raise ValueError("surface count overflow")
            out.extend([surf] * run)
        if len(out) != count:
            raise ValueError("surface count mismatch")
        return out
    if mode == 2:
        if len(buf) != 1 + (count + 1) // 2:
            raise ValueError("surface nibble length mismatch")
        out = []
        for i in range(count):
            byte = buf[1 + (i >> 1)]
            out.append((byte >> 4) if (i & 1) else (byte & 0xF))
        return out
    raise ValueError("unknown surface mode")


def _compactable(prev, p, denominator):
    """A single landing that repeats the last marker, foot and surface takes 4 B."""
    return (prev is not None
            and (p.marker, p.foot, p.surface) == (prev.marker, prev.foot, prev.surface)
            and -32768 <= p.loop - prev.loop <= 32767
            and p.sample == (800 * p.numerator) // denominator)


def encode_delta_stream(rows, count, runs, width=None):
    """Promote B07 CyclePlan + Delta-Scope header + gait RLE + adaptive singleton mode.

    Returns (mode, extent_bytes, table_bytes, body_bytes). Never exceeds ref.extent:
    falls back to full loops (mode='full') when full loops are smaller or equal.
    """
    rows = list(rows)
    if len(rows) > count:
        raise BufferError("landing count")
    for s, p in rows:
        ref.validate(s, p)
    common = (ref.extent(count, runs, True) - ref.align(count * ref.ROW.size)
              - ref.align(runs * ref.SCOPE.size))
    full_bytes = ref.extent(count, runs, True)
    if count <= 1 or not rows:
        pages = ref.align(full_bytes, ref.PAGE)
        return "full", full_bytes, *ref.pack(rows, count, runs, pages)

    # Group into contiguous scope runs.
    grouped = []
    for s, p in rows:
        if not grouped or grouped[-1][0] != s:
            grouped.append((s, [p]))
        else:
            grouped[-1][1].append(p)
    if len(grouped) > runs:
        raise BufferError("run count")

    # Try Mode 1: Delta-Scope + Repeating-Gait RLE (when width fits every run).
    best = None
    if width is not None and 1 <= width <= 12:
        try:
            table = bytearray(Struct("<BB").pack(1, width))
            prev_scope = None
            prev_lanes = None
            surfaces = []
            for s, ps in grouped:
                used = min(len(ps), width)
                lanes = []
                step = 0
                for idx, p in enumerate(ps):
                    if p.sample != (800 * p.numerator) // s.denominator:
                        raise ValueError("non-canonical sample")
                    turn, slot = divmod(idx, width)
                    if turn == 0:
                        lanes.append((p.loop, p.numerator, p.marker, p.foot))
                    else:
                        base, num, marker, foot = lanes[slot]
                        if idx == width:
                            step = p.numerator - num
                        if (step <= 0 or p.loop != base + turn
                                or p.numerator != num + turn * step
                                or p.marker != marker or p.foot != foot):
                            raise ValueError("broken gait cycle proof")
                    surfaces.append(p.surface)
                lanes_t = tuple(lanes)
                reuse = int(prev_lanes is not None and lanes_t == prev_lanes)
                _encode_scope_delta(table, prev_scope, s, extra_flag=reuse)
                table.extend(DELTA_RUN_META.pack(len(ps), step, used))
                if not reuse:
                    for lane in lanes_t:
                        table.extend(LANE.pack(*lane))
                    prev_lanes = lanes_t
                prev_scope = s
            body = _encode_surfaces(surfaces)
            ext = common + 128 + ref.align(len(table)) + ref.align(len(body))
            if ext < full_bytes:
                best = ("cycle_delta", ext, bytes(table), body)
        except ValueError:
            pass

    # Try Mode 2: Delta-Scope + Adaptive Singleton / Delta-Landing stream.
    # The first scope is stored whole and has no flag bits. The header holds its flag.
    table2 = bytearray(Struct("<BB").pack(2, 2 if len(grouped[0][1]) > 1 else 0))
    body2 = bytearray()
    prev_scope = None
    prev_p = None
    for s, ps in grouped:
        if len(ps) == 1:
            p = ps[0]
            can_compact = _compactable(prev_p, p, s.denominator)
            _encode_scope_delta(table2, prev_scope, s, extra_flag=1 if can_compact else 0)
            if can_compact:
                body2.extend(DELTA_LANDING_COMP.pack(p.loop - prev_p.loop, p.numerator))
            else:
                body2.extend(DELTA_LANDING_FULL.pack(p.loop, p.numerator, p.sample, p.marker, p.foot, p.surface))
            prev_p = p
        else:
            _encode_scope_delta(table2, prev_scope, s, extra_flag=2)
            table2.extend(Struct("<I").pack(len(ps)))
            for p in ps:
                body2.extend(DELTA_LANDING_FULL.pack(p.loop, p.numerator, p.sample, p.marker, p.foot, p.surface))
                prev_p = p
        prev_scope = s
    ext2 = common + 128 + ref.align(len(table2)) + ref.align(len(body2))
    if ext2 < full_bytes and (best is None or ext2 < best[1]):
        best = ("singleton_delta", ext2, bytes(table2), bytes(body2))

    if best is not None:
        return best
    pages = ref.align(full_bytes, ref.PAGE)
    return "full", full_bytes, *ref.pack(rows, count, runs, pages)


def walk_delta_stream(table, body, count, runs):
    """Lossless walker for Delta-Scope + gait RLE / adaptive singleton streams.

    count and runs are the reservation that prepare() admits. They come from the owner and never
    from the stream. Refuse a landing or a run above them before any work that follows its length.
    """
    if (type(count) is not int or not 0 <= count < 2**32
            or type(runs) is not int or not 0 <= runs <= 256):
        raise BufferError("wave reservation")
    if len(table) < 2:
        raise ValueError("truncated delta table")
    mode, width = Struct("<BB").unpack_from(table, 0)
    pos = 2
    if mode == 1:
        if not 1 <= width <= 12:
            raise ValueError("invalid delta cycle width")
        # First pass reads run descriptors so we know total landing count for surface decode.
        runs_meta = []
        prev_scope = None
        prev_lanes = None
        total = 0
        while pos < len(table):
            if len(runs_meta) == runs:
                raise ValueError("run count above the reservation")
            s, reuse, pos = _decode_scope_delta(table, pos, prev_scope)
            if s.denominator <= 0:
                raise ValueError("invalid scope denominator")
            if pos + DELTA_RUN_META.size > len(table):
                raise ValueError("truncated delta run meta")
            run_len, step, used = DELTA_RUN_META.unpack_from(table, pos)
            pos += DELTA_RUN_META.size
            if run_len <= 0 or used != min(run_len, width) or (step > 0) != (run_len > width):
                raise ValueError("invalid delta run extent")
            total += run_len
            if total > count:
                raise ValueError("landing count above the reservation")
            if reuse > 1:
                raise ValueError("unknown lane flag")
            if reuse:
                if prev_lanes is None or len(prev_lanes) != used:
                    raise ValueError("bad lane reuse")
                lanes = prev_lanes
            else:
                if pos + used * LANE.size > len(table):
                    raise ValueError("truncated delta lanes")
                lanes = []
                for _ in range(used):
                    lanes.append(LANE.unpack_from(table, pos))
                    pos += LANE.size
                lanes = tuple(lanes)
                if lanes == prev_lanes:
                    raise ValueError("non-canonical lanes")
                prev_lanes = lanes
            runs_meta.append((s, run_len, step, lanes))
            prev_scope = s
        if not runs_meta:
            raise ValueError("empty delta table")
        surfaces = _decode_surfaces(body, total)
        s_idx = 0
        for s, run_len, step, lanes in runs_meta:
            for i in range(run_len):
                turn, slot = divmod(i, width)
                base, num, marker, foot = lanes[slot]
                cur_num = num + turn * step
                sample = (800 * cur_num) // s.denominator
                yield s, ref.Landing(base + turn, cur_num, sample, marker, foot, surfaces[s_idx])
                s_idx += 1
        return
    if mode == 2:
        prev_scope = None
        prev_p = None
        bpos = total = seen = 0
        while pos < len(table):
            if seen == runs:
                raise ValueError("run count above the reservation")
            seen += 1
            s, flag, pos = _decode_scope_delta(table, pos, prev_scope)
            if prev_scope is None:
                flag = width  # This header byte holds the flag of the first scope, 0 or 2.
            if s.denominator <= 0:
                raise ValueError("invalid scope denominator")
            total += 1  # Flag 2 adds the rest of its run below.
            if total > count:
                raise ValueError("landing count above the reservation")
            if flag == 1:
                if prev_p is None:
                    raise ValueError("missing base landing")
                if bpos + DELTA_LANDING_COMP.size > len(body):
                    raise ValueError("truncated compact landing")
                ld, num = DELTA_LANDING_COMP.unpack_from(body, bpos)
                bpos += DELTA_LANDING_COMP.size
                sample = (800 * num) // s.denominator
                p = ref.Landing(prev_p.loop + ld, num, sample, prev_p.marker, prev_p.foot, prev_p.surface)
                yield s, p
                prev_p = p
            elif flag == 0:
                if bpos + DELTA_LANDING_FULL.size > len(body):
                    raise ValueError("truncated full landing")
                p = ref.Landing(*DELTA_LANDING_FULL.unpack_from(body, bpos))
                bpos += DELTA_LANDING_FULL.size
                if _compactable(prev_p, p, s.denominator):
                    raise ValueError("non-canonical landing")
                yield s, p
                prev_p = p
            elif flag == 2:
                if pos + 4 > len(table):
                    raise ValueError("truncated delta run length")
                run_len, = Struct("<I").unpack_from(table, pos)
                pos += 4
                if run_len < 2:
                    raise ValueError("invalid delta run length")
                total += run_len - 1
                if total > count:
                    raise ValueError("landing count above the reservation")
                if bpos + run_len * DELTA_LANDING_FULL.size > len(body):
                    raise ValueError("truncated delta run body")
                for _ in range(run_len):
                    p = ref.Landing(*DELTA_LANDING_FULL.unpack_from(body, bpos))
                    bpos += DELTA_LANDING_FULL.size
                    yield s, p
                    prev_p = p
            else:
                raise ValueError("unknown singleton flag")
            prev_scope = s
        if not seen or bpos != len(body):
            raise ValueError("trailing delta landing bytes")
        return
    raise ValueError("unknown delta stream mode")


def decode_delta_stream(table, body, count, runs):
    return ref.verified(partial(walk_delta_stream, count=count, runs=runs), table, body)


def mixed(rows):
    """The same landings with a new surface ID on each one. 7 is coprime to 16, so all 16 IDs occur."""
    return [(s, p._replace(surface=7 * i % 16)) for i, (s, p) in enumerate(rows)]


def comparison_rows():
    widths = {"lone foot": 1, "twelve feet": 12, "rapid wraps": 2, "one foot per interval": None}
    # Each repeating case runs twice: one surface for the whole stream, then a surface that changes on
    # every landing. The second is the upper end of the range in D43.
    trials = [(name, "", rows, runs) for name, rows, runs in cases()]
    trials += [(name, ", mixed surfaces", mixed(rows), runs) for name, _, rows, runs in trials[1:]]
    for name, label, rows, runs in trials:
        count = len(rows)
        a = ref.extent(count, runs, True)
        mode, b, table, body = encode_delta_stream(rows, count, runs, width=widths[name])
        old, new = (ref.align(n, ref.PAGE) // ref.PAGE for n in (a, b))
        expected = list(ref.unpack(*ref.pack(rows, count, runs, old * ref.PAGE)))
        if mode == "full":
            actual = list(ref.unpack(table, body))
        else:
            actual = list(decode_delta_stream(table, body, count, runs))
        assert expected == actual == rows and decisions(expected) == decisions(actual)
        yield ("D43 " + name + label, "queue bytes before page rounding", a, b,
               f"Reserved {count:,} {'slot' if count == 1 else 'slots'} across "
               f"{runs} {'interval' if runs == 1 else 'intervals'}. Full loops vs Delta-Scope + gait RLE "
               f"({mode}). 16 KiB page count {old} → {new}. Excludes pins, merge and mixer.")


class StageStream(unittest.TestCase):
    def test_matched_buffers_and_release_decisions(self):
        self.assertEqual((RUN.size, WORD.size), (96, 8))
        # Verify original signed-delta layout extents remain intact.
        self.assertEqual([(ref.extent(len(r), runs, True), extent(len(r), runs)) for _, r, runs in cases()],
                         [(1024, 1024), (27776, 15616), (219392, 116992), (16256, 17536)])
        # Exact bytes of the Delta-Scope + gait RLE rows. The lone foot does not shrink.
        self.assertEqual([(a, b) for _, _, a, b, _ in comparison_rows()],
                         [(1024, 1024), (27776, 3200), (219392, 14592), (16256, 2560),
                          (27776, 3968), (219392, 20992), (16256, 4352)])

    def test_delta_stream_handles_varying_surfaces_and_scope_fields(self):
        # Varying surfaces across all 16 values exercise both RLE and 4-bit nibble surface modes.
        rows = [(s, p._replace(surface=i % 16)) for i, (s, p) in enumerate(ref.wave(384))]
        mode, ext, table, body = encode_delta_stream(rows, len(rows), 9, width=12)
        self.assertEqual(mode, "cycle_delta")
        self.assertLess(ext, 5120)
        decoded = list(decode_delta_stream(table, body, len(rows), 9))
        self.assertEqual(decoded, rows)
        self.assertEqual(decisions(decoded), decisions(rows))
        # Arbitrary binding/clip scope field changes exercise general scope-delta path.
        churn_rows = cases()
        _, churn, runs = list(churn_rows)[-1]
        varied = [(s._replace(binding=s.binding + (i % 3)), p) for i, (s, p) in enumerate(churn)]
        mode2, ext2, t2, b2 = encode_delta_stream(varied, len(varied), runs)
        self.assertEqual(mode2, "singleton_delta")
        self.assertLess(ext2, ref.extent(len(varied), runs, True))
        self.assertEqual(list(decode_delta_stream(t2, b2, len(varied), runs)), varied)

    def test_corrupt_denominator_and_truncated_delta_rejected(self):
        den_off = 2 + ref.Scope._fields.index("denominator") * 8
        rows = list(ref.wave(384))
        mode1, _, t1, b1 = encode_delta_stream(rows, len(rows), 9, width=12)
        self.assertEqual(mode1, "cycle_delta")
        # Corrupt denominator to 0 in Mode 1 scope header.
        bad_den_t1 = bytearray(t1)
        WORD.pack_into(bad_den_t1, den_off, 0)
        with self.assertRaisesRegex(ValueError, "denominator"):
            list(walk_delta_stream(bytes(bad_den_t1), b1, len(rows), 9))
        # Corrupt run_len to 0 in Mode 1 run meta (offset 2 + ref.SCOPE.size).
        bad_len_t1 = bytearray(t1)
        Struct("<I").pack_into(bad_len_t1, 2 + ref.SCOPE.size, 0)
        with self.assertRaisesRegex(ValueError, "run extent"):
            list(walk_delta_stream(bytes(bad_len_t1), b1, len(rows), 9))
        # Truncated Mode 1 table & body must raise ValueError, never struct.error.
        for cut in (0, 1, 2, 10, 2 + ref.SCOPE.size + 3, len(t1) - 1):
            with self.assertRaises(ValueError):
                list(walk_delta_stream(t1[:cut], b1, len(rows), 9))
        # Mode 2: corrupt denominator = 0 and truncated table/body.
        _, churn, runs = list(cases())[-1]
        mode2, _, t2, b2 = encode_delta_stream(churn, len(churn), runs)
        self.assertEqual(mode2, "singleton_delta")
        bad_den_t2 = bytearray(t2)
        WORD.pack_into(bad_den_t2, den_off, 0)
        with self.assertRaisesRegex(ValueError, "denominator"):
            list(walk_delta_stream(bytes(bad_den_t2), b2, len(churn), runs))
        for cut in (1, 2 + ref.SCOPE.size - 1, len(t2) - 1):
            with self.assertRaises(ValueError):
                list(walk_delta_stream(t2[:cut], b2, len(churn), runs))
        for cut in (0, 5, len(b2) - 1):
            with self.assertRaises(ValueError):
                list(walk_delta_stream(t2, b2[:cut], len(churn), runs))
        # Mode 1 surface RLE overflow (corrupt run=65535 with count=4) rejected before allocating.
        bomb_rle = b"\x01" + RLE_SURFACE.pack(65535, 0)
        with self.assertRaisesRegex(ValueError, "overflow"):
            _decode_surfaces(bomb_rle, 4)

    def test_delta_stream_stops_at_the_reservation(self):
        s, p = next(ref.wave(384))
        header, meta = Struct("<BB"), DELTA_RUN_META

        def refused(reason, table, body, count, runs):
            tracemalloc.start()
            try:
                with self.assertRaisesRegex(ValueError, reason):
                    next(walk_delta_stream(table, body, count, runs))
                self.assertLess(tracemalloc.get_traced_memory()[1], 1 << 20)
            finally:
                tracemalloc.stop()

        def cycle(*lengths):
            table = bytearray(header.pack(1, 1))
            previous = None
            for i, length in enumerate(lengths):
                scope = s._replace(interval=i)
                _encode_scope_delta(table, previous, scope, extra_flag=int(i > 0))
                table.extend(meta.pack(length, int(length > 1), 1))
                if not i:
                    table.extend(LANE.pack(0, 0, 0, 0))
                previous = scope
            return bytes(table)

        flood = b"\1" + RLE_SURFACE.pack(65535, 0) * 100
        refused("landing count", cycle(0xFFFFFFFF), flood, 1542, 9)
        refused("landing count", cycle(1543), b"\1" + RLE_SURFACE.pack(1543, 0), 1542, 9)
        refused("landing count", cycle(1000, 543), b"\1" + RLE_SURFACE.pack(1543, 0), 1542, 9)
        refused("run count", cycle(*[1] * 257), b"\1" + RLE_SURFACE.pack(257, 0), 1542, 256)
        for bad in ((-1, 9), (2**32, 9), (1542, 257), (True, 9)):
            with self.assertRaises(BufferError):
                next(walk_delta_stream(cycle(1), b"\1\1\0\0", *bad))
        # The same limits in singleton mode, at the reservation and one below it.
        rows = list(cases())[-1][1]
        _, _, table, body = encode_delta_stream(rows, 160, 160)
        self.assertEqual(list(decode_delta_stream(table, body, 160, 160)), rows)
        for count, runs, reason in ((159, 160, "landing count"), (160, 159, "run count")):
            with self.assertRaisesRegex(ValueError, reason):
                list(walk_delta_stream(table, body, count, runs))
        grouped = header.pack(2, 2) + ref.SCOPE.pack(*s) + Struct("<I").pack(0xFFFFFFFF)
        refused("landing count", grouped, bytes(32), 2, 1)

    def test_singleton_mode_keeps_a_first_run_of_several_landings(self):
        rows = list(ref.wave(384))
        mode, _, table, body = encode_delta_stream(rows, len(rows), 9)
        self.assertEqual((mode, table[:2]), ("singleton_delta", b"\2\2"))
        self.assertEqual(list(decode_delta_stream(table, body, len(rows), 9)), rows)
        for flag in (0, 1, 3, 255):
            with self.assertRaises(ValueError):
                list(walk_delta_stream(bytes([2, flag]) + table[2:], body, len(rows), 9))

    def test_each_delta_stream_has_one_encoding(self):
        # Odd count: the last byte has an unused high nibble.
        for count in (1, 3, 5):
            data = bytes([2] + [0x21] * (count // 2) + [3])
            surfaces = [1, 2] * (count // 2) + [3]
            self.assertEqual((_encode_surfaces(surfaces), _decode_surfaces(data, count)), (data, surfaces))
            for high in range(1, 16):
                with self.assertRaisesRegex(ValueError, "non-canonical"):
                    _decode_surfaces(data[:-1] + bytes([3 | high << 4]), count)
        # A mode or a split that the encoder does not choose.
        for data, count in ((b"\2\x11\x11\1", 5), (b"\1\1\0\1\1\0\1", 2),
                            (b"\1" + b"".join(RLE_SURFACE.pack(1, i) for i in range(8)), 8)):
            with self.assertRaisesRegex(ValueError, "non-canonical"):
                _decode_surfaces(data, count)
        # Every bit of small streams in both modes: refuse, or decode rows that encode to the same bytes.
        repeat = list(ref.wave(384))[:42]
        churn = list(cases())[-1][1][38:44]
        for rows, width in ((repeat, 12), (churn, None)):
            runs = len({s for s, _ in rows})
            mode, _, table, body = encode_delta_stream(rows, len(rows), runs, width)
            self.assertEqual(mode, "cycle_delta" if width else "singleton_delta")
            self.assertEqual(list(decode_delta_stream(table, body, len(rows), runs)), rows)
            image = table + body
            accepted = 0
            for bit in range(8 * len(image)):
                bad = bytearray(image)
                bad[bit // 8] ^= 1 << bit % 8
                parts = bytes(bad[:len(table)]), bytes(bad[len(table):])
                try:
                    decoded = list(decode_delta_stream(*parts, len(rows), runs))
                except ValueError:
                    continue
                accepted += 1
                self.assertEqual(encode_delta_stream(decoded, len(rows), runs, width)[2:], parts, bit)
            self.assertTrue(accepted)
        # Lane count and step must agree with the run length.
        _, _, table, body = encode_delta_stream(repeat, len(repeat), 2, 12)
        at = 2 + ref.SCOPE.size
        length, step, used = DELTA_RUN_META.unpack_from(table, at)
        self.assertEqual((length, step, used), (6, 0, 6))
        for bad in ((6, 1, 6), (6, 0, 5), (6, 0, 7), (5, 0, 6)):
            image = table[:at] + DELTA_RUN_META.pack(*bad) + table[at + DELTA_RUN_META.size:]
            with self.assertRaisesRegex(ValueError, "run extent"):
                list(walk_delta_stream(image, body, len(repeat), 2))

    def test_signed_loop_and_field_boundaries(self):
        s, p = next(ref.wave(384))
        s = s._replace(denominator=65535, origin=ref.MAX - 800)
        p = p._replace(numerator=65535, marker=65535, foot=11, surface=15)
        for base in (-(1 << 63) + 8192, (1 << 63) - 8192):
            rows = [(s, p._replace(loop=base + delta)) for delta in (0, -8192, 8191)]
            self.assertEqual(list(decode(*encode(rows, 3, 1, ref.PAGE))), rows)
        for delta in (-8193, 8192):
            rows = [(s, p._replace(loop=v)) for v in (0, delta)]
            self.assertEqual(list(ref.unpack(*ref.pack(rows, 2, 1, ref.PAGE))), rows)
            self.assertRaises(ValueError, encode, rows, 2, 1, ref.PAGE)

    def test_capacity_and_context_changes(self):
        s, p = next(ref.wave(3202))
        rows = [(s, p), (s._replace(binding=100), p._replace(loop=p.loop+1)),
                (s, p._replace(loop=p.loop+2))]
        restored = list(decode(*encode(iter(rows), 3, 3, ref.PAGE)))
        self.assertEqual(restored, rows)
        self.assertEqual([d[-1] for d in decisions(restored)], ["start", "stale", "cooldown"])
        for count, runs, available in ((2, 3, ref.PAGE), (3, 2, ref.PAGE), (3, 257, ref.PAGE*4),
                                       (3, 3, ref.PAGE-1)):
            self.assertRaises(BufferError, encode, rows, count, runs, available)
        for bad in ((s._replace(control=True), p), (s, p._replace(sample=799)),
                    (s, p._replace(loop=1 << 63)), (s, p._replace(foot=12)),
                    (s, p._replace(marker=65536)), (s, p._replace(surface=16)),
                    (s._replace(denominator=65536), p._replace(numerator=65536))):
            self.assertRaises(ValueError, encode, [bad], 1, 1, ref.PAGE)

    def test_profile_and_one_forward_pass_after_preflight(self):
        for name, rows, runs in cases():
            n = len(rows)
            dense = n in (1542, 12810)
            pages = {1: 1, 1542: 1, 12810: 8, 160: 1}[n]
            args = n, runs, pages * ref.PAGE, (-8192, 8191)
            reader, image = prepare(iter(rows), *args)
            self.assertIs(reader, walk if dense else ref.walk, name)
            self.assertRaises(BufferError, prepare, iter(rows), n, runs, args[2]-1, args[3])
            expected = decisions(rows)
            for schedule in ((1, 1, 1, 1), (2, 2), (0, 4, 0)):
                visits = []

                def counted(*buffers):
                    visits.append(0)
                    for row in reader(*buffers):
                        visits[-1] += 1
                        yield row

                cursor = Cursor(ref.Ledger(rows[0][0]), counted, image)
                actual = [d for batch in schedule for d in cursor.pump(batch)]
                actual.extend(cursor.pump(1))  # drain the last edge without new owner work
                self.assertEqual(expected, actual)
                self.assertEqual(visits, [n, n])
                self.assertIsNone(cursor.head)
                self.assertRaises(ValueError, cursor.pump, 1)

    def test_full_loop_fallback_is_reserved_before_input(self):
        rows = list(ref.wave(384))
        rows[1] = rows[1][0], rows[1][1]._replace(loop=rows[0][1].loop + 8192)
        for bounds in (None, (0, 8192), (-8193, 8191)):
            source = iter(rows)
            self.assertRaises(BufferError, prepare, source, len(rows), 9, 2*ref.PAGE-1, bounds)
            reader, image = prepare(source, len(rows), 9, 2*ref.PAGE, bounds)
            self.assertIs(reader, ref.walk)
            cursor = Cursor(ref.Ledger(rows[0][0]), reader, image)
            self.assertEqual(cursor.pump(4) + cursor.pump(1), decisions(rows))
        # A false cook proof must fail privately even with enough space for a retry.
        self.assertRaises(ValueError, prepare, iter(rows), len(rows), 9, 2*ref.PAGE, (-8192, 8191))

    def test_bad_suffix_rejected_before_first_decision(self):
        s, p = next(ref.wave(3202))
        s = s._replace(origin=ref.BASE, control=1, denominator=3200)
        rows = [(s, p._replace(loop=i, numerator=i, sample=0)) for i in (1, 2)]
        for packer, reader in ((encode, walk), (ref.pack, ref.walk)):
            self.assertRaises(BufferError, packer, iter(rows), 1, 1, ref.PAGE)
            self.assertRaises(BufferError, packer, rows, 2, 1, float("nan"))
            table, body = packer(rows, 2, 1, ref.PAGE)
            bad = [(bytearray(table), body), (table, body[:-1]), (table, body+b'x'),
                   (table[:-1], body), (table, bytearray(body)), (table, b''),
                   packer(rows[::-1], 2, 1, ref.PAGE),
                   packer([rows[0], (s._replace(origin=ref.BASE+3200, control=5),
                                     p._replace(sample=1, numerator=4))], 2, 2, ref.PAGE)]
            if reader is walk:
                a, b = Struct("<QQ").unpack(body)
                for bit in (1 << 16, 12 << 42):
                    bad.append((table, Struct("<QQ").pack(a, b | bit)))
                bad.extend([(RUN.pack(*s, 2**63-1, 2, 0), body),
                            (RUN.pack(*s, 1, 2, 1), body), (RUN.pack(*s, 1, 1, 0), body)])
            else:
                bad.extend([(table, body[:-2] + b'\x01\x00'), (table, body[:-1]+b'\x0c'),
                            (table*2, body)])
            for image in bad:
                ledger = ref.Ledger(s)
                self.assertRaises(ValueError, Cursor, ledger, reader, image)
                self.assertEqual(vars(ledger), vars(ref.Ledger(s)))
            for field in ("now", "next"):
                ledger = ref.Ledger(s)
                setattr(ledger, field, ref.MAX - 3999)
                self.assertRaises(ValueError, Cursor, ledger, reader, (b"", b""))

    def test_composed_clock_reduces_before_narrowing(self):
        for factor, q, c, expected in ((carrier.ONE//5, 61, 20, 786), (carrier.ONE, 81, 3, 128)):
            stage = carrier.Placement()
            for _ in range(c):
                stage.release(q, carrier.bus, factor=factor)
            end = (1000 - stage.now) * carrier.D - (256*stage.legacy + stage.low)
            n = 1000 * factor * q
            stage.release(q, carrier.bus, factor=factor)
            self.assertGreater(n, ref.MAX)
            start, step, den = grid(3, 0, end, n)
            self.assertEqual(Fraction(start + 3*step, den), stage.solves[0][1])
            s, p = next(ref.wave(384))
            s = s._replace(denominator=den, origin=ref.BASE)
            p = p._replace(numerator=start + 3*step, sample=expected)
            for packer, decoder in ((encode, decode), (ref.pack, ref.unpack)):
                image = packer([(s, p)], 1, 1, ref.PAGE)
                self.assertEqual(list(decoder(*image)), [(s, p)])
        # Opening remainder 1000 after q=1, F=1. Float defers to 800.
        den = 1000 * carrier.D
        self.assertEqual(800 * (den-1000) // den, 799)
        self.assertRaises(ValueError, grid, 1, 0, den-1000, den)
        self.assertRaises(ValueError, grid, 65536, 0, 1, 1)

    def test_view_cut_and_continuing_stance_during_fast_releases(self):
        # A full out-and-back between displays. At the clip change limb zero
        # stays planted through phase two of the incoming layer.
        stages = (ref.cook(2, [(i, i, [(0, True), (1, False)]) for i in range(2)]),
                  ref.cook(4, [(0, 0, [(0, True), (3, False)]),
                               (1, 0, [(3, True), (0, False)])]))
        placement, rows = carrier.Placement(), []
        s, _ = next(ref.wave(384))
        for c, q in enumerate((512, 0, 512, 0)):
            before = len(placement.solves)
            placement.release(q, lambda u: carrier.bus(2 * min(u, 1-u)))
            self.assertEqual(placement.display(1)[0], carrier.LOCAL)
            crosses = placement.solves[before:]
            if not q:
                self.assertFalse(crosses)
                continue
            self.assertEqual([x[2] for x in crosses], [carrier.bus(1), carrier.bus(0)])
            spans = [(2*(i+1), i, int(2*u), 2) for i, (_, u, _, _) in enumerate(crosses)]
            plants, _ = ref.stage_plants(stages[c//2], 0, spans, lambda *args: None)
            for sample, i, foot, marker, loop, num, den in plants:
                rows.append((s._replace(control=c+1, clip=10+c, interval=i, denominator=den,
                                        origin=ref.BASE + c*800),
                             ref.Landing(loop, num, sample, marker, foot, 0)))
        image = encode(rows, 6, 3, ref.PAGE)
        control = Player()
        expected = [control.pump(2), control.pump(0), control.pump(2), control.pump(0)]
        for schedule in ((1, 1, 1, 1), (1, 0, 3), (0, 4, 0)):
            player, output, c = Player(), [], 0
            cursor = Cursor(ref.Ledger(s), walk, image, 4)
            for count in schedule:
                player.pump(0, cut=True)
                self.assertIsNone(player.view_history)
                self.assertEqual(cursor.pump(0), [])
                for _ in range(count):
                    self.assertEqual(player.pump(0 if c % 2 else 2), expected[c])
                    c += 1
                output.extend(cursor.pump(count))
            self.assertEqual(player.cues, [2])
            self.assertEqual([(t-ref.BASE, ctx.clip, p.foot, result)
                              for t, ctx, p, result in output],
                             [(200, 10, 1, "start"), (400, 10, 0, "start"),
                              (600, 10, 1, "cooldown"), (800, 10, 0, "cooldown"),
                              (2200, 12, 1, "cooldown"), (2400, 12, 0, "cooldown")])
        # Actual loss of the binding at the boundary invalidates the queued edge.
        ledger = ref.Ledger(s)
        cursor = Cursor(ledger, walk, image, 4)
        cursor.pump(1)
        ledger.binding += 1
        self.assertEqual([r[-1] for r in cursor.pump(1)], ["stale"])


# Separate trial. The earlier comparison ledger continues to exercise both
# general layouts, including its deliberately adverse 160-interval case.
CYCLE = Struct("<10QII")  # scope, exclusive row end, numerator stride per loop
LANE = Struct("<qHHI")    # first loop, numerator, marker, foot
STAMP = Struct("<H")      # original sample, surface, two reserved bits


class CyclePlan(NamedTuple):
    count: int
    runs: int
    width: int  # proved number of onsets per complete gait cycle

    @property
    def record(self):
        return CYCLE.size + self.width * LANE.size

    def extent(self):
        if (type(self.count) is not int or not 0 <= self.count < 2**32
                or type(self.runs) is not int or not 0 <= self.runs <= 256
                or type(self.width) is not int or not 1 <= self.width <= 12):
            raise BufferError("cycle profile")
        common = extent(self.count, self.runs) - ref.align(self.count * WORD.size)
        common -= ref.align(self.runs * RUN.size)
        # Add a private 128 B block for the plan, lease and scalar scratch.
        return (common + 128 + ref.align(self.runs * self.record)
                + ref.align(self.count * STAMP.size))

    def pack(self, rows, available):
        if type(available) is not int or available < ref.align(self.extent(), ref.PAGE):
            raise BufferError("cycle reservation")
        table, body = bytearray(), bytearray()
        previous = None
        for i, (s, p) in enumerate(rows):
            if i >= self.count:
                raise BufferError("cycle count")
            ref.validate(s, p)
            if s != previous:
                if previous is not None:
                    CYCLE.pack_into(table, offset, *previous, i, step)
                if len(table) == self.runs * self.record:
                    raise BufferError("cycle intervals")
                previous, offset, start, step = s, len(table), i, 0
                table.extend(bytes(self.record))
            turn, slot = divmod(i - start, self.width)
            lane = offset + CYCLE.size + slot * LANE.size
            if turn == 0:
                LANE.pack_into(table, lane, p.loop, p.numerator, p.marker, p.foot)
            else:
                base, num, marker, foot = LANE.unpack_from(table, lane)
                if i - start == self.width:
                    step = p.numerator - num
                if (step <= 0 or p.loop != base + turn or p.numerator != num + turn * step
                        or p.marker != marker or p.foot != foot):
                    raise ValueError("broken gait cycle proof")
            body.extend(STAMP.pack(p.sample | p.surface << 10))
        if previous is not None:
            CYCLE.pack_into(table, offset, *previous, len(body) // STAMP.size, step)
        return bytes(table), bytes(body)

    def walk(self, table, body):
        self.extent()
        if (len(table) % self.record or len(table) > self.runs * self.record
                or len(body) % STAMP.size or len(body) > self.count * STAMP.size):
            raise ValueError("cycle extent")
        start = 0
        for offset in range(0, len(table), self.record):
            *fields, end, step = CYCLE.unpack_from(table, offset)
            if (not start < end <= len(body) // STAMP.size
                    or bool(step) != (end - start > self.width)):
                raise ValueError("cycle interval")
            s = ref.Scope(*fields)
            first = offset + CYCLE.size
            used = min(end - start, self.width)
            if any(memoryview(table)[first + used * LANE.size:offset + self.record]):
                raise ValueError("unused lane")
            for i in range(start, end):
                turn, slot = divmod(i - start, self.width)
                base, num, marker, foot = LANE.unpack_from(table, first + slot * LANE.size)
                stamp, = STAMP.unpack_from(body, i * STAMP.size)
                # ref.verified checks the full reconstructed values, including
                # any set reserved bits carried into the surface field.
                yield s, ref.Landing(base + turn, num + turn * step, stamp & 1023,
                                     marker, foot, stamp >> 10)
            start = end
        if start * STAMP.size != len(body):
            raise ValueError("trailing cycle stamps")


def prepare_cycles(rows, count, runs, available, bounds=None, width=None):
    """Require fewer pages than both earlier profiles before reading input."""
    if type(width) is int and 1 <= width <= 12:
        plan = CyclePlan(count, runs, width)
        if ref.align(plan.extent(), ref.PAGE) < ref.align(
                min(extent(count, runs), ref.extent(count, runs, True)), ref.PAGE):
            return plan.walk, plan.pack(rows, available)
    return prepare(rows, count, runs, available, bounds)


class CycleDelivery:
    """One sealed offline wave. Replay from its opening ledger without posting."""
    outcomes = ("start", "cooldown", "capacity", "paused", "stale")

    def __init__(self, scope, plan, image):
        if type(image) is not tuple or len(image) != 2:
            raise ValueError("unsealed cycle image")
        self.scope, self.plan, self.image = scope, plan, image
        self.cursor = Cursor(ref.Ledger(scope), plan.walk, image)
        self.status = bytearray(len(image[1]) // STAMP.size)
        self.decided = 0

    def pump(self, count):
        if self.cursor is None:
            raise ValueError("retired wave")
        trace = self.cursor.pump(count)
        for _, _, _, result in trace:
            self.status[self.decided] = self.outcomes.index(result) + 1
            self.decided += 1
        return trace

    def restore(self, image):
        if self.cursor is None:
            raise ValueError("retired wave")
        old = self.cursor.ledger
        new = CycleDelivery(self.scope, self.plan, image)

        def committed(source):
            # Include a confirmed owner's edge even though its decision is due
            # at the start of the next span. Ignore speculative owners only.
            return (row for row in self.plan.walk(*source) if row[0].origin < old.next)

        if any(a != b for a, b in zip_longest(committed(self.image), committed(image))):
            raise ValueError("changed confirmed landing")
        while new.cursor.ledger.next < old.next:
            new.pump(1)  # trace discarded, no external command
        # Stale and cooldown refusals can leave identical voice state.
        if (self.decided != new.decided or memoryview(self.status)[:self.decided]
                != memoryview(new.status)[:new.decided]):
            raise ValueError("changed release decision")
        if vars(new.cursor.ledger) != vars(old):
            raise ValueError("changed release state")
        self.cursor.retire()
        self.cursor = self.image = self.status = None
        return new


class CycleStream(unittest.TestCase):
    def test_page_gate_and_exact_delivery(self):
        self.assertEqual((CYCLE.size, LANE.size, STAMP.size), (88, 16, 2))
        expected = [(1, 1024, 1152, 1, ref.walk), (12, 15616, 8192, 1, walk),
                    (2, 116992, 40576, 3, None), (1, 16256, 18048, 1, ref.walk)]
        for (name, rows, runs), (width, prior, trial, pages, fallback) in zip(cases(), expected):
            n = len(rows)
            plan = CyclePlan(n, runs, width)
            self.assertEqual(min(extent(n, runs), ref.extent(n, runs, True)), prior)
            self.assertEqual(plan.extent(), trial)
            image = plan.pack(iter(rows), ref.align(trial, ref.PAGE))
            self.assertEqual(list(ref.verified(plan.walk, *image)), rows)
            oracle = decisions(rows)
            visits = []

            def counted(*buffers):
                visits.append(0)
                for row in plan.walk(*buffers):
                    visits[-1] += 1
                    yield row

            cursor = Cursor(ref.Ledger(rows[0][0]), counted, image)
            self.assertEqual(cursor.pump(4) + cursor.pump(1), oracle)
            self.assertEqual(visits, [n, n])
            if name == "rapid wraps":
                table, body = image
                self.assertEqual((ref.align(len(table)), ref.align(len(body))), (1152, 25728))
                start = repeats = 0
                for offset in range(0, len(table), plan.record):
                    end = CYCLE.unpack_from(table, offset)[-2]
                    repeats += max(0, end - start - width)
                    start = end
                self.assertEqual((repeats, sum(visits)), (12792, 25620))
            source = iter(rows)
            args = (-8192, 8191), width
            self.assertRaises(BufferError, prepare_cycles, source, n, runs,
                              pages * ref.PAGE - 1, *args)
            reader, selected = prepare_cycles(source, n, runs, pages * ref.PAGE, *args)
            if fallback is None:
                self.assertIs(reader.__func__, CyclePlan.walk)
                self.assertEqual(reader.__self__, plan)
            else:
                self.assertIs(reader, fallback, name)
            for schedule in ((1, 1, 1, 1), (2, 2), (0, 4, 0)):
                cursor = Cursor(ref.Ledger(rows[0][0]), reader, selected)
                delivered = [d for batch in schedule for d in cursor.pump(batch)]
                self.assertEqual(delivered + cursor.pump(1), oracle)

    def test_no_proof_and_false_proofs(self):
        rows = list(ref.wave(3202))
        n = len(rows)
        for width in (None, 0, True, 13):
            reader, _ = prepare_cycles(iter(rows), n, 9, 8 * ref.PAGE, (-8192, 8191), width)
            self.assertIs(reader, walk)
        # With no cycle proof, even a dense irregular wave stays eligible for
        # the delta layout. With neither proof, prepay full loops.
        irregular = rows.copy()
        s, p = irregular[-1]
        irregular[-1] = s, p._replace(marker=1)
        for bounds, pages, expected in (((-8192, 8191), 8, walk), (None, 14, ref.walk)):
            reader, image = prepare_cycles(iter(irregular), n, 9, pages * ref.PAGE, bounds)
            self.assertIs(reader, expected)
            self.assertEqual(list(ref.verified(reader, *image)), irregular)
        # A changed last occurrence cannot cause a mid-stream retry, even if
        # the original full allocation could have held every row.
        s, p = rows[-1]
        for change in (dict(marker=1), dict(foot=2), dict(loop=p.loop + 1),
                       dict(numerator=p.numerator - 1, sample=799)):
            altered = rows[:-1] + [(s, p._replace(**change))]
            ref.validate(*altered[-1])
            self.assertRaisesRegex(ValueError, "proof", prepare_cycles, iter(altered),
                                   n, 9, 14 * ref.PAGE, (-8192, 8191), 2)
        self.assertRaises(BufferError, CyclePlan(n-1, 9, 2).pack, rows, 3 * ref.PAGE)
        self.assertRaises(BufferError, CyclePlan(n, 8, 2).pack, rows, 3 * ref.PAGE)

    def test_bad_suffix_fails_before_release(self):
        s, p = next(ref.wave(3202))
        s = s._replace(origin=ref.BASE, denominator=65535)
        rows = [(s, p._replace(loop=2**63 - 2 + i, marker=65535, foot=11, surface=15,
                               sample=800 * num // 65535, numerator=num))
                for i, num in enumerate((1, 65535))]
        plan = CyclePlan(2, 1, 1)
        table, body = plan.pack(rows, ref.PAGE)
        self.assertEqual(list(ref.verified(plan.walk, table, body)), rows)
        bad = [(table, body[:-1]), (table, body + body), (table[:-1], body),
               (table, body[:-2] + STAMP.pack(799)), (table, bytearray(body)),
               (table, body[:-2] + STAMP.pack(800 | (1 << 14))),
               (table[:CYCLE.size] + LANE.pack(2**63-1, 1, 65535, 11), body)]
        for end, step in ((0, 0), (1, 0), (2, 0), (2, 65535), (3, 1)):
            bad.append((CYCLE.pack(*s, end, step) + table[CYCLE.size:], body))
        for image in bad:
            ledger = ref.Ledger(s)
            self.assertRaises(ValueError, Cursor, ledger, plan.walk, image)
            self.assertEqual(vars(ledger), vars(ref.Ledger(s)))
        partial = CyclePlan(2, 1, 3)
        table, body = partial.pack(rows, ref.PAGE)
        self.assertRaises(ValueError, Cursor, ref.Ledger(s), partial.walk,
                          (table[:-1] + b'\x01', body))

    def test_pause_and_external_lease_at_release(self):
        rows = list(ref.wave(384))
        plan = CyclePlan(len(rows), 9, 12)
        direct = ref.Ledger(rows[0][0])
        cursor = Cursor(ref.Ledger(rows[0][0]), plan.walk, plan.pack(rows, ref.PAGE))
        outcomes = set()
        for span in range(5):
            def room(at):
                return (0 if at < ref.BASE + 384 else 1, 32, 16)

            batch = [(s, p) for s, p in rows
                     if direct.next <= s.origin + p.sample < direct.next + 800]
            expected = direct.release(batch, span == 1, room)
            observed = cursor.ledger.release_verified(cursor.span(), span == 1, room)
            self.assertEqual(observed, expected)
            self.assertEqual(vars(cursor.ledger), vars(direct))
            outcomes.update(row[-1] for row in observed)
        self.assertEqual(outcomes, {"capacity", "start", "cooldown", "paused"})

    def test_only_an_owed_edge_can_enter_the_drain(self):
        s, p = next(ref.wave(3202))
        edge = s._replace(control=4, origin=ref.BASE + 2400), p
        plan = CyclePlan(2, 2, 1)
        image = plan.pack([edge], ref.PAGE)
        old = CycleDelivery(s, plan, image)
        self.assertEqual(old.pump(4), [])
        for origin, denominator, sample in ((3200, 1600, 0), (3199, 800, 1)):
            # Both impostors quantize to the edge stamp. The first actually
            # lands half a sample later and the second has an off-grid owner.
            fresh = (s._replace(control=5, origin=ref.BASE + origin, denominator=denominator),
                     p._replace(numerator=1, sample=sample, foot=2))
            bad = plan.pack([edge, fresh], ref.PAGE)
            self.assertRaisesRegex(ValueError, "owner grid", old.restore, bad)
        alias = old.cursor
        new = old.restore(image)
        self.assertRaisesRegex(ValueError, "retired", alias.pump, 1)
        self.assertIsNone(old.image)
        self.assertEqual(new.pump(1), decisions([edge]))

    def test_replay_compares_refusals_even_when_ledger_matches(self):
        s, p = next(ref.wave(3202))
        later = s._replace(control=2, origin=ref.BASE + 800, denominator=1600)
        rows = [(s, p), (later, p._replace(sample=0, numerator=1))]
        plan = CyclePlan(2, 2, 1)
        image = plan.pack(rows, ref.PAGE)
        old = CycleDelivery(s, plan, image)
        old.pump(1)
        old.cursor.ledger.binding += 1
        self.assertEqual(old.pump(1)[0][-1], "stale")
        old.cursor.ledger.binding -= 1
        replay = CycleDelivery(s, plan, image)
        self.assertEqual(replay.pump(2)[-1][-1], "cooldown")
        self.assertEqual(vars(old.cursor.ledger), vars(replay.cursor.ledger))
        self.assertRaisesRegex(ValueError, "decision", old.restore, image)
        self.assertEqual(old.pump(3), [])

    def test_replacement_preserves_deferred_edges_and_retires_the_old_reader(self):
        rows = list(ref.wave(3202))
        rows = [(s, p._replace(surface=i % 16)) for i, (s, p) in enumerate(rows)]
        plan = CyclePlan(len(rows), 9, 2)
        space = 3 * ref.PAGE
        first = rows[0][0]
        old = CycleDelivery(first, plan, plan.pack(rows, space))
        output = old.pump(2)
        # Same clock, context, marker, capacities and length. A corrected
        # surface belongs only to a speculative control.
        def corrected(control):
            return [(s, p._replace(surface=p.surface ^ 1) if s.control == control
                     and p.sample == 800 else p) for s, p in rows]

        self.assertRaisesRegex(ValueError, "confirmed", old.restore, plan.pack(corrected(2), space))
        actual = corrected(3)
        restored = old.restore(plan.pack(actual, space))
        self.assertRaises(ValueError, old.pump, 1)
        output.extend(restored.pump(2))
        # Even a device restart with identical bytes retires the old reader.
        restarted = restored.restore(restored.image)
        self.assertRaises(ValueError, restored.pump, 1)
        self.assertEqual(output + restarted.pump(1), decisions(actual))
        # Losing a binding alone invalidates deferred playback, even if the
        # sealed image itself is unchanged.
        delivery = CycleDelivery(first, plan, plan.pack(rows, space))
        delivery.pump(4)
        delivery.cursor.ledger.binding += 1
        self.assertEqual([d[-1] for d in delivery.pump(1)], ["stale", "stale"])


if __name__ == "__main__":
    unittest.main()
