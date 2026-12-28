"""BI3/VX4 foliage block checks and ED3 cook inputs at M6 185b06b4.

Run python3 -ISB designs/tools/m7_foliage.py for logical work counts.
Consumes metadata for one validated document, cook target and immutable generation.
The dependency tuples model the inputs to CacheKey::new before postcard encoding.
"""
from dataclasses import dataclass
import struct
from uuid import UUID


INLINE = 1 << 31
U32 = (1 << 32)-1
_U32 = struct.Struct("<I")
_U32X8 = struct.Struct("<8I")
BLOCK = 112          # M6 line 77's 80 B record plus five inline words and 12 B of padding.
NO_TABLE = U32       # foliage_field::NO_TABLE
_U32X16 = struct.Struct("<16I")


def field_group(chunks, capacity, blocks, table, *, inline):
    """List one accepted group in original chunk order, with one block per draw.

    chunks contains (first plant, count, light list, last run word) after
    visibility, level and fade selection. The last word is M6's ramp share or
    ground word, and chunks join a run only where it matches. table belongs to this generation and is shared by
    preceding groups. Append external rows only after all checks succeed.
    """
    if (type(capacity) is not int or not 0 < capacity <= U32
            or type(inline) is not bool or type(table) is not list
            or type(blocks) is not tuple or not blocks
            or any(type(b) is not bytes or len(b) != BLOCK or any(b[80:]) for b in blocks)):
        raise ValueError("invalid field capacity, layout or block padding")
    runs = []
    before = 0
    for first, count, light, last in chunks:
        if (any(type(x) is not int for x in (first, count, light, last))
                or first < 0 or count <= 0 or first+count > capacity
                or before+count > U32 or not 0 <= light <= U32 or not 0 <= last <= U32):
            raise ValueError("invalid plant range or light list")
        if not runs or runs[-1][0]+before-runs[-1][1] != first or runs[-1][2:] != (light, last):
            runs.append((first, before, light, last))
        before += count
    if not 0 < len(runs) < INLINE:
        raise ValueError("empty group or ambiguous run count")
    if inline and len(runs) <= 2 and runs[-1][1] < INLINE:
        head, _, light, last = runs[0]
        second, split, other, other_last = runs[1] if len(runs) == 2 else (0, 0, 0, 0)
        word, tail = INLINE | split, (light, second, other, last, other_last, 0, 0, 0)
        runs.clear()
    else:
        head, word, tail = len(table), len(runs), None
        if head + word > U32:
            raise ValueError("field table index overflow")
    result = []
    pack_u32 = _U32.pack_into
    for block in blocks:
        data = bytearray(block)
        pack_u32(data, 28, head)
        pack_u32(data, 48, word)
        if tail:
            pack_u32(data, 72, NO_TABLE)
            _U32X8.pack_into(data, 80, *tail)
        result.append(bytes(data))
    table.extend(runs)
    return before, tuple(result)


def field_lookup(block, table, index):
    """One field_run call with a valid instance_index. Count WGSL row references."""
    first, = _U32.unpack_from(block, 28)
    count, = _U32.unpack_from(block, 48)
    if count & INLINE:
        split = count & (INLINE-1)
        light, second, other, last, other_last, *_ = _U32X8.unpack_from(block, 80)
        if split and index >= split:
            return second+(index-split), other, other_last, 0
        return first+index, light, last, 0
    low, high, reads = first, first+count, 1
    while high-low > 1:
        middle = (low+high)//2
        reads += 1
        if table[middle][1] <= index:
            low = middle
        else:
            high = middle
    base, start, light, last = table[low]
    return base+(index-start), light, last, reads


def check_modes_z(word):
    """Validate a packed modes.z palette descriptor u32 and return its palette counts."""
    if type(word) is not int or not 0 <= word <= U32:
        raise ValueError("invalid modes.z palette word")
    entries = ((word >> (8 * i)) & 255 for i in range(4))
    counts = tuple(entry >> 4 for entry in entries if entry)
    if table(counts) != word:
        raise ValueError("noncanonical palette offset or gap")
    return counts


def places(name, materials, *, modes=None, return_mask=False):
    """Model the zone cook. A match at index zero still proves presence.

    Pass modes (an iterable of packed modes.z descriptors per slot, or None for
    non-foliage slots) to enforce cooked palette bounds per slot. Pass
    return_mask=True to receive (word, matched_mask) so callers can distinguish
    a real match at palette index 0 from an unmatched slot.
    """
    if type(name) is not str:
        raise ValueError("palette name must be a string")
    if type(return_mask) is not bool:
        raise ValueError("return_mask must be boolean")
    mode_list = None
    if modes is not None:
        mode_list = tuple(modes)
    materials = tuple(materials)
    if mode_list is not None and len(mode_list) != len(materials):
        raise ValueError("modes.z count must match material slot count")
    word = 0
    matched_mask = 0
    for slot, names in enumerate(materials):
        if len(names) > 4 or len(set(names)) != len(names) or any(type(x) is not str for x in names):
            raise ValueError("ambiguous or oversized material palette list")
        palette_limit = None
        if mode_list is not None and mode_list[slot] is not None:
            palette_limit = len(check_modes_z(mode_list[slot]))
            if len(names) > palette_limit:
                raise ValueError("material palette exceeds modes.z palette count")
        if name not in names:
            continue
        if slot >= 16:
            raise ValueError("unrepresentable slot")
        idx = names.index(name)
        if palette_limit is not None and idx >= palette_limit:
            raise ValueError("matched palette index exceeds modes.z bounds")
        word |= idx << (2 * slot)
        matched_mask |= 1 << slot
    if not matched_mask:
        raise ValueError("no matching material")
    return (word, matched_mask) if return_mask else word


def table(counts):
    """Pack modes.z after validating the cooked tint array."""
    if not 1 <= len(counts) <= 4 or any(type(n) is not int or not 1 <= n <= 8 for n in counts):
        raise ValueError("invalid tint counts")
    word = base = 0
    for i, count in enumerate(counts):
        word |= ((count << 4) | base) << (i * 8)
        base += count
    if base > 16:
        raise ValueError("foliage block overflow")
    return word


def check_tints(family, params):
    """Additional check after ArchivedMaterial::validate, before a GPU upload."""
    params = memoryview(params).cast("B")
    if family != "Foliage" or len(params) != 224:
        raise ValueError("expected a 224-byte Foliage block")
    # Eight vec4s precede modes. Its third word holds four descriptor bytes.
    word, = _U32.unpack_from(params, 136)
    counts = check_modes_z(word)
    used = sum(counts)
    for index, tint in enumerate(_U32X16.unpack_from(params, 160)):
        if index < used:
            if tint >> 24 != 255:
                raise ValueError("invalid tint alpha")
        elif tint:
            raise ValueError("nonzero unused tint")
    return counts


# Pipeline cache.rs EncodedDependency derives Ord in File, Asset order.
FILE, ASSET = range(2)
EMPTY_BLAKE3 = bytes.fromhex("af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262")


def asset_ref(asset, key):
    if not isinstance(asset, bytes) or len(asset) != 16 or not isinstance(key, bytes) or len(key) != 32:
        raise ValueError("invalid asset ID or cache key")
    return asset, key


@dataclass
class Plan:
    kinds: tuple           # (mesh ID, optional palette name) in source order
    slots: dict            # ordered (material ID, cache key) per mesh, None for embedded
    dependencies: tuple    # canonical typed inputs, including the optional atlas marker

    def selectors(self, sources):
        """On a cache miss, read each source revision once. Other families supply ()."""
        names = {None: ()}
        by_mesh = {}
        for mesh, slots in self.slots.items():
            for ref in slots:
                if ref not in names:
                    if ref not in sources:
                        raise ValueError("missing material source revision")
                    names[ref] = sources[ref]
            by_mesh[mesh] = tuple(names[ref] for ref in slots)
        words = []
        for i, (mesh, name) in enumerate(self.kinds):
            try:
                words.append(0 if name is None else places(name, by_mesh[mesh]))
            except ValueError as exc:
                raise ValueError(f"kinds[{i}].palette {name!r}: {exc}") from exc
        return tuple(words)


def plan(kinds, meshes, material_keys, *, atlas_owner=None):
    """Keep ordered slots separate from unordered dependency membership.

    meshes maps static mesh IDs to (key, ordered material IDs). IDs are 16 bytes
    and keys are 32 bytes. Supply the document ID as atlas_owner if any tree uses
    an impostor. This covers Part::Own only. Atlas bakes have separate keys.
    """
    kinds = tuple(kinds)
    slots = {}
    dependencies = set()
    if atlas_owner is not None:
        dependencies.add((FILE, f"#impostors of {UUID(bytes=atlas_owner)}", EMPTY_BLAKE3))
    for i, (mesh, name) in enumerate(kinds):
        if mesh not in meshes:
            raise ValueError(f"kinds[{i}].model is not a static mesh")
        if name is None or mesh in slots:
            continue
        key, ids = meshes[mesh]
        dependencies.add((ASSET, *asset_ref(mesh, key)))
        refs = []
        for material in ids:
            if material is None:
                refs.append(None)
                continue
            if material not in material_keys:
                raise ValueError("missing material key")
            ref = asset_ref(material, material_keys[material])
            refs.append(ref)
            dependencies.add((ASSET, *ref))
        slots[mesh] = tuple(refs)
    return Plan(kinds, slots, tuple(sorted(dependencies)))


def examples():
    """16 kinds, two bound materials per mesh, no atlas. Count own-document work."""
    for case, unique, name in (("None", 1, None), ("varied shared", 1, "varied"),
                               ("varied distinct", 16, "varied")):
        meshes = {}
        keys = {}
        sources = {}
        for i in range(unique):
            model, bark, leaves = (UUID(int=3*i + j).bytes for j in (1, 2, 3))
            meshes[model] = (model * 2, (bark, leaves))
            for asset, palettes in ((bark, ("default",)), (leaves, ("default", "varied"))):
                keys[asset] = asset * 2
                sources[asset, keys[asset]] = palettes
        kinds = tuple((mesh, name) for mesh in meshes) * (16 // unique)
        prepared = plan(kinds, meshes, keys)
        words = prepared.selectors(sources)
        # M6 visits each named mesh once for the key and again on a miss.
        named = sum(palette is not None for _, palette in kinds)
        reads = len(prepared.slots)
        rows = len(prepared.dependencies)
        yield case, (3*named, rows), (named, reads), (2*named, reads), (2*named, rows-reads), words


if __name__ == "__main__":
    print("16 kinds, M6 -> proposal. Logical counts for the foliage document only.")
    print("case               input rows    mesh hit   mesh miss   source miss   selector")
    for case, rows, hit, miss, sources, words in examples():
        counts = " ".join(f"{before:>5} -> {after:<2}" for before, after in (rows, hit, miss, sources))
        print(f"{case:17} {counts}      {words[0]:#010x}")
