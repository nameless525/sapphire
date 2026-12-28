#!/usr/bin/env python3
"""Check the D7 Jolt patch prototypes. Without an archive or source folder only the patch files are checked."""
import argparse
from hashlib import sha256
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
ARCHIVE_SHA256 = "4a6b3fed152fd0fa3d9a855f0e8ed06e74ecd5fa1021ae2e1fc3249c30d769bd"
# In the order in which they apply on top of each other: (patch, test program, define that turns it on)
PATCHES = (
    ("crush-load", "crush_test", ""),
    ("manifold-key", "manifold_key_test", ""),
    ("group-tap", "group_tap_test", ""),
    ("restore-preflight", "restore_test", ""),
    ("contact-identity", "identity_test", ""),
    ("lean-state", "lean_test", ""),
    ("velocity-flush", "flush_test", "JPH_VELOCITY_FLUSH"),
    ("broadphase-reserve", "broadphase_test", "JPH_BROADPHASE_RESERVE"),
    ("pair-ring", "ring_test", ""),
    ("character-span", "character_test", ""),
    ("character-tie", "character_tie_test", ""),
    ("query-bounds", "query_bounds_test", ""),
    ("wheel-tie", "wheel_tie_test", ""),
    ("ccd-tie", "ccd_tie_test", ""),
)
# These tests build with -DSTOCK against stock Jolt and must then find the defect
CONTROLS = ("restore_test", "lean_test", "character_tie_test", "query_bounds_test", "wheel_tie_test", "ccd_tie_test")
# lean-state adds fields to the saved vehicle, so its vehicle digest must differ from stock
CHANGES_VEHICLE = {"lean-state", "all"}
# Faults put into the patched source, one at a time: (patch, file, text, faulty text). The test of the patch must fail for each.
SYSTEM, CONTACTS = "Jolt/Physics/PhysicsSystem.cpp", "Jolt/Physics/Constraints/ContactConstraintManager.cpp"
BODIES, SOFT = "Jolt/Physics/Body/BodyManager.cpp", "Jolt/Physics/SoftBody/SoftBodyMotionProperties.cpp"
CHARACTER = "Jolt/Physics/Character/CharacterVirtual.cpp"
QUERY, WHEEL = "Jolt/Physics/Collision/NarrowPhaseQuery.cpp", "Jolt/Physics/Vehicle/VehicleCollisionTester.cpp"
MUTANTS = (
    ("manifold-key", SYSTEM, "manifold->mKey1 == key1 && manifold->mKey2 == key2", "manifold->mKey2 == key2"),
    ("manifold-key", SYSTEM, "manifold->mKey1 == key1 && manifold->mKey2 == key2", "manifold->mKey1 == key1"),
    ("manifold-key", SYSTEM, "*manifold = { { mBody1->GetCenterOfMassPosition(), world_space_normal, inResult.mPenetrationDepth, inResult.mSubShapeID1, inResult.mSubShapeID2, { }, { } }, world_space_normal, key1, key2 };",
     "*manifold = { { mBody1->GetCenterOfMassPosition(), world_space_normal, inResult.mPenetrationDepth, inResult.mSubShapeID1, inResult.mSubShapeID2, { }, { } }, world_space_normal, 0, 0 };"),
    ("restore-preflight", CONTACTS, "\t\t\tnum_bytes += sizeof(MKeyValue);\n", "\t\t\tnum_bytes += 0;\n"),
    ("restore-preflight", CONTACTS, "return num_bytes + num_unaligned * alignof(MKeyValue);", "return num_bytes + 0 * num_unaligned;"),
    ("contact-identity", BODIES, "\t\tValidateContactCacheForAllBodies();\n", ""),
    ("contact-identity", BODIES, "\t\t\t\tInvalidateContactCacheForBody(*body);\n", "\t\t\t\tcontinue;\n"),
    ("velocity-flush", SOFT, "v.mVelocity = sFlushVelocity(v.mVelocity * linear_damping);", "v.mVelocity *= linear_damping;"),
    ("velocity-flush", SOFT, "r.mAngularVelocity = sFlushVelocity(r.mAngularVelocity * linear_damping);", "r.mAngularVelocity *= linear_damping;"),
    ("character-span", CHARACTER, "if (ground_lhs != ground_rhs)", "if (false && ground_lhs != ground_rhs)"),
    ("character-span", CHARACTER, "ioCharacter.mMaxNumHits < ioLane.mMaxContacts", "ioCharacter.mMaxNumHits <= ioLane.mMaxContacts"),
    ("character-span", CHARACTER, "mContactOverflow |= collector.mMaxHitsExceeded;", ""),
    ("character-span", CHARACTER, "mRestoredAllContacts = mActiveContacts.Resize(num_contacts);", "mActiveContacts.Resize(num_contacts);"),
    ("character-tie", CHARACTER, "(inResult.mBodyID2 < mContact.mBodyB ||", "(mContact.mBodyB < inResult.mBodyID2 ||"),
    ("character-tie", CHARACTER, "contact.mFraction + 1.0e-4f", "contact.mFraction"),
    ("query-bounds", QUERY, "\t\t\t\t\tif (!mBounds.Overlaps(body.GetWorldSpaceBounds()))\n\t\t\t\t\t\treturn;\n", ""),
    ("query-bounds", QUERY, "if (RayAABox(mOrigin, mInvDirection, bounds.mMin - mExtent,", "if (false && RayAABox(mOrigin, mInvDirection, bounds.mMin - mExtent,"),
    ("wheel-tie", WHEEL, "inBodyID < inBestBody->GetID() ||", "inBestBody->GetID() < inBodyID ||"),
    ("wheel-tie", WHEEL, "static constexpr float cEqualHitRoom = 1.0e-4f;", "static constexpr float cEqualHitRoom = 0.0f;"),
    ("ccd-tie", SYSTEM, "(inResult.mBodyID2 < mCCDBody.mBodyID2 ||", "(mCCDBody.mBodyID2 < inResult.mBodyID2 ||"),
    ("ccd-tie", SYSTEM, "mCCDBody.mFractionPlusSlop || tie)", "mCCDBody.mFractionPlusSlop || (tie && false))"),
    ("ccd-tie", SYSTEM, "if (RayAABox(mShapeCast.mShapeWorldBounds.GetCenter(), RayInvDirection(mShapeCast.mDirection),", "if (false && RayAABox(mShapeCast.mShapeWorldBounds.GetCenter(), RayInvDirection(mShapeCast.mDirection),"),
)
# Jolt's own test that expects persisted contacts after InvalidateContactCache, so it fails with mForgetInvalidatedContacts
FORGET_FAILS = "TestSwitchUseManifoldReduction"
TSAN = "-fsanitize=thread;-Wno-overriding-option"


def sizes():
    """Return {patch: (files, added, removed)} from the patch files."""
    result = {}
    for name, _, _ in PATCHES:
        lines = (HERE / f"{name}.patch").read_text().splitlines()
        result[name] = (sum(line.startswith("diff --git ") for line in lines),
                        sum(line.startswith("+") and not line.startswith("+++ ") for line in lines),
                        sum(line.startswith("-") and not line.startswith("--- ") for line in lines))
    return result


def check_readme():
    """The size table of the README must agree with the patches."""
    text = (HERE / "README.md").read_text()
    for name, (files, added, removed) in sizes().items():
        if not re.search(rf"\| \[{name}\]\({name}\.patch\) \| {files} \| \+{added} −{removed} \|", text):
            raise ValueError(f"README has another size than {name}.patch: {files} files, +{added} -{removed}")


def run(command, **kwargs):
    done = subprocess.run([str(part) for part in command], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, **kwargs)
    if done.returncode:
        raise RuntimeError(f"{command[0]} returned {done.returncode}\n{done.stdout[-4000:]}")
    return done.stdout


class Workspace:
    def __init__(self, root, stock, jobs):
        self.root, self.stock, self.jobs = root, stock, jobs
        options = runpy.run_path(str(HERE.parent / "probe.py"))
        self.options, self.count_fused = options["OPTIONS"].split(), options["count_fused"]

    def source(self, name, patches):
        path = self.root / "source" / name
        shutil.copytree(self.stock, path)
        for patch in patches:
            # Outside a repository, git apply works on plain files and refuses any fuzz
            run(["git", "apply", HERE / f"{patch}.patch"], cwd=path, env=dict(os.environ, GIT_CEILING_DIRECTORIES=str(path.parent)))
        return path

    def build(self, name, source, programs, defines="", flags="", link="", extra=()):
        out = self.root / "build" / name
        run(["cmake", "-S", HERE, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release", f"-DJOLT_SOURCE={source}",
             f"-DPROGRAMS={';'.join(programs)}", f"-DJOLT_DEFINES={defines}", f"-DJOLT_FLAGS={flags}", f"-DJOLT_LINK_FLAGS={link}",
             "-DGENERATE_DEBUG_SYMBOLS=OFF", *("-D" + option for option in self.options), *extra])
        run(["ninja", "-C", out, f"-j{self.jobs}"])
        return out

    def unit_tests(self, name, source, asserts, defines="", expected=()):
        """Returns whether exactly the expected tests failed."""
        out = self.root / "unit" / f"{name}-{asserts}"
        out.parent.mkdir(exist_ok=True)
        run(["cmake", "-S", source / "Build", "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
             *("-D" + option for option in self.options), "-DGENERATE_DEBUG_SYMBOLS=OFF", f"-DUSE_ASSERTS={asserts}",
             "-DTARGET_UNIT_TESTS=ON", *(f"-DTARGET_{target}=OFF" for target in ("HELLO_WORLD", "PERFORMANCE_TEST", "SAMPLES", "VIEWER")),
             f"-DCMAKE_CXX_FLAGS=-DJPH_CACHE_LINE_SIZE=128 {defines} -ffp-model=precise -ffp-contract=off"])
        run(["ninja", "-C", out, f"-j{self.jobs}", "UnitTests"])
        exe = next(path for path in out.rglob("UnitTests") if path.is_file())
        done = subprocess.run([exe], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        summary = re.search(r"test cases:.*", done.stdout)
        failed = re.findall(r"TEST CASE:\s*(.*)\n\s*.*ERROR: (.*)", done.stdout)
        complete = summary and int(re.search(r"(\d+) failed", summary.group(0)).group(1)) == len({test for test, _ in failed})
        print(f"UnitTests {name}, asserts {asserts}: exit {done.returncode}, {summary.group(0) if summary else 'no summary'} {failed or ''}", flush=True)
        return bool(complete) and {test for test, _ in failed} == set(expected)


def disassembly(library):
    """Machine code of an archive without the line that names the file."""
    text = run(["xcrun", "llvm-objdump", "-d", "--no-leading-addr", library])
    return sha256("\n".join(line for line in text.splitlines() if ":\tfile format" not in line).encode()).hexdigest()


def digests(exe, ticks, repeats):
    """Run the scene and require the same digests for each number of workers and each repeat."""
    seen = set()
    for _ in range(repeats):
        done = subprocess.run([exe, str(ticks)], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, check=True)
        rows = re.findall(r"^W=(\d) ticks=(\d+) state=([0-9a-f]{16}) vehicle=([0-9a-f]{16})$", done.stdout, re.M)
        if [row[0] for row in rows] != list("12345678") or any(int(row[1]) != ticks for row in rows):
            raise ValueError(f"incomplete output of {exe}")
        seen |= {row[2:] for row in rows}
    if len(seen) != 1:
        raise ValueError(f"{exe}: the state depends on the number of workers or on the run: {sorted(seen)}")
    return seen.pop()


def test(exe):
    done = subprocess.run([exe], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if done.returncode or not done.stdout.rstrip().endswith("PASS " + exe.name):
        raise ValueError(f"{exe} returned {done.returncode}\n{done.stdout[-3000:]}")
    return done.stdout


def native(work, only, repeats, verbose):
    stock_out = work.build("stock", work.stock, ("digest", *CONTROLS), "STOCK")
    for name in CONTROLS:
        test(stock_out / name)
        print(f"stock: {name} finds the defect (negative control)", flush=True)
    stock = digests(stock_out / "digest", 1000, repeats)
    print(f"stock: state {stock[0]} vehicle {stock[1]}, 1,000 ticks, 1 to 8 workers, {repeats} runs", flush=True)
    plain = work.build("plain", work.stock, ("digest",))

    chosen = [entry for entry in PATCHES if not only or entry[0] in only]
    variants = [(name, (name,), (program,), "") for name, program, _ in chosen]
    variants += [(name + "-on", (name,), (program,), define) for name, program, define in chosen if define]
    if not only:
        variants.append(("all", tuple(entry[0] for entry in PATCHES), tuple(entry[1] for entry in PATCHES), ""))
    for name, patches, programs, define in variants:
        source = work.root / "source" / (patches[0] if len(patches) == 1 else "all")
        if not source.exists():
            source = work.source(source.name, patches)
        out = work.build(name, source, ("digest", *programs), define)
        fused = [work.count_fused(out / file) for file in ("Jolt/libJolt.a", "digest")]
        if any(fused):
            raise ValueError(f"{name}: fused instructions {fused}")
        for program in programs:
            text = test(out / program)
            if verbose:
                print(text, end="")
        result = digests(out / "digest", 1000, repeats)
        same = result[0] == stock[0] and (result[1] == stock[1]) == (name not in CHANGES_VEHICLE)
        # The flush changes velocities on purpose
        if same == (name == "velocity-flush-on"):
            raise ValueError(f"{name}: state {result} for stock {stock}")
        note = "changed on purpose" if not same else "equal to stock"
        if name in CHANGES_VEHICLE:
            note += f", vehicle {result[1]}"
        if name == "crush-load":
            if disassembly(out / "Jolt/libJolt.a") != disassembly(plain / "Jolt/libJolt.a"):
                raise ValueError("crush-load changes the machine code of Jolt")
            note += ", same machine code as stock"
        print(f"{name}: {', '.join(programs)} pass, state {result[0]} {note}, 0 fused", flush=True)
        shutil.rmtree(out)


def mutants(work):
    """The tests must find each fault of MUTANTS."""
    names, defines = [entry[0] for entry in PATCHES], ";".join(entry[2] for entry in PATCHES if entry[2])
    source, tests = work.source("mutant", names), {entry[0]: entry[1] for entry in PATCHES}
    programs = sorted({tests[entry[0]] for entry in MUTANTS})
    out = work.build("mutant", source, programs, defines)
    for program in programs:
        test(out / program)
    for patch, file, old, new in MUTANTS:
        path = source / file
        text = path.read_text()
        if text.count(old) != 1:
            raise ValueError(f"{patch}: no single place for the fault {old!r}")
        path.write_text(text.replace(old, new))
        work.build("mutant", source, programs, defines)
        done = subprocess.run([out / tests[patch]], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        failure = re.search(r"FAILED .*?(\w+\.(?:cpp|h):\d+): (.*)", done.stdout)
        print(f"fault in {patch}, {' '.join(new.split())[-60:] or 'line removed'}: {failure.group(1) if failure else 'NOT FOUND'}", flush=True)
        if not failure:
            raise ValueError(f"{tests[patch]} does not find a fault in {patch}")
        path.write_text(text)


def thread_sanitizer(work):
    """The ring may have no report. Stock without its suppression must have one."""
    sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
    race = work.root / "race.cpp"
    race.write_text("#include <thread>\nint x;\nint main() { std::thread a([] { ++x; }), b([] { ++x; }); a.join(); b.join(); }\n")
    for cxx in ("/usr/bin/c++", "/Library/Developer/CommandLineTools/usr/bin/c++"):
        # The runtime of an older Xcode stops with a signal on a newer macOS
        if Path(cxx).exists() and not subprocess.run([cxx, "-isysroot", sdk, "-std=c++17", "-fsanitize=thread", race, "-o", race.with_suffix("")]).returncode \
                and b"data race" in subprocess.run([race.with_suffix("")], capture_output=True).stderr:
            break
    else:
        raise ValueError("no compiler with a working ThreadSanitizer")
    extra = (f"-DCMAKE_CXX_COMPILER={cxx}", f"-DCMAKE_OSX_SYSROOT={sdk}")
    env = dict(os.environ, TSAN_OPTIONS="halt_on_error=0 abort_on_error=0 exitcode=0 history_size=4")

    control = work.source("unsuppressed", ())
    path = control / "Jolt/Physics/PhysicsSystem.cpp"
    text = path.read_text()
    if text.count("\nJPH_TSAN_NO_SANITIZE\n") != 1:
        raise ValueError("stock has no suppression to remove")
    path.write_text(text.replace("\nJPH_TSAN_NO_SANITIZE\n", "\n"))
    for name, source, programs in (("ring", work.source("ring", ("pair-ring",)), (("digest", "40"), ("ring_test", "quick"))),
                                   ("all", work.source("all-tsan", [entry[0] for entry in PATCHES]), (("digest", "40"), ("group_tap_test",))),
                                   ("stock without suppression", control, (("ring_test", "quick"),))):
        out = work.build("tsan-" + source.name, source, [program[0] for program in programs], "STOCK" if source == control else "", TSAN, "-fsanitize=thread", extra)
        for program, *arguments in programs:
            # The race of the control depends on the schedule, so it gets three runs to show itself
            for _ in range(3 if source == control else 1):
                done = subprocess.run([out / program, *arguments], capture_output=True, text=True, env=env, check=True)
                reports = done.stderr.count("WARNING: ThreadSanitizer")
                if reports:
                    break
            print(f"ThreadSanitizer {name}, {program}: {reports} reports", flush=True)
            if bool(reports) != (source == control):
                raise ValueError(done.stderr[:3000])


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--archive", type=Path, help="local pinned JoltPhysics archive")
    parser.add_argument("--source", type=Path, help="unpacked copy of the same commit, is not changed")
    parser.add_argument("--only", action="append", choices=[entry[0] for entry in PATCHES], help="test one patch, can be repeated")
    parser.add_argument("--repeats", type=int, default=2, help="runs of each digest (default 2)")
    parser.add_argument("--jobs", type=int, default=3, help="parallel compiler processes (default 3)")
    parser.add_argument("--unit-tests", action="store_true", help="run Jolt's own UnitTests instead, on stock and on all patches")
    parser.add_argument("--mutants", action="store_true", help="put faults into the patches instead, the tests must find them")
    parser.add_argument("--tsan", action="store_true", help="run under ThreadSanitizer instead")
    parser.add_argument("--verbose", action="store_true", help="print the output of each test")
    args = parser.parse_args()
    if args.repeats < 1 or args.jobs < 1 or bool(args.archive and args.source):
        parser.error("use positive counts and one of --archive and --source")
    check_readme()
    print(f"{len(PATCHES)} patches agree with the README.")
    if not args.archive and not args.source:
        return 0
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary).resolve()
        stock = root / "source" / "stock"
        if args.archive:
            if sha256(args.archive.read_bytes()).hexdigest() != ARCHIVE_SHA256:
                raise ValueError("this is not the pinned archive")
            with tarfile.open(args.archive) as archive:
                archive.extractall(root / "unpacked", filter="data") if sys.version_info >= (3, 12) else archive.extractall(root / "unpacked")
            (root / "source").mkdir()
            next((root / "unpacked").iterdir()).rename(stock)
        else:
            shutil.copytree(args.source, stock, ignore=shutil.ignore_patterns(".git"))
        work = Workspace(root, stock, args.jobs)
        if args.unit_tests:
            patched = work.source("all", [entry[0] for entry in PATCHES])
            defines = " ".join("-D" + entry[2] for entry in PATCHES if entry[2])
            forget = work.source("forget", [entry[0] for entry in PATCHES])
            path = forget / "Jolt/Physics/PhysicsSettings.h"
            text = path.read_text()
            if text.count("mForgetInvalidatedContacts = false;") != 1:
                raise ValueError("no default of mForgetInvalidatedContacts to change")
            path.write_text(text.replace("mForgetInvalidatedContacts = false;", "mForgetInvalidatedContacts = true;"))
            results = [work.unit_tests(name, source, asserts, extra, expected) for asserts in ("OFF", "ON")
                       for name, source, extra, expected in (("stock", stock, "", ()), ("all", patched, "", ()), ("flush-and-reserve-on", patched, defines, ()),
                                                             ("forget-on", forget, "", (FORGET_FAILS,)))]
            return 0 if all(results) else 1
        if args.mutants:
            mutants(work)
        elif args.tsan:
            thread_sanitizer(work)
        else:
            native(work, args.only, args.repeats, args.verbose)
    return 0


if __name__ == "__main__":
    sys.exit(main())
