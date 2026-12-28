"""Rebuild the six-arm resident control in scratch, sharing the existing Rust fixtures."""
import argparse
from itertools import permutations
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


HERE = Path(__file__).resolve().parent
PARENT = HERE.parent
ROOT = PARENT.parent


def method(source, name):
    """Take one unmodified method from the pinned experiment, including its body."""
    if name == "adaptive":
        source = source[:source.index("impl Reservation {")]
    starts = [s for s in source.splitlines() if s.startswith(("    fn " + name + "(",
                                                            "    fn " + name + "<const "))]
    if len(starts) != 1:
        raise ValueError(f"expected one source for {name}")
    start = source.index(starts[0])
    return source[start:source.index("\n    }", start) + 6] + "\n"


def build(work, checked):
    # The reference includes the same radix helper and packed table as the candidate.
    path = work / "resident.rs"
    shutil.copyfile(ROOT / path.name, path)
    shutil.copyfile(ROOT / "radix.rs", work / "radix.rs")
    patches = (PARENT / "cursor.patch", HERE / "group.patch", HERE / "words.patch", HERE / "parity.patch")
    for patch in patches:
        subprocess.run(["patch", "-s", "-F", "0", path], input=patch.read_bytes(), check=True,
                       cwd=work, stdout=subprocess.PIPE)
        if patch.name == "cursor.patch":
            previous = path.read_text(encoding="utf-8")
        if patch.name == "group.patch":
            grouped = path.read_text(encoding="utf-8")
        if patch.name == "words.patch":
            words = path.read_text(encoding="utf-8")

    # Preserve the previous four-lane path and radix order in the same binary.
    overlap = method(previous, "insert_tie").replace("fn insert_tie<", "fn overlap<")
    table = "#[inline(always)]\n" + overlap
    bench = ""
    for label, version in (("original", previous), ("group", grouped), ("words", words)):
        adaptive = method(version, "adaptive").replace("fn adaptive<", f"fn {label}_adaptive<")
        fast = method(version, "fast").replace("fn fast<", f"fn {label}_fast<")
        wrapper = method(version, "candidate").replace("fn candidate<", f"fn {label}<")
        table += adaptive.replace(".fast::", f".{label}_fast::")
        table += fast if label == "words" else fast.replace(".insert_tie::", ".overlap::")
        bench += wrapper.replace(".adaptive::", f".{label}_adaptive::")
    radix = method((ROOT / "radix.rs").read_text(encoding="utf-8"), "radix")
    direct = radix.replace("fn radix(", "fn compact_radix(").replace("self.scatter(", "self.settle(")
    tests = (PARENT / "paired.rs").read_text(encoding="utf-8").split("fn paired()", 1)[0]
    source = path.read_text(encoding="utf-8")
    # Only the unpatched resident.rs scatters without branches. No arm here uses it.
    unused = "    #[inline(always)]\n" + method(source, "scatter_branchless") + "\n"
    if source.count(unused) != 1:
        raise ValueError("branchless scatter changed, review before rebuilding")
    source = source.replace(unused, "")
    anchor = '        Some("--bench") => {'
    if source.count(anchor) != 1 or "self.settle(" not in direct:
        raise ValueError("resident controls changed, review before rebuilding")
    source = source.replace(anchor, '        Some("--compare") => compare(),\n' + anchor)
    order = [list(p) for p in permutations(range(6))]
    source += (
        "impl<const M: usize> Table<M> {\n" + table + direct + "}\n"
        + "impl<const M: usize> Bench<M> {\n" + bench + "}\n" + tests
        + f"const ORDERS: [[usize; 6]; 720] = {order};\n"
        + (HERE / "compare.rs").read_text(encoding="utf-8"))
    path.write_text(source, encoding="utf-8")
    binary = work / "experiment"
    command = ["rustc", "+1.99.0", "--edition", "2024", "-Dwarnings", "-O"]
    if checked:
        command += ["-Cdebug-assertions=yes", "-Coverflow-checks=yes"]
    subprocess.run([*command, path, "-o", binary], check=True, cwd=work)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--capture", choices=("1", "2"), help="time one independent seed set, CSV on stdout")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="m7-resident-") as tmp:
        binary = build(Path(tmp), checked=not args.capture)
        subprocess.run([binary, "--check"], check=True)
        subprocess.run([binary, "--compare", *(["--capture", args.capture] if args.capture else [])],
                       check=True)


if __name__ == "__main__":
    main()
