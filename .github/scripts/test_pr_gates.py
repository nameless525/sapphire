"""The gates a CI run takes, chosen on its change against `main` (M6 Z3): a stacked line's top takes them for what
the whole line changes, not only for what it changes over the pull request below it."""

from pathlib import Path
import subprocess
import tempfile
import unittest

import flash_lanes
import pr_gates


def git(repository: Path, *arguments: str) -> str:
    return subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", *arguments],
        cwd=repository, capture_output=True, text=True, check=True,
    ).stdout.strip()


def commit(repository: Path, path: str, text: str) -> None:
    file = repository / path
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text)
    git(repository, "add", path)
    git(repository, "commit", "-q", "-m", path)


class PrGatesTests(unittest.TestCase):
    def test_a_stacked_lines_top_takes_the_gates_for_the_line_below_it(self):
        with tempfile.TemporaryDirectory() as scratch:
            repository = Path(scratch)
            git(repository, "init", "-q", "-b", "main")
            commit(repository, "README.md", "a")
            # The line: its first pull request changes a shader, its top only the counts table and a golden.
            git(repository, "checkout", "-q", "-b", "first")
            commit(repository, "crates/sapphire_render/src/shaders/sky.wgsl", "lit")
            git(repository, "checkout", "-q", "-b", "top")
            commit(repository, "tests/counts/district-ci.txt", "rows")
            commit(repository, "tests/golden/sky with space.png", "png")
            # Against its own base, the pull request below, the top changes nothing a gate reads.
            own = pr_gates.changed_against("first", "top", repository)
            self.assertEqual(sorted(own), ["tests/counts/district-ci.txt", "tests/golden/sky with space.png"])
            self.assertFalse(pr_gates.warp("pull_request", own))
            self.assertEqual(flash_lanes.lanes("pull_request", own), [])
            # Against main, the line's shader is in its change, and both gates run.
            line = pr_gates.changed_against("main", "top", repository)
            self.assertIn("crates/sapphire_render/src/shaders/sky.wgsl", line)
            self.assertTrue(pr_gates.warp("pull_request", line))
            self.assertTrue(flash_lanes.lanes("pull_request", line))
            # Main moving on after the line branched isn't the line's change.
            git(repository, "checkout", "-q", "main")
            commit(repository, "crates/sapphire_world/src/lib.rs", "main's own")
            self.assertNotIn("crates/sapphire_world/src/lib.rs", pr_gates.changed_against("main", "top", repository))

    def test_warp_runs_for_what_its_suites_test_and_wgpu(self):
        for path in ("crates/sapphire_render/src/lib.rs", "crates/sapphire_world/src/sky.rs",
                     "crates/sapphire_debug/src/overlay.rs", "crates/sapphire_stage/src/frame.rs",
                     "apps/sapphire_sandbox/src/main.rs", "game/game_combat/src/cues.rs", "game/game_ui/src/hud.rs",
                     "content/shaders/x.wgsl", "Cargo.lock", "Cargo.toml", ".github/workflows/gpu-tests-warp.yml"):
            self.assertTrue(pr_gates.warp("pull_request", ["docs/a.md", path]), path)
        for path in ("docs/a.md", "tests/counts/district-ci.txt", "tools/sapphire_editor/src/lib.rs",
                     "crates/sapphire_audio/src/mixer.rs"):
            self.assertFalse(pr_gates.warp("pull_request", [path]), path)
        # On main WARP's own workflow runs on every push; ci.yml calls it on a pull request alone.
        self.assertFalse(pr_gates.warp("push", ["crates/sapphire_render/src/lib.rs"]))
        self.assertFalse(pr_gates.warp("schedule", ["crates/sapphire_render/src/lib.rs"]))


if __name__ == "__main__":
    unittest.main()
