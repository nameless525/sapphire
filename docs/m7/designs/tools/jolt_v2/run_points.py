#!/usr/bin/env python3
"""The long tests of the restore points of D40 (`DeltaSnapshotV2` format 3) with the real Jolt 5.7.0.

It builds `jolt_v2_points` six ways: with the four result patches of `../jolt/patches`, with stock Jolt, and four times with
one of the four left out. Each part starts the program once for each scene, lag or seed and judges what it prints.

  gate        K, K + 1 and K + 60 on 1, 2, 3, 4 and 8 workers, twice, and at the sizes of the product
  sessions    every scene with inputs 3 to 8 ticks late
  jitter      the same with 16 sets of inputs that come up to 2 ticks later
  workers     the same bytes at every worker count
  special     full worlds, dense pens, mass wakes, moved sleepers, a fracture
  overflow    a gameplay log above 10,240 B in every 40th tick
  limit       the contact limit: 300 crates fit C = P = 1,024, 350 do not; blocks that are too small only wait
  controls    every rule left out once: each must be seen
  patches     a point at every tick with stock Jolt, which must differ, and with the patches, which must not
  shake       the same steps on another broadphase tree: stock and each missing patch must differ
  flips       every bit of the delta, the logs, the ring entries and the image
  refusals    one wrong value in an image with right checksums: each check before a write, alone
  sizes       the delta over 1 to 8 ticks

`--quick` runs a selection of every part in well under a minute. Times are printed for information and never judged.
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import subprocess
import sys
import tempfile
from collections.abc import Callable, Iterable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
if __package__:
    from . import run_jolt_v2 as suite
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(HERE))
    import run_jolt_v2 as suite

# scene, options, ticks, tier
SCENES = [
    ("fight", {}, 600, "ml"), ("collapse", {"rubble": 32}, 240, "ml"), ("fight_collapse", {"rubble": 32}, 300, "ml"), ("crash", {}, 240, "ml"), ("joints", {}, 400, "ml"),
    ("peak", {}, 240, "ml"), ("pen", {}, 240, "ml"), ("collapse", {"rubble": 128}, 240, "desktop"), ("fight_collapse", {"rubble": 128}, 300, "desktop"),
    ("pen", {"crates": 1212}, 120, "desktop"),
]
PLATES = [("plates", {"tester": t}, 240, "ml") for t in (0, 1, 2)]
BOLTS = ("bolts", {}, 240, "ml")
TESTERS = ("ray", "sphere", "cylinder")
GATE_CASES = 21
# scene, options, K. The gate runs with wide blocks, so that points one tick apart always fit.
GATE = [
    ("fight", {}, 60), ("fight", {}, 200), ("collapse", {"rubble": 32}, 45), ("collapse", {"rubble": 32}, 130), ("collapse", {"rubble": 128}, 45), ("collapse", {"rubble": 128}, 130),
    ("crash", {}, 46), ("crash", {}, 60), ("peak", {}, 60), ("fight_collapse", {"rubble": 32}, 100), ("fight_collapse", {"rubble": 128}, 120), ("joints", {}, 60), ("joints", {}, 200),
    ("pen", {}, 100), ("plates", {"tester": 0}, 60), ("plates", {"tester": 1}, 60), ("plates", {"tester": 2}, 60), ("bolts", {}, 60),
]
WIDE = {"pool": 1572864, "image": 524288, "overlay": 6291456, "bodies": 1024, "contacts": 8192}
RESULT_PATCHES = tuple(suite.RESULT_PATCHES)


def label(scene: str, opts: dict[str, int]) -> str:
    extra = [TESTERS[v] if k == "tester" else str(v) for k, v in opts.items() if k in ("rubble", "crates", "tester")]
    return " ".join([scene.replace("_", "+"), *extra])


def rank(values: list[int], pct: int) -> int:
    """The value with `pct` percent of the others below it. Of an even number of values, 50 gives the upper middle one."""
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, len(ordered) * pct // 100)] if ordered else 0


class Points:
    """The six programs, and the calls to them."""

    def __init__(self, programs: dict[str, Path], jobs: int) -> None:
        self.programs, self.jobs = programs, jobs
        self.failures: list[str] = []

    def call(self, command: str, scene: str, build: str = "patched", timeout: int = 900, **opts: object) -> tuple[int, list[dict]]:
        cmd = [str(self.programs[build]), command, "--scene", scene]
        for k, v in opts.items():
            cmd += [f"--{k}", str(v)]
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        if p.returncode not in (0, 1):
            raise RuntimeError(f"{' '.join(cmd[1:])} ended with {p.returncode}: {p.stderr[-500:]}")
        return p.returncode, [json.loads(line) for line in p.stdout.splitlines()]

    def sessions(self, scene: str, build: str = "patched", **opts: object) -> list[dict]:
        _, rows = self.call("session", scene, build, **opts)
        if len(rows) != opts.get("seeds", 1):
            raise RuntimeError(f"{scene}: {len(rows)} results")
        return rows

    def each(self, work: Callable, items: Iterable) -> list:
        with ThreadPoolExecutor(self.jobs) as pool:
            return list(pool.map(work, items))

    def judge(self, ok: bool, text: str) -> None:
        if not ok:
            self.failures.append(text)
        print(f"{'ok  ' if ok else 'FAIL'} {text}", flush=True)


def exact(row: dict) -> bool:
    return row["wrong_ticks"] == row["refused_restores"] == row["reruns_different"] == row["update_errors"] == 0


def same_key(row: dict) -> str:
    """Everything of a session except its times."""
    return json.dumps({k: v for k, v in row.items() if not k.endswith("_ns")}, sort_keys=True)


def session_row(rows: list[dict], lag: int) -> dict:
    """One line of a table. Shares are over the frames after the first `lag`."""
    def cat(key: str) -> list[int]:
        return [x for r in rows for x in r[key]]
    delay = [x for r in rows for x in r["delay"][lag:]]
    us = {k[:-3]: [round(rank(cat(k), p) / 1000) for p in (50, 95, 100)] for k in ("point_ns", "base_ns", "restore_ns", "step_ns")}
    return {
        "lag": lag, "exact": all(exact(r) for r in rows), "awake_max": max(r["awake_max"] for r in rows), "pairs_max": max(r["pairs_max"] for r in rows),
        "delta_min": min(cat("delta"), default=0), "delta_p50": rank(cat("delta"), 50), "delta_p95": rank(cat("delta"), 95), "delta_max": max(cat("delta"), default=0),
        "gap_max": max(cat("gap"), default=0), "ring_high": max(r["ring_high"] for r in rows), "image_high": max(r["image_high"] for r in rows),
        "work_high": max(r["work_high"] for r in rows), "late_frames": sum(x > 0 for x in delay), "unpredicted_frames": sum(x >= lag for x in delay), "frames": len(delay),
        "most_ticks_late": max(delay, default=0), "steps_max": max(cat("execs"), default=0), "back_before_confirmed": max(cat("back_c"), default=0), "us_p50_p95_max": us,
    }


def show(name: str, r: dict) -> str:
    return (f"{name} lag {r['lag']}: exact {r['exact']}, no prediction {r['unpredicted_frames']} and late {r['late_frames']} of {r['frames']} frames, points up to {r['gap_max']} apart, "
            f"delta {r['delta_p50']}/{r['delta_max']} B, pool {r['ring_high']} B, image {r['image_high']} B, overlay {r['work_high']} B, {r['pairs_max']} pairs, back past C {r['back_before_confirmed']}")


def part_gate(p: Points, quick: bool) -> dict:
    cases = [GATE[i] for i in (0, 6, 9, 11, 14, 17)] if quick else GATE
    workers = (1, 4) if quick else (1, 2, 3, 4, 8)
    good = total = 0
    out: dict = {"scene_ticks": len(cases), "workers": list(workers)}
    for scene, opts, at in cases:
        runs = p.each(lambda w: p.call("gate", scene, at=at, workers=w, **opts, **WIDE)[1], [w for w in workers for _ in range(1 if quick else 2)])
        texts = {json.dumps([{k: v for k, v in g.items() if k != "concurrency"} for g in run]) for run in runs}
        equal = sum(all(g[k] for k in ("admitted", "moved", "restored", "k", "k1", "k60")) for run in runs for g in run)
        count = sum(len(run) for run in runs)
        good, total = good + equal, total + count
        concurrency = {g["concurrency"] for run in runs for g in run}
        p.judge(equal == count == GATE_CASES * len(runs) and len(texts) == 1 and concurrency == set(workers), f"gate {label(scene, opts)}, K = {at}: {equal} of {count} equal at K, K + 1 and K + 60")
    out |= {"equal": good, "cases": total}
    # At the sizes of the product a case may be refused, and is then never wrong.
    refused = []
    tiers = [(s, o, at, "desktop" if o.get("rubble") == 128 else "ml") for s, o, at in cases]
    for (scene, opts, at, tier), (_, rows) in zip(tiers, p.each(lambda c: p.call("gate", c[0], at=c[2], tier=c[3], **c[1]), tiers)):
        wrong = [g for g in rows if g["admitted"] and not all(g[k] for k in ("moved", "restored", "k", "k1", "k60"))]
        no = [f"{label(scene, opts)}: M {g['m']}, points {g['spacing']} apart" for g in rows if not g["admitted"]]
        refused += no
        p.judge(not wrong and len(rows) == GATE_CASES, f"gate {label(scene, opts)}, K = {at}, {tier} sizes: {len(rows) - len(no)} equal, {len(no)} refused, {len(wrong)} wrong")
    return out | {"product_cases": len(cases) * GATE_CASES, "product_refused": refused}


def part_sessions(p: Points, quick: bool) -> dict:
    work = [(s, lag) for s in SCENES + [PLATES[0], BOLTS] for lag in ((5,) if quick else range(3, 9))]
    out: dict = {}
    for ((scene, opts, ticks, tier), lag), rows in zip(work, p.each(lambda w: p.sessions(w[0][0], ticks=w[0][2], tier=w[0][3], lag=w[1], **w[0][1]), work)):
        r = session_row(rows, lag)
        out.setdefault(label(scene, opts), []).append(r)
        p.judge(r["exact"] and r["unpredicted_frames"] == 0 and r["pairs_max"] != 0, show(label(scene, opts), r))
    return out


def part_jitter(p: Points, quick: bool) -> dict:
    seeds = 2 if quick else 16
    work = [(s, lag) for s in SCENES[:-1] for lag in ((4,) if quick else (3, 4, 6))]
    out: dict = {"seeds": seeds}
    for ((scene, opts, ticks, tier), lag), rows in zip(work, p.each(lambda w: p.sessions(w[0][0], ticks=w[0][2], tier=w[0][3], lag=w[1], jitter=2, seeds=seeds, **w[0][1]), work)):
        r = session_row(rows, lag)
        out.setdefault(label(scene, opts), []).append(r)
        p.judge(r["exact"], show(f"{seeds} seeds, up to 2 ticks more, {label(scene, opts)}", r))
    return out


def part_workers(p: Points, quick: bool) -> dict:
    scenes = [SCENES[0], SCENES[3]] if quick else [*SCENES[:-1], *PLATES, BOLTS]
    counts = (1, 4) if quick else (1, 1, 2, 2, 3, 3, 4, 4, 8, 8)
    for scene, opts, ticks, tier in scenes:
        rows = p.each(lambda w: p.sessions(scene, ticks=ticks, tier=tier, lag=5, jitter=3, workers=w, **opts)[0], counts)
        p.judge(len({same_key(r) for r in rows}) == 1 and all(exact(r) for r in rows), f"{label(scene, opts)}: the same session at {'/'.join(map(str, sorted(set(counts))))} workers")
    return {"scenes": len(scenes), "runs": len(scenes) * len(counts)}


SPECIAL = [
    ("ML peak, 200 awake and 311 asleep", "peak", {"ticks": 200, "sleepers": 311, "wake_far": 0, "tier": "ml"}),
    ("ML peak, 266 awake", "peak", {"ticks": 300, "sleepers": 80, "wake_far": 66, "tier": "ml"}),
    ("ML pen of 200, 280 asleep", "pen", {"ticks": 240, "sleepers": 280, "wake_far": 0, "tier": "ml"}),
    ("ML pen of 250", "pen", {"crates": 250, "ticks": 240, "tier": "ml"}),
    ("ML pen of 230, each crate pushed", "pen", {"crates": 230, "stir": 1, "ticks": 240, "tier": "ml"}),
    ("MH pen of 200", "pen", {"ticks": 240, "tier": "mh"}),
    ("MH peak, 200 awake and 500 asleep", "peak", {"ticks": 200, "sleepers": 500, "wake_far": 0, "tier": "mh"}),
    ("ML fight, 400 sleepers wake at once", "fight", {"ticks": 300, "sleepers": 400, "wake_far": 1, "tier": "ml"}),
    ("ML sleepers moved without a wake", "fight", {"ticks": 600, "sleepers": 100, "wake_far": 0, "teleport": 1, "tier": "ml"}),
    ("ML allow_sleeping changes while asleep", "fight", {"ticks": 240, "sleepers": 100, "wake_far": 1, "toggle": 1, "tier": "ml"}),
    ("ML bolts with a contact listener", "bolts", {"ticks": 240, "listener": 1, "tier": "ml"}),
    ("ML bullets with a contact listener", "bullets", {"ticks": 240, "listener": 1, "tier": "ml"}),
    ("desktop fight, 3,300 asleep", "fight_collapse", {"rubble": 128, "ticks": 300, "sleepers": 3300, "wake_far": 0, "tier": "desktop"}),
    ("desktop fight, 3,500 sleepers wake at once", "fight", {"ticks": 200, "sleepers": 3500, "wake_far": 1, "tier": "desktop"}),
    ("desktop pen of 1,212, 1,500 asleep", "pen", {"crates": 1212, "ticks": 120, "sleepers": 1500, "wake_far": 0, "tier": "desktop"}),
    ("ML fracture at tick 90", "joints", {"ticks": 300, "barrier": 90, "tier": "ml"}),
    ("ML fracture at tick 131", "joints", {"ticks": 300, "barrier": 131, "tier": "ml"}),
    ("ML pen of 200, 280 more wake", "pen", {"ticks": 240, "sleepers": 280, "wake_far": 1, "tier": "ml"}),
    ("MH pen of 200, 560 asleep", "pen", {"ticks": 240, "sleepers": 560, "wake_far": 0, "tier": "mh"}),
    ("ML pen of 200, 280 more pushed", "pen", {"ticks": 240, "sleepers": 280, "wake_far": 0, "push_far": 1, "tier": "ml"}),
    ("desktop pen of 1,212, 1,500 more pushed", "pen", {"crates": 1212, "ticks": 120, "sleepers": 1500, "wake_far": 0, "push_far": 1, "tier": "desktop"}),
    ("ML sleepers moved and woken in one call", "fight", {"ticks": 600, "sleepers": 100, "wake_far": 0, "teleport": 2, "tier": "ml"}),
]


def part_special(p: Points, quick: bool) -> dict:
    lags = (5,) if quick else (3, 5, 8)
    chosen = [SPECIAL[i] for i in (2, 5, 7, 8, 9, 10, 15, 17, 21)] if quick else SPECIAL
    work = [(name, scene, opts, lag) for name, scene, opts in chosen for lag in lags]
    out: dict = {}
    for (name, _, opts, lag), (one, four) in zip(work, p.each(lambda w: [p.sessions(w[1], lag=w[3], workers=n, **w[2]) for n in (1, 4)], work)):
        r = session_row(one, lag)
        out.setdefault(name, []).append(r)
        free = "barrier" in opts or r["unpredicted_frames"] == 0  # a fracture waits for confirmed input
        p.judge(r["exact"] and free and same_key(one[0]) == same_key(four[0]), show(f"{name}, 1 and 4 workers", r))
    return out


def part_overflow(p: Points, quick: bool) -> dict:
    work = [(every, lag, w) for every in ((0, 4) if quick else (0, 1, 2, 3, 4)) for lag in ((5,) if quick else range(3, 9)) for w in (1, 4)]
    rows = p.each(lambda c: p.sessions("fight", ticks=300, every=c[0], lag=c[1], workers=c[2], log_records=854)[0], work)
    p.judge(all(exact(r) and r["overflows"] != 0 for r in rows), f"overflow: {len(rows)} sessions with a log of 854 records (10,248 B) in every 40th tick are exact; {min(r['overflows'] for r in rows)} or more undone ticks in each")
    fits = p.sessions("fight", ticks=300, log_records=853)[0]
    p.judge(exact(fits) and fits["overflows"] == 0, "overflow: 853 records (10,236 B) fit")
    return {"sessions": len(rows), "undone_ticks": sum(r["overflows"] for r in rows)}


def part_limit(p: Points, quick: bool) -> dict:
    out: dict = {}
    for crates in (300, 350):
        for tier in (("ml",) if quick else ("ml", "mh")):
            rows = p.each(lambda w: p.sessions("pen", crates=crates, ticks=240, tier=tier, workers=w)[0], (1, 1, 4))
            r = session_row(rows[:1], 5)
            same = len({same_key(x) for x in rows}) == 1
            out[f"{tier} pen {crates}"] = r | {"update_errors": rows[0]["update_errors"], "same_at_4_workers": same}
            if crates == 300:
                p.judge(r["exact"] and r["unpredicted_frames"] == 0 and same, show(f"{tier} pen of 300, inside C = P = 1,024", r))
            else:
                p.judge(all(x["update_errors"] != 0 for x in rows), f"{tier} pen of 350 passes C = P = 1,024: Update reports an error in {rows[0]['update_errors']} steps, same at 4 workers: {same}")
    # Jolt drops the contacts of a body that falls asleep, so sleeping bodies cost none until they wake.
    asleep, awake = p.each(lambda wake: p.sessions("pen", ticks=240, tier="mh", sleepers=500, wake_far=wake)[0], (0, 1))
    out["mh pen 200, 500 asleep"], out["mh pen 200, 500 more wake"] = ({"update_errors": r["update_errors"], "pairs_max": r["pairs_max"]} for r in (asleep, awake))
    p.judge(exact(asleep) and asleep["wakes"] == 0, f"mh pen of 200 with 500 sleeping bodies is inside C = P = 1,024: {asleep['pairs_max']} pairs")
    p.judge(awake["update_errors"] != 0, f"mh pen of 200 passes C = P = 1,024 when the 500 wake at once: Update reports an error in {awake['update_errors']} steps")
    # Blocks far below those of a tier. A point that does not fit in the overlay or the image must be no point, never a wrong one.
    small = [("pen", {"overlay": 150000}), ("pen", {"overlay": 300000}), ("pen", {"image": 120000}), ("crash", {"image": 20000}), ("crash", {"overlay": 40000})]
    for (scene, block), (r,) in zip(small, p.each(lambda c: p.sessions(c[0], ticks=120, **c[1]), small)):
        (kind, size), = block.items()
        waits = r["wait_image"] + r["wait_window"]
        out[f"ml {scene}, {kind} of {size:,} B"] = {"exact": exact(r), "waits": waits, "work_high": r["work_high"]}
        p.judge(exact(r) and waits != 0 and (kind != "overlay" or r["work_high"] <= size), f"ml {scene} with an {kind} of only {size:,} B: exact {exact(r)}, {waits} ticks wait, overlay {r['work_high']} B")
    return out


def part_controls(p: Points, quick: bool) -> dict:
    """Each entry must be seen: a wrong tick, a refused restore or a lost prediction."""
    seeds = 4 if quick else 16
    runs = [
        ("lost pose records", "fight", {"fault": "lost_wakes", "sleepers": 100, "ticks": 300}),
        ("lost gameplay log", "fight", {"fault": "lost_log", "ticks": 300}),
        ("one flipped bit in a delta", "fight", {"fault": "flipped_bit", "ticks": 300}),
        ("stale contacts, fight", "fight", {"fault": "stale_contacts", "ticks": 300}),
        ("stale contacts, crash", "crash", {"fault": "stale_contacts", "ticks": 240}),
        ("a sleeper moved without its pose record", "fight", {"fault": "lost_moves", "sleepers": 100, "wake_far": 0, "teleport": 1, "ticks": 300}),
        ("a sleeper moved and woken in one call without its pose record", "fight", {"fault": "lost_moves", "sleepers": 100, "wake_far": 0, "teleport": 2, "ticks": 300}),
        ("allow_sleeping of the live body", "fight", {"fault": "live_flag", "sleepers": 100, "toggle": 1, "ticks": 240, "seeds": seeds}),
        ("a tick kept although its log overflowed", "fight", {"fault": "kept_overflow", "log_records": 854, "ticks": 300}),
        ("a new world without the Global stream", "fight", {"prime": 0, "ticks": 300}),
    ]
    out: dict = {}
    for (name, _, _), rows in zip(runs, p.each(lambda r: p.sessions(r[1], **r[2]), runs)):
        bad = [r for r in rows if not exact(r)]
        out[name] = {"sessions": len(rows), "seen": len(bad), "wrong_ticks": sum(r["wrong_ticks"] for r in rows), "refused_restores": sum(r["refused_restores"] for r in rows)}
        errors = sum(r["update_errors"] for r in rows)
        p.judge(bool(bad) and errors == 0, f"control, {name}: seen in {len(bad)} of {len(rows)} sessions, {out[name]['wrong_ticks']} wrong ticks, {out[name]['refused_restores']} refused restores")
    small = session_row(p.sessions("pen", ticks=240, pool=81920), 5)
    out["pool of 81,920 B"] = small
    p.judge(small["exact"] and small["unpredicted_frames"] != 0, show("control, dense pen with the pool of 81,920 B alone", small))
    return out


def part_patches(p: Points, quick: bool) -> dict:
    seeds = 20 if quick else 120
    work = [(s, {}, lag, 1, 0) for s in ("crash", "peak") for lag in (3, 4, 5)] + [("plates", {"tester": t}, lag, 0, 0) for t in (0, 1, 2) for lag in (3, 5)] + [("bolts", {}, 3, 0, 0), ("bolts", {}, 5, 0, 1)]
    if quick:
        work = work[6:8] + work[8:9] + work[-1:]

    def run(c: tuple) -> list[int]:
        scene, opts, lag, jitter, listener = c
        common = dict(ticks=240, lag=lag, jitter=jitter, listener=listener, seeds=seeds, every=1, pool=1048576, image=262144, contacts=8192, **opts)
        rows = [p.sessions(scene, build, **common) for build in ("stock", "patched")]
        if any(r["update_errors"] for r in rows[0] + rows[1]):
            raise RuntimeError(f"{scene}: PhysicsSystem::Update reported an error")
        return [sum(not exact(r) for r in one) for one in rows]
    totals = [0, 0]
    out: dict = {}
    for (scene, opts, lag, jitter, _), (stock, patched) in zip(work, p.each(run, work)):
        totals = [totals[0] + stock, totals[1] + patched]
        name = f"{label(scene, opts)} lag {lag}{f' to {lag + jitter}' if jitter else ''}"
        out[name] = {"stock": stock, "patched": patched}
        must = scene in ("plates", "bolts") and opts.get("tester") != 2
        p.judge(patched == 0 and (stock != 0 or not must), f"a point at every tick, {name}: {stock} of {seeds} sessions differ with stock Jolt, {patched} with the patches")
    p.judge(totals[0] != 0 and totals[1] == 0, f"a point at every tick: {totals[0]} of {seeds * len(work)} differ with stock Jolt, {totals[1]} with the patches")
    return out | {"sessions": seeds * len(work), "stock": totals[0], "patched": totals[1]}


def part_shake(p: Points, quick: bool) -> dict:
    seeds = 10 if quick else 100
    scenes = [(s, o, li) for s, o, _, _ in SCENES[:7] + PLATES for li in (0,)] + [(s, {}, li) for s in ("bullets", "bolts") for li in (0, 1)]
    if quick:
        scenes = [("fight", {}, 0), ("plates", {"tester": 0}, 0), ("plates", {"tester": 1}, 0), ("bolts", {}, 0)]
    builds = ("patched", "stock") + tuple(f"no {n}" for n in RESULT_PATCHES)
    work = [(b, s, o, li, seeds, 240, 0) for b in builds for s, o, li in scenes if not (quick and b == "no query-bounds")]
    # Without query-bounds a cast misses a hit in one of 6,000 worlds of the fight, in seed 89 at tick 6, and in none of the
    # other scenes. Its control runs that seed and its neighbours, the long run all 6,000, and the patched build the same.
    work += [(b, "fight", {}, 0, *((20, 12, 80) if quick else (5900, 12, 100))) for b in ("patched", "no query-bounds")]
    counts: dict[str, int] = {}
    worlds: dict[str, int] = {}
    where: dict[str, dict[str, int]] = {}

    def run(c: tuple) -> int:
        build, scene, opts, listener, n, ticks, first = c
        _, rows = p.call("shake", scene, build, ticks=ticks, seeds=n, seed=first, bodies=1024, contacts=8192, listener=listener, **opts)
        if len(rows) != n or any(r["errors"] for r in rows):
            raise RuntimeError(f"shake {build} {scene}: a run is missing or has an error")
        return sum(r["first_wrong"] != 0 for r in rows)
    for (build, scene, opts, listener, n, ticks, _), wrong in zip(work, p.each(run, work)):
        counts[build] = counts.get(build, 0) + wrong
        worlds[build] = worlds.get(build, 0) + n
        if wrong:
            name = f"{label(scene, opts)}{' with a listener' if listener else ''}{', 12 ticks' if ticks == 12 else ''}"
            where.setdefault(build, {})[name] = wrong
    for build in builds:
        must = build != "patched"
        text = ", ".join(f"{k} {v}" for k, v in where.get(build, {}).items())
        p.judge((counts[build] != 0) == must, f"another broadphase tree, {build}: {counts[build]} of {worlds[build]} worlds differ{f' ({text})' if text else ''}")
    return {"seeds": seeds, "scenes": len(scenes), "worlds": worlds, "differ": counts, "where": where}


def part_flips(p: Points, quick: bool) -> dict:
    scenes = [("collapse", {"rubble": 32, "at": 60}), ("fight", {"sleepers": 40, "at": 60}), ("crash", {"at": 46}), ("joints", {"at": 60}), ("plates", {"at": 60}), ("bolts", {"at": 60, "listener": 1})]
    if quick:
        scenes = scenes[1:3]
    work = [(s, o, direct, 0, 13 if quick else 1) for s, o in scenes for direct in (0, 1)]
    work += [(s, o, direct, 1, 211 if quick else 5 if s in ("crash", "joints") else 11) for s, o in scenes for direct in (0, 1)]
    bits = 0
    alone = {"refused": 0, "differs": 0, "equal": 0, "signals": 0}
    for (scene, opts, _, remake, _), (code, rows) in zip(work, p.each(lambda c: p.call("flips", c[0], direct=c[2], remake=c[3], stride=c[4], pool=1048576, image=262144, overlay=1572864, **c[1]), work)):
        parts = [rows[0][k] for k in ("delta", "gameplay_log", "ring_entries", "restore_image")] if rows else []
        n = {k: sum(x[k] for x in parts) for k in alone}
        if remake:
            alone = {k: alone[k] + n[k] for k in alone}
            p.judge(code == 0 and bool(rows) and n["signals"] == 0, f"flipped bits, {label(scene, opts)}, checksums made again: {n['refused']} refused, {n['differs']} seen by the digest, {n['equal']} without effect, {n['signals']} signals")
        else:
            bits += n["refused"]
            p.judge(code == 0 and bool(rows) and n["differs"] + n["equal"] + n["signals"] == 0, f"flipped bits, {label(scene, opts)}, to the {rows[0]['to'] if rows else '?'} point: all {n['refused']} refused before a write")
    return {"bits_refused": bits, "checksums_made_again": alone}


def part_refusals(p: Points, quick: bool) -> dict:
    scenes = [("crash", at) for at in ((60,) if quick else (46, 60, 150))] + [("joints", 60)]
    refused = 0
    for (scene, at), (code, rows) in zip(scenes, p.each(lambda c: p.call("refusals", c[0], at=c[1], pool=1048576, image=262144, overlay=1572864), scenes)):
        r = rows[0] if rows else {"control": 0, "missed": ["no result"], "refused": 0, "cases": 0}
        refused += r["refused"]
        p.judge(code == 0 and bool(r["control"]) and not r["missed"] and r["cases"] != 0,
                f"one wrong value, {scene} at tick {at}: {r['refused']} of {r['cases']} images refused before a write{', not ' + ', '.join(r['missed']) if r['missed'] else ''}; the right image restores: {bool(r['control'])}")
    return {"scenes": len(scenes), "refused": refused}


def part_sizes(p: Points, quick: bool) -> dict:
    out: dict = {}
    scenes = SCENES[3:4] if quick else SCENES[:-1]
    wide = {"contacts": 4096, "bodies": 1024}
    for (scene, opts, ticks, _), (code, rows) in zip(scenes, p.each(lambda s: p.call("sizes", s[0], ticks=s[2], **wide, **s[1]), scenes)):
        d = rows[0]
        awake = [i for i, a in enumerate(d["awake"]) if a > 0]
        row = {"awake_max": max(d["awake"]), "pairs_max": max(d["pairs"]), "image_max": max(d["image"])}
        for ticks_apart in (1, 2, 3, 4, 8):
            v = [d[f"d{ticks_apart}"][i - ticks_apart + 1] for i in awake if i >= ticks_apart - 1]
            row[f"delta_{ticks_apart}"] = {"min": min(v), "p50": rank(v, 50), "p95": rank(v, 95), "max": max(v)}
        v = [d["equal_offsets"][i] for i in awake]
        row["equal_offsets_1"] = {"p50": rank(v, 50), "p95": rank(v, 95), "max": max(v)}
        row["mean_parts_1"] = {k: sum(d[k][i] for i in awake) // len(awake) for k in ("head", "bodies", "contacts", "constraints", "characters")}
        out[label(scene, opts)] = row
        p.judge(code == 0 and d["errors"] == 0, f"sizes {label(scene, opts)}: delta of 1 tick {row['delta_1']['p50']}/{row['delta_1']['max']} B, of 4 ticks {row['delta_4']['p50']}/{row['delta_4']['max']} B, "
                f"contacts at equal offsets {row['equal_offsets_1']['p50']}/{row['equal_offsets_1']['max']} B")
    return out


PARTS: dict[str, Callable[[Points, bool], dict]] = {
    "gate": part_gate, "sessions": part_sessions, "jitter": part_jitter, "workers": part_workers, "special": part_special, "overflow": part_overflow, "limit": part_limit,
    "controls": part_controls, "patches": part_patches, "shake": part_shake, "flips": part_flips, "refusals": part_refusals, "sizes": part_sizes,
}


def build_programs(cxx: str, build_dir: Path, jolt_src: Path, jolt_lib: Path, builds: Iterable[str]) -> dict[str, Path]:
    objects = {n: suite.compile_cpp(cxx, HERE / f"{n}.cpp", build_dir, jolt_src) for n in ("jolt_v2_points", "jolt_v2_bench")}
    patched = suite.compile_patched_jolt(cxx, build_dir, jolt_src)
    programs = {}
    for build in builds:
        left_out = None if build == "patched" else build.removeprefix("no ")
        extra = [] if build == "stock" else [o for n, o in patched.items() if n != left_out]
        exe = build_dir / f"points_{build.replace(' ', '_')}"
        suite.link_cpp(cxx, exe, [*objects.values(), *extra], jolt_lib)
        programs[build] = exe
    return programs


def main() -> int:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    ap.add_argument("parts", nargs="*", metavar="part", help=f"default: all of {' '.join(PARTS)}")
    ap.add_argument("--quick", action="store_true", help="a selection of each part")
    ap.add_argument("--jobs", type=int, default=2, help="programs at the same time")
    ap.add_argument("--jolt-src", type=Path, default=os.environ.get("SAPPHIRE_JOLT_SRC"))
    ap.add_argument("--jolt-lib", type=Path, default=os.environ.get("SAPPHIRE_JOLT_LIB"))
    ap.add_argument("--build-dir", type=Path)
    ap.add_argument("--out", type=Path, help="write the numbers as JSON; parts that did not run keep what the file has. A run with a failure writes nothing")
    ap.add_argument("--note", help="stored in the JSON, for example the machine, the date and the Jolt commit")
    args = ap.parse_args()
    unknown = [x for x in args.parts if x not in PARTS]
    if unknown:
        ap.error(f"unknown part {unknown[0]}; one of {' '.join(PARTS)}")
    if not args.jolt_src or not args.jolt_lib:
        ap.error("--jolt-src and --jolt-lib (or SAPPHIRE_JOLT_SRC / SAPPHIRE_JOLT_LIB) are required")
    chosen = args.parts or list(PARTS)
    doc = json.loads(args.out.read_text(encoding="utf-8")) if args.out and args.out.exists() else {"quick": args.quick}
    if doc["quick"] != args.quick:
        ap.error(f"{args.out} holds {'quick' if doc['quick'] else 'long'} parts; do not mix the two")
    builds = ["patched"] + (["stock"] if {"patches", "shake"} & set(chosen) else []) + ([f"no {n}" for n in RESULT_PATCHES] if "shake" in chosen else [])
    with tempfile.TemporaryDirectory(prefix="jolt_v2_points_") as tmp:
        build_dir = args.build_dir or Path(tmp)
        build_dir.mkdir(parents=True, exist_ok=True)
        points = Points(build_programs(suite.find_cxx(), build_dir, Path(args.jolt_src), Path(args.jolt_lib), builds), args.jobs)
        results = {name: PARTS[name](points, args.quick) for name in chosen}
    if args.out and not points.failures:
        doc.setdefault("parts", {}).update(results)
        doc |= {"result_patches": list(RESULT_PATCHES), "host": f"{platform.system()} {platform.release()} {platform.machine()}"}
        if args.note:
            doc["note"] = args.note
        args.out.write_text(json.dumps(doc, indent=1) + "\n", encoding="utf-8")
    print(f"{len(points.failures)} failures")
    return 1 if points.failures else 0


if __name__ == "__main__":
    sys.exit(main())
