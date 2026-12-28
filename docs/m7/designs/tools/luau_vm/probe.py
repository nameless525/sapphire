"""Build the stock and floor controls from the verified local Luau 0.740 source."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from luau_check import PARTS, luau_source


def build(work):
    src = luau_source()
    for part in PARTS:
        shutil.copytree(src / part, work / part)
    mem = work / "VM/src/lmem.cpp"
    code = mem.read_text()
    for size in (16, 32):
        old = f"{size} * 1024 - kExternalAllocatorMetaDataReduction"
        if code.count(old) != 1:
            raise ValueError("Luau page constants changed")
        code = code.replace(old, "4096")
    mem.write_text(code)

    cxx = os.environ.get("CXX", "c++")
    flags = [cxx, "-std=c++17", "-O2", "-DNDEBUG", "-ffp-contract=off", '-DLUA_API=extern "C"',
             "-DLUAI_MAXCSTACK=1000000", "-DLUA_USE_LONGJMP=1", "-DLUA_UTAG_LIMIT=16",
             "-DLUA_LUTAG_LIMIT=16", "-DLUA_MEMORY_CATEGORIES=16", "-DLUA_EXECUTION_CALLBACK_STORAGE=64",
             "-IVM/src", *(f"-I{part}/include" for part in PARTS)]
    print(subprocess.check_output([cxx, "--version"], text=True).splitlines()[0], flush=True)

    def compile_unit(source):
        obj = work / f"{source.parent.parent.name}-{source.stem}.o"
        subprocess.run([*flags, "-c", source, "-o", obj], check=True, cwd=work)
        return obj

    units = sorted(p for part in PARTS for p in (work / part / "src").glob("*.cpp"))
    with ThreadPoolExecutor(max_workers=4) as pool:
        objects = list(pool.map(compile_unit, [*units, HERE / "probe.cpp"]))
    for variant in ("stock", "floor"):
        if variant == "floor":
            subprocess.run(["patch", "-p1", "-i", HERE / "floors.patch"], cwd=work, check=True)
            compile_unit(work / "VM/src/ldo.cpp")
            compile_unit(work / "VM/src/lstate.cpp")
        subprocess.run([cxx, *objects, "-o", work / variant], check=True, cwd=work)
        subprocess.run([work / variant, variant], check=True, cwd=work, timeout=30)


if __name__ == "__main__":
    with TemporaryDirectory() as temp:
        build(Path(temp))
