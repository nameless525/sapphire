"""Which of exit test 6's flash lanes a CI run takes (M6 Z3): all of them on the nightly run and on a dispatch, the
default setting's on a pull request whose change against `main` can change what the fights put on screen, and none
on any other. `pr_gates.py` asks it, with WARP's choice, in ci.yml's `pr-gates` job.

The flash tests judge every frame of the arena's fights and the Lantern Ward's walk by WCAG 2.3.1 (`ci.yml`'s
`app-tests-flashes`). Until M6 Z3 they ran on the nightly run alone, so a change that made a flash landed first and
was seen the next morning: the garden's ultimate made 7 transitions a second, over the limit of 6, on `main` from
the nightly of 2026-12-12 (at a73ae4fcc) until N15 cured it, while every pull request's checks passed.

- **A pull request** whose change against `main` touches any path `NO_FRAME` doesn't hold takes the lanes marked
  `pr`: the default setting, which has the most transitions (the reduced setting thins them), over the scripted
  fight with the ultimate and the ward's whole walk in eight parts. The stress fight, the boss fight and the reduced
  setting stay nightly. `NO_FRAME` lists what can't change a judged frame, so a new crate or folder is judged.
- **The parts** split the ward's walk by its measured cost on lavapipe, not its seconds: the garden's fight and the
  court's cost a frame three to five times what the walk between them does. `WARD_PARTS` holds each setting's
  frames, from the two slowest nightlies' per-tick times (see its comment).
"""

from fnmatch import fnmatchcase

# What can't change a frame of the fights the flash lanes judge: documents, the golden images and count tables,
# CI's other workflows and scripts, the packaging and the crates and tools none of the lanes' builds reach (the
# sandbox, the game, the pipeline's cook, the testkit's analyser and xtask; `test_flash_lanes.py` holds the list to
# the workspace's dependency graph). `FRAME_KEEP` takes back what lies under one of these but does reach them.
NO_FRAME = (
    "*.md",
    "docs/*",
    "research_notes/*",
    "reports/*",
    "LICENSE*",
    ".gitignore",
    ".gitattributes",
    ".githooks/*",
    "rustfmt.toml",
    "clippy.toml",
    "deny.toml",
    "bench/*",
    # Groups of characters, which no build links yet (M7 I5). The graph test asks for this line to go the day one does.
    "crates/sapphire_interaction/*",
    # The packaging's files: `game_app`'s build reads `identity.toml` and `patch.toml`, and the sandbox includes
    # `identity.toml`, but only the bundle's id, name and patch host, which reach no judged frame. The graph test
    # sees crates only, so this one is held by that reading.
    "platform/*",
    "tests/golden/*",
    "tests/counts/*",
    ".github/*",
    "tools/sapphire_editor/*",
    "tools/sapphire_editor_script/*",
    "tools/sapphire_livelink_cli/*",
    "tools/sapphire_replay/*",
    "tools/sapphire_soundgen/*",
    "tools/sapphire_symbols/*",
    "tools/blender/*",
    "tools/figures/*",
    "tools/motion/*",
    "tools/patch_rehearsal/*",
    "tools/sounds/*",
)
FRAME_KEEP = (
    ".github/workflows/ci.yml",
    ".github/actions/*",
    ".github/scripts/flash_lanes.py",
    ".github/scripts/pr_gates.py",
    ".github/scripts/setup_rust.py",
    ".github/scripts/app_tests_bundle.py",
)

ARENA = "flashes"
WARD = "flashes_in_the_ward"
# The ward's walk, in frames (`flashes_in_the_ward.rs`'s `WALK_FRAMES`); the last part's end is past it.
WALK_FRAMES = 14_917
PAST_THE_WALK = 99_999
# Each setting's parts, the walk's frames each judges, from the nightlies 48919462010 and 49102044873: each part's
# drawn ticks timed from its log in 500-tick bins, the slower run's for each bin, plus about 5 minutes to set up and
# what the frames before a part cost unread (under a minute until frame 8,893, 16 to 21 from 11,117). Split so each
# part's estimate is under 75 minutes at the default setting (their sums 37 to 72) and 100 reduced (79 to 95), where
# the even parts' worst took 165 of 180 (the default's 2/4) and 175 (the reduced setting's 3/5). Those nightlies
# played the walk as it was before Jolt, 14,823 frames. For the one recorded since, 14,917, each boundary was moved to
# about the same place in the same fight, or in the walk between two. With a fight's frame at four of the walk's, no
# part comes to over 1.12 times what it was estimated at: 81 minutes and 107. No nightly has timed the new walk yet.
WARD_PARTS = {
    "default": (0, 4500, 6100, 7200, 8200, 10200, 11500, 13600),
    "reduced": (0, 5000, 6600, 7600, 10200),
}


def arena(flashes: str, fights: str, filters: str, pr: bool) -> dict:
    return {"flashes": flashes, "fights": fights, "test": ARENA, "filter": filters, "pr": pr}


def ward(flashes: str, pr: bool) -> list[dict]:
    starts = WARD_PARTS[flashes]
    ends = (*starts[1:], PAST_THE_WALK)
    return [
        {"flashes": flashes, "fights": f"the ward {index}/{len(starts)}", "test": WARD, "part": f"{start}..{end}",
         "pr": pr}
        for index, (start, end) in enumerate(zip(starts, ends), 1)
    ]


LANES = [
    arena("reduced", "the scripted fight and the ultimate",
          "the_scripted_fight_passes_wcag_2_3_1_with_flashes_reduced the_ultimate_passes_wcag_2_3_1_with_flashes_reduced",
          False),
    arena("default", "the scripted fight and the ultimate",
          "the_scripted_fight_passes_wcag_2_3_1_by_default the_ultimate_passes_wcag_2_3_1_by_default", True),
    arena("reduced", "the stress fight", "the_stress_fight_passes_wcag_2_3_1_with_flashes_reduced", False),
    arena("default", "the stress fight", "the_stress_fight_passes_wcag_2_3_1_by_default", False),
    arena("reduced", "the boss fight", "the_boss_fight_passes_wcag_2_3_1_with_flashes_reduced", False),
    arena("default", "the boss fight", "the_boss_fight_passes_wcag_2_3_1_by_default", False),
    *ward("default", True),
    *ward("reduced", False),
]


def can_change_a_frame(path: str) -> bool:
    """Whether a change to `path` can change what a judged fight puts on screen."""
    if any(fnmatchcase(path, pattern) for pattern in FRAME_KEEP):
        return True
    return not any(fnmatchcase(path, pattern) for pattern in NO_FRAME)


def touches_flashes(changed: list[str]) -> bool:
    """Whether any of `changed` can change what a judged fight puts on screen."""
    return any(can_change_a_frame(path) for path in changed)


def lanes(event: str, changed: list[str]) -> list[dict]:
    """The lanes a run for `event` takes, `changed` being its change's paths against `main`."""
    if event in ("schedule", "workflow_dispatch"):
        return LANES
    if event == "pull_request" and touches_flashes(changed):
        return [lane for lane in LANES if lane["pr"]]
    return []

