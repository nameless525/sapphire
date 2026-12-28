"""Run the D35 native M6 compatibility checks against a temporary Git export."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile
from time import perf_counter

M6 = "185b06b484655979c4fe93ca5cab5c281037c3d1"
# Ordered probe stdout only. Build paths, elapsed times and diagnostics stay outside it.
EXPECTED = "c2cf0ea9b396ea21d60a988dbebb304902a458ced3c08d51b230aab77f1d8b84"
EXPORT = (".cargo", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml",
          "apps", "content", "crates", "game", "tools", "xtask")
TOOLCHAIN = ["rustup", "run", "1.99.0"]
BINARY = "m7_legacy_hooks"


def export(git, root):
    """Read committed files only. Never install the probe in the supplied tree."""
    with tempfile.TemporaryFile(dir=root.parent) as archive:
        subprocess.run(git + ["archive", "--format=tar", M6, "--", *EXPORT],
                       stdout=archive, check=True)
        archive.seek(0)
        with tarfile.open(fileobj=archive, mode="r:") as files:
            for member in files:
                if member.isdir():
                    continue
                dest = root / member.name
                if not member.isfile() or not dest.resolve().is_relative_to(root):
                    raise SystemExit(f"Unexpected archive entry {member.name!r}")
                dest.parent.mkdir(parents=True, exist_ok=True)
                with files.extractfile(member) as src, dest.open("xb") as out:
                    shutil.copyfileobj(src, out)
    bindir = root / "crates/sapphire_script/src/bin"
    bindir.mkdir(exist_ok=True)
    with (bindir / (BINARY + ".rs")).open("xb") as out:
        out.write(Path(__file__).with_name("probe.rs").read_bytes())


def logical_mib(path):
    return sum(p.stat().st_size for p in path.rglob("*") if p.is_file()) / 2**20


def run(git, work, engine_opt):
    root, target = work / "source", work / "target"
    env = dict(os.environ, RUSTUP_AUTO_INSTALL="0", CARGO_NET_OFFLINE="true",
               CARGO_PROFILE_DEV_DEBUG="0", CARGO_INCREMENTAL="0",
               LUAU_CXXFLAGS="-ffp-contract=off", TMPDIR=str(work))
    env.pop("CARGO_BUILD_TARGET", None)
    version = subprocess.check_output(TOOLCHAIN + ["rustc", "--version"], text=True,
                                      cwd=work, env=env).strip()
    print(f"M6 {M6}  {platform.system()} {platform.machine()}  {version}", flush=True)
    start = perf_counter()
    export(git, root)
    print(f"export {perf_counter()-start:.3f}s  source {logical_mib(root):.1f} MiB", flush=True)
    cargo = TOOLCHAIN + ["cargo", "build", "--quiet", "--frozen", "--offline",
                         "--target-dir", target, "--jobs", "2",
                         "--package", "sapphire_script", "--bin", BINARY]
    if not engine_opt:
        cargo.extend(["--config", "profile.dev.opt-level=0",
                      "--config", 'profile.dev.package."*".opt-level=0'])
    print(f"building dev opt={'workspace' if engine_opt else '0'} jobs=2", flush=True)
    start = perf_counter()
    subprocess.run(cargo, cwd=root, env=env, check=True)
    print(f"build {perf_counter()-start:.3f}s  target {logical_mib(target):.1f} MiB", flush=True)
    binary = target / "debug" / (BINARY + (".exe" if os.name == "nt" else ""))
    outputs = []
    for i in (1, 2):
        start = perf_counter()
        outputs.append(subprocess.check_output([binary], cwd=root, env=env, timeout=120))
        print(f"probe {i} {perf_counter()-start:.3f}s", flush=True)
    if outputs[0] != outputs[1]:
        raise SystemExit("The two native probe runs produced different outputs")
    digest = hashlib.sha256(outputs[0]).hexdigest()
    print(outputs[0].decode("ascii"), end="")
    if digest != EXPECTED:
        raise SystemExit(f"Unexpected probe output sha256 {digest}, expected {EXPECTED}")
    print(f"matched both runs and pinned probe output sha256 {digest}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, required=True, help="local M6 checkout at " + M6)
    parser.add_argument("--engine-opt", action="store_true",
                        help="retain workspace dev optimization levels (slower build)")
    args = parser.parse_args()
    engine = args.engine.resolve(strict=True)
    git = ["git", "--no-optional-locks", "--no-replace-objects", "--no-lazy-fetch",
           "-C", engine]
    head = subprocess.check_output(git + ["rev-parse", "--verify", "HEAD"], text=True).strip()
    if head != M6:
        raise SystemExit(f"Expected M6 HEAD {M6}, found {head}")
    tmp = Path(tempfile.gettempdir()).resolve()
    if tmp.is_relative_to(engine):
        raise SystemExit("Choose a temporary directory outside the engine checkout")
    with tempfile.TemporaryDirectory(prefix="m7-legacy-hooks-", dir=tmp) as directory:
        run(git, Path(directory), args.engine_opt)


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.SubprocessError, tarfile.TarError) as exc:
        raise SystemExit(str(exc)) from exc
