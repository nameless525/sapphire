"""D19 v4 CPU control. Bind five ranges of a separately approved wgpu
primary buffer after unmap. No backend, residency, timing or launch credit.
"""
from hashlib import sha256
from pathlib import Path
from struct import unpack_from
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_ui_direct as direct
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_ui_direct as direct


paid, ui, lead, s = direct.paid, direct.ui, direct.lead, direct.s
USAGE = ("MAP_WRITE", "COPY_SRC", "UNIFORM", "STORAGE")
PAGES = ((716544, 10304), (727040, 10304), (737536, 10304))
STREAM, THEME = (748032, 53664), (801792, 2048)
DRAWS = ((0, 0, 903), (903, 0, 667), (1570, 0, 666))  # page base, first instance, count


class Profile(NamedTuple):
    primary_enabled: bool = True
    vertex_storage: bool = True
    uniform_align: int = 256
    storage_align: int = 256
    max_uniform: int = 16384
    max_storage: int = 128 << 20
    max_buffer: int = 256 << 20


class Binding(NamedTuple):
    # Independent fixture identity, generation and logical usage of one
    # 4 MiB ring object. Check the exact shader binding sizes, sans padding.
    owner: tuple = (1, 11, 72, 501)
    usage: tuple = USAGE
    capacity: int = 4 << 20
    pages: tuple = PAGES
    instances: tuple = STREAM
    theme: tuple = THEME
    draws: tuple = DRAWS


class Use(NamedTuple):
    # Synthetic owner observations, not measured service durations.
    initialized_prefix: int = 2_130_176
    prior_remap: int = 1_899_067
    unmap_done: int = 2_417_000
    first_read: int = 2_425_400
    last_read: int = 2_430_400
    remap_start: int = 2_430_400
    remap_done: int = 2_432_400


def grant(index):
    prior = direct.grant(index)
    # Same strips program. Pin its independently cooked resource set in
    # the queue receipt. Never count the buffer handle as a new pipeline.
    reader = sha256(prior.program + repr(Binding()).encode("ascii")).digest()
    return prior._replace(version=4, lease=4001+index, program=reader)


def qualify(profile, binding):
    if (not s._same(binding, Binding()) or type(profile) is not Profile
            or len(profile) != len(Profile._fields)
            or profile.primary_enabled is not True or profile.vertex_storage is not True
            or any(type(n) is not int or n <= 0 for n in profile[2:])
            or binding.capacity > profile.max_buffer):
        raise ValueError("foreign binding or unsupported device")
    for offset, length in (*binding.pages, binding.theme, binding.instances):
        storage = offset == binding.instances[0]
        align = profile.storage_align if storage else profile.uniform_align
        limit = profile.max_storage if storage else profile.max_uniform
        if align & (align-1) or offset % align or length > limit or offset+length > direct.SIZE:
            raise ValueError("incompatible binding")


def inspect(view, binding):
    """Offline vertex pull oracle against the sealed v3 source records."""
    if (not s._same(binding, Binding()) or type(view) is not memoryview or not view.readonly
            or view.format != "B" or view.ndim != 1 or not view.c_contiguous
            or view.nbytes != direct.SIZE):
        raise ValueError("stale binding")
    stream, length = binding.instances
    emitted = bytearray()
    for (offset, _), (base, first, count) in zip(binding.pages, binding.draws):
        actual = unpack_from("<I", view, offset)[0]
        if first or base != actual or actual+count > length//24:
            raise ValueError("draw outside the instance stream")
        for instance in range(count):
            at = stream+24*(actual+instance)
            emitted.extend(view[at:at+24])
    return bytes(emitted)


def prior_state():
    """Approved contiguous mappings end at date 56. No later owner before D19."""
    before = lead.plan(lead.permit()).displays[:paid.AT]
    prior = [x.asset for x in before if x.asset is not None]
    if tuple(r.frame for r in prior) != tuple(range(lead.m.FRAMES)):
        raise BufferError("missing prior mapping or unexpected user")
    return max(r.mapping for r in prior), prior[-1].remapped


class Book(paid._Receipts):
    def __init__(self, index, g, screen, profile, binding, use):
        if not s._same(g, grant(index)) or not s._same(screen, direct.display()):
            raise ValueError("unapproved primary writer")
        qualify(profile, binding)
        ready, submit, fence, retired = g.dates
        if (type(use) is not Use or len(use) != len(Use._fields)
                or any(type(x) is not int for x in use) or use[:2] != prior_state()
                or not direct.SIZE <= use.initialized_prefix <= binding.capacity
                or not 0 < use.prior_remap <= lead.LIVE+s.UI.ready
                or not ready+40 <= use.unmap_done <= submit-20
                or not submit+lead.cap.submit <= use.first_read < use.last_read <= fence
                or not fence <= use.remap_start <= use.remap_done-lead.cap.remap
                or use.remap_done != retired):
            raise BufferError("unpriced initialization, map overlap or late use")
        super().__init__(g, screen, direct.SIZE)

    def append(self, event, *, live, bound, unmapped):
        # Queue must observe the exact object after unmap. Publication
        # needs the same generation after successful fence and remap.
        if not s._same(bound, Binding()) or unmapped is not (self.cursor == 2):
            self.cursor = -1
            raise ValueError("lost primary lease or wrong map state")
        super().append(event, live=live)


class Primary(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.screen = direct.display()
        cls.use = Use(*prior_state())

    def test_exact_predecessor_and_nonempty_read_window(self):
        self.assertEqual(self.use[:2], (2_130_176, 1_899_067))
        args = (0, grant(0), self.screen, Profile(), Binding())
        for change in (dict(initialized_prefix=803841, prior_remap=1, first_read=2430400),
                       dict(initialized_prefix=803841), dict(prior_remap=1),
                       dict(initialized_prefix=2130175), dict(initialized_prefix=2130177),
                       dict(prior_remap=1899066), dict(prior_remap=1899068),
                       dict(first_read=2430400), dict(last_read=2425400)):
            self.assertRaises(BufferError, Book, *args, self.use._replace(**change))
        # Touch the checked endpoints. Even a one-tick span is an ordering
        # witness only and cannot establish the production service time.
        for delta in (dict(unmap_done=2416128, last_read=2425401),
                      dict(unmap_done=2424980, first_read=2430399)):
            Book(*args, self.use._replace(**delta))

    def test_same_three_draws_and_publication(self):
        for index in range(3):
            g, row, binding = grant(index), self.screen.asset, Binding()
            book = Book(index, g, self.screen, Profile(), binding, self.use)
            _, expanded, masks, source = direct.compact.cook(index)
            # Readback here is diagnostic only. No mapped GPU draw or
            # shader-side read of the immutable CPU source is authorized.
            ring = ui.ring._Ring()
            ring.frame = row.frame
            ring.joined = self.use.prior_remap
            with ring.write(row, 0, row.mapping, lead.LIVE+s.UI.ready, row.ready) as dst:
                self.assertEqual(direct._copy(g, source, dst), g.source)
            with ring.seal(row, row.ready) as sealed:
                self.assertEqual(inspect(sealed, binding),
                                 expanded[ui.RECORDS:ui.RECORDS+2236*24])
                final = direct.replay(sealed, expanded, masks)
                for i in range(3):
                    book.append(paid.expected(g, i), live=g, bound=binding, unmapped=i == 2)
                self.assertRaises(ValueError, book.published, live=g)
            self.assertEqual((row.fence, ring.joined), (lead.LIVE+s.UI.last_reader, row.remapped))
            book.append(paid.expected(g, 3)._replace(evidence=final),
                        live=g, bound=binding, unmapped=False)
            self.assertEqual((book.published(live=g), book.cost), (g.final, 59257696))

    def test_no_primary_credit_on_mismatch(self):
        p, b, g = Profile(), Binding(), grant(0)
        for fields in (p[:-1], (*p, 1)):
            self.assertRaises(ValueError, qualify, tuple.__new__(Profile, fields), b)
        raw = direct.compact.cook(0)[-1][:direct.SIZE]
        with memoryview(raw+bytes(direct.SIZE)) as data:
            for view in (data.cast("H"), data[::2], data[:direct.SIZE].cast("B", (direct.SIZE, 1)),
                         data[:direct.SIZE].cast("b"), data[1:direct.SIZE]):
                self.assertRaises(ValueError, inspect, view, b)
        for change in (dict(primary_enabled=False), dict(vertex_storage=False),
                       dict(uniform_align=512), dict(storage_align=1048576),
                       dict(max_uniform=10303), dict(max_storage=53663), dict(max_buffer=(4<<20)-1)):
            self.assertRaises(ValueError, qualify, p._replace(**change), b)
        for change in (dict(owner=(1, 10, 72, 501)), dict(usage=USAGE[:2]),
                       dict(instances=(748032, 53640)), dict(pages=PAGES[::-1]),
                       dict(theme=(801792, 2049)), dict(draws=DRAWS[:2]+((1570, 1570, 666),))):
            self.assertRaises(ValueError, qualify, p, b._replace(**change))
        self.assertRaises(ValueError, direct.Book, 0, g, self.screen)
        self.assertRaises(ValueError, Book, 0, direct.grant(0), self.screen, p, b, self.use)
        for change in (dict(initialized_prefix=direct.SIZE-1), dict(prior_remap=2400001),
                       dict(unmap_done=2424981), dict(first_read=2425399),
                       dict(last_read=2430401), dict(remap_start=2430399), dict(remap_done=2432401)):
            self.assertRaises(BufferError, Book, 0, g, self.screen, p, b, self.use._replace(**change))
        for i in (2, 3):
            book = Book(0, g, self.screen, p, b, self.use)
            for j in range(i):
                book.append(paid.expected(g, j), live=g, bound=b, unmapped=j == 2)
            self.assertRaises(ValueError, book.append, paid.expected(g, i), live=g,
                              bound=b, unmapped=i != 2)
            self.assertRaises(ValueError, book.published, live=g)

    def test_cold_witness_keeps_all_draw_reads(self):
        buffers = sum(n for _, n in (*PAGES, STREAM, THEME))
        texture = ui.IMAGE+ui.STREAM
        reads = buffers+ui.STREAM
        self.assertEqual((buffers, texture, reads), (86624, 716384, 278720))
        for copies, rate in ((texture+buffers, 31412266667), (texture, 28524800000)):
            self.assertEqual(lead.w.ceil_div((2*copies+reads)*1000000, 60), rate)
        # An independent cold read of the entire atlas costs more than
        # the strip prefix alone. A newly initialized whole ring fails.
        self.assertEqual(2*texture+buffers+ui.IMAGE, 2043680)
        self.assertEqual(self.use.initialized_prefix, 2130176)
        first = lead.plan(lead.permit()).displays[0]
        cold = first.charged+lead.permit().other[0]+lead.m.STAGE
        self.assertEqual(cold-s.LIMIT, 1115374)


if __name__ == "__main__":
    unittest.main()
