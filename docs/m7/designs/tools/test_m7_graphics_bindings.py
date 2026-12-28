"""AN4 fixed-producer split. Count group references, creations and draw calls.

A submitted job owns one lease on each bound group through completion.
No resource-size, physical memory or CPU timing claims.
"""
from pathlib import Path
import sys
import unittest

if __package__:
    from .experiments import bind_groups as groups
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import bind_groups as groups


def plan(records, *, keys=2, available_groups=3):
    """Compile before recording, only for a closed immutable producer roster."""
    if type(records) is not tuple or len(records) not in (3, 4) or keys < 2 or available_groups < 3:
        return None
    for record in records:
        groups._validate(record, 16)
    first = records[0]
    if len(set(records)) != len(records) or any(
            record[:4] != first[:4] or any(a.extent != b.extent
                                          for a, b in zip(record.views, first.views))
            for record in records):
        return None
    stable, varying = [], []
    for i, view in enumerate(first.views):
        target = stable if all(record.views[i] == view for record in records) else varying
        target.append(i)
    if not stable or len(stable) + len(varying)*len(records) > 2*len(first.views):
        return None
    return tuple(stable), tuple(varying)


def run(records, draws, *, prior=0, split=False):
    """One warmed pass position, G0 unchanged. Destroy split on drift.

    Group serials identify actual creations, even for equal descriptors.
    Input producer binding records and G0 are additional in both arms.
    """
    partition = plan(records) if split else None
    manifest_keys = 1 + int(partition is not None)
    lru = groups.PostCache(16, 2)
    pending, owned = [], {}
    binds = creations = peak_retained = peak_live = 0

    def charge(extra=()):
        nonlocal peak_live
        # Count one vector per group serial, irrespective of lease count.
        live = dict(owned.values())
        for batch in pending:
            live.update(batch)
        live.update(extra)
        peak_live = max(peak_live, sum(len(vector) for vector in live.values()))

    def create(key, vector):
        nonlocal creations
        creations += 1
        group = creations, vector
        # M6 bind_cache.rs creates first and replaces the victim afterwards.
        charge([group])
        owned[key] = group

    for slot, request in draws:
        groups._validate(request, 16)
        if len(pending) > prior:
            pending.pop(0)
        if partition and (type(slot) is not int or not 0 <= slot < len(records)
                          or request is not records[slot]):
            partition = None
            owned.clear()
        if partition:
            for key, positions in zip(("shared", slot), partition):
                if key not in owned:
                    create(key, tuple((request.bindings[i], request.views[i]) for i in positions))
            selected = [owned["shared"], owned[slot]]
        else:
            previous = lru.creations
            group = lru.get(request)
            if lru.creations != previous:
                create(group, tuple(zip(group.bindings, group.views)))
                owned = {key: owned[key] for key in lru.entries}
            selected = [owned[group]]
        ordered = {binding: tuple(view) for _, vector in selected for binding, view in vector}
        if (sum(len(vector) for _, vector in selected) != len(ordered)
                or ordered != groups._direct(request)[-1]):
            raise AssertionError("wrong post bindings")
        binds += 1 + len(selected)
        pending.append(selected)
        peak_retained = max(peak_retained, sum(len(v) for _, v in owned.values()))
        charge()
    return creations, binds, manifest_keys, peak_retained, peak_live


class SplitBindings(unittest.TestCase):
    def test_two_slots_and_funded_cycle(self):
        for k in (2, 3, 4, 5):
            records = tuple(groups._request(i) for i in range(k))
            draws = list(enumerate(records)) * 16
            if k in (2, 5):
                self.assertEqual(run(records, draws), run(records, draws, split=True))
                continue
            self.assertEqual(run(records, draws), (16*k, 32*k, 1, 16, 24))
            self.assertEqual(run(records, draws, prior=4), (16*k, 32*k, 1, 16, 40))
            for prior in (0, 1, 4, 64):
                self.assertEqual(run(records, draws, prior=prior, split=True),
                                 (1+k, 48*k, 2, 7+k, 7+k))

    def test_resource_drift_abandons_both_parts_with_fences_intact(self):
        records = tuple(groups._request(i) for i in range(4))
        a = records[0]
        for slot, changed in (
                (0, a._replace(device_epoch=2)), (0, a._replace(layout_epoch=2)),
                (0, a._replace(views=a.views[:-1]+(a.views[-1]._replace(generation=2),))),
                (0, a._replace(bindings=a.bindings[::-1])), (0, groups._request(0)),
                (1, a), (False, a), (-1, a), (4, a)):
            with self.subTest(slot=slot, changed=changed):
                draws = list(enumerate(records)) + [(slot, changed)]*2
                self.assertEqual(run(records, draws, prior=5, split=True), (6, 16, 2, 11, 19))

    def test_refuse_no_common_subset_and_over_budget_profiles(self):
        records = tuple(groups._request(i) for i in range(4))
        self.assertIsNone(plan(records, keys=1))
        self.assertIsNone(plan(records, available_groups=2))
        candidate = records[-1]
        for changed in (3, 8):
            views = tuple(v._replace(identity=1000+i) if i < changed else v
                          for i, v in enumerate(candidate.views))
            roster = records[:-1] + (candidate._replace(views=views),)
            self.assertIsNone(plan(roster))
            draws = list(enumerate(roster)) * 16
            self.assertEqual(run(roster, draws, split=True), (64, 128, 1, 16, 24))
        for wrong in (records[0], candidate._replace(layout=9),
                      candidate._replace(views=views[:-1]+(views[-1]._replace(extent=(1, 1, 1)),))):
            self.assertIsNone(plan(records[:-1]+(wrong,)))
        with self.assertRaises(ValueError):
            plan(records[:-1] + (candidate._replace(bindings=(1,)*8),))


if __name__ == "__main__":
    unittest.main()
