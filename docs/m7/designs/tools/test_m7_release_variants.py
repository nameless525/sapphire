"""D40 §6.1 model over synthetic, already decoded package and signer reports.

The fixture compares actual to independently pinned inventories. It does not
parse DEX, authenticate certificates or substitute for store/device evidence.
"""
from hashlib import sha256
from pathlib import Path
from typing import NamedTuple
import unittest


# Per-entry (module, kind, decoded identity, byte count), in arbitrary order.
BASE = (
    ("base", "manifest", "game", 72),
    ("base", "dex", "SDL glue", 90),
    ("base", "native", "game", 18 * 2**20),
    ("base", "symbols", "game", 800),
    ("base", "assets", "bootstrap", 301),
)
PLAY = BASE + (
    ("base", "dex", "reviewed PAD closure", 310),
    ("campaign", "manifest", "fast-follow", 65),
    ("campaign", "assets", "unit 1", 101),
    ("locale", "manifest", "on-demand", 61),
    ("locale", "assets", "ja", 45),
)


def inventory(entries, expected):
    # The decoded report may be a single-use sequence. Check, filter and
    # charge the same snapshot, without accepting numeric aliases for bytes.
    actual = sorted(entries)
    if not actual or actual != sorted(expected):
        raise ValueError("inventory")
    totals = {}
    for module, kind, _, size in actual:
        if type(size) is not int or size < 0:
            raise ValueError("invalid byte count")
        if module != "base" and kind not in ("assets", "manifest"):
            raise ValueError("executable in asset pack")
        totals[kind] = totals.get(kind, 0) + size
    return totals


def identity(build):
    # Platform diagnostics use a single delivered artifact commitment.
    # Distribution additionally binds the signed content and build recipe.
    return (type(build) is tuple and len(build) in (3, 5)
            and all(type(field) is str and field for field in build))


def qualifies(build, reports, expected):
    if not identity(build) or not expected or ("manifest" in expected and len(build) != 5):
        return False
    for gate, value in expected.items():
        row = reports.get(gate)
        if (type(row) is not tuple or len(row) != 2 or not identity(row[0])
                or row[0] != build or type(row[1]) is not type(value) or row[1] != value):
            return False
    return True


class Ticket(NamedTuple):
    session: int
    request: int
    build: tuple
    unit: str
    generation: int


def accept(callback, pending, reopen):
    # One live, non-recycled pending record per install unit. Reopen can
    # deliver a cancellation, a duplicate or the next request for that unit.
    if (type(callback) is not Ticket or not identity(callback.build) or len(callback.build) != 5
            or type(callback.unit) is not str or not callback.unit
            or any(type(n) is not int or not 0 <= n < 2**64
                   for n in (callback.session, callback.request, callback.generation))):
        return False
    record = pending.get(callback.unit)
    if record is None or callback != record[0]:
        return False
    try:
        current = reopen()
        verified = type(current) is bytes and sha256(current).digest() == record[1]
    finally:
        # Model the final compare and consume under the publisher's lock.
        live = pending.get(callback.unit) is record
        if live:
            del pending[callback.unit]
    return live and verified


def access(start, length, pos, count, page):
    if (any(type(number) is not int for number in (start, length, pos, count, page))
            or page not in (4096, 16384)
            or min(start, length, pos, count) < 0 or start + length >= 2**63
            or pos + count > length):
        raise ValueError("invalid installed extent")
    return start + pos, "pread" if start % 16384 or start % page else "direct"


def permits(root, resolved, channel, trusted, entitled, measured):
    """Walk the already resolved DAG, including references inside decoded values."""
    pending = [root]
    visited = set()
    while pending:
        digest = pending.pop()
        if digest in visited:
            continue
        if digest not in resolved or digest not in trusted or digest not in entitled:
            return False
        kind, dependencies = resolved[digest]
        if kind not in channel or digest not in measured:
            return False
        visited.add(digest)
        pending.extend(dependencies)
    return True


class ReleaseVariants(unittest.TestCase):
    def test_signed_entitled_nested_import_still_needs_channel_admission(self):
        graph = {"pack": ("data", ["overlay"]), "overlay": ("data", ["guest"]),
                 "guest": ("external Wasm", [])}
        all_ids = set(graph)
        data = {"data"}
        engineering = data | {"external Wasm"}
        self.assertFalse(permits("pack", graph, data, all_ids, all_ids, all_ids))
        self.assertTrue(permits("pack", graph, engineering, all_ids, all_ids, all_ids))
        for gate in range(3):
            proofs = [all_ids] * 3
            proofs[gate] = all_ids - {"guest"}
            self.assertFalse(permits("pack", graph, engineering, *proofs))
        graph["overlay"] = ("data", [])
        self.assertTrue(permits("pack", graph, data, all_ids, all_ids, all_ids))

    def test_stored_pack_splits(self):
        # D20 unsigned bundletool 1.18.3 fixture. Replay observed offsets only.
        for src, split, length in ((16384, 760, 2**23), (8421376, 8389420, 2**16)):
            self.assertEqual(split % 4, 0)
            for page in (4096, 16384):
                self.assertEqual(access(src, length, 0, length, page), (src, "direct"))
                last = length - 1
                self.assertEqual(access(split, length, last, 1, page), (split + last, "pread"))
                with self.assertRaises(ValueError):
                    access(split, length, last, 2, page)
                with self.assertRaises(ValueError):
                    access(2**63 - length, length, 0, 1, page)
        self.assertEqual(access(4096, 128, 0, 128, 4096)[1], "pread")

    def test_malformed_installed_extents(self):
        for row in ((0.5, 64, 0, 1, 4096), (0, 64, True, 1, 4096), (0, 64, 0, 1.0, 4096),
                    (0, 64, 0, 1, 0), (0, 64, 0, 1, 4096.0)):
            with self.subTest(row=row), self.assertRaises(ValueError):
                access(*row)

    def test_one_pass_decode_preserves_all_sizes_and_pack_checks(self):
        self.assertEqual(inventory(iter(PLAY), iter(PLAY)), inventory(PLAY, PLAY))
        bad = PLAY + (("campaign", "dex", "extra", 1),)
        with self.assertRaisesRegex(ValueError, "executable"):
            inventory(iter(bad), bad)
        for size in (1.0, True, -1):
            row = (("base", "assets", "extra", size),)
            with self.assertRaises(ValueError):
                inventory(iter(row), (("base", "assets", "extra", int(size)),))

    def test_managed_bytes_and_disabled_adapter(self):
        default = inventory(BASE, BASE)
        play = inventory(PLAY[::-1], PLAY)
        self.assertEqual(play["native"], default["native"])
        self.assertEqual(play["dex"] - default["dex"], 310)
        self.assertEqual(sum(play.values()), 18 * 2**20 + 1845)
        with self.assertRaises(ValueError):
            inventory(BASE + PLAY[5:6], BASE)

    def test_merged_manifest_secondary_dex_and_pack_drift(self):
        for i, changed in ((0, "extra permission"), (5, "undeclared SDK"),
                           (6, "on-demand"), (8, "fast-follow")):
            module, kind, _, size = PLAY[i]
            with self.assertRaises(ValueError):
                inventory(PLAY[:i] + ((module, kind, changed, size),) + PLAY[i+1:], PLAY)
        for bad in (PLAY[1:], PLAY + PLAY[:1], PLAY + (("base", "dex", "extra", 1),)):
            with self.assertRaises(ValueError):
                inventory(bad, PLAY)
        for kind in ("native", "dex"):
            bad = PLAY + (("locale", kind, "extra", 1),)
            with self.assertRaisesRegex(ValueError, "executable"):
                inventory(bad, bad)

    def test_stale_duplicate_evicted_and_replaced_pack(self):
        build = ("android", "Play", "301", "root 7", "recipe 2")
        key = Ticket(6, 72, build, "campaign", 8)
        pack = b"verified campaign unit"
        expected = sha256(pack).digest()
        pending = {key.unit: (key, expected)}
        for old in (key._replace(session=5), key._replace(request=71), key._replace(generation=7),
                    key._replace(request=72.0), key._replace(unit="locale"),
                    key._replace(build=build[:3]+("prior root", build[4]))):
            self.assertFalse(accept(old, pending, lambda: pack))
        self.assertTrue(accept(key, pending, lambda: pack))
        self.assertFalse(accept(key, pending, lambda: pack))
        for changed in (None, pack[:-1], pack + b"!", bytearray(pack)):
            self.assertFalse(accept(key, {key.unit: (key, expected)}, lambda: changed))

    def test_superseded_while_reopening_does_not_publish_or_consume_replacement(self):
        old = Ticket(6, 72, ("android", "Play", "301", "root 7", "recipe 2"), "locale", 8)
        new = old._replace(request=73)
        pack = b"same bytes"
        digest = sha256(pack).digest()
        for cancel in (False, True):
            pending = {old.unit: (old, digest)}

            def reopen():
                del pending[old.unit]
                if not cancel:
                    pending[new.unit] = (new, digest)
                return pack

            self.assertFalse(accept(old, pending, reopen))
            self.assertEqual(accept(new, pending, lambda: pack), not cancel)
            self.assertFalse(pending)

    def test_device_evidence_cannot_cross_builds_or_use_pr_signatures(self):
        common = dict(G9="pass", G10="pass", S39="pass", identity="production",
                      privacy="published", manifest="signed", sdk="reviewed")
        for platform, channel, required in (
            ("android", "Play", dict(common, upload="upload pin", apk="app pin",
                          campaign="automatic", locale="requested")),
            ("ios", "Apple", dict(common, app="distribution", extension="distribution",
                           group="shared", export="reviewed", delivery="TestFlight")),
        ):
            build = (platform, channel, "delivered 301", "content 8", "recipe 4")
            receipts = {k: (build, v) for k, v in required.items()}
            self.assertTrue(qualifies(build, receipts, required))
            for weak in (channel, build[:3]):
                same = {k: (weak, v) for k, v in required.items()}
                self.assertFalse(qualifies(weak, same, required))
            for gate, value in required.items():
                with self.subTest(build=build, gate=gate):
                    partial = receipts.copy()
                    del partial[gate]
                    self.assertFalse(qualifies(build, partial, required))
                    for i in range(len(build)):
                        prior = build[:i] + ("older "+build[i],) + build[i+1:]
                        partial[gate] = (prior, value)
                        self.assertFalse(qualifies(build, partial, required))
                    for wrong in (("PR", value), ("default", value), (build, "fixture")):
                        partial[gate] = wrong
                        self.assertFalse(qualifies(build, partial, required))

    def test_plan_distinguishes_delivery_and_default(self):
        root = Path(__file__).resolve().parents[1] / "subsystems/05-ux-studio-and-liveops"
        studio = next(root.glob("m7-d20-*.md")).read_text()
        live = next(root.glob("m7-d40-*.md")).read_text()
        self.assertNotIn("`7.99 MB` AAB", studio)
        self.assertIn("#delivery-variants", studio)
        for term in ("NullPlatformServices", "zero store SDK bytes", "Steam/EOS", "M8"):
            self.assertIn(term, studio)
            self.assertIn(term, live)
        for term in ("AssetPackManager", "NSLocalNetworkUsageDescription",
                     "Settings revocation", "secret-free", "every DEX"):
            self.assertIn(term, live)


if __name__ == "__main__":
    unittest.main()
