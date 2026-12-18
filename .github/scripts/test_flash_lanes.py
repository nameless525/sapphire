"""The flash lanes CI takes (M6 Z3): all of them nightly, the default setting's on a pull request whose change
against `main` can change a judged fight's frames, and none otherwise."""

import json
from pathlib import Path
import tomllib
import unittest

import flash_lanes

ROOT = Path(__file__).resolve().parents[2]
# What the flash lanes build: the sandbox and the game they judge, the cook and xtask that make their content, and
# the testkit's analyser.
BUILT = ("sapphire_sandbox", "game_app", "sapphire_pipeline", "sapphire_testkit", "xtask")


def workspace() -> dict[str, tuple[str, set[str]]]:
    """Each workspace package's directory and the names of what it depends on, dev and build dependencies too."""
    root = tomllib.loads((ROOT / "Cargo.toml").read_text())
    packages = {}
    for pattern in root["workspace"]["members"]:
        for directory in ROOT.glob(pattern):
            if not (directory / "Cargo.toml").is_file():
                continue
            manifest = tomllib.loads((directory / "Cargo.toml").read_text())
            sections = [manifest, *manifest.get("target", {}).values()]
            needs = {
                name for section in sections
                for key in ("dependencies", "dev-dependencies", "build-dependencies")
                for name in section.get(key, {})
            }
            packages[manifest["package"]["name"]] = (directory.relative_to(ROOT).as_posix(), needs)
    return packages


class FlashLanesTests(unittest.TestCase):
    def test_a_pull_request_that_can_change_the_fights_takes_the_default_settings_lanes(self):
        for path in ("crates/sapphire_world/default_screen_effects.ron", "content/cues/hero.cue.ron",
                     "crates/sapphire_render/src/post/glare.rs", "game/game_combat/src/cues.rs",
                     "crates/sapphire_livelink/src/device.rs",
                     # What the review found the old list missed: hit timing, the backend, wgpu's pin, Mesa's version.
                     "crates/sapphire_gameplay/src/hit.rs", "crates/sapphire_rhi/src/lib.rs", "Cargo.lock",
                     ".github/actions/lavapipe/action.yml", ".github/workflows/ci.yml",
                     ".github/scripts/setup_rust.py",
                     # A crate nobody listed is judged.
                     "crates/sapphire_new/src/lib.rs"):
            chosen = flash_lanes.lanes("pull_request", ["docs/m6-plan.md", path])
            self.assertTrue(chosen, path)
            self.assertEqual({lane["flashes"] for lane in chosen}, {"default"}, path)
        ward = [lane for lane in chosen if lane["test"] == flash_lanes.WARD]
        self.assertEqual(len(ward), len(flash_lanes.WARD_PARTS["default"]), "the ward's whole walk, every part")

    def test_a_pull_request_that_cant_change_them_takes_none(self):
        for paths in (["docs/m6-plan.md", "AGENTS.md"], ["tools/sapphire_editor/src/lib.rs"],
                      ["tools/sapphire_livelink_cli/src/main.rs", "tools/sapphire_livelink_cli/tests/loopback.rs"],
                      ["tests/counts/district-ci.txt", "tests/golden/sky.metal.png"],
                      [".github/workflows/gpu-tests-warp.yml", ".github/scripts/test_flash_lanes.py"],
                      ["tools/sapphire_symbols/src/main.rs", "platform/ios/Info.plist"]):
            self.assertEqual(flash_lanes.lanes("pull_request", paths), [], paths)
        self.assertEqual(flash_lanes.lanes("push", ["content/cues/hero.cue.ron"]), [])

    def test_no_crate_left_out_is_one_the_lanes_build(self):
        packages = workspace()
        reached, todo = set(), list(BUILT)
        while todo:
            name = todo.pop()
            if name in reached or name not in packages:
                continue
            reached.add(name)
            todo.extend(packages[name][1])
        for name in reached:
            sample = f"{packages[name][0]}/src/lib.rs"
            self.assertTrue(flash_lanes.can_change_a_frame(sample), f"{name} is built into the lanes")
        left_out = [name for name, (directory, _) in packages.items() if name not in reached]
        self.assertTrue(left_out, "every crate is built into the lanes: then NO_FRAME's crates are stale")
        for name in left_out:
            self.assertFalse(flash_lanes.can_change_a_frame(f"{packages[name][0]}/src/lib.rs"), name)

    def test_the_nightly_takes_every_lane_and_each_settings_parts_cover_the_walk(self):
        every = flash_lanes.lanes("schedule", [])
        self.assertEqual(every, flash_lanes.lanes("workflow_dispatch", []))
        self.assertTrue(all(lane in every for lane in flash_lanes.lanes("pull_request", ["game/x.rs"])))
        for setting in ("default", "reduced"):
            parts = [lane["part"] for lane in every if lane["test"] == flash_lanes.WARD and lane["flashes"] == setting]
            spans = [tuple(map(int, part.split(".."))) for part in parts]
            self.assertEqual(spans[0][0], 0, setting)
            self.assertGreater(spans[-1][1], flash_lanes.WALK_FRAMES, setting)
            for (_, end), (start, _) in zip(spans, spans[1:]):
                self.assertEqual(end, start, f"{setting}: the parts meet")
            # A second at least, as the test asks of a part.
            self.assertTrue(all(start + 60 <= end for start, end in spans), setting)
        arena = [lane for lane in every if lane["test"] == flash_lanes.ARENA]
        for lane in arena:
            setting = "by_default" if lane["flashes"] == "default" else "with_flashes_reduced"
            self.assertTrue(all(name.endswith(setting) for name in lane["filter"].split()), lane)
        # The matrix's names are unique, as each job's check name is.
        names = [(lane["flashes"], lane["fights"]) for lane in every]
        self.assertEqual(len(names), len(set(names)))
        json.dumps(every)


if __name__ == "__main__":
    unittest.main()
