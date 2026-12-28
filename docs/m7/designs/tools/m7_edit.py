"""Static checks for trusted local edits of M7 authoring examples."""
from collections import deque
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from typing import NamedTuple


_REAL_SUBPROCESS_RUN = subprocess.run
_PROBED_ANALYZERS = {}


def _mask_luau_strings(source):
    """Replace Luau string literal contents with spaces, preserving offsets and comments."""
    out = []
    i, n = 0, len(source)
    interp_braces = []
    while i < n:
        ch = source[i]
        # Mask ordinary comment bodies so prose mentioning --!, --@ or type function
        # is not falsely rejected, while preserving opening `--` (for `type --`)
        # and leading line-directive prefixes (`--!`, `--@`) with exact offsets.
        if ch == "-" and i + 1 < n and source[i + 1] == "-":
            if i + 2 < n and source[i + 2] == "[":
                j = i + 3
                while j < n and source[j] == "=":
                    j += 1
                if j < n and source[j] == "[":
                    closer = "]" + "=" * (j - i - 3) + "]"
                    end = source.find(closer, j + 1)
                    end = n if end < 0 else end + len(closer)
                    body = source[i + 2:end]
                    out.append("--" + "".join("\n" if c == "\n" else " " for c in body))
                    i = end
                    continue
            end = source.find("\n", i)
            end = n if end < 0 else end
            keep = 3 if (i + 2 < end and source[i + 2] in ("!", "@")) else 2
            out.append(source[i:i + keep] + " " * (end - i - keep))
            i = end
            continue
        # Long bracket string literal [=[...]=]
        if ch == "[":
            j = i + 1
            while j < n and source[j] == "=":
                j += 1
            if j < n and source[j] == "[":
                closer = "]" + "=" * (j - i - 1) + "]"
                end = source.find(closer, j + 1)
                end = n if end < 0 else end + len(closer)
                seg = source[i:end]
                out.append("".join("\n" if c == "\n" else " " for c in seg))
                i = end
                continue
        # Quoted string literal "..." or '...'
        if ch in ('"', "'"):
            quote = ch
            j = i + 1
            while j < n:
                c = source[j]
                if c == "\\" and j + 1 < n:
                    j += 2
                    continue
                if c == quote or c == "\n":
                    j += 1
                    break
                j += 1
            seg = source[i:j]
            out.append("".join("\n" if c == "\n" else " " for c in seg))
            i = j
            continue
        # Interpolated string literal `...{expr}...`
        if ch == "`" or (ch == "}" and interp_braces and interp_braces[-1] == 0):
            if ch == "}":
                interp_braces.pop()
                out.append("}")
                j = i + 1
            else:
                out.append(" ")
                j = i + 1
            while j < n:
                c = source[j]
                if c == "\\" and j + 1 < n:
                    out.append(" \n" if source[j + 1] == "\n" else "  ")
                    j += 2
                    continue
                if c == "{":
                    interp_braces.append(0)
                    out.append("{")
                    j += 1
                    break
                if c == "`":
                    out.append(" ")
                    j += 1
                    break
                out.append("\n" if c == "\n" else " ")
                j += 1
            i = j
            continue
        if ch == "{" and interp_braces:
            interp_braces[-1] += 1
        elif ch == "}" and interp_braces:
            interp_braces[-1] -= 1
        out.append(ch)
        i += 1
    return "".join(out)


def _analyzer_cache_key(executable, kind):
    if subprocess.run is not _REAL_SUBPROCESS_RUN or _invoke is not _REAL_INVOKE:
        return None
    try:
        resolved = Path(executable).resolve()
        st = os.stat(resolved)
        return (str(resolved), st.st_mtime_ns, st.st_size, kind)
    except OSError:
        return None


LIMIT = 64 * 1024
STRICT = "--!strict\n"
# Mirror Luau 0.740's math library after luau_runner.cpp removes random,
# randomseed and noise in pilot mode. Reuse the analyzer's own signatures.
PILOT_MATH = (
    "abs acos asin atan2 atan ceil cosh cos deg exp floor fmod frexp ldexp log10 log max min modf "
    "pow rad sinh sin sqrt tanh tan clamp sign round map lerp isnan isinf isfinite pi huge nan e phi sqrt2 tau"
).split()
# Luau's require tracer follows global calls. Shadow it at file scope, outside
# the entire author region, including any nested callbacks and typeof expressions.
# Keep these declarations on one generated line for the diagnostic mapping.
PILOT_GUARD = (
    'local require: "imports disabled" = "imports disabled"; local _ = require; '
    'local os: nil = nil; local _ = os; '
    'type PilotMath = {' + ", ".join(f"read {key}: typeof(math.{key})" for key in PILOT_MATH) +
    '}; local math: PilotMath = math; local _ = math\n'
)
# The probe checks the diagnostic format. luau-analyze does not print a version.
PROBE_ERROR = "expected the read-only diagnostic format of the Luau 0.740 new solver"
CONFIRM_ANALYZER = ("\nThe probe checks the diagnostic format and not the version. "
                    "Confirm that this analyzer is Luau 0.740")
CONTROL = STRICT + "local function _f(p: {read x: number}) p.x = 1 end\n"
EXAMPLE_PATH = r"(?:\.[/\\])?example\.luau"
READ_ONLY = r"\(2,40\): TypeError: Property x .* is read-only"
LOCATION = re.compile(r"^" + EXAMPLE_PATH + r"\((\d+),(\d+)\):(.*)", re.MULTILINE)
GROUP_LIMIT = 16

# Luau 0.740 also prints source text (including string literals) in diagnostics.
# Match only its location-bearing messages, after any echoed table key or name.
REFERENCE = re.compile(
    r"(^ (?:DuplicateCondition|DuplicateFunction|DuplicateLocal): .* on "
    r"|^ (?:GlobalUsedAsLocal|LocalShadow|ImplicitReturn|TableLiteral|UninitializedLocal): .* at "
    r"|^ TypeError: Redefinition of type '[^']+', previously defined at "
    r"|^ SyntaxError: '[^']+' refers to a class .* \(defined on "
    r"|^ SyntaxError: Expected '\S+' \(to close '\S+' at "
    r"|; did you forget to close '\S+' at (?=line \d+\?$))line (\d+)"
)


def read_source(path):
    if not path.is_file():
        raise ValueError(f"{path}: expected a regular source file")
    with path.open("rb") as stream:
        data = stream.read(LIMIT + 1)
    if len(data) > LIMIT:
        raise ValueError(f"{path}: example exceeds {LIMIT} bytes")
    try:
        text = data.decode("utf-8").replace("\r\n", "\n")
    except UnicodeDecodeError as error:
        raise ValueError(f"{path}: expected UTF-8 at byte {error.start + 1}") from error
    if "\0" in text or "\r" in text:
        raise ValueError(f"{path}: embedded NUL or bare carriage return")
    if not text.startswith(STRICT):
        raise ValueError(f"{path}:1:1: expected --!strict")
    return text


def read_body(mode, path):
    text = read_source(path)
    header = STRICT + f"--@{mode}\n"
    if not text.startswith(header):
        raise ValueError(f"{path}:2:1: expected --@{mode} followed by the example body")
    body = text[len(header):].rstrip("\n")
    if not body.strip():
        raise ValueError(f"{path}:3:1: expected an example body")
    # Allow canonical v5 `--@grants ns1, ns2, ...` on line 3 only, validating its
    # namespace names without relaxing body directive guards on line 4+.
    scan_body = body
    scan_line_offset = 3
    first_line, _, rest = body.partition("\n")
    if first_line == "--@grants" or first_line.startswith("--@grants "):
        if __package__:
            from . import m7_api
        else:
            import m7_api
        try:
            m7_api.exact_grants(first_line, mode)
        except ValueError as error:
            raise ValueError(f"{path}:3:1: {error}") from None
        if not rest.strip():
            raise ValueError(f"{path}:4:1: expected an example body")
        scan_body = rest
        scan_line_offset = 4
    # Type functions can execute at analysis time. Mask string literals first so
    # strings containing "--!", "--@", or "type function" are not falsely rejected.
    masked = _mask_luau_strings(scan_body)
    blocked = re.search(r"--[!@]|\btype\b\s*(?:function\b|--)", masked, re.ASCII)
    if blocked:
        line = scan_body.count("\n", 0, blocked.start()) + scan_line_offset
        column = len(scan_body[:blocked.start()].rsplit("\n", 1)[-1].encode("utf-8")) + 1
        reason = ("keep directives in the two-line header" if blocked[0].startswith("--")
                  else "type functions and comments after the type keyword are outside this pilot")
        raise ValueError(f"{path}:{line}:{column}: {reason}")
    return body


def diagnostics(report, path, name, first, last):
    """Translate Luau's 1-based positions, keeping the column and continuation lines."""
    def location(line):
        if first <= line <= last:
            return str(path), line - first + 3
        if line == 2:
            return "pilot import guard", 1
        # Remove the extra import guard and collapse the body to the marker.
        original = line - int(line > 2) - (last - first if line > last else 0)
        return f"pilot wrapper ({name}.luau)", original

    def reference(match):
        owner, line = location(int(match[2]))
        return f"{match[1]}{owner}:{line}"

    def position(match):
        owner, line = location(int(match[1]))
        message = REFERENCE.sub(reference, match[3])
        return f"{owner}:{line}:{match[2]}:{message}"

    return LOCATION.sub(position, report)


def check(mode, wrapper, path, analyzer, template):
    analyze(read_body(mode, path), wrapper, path, analyzer, template)


def _wrapped(body, wrapper, template):
    prefix, suffix = template
    if not (prefix.startswith(STRICT) and prefix.endswith("\n") and suffix.startswith("\n")):
        raise ValueError(f"Invalid {wrapper} pilot wrapper")
    prefix = STRICT + PILOT_GUARD + prefix[len(STRICT):]
    return prefix + body + suffix, prefix.count("\n") + 1


def _invoke(executable, work, names, timeout):
    return subprocess.run([Path(executable).absolute(), "--mode=strict", "--solver=new", *names],
                          cwd=work, capture_output=True, encoding="utf-8", timeout=timeout)


_REAL_INVOKE = _invoke


class StrictEdit(NamedTuple):
    body: str
    wrapper: str
    path: Path
    template: tuple


def _retry_names(report, names):
    """Use Luau locations only as hints. Unknown continuations force isolated replay."""
    lines = deque(report.splitlines())
    failed = set()
    prop = re.compile(r"Expected property `[^`]+` to be (?:exactly )?`[^`]+`, but got `[^`]+`")
    while lines:
        line = lines.popleft()
        match = re.fullmatch(r"(?:\.[/\\])?(edit[0-9]+\.luau)\(\d+,\d+\): (.+)", line)
        if not match or match[1] not in names:
            return []
        failed.add(match[1])
        # Luau 0.740 splits two long type names across three more lines.
        # A nested mismatch can also explain the differing property.
        message = match[2]
        if not message.startswith("TypeError: Expected this to be"):
            continue
        if message in ("TypeError: Expected this to be", "TypeError: Expected this to be exactly"):
            if len(lines) < 3:
                return []
            wanted, separator, message = lines.popleft(), lines.popleft(), lines.popleft()
            if (not re.fullmatch(r"\t'.+'", wanted) or separator != "but got"
                    or not re.fullmatch(r"\t'.+'(?:; )?", message)):
                return []
        if message.endswith("; "):
            reason = lines.popleft() if lines else ""
            if reason == "this is because ":
                count = 0
                while lines and lines[0].startswith("\t * "):
                    if not prop.fullmatch(lines.popleft()[4:]):
                        return []
                    count += 1
                if count < 1:
                    return []
            elif not prop.fullmatch(reason):
                return []
    return [name for name in names if name not in failed] if failed else []


def clean_indices(edits, analyzer):
    """Return only positions with a silent group check. Replay the rest individually."""
    if not 2 <= len(edits) <= GROUP_LIMIT:
        return set()
    try:
        executable = shutil.which(analyzer)
        if not executable:
            return set()
        # Flat, generated module names in a fresh directory. The same local
        # import guard as a single edit isolates every module from its peers.
        names = [f"edit{i}.luau" for i in range(len(edits))]
        cache_key = _analyzer_cache_key(executable, ("group", len(names)))
        with tempfile.TemporaryDirectory(prefix="sapphire-luau-group-") as work:
            if not (cache_key and _PROBED_ANALYZERS.get(cache_key)):
                for name in names:
                    Path(work, name).write_text(CONTROL, encoding="utf-8")
                probe = _invoke(executable, work, names, timeout=5)
                if probe.returncode != 1 or probe.stdout:
                    return set()
                # Luau can schedule modules in any order. Require a distinct
                # negative control for every argument before trusting this CLI.
                pending = set(names)
                for line in probe.stderr.splitlines():
                    match = re.fullmatch(r"(?:\.[/\\])?(edit[0-9]+\.luau)" + READ_ONLY, line)
                    if not match or match[1] not in pending:
                        return set()
                    pending.remove(match[1])
                if pending:
                    return set()
                if cache_key is not None:
                    _PROBED_ANALYZERS[cache_key] = True
            for name, edit in zip(names, edits):
                text, _ = _wrapped(edit.body, edit.wrapper, edit.template)
                Path(work, name).write_text(text, encoding="utf-8")
            result = _invoke(executable, work, names, timeout=5)
            if result.returncode == 0 and not result.stdout and not result.stderr:
                return set(range(len(names)))
            # Retry a likely clean subset at most once. All diagnostic
            # text comes from the one-file path.
            if result.returncode in (0, 1) and not result.stdout and result.stderr:
                retry = _retry_names(result.stderr, names)
                if len(retry) >= 2:
                    result = _invoke(executable, work, retry, timeout=5)
                    if result.returncode == 0 and not result.stdout and not result.stderr:
                        return {i for i, name in enumerate(names) if name in retry}
    except (OSError, ValueError, subprocess.SubprocessError):
        pass
    return set()


def clean_indices_chunked(edits, analyzer):
    """Chunk batches > GROUP_LIMIT into <= GROUP_LIMIT slices for group analysis."""
    if len(edits) <= GROUP_LIMIT:
        return clean_indices(edits, analyzer)
    cleaned = set()
    for start in range(0, len(edits), GROUP_LIMIT):
        chunk = edits[start:start + GROUP_LIMIT]
        if len(chunk) >= 2:
            cleaned.update(start + i for i in clean_indices(chunk, analyzer))
    return cleaned


def analyze(body, wrapper, path, analyzer, template):
    """Use the same validated snapshot as any other checks on this edit."""
    source, first = _wrapped(body, wrapper, template)
    executable = shutil.which(analyzer)
    if not executable:
        raise ValueError(f"Cannot find executable Luau analyzer: {analyzer}")
    # A relative module name in a fresh cwd prevents inheriting project
    # configuration from either the author's directory or the checkout.
    cache_key = _analyzer_cache_key(executable, "single")
    with tempfile.TemporaryDirectory(prefix="sapphire-luau-edit-") as work:
        def analyze(text):
            Path(work, "example.luau").write_text(text, encoding="utf-8")
            return _invoke(executable, work, ["example.luau"], timeout=30)

        if not (cache_key and _PROBED_ANALYZERS.get(cache_key)):
            probe = analyze(CONTROL)
            if (probe.returncode != 1 or probe.stdout or not re.fullmatch(
                    EXAMPLE_PATH + READ_ONLY + r"\n?", probe.stderr)):
                raise ValueError(f"{analyzer}: {PROBE_ERROR}")
            if cache_key is not None:
                _PROBED_ANALYZERS[cache_key] = True
        result = analyze(source)
    report = "\n".join(filter(None, (result.stdout.rstrip(), result.stderr.rstrip())))
    if result.returncode not in (0, 1) or (not report and (result.returncode or result.stdout or result.stderr)):
        raise ValueError(f"{analyzer}: analyzer failed with status {result.returncode}\n{report}")
    if report:
        raise ValueError(diagnostics(report, path, wrapper, first, first + body.count("\n")) + CONFIRM_ANALYZER)
