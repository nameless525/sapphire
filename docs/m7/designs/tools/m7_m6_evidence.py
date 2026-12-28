"""Join M6 benchmark and development references offline. No timing or budget credit."""
from collections import Counter
from hashlib import sha256
from itertools import product
import re
import subprocess

if __package__:
    from . import m7
else:
    import m7


# Development probe bytes per draw and pipeline prewarm counts, in tier order.
TIERS = {"desktop-high": (31457280, 220), "desktop-low": (31457280, 220),
         "mobile-high": (7864320, 212), "mobile-low": (1966080, 179)}
FROXELS = {"froxel frame lights", "froxel lights left to beams", "froxels lit"}
ADDED = FROXELS | {"floater contacts", "floater ground queries", "floater ground stops"}
ACTIVE = {"precipitation drops", "fog volumes drawn", "dark fog volumes drawn"}
INACTIVE = {"cover snow", "animation jobs"}
SCENES = {"nature-golden-hour", "froxel-shafts-golden-hour", "froxel-shafts-golden-hour-desktop-low",
          "froxel-night-lamps", "froxel-night-lamps-desktop-low"}
CHANGED = {"metal": 83, "dx12-warp": 70, "vulkan-lavapipe": 70}
# Line 46 (185b06b4) and Line 47 (4aee1aae) scene/PNG/counter pins.
LINE46_SCENES = 691
LINE46_LAVAPIPE_COUNTS = "tests/counts/district-ci-vulkan-lavapipe.txt"
LINE47_SCENES = 700
LINE47_MOBILE_SCENES = 7
LINE47_PNGS = 2086  # 700 Metal + 693 lavapipe + 693 WARP
LINE47_NATURE_CHANGED = 792
LINE77_SCENES = 742
LINE77_MOBILE_SCENES = 8
LINE77_PNGS = 2210  # 742 Metal + 734 lavapipe + 734 WARP
LINE77_COUNTS = (24, 441, 10568)  # Walks, counters and rows. The table is no longer dense.
LINE77_CHANGED = 1000  # Of the 6,608 cells shared with line 47
# A pinned effects walk has no zone and builds no pipelines after its warm-up.
LINE77_ABSENT = {(f"fight-effects-heavy-{tier}-noon", name)
                 for tier in ("desktop-high", "mobile-low")
                 for name in ("entities in the zone", "entities placed", "entities removed",
                              "frames waiting on a pipeline", "pipelines built on first use",
                              "pipelines built on the frame's thread", "pipelines prewarmed", "pipelines rebuilt")}
# NUL-joined raw inputs from snapshot(), benchmark then development. Also catches
# value or image swaps preserving every aggregate and the set of changed paths.
DIGEST = "037bf3b518036dda960af66f811f0511b70f13e1fd997a79228a8b048b93075b"


def snapshot(repo, revision):
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("expected full M6 commit ID")

    def git(*args):
        try:
            return subprocess.check_output(
                ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo), *args],
                env=m7.git_env(), stderr=subprocess.PIPE)
        except subprocess.CalledProcessError as exc:
            raise ValueError(f"M6 references at {revision}: {exc.stderr.decode(errors='replace')}") from exc

    return (git("cat-file", "blob", f"{revision}:tests/counts/district-ci.txt"),
            git("cat-file", "blob", f"{revision}:tests/golden/scenes.ron"),
            git("ls-tree", "-rz", f"{revision}:tests/golden"))


def count_cells(data):
    cells = {}
    for number, line in enumerate(data.decode().splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        row = re.fullmatch(r"([a-z-]+) \| ([a-z0-9'+ -]+) \| (?:not exercised|"
                           r"p50 ([0-9]+) p95 ([0-9]+) worst ([0-9]+) total ([0-9]+))", line)
        if not row:
            raise ValueError(f"invalid district-ci.txt row {number}")
        key = row[1], row[2]
        value = tuple(map(int, row.groups()[2:])) if row[3] else None
        if key in cells or (value and tuple(sorted(value)) != value):
            raise ValueError(f"duplicate or inconsistent counts for {key}")
        cells[key] = value
    return cells


def counts(data, development):
    walks = {f"{tier}-{time}" for tier in TIERS for time in ("dusk", "night")}
    walks.update(f"nature-{tier}-dusk" for tier in TIERS)
    if development:
        walks.update(f"nature-all-{tier}-dusk" for tier in TIERS)
    cells = count_cells(data)
    names = {name for _, name in cells}
    if len(names) != (413 if development else 407) or cells.keys() != set(product(walks, names)):
        raise ValueError("incomplete district-ci.txt walk × counter matrix")
    return cells, names


def compare_counts(before, after):
    old, names = counts(before, False)
    new, current = counts(after, True)
    if current != names | ADDED or any(value is not None for (_, k), value in new.items() if k in ADDED):
        raise ValueError("expected six unexercised floater and froxel counters")
    if not ACTIVE | INACTIVE | {"pipelines prewarmed", "water frames under water"} <= names:
        raise ValueError("missing nature walk controls")
    changed = {key for key in old if old[key] != new[key]}
    if changed != {(f"nature-{tier}-dusk", "probe key bytes") for tier in TIERS}:
        raise ValueError("expected changes only to four nature probe key bytes rows")
    for tier, (size, prewarm) in TIERS.items():
        walk, full = f"nature-{tier}-dusk", f"nature-all-{tier}-dusk"
        for cells, name, amount, draws in ((old, walk, size // 2, 1140), (new, walk, size, 1140),
                                            (new, full, size, 1200)):
            if (cells[name, "probe key bytes"] != (amount,) * 3 + (amount * draws,)
                    or cells[name, "pipelines prewarmed"] != (prewarm,) * 4):
                raise ValueError(f"unexpected probe or prewarm reference for {name}")
        if (new[full, "water frames under water"] != (0, 0, 1, 22)
                or any(not new[full, k] or not new[full, k][-1] for k in ACTIVE)
                or any(new[full, k] is not None for k in INACTIVE)):
            raise ValueError(f"unexpected coverage for {full}")


def golden(manifest, tree, count):
    # The pinned RON has one named block per scene. Only inspect those names.
    text = manifest.decode()
    names = re.findall(r'^ {12}\(\n {16}name: "([a-z0-9-]+)",$', text, re.M)
    if len(names) != count or len(set(names)) != count or text.count("name:") != count:
        raise ValueError(f"expected {count} unique named scene blocks")
    expected = {f"{n}.{family}.png" for n in names for family in CHANGED}
    files = {}
    entries = tree.decode().split("\0")
    if entries.pop() != "":
        raise ValueError("truncated golden tree")
    for entry in entries:
        blob = re.fullmatch(r"100644 blob ([0-9a-f]{40})\t([^/]+)", entry)
        if not blob or blob[2] in files:
            raise ValueError("expected unique regular golden blobs")
        files[blob[2]] = blob[1]
    if files.pop("scenes.ron", None) is None or files.keys() != expected:
        raise ValueError("golden names do not match scene × backend matrix")
    return set(names), files


def golden_inventory(manifest, tree, count, *, mobile_only_count=0):
    """Validate scene names and backend PNG matrix, allowing Metal-only mobile cook scenes."""
    text = manifest.decode()
    names = re.findall(r'^ {12}\(\n {16}name: "([a-z0-9-]+)",$', text, re.M)
    if len(names) != count or len(set(names)) != count or text.count("name:") != count:
        raise ValueError(f"expected {count} unique named scene blocks")
    files = {}
    entries = tree.decode().split("\0")
    if entries.pop() != "":
        raise ValueError("truncated golden tree")
    for entry in entries:
        blob = re.fullmatch(r"100644 blob ([0-9a-f]{40})\t([^/]+)", entry)
        if not blob or blob[2] in files:
            raise ValueError("expected unique regular golden blobs")
        files[blob[2]] = blob[1]
    if files.pop("scenes.ron", None) is None:
        raise ValueError("missing scenes.ron in golden tree")
    if mobile_only_count == 0:
        expected = {f"{n}.{family}.png" for n in names for family in CHANGED}
        if files.keys() != expected:
            raise ValueError("golden names do not match scene × backend matrix")
    else:
        name_set = set(names)
        valid_keys = {f"{n}.{family}.png" for n in name_set for family in CHANGED}
        if not files.keys() <= valid_keys:
            raise ValueError("golden names contain unknown scene or backend PNGs")
        metal_scenes = {n for n in name_set if f"{n}.metal.png" in files}
        dx12_scenes = {n for n in name_set if f"{n}.dx12-warp.png" in files}
        vk_scenes = {n for n in name_set if f"{n}.vulkan-lavapipe.png" in files}
        non_mobile = count - mobile_only_count
        if (len(metal_scenes) != count
                or dx12_scenes != vk_scenes
                or len(dx12_scenes) != non_mobile):
            raise ValueError(
                f"unexpected line-47 golden backend matrix: metal={len(metal_scenes)}, "
                f"dx12={len(dx12_scenes)}, vk={len(vk_scenes)}"
            )
    return set(names), files


def check_line46(repo, development, line46):
    """Verify Line 46 scene expansion (686 -> 691) and lavapipe count file presence."""
    dev_snap = snapshot(repo, development)
    l46_snap = snapshot(repo, line46)
    dev_names, _ = golden_inventory(*dev_snap[1:], 686)
    l46_names, l46_files = golden_inventory(*l46_snap[1:], LINE46_SCENES)
    if not dev_names < l46_names or len(l46_names - dev_names) != LINE46_SCENES - 686:
        raise ValueError("unexpected line 46 scene set")
    try:
        lavapipe = subprocess.check_output(
            ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo),
             "cat-file", "blob", f"{line46}:{LINE46_LAVAPIPE_COUNTS}"],
            env=m7.git_env(), stderr=subprocess.PIPE,
        )
    except subprocess.CalledProcessError as exc:
        raise ValueError(f"missing {LINE46_LAVAPIPE_COUNTS} at line 46") from exc
    if not lavapipe.strip():
        raise ValueError(f"empty {LINE46_LAVAPIPE_COUNTS} at line 46")
    return l46_names, l46_files


def check_line47(repo, line46, line47):
    """Verify Line 47 scene expansion (691 -> 700, 2,086 PNGs) and nature walk counter delta."""
    l46_snap = snapshot(repo, line46)
    l47_snap = snapshot(repo, line47)
    l46_names, _ = golden_inventory(*l46_snap[1:], LINE46_SCENES)
    l47_names, l47_files = golden_inventory(*l47_snap[1:], LINE47_SCENES,
                                            mobile_only_count=LINE47_MOBILE_SCENES)
    if len(l47_files) != LINE47_PNGS or not l46_names < l47_names:
        raise ValueError("unexpected line 47 golden scenes or PNG total")
    old_cells, _ = counts(l46_snap[0], True)
    new_cells, _ = counts(l47_snap[0], True)
    nature_changed = sum(
        1 for (walk, name), val in new_cells.items()
        if walk.startswith("nature-") and old_cells.get((walk, name)) != val
    )
    if nature_changed != LINE47_NATURE_CHANGED:
        raise ValueError(f"expected {LINE47_NATURE_CHANGED} changed nature counters at line 47, got {nature_changed}")
    return l47_names, l47_files, nature_changed


def check_line77(repo, line47, line77):
    """Verify the 742 scenes, 2,210 PNGs and sparse 24-walk count table at line 77."""
    before, after = snapshot(repo, line47), snapshot(repo, line77)
    old_names, _ = golden_inventory(*before[1:], LINE47_SCENES, mobile_only_count=LINE47_MOBILE_SCENES)
    names, files = golden_inventory(*after[1:], LINE77_SCENES, mobile_only_count=LINE77_MOBILE_SCENES)
    if len(files) != LINE77_PNGS or not old_names < names:
        raise ValueError("unexpected line 77 golden scenes or PNG total")
    old, _ = counts(before[0], True)
    new = count_cells(after[0])
    walks, counters = {walk for walk, _ in new}, {name for _, name in new}
    if (len(walks), len(counters), len(new)) != LINE77_COUNTS or \
            set(product(walks, counters)) - new.keys() != LINE77_ABSENT or not old.keys() <= new.keys():
        raise ValueError("unexpected line 77 count table")
    changed = sum(old[key] != new[key] for key in old)
    if changed != LINE77_CHANGED:
        raise ValueError(f"expected {LINE77_CHANGED} changed counters at line 77, got {changed}")
    print(f"M6 line 77 verified: {LINE77_SCENES} scenes, {LINE77_PNGS:,} PNGs, {LINE77_MOBILE_SCENES} mobile cook, "
          f"{len(new):,} count rows, {changed:,} shared cells changed.")


def check(repo, benchmark, development, *, line46=None, line47=None):
    before, after = snapshot(repo, benchmark), snapshot(repo, development)
    compare_counts(before[0], after[0])
    names, old = golden(*before[1:], 681)
    current, new = golden(*after[1:], 686)
    if current != names | SCENES:
        raise ValueError("unexpected added or removed M6 scenes")
    changed = Counter(path.split(".")[1] for path in old if old[path] != new[path])
    if changed != CHANGED:
        raise ValueError(f"unexpected golden reference changes by backend: {changed}")
    if sha256(b"\0".join(before + after)).hexdigest() != DIGEST:
        raise ValueError("M6 reference data or golden blob identities changed")
    print(f"M6 counts 12×407 → 16×413, four probe rows doubled, 48/48 froxel cells unexercised. "
          f"Goldens 681 → 686 scenes × 3 backends, {sum(changed.values())} PNGs changed, "
          f"{len(new) - len(old)} added. Static references only. No repricing credit.")
    if line46 is not None:
        check_line46(repo, development, line46)
        print(f"M6 line 46 verified: 686 → {LINE46_SCENES} scenes, {LINE46_LAVAPIPE_COUNTS} present.")
    if line47 is not None:
        if line46 is None:
            raise ValueError("line47 check requires line46 commit ID")
        _, _, nature_changed = check_line47(repo, line46, line47)
        print(f"M6 line 47 verified: {LINE46_SCENES} → {LINE47_SCENES} scenes ({LINE47_PNGS} PNGs, "
              f"{LINE47_MOBILE_SCENES} mobile cook), {nature_changed} nature walk counters changed.")
