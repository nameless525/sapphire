"""D32 static reset spans against a full 12..64 KiB BlackboardOnly restore.

Synthetic fixed guest and host stores. Count logical reset traffic including
all plan fields, invalidations and final drain. No persistent stripe credit.
"""
from pathlib import Path
from random import Random
from struct import Struct
import sys
import unittest

if __package__:
    from .experiments import society as s
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import society as s


PLAN = Struct("<HH" + "HH"*8)
INVALID = 65535
STRIDED = 9
Entry = s._AbiEntry
FULL = s.BOARD-s.EVENTS


def plan(size, guest, bridges, *, guarded=False):
    """Offline registration. Intersect every destination with transient bytes."""
    if (type(size) is not int or not s.SCRATCH <= size <= 65536
            or type(guest) is not tuple or type(bridges) is not tuple):
        raise ValueError("missing coverage or unsupported extent")
    spans = []
    for row in guest + bridges:
        if (type(row) is not tuple or len(row) != 2 or any(type(x) is not int for x in row)
                or not s.BOARD <= row[0] <= row[1] <= size):
            raise ValueError("unverified destination")
        start, end = row
        start = max(start, s.OUTPUT)
        if end > start:
            spans.append((start, end))
    merged = []
    for start, end in sorted(spans):
        if merged and start <= merged[-1][1]:
            merged[-1] = merged[-1][0], max(merged[-1][1], end)
        else:
            merged.append((start, end))
    if guarded:
        gap = size - s.OUTPUT - sum(end-start for start, end in merged)
        # At least one uninterrupted call and drain. Price a full input on
        # every warm entry, including the first one after a full refresh.
        if len(merged) > 8:
            start, end = merged[0]
            stride = merged[1][0] - start
            if (2*gap <= PLAN.size + 6 + 16 or
                    any(row != (start+i*stride, end+i*stride) for i, row in enumerate(merged))):
                return None
            return PLAN.pack(INVALID, STRIDED, start, end-start, stride, len(merged), *([0]*12))
        if 2*gap <= PLAN.size + 6 + 8 + 4*len(merged):
            return None
    if len(merged) > 8 or merged == [(s.OUTPUT, size)]:
        return None
    fields = [v for start, end in merged for v in (start, end-start)]
    return PLAN.pack(INVALID, len(merged), *fields, *([0]*(16-len(fields))))


def compare(image, guest, bridges, calls, *, guarded=False):
    """The oracle and candidate must agree on every byte before and after stores."""
    size = len(image)
    record = plan(size, guest, bridges, guarded=guarded)
    sites = guest+bridges
    calls = tuple(calls)
    static = image[s.META:s.EVENTS]
    board = bytes(256)
    control = bytearray([0xa5])*size
    control[s.BOARD:s.OUTPUT] = board
    trial = control.copy()
    baseline = 0
    cost = PLAN.size if record else 0
    previous = INVALID
    for tick, call in enumerate(calls+(Entry(),)):
        if (type(call) is not Entry or type(call.events) is not bytes or type(call.cache) is not bytes
                or type(call.cache_at) is not int or type(call.writes) is not tuple
                or type(call.abort) is not bool or type(call.reported) is not int
                or type(call.restore) is not tuple):
            raise ValueError("untyped entry")
        if call.restore:
            static, board = call.restore
            if type(static) is not bytes or type(board) is not bytes or len(board) != 256:
                raise ValueError("invalid restored owner")
            control[s.HOT:] = trial[s.HOT:] = bytes([0xcc])*(size-s.HOT)
            control[s.BOARD:s.OUTPUT] = trial[s.BOARD:s.OUTPUT] = board
            previous = INVALID
            cost += 2 if record else 0
        data = call.events
        if call.cache:
            if not len(data) <= call.cache_at <= FULL-len(call.cache):
                raise ValueError("cache overlaps or exceeds input")
            data = data.ljust(call.cache_at, b'\0')+call.cache
        snapshot = s._snapshot(tick, static, data, control=2*tick+1)
        control[s.HOT:s.BOARD] = snapshot
        control[s.OUTPUT:s.SCRATCH] = s.ZERO_COMMANDS
        control[s.SCRATCH:] = image[s.SCRATCH:]
        full = 2*(len(snapshot)+size-s.OUTPUT)
        baseline += full

        old, previous = previous, INVALID
        if not record or old == INVALID:
            trial[s.HOT:s.BOARD] = snapshot
            trial[s.OUTPUT:] = s.ZERO_COMMANDS+image[s.SCRATCH:]
            cost += full
        else:
            end = s.EVENTS + max(old, len(data))
            trial[s.HOT:end] = snapshot[:end-s.HOT]
            _, count, *pairs = PLAN.unpack(record)
            cost += 2*(end-s.HOT) + 2
            if count == STRIDED:
                base, width, stride, repeats = pairs[:4]
                spans = ((base+i*stride, width) for i in range(repeats))
                cost += 8
            else:
                spans = ((pairs[2*i], pairs[2*i+1]) for i in range(count))
                cost += 4*count
            for start, length in spans:
                end = start+length
                # An exact interval can straddle the zero-template boundary.
                if start < s.SCRATCH:
                    trial[start:min(end, s.SCRATCH)] = bytes(min(end, s.SCRATCH)-start)
                if end > s.SCRATCH:
                    lo = max(start, s.SCRATCH)
                    trial[lo:end] = image[lo:end]
                cost += 2*length
        if record:
            previous = len(data)
            cost += 6  # read previous, mark invalid during reset, publish new
        if trial != control or trial[s.BOARD:s.OUTPUT] != board:
            raise AssertionError(("entry", tick))
        trial_board = bytes(trial[s.BOARD:s.OUTPUT])
        for row in call.writes:
            if type(row) is not tuple or len(row) != 2:
                raise ValueError("invalid operation")
            idx, payload = row
            if type(idx) is not int or not 0 <= idx < len(sites) or type(payload) is not bytes:
                raise ValueError("unproved store")
            start, end = sites[idx]
            if end-start != len(payload):
                raise ValueError("wrong store extent")
            control[start:end] = trial[start:end] = payload
        # No accepted commands for this workload. No command count can
        # shrink the reset plan, including on a trap or canceled publication.
        if call.abort or call.reported != 0 or any(control[s.OUTPUT:s.SCRATCH]):
            control[s.BOARD:s.OUTPUT] = board
        else:
            board = bytes(control[s.BOARD:s.OUTPUT])
        if call.abort or call.reported != 0 or any(trial[s.OUTPUT:s.SCRATCH]):
            trial[s.BOARD:s.OUTPUT] = trial_board
        if trial != control:
            raise AssertionError(("exit", tick))
    return baseline, cost


def workloads(guarded=False):
    image = Random(923).randbytes(65536)
    board = (s.BOARD, s.BOARD+4)
    for label, starts in (("four", (s.SCRATCH+511, 65532, 45055, 25008)),
                          ("scrambled", (65532, 43000, 13500, 27100, 24000, 17000, 32000, 49991))):
        sites = (board,) + tuple((i, i+4) for i in starts)
        calls = [Entry(b'x'*32, tuple((i, b'work') for i in range(len(sites))))]*64
        yield label, compare(image, sites, (), calls, guarded=guarded)
    # The 64-call trace reaches 67 distinct sites. Admit all 104 possible
    # indices of the modulo expression, even those absent from this trace.
    sites = tuple((s.SCRATCH+i*512, s.SCRATCH+i*512+4) for i in range(104))
    calls = [Entry(b'x'*(FULL, 0, 19, 256)[t%4],
                   tuple((t+k, b'work') for k in range(4))) for t in range(64)]
    yield "moving", compare(image, sites, (), calls, guarded=guarded)
    for gap in (0, 1):
        length = len(image)-s.OUTPUT-gap
        calls = [Entry(b'x'*FULL, ((0, bytes(length)),))]*64
        yield f"dense gap {gap}", compare(image, ((s.OUTPUT, len(image)-gap),), (), calls,
                                          guarded=guarded)


class GuestReset(unittest.TestCase):
    def test_tape_is_validated_and_replayed_once(self):
        sites = ((s.BOARD, s.BOARD+1),)
        for change in (dict(writes=iter(((0, b'x'),))), dict(abort=1), dict(reported=False),
                       dict(cache_at=1.0), dict(writes=([0, b'x'],))):
            with self.assertRaises(ValueError):
                s._abi_trace(sites, (), [Entry(**change)])
        for operations, decision in (([], 1), ([(s.SCRATCH, b'x')], False),
                                     ([(s.OUTPUT, bytearray(3))], True)):
            self.assertRaises(ValueError, s._guest_trace, bytes(s.SCRATCH), [(operations, decision)])

    def test_exact_store_union_and_no_narrowing_on_trap(self):
        sites = ((s.SCRATCH-1, s.SCRATCH+1), (s.OUTPUT-1, s.OUTPUT+10),
                 (s.SCRATCH, s.SCRATCH+10), (65536, 65536))
        host = ((s.OUTPUT+10, s.OUTPUT+16), (65535, 65536))
        result = plan(65536, sites, host)
        self.assertEqual(len(result), 36)
        self.assertEqual(PLAN.unpack(result)[:8], (INVALID, 3, s.OUTPUT, 16, s.SCRATCH-1, 11, 65535, 1))
        for size in (s.SCRATCH, s.SCRATCH+1, s.SCRATCH+511, s.SCRATCH+512, 65536):
            rng = Random(size)
            image = rng.randbytes(size)
            fixed = ((s.BOARD, s.OUTPUT), (s.OUTPUT-1, s.OUTPUT+4), (size, size))
            bridge = ((s.SCRATCH-1, min(size, s.SCRATCH+5)), (size-1, size))
            calls = []
            for i in range(64):
                order = [0, 1, 2, 3, 4, 3] if i%4 == 0 else ([0] if i%4 == 2 else [])
                rng.shuffle(order)
                tape = tuple((j, rng.randbytes((fixed+bridge)[j][1]-(fixed+bridge)[j][0])) for j in order)
                restore = (rng.randbytes(128), rng.randbytes(256)) if i in (29, 47) else ()
                call = Entry(b'x'*FULL if i%4 == 0 else b'', tape, abort=i%8 == 0,
                             reported=int(i%8 == 6), restore=restore)
                calls.append(call if i%8 != 3 else Entry(cache_at=3511, cache=b'cache'))
            compare(image, fixed, bridge, calls)

    def test_bad_proof_is_never_a_fallback(self):
        for sites in (None, ((False, 0),), ((s.BOARD-1, s.BOARD),), ((65535, 65537),),
                      ((s.BOARD+1, s.BOARD),)):
            self.assertRaises(ValueError, plan, 65536, (), sites)
        for writes in (((0, b'xx'),), ((True, b'x'),), ((1, b'x'),)):
            self.assertRaises(ValueError, compare, bytes(65536), ((65535, 65536),), (),
                              [Entry(writes=writes)])

    def test_prices(self):
        rows = dict(workloads())
        self.assertEqual(rows["four"], (7953920, 122368+36+6+64*(576+32+24)))
        self.assertEqual(rows["scrambled"], (7953920, 122368+36+6+64*(576+64+40)))
        self.assertEqual(rows["moving"], (7953920, 7953920))
        self.assertEqual(rows["dense gap 0"], (7953920, 7953920))
        self.assertEqual(rows["dense gap 1"], (7953920, 7953920+42+10*64))

    def test_guard_charges_entire_static_domain_and_dense_break_even(self):
        old, trial = dict(workloads()), dict(workloads(True))
        for key in ("four", "scrambled", "dense gap 0"):
            self.assertEqual(trial[key], old[key])
        self.assertEqual(trial["dense gap 1"], (7953920, 7953920))
        extents = [FULL, 0, 19, 256]*16 + [0]
        warm = sum(2*(256+max(x, y)+104*4)+16 for x, y in zip(extents, extents[1:]))
        self.assertEqual(trial["moving"], (7953920, 122368+42+warm))
        for gap, saved in ((27, 0), (28, 2)):
            a, b = compare(bytes(65536), ((s.OUTPUT, 65536-gap),), (),
                           [Entry(b'x'*FULL)], guarded=True)
            self.assertEqual(a-b, saved)

    def test_stride_covers_last_bridge_trap_reload_and_rejects_false_matches(self):
        sites = tuple((65532-512*i, 65536-512*i) for i in range(104))
        calls = [Entry(writes=((0, b'last'),), abort=True),
                 Entry(writes=((103, b'base'),), reported=2),
                 Entry(restore=(bytes(128), bytes(256)), writes=((0, b'last'),))]
        image = Random(77).randbytes(65536)
        record = plan(65536, sites[:-1], sites[-1:], guarded=True)
        self.assertEqual(PLAN.unpack(record)[1:6], (STRIDED, sites[-1][0], 4, 512, 104))
        a, b = compare(image, sites[:-1], sites[-1:], calls, guarded=True)
        self.assertEqual(b, 36 + 2 + 2*(a//4+6) + 2*(512+832+16))
        for adjacent in ((65531, 65535), (65532, 65535), (65531, 65536)):
            self.assertIsNone(plan(65536, sites[1:], (adjacent,), guarded=True))
        self.assertRaises(ValueError, plan, 65536, sites, ((65535, 65537),), guarded=True)


if __name__ == "__main__":
    if sys.argv[1:] in (["--prices"], ["--guarded"]):
        for key, values in workloads(sys.argv[1] == "--guarded"):
            print(key, *values)
    else:
        unittest.main()
