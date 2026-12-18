"""Compare full pipeline keys from two sandbox logs for M6 exit 7."""

import argparse
from pathlib import Path
import re
import sys


def inventory(path):
    lines = path.read_text(encoding="utf-8").splitlines()
    loads = [line for line in lines if " load pipelines " in line]
    if len(loads) != 1:
        raise ValueError(f"{path} needs exactly one load")
    fields = dict(re.findall(r'(\w+)="?([\w-]+)', loads[0]))
    keys = [line.split(" inventory-key ", 1)[1] for line in lines if " inventory-key " in line]
    if not keys or len(set(keys)) != len(keys) or len(keys) != int(fields["built"]):
        raise ValueError(f"{path} has missing or duplicate full keys")
    if fields["built_twice"] != "0":
        raise ValueError(f"{path} built a pipeline twice")
    if fields["tier"] not in ("desktop-high", "desktop-low", "mobile-high", "mobile-low"):
        raise ValueError(f"{path} has an unknown tier")
    if fields["dev"] not in ("true", "false"):
        raise ValueError(f"{path} has no known build policy")
    return (fields["tier"], fields["dev"]), set(keys)


def wet_additions(tier, dry):
    """The district night at 23:00 keeps all dry keys and adds these variants."""
    sky = set()
    environment = set()
    foliage = set()
    for key in dry:
        if key.startswith("sky: sky SKY_DISCS=1 "):
            suffix = "SKY_AURORA_BANDS=" if tier == "mobile-low" else "SKY_CIRRUS="
            sky.add(key.replace(suffix, "SKY_OPTICS=1 " + suffix, 1))
        elif key.startswith("mesh: environment ") and re.search(r"\(vs_environment fs_(?:environment|opaque) ", key):
            wet = "WET_SURFACES=1 RAIN_RINGS=1 "
            if tier.startswith("desktop"):
                wet += "SCREEN_REFLECTIONS=1 "
            environment.add(re.sub(r" (Float32x3|Unorm16x4) ", r" " + wet + r"\1 ", key))
        elif tier != "mobile-low" and key.startswith("mesh: foliage ") and "(vs_foliage " in key:
            foliage.add(key.replace("CAPSULE_AO=", "FOLIAGE_WEATHER=3 CAPSULE_AO=", 1))
    if (len(sky), len(environment), len(foliage)) != (8, 2, 0 if tier == "mobile-low" else 2):
        raise ValueError(f"{tier} dry inventory lacks the district night families")
    added = sky | environment | foliage
    if dry & added:
        raise ValueError(f"{tier} dry inventory already includes wet variants")
    return added


def changes(path):
    """One reviewed edit per line, a package name, a tab and a signed full key."""
    edits = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        package, sep, edit = line.partition("\t")
        if not sep or not package.strip() or not edit.startswith(("+", "-")) or edit in edits:
            raise ValueError(f"{path} invalid or repeated edit {line!r}")
        edits.add(edit)
    return edits


def compare(before, after, expected):
    actual = {"+" + key for key in after - before} | {"-" + key for key in before - after}
    if actual != expected:
        raise ValueError("\n".join(
            [f"undeclared {key}" for key in sorted(actual - expected)]
            + [f"missing {key}" for key in sorted(expected - actual)]
        ))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--changes", type=Path, help="reviewed package and signed full key, tab-separated")
    group.add_argument("--wet", action="store_true", help="dry and wet district night at the same revision")
    args = parser.parse_args()
    try:
        identity, before = inventory(args.before)
        other, after = inventory(args.after)
        if identity != other:
            raise ValueError(f"tier or features differ: {identity} and {other}")
        expected = changes(args.changes) if args.changes else set()
        if args.wet:
            expected = {"+" + key for key in wet_additions(identity[0], before)}
        compare(before, after, expected)
    except (KeyError, ValueError, OSError) as error:
        sys.exit(f"inventory check failed: {error}")
    print(f"{identity[0]} dev={identity[1]}: {len(before)} to {len(after)} keys, {len(expected)} declared changes")


if __name__ == "__main__":
    main()
