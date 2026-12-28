"""D43/D19 ordering and D41 synthetic release receipts. Native proof needs device traces."""

from itertools import permutations
import unittest

if __package__:
    from .test_m7_release_variants import qualifies
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_release_variants import qualifies


class MetalGate:
    """Each operation is serialized with close, independent of app event delivery."""

    def __init__(self):
        self.epoch = 1
        self.open = True
        self.tails = {}
        self.scheduled = {}

    def issue(self, epoch, queue, present=False):
        if not self.open or epoch != self.epoch:
            return False
        # Present commits its own buffer followed by a portable signal submission.
        self.tails[queue] = self.tails.get(queue, 0) + (2 if present else 1)
        return True

    def resign(self):
        if self.open:
            self.open = False
            self.epoch += 1

    def can_return(self):
        return not self.open and all(self.scheduled.get(q, 0) >= last
                                     for q, last in self.tails.items())


class Surface:
    """One holder generation, including independent UI, owner and GPU edges."""

    def __init__(self, generation):
        self.generation = generation
        self.users = set()
        self.closing = False
        self.released = False
        self.waiting = False
        self.trace = []

    def start(self, generation, user):
        if self.closing or generation != self.generation or user in self.users:
            return False
        self.users.add(user)
        return True

    def destroy(self, generation):
        if generation == self.generation and not self.closing:
            self.closing = True
            self.waiting = False
            self.trace.append("wake")

    def owner(self):
        if not self.closing:
            self.waiting = True
        elif not self.users and not self.released:
            self.trace.extend(["surface", "handle", "ack"])
            self.released = True

    def may_release_sdl(self, generation):
        return generation == self.generation and self.released


class Trim:
    def __init__(self, activity):
        self.activity = activity
        self.last = 0
        self.pending = {}

    def request(self, activity, sequence, level):
        if activity != self.activity or sequence <= self.last or level <= 0:
            return
        self.last = sequence
        kind = "background" if level >= 40 else "ui" if level >= 20 else "pressure"
        self.pending[kind] = max(level, self.pending.get(kind, 0))


class Field:
    def __init__(self):
        self.generation = self.revision = 0
        self.dialog = None
        self.text = "old"

    def bind(self, provider, denied=False):
        if provider == "deck" and self.dialog is not None:
            raise ValueError("prior dismissal pending")
        self.generation += 1
        self.provider = "local" if denied else provider
        self.preedit = ""
        if self.provider == "deck":
            self.dialog = self.ticket()
        return self.ticket()

    def ticket(self):
        return self.generation, self.provider, self.revision

    def replace(self, ticket, text):
        if ticket == self.ticket() and len(text.encode()) <= 64:
            self.preedit = ""
            self.text = text
            self.revision += 1

    def dismiss(self, submitted=None):
        ticket, self.dialog = self.dialog, None
        if submitted is not None:
            self.replace(ticket, submitted)


def linux_owner(driver, has_v3, has_xim, service):
    if driver == "wayland" and has_v3:
        return "v3"
    if driver == "x11" and has_xim:
        return "xim"
    return service or "local"


def xim_commit(filtered, lookup, limit=64):
    if filtered:
        return None
    size = min(32, limit)
    status, value = lookup(size)
    if status == "overflow" and size < value <= limit:
        size = value
        status, value = lookup(size)
    if status in ("chars", "both") and len(value) <= size:
        return value.decode("utf-8")
    return None


def release_requirements(target, dex_files):
    """Independent package inventory supplies the complete set of expected DEX paths."""
    expected = dict(graph=(), link=(), package=(), clean_launch=(), prior_fault=(),
                    os_reporting=True, reaches_world=True)
    if target == "android":
        if not dex_files or len(set(dex_files)) != len(dex_files):
            raise ValueError("missing or duplicate DEX path")
        # API 31+ restart witness. The app cannot inspect this evidence itself.
        expected.update(activity=(), tombstone_confirmed_externally=True,
                        java_patch="approved", native_patch="approved", jni_match=True)
        for path in dex_files:
            expected["dex", path] = ()
    return expected


class ShippingDiagnostics(unittest.TestCase):
    def test_release_requires_build_specific_evidence_before_timing(self):
        # Empty tuples represent zero diagnostic findings in independently decoded reports.
        for target, variant in [("macos", "default"), ("windows", "default"),
                                ("linux", "default"), ("ios", "default"), ("ios", "Apple"),
                                ("android", "default"), ("android", "Play")]:
            build = target, variant, "delivered hash"
            dex = ["base/classes.dex"]
            if variant == "Play":
                dex.append("base/classes2.dex")
            required = release_requirements(target, dex if target == "android" else [])
            reports = {key: (build, value) for key, value in required.items()}
            self.assertTrue(qualifies(build, reports, required))
            for key in required:
                with self.subTest(build=build, key=key):
                    partial = reports.copy()
                    _, value = partial.pop(key)
                    self.assertFalse(qualifies(build, partial, required))
                    partial[key] = ((target, "QA", "other hash"), value)
                    self.assertFalse(qualifies(build, partial, required))
                    partial[key] = (build, ("unexpected finding",))
                    self.assertFalse(qualifies(build, partial, required))

    def test_clean_native_graph_cannot_mask_managed_import_or_prior_fault(self):
        with self.assertRaises(ValueError):
            release_requirements("android", [])
        build = "android", "Play", "delivered hash"
        required = release_requirements("android", ["base/classes.dex", "base/classes2.dex"])
        reports = {key: (build, value) for key, value in required.items()}
        for key, evidence in [
            ("activity", ("keepTombstones",)),
            (("dex", "base/classes2.dex"), ("getHistoricalProcessExitReasons", "getTraceInputStream")),
            ("clean_launch", ("debug.sapphire.crash",)),
            ("prior_fault", ("tombstones.last",)),
            ("prior_fault", ("copy.tombstone.pb",)),
            ("tombstone_confirmed_externally", False),
            ("native_patch", "stale"),
            ("jni_match", False),
        ]:
            contaminated = dict(reports)
            contaminated[key] = (build, evidence)
            self.assertFalse(qualifies(build, contaminated, required), key)


class PlatformEdges(unittest.TestCase):
    def test_android_pacing_partial_symbol_sets(self):
        required = {"post", "time", "count", "preferred", "deadline", "expected"}

        def choose(api, symbols):
            return "vsync" if api >= 33 and required <= symbols else "frame64"

        for api in range(29, 33):
            self.assertEqual(choose(api, required), "frame64")
        for missing in required:
            self.assertEqual(choose(33, required - {missing}), "frame64")
        self.assertEqual(choose(33, required), "vsync")

    def test_nested_resign_with_deferred_inbox(self):
        for cut in range(5):
            gate = MetalGate()
            ticket = gate.epoch
            for i, op in enumerate(["A", "upload", "B", "present", "late"]):
                if i == cut:
                    gate.resign()
                    gate.resign()  # scene + application
                queue = "transfer" if op == "upload" else "graphics"
                self.assertEqual(gate.issue(ticket, queue, op == "present"), i < cut)
            self.assertEqual(gate.epoch, 2)
            for queue, last in gate.tails.items():
                gate.scheduled = gate.tails.copy()
                gate.scheduled[queue] = last - 1
                self.assertFalse(gate.can_return())
            if cut == 4:
                self.assertEqual(gate.tails, {"graphics": 4, "transfer": 1})
                gate.scheduled = {"graphics": 2, "transfer": 1}  # pre-present fence
                self.assertFalse(gate.can_return())
            gate.scheduled = gate.tails.copy()
            self.assertTrue(gate.can_return())
            gate.open = True
            self.assertFalse(gate.issue(ticket, "graphics"))
            self.assertTrue(gate.issue(gate.epoch, "graphics"))

    def test_surface_before_and_after_owner_parks(self):
        for parked, users in [(True, ["gpu", "presentation"]),
                              (False, ["acquire", "upload", "gpu", "presentation"])]:
            for order in permutations(users):
                surface = Surface(7)
                for user in order:
                    self.assertTrue(surface.start(7, user))
                if parked:
                    surface.owner()
                surface.destroy(7)
                surface.destroy(7)
                self.assertFalse(surface.waiting)
                self.assertFalse(surface.start(7, "rate_hint"))
                for user in order:
                    surface.owner()
                    self.assertFalse(surface.may_release_sdl(7))
                    surface.users.remove(user)
                self.assertFalse(surface.may_release_sdl(7))
                surface.owner()
                self.assertTrue(surface.may_release_sdl(7))
                self.assertFalse(surface.may_release_sdl(8))
                self.assertEqual(surface.trace, ["wake", "surface", "handle", "ack"])
                replacement = Surface(8)
                replacement.destroy(7)
                self.assertFalse(replacement.start(7, "present"))
                self.assertTrue(replacement.start(8, "present"))

    def test_trim_coalesces_only_within_class_and_generation(self):
        trim = Trim(3)
        for sequence, level in enumerate([10, 20, 15, 5, 40, 27, 41], 1):
            trim.request(3, sequence, level)
        self.assertEqual(trim.pending, {"pressure": 15, "ui": 27, "background": 41})
        trim.pending.clear()
        trim.request(3, 7, 41)
        trim.request(2, 90, 15)
        self.assertEqual(trim.pending, {})
        trim.request(3, 8, 20)
        self.assertEqual(trim.pending, {"ui": 20})

    def test_driver_selects_one_provider_and_fences_fallback(self):
        for driver, owner in [("wayland", "v3"), ("x11", "xim")]:
            field = Field()
            first = field.bind(linux_owner(driver, True, True, "ibus"))
            self.assertEqual(field.provider, owner)
            field.preedit = "に"
            fallback = field.bind(linux_owner(driver, False, False, "ibus"))
            self.assertEqual((field.provider, field.preedit), ("ibus", ""))
            field.replace(first, "stale")
            field.replace((field.generation, "SDL", 0), "duplicate")
            field.replace(fallback, "語" * 22)  # 66 bytes, no truncated edit
            self.assertEqual((field.text, field.revision), ("old", 0))
            field.replace(fallback, "語" * 21)
            field.replace(fallback, "duplicate")
            self.assertEqual((field.text, field.revision), ("語" * 21, 1))
            self.assertEqual(linux_owner(driver, False, False, None), "local")

    def test_xim_retries_one_unfiltered_key_only_within_capacity(self):
        calls = []
        payload = ("語" * 21).encode()

        def lookup(size):
            calls.append(size)
            return ("overflow", len(payload)) if size < len(payload) else ("both", payload)

        self.assertIsNone(xim_commit(True, lookup))
        self.assertEqual(calls, [])
        self.assertIsNone(xim_commit(False, lookup, 62))
        self.assertEqual(calls, [32])
        calls.clear()
        self.assertEqual(xim_commit(False, lookup), "語" * 21)
        self.assertEqual(calls, [32, 63])
        self.assertIsNone(xim_commit(False, lambda size: ("keysym", b"a")))

    def test_deck_denial_cancel_and_stale_dismissal(self):
        field = Field()
        first = field.bind("xim")
        field.bind("deck", denied=True)
        self.assertEqual(field.provider, "local")
        field.replace(first, "echo")
        field.bind("deck")
        field.dismiss()  # cancellation
        field.bind("deck")
        field.bind("local")  # focus transfer
        with self.assertRaises(ValueError):
            field.bind("deck")
        field.dismiss("stale")
        self.assertEqual((field.text, field.revision), ("old", 0))
        field.bind("deck")
        field.dismiss("名前")
        field.dismiss("duplicate")
        self.assertEqual((field.text, field.revision), ("名前", 1))


if __name__ == "__main__":
    unittest.main()
