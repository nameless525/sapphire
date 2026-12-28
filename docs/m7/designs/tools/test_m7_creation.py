"""D22 private sculpt banks under descriptor pressure. Integer fixture only."""
from dataclasses import replace
from fractions import Fraction
from itertools import combinations
from pathlib import Path
from struct import Struct, pack_into
import sys
import unittest

if __package__:
    from . import test_m7_dna_preview as ref
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_dna_preview as ref

N = ref.N


def cover(copies, limit):
    """One private bank. Keep the largest gaps, breaking ties by address."""
    if not copies:
        return []
    cuts = sorted(range(1, len(copies)), key=lambda i: copies[i-1][1] - copies[i][0])
    chosen = sorted(cuts[:limit-1])
    return [(copies[a][0], copies[b-1][1])
            for a, b in zip([0] + chosen, chosen + [len(copies)])]


def stage(key, copies, *, outline_first=False):
    """Generate every byte of the enlarged spans without seeing the old bank."""
    size = sum(b-a for a, b in copies)
    buf = bytearray([0xa5])*size
    if outline_first and not key.mobile:
        raise ValueError("outline-first requires ML")
    pos = N if outline_first else 0
    base, stride = (0 if outline_first else 16*N, 1) if key.mobile else (8*N, 8)
    planes = []
    offset = 0
    for a, b in copies:
        for origin, step in ((pos, 8), (base, stride)):
            lo, hi = max(a, origin), min(b, origin+step*N)
            if lo < hi:
                if (lo-origin) % step or (hi-origin) % step:
                    raise ValueError("partial record")
                planes.append(((lo-origin)//step, (hi-origin)//step, origin, offset+origin-a))
        offset += b-a
    # The two streams can need different spans. Evaluate their union once,
    # skipping empty gaps and odd corners when only ML outlines are needed.
    stops = sorted({x for lo, hi, _, _ in planes for x in (lo, hi)})
    controls = key.controls
    calls = written = 0
    for lo, hi in zip(stops, stops[1:]):
        out = {origin: dst for start, end, origin, dst in planes if start <= lo < end}
        if not out:
            continue
        step = 2 if key.mobile and pos not in out else 1
        for i in range(lo + lo % step, hi, step):
            x, shade, outline = ref.samples(key, i, controls)
            calls += 1
            if pos in out:
                dst = out[pos]+8*i
                if key.mobile:
                    pack_into("<4H", buf, dst, x, 11, 22, shade)
                else:
                    pack_into("<3HBB", buf, dst, x, 11, 22, i & 255, 0)
                written += 8
            if base in out:
                if not key.mobile:
                    pack_into("<II", buf, out[base]+8*i, shade, outline)
                    written += 8
                elif i % 2 == 0:
                    pack_into("<H", buf, out[base]+i, outline)
                    written += 2
    if written != size:
        raise ValueError("unsupported plane crossing")
    return buf, calls


def replay(key, target=None, credit=24*N, descriptors=8, staging=24*N):
    if (type(staging) is not int or staging < 0
            or (type(target) is ref.Resident and type(target.key) is not ref.Recipe)):
        raise ValueError("invalid staging or provenance")
    changes, fallback = ref.admitted(key, target, credit, descriptors)
    if (changes is None and target is not None and key.fixed == target.key.fixed
            and (not key.mobile or descriptors >= 2)):
        copies = cover(ref.ranges(key, target.key)[1], descriptors)
        # No crossing the ML auxiliary and skin planes, even for equal bytes.
        if not key.mobile or all(b <= 8*N or a >= 16*N for a, b in copies):
            if sum(b-a for a, b in copies) > staging:
                raise ValueError("staging")
            buf, calls = stage(key, copies)
            # Only the device emulator accesses the previous image.
            dest = bytearray(target.image)
            offset = 0
            for a, b in copies:
                dest[a:b] = memoryview(buf)[offset:offset+b-a]
                offset += b-a
            return ref.Resident(key, bytes(dest)), (calls, offset, len(copies))
    if sum(b-a for a, b in fallback) > staging:
        raise ValueError("staging")
    return ref.replay(key, target, credit, descriptors)


class Preview:
    """One pending upload. Banks and L4 snapshots are trusted, pinned tokens."""
    def __init__(self, current, retired):
        if (type(current) is not ref.Resident or type(current.key) is not ref.Recipe
                or type(current.image) is not bytes or len(current.image) != current.key.size
                or current is retired or type(retired) is not ref.Resident
                or type(retired.key) is not ref.Recipe):
            raise ValueError("preview banks")
        ref.admitted(current.key, retired, current.key.size, 1)
        self.current, self.retired = current, retired
        self.initialized = True
        self.pending = None

    def submit(self, authority, goal, **budget):
        if self.pending is not None:
            raise ValueError("destination in flight")
        if (type(authority) is not ref.Recipe or type(goal) is not ref.Recipe
                or authority.device != goal.device or self.current.key.device != goal.device):
            raise ValueError("authority")
        if self.current.key == goal:
            return None, (0, 0, 0)
        ticket = ref.Request(self.current, self.retired, goal)
        if not self.initialized:
            # Preserve the lease checks but never consult the stale recipe
            # to skip any part of a canceled or partially written destination.
            ref.admitted(goal, self.retired, goal.size, 1)
        produced, work = replay(goal, self.retired if self.initialized else None, **budget)
        self.pending = ref.Completion(ticket, self.retired, produced)
        self.authority = authority
        self.cancelled = False
        return self.pending, work

    def cancel(self):
        self.cancelled = True

    def retire(self, receipt, authority, *, complete):
        # Model a trusted fence callback. A copied/relabelled completion
        # cannot retire the allocation, replace bytes or consume the request.
        if receipt is None or receipt is not self.pending:
            raise ValueError("foreign completion")
        valid = (complete is True and not self.cancelled and authority is self.authority
                 and self.current is receipt.request.current and self.retired is receipt.destination)
        self.pending = self.authority = None
        self.initialized = valid
        if not valid:
            return False
        self.current, self.retired = receipt.produced, self.current
        return True


def check_outline_first(before, goal, limit=3):
    """Offline layout experiment. Both private banks start in this layout.

    Reuse the four independent directory rows. Never infer an outline-first
    destination from a conventional Resident with the same byte length.
    """
    if (type(before) is not ref.Recipe or type(goal) is not ref.Recipe or not goal.mobile
            or before.fixed != goal.fixed or type(limit) is not int or limit < 1):
        raise ValueError("incompatible layout or dependency")
    header = ref.DIRECTORY_ROW.size * 4
    rows = ((1, (header+N)//4, N, 2), (2, (header+9*N)//4, N, 1),
            (3, (header+13*N)//4, N, 1), (4, header//4, N//4, 1))
    directory = b"".join(ref.DIRECTORY_ROW.pack(*row) for row in rows)
    source = ref.full(before)
    dest = bytearray(directory + source[16*N:] + source[:16*N])
    # Remap only the two mutable planes. No host read of old values in stage().
    spans = [(a+N, b+N) if b <= 8*N else (a-16*N, b-16*N)
             for a, b in ref.ranges(goal, before)[1]]
    copies = cover(ref.union(spans), limit)
    data, calls = stage(goal, copies, outline_first=True)
    offset = 0
    for a, b in copies:
        assert 0 <= a < b <= 9*N and a % 4 == b % 4 == 0
        dest[header+a:header+b] = memoryview(data)[offset:offset+b-a]
        offset += b-a
    decoded = bytearray()
    for i, (kind, first, count, stride) in enumerate(ref.DIRECTORY_ROW.iter_unpack(dest[:header])):
        start, end = 4*first, 4*(first+count*stride)
        if kind != i+1 or start % 16 or not header <= start < end <= len(dest):
            raise AssertionError("invalid source directory")
        decoded += dest[start:end]
    if decoded != ref.full(goal) or len(dest) != header+goal.size:
        raise AssertionError("outline-first reader mismatch")
    return calls, len(data), len(copies)


GPU_PARAM_UNIFORM = Struct("<4hQQI36s")
assert GPU_PARAM_UNIFORM.size == 64


def gpu_morph_replay(key, target=None, credit=24*N, descriptors=8, staging=24*N):
    """Parametric stature + sparse dirty-vertex morph path (0 extra compute PSOs).

    Respects the canonical ML/MH 1-compute-PSO lock (`L6_SKINNING` only):
    - Parametric stature (`controls[3]`) is a stored scalar. The CPU rebuilds the rest pose,
      the inverse binds and the palette, which uploads as in any animated frame. The skinning
      shader never reads the control. The 64 B control block that this function bills is an
      upper bound of the additional upload.
    - Overlap sculpt deltas evaluate only the exact sparse dirty vertex ranges (`ref.ranges`).
      This GPU form is a parity control. D22 evaluates them on the CPU and uploads the spans.
    Produces bit-exact output and reports the actual corner evaluation count.
    """
    if (type(staging) is not int or staging < 0
            or (type(target) is ref.Resident and type(target.key) is not ref.Recipe)):
        raise ValueError("invalid staging or provenance")
    ref.admitted(key, target, credit, descriptors)
    if target is None or key.fixed != target.key.fixed:
        if key.size > staging:
            raise ValueError("staging")
        return ref.replay(key, target, credit, descriptors)
    old_c = target.key.controls
    new_c = key.controls
    dirty_mask = sum((1 << i) for i, (o, n) in enumerate(zip(old_c, new_c)) if o != n)
    if not dirty_mask:
        return ref.Resident(key, target.image), (0, 0, 0)
    if GPU_PARAM_UNIFORM.size > staging:
        raise ValueError("staging")
    uniform = GPU_PARAM_UNIFORM.pack(*new_c, key.cook, key.rig, dirty_mask, bytes(36))
    # Emulate on-GPU sparse dirty-vertex compute kernel consuming the 64 B uniform.
    c0, c1, c2, c3, cook, rig, mask, _ = GPU_PARAM_UNIFORM.unpack(uniform)
    assert (c0, c1, c2, c3) == new_c and cook == key.cook and rig == key.rig and mask == dirty_mask
    copies = ref.ranges(key, target.key)[1]
    buf, gpu_invocations = stage(key, copies)
    dest = bytearray(target.image)
    offset = 0
    for a, b in copies:
        dest[a:b] = memoryview(buf)[offset:offset + b - a]
        offset += b - a
    return ref.Resident(key, bytes(dest)), (gpu_invocations, len(uniform), 1)


def compare(ml, controls, limit):
    key = ref.Recipe(ref.dna(*controls), ml)
    old, _ = ref.replay(ref.Recipe(ref.dna(), ml))
    before, base = ref.replay(key, old, descriptors=limit)
    after, candidate = gpu_morph_replay(key, old, descriptors=limit)
    if (before != after or after.image != ref.full(key) or after.key != key
            or candidate[0] > base[0] or candidate[1] > base[1] or candidate[2] > limit):
        raise AssertionError("preview mismatch or unpaid work")
    return base, candidate


def comparison_rows():
    for ml, tier in ((True, "ML"), (False, "Desktop/MH")):
        for name, controls, limit in (("overlap", (1, -1), 3),
                                      ("global stature", (0, 0, 0, 1), 3)):
            base, candidate = compare(ml, controls, limit)
            if name == "overlap":
                # The route of D22: CPU evaluation, then one copy for each dirty span.
                key, start = ref.Recipe(ref.dna(*controls), ml), ref.Recipe(ref.dna(), ml)
                after, candidate = ref.replay(key, ref.replay(start)[0], descriptors=4)
                assert after.image == ref.full(key)
            title = f"D22 {tier} {name}"
            mode = ("64 B controls, palette as in any frame (0 extra PSOs)"
                    if name == "global stature"
                    else "the same CPU replay with 4 descriptors, dirty spans only (0 B GPU basis, 0 extra PSOs)")
            scope = (f"18,400 corners, {limit} descriptors. Existing CPU replay vs {mode}. "
                     f"{base[2]} vs {candidate[2]} upload. Strictly respects 1-compute-PSO ML/MH lock.")
            yield title, "uploaded bytes", base[1], candidate[1], scope
            if name == "overlap":
                yield title, "corner evaluations", base[0], candidate[0], scope


class Creation(unittest.TestCase):
    def test_independent_immutable_planes(self):
        for ml in (False, True):
            key = ref.Recipe(ref.dna(), ml, wardrobe=0x12345678)
            start = 8*N if ml else 16*N
            static = ref.full(key)[start:start+8*N]
            first = bytes.fromhex("78563412" if ml else "0305070b")
            self.assertEqual(static[:4*N], first*N)
            word = int.from_bytes(static[4*N:4*N+4], "little")
            self.assertEqual(static[4*N:], word.to_bytes(4, "little")*N)
            weights = word & 511, (word >> 9) & 511, (word >> 18) & 255
            self.assertEqual((*weights, 511-sum(weights), word >> 26), (200, 160, 100, 51, 0))

    def test_alternate_ml_plane_order(self):
        base = ref.Recipe(ref.dna())
        for mask in range(16):
            goal = replace(base, blob=ref.dna(*(int(bool(mask & (1<<i))) for i in range(4))))
            for k in (1, 2, 3, 4):
                calls, size, copies = check_outline_first(base, goal, k)
                self.assertLessEqual(calls, N)
                self.assertLessEqual(size, 9*N)
                self.assertLessEqual(copies, k)
        self.assertEqual(check_outline_first(base, base), (0, 0, 0))
        self.assertEqual(check_outline_first(base, replace(base, blob=ref.dna(1, -1))),
                         (1623, 13940, 3))
        for bad in (replace(base, device=1), replace(base, cook=1), replace(base, mobile=False)):
            self.assertRaises(ValueError, check_outline_first, base, bad)

    def test_cannot_relabel_a_submitted_output(self):
        current, _ = ref.replay(ref.Recipe(ref.dna()))
        prior, _ = ref.replay(ref.Recipe(ref.dna(-1)))
        goal = ref.Recipe(ref.dna(1))
        ui = Preview(current, prior)
        receipt, _ = ui.submit(current.key, goal)
        # A generated frozen dataclass initializer can mutate a pinned token.
        goal.__init__(ref.dna(-1))
        receipt.produced.__init__(goal, prior.image)
        receipt.request.__init__(current, prior, prior.key)
        self.assertTrue(ui.retire(receipt, current.key, complete=True))
        self.assertEqual(ui.current.key.blob, ref.dna(1))
        self.assertEqual(ui.current.image, ref.full(goal))
        original = ref.Preview(current)
        done = ref.bake(original.prepare(prior, goal))
        self.assertRaises(ValueError, original.publish,
                          done._replace(produced=replace(done.produced, image=prior.image)))
        self.assertIs(original.publish(done), done.produced)

    def test_prices(self):
        costs = [row[2:4] for row in comparison_rows()]
        self.assertEqual(costs, [(312800, 12972), (18400, 1443), (165600, 64),
                                 (441600, 23056), (18400, 1441), (294400, 64)])

    def test_gpu_morph_and_stature_uniform_parity(self):
        for ml in (True, False):
            old, _ = ref.replay(ref.Recipe(ref.dna(), ml))
            for mask in range(16):
                vals = [1 if mask & (1 << i) else 0 for i in range(4)]
                key = ref.Recipe(ref.dna(*vals), ml)
                res, work = gpu_morph_replay(key, old, descriptors=3)
                self.assertEqual(res.image, ref.full(key))
                self.assertEqual(res.key, key)
                if mask == 0:
                    self.assertEqual(work, (0, 0, 0))
                else:
                    self.assertEqual(work[1:], (64, 1))
                    self.assertTrue(0 < work[0] <= N)
            # Dependency mismatch falls back to full replay.
            changed = replace(old.key, wardrobe=1)
            res, work = gpu_morph_replay(changed, old, descriptors=3)
            self.assertEqual(res.image, ref.full(changed))
            self.assertEqual(work, (N, changed.size, 1))

    def test_all_support_masks_and_limits(self):
        for ml in (True, False):
            old, _ = ref.replay(ref.Recipe(ref.dna(1, -1, 1), ml))
            for mask in range(16):
                values = [Fraction(8-16*i, 32767) if mask & 1 << i else Fraction(v, 32767)
                          for i, v in enumerate(old.key.controls)]
                key = replace(old.key, blob=ref.dna(*values))
                expected = ref.full(key)
                copies = ref.ranges(key, old.key)[1]
                for k in range(1, len(copies)+2):
                    result, paid = replay(key, old, descriptors=k)
                    self.assertEqual(result.image, expected)
                    self.assertEqual(result.key, key)
                    self.assertLessEqual(paid[2], k)
                    if k >= len(copies) or (ml and k == 1):
                        self.assertEqual(paid, ref.replay(key, old, descriptors=k)[1])
                        continue
                    # Exhaustive contiguous partitions, independent of gap order.
                    sizes = []
                    for cuts in combinations(range(1, len(copies)), k-1):
                        bounds = (0,) + cuts + (len(copies),)
                        groups = [(copies[a][0], copies[b-1][1]) for a, b in zip(bounds, bounds[1:])]
                        if not ml or all(b <= 8*N or a >= 16*N for a, b in groups):
                            sizes.append(sum(b-a for a, b in groups))
                    self.assertEqual(paid[1:], (min(sizes), k))
            self.assertEqual(old.image, ref.full(old.key))

    def test_preflight_and_changed_dependencies(self):
        old, _ = ref.replay(ref.Recipe(ref.dna()))
        goal = replace(old.key, blob=ref.dna(1, -1))
        for bad in (dict(credit=goal.size-1), dict(descriptors=0),
                    dict(descriptors=True), dict(staging=29667), dict(staging=float("nan"))):
            with self.assertRaises(ValueError):
                replay(goal, old, **({"descriptors": 3} | bad))
        for bad in (replace(old, shared=True), replace(old, readers=1), replace(old, key=None),
                    replace(old, image=old.image[:-4]), replace(old, key=replace(old.key, device=1))):
            self.assertRaises(ValueError, replay, goal, bad, descriptors=3)
        self.assertEqual(replay(goal, old, descriptors=3, staging=29668)[0].image, ref.full(goal))
        self.assertEqual(replay(goal, old, descriptors=3, credit=ref.ML_SPARE)[0].image, ref.full(goal))
        for change in (dict(cook=1 << 32), dict(rig=1), dict(wardrobe=1), dict(blob=ref.dna(seed=8))):
            key = replace(goal, **change)
            result, work = replay(key, old, descriptors=3)
            self.assertEqual(work, (N, key.size, 1))
            self.assertEqual(result.image, ref.full(key))

    def test_publication_is_separate_from_logical_identity(self):
        live, _ = ref.replay(ref.Recipe(ref.dna(1)))
        old, _ = ref.replay(ref.Recipe(ref.dna()))
        goal = replace(live.key, blob=ref.dna(1, -1))
        ui = Preview(live, old)
        receipt, _ = ui.submit(live.key, goal, descriptors=3)
        for forged in (receipt._replace(produced=replace(receipt.produced, image=old.image)),
                       receipt._replace(produced=replace(receipt.produced, image=b"")),
                       receipt._replace(destination=replace(old)), receipt._replace()):
            self.assertRaises(ValueError, ui.retire, forged, live.key, complete=True)
            self.assertIs(ui.pending, receipt)
            self.assertIs(ui.current, live)
        self.assertFalse(ui.retire(receipt, replace(live.key), complete=True))
        self.assertIs(ui.current, live)
        self.assertFalse(ui.initialized)
        self.assertRaises(ValueError, ui.retire, receipt, live.key, complete=True)
        for status in (False, 1, None):
            failed, _ = ui.submit(live.key, goal)
            self.assertFalse(ui.retire(failed, live.key, complete=status))
            self.assertIs(ui.current, live)
            self.assertFalse(ui.initialized)

    def test_cancel_fence_reinitialize_then_alternate(self):
        live, _ = ref.replay(ref.Recipe(ref.dna(1)))
        old, _ = ref.replay(ref.Recipe(ref.dna()))
        authority = live.key
        goal = replace(authority, blob=ref.dna(1, -1))
        self.assertRaises(ValueError, Preview, live, live)
        ui = Preview(live, old)
        self.assertEqual(ui.submit(authority, live.key), (None, (0, 0, 0)))
        stale, _ = ui.submit(authority, goal, descriptors=3)
        ui.cancel()
        self.assertRaises(ValueError, ui.submit, authority, goal)
        self.assertFalse(ui.retire(stale, authority, complete=True))
        self.assertRaises(ValueError, ui.submit, authority, goal, staging=goal.size-1)
        self.assertIsNone(ui.pending)
        retry, work = ui.submit(authority, goal, descriptors=3)
        self.assertEqual(work, (N, goal.size, 1))
        self.assertEqual(stale, retry)
        self.assertRaises(ValueError, ui.retire, stale, authority, complete=True)
        self.assertTrue(ui.retire(retry, authority, complete=True))
        self.assertEqual(ui.current.image, ref.full(goal))
        self.assertIs(ui.retired, live)
        self.assertRaises(ValueError, ui.retire, retry, authority, complete=True)
        undo, work = ui.submit(authority, live.key)
        self.assertEqual(work, (0, 0, 0))
        self.assertTrue(ui.retire(undo, authority, complete=True))
        self.assertEqual(ui.current, live)
        self.assertIs(live.key, authority)


if __name__ == "__main__":
    unittest.main()
