"""D40 trial selection model. Each replacement is one durable state after §5.1
reconciliation. Cryptography, filesystem barriers and the OS lease are external.
"""
from dataclasses import dataclass, replace
from typing import Optional
import unittest


@dataclass(frozen=True)
class Selection:
    previous: str = "A"
    trial: Optional[str] = None
    floor: int = 7
    key: str = "key7"
    pending_key: Optional[str] = None
    starts: int = 0
    slots: tuple = ("save1", "save2")
    incarnation: str = "installation-1"
    build: str = "build-1"

    def install(self, root, version, signer, successor):
        # Roots stand for signed manifest digests including version. A newer
        # version claim cannot change the identity of recycled bytes.
        # trusted_root_key (self.key) is NEVER overwritten until confirm() so
        # a poisoned/crashing trial cannot brick recovery hotfixes.
        if (not root or root in (self.previous, self.trial) or type(version) is not int
                or version <= self.floor or signer != self.key
                or not successor or type(successor) is not str):
            raise ValueError("rollback or unauthorized successor")
        return replace(self, trial=root, floor=version, pending_key=successor, starts=0)

    def token(self):
        if self.trial and self.starts:
            return self.incarnation, self.build, self.trial, self.starts
        return None


@dataclass(frozen=True)
class Presentation:
    attempt: tuple
    epoch: int
    request: str = "continue"
    state: str = "interactive"
    dependencies_verified: bool = True


class Launcher:
    def __init__(self, disk):
        self.disk = disk
        self.loaded = None
        self.lease = None
        self.private = None
        self.epoch = 1
        self.validated = None

    def start(self, authorized, compatible, pending_save=False, request="continue"):
        if self.lease:
            raise BlockingIOError("live trial")
        self.loaded = None
        self.validated = None
        self.request = request
        d = self.disk
        # An exhausted marker with no live lease is durable quarantine.
        trial = d.trial is not None and d.starts < 2
        root = d.trial if trial else d.previous
        if (pending_save or not root or root not in authorized & compatible
                or request not in ("continue", "new game")):
            return "repair"
        if trial:
            self.disk = replace(d, starts=d.starts + 1)
            self.lease = self.disk.token()
        else:
            self.validated = d
        self.loaded = root
        return root

    def save(self, value):
        if self.lease:
            self.private = value
            return False
        if self.loaded is None or self.loaded != self.disk.previous or self.validated != self.disk:
            return False
        self.disk = replace(self.disk, slots=(self.disk.slots[0], value))
        self.validated = self.disk
        return True

    def confirm(self, token, frame=None):
        if (not token or token != self.lease or token != self.disk.token()
                or self.loaded != self.disk.trial or type(frame) is not Presentation
                or frame.attempt != token or frame.request != self.request
                or frame.dependencies_verified is not True or frame.state != "interactive"
                or type(frame.epoch) is not int or frame.epoch != self.epoch):
            return False
        rotated_key = self.disk.pending_key or self.disk.key
        self.disk = replace(self.disk, previous=self.disk.trial, trial=None,
                            key=rotated_key, pending_key=None, starts=0)
        self.lease = None
        self.private = None
        return True


class TrialRelease(unittest.TestCase):
    def setUp(self):
        self.candidate = Selection().install("B", 8, "key7", "key8")

    def test_ineligible_trial_or_retry_never_arms(self):
        first = Launcher(self.candidate)
        self.assertEqual(first.start({"A", "B"}, {"A", "B"}), "B")
        for disk in (self.candidate, first.disk):
            for trusted, compatible in (({"A"}, {"A", "B"}), ({"A", "B"}, {"A"})):
                with self.subTest(starts=disk.starts, trusted=trusted,
                                  compatible=compatible):
                    app = Launcher(disk)
                    self.assertEqual(app.start(trusted, compatible), "repair")
                    self.assertIsNone(app.lease)
                    self.assertFalse(app.confirm(disk.token()))
                    self.assertFalse(app.save("bad"))
                    self.assertEqual(app.disk, disk)

    def test_repair_revokes_save_access_even_after_successful_open(self):
        app = Launcher(Selection())
        self.assertFalse(app.save("before launch"))
        for trusted, pending in ((set(), False), ({"A"}, True)):
            self.assertEqual(app.start({"A"}, {"A"}), "A")
            self.assertEqual(app.start(trusted, {"A"}, pending), "repair")
            self.assertFalse(app.save("bad"))
            self.assertEqual(app.disk, Selection())

    def test_title_crash_twice_preserves_prior_and_successor_policy(self):
        disk = self.candidate
        for ordinal in (1, 2):
            app = Launcher(disk)
            self.assertEqual(app.start({"A", "B"}, {"A", "B"}), "B")
            for frame in ("title", "capture", "background", "lost", "loading"):
                self.assertFalse(app.confirm(app.lease, Presentation(app.lease, app.epoch, state=frame)))
            disk = app.disk  # process dies after title
            self.assertEqual(disk.token(), (disk.incarnation, disk.build, "B", ordinal))
        fallback = Launcher(disk)
        self.assertEqual(fallback.start({"A", "B"}, {"A", "B"}), "A")
        self.assertFalse(fallback.confirm(disk.token()))
        self.assertTrue(fallback.save("new A save"))
        self.assertEqual(fallback.disk, replace(disk, slots=("save1", "new A save")))
        for trusted, compatible in ((set(), {"A"}), ({"A"}, set())):
            self.assertEqual(Launcher(disk).start(trusted, compatible), "repair")
        for root, version, signer in (("C", 7, "key7"), ("C", 8, "key7"),
                                      ("C", 9, "key8"), ("B", 9, "key7")):
            with self.assertRaises(ValueError):
                disk.install(root, version, signer, "other")
        hotfix = disk.install("C", 9, "key7", "key9")
        self.assertEqual(hotfix.previous, "A")
        self.assertEqual(hotfix.key, "key7")
        self.assertEqual(hotfix.pending_key, "key9")

    def test_poisoned_trial_key_cannot_brick_hotfix(self):
        # Trial B declares a poisoned/unheld successor key and crashes twice.
        # Because trusted_root_key rotates ONLY on durable confirm(), floor=8
        # still blocks downgrades while healthy key7 signs hotfix C cleanly.
        poisoned = Selection().install("B", 8, "key7", "poison-key8")
        self.assertEqual(poisoned.key, "key7")
        self.assertEqual(poisoned.pending_key, "poison-key8")
        disk = poisoned
        for _ in range(2):
            app = Launcher(disk)
            self.assertEqual(app.start({"A", "B"}, {"A", "B"}), "B")
            disk = app.disk
        fallback = Launcher(disk)
        self.assertEqual(fallback.start({"A", "B"}, {"A", "B"}), "A")
        # Poisoned unconfirmed key cannot sign hotfix; downgrades <= 8 stay blocked.
        for version, signer in ((8, "key7"), (9, "poison-key8")):
            with self.assertRaises(ValueError):
                disk.install("C", version, signer, "key9")
        # Healthy key7 installs hotfix C (v9); key rotates to key9 ONLY on confirm().
        hotfix = disk.install("C", 9, "key7", "key9")
        self.assertEqual((hotfix.key, hotfix.pending_key), ("key7", "key9"))
        recovery = Launcher(hotfix)
        self.assertEqual(recovery.start({"A", "C"}, {"A", "C"}), "C")
        self.assertTrue(recovery.confirm(recovery.lease, Presentation(recovery.lease, recovery.epoch)))
        self.assertEqual((recovery.disk.previous, recovery.disk.key, recovery.disk.pending_key),
                         ("C", "key9", None))
        with self.assertRaises(ValueError):
            recovery.disk.install("D", 10, "key7", "key10")
        self.assertEqual(recovery.disk.install("D", 10, "key9", "key10").pending_key, "key10")

    def test_stale_process_same_attempt_number_and_duplicate(self):
        app = Launcher(self.candidate)
        app.start({"A", "B"}, {"A", "B"})
        stale = app.lease
        with self.assertRaises(BlockingIOError):
            app.start({"A", "B"}, {"A", "B"})
        retry = Launcher(app.disk)
        retry.start({"A", "B"}, {"A", "B"})
        self.assertFalse(retry.confirm(stale, Presentation(stale, retry.epoch)))
        successor = Launcher(retry.disk.install("C", 9, "key7", "key9"))
        successor.start({"A", "C"}, {"A", "C"})
        self.assertFalse(successor.confirm(stale, Presentation(stale, successor.epoch)))
        current = successor.lease
        receipt = Presentation(current, successor.epoch)
        self.assertTrue(successor.confirm(current, receipt))
        self.assertFalse(successor.confirm(current, receipt))
        self.assertEqual(successor.disk.previous, "C")
        self.assertEqual(successor.disk.key, "key9")
        self.assertIsNone(successor.disk.pending_key)

    def test_only_a_live_frame_for_this_install_build_and_requested_world_can_confirm(self):
        app = Launcher(self.candidate)
        app.start({"B"}, {"B"}, request="new game")
        token = app.lease
        before = app.disk
        first = Presentation(token, app.epoch, request="new game")
        app.epoch += 1
        current = replace(first, epoch=app.epoch)
        for stale in (replace(before, incarnation="other"), replace(before, build="other")):
            app.disk = stale
            self.assertFalse(app.confirm(token, current))
            app.disk = before
            self.assertFalse(app.confirm(token, replace(current, attempt=stale.token())))
        for frame in (None, first, replace(current, request="continue"),
                      replace(current, dependencies_verified=False)):
            self.assertFalse(app.confirm(token, frame))
            self.assertEqual(app.disk, before)
        self.assertTrue(app.confirm(token, current))

    def test_private_incompatible_save_and_promotion_cut(self):
        app = Launcher(self.candidate)
        app.start({"A", "B"}, {"A", "B"})
        self.assertFalse(app.save("B-only"))
        self.assertEqual(app.private, "B-only")
        before = app.disk
        self.assertTrue(app.confirm(app.lease, Presentation(app.lease, app.epoch)))
        self.assertIsNone(app.private)
        after = app.disk
        # Power loss on either side of the strict promotion barrier.
        for disk in (before, after):
            restart = Launcher(disk)
            self.assertIsNone(restart.private)
            self.assertEqual(disk.slots, self.candidate.slots)
            self.assertEqual(restart.start({"A", "B"}, {"A", "B"}, True), "repair")
        retry = Launcher(before)
        retry.start({"A", "B"}, {"A", "B"})
        self.assertFalse(retry.save("B-only"))
        fallback = Launcher(retry.disk)
        self.assertEqual(fallback.start({"A"}, {"A"}), "A")
        self.assertEqual(fallback.disk.slots, self.candidate.slots)
        self.assertFalse(app.save("unvalidated B save"))
        self.assertEqual(app.start({"B"}, {"B"}), "B")  # fresh store validation
        self.assertTrue(app.save("revalidated B save"))
        app.disk = replace(app.disk, slots=("changed by another process", "newer"))
        self.assertFalse(app.save("stale transaction"))


if __name__ == "__main__":
    unittest.main()
