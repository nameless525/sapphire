#!/usr/bin/env python3
"""Compare what the documents say about Jolt with recorded measurements, and with a Jolt that you pass.

Without --archive or --source only the documents and recorded.json are compared. The exit code is 1 when a
document, a recorded value and a measured value do not agree.
"""
import argparse
from functools import lru_cache
from hashlib import sha256
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
DESIGNS = HERE.parents[2]
ARCHIVE_SHA256 = "4a6b3fed152fd0fa3d9a855f0e8ed06e74ecd5fa1021ae2e1fc3249c30d769bd"
D7 = "subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md"
D8 = "subsystems/01-character-and-physics/m7-d8-ananta-world-physics.md"
D40 = "subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md"
ACCEPTANCE, ARCHITECTURE = "m7-acceptance.md", "m7-architecture.md"
CAPACITY, OPTIMIZATION, RESULTS = "m7-capacity.md", "m7-optimization.md", "m7-results.md"
PATCHES, SUITE = "tools/jolt/patches/README.md", "tools/jolt_v2/README.md"
STORES, PACKED, STRIPES = (f"tools/jolt/queue/{name}" for name in ("stores.md", "packed/README.md", "stripes/README.md"))
EVERY = "*"

# {program: {key: (meaning, places)}}. A place is (document, pattern). Each group of the pattern must hold the value.
# EVERY stands for all Markdown files of designs/, at least one must match. The values of "source" are read in the source.
# A pattern without a group is a sentence that is only true for the recorded value.
CLAIMS = {
    "sizes": {
        "version": ("Jolt version", [(D40, r"Read from the Jolt `([\d.]+)` source")]),
        "size.Body": ("sizeof(Body)", []),
        "size.MotionProperties": ("sizeof(MotionProperties)", []),
        "size.BodyPair": ("sizeof(BodyPair)", [(EVERY, r"sizeof\((?:JPH::)?BodyPair\) ==? (\d+)")]),
        "size.ObjectLayer": ("sizeof(ObjectLayer)", [(EVERY, r"sizeof\((?:JPH::)?ObjectLayer\) ==? (\d+)"), (D7, r"into 64-bit `ObjectLayer`")]),
        "size.Step": ("sizeof(PhysicsUpdateContext::Step)", [
            (D7, r"sizeof\(PhysicsUpdateContext::Step\) = ([\d,]+) B"), (D7, r"\+ Q × 8 \+ N × ([\d,]+)`"),
            (CAPACITY, r"1,024 × \(504 \+ 4 \+ 8\) \+ ([\d,]+) = ")]),
        "size.PhysicsSystem": ("sizeof(PhysicsSystem)", [(STORES, r"`PhysicsSystem` from ([\d,]+) to"), (STRIPES, r"\| PhysicsSystem \| ([\d,]+) \|")]),
        "size.pair_entry": ("one pair in the contact cache", [
            (EVERY, r"`(\d+) B` `BodyPair`"), (EVERY, r"\b(?:[Oo]ne|a|per) (\d+) B pair\b"), (EVERY, r"(?<![\w.,])\d+C \+ (\d+)P\b"),
            (EVERY, r"(?<![\w.,])(\d+)P \+ \d+M\b"), (D7, r"a single (\d+) \+ \d+ B pair"), (STORES, r"reserves a (\d+)-byte block"), (STORES, r"`(\d+)\(P \+ 32\)")]),
        "size.manifold_entry_1_point": ("one manifold with 1 point in the contact cache", [
            (EVERY, r"`(\d+) B` 1-pt `Manifold`"), (EVERY, r"(?<![\w.,])(\d+)M \+ \d+E\b"), (STORES, r"requests \d+, (\d+), \d+, \d+ or \d+ bytes"),
            (PACKED, r"points require \d+, (\d+), \d+, \d+ and \d+ B")]),
        "size.manifold_entry_4_points": ("one manifold with 4 points in the contact cache", [
            (EVERY, r"(?<![\w.,])(\d+)C \+ \d+P\b"), (EVERY, r"\d+P \+ (\d+)M\b(?! \+ \d+E)"), (EVERY, r"\b(?:one|a) (\d+) B (?:manifold|four-point entry)\b"),
            (D7, r"a single \d+ \+ (\d+) B pair"), (STORES, r"`(\d+)\(M \+ 32\)"), (STORES, r"a fresh (\d+)-byte context"),
            (STORES, r"requests \d+, \d+, \d+, \d+ or (\d+) bytes"), (PACKED, r"points require \d+, \d+, \d+, \d+ and (\d+) B"), (PACKED, r"\d+E ≤ (\d+)M`")]),
        "size.cached_point": ("one more cached contact point", [(EVERY, r"`(\d+) B` `ExtraPoint`"), (EVERY, r"(?<![\w.,])\d+M \+ (\d+)E\b")]),
        "size.max_constraint": ("largest contact constraint", [
            (D7, r"cMaxConstraintSize = (\d+) B"), (D7, r"`C × \((\d+) \+ 4\) \+ Q × 8"), (CAPACITY, r"1,024 × \((\d+) \+ 4 \+ 8\) \+ "),
            (STORES, r"`(\d+)C ≤ UINT32_MAX`"), (PACKED, r"limits the (\d+) B constraint array")]),
        "size.cache_block": ("block that a worker takes from the contact cache", [(D7, r"\[Block size = ([\d,]+) B\]"), (STORES, r"([\d,]+)-byte block(?: control|\. The second)")]),
        "size.CharacterVirtual": ("sizeof(CharacterVirtual)", []),
        "size.CharacterContact": ("sizeof(CharacterContact)", [
            (EVERY, r"× 512 × (\d+) B`"), (EVERY, r"× 512 × (\d+) = 2,621,440 B`"), (D7, r"reserving `512 × (\d+) B = 80 KiB`"), (D40, r"`16 × (\d+) B = 2,560 B` per active lease"), (D7, r" × \((\d+) \+ 12 \+ 2 × 64 \+ 2 × 8\)")]),
        "size.CharacterContactKey": ("sizeof(CharacterContactKey)", [(D7, r" × \(160 \+ (\d+) \+ 2 × 64 \+ 2 × 8\)")]),
        "size.character_constraint": ("sizeof(CharacterVirtual::Constraint)", [(D7, r" × \(160 \+ 12 \+ 2 × (\d+) \+ 2 × 8\)")]),
        "size.tree_node": ("storage of one broadphase node", []),
        "size.BoxShape": ("sizeof(BoxShape)", []),
        "size.MutableCompoundShape": ("sizeof(MutableCompoundShape)", []),
        "size.SubShape": ("sizeof(CompoundShape::SubShape)", []),
        "limit.contact_constraints": ("cMaxContactConstraintsLimit", [(STORES, r"gives `C ≤ ([\d,]+)`"), (PACKED, r"P = C = M between 4 and ([\d,]+) inclusive")]),
        "limit.body_index_bits": ("bits of the index in a BodyID", [(D7, r"`BodyID` \((\d+)-bit index in bits 0–22")]),
        "limit.sequence_bits": ("bits of the sequence number in a BodyID", [(D7, r"index in bits 0–22, (\d+)-bit sequence number")]),
        "limit.splits": ("splits of a large island, with the serial one", [(EVERY, r"cNumSplits = (\d+)"), (EVERY, r"\b(\d+) splits including (?:the )?serial")]),
        "limit.large_island": ("contacts and constraints that make an island large", [(SUITE, r"an island of (\d+) or more contacts, which Jolt splits")]),
        "limit.concurrency": ("PhysicsUpdateContext::cMaxConcurrency", [(STORES, r"Allow (\d+) extra increments for racing writers, using the pinned `PhysicsUpdateContext::cMaxConcurrency`")]),
        "limit.barrier_jobs": ("jobs that one barrier holds", [(EVERY, r"([\d,]+)-entry barrier")]),
        "limit.physics_jobs": ("cMaxPhysicsJobs", [(D7, r"bodies fill its `([\d,]+)` jobs"), (PATCHES, r"the test pool holds ([\d,]+) jobs")]),
        "limit.physics_barriers": ("cMaxPhysicsBarriers", []),
        "default.in_flight_pairs": ("default of mMaxInFlightBodyPairs", [
            (D7, r"PhysicsSettings\.h#L34-L36\) at ([\d,]+)\."), (D7, r"1,024/4,096 Sim vs ([\d,]+) control"), (OPTIMIZATION, r"The stock ([\d,]+)-pair setting")]),
        "default.velocity_steps": ("default of mNumVelocitySteps", []),
        "default.position_steps": ("default of mNumPositionSteps", []),
        "default.time_before_sleep": ("default of mTimeBeforeSleep, s", []),
        "default.sleep_velocity": ("default of mPointVelocitySleepThreshold, m/s", []),
        "default.character_hits": ("default of CharacterVirtual::mMaxNumHits", [(PATCHES, r"the default of (\d+) leaves no place"), (SUITE, r"With Jolt's default of (\d+) a legal move")]),
        "default.character_padding": ("default of CharacterVirtual::mCharacterPadding, m", [(D7, r"Never add Jolt's default ([\d.]+) again")]),
    },
    "source": {
        "limit.tree_abort_stack": ("entries of the stack that aborts a batch", [(D7, r"32-entry build stack and (\d+)-entry abort stack"), (PATCHES, r"entry (\d+) of the abort stack")]),
        "limit.tree_build_stack": ("entries of the stack that builds a tree", [(D7, r"native (\d+)-entry build stack"), (PATCHES, r"entry (\d+) of the build stack")]),
    },
    "streams": {
        "stream.global": ("saved global state", [(D40, r"restore a `(\d+) B` stream that holds only this part")]),
        "stream.no_contacts": ("saved contacts of an empty world", []),
        "stream.static_body": ("saved static body", []),
        "stream.moving_body": ("saved body that can move", []),
        "stream.sleep_test": ("sleep test inside a saved body", [(D40, r"Jolt saves `(\d+) B` for the sleep test of a body"), (SUITE, r"three spheres, a timer and a flag: (\d+) B")]),
        "stream.sleep_test_offset": ("offset of the sleep test, after force and torque", [(D40, r"\*Sleep test\.\* After force and torque Jolt saves")]),
        "stream.fixed": ("saved FixedConstraint", []),
        "stream.point": ("saved PointConstraint", []),
        "stream.distance": ("saved DistanceConstraint", []),
        "stream.hinge": ("saved HingeConstraint", []),
        "stream.slider": ("saved SliderConstraint", []),
        "stream.cone": ("saved ConeConstraint", []),
        "stream.swing_twist": ("saved SwingTwistConstraint", []),
        "stream.six_dof": ("saved SixDOFConstraint", []),
        "stream.vehicle_4_wheels": ("saved vehicle with 4 wheels", []),
        "stream.motorcycle": ("saved motorcycle", []),
        "stream.character": ("saved CharacterVirtual without a contact", []),
        "stream.character_contact": ("one saved contact of a CharacterVirtual", []),
    },
    "contacts": {
        "workers.equal": ("worker counts with the same saved state in each of 200 ticks", [(D40, r"The stream is the same at `([\d/]+)` workers")]),
        "workers.digest": ("digest of those states", []),
        "workers.equal_after_overflow": ("1 if they are also the same when contacts overflow", [(D40, r"while `Update` returns no error\. After a contact overflow it is not\.")]),
        "contacts.pair_bytes": ("bytes of a pair in the saved contacts", [(D40, r"pair count; per pair `(\d+) B`")]),
        "contacts.manifold_bytes": ("bytes of a manifold without points", [(D40, r"plus `(\d+) B` per manifold and")]),
        "contacts.point_bytes": ("bytes of a contact point", [(D40, r"per manifold and `(\d+) B` per point; then")]),
        "contacts.key_bytes": ("bytes of a continuous-collision key", [(D40, r"count and `(\d+) B` keys of the continuous-collision manifolds")]),
        "contacts.fewest_points": ("fewest points of a manifold of a pair", [(D40, r"Every manifold of a pair has `(\d)` to")]),
        "contacts.most_points": ("most points of a manifold of a pair", [(D40, r"Every manifold of a pair has `\d` to `(\d)` points")]),
        "contacts.body_a_not_lower": ("pairs in which body A has not the lower ID", [(D40, r"Body A has the lower ID in every pair\.")]),
        "contacts.pairs_out_of_order_b_a": ("pairs out of order by body B, then body A", [(D40, r"Pairs ascend by body B and then by body A"), (D40, r"Both streams ascend in the pair key \(body A and body B as one little-endian `u64`\)")]),
        "contacts.order_a_b_differs": ("1 if the order by body A, then body B is another one", []),
        "contacts.manifolds_out_of_order": ("manifolds of a pair out of order", [(D40, r"Manifolds of a pair and continuous-collision keys ascend by \(body 1, sub-shape 1, body 2, sub-shape 2\)")]),
        "contacts.keys_out_of_order": ("continuous-collision keys out of order", [(D40, r"continuous-collision keys ascend by \(body 1, sub-shape 1")]),
        "listener.keys_without": ("continuous-collision keys without a contact listener", [(D40, r"stores the continuous-collision keys only while a contact listener is installed")]),
        "listener.keys_with": ("continuous-collision keys of the same scene with a listener", []),
        "listener.calls_apart_and_back": ("calls for a pair that parts and meets again in two collision steps (+ added, - removed)", [
            (D8, r"A pair that parts and meets again in two collision steps gives removed, then added\."),
            (PATCHES, r"A pair that parts and meets again in two collision steps gives removed, then added\.")]),
    },
    "restore": {
        "restore.sleep_ticks_equal": ("1 if bodies sleep at the same ticks after a restore", []),
        "restore.sleep_ticks_equal_with_reset_sleep_test": ("the same with a reset sleep test", [(D40, r"A restore with stale values changes later sleep ticks")]),
        "restore.first_difference_every_constraint": ("first tick that differs after a restore of every constraint (0 = none)", []),
        "restore.first_difference_active_constraints_only": ("the same with only the active constraints", [(D40, r"a restore of only the active ones differed one tick after a wake")]),
        "restore.step_time_of_new_world": ("previous step time of a new world, s", [(D40, r"A new world starts with a previous step time of `(\d+)`")]),
        "restore.first_difference_new_world_without_global": ("first tick that differs in a new world without the global state", [(D40, r"its first step then drops the stored contact and joint impulses")]),
        "restore.first_difference_new_world_with_global": ("the same after a restore of the global state", []),
        "restore.moved_sleeper_stays_asleep": ("1 if BodyInterface moves a sleeping body that then sleeps on with other bytes", [
            (D40, r"`BodyInterface` can move a sleeping body without waking it\. Such a body is asleep before and after the tick, but its bytes differ\.")]),
        "restore.changes_bodies_before_failure": ("1 if a RestoreState that fails has already changed a body", [(D40, r"it returns false after it has changed the bodies before it")]),
        "restore.accepts_replaced_body": ("1 if RestoreState accepts a body in the slot of another", [(D40, r"For a body that is gone or replaced it returns false")]),
        "restore.gives_impulse_to_other_constraint": ("1 if a constraint takes the state of the one that had its index", [(D40, r"A constraint that took the index of another gets the state of the old one without an error")]),
    },
    "character": {
        "character.limit_255.first_refused_hits": ("fewest hits that set the overflow flag, mMaxNumHits = 255", [
            (D7, r"when any query of the move finds a (\d+)th hit"), (D7, r"255 hits are accepted and one with (\d+) is rejected"), (ARCHITECTURE, r"across all subqueries when one finds a (\d+)th hit"),
            (ACCEPTANCE, r"255 hits, a refused query with (\d+),"), (PATCHES, r"a query with (\d+) hits is refused"), (SUITE, r"is accepted and one with (\d+) hits is refused")]),
        "character.limit_255.most_contacts_without_flag": ("most contacts after MoveToContact without the flag, mMaxNumHits = 255", [
            (D7, r"the extra contact of `MoveToContact` is accepted with (\d+)"), (ACCEPTANCE, r"the extra contact of `MoveToContact` \((\d+), accepted\)"), (SUITE, r"so a move can hold (\d+) contacts")]),
        "character.limit_255.flag_after_empty_query": ("overflow flag after a later empty query", [(D7, r"The stock flag is overwritten per collection")]),
        "character.limit_256.first_refused_hits": ("fewest hits that set the overflow flag, mMaxNumHits = 256", []),
        "character.limit_256.most_contacts_without_flag": ("most contacts after MoveToContact without the flag, mMaxNumHits = 256", [(RESULTS, r"The stock controller holds up to `(\d+)` contacts"), (SUITE, r"a legal move could need place (\d+)\.")]),
        "character.limit_256.flag_after_empty_query": ("overflow flag after a later empty query", []),
    },
    "swing": {
        "swing.plain_frame_low": ("lower stop of a SwingTwist with a half angle of 70 degrees", []),
        "swing.plain_frame_high": ("upper stop of it", []),
        "swing.turned_frame_low": ("lower stop with the frame turned by 50 degrees", [(D7, r"Turning the frame on the first body to the middle of a range is exact for swing about one axis alone")]),
        "swing.turned_frame_high": ("upper stop with the frame turned by 50 degrees", [(D7, r"Turning the frame on the first body to the middle of a range is exact for swing about one axis alone")]),
    },
    "codec": {
        "codec.pile_24.raw": ("most bytes of the contact stream in a tick, 24 bodies", []),
        "codec.pile_24.by_key": ("most bytes of its delta, pairs matched by key", []),
        "codec.pile_24.equal_offsets": ("most bytes of its delta, coded at equal offsets", []),
        "codec.pile_32.raw": ("most bytes of the contact stream in a tick, 32 bodies", []),
        "codec.pile_32.by_key": ("most bytes of its delta, pairs matched by key", []),
        "codec.pile_32.equal_offsets": ("most bytes of its delta, coded at equal offsets", []),
        "codec.pile_64.raw": ("most bytes of the contact stream in a tick, 64 bodies", []),
        "codec.pile_64.by_key": ("most bytes of its delta, pairs matched by key", []),
        "codec.pile_64.equal_offsets": ("most bytes of its delta, coded at equal offsets", []),
        "codec.pile_200.raw": ("most bytes of the contact stream in a tick, 200 bodies", []),
        "codec.pile_200.by_key": ("most bytes of its delta, pairs matched by key", []),
        "codec.pile_200.equal_offsets": ("most bytes of its delta, coded at equal offsets", []),
        "codec.by_key_is_smaller": ("1 if the largest delta of each pile is smaller by key", [(D40, r"\*Why by key\.\* At equal offsets one new pair shifts every later one\.")]),
    },
    "jobs": {
        "jobs.left_in_queue_per_step": ("finished jobs that each step leaves in the queue while every worker is late, 24 bodies", [
            (D7, r"keeps a job that the waiting thread has finished in its pool until a worker takes it off the queue")]),
        "jobs.steps_until_full": ("steps until cMaxPhysicsJobs has no room for one more step, 3 held workers, 24 bodies", [(D7, r"bodies fill its `[\d,]+` jobs in `(\d+)` steps")]),
    },
}


def recorded_values():
    """{program: {key: value}} of recorded.json, whose keys must be the keys of CLAIMS."""
    values = json.loads((HERE / "recorded.json").read_text())["values"]
    if {name: set(keys) for name, keys in values.items()} != {name: set(keys) for name, keys in CLAIMS.items()}:
        raise ValueError("recorded.json and CLAIMS have different keys")
    return values


@lru_cache(maxsize=None)
def read_document(name):
    return (DESIGNS / name).read_text(encoding="utf-8")


@lru_cache(maxsize=None)
def documents():
    return sorted(path.relative_to(DESIGNS).as_posix() for path in DESIGNS.rglob("*.md"))


def plain(text):
    return text.replace(",", "").replace("−", "-")


def places(program, key, read=read_document):
    """Yield (document, match) for each place of a claim, and (document, pattern) when the text is gone."""
    for document, pattern in CLAIMS[program][key][1]:
        found = False
        for name in documents() if document == EVERY else [document]:
            for match in re.finditer(pattern, read(name)):
                found = True
                yield name, match
        if not found:
            yield document, pattern


def position(document, match):
    return f"{document}:{match.string.count(chr(10), 0, match.start()) + 1}"


def check_claim(program, key, value, read=read_document):
    """Return the differences between the documents and the value of one claim."""
    problems = []
    for document, match in places(program, key, read):
        if isinstance(match, str):
            problems.append(f"{'every document' if document == EVERY else document}: the text for {key} is gone, looked for {match}")
        else:
            problems += [f"{position(document, match)}: prints {printed} for {key}, recorded is {value}" for printed in match.groups() if plain(printed) != value]
    return problems


def check_documents(values, read=read_document):
    """Return the differences between the documents and the recorded values."""
    return [problem for program, claims in CLAIMS.items() for key in claims for problem in check_claim(program, key, values[program][key], read)]


def parse(output):
    return dict(line.split(" ", 1) for line in output.splitlines() if re.match(r"[a-z][\w.]* \S", line))


def compare(values, measured, read=read_document):
    """Return the differences between the recorded and the measured values, each with the places that print it."""
    problems = []
    for program, claims in CLAIMS.items():
        if isinstance(measured[program], str):
            problems.append(f"{program}: no values, {measured[program]}")
            continue
        for key, (meaning, _) in claims.items():
            new, old = measured[program].get(key), values[program][key]
            if new != old:
                where = dict.fromkeys(position(document, match) for document, match in places(program, key, read) if not isinstance(match, str))
                problems.append(f"{key} ({meaning}): recorded {old}, measured {new or 'nothing'}; printed in {', '.join(where) or 'no document'}")
        problems += [f"{key}: not in CLAIMS" for key in sorted(set(measured[program]) - set(claims))]
    return problems


def read_source(source):
    """Return the claims that no program can measure, or a message when their text is gone."""
    folder = source / "Jolt/Physics/Collision/BroadPhase"
    try:
        header, code = ((folder / name).read_text(encoding="utf-8") for name in ("QuadTree.h", "QuadTree.cpp"))
    except OSError as error:
        return f"{error.filename} is not readable"
    entries = re.findall(r"\bcStackSize\s*=\s*(\d+);", header)
    values = {}
    for key, function, array in (("limit.tree_abort_stack", "AddBodiesAbort", "NodeID node_stack"), ("limit.tree_build_stack", "BuildTree", "StackEntry stack")):
        body = re.search(rf"^\S[^\n]* QuadTree::{function}\(.*?^\}}", code, re.M | re.S)
        size = r"cStackSize(?: / (\d+))?"
        found = body and [re.findall(pattern, body[0]) for pattern in (rf"\b{array}\[{size}\];", rf"\bJPH_ASSERT\(top < {size}\);")]
        if len(entries) != 1 or not found or len(found[0]) != 1 or found[0] != found[1]:
            return f"the size of the stack in QuadTree::{function}, or the assert with the same size, is not where it was"
        values[key] = str(int(entries[0]) // int(found[0][0] or 1))
    return values


def measure(source, root, jobs):
    """Read the source, then build and run each program. A program that fails gives a message in place of its values."""
    out = root / "build"
    programs = [name for name in CLAIMS if name != "source"]
    options = runpy.run_path(str(HERE.parent / "probe.py"))["OPTIONS"].split()
    subprocess.run(["cmake", "-S", HERE, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release", f"-DJOLT_SOURCE={source}", f"-DPROGRAMS={';'.join(programs)}",
                    "-DGENERATE_DEBUG_SYMBOLS=OFF", *("-D" + option for option in options)], check=True, stdout=subprocess.DEVNULL)
    # A name that a new Jolt has renamed breaks one program, the others still build
    build = subprocess.run(["ninja", "-C", out, "-k", "0", f"-j{jobs}"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    measured = {"source": read_source(source)}
    for program in programs:
        if not (out / program).is_file():
            errors = re.findall(rf"/{program}\.cpp:\d+:\d+: error: .*", build.stdout) or re.findall(r".*error: .*", build.stdout)
            measured[program] = "it does not build: " + (errors[0].lstrip("/") if errors else build.stdout[-500:])
            continue
        # Twice, because a value that changes from run to run is no claim
        runs = []
        for _ in range(2):
            try:
                runs.append(subprocess.run([out / program], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=600))
            except subprocess.TimeoutExpired:
                measured[program] = "it does not end within 600 s"
                break
        else:
            failed = next((run for run in runs if run.returncode), None)
            measured[program] = (f"it returned {failed.returncode}: {failed.stdout[-300:].strip()}" if failed
                                 else "two runs differ" if parse(runs[0].stdout) != parse(runs[1].stdout) else parse(runs[0].stdout))
    return measured


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--archive", type=Path, help="JoltPhysics .tar.gz, by default only the pinned one")
    parser.add_argument("--sha256", default=ARCHIVE_SHA256, help="SHA-256 of another archive")
    parser.add_argument("--source", type=Path, help="unpacked Jolt of any version, is not changed")
    parser.add_argument("--save", type=Path, help="write the measured values to this new file")
    parser.add_argument("--jobs", type=int, default=3, help="parallel compiler processes (default 3)")
    args = parser.parse_args(argv)
    if args.archive and args.source or args.jobs < 1 or args.save and (args.save.exists() or not (args.archive or args.source)):
        parser.error("use one of --archive and --source, a positive --jobs, and --save with a new file and a Jolt")
    values = recorded_values()
    problems = check_documents(values)
    count = sum(len(claims) for claims in CLAIMS.values())
    printed = sum(bool(claim[1]) for claims in CLAIMS.values() for claim in claims.values())
    print(f"Documents: {printed} of {count} claims are printed, {len(problems)} differences to recorded.json.")
    if args.archive or args.source:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            if args.archive:
                if sha256(args.archive.read_bytes()).hexdigest() != args.sha256.lower():
                    raise ValueError("the archive has another SHA-256, pass --sha256 for another release")
                with tarfile.open(args.archive) as archive:
                    archive.extractall(root / "unpacked", filter="data") if sys.version_info >= (3, 12) else archive.extractall(root / "unpacked")
                source, = (root / "unpacked").iterdir()
            else:
                if not (args.source / "Build/CMakeLists.txt").is_file():
                    raise ValueError(f"{args.source} is not an unpacked Jolt")
                source = root / "source"
                shutil.copytree(args.source, source, ignore=shutil.ignore_patterns(".git"))
            measured = measure(source, root, args.jobs)
        changed = compare(values, measured)
        version = measured["sizes"].get("version", "unknown") if isinstance(measured["sizes"], dict) else "unknown"
        print(f"Jolt {version}: {count} claims, {len(changed)} differences to recorded.json.")
        problems += changed
        if args.save:
            args.save.write_text(json.dumps({"values": measured}, indent=1) + "\n")
    else:
        print("SKIPPED the measurements: no Jolt given. Pass --archive JoltPhysics.tar.gz or --source DIR to repeat them.")
    for problem in problems:
        print("  " + problem)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
