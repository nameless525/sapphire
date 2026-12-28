"""Generate trusted signal fixtures, check them, and optionally time full-file rechecks."""
import argparse
import csv
from hashlib import sha256
from math import isfinite
from pathlib import Path
import re
from statistics import median
import subprocess
import sys
import tempfile

SIZES = (1, 6, 32, 64, 128, 256)
ORDERS = ("012", "021", "102", "120", "201", "210") * 4
HEADER = ["sites", "trial", "order", "grouped_us", "pack_us", "private_us"]
CAPTURES = {
    "paired.csv": "efe7eb69c790eafd34295d230101b0566d6b6a1353e0f191efd6f24dea4ab878",
    "repeat.csv": "c8e1064e2ea01a66ef2cee553dc1b4678f8cf0ad007c2496ba7f572442769d41",
}
SCHEDULE_HEADER = "sites,trial,order,narrow_us,repeated_us,shared_us".split(",")
SCHEDULE_CAPTURES = {
    "scheduler-1.csv": "0a906004dcbf183f483dd37f133daa067aab796fa296138d552635e615a08aaf",
    "scheduler-2.csv": "c2afc8b8ca22044ce7535af43b5ddf35a75c39cbcc5e86c25ea5e6997fd050c8"
}
CALL = re.compile(r'Rule\.when\(Events\.(\w+)')
MIXED_HEADER = "sites,trial,order,repeated_us,shared_us,bound_us".split(",")
MIXED_CAPTURES = {
    "mixed-1.csv": "1beb363cb1453188efacb85e5b00cc95f9d3e1ee2a0ea654f549f524af5d689c",
    "mixed-2.csv": "d2904ef78dd417a2c777e80119f19ee6090b8069b9070db144cc1a0217a517db",
}


def declarations(source):
    """Convert only the trusted D35 wrapper to a frontend definition file."""
    types, rest = source.split("return function(\n")
    params, body = rest.split("\n)\n")
    types = re.sub(r'^type (\w+) = \{read kind: "\1"\}$', r'declare extern type \1 with end', types, flags=re.M)
    params = re.sub(r',?\n    (\w+):', r'\ndeclare \1:', "\n" + params)
    pack = "declare extern type vector with end\n" + types.replace("type QuestEvent =", "export type QuestEvent =") + params
    return pack, body


def generate(work):
    tools = str(Path(__file__).resolve().parents[1])
    if tools not in sys.path:
        sys.path.append(tools)
    import m7_api

    source, count = m7_api.signal_fixture(m7_api.examples(), m7_api.inventory()[1], benchmark=True)
    pack, body = declarations(source)
    prefix, signals = pack.split("type Signal<")
    signals, suffix = signals.split("type Fault =")
    suffix = "type Fault =" + suffix
    records = re.findall(r'^    read (\w+): Signal<(.+), "\1"(.*?)>,$', signals, re.M)
    if len(records) != 256 or len(set(name for name, _, _ in records)) != 256:
        raise ValueError("expected 256 distinct signal declarations")

    # Keep payload and argument types identical across the three APIs.
    grouped, private, signatures = [], [], []
    shapes = {"": "none", ', {reaction: "arcane_overload"}?': "reaction", ', {key: "harbor_watch"}?': "key"}
    for name, payload, args in records:
        grouped.append(f'    read {name}: Signal<{payload}, "{shapes[args]}", "{name}">,')
        private.append(f'    read {name}: "{name}",')
        signatures.append(f'    read {name}: ("{name}"{args}) -> Builder<{payload}>,')
    overloads = [f'(<T,K>(Signal<T,"{shape}",K>{args}) -> Builder<T>)' for args, shape in shapes.items()]

    def api(fields, methods):
        return "type Signals = {\n" + "\n".join(fields) + "\n}\ntype RuleApi = {\n" + methods + "\n}\n"

    tag = "type Signal<T,F,K> = {read [never]: () -> (T,F,K)}\n"
    (work / "pack.d.luau").write_bytes(pack.encode())
    (work / "grouped.d.luau").write_bytes((prefix + tag + api(grouped, "read when: " + " & ".join(overloads)) + suffix).encode())
    (work / "private.d.luau").write_bytes((prefix + api(private, "\n".join(signatures)) + suffix).encode())

    # Start at the first real example, after the wrapper's local assertions.
    calls = body[body.index("\ndo\n") + 1:].removesuffix("\nend\n").splitlines()
    examples, synthetic = calls[:-250], calls[-250:]
    if not all("ev.probe" in call for call in synthetic):
        raise ValueError("expected 250 single-line payload checks")
    for n in SIZES:
        if n == 1:
            script = (m7_api.PILOT / "knell.luau").read_text()
        else:
            script = "--!strict\n--@sim\n" + "\n".join(examples + synthetic[:n - 6]) + "\n"
        rewritten, sites = CALL.subn(r'Rule.\1(Events.\1', script)
        if sites != n or len(set(CALL.findall(script))) != n or script.count("ev.health") != 1:
            raise ValueError(f"expected {n} distinct calls and one health read")
        (work / f"{n}.luau").write_bytes(script.encode())
        (work / f"private_{n}.luau").write_bytes(rewritten.encode())
    print(f"{count} published names padded to 256.", flush=True)


def scheduled(work, *, mixed=False):
    """Recreate the two full scheduling declarations beside the narrow control.

    The trusted driver requires three fixed filenames. Use its generic source
    in both public-script slots. No private API rewrites participate here.
    """
    generate(work)
    import m7_api
    if sha256(b"".join(f.read_bytes() for f in sorted(work.iterdir()))).hexdigest() != (
            "43b3fc450f0c3c8a6e032f2e8c1e9eb444862aeab4e97f8ec76d474b7db5e669"):
        raise ValueError("historical exercise drifted")
    text = (Path(__file__).with_name("sim.d.luau")).read_text(encoding="utf-8")
    shared = text.split("-- <signal-builder>\n")[1].split("-- </signal-builder>")[0]
    active, _ = m7_api.signal_fixture(m7_api.examples(), m7_api.inventory()[1])
    if not shared or shared not in active:
        raise ValueError("declaration differs from the authoring check")
    before = shared.replace("-- Name the complete terminal signature so every stage can share it.\n", "")
    before = before.replace("type Run<T> = (Atomic<T>, (T) -> ()) -> ()\n"
                            "type InspectRun<T> = (never, (T) -> ()) -> ()",
                            "type Run<T, Self> = (Self, (T) -> ()) -> ()")
    before = before.replace("read run: Run<T>", "read run: Run<T, Atomic<T>>")
    before = before.replace("read run: InspectRun<T>", "read run: Run<T, never>")
    if sha256(before.encode()).hexdigest() != (
            "8e2c7263a342bb4c71a504b9c6c6a6d76413f0d7911886deac2a8f8c4083c3ea"):
        raise ValueError("full reference builder changed")
    if mixed:
        base, _ = declarations(active)
        mixed_workload(work, base, shared, before, m7_api.PROBE_REQUESTS)
        return
    base = (work / "pack.d.luau").read_text(encoding="utf-8")
    a, b = base.index("type Atomic<T>"), base.index("-- Type-level only.")
    for key, variant in (("grouped", base[a:b]), ("pack", before), ("private", shared)):
        (work / (key + ".d.luau")).write_bytes((base[:a]+variant+base[b:]).encode())
    for n in SIZES:
        (work / f"private_{n}.luau").write_bytes((work / f"{n}.luau").read_bytes())


def mixed_workload(work, base, shared, before, requests):
    """Run the same public calls through three full scheduling declarations."""
    bound, count = re.subn(r'^    read (\w+): Signal<([^,]+), "\1"',
                           r'    read \1: Signal<Builder<\2>, "\1"', base, flags=re.M)
    when = "read when: <T, K, F...>(Signal<T, K, F...>, F...) -> Builder<T>"
    if count != 256 or base.count(when) != 1 or base.count(shared) != 1:
        raise ValueError("unexpected active catalogue or rule signature")
    bound = bound.replace(when, "read when: <B, K, F...>(Signal<B, K, F...>, F...) -> B")
    for slot, definition in zip(("grouped", "pack", "private"), (base.replace(shared, before), base, bound)):
        (work / f"{slot}.d.luau").write_bytes(definition.encode())

    # Cycle through the real keys. Only the two required-filter probes have
    # synthetic payloads. Every eight calls advance each key's modifier mask
    # by an odd stride, so no key repeats a subset in the first 256 extras.
    cases = [
        ("phase", "", "actor", "Actor"),
        ("fact_learned", "", "fact", "FactId"),
        ("field_reaction", ', {reaction = "arcane_overload"}', "caster", "Actor"),
        *((name, ', {key = "harbor_watch"}', "quest", "QuestId")
          for name in ("quest_started", "quest_failed", "quest_completed")),
        *((name, f', {{key = "{key}"}}', "probe", f'"{name}"') for name, key in requests.items()),
    ]
    if len(cases) != 8:
        raise ValueError("expected eight mixed events")
    calls = []
    for i in range(max(SIZES) - 6):
        cycle, index = divmod(i, len(cases))
        name, args, field, kind = cases[index]
        if name not in requests and cycle % 2 == 0:
            args = ""
        steps = (f":where(function(ev) return ev.{field} ~= nil end)", ":cooldown(3)",
                 ":priority(2)", ":confirmed_only()", ":atomic()")
        mask = (index * 7 + cycle * 13) % 32
        chain = "".join(step for bit, step in enumerate(steps) if mask & (1 << bit))
        calls.append(f"Rule.when(Events.{name}{args}){chain}:run(function(ev) local _id: {kind} = ev.{field} end)\n")
    examples = (work / "6.luau").read_bytes()
    for n in SIZES:
        script = (work / "1.luau").read_bytes() if n == 1 else examples + "".join(calls[:n - 6]).encode()
        for prefix in ("", "private_"):
            (work / f"{prefix}{n}.luau").write_bytes(script)


def schedule_csv(text, header=SCHEDULE_HEADER):
    first, sep, rest = text.partition("\n")
    if first != ",".join(HEADER) or not sep:
        raise ValueError("unexpected driver columns")
    return ",".join(header) + sep + rest


def schedule_summary(text, header=SCHEDULE_HEADER):
    first, second, third = [name.removesuffix("_us") for name in header[3:]]
    print(f"Sites {first:>8} {second:>10} {third:>8}   paired savings vs {second}   wins")
    for n, (control, prior, current) in samples(text, header=header).items():
        paired = median(1 - x / y for x, y in zip(current, prior))
        wins = sum(x < y for x, y in zip(current, prior))
        print(f"{n:5} {median(control):8.3f} {median(prior):10.3f} {median(current):8.3f}"
              f" {paired:28.1%} {wins:6}/24")

def samples(text, *, header=HEADER):
    rows = csv.reader(text.splitlines(), strict=True)
    if next(rows, None) != header:
        raise ValueError("unexpected timing header")
    results = {}
    for n in SIZES:
        runs = []
        for trial, order in enumerate(ORDERS):
            row = next(rows, [])
            if len(row) != len(header) or row[:3] != [str(n), str(trial), order]:
                raise ValueError(f"expected {n} sites, trial {trial}, order {order} and three timings")
            times = tuple(float(field) / 1000 for field in row[3:])
            if not all(isfinite(t) and t > 0 for t in times):
                raise ValueError(f"invalid timing at {n} sites, trial {trial}")
            runs.append(times)
        results[n] = tuple(zip(*runs))
    if next(rows, None) is not None:
        raise ValueError("unexpected extra timing row")
    return results


def summary(text):
    results = samples(text)
    print("Median milliseconds and median paired time savings")
    print("sites  grouped   pack   private    vs grouped   vs private    wins vs grouped   wins vs private")
    for n, (group, pack, private) in results.items():
        savings = [median(1 - p / b for p, b in zip(pack, baseline)) for baseline in (group, private)]
        wins = [sum(p < b for p, b in zip(pack, baseline)) for baseline in (group, private)]
        print(f"{n:5} {median(group):8.3f} {median(pack):7.3f} {median(private):8.3f}"
              f"{savings[0]:14.1%} {savings[1]:13.1%} {wins[0]:15}/24 {wins[1]:14}/24")


def check_captures(directory, *, scheduler=False, mixed=False):
    captures = MIXED_CAPTURES if mixed else SCHEDULE_CAPTURES if scheduler else CAPTURES
    for name, expected in captures.items():
        data = (directory / name).read_bytes()
        digest = sha256(data).hexdigest()
        if digest != expected:
            raise ValueError(f"{name} SHA-256 mismatch: {digest}")
        print(f"{name} SHA-256 {digest}")
        if scheduler or mixed:
            schedule_summary(data.decode("ascii"), MIXED_HEADER if mixed else SCHEDULE_HEADER)
        else:
            summary(data.decode("ascii"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="?")
    parser.add_argument("--check-captures", action="store_true", help="validate and summarize both archived CSVs")
    parser.add_argument("--csv", type=Path, help="also measure and write paired microsecond samples to this file")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--scheduler", action="store_true", help="compare the two complete scheduling declarations against the narrow control")
    mode.add_argument("--mixed", action="store_true", help="check repeated event keys, current filters and full scheduling")
    args = parser.parse_args()
    if args.check_captures:
        if args.binary or args.csv:
            parser.error("--check-captures takes neither a binary nor --csv")
        try:
            check_captures(Path(__file__).resolve().parent, scheduler=args.scheduler, mixed=args.mixed)
        except (OSError, ValueError, csv.Error) as error:
            parser.error(str(error))
        return
    if not args.binary:
        parser.error("provide a type_cost binary or --check-captures")
    with tempfile.TemporaryDirectory() as tmp:
        command = [args.binary.resolve(), "measure" if args.csv else "verify"]
        if args.scheduler or args.mixed:
            scheduled(Path(tmp), mixed=args.mixed)
            if args.mixed:
                command.append("--mixed")
        else:
            generate(Path(tmp))
        result = subprocess.run(command, cwd=tmp, stdout=subprocess.PIPE, text=True, timeout=180, check=True)
    print("All three methods accepted each file and rejected each payload typo.")
    if args.mixed:
        print("All three methods reported the eleven mixed errors at their original lines.")
    if args.csv:
        if args.scheduler or args.mixed:
            header = MIXED_HEADER if args.mixed else SCHEDULE_HEADER
            output = schedule_csv(result.stdout, header)
            schedule_summary(output, header)
        else:
            output = result.stdout
            summary(output)
        args.csv.write_bytes(output.encode("ascii"))


if __name__ == "__main__":
    main()
