"""CI's golden shards deal every scene exactly once, as the testkit deals them, and fit their jobs (M6 X7).

`golden_shards.py` mirrors `split` in `tools/sapphire_testkit/src/scenes.rs`; the Rust test
`split_deals_costliest_first_to_the_lightest_shard` holds the same costs to the same slices, so the two can't
drift apart unseen.
"""

from pathlib import Path
import re
import tempfile
import unittest

import golden_shards

ROOT = Path(__file__).resolve().parents[2]
RUNNER = ROOT / "tools/sapphire_testkit/src/scenes.rs"

DOCUMENT = """(
    data: (
        bases: {},
        scenes: [
            (
                name: "slow",
                args: ["--tier", "desktop-high"],
                ci_seconds: (lavapipe: 50.0, warp: 9.0),
            ),
            // A comment between blocks.
            (
                name: "quick",
                ci_seconds: (lavapipe: 2.5, warp: 1.0),
            ),
            (
                name: "phone",
                cook: mobile,
            ),
            (
                name: "new",
            ),
            (
                name: "middling",
                ci_seconds: (lavapipe: 20.0, warp: 30.0),
            ),
        ],
    ),
)
"""


def shards_of(scene_costs, count):
    """Each shard's positions, in the list's order."""
    held = [[] for _ in range(count)]
    for position, shard in enumerate(golden_shards.split(scene_costs, count)):
        held[shard].append(position)
    return held


class SplitTest(unittest.TestCase):
    def test_deals_as_the_testkit_does(self):
        # The same costs and slices as the testkit's `split_deals_costliest_first_to_the_lightest_shard`.
        self.assertEqual(golden_shards.split([30, 10, 50, 10, 20, 20, 40, 5], 3), [2, 0, 0, 2, 2, 1, 1, 0])
        self.assertEqual(golden_shards.split([1, 1, 1, 1, 1], 2), [0, 1, 0, 1, 0])

    def test_the_rust_test_holds_the_same_slices(self):
        source = RUNNER.read_text()
        self.assertIn("split(&[30, 10, 50, 10, 20, 20, 40, 5], 3), [2, 0, 0, 2, 2, 1, 1, 0]", source)
        self.assertIn("split(&[1, 1, 1, 1, 1], 2), [0, 1, 0, 1, 0]", source)

    def test_is_the_same_on_every_call(self):
        scene_costs = [(position * 7919) % 613 for position in range(500)]
        self.assertEqual(golden_shards.split(scene_costs, 14), golden_shards.split(list(scene_costs), 14))

    def test_headroom_deals_new_scenes_at_the_costliest(self):
        # Four more 50s, dealt into two shards with 50, 30 and 20: 50+50+50 and 50+50+30+20.
        self.assertEqual(golden_shards.busiest_with_headroom([50, 30, 20], 0, 2), 150)
        # Untimed scenes within the headroom count once: two untimed are two of the four.
        self.assertEqual(golden_shards.busiest_with_headroom([50, 30, 20], 2, 2), 150)
        # Past it, each counts: six more 50s, 50 * 4 and 50 * 3 + 30 + 20.
        self.assertEqual(golden_shards.busiest_with_headroom([50, 30, 20], 6, 2), 200)

    def test_no_shard_count_below_one(self):
        with self.assertRaises(ValueError):
            golden_shards.split([1], 0)


class DocumentTest(unittest.TestCase):
    def test_reads_names_times_and_the_mobile_cook(self):
        read = golden_shards.scenes(DOCUMENT)
        self.assertEqual([scene.name for scene in read], ["slow", "quick", "phone", "new", "middling"])
        self.assertEqual(read[0].seconds, {"vulkan-lavapipe": 50.0, "dx12-warp": 9.0})
        self.assertIsNone(read[3].seconds)
        self.assertEqual([scene.name for scene in golden_shards.dealt(read)], ["slow", "quick", "new", "middling"])

    def test_an_untimed_scene_costs_the_costliest(self):
        dealt = golden_shards.dealt(golden_shards.scenes(DOCUMENT))
        self.assertEqual(golden_shards.costs(dealt, "vulkan-lavapipe"), [500, 25, 500, 200])
        self.assertEqual(golden_shards.costs(dealt, "dx12-warp"), [90, 10, 300, 300])

    def test_rewrite_moves_one_familys_times_alone(self):
        rewritten = golden_shards.rewrite(DOCUMENT, "vulkan-lavapipe", {"slow": 41.25, "middling": 20.0})
        self.assertIn("ci_seconds: (lavapipe: 41.2, warp: 9.0)", rewritten)
        self.assertIn("ci_seconds: (lavapipe: 20.0, warp: 30.0)", rewritten)
        self.assertEqual(rewritten.replace("lavapipe: 41.2", "lavapipe: 50.0"), DOCUMENT)
        self.assertIn("lavapipe: 50.0, warp: 7.5", golden_shards.rewrite(DOCUMENT, "dx12-warp", {"slow": 7.5}))


class ShippedDealTest(unittest.TestCase):
    """The shipped document as CI deals it."""

    @classmethod
    def setUpClass(cls):
        cls.scenes = golden_shards.scenes(golden_shards.SCENES.read_text())
        cls.dealt = golden_shards.dealt(cls.scenes)
        cls.jobs = golden_shards.golden_jobs(golden_shards.WORKFLOW.read_text())

    def test_the_document_reads_whole(self):
        names = [scene.name for scene in self.scenes]
        self.assertEqual(len(names), len(set(names)), "a scene named twice")
        self.assertEqual(len(names), len(re.findall(r'^ {16}name: "', golden_shards.SCENES.read_text(), re.M)))
        self.assertTrue(all(scene.seconds is None for scene in self.scenes if scene.mobile))

    def test_both_families_have_a_golden_job(self):
        self.assertEqual(sorted(job.family for job in self.jobs), sorted(golden_shards.FAMILIES))

    def test_every_scene_runs_exactly_once_at_each_ci_count(self):
        names = [scene.name for scene in self.dealt]
        for job in self.jobs:
            with self.subTest(family=job.family, shards=job.shards):
                held = shards_of(golden_shards.costs(self.dealt, job.family), job.shards)
                self.assertTrue(all(held), "an empty shard")
                ran = [names[position] for shard in held for position in shard]
                self.assertEqual(sorted(ran), sorted(names), "every scene once")
                self.assertEqual(len(ran), len(set(ran)))

    def test_each_ci_count_is_one_the_testkit_tests(self):
        counts = re.search(r"const SHARD_COUNTS: \[usize; \d+\] = \[([\d, ]+)\];", RUNNER.read_text())
        self.assertIsNotNone(counts)
        tested = {int(count) for count in counts.group(1).split(",")}
        for job in self.jobs:
            self.assertIn(job.shards, tested, f"{job.family}'s {job.shards} shards: add the count to SHARD_COUNTS")

    def test_the_busiest_shard_fits_its_job_on_the_slowest_runner(self):
        """Runners draw up to 1.7 times the table (`goldens.md`): a table that has outgrown its shards fails here, not as a
        job cancelled at its limit with scenes undrawn. It's reckoned with room for `HEADROOM_SCENES` (four) new goldens
        dealt in untimed, each at the family's costliest scene, so a PR adding up to four scenes untimed doesn't fail Lint
        for a job it never ran; when this fails, add shards to the job (and to `SHARD_COUNTS`)."""
        for job in self.jobs:
            with self.subTest(family=job.family):
                timed = [round(scene.seconds[job.family] * 10) for scene in self.dealt if scene.seconds]
                untimed = sum(1 for scene in self.dealt if not scene.seconds)
                worst = golden_shards.busiest_with_headroom(timed, untimed, job.shards) / 600
                self.assertLessEqual(
                    worst * golden_shards.SLOWEST_RUNNER,
                    job.timeout_minutes,
                    f"{job.family}: {worst:.1f} minutes in the busiest shard with {golden_shards.HEADROOM_SCENES} new "
                    "scenes; add shards",
                )


class WorkflowTest(unittest.TestCase):
    JOB = """jobs:
  golden-linux:
    name: Golden images (vulkan-lavapipe ${{ matrix.shard }}/3)
    strategy:
      matrix:
        shard: [1, 2, 3]
    timeout-minutes: 45
    steps:
      - uses: ./.github/actions/golden-capture
        with:
          shards: '3'
      - uses: actions/upload-artifact
        with:
          name: golden-vulkan-lavapipe-${{ matrix.shard }}of3
  next-job:
    name: Golden images (metal ${{ matrix.shard }}/2)
"""

    def test_reads_a_golden_job(self):
        self.assertEqual(golden_shards.golden_jobs(self.JOB), [golden_shards.GoldenJob("vulkan-lavapipe", 3, 45)])

    def test_a_count_named_one_way_and_listed_another_fails(self):
        for wrong in ("shard: [1, 2]", "shards: '4'", "of4"):
            right = {"shard: [1, 2]": "shard: [1, 2, 3]", "shards: '4'": "shards: '3'", "of4": "of3"}[wrong]
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                golden_shards.golden_jobs(self.JOB.replace(right, wrong))


class RefreshTest(unittest.TestCase):
    TABLE = {"a": 10.0, "b": 20.0, "c": 30.0, "d": 1.0}

    @staticmethod
    def log(rows):
        return "\n".join(
            f"2026-12-20T10:00:00.0Z ok       {name} [vulkan-lavapipe] {seconds} s: mean 0.0001 (≤ 0.01)"
            for name, seconds in rows
        )

    def test_reads_a_jobs_log(self):
        text = self.log([("a", 12.5)]) + "\n2026-12-20T10:00:01Z failed   b [vulkan-lavapipe] 3.0 s: mean 0.2\n"
        text += "2026-12-20T10:00:02Z ok       c [dx12-warp] 4.0 s: mean 0.0\n"
        self.assertEqual(golden_shards.read_log(text, "vulkan-lavapipe"), [("a", 12.5), ("b", 3.0)])

    def test_a_runners_speed_comes_out_of_its_scenes_times(self):
        # A runner 1.5 times the table on every scene: the refresh gives back the table, whatever runner a scene fell on.
        slow = [[("a", 15.0), ("b", 30.0)], [("c", 45.0), ("d", 1.5)]]
        fast = [[("a", 8.0), ("c", 24.0)], [("b", 16.0), ("d", 0.8)]]
        times = golden_shards.refreshed([slow, fast, slow], self.TABLE)
        self.assertEqual(times, self.TABLE)

    def test_a_scene_that_got_costlier_moves_alone(self):
        run = [[("a", 10.0), ("b", 20.0), ("c", 60.0), ("d", 1.0)]]
        times = golden_shards.refreshed([run, run, run], self.TABLE)
        self.assertEqual(times, {"a": 10.0, "b": 20.0, "c": 60.0, "d": 1.0})

    def test_a_refresh_takes_three_runs(self):
        run = [[("a", 10.0)]]
        with self.assertRaises(ValueError):
            golden_shards.refreshed([run, run], self.TABLE)

    def test_reads_a_runs_logs_in_shard_order(self):
        with tempfile.TemporaryDirectory() as directory:
            for shard, name in ((10, "b"), (2, "a")):
                (Path(directory) / f"shard{shard}.log").write_text(self.log([(name, 1.0)]))
            (Path(directory) / "shard3.log").write_text("no scene here\n")
            self.assertEqual(golden_shards.read_run(Path(directory), "vulkan-lavapipe"), [[("a", 1.0)], [("b", 1.0)]])


if __name__ == "__main__":
    unittest.main()
