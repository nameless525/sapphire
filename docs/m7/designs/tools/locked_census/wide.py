"""Check the separate eight-habitat trial and optionally measure its warm host costs."""
import argparse
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
if __package__:
    from . import run
else:
    sys.path.insert(0, str(HERE))
    import run


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--sanitize", action="store_true",
                        help="run bounds and undefined behavior checks without collecting timings")
    args = parser.parse_args()
    compiler = ["clang++", "-O3", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off"]
    if args.sanitize:
        compiler.extend(["-fsanitize=undefined,bounds", "-fno-sanitize-recover=all", "-fno-omit-frame-pointer"])
    print(platform.system(), platform.release(), platform.machine())
    print(subprocess.check_output(["clang++", "--version"], text=True).splitlines()[0])
    print(" ".join(compiler), "wide.cpp")
    with tempfile.TemporaryDirectory(dir="/private/tmp" if sys.platform == "darwin" else None) as work:
        binary = Path(work) / "wide"
        subprocess.run([*compiler, HERE / "wide.cpp", "-o", binary], check=True)
        blob = subprocess.check_output([binary, "--dump"], timeout=30)
        # Require identical real opening, staged and folded bytes at all three
        # legal starts before routing the matching result to the Python oracle.
        control = blob[:30 * run.ROW.size]
        if len(control) != 30 * run.ROW.size or blob != control * 4:
            raise ValueError("4/4/2, 8/2, 1/8/1 and 2/8 differ or have incomplete exports")
        print("4/4/2, 8/2, 1/8/1 and 2/8 matched byte for byte")
        run.oracle(control)
        sys.stdout.flush()
        subprocess.run([binary, *(["--check"] if args.sanitize else [])], check=True, timeout=120)


if __name__ == "__main__":
    main()
