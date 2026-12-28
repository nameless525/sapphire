"""A checked, two-view example of the proposed GI1 reserved-tail use.

Trusted owner input at the local quay only. A cold, remote, stale or unready
view has no replacement payload. Existing GI1 keeps its zero reserved bytes.
"""
from dataclasses import dataclass
import struct

from .cook import Q, RGB_PAIR, bake, f32, integer, span

if "." in __package__:
    from ..valley.visibility import LocalView, Quay, Stamp, Ready
else:
    from valley.visibility import LocalView, Quay, Stamp, Ready


TAG = 0x31594151
PREFIX = 112
ROW = struct.Struct("<I3f")
WHITE = (Q, Q, Q)
OFF = (0, 0, 0)
NIGHT = (OFF, OFF, OFF)
KEYS = (13, 18, 35, 48, 17, 47, 12, 22)  # deliberately shuffled low bits


def receivers(material_count, uses):
    """Complete binding census. None marks any ineligible use, including outdoors."""
    integer(material_count, 2**32, "material count")
    if type(uses) is not tuple or not 8 <= len(uses) <= 256:
        raise ValueError("receiver census")
    keys = [None] * 8
    for item in uses:
        if type(item) is not tuple or len(item) != 2:
            raise ValueError("receiver record")
        key, room = item
        integer(key, material_count, "raw index")
        if room is not None:
            integer(room, 8, "room")
            if keys[room] not in (None, key):
                raise ValueError("multiple materials in a room")
            keys[room] = key
    if None in keys or len({key & 7 for key in keys}) != 8:
        raise ValueError("missing or colliding receiver")
    if any(key in keys and room is None for key, room in uses):
        raise ValueError("outside alias")
    return tuple(keys)


def _apply(data, doors, sources):
    """Certified data only. Read four descriptors and at most 32 RGB triples."""
    rows = []
    for pair in range(4):
        address, first, length = span(data, doors, pair)
        for k in range(first, first + length):
            coeffs = RGB_PAIR.unpack_from(data, address)
            term = [f32(x * sources[k][i % 3]) for i, x in enumerate(coeffs)]
            both = term if k == first else [f32(a + b) for a, b in zip(both, term)]
            address += RGB_PAIR.size
        rows.extend((tuple(both[:3]), tuple(both[3:])))
    return tuple(rows)


def _encode(base, keys, rows):
    if type(base) is not bytes or len(base) != 256 or any(base[PREFIX:]):
        raise ValueError("occupied GI1 tail")
    result = bytearray(base)
    struct.pack_into("<II", result, PREFIX, TAG, 255)
    for key, rgb in zip(keys, rows):
        ROW.pack_into(result, 128 + ROW.size * (key & 7), key, *rgb)
    return bytes(result)


def lookup(ubo, material_count, raw):
    """Receiver lookup for an intact, pinned submission. None keeps ordinary GI1."""
    if type(ubo) is not bytes or len(ubo) != 256 or type(raw) is not int or not 0 <= raw < material_count:
        return None
    tag, bits, a, b = struct.unpack_from("<4I", ubo, PREFIX)
    slot = raw & 7
    if tag != TAG or a or b or not (bits & (1 << slot)):
        return None
    key, *rgb = ROW.unpack_from(ubo, 128 + ROW.size * slot)
    return tuple(rgb) if key == raw else None


@dataclass(frozen=True)
class Cut:
    stamp: Stamp
    ready: Ready
    device: int
    local: bool
    doors: int
    ambient: tuple = NIGHT
    base: bytes = bytes(256)

    def __post_init__(self):
        if (type(self.ambient) is not tuple or len(self.ambient) != 3
                or any(type(rgb) is not tuple or len(rgb) != 3 for rgb in self.ambient)):
            raise ValueError("three RGB inputs")
        for rgb in self.ambient:
            for v in rgb:
                integer(v, Q + 1, "source")
        if type(self.base) is not bytes or len(self.base) != 256 or any(self.base[PREFIX:]):
            raise ValueError("occupied GI1 tail")


@dataclass(frozen=True)
class _Asset:
    content: int
    keys: tuple
    data: bytes


class _Lane:
    """One audience and one frozen slot. Retire only on the matching fence."""

    def __init__(self, site, board):
        self.site, self.board = site, board
        self.draft = self.flight = None
        self.visible = False
        self.configuration = None

    def _lamp(self, cut):
        if type(cut) is not Cut:
            return None
        # Observe newer releases/devices even while a replacement cook is cold.
        plan = self.board.draw(cut.stamp, cut.ready, local=cut.local, device=cut.device, near=True)
        if (plan.layer != "near" or type(plan.observation) is not Quay
                or cut.stamp.content != self.site.content
                or type(cut.doors) is not int or not 0 <= cut.doors < 8):
            return None
        # An aperture edit must publish a new release, even on return to identical geometry.
        if self.configuration and self.configuration[0] == cut.stamp and self.configuration[1] != cut.doors:
            return None
        self.configuration = (cut.stamp, cut.doors)
        return plan.observation.lamp

    def prepare(self, cut):
        self.draft = None
        if self.flight:
            self.present(self.flight[0], cut)
            return None
        lamp = self._lamp(cut)
        if lamp is None:
            return None
        # The caller never supplies a fourth lamp intensity.
        inputs = (WHITE if lamp else OFF,) + cut.ambient
        sources = tuple(tuple(v / Q for v in rgb) for rgb in inputs)
        rows = _apply(self.site.data, cut.doors, sources)
        ticket = object()  # opaque attempt identity, even for an identical redraw
        self.draft = ticket, cut, lamp, _encode(cut.base, self.site.keys, rows)
        return ticket

    def _valid(self, slot, cut):
        return self._lamp(cut) is slot[2] and cut == slot[1]

    def submit(self, ticket, cut):
        if not self.draft or ticket is not self.draft[0]:
            return None
        draft, self.draft = self.draft, None
        if not self._valid(draft, cut):
            return None
        self.flight = draft
        self.visible = True
        return draft[3]

    def present(self, ticket, cut):
        """Suppress a dropped, revoked or stale frame, including late completion."""
        if not self.flight or ticket is not self.flight[0]:
            return False
        self.visible = self._valid(self.flight, cut) and self.visible
        return self.visible

    def retire(self, ticket):
        if not self.flight or ticket is not self.flight[0]:
            return False
        self.flight, self.visible = None, False
        return True


class Pilot:
    """The caller owns release ordering, complete census, active cut and fences."""

    def __init__(self, boards, content=1, material_count=64, uses=tuple(zip(KEYS, range(8)))):
        if (type(boards) is not tuple or len(boards) != 2 or boards[0] is boards[1]
                or any(type(v) is not LocalView for v in boards)):
            raise ValueError("isolated views")
        integer(content, 2**64, "content")
        if not content:
            raise ValueError("content")
        keys = receivers(material_count, uses)
        self.asset = _Asset(content, keys, bake()[0])
        self.views = tuple(_Lane(self.asset, board) for board in boards)
