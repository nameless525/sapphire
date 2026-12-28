"""Synthetic paired animation receipts. No play or reviewer evidence."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_animation_quality as quality
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_animation_quality as quality


def sample(key):
    device, size, version, arm, camera = key.split("/")
    row = quality.template()
    fixture = "/".join(("example", device, size, version, camera))
    row["inputs_sha256"] = sha256(fixture.encode()).hexdigest()
    for i, (window, item) in enumerate(row["windows"].items()):
        first = i * 90 + int(arm == "degraded")
        item.update(begin=first, end=first + 60, policy="Uniform", preferred=window + "_full",
                    resident=window + "_light", presented=60)
        item["selected"] = item["resident" if arm == "degraded" and window in quality.PRESSURE else "preferred"]
    return row


class QualityReceipts(unittest.TestCase):
    def setUp(self):
        self.devices = {"phone": "ML/iOS", "desk": "DH/macOS"}
        self.rows = {key: {"quality": sample(key)} for key in (
            "phone/short/revised/degraded/first", "phone/short/revised/normal/first",
            "desk/tall/original/normal/third", "desk/tall/original/degraded/third")}
        self.a, self.b, self.c, self.d = self.rows

    def check(self, rows):
        quality.validate(rows, "S", self.devices)

    def test_different_display_dates_and_any_order(self):
        rows = deepcopy(self.rows)
        for key in (self.c, self.d):
            rows[key]["quality"]["windows"]["mounted"]["policy"] = "Focal"
        self.check(rows)
        self.check(dict(reversed(list(rows.items()))))
        del rows[self.b]
        with self.assertRaisesRegex(ValueError, "matching inputs"):
            self.check(rows)

    def test_adjacent_windows_with_different_counts_follow_the_authored_order(self):
        # Write the five windows independently of the checker's constants.
        names = ("approach", "grip", "between", "mounted", "recovery")
        for key in (self.a, self.b):
            windows = self.rows[key]["quality"]["windows"]
            self.assertEqual(set(windows), set(names))
            length = 1 if key == self.a else 2
            start = 2**64 - 1 - length * len(names)
            for name in names:
                item = windows[name]
                which = "resident" if key == self.a and name in ("grip", "mounted") else "preferred"
                item.update(begin=start, end=start + length, presented=length, selected=item[which])
                start += length
        self.check(self.rows)
        windows["recovery"]["presented"] = 2.0
        with self.assertRaisesRegex(ValueError, "display interval"):
            self.check(self.rows)

    def test_relabeling_and_skipping_recovery_fail(self):
        for name in quality.WINDOWS:
            rows = deepcopy(self.rows)
            item = rows[self.a]["quality"]["windows"][name]
            item["selected"] = item["preferred" if name in quality.PRESSURE else "resident"]
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "must present"):
                self.check(rows)
        rows = deepcopy(self.rows)
        rows[self.a] = rows[self.b]
        with self.assertRaisesRegex(ValueError, "grip"):
            self.check(rows)

    def test_reject_different_inputs_and_changed_menus(self):
        for digest in ("5" * 64, "0" * 64, "g" * 64, 1, self.rows[self.c]["quality"]["inputs_sha256"]):
            rows = deepcopy(self.rows)
            rows[self.a]["quality"]["inputs_sha256"] = digest
            with self.subTest(digest=digest), self.assertRaises(ValueError):
                self.check(rows)
        for key, change in ((self.b, {"policy": "Focal"}), (self.c, {"policy": "Focal"}),
                            (self.b, {"resident": "other"}), (self.a, {"preferred": "grip_light"}),
                            (self.a, {"resident": True}), (self.a, {"selected": ""})):
            rows = deepcopy(self.rows)
            rows[key]["quality"]["windows"]["grip"].update(change)
            with self.subTest(key=key, change=change), self.assertRaises(ValueError):
                self.check(rows)

    def test_matching_digests_still_require_nonempty_pair_specific_inputs(self):
        for digest, reason in ((sha256(b"").hexdigest(), "nonempty"),
                               (self.rows[self.d]["quality"]["inputs_sha256"], "unique")):
            for key in (self.a, self.b):
                self.rows[key]["quality"]["inputs_sha256"] = digest
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                self.check(self.rows)

    def test_all_displays_in_the_window_must_be_covered(self):
        for change in (dict(begin=True), dict(presented=59), dict(begin=4, end=64),
                       dict(end=91, presented=0), dict(end=2**64, presented=2**64-91),
                       dict(extra=1)):
            rows = deepcopy(self.rows)
            rows[self.a]["quality"]["windows"]["grip"].update(change)
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.check(rows)
        del self.rows[self.a]["quality"]["windows"]["grip"]
        with self.assertRaisesRegex(ValueError, "missing fields"):
            self.check(self.rows)


if __name__ == "__main__":
    unittest.main()
