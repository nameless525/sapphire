"""Source supplement for M6 line 77 → 78. Each check is M7 work still to run."""
from itertools import product


TOTAL = 63
GOLDENS = ("far-ridge-desktop-high.metal.png", "forest-leaves-wind-mobile-low.metal.png",
           "grass-ring-mobile-low.metal.png")


def _row(group, owner, scenario, check, paths, folder="crates/sapphire_render"):
    names = paths.split() if isinstance(paths, str) else paths
    files = sorted(f"{folder}/{name}" for name in names)
    return dict(group=group, owner=owner, scenario=scenario, check=check, count=len(files), paths=files)


_ALL = (
    _row("release-contract", "D0", "S17",
         "Reconcile the six new rows and the W16f rollback. Keep exits 6, 11 and 15 open at the tag.",
         "engine-spec.md m6-exit-run.md m6-handoff.md m6-plan.md", "docs"),
    _row("windows-output", "ED14", "S17",
         "Run the native Windows output path check with both binaries and its 15 minute timeout.",
         "workflows/ci.yml", ".github"),
    _row("probe-selection", "BI10", "S28",
         "Verify effective options per tier. Exercise both refit halves and the MH lattice on continuous frames.",
         "fight_bench.rs fight_bench/counts.rs lib.rs options.rs", "apps/sapphire_sandbox/src"),
    _row("probe-arms", "BI10", "S28",
         "Compare storm-one and snow-one to clear-one. Force the alternate arms when defaults coincide.",
         "probes.ron", "bench"),
    _row("scale-report", "ED5", "S39",
         "Check median press coverage on DH and MH and include lattice bytes in snow_press_mib.",
         "manifest.rs report.rs", "tools/sapphire_testkit/src/scale"),
    _row("walk-counts", "BI10", "S28",
         "Compare all 24 walks by key. Apply the lavapipe differences separately and retain unexercised cells.",
         "district-ci.txt district-ci-vulkan-lavapipe.txt", "tests/counts"),
    _row("tier-pipelines", "ED5", "S39",
         "Prewarm and reload each tier. Check shelter and lattice overrides on every covered pipeline.",
         "tiers.ron src/lib.rs src/quality.rs src/shaders.rs src/pipelines.rs src/pipeline_builds.rs"),
    _row("balanced-refit", "WL4", "S25",
         "Keep the old cascade until the balanced refit completes. Invalidate a half on a cell or texture change.",
         "src/foliage_field.rs src/foliage_field/tests.rs tests/gpu/shadows/refit.rs"),
    _row("terrain-casters", "BI4", "S28",
         "Replay with the original terrain eye and patch levels. Invalidate on a tile edit or page loss.",
         "src/terrain.rs src/terrain/draw.rs src/terrain/draw_tests.rs src/terrain/quadtree.rs tests/gpu/terrain.rs"),
    _row("receiver-cull", "HI1", "S80",
         "Compare View and Fit at every receiver, including mirrors and head probes. Lose and retry a replay.",
         "src/characters.rs src/renderer.rs src/shadows.rs src/shadows/plan.rs src/shadows/region.rs "
         "tests/gpu/shadows.rs tests/gpu/shadows/view_culled.rs"),
    _row("trail-bounds", "WL11", "S28",
         "Push foliage across the view edge. Check the main view and both caster culls through regrowth.",
         "src/grass_trail.rs src/view_cull.rs src/view_cull/tests.rs tests/gpu/foliage.rs"),
    _row("storm-deck", "HI6", "S81",
         "Compare table and hash exactly. Allow at most one code only on CPU Vulkan and report the difference.",
         "src/shadows/clouds.rs tests/gpu/main.rs tests/gpu/shadows/clouds.rs"),
    _row("shelter", "BI6", "S28",
         "Compare gather and four loads at map edges, off-map and under roofs. Stamps gather in both arms.",
         "shaders/frame.wgsl src/precipitation/gpu_tests.rs tests/gpu/wet.rs"),
    _row("sheet-streaks", "BI6", "S28",
         "Compare hash and table for rain over hail. Account for both tables and dynamic offsets even on Hash.",
         "shaders/precipitation.wgsl src/precipitation.rs tests/gpu/precipitation.rs"),
    _row("cover-window", "WL8", "S26",
         "Check MH window wrap, hash fallback, tier and zone changes and the combined press and lattice charge.",
         "shaders/cover.wgsl shaders/trench.wgsl src/cover_surfaces.rs src/cover_surfaces/lattice.rs "
         "src/foliage.rs src/memory_ledger.rs src/trenches.rs tests/gpu/cover.rs"),
    _row("press-refill", "HI8", "S82",
         "Compare whole and rectangle refills through a lost frame and a trip. Retire the press with the lattice.",
         "shaders/snow_press.wgsl src/snow_press.rs"),
    _row("press-arrival", "WL8", "S26",
         "Trip between rooms without a field. Require one restart and all 512 × 512 texels on arrival.",
         "zone_tests.rs", "crates/sapphire_stage/src/scene"),
    _row("impostor-views", "BI3", "S28",
         "Keep per-pixel impostor selection identical in the depth and colour passes. Include prepass cost.",
         "shaders/foliage.wgsl"),
    _row("golden-impostors", "ED14", "S17",
         "Recapture the three Metal scenes on one host. Verify WARP and lavapipe against their own references.",
         GOLDENS, "tests/golden"),
)


def groups():
    """Return the same assignment records for planning without needing an M6 checkout."""
    return coverage(path for row in _ALL for path in row["paths"])


def coverage(paths):
    """Require each changed path exactly once and return independent JSON rows."""
    wanted = sorted(path for row in _ALL for path in row["paths"])
    if (len(wanted) != TOTAL or len(set(wanted)) != TOTAL or sorted(paths) != wanted
            or len({row["group"] for row in _ALL}) != len(_ALL)):
        raise ValueError("expected 63 distinct paths with one owner each in the line 78 review")
    return [dict(row, paths=row["paths"].copy()) for row in _ALL]


def _check_controls(repo, baseline, revision):
    if __package__:
        from . import m7_m6_evidence as evidence
    else:
        import m7_m6_evidence as evidence

    before, after = evidence.snapshot(repo, baseline), evidence.snapshot(repo, revision)
    old, new = evidence.count_cells(before[0]), evidence.count_cells(after[0])
    walks = {walk for walk, _ in old}
    added = {"refit first half triangles", "refit second half triangles", "cover lattice cells"}
    if (len(walks) != 24 or len(new) != 10640 or not old.keys() <= new.keys()
            or new.keys() - old.keys() != set(product(walks, added))
            or sum(old[key] != new[key] for key in old) != 515
            or any(new[walk, name] is not None for walk in walks
                   for name in ("refit second half triangles", "cover lattice cells"))):
        raise ValueError("unexpected line 78 walk counts or coverage")

    def images(snapshot):
        return evidence.golden_inventory(*snapshot[1:], evidence.LINE77_SCENES,
                                         mobile_only_count=evidence.LINE77_MOBILE_SCENES)[1]

    previous, current = images(before), images(after)
    if (before[1] != after[1] or previous.keys() != current.keys()
            or {name for name in current if previous[name] != current[name]} != set(GOLDENS)):
        raise ValueError("unexpected line 78 scene or golden changes")


def check_line78(repo):
    """Check pinned Git evidence independently of any native playback."""
    if __package__:
        from . import m7, m7_check, m7_release_review
    else:
        import m7
        import m7_check
        import m7_release_review

    report = m7_release_review.inventory(repo, m7.M6_LINE78)
    delta = report.get("line78", {})
    if (report["mode"] != "rehearsal" or report["revision"] != m7.M6_LINE78
            or report["baseline"] != m7_check.DEVELOPMENT or report["tag_object"] is not None
            or report["release_handoff"] != "unverified" or report["changed_rows"] != 11
            or report["missing_or_wrong_type"] or report["review_writer_versions"]
            or delta.get("baseline") != m7.M6_LINE77 or delta["revision"] != m7.M6_LINE78
            or (delta["paths"], delta["watched"], delta["outside_watches"]) != (TOTAL, 9, 54)
            or m7_check.line46_digest(report) != "11b84f41223462eeb01c268ae88b3f2691ead5d3e7b4891f4f2743b4a3647164"
            or m7_check.path_digest(report) != "844526df67f00d6de08e9aa91a3692ded0611dcd0dcb80710a4ccfa0548bf19e"):
        raise ValueError("M6 line 78 differs from the reviewed source inventory")
    packages, _, scenarios, _, _ = m7.parse()
    for row in delta["groups"]:
        owner, scenario = row["owner"], row["scenario"]
        if owner not in packages or scenario not in scenarios or owner not in scenarios[scenario]["packages"]:
            raise ValueError(f"Line 78 owner mismatch at {owner}, {scenario}")
    _check_controls(repo, m7.M6_LINE77, m7.M6_LINE78)
    print(f"Line 78 supplement passed. {TOTAL} changed paths in {len(delta['groups'])} groups, "
          "10,640 count rows and three changed Metal references. Release unverified.")
