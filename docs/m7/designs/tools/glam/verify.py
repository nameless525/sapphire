"""Offline macOS/arm64 comparison of pinned M6 transform arithmetic."""
from collections import Counter, defaultdict
from hashlib import sha256
from pathlib import Path
import os
import platform
import re
import shutil
import subprocess
import struct
import sys
import tempfile

HERE = Path(__file__).resolve().parent
PIN = "a73ae4fcc6ec799488fe037bdacd6dceb476742e"
TARGET = "aarch64-apple-darwin"
GLAM = "glam-0.33.12"
FLAGS = "-Cllvm-args=-fp-contract=off"
INDEX = "index.crates.io-1949cf8c6b5b557f"
LOCK = "31c6ddda491e385ac28884a7d4953843eff45bf4114fdb9899524ba9c4e2f7f6"
SPLIT_LOCK = "fe6c79b0e5824b04fd191b086320b6118db0b09ef5d4ca9666f33db02a397c5f"
PROBE = "3a34303fcdbae888a5cd94080fb7925015e6923c2478d7cfc797ff0f13c6ecc2"
PATCH = "696c1c17c93b3a8b015c0f39868652497490591f64c1efed7b7312a90c75c108"
CAPTURE = "713f19367d1da45ed9e33ed7b948661b1c4cb61f7f30b8350702f9c00e0ebc40"
# Engine tests that pin the stock ASIMD results. Adopting the patch must change them.
FAILS = (b"glams_normalize_does_what_the_docs_say", b"quat_rotate_is_glams_on_x86_64",
         b"mat4_inverse_has_x86_64s_bits_on_every_architecture")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check(path, digest):
    require(sha256(path.read_bytes()).hexdigest() == digest, f"wrong digest for {path}")


def scan(run, binary, extended=False):
    # Reject a partial dump. Track ThinLTO's out-of-line Transform::lerp and
    # fat LTO's inlined copy under the same operation.
    loads = run("otool", "-l", binary).decode()
    (addr, size), = re.findall(r"sectname __text\s+segname __TEXT\s+addr (0x\w+)\s+size (0x\w+)", loads)
    start, size = int(addr, 16), int(size, 16)
    imports = run("nm", "-ju", binary).decode().splitlines()
    count, = re.findall(r"\bnundefsym (\d+)", loads)
    require(len(set(imports)) == len(imports) == int(count) and "_malloc" in imports, "incomplete imports")
    require(not any("fma" in name.lower() for name in imports), "unexpected FMA import")
    lines = run("xcrun", "llvm-objdump", "--macho", "--disassemble",
                "--mcpu=apple-m1", "--no-show-raw-insn", binary).decode().splitlines()
    require(lines[1] == "(__TEXT,__text) section", "unexpected disassembly")
    addr, name = start, "other"
    ops = defaultdict(Counter)
    for line in lines[2:]:
        if line.endswith(":") and "\t" not in line:
            label = re.search(
                r"8fp_probe\d+(blend|linear|product|rotate|cross|mat4_mul|mat3a_mul|affine3a_xform|vec4_fma_dot|vec3a_fma_dot):$",
                line,
            )
            name = label[1] if label else "other"
            if line.endswith("9Transform4lerp:"):
                name = "blend"
            continue
        match = re.match(r"([0-9a-f]+):\s+([a-z][a-z0-9]*)(?:\.[a-z0-9]+)?(?:\s|$)", line)
        require(match and int(match[1], 16) == addr and not re.fullmatch("[0-9a-f]{8}", match[2])
                and match[2] not in {"unknown", "invalid", "unallocated", "undefined"},
                f"undecoded or missing instruction at {addr:#x}")
        ops[name][match[2]] += 1
        addr += 4
    require(addr == start + size and size > 0, "incomplete __text")
    require(ops["linear"]["fmul"] == 2 and ops["linear"]["fadd"] == 1, "unexpected Vec4 lerp")
    base_names = ("linear", "product", "cross", "rotate", "blend")
    ext_names = ("mat4_mul", "mat3a_mul", "affine3a_xform", "vec4_fma_dot", "vec3a_fma_dot")
    all_names = base_names + ext_names
    require(all(ops[n]["fmul"] for n in all_names), "missing probe body")
    for name, counts in ops.items():
        for op in counts:
            if re.match(r"b?f(?:n?m(?:add|sub|ad|sb|la|ls|mla|op)|cmla)", op):
                require(op == "fmla" and name in all_names, f"unexpected fused op {op}")
    # Preserve pinned 5-symbol arm64.txt format by default; all 10 symbols are verified above.
    report = all_names if extended else base_names
    return " ".join(f"{n}={ops[n]['fmla']}" for n in report)


def compare(base, split):
    # Each case emits 34 little-endian f32 words. Compare complete results as bits.
    def records(data):
        require(len(data) == 4096 * 34 * 4, "truncated output")
        return list(struct.iter_unpack("<34I", data))

    def bits(row):
        return " ".join(f"{v:08x}" for v in row)

    a, b = records(base), records(split)
    ranges = {"inputs": (0, 12), "linear": (12, 16), "product": (16, 20),
              "rotate": (20, 23), "cross": (23, 26), "blend": (26, 30), "det": (30, 34)}
    changes = {name: sum(x[i:j] != y[i:j] for x, y in zip(a, b)) for name, (i, j) in ranges.items()}
    yield "changed /4096 " + " ".join(f"{n}={v}" for n, v in changes.items())
    for index, name in ((0, "rotate"), (2, "blend")):
        i, j = ranges[name]
        yield f"case {index} a,b,t,v  {bits(a[index][:12])}"
        yield f"  base  {name}  {bits(a[index][i:j])}"
        yield f"  split {name}  {bits(b[index][i:j])}"
    for label, rows in (("base", a), ("split", b)):
        yield f"{label} blend != det /4096 {sum(r[26:30] != r[30:] for r in rows)}"


def stage_cache(cache, lock):
    registry = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry"
    index = Path("index") / INDEX
    (cache / index).mkdir(parents=True)
    shutil.copyfile(registry / index / "config.json", cache / index / "config.json")
    archives = Path("cache") / INDEX
    (cache / archives).mkdir(parents=True)
    for name, version, digest in re.findall(
            r'name = "([^"]+)"\nversion = "([^"]+)"\nsource = .*\nchecksum = "(\w+)"',
            lock.read_text()):
        bucket = str(len(name))
        if len(name) == 3:
            bucket = "3/" + name[0]
        elif len(name) > 3:
            bucket = name[:2] + "/" + name[2:4]
        entry = index / ".cache" / bucket / name
        (cache / entry).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(registry / entry, cache / entry)
        entry = archives / f"{name}-{version}.crate"
        if (registry / entry).is_file():
            shutil.copyfile(registry / entry, cache / entry)
            check(cache / entry, digest)


def verify(repo, root):
    # Read only Git objects at PIN. Keep Cargo, any path patch and its lock in scratch.
    source = root / "source"
    source.mkdir()
    subprocess.run(["git", "--no-replace-objects", "-C", repo, "archive", "--format=tar",
                    "-o", root / "m6.tar", PIN, ".cargo", "Cargo.toml", "Cargo.lock",
                    "crates", "game", "tools", "apps", "xtask", "platform"], check=True,
                   env=dict(os.environ, GIT_NO_LAZY_FETCH="1"))
    subprocess.run(["tar", "-xf", root / "m6.tar", "-C", source], check=True)
    lock = source / "Cargo.lock"
    check(lock, LOCK)
    check(HERE / "probe.rs", PROBE)
    check(HERE / "unfused.patch", PATCH)
    cache = root / "cargo" / "registry"
    stage_cache(cache, lock)
    cargo = Path(subprocess.check_output(
        ["rustup", "which", "--toolchain", "1.99.0", "cargo"], cwd=root, text=True,
        env=dict(os.environ, RUSTUP_AUTO_INSTALL="0")).strip())
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), TMPDIR=str(root), CARGO_HOME=str(root / "cargo"),
               DYLD_FALLBACK_LIBRARY_PATH=str(cargo.parent.parent / "lib"),
               RUSTC=str(cargo.with_name("rustc")), RUSTFLAGS=FLAGS, CARGO_NET_OFFLINE="true")

    def run(*args, **kw):
        return subprocess.check_output(args, env=env, cwd=source, **kw)

    require(run(env["RUSTC"], "--version") == b"rustc 1.99.0 (b940084d7 2026-09-28)\n", "wrong rustc")
    tree = [cargo, "tree", "--target", TARGET, "-e", "normal", "-f", "{p} {f}", "--prefix", "none"]
    app = run(*tree, "--frozen", "-p", "game_app").decode().splitlines()
    versions = {line.split(" (")[0] for line in app if line.startswith("glam v")}
    yield f"{TARGET} Rust 1.99.0 {FLAGS}"
    yield from sorted(versions)
    math = source / "crates/sapphire_math"
    manifest = math / "Cargo.toml"
    manifest.write_text(manifest.read_text().replace("glam.workspace = true",
        'glam = {workspace = true, features = ["approx", "nostd-libm", "serde"]}'))
    (math / "src/bin").mkdir()
    shutil.copyfile(HERE / "probe.rs", math / "src/bin/fp_probe.rs")
    features = run(*tree, "--frozen", "-p", "sapphire_math").decode().splitlines()
    resolved, = [line for line in features if line.startswith("glam v")]
    require(resolved in versions and "scalar-math" not in resolved, "different glam graph")

    traces = {}
    for variant in ["base", "split"]:
        if variant == "split":
            vendor = root / GLAM
            shutil.copytree(cache / "src" / INDEX / GLAM, vendor)
            run("patch", "-s", "-F", "0", "-p1", "-d", vendor, "-i", HERE / "unfused.patch")
            with (source / "Cargo.toml").open("a") as out:
                out.write(f'\n[patch.crates-io]\nglam = {{ path = "../{GLAM}" }}\n')
            fixed = run(*tree, "--offline", "--quiet", "-p", "sapphire_math").decode()
            require(f"glam v0.33.12 ({vendor}) {resolved.split()[-1]}" in fixed, "missing path patch")
            check(lock, SPLIT_LOCK)
        for lto in ["fat", "thin"]:
            env["CARGO_PROFILE_SHIPPING_LTO"] = lto
            log = run(cargo, "build", "--frozen", "-p", "sapphire_math", "--bin", "fp_probe",
                      "--profile", "shipping", "--target", TARGET, "-j", "3", "-vv",
                      stderr=subprocess.STDOUT).decode()
            for name in ["glam", "sapphire_math", "fp_probe"]:
                line, = [line for line in log.splitlines() if f"--crate-name {name} " in line]
                require(line.count(FLAGS) == 1 and "codegen-units=1" in line and "panic=abort" in line,
                        f"unexpected {name} flags")
            require(f"lto={lto}" in line, "unexpected probe LTO")
            binary = source / "target" / TARGET / "shipping/fp_probe"
            yield f"{variant} {lto} fmla  {scan(run, binary)}"
            if variant == "split":
                counts = scan(run, binary, extended=True).split()
                require(all(count.endswith("=0") for count in counts), "fused operation in the split build")
            done = subprocess.run([binary], env=env, cwd=source, check=True,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            data, dots = done.stdout, done.stderr.decode().strip()
            require(data == run(binary, stderr=subprocess.DEVNULL), "repeat mismatch")
            require(variant == "base" or dots == "dot4=0 dot3=0", "split dots differ from SSE2")
            yield f"{variant} {lto} SSE2 dot mismatches /4096 {dots}"
            require(data == traces.setdefault(variant, data), "LTO mismatch")
        yield f"{variant} sha256 {sha256(data).hexdigest()}"
        # Exercise the unchanged M6 test, including its architecture-specific assertion.
        try:
            tests = run(cargo, "test", "--frozen", "--profile", "shipping", "--target", TARGET,
                        "-p", "sapphire_math", "--lib", "-j", "3", stderr=subprocess.STDOUT)
        except subprocess.CalledProcessError as e:
            if variant != "split" or e.returncode != 101:
                raise
            tests = e.output
        passed, failed = (83, 0) if variant == "base" else (80, 3)
        require(f"{passed} passed; {failed} failed; 0 ignored;".encode() in tests, "unexpected test verdict")
        if failed:
            require(all(b"::" + name + b" ... FAILED" in tests for name in FAILS)
                    and b"det.rs:760:13" in tests and b"assertion `left != right` failed" in tests,
                    "missing inherited assertions")
        yield f"{variant} thin M6 math tests passed={passed} failed={failed}"
    yield from compare(traces["base"], traces["split"])


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.platform != "darwin" or platform.machine() != "arm64":
        raise SystemExit("Run python3 -ISB verify.py /path/to/engine on macOS arm64")
    check(HERE / "arm64.txt", CAPTURE)
    with tempfile.TemporaryDirectory(prefix="m7-glam-") as scratch:
        capture = "\n".join(verify(Path(sys.argv[1]).resolve(), Path(scratch).resolve())) + "\n"
        print(capture, end="")
        require(capture.encode() == (HERE / "arm64.txt").read_bytes(), "unexpected result, inspect the delta")
