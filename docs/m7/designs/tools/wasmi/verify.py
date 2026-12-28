"""Offline macOS arm64 release comparison of the two M7 Wasmi probes.

--guest-state builds only the patched tree and checks in Wasmi that a reset guest equals a fresh one
(guest_state.rs) against the retained guest_state.txt. --guest-reset adds that check and the timed
reset plans of guest_reset.rs to the full comparison. --checked-access builds the laboratory of
checked_access/ on unpatched Wasmi and compares it with its retained output. Its C guests also need a
clang with the wasm32 target and wasm-ld (CLANG and WASM_LD, else PATH).

Nothing is downloaded. If the toolchain or a needed crate is not on this machine, the command prints a
line that starts with SKIP and ends with exit code 77. That is not a pass."""
import argparse
from collections import Counter
from hashlib import sha256
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile

if __package__:
    from .checked_access import guests as lab
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from checked_access import guests as lab


HERE = Path(__file__).resolve().parent
TARGET = "aarch64-apple-darwin"
RUST = "1.99.0"
FLAGS = "-C llvm-args=-fp-contract=off"
INDEX = "index.crates.io-1949cf8c6b5b557f"
CORE = "wasmi_core-2.0.6"
LOCK = "4cf3a24a90e514443c3d4189bdc8b2d977d2dcfb7e0733409ac76f9f0e4e3bd3"
PATCH = "f3c2689c09012a60f3d906483d41800cea8ce6ba832d73f559bc844e0f79db4d"
PATCHED_LOCK = "67fce7de67e10c6d46b39b7730fd9658ea38db798e91f2576ead97267bcb5eca"
VALUE = "cf17de1ded1bf6a2f1125ff51c5623aa9b41902cfb893f4c780593be79de9e1e"
PATCHED_VALUE = "3e87958eb048d48906250bf33301a0986512cced193e9780f194f1dd970c2109"

TRACE = "e58059010b06bc2bf014765d1a7f535498e3fdc9296b1271ac55833c0d09b014"

# Named instructions only. Include widening, complex and matrix forms.
FUSED = set("""
    fmadd fmsub fnmadd fnmsub fmad fmsb fnmad fnmsb
    fmla fmls fnmla fnmls fcmla fmmla bfmla bfmls bfmmla
    fmlal fmlal2 fmlalb fmlalt fmlsl fmlsl2 fmlslb fmlslt
    bfmlal bfmlalb bfmlalt bfmlsl bfmlslb bfmlslt
    fmlall fmlallbb fmlallbt fmlalltb fmlalltt
    fmopa fmops fmop4a fmop4s bfmopa bfmops bfmop4a bfmop4s
""".split())
SKIPPED = 77
# Cargo opens the archives of all locked crates but these five before it compiles, also those of features that are off.
UNOPENED = {"proc-macro2", "quote", "serde_derive", "syn", "unicode-ident"}
FETCH = "cargo +1.99.0 fetch --locked --manifest-path designs/tools/wasmi/Cargo.toml"
HANDLERS = {f"{ty}_relaxed_{op}_ssss" for ty in ("f32x4", "f64x2")
            for op in ("madd", "nmadd")}


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Missing(Exception):
    """A tool or crate that this machine does not have."""


def check_hash(path, expected):
    require(sha256(path.read_bytes()).hexdigest() == expected, f"SHA-256 mismatch for {path}")


def index_bucket(name):
    """Return the Cargo sparse-index bucket path for a crate name of any length."""
    lower = name.lower()
    if len(lower) == 1:
        return "1"
    if len(lower) == 2:
        return "2"
    if len(lower) == 3:
        return f"3/{lower[0]}"
    return f"{lower[:2]}/{lower[2:4]}"


def stage_registry(lock, registry):
    """Copy sparse metadata and authenticated archives only. Cargo unpacks them."""
    source = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry"
    index = Path("index") / INDEX
    cache = Path("cache") / INDEX
    # This exact lockfile is pinned. Some optional crates have only index entries.
    packages = re.findall(r'name = "([^"]+)"\nversion = "([^"]+)"\nsource = .*\nchecksum = "(\w+)"',
                          lock.read_text())
    wanted = {"index configuration": index / "config.json"}
    for name, version, _ in packages:
        wanted[f"index entry of {name}"] = index / ".cache" / index_bucket(name) / name.lower()
        if name not in UNOPENED:
            wanted[f"{name} {version}"] = cache / f"{name}-{version}.crate"
    absent = [what for what, path in wanted.items() if not (source / path).is_file()]
    if absent:
        raise Missing(f"not in the cargo registry of this machine: {', '.join(absent)}. To get it once: {FETCH}")
    (registry / cache).mkdir(parents=True)
    (registry / index).mkdir(parents=True)
    shutil.copyfile(source / index / "config.json", registry / index / "config.json")
    for name, version, checksum in packages:
        bucket = index_bucket(name)
        entry = index / ".cache" / bucket / name.lower()
        (registry / entry).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / entry, registry / entry)
        archive = cache / f"{name}-{version}.crate"
        if (source / archive).is_file():
            shutil.copyfile(source / archive, registry / archive)
            check_hash(registry / archive, checksum)


def scan(loads, assembly, undefined, patched):
    # Account for every 4-byte instruction and every import, even on a zero-hit run.
    sections = re.findall(r"sectname __text\s+segname __TEXT\s+addr (0x\w+)\s+size (0x\w+)", loads)
    counts = re.findall(r"\bnundefsym (\d+)", loads)
    require(len(sections) == len(counts) == 1, "missing or ambiguous Mach-O metadata")
    start, size = (int(field, 16) for field in sections[0])
    require(start % 4 == 0 and size > 0 and size % 4 == 0, "invalid Mach-O instruction range")
    imports = undefined.splitlines()
    require(len(imports) == int(counts[0]) and "_malloc" in imports, "incomplete nm -u output")
    require(len(set(imports)) == len(imports), "duplicate imported symbol")
    for name in imports:
        require(name == "dyld_stub_binder" or re.fullmatch(r"_[a-zA-Z0-9_.$]+", name),
                f"unexpected nm output {name}")
        base = name.lstrip("_").split("$")[0].lower()
        require(not re.fullmatch(r"(?:builtin_)?fma(?:f|l|f16|f128|sf4|df4|tf4|xf4)?", base),
                f"external FMA reference {name}")

    address = start
    handler = None
    seen, fused_handlers = set(), set()
    hits = Counter()
    lines = iter(assembly.splitlines())
    next(lines, None)  # binary path
    require(next(lines, None) == "(__TEXT,__text) section", "unexpected otool -tvV header")
    for line in lines:
        if line.endswith(":") and not line[0].isspace() and "\t" not in line:
            handler = next((h for h in HANDLERS if line.endswith(h + ":")
                            and "wasmi6engine8executor7handler4exec4simd" in line), None)
            continue
        fields = line.split(None, 2)
        if (len(fields) < 2 or not re.fullmatch(r"[0-9A-Fa-f]{16}", fields[0])
                or int(fields[0], 16) != address
                or not re.fullmatch(r"[a-zA-Z][a-zA-Z0-9]*(?:\.[a-zA-Z0-9]+)?", fields[1])
                or fields[1].lower().split(".")[0] in {"unknown", "invalid", "undefined", "unallocated"}
                or re.fullmatch("[0-9a-fA-F]{8}", fields[1])):
            raise ValueError(f"missing or undecoded instruction at {address:#x} near {line!r}")
        address += 4
        if handler:
            seen.add(handler)
        op = fields[1].lower().split(".")[0]
        if op in FUSED:
            hits[op] += 1
            if handler:
                fused_handlers.add(handler)
    require(address == start + size and seen == HANDLERS, "incomplete text or missing Wasmi handlers")
    if patched:
        require(not hits, f"patched probe still contains {dict(hits)}")
    else:
        require(fused_handlers == HANDLERS, "baseline missing relaxed SIMD positive controls")
    counts = ", ".join(f"{n} {op}" for op, n in sorted(hits.items()))
    detail = f" ({counts})" if counts else ""
    return (f"{size // 4} instructions, {sum(hits.values())} fused{detail}, "
            f"{len(imports)} imports, 0 FMA imports")


def check_simd(run, deps, rustc, patched, full):
    args = []
    for crate in ("wasmi", "wasmi_core"):
        library, = deps.glob(f"lib{crate}-*.rlib")
        args.extend(["--extern", f"{crate}={library}"])
    run(rustc, "-O", *FLAGS.split(), "--edition=2024", "--target", TARGET,
        "-L", f"dependency={deps}", *args, "simd_checks.rs", "-o", "simd")
    simd = run("./simd", *(["--patched"] if patched else [])).decode()
    if full:
        print(simd, end="")
    expected = [f"0x{op:x}: relaxed SIMD support is not enabled (at offset 0x28)"
                for op in range(0x105, 0x109)]
    expected.append(f"12 regular SIMD checks passed, patched helper checks = {str(patched).lower()}")
    require(simd.splitlines() == expected, "SIMD checks incomplete")


def compare(got, name):
    """Compare a report with the retained one and name the first line that differs."""
    want = (HERE / "checked_access" / name).read_text(encoding="utf-8")
    if got != want:
        rows = zip([*got.splitlines(), "end"], [*want.splitlines(), "end"])
        raise ValueError(f"{name} differs: " + next((f"got {a!r}, retained {b!r}" for a, b in rows if a != b), "length"))


def checked_access(root, run, build, rustc, update=False):
    """The laboratory of D32 #guest-code-size on unpatched Wasmi. Raises Missing after the part without C guests."""
    shutil.copytree(HERE / "checked_access", root / "checked_access")
    manifest = root / "Cargo.toml"

    def compile_lab(label):
        deps = build(label)
        externs = []
        for crate in ("wasmi", "wasmparser"):
            library, = deps.glob(f"lib{crate}-*.rlib")
            externs.extend(["--extern", f"{crate}={library}"])
        run(rustc, "-O", *FLAGS.split(), "-D", "warnings", "--edition=2024", "--target", TARGET,
            "-L", f"dependency={deps}", *externs, "checked_access/main.rs", "-o", f"lab-{label}")
        return lambda *args, **more: run(f"./lab-{label}", *args, **more).decode()

    def report(text, name):
        if update:
            (HERE / "checked_access" / name).write_text(text, encoding="utf-8")
        print(text, end="", flush=True)

    direct = compile_lab("base")
    engine = direct()
    report(engine, "engine.txt")
    compare(engine, "engine.txt")
    print("PASS  engine.txt", flush=True)
    try:
        clang, linker, version = lab.tools()
    except lab.NoCompiler as error:
        raise Missing(f"engine.txt matches, but the C guests were not run: {error}") from error
    out = root / "guests"
    out.mkdir()
    text = lab.run(lambda lines: direct("rosters", input=lines.encode()), lambda path: direct("guests", path),
                   out, clang, linker, version)
    before = manifest.read_text()
    require(before.count('"auto-dispatch"') == 1, "unexpected Cargo.toml")
    manifest.write_text(before.replace('"auto-dispatch"', '"auto-dispatch", "indirect-dispatch"'))
    indirect = compile_lab("indirect")
    text += lab.mixed(lambda lines: indirect("rosters", input=lines.encode()), out)
    report(text, "guests.txt")
    if version != (HERE / "checked_access" / "guests.txt").read_text(encoding="utf-8").splitlines()[0]:
        raise Missing(f"engine.txt matches and the C guests ran, but guests.txt was not compared: it belongs to another compiler than {version}")
    compare(text, "guests.txt")
    print("PASS  guests.txt")


def verify(root, full, guest_reset=False, guest_state=False, access=False, update=False):
    for name in ("Cargo.toml", "Cargo.lock", "g2.patch", "simd_checks.rs"):
        shutil.copyfile(HERE / name, root / name)
    shutil.copytree(HERE / "src", root / "src")
    lock = root / "Cargo.lock"
    patch = root / "g2.patch"
    check_hash(lock, LOCK)
    check_hash(patch, PATCH)
    check_hash(HERE / "arm64.txt", TRACE)
    home = root / "cargo"
    stage_registry(lock, home / "registry")

    # Resolve an installed toolchain without rustup's implicit downloads. Discard
    # inherited Cargo overrides, wrapper commands, flags and target directories.
    try:
        cargo = Path(subprocess.check_output(
            ["rustup", "which", "--toolchain", RUST, "cargo"], cwd=root, text=True,
            env=dict(os.environ, CARGO_HOME=str(home), RUSTUP_AUTO_INSTALL="0")).strip())
    except (FileNotFoundError, subprocess.CalledProcessError) as error:
        raise Missing(f"rustup with the Rust {RUST} toolchain is not on this machine") from error
    rustc = cargo.with_name("rustc")
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), TMPDIR=str(root),
               DYLD_FALLBACK_LIBRARY_PATH=str(cargo.parent.parent / "lib"),
               CARGO_HOME=str(home), CARGO_NET_OFFLINE="true", RUSTC=str(rustc), RUSTFLAGS=FLAGS)

    def run(*args, **more):
        return subprocess.check_output(args, cwd=root, env=env, **more)

    def build(label):
        run(cargo, "build", "--quiet", "--release", "--frozen", "--target", TARGET, "--target-dir", label)
        return root / label / TARGET / "release" / "deps"

    require(run(rustc, "--version").startswith(f"rustc {RUST} ".encode()), "wrong rustc")
    print(f"{TARGET} release, Rust {RUST}, {FLAGS}", flush=True)
    if access:
        return checked_access(root, run, build, rustc, update)
    traces = []
    for label in ("g2",) if guest_state else ("base", "g2"):
        patched = label == "g2"
        if patched:
            core = root / CORE
            run("tar", "-xzf", home / "registry" / "cache" / INDEX / f"{CORE}.crate", "-C", root)
            value = core / "src/value.rs"
            check_hash(value, VALUE)
            run("patch", "-s", "-F", "0", "-p1", "-d", core, "-i", patch)
            check_hash(value, PATCHED_VALUE)
            with (root / "Cargo.toml").open("a") as manifest:
                manifest.write(f'\n[patch.crates-io]\nwasmi_core = {{ path = "{CORE}" }}\n')
            run(cargo, "update", "--quiet", "--offline", "-p", "wasmi_core")
            check_hash(lock, PATCHED_LOCK)
        release = build(label).parent
        probe = release / "m7-wasmi-probe"
        score = scan(run("otool", "-l", probe).decode(), run("otool", "-tvV", probe).decode(),
                     run("nm", "-u", probe).decode(), patched)
        print(f"{label}  {score}", flush=True)
        if guest_state:
            break
        traces.append(run(probe))
        if full:
            print(traces[-1].decode(), end="")
        check_simd(run, release / "deps", rustc, patched, full)

    if not guest_state:
        require(traces[0] == traces[1], "base and g2 stdout differ")
        require(traces[0] and traces[0] == (HERE / "arm64.txt").read_bytes(), "trace differs from arm64.txt")
        print("PASS  Both probes match arm64.txt and pass SIMD checks")
        print(f"Trace SHA-256  {sha256(traces[0]).hexdigest()}")
    if guest_reset or guest_state:
        # Separate binary on the exact G2 dependencies, never replace
        # the two historical probes or relax their instruction/trace gates.
        for name in ("guest_reset.rs", "guest_state.rs"):
            shutil.copyfile(HERE / name, root / name)
        deps = root / "g2" / TARGET / "release" / "deps"
        externs = []
        for crate in ("wasmi", "wasmparser"):
            library, = deps.glob(f"lib{crate}-*.rlib")
            externs.extend(["--extern", f"{crate}={library}"])
        run(rustc, "-O", *FLAGS.split(), "-D", "warnings", "--edition=2024", "--target", TARGET,
            "-L", f"dependency={deps}", *externs, "guest_reset.rs", "-o", "reset")
        score = scan(run("otool", "-l", "reset").decode(), run("otool", "-tvV", "reset").decode(),
                     run("nm", "-u", "reset").decode(), True)
        print(f"reset  {score}", flush=True)
        state = run("./reset", "--state")
        print(state.decode(), end="", flush=True)
        require(state == (HERE / "guest_state.txt").read_bytes(), "guest state differs from guest_state.txt")
        if guest_reset:
            print(run("./reset").decode(), end="")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full", action="store_true", help="show both probes and SIMD stdout")
    parser.add_argument("--guest-reset", action="store_true", help="also check the guest state and time the static reset plans")
    parser.add_argument("--guest-state", action="store_true", help="only check that a reset guest equals a fresh one")
    parser.add_argument("--checked-access", action="store_true", help="only run the laboratory of the checked accesses and the trial load")
    parser.add_argument("--update", action="store_true", help="with --checked-access: write its retained output instead of only comparing it")
    args = parser.parse_args()
    if (args.guest_state or args.checked_access) and (args.full or args.guest_reset or args.guest_state and args.checked_access):
        parser.error("--guest-state and --checked-access run alone")
    if args.update and not args.checked_access:
        parser.error("--update belongs to --checked-access")
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        parser.error("requires native arm64 macOS")
    try:
        with tempfile.TemporaryDirectory(prefix="m7-wasmi-") as directory:
            verify(Path(directory).resolve(), args.full, args.guest_reset, args.guest_state, args.checked_access, args.update)
    except Missing as missing:
        print(f"SKIP  {missing}")
        raise SystemExit(SKIPPED)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Wasmi verification failed — {error}")
