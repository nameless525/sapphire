#!/usr/bin/env python3
"""How CI's golden shards are dealt, and the CI times they are dealt by (M6 X7).

`sapphire_testkit golden --shard <index>/<count>` deals a family's scenes by each one's `ci_seconds` in
`tests/golden/scenes.ron` (`split` in `tools/sapphire_testkit/src/scenes.rs`): costliest first, each to the
shard with the least so far, every shard keeping the list's order, and the mobile cook's scenes, which only Metal
draws, out of the deal. This mirrors that deal so the workflow's shard counts can be checked against the table
without a build, and keeps the table's times current:

- `report` prints each shard's share of the table at the counts given (CI's own by default), and, given the
  golden jobs' logs of CI runs, what each shard took there, its runner's speed against the table, and the deal
  the logs' times would make.
- `refresh` rewrites one family's times from the logs of at least three runs: each scene's median over the runs of
  its time divided by its shard's runner speed, the median over the shard's scenes of their time over their
  table time. Lavapipe's and WARP's runners differ by up to 1.7 times, the same for every scene a runner draws
  (`goldens.md`), so a raw median takes a scene's cost from whichever runners it fell on; divided by its runner's
  speed it keeps the table's scale and only the scenes' costs against each other move.

A job's log is `gh api --allow-escape-sequences repos/<owner>/<repo>/actions/jobs/<id>/logs`, kept as one file a
shard; the runner prints one `ok|failed <scene> [<family>] <seconds> s` line a scene.
"""

import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import statistics
import sys

ROOT = Path(__file__).resolve().parents[2]
SCENES = ROOT / "tests/golden/scenes.ron"
WORKFLOW = ROOT / ".github/workflows/ci.yml"
FAMILIES = ("vulkan-lavapipe", "dx12-warp")
# Runners draw up to this many times the table (`goldens.md`): a shard's share of it times this must fit its job.
SLOWEST_RUNNER = 1.7
# A runner's speed is read from the scenes the table times at this many seconds or more, whose start costs less.
SPEED_FLOOR = 5.0
# A refresh needs this many runs, since one runner's scenes vary too much (the document's header).
LEAST_RUNS = 3
# New goldens a job's shards must have room for: each comes in untimed, costing the family's costliest scene, until the
# commit that takes its CI images takes its times (the document's header).
HEADROOM_SCENES = 4

SCENE_OPEN = re.compile(r"^ {12}\($", re.M)
NAME = re.compile(r'^\s*name: "([^"]+)",', re.M)
CI_SECONDS = re.compile(r"ci_seconds: \(lavapipe: ([\d.]+), warp: ([\d.]+)\)")
MOBILE = re.compile(r"^\s*cook: mobile,", re.M)
LOG_LINE = re.compile(r"\s(?:ok|failed)\s+([a-z-]+) \[([a-z0-9-]+)\] ([\d.]+) s")
GOLDEN_JOB = re.compile(r"name: Golden images \(([a-z0-9-]+) \$\{\{ matrix\.shard \}\}/(\d+)\)")


@dataclass(frozen=True)
class Scene:
    name: str
    # `ci_seconds` by family, or None for a scene without them.
    seconds: dict[str, float] | None
    mobile: bool
    # Where its block starts and ends in the document.
    span: tuple[int, int]


def scenes(text: str) -> list[Scene]:
    """The document's scenes, in its order: each block opens on a line of twelve spaces and `(`."""
    starts = [match.end() for match in SCENE_OPEN.finditer(text)]
    found = []
    for index, start in enumerate(starts):
        end = starts[index + 1] if index + 1 < len(starts) else len(text)
        block = text[start:end]
        name = NAME.search(block)
        if name is None:
            raise ValueError(f"a scene block without a name at offset {start}")
        times = CI_SECONDS.search(block)
        seconds = dict(zip(FAMILIES, map(float, times.groups()))) if times else None
        found.append(Scene(name.group(1), seconds, MOBILE.search(block) is not None, (start, end)))
    return found


def dealt(all_scenes: list[Scene]) -> list[Scene]:
    """The scenes lavapipe's and WARP's shards are dealt: the desktop cook's."""
    return [scene for scene in all_scenes if not scene.mobile]


def costs(scenes_dealt: list[Scene], family: str) -> list[int]:
    """Each scene's cost in tenths of a second, as `costs.rs` reckons it: an untimed scene costs the costliest's. Python
    rounds a half to even where Rust rounds it away from zero; they agree on the one-decimal times the document holds."""
    timed = [scene.seconds[family] for scene in scenes_dealt if scene.seconds]
    costliest = max(timed, default=0.0)
    return [round((scene.seconds[family] if scene.seconds else costliest) * 10) for scene in scenes_dealt]


def split(scene_costs: list[int], count: int) -> list[int]:
    """Which of `count` shards (from 0) each scene goes to, by position, as `scenes.rs`'s `split` deals: costliest
    first (equal costs in list order), each to the shard with the least so far (the first of equals)."""
    if count < 1:
        raise ValueError("a shard count from 1")
    order = sorted(range(len(scene_costs)), key=lambda position: (-scene_costs[position], position))
    loads = [0] * count
    shards = [0] * len(scene_costs)
    for position in order:
        lightest = min(range(count), key=lambda shard: (loads[shard], shard))
        loads[lightest] += scene_costs[position]
        shards[position] = lightest
    return shards


def busiest_with_headroom(timed_costs: list[int], untimed: int, count: int) -> int:
    """The busiest of `count` shards, in tenths of a second: the timed scenes and the untimed ones, at least
    `HEADROOM_SCENES` of them, each untimed scene at the costliest timed one's cost (as `costs` reckons it). Scenes a PR
    adds untimed count once, within the headroom, not on top of it."""
    costliest = max(timed_costs, default=0)
    return max(loads(timed_costs + [costliest] * max(HEADROOM_SCENES, untimed), count))


def loads(scene_costs: list[int], count: int) -> list[int]:
    """Each shard's total cost, in tenths of a second."""
    totals = [0] * count
    for position, shard in enumerate(split(scene_costs, count)):
        totals[shard] += scene_costs[position]
    return totals


@dataclass(frozen=True)
class GoldenJob:
    family: str
    shards: int
    timeout_minutes: int


def golden_jobs(workflow: str) -> list[GoldenJob]:
    """The workflow's golden jobs of the families with costs, each checked to name one shard count throughout: in its
    name, its matrix, the `shards` it passes and its artifacts."""
    jobs = []
    for match in GOLDEN_JOB.finditer(workflow):
        family, count = match.group(1), int(match.group(2))
        if family not in FAMILIES:
            continue
        following = workflow[match.end() :]
        next_job = re.search(r"^  [a-z][a-z0-9-]*:$", following, re.M)
        body = following[: next_job.start() if next_job else len(following)]
        matrix = re.search(r"shard: \[([\d, ]+)\]", body)
        listed = [int(shard) for shard in matrix.group(1).split(",")] if matrix else []
        if listed != list(range(1, count + 1)):
            raise ValueError(f"{family}'s golden job is named /{count} but its matrix lists {listed}")
        if f"shards: '{count}'" not in body:
            raise ValueError(f"{family}'s golden job is named /{count} but passes another `shards`")
        if f"name: golden-{family}-${{{{ matrix.shard }}}}of{count}" not in body:
            raise ValueError(f"{family}'s golden job is named /{count} but its artifact isn't `of{count}`")
        timeout = re.search(r"^    timeout-minutes: (\d+)$", body, re.M)
        if timeout is None:
            raise ValueError(f"{family}'s golden job has no timeout of its own")
        jobs.append(GoldenJob(family, count, int(timeout.group(1))))
    return jobs


def read_log(text: str, family: str) -> list[tuple[str, float]]:
    """The scenes one shard's job log times on `family`, in its order."""
    return [(name, float(seconds)) for name, logged, seconds in LOG_LINE.findall(text) if logged == family]


def read_run(directory: Path, family: str) -> list[list[tuple[str, float]]]:
    """Each shard's timed scenes from a directory of one run's job logs, one file a shard."""
    def number(path: Path) -> tuple[int, str]:
        digits = re.findall(r"\d+", path.name)
        return (int(digits[-1]) if digits else 0, path.name)

    shards = [read_log(path.read_text(errors="replace"), family) for path in sorted(directory.iterdir(), key=number)]
    return [shard for shard in shards if shard]


def runner_speed(shard: list[tuple[str, float]], table: dict[str, float]) -> float:
    """How many times its table time a shard's runner took: the median over its scenes timed at `SPEED_FLOOR` or more
    (all of them if none is)."""
    timed = [(name, seconds) for name, seconds in shard if name in table]
    sized = [(name, seconds) for name, seconds in timed if table[name] >= SPEED_FLOOR] or timed
    if not sized:
        raise ValueError("a shard's log times none of the table's scenes")
    return statistics.median(seconds / table[name] for name, seconds in sized)


def refreshed(runs: list[list[list[tuple[str, float]]]], table: dict[str, float]) -> dict[str, float]:
    """Each scene's median over `runs` of its time over its runner's speed, to a tenth: the scenes no run times keep
    their table time."""
    if len(runs) < LEAST_RUNS:
        raise ValueError(f"a refresh takes at least {LEAST_RUNS} runs' logs, not {len(runs)}")
    seen: dict[str, list[float]] = {}
    for run in runs:
        for shard in run:
            speed = runner_speed(shard, table)
            for name, seconds in shard:
                seen.setdefault(name, []).append(seconds / speed)
    return {name: round(statistics.median(seen[name]), 1) if name in seen else seconds for name, seconds in table.items()}


def rewrite(text: str, family: str, times: dict[str, float]) -> str:
    """The document with `family`'s `ci_seconds` set to `times` (by scene name), everything else as it was."""
    key = "lavapipe" if family == "vulkan-lavapipe" else "warp"
    pieces = []
    last = 0
    for scene in scenes(text):
        if scene.name not in times or scene.seconds is None:
            continue
        start, end = scene.span
        block = text[start:end]
        block = re.sub(rf"(ci_seconds: \(.*?{key}: )[\d.]+", lambda match: f"{match.group(1)}{times[scene.name]:.1f}", block, count=1)
        pieces.append(text[last:start])
        pieces.append(block)
        last = end
    pieces.append(text[last:])
    return "".join(pieces)


def minutes(tenths: float) -> str:
    return f"{tenths / 600:.1f}"


def report(args: argparse.Namespace) -> int:
    text = SCENES.read_text()
    all_scenes = dealt(scenes(text))
    jobs = {job.family: job for job in golden_jobs(WORKFLOW.read_text())}
    for family in args.family or FAMILIES:
        scene_costs = costs(all_scenes, family)
        counts = args.shards or [jobs[family].shards]
        print(f"{family}: {len(all_scenes)} scenes, {minutes(sum(scene_costs))} minutes by the table")
        for count in counts:
            totals = loads(scene_costs, count)
            print(f"  {count} shards by the table: {' '.join(minutes(total) for total in totals)} (worst {minutes(max(totals))})")
        table = {scene.name: scene.seconds[family] for scene in all_scenes if scene.seconds}
        runs = [read_run(directory, family) for directory in args.runs or []]
        for directory, run in zip(args.runs or [], runs):
            took = " ".join(f"{sum(seconds for _, seconds in shard) / 60:.1f}" for shard in run)
            speeds = " ".join(f"{runner_speed(shard, table):.2f}" for shard in run)
            print(f"  {directory.name}: its shards took {took} minutes; their runners ran {speeds} times the table")
        if len(runs) >= LEAST_RUNS:
            times = refreshed(runs, table)
            fresh = [round(times.get(scene.name, max(times.values())) * 10) for scene in all_scenes]
            for count in counts:
                # Both deals reckoned in the refreshed times: what each shard would take on a runner at the table's speed.
                old = split(scene_costs, count)
                before = [0] * count
                for position, shard in enumerate(old):
                    before[shard] += fresh[position]
                after = loads(fresh, count)
                print(f"  {count} shards in the logs' times, dealt by today's table: {' '.join(minutes(t) for t in before)} (worst {minutes(max(before))})")
                print(f"  {count} shards in the logs' times, dealt by them: {' '.join(minutes(t) for t in after)} (worst {minutes(max(after))})")
    return 0


def refresh(args: argparse.Namespace) -> int:
    text = SCENES.read_text()
    table = {scene.name: scene.seconds[args.family] for scene in dealt(scenes(text)) if scene.seconds}
    times = refreshed([read_run(directory, args.family) for directory in args.runs], table)
    updated = rewrite(text, args.family, times)
    moved = sum(1 for name in table if times[name] != table[name])
    untimed = sum(1 for scene in dealt(scenes(text)) if not scene.seconds)
    print(f"{args.family}: {moved} of {len(table)} scenes' times moved; {sum(table.values()) / 60:.1f} minutes before, {sum(times.values()) / 60:.1f} after")
    if untimed:
        print(f"{args.family}: {untimed} scenes have no times yet and keep none: take them from their first run's timings")
    if args.write:
        SCENES.write_text(updated)
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    shown = commands.add_parser("report", help="each shard's share of the table, and of CI runs' times")
    shown.add_argument("--family", action="append", choices=FAMILIES)
    shown.add_argument("--shards", type=int, action="append", help="a shard count (default: the workflow's)")
    shown.add_argument("--runs", type=Path, nargs="*", help="directories of one run's golden job logs each")
    shown.set_defaults(handler=report)
    taken = commands.add_parser("refresh", help="rewrite a family's ci_seconds from CI runs' logs")
    taken.add_argument("--family", required=True, choices=FAMILIES)
    taken.add_argument("--runs", type=Path, nargs="+", required=True, help="directories of one run's golden job logs each")
    taken.add_argument("--write", action="store_true", help="write the document (otherwise only say what moves)")
    taken.set_defaults(handler=refresh)
    args = parser.parse_args(argv)
    return args.handler(args)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
