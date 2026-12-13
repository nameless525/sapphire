#!/usr/bin/env python3
"""The gated lanes a CI run takes (M6 Z3), chosen once, in ci.yml's `pr-gates` job, on what the run changes against
`main`: the flash lanes (`flash_lanes.py`) and WARP's GPU suites (`gpu-tests-warp.yml`, which ci.yml calls).

**Against `main`, not the pull request's base.** A line of stacked pull requests lands by its top, whose base is the
pull request below it, and the lower heads' runs are cancelled (git.md, `cancel-below.sh`). So the top's own diff is
often only counts tables and goldens while the line under it changed the renderer: read against its base, it would
take no gate on the run that lands the line. The job diffs the head against its merge base with `main`
(`git diff --name-only origin/main...<head>`, a blob-less clone, so the 300 files GitHub's `paths` filter and the
compare API read at most are no limit).

- **WARP** runs on a pull request whose change touches `WARP_PATHS`: the packages its shards test (the renderer, the
  RHI, the world, the overlay, the stage, the sandbox, combat and the game's interface), any shader, the workspace's
  manifests and lock file (wgpu is pinned there), and WARP's workflow and scripts. On `main` its own workflow runs on
  every push, as before.
- **The flash lanes** are `flash_lanes.lanes`'s.

`python3 pr_gates.py --event <event> [--against origin/main --head <sha> | --changed <file>]` prints
`lanes=<json>` and `warp=<true|false>` for `$GITHUB_OUTPUT`; `<file>` lists the changed paths, one a line. A run with
neither (a push, the nightly) changes nothing to choose by. A path may hold spaces: git's names are read
NUL-separated.
"""

import argparse
from fnmatch import fnmatchcase
import json
from pathlib import Path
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
    ".github/workflows/gpu-tests-warp.yml",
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


def warp(event: str, changed: list[str]) -> bool:
    """Whether a run for `event` changing `changed` against `main` takes WARP's GPU suites."""
    return event == "pull_request" and any(fnmatchcase(path, pattern) for path in changed for pattern in WARP_PATHS)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", required=True)
    parser.add_argument("--against", help="the ref the change is read against: origin/main")
    parser.add_argument("--head", help="the pull request's head commit")
    parser.add_argument("--changed", type=Path, help="instead, the change's paths, one a line")
    args = parser.parse_args()
    if args.against and args.head:
        changed = changed_against(args.against, args.head)
    elif args.changed:
        changed = [line for line in args.changed.read_text().splitlines() if line]
    else:
        changed = []
    chosen = flash_lanes.lanes(args.event, changed)
    takes_warp = warp(args.event, changed)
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
