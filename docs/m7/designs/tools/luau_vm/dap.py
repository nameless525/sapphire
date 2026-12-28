"""Build and run the debugger controls against the pinned, unmodified Luau crate."""
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from luau_check import PARTS, luau_source


def main():
    root = luau_source()
    cxx = os.environ.get("CXX", "c++")
    print(subprocess.check_output([cxx, "--version"], text=True).splitlines()[0], flush=True)
    with TemporaryDirectory() as work:
        binary = Path(work) / "dap"
        sources = sorted(p for part in PARTS for p in (root / part / "src").glob("*.cpp"))
        subprocess.run([cxx, "-std=c++17", "-O1", "-DNDEBUG", "-ffp-contract=off",
                        *(f"-I{root / part / 'include'}" for part in PARTS), f"-I{root / 'VM/src'}",
                        HERE / "dap.cpp", *sources, "-o", binary], check=True)
        subprocess.run([binary], check=True, timeout=30)


if __name__ == "__main__":
    main()
