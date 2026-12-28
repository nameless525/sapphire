"""AN4 closed post roster against the M6 create-before-replace order.

A request is a texture descriptor, not a group identity. Groups are numbered
at creation. Submissions can pin multiple incarnations of the same descriptor.
"""
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import bind_groups as bg
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import bind_groups as bg


def replay(records, draws, route, *, prior=0, completions=None, retire=None):
    """Measure per-position counts, one ordered submission per draw.

    The graph owns the same records in each arm. Handles borrow them. Clones
    count only the M6 host keys. Each distinct live GPU group adds a separate
    view vector. No backing sizes, driver bytes or timing are inferred.
    """
    if route == "bindless":
        cache = bg.BindlessTable(records, capacity=16, funded=True)
    else:
        cache = bg.ResolvedPost(records, route=route, funded=True, keys=2, groups=3)
    queue, owned = [], {}
    serial = through = binds = descriptor_writes = clones = 0
    peak_live = peak_retained = peak_host = peak_distinct = peak_leases = 0
    roster = bool(cache.roster)
    bound_bindless = None
    reference = []
    for index, (slot, request) in enumerate(draws):
        done = max(0, index - prior) if completions is None else completions[index]
        if type(done) is not int or not through <= done <= index:
            raise ValueError("invalid ordered fence")
        del queue[:done - through]
        through = done
        for epoch, view in (retire or {}).get(index, ()):
            cache.retire(view, device_epoch=epoch)
            reference = [r for r in reference if r.device_epoch != epoch or
                         all(v[:2] != view[:2] for v in r.views)]
            owned = {id(g): owned[id(g)] for g in cache.retained()}
        # Resolve each returned binding against the independent dense oracle.
        before = cache.creations
        if route == "bindless":
            group, indices = cache.resolve(request, slot)
            chosen = (group,)
            if roster and not cache.roster:
                owned.clear()
                roster = False
            assert bg._decode_bindless(group, indices, request.bindings) == bg._direct(request)
        else:
            chosen = cache.get(request, slot)
            if roster and not cache.roster:
                owned.clear()
                roster = False
            pairs = [(b, tuple(v)) for g in chosen for b, v in zip(g.bindings, g.views)]
            assert len(dict(pairs)) == len(pairs) == len(request.bindings)
            assert dict(pairs) == bg._direct(request)[-1]
            assert all(g[:3] == request[:3] for g in chosen)
        if not roster:
            # At a size miss M6 clears the last slot *before* creation.
            # The other slot survives until the new group has been created.
            if reference and reference[0][:4] != request[:4]:
                reference.clear()
                owned.clear()
            if reference and any(a.extent != b.extent
                                 for a, b in zip(reference[0].views, request.views)):
                owned.pop(id(reference[0]))
                reference.clear()
            miss = request not in reference
            assert cache.creations - before == int(miss)
            if miss:
                clones += len(request.views)
            reference = [chosen[0]] + [g for g in reference if g != request][:1]
            assert cache.entries == reference
        for group in chosen:
            if id(group) not in owned:
                serial += 1
                descriptor_writes += len(group.views)
                owned[id(group)] = serial, group
        assert serial == cache.creations
        if route == "bindless" and roster:
            # Single-pass multi-draw WebGPU-Core BindlessTableV2: static G0 (FrameUniformRing
            # 256 B dynamic-offset UBO) + static texture_2d_array table G1 are bound once per
            # pass (or upon group recreation after retirement); per-draw textures select array
            # layers via dynamic UBO offsets without push constants or rebinding G0/G1 groups.
            if chosen[0] is not bound_bindless:
                binds += 1 + len(chosen)
                bound_bindless = chosen[0]
        else:
            binds += 1 + len(chosen)  # G0 plus every texture group in this submission
            bound_bindless = None
        queue.append(tuple(owned[id(g)] for g in chosen))
        peak_leases = max(peak_leases, sum(map(len, queue)))
        live = dict(owned.values())
        for batch in queue:
            live.update(batch)
        peak_live = max(peak_live, sum(len(g.views) for g in live.values()))
        peak_distinct = max(peak_distinct, len({(g.device_epoch, v)
                                                for g in live.values() for v in g.views}))
        owned = {id(g): owned[id(g)] for g in cache.retained()}
        retained = sum(len(g.views) for _, g in owned.values())
        peak_retained = max(peak_retained, retained)
        if not roster:
            peak_host = max(peak_host, retained)
    queue.clear()
    assert peak_retained == cache.peak_refs
    return dict(created=serial, writes=descriptor_writes, binds=binds, warm=cache.warm_keys,
                peak_live=peak_live, peak_distinct=peak_distinct, peak_retained=peak_retained,
                drained=sum(len(g.views) for _, g in owned.values()), queue_leases=peak_leases,
                producer_bindings=sum(len(r.views) for r in records),
                clone_writes=clones, host_keys=peak_host, validated=cache.validated_bindings,
                pairs=cache.view_pairs, sizes=cache.size_pairs, selectors=cache.selectors,
                identities=cache.identities, drops=cache.drops)


def roster(count, width=8):
    return tuple(bg._request(i, width) for i in range(count))


def repeated_cycle(records, prior=0):
    draws = list(enumerate(records)) * 16
    return {route: replay(records, draws, route, prior=prior)
            for route in ("lru", "direct", "split", "bindless")}


def duplicate_cycle():
    return repeated_cycle(roster(3) + (bg._request(2),))


class ResolvedPostTests(unittest.TestCase):
    def test_creation_peak_bindings_and_full_work(self):
        records = roster(4)
        drained = repeated_cycle(records)
        pending = repeated_cycle(records, prior=4)
        for route, expected in (
            # Groups, descriptor entries, binds, keys, retained refs, transient
            # refs, queued peak, cloned key writes, view and size comparisons.
            ("lru", (64, 512, 128, 1, 16, 24, 40, 512, 125, 504)),
            ("direct", (4, 32, 128, 1, 32, 32, 32, 0, 6, 24)),
            ("split", (5, 11, 192, 2, 11, 11, 11, 0, 28, 24)),
        ):
            cold, busy = drained[route], pending[route]
            self.assertEqual((cold["created"], cold["writes"], cold["binds"], cold["warm"],
                              cold["peak_retained"], cold["peak_live"], busy["peak_live"],
                              cold["clone_writes"], cold["pairs"], cold["sizes"]), expected)
            self.assertEqual(busy["producer_bindings"], 32)
            self.assertEqual(busy["peak_distinct"], 11)
            self.assertEqual(busy["queue_leases"], 10 if route == "split" else 5)
            self.assertEqual(busy["host_keys"], 16 if route == "lru" else 0)
            self.assertEqual(busy["identities"], 0 if route == "lru" else 64)
            self.assertEqual(busy["validated"], 512 if route == "lru" else 32)

    def test_unsupported_duplicate_and_adverse_rosters(self):
        for count in (1, 2, 5, 6, 17):
            costs = repeated_cycle(roster(count), prior=5)
            old = costs["lru"]
            for route in ("direct", "split"):
                self.assertEqual(costs[route], old)
            self.assertEqual(old["created"], count if count <= 2 else count*16)
        costs = duplicate_cycle()
        old = costs["lru"]
        for route in ("direct", "split"):
            result = costs[route]
            self.assertEqual(result["created"], old["created"])
            self.assertEqual(result["pairs"] - old["pairs"], 13)
            self.assertEqual(result["validated"] - old["validated"], 32)
            self.assertEqual(result["selectors"], 0)
        records = roster(4)
        # Two hot slots in a larger roster never needed a larger cache.
        hot = list(enumerate(records[:2])) * 32
        self.assertEqual([replay(records, hot, route)["created"]
                          for route in ("lru", "direct", "split")], [2, 2, 3])
        # With renewed equal copies, cold restart can lose a real hit.
        drift = [(0, records[0]), (0, bg._request(0))]
        self.assertEqual([replay(records, drift, route, prior=1)["created"]
                          for route in ("lru", "direct", "split")], [1, 2, 3])

    def test_reject_unfunded_partial_layout_and_mutable_keys(self):
        records = roster(4)
        for args in (dict(funded=1), dict(funded=False), dict(keys=1),
                     dict(groups=2), dict(groups=True), dict(keys=2.0)):
            config = dict(funded=True, keys=2, groups=3)
            config.update(args)
            self.assertFalse(bg.ResolvedPost(records, route="split", **config).roster)
        self.assertFalse(bg.ResolvedPost(records, route="direct").roster)
        self.assertFalse(bg.ResolvedPost(roster(4, 1), route="split", funded=True,
                                        keys=2, groups=3).roster)
        a = records[0]
        for changed in (a._replace(layout_epoch=2), a._replace(device_epoch=2),
                        a._replace(bindings=a.bindings[::-1]),
                        a._replace(views=a.views[:-1]+(a.views[-1]._replace(extent=(3, 3, 3)),))):
            self.assertFalse(bg.ResolvedPost(records[:-1]+(changed,), route="direct",
                                            funded=True).roster)
        cache = bg.ResolvedPost(records, route="direct", funded=True)
        cache.get(a, 0)
        for bad in (a._replace(bindings=(1,)*8), a._replace(views=list(a.views))):
            with self.assertRaises(ValueError):
                cache.get(bad, 0)
            self.assertEqual(cache.retained(), (a,))
        cache.retire(records[-1].views[0], device_epoch=1)
        self.assertFalse(cache.roster or cache.retained())  # Even an unfilled slot.

    def test_resize_and_drift_while_pending(self):
        records = roster(4)
        a = records[0]
        changed = a._replace(views=a.views[:-1]+(a.views[-1]._replace(extent=(3, 3, 3)),))
        draws = list(enumerate(records[:2])) + [(0, changed)]
        self.assertEqual(replay(records, draws, "lru")["peak_live"], 16)
        self.assertEqual(replay(records, draws, "lru", prior=2)["peak_live"], 24)
        for route, peak in (("direct", 40), ("split", 19)):
            draws = list(enumerate(records)) + [(0, changed)]
            result = replay(records, draws, route, prior=4)
            self.assertEqual((result["peak_live"], result["drained"], result["drops"]),
                             (peak, 8, 1))
            for slot in (-1, None, False, 0.0, 1, 4):
                cache = bg.ResolvedPost(records, route=route, funded=True, keys=2, groups=3)
                cache.get(a, 0)
                self.assertEqual(cache.get(a, slot), (a,))
                self.assertEqual(cache.drops, 1)

    def test_same_uniform_view_replacement_and_retirement(self):
        # Retired line 47 control (M6 4aee1aae foliage_field.rs:782-829). M6 G4d removed
        # this binding. The field now takes one ground word per run. The case still shows
        # that a buffer key alone misses a changed view. Terrain and field shared a
        # 624 B range. Without terrain the fallback used a zeroed range and
        # two one-texel views (RGBA16Uint, RGBA8UnormSrgb). Logical bytes only.
        size = 400 + 6*16 + 8*16
        self.assertEqual((size, size + 8 + 4), (624, 636))
        # Model two simultaneous slices if M7 suballocates the uniform.
        # Only the offset is aligned. The dedicated M6 buffer fits exactly.
        alignment = 256
        stride = (size + alignment - 1) // alignment * alignment
        self.assertEqual(stride, 768)

        def field_key(uniform, textures, capacity):
            bg._validate(textures, 2)
            _, _, offset, length = uniform
            if (textures.bindings != (11, 17) or any(type(x) is not int or x < 0 for x in uniform)
                    or offset % alignment or length < size or offset + length > capacity):
                raise ValueError("invalid field ground binding")
            return uniform, textures

        same_buffer = (77, 1, 0, size)
        records = tuple(r._replace(bindings=(11, 17)) for r in roster(3, 2))
        a = records[0]
        self.assertEqual(field_key(same_buffer, a, size), (same_buffer, a))
        for offset, length, capacity in ((0, 400, size), (0, 496, size), (0, size-1, size),
                                         (size, size, 2*stride), (stride, size, stride+size-1)):
            with self.assertRaises(ValueError):
                field_key((77, 1, offset, length), a, capacity)
        for i in (0, 1):
            old = a.views[i]
            changed = a._replace(views=a.views[:i]+(old._replace(generation=2),)+a.views[i+1:])
            # Emulate the old "same uniforms" fast path, with all other
            # inputs stable. A range change also needs a fresh binding.
            history = [(same_buffer, a), (same_buffer, changed),
                       ((77, 1, stride, size), changed), ((77, 2, stride, size), changed)]
            by_buffer, full = {}, {}
            stale = []
            for uniform, textures in history:
                expected = (uniform, bg._direct(textures))
                cached = by_buffer.setdefault(uniform[:2], expected)
                stale.append(cached != expected)
                key = field_key(uniform, textures, 2*stride)
                self.assertEqual(full.setdefault(key, expected), expected)
            self.assertEqual(stale, [False, True, True, False])
            draws = list(enumerate(records)) + [(0, changed)] * 3
            retired = {3: [(1, old._replace(extent=(1, 1, 1)))]}
            for route in ("direct", "split"):
                result = replay(records, draws, route, prior=5, retire=retired)
                self.assertEqual((result["drops"], result["drained"]), (1, 2))
                self.assertEqual(result["peak_live"], 8 if route == "direct" else 6)
                self.assertEqual(replay(records, draws, route, prior=5), result |
                                 {"selectors": 4, "identities": 4})

    def test_scattered_bindings_and_fence_boundaries(self):
        # Two varying positions, including a late binding, and a repeated
        # handle at two distinct shared positions. Neither order is dense.
        records = tuple(r._replace(bindings=(9, 3, 2, 11, 14, 7, 12, 0),
                                   views=r.views[1:7]+(r.views[0], r.views[0]))
                        for r in roster(4))
        records = tuple(r._replace(views=(r.views[1],)+r.views[1:]) for r in records)
        draws = [(i, records[i]) for i in (3, 1, 1, 0, 2, 3, 0, 1)]
        for prior in range(len(draws)+1):
            result = replay(records, draws, "split", prior=prior)
            self.assertEqual((result["created"], result["peak_live"]), (5, 14))
        for fences in ((0, True), (0, 2), (0, 1, 0)):
            with self.assertRaises(ValueError):
                replay(records, draws, "direct", completions=fences)

    def test_irregular_fences_reloads_and_retirements(self):
        rng = Random(0xA743)
        for count in (3, 4):
            for width in (1, 3, 8, 16):
                for trial in range(12):
                    records = roster(count, width)
                    draws = [(s, records[s]) for s in rng.choices(range(count), k=40)]
                    retire = {5: [(2, records[0].views[0])]}
                    if trial % 2:
                        retire[40] = [(1, records[0].views[0])]
                    through, fences = 0, []
                    for i in range(40, 100):
                        slot = rng.randrange(7)
                        record = bg._request(slot, width)._replace(device_epoch=i//20)
                        if i % 7 == 0:
                            record = record._replace(layout_epoch=i)
                        draws.append((slot, record))
                    for i in range(len(draws)):
                        through = rng.randint(through, i)
                        fences.append(through)
                    for route in ("lru", "direct", "split"):
                        costs = replay(records, draws, route, completions=fences, retire=retire)
                        self.assertLessEqual(costs["drained"], 2*width)
                        self.assertGreaterEqual(costs["peak_live"], costs["peak_retained"])


    def test_bindless_descriptor_table_eliminates_regressions(self):
        # BindlessTableV2 deduplicates shared views and packs those of one size and format
        # into one array. M6's distorted composite needs seven (16 -> 7 retained views).
        # The rotating history must be allocated as layers of one texture. A pass may not
        # write a layer inside the array view that it binds.
        costs = repeated_cycle(roster(4), prior=4)
        bl = costs["bindless"]
        self.assertEqual((bl["created"], bl["writes"], bl["binds"], bl["warm"],
                          bl["peak_retained"], bl["peak_live"], bl["drained"], bl["pairs"]),
                         (1, 7, 2, 1, 7, 7, 7, 32))
        dup = duplicate_cycle()["bindless"]
        self.assertEqual((dup["created"], dup["pairs"], dup["peak_retained"], dup["binds"]),
                         (1, 32, 7, 2))
        five = repeated_cycle(roster(5), prior=5)["bindless"]
        self.assertEqual((five["created"], five["peak_retained"], five["binds"], five["warm"]),
                         (1, 7, 2, 1))
        self.assertEqual((costs["lru"]["drained"], costs["direct"]["peak_live"]), (16, 32))
        # Retirement mid-pass triggers clean fallback and rebinds accurately.
        recs = roster(4)
        draws = list(enumerate(recs)) + [(0, recs[0])]
        res = replay(recs, draws, "bindless", prior=4,
                     retire={4: [(1, recs[3].views[0])]})
        self.assertEqual((res["created"], res["drops"], res["binds"]), (2, 1, 4))


def comparison_rows():
    """Synthetic post draws with exact descriptor checks in every arm."""
    costs = repeated_cycle(roster(4), prior=4)
    old, direct, bindless = (costs[k] for k in ("lru", "direct", "bindless"))
    yield ("D12 prepared G1", "texture groups created", old["created"], bindless["created"],
           "M6 two entries vs WebGPU-Core BindlessTableV2 G1 over 64 draws cycling four frozen eight-view sets. "
           "Static texture_2d_array table indexed via FrameUniformRing 256 B dynamic-offset UBO.")
    yield ("D12 prepared G1", "retained view references", old["drained"], bindless["drained"],
           "M6 two entries vs BindlessTableV2 G1 after the four-set queue drains. "
           "Views of one size and format share an array, which leaves seven. Exclude host keys and producer records.")
    yield ("D12 split bindings", "peak live view references", direct["peak_live"], bindless["peak_live"],
           "Prepared G1 vs BindlessTableV2 G1 over 64 draws with four prior submissions pending. "
           "Views of one size and format share array layers. BindlessTableV2 retains seven deduplicated views.")
    yield ("D12 split bindings", "group binds", direct["binds"], bindless["binds"],
           "Prepared G1 per-pass vs single-pass multi-draw BindlessTableV2 static G0+G1 group objects "
           "(FrameUniformRing 256 B dynamic-offset UBO, zero push constants). Uses one warm pipeline key.")
    dup = duplicate_cycle()
    yield ("D12 duplicate roster", "view comparisons", dup["lru"]["pairs"], dup["bindless"]["pairs"],
           "M6 two entries vs BindlessTableV2 G1 on A B C C repeated 16 times. "
           "Charges all 32 build-time view-dedup checks; duplicate slots alias FrameUniformRing layer indices.")
    five = repeated_cycle(roster(5), prior=5)
    yield ("D12 five sets", "texture groups created", five["lru"]["created"], five["bindless"]["created"],
           "M6 two entries vs BindlessTableV2 G1 over 80 draws. "
           "All five sets pack into seven views inside one static WebGPU-Core bind group.")


if __name__ == "__main__":
    unittest.main()
