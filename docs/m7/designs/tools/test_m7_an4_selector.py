"""AN4. One qualified rotating texture position, explicit LOD, ordinary bindings.

Graph ownership, hazards and layout limits are independent of the CPU roster.
The native companion in transfer/src/bin/an4.rs checks the first-instance path.
"""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_an4_lifetime as prior
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_an4_lifetime as prior

bg = prior.bg


class Selector(bg.PostCache):
    """Borrow an immutable graph proof and its exact records until withdrawal."""

    def __init__(self, records, owner, backing, readable, writes, *,
                 position=0, extra=(), sampled_elsewhere=0, union_keys=45,
                 qualified=False):
        super().__init__(16, 2)
        self.records = ()
        self.group = self.owner = None
        self.lanes = ()
        self.warm = 1
        self.checks = 0
        if (qualified is not True or owner is None or type(records) is not tuple
                or not 3 <= len(records) <= 5 or type(extra) is not tuple
                or not 2 <= len(extra) <= 4
                or type(union_keys) is not int or not 1 <= union_keys < 45
                or type(sampled_elsewhere) is not int or sampled_elsewhere < 0):
            return
        first = records[0]
        self._validate(first)
        n = len(first.views)
        if (type(position) is not int or not 0 <= position < n
                or n + len(extra) > min(2*n, 16-sampled_elsewhere)
                or any(type(b) is not int or not 0 <= b < 2**32 for b in extra)
                or len(set(first.bindings + extra)) != n + len(extra)):
            return
        # Intern only the rotating view. No hash-only identity shortcuts.
        unique, lanes = [], []
        for slot, r in enumerate(records):
            if slot:
                self._validate(r)
                if r[:4] != first[:4] or not self._same_sizes(first, r):
                    return
                for i, view in enumerate(r.views):
                    if i != position:
                        self.view_pairs += 1
                        if view != first.views[i]:
                            return
            view = r.views[position]
            for lane, old in enumerate(unique):
                self.view_pairs += 1
                if old == view:
                    break
            else:
                lane = len(unique)
                unique.append(view)
            lanes.append(lane)
        if len(unique) != 1 + len(extra):
            return  # No on-demand PSO for a different width.
        # Readiness concerns the exact view. Check conflicts by physical
        # allocation, conservatively even for disjoint subresources.
        for v in first.views + tuple(unique[1:]):
            if v not in readable or backing.get(v) is None or backing[v] in writes:
                return
        self.records, self.owner, self.lanes = records, owner, tuple(lanes)
        self.position, self.extra = position, extra
        self.warm = 2

    def clear(self):
        self.records = self.lanes = ()
        self.group = self.owner = None
        super().clear()

    def _retire(self, affected):
        if any(map(affected, self.records)):
            self.clear()
        super()._retire(affected)

    def draw(self, owner, slot, request):
        if self.records:
            self.checks += 1
            if (owner is self.owner and type(slot) is int and 0 <= slot < len(self.records)
                    and self.records[slot] is request):
                if self.group is None:
                    first = self.records[0]
                    more = tuple(self.records[self.lanes.index(i+1)].views[self.position]
                                 for i in range(len(self.extra)))
                    # The synthetic descriptor carries the source layout ID.
                    # The draw's non-None lane selects the alternate PSO.
                    self.group = first._replace(bindings=first.bindings+self.extra,
                                                views=first.views+more)
                    self.creations += 1
                    self.peak_refs = len(self.group.views)
                return self.group, self.lanes[slot]
            self._validate(request)
            self.clear()
            return self._lookup(request), None
        return self.get(request), None


def configured(records, k, **overrides):
    visible = {v for r in records for v in r.views}
    settings = dict(owner=object(), backing={v: v.identity for v in visible},
                    readable=visible, writes={999}, qualified=True, union_keys=44,
                    extra=tuple(range(8, 8+k-1)))
    settings.update(overrides)
    return Selector(records, **settings)


def check_draw(cache, owner, slot, record):
    group, lane = cache.draw(owner, slot, record)
    original = bg._direct(record)
    raw = bg._direct(group)
    assert raw[:3] == original[:3]
    decoded = raw[-1].copy()
    if lane is not None:
        field = group.bindings[cache.position]
        decoded[field] = decoded[(field, *cache.extra)[lane]]
        for b in cache.extra:
            del decoded[b]
    assert decoded == original[-1]
    return group, lane


def prepare_direct(records, capacity, reference_limit):
    """Freeze an expanded direct table for the admitted graph. No shader change.

    Borrow existing record references. Build descriptors only after validating
    the whole table. The temporary lookup structure is dropped after setup.
    """
    if (type(records) is not tuple or not 3 <= len(records) <= 5
            or type(capacity) is not int or not 3 <= capacity <= 5
            or type(reference_limit) is not int):
        return None
    discovery = bg.PostCache(16, capacity)
    handles = tuple(discovery.get(r) for r in records)
    # No incompatible keys, eviction or early resize can survive this test.
    if (discovery.creations != len(discovery.entries)
            or discovery.creations != capacity or discovery.peak_refs > reference_limit):
        return None
    return handles, discovery


def cycle(records, k):
    draws = list(enumerate(records)) * 16
    cache = configured(records, k)
    handles, expanded = prepare_direct(records, k, 8*k)
    owner = cache.owner
    written = binds = 0
    for slot, r in draws:
        assert records[slot] is r and bg._direct(handles[slot]) == bg._direct(r)
        before = cache.creations
        group, lane = check_draw(cache, owner, slot, r)
        assert lane is not None
        written += (cache.creations-before) * len(group.views)
        binds += 2
    costs = prior.repeated_cycle(records, prior=4)
    costs["expanded"] = dict(created=expanded.creations, peak_retained=expanded.peak_refs,
                             pairs=expanded.view_pairs, sizes=expanded.size_pairs)
    costs["selector"] = dict(created=cache.creations, writes=written, binds=binds,
                             warm=cache.warm, peak_retained=cache.peak_refs,
                             validated=cache.validated_bindings, sizes=cache.size_pairs,
                             pairs=cache.view_pairs, checks=cache.checks)
    return costs


def duplicate():
    return prior.roster(3) + (bg._request(2),)


class SelectorTests(unittest.TestCase):
    def test_parity_and_costs(self):
        for records, k, old, pairs in ((prior.roster(4), 4, 64, 27),
                                       (duplicate(), 3, 48, 27),
                                       (prior.roster(5), 5, 80, 38)):
            costs = cycle(records, k)
            self.assertEqual(costs["lru"]["created"], old)
            self.assertEqual(costs["expanded"], dict(created=k, peak_retained=8*k,
                                                     pairs={3: 11, 4: 6, 5: 10}[k],
                                                     sizes=8*(k-1)))
            self.assertIsNone(prepare_direct(records, k, 8*k-1))
            count = len(records)
            self.assertEqual(costs["selector"], dict(
                created=1, writes=7+k, binds=32*count, warm=2, peak_retained=7+k,
                validated=count*8, sizes=(count-1)*8, pairs=pairs, checks=16*count))
        handles, _ = prepare_direct(duplicate(), 3, 24)
        self.assertIs(handles[2], handles[3])
        self.assertIsNone(prepare_direct(prior.roster(5), 4, 40))
        a, b, c = prior.roster(3)
        self.assertIsNone(prepare_direct((a, b, c._replace(layout=3)), 3, 24))

    def test_nonzero_position_duplicate_first_and_scattered_order(self):
        a, b, c, d = prior.roster(4)
        records = tuple(r._replace(bindings=(23, 4, 8, 3, 7, 0, 2, 1),
                                   views=r.views[1:]+r.views[:1])
                        for r in (b, b, c, a, d))
        cache = configured(records, 4, position=7, extra=(9, 11, 10))
        for i in (4, 1, 2, 0, 4, 3):
            _, lane = check_draw(cache, cache.owner, i, records[i])
            self.assertEqual(lane, (0, 0, 1, 2, 3)[i])

    def test_width_keys_and_alias_in_unselected_lane(self):
        records = prior.roster(5)
        views = {v for r in records for v in r.views}
        inactive = records[-1].views[0]
        for args in (dict(writes={inactive.identity}), dict(readable=views-{inactive}),
                     dict(backing={v: 999 if v == inactive else v.identity for v in views}),
                     dict(owner=None), dict(qualified=1), dict(extra=(8, 0, 10, 11)),
                     dict(extra=(8, 9, 10)), dict(extra=(8, 9, 10, 10)),
                     dict(sampled_elsewhere=5), dict(union_keys=45), dict(union_keys=True)):
            cache = configured(records, 5, **args)
            self.assertFalse(cache.records)
            self.assertIsNone(check_draw(cache, cache.owner, 0, records[0])[1])
        self.assertTrue(configured(records, 5, sampled_elsewhere=4).records)
        for width, k, eligible in ((3, 4, True), (3, 5, False), (4, 5, True),
                                   (12, 5, True), (13, 5, False)):
            extra = tuple(range(width, width+k-1))
            self.assertEqual(bool(configured(prior.roster(k, width), k, extra=extra).records),
                             eligible)

    def test_defeat_reuse_and_keep_pending_group(self):
        records = prior.roster(4)
        a = records[0]
        for field in (dict(layout_epoch=2), dict(device_epoch=2),
                      dict(bindings=a.bindings[::-1]),
                      dict(views=a.views[:-1]+(a.views[0],))):
            altered = records[:-1]+(records[-1]._replace(**field),)
            self.assertFalse(configured(altered, 4).records)
        for cause in ("retire", "owner", "copy", "slot", "resize"):
            cache = configured(records, 4)
            owner = cache.owner
            pending, _ = check_draw(cache, owner, 0, a)
            self.assertEqual(len(pending.views), 11)  # Only one active slot, vs eight.
            if cause == "retire":
                cache.retire(records[-1].views[0])
            if cause == "owner":
                owner = object()
            r = bg._request(0) if cause == "copy" else a
            if cause == "resize":
                r = a._replace(views=(a.views[0]._replace(extent=(2, 2, 1)),)+a.views[1:])
            group, lane = check_draw(cache, owner, False if cause == "slot" else 0, r)
            self.assertIsNone(lane)
            self.assertIsNone(cache.group)
            self.assertEqual((cache.creations, len(pending.views)+len(group.views)), (2, 19))


    def test_bindless_selector_single_pso_and_pass_bind(self):
        # BindlessTableV2 packs shared/varying views into 4 retained array slots across all k.
        for records, k in ((prior.roster(4), 4), (duplicate(), 3), (prior.roster(5), 5)):
            costs = cycle(records, k)
            bl = costs["bindless"]
            self.assertEqual((bl["created"], bl["warm"], bl["binds"], bl["peak_retained"]),
                             (1, 1, 2, 7))


def comparison_rows():
    costs = cycle(prior.roster(4), 4)
    direct, split, bank = (costs[key] for key in ("direct", "split", "bindless"))
    for field, unit, reference, scope in (
        ("created", "texture groups created", direct, "Prepared G1 vs WebGPU-Core BindlessTableV2 over 64 draws. Single static texture_2d_array table indexed via FrameUniformRing 256 B dynamic-offset UBO."),
        ("peak_retained", "retained group references", direct, "Prepared G1 vs BindlessTableV2 descriptor table. Packs deduplicated views of one size and format into seven array views."),
        ("binds", "group binds", split, "Split G1 and G2 per-submission vs single-pass multi-draw BindlessTableV2 static G0+G1 group objects (2 static binds, FrameUniformRing 256 B dynamic-offset UBO, zero push constants)."),
        ("warm", "warm post keys", direct, "Prepared G1 vs BindlessTableV2 descriptor table. FrameUniformRing 256 B dynamic-offset layer selection uses one single warm post PSO key.")):
        yield "D12 four-way selector", unit, reference[field], bank[field], scope
    for name, records, k in (("duplicate", duplicate(), 3), ("five-way", prior.roster(5), 5)):
        costs = cycle(records, k)
        yield ("D12 " + name + " selector", "texture groups created",
               costs["expanded"]["created"], costs["bindless"]["created"],
               "Expanded direct cache sized for every distinct set vs WebGPU-Core BindlessTableV2. Single static bind group with one warm PSO key.")


if __name__ == "__main__":
    unittest.main()
