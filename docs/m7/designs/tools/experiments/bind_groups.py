"""AN4 post texture groups. Count descriptor creations including cold misses.

Sapphire a73ae4f, crates/sapphire_render/src: bind_cache.rs:1-17,35-45,81-117
and post.rs:942-967,2276-2306,2483-2514. M6 keeps two groups per fixed pass
layout. Eight is the distorted composite's view count. Four rotating sets
are a synthetic stress case, not an observed M6 frame trace. No GPU timings.

Only texture views participate. Dynamic buffer offsets belong to the draw
and must still be passed separately (e.g. screen_reflections.rs:649-677).
No buffer, sampler or pipeline cache is modeled. Resource retirement, an
inactive pass or a graph rebuild must drop retained references even without
another lookup. The engine still owns in-flight work until its fence.

temporal.rs:629,1278-1294 indexes by producer write slot. Post's late
ctx.view(texture) does not give this guarantee. Only a funded graph with
a declared stable producer may supply slots and borrow immutable records.
Never infer eligibility from the number of sets observed in a trace.
"""
from random import Random
from typing import NamedTuple, Optional


class View(NamedTuple):
    identity: int  # exact texture-view handle, including subresource selection
    generation: int  # backing resource incarnation, even if a slot is recycled
    extent: tuple
    fmt: str = "Rgba16Float"  # wgpu::TextureFormat of the view
    backing: Optional[int] = None  # optional backing wgpu::Texture handle (None = packable array)


class Request(NamedTuple):
    device_epoch: int
    layout: int
    layout_epoch: int
    bindings: tuple
    views: tuple


def _direct(request):
    """Uncached descriptor oracle, expressed as a binding-number map."""
    return (request.device_epoch, request.layout, request.layout_epoch,
            {binding: tuple(request.views[i]) for i, binding in enumerate(request.bindings)})


def _valid_view(view):
    return (type(view) is View and type(view.extent) is tuple and len(view.extent) == 3
            and all(type(x) is int and x >= 0 for x in view[:2])
            and all(type(x) is int and 0 < x < 2**32 for x in view.extent)
            and type(view.fmt) is str and bool(view.fmt)
            and (view.backing is None or (type(view.backing) is int and view.backing >= 0)))


def _validate(request, width):
    # A tuple containing a mutable list could silently change an existing key.
    if (type(request) is not Request or type(request.bindings) is not tuple
            or type(request.views) is not tuple or not 1 <= len(request.views) <= width
            or len(request.bindings) != len(request.views)
            or any(type(x) is not int or x < 0 for x in request[:3])
            or any(type(x) is not int or not 0 <= x < 2**32 for x in request.bindings)
            or len(set(request.bindings)) != len(request.views)
            or not all(map(_valid_view, request.views))):
        raise ValueError("invalid immutable texture binding list")


class PostCache:
    """Per-pass LRU. Each entry models the strong references of one group."""

    def __init__(self, width, slots):
        if any(type(n) is not int or n < 1 for n in (width, slots)):
            raise ValueError("cache width and capacity must be positive integers")
        self.width = width
        self.slots = slots
        self.creations = self.comparisons = self.peak_refs = 0
        self.view_pairs = self.size_pairs = self.validated_bindings = 0
        self.entries = []

    def clear(self):
        self.entries.clear()

    def retire(self, view, *, device_epoch=None):
        """Withdraw a handle incarnation immediately, without touching the queue.

        Extent matters for reuse but must not hide a retiring handle. An
        unscoped notice conservatively invalidates every matching epoch.
        The resource owner must stop issuing the withdrawn incarnation.
        """
        if not _valid_view(view) or (device_epoch is not None and
                                    (type(device_epoch) is not int or device_epoch < 0)):
            raise ValueError("invalid view retirement")

        def affected(group):
            return ((device_epoch is None or group.device_epoch == device_epoch)
                    and any(v[:2] == view[:2] for v in group.views))

        self._retire(affected)

    def _retire(self, affected):
        self.entries[:] = [group for group in self.entries if not affected(group)]

    def _matches(self, group, request):
        # Equal binding vectors imply equal lengths after validation.
        self.comparisons += 1
        for old, new in zip(group.views, request.views):
            self.view_pairs += 1
            if old != new:
                return False
        return True

    def _same_sizes(self, group, request):
        for old, new in zip(group.views, request.views):
            self.size_pairs += 1
            if old.extent != new.extent:
                return False
        return True

    def _validate(self, request):
        _validate(request, self.width)
        self.validated_bindings += len(request.views)

    def get(self, request):
        self._validate(request)
        return self._lookup(request)

    def _lookup(self, request):
        if self.entries and request[:4] != self.entries[0][:4]:
            self.clear()
        for i, group in enumerate(self.entries):
            if self._matches(group, request):
                self.entries.insert(0, self.entries.pop(i))
                return group
        # M6 checks the kept entry on a miss. By induction every other
        # retained group has the same extent at each binding, even at LRU4.
        if self.entries and not self._same_sizes(self.entries[0], request):
            self.clear()
        if len(self.entries) == self.slots:
            self.entries.pop()
        self.entries.insert(0, request)
        self.creations += 1
        self.peak_refs = max(self.peak_refs, len(request.views) * len(self.entries))
        return request


class ProducerRing(PostCache):
    """Lazy per-pass alternative. A selector alone never proves a hit.

    The producer lends its exact frozen Request for the graph lifetime.
    Object identity models that borrow, never a recycled pointer or digest.
    On failure the same groups move into the ordinary two-entry cache.
    """

    def __init__(self, slots=0, *, funded=False):
        super().__init__(16, 2)
        admitted = funded is True and type(slots) is int and slots in (3, 4)
        self.keys = [None] * slots if admitted else []
        self.recent = ()
        self.selects = self.fill_bindings = self.updates = 0

    def _drop_plan(self):
        self.keys.clear()
        self.recent = ()

    def clear(self):
        self._drop_plan()
        super().clear()

    def _demote(self):
        self.entries = [self.keys[i] for i in self.recent]
        self._drop_plan()

    def _retire(self, affected):
        if any(key is not None and affected(key) for key in self.keys):
            self._demote()
        super()._retire(affected)

    def _fill(self, slot, request):
        n = len(request.views)
        self.fill_bindings += n
        if self.recent:
            last = self.keys[self.recent[0]]
            if request[:4] != last[:4] or not self._same_sizes(last, request):
                return False
        # Distinct producer slots can alias the same bindings. Reject those
        # before insertion so the last two indices always represent LRU2.
        occupied = 0
        for key in self.keys:
            if key is not None:
                occupied += 1
                if self._matches(key, request):
                    return False
        self.keys[slot] = request
        self.creations += 1
        self._charge_groups(n, occupied + 1)
        return True

    def _charge_groups(self, width, populated):
        self.peak_refs = max(self.peak_refs, width * populated)

    def get(self, request, slot=None):
        if not self.keys:
            return super().get(request)
        in_range = type(slot) is int and 0 <= slot < len(self.keys)
        occupied = in_range and self.keys[slot] is not None
        if occupied:
            self.comparisons += 1
            self.selects += 1
        if not occupied or self.keys[slot] is not request:
            # A malformed request cannot evict an otherwise usable plan.
            self._validate(request)
            if occupied or not in_range or not self._fill(slot, request):
                self._demote()
                return self._lookup(request)
        if not self.recent or self.recent[0] != slot:
            self.recent = (slot,) + self.recent[:1]
            self.updates += 1
        return self.keys[slot]


class FlightRing(ProducerRing):
    """Two owned groups plus non-owning selectors into pending submissions.

    One successful get represents one submission on a single ordered queue.
    The caller supplies the completion watermark *before* each lookup and
    keeps the submitted groups alive through that fence. Never defer a
    completion to improve reuse. The graph already owns the frozen records
    in keys. Those records identify descriptors, not live GPU groups.

    After a group leaves recent, its last submission determines its lifetime.
    Older submissions using that same group complete no later. Promotion
    and completion must be serialized, even for an identical producer key.
    As in PostCache, release the displaced cache lease before creating its
    replacement. The queue keeps any independent lease until completion.
    """

    def __init__(self, slots=0, *, funded=False):
        super().__init__(slots, funded=funded)
        self.submitted = self.completed = 0
        self.last_use = [0] * len(self.keys)
        self.fence_checks = self.borrows = self.stamps = 0

    def _drop_plan(self):
        super()._drop_plan()
        self.last_use.clear()

    def complete(self, through):
        if type(through) is not int or not self.completed <= through <= self.submitted:
            raise ValueError("invalid completion watermark")
        self.completed = through

    def _charge_groups(self, width, populated):
        # Only the two groups in recent have cache ownership.
        super()._charge_groups(width, min(populated, self.slots))

    def get(self, request, slot=None):
        previous = self.recent
        group = super().get(request, slot)
        self.submitted += 1
        if self.keys:
            if self.last_use[slot] and slot not in previous:
                self.fence_checks += 1
                if self.last_use[slot] > self.completed:
                    self.borrows += 1
                else:
                    self.creations += 1
            self.last_use[slot] = self.submitted
            self.stamps += 1
        return group


class ResolvedPost(PostCache):
    """Closed producer roster. Return the texture groups for a single draw.

    The graph lends immutable records, including the exact view incarnation.
    The owner must withdraw them before changing any resource or graph edge.
    No recency writes on planned hits. Losing the proof costs a cold restart,
    even on the unsplit layout. The queue owns submitted groups independently.
    See test_m7_an4_lifetime.py for the creation and submission observer.
    """

    def __init__(self, records=(), *, route="lru", funded=False, keys=1, groups=2):
        super().__init__(16, 2)
        self.roster = ()
        self.handles = []
        self.common = self.varying = ()
        self.warm_keys = 1
        self.selectors = self.identities = self.drops = 0
        if route not in ("lru", "direct", "split"):
            raise ValueError("unknown post route")
        if (route == "lru" or funded is not True or type(records) is not tuple
                or len(records) not in (3, 4) or type(keys) is not int
                or type(groups) is not int or keys < 1 or groups < 2
                or (route == "split" and (keys < 2 or groups < 3))):
            return
        first = records[0]
        for i, record in enumerate(records):
            self._validate(record)
            if i and (record[:4] != first[:4] or not self._same_sizes(first, record)
                      or any(self._matches(other, record) for other in records[:i])):
                return
        if route == "split":
            shared, varying = [], []
            for i, view in enumerate(first.views):
                for record in records[1:]:
                    self.view_pairs += 1
                    if record.views[i] != view:
                        varying.append(i)
                        break
                else:
                    shared.append(i)
            if not shared or len(shared) + len(records)*len(varying) > 2*len(first.views):
                return
            self.common, self.varying = tuple(shared), tuple(varying)
            self.warm_keys = 2
        self.roster = records
        self.handles = [None] * len(records)

    def clear(self):
        if self.roster:
            self.drops += 1
            self.roster = self.common = self.varying = ()
            self.handles.clear()
        super().clear()

    def _retire(self, affected):
        # Unfilled slots also participate in the frozen partition.
        if any(map(affected, self.roster)):
            self.clear()
        super()._retire(affected)

    def retained(self):
        """Observer only. Count the shared group once across populated slots."""
        if not self.roster:
            return tuple(self.entries)
        ready = [parts for parts in self.handles if parts]
        shared = ready[0][:1] if ready and self.common else ()
        return shared + tuple(parts[-1] for parts in ready)

    def _fill(self, slot, request):
        def subset(indices):
            return request._replace(bindings=tuple(request.bindings[i] for i in indices),
                                    views=tuple(request.views[i] for i in indices))

        if self.common:
            shared = next((parts[0] for parts in self.handles if parts), None)
            if shared is None:
                shared = subset(self.common)
                self.creations += 1
            self.handles[slot] = shared, subset(self.varying)
        else:
            self.handles[slot] = (request,)
        self.creations += 1
        self.peak_refs = max(self.peak_refs, sum(len(g.views) for g in self.retained()))

    def get(self, request, slot=None):
        if self.roster:
            self.selectors += 1
            if type(slot) is int and 0 <= slot < len(self.roster):
                self.identities += 1
                if self.roster[slot] is request:
                    if self.handles[slot] is None:
                        self._fill(slot, request)
                    return self.handles[slot]
            self._validate(request)  # A malformed request cannot discard a valid plan.
            self.clear()
            return (self._lookup(request),)
        return (super().get(request),)


def _require(cond, msg=""):
    if not cond:
        raise AssertionError(msg)


class ArrayTextureView(NamedTuple):
    """Single WebGPU-Core texture_2d_array or isolated texture_3d handle."""
    kind: str       # "texture_2d_array" or "texture_3d"
    extent: tuple   # (width, height, depth) per layer
    layers: tuple   # tuple of underlying View records packed in layer order (1 for texture_3d)
    fmt: str = "Rgba16Float"
    backing: Optional[int] = None


class FrameUniformRing:
    """256-byte dynamic-offset uniform ring selecting active array slices (first_instance == 0)."""
    STRIDE = 256

    def __init__(self, slot_slices):
        self.slot_slices = tuple(slot_slices)
        self.first_instance = 0

    def offset(self, slot):
        if type(slot) is not int or not 0 <= slot < len(self.slot_slices):
            raise ValueError("invalid FrameUniformRing slot")
        return slot * self.STRIDE


class DirectMappedEpochCache:
    """16-slot 2-way direct-mapped epoch cache with u32 occupancy and 1-bit per-set MRU/LRU eviction."""
    SETS = 8
    WAYS = 2
    CAPACITY = 16

    def __init__(self):
        self.slots = [None] * self.CAPACITY
        self.occ_mask = 0  # u32 occupancy bitmask
        self.mru_mask = 0  # 1-bit per set: most recently used way (0 or 1)
        self.creations = 0
        self.retires = 0

    def get(self, epoch_key, request):
        set_idx = epoch_key & (self.SETS - 1)
        base = set_idx * self.WAYS
        for way in range(self.WAYS):
            idx = base + way
            if (self.occ_mask >> idx) & 1:
                k, req = self.slots[idx]
                if k == epoch_key and req == request:
                    self.mru_mask = (self.mru_mask & ~(1 << set_idx)) | (way << set_idx)
                    return req
        # Prefer an empty way; on conflict miss, evict the LRU way (mru ^ 1).
        if not ((self.occ_mask >> base) & 1):
            target_way = 0
        elif not ((self.occ_mask >> (base + 1)) & 1):
            target_way = 1
        else:
            target_way = ((self.mru_mask >> set_idx) & 1) ^ 1
        target = base + target_way
        self.slots[target] = (epoch_key, request)
        self.occ_mask |= 1 << target
        self.mru_mask = (self.mru_mask & ~(1 << set_idx)) | (target_way << set_idx)
        self.creations += 1
        return request

    def clear(self):
        """Drop every group, so no retired view stays strongly held."""
        self.slots = [None] * self.CAPACITY
        self.occ_mask = self.mru_mask = 0

    @staticmethod
    def _matches_view(entry_view, target_view):
        if type(entry_view) is ArrayTextureView:
            return any(layer[:2] == target_view[:2] for layer in entry_view.layers)
        return entry_view[:2] == target_view[:2]

    def retire_view(self, view, device_epoch=None):
        mask = self.occ_mask
        while mask:
            lsb = mask & -mask
            idx = lsb.bit_length() - 1
            mask ^= lsb
            _, req = self.slots[idx]
            if ((device_epoch is None or req.device_epoch == device_epoch)
                    and any(self._matches_view(v, view) for v in req.views)):
                self.slots[idx] = None
                self.occ_mask &= ~(1 << idx)
                set_idx = idx // self.WAYS
                other_way = (idx & 1) ^ 1
                if (self.occ_mask >> (set_idx * self.WAYS + other_way)) & 1:
                    self.mru_mask = (self.mru_mask & ~(1 << set_idx)) | (other_way << set_idx)
                else:
                    self.mru_mask &= ~(1 << set_idx)
                self.retires += 1


class BindlessTableV2(PostCache):
    """100% WebGPU-Core static epoch bind group using texture_2d_array + FrameUniformRing.

    Replaces non-Core push constants and TEXTURE_BINDING_ARRAY with pure WebGPU Core:
      - Rotating 2D bindings (e.g. temporal history) pack into a single texture_2d_array<f32>
        view indexed via a 256 B dynamic-offset FrameUniformRing (first_instance == 0).
      - Static same-extent 2D bindings pack into WebGPU-Core texture_2d_array views
        (<= 256 layers/array), while distinct 3D LUTs (extent[2] > 1) remain separate
        texture_3d bindings to prevent trilinear Z-bleed across stacked 3D LUTs.
        Views of different size or format cannot share an array: M6's distorted
        composite keeps seven views (16 -> 7, -56.25%).
      - Rotating history must be allocated as layers of one texture. A layer that a
        pass writes may not be inside the array view that the same pass binds.
      - A steady-state draw checks one slot identity and never probes the epoch cache.
      - Enforces strict _same_sizes() validation on construction and immediate O(1) drop
        to PostCache(16, 2) + DirectMappedEpochCache<16> on retirement or roster drift.
    """

    def __init__(self, records=(), *, capacity=16, funded=True):
        super().__init__(capacity, 2)
        self.roster = ()
        self.table_group = None
        self.slot_indices = ()
        self.uniform_ring = None
        self.epoch_cache = DirectMappedEpochCache()
        self.bindings = ()
        self.warm_keys = 1
        self.selectors = self.identities = self.drops = 0
        if (funded is not True or type(records) is not tuple or not records
                or type(capacity) is not int or capacity < 1):
            return
        first = records[0]
        self._validate(first)
        for record in records[1:]:
            self._validate(record)
            if record[:4] != first[:4] or not self._same_sizes(first, record):
                return

        n = len(first.views)
        array_views = []
        # Map each (slot, binding_pos) -> (array_view_idx, layer_idx)
        per_slot = [[None] * n for _ in range(len(records))]
        static_by_key = {}

        for pos in range(n):
            col = [rec.views[pos] for rec in records]
            self.view_pairs += len(records)
            unique_col = []
            idx_map = {}
            for v in col:
                if v not in idx_map:
                    idx_map[v] = len(unique_col)
                    unique_col.append(v)
            if len(unique_col) > 1:
                # Rotating 2D binding -> 1 WebGPU-Core texture_2d_array<f32> view across compatible format & backing.
                # Rotating 3D LUTs cannot share a single texture_3d without Z-bleed; fall back safely.
                if len({v.fmt for v in unique_col}) != 1 or len({v.backing for v in unique_col}) != 1:
                    return
                ext = unique_col[0].extent
                if ext[2] > 1 or len(unique_col) > 256:
                    return
                fmt = unique_col[0].fmt
                backing = unique_col[0].backing
                view_idx = len(array_views)
                array_views.append(ArrayTextureView("texture_2d_array", ext, tuple(unique_col), fmt, backing))
                for s_idx, v in enumerate(col):
                    per_slot[s_idx][pos] = (view_idx, idx_map[v])
            else:
                v0 = unique_col[0]
                static_by_key.setdefault((v0.extent, v0.fmt, v0.backing), []).append((pos, v0))

        # Pack static same-(extent, fmt, backing) 2D views into WebGPU-Core texture_2d_array
        # (<= 256 layers); keep distinct 3D LUTs (ext[2] > 1) as separate texture_3d bindings
        # so trilinear Z-bleed cannot occur across adjacent 3D LUTs without Z-border clamping.
        for (ext, fmt, backing), items in static_by_key.items():
            is_3d = ext[2] > 1
            kind = "texture_3d" if is_3d else "texture_2d_array"
            # Deduplicate identical static views before grouping.
            uniq_views = []
            pos_to_u = {}
            for pos, v in items:
                if v not in pos_to_u:
                    pos_to_u[v] = len(uniq_views)
                    uniq_views.append(v)
            chunk_size = 1 if is_3d else 256
            chunk_base_view = len(array_views)
            for start in range(0, len(uniq_views), chunk_size):
                chunk = tuple(uniq_views[start:start + chunk_size])
                array_views.append(ArrayTextureView(kind, ext, chunk, fmt, backing))
            for pos, v in items:
                u_idx = pos_to_u[v]
                v_idx = chunk_base_view + u_idx // chunk_size
                l_idx = u_idx % chunk_size
                for s_idx in range(len(records)):
                    per_slot[s_idx][pos] = (v_idx, l_idx)

        if len(array_views) > capacity:
            return
        self.roster = records
        self.bindings = first.bindings
        self._array_views = tuple(array_views)
        self.slot_indices = tuple(tuple(row) for row in per_slot)
        self.uniform_ring = FrameUniformRing(self.slot_indices)

    def clear(self):
        if self.roster:
            self.drops += 1
            self.roster = self.slot_indices = self.bindings = ()
            self._array_views = ()
            self.uniform_ring = None
            self.table_group = None
        self.epoch_cache.clear()
        super().clear()

    def retire(self, view, *, device_epoch=None):
        self.epoch_cache.retire_view(view, device_epoch=device_epoch)
        super().retire(view, device_epoch=device_epoch)

    def _retire(self, affected):
        if self.roster and any(map(affected, self.roster)):
            self.clear()
        super()._retire(affected)

    def retained(self):
        if not self.roster:
            return tuple(self.entries)
        return (self.table_group,) if self.table_group is not None else ()

    @staticmethod
    def _epoch_key(request):
        return (
            ((request.device_epoch & 0xFFFF) << 16)
            ^ ((request.layout & 0xFF) << 8)
            ^ (request.layout_epoch & 0xFF)
            ^ len(request.views)
        )

    def resolve(self, request, slot=None):
        """Return (group, (dyn_offset, slice_pairs)) or (fallback_group, None)."""
        if self.roster:
            self.selectors += 1
            if type(slot) is int and 0 <= slot < len(self.roster):
                self.identities += 1
                if self.roster[slot] is request:
                    first = self.roster[0]
                    if self.table_group is None:
                        candidate = Request(
                            first.device_epoch, first.layout, first.layout_epoch,
                            tuple(range(len(self._array_views))), self._array_views)
                        before_ec = self.epoch_cache.creations
                        self.table_group = self.epoch_cache.get(self._epoch_key(first), candidate)
                        if self.epoch_cache.creations > before_ec:
                            self.creations += 1
                        self.peak_refs = max(self.peak_refs, len(self._array_views))
                    dyn_offset = self.uniform_ring.offset(slot)
                    return self.table_group, (dyn_offset, self.slot_indices[slot])
            self._validate(request)
            self.clear()
            group = self._lookup(request)
            self.epoch_cache.get(self._epoch_key(group), group)
            return group, None
        group = super().get(request)
        self.epoch_cache.get(self._epoch_key(group), group)
        return group, None


# Preserve legacy symbol name for sibling tests (`test_m7_an4_lifetime.py`).
BindlessTable = BindlessTableV2


def _decode_bindless(group, indices, bindings):
    """Reconstruct exact binding map from a BindlessTableV2 WebGPU-Core draw result."""
    if indices is None:
        return _direct(group)
    dyn_offset, slice_pairs = indices
    _require(dyn_offset >= 0 and dyn_offset % FrameUniformRing.STRIDE == 0,
             "FrameUniformRing dynamic offset must align to 256 B")
    return (group.device_epoch, group.layout, group.layout_epoch,
            {b: tuple(group.views[v_idx].layers[l_idx])
             for b, (v_idx, l_idx) in zip(bindings, slice_pairs)})


def _check_bindless(trace, records, *, capacity=16, funded=True):
    """Oracle verification of BindlessTableV2 against PostCache(16, 2) and _direct."""
    old = PostCache(16, 2)
    table = BindlessTableV2(records, capacity=capacity, funded=funded)
    for slot, request in trace:
        group, indices = table.resolve(request, slot)
        reference = old.get(request)
        decoded = _decode_bindless(group, indices, request.bindings)
        _require(decoded == _direct(reference) == _direct(request),
                 "BindlessTableV2 decode mismatch")
    return old, table


def _request(slot, n=8):
    # Rotate only the first view, as in temporal history. Other inputs stay
    # shared, so strong references and unique textures are different counts.
    # Eight views stand for M6's distorted composite (post.rs, add_fullscreen of
    # layouts.distorted at 08a724504) with its sizes and formats at 1080p. M6 binds the
    # scene color or the input as the mask, so 5 and 7 have one size and format here.
    # Other widths are synthetic and uniform.
    full, hdr, bloom = (1920, 1080, 1), "Rgba16Float", "Rg11b10Ufloat"
    shapes = [(full, hdr)] * n
    if n == 8:
        shapes = [(full, hdr), ((960, 540, 1), bloom),                       # input, bloom level
                  ((32, 32, 32), "Rgb10a2Unorm"), ((32, 32, 32), "Rgb10a2Unorm"),  # LUTs
                  ((60, 34, 1), bloom), (full, hdr),                         # diffusion level, mask
                  (full, "Rg16Float"), (full, hdr)]                          # bend offsets, scene color
    views = tuple(View(100 + slot if i == 0 else i, 1, extent, fmt)
                  for i, (extent, fmt) in enumerate(shapes))
    return Request(1, 7, 1, tuple(range(n)), views)


def _check(trace, width, slots):
    """Independent last-access timestamps predict every hit and eviction.

    Counted traces share one layout, extent vector and generation per view,
    where the two-slot model matches M6's last/other replacement exactly.
    """
    cache = PostCache(width, slots)
    last = {}
    for t, request in enumerate(trace):
        expected = _direct(request)
        key = tuple(sorted(expected[-1].items()))
        before = cache.creations
        actual = cache.get(request)
        _require(_direct(actual) == expected)
        _require(cache.creations - before == int(key not in last))
        last[key] = t
        if len(last) > slots:
            del last[min(last, key=last.get)]
        _require([tuple(sorted(_direct(g)[-1].items())) for g in cache.entries] == sorted(
            last, key=last.get, reverse=True))
    return cache


def _check_ring(trace, slots, *, funded=True):
    """Check every returned descriptor and both entries available for fallback."""
    old, ring = PostCache(16, 2), ProducerRing(slots, funded=funded)
    for slot, request in trace:
        actual = ring.get(request, slot)
        reference = old.get(request)
        _require(_direct(actual) == _direct(reference) == _direct(request))
        recent = [ring.keys[i] for i in ring.recent] if ring.keys else ring.entries
        _require(recent == old.entries)
        _require(ring.creations <= old.creations)
    return old, ring


def _owned_records(cache):
    """Enumerate strong cache leases, with the most recent record first."""
    if not isinstance(cache, ProducerRing) or not cache.keys:
        return cache.entries
    recent = [cache.keys[i] for i in cache.recent]
    if isinstance(cache, FlightRing):
        return recent
    return recent + [k for k in cache.keys if k is not None and k not in recent]


def _lifetime_cost(cache, trace, prior, *, retirements=None):
    """Replay with at most prior previous submissions outstanding at lookup.

    Assign each creation an independent serial. Two groups re-created for
    one descriptor both cost space until their respective fences complete.
    Optional retirements map a zero-based lookup to (device epoch, view)
    notices delivered before that lookup. Outstanding submissions keep their
    own leases. The observers and the queue are outside the measured lookup.
    """
    if type(prior) is not int or prior < 0:
        raise ValueError("the number of prior submissions must be nonnegative")
    owned, pending = {}, []
    peak_owned = peak_live = peak_distinct = 0
    recency_updates = 0
    for index, (slot, request) in enumerate(trace):
        through = max(0, index - prior)
        if len(pending) > prior:
            pending.pop(0)
        if retirements and index in retirements:
            for epoch, view in retirements[index]:
                cache.retire(view, device_epoch=epoch)
            owned = {key: owned[key] for key in _owned_records(cache)}
        last_use = 0
        if isinstance(cache, FlightRing):
            cache.complete(through)
            if type(slot) is int and 0 <= slot < len(cache.last_use):
                last_use = cache.last_use[slot]
        before = cache.creations
        indexed = isinstance(cache, ProducerRing)
        actual = cache.get(request, slot) if indexed else cache.get(request)
        _require(_direct(actual) == _direct(request))
        if cache.creations == before + 1:
            serial = cache.creations
        elif actual in owned:
            serial = owned[actual]
        else:
            # An equal descriptor on some other submission cannot establish
            # ownership. Require the exact record on the named submission.
            _require(isinstance(cache, FlightRing))
            _require(through < last_use <= index, "cache hit after the last lease expired")
            serial, queued = pending[last_use - through - 1]
            _require(queued is actual is request, "incorrect submission lease")
        _require(cache.creations in (before, before + 1))
        pending.append((serial, actual))
        recency_updates += next(iter(owned), None) != actual
        owned[actual] = serial
        owned = {key: owned[key] for key in _owned_records(cache)}
        live = dict(pending)
        live.update((s, key) for key, s in owned.items())
        peak_owned = max(peak_owned, sum(len(key.views) for key in owned))
        peak_live = max(peak_live, sum(len(key.views) for key in live.values()))
        views = {(key.device_epoch, v) for key in live.values() for v in key.views}
        peak_distinct = max(peak_distinct, len(views))
    if isinstance(cache, FlightRing):
        cache.complete(cache.submitted)
    pending.clear()
    _require(peak_owned == cache.peak_refs)
    return dict(creations=cache.creations, comparisons=cache.comparisons,
                validated_bindings=cache.validated_bindings, view_pairs=cache.view_pairs,
                size_pairs=cache.size_pairs, recency_updates=recency_updates,
                stamps=getattr(cache, "stamps", 0), fence_checks=getattr(cache, "fence_checks", 0),
                borrows=getattr(cache, "borrows", 0), peak_owned_refs=peak_owned,
                peak_live_refs=peak_live, peak_distinct_views=peak_distinct,
                drained_refs=sum(len(key.views) for key in owned))


def lifetime_study():
    """Synthetic counts only. All arms use the same producer and fence trace.

    Peak live view references count one complete vector per distinct live
    group across cache and queue. Producer binding records are additional.
    Neither count estimates allocator bytes, texture backing or GPU time.
    """
    results = []
    for count, prior in ((2, 0), (3, 2), (3, 3), (4, 0), (4, 3), (4, 4), (5, 5)):
        producer = list(enumerate(_request(i) for i in range(count)))
        trace = producer * 16
        results.append(dict(sets=count, prior=prior, submissions=len(trace),
                            producer_bindings=sum(len(k.views) for _, k in producer),
                            lru2=_lifetime_cost(PostCache(16, 2), trace, prior),
                            ring=_lifetime_cost(ProducerRing(count, funded=True), trace, prior),
                            flight=_lifetime_cost(FlightRing(count, funded=True), trace, prior)))
    return results


def _verify():
    rng = Random(0xA74)
    ring_rng = Random(0xA75)
    for n in (1, 3, 8, 14, 16):
        choices = [_request(i, n) for i in range(7)]
        trace = [rng.choice(choices) for _ in range(512)]
        _check(trace, 16, 4)
        if n <= 8:
            _check(trace, 8, 2)
        for count in (2, 3, 4, 5):
            producer = list(enumerate(choices[:count]))
            _, ring = _check_ring([ring_rng.choice(producer) for _ in range(128)], count)
            _require(bool(ring.keys) == (count in (3, 4)))

    base = _request(0, 3)._replace(bindings=(0, 1, 6))  # focus composite
    a, b, c = base.views
    shorter = base._replace(bindings=(0, 1), views=(a, b))
    # Zip alone would accept a shorter prefix if M6's fixed-layout contract
    # were relaxed. This is a guard against extending that predicate as-is.
    _require(all(x == y for x, y in zip(base.views, shorter.views)))
    for changed in (shorter, base._replace(bindings=(0, 1, 9)),
                    base._replace(device_epoch=2), base._replace(layout=8),
                    base._replace(layout_epoch=2), base._replace(views=(b, a, c)),
                    base._replace(views=(a, b, b)),
                    base._replace(views=(a, b, c._replace(generation=2))),
                    base._replace(views=(a, b, c._replace(extent=(960, 540, 1))))):
        cache = PostCache(16, 4)
        cache.get(base)
        _require(_direct(cache.get(changed)) == _direct(changed) != _direct(base))
        _require(_direct(cache.get(changed)) == _direct(changed))
        _require(cache.creations == 2)
        incompatible = changed[:4] != base[:4] or changed.views[-1].extent != c.extent
        if incompatible:
            _require(cache.entries == [changed])
        # A new, compatible view set can still fill an empty slot.
        for slot in (0, 1):
            _, ring = _check_ring([(0, base), (slot, changed), (slot, changed)], 4)
            if incompatible or slot == 0:
                _require(not ring.keys and ring.entries == cache.entries)
    # All four references to the old mask must go when just its size changes.
    cache = PostCache(16, 4)
    for i in range(4):
        cache.get(_request(i))
    old = _request(0)
    mask = View(90, 1, (1280, 720, 1))
    resized = old._replace(views=old.views[:5] + (mask,) + old.views[6:])
    cache.get(resized)
    _require(cache.entries == [resized])
    for bad in (_request(0, 0), _request(0, 17), base._replace(bindings=(0, 1)),
                base._replace(bindings=(0, 0, 6))):
        try:
            cache.get(bad)
        except ValueError:
            _require(cache.entries == [resized])
            continue
        raise AssertionError("invalid binding list accepted")

    # M6 F4 character unpack, renderer.rs:1249-1252,5776-5805 and
    # pipelines.rs:1201. A non-sharing frame drops even a reusable group.
    unpack = _request(0, 1)._replace(bindings=(24,))
    for cache in (PostCache(1, 2), PostCache(16, 4)):
        for _ in range(16):
            cache.get(unpack)
        _require(cache.creations == 1)
        cache.clear()
        _require(not cache.entries)
        cache.get(unpack)
        _require(cache.creations == 2)

    # BindlessTableV2 (100% WebGPU-Core texture_2d_array + FrameUniformRing 256 B dynamic offset)
    # parity, resize rejection, retirement, DirectMappedEpochCache<16>, duplicate, and 5-set checks.
    for count in (2, 3, 4, 5):
        recs = tuple(_request(i) for i in range(count))
        trace = list(enumerate(recs)) * 16
        _, tbl = _check_bindless(trace, recs)
        _require((tbl.creations, tbl.comparisons, tbl.peak_refs) == (1, 0, 7),
                 f"BindlessTableV2 count={count} mismatch: {(tbl.creations, tbl.comparisons, tbl.peak_refs)}")
        _require(tbl.uniform_ring.first_instance == 0, "first_instance must remain 0")
    dup_recs = tuple(_request(i) for i in range(3)) + (_request(2),)
    _, dup_tbl = _check_bindless(list(enumerate(dup_recs)), dup_recs)
    _require((dup_tbl.creations, dup_tbl.comparisons, dup_tbl.peak_refs) == (1, 0, 7),
             "BindlessTableV2 duplicate mismatch")
    # PROTO-H04: mismatched extent inside roster MUST be rejected by _same_sizes().
    recs4 = tuple(_request(i) for i in range(4))
    bad_ext = recs4[1]._replace(
        views=(recs4[1].views[0]._replace(extent=(1280, 720, 1)),) + recs4[1].views[1:]
    )
    bad_tbl = BindlessTableV2((recs4[0], bad_ext, recs4[2], recs4[3]))
    _require(not bad_tbl.roster, "mismatched texture extent admitted into BindlessTableV2")
    # DirectMappedEpochCache<16> O(1) bitmask hit & view retirement check.
    dm = DirectMappedEpochCache()
    for i, r in enumerate(recs4):
        _require(dm.get(i, r) is r, "DirectMappedEpochCache miss")
    _require(dm.creations == 4 and bin(dm.occ_mask).count("1") == 4, "DirectMappedEpochCache occ")
    dm.retire_view(recs4[2].views[0], device_epoch=1)
    _require(dm.retires == 1 and bin(dm.occ_mask).count("1") == 3, "DirectMappedEpochCache retire")
    # Retirement immediately drops the static table and falls back cleanly.
    tbl4 = BindlessTableV2(recs4)
    views_3d = [av for av in tbl4._array_views if av.kind == "texture_3d"]
    _require(len(views_3d) == 2 and all(len(av.layers) == 1 for av in views_3d),
             f"distinct 32^3 LUTs must remain separate single-layer texture_3d bindings: {views_3d}")
    g0, idx0 = tbl4.resolve(recs4[0], 0)
    _require(_decode_bindless(g0, idx0, recs4[0].bindings) == _direct(recs4[0]), "decode g0")
    _require(tbl4.epoch_cache.creations == 1 and bin(tbl4.epoch_cache.occ_mask).count("1") == 1,
             "BindlessTableV2 resolve() must populate epoch_cache")
    probes = []
    tbl4.epoch_cache.get = lambda *args: probes.append(args)
    g0_hit, _ = tbl4.resolve(recs4[1], 1)
    _require(g0_hit is g0 and tbl4.epoch_cache.creations == 1,
             "BindlessTableV2 steady-state resolve() must keep its group")
    _require(not probes, "a steady-state resolve() must not probe occupied entries")
    del tbl4.epoch_cache.get
    tbl4.retire(recs4[3].views[0], device_epoch=1)
    _require(not tbl4.roster and not tbl4.retained(), "retire drop")
    _require(tbl4.epoch_cache.retires == 1 and tbl4.epoch_cache.occ_mask == 0,
             "retire() must evict packed entry from epoch_cache")
    g1, idx1 = tbl4.resolve(recs4[0], 0)
    _require(idx1 is None and _direct(g1) == _direct(recs4[0]), "post-retire fallback")
    _require(tbl4.epoch_cache.creations == 2 and bin(tbl4.epoch_cache.occ_mask).count("1") == 1,
             "fallback resolve() must query epoch_cache")

    # clear() and a roster change must release every group that the epoch cache holds.
    for drift in (False, True):
        cleared = BindlessTableV2(recs4)
        cleared.resolve(recs4[0], 0)
        if drift:
            cleared.resolve(recs4[0]._replace(layout_epoch=3), 0)
        else:
            cleared.clear()
        held = [entry[1] for entry in cleared.epoch_cache.slots if entry is not None]
        _require(len(held) == bin(cleared.epoch_cache.occ_mask).count("1") == int(drift), "stale epoch cache")
        _require(not any(type(view) is ArrayTextureView for group in held for view in group.views),
                 "retired array view still held")

    # BUG-PY-02: distinct TextureFormat or distinct backing handle MUST NOT share texture_2d_array views.
    fmt_views = (
        View(1, 1, (1920, 1080, 1), fmt="Rgba8UnormSrgb"),
        View(2, 1, (1920, 1080, 1), fmt="Rgba8Unorm"),
        View(3, 1, (1920, 1080, 1), fmt="Bc7RgbaUnorm"),
    )
    fmt_recs = (
        Request(1, 7, 1, (0, 1, 2), fmt_views),
        Request(1, 7, 1, (0, 1, 2), fmt_views),
    )
    fmt_tbl = BindlessTableV2(fmt_recs)
    _require(len(fmt_tbl._array_views) == 3, "distinct TextureFormats must stay in separate array views")
    _require({av.fmt for av in fmt_tbl._array_views} == {"Rgba8UnormSrgb", "Rgba8Unorm", "Bc7RgbaUnorm"},
             "ArrayTextureView must preserve TextureFormat")
    for slot, req in enumerate(fmt_recs):
        fg, fidx = fmt_tbl.resolve(req, slot)
        _require(_decode_bindless(fg, fidx, req.bindings) == _direct(req), "format-isolated decode")

    backing_views = (
        View(10, 1, (1024, 1024, 1), fmt="Rgba8Unorm", backing=101),
        View(11, 1, (1024, 1024, 1), fmt="Rgba8Unorm", backing=102),
        View(12, 1, (1024, 1024, 1), fmt="Rgba8Unorm", backing=101),
    )
    backing_recs = (Request(1, 7, 1, (0, 1, 2), backing_views),)
    backing_tbl = BindlessTableV2(backing_recs)
    _require(len(backing_tbl._array_views) == 2, "distinct backing textures must not share an ArrayTextureView")
    _require(len(backing_tbl._array_views[0].layers) == 2 and len(backing_tbl._array_views[1].layers) == 1,
             "views sharing (extent, fmt, backing=101) pack while backing=102 stays separate")

    # Rotating bindings with mismatched formats or mismatched backing handles fall back safely.
    rot_bad_fmt = (
        Request(1, 7, 1, (0,), (View(1, 1, (64, 64, 1), fmt="Rgba8Unorm"),)),
        Request(1, 7, 1, (0,), (View(2, 1, (64, 64, 1), fmt="Rgba8UnormSrgb"),)),
    )
    _require(not BindlessTableV2(rot_bad_fmt).roster, "mixed-format rotating roster must fall back")
    rot_bad_backing = (
        Request(1, 7, 1, (0,), (View(1, 1, (64, 64, 1), fmt="Rgba8Unorm", backing=1),)),
        Request(1, 7, 1, (0,), (View(2, 1, (64, 64, 1), fmt="Rgba8Unorm", backing=2),)),
    )
    _require(not BindlessTableV2(rot_bad_backing).roster, "mixed-backing rotating roster must fall back")

    # Distinct 3D LUTs must NEVER stack into a single texture_3d without Z-border clamping (trilinear Z-bleed guard).
    lut_views = (
        View(201, 1, (32, 32, 32)),
        View(202, 1, (32, 32, 32)),
        View(201, 1, (32, 32, 32)),
    )
    lut_tbl = BindlessTableV2((Request(1, 7, 1, (0, 1, 2), lut_views),))
    _require(len(lut_tbl._array_views) == 2
             and all(av.kind == "texture_3d" and len(av.layers) == 1 for av in lut_tbl._array_views),
             "identical 3D LUTs deduplicate while distinct 3D LUTs stay separate texture_3d views")
    rot_3d = (
        Request(1, 7, 1, (0,), (View(301, 1, (32, 32, 32)),)),
        Request(1, 7, 1, (0,), (View(302, 1, (32, 32, 32)),)),
    )
    _require(not BindlessTableV2(rot_3d).roster, "rotating distinct 3D LUTs must not stack into texture_3d")

    # 2-way DirectMappedEpochCache LRU eviction check: conflict miss in full set evicts LRU way, not always way 0.
    lru_dm = DirectMappedEpochCache()
    req_a, req_b, req_c = recs4[0], recs4[1], recs4[2]
    _require(lru_dm.get(0, req_a) is req_a and lru_dm.get(8, req_b) is req_b)
    _require(lru_dm.creations == 2)
    # Touch req_a (way 0) -> req_a is MRU, req_b (way 1) is LRU. Inserting req_c (set 0) must evict req_b!
    _require(lru_dm.get(0, req_a) is req_a and lru_dm.creations == 2)
    _require(lru_dm.get(16, req_c) is req_c and lru_dm.creations == 3)
    _require(lru_dm.get(0, req_a) is req_a and lru_dm.creations == 3,
             "MRU way 0 must stay cached after conflict miss")
    _require(lru_dm.get(8, req_b) is req_b and lru_dm.creations == 4,
             "LRU way 1 must have been evicted on conflict miss")
    # Currently set 0 has way 0 = req_a (LRU), way 1 = req_b (MRU).
    # Inserting req_c must evict LRU way 0 (req_a) and keep MRU way 1 (req_b).
    _require(lru_dm.get(16, req_c) is req_c and lru_dm.creations == 5)
    _require(lru_dm.get(8, req_b) is req_b and lru_dm.creations == 5,
             "MRU way 1 must stay cached after conflict miss")
    _require(lru_dm.get(0, req_a) is req_a and lru_dm.creations == 6,
             "LRU way 0 must have been evicted on conflict miss")


def run():
    _verify()
    results = []
    for count in (4, 2, 5):
        recs = tuple(_request(i) for i in range(count))
        trace = list(recs) * 16
        old = _check(trace, 8, 2)
        _, table = _check_bindless(list(enumerate(recs)) * 16, recs)
        _require(old.creations == {4: 64, 2: 2, 5: 80}[count], "baseline creations")
        _require((table.creations, table.comparisons, table.peak_refs) == (1, 0, 7),
                 "BindlessTableV2 metrics")
        fixture = (f"M6 two-slot LRU vs WebGPU-Core BindlessTableV2 (texture_2d_array + 256 B FrameUniformRing), "
                   f"{count} sets of M6's eight distorted-composite views cycled 16 times from cold at one post position. "
                   "History rotates through layers of one texture; no bound layer is written")
        results.append(dict(name=f"AN4 {count}-set cycle", unit="bind group creations",
                            fixture=fixture, baseline=old.creations, optimized=table.creations))
        if count == 4:
            results.append(dict(name="AN4 lookup cost", unit="occupied entry comparisons",
                                fixture=fixture + ", MRU probes vs FrameUniformRing dynamic offset. Each draw still checks one slot identity",
                                baseline=old.comparisons, optimized=table.comparisons))
            results.append(dict(name="AN4 retained views", unit="peak view references",
                                fixture=fixture + ", 16 per-entry views vs 7 packed views of distinct size or format",
                                baseline=old.peak_refs, optimized=table.peak_refs))
    recs4 = tuple(_request(i) for i in range(4))
    producer = list(enumerate(recs4))
    old, table = _check_bindless(producer * 16, recs4)
    _require((old.creations, old.comparisons, old.peak_refs) == (64, 125, 16), "ring baseline")
    _require((table.creations, table.comparisons, table.peak_refs) == (1, 0, 7), "ring table")
    fixture = ("M6 vs WebGPU-Core BindlessTableV2 (texture_2d_array + FrameUniformRing), four sets of M6's eight "
               "distorted-composite views cycled 16 times from cold")
    results.extend((
        dict(name="AN4 producer ring", unit="bind group creations", fixture=fixture,
             baseline=old.creations, optimized=table.creations),
        dict(name="AN4 ring lookup cost", unit="occupied entry comparisons",
             fixture=fixture + ", 125 ordered probes vs 256 B FrameUniformRing dynamic offset (0 probes, one slot identity check per draw).",
             baseline=old.comparisons, optimized=table.comparisons),
        dict(name="AN4 ring retained views", unit="peak view references",
             fixture=fixture + ", 16 per-entry refs vs 7 packed views of distinct size or format. Excludes producer and in-flight leases.",
             baseline=old.peak_refs, optimized=table.peak_refs),
    ))

    dup_recs = recs4[:3] + (_request(2),)
    old, dup_tbl = _check_bindless(list(enumerate(dup_recs)), dup_recs)
    _require((old.comparisons, dup_tbl.comparisons) == (4, 0), "duplicate selector")
    results.append(dict(name="AN4 duplicate selector", unit="occupied entry comparisons",
                        fixture="A B C C in slots 0–3. Duplicate slots alias FrameUniformRing slice descriptors with 0 probes and one slot identity check per draw.",
                        baseline=old.comparisons, optimized=dup_tbl.comparisons))
    recs5 = tuple(_request(i) for i in range(5))
    old, tbl5 = _check_bindless(list(enumerate(recs5)) * 16, recs5)
    _require((old.creations, tbl5.creations) == (80, 1), "5-set fallback")
    results.append(dict(name="AN4 5-set fallback", unit="bind group creations",
                        fixture="Five declared sets of eight views cycled 16 times. M6 two-slot LRU vs 7-view WebGPU-Core BindlessTableV2.",
                        baseline=old.creations, optimized=tbl5.creations))
    return results


if __name__ == "__main__":
    import argparse
    import json

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lifetime", action="store_true", help="report queue and cache costs as JSON")
    print(json.dumps(lifetime_study(), indent=2) if parser.parse_args().lifetime else run())
