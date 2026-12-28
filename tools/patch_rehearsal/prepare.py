"""Makes the two releases exit test 8 rehearses a patch between (docs/m6-exit-run.md), by counts.

Release 1 is the desktop cook with the benchmark's district beside it; release 2 is the same but for one texture of
the district with its levels and one document (`patch_successor`, an example of `sapphire_pipeline`). Both are signed
with the test seed and laid out as a host serves them, and release 1 is laid out as an app ships it. It prints the
district's parts, the parts the patch touches with their bytes (what an install of it writes, and the room it asks
for less its reserve) and what `release --patch-from` counts to fetch. Nothing in it is timed.

  python3 -I tools/patch_rehearsal/prepare.py [--content target/content/desktop] [--district target/bench/budget/desktop]
      [--pack zone_district] [--cap <bytes>] [--bin target/tools] [--out target/patch-rehearsal]

From a checkout's root, after `cargo xtask content`, `cargo xtask bench-content --preset budget` and

  cargo build --profile tools --locked -p sapphire_pipeline --bin sapphire_pipeline --example patch_successor

`--cap` cuts the district again in parts of at most that many bytes (the packer's own cut by default), so the `ci`
district, a part alone, rehearses in several. It replaces `--out` whole. On macOS its copies are clones.
"""
import argparse
import os
import shutil
import subprocess
import sys

TEST_SEED = "50" * 32  # sapphire_patch's TEST_KEY's seed: a test release, which no store build trusts
HEADER = 256  # sapphire_assets::pack::HEADER_LEN
HEADER_HASH = slice(128, 160)
MARKER = ".patch-rehearsal"  # what says a folder is this script's to replace


def run(cmd, log=None, env=None):
    done = subprocess.run(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if log:
        with open(log, "w", encoding="utf-8") as f:
            f.write(done.stdout)
    if done.returncode != 0:
        sys.exit(f"{done.stdout}failed ({done.returncode}): {' '.join(cmd)}")
    return done.stdout


def clone(source, target):
    """Copies a file or a folder, sharing its blocks where the disk can."""
    run(["cp", "-cR" if sys.platform == "darwin" else "-R", source, target])


def part_of(name, pack):
    """Whether the file `name` is a part of `pack`: `<pack>.spack` or `<pack>.<n>.spack`."""
    stem, extension = os.path.splitext(name)
    return extension == ".spack" and (stem == pack or (stem.startswith(pack + ".") and stem[len(pack) + 1 :].isdigit()))


def parts(cook, pack):
    """The pack's parts in `cook`: each name's bytes and header hash."""
    found = {}
    for name in sorted(os.listdir(cook)):
        if part_of(name, pack):
            path = os.path.join(cook, name)
            with open(path, "rb") as f:
                found[name] = (os.path.getsize(path), f.read(HEADER)[HEADER_HASH].hex())
    return found


def share_packs(cook, host):
    """Puts a clone of each of the cook's packs in place of the whole copy publishing made."""
    for name in os.listdir(cook):
        if name.endswith(".spack"):
            path = os.path.join(cook, name)
            with open(path, "rb") as f:
                header = f.read(HEADER)
            copy = os.path.join(host, "packs", header[HEADER_HASH].hex() + ".spack")
            os.remove(copy)
            clone(path, copy)


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--content", default="target/content/desktop", help="the desktop cook")
    args.add_argument("--district", default="target/bench/budget/desktop", help="the folder holding the pack's parts")
    args.add_argument("--pack", default="zone_district", help="the pack the patch edits")
    args.add_argument("--cap", type=int, help="cut the pack again at this many bytes a part")
    args.add_argument("--bin", default="target/tools", help="where cargo built the tools profile")
    args.add_argument("--out", default="target/patch-rehearsal", help="the folder it makes, replaced whole")
    parsed = args.parse_args()
    if parsed.cap is not None and parsed.cap <= 0:
        args.error("--cap must be positive")
    args = parsed
    out = args.out
    pipeline = os.path.join(args.bin, "sapphire_pipeline")
    successor = os.path.join(args.bin, "examples", "patch_successor")
    for path in (pipeline, successor):
        if not os.path.exists(path):
            sys.exit(f"{path} isn't built: see this script's head")
    district = parts(args.district, args.pack) if os.path.isdir(args.district) else {}
    if not district:
        sys.exit(f"{args.district} holds no {args.pack}.spack: cook it (see this script's head)")
    root = os.path.realpath(out)
    for source in (args.content, args.district, args.bin):
        resolved = os.path.realpath(source)
        if os.path.commonpath((root, resolved)) in (root, resolved):
            sys.exit(f"{out} overlaps {source}: name another folder with --out")
    if os.path.exists(out):
        marker = os.path.join(out, MARKER)
        if os.path.islink(marker) or not os.path.isfile(marker):
            sys.exit(f"{out} isn't a rehearsal's folder, so it isn't replaced: name another with --out")
        shutil.rmtree(out)
    os.makedirs(os.path.join(out, "logs"))
    open(os.path.join(out, MARKER), "w", encoding="utf-8").close()

    cap = [str(args.cap)] if args.cap is not None else []
    first, second = os.path.join(out, "cook-1"), os.path.join(out, "cook-2")
    clone(args.content, first)
    for name in parts(first, args.pack):
        os.remove(os.path.join(first, name))
    for name in district:
        clone(os.path.join(args.district, name), os.path.join(first, name))
    run([successor, "cut", first, args.pack, *cap], log=os.path.join(out, "logs", "cut.log"))
    clone(first, second)
    edit = run([successor, "edit", second, args.pack, *cap], log=os.path.join(out, "logs", "edit.log"))
    print(edit.splitlines()[0])

    before, after = parts(first, args.pack), parts(second, args.pack)
    touched = [name for name in after if before.get(name) != after[name]]
    sizes = [size for size, _ in before.values()]
    print(f"{args.pack}: {len(before)} parts, {sum(sizes)} bytes, the largest {max(sizes)}")
    print(f"touched: {', '.join(touched)}; an install writes {sum(after[name][0] for name in touched)} bytes")

    host = os.path.join(out, "host")
    env = dict(os.environ, SAPPHIRE_RELEASE_KEY=TEST_SEED)
    release = [pipeline, "release", "--expires", "2099-01-01", "--min-build", "0", "--out", host]
    run([*release, "--packs", first, "--release-version", "1"], os.path.join(out, "logs", "release-1.log"), env)
    share_packs(first, host)
    released = os.path.join(host, "manifests", "1.smanifest")
    patch = ["--packs", second, "--release-version", "2", "--patch-from", released]
    print(run([*release, *patch], os.path.join(out, "logs", "release-2.log"), env).rstrip())
    share_packs(second, host)

    app = os.path.join(out, "app")
    clone(first, app)
    shutil.copyfile(released, os.path.join(app, "release.smanifest"))
    print(f"ready: {out}; the timed step is tools/patch_rehearsal/rehearse.py")


if __name__ == "__main__":
    main()
