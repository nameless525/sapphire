"""Replay Naga constant folding in a temporary crate using the engine lock,
and lint WGSL sources for banned compile-time f16 `const ... fma(...)` folding."""
from __future__ import annotations
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


HERE = Path(__file__).resolve().parent
ENGINE_LOCK = "31c6ddda491e385ac28884a7d4953843eff45bf4114fdb9899524ba9c4e2f7f6"
PROBE_LOCK = "e9a9de1740b9dde198eb2f03905c98a50bc40911b35da53fe72d354fdc3faca9"
MANIFEST = """[package]
name = "folding-control"
version = "0.0.0"
edition = "2024"

[dependencies]
naga = { version = "=30.0.2", features = ["wgsl-in"] }
"""

# Naga 30.0.2 / half 2.7.1 evaluates `const fma(...)` on f16 by widening to f32
# and calling host f32::mul_add (double-rounding 0x3e01 -> 0x3e02 and varying by host).
_CONST_STMT_RE = re.compile(
    r"\b(?:const|let|override)\s+([A-Za-z_]\w*)\s*(?::\s*([^=;]+))?=\s*([^;]+);",
    re.DOTALL,
)
_VAR_RE = re.compile(r"\bvar\b\s*(?:<[^>]*>)?\s*([A-Za-z_]\w*)")
_FN_RE = re.compile(r"\bfn\s+([A-Za-z_]\w*)\s*\(")
_PARAM_RE = re.compile(r"(?:^|,)\s*(?:@\w+\s*(?:\([^()]*\))?\s*)*([A-Za-z_]\w*)\s*:")
_ALIAS_RE = re.compile(r"\balias\s+([A-Za-z_]\w*)\s*=\s*([^;]+);")
_STRUCT_RE = re.compile(r"\bstruct\s+([A-Za-z_]\w*)\s*\{([^}]*)\}")
_F16_TYPE_RE = re.compile(r"\b(?:f16|vec[234]h|mat[234]x[234]h)\b")
_F16_LITERAL = re.compile(
    r"(?:\b\d+(?:\.\d*)?(?:[eE][+-]?\d+)?|\.\d+(?:[eE][+-]?\d+)?|\b0[xX][0-9a-fA-F.pP+-]+)h\b"
)
_NUMBER_RE = re.compile(
    r"\b0[xX][0-9a-fA-F.]+(?:[pP][+-]?\d+)?[hfui]?|(?:\b\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?[hfui]?"
)
_FMA_CALL = re.compile(r"\bfma\s*\(")
_IDENT_RE = re.compile(r"\b([A-Za-z_]\w*)\b")


def _strip_comments_preserve_newlines(source: str) -> str:
    """Strip WGSL `//` line comments and arbitrarily nested `/* /* ... */ */` block comments."""
    out: list[str] = []
    i = 0
    n = len(source)
    depth = 0
    while i < n:
        if depth > 0:
            if source.startswith("/*", i):
                depth += 1
                i += 2
            elif source.startswith("*/", i):
                depth -= 1
                i += 2
            else:
                if source[i] == "\n":
                    out.append("\n")
                i += 1
        elif source.startswith("//", i):
            nl = source.find("\n", i + 2)
            if nl == -1:
                break
            out.append("\n")
            i = nl + 1
        elif source.startswith("/*", i):
            depth = 1
            i += 2
        else:
            out.append(source[i])
            i += 1
    return "".join(out)


def _extract_balanced_call(text: str, open_paren_idx: int) -> tuple[str, int] | None:
    """Return (args_slice, end_idx_exclusive) for a parenthesized call starting at `(`."""
    depth = 0
    for idx in range(open_paren_idx, len(text)):
        ch = text[idx]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return text[open_paren_idx + 1:idx], idx + 1
    return None


def _names(expr: str) -> set[str]:
    """Return the identifiers in `expr` without number suffixes, members or swizzles."""
    return set(_IDENT_RE.findall(re.sub(r"\.\s*[A-Za-z_]\w*", " ", _NUMBER_RE.sub(" ", expr))))


def lint_wgsl_const_f16_fma(source: str) -> list[tuple[int, str]]:
    """Return (1-based line, snippet) for every f16 `fma()` that Naga could fold on the host.

    Deny by default. A call passes only when an argument names a runtime binding: a function
    parameter, a `var`, a user function, or a `let` whose initializer names one. A name that is
    also bound to a constant elsewhere in the file does not count. Aliases and struct fields that
    resolve to f16 make their users f16.
    """
    cleaned = _strip_comments_preserve_newlines(source)
    decls = [(m[1], m[2] or "", m[3]) for m in _CONST_STMT_RE.finditer(cleaned)]
    types = [(m[1], m[2]) for r in (_ALIAS_RE, _STRUCT_RE) for m in r.finditer(cleaned)]
    runtime = {m[1] for r in (_VAR_RE, _FN_RE) for m in r.finditer(cleaned)}
    for m in _FN_RE.finditer(cleaned):
        extracted = _extract_balanced_call(cleaned, m.end() - 1)
        if extracted is not None:
            runtime.update(_PARAM_RE.findall(extracted[0]))
    lets = {m[1] for m in re.finditer(r"\blet\s+([A-Za-z_]\w*)", cleaned)}
    f16: set[str] = set()

    def is_f16(text):
        return bool(_F16_TYPE_RE.search(text) or _F16_LITERAL.search(text) or _names(text) & f16)

    # Module declarations may appear in any order, so propagate to a fixed point.
    size = -1
    while size != len(f16) + len(runtime):
        size = len(f16) + len(runtime)
        f16.update(name for name, body in types if is_f16(body))
        f16.update(name for name, ty, rhs in decls if is_f16(ty) or is_f16(rhs))
        runtime.update(name for name, _, rhs in decls if name in lets and _names(rhs) & runtime)
    runtime -= {name for name, _, rhs in decls if not (name in lets and _names(rhs) & runtime)}

    findings: list[tuple[int, str]] = []
    for m in _FMA_CALL.finditer(cleaned):
        extracted = _extract_balanced_call(cleaned, m.end() - 1)
        if extracted is None:
            continue
        args, end_idx = extracted
        if is_f16(args) and not _names(args) & runtime:
            findings.append((cleaned.count("\n", 0, m.start()) + 1,
                             " ".join(cleaned[m.start():end_idx].split())))
    return findings


def check_lock(path, expected):
    actual = hashlib.sha256(path.read_text(encoding="utf-8").encode()).hexdigest()
    if actual != expected:
        raise SystemExit(f"Unexpected {path} SHA-256 {actual}, expected {expected}")


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--lint":
        target = Path(sys.argv[2])
        hits = lint_wgsl_const_f16_fma(target.read_text(encoding="utf-8"))
        if hits:
            for lineno, snippet in hits:
                print(f"{target}:{lineno}: banned WGSL const f16 fma() fold: {snippet}")
            raise SystemExit(1)
        print(f"{target}: 0 const f16 fma() folds")
        return
    if len(sys.argv) != 2:
        raise SystemExit("usage: verify.py /path/to/engine/Cargo.lock | verify.py --lint file.wgsl")
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        env = dict(os.environ, RUSTUP_AUTO_INSTALL="0", CARGO_NET_OFFLINE="true",
                   CARGO_TARGET_DIR=str(root / "target"), CARGO_BUILD_JOBS="2",
                   CARGO_ENCODED_RUSTFLAGS="-Cllvm-args=-fp-contract=off")
        version = subprocess.check_output(["rustc", "+1.99.0", "-vV"], env=env, cwd=root, text=True)
        if "commit-hash: b940084d7eb6a299eb4bfeb8e34901bc051e7ac4" not in version.splitlines():
            raise SystemExit(f"Unexpected compiler\n{version}")
        print(version, flush=True)
        lock = root / "Cargo.lock"
        shutil.copyfile(sys.argv[1], lock)
        check_lock(lock, ENGINE_LOCK)
        (root / "Cargo.toml").write_text(MANIFEST)
        (root / "src").mkdir()
        shutil.copyfile(HERE / "control.rs", root / "src/main.rs")
        shutil.copyfile(HERE / "control.wgsl", root / "src/control.wgsl")
        # Prune unrelated packages in the copy and check the entire reduced lock before building.
        cargo = ["cargo", "+1.99.0", "--offline"]
        subprocess.run(cargo + ["tree"], cwd=root, env=env, stdout=subprocess.DEVNULL, check=True)
        check_lock(lock, PROBE_LOCK)
        subprocess.run(cargo + ["run", "--locked", "-j2", "--quiet"], cwd=root, env=env, check=True)


if __name__ == "__main__":
    main()
