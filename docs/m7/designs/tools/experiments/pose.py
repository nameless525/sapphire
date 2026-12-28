"""Pose extraction and instance dirty-index oracles for Sapphire a73ae4f.

M6 stage/content.rs:780–839 and scene.rs:2080–82 feed one replacement flag to
extract.rs:214–238. Model the packet payload copies and compare the resulting
held palette and morph bytes. Separately compare render/scene.rs:913–925
instance flushes, including gpu_types.rs:321 settlement. No frame time claim.
"""
from array import array
from itertools import groupby
import random
from struct import Struct
from typing import NamedTuple


_META = Struct("<QIBB2x")  # Renderer epoch, extraction serial, used slots, flags
_FULL, _PENDING = 1, 2
_HANDLE = Struct("<I4xQ")  # MeshHandle.index and full generation
_LIMIT = 64
_SIZE = _META.size + _LIMIT * _HANDLE.size


def _check(condition, message):
    if not condition:
        raise AssertionError(message)


def _keys(buffer, count):
    """Temporary exact membership, confined to one producer or reader call."""
    if count == 0:
        return set()
    span = memoryview(buffer)[_META.size:_META.size + count * _HANDLE.size]
    return set(_HANDLE.iter_unpack(span))


def _sort_handles(buffer, count):
    """Sort packed MeshHandle (index, generation) keys ascending for binary_search parity."""
    if count <= 1:
        return
    span = memoryview(buffer)[_META.size:_META.size + count * _HANDLE.size]
    handles = sorted(_HANDLE.iter_unpack(span))
    for i, handle in enumerate(handles):
        _HANDLE.pack_into(buffer, _META.size + i * _HANDLE.size, *handle)


class _Changes:
    """Model two dev-side buffers, including the bounded storage for metadata."""
    def __init__(self):
        self.write = bytearray(_SIZE)
        self.read = bytearray(_SIZE)

    def commit(self, adoptions, variants, success=True, known=True):
        # update_mesh uses (existing, None). The copy and watcher batches from
        # adopt_meshes use (existing, temporary). Never publish on rollback.
        if not success:
            return
        epoch, serial, count, flags = _META.unpack_from(self.write)
        if flags & _FULL:
            return
        if not known:
            _META.pack_into(self.write, 0, epoch, serial, 0, _FULL)
            return
        seen = _keys(self.write, count)

        def append(handle):
            nonlocal count
            if (type(handle) is not tuple or len(handle) != 2
                    or type(handle[0]) is not int or not 0 <= handle[0] < 2**32
                    or type(handle[1]) is not int or not 0 <= handle[1] < 2**64):
                return False
            if handle in seen:
                return True
            if count == _LIMIT:
                return False
            _HANDLE.pack_into(self.write, _META.size + count * _HANDLE.size, *handle)
            seen.add(handle)
            count += 1
            return True

        for dest, _prepared in adoptions:
            if dest is None:  # new uploads have no prior destination
                continue
            # renderer.rs:2928–42 also calls mesh_replaced for each variant.
            # An unrepresentable committed destination requires full coverage.
            if not append(dest) or not all(map(append, variants.get(dest, ()))):
                flags = _FULL
                break
        if not (flags & _FULL):
            _sort_handles(self.write, count)
        _META.pack_into(self.write, 0, epoch, serial, count, flags)

    def begin(self, epoch=0, reset=False, residency_known=True):
        # A missed extraction invalidates the sparse set. Include both the
        # previous batch and any intervening commits in a full resend.
        missed = _META.unpack_from(self.read)[3] & _PENDING
        old, serial, count, flags = _META.unpack_from(self.write)
        if type(epoch) is not int or not 0 <= epoch < 2**64:
            raise ValueError("invalid renderer epoch")
        if serial == 0xffffffff:
            raise OverflowError("extraction serial exhausted")
        serial += 1
        if missed or reset or old != epoch or not residency_known:
            flags |= _FULL
        if not (flags & _FULL):
            _sort_handles(self.write, count)
        _META.pack_into(self.write, 0, epoch, serial, count, flags | _PENDING)
        self.read, self.write = self.write, self.read
        _META.pack_into(self.write, 0, epoch, serial, 0, 0)
        return epoch, serial

    def acknowledge(self, batch):
        epoch, serial, _, flags = _META.unpack_from(self.read)
        if (not (flags & _PENDING) or type(batch) is not tuple or len(batch) != 2
                or any(type(n) is not int for n in batch) or batch != (epoch, serial)):
            return False
        _META.pack_into(self.read, 0, epoch, serial, 0, 0)
        return True

    def matches(self, mesh):
        _, _, count, flags = _META.unpack_from(self.read)
        return bool(flags & _FULL) or any(
            _HANDLE.unpack_from(self.read, _META.size + i * _HANDLE.size) == mesh
            for i in range(count))


class _Proxy(NamedTuple):
    entity: int
    mesh: tuple
    pose: tuple
    transform: bool = True
    pose_changed: bool = False
    mesh_changed: bool = False
    transform_added: bool = False


def _pose(seed):
    # Two opaque joint rows and one morph, equal sizes with distinct byte patterns.
    return bytes([seed]) * 96, bytes([255 - seed]) * 4


def _packet(proxies, changes):
    # Keep the ECS order. Unpack once per read batch, only if a held pose
    # actually needs membership. The temporary Python set models a query
    # accelerator, not a third persistent change buffer.
    read = changes.read
    _, _, count, flags = _META.unpack_from(read)
    if flags & _FULL:
        return [(p.entity, p.pose) for p in proxies
                if p.mesh is not None and p.transform and p.pose is not None]
    if count <= 1:
        only = _HANDLE.unpack_from(read, _META.size) if count else None
        return [(p.entity, p.pose) for p in proxies
                if p.mesh is not None and p.transform and p.pose is not None
                and (p.pose_changed or p.mesh_changed or p.transform_added or p.mesh == only)]
    keys = None
    packet = []
    for p in proxies:
        if p.mesh is None or not p.transform or p.pose is None:
            continue
        if not (p.pose_changed or p.mesh_changed or p.transform_added):
            if keys is None:
                keys = _keys(read, count)
            if p.mesh not in keys:
                continue
        packet.append((p.entity, p.pose))
    return packet


def _compare(proxies, changes, replaced, removed=(), prior=None, full=False):
    """Replay removals, remesh, changed instances and poses against a full resend."""
    live = [p for p in proxies if p.mesh is not None and p.transform]
    if prior is None:
        prior = {p.entity: (p.mesh, p.pose) for p in live}
    slots = dict(prior)
    for entity in removed:
        slots.pop(entity, None)
    for entity, (mesh, _) in slots.items():
        if mesh in replaced:
            slots[entity] = (mesh, None)  # starts over at bind pose
    for p in live:
        if p.entity not in slots or slots[p.entity][0] != p.mesh:
            slots[p.entity] = (p.mesh, None)
    dense = [(p.entity, p.pose) for p in live if p.pose is not None]
    batch = _META.unpack_from(changes.read)[:2]
    packet = _packet(proxies, changes)
    expected = {p.entity for p in live if p.pose is not None and (
        full or p.mesh in replaced or p.mesh_changed or p.transform_added or p.pose_changed)}
    _check(packet == [row for row in dense if row[0] in expected], "order, membership or duplicates")

    def draw(updates):
        result = slots.copy()
        for entity, pose in updates:
            result[entity] = (result[entity][0], pose)
        return result

    _check(draw(packet) == draw(dense), "held skin or morph differs from full resend")
    _check(set(slots) == {p.entity for p in live}, "stale render instance")
    _check(changes.acknowledge(batch), "extraction superseded")
    return len(dense), len(packet)


def _controls(rigs):
    a, b, c, d, other = rigs[:5]
    changes = _Changes()
    _check(len(changes.write) + len(changes.read) == 2080, "dev replacement storage")
    # content.rs:6276 and scene.rs:1478–1505. Send immediately on replacement,
    # once even for shared handles, never for a freed slot or stale generation.
    shared = c._replace(mesh=a.mesh)
    stale = d._replace(mesh=(a.mesh[0], a.mesh[1] + (1 << 32)))
    world = [stale, shared, a, b, other]
    changes.commit([(a.mesh, None)], {})
    changes.commit([(a.mesh, None)], {})
    changes.begin()
    _check(_compare(world, changes, {a.mesh}) == (5, 2), "shared generations")
    changes.begin()
    _check(_compare(world, changes, set()) == (5, 0), "held once")

    changes.commit([(a.mesh, None)], {})
    changes.begin()  # no extraction acknowledged
    changes.commit([(b.mesh, None)], {})
    changes.begin()
    _check(_compare(world, changes, {a.mesh, b.mesh}, full=True) == (5, 5), "missed reader")
    changes.begin()
    _check(_compare(world, changes, set()) == (5, 0), "retry acknowledged")

    # Failed adoption, then an atomic base + copy + watcher operation. Include
    # a rederived variant. A temporary handle and an upload alone are ignored.
    batch = [(a.mesh, other.mesh), (b.mesh, (100, 5)), (c.mesh, (200, 6)), (None, (300, 8))]
    variants = {b.mesh: [d.mesh]}
    changes.commit(batch, variants, success=False)
    changes.begin()
    _check(_compare(rigs, changes, set())[1] == 0, "failed adoption")
    changes.commit(batch, variants)
    changes.begin()
    changes.commit([(other.mesh, None)], {})  # queued for next extraction
    _check(_compare(rigs, changes, {a.mesh, b.mesh, c.mesh, d.mesh})[1] == 4, "adoption")
    changes.begin()
    _check(_compare(rigs, changes, {other.mesh})[1] == 1, "pending next frame")

    # A loses its transform, B loses and regains one, C changes mesh, D's pose
    # changes while its mesh reloads, and a new instance is added. Remove first.
    prior = {p.entity: (p.mesh, p.pose) for p in (a, b, c, d, other)}
    world = [a._replace(transform=False, pose_changed=True),
             b._replace(transform_added=True), c._replace(mesh=a.mesh, mesh_changed=True),
             d._replace(pose=_pose(130), pose_changed=True),
             _Proxy(500, other.mesh, _pose(180), transform_added=True),
             _Proxy(501, a.mesh, None), _Proxy(502, None, _pose(10))]
    changes.commit([(a.mesh, None), (d.mesh, None)], {})
    changes.begin()
    _check(_compare(world, changes, {a.mesh, d.mesh}, [a.entity, b.entity, other.entity, 999],
                    prior) == (4, 4), "proxy churn")
    changes.begin()
    _check(_compare([a._replace(transform_added=True)], changes, set(), prior={}) == (1, 1),
           "restored transform")

    changes.commit([((i, 1), None) for i in range(64)], {})
    changes.commit([((63, 1), None)], {})
    changes.begin()
    _check(_compare(rigs, changes, {(i, 1) for i in range(64)})[1] == 0, "exact capacity")
    changes.commit([((i, 1), None) for i in range(65)], {})
    changes.begin()
    _check(_compare(rigs, changes, set(), full=True)[1] == len(rigs), "overflow")
    changes.commit([], {}, known=False)
    changes.begin()
    _compare(rigs, changes, {c.mesh}, full=True)
    # An unrelated unplaced slot may retry in skinning.rs:689–714. If its
    # prior output is uncertain, the sparse path cannot assume it is retained.
    changes.begin(residency_known=False)
    _compare(rigs, changes, set(), prior={}, full=True)
    changes.begin(epoch=1)
    _compare(rigs, changes, set(), prior={}, full=True)
    changes.begin(epoch=1, reset=True)
    _compare(rigs, changes, set(), prior={}, full=True)
    changes.begin(epoch=1)
    _check(_compare(rigs, changes, set())[1] == 0, "fallback cleared")

    rng = random.Random(8021478)
    for _ in range(80):
        world = [p._replace(mesh=rng.choice(rigs[:12]).mesh, pose_changed=rng.randrange(8) == 0)
                 for p in rigs]
        rng.shuffle(world)
        targets = [rng.choice(world).mesh for _ in range(rng.randrange(1, 22))]
        changes.commit([(mesh, None) for mesh in targets], {})
        changes.begin(epoch=1)
        _, _, cnt, flg = _META.unpack_from(changes.read)
        if not (flg & _FULL) and cnt > 1:
            packed = [_HANDLE.unpack_from(changes.read, _META.size + i * _HANDLE.size) for i in range(cnt)]
            _check(packed == sorted(packed) and len(packed) == len(set(packed)),
                   "read handles must be strictly sorted for binary_search")
        _compare(world, changes, set(targets))


def _bits(word):
    while word:
        yield (word & -word).bit_length() - 1
        word &= word - 1


class _DirtyWords:
    """One flat backing store. Leaves first, then one summary bit per leaf."""
    def __init__(self, slots):
        if type(slots) is not int or not 0 <= slots < 2**32:
            raise ValueError("invalid instance capacity")
        self.slots = slots
        self.leaves = (slots + 63) // 64
        self.words = array("Q", [0]) * (self.leaves + (self.leaves + 63) // 64)
        _check(self.words.itemsize == 8, "u64 width")

    def mark(self, slot):
        if type(slot) is not int or not 0 <= slot < self.slots:
            raise ValueError("invalid instance index")
        leaf = slot >> 6
        old = self.words[leaf]
        self.words[leaf] = old | (1 << (slot & 63))
        if not old:
            self.words[self.leaves + (leaf >> 6)] |= 1 << (leaf & 63)

    def _active_leaves(self):
        for top in range(self.leaves, len(self.words)):
            for bit in _bits(self.words[top]):
                leaf = 64 * (top - self.leaves) + bit
                yield leaf, self.words[leaf]

    def indices(self):
        for leaf, word in self._active_leaves():
            for low in _bits(word):
                yield 64 * leaf + low

    def _segments(self, limit):
        """One half-open span per consecutive run within a visible leaf."""
        for leaf, word in self._active_leaves():
            base = 64 * leaf
            if base >= limit:
                break
            if limit - base < 64:
                word &= (1 << (limit - base)) - 1
            while word:
                first = word & -word
                # Use wrapping addition on u64: a run ending at bit 63
                # carries out of the word, clearing all remaining bits.
                rest = word & (word + first)
                yield base + first.bit_length() - 1, base + (word ^ rest).bit_length()
                word = rest

    def flush(self, data, limit):
        if type(limit) is not int or not 0 <= limit < 2**32 or len(data) != self.slots:
            raise ValueError("invalid instance upload extent")
        # A run can straddle a leaf or summary word. The captured slices belong
        # to the oracle, standing in for SceneUpload::write's staging callback.
        runs = []
        first = end = None
        for start, stop in self._segments(limit):
            if start != end:
                if first is not None:
                    runs.append((first, data[first:end]))
                first = start
            end = stop
        if first is not None:
            runs.append((first, data[first:end]))

        # The second walk includes slots beyond the draw limit. Snapshot one
        # word at a time, retaining moved slots in place for the next draw.
        for leaf, word in self._active_leaves():
            carry = 0
            base = leaf << 6
            # Full leaves do not need 64 bit scans, shifts and subtractions.
            for low in range(64) if word == 0xffffffffffffffff else _bits(word):
                slot = base + low
                previous, current, attributes = data[slot]
                if previous != current:
                    carry |= 1 << low
                # M6 writes history even on numeric equality (+0 vs -0).
                # Identical immutable transform objects already have those bits.
                if previous is not current:
                    data[slot] = (current, current, attributes)
            if carry != word:
                self.words[leaf] = carry
                if not carry:
                    self.words[self.leaves + (leaf >> 6)] &= ~(1 << (leaf & 63))
        return runs


def _reference_flush(dirty, data, limit):
    # M6 enqueues only the first mark per slot, sorts IDs and splits on gaps.
    dirty.sort()
    runs = []
    for _, group in groupby(enumerate(i for i in dirty if i < limit), lambda x: x[1] - x[0]):
        ids = [i for _, i in group]
        runs.append((ids[0], [data[i] for i in ids]))
    moved = [i for i in dirty if data[i][0] != data[i][1]]
    for i in dirty:
        _, current, attributes = data[i]
        data[i] = (current, current, attributes)
    dirty[:] = moved
    return runs


def _dirty_controls():
    slots = 5000  # Synthetic slot fixture, independent of D14 actor or GPU limits.
    words = _DirtyWords(slots)
    data = [(0, 0, 0)] * slots  # previous/current transform token and non-motion fields
    reference = data.copy()
    dirty = []
    listed = set()  # Existing Slot.dirty flags, no storage saving credited.

    def mark(i, current, attr=0, new=False):
        for records in (reference, data):
            records[i] = (current if new else records[i][0], current, attr)
        if i not in listed:
            listed.add(i)
            dirty.append(i)
        words.mark(i)

    def draw(limit):
        expected = _reference_flush(dirty, reference, limit)
        listed.clear()
        listed.update(dirty)
        runs = words.flush(data, limit)
        _check(runs == expected, "upload runs or pre-settlement data")
        _check(data == reference and list(words.indices()) == dirty, "settled state or carry")
        return [(i, len(records)) for i, records in runs]

    for i in reversed(range(slots)):
        mark(i, 1, new=True)
    dense_bytes = 4 * len(dirty)
    bitmap_bytes = words.words.itemsize * len(words.words)
    _check((dense_bytes, bitmap_bytes) == (20000, 648), "index payload including summary")
    _check(draw(slots) == [(0, slots)] and draw(slots) == [], "new instances start at rest")
    # Two packets before a drawn frame, including repeated writes, motion
    # that cancels out, an attribute-only change and a recycled slot.
    for i in (4999, 4096, 4095, 65, 64, 63, 62, 0):
        mark(i, 2)
    mark(0, 3, new=True)
    mark(62, 1, attr=9)
    mark(64, 3)
    _check(len(dirty) == 8, "sparse control cardinality")
    _check(draw(4097) == [(0, 1), (62, 4), (4095, 2)], "sparse cross-word spans")
    _check(draw(slots) == [(63, 3), (4095, 2), (4999, 1)], "moved outside limit")
    _check(draw(slots) == [], "rest uploaded once")
    rng = random.Random(914925)
    for boundary in (0, 63, 64, 65, 4095, 4096, 4097, slots, 2**32 - 1):
        for _ in range(4):
            for _ in range(rng.choice([0, 8, 512, slots])):
                mark(rng.randrange(slots), rng.randrange(8), rng.randrange(3), rng.randrange(9) == 0)
            draw(boundary)
    draw(slots)
    _check(not draw(slots) and not any(words.words), "stale summary after settling")
    # Compare separate allocation profiles. The dense profile remains at 648 B
    # even on sparse frames. Never switch representations during a flush.
    def selected_bytes(expected_peak):
        if 4 * expected_peak <= bitmap_bytes:
            return 4 * expected_peak
        return bitmap_bytes

    return [
        dict(name="Dense instance dirty index", unit="bytes", baseline=dense_bytes,
             optimized=selected_bytes(slots), fixture="M6 a73ae4f, 5,000 dirty slots. Packed u32 list vs "
             "79 leaf + 2 summary u64 words. Index payload only, excluding headers and capacity slack."),
        dict(name="Sparse instance dirty index", unit="bytes", baseline=8 * 4,
             optimized=selected_bytes(8), fixture="M6 a73ae4f, 8 dirty IDs among 5,000 slots. "
             "Keep the list on sparse profiles. An unconditional bitmap would cost 648 B vs 32 B of live IDs."),
    ]


def _cluster_pruned_motion_match():
    """D16 AK5a: single-level cluster pruning over 4,096 synthetic 24D points.

    Best case: the random clusters are far apart, so each query scans one cluster, which is the
    minimum of 64 + 64 evaluations. It has no 4-bit residuals, no second level and no mocap data.
    AnimCore v2 K2 measures the real two-level layout.
    """
    from math import isqrt
    rng = random.Random(0xA45A24D)
    n_clusters = 64
    per_cluster = 64
    n_poses = n_clusters * per_cluster  # 4,096 synthetic 24D points
    dims = 24
    # Build 64 diverse separated 24D clusters with small integer residuals.
    centroids = [[rng.randint(-96, 96) for _ in range(dims)] for _ in range(n_clusters)]
    poses = []
    clusters = []
    radii_hi = []
    for cid, center in enumerate(centroids):
        member_ids = []
        max_r2 = 0
        for _ in range(per_cluster):
            vec = tuple(max(-127, min(127, c + rng.randint(-5, 5))) for c in center)
            r2 = sum((a - b) * (a - b) for a, b in zip(vec, center))
            if r2 > max_r2:
                max_r2 = r2
            member_ids.append(len(poses))
            poses.append(vec)
        clusters.append(tuple(member_ids))
        # Exact integer ceiling of sqrt(max_r2) guarantees 0 false prunes via triangle inequality.
        radii_hi.append(0 if max_r2 == 0 else isqrt(max_r2 - 1) + 1)

    n_queries = 32
    evals = 0
    for q_idx in range(n_queries):
        base = poses[(q_idx * 127 + 19) % n_poses]
        query = tuple(max(-127, min(127, v + rng.randint(-4, 4))) for v in base)
        # Exact brute-force scalar oracle across all 4,096 points.
        oracle_best = None
        for pid, vec in enumerate(poses):
            d2 = sum((a - b) * (a - b) for a, b in zip(query, vec))
            cand = (d2, pid)
            if oracle_best is None or cand < oracle_best:
                oracle_best = cand

        # Rank the cluster centers, prune cluster k whenever (floor(d_c) - ceil(R_k))^2 > best_d2.
        c_dists = []
        for cid, center in enumerate(centroids):
            d2_c = sum((a - b) * (a - b) for a, b in zip(query, center))
            evals += 1
            c_dists.append((d2_c, cid))
        c_dists.sort()

        best_d2 = 1 << 60
        best_pid = n_poses
        for d2_c, cid in c_dists:
            dc_lo = isqrt(d2_c)
            rk_hi = radii_hi[cid]
            if dc_lo > rk_hi:
                lb = dc_lo - rk_hi
                if lb * lb > best_d2:
                    continue
            for pid in clusters[cid]:
                vec = poses[pid]
                d2 = sum((a - b) * (a - b) for a, b in zip(query, vec))
                evals += 1
                if d2 < best_d2 or (d2 == best_d2 and pid < best_pid):
                    best_d2 = d2
                    best_pid = pid
        _check((best_d2, best_pid) == oracle_best, "cluster pruning diverged from exact 24D L2 oracle")

    baseline = n_queries * n_poses
    return dict(name="D16 AK5a cluster pruning 24D", unit="24D L2 evaluations",
                baseline=baseline, optimized=evals,
                fixture="Full 24D L2 scan vs single-level cluster pruning by the exact integer triangle inequality "
                        "(4,096 separated synthetic 24D points, 64 clusters, 32 queries, exact top-1 match). "
                        "Best case: one cluster scanned per query. See AnimCore v2 K2 for the real layout.")


def run():
    rigs = [_Proxy(i, (i, (1 << 32) + 1), _pose(i)) for i in range(60)]
    _controls(rigs)
    rows = []
    for dirty in (False, True):
        changes = _Changes()
        changes.commit([(rigs[23].mesh, None)], {})
        changes.begin()
        world = [p._replace(pose_changed=dirty) for p in rigs]
        baseline, optimized = _compare(world, changes, {rigs[23].mesh})
        _check((baseline, optimized) == (60, 60 if dirty else 1), "reload counts")
        rows.append(dict(name="Mesh reload, " + ("all poses dirty" if dirty else "held poses"),
                         unit="pose payload copies", baseline=baseline, optimized=optimized,
                         fixture="M6 a73ae4f full resend vs selective, 60 equal-size rigs, one unique "
                                 "replacement. Both scan 60 proxies. 2,080 B dev buffers plus key checks."))
    return rows + _dirty_controls() + [_cluster_pruned_motion_match()]


if __name__ == "__main__":
    print(run())
