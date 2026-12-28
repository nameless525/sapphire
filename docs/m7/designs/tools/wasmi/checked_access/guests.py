"""Builds the C guests of the laboratory and lists its rosters. verify.py --checked-access calls it.

clang and wasm-ld come from CLANG and WASM_LD, else from PATH. The clang must know the wasm32 target; that of Xcode
does not. The bytes of the guests, and so every figure of guests.txt, belong to the compiler in its first line.
"""
import os
from pathlib import Path
import random
import re
import shutil
import subprocess


HERE = Path(__file__).resolve().parent / "guests"
NAMES = ("price", "quest", "director", "flood")
FLAGS = ("--no-default-config --target=wasm32 -nostdlib -ffreestanding -fno-builtin -mcpu=mvp -Wl,--no-entry "
         "-Wl,--strip-all -Wl,--compress-relocations -Wl,--global-base=12288 -Wl,-z,stack-size=1024 "
         "-Wl,--no-stack-first -Wl,--initial-memory=65536 -Wl,--max-memory=65536").split()
# name: copies, one function for each copy or a single one, level, sources in turn
LARGER = {
    "split2": (2, "split", "Oz", NAMES), "split4": (4, "split", "Oz", NAMES), "split8": (8, "split", "Oz", NAMES),
    "split40": (40, "split", "Oz", NAMES), "mix3": (3, "split", "Oz", NAMES), "mixO2_3": (3, "split", "O2", NAMES),
    "one1": (1, "one", "Oz", ("quest",)), "one2": (2, "one", "Oz", ("quest",)), "one3": (3, "one", "Oz", ("quest",)),
    "one4": (4, "one", "Oz", ("quest",)), "one8": (8, "one", "Oz", ("quest",)), "dir5": (5, "one", "Oz", ("director",)),
    "dir7": (7, "one", "Oz", ("director",)), "dq3": (3, "one", "Oz", ("director", "quest")),
    "dq5": (5, "one", "Oz", ("director", "quest")), "fl5": (5, "split", "Oz", ("flood",)),
    "fl6": (6, "split", "Oz", ("flood",)), "fq4": (4, "split", "Oz", ("flood", "price")),
    "pf8": (8, "split", "Oz", ("price", "flood")),
}
MIXED = ("five guests:price-Oz quest-Oz director-Oz flood-Oz pulse-Oz",
         "eight guests:price-Oz quest-Oz director-Oz price-Oz quest-Oz director-Oz flood-Oz pulse-Oz")
ROSTERS = MIXED + (
    "8 pulse:" + "pulse-Oz " * 8, "3 split40:" + "split40 " * 3, "8 mix3:" + "mix3 " * 8, "8 split4:" + "split4 " * 8,
    "8 mixO2_3:" + "mixO2_3 " * 8, "5 one4:" + "one4 " * 5, "2 one8:" + "one8 " * 2, "one8:one8",
    "one4 + 7 split2:one4 " + "split2 " * 7, "one8 + 6 split2:one8 " + "split2 " * 6,
    "dq5 + 6 fl6 + pulse:dq5 " + "fl6 " * 6 + "pulse-Oz", "dir7 + 5 fq4 + 2 pulse:dir7 " + "fq4 " * 5 + "pulse-Oz pulse-Oz",
    "dir7 + 5 fq4 + 2 fn:15:dir7 " + "fq4 " * 5 + "fn:15 fn:15", "dir7 + 5 fq4 + 2 fn:32:dir7 " + "fq4 " * 5 + "fn:32 fn:32",
    "3 dir7:" + "dir7 " * 3)
# The guideline for authors: code before lowering, functions, the largest lowered function
CODE, FUNCTIONS, LARGEST = 10_240, 64, 3_693
# The most temporary memory of a trial load, as in trial.rs
TEMPORARY = 2_097_152


class NoCompiler(Exception):
    """No clang with the wasm32 target, or no wasm-ld."""


def tools():
    clang = os.environ.get("CLANG") or shutil.which("clang")
    if not clang:
        raise NoCompiler("clang is not on this machine. Set CLANG to one with the wasm32 target")
    linker = os.environ.get("WASM_LD") or shutil.which("wasm-ld") or shutil.which("wasm-ld", path=str(Path(clang).parent))
    if not linker:
        raise NoCompiler("wasm-ld is not on this machine. Set WASM_LD")
    try:
        targets = subprocess.check_output([clang, "--print-targets"], text=True, stderr=subprocess.STDOUT)
        version = subprocess.check_output([clang, "--version"], text=True).splitlines()[0]
        link = subprocess.check_output([linker, "--version"], text=True).splitlines()[0]
    except (OSError, subprocess.CalledProcessError) as error:
        raise NoCompiler(f"clang or wasm-ld does not run: {error}") from error
    if "wasm32" not in targets:
        raise NoCompiler(f"{version} has no wasm32 target. Set CLANG to one that has it")
    return clang, linker, f"{version}, {link}"


def larger(copies, mode, names):
    """C source of one guest from copies of the small ones."""
    kind = "__attribute__((noinline))" if mode == "split" else "__attribute__((always_inline))"
    source, calls = ['#include "abi.h"'], []
    for k in range(copies):
        text = (HERE / f"{names[k % len(names)]}.c").read_text(encoding="utf-8")
        text = text.replace('#include "abi.h"', "").replace("EXPORT i32 tick", f"{kind} static i32 tick")
        found = re.findall(r"\b(Good|Row|Obj|Pick|State|floor_price|need|watch|reward|finish|table|next|i16_ok|walls|dist|queue|tick)\b", text)
        for name in sorted(set(found)):  # need and next are also names of fields
            pattern = {"need": r"(?<![.>])need(?=\[|\()", "next": r"(?<![.>])\bnext(?=\()", "tick": r"\btick(?=\()"}
            text = re.sub(pattern.get(name, rf"(?<![.>])\b{name}\b(?!->)"), f"{name}_{k}", text)
        for old, new in (("3600", str(3600 + k)), ("60000", str(60000 + k)), ("& 255", f"& {255 - k % 3}"), ("% total", f"% (total + {k})")):
            text = text.replace(old, new)
        source.append(text)
        calls.append(f"  if (n == {k}) return tick_{k}(rev & 3, rev);")
    return "\n".join(source + ["EXPORT i32 tick(i32 n, i32 rev) {", *calls, "  return 0;", "}"])


def build(out, clang, linker):
    """Compile every guest into `out`. No source path enters a guest."""
    shutil.copyfile(HERE / "abi.h", out / "abi.h")
    work = [(f"{name}-{level}", (HERE / f"{name}.c").read_text(encoding="utf-8"), level) for name in (*NAMES, "pulse") for level in ("Oz", "O2")]
    work += [(name, larger(copies, mode, names), level) for name, (copies, mode, level, names) in LARGER.items()]
    for name, text, level in work:
        (out / f"{name}.c").write_text(text, encoding="utf-8")
        subprocess.run([clang, *FLAGS, f"-{level}", f"-fuse-ld={linker}", f"{name}.c", "-o", f"{name}.wasm"], cwd=out, check=True, capture_output=True, text=True)


def line(name, guests, out):
    return f"{name}\t" + ",".join(g if g.startswith("fn:") else str(out / f"{g}.wasm") for g in guests) + "\n"


def fields(text):
    """The numbers of one line of the roster mode."""
    return {key: int(value) for key, value in re.findall(r"\b(guests|functions|author|lowered|largest|kept|rounded|peak|temporary) (\d+)\b", text)}


def guideline(measure, out):
    """1,000 random rosters inside the guideline, measured in one call. Returns the lines of the report."""
    files = [n for n in LARGER if n not in ("split40", "one8", "mixO2_3")] + [f"{n}-{level}" for n in (*NAMES, "pulse") for level in ("Oz", "O2")]
    single = [fields(x) for x in measure("".join(line(f"random {n}", [n], out) for n in files)).splitlines()]
    pool = dict(zip(files, single))
    generator, seen, rosters = random.Random(20261222), set(), []
    while len(rosters) < 1000:
        roster, code, functions = [], 0, 0
        for _ in range(30):
            name = files[generator.randrange(len(files))]
            more = pool[name]
            if len(roster) < 7 + generator.randrange(2) and code + more["author"] <= CODE and functions + more["functions"] <= FUNCTIONS and more["largest"] <= LARGEST:
                roster.append(name)
                code, functions = code + more["author"], functions + more["functions"]
        while len(roster) < 8 and functions < FUNCTIONS and CODE - code >= 60 and generator.randrange(10):
            k = min(FUNCTIONS - functions, (CODE - code) // 8 - 2, (2, 4, 8, 16, 32, 64)[generator.randrange(6)])
            roster.append(f"fn:{k}")
            code, functions = code + 8 * k + 2, functions + k
        key = tuple(sorted(roster))
        if key not in seen:
            seen.add(key)
            rosters.append(roster)
    report = measure("".join(line(f"random {' '.join(r)}", r, out) for r in rosters)).splitlines()
    rows = sorted(((fields(x), x) for x in report), key=lambda row: -row[0]["peak"])
    if not all(r["author"] <= CODE and r["functions"] <= FUNCTIONS and r["largest"] <= LARGEST for r, _ in rows):
        raise ValueError("a random roster is outside the guideline")
    admitted = sum("| admitted: " in x for _, x in rows)
    if admitted != len(rows) or max(r["temporary"] for r, _ in rows) > TEMPORARY:
        raise ValueError("a roster inside the guideline is refused or passes the temporary memory")
    return [f"{len(rows)} random rosters inside the guideline: {admitted} admitted, highest interpreter peak {rows[0][0]['peak']} B, "
            f"highest temporary memory {max(r['temporary'] for r, _ in rows)} B", *(x for _, x in rows[:3])]


def run(measure, check, out, clang, linker, version):
    """The whole report. `measure` feeds lines to the roster mode, `check` runs the guests in every form."""
    build(out, clang, linker)
    text = "".join(line(name, guests.split(), out) for name, guests in (r.rsplit(":", 1) if "fn:" not in r else re.match(r"(.*?fn:\d+):(.*)", r).groups() for r in ROSTERS))
    return "\n".join([version, check(str(out)).rstrip(), measure(text).rstrip(), *guideline(measure, out)]) + "\n"


def mixed(measure, out):
    """The two mixed rosters again, for the other dispatch."""
    return measure("".join(line(f"indirect-dispatch, {name}", guests.split(), out) for name, guests in (r.split(":") for r in MIXED)))
