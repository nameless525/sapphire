#!/usr/bin/env python3
"""Compile and run standalone Luau files offline, one fresh process per file or in --batch mode.

Usage: python3 -B designs/tools/luau_check.py [--compile-only | --pilot | --v5-sim | --v5-stage] [--batch] PATH...

Requires POSIX, Python 3.9+, a C++17 compiler (c++ or CXX) and Sapphire's cached
luau0-src crate in $CARGO_HOME (default ~/.cargo). No network or engine
bindings. This checks compilation and optional execution, not static types.
Use trusted fixtures only. Each gets 30 seconds and no filesystem API.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import time


CRATE = "luau0-src-0.22.0+luau740"
PARTS = ("Ast", "Bytecode", "Common", "Compiler", "VM")
# SHA-256 over sorted (relative path, NUL, binary SHA-256) entries in these
# five trees of the crate pinned by Sapphire's Cargo.lock (4ea012e8…52c9bd31).
SOURCE_HASH = "2505ceb888481fc470a0a7b49ef4f73e483f89d9e028b433f9848eb07b9fe196"
RUNNER = Path(__file__).resolve().with_name("luau_runner.cpp")

_LOCAL_INCLUDE_RE = re.compile(rb'^\s*#\s*include\s*"([^"]+)"', re.MULTILINE)
_STAT_CACHE_MEM: dict[tuple[str, str], str] = {}
_STAT_SETTLE_NS = 2_000_000_000  # 2s settle guard prevents coarse-mtime test races


def _private_cache_dir() -> Path | None:
    if os.name != "posix":
        return None
    cache = Path(tempfile.gettempdir()) / f"sapphire-luau-{os.getuid()}"
    try:
        cache.mkdir(mode=0o700, exist_ok=True)
        info = cache.lstat()
        if stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid() and not (info.st_mode & 0o077):
            return cache
    except OSError:
        return None
    return None


def _tree_stat_fingerprint(root: Path) -> tuple[str | None, list[Path], int]:
    """Walk all 5 trees checking for symlinks/special files; return (stat_digest, entries, max_mtime_ns)."""
    trees = [root / part for part in PARTS]
    for tree in trees:
        try:
            st = tree.lstat()
        except OSError:
            return None, [], 0
        if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
            return None, [], 0

    entries: list[Path] = []
    fp = hashlib.sha256()
    max_mtime_ns = 0
    for tree in trees:
        # Use os.walk(followlinks=False) so symlinked subdirectories are inspected safely.
        for dirpath, dirnames, filenames in os.walk(tree, followlinks=False):
            dirnames.sort()
            filenames.sort()
            base = Path(dirpath)
            for name in (*dirnames, *filenames):
                p = base / name
                try:
                    st = p.lstat()
                except OSError:
                    return None, [], 0
                if stat.S_ISLNK(st.st_mode) or not (stat.S_ISDIR(st.st_mode) or stat.S_ISREG(st.st_mode)):
                    return None, [], 0
                entries.append(p)
                rel = p.relative_to(root).as_posix()
                is_dir = 1 if stat.S_ISDIR(st.st_mode) else 0
                if st.st_mtime_ns > max_mtime_ns:
                    max_mtime_ns = st.st_mtime_ns
                fp.update(f"{rel}\0{is_dir}:{st.st_size}:{st.st_mtime_ns}:{st.st_ctime_ns}:{st.st_ino}\n".encode())
    entries.sort()
    return fp.hexdigest(), entries, max_mtime_ns


def _load_disk_stat_cache(cache_dir: Path | None) -> dict[str, str]:
    if cache_dir is None:
        return {}
    path = cache_dir / "source_stat_v1.json"
    try:
        st = path.lstat()
        if not stat.S_ISREG(st.st_mode) or st.st_uid != os.getuid() or (st.st_mode & 0o077):
            return {}
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def _save_disk_stat_cache(cache_dir: Path | None, mapping: dict[str, str]) -> None:
    if cache_dir is None:
        return
    path = cache_dir / "source_stat_v1.json"
    tmp = cache_dir / f".source_stat_{os.getpid()}.tmp"
    try:
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        try:
            os.write(fd, json.dumps(mapping, sort_keys=True).encode("utf-8"))
        finally:
            os.close(fd)
        tmp.replace(path)
    except OSError:
        try:
            tmp.unlink()
        except OSError:
            pass


def luau_source() -> Path:
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).expanduser()
    registry = home.resolve() / "registry/src"
    now_ns = time.time_ns()
    cache_dir = _private_cache_dir()
    disk_cache: dict[str, str] | None = None

    for root in sorted(registry.glob(f"*/{CRATE}/luau")):
        stat_fp, entries, max_mtime_ns = _tree_stat_fingerprint(root)
        if stat_fp is None:
            continue
        cache_key = (str(root), SOURCE_HASH)
        settled = (max_mtime_ns > 0 and (now_ns - max_mtime_ns) >= _STAT_SETTLE_NS)
        if settled:
            if _STAT_CACHE_MEM.get(cache_key) == stat_fp:
                return root
            if disk_cache is None:
                disk_cache = _load_disk_stat_cache(cache_dir)
            if disk_cache.get(f"{root}\0{SOURCE_HASH}") == stat_fp:
                _STAT_CACHE_MEM[cache_key] = stat_fp
                return root

        digest = hashlib.sha256()
        for path in entries:
            if path.is_dir():
                continue
            digest.update(path.relative_to(root).as_posix().encode() + b"\0")
            digest.update(hashlib.sha256(path.read_bytes()).digest())
        if digest.hexdigest() == SOURCE_HASH:
            if settled:
                _STAT_CACHE_MEM[cache_key] = stat_fp
                if disk_cache is None:
                    disk_cache = _load_disk_stat_cache(cache_dir)
                disk_cache[f"{root}\0{SOURCE_HASH}"] = stat_fp
                _save_disk_stat_cache(cache_dir, disk_cache)
            return root
    raise RuntimeError(f"missing or modified {CRATE} in {registry}. Set CARGO_HOME to a cached copy.")


def _collect_local_includes(entry_source: Path) -> list[Path]:
    """Recursively discover local #include \"...\" headers (e.g. luau_vm/slab_alloc.hpp)."""
    visited: set[Path] = set()
    headers: list[Path] = []
    stack = [entry_source.resolve()]
    while stack:
        cur = stack.pop()
        if cur in visited or not cur.is_file():
            continue
        visited.add(cur)
        try:
            raw = cur.read_bytes()
        except OSError:
            continue
        for match in _LOCAL_INCLUDE_RE.finditer(raw):
            rel = match.group(1).decode("utf-8", errors="ignore")
            cand = (cur.parent / rel).resolve()
            if cand.is_file() and cand not in visited:
                headers.append(cand)
                stack.append(cand)
    headers.sort()
    return headers


def verify_executable(binary: Path):
    info = binary.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid()
            or info.st_mode & 0o022 or not info.st_mode & stat.S_IXUSR):
        raise RuntimeError(f"expected an owner-controlled executable at {binary}")


def verify_runner(binary: Path):
    """Reject unsafe cache entries and a stale executable that silently succeeds."""
    verify_executable(binary)
    for mode, expected in (("compile", 0), ("run", 1)):
        probe = subprocess.run([binary, mode, "control.luau"], input=b'error("negative control")',
                               capture_output=True, timeout=30)
        if probe.returncode != expected or (expected and b"negative control" not in probe.stderr):
            raise RuntimeError(f"{binary} failed the Luau {mode} control")


def build(*, quiet=None) -> Path:
    return build_helper(RUNNER, PARTS, verify_runner, quiet=quiet)


def build_helper(runner, parts, verify, *, quiet=None) -> Path:
    """Build a checked offline helper against selected trees of the pinned crate."""
    if os.name != "posix":
        raise RuntimeError("the temporary executable cache requires POSIX permissions")
    runner = Path(runner)
    root = luau_source()
    compiler = os.environ.get("CXX", "c++")
    # Include the FP policy in the cache key. Clang on arm64 can otherwise
    # contract both ordinary math.lerp and its FASTCALL implementation.
    args = [compiler, "-std=c++17", "-O1", "-DNDEBUG", "-ffp-contract=off"]
    args.extend(f"-I{root / part / 'include'}" for part in parts)
    version = subprocess.check_output([compiler, "--version"])
    if isinstance(version, str):
        version = version.encode("utf-8")
    key = hashlib.sha256(version)
    key.update(repr(args).encode())
    key.update(SOURCE_HASH.encode())
    key.update(runner.read_bytes())
    # C-01 fix: hash all local #include "..." headers (including luau_vm/slab_alloc.hpp)!
    for hdr in _collect_local_includes(runner):
        key.update(b"\0HDR:")
        key.update(hdr.name.encode())
        key.update(b"\0")
        key.update(hdr.read_bytes())

    cache = Path(tempfile.gettempdir()) / f"sapphire-luau-{os.getuid()}"
    cache.mkdir(mode=0o700, exist_ok=True)
    info = cache.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise RuntimeError(f"expected private build directory at {cache}")
    binary = cache / key.hexdigest()
    if binary.exists() or binary.is_symlink():
        verify(binary)
    else:
        sources = sorted(p for part in parts for p in (root / part / "src").glob("*.cpp"))
        if quiet is None:
            verbose = os.environ.get("SAPPHIRE_LUAU_VERBOSE") == "1"
            quiet = not verbose and not sys.stderr.isatty()
        if not quiet:
            print(f"Building {CRATE} {runner.stem} in {cache}", file=sys.stderr)
        with tempfile.TemporaryDirectory(dir=cache) as work:
            out = Path(work) / "runner"
            subprocess.run([*args, runner, *sources, "-o", out], check=True)
            out.chmod(0o700)
            verify(out)
            out.replace(binary)
    return binary


def run_batch(mode: str, items: list[tuple[str, bytes]], *, binary: Path | None = None,
              stats: bool = False, timeout: float = 60.0) -> list[tuple[int, bytes, bytes]]:
    """Run N Luau scripts in ONE luau_runner --batch <mode> process.

    items: sequence of (script_name, source_bytes).
    Returns list of (returncode, stdout_bytes, stderr_bytes) in identical order.
    """
    if not items:
        return []
    if binary is None:
        binary = build(quiet=True)
    payload = bytearray()
    for name, src in items:
        name_b = name.encode("utf-8")
        if b"\0" in name_b:
            raise ValueError(f"embedded NUL in script name: {name!r}")
        payload.extend(f"{len(name_b)} {len(src)}\n".encode("ascii"))
        payload.extend(name_b)
        payload.extend(src)

    cmd = [str(binary), "--batch", mode]
    if stats:
        cmd.append("--stats")
    proc = subprocess.run(cmd, input=bytes(payload), capture_output=True, timeout=timeout)
    if proc.returncode != 0:
        raise RuntimeError(f"luau_runner --batch {mode} failed (rc={proc.returncode}): {proc.stderr.decode('utf-8', 'replace')}")

    raw = proc.stdout
    pos = 0
    results: list[tuple[int, bytes, bytes]] = []
    for _ in items:
        nl = raw.find(b"\n", pos)
        if nl == -1:
            raise RuntimeError("truncated batch response header from luau_runner")
        parts = raw[pos:nl].decode("ascii").split()
        if len(parts) != 3:
            raise RuntimeError(f"malformed batch response header: {raw[pos:nl]!r}")
        rc, out_len, err_len = int(parts[0]), int(parts[1]), int(parts[2])
        pos = nl + 1
        out_b = raw[pos:pos + out_len]
        pos += out_len
        err_b = raw[pos:pos + err_len]
        pos += err_len
        results.append((rc, out_b, err_b))
    return results


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--compile-only", action="store_true", help="compile and load without execution")
    modes.add_argument("--pilot", action="store_true", help="run without os and stock math random, randomseed or noise")
    modes.add_argument("--v5-sim", action="store_true", help="run in v5 minimal deterministic Sim VM mode")
    modes.add_argument("--v5-stage", action="store_true", help="run in v5 minimal deterministic Stage VM mode")
    parser.add_argument("--batch", action="store_true",
                        help="execute all scripts in a single luau_runner --batch process")
    verbosity = parser.add_mutually_exclusive_group()
    verbosity.add_argument("--quiet-build", action="store_true", help="suppress build progress banner on stderr")
    verbosity.add_argument("--verbose", action="store_true", help="emit build progress banner on stderr")
    parser.add_argument("paths", nargs="+", type=Path, metavar="PATH")
    args = parser.parse_args(argv)
    if args.verbose:
        quiet = False
    elif args.quiet_build or args.pilot:
        quiet = True
    else:
        quiet = None
    try:
        binary = build(quiet=quiet)
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        parser.error(str(error))

    if args.compile_only:
        mode = "compile"
    elif args.pilot:
        mode = "pilot"
    elif args.v5_sim:
        mode = "v5-sim"
    elif args.v5_stage:
        mode = "v5-stage"
    else:
        mode = "run"

    failed = 0
    if args.batch:
        valid_paths: list[Path] = []
        valid_items: list[tuple[str, bytes]] = []
        for path in args.paths:
            try:
                if not path.is_file():
                    raise ValueError("expected a regular Luau source file")
                source = path.read_bytes()
                if b"\0" in source:
                    raise ValueError("embedded NUL in source")
                valid_paths.append(path)
                valid_items.append((str(path), source))
            except (OSError, ValueError) as error:
                print(f"{path}: {error}", file=sys.stderr)
                failed += 1
        if valid_items:
            try:
                batch_results = run_batch(mode, valid_items, binary=binary, timeout=max(30.0, 5.0 * len(valid_items)))
            except (OSError, RuntimeError, subprocess.TimeoutExpired) as error:
                print(f"batch {mode}: {error}", file=sys.stderr)
                return 1
            for path, (rc, out_b, err_b) in zip(valid_paths, batch_results):
                if out_b:
                    sys.stdout.buffer.write(out_b)
                    sys.stdout.buffer.flush()
                if err_b:
                    sys.stderr.buffer.write(err_b)
                    sys.stderr.buffer.flush()
                if rc == 0:
                    print(f"OK {mode} {path}", flush=True)
                else:
                    failed += 1
        return int(failed > 0)

    for path in args.paths:
        try:
            if not path.is_file():
                raise ValueError("expected a regular Luau source file")
            source = path.read_bytes()
            if b"\0" in source:
                raise ValueError("embedded NUL in source")
            result = subprocess.run([binary, mode, path], input=source, timeout=30)
            if result.returncode == 0:
                print(f"OK {mode} {path}", flush=True)
                continue
            if result.returncode < 0:
                print(f"{path}: terminated by signal {-result.returncode}", file=sys.stderr)
        except subprocess.TimeoutExpired:
            print(f"{path}: timed out after 30 seconds", file=sys.stderr)
        except (OSError, ValueError) as error:
            print(f"{path}: {error}", file=sys.stderr)
        failed += 1
    return int(failed > 0)


if __name__ == "__main__":
    sys.exit(main())
