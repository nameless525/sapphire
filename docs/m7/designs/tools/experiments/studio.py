"""D19 and D41 reference kernels. Count writes and hashes, never inferred time.

The UI control follows sapphire_look/src/ui.rs::page_bands and
sapphire_render/src/ui.rs::write_pages at a73ae4f. Scope: validated, tightly
packed R8 queue writes for one store, batch and page generation. Existing
horizontal-band zero padding must be safe in the allocated shelves.
"""
from hashlib import sha256
from operator import attrgetter
from random import Random
from typing import NamedTuple


def _check(condition, message):
    if not condition:
        raise AssertionError(message)


class Rect(NamedTuple):
    page: int
    x: int
    y: int
    width: int
    height: int
    offset: int


def _ordered(uploads, source, side):
    if type(side) is not int or not 0 < side <= 65535 or type(source) not in (bytes, bytearray):
        raise ValueError("invalid glyph storage")
    ordered = list(uploads)
    for u in ordered:
        if (type(u) is not Rect or any(type(v) is not int for v in u)
                or not 0 <= u.page <= 65535 or not 0 <= u.offset <= 0xffffffff
                or min(u.x, u.y) < 0 or min(u.width, u.height) < 1
                or u.x + u.width > side or u.y + u.height > side
                or u.offset + u.width * u.height > len(source)):
            raise ValueError("invalid glyph batch")
    ordered.sort(key=attrgetter("page", "y", "x"))
    return ordered


def _bands(uploads, source, side):
    """Control. Sort once, pack horizontally, pad under shorter cells."""
    return _horizontal(_ordered(uploads, source, side), source, side)


def _horizontal(ordered, source, side):
    bands, data = [], bytearray()
    page = None
    start = 0
    while start < len(ordered):
        first = ordered[start]
        end, right, height = start + 1, first.x + first.width, first.height
        while end < len(ordered):
            u = ordered[end]
            if u.page == first.page and u.y == first.y and u.x < right:
                raise ValueError("overlapping glyphs")
            if (u.page, u.y, u.x) != (first.page, first.y, right):
                break
            right += u.width
            height = max(height, u.height)
            end += 1
        width = right - first.x
        # Check the padded area as well as individual glyph rectangles.
        # Because rows arrive top to bottom, only the last occupied bottom
        # is needed for each x. Clear this scratch on a page change.
        if page != first.page:
            page = first.page
            bottom = [0] * side
        if max(bottom[first.x:right]) > first.y:
            raise ValueError("overlapping glyph bands")
        bottom[first.x:right] = [first.y + height] * width
        band = Rect(first.page, first.x, first.y, width, height, len(data))
        bands.append(band)
        data.extend(bytes(width * height))
        for u in ordered[start:end]:
            for y in range(u.height):
                src = u.offset + y * u.width
                dst = band.offset + y * width + u.x - first.x
                data[dst:dst + u.width] = source[src:src + u.width]
        start = end
    return bands, data


class BlitOp(NamedTuple):
    x: int
    y: int
    width: int
    height: int
    offset: int


class BlitBatch(NamedTuple):
    page: int
    ops: tuple
    slab: bytearray


def stage_blit(uploads, source, side):
    """UiAtlasBatchV2 coalesced linear-shelf copy_buffer_to_texture per touched atlas page.

    Validates disjointness and horizontal-band padding via _horizontal, then
    coalesces all writes for each page into one contiguous staging slab +
    BlitOp list (1 copy per touched page, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm).
    """
    ordered = _ordered(uploads, source, side)
    if not ordered:
        return []
    bands, data = _horizontal(ordered, source, side)
    batches = []
    start = 0
    while start < len(bands):
        page = bands[start].page
        end = start
        slab = bytearray()
        ops = []
        while end < len(bands) and bands[end].page == page:
            u = bands[end]
            area = u.width * u.height
            ops.append(BlitOp(u.x, u.y, u.width, u.height, len(slab)))
            slab.extend(data[u.offset:u.offset + area])
            end += 1
        batches.append(BlitBatch(page, tuple(ops), slab))
        start = end
    return batches


class AlignedCopyOp(NamedTuple):
    page: int
    x: int
    y: int
    width: int
    height: int
    offset: int
    bytes_per_row: int


class AlignedCopyBatch(NamedTuple):
    page: int
    ops: tuple
    slab: bytearray


def stage_linear_shelf_aligned(uploads, source, side, align=256):
    """Legal WebGPU 256 B-aligned linear-shelf copy_buffer_to_texture coalescer.

    Validates disjointness via _horizontal (never crossing or clobbering occupied
    gaps), vertically folds contiguous same-x/width bands, and packs every copy
    with legal bytes_per_row % align == 0 (align >= 256, multiple of 256).
    """
    if type(align) is not int or align < 256 or align % 256 != 0:
        raise ValueError("WebGPU copy_buffer_to_texture requires bytes_per_row multiple of 256")
    ordered = _ordered(uploads, source, side)
    if not ordered:
        return []
    bands, data = _horizontal(ordered, source, side)
    _fold(bands)
    batches = []
    start = 0
    while start < len(bands):
        page = bands[start].page
        end = start
        slab = bytearray()
        ops = []
        while end < len(bands) and bands[end].page == page:
            u = bands[end]
            bpr = ((u.width + align - 1) // align) * align
            offset = len(slab)
            ops.append(AlignedCopyOp(page, u.x, u.y, u.width, u.height, offset, bpr))
            pad = bytes(bpr - u.width)
            for y in range(u.height):
                src = u.offset + y * u.width
                slab.extend(data[src:src + u.width])
                if pad:
                    slab.extend(pad)
            end += 1
        batches.append(AlignedCopyBatch(page, tuple(ops), slab))
        start = end
    return batches


def pack_bump_shelf_aligned(payloads, width=8, height=16, side=512, align=256):
    """Generational bump-shelf allocator packing newly rasterized glyphs contiguously
    into 1..4 legal 256 B-aligned copy_buffer_to_texture bands (zero occupied gaps).
    """
    if (type(width) is not int or type(height) is not int or width <= 0 or height <= 0
            or width > side or height > side or type(align) is not int or align < 256 or align % 256 != 0):
        raise ValueError("invalid bump-shelf parameters")
    cols = side // width
    rows_per_page = side // height
    per_page = cols * rows_per_page
    rects, raw = [], bytearray()
    for i, blob in enumerate(payloads):
        if type(blob) is not bytes or len(blob) != width * height:
            raise ValueError("invalid glyph blob")
        page, slot = divmod(i, per_page)
        gy, gx = divmod(slot, cols)
        rects.append(Rect(page, gx * width, gy * height, width, height, len(raw)))
        raw.extend(blob)
    return rects, raw, stage_linear_shelf_aligned(rects, raw, side, align=align)


def _paint_aligned(batches, side):
    pages = {}
    for batch in batches:
        if batch.page not in pages:
            pages[batch.page] = bytearray([173]) * (side * side)
        page = pages[batch.page]
        slab = batch.slab
        for op in batch.ops:
            _check(op.bytes_per_row >= op.width and op.bytes_per_row % 256 == 0,
                   "illegal WebGPU bytes_per_row alignment")
            for y in range(op.height):
                src = op.offset + y * op.bytes_per_row
                dst = (op.y + y) * side + op.x
                page[dst:dst + op.width] = slab[src:src + op.width]
    return pages


def _paint_blit(batches, side):
    pages = {}
    for batch in batches:
        if batch.page not in pages:
            pages[batch.page] = bytearray([173]) * (side * side)
        page = pages[batch.page]
        slab = batch.slab
        for op in batch.ops:
            for y in range(op.height):
                src = op.offset + y * op.width
                dst = (op.y + y) * side + op.x
                page[dst:dst + op.width] = slab[src:src + op.width]
    return pages


def pack_glyphs(uploads, source, side):
    """One leased batch. Partition horizontal and vertical 8x16 runs independently."""
    ordered = _ordered(uploads, source, side)
    if not ordered:
        return [], bytearray()
    all_grid = all(u.width == 8 and u.height == 16 and u.x % 8 == 0 and u.y % 16 == 0 for u in ordered)
    if not all_grid:
        bands, data = _horizontal(ordered, source, side)
        _fold(bands)
        return bands, data
    # Check duplicate destinations (overlaps) on the 8x16 grid before partitioning.
    seen = set()
    for u in ordered:
        key = (u.page, u.x, u.y)
        if key in seen:
            raise ValueError("overlapping glyphs")
        seen.add(key)
    # Partition horizontal runs (len >= 2) vs isolated cells eligible for vertical runs.
    horiz, isolated = [], []
    i = 0
    n = len(ordered)
    while i < n:
        j = i + 1
        right = ordered[i].x + 8
        while j < n and ordered[j].page == ordered[i].page and ordered[j].y == ordered[i].y and ordered[j].x == right:
            right += 8
            j += 1
        if j - i > 1:
            horiz.extend(ordered[i:j])
        else:
            isolated.append(ordered[i])
        i = j
    bands, data = [], bytearray()
    if horiz:
        h_bands, h_data = _horizontal(horiz, source, side)
        _fold(h_bands)
        bands.extend(h_bands)
        data.extend(h_data)
    if isolated:
        isolated.sort(key=attrgetter("page", "x", "y"))
        start = 0
        while start < len(isolated):
            first = isolated[start]
            end = start
            base_off = len(data)
            while end < len(isolated):
                u = isolated[end]
                if u.page != first.page or u.x != first.x or u.y != first.y + 16 * (end - start):
                    break
                data.extend(source[u.offset:u.offset + 128])
                end += 1
            bands.append(Rect(first.page, first.x, first.y, 8, 16 * (end - start), base_off))
            start = end
    return bands, data


def _fold(bands):
    """Fold the next completed band into the previous descriptor in place."""
    count = 0
    for new in bands:
        if count:
            prev = bands[count - 1]
            if (prev.page == new.page and prev.x == new.x and prev.width == new.width
                    and prev.y + prev.height == new.y
                    and prev.offset + prev.width * prev.height == new.offset
                    and prev.height + new.height <= 65535):
                bands[count - 1] = prev._replace(height=prev.height + new.height)
                continue
        bands[count] = new
        count += 1
    del bands[count:]


def _paint(rects, data, side):
    pages = {}
    for r in rects:
        if r.page not in pages:
            pages[r.page] = bytearray([173]) * (side * side)
        page = pages[r.page]
        for y in range(r.height):
            src = r.offset + y * r.width
            dst = (r.y + y) * side + r.x
            page[dst:dst + r.width] = data[src:src + r.width]
    return pages


def _check_uploads(rects, raw, side):
    rects = tuple(rects)
    bands, data = _bands(rects, raw, side)
    expected = _paint(bands, data, side)
    calls = len(bands)
    _fold(bands)
    _check(_paint(bands, data, side) == expected, "atlas bytes changed")
    _check(sum(r.width * r.height for r in bands) == len(data), "upload size changed")
    # Also check submitted subrectangles against the original unpadded inputs.
    for u in rects:
        for y in range(u.height):
            dst = (u.y + y) * side + u.x
            src = u.offset + y * u.width
            _check(expected[u.page][dst:dst + u.width] == raw[src:src + u.width], "glyph bytes changed")
    return calls, len(bands), len(data)


def _check_staged_uploads(rects, raw, side):
    rects = tuple(rects)
    bands, data = _bands(rects, raw, side)
    expected = _paint(bands, data, side)
    calls = len(bands)
    batches = stage_blit(rects, raw, side)
    _check(_paint_blit(batches, side) == expected, "staged blit atlas bytes changed")
    _check(sum(len(b.slab) for b in batches) == len(data), "staged blit upload size changed")
    for u in rects:
        for y in range(u.height):
            dst = (u.y + y) * side + u.x
            src = u.offset + y * u.width
            _check(expected[u.page][dst:dst + u.width] == raw[src:src + u.width], "glyph bytes changed")
    return calls, len(batches), sum(len(b.slab) for b in batches)


def _glyphs(rng, count, fragmented=False):
    # Packed 4-bit 16x16 glyphs occupy 8x16 R8 cells. A 512x256 zone has
    # 16 shelves. With gaps, reserve an intervening occupied cell.
    rects, raw = [], bytearray()
    for i in range(count):
        slot = i * (2 if fragmented else 1)
        page, cell = divmod(slot, 1024)
        y, x = divmod(cell, 64)
        rects.append(Rect(page, x * 8, y * 16, 8, 16, len(raw)))
        raw.extend(rng.randbytes(128))
    rng.shuffle(rects)
    # Keep fold verification active alongside UiAtlasBatchV2 coalesced linear-shelf copy_buffer_to_texture.
    _check_uploads(rects, raw, 512)
    return _check_staged_uploads(rects, raw, 512)


# A D41 64x64 dev Merkle index in Morton order, heap numbering with root 0.
# SHA-256 is a deterministic 32-byte stand-in for BLAKE3. Both paths read
# the same canonical cell payloads. Count leaf and internal digests alike.
_LEAVES = 4096
_BASE = (_LEAVES - 1) // 3
_NODES = _BASE + _LEAVES


def _digest(nodes, index, cells):
    if index >= _BASE:
        payload = b'L' + cells[index - _BASE]
    else:
        payload = b'I' + b''.join(nodes[index * 4 + 1:index * 4 + 5])
    return sha256(index.to_bytes(2, 'little') + payload).digest()


def _rebuild(cells):
    nodes = [b''] * _NODES
    for index in reversed(range(_NODES)):
        nodes[index] = _digest(nodes, index, cells)
    return nodes


def _chunks(values):
    return tuple(tuple(values[i:i+64]) for i in range(0, len(values), 64))


def _patch(chunks, changes):
    """One private copy per touched chunk. Leave the prior generation readable."""
    result = list(chunks)
    for i, value in changes:
        page = i // 64
        if result[page] is chunks[page]:
            result[page] = list(chunks[page])
        result[page][i % 64] = value
    return tuple(map(tuple, result))


class CellTree(NamedTuple):
    """Pinned dev snapshot of complete canonical cell bytes and seven hash levels."""
    cells: tuple
    levels: tuple

    @classmethod
    def build(cls, cells):
        values = tuple(cells)
        if len(values) != _LEAVES or any(type(value) is not bytes for value in values):
            raise ValueError("invalid canonical shard")
        cells = _chunks(values)
        del values
        return cls._from_chunks(cells)

    @classmethod
    def _from_chunks(cls, cells):
        # Fill chunks directly. Keep only the current level's temporary
        # references while constructing parents in fixed child order.
        base, levels = _BASE, []
        level = [sha256(i.to_bytes(2, "little") + b"L" + value).digest()
                 for i, value in enumerate((v for chunk in cells for v in chunk), base)]
        while base:
            levels.append(_chunks(level))
            base = (base - 1) // 4
            level = [sha256(i.to_bytes(2, "little") + b"I" + b"".join(level[j:j+4])).digest()
                     for i, j in enumerate(range(0, len(level), 4), base)]
        levels.append(_chunks(level))
        return cls(cells, tuple(levels))

    def edit(self, changes):
        """Apply an ordered, complete final-value list to this exact base."""
        dirty = []
        last = -1
        for i, value in changes:
            if type(i) is not int or not last < i < _LEAVES or type(value) is not bytes:
                raise ValueError("expected sorted, unique canonical cells")
            last = i
            if self.cells[i // 64][i % 64] != value:
                dirty.append((i, value))
        if not dirty:
            return self, 0
        if len(dirty) == _LEAVES:
            return CellTree.build(v for _, v in dirty), _NODES

        cells = _patch(self.cells, dirty)
        if len(dirty) >= 3 * _LEAVES // 4:
            # Host trial crossover for dense edits. Keep the all-dirty
            # branch above to avoid copying a fully replaced directory.
            return CellTree._from_chunks(cells), _NODES
        hashes = [(i, sha256((_BASE+i).to_bytes(2, "little") + b"L" + value).digest())
                  for i, value in dirty]
        levels = [_patch(self.levels[0], hashes)]
        count = len(hashes)
        base = _BASE
        for level in self.levels[1:]:
            base = (base - 1) // 4
            children, parents = levels[-1], []
            previous = -1
            for i, _ in hashes:
                parent = i // 4
                if parent == previous:
                    continue
                previous = parent
                # Each group of four children fits a single 64-node chunk.
                chunk, offset = divmod(parent * 4, 64)
                data = b"".join(children[chunk][offset:offset+4])
                digest = sha256((base+parent).to_bytes(2, "little") + b"I" + data).digest()
                parents.append((parent, digest))
            hashes = parents
            levels.append(_patch(level, hashes))
            count += len(hashes)
        return CellTree(cells, tuple(levels)), count


def _check_tree(initial, old_cells, touched):
    """Compare one atomic batch with cheaper of eager paths or full cook."""
    touched = tuple(touched)
    if any(type(i) is not int or not 0 <= i < _LEAVES or (j and touched[j - 1] >= i)
           for j, i in enumerate(touched)):
        raise ValueError("expected sorted, unique cells")
    cells = list(old_cells)
    if len(cells) != _LEAVES or any(type(value) is not bytes for value in cells):
        raise ValueError("invalid canonical shard")
    for i in touched:
        cells[i] += b'!'
    oracle = _rebuild(cells)
    eager = initial.copy()
    direct = 0
    for i in touched:
        node = _BASE + i
        while True:
            eager[node] = _digest(eager, node, cells)
            direct += 1
            if not node:
                break
            node = (node - 1) // 4
    _check(eager == oracle, "eager tree diverged")
    control = min(direct, _NODES)
    if len(touched) == _LEAVES:
        return control, _NODES  # All dirty, go directly to full cook.
    # Sorted unique changed cells are an existing transaction input. Adjacent
    # Morton siblings share a parent. Compact each layer in the same list.
    work = [_BASE + index for index in touched]
    candidate = initial.copy()
    count, end = 0, len(work)
    while end:
        write = 0
        for read in range(end):
            node = work[read]
            candidate[node] = _digest(candidate, node, cells)
            count += 1
            if node:
                parent = (node - 1) // 4
                if write == 0 or work[write - 1] != parent:
                    work[write] = parent
                    write += 1
        end = write
    _check(candidate == oracle and count <= control, "incremental tree diverged or exceeded control")
    return control, count


# 16-ary 2-level Merkle tree over 256 4x4 leaf blocks -> 16 super-tiles -> 1 root
# (273 digests total) with domain separation (zone, shard_x, shard_z, x, z, depth, idx).
_BLOCKS16 = _LEAVES // 16  # 256 leaf blocks of 16 cells (4x4 Morton tile)
_SUPER16 = _BLOCKS16 // 16  # 16 super-tiles of 16 blocks (16x16 Morton tile)
_NODES16 = _BLOCKS16 + _SUPER16 + 1  # 273 total hashes


def _morton_xz(code):
    x = z = 0
    for bit in range(6):
        x |= ((code >> (2 * bit)) & 1) << bit
        z |= ((code >> (2 * bit + 1)) & 1) << bit
    return x, z


def _domain_hdr(zone, depth, idx, shard_x=0, shard_z=0):
    shift = 4 if depth == 2 else (8 if depth == 1 else 12)
    x, z = _morton_xz(idx << shift) if depth else (0, 0)
    return (zone.to_bytes(4, "little")
            + shard_x.to_bytes(4, "little", signed=True)
            + shard_z.to_bytes(4, "little", signed=True)
            + x.to_bytes(2, "little")
            + z.to_bytes(2, "little") + bytes((depth,)) + idx.to_bytes(2, "little"))


def _digest16_block(cells, block_idx, zone=0, shard_x=0, shard_z=0):
    h = sha256(b"B" + _domain_hdr(zone, 2, block_idx, shard_x, shard_z))
    base = block_idx * 16
    for i in range(base, base + 16):
        v = cells[i]
        h.update(len(v).to_bytes(4, "little"))
        h.update(v)
    return h.digest()


def _digest16_super(blocks, super_idx, zone=0, shard_x=0, shard_z=0):
    base = super_idx * 16
    return sha256(b"S" + _domain_hdr(zone, 1, super_idx, shard_x, shard_z) + b"".join(blocks[base:base + 16])).digest()


def _digest16_root(supers, zone=0, shard_x=0, shard_z=0):
    return sha256(b"R" + _domain_hdr(zone, 0, 0, shard_x, shard_z) + b"".join(supers)).digest()


def _rebuild16(cells, zone=0, shard_x=0, shard_z=0):
    blocks = [_digest16_block(cells, b, zone, shard_x, shard_z) for b in range(_BLOCKS16)]
    supers = [_digest16_super(blocks, s, zone, shard_x, shard_z) for s in range(_SUPER16)]
    root = _digest16_root(supers, zone, shard_x, shard_z)
    return blocks, supers, root


def _chunks16(values):
    return tuple(tuple(values[i:i + 16]) for i in range(0, len(values), 16))


def _patch16(chunks, changes):
    result = list(chunks)
    for i, value in changes:
        page = i // 16
        if result[page] is chunks[page]:
            result[page] = list(chunks[page])
        result[page][i % 16] = value
    return tuple(map(tuple, result))


class CellTree16(NamedTuple):
    """Pinned 16-ary dev snapshot: 256 4x4 leaf blocks -> 16 super-tiles -> 1 root."""
    cells: tuple
    levels: tuple
    zone: int = 0
    shard_x: int = 0
    shard_z: int = 0

    @classmethod
    def build(cls, cells, zone=0, shard_x=0, shard_z=0):
        values = tuple(cells)
        if len(values) != _LEAVES or any(type(value) is not bytes for value in values):
            raise ValueError("invalid canonical shard")
        blocks, supers, root = _rebuild16(values, zone, shard_x, shard_z)
        return cls(_chunks16(values), (_chunks16(blocks), _chunks16(supers), ((root,),)), zone, shard_x, shard_z)

    def edit(self, changes):
        dirty = []
        last = -1
        for i, value in changes:
            if type(i) is not int or not last < i < _LEAVES or type(value) is not bytes:
                raise ValueError("expected sorted, unique canonical cells")
            last = i
            if self.cells[i // 16][i % 16] != value:
                dirty.append((i, value))
        if not dirty:
            return self, 0
        if len(dirty) == _LEAVES:
            return CellTree16.build((v for _, v in dirty), self.zone, self.shard_x, self.shard_z), _NODES16
        cells = _patch16(self.cells, dirty)
        dirty_blocks = []
        prev_b = -1
        for i, _ in dirty:
            b = i // 16
            if b != prev_b:
                dirty_blocks.append(b)
                prev_b = b
        block_updates = []
        for b in dirty_blocks:
            h = sha256(b"B" + _domain_hdr(self.zone, 2, b, self.shard_x, self.shard_z))
            for v in cells[b]:
                h.update(len(v).to_bytes(4, "little"))
                h.update(v)
            block_updates.append((b, h.digest()))
        blocks_lvl = _patch16(self.levels[0], block_updates)
        dirty_supers = []
        prev_s = -1
        for b in dirty_blocks:
            s = b // 16
            if s != prev_s:
                dirty_supers.append(s)
                prev_s = s
        super_updates = [
            (s, sha256(b"S" + _domain_hdr(self.zone, 1, s, self.shard_x, self.shard_z) + b"".join(blocks_lvl[s])).digest())
            for s in dirty_supers
        ]
        supers_lvl = _patch16(self.levels[1], super_updates)
        root = sha256(b"R" + _domain_hdr(self.zone, 0, 0, self.shard_x, self.shard_z) + b"".join(supers_lvl[0])).digest()
        count = len(block_updates) + len(super_updates) + 1
        return CellTree16(cells, (blocks_lvl, supers_lvl, ((root,),)), self.zone, self.shard_x, self.shard_z), count


def _check_tree16(initial4, initial16, old_cells, touched, zone=0):
    """Compare 4-ary eager/full baseline with domain-separated 16-ary 2-level Merkle."""
    control, _ = _check_tree(initial4, old_cells, touched)
    touched = tuple(touched)
    cells = list(old_cells)
    for i in touched:
        cells[i] += b'!'
    oracle_b, oracle_s, oracle_r = _rebuild16(cells, zone)
    if not touched:
        _check(initial16 == (oracle_b, oracle_s, oracle_r), "empty 16-ary edit diverged")
        return control, 0
    if len(touched) == _LEAVES:
        return control, _NODES16
    cand_b, cand_s = initial16[0].copy(), initial16[1].copy()
    dirty_blocks = []
    prev_b = -1
    for i in touched:
        b = i // 16
        if b != prev_b:
            dirty_blocks.append(b)
            prev_b = b
    for b in dirty_blocks:
        cand_b[b] = _digest16_block(cells, b, zone)
    dirty_supers = []
    prev_s = -1
    for b in dirty_blocks:
        s = b // 16
        if s != prev_s:
            dirty_supers.append(s)
            prev_s = s
    for s in dirty_supers:
        cand_s[s] = _digest16_super(cand_b, s, zone)
    cand_r = _digest16_root(cand_s, zone)
    count = len(dirty_blocks) + len(dirty_supers) + 1
    _check((cand_b, cand_s, cand_r) == (oracle_b, oracle_s, oracle_r), "16-ary Merkle diverged")
    _check(count <= control, "16-ary Merkle exceeded control")
    return control, count


def _metered(operation):
    """Run one hashing operation. Return its result, SHA-256 calls and compressions.

    A call over n input bytes runs (n + 8) // 64 + 1 compressions, so wide nodes
    cannot hide their input behind a low call count.
    """
    global sha256
    original, totals = sha256, [0, 0]

    class Hash:
        def __init__(self, data=b""):
            self.inner, self.size = original(data), len(data)

        def update(self, data):
            self.inner.update(data)
            self.size += len(data)

        def digest(self):
            totals[0] += 1
            totals[1] += (self.size + 8) // 64 + 1
            return self.inner.digest()

    sha256 = Hash
    try:
        result = operation()
    finally:
        sha256 = original
    return result, *totals


# Retired control, no ledger row: a 1-level tree of 64 8x8 leaf blocks and one root
# (65 digests) with domain separation (zone, x, z, depth, idx) but no shard coordinates.
# It needs few calls, yet a single-cell edit hashes 5,405 B in 86 compressions,
# against 19 for the incremental 4-ary tree.
_BLOCKS64 = _LEAVES // 64  # 64 leaf blocks of 64 cells (8x8 Morton tile)
_NODES64 = _BLOCKS64 + 1  # 65 total hashes


def _domain_hdr64(zone, depth, idx):
    shift = 6 if depth == 1 else 12
    x, z = _morton_xz(idx << shift) if depth else (0, 0)
    return (zone.to_bytes(4, "little") + x.to_bytes(2, "little")
            + z.to_bytes(2, "little") + bytes((depth,)) + idx.to_bytes(2, "little"))


def _digest64_block(cells, block_idx, zone=0):
    h = sha256(b"B64" + _domain_hdr64(zone, 1, block_idx))
    base = block_idx * 64
    for i in range(base, base + 64):
        v = cells[i]
        h.update(len(v).to_bytes(4, "little"))
        h.update(v)
    return h.digest()


def _digest64_root(blocks, zone=0):
    return sha256(b"R64" + _domain_hdr64(zone, 0, 0) + b"".join(blocks)).digest()


def _rebuild64(cells, zone=0):
    blocks = [_digest64_block(cells, b, zone) for b in range(_BLOCKS64)]
    root = _digest64_root(blocks, zone)
    return blocks, root


class CellTree64(NamedTuple):
    """Retired 1-level 64-block control: 64 8x8 leaf blocks -> 1 root."""
    cells: tuple
    blocks: tuple
    root: bytes
    zone: int = 0

    @classmethod
    def build(cls, cells, zone=0):
        values = tuple(cells)
        if len(values) != _LEAVES or any(type(value) is not bytes for value in values):
            raise ValueError("invalid canonical shard")
        blocks, root = _rebuild64(values, zone)
        return cls(_chunks(values), tuple(blocks), root, zone)

    def edit(self, changes):
        dirty = []
        last = -1
        for i, value in changes:
            if type(i) is not int or not last < i < _LEAVES or type(value) is not bytes:
                raise ValueError("expected sorted, unique canonical cells")
            last = i
            if self.cells[i // 64][i % 64] != value:
                dirty.append((i, value))
        if not dirty:
            return self, 0
        if len(dirty) == _LEAVES:
            return CellTree64.build((v for _, v in dirty), self.zone), _NODES64
        cells = _patch(self.cells, dirty)
        dirty_blocks = []
        prev_b = -1
        for i, _ in dirty:
            b = i // 64
            if b != prev_b:
                dirty_blocks.append(b)
                prev_b = b
        blocks = list(self.blocks)
        for b in dirty_blocks:
            h = sha256(b"B64" + _domain_hdr64(self.zone, 1, b))
            for v in cells[b]:
                h.update(len(v).to_bytes(4, "little"))
                h.update(v)
            blocks[b] = h.digest()
        root = _digest64_root(blocks, self.zone)
        return CellTree64(cells, tuple(blocks), root, self.zone), len(dirty_blocks) + 1


def _check_tree64(initial4, initial64, old_cells, touched, zone=0):
    """Compare 4-ary eager/full baseline with domain-separated 1-level 64-block Merkle."""
    control, _ = _check_tree(initial4, old_cells, touched)
    touched = tuple(touched)
    cells = list(old_cells)
    for i in touched:
        cells[i] += b'!'
    oracle_b, oracle_r = _rebuild64(cells, zone)
    if not touched:
        _check(initial64 == (oracle_b, oracle_r), "empty 64-block edit diverged")
        return control, 0
    if len(touched) == _LEAVES:
        return control, _NODES64
    cand_b = initial64[0].copy()
    dirty_blocks = []
    prev_b = -1
    for i in touched:
        b = i // 64
        if b != prev_b:
            dirty_blocks.append(b)
            prev_b = b
    for b in dirty_blocks:
        cand_b[b] = _digest64_block(cells, b, zone)
    cand_r = _digest64_root(cand_b, zone)
    count = len(dirty_blocks) + 1
    _check((cand_b, cand_r) == (oracle_b, oracle_r), "64-block Merkle diverged")
    _check(count <= control, "64-block Merkle exceeded control")
    return control, count


def _srgb8_to_lin(v):
    c = v / 255.0
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


_SRGB_LUT = tuple(_srgb8_to_lin(i) for i in range(256))


def _luma(rgb):
    r, g, b = (_SRGB_LUT[v] for v in rgb)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def _red_transition(prev, curr):
    """WCAG 2.2 red flash rule, as M6 sapphire_testkit::flashes and OpsStudioCore O18.

    Either linear state has R / (R + G + B) >= 0.80 and the two states are more than
    0.2 apart in CIE 1976 u'v'. A state darker than 0.005 has no usable chromaticity
    and reads as D65 white. Return 1 into red, -1 out of red, else 0.
    """
    def uv(rgb):
        r, g, b = rgb
        y = 0.2126 * r + 0.7152 * g + 0.0722 * b
        if y < 0.005:
            return 0.19783, 0.46832
        x = 0.4124 * r + 0.3576 * g + 0.1805 * b
        z = 0.0193 * r + 0.1192 * g + 0.9505 * b
        d = x + 15.0 * y + 3.0 * z
        return 4.0 * x / d, 9.0 * y / d

    was, now = (c[0] > 0.0 and 5.0 * c[0] >= 4.0 * (c[0] + c[1] + c[2]) for c in (prev, curr))
    if not (was or now):
        return 0
    (pu, pv), (cu, cv) = uv(prev), uv(curr)
    if (pu - cu) ** 2 + (pv - cv) ** 2 <= 0.04:
        return 0
    if was != now:
        return 1 if now else -1
    return 1 if curr[0] >= prev[0] else -1


def _stripe_line(line):
    """BT.1702-3 Annex 1 guideline 2 on one line of linear luminance.

    Follow the last extreme with the flash rule: a step of at least 0.10 whose darker
    side is below 0.80. A gap longer than a tenth of the line ends the run. Return the
    indices of every run with more than ten steps, that is more than five pairs.
    """
    marked = set()
    lo = hi = line[0]
    direction = steps = first = last = 0
    for x in range(1, len(line)):
        value = line[x]
        lo, hi = min(lo, value), max(hi, value)
        if value - lo >= 0.10 and lo < 0.80 and direction != 1:
            step = 1
        elif hi - value >= 0.10 and value < 0.80 and direction != -1:
            step = -1
        else:
            step = 0
            if (direction == 1 and value == hi) or (direction == -1 and value == lo):
                lo = hi = value
        if step:
            first = x if not steps else first
            direction, steps, last = step, steps + 1, x
            lo = hi = value
        elif steps and x - last > len(line) // 10:
            if steps > 10:
                marked.update(range(first, last + 1))
            direction = steps = 0
            lo = hi = value
    if steps > 10:
        marked.update(range(first, last + 1))
    return marked


def _stripes(frame):
    """One flag a pixel: rows or columns."""
    h, w = len(frame), len(frame[0])
    luma = [[_luma(rgb) for rgb in row] for row in frame]
    out = [[0] * w for _ in range(h)]
    for y in range(h):
        for x in _stripe_line(luma[y]):
            out[y][x] = 1
    for x in range(w):
        for y in _stripe_line([row[x] for row in luma]):
            out[y][x] = 1
    return out


def st8_6ch_speedline_red_check(w=64, h=64, win=16):
    """ITU-R BT.1702-3 / WCAG 2.2 6-ch Count-SAT check of one frame pair.

    A pair cannot see a flash that ramps over several frames. OpsStudioCore O18 follows
    each pixel from its last extreme and counts changes over a second; M6
    sapphire_testkit::flashes runs beside it. Verifies per-pixel-first linear-light classification across:
      1. 1-2 px phase-inverting anime speedlines covering ~40% of a 16x16 window:
         downsample-first AND split-only rising/falling BOTH miss it (<25%),
         while combined union_luma = rising | falling catches it (0% FN).
      2. Saturated-red flash with low luminance delta: luma-only misses it,
         while rising_red | falling_red catches it.
      3. SDR bright-region gate (min(L_prev, L_curr) >= 0.80 of reference white):
         not a flash under the relative rule. HDR cd/m^2 input needs the O18 rule, which
         also flags a darker state of 160 cd/m^2 or more above 1/17 Michelson contrast.
      4. Static stripes: six light-dark pairs are a pattern hazard candidate, five are not.
    """
    def eval_pair(prev_rgb, curr_rgb):
        # 6 channels: rising_luma, falling_luma, union_luma, rising_red, falling_red, spatial_grating
        stripes = _stripes(curr_rgb)
        ch = [[[0] * w for _ in range(h)] for _ in range(6)]
        for y in range(h):
            for x in range(w):
                pr, pg, pb = prev_rgb[y][x]
                cr, cg, cb = curr_rgb[y][x]
                before = _SRGB_LUT[pr], _SRGB_LUT[pg], _SRGB_LUT[pb]
                after = _SRGB_LUT[cr], _SRGB_LUT[cg], _SRGB_LUT[cb]
                p_lum = 0.2126 * before[0] + 0.7152 * before[1] + 0.0722 * before[2]
                c_lum = 0.2126 * after[0] + 0.7152 * after[1] + 0.0722 * after[2]
                dark_ok = min(p_lum, c_lum) < 0.80
                dl = c_lum - p_lum
                rise_l = int(dark_ok and dl >= 0.10)
                fall_l = int(dark_ok and dl <= -0.10)
                ch[0][y][x] = rise_l
                ch[1][y][x] = fall_l
                ch[2][y][x] = rise_l | fall_l
                red = _red_transition(before, after)
                ch[3][y][x] = int(red > 0)
                ch[4][y][x] = int(red < 0)
                ch[5][y][x] = stripes[y][x]
        # Build 6-channel 2D Count-SAT and query O(1) max window counts.
        max_counts = [0] * 6
        for c in range(6):
            sat = [[0] * (w + 1) for _ in range(h + 1)]
            grid = ch[c]
            for y in range(1, h + 1):
                acc = 0
                row = grid[y - 1]
                s_row = sat[y]
                s_prev = sat[y - 1]
                for x in range(1, w + 1):
                    acc += row[x - 1]
                    s_row[x] = s_prev[x] + acc
            best = 0
            for y0 in range(h - win + 1):
                y1 = y0 + win
                sy1, sy0 = sat[y1], sat[y0]
                for x0 in range(w - win + 1):
                    val = sy1[x0 + win] - sy0[x0 + win] - sy1[x0] + sy0[x0]
                    if val > best:
                        best = val
            max_counts[c] = best
        return max_counts

    threshold = (win * win) // 4  # a hazard needs more than 25% = 64 px of a 16x16 window
    # Fixture 1: 1 px phase-inverting anime speedlines covering 37.5% of [16..32)x[16..32) (96 px).
    # 6 columns x 16 rows = 96 px: 48 rising (< 64), 48 falling (< 64), union = 96 > 64!
    # Rows 44..60 also hold six static light-dark pairs. They do not change, so only the grating channel sees them.
    gray = (128, 128, 128)
    prev1 = [[gray] * w for _ in range(h)]
    curr1 = [[gray] * w for _ in range(h)]
    for y in range(16, 32):
        for x in range(16, 22):  # 6 columns x 16 rows = 96 px (37.5%): 48 rising, 48 falling!
            if (x & 1) == 0:
                prev1[y][x] = (250, 250, 250)
                curr1[y][x] = (5, 5, 5)
            else:
                prev1[y][x] = (5, 5, 5)
                curr1[y][x] = (250, 250, 250)
    for y in range(44, 60):
        for x in range(8, 32):
            prev1[y][x] = curr1[y][x] = (235, 235, 235) if x % 4 < 2 else (20, 20, 20)
    c1 = eval_pair(prev1, curr1)
    _check(c1[0] <= threshold and c1[1] <= threshold, "split rising/falling must individually miss 37.5% speedlines")
    _check(c1[2] > threshold, "union_luma Count-SAT must catch phase-inverting speedlines with 0% FN")

    # Fixture 2: Saturated-red flash with low luma delta (du'v' > 0.2).
    # (180, 0, 0) linear R=0.456, L=0.097 vs (20, 90, 90) L=0.082 (|dL|<0.02, R/(R+G+B)=1.0, du'v'=0.32).
    prev2 = [[(20, 90, 90)] * w for _ in range(h)]
    curr2 = [[(20, 90, 90)] * w for _ in range(h)]
    for y in range(16, 32):
        for x in range(16, 32):
            curr2[y][x] = (180, 0, 0)
    c2 = eval_pair(prev2, curr2)
    _check(c2[2] <= threshold, "low-luma saturated red fixture should bypass luma-only check")
    _check(c2[3] > threshold, "saturated-red channel must catch low-luma red flash")
    # Dark red from black passed the retired 20/255 red-difference rule. The chromaticity rule flags it.
    linear = lambda *rgb: tuple(_SRGB_LUT[v] for v in rgb)
    black, dim, white = linear(0, 0, 0), linear(75, 0, 0), linear(255, 255, 255)
    _check(dim[0] < 20.0 / 255.0 and (_red_transition(black, dim), _red_transition(dim, black)) == (1, -1),
           "black to dark red is a red transition")
    # A brightness step inside one red hue has no chromaticity change, whatever its red difference.
    _check(_red_transition(linear(150, 0, 0), linear(250, 0, 0)) == 0, "same red is not a red transition")
    _check(_red_transition(white, linear(255, 200, 200)) == 0, "pink is not saturated red")

    # Fixture 3: SDR bright region (linear >= 0.80 of reference white) is suppressed by the dark gate.
    # sRGB 235 -> lin 0.831, sRGB 255 -> lin 1.000 (delta = 0.169 >= 0.10, but min = 0.831 >= 0.80).
    prev3 = [[(235, 235, 235)] * w for _ in range(h)]
    curr3 = [[(255, 255, 255)] * w for _ in range(h)]
    c3 = eval_pair(prev3, curr3)
    _check(c3[2] == 0, "SDR dark gate must suppress bright-region transitions")

    # Fixture 4: more than five light-dark pairs of a flash-sized step, in rows and in columns.
    def bars(pairs, low, high, columns=False):
        line = [high if x < 4 * pairs and x % 4 < 2 else low for x in range(64)]
        return [[(line[x if columns else y],) * 3 for x in range(64)] for y in range(64)]
    for columns in (False, True):
        counts = [sum(map(sum, _stripes(bars(n, 20, 235, columns)))) for n in (5, 6)]
        _check(counts[0] == 0 and counts[1] > 0, "five pairs pass and six are stripes")
        _check(not any(map(any, _stripes(bars(12, 128, 146, columns)))), "steps below 0.10 are not stripes")

    return {
        "threshold": threshold,
        "speedlines": {"rising": c1[0], "falling": c1[1], "union": c1[2], "grating": c1[5]},
        "saturated_red": {"union_luma": c2[2], "rising_red": c2[3]},
        "bright_suppressed": {"union_luma": c3[2]},
        "brute_ops": 6 * (h - win + 1) * (w - win + 1) * win * win,
        "sat_ops": 6 * (w * h + w * h + (h - win + 1) * (w - win + 1) * 4),
    }


def _st8_6ch_sat_flash_row():
    """D39/D41 ST8: 6-channel ITU-R BT.1702-3 Count-SAT flash linter vs 6-ch brute-force sliding window."""
    report = st8_6ch_speedline_red_check()
    brute_ops = report["brute_ops"]
    sat_ops = report["sat_ops"]
    return dict(name="ST8 6-ch BT.1702-3 SAT flash linter", unit="pixel/SAT ops",
                baseline=brute_ops, optimized=sat_ops,
                fixture="Brute-force 6-ch 16×16 sliding window vs ST8 per-pixel linear-light 6-ch Count-SAT "
                        "(64×64 frame; 0% FN on 1-2 px phase-inverting speedlines via union_luma, u′v′ saturated red, SDR 80% dark gate, stripes of more than five pairs).")


def _st8_per_pixel_sat_flash_linter():
    """D39/D41 ST8: Per-pixel-first binary flash mask + 2D SAT vs brute-force sliding window (0% FN on speedlines)."""
    w = h = 64
    win = 16  # 16x16 local window (256 px); ITU-R BT.1702 / Harding hazard above 25% (64 px)
    thresh_luma = 26  # ~0.10 delta in 8-bit luma [0..255]
    # Construct frame pair with 1 px alternating black/white strobing anime speedlines in [16..48) x [16..48).
    prev = [[0] * w for _ in range(h)]
    curr = [[0] * w for _ in range(h)]
    for y in range(16, 48):
        for x in range(16, 48):
            stripe = (x & 1)
            prev[y][x] = 250 if stripe else 5
            curr[y][x] = 5 if stripe else 250

    # 1. Prove naive 2x2 downsample-first averages adjacent +245 / -245 speedlines to 0 -> 100% false negative!
    ds_max_delta = 0
    for y in range(0, h, 2):
        for x in range(0, w, 2):
            p_avg = (prev[y][x] + prev[y][x + 1] + prev[y + 1][x] + prev[y + 1][x + 1]) // 4
            c_avg = (curr[y][x] + curr[y][x + 1] + curr[y + 1][x] + curr[y + 1][x + 1]) // 4
            ds_max_delta = max(ds_max_delta, abs(c_avg - p_avg))
    _check(ds_max_delta == 0, "expected downsample-first to miss 1px strobing speedlines")

    # 2. Exact per-pixel-first binary flash mask (0% false negatives on 1px anime speedlines!).
    mask = [[1 if abs(curr[y][x] - prev[y][x]) >= thresh_luma else 0 for x in range(w)] for y in range(h)]
    n_win_y = h - win + 1  # 49
    n_win_x = w - win + 1  # 49

    # Baseline: brute-force 16x16 sliding window summation over per-pixel binary mask.
    brute_ops = 0
    oracle_hazards = 0
    oracle_sums = []
    for y0 in range(n_win_y):
        row_sums = []
        for x0 in range(n_win_x):
            s = 0
            for y in range(y0, y0 + win):
                row = mask[y]
                for x in range(x0, x0 + win):
                    s += row[x]
            brute_ops += win * win
            row_sums.append(s)
            if s > (win * win) // 4:
                oracle_hazards += 1
        oracle_sums.append(row_sums)
    _check(oracle_hazards > 0, "speedline flash hazard must be detected")

    # Candidate: ST8 per-pixel threshold (w*h) + 2D Summed-Area Table build (w*h) + O(1) 4-corner window queries.
    sat = [[0] * (w + 1) for _ in range(h + 1)]
    for y in range(1, h + 1):
        acc = 0
        m_row = mask[y - 1]
        s_row = sat[y]
        s_prev = sat[y - 1]
        for x in range(1, w + 1):
            acc += m_row[x - 1]
            s_row[x] = s_prev[x] + acc
    sat_ops = w * h + w * h  # per-pixel threshold + 2D SAT integration
    sat_hazards = 0
    for y0 in range(n_win_y):
        y1 = y0 + win
        s_y1 = sat[y1]
        s_y0 = sat[y0]
        for x0 in range(n_win_x):
            x1 = x0 + win
            s = s_y1[x1] - s_y0[x1] - s_y1[x0] + s_y0[x0]
            sat_ops += 4
            _check(s == oracle_sums[y0][x0], "ST8 SAT window sum mismatch")
            if s > (win * win) // 4:
                sat_hazards += 1
    _check(sat_hazards == oracle_hazards, "ST8 SAT hazard count mismatch")
    return dict(name="ST8 per-pixel SAT flash linter", unit="pixel/SAT ops",
                baseline=brute_ops, optimized=sat_ops,
                fixture="Brute-force 16×16 sliding window vs ST8 per-pixel-first threshold + 2D SAT "
                        "(64×64 frame with 1 px strobing anime speedlines; 0% FN vs 100% FN downsample-first).")


def run():
    rng = Random(0xA73AE4F)
    results = []
    # 1. Dense 1,000-glyph shelf: M6 16 horizontal bands vs 2 legal 256 B-aligned GPU copies (-87.50%).
    dense_rects, dense_raw = [], bytearray()
    for i in range(1000):
        page, cell = divmod(i, 1024)
        y, x = divmod(cell, 64)
        dense_rects.append(Rect(page, x * 8, y * 16, 8, 16, len(dense_raw)))
        dense_raw.extend(rng.randbytes(128))
    rng.shuffle(dense_rects)
    base_dense, _ = _bands(dense_rects, dense_raw, 512)
    dense_batches = stage_linear_shelf_aligned(dense_rects, dense_raw, 512, align=256)
    _check(_paint_aligned(dense_batches, 512) == _paint(dense_rects, dense_raw, 512), "dense aligned mismatch")
    dense_ops = sum(len(b.ops) for b in dense_batches)
    _check((len(base_dense), dense_ops) == (16, 2), "dense aligned copy count")
    results.append(dict(
        name="Glyph writes dense", unit="texture writes",
        fixture="M6 horizontal bands vs legal 256 B-aligned linear-shelf copy_buffer_to_texture, "
                "1000 packed glyphs, dense shelves, bytes_per_row=512 (2 GPU copies, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm).",
        baseline=len(base_dense), optimized=dense_ops))
    # 2. Generational bump-shelf: 512 freshly rasterized 8x16 glyphs packed into 1 legal 256 B-aligned GPU copy (-99.80%).
    payloads = [rng.randbytes(128) for _ in range(512)]
    bump_rects, bump_raw, bump_batches = pack_bump_shelf_aligned(payloads, width=8, height=16, side=512, align=256)
    _check(_paint_aligned(bump_batches, 512) == _paint(bump_rects, bump_raw, 512), "bump shelf mismatch")
    bump_ops = sum(len(b.ops) for b in bump_batches)
    _check(bump_ops == 1 and len(bump_batches[0].slab) == 65536, "bump shelf 512->1 legal copy")
    results.append(dict(
        name="Glyph writes bump-shelf", unit="texture writes",
        fixture="512 scattered 8×16 copies (2,097,152 B @ 256 B pitch) vs generational bump-shelf copy_buffer_to_texture "
                "(1 legal bytes_per_row=512 copy, 65,536 B staging, -96.88% staging, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm).",
        baseline=512, optimized=bump_ops))
    for _ in range(40):
        raw, rects = bytearray(), []
        for row in range(8):
            x = 0
            while x < 64:
                w, h = rng.randint(1, min(16, 64 - x)), rng.randint(1, 8)
                rects.append(Rect(row // 4, x, row % 4 * 8, w, h, len(raw)))
                raw.extend(rng.randbytes(w * h))
                x += w + rng.randrange(2)
        rng.shuffle(rects)
        _check_uploads(rects, raw, 64)
        _check_staged_uploads(rects, raw, 64)
    try:
        _bands([Rect(0, 0, 0, 8, 1, 1)], bytes(8), 16)
    except ValueError:
        pass
    else:
        raise AssertionError("truncated upload accepted")
    split = [Rect(0, 0, 0, 8, 1, 0), Rect(0, 0, 1, 8, 1, 9)]
    _fold(split)
    _check(len(split) == 2, "joined noncontiguous buffers")
    _check(_check_uploads([], b'', 16) == (0, 0, 0), "empty upload modified")
    _check(_check_staged_uploads([], b'', 16) == (0, 0, 0), "empty staged upload modified")
    for other in (Rect(1, 0, 1, 8, 1, 8), Rect(0, 1, 1, 8, 1, 8),
                  Rect(0, 0, 2, 8, 1, 8), Rect(0, 0, 1, 7, 1, 8)):
        pair = [Rect(0, 0, 0, 8, 1, 0), other]
        _fold(pair)
        _check(len(pair) == 2, "joined incompatible descriptors")
    cells = [rng.randbytes(48) for _ in range(_LEAVES)]
    initial4 = _rebuild(cells)
    initial16 = _rebuild16(cells, zone=7)
    initial64 = _rebuild64(cells, zone=7)
    # Verify domain separation across zones and signed shard coordinates for both 16-ary and 64-block trees.
    _check(initial16[2] != _rebuild16(cells, zone=8)[2], "zone domain separation failed")
    _check(initial64[1] != _rebuild64(cells, zone=8)[1], "64-block zone domain separation failed")
    t4, t16 = CellTree.build(cells), CellTree16.build(cells, zone=7)
    t64 = CellTree64.build(cells, zone=7)
    _check(t64.root == initial64[1], "CellTree64 root mismatch")
    for label, touched in (("aligned 8x8", range(64)), ("single", [12]),
                           ("scattered", sorted(rng.sample(range(_LEAVES), 64))),
                           ("all", range(_LEAVES))):
        _check_tree16(initial4, initial16, cells, touched, zone=7)
        _, opt = _check_tree64(initial4, initial64, cells, touched, zone=7)
        edits = [(i, cells[i] + b'!') for i in touched]
        _, t64_cnt = t64.edit(edits)
        _check(t64_cnt == opt, "CellTree64 edit count mismatch")
        (new4, calls4), hashed4, base = _metered(lambda: t4.edit(edits))
        (new16, calls16), hashed16, opt = _metered(lambda: t16.edit(edits))
        _check((calls4, calls16) == (hashed4, hashed16), "tree edit reported another call count")
        changed = dict(edits)
        final = [changed.get(i, v) for i, v in enumerate(cells)]
        _check(new4 == CellTree.build(final) and new16 == CellTree16.build(final, zone=7), "edited tree diverged")
        results.append(dict(name="Cell digests " + label, unit="SHA-256 compressions",
                            fixture=f"Incremental 4-ary tree ({calls4:,} calls) vs domain-separated 16-ary CellTree16, "
                                    f"raw-block variant, no leaf digests ({calls16:,} calls), 64x64 cells of 48 B, {len(touched)} changed cells. "
                                    "Sorted inputs, excludes indexing.",
                            baseline=base, optimized=opt))
    _check_tree64(initial4, initial64, cells, [], zone=7)
    for invalid in ([-1], [0, 0], [5, 2], [_LEAVES]):
        try:
            _check_tree(initial4, cells, invalid)
        except ValueError:
            pass
        else:
            raise AssertionError("invalid commit list accepted")
    for n in (2, 63, 255, 781, 4095):
        _check_tree64(initial4, initial64, cells, sorted(rng.sample(range(_LEAVES), n)), zone=7)
    results.append(_st8_6ch_sat_flash_row())
    return results


if __name__ == '__main__':
    print(run())
