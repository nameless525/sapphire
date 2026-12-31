#!/usr/bin/env python3
"""The gated lanes a CI run takes (M6 Z3), chosen once, in ci.yml's `pr-gates` job, on what the run changes against
`main`: the flash lanes (`flash_lanes.py`) and WARP's GPU suites (`gpu-tests-warp.yml`, which ci.yml calls).

**Against `main`, not the pull request's base.** A line of stacked pull requests lands by its top, whose base is the
pull request below it, and the lower heads' runs are cancelled. So the top's own diff is
often only counts tables and goldens while the line under it changed the renderer: read against its base, it would
take no gate on the run that lands the line. The job diffs the head against its merge base with `main`
(`git diff --name-only origin/main...<head>`, a blob-less clone, so the 300 files GitHub's `paths` filter and the
compare API read at most are no limit).

- **WARP** runs on a pull request whose change touches `WARP_PATHS`: the packages its shards test (the renderer, the
  RHI, the world, the overlay, the stage, the sandbox, combat and the game's interface), any shader, the workspace's
  manifests and lock file (wgpu is pinned there), our copy of wgpu-hal, and WARP's workflow and scripts. On `main`
  its own workflow runs on every push, as before.
- **The flash lanes** are `flash_lanes.lanes`'s.
- **Dependabot's weekly actions bump takes neither** (`actions_bump`, M6 line 50): its branch is
  `dependabot/github_actions/…`, it changes only files in `.github/workflows` and `.github/actions`, and every line
  it changes there is a `uses:` pinned to a commit (`git diff -U0`, whose blobs the clone fetches then, for those
  files alone). A hand edit pushed to its branch, or a run that gave only the paths, takes the gates as usual.
  Both gates would take it, as ci.yml and the actions are `flash_lanes.FRAME_KEEP` and the setup action is in
  `WARP_PATHS`, at about 620 to 850 runner-minutes a week, for nothing either gate can see: a pin can't change a
  frame, and every action the flash lanes and WARP's workflow use (checkout, the Rust cache, the artifacts' upload and
  download, the repository's own setup and lavapipe actions) runs in the pull request's other jobs, on Linux, macOS
  and Windows. After it lands, WARP runs on `main`'s push and every flash lane on the nightly.

`python3 pr_gates.py --event <event> [--against origin/main --head <sha> | --changed <file>] [--head-ref <branch>]`
prints `lanes=<json>` and `warp=<true|false>` for `$GITHUB_OUTPUT`; `<file>` lists the changed paths, one a line,
and `<branch>` is the pull request's head branch (a listing holds no lines, so it never reads as the actions bump). A run with neither (a push, the nightly) changes nothing to choose
by. A path may hold spaces: git's names are read NUL-separated.
"""

import argparse
from collections.abc import Callable
from fnmatch import fnmatchcase
from functools import partial
import json
from pathlib import Path
import re
import subprocess
import sys

import flash_lanes

# The packages WARP's shards test, not everything they link: `sapphire_look`, `sapphire_vfx`, `sapphire_text`,
# `sapphire_ui` and about 40 more are left out, since lavapipe runs the same suites on every pull request and a
# D3D12-only break comes from a shader, the renderer, the RHI or wgpu, which are all in. Not a complete list.
WARP_PATHS = (
    "crates/sapphire_render/*",
    "crates/sapphire_rhi/*",
    "crates/sapphire_world/*",
    "crates/sapphire_debug/*",
    "crates/sapphire_stage/*",
    "apps/sapphire_sandbox/*",
    "game/game_combat/*",
    "game/game_ui/*",
    "*.wgsl",
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/*",
    "rust-toolchain.toml",
    "third_party/wgpu-hal/*",
    ".github/workflows/ci.yml",
    ".github/workflows/gpu-tests-warp.yml",
    ".github/scripts/setup_rust.py",
    ".github/scripts/gpu_test_shards.py",
    ".github/scripts/app_tests_bundle.py",
    ".github/scripts/pr_gates.py",
    ".github/actions/setup-rust/*",
)


def changed_against(main: str, head: str, cwd: Path | None = None) -> list[str]:
    """The paths `head` changes since its merge base with `main`: what a stacked line's top changes with every pull
    request under it, where the pull request's own diff is against the one below."""
    result = subprocess.run(
        ["git", "diff", "--name-only", "-z", "--no-renames", f"{main}...{head}"],
        cwd=cwd, capture_output=True, text=True, check=True,
    )
    return [path for path in result.stdout.split("\0") if path]


def changed_lines(main: str, head: str, cwd: Path | None = None) -> list[str]:
    """The lines `head` adds or removes since its merge base with `main`, each with its `+` or `-`, a binary file's
    as text: what the actions bump must hold to nothing but its pins. Split at line feeds alone, so a carriage return
    stays in its line, where no pin matches it."""
    result = subprocess.run(
        ["git", "diff", "-U0", "--text", "--no-renames", "--no-color", f"{main}...{head}"],
        cwd=cwd, capture_output=True, check=True,
    )
    lines, in_hunk = [], False
    for line in result.stdout.decode("utf-8", errors="replace").split("\n"):
        if line.startswith("diff --git "):
            in_hunk = False
        elif line.startswith("@@"):
            in_hunk = True
        elif in_hunk and line[:1] in ("+", "-"):
            lines.append(line)
    return lines


def packages(changed: list[str]) -> bool:
    """Packaging inputs are exact file names or directory trees ending in /**."""
    paths = Path(__file__).with_name("package_inputs.txt").read_text().splitlines()
    return any(fnmatchcase(path, pattern) for path in changed for pattern in paths)


def warp(event: str, changed: list[str]) -> bool:
    """Whether a run for `event` changing `changed` against `main` takes WARP's GPU suites."""
    return event == "pull_request" and any(fnmatchcase(path, pattern) for path in changed for pattern in WARP_PATHS)


# Dependabot's branches for the `github-actions` ecosystem (`.github/dependabot.yml`), and what its bumps edit.
ACTIONS_BUMP_BRANCH = "dependabot/github_actions/"
ACTIONS_BUMP_PATHS = (".github/workflows/*", ".github/actions/*")
# A step's action, pinned to a commit, with the version Dependabot writes after it: spaces, never another blank.
ACTIONS_BUMP_LINE = re.compile(r" *(- +)?uses: \S+@[0-9a-f]{40}( #[^\r\n]*)?")


def actions_bump(head_ref: str, changed: list[str], lines: Callable[[], list[str]]) -> bool:
    """Whether a pull request from `head_ref` changing `changed` is Dependabot's actions bump and nothing else: every
    line `lines()` gives (as `changed_lines`'s, read only for such a branch and paths) a pinned `uses:`. Any other
    branch, a path outside the workflows and actions, or any other line on Dependabot's takes the gates as usual."""
    if not (
        head_ref.startswith(ACTIONS_BUMP_BRANCH)
        and bool(changed)
        and all(any(fnmatchcase(path, pattern) for pattern in ACTIONS_BUMP_PATHS) for path in changed)
    ):
        return False
    edited = lines()
    return bool(edited) and all(ACTIONS_BUMP_LINE.fullmatch(line[1:]) for line in edited)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", required=True)
    parser.add_argument("--packages", action="store_true", help="only choose the Packages workflow")
    parser.add_argument("--against", help="the ref the change is read against: origin/main")
    parser.add_argument("--head", help="the pull request's head commit")
    parser.add_argument("--changed", type=Path, help="instead, the change's paths, one a line")
    parser.add_argument("--head-ref", default="", help="the pull request's head branch")
    args = parser.parse_args()
    if args.against and args.head:
        changed = changed_against(args.against, args.head)
        lines = partial(changed_lines, args.against, args.head)
    elif args.changed:
        changed, lines = [line for line in args.changed.read_text().splitlines() if line], list
    else:
        changed, lines = [], list
    if args.packages:
        print(f"packages={json.dumps(packages(changed))}")
        return 0
    if actions_bump(args.head_ref, changed, lines):
        chosen, takes_warp = [], False
    else:
        chosen, takes_warp = flash_lanes.lanes(args.event, changed), warp(args.event, changed)
    print(f"lanes={json.dumps(chosen)}")
    print(f"warp={json.dumps(takes_warp)}")
    print(
        f"{len(chosen)} flash lane(s), WARP {'on' if takes_warp else 'off'}, for a {args.event} run changing "
        f"{len(changed)} path(s) against main",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
