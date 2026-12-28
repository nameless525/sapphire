"""Read-only audit of archived SREPLAY 1/2 inputs and recorded host trails.

The archive check runs without the engine. Optional playback requires a trusted
runner for each pin. Crossed inputs are negative controls only. SHA-256
covers every byte, including each replay's stored XXH3-64 trailer.
Intermediate fingerprints contain only the low 16 bits.
"""
from collections import Counter
from decimal import Decimal
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import re
import struct
import subprocess
from tempfile import TemporaryDirectory

if __package__:
    from . import m7
else:
    import m7


HOSTS = ("aarch64", "x86_64")
DIFFERENCES = {"arena-captain", "arena-waves", "party-swap", "ward-whole-walk"}
REPLAY = re.compile(r"([a-z0-9_-]{1,64})\.sreplay")
TRAILS = {f"checksums.{host}.txt" for host in HOSTS}
_DURATION = r"((?:0|[1-9][0-9]*)\.[0-9])"
_STEP_TIMES = re.compile(rf"mean step {_DURATION} µs, longest {_DURATION} µs")
NATURE = "nature-encounter.sreplay"
HISTORICAL_TABLES = 0xc97255125cb01568
LATER_TABLES = 0xbf73feacbbc01562
LINE77_TABLES = 0xe593f3cd63eea93b
TERMINAL_CAPTURE = "5a5931612d3bcf421b8996c0916eeb36d13c9476ca63e64a3270e64a09954fd9"
TERMINAL_SOURCE = "397b908b54e7ac07b9909dfbf6ac016ea67ff7b882857b0cc1afcf371ebbd750"


def validate_terminal(data):
    """Check the recorded G1 probe separately from the v1/v2 replay archive."""
    lines = data.decode("ascii").splitlines()
    header = "format ticks bytes file_xxh3 trail_end assist_state tables_off tables_wider return_state"
    if not lines or lines[0] != header:
        raise ValueError("invalid G1 terminal header")
    # Three idle ticks add one two-byte action run to each zero-tick fixture.
    cases = [(version, ticks, size + extra)
             for version, size in (("v2", 79), ("v3", 95), ("v4", 110))
             for ticks, extra in ((0, 0), (3, 2))]
    if len(lines) != len(cases) + 1:
        raise ValueError("expected six G1 terminal cases")
    tables = set()
    for line, (version, ticks, size) in zip(lines[1:], cases):
        fields = line.split()
        if (len(fields) != 9 or fields[:3] != [version, str(ticks), str(size)]
                or not all(re.fullmatch("[0-9a-f]{16}", value) for value in fields[3:])):
            raise ValueError(f"invalid G1 terminal record for {version} at tick {ticks}")
        trail, assist, off, wider, returned = fields[4:]
        # Assist changes only the table identity. ReturnTo changes the live checksum.
        if trail != assist or off == wider or returned == trail:
            raise ValueError(f"unexpected G1 terminal state for {version} at tick {ticks}")
        tables.add((off, wider))
    if len(tables) != 1:
        raise ValueError("inconsistent G1 timing assist tables")
    if sha256(data).hexdigest() != TERMINAL_CAPTURE:
        raise ValueError("g1_terminal_arm64.txt SHA-256 mismatch")


def check_terminal():
    """Verify the retained source and ARM64 output without building or running Rust."""
    here = Path(__file__).resolve().parent
    if sha256((here / "g1_terminal.rs").read_bytes()).hexdigest() != TERMINAL_SOURCE:
        raise ValueError("g1_terminal.rs SHA-256 mismatch")
    validate_terminal((here / "g1_terminal_arm64.txt").read_bytes())


def archive(repo, revision):
    """List one flat tree and batch-read only the regular blobs it names."""
    def git(*args, data=None):
        try:
            return subprocess.check_output(
                ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo), *args],
                input=data, stderr=subprocess.PIPE, env=m7.git_env())
        except subprocess.CalledProcessError as error:
            raise ValueError(error.stderr.decode(errors="replace").strip() or "cannot read replay archive") from error

    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("expected pinned replay commit")
    entries = git("ls-tree", "-lz", f"{revision}:tests/replays").split(b"\0")
    if len(entries) != 55 or entries[-1]:
        raise ValueError("expected 52 archived replays and two host trails")
    objects = {}
    for entry in entries[:-1]:
        match = re.fullmatch(rb"100644 blob ([0-9a-f]{40}) +([0-9]+)\t([^\0]+)", entry)
        if not match:
            raise ValueError("expected regular replay archive blobs")
        name, size = match[3].decode("ascii"), int(match[2])
        if (name in objects or not (REPLAY.fullmatch(name) or name in TRAILS)
                or not 0 < size <= (400_000 if name in TRAILS else 40_000)):
            raise ValueError(f"unexpected replay archive entry or size: {name}")
        objects[name] = match[1], size
    batch = b"".join(oid + b"\n" for oid, _ in objects.values())
    stream = BytesIO(git("cat-file", "--batch", data=batch))
    files = {}
    for name, (oid, size) in objects.items():
        if stream.readline() != oid + b" blob %d\n" % size:
            raise ValueError(f"unexpected replay object for {name}")
        files[name] = stream.read(size)
        if stream.read(1) != b"\n":
            raise ValueError(f"truncated replay object for {name}")
    if stream.read(1):
        raise ValueError("unexpected data after replay objects")
    return files


def replay(data):
    """Preserve the two-field result for independent single-record checks."""
    return _recording(data)[:2]


def _recording(data):
    """Read the actual scenario ID independently of the archived filename."""
    body = BytesIO(data[:-8])

    def read(fmt):
        layout = struct.Struct("<" + fmt)
        chunk = body.read(layout.size)
        if len(chunk) != layout.size:
            raise ValueError("truncated replay")
        return layout.unpack(chunk)

    magic, version, layout, _, actors, _, _, ticks, size = read("8sIIQIQQIB")
    if magic != b"SREPLAY\0" or version not in (1, 2) or layout != 1:
        raise ValueError("expected SREPLAY 1 or 2 and actions 1")
    if actors > 4096 or ticks > 864000 or not 1 <= size <= 64:
        raise ValueError("invalid replay header bounds or scenario")
    scenario, = read(f"{size}s")
    if not re.fullmatch(rb"[a-z0-9_-]+", scenario):
        raise ValueError("invalid replay header bounds or scenario")
    if version == 2:
        count, = read("I")
        if not 1 <= count <= (len(data) - 8 - body.tell()) // 9:
            raise ValueError("invalid command count")
        last = 0
        for _ in range(count):
            tick, kind, arg = read("IBI")
            if not last <= tick <= ticks or kind > 6 or (kind >= 5 and arg > 2):
                raise ValueError("invalid replay command")
            last = tick

    remaining, previous = ticks, None
    while remaining:
        length = 0
        for shift in range(0, 35, 7):
            byte, = read("B")
            length |= (byte & 127) << shift
            if byte < 128:
                break
        if not 1 <= byte <= 127 or length > remaining:
            raise ValueError("empty, noncanonical or oversized replay run")
        count, = read("B")
        if count > 8:
            raise ValueError("too many actors in replay action")
        actions = [read("IHbb") for _ in range(count)]
        last = 0
        for actor, buttons, x, y in actions:
            if actor <= last or buttons >= 512 or min(x, y) == -128 or not (buttons or x or y):
                raise ValueError("invalid replay action")
            last = actor
        if actions == previous:
            raise ValueError("split replay run")
        previous = actions
        remaining -= length
    if body.read(1):
        raise ValueError("trailing replay data")
    return version, ticks, scenario


def trails(data, host, ticks):
    """Require tick zero, every 60 ticks and the final tick, including short tails."""
    # Rust str::lines accepts LF and CRLF, unlike Python's broader splitlines().
    records = data.decode("ascii").replace("\r\n", "\n").split("\n")
    lines = (line for line in records if line and not line.startswith("#"))
    if next(lines, None) != f"architecture {host}":
        raise ValueError(f"wrong architecture for {host} trail")
    result = {}
    for name, end in sorted(ticks.items()):
        if next(lines, None) != f"replay {name} {end}":
            raise ValueError(f"expected {host} trail for {name} through tick {end}")
        result[name] = []
        previous, tick = -1, 0
        while True:
            line = next(lines, "")
            record = re.fullmatch(r"([0-9]+) ([0-9a-f]{16})(?: ([0-9a-f]+))?", line)
            if (not record or record[1] != str(tick)
                    or len(record[3] or "") != 4 * (tick - previous - 1)):
                raise ValueError(f"invalid {host} checkpoint or low16 data for {name} at {tick}")
            result[name].append(line)
            if tick == end:
                break
            previous, tick = tick, min(tick + 60, end)
    if next(lines, None) is not None:
        raise ValueError(f"extra records in {host} trail")
    return result


def validate(files, expected, *, scenario_count=None):
    versions, ticks, scenarios = Counter(), {}, set()
    digest = sha256()
    for name, data in sorted(files.items()):
        digest.update(name.encode("ascii") + b"\0" + sha256(data).digest())
        if name in TRAILS:
            continue
        match = REPLAY.fullmatch(name)
        if not match:
            raise ValueError(f"unexpected archive file {name}")
        try:
            version, ticks[match[1]], scenario = _recording(data)
            scenarios.add(scenario)
        except ValueError as error:
            raise ValueError(f"{name}: {error}") from error
        versions[version] += 1
    if versions != {1: 39, 2: 13} or not TRAILS <= files.keys():
        raise ValueError("expected 39 format 1 and 13 format 2 replays and both trails")
    arm, x86 = (trails(files[f"checksums.{host}.txt"], host, ticks) for host in HOSTS)
    changed = {name for name in ticks if arm[name] != x86[name]}
    if changed != DIFFERENCES:
        raise ValueError(f"unexpected architecture differences: {sorted(changed)}")
    if digest.hexdigest() != expected:
        raise ValueError("replay archive SHA-256 mismatch")
    if scenario_count is not None and len(scenarios) != scenario_count:
        raise ValueError(f"expected {scenario_count} distinct scenario IDs, found {len(scenarios)}")
    return sum(ticks.values())


def _nature_tables(data):
    if len(data) != 1064:
        raise ValueError("expected the 1,064-byte nature-encounter recording")
    return struct.unpack_from("<Q", data, 36)[0]


def check_recordings(historical, later, tables=LATER_TABLES):
    """Compare two validated archives, excluding the separate host trails."""
    names = historical.keys() - TRAILS
    if (len(names) != 52 or names != later.keys() - TRAILS or NATURE not in names
            or any(historical[name] != later[name] for name in names - {NATURE})):
        raise ValueError("expected identical recordings except for nature-encounter")
    old, new = historical[NATURE], later[NATURE]
    if ((_nature_tables(old), _nature_tables(new)) != (HISTORICAL_TABLES, tables)
            or old[:36] != new[:36] or old[44:-8] != new[44:-8] or old[-8:] == new[-8:]):
        raise ValueError("only the nature-encounter tables hash and file trailer should change")


def check_playback(files, host, generated, log):
    """Match the complete native report, including the per-step allocation gate."""
    if host not in HOSTS or generated != files[f"checksums.{host}.txt"]:
        raise ValueError("playback differs from the pinned host trail")
    ticks = {key[:-8]: replay(data)[1] for key, data in files.items() if REPLAY.fullmatch(key)}
    expected = trails(generated, host, ticks)
    # Every eprintln! in the native runner terminates its record, summary included.
    lines = log.split("\n")
    if (not ticks or len(lines) != len(ticks) + 2
            or lines[-2:] != [f"{len(ticks)} replays reach their checksums on {host}", ""]):
        raise ValueError("missing or incomplete playback summary")
    for line, name in zip(lines, sorted(ticks)):
        end = expected[name][-1].split()[1]
        prefix = f"ok {name}: {ticks[name]} ticks, ends at {end}, 0 allocations in the step, "
        times = _STEP_TIMES.fullmatch(line, len(prefix))
        # The two durations summarize the same steps. This checks consistency only.
        if not line.startswith(prefix) or not times or Decimal(times[1]) > Decimal(times[2]):
            raise ValueError(f"invalid playback result for {name}: {line}")


def _run(files, runner, env, *, crossed=False):
    """Run a trusted binary on a fresh copy of an already validated corpus."""
    with TemporaryDirectory(prefix="m7-playback-") as tmp:
        source, output = Path(tmp) / "in", Path(tmp) / "out"
        source.mkdir()
        for name, data in files.items():
            if not REPLAY.fullmatch(name) and name not in TRAILS:
                raise ValueError(f"invalid archive name: {name!r}")
            (source / name).write_bytes(data)
        command = [runner, "check", "--dir", source, "--out", output]
        if crossed:
            command.extend(["--replay", "nature-encounter"])
        # Text mode would silently turn bare carriage returns into report lines.
        proc = subprocess.run(command, cwd=tmp, env=env, capture_output=True)
        log = proc.stderr.decode("utf-8").replace("\r\n", "\n")
        if crossed and proc.returncode != 1:
            raise ValueError(f"expected crossed nature-encounter rejection, got exit {proc.returncode}")
        if not crossed and proc.returncode:
            raise ValueError(f"replay runner failed ({proc.returncode}): {log.strip()}")
        if proc.stdout or not output.is_dir() or output.is_symlink():
            raise ValueError("unexpected playback output")
        paths = list(output.iterdir())
        # A hard link back to the expected input would pass the byte comparison.
        if (len(paths) != 1 or paths[0].name not in TRAILS or paths[0].is_symlink()
                or not paths[0].is_file() or paths[0].stat().st_nlink != 1):
            raise ValueError("expected a single regenerated host trail")
        if (source.is_symlink() or not source.is_dir() or set(p.name for p in source.iterdir()) != files.keys()
                or any((source / name).is_symlink() or not (source / name).is_file()
                       or (source / name).read_bytes() != data
                       for name, data in files.items())):
            raise ValueError("playback changed a frozen input")
        return paths[0], paths[0].read_bytes(), log


def playback(files, runner, env):
    path, generated, log = _run(files, runner, env)
    host = path.name.split(".")[1]
    check_playback(files, host, generated, log)
    return host, sha256(generated).hexdigest()


def check_crossed(files, runner, env, host, later=LATER_TABLES):
    """Require the opposite build to reject just the changed recording before play."""
    recorded = _nature_tables(files.get(NATURE, b""))
    if recorded not in (HISTORICAL_TABLES, later) or host not in HOSTS:
        raise ValueError("unknown crossed nature-encounter tables hash or host")
    current = later if recorded == HISTORICAL_TABLES else HISTORICAL_TABLES
    path, generated, log = _run(files, runner, env, crossed=True)
    # The runner copies the unplayed checksums into its output on rejection.
    if path.name != f"checksums.{host}.txt" or generated != files.get(path.name):
        raise ValueError("crossed playback changed the host trail")
    # Match the entire diagnostic, including the CLI's standard help. A second
    # failure, a partial success or a different rejection must never count.
    expected = (
        "FAILED nature-encounter: the move data, controller setup or collision world changed "
        f"since this replay was recorded (hash {recorded:016x}, now {current:016x}), "
        "so it would run a different fight: re-record it with `cargo xtask replay --update`, "
        "then review what moved\n\n"
        f"This run's values are in {path}, as the whole file should be, and CI uploads that directory.\n"
        "To take them on a machine of this architecture: cargo xtask replay --update\n"
        "To take them from a CI run, as x86-64's come from Linux:\n"
        "    gh run download <run> -n replay-checksums-ubuntu-24.04 -D <dir>\n"
        f"    copy <dir>/{path.name} to tests/replays/{path.name}, and commit it\n\n"
        f"1 failures on {host}\n")
    if log != expected:
        raise ValueError(f"expected only the nature-encounter tables mismatch "
                         f"(hash {recorded:016x}, now {current:016x}) on {host}")
