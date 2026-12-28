"""Rebuild the closed Knell setup proof in a private copy of trusted M6."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import check

ID = 'a1ff800a-047f-4375-ac6c-aec395df870d'
PIN = "46dc94b36462f4362f6d4a9c1ddc0209b5c6d69eb545cd9a8dc227c5db6318fa"
ENV = dict(os.environ, PIN=PIN, CARGO_PROFILE_DEV_DEBUG="0", CARGO_INCREMENTAL="0",
           MACOSX_DEPLOYMENT_TARGET="14.0", CARGO_NET_OFFLINE="true")


def build(work, cooker):
    engine = work / "engine"
    target = work / "cargo"
    package = "sapphire_script" if cooker else "sapphire_gameplay"
    subprocess.run(["cargo", "+1.99.0", "build", "--frozen", "--offline", "-j2", "-p", package,
                    "--target-dir", target], cwd=engine, env=ENV, check=True)
    flags = ["--cfg", "cooker"] if cooker else ["-L", f"native={work}", "-l", "static=legacy",
                                              "-l", "c++", "-C", f"link-arg={work / 'load.o'}"]
    libs = target / "debug"
    binary = work / ("oracle" if cooker else "reader")
    subprocess.run(["rustc", "+1.99.0", "--edition=2024", "-L", f"dependency={libs / 'deps'}",
                    *check.dependencies(libs, cooker), *flags, HERE / "probe.rs", "-o", binary],
                   cwd=engine, env=ENV, check=True)
    return binary


def run(binary):
    result = subprocess.check_output([binary], cwd=binary.parent, timeout=45).decode()
    print(result, flush=True)
    return result


def compare(work, source, expected):
    engine = work / "engine"
    gen = engine / "crates/sapphire_gameplay/build.rs"
    old = gen.read_text()
    oracle = build(work, True)
    check.require(run(oracle) == expected, "M6 setup changed")
    check.require(source in oracle.read_bytes(), "oracle source control")
    check.require(b" T _luau_compile\n" in subprocess.check_output(["nm", oracle]), "compiler control")
    payload = work / ID
    code = payload.read_bytes()
    check.require(hashlib.sha256(code).hexdigest() == PIN, "Knell cook changed")
    # Dropping the raw row alone fools with_its_script into selecting Document.
    embed = "        embed(relative, &mut code);"
    gen.write_text(old.replace(embed, '        if relative.ends_with(".luau") { continue; }\n' + embed))
    names = [line.split()[1] for line in expected.splitlines() if line.startswith("bound ")]
    tail = expected.splitlines()[-1]
    check.require(run(build(work, True)).splitlines() == [*("silent " + name for name in names), tail],
                  "naive removal no longer reproduces")
    gen.write_text(old)
    subprocess.run(["patch", "-p0", "-i", HERE / "fixture.patch"], cwd=engine, check=True)
    (engine / check.KNELL).unlink()  # private copy only
    compare_reader(work, source, expected)


def compare_reader(work, source, expected):
    gen = work / "engine/crates/sapphire_gameplay/build.rs"
    payload = work / ID
    code = payload.read_bytes()
    names = [line.split()[1] for line in expected.splitlines() if line.startswith("bound ")]
    tail = expected.splitlines()[-1]
    reader = build(work, False)
    check.require(run(reader) == expected, "reader setup changed")
    symbols = subprocess.check_output(["nm", reader])
    links = subprocess.check_output(["otool", "-L", reader]).decode().splitlines()[1:]
    allowed = {"/usr/lib/libSystem.B.dylib", "/usr/lib/libc++.1.dylib", "/usr/lib/libiconv.2.dylib"}
    check.require({row.split()[0] for row in links} <= allowed, "changed dynamic links")
    check.require(b" T _luau_load\n" in symbols and not any(
        key in symbols for key in (b"luau_compile", b"mlua", b"sapphire_script", b"Luau8Compiler", b"Luau6Parser")),
        "VM-only symbol control")
    check.require(source not in reader.read_bytes(), "embedded Knell source")
    outputs = (work / "cargo/debug/build").glob("sapphire_gameplay-*/out/scenario_documents.rs")
    generated, = [p.read_text() for p in outputs if "SCRIPT_INDEX" in p.read_text()]
    check.require(f'("{ID}", "{check.KNELL}")' in generated and
                  not any("include_str!" in line and ".luau" in line for line in generated.splitlines()),
                  "generated index")

    def refuse(reason):
        rejected = [f"reject {name} {reason}" for name in names]
        check.require(run(reader).splitlines() == [*rejected, tail], f"expected {reason}")

    payload.unlink()
    refuse("missing")
    payload.write_bytes(code[:-1] + bytes([code[-1] ^ 1]))
    refuse("digest")
    payload.write_bytes(code)
    # Keep the sidecar and enemy reference. Omit only the generated row.
    gen.write_text(gen.read_text().replace('path.ends_with(".luau")', 'path.ends_with(".absent")'))
    build(work, False)
    refuse("lookup")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--engine", required=True, type=Path)
    engine = parser.parse_args().engine.resolve()
    check.require((sys.platform, platform.machine()) == ("darwin", "arm64"), "requires arm64 macOS")
    check.require(check.digest(engine, check.ENGINE) == check.retained()["engine"], "M6 inputs changed")
    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder).resolve()
        root = work / "engine"
        root.mkdir()
        for name in (".cargo", "apps", "content", "crates", "game", "tools", "xtask"):
            shutil.copytree(engine / name, root / name)
        for name in ("Cargo.lock", "Cargo.toml", "rust-toolchain.toml"):
            shutil.copyfile(engine / name, root / name)
        check.native(work)
        src = check.luau_source()
        subprocess.run([os.environ.get("CXX", "c++"), "-std=c++17", "-O2", "-DNDEBUG", "-ffp-contract=off",
                        '-DLUA_API=extern "C"', f"-I{src}/VM/include", f"-I{src}/Common/include",
                        "-c", HERE / "load.cpp", "-o", work / "load.o"], check=True, cwd=work)
        compare(work, (engine / check.KNELL).read_bytes(), (HERE / "setup.txt").read_text())
    print("Knell setup matched M6. The naive removal silently skipped bindings. All three controls refused.")


if __name__ == "__main__":
    main()
