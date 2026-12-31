"""The gates a CI run takes, chosen on its change against `main` (M6 Z3): a stacked line's top takes them for what
the whole line changes, not only for what it changes over the pull request below it."""

from pathlib import Path
import subprocess
import sys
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


# Two commits for an action's pin, before and after a bump.
OLD, NEW = "1" * 40, "3d3c42e5aac5ba805825da76410c181273ba90b1"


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

    def test_packages_include_the_lower_change_and_the_forced_cooker_header(self):
        with tempfile.TemporaryDirectory() as scratch:
            repo = Path(scratch)
            git(repo, "init", "-q", "-b", "main")
            commit(repo, "README.md", "a")
            git(repo, "checkout", "-q", "-b", "first")
            commit(repo, "platform/identity.toml", "b")
            git(repo, "checkout", "-q", "-b", "top")
            commit(repo, "tests/counts/district-ci.txt", "rows")
            self.assertFalse(pr_gates.packages(pr_gates.changed_against("first", "top", repo)))
            self.assertTrue(pr_gates.packages(pr_gates.changed_against("main", "top", repo)))
        self.assertTrue(pr_gates.packages(["other"] * 301 + ["tools/sapphire_pipeline/compat/gcc10_avx2.h"]))

    def test_warp_runs_for_what_its_suites_test_and_wgpu(self):
        for path in ("crates/sapphire_render/src/lib.rs", "crates/sapphire_world/src/sky.rs",
                     "crates/sapphire_debug/src/overlay.rs", "crates/sapphire_stage/src/frame.rs",
                     "apps/sapphire_sandbox/src/main.rs", "game/game_combat/src/cues.rs", "game/game_ui/src/hud.rs",
                     ".github/scripts/setup_rust.py", ".github/workflows/ci.yml",
                     "content/shaders/x.wgsl", "Cargo.lock", "Cargo.toml", ".github/workflows/gpu-tests-warp.yml",
                     "third_party/wgpu-hal/src/dx12/device.rs"):
            self.assertTrue(pr_gates.warp("pull_request", ["docs/a.md", path]), path)
        for path in ("docs/a.md", "tests/counts/district-ci.txt", "tools/sapphire_editor/src/lib.rs",
                     "crates/sapphire_audio/src/mixer.rs"):
            self.assertFalse(pr_gates.warp("pull_request", [path]), path)
        # On main WARP's own workflow runs on every push; ci.yml calls it on a pull request alone.
        self.assertFalse(pr_gates.warp("push", ["crates/sapphire_render/src/lib.rs"]))
        self.assertFalse(pr_gates.warp("schedule", ["crates/sapphire_render/src/lib.rs"]))

    def test_dependabots_actions_bump_takes_neither_gate(self):
        bump = [".github/workflows/ci.yml", ".github/workflows/gpu-tests-warp.yml",
                ".github/actions/setup-rust/action.yml"]
        pins = [f"-      - uses: actions/checkout@{OLD} # v7.0.0", f"+      - uses: actions/checkout@{NEW} # v7.0.1",
                f"-        uses: Swatinem/rust-cache@{OLD}", f"+        uses: Swatinem/rust-cache@{NEW} # v2.9.3"]
        branch = "dependabot/github_actions/actions-0123abcd"
        # Alone, both gates would take it.
        self.assertTrue(pr_gates.warp("pull_request", bump))
        self.assertTrue(flash_lanes.lanes("pull_request", bump))
        self.assertTrue(pr_gates.actions_bump(branch, bump, lambda: pins))
        # Another branch editing the same files, or the bump with any other path in it, takes them as usual, and
        # neither reads the lines.
        def unread() -> list[str]:
            self.fail("read the lines")
        self.assertFalse(pr_gates.actions_bump("fix-the-workflow", bump, unread))
        self.assertFalse(pr_gates.actions_bump("dependabot/cargo/wgpu-29", bump, unread))
        self.assertFalse(pr_gates.actions_bump(branch, [*bump, "crates/sapphire_render/src/lib.rs"], unread))
        self.assertFalse(pr_gates.actions_bump(branch, [], unread))
        # So does any line but a pin: a step's other key, a local action, a tag or a short commit, a pin with more
        # after it, a carriage return hiding a second line, or no lines to read (a listing of paths).
        for line in ("+        run: cargo test", "+      - uses: ./.github/actions/setup-rust",
                     "+      - uses: actions/checkout@v7", "+      - uses: actions/checkout@3d3c42e",
                     f"+      - uses: actions/checkout@{NEW} with:", f"+      - uses: actions/checkout@{NEW}\r  run: x",
                     f"+      - uses: actions/checkout@{NEW} #\r  run: x"):
            self.assertFalse(pr_gates.actions_bump(branch, bump, lambda: [*pins, line]), line)
        self.assertFalse(pr_gates.actions_bump(branch, bump, list))
        lanes, warp = self.listed(bump, branch)
        self.assertNotEqual(lanes, "lanes=[]")
        self.assertEqual(warp, "warp=true")

    def test_a_hand_edit_on_dependabots_branch_takes_the_gates(self):
        with tempfile.TemporaryDirectory() as scratch:
            repository = Path(scratch)
            git(repository, "init", "-q", "-b", "main")
            workflow = "  steps:\n      - uses: actions/checkout@{} # v7\n        with:\n          fetch-depth: 1\n"
            # The bump's two workflows: ci.yml would take the flash lanes, WARP's own workflow WARP.
            files = (".github/workflows/ci.yml", ".github/workflows/gpu-tests-warp.yml")
            for file in files:
                commit(repository, file, workflow.format(OLD))
            branch = "dependabot/github_actions/actions-0123abcd"
            git(repository, "checkout", "-q", "-b", branch)
            for file in files:
                commit(repository, file, workflow.format(NEW))
            lines = pr_gates.changed_lines("main", branch, repository)
            self.assertEqual(lines, [f"-      - uses: actions/checkout@{OLD} # v7",
                                     f"+      - uses: actions/checkout@{NEW} # v7"] * 2)
            self.assertEqual(self.diffed(repository, branch), ["lanes=[]", "warp=false"])
            # A commit pushed to its branch by hand, on a file the bump changed.
            commit(repository, files[1], workflow.format(NEW).replace("depth: 1", "depth: 0"))
            lanes, warp = self.diffed(repository, branch)
            self.assertNotEqual(lanes, "lanes=[]")
            self.assertEqual(warp, "warp=true")

    def listed(self, changed: list[str], head_ref: str) -> list[str]:
        """The two lines the CLI prints for ci.yml's `if:`s to compare, for a pull request whose paths alone are
        given."""
        with tempfile.TemporaryDirectory() as scratch:
            listing = Path(scratch) / "changed.txt"
            listing.write_text("\n".join(changed) + "\n")
            return self.run_cli(["--changed", str(listing), "--head-ref", head_ref])

    def diffed(self, repository: Path, head_ref: str) -> list[str]:
        """As `listed`, for a pull request read against `main` in `repository`, as ci.yml runs it."""
        return self.run_cli(["--against", "main", "--head", head_ref, "--head-ref", head_ref], repository)

    def run_cli(self, arguments: list[str], cwd: Path | None = None) -> list[str]:
        script = Path(__file__).with_name("pr_gates.py").resolve()
        printed = subprocess.run(
            [sys.executable, str(script), "--event", "pull_request", *arguments],
            cwd=cwd, capture_output=True, text=True, check=True,
        ).stdout
        return printed.splitlines()

if __name__ == "__main__":
    unittest.main()
