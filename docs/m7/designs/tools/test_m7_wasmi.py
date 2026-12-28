"""Recorded meter output, synthetic Mach-O fixtures and the guest reset.

The reset kernel needs rustc. The check inside Wasmi needs ARM64 macOS, rustup with Rust 1.99.0 and the cached
crates of Cargo.lock in CARGO_HOME. It is skipped with the reason when one is missing. Nothing is downloaded.
The laboratory of the checked accesses needs the same, and for its C guests a clang with the wasm32 target and wasm-ld.
"""
import os
import platform
import re
import shutil
import subprocess
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest import mock

if __package__:
    from . import m7_grid_transfer as grid
    from .wasmi.checked_access import guests as lab
    from .wasmi.verify import (HERE, INDEX, LOCK, PATCH, SKIPPED, TRACE, UNOPENED, Missing, check_hash,
                              index_bucket, scan, stage_registry)
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_grid_transfer as grid
    from wasmi.checked_access import guests as lab
    from wasmi.verify import (HERE, INDEX, LOCK, PATCH, SKIPPED, TRACE, UNOPENED, Missing, check_hash,
                              index_bucket, scan, stage_registry)


LOADS = "sectname __text\n segname __TEXT\n addr 0x1000\n size 0x14\n nundefsym 2"
IMPORTS = "_malloc\n_free\n"


def assembly(mnemonic):
    rows = ["probe:", "(__TEXT,__text) section"]
    address = 0x1000
    for ty in ("f32x4", "f64x2"):
        for op in ("madd", "nmadd"):
            name = f"{ty}_relaxed_{op}_ssss"
            rows.append(f"__R_5wasmi6engine8executor7handler4exec4simd{len(name)}{name}:")
            rows.append(f"{address:016x}\t{mnemonic}\ts0, s1, s2, s3")
            address += 4
    rows += ["_unrelated:", "0000000000001010\tmadd\tw0, w1, w2, w3"]
    return "\n".join(rows)


def verify(case, option):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        case.skipTest("the Wasmi check needs ARM64 macOS")
    environment = dict(os.environ)
    cargo = Path.home() / ".cargo" / "bin"
    environment["PATH"] = os.pathsep.join([environment.get("PATH", os.defpath), str(cargo)])
    return subprocess.run([sys.executable, "-ISB", str(HERE / "verify.py"), option],
                          capture_output=True, text=True, timeout=3600, env=environment)


class WasmiScan(unittest.TestCase):
    def test_positive_control_requires_each_executor_handler(self):
        good = assembly("fmadd")
        self.assertIn("4 fused", scan(LOADS, good, IMPORTS, False))
        with self.assertRaises(ValueError):
            scan(LOADS, good.replace("\tfmadd", "\tfadd", 1), IMPORTS, False)

    def test_scan_entire_text_and_external_symbols(self):
        good = assembly("fmul")
        self.assertIn("0 fused", scan(LOADS, good, IMPORTS, True))
        for op in ("fnmsub", "FMLA.4s", "fmlal2.8h", "fmmla", "fcmla", "bfmla"):
            with self.subTest(op=op), self.assertRaises(ValueError):
                scan(LOADS, good.replace("\tmadd", f"\t{op}"), IMPORTS, True)
        for symbol in ("_fma", "_fmaf", "___fma$variant", "___fmadf4", "___builtin_fmal"):
            with self.subTest(symbol=symbol), self.assertRaises(ValueError):
                scan(LOADS, good, IMPORTS.replace("_free", symbol), True)

    def test_missing_or_unreadable_evidence_cannot_pass(self):
        good = assembly("fmul")
        for bad in ("unknown", "invalid", "<unknown>", ".long", "deadbeef", "fmul?"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                scan(LOADS, good.replace("fmul", bad, 1), IMPORTS, True)
        for text in ("", good.rsplit("\n", 1)[0], good.replace("fmul", ".long"),
                     good.replace("1004", "1008"), good.replace("executor", "translator")):
            with self.assertRaises(ValueError):
                scan(LOADS, text, IMPORTS, True)
        for bad in ("_malloc\n", "_malloc\n_malloc\n", "_malloc\nunknown\n"):
            with self.subTest(symbols=bad), self.assertRaises(ValueError):
                scan(LOADS, good, bad, True)
        self.assertIn("2 imports", scan(LOADS, good, "_malloc\ndyld_stub_binder\n", True))


class RecordedRoster(unittest.TestCase):
    def test_dependency_patch_and_trace_hashes(self):
        for name, expected in (("Cargo.lock", LOCK), ("g2.patch", PATCH), ("arm64.txt", TRACE)):
            with self.subTest(file=name):
                check_hash(HERE / name, expected)

    def test_peak_table_and_registration_controls(self):
        records = (HERE / "arm64.txt").read_text(encoding="utf-8").splitlines()
        report = (HERE.parents[1] / "m7-optimization.md").read_text(encoding="utf-8")
        self.assertEqual(len(records), 2 + 3 * 7)
        self.assertIn("1024", records[1])
        columns = ((8, 12288), (8, 32768), (6, 65536), (8, 65536))
        zero = "Reading { live: 0, peak: 0, requests: 0, deallocs: 0 }"
        for i, stack in enumerate(("Default", "Fixed(16384)", "Fixed(32768)")):
            group = records[2+7*i:9+7*i]
            cold, narrow, wide, *rosters = group
            self.assertTrue(cold.startswith(f"cold 8x12288 stack={stack} fuel=176 "))
            self.assertIn("requests: 3,", cold)
            entered = []
            for line, locals_ in zip((narrow, wide), (40, 68)):
                self.assertTrue(line.startswith(f"control stack={stack} locals={locals_} "))
                depth = int(re.search(r"check=\((\d+),", line)[1])
                entered.append(str(depth))
                self.assertIn("overflow=" + str(depth < 64).lower(), line)
                self.assertEqual(line.endswith("growth=" + zero), i != 0)
            peaks = []
            for line, (count, size) in zip(rosters, columns):
                self.assertTrue(line.startswith(f"{count}x{size} stack={stack} "))
                self.assertIn("depth_checks=[(64, 1211), (64, 1216), (47, 893)]", line)
                data = {name: int(n) for name, n in re.findall(r"\b(\w+)=(\d+)\b", line)}
                self.assertEqual(data["linear"], count * size)
                self.assertEqual(data["scratch_each"], size - 12288)
                self.assertEqual(data["rounded16k"], count * ((size + 16383) // 16384) * 16384)
                self.assertEqual(data["live_less_linear"] + data["linear"], data["live"])
                self.assertLessEqual(data["live"], data["peak"])
                self.assertEqual(data["peak"] > 524288, count * size == 524288)
                self.assertEqual(data["cost"], 19)
                self.assertEqual(data["fuel"], (19 + 25) * (count // 2))
                self.assertTrue(line.endswith(f"first={zero} warm={zero} faults={zero}"))
                peaks.append(f'{data["peak"]:,}')
            label = "Default" if i == 0 else f"Fixed {i*16} KiB"
            depths = " / ".join(entered) + (" with growth" if i == 0 else "")
            self.assertIn("| " + " | ".join([label, depths, *peaks[:3]]) + " |", report)


class GuestReset(unittest.TestCase):
    CONTROLS = ("mutable global", "table.set", "table.fill", "table.copy", "table.init", "table.grow",
                "elem.drop", "data.drop", "memory.grow with maximum above minimum")

    def test_reset_kernel(self):
        fallback = Path.home() / ".cargo" / "bin" / "rustc"
        rustc = shutil.which("rustc") or (str(fallback) if fallback.is_file() else None)
        if rustc is None:
            self.skipTest("rustc is not on this machine")
        source = HERE / "guest_reset.rs"
        with TemporaryDirectory(prefix="m7-guest-reset-") as directory:
            binary = Path(directory) / "reset"
            subprocess.run([rustc, "--edition=2021", "-O", "-D", "warnings", "--test", "--cfg", "standalone_reset_test",
                            str(source), "-o", str(binary)], check=True, capture_output=True, text=True, timeout=300)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=300)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        tests = source.read_text(encoding="utf-8").count("#[test]")
        self.assertIn(f"test result: ok. {tests} passed; 0 failed; 0 ignored", result.stdout)

    def test_recorded_guest_state(self):
        text = (HERE / "guest_state.txt").read_text(encoding="utf-8")
        self.assertTrue(text.startswith("bitmaps: 656 B for 320 KiB, 8320 B for 4 MiB\n"))
        self.assertIn("5 standard pages = 327680 B", text)
        self.assertTrue(text.endswith("PASS  A reset guest equals a fresh one\n"))
        sizes = re.findall(r"^generated (\d+) B: \d+ guests, (\d+) calls equal to a fresh instance", text, re.MULTILINE)
        self.assertEqual([int(size) for size, _ in sizes], [12288, 65536, 100000, 327680, 4194304])
        self.assertEqual(sum(int(calls) for _, calls in sizes), 17520)
        for name in self.CONTROLS:
            with self.subTest(control=name):
                self.assertRegex(text, rf"(?m)^control leaks: {re.escape(name)} -> .+; the scan refuses it: ")
        for name in ("blackboard kept after a trap", "blackboard kept after a canceled call"):
            with self.subTest(control=name):
                self.assertIn(f"control leaks: {name} -> blackboard after a trapped or canceled call\n", text)
        for kind in ("immutable", "i64"):
            with self.subTest(pointer=kind):
                self.assertIn(f"control {kind} sapphire_sp: the scan refuses it: ", text)
        for at, where in (("0x100", "0x3000 - 0x2f00"), ("0x1080", "0x3000 - 0x1f80")):
            with self.subTest(offset=where):
                self.assertIn(f"control writes {at}: active data at {where}, still there after the reset; "
                              "the scan refuses it: data offset is not one i32.const\n", text)

    def test_incomplete_registry_is_missing_and_not_a_failure(self):
        lock = HERE / "Cargo.lock"
        rows = re.findall(r'name = "([^"]+)"\nversion = "([^"]+)"\nsource', lock.read_text(encoding="utf-8"))
        self.assertLess(UNOPENED, {name for name, _ in rows})
        with TemporaryDirectory(prefix="m7-wasmi-registry-") as directory:
            root = Path(directory)
            index, cache = (root / "registry" / kind / INDEX for kind in ("index", "cache"))
            files = {"index configuration": index / "config.json"}
            for name, version in rows:
                files[f"index entry of {name}"] = index / ".cache" / index_bucket(name) / name
                if name not in UNOPENED:
                    files[f"{name} {version}"] = cache / f"{name}-{version}.crate"
            for path in files.values():
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"")
            with mock.patch.dict(os.environ, CARGO_HOME=str(root)):
                for what, path in files.items():
                    with self.subTest(missing=what):
                        path.unlink()
                        try:
                            with self.assertRaisesRegex(Missing, f"machine: {re.escape(what)}\\. .*cargo .*fetch"):
                                stage_registry(lock, root / "staged")
                        finally:
                            path.write_bytes(b"")
                # An archive that is there but damaged is a failure, not a skip.
                with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                    stage_registry(lock, root / "staged")

    def test_guest_state_inside_wasmi(self):
        result = verify(self, "--guest-state")
        if result.returncode == SKIPPED:
            self.skipTest(result.stdout.strip())
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(result.stdout.endswith((HERE / "guest_state.txt").read_text(encoding="utf-8")))


class CheckedAccess(unittest.TestCase):
    """The laboratory of D32 #guest-code-size and the figures that the documents take from it."""
    INTERPRETER = 104 * 1024
    DESIGNS = HERE.parents[1]

    def setUp(self):
        self.engine = (HERE / "checked_access" / "engine.txt").read_text(encoding="utf-8")
        self.guests = (HERE / "checked_access" / "guests.txt").read_text(encoding="utf-8")
        path = self.DESIGNS / "subsystems/03-living-world/m7-d32-dualvm-modding-worldforge-presets.md"
        self.section = path.read_text(encoding="utf-8").split('<a id="guest-code-size"></a>')[1].split("\n### Event delivery")[0]

    def stated(self, *values):
        for value in values:
            with self.subTest(value=value):
                self.assertIn(f"`{value:,} B`", self.section)

    def limits(self):
        source = (HERE / "checked_access" / "trial.rs").read_text(encoding="utf-8")
        linear = re.search(r"(?m)^const LINEAR: usize = ([\d_]+);", source)[1]
        size, rows = re.search(r"(?s)pub const LIMITS: \[\(&str, usize\); (\d+)\] = \[(.+?)\];", source).groups()
        limits = {name: int(linear if value == "LINEAR" else value) for name, value in re.findall(r'\("([^"]+)", (\w+)\)', rows)}
        self.assertEqual(len(limits), int(size))
        return limits

    def roster(self, name):
        text = self.engine if name.startswith("1 x") else self.guests
        line, = (x for x in text.splitlines() if x.startswith(f"{name} | Range"))
        return lab.fields(line), line

    def test_trial_load_stays_inside_its_temporary_memory(self):
        source = (HERE / "checked_access" / "trial.rs").read_text(encoding="utf-8")
        self.assertIn(f"TEMPORARY: i64 = {lab.TEMPORARY:_};", source)
        self.assertIn(f"INTERPRETER: i64 = {self.INTERPRETER:_};", source)
        tested, refused, hostile = map(int, re.search(
            r"(?m)^(\d+) hostile rosters inside .*, (\d+) of them refused in the trial: at most (\d+) B", self.engine).groups())
        self.assertLess(refused, tested)
        self.assertLessEqual(hostile, lab.TEMPORARY)
        self.assertIn(f"{tested:,} hostile rosters", self.section)
        scan = int(re.search(r"(?m)^the scan of one .* at most (\d+) B", self.engine)[1])
        self.stated(hostile, lab.TEMPORARY - hostile, scan)
        rosters, admitted, peak, temporary = map(int, re.search(
            r"(?m)^(\d+) random rosters inside the guideline: (\d+) admitted, highest interpreter peak (\d+) B, highest temporary memory (\d+) B",
            self.guests).groups())
        self.assertEqual((rosters, admitted), (1000, 1000))
        self.assertLessEqual(peak, self.INTERPRETER)
        self.assertLessEqual(temporary, lab.TEMPORARY)
        self.stated(peak, temporary)
        for line in (self.engine + self.guests).splitlines():
            if "| admitted: " in line:
                got = lab.fields(line)
                self.assertLessEqual(got["peak"], self.INTERPRETER, line)
                self.assertLessEqual(got["temporary"], lab.TEMPORARY, line)

    def test_scan_limits_are_those_of_the_laboratory(self):
        limit = self.limits()
        kib = {name: f"`{value // 1024} KiB`" for name, value in limit.items() if name.startswith("bytes")}
        self.assertTrue(all(limit[name] % 1024 == 0 for name in kib))
        # the whole list, so that a changed, missing or further limit is found in either file
        self.assertIn(f"""
   - *All guests together:* {kib['bytes of code']} of code sections, {limit['functions']} functions, {kib['bytes outside code and data']} outside code and data, {limit['table entries']:,} table entries and {kib['bytes of linear memory']} of guest memory.
   - *One guest:* {kib['bytes of data in one guest']} of data.
   - *One function:* {kib['bytes in one function']}, a frame of {limit['slots in one frame']:,} values (locals and operands) and {limit['nested blocks']} nested blocks.
   - *One type:* {limit['parameters']} parameters and {limit['results']} results. A block may have {limit['results']} parameters and {limit['results']} results.
2. *Trial load.*""", self.section)
        self.assertEqual(len(limit), 11)

    def test_scan_stops_before_it_allocates(self):
        rows = re.findall(r"(?m)^scan of (.+): (\d+) B held, module (\d+) B, refused: (.+)$", self.engine)
        most = int(re.search(r"(?m)^the scan of these modules holds at most (\d+) B$", self.engine)[1])
        self.assertEqual(most, max(int(held) for _, held, _, _ in rows))
        self.stated(most)
        self.assertIn(f"on {len(rows)} modules that it refuses, among them", self.section)
        self.assertLessEqual({answer for *_, answer in rows}, {*self.limits(), "not a valid module"})
        types, = (row for row in rows if row[0] == "1000000 distinct types")
        self.assertEqual(int(types[1]), 0)
        self.assertGreater(int(types[2]), 10 * lab.TEMPORARY)
        self.assertIn(f"`{int(types[2]) // 10**6} MB` with 1,000,000 function types", self.section)

    def test_code_limit_alone_does_not_keep_the_bound(self):
        rows = {name.strip(): (int(code), int(temporary), answer) for name, code, temporary, answer in re.findall(
            r"(?m)^(.+?) +code +(\d+) \| interpreter +\d+ B temporary +(\d+) B \| (.+)$", self.engine)}
        code, temporary, answer = rows["8000 empty functions"]
        self.assertEqual((code, answer), (24002, "refused before the trial: bytes outside code and data"))
        self.assertLess(temporary, lab.TEMPORARY)
        self.stated(temporary)
        for name in ("br_if, 32 i32 local results, x1", "a table of 1000000 entries", "two guests, br_if, 4 v128 constant results, x3"):
            code, temporary, answer = rows[name]
            self.assertLessEqual(code, 24 * 1024 if name.startswith("two") else self.limits()["bytes of code"])
            self.assertGreater(temporary, lab.TEMPORARY)
            self.assertTrue(answer.startswith("refused before the trial: "))
            self.stated(temporary)

    def test_guideline_figures(self):
        many, _ = self.roster("1 x fn:512")
        self.stated(many["author"], many["kept"], many["peak"])
        over, line = self.roster("dir7 + 5 fq4 + 2 fn:32")
        self.assertIn("| refused in guest ", line)
        self.assertIn(f"With {over['functions']} functions and `{over['author']:,} B`", self.section)
        self.stated(over["peak"], self.roster("8 pulse")[0]["kept"], self.roster("one8")[0]["peak"])
        ranges = [lab.fields(x) for x in self.guests.splitlines() if "| Range" in x and not x.startswith("indirect")]
        self.assertIn(f"kept `{min(r['kept'] / r['lowered'] for r in ranges):.1f} B` for each byte", self.section)
        fits = max(r["lowered"] for r in ranges if r["peak"] <= self.INTERPRETER)
        self.stated(fits, min(r["lowered"] for r in ranges if r["lowered"] > fits))
        self.assertLess(fits, self.limits()["bytes of code"])
        less = [1 - self.roster(f"indirect-dispatch, {n}")[0]["kept"] / self.roster(n)[0]["kept"] for n in ("five guests", "eight guests")]
        self.assertIn("kept {:.0%} and {:.0%} fewer bytes".format(*less), self.section)

    def test_load_time_guard_holds_with_the_trial(self):
        text = (self.DESIGNS / "m7-capacity.md").read_text(encoding="utf-8")
        for banks in (1, 3):
            plain = grid.quote(floor_banks=banks)["loading"]
            trial = grid.quote(floor_banks=banks, extra=lab.TEMPORARY)["loading"]
            self.assertEqual(trial["peak"], plain["peak"] + lab.TEMPORARY)
            self.assertEqual((trial["fit"], trial["eligible"]), (72, 72))
            self.assertEqual(trial["margin"], grid.m.r.ml.GUARD - trial["peak"])
            self.assertGreaterEqual(trial["margin"], 0)
            for value in (plain["peak"], trial["peak"], trial["margin"]):
                self.assertIn(f"{value:,} B", text)

    def test_laboratory_inside_wasmi(self):
        result = verify(self, "--checked-access")
        if result.returncode == SKIPPED:
            self.skipTest(result.stdout.strip().splitlines()[-1])
        self.assertEqual(result.returncode, 0, result.stdout[-4000:] + result.stderr)
        self.assertTrue(result.stdout.endswith("PASS  guests.txt\n"))


if __name__ == "__main__":
    unittest.main()
