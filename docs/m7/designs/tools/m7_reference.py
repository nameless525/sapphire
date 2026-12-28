#!/usr/bin/env python3
"""Compare a local Sapphire commit to M7's historical M6 planning assumptions.

python3 -B designs/tools/m7_reference.py --engine ../.. [--rev HEAD] [--json] [--check] [--citations]

Only committed Git objects are read. No checkout, network, build or release check.
Exit 1 for absent/broken requested citations or --check drift, 2 on input errors.
These are static source observations. They cannot qualify performance or release gates.
"""
import argparse
from collections import Counter, defaultdict
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
import sys

if __package__:
    from . import check_links, m7
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7


PLAN = "docs/m6-plan.md"
KINDS = "crates/sapphire_assets/src/kind.rs"
GRAPH = "crates/sapphire_assets/src/graph.rs"  # GRAPH_EXTENSION lives above graph/v2/program.rs.

# Original partition A, in wire ID order. These values stay pinned to the
# historical M6 assumptions even when M7 reallocates an occupied version.
# Each record names the cooked owner, never an authoring document or legacy reader.
# (AssetKind, expected version, crate/source stem, Rust type or constant)
FORMATS = (
    ("Mesh", 18, "assets/mesh/mod", "Mesh"),
    ("Texture", 1, "assets/texture", "TEXTURE_VERSION"),
    ("Material", 18, "assets/material/mod", "Material"),
    ("Rig", 2, "assets/rig", "CharacterRig"),
    ("ProbeGrid", 1, "assets/probes", "ProbeGrid"),
    ("Skeleton", 1, "assets/skeleton", "Skeleton"),
    ("Clip", 2, "assets/clip", "Clip"),
    ("Colliders", 1, "colliders/cooked", "ColliderSet"),
    ("Sound", 2, "assets/sound", "Sound"),
    ("Cue", 4, "assets/cue", "Cue"),
    ("MoveSet", 12, "moves/set", "MoveSet"),
    ("AnimGraph", 8, "assets/graph/v2/program", "GraphProgram"),
    ("Zone", 29, "zone/cooked", "Zone"),
    ("Strings", 1, "strings/table", "StringTable"),
    ("Font", 2, "assets/font", "Font"),
    ("FontChains", 2, "assets/font", "FontChains"),
    ("NavMesh", 2, "navmesh/lib", "NavMesh"),
    ("Timeline", 4, "timeline/cooked", "Timeline"),
    ("Ui", 2, "assets/ui", "UiDocument"),
    ("Encounter", 1, "zone/encounter", "Encounter"),
    ("Script", 1, "bytecode/lib", "ScriptChunk"),
    ("Dialogue", 4, "dialogue/cooked", "Dialogue"),
    ("Enemy", 1, "moves/enemy", "Enemy"),
    ("Score", 3, "assets/score", "Score"),
    ("VoiceLines", 1, "assets/voice", "VoiceLines"),
    ("TextureLevel", 1, "assets/texture_level", "TextureLevel"),
    ("ReflectionProbes", 1, "assets/reflections", "ReflectionProbes"),
    ("Playable", 4, "moves/playable", "Playable"),
    ("Motion", 2, "assets/motion", "Motion"),
    ("Ambient", 1, "zone/ambient", "Ambient"),
    ("Mix", 4, "assets/mix", "Mix"),
    ("Effects", 2, "assets/effects", "Effects"),
    ("EffectSheet", 1, "assets/effect_sheet", "EffectSheet"),
    ("Foliage", 4, "zone/foliage", "Foliage"),
    ("Scatter", 1, "zone/foliage", "ScatterSet"),
    ("WaterMesh", 2, "zone/water/drawn", "WaterMesh"),
    ("Variant", 1, "assets/variant", "Variant"),
    ("TerrainTile", 2, "zone/terrain/tile", "TerrainTile"),
    ("TerrainLayers", 3, "zone/terrain", "TerrainLayers"),
    ("Ragdoll", 1, "assets/ragdoll", "CookedRagdoll"),
    ("Shelter", 1, "zone/shelter", "ShelterTile"),
    ("Ambience", 1, "zone/ambience", "Ambience"),
)


def rust_path(stem):
    crate, file = stem.split("/", 1)
    return f"crates/sapphire_{crate}/src/{file}.rs"


# M6 moved these modules to sapphire_pose_formats after line 78 (381c0cffa),
# with their versions unchanged. FORMATS keeps the historical locations.
MOVED = {rust_path(f"assets/{file}"): rust_path(f"pose_formats/{file}")
         for file in ("rig", "skeleton", "clip", "graph", "graph/v2/program")}


def current_path(path, blobs):
    """Where a snapshot holds a module: its new crate if the file is there, else the historical path."""
    new = MOVED.get(path)
    return new if new in blobs else path


def source_citations(root):
    """Group immutable Sapphire blob links by commit. Never resolve a URL or ref from prose."""
    base = "https://github.com/nameless525/sapphire/blob/"
    pattern = re.compile(r"([0-9a-f]{40})/([\w./-]+)(?:#([^\s#]+))?")
    grouped = defaultdict(list)
    for path in check_links.source_files(root):
        lines = check_links.prose_lines(path.read_text(encoding="utf-8"))
        for line, text in check_links.link_blocks(lines):
            if base not in text.lower():
                continue
            for number, dest in check_links.located_links(line, text):
                if not dest.lower().startswith(base):
                    continue
                origin = f"{path.relative_to(root)}:{number}"
                match = pattern.fullmatch(dest[len(base):])
                if not match or any(s in ("", ".", "..") for s in match[2].split("/")):
                    raise ValueError(f"{origin} invalid pinned blob URL {dest}")
                grouped[match[1]].append((origin, match[2], match[3] or ""))
    return grouped


def citation_errors(items, blobs):
    lengths = {path: check_links.line_count(blobs[path]) for path in {p for _, p, _ in items} if path in blobs}
    errors = []
    for origin, path, anchor in items:
        if path not in lengths:
            errors.append(f"{origin} missing blob {path}")
        elif anchor:
            match = check_links.LINES.fullmatch(anchor)
            if not match or not 1 <= int(match[1]) <= int(match[2] or match[1]) <= lengths[path]:
                errors.append(f"{origin} {path}#{anchor} outside 1..{lengths[path]}")
    return errors


def snapshot(repo, rev, citations=None):
    """Resolve once and batch-read local blobs, separating absent paths from incomplete clones."""
    def git(*args, data=None):
        return subprocess.check_output(
            ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", str(repo), *args],
            input=data, stderr=subprocess.PIPE, env=m7.git_env(),
        )

    if not rev.strip():
        raise ValueError("An explicit revision cannot be empty")
    oid = git("rev-parse", "--verify", "--end-of-options", rev + "^{commit}").decode().strip()
    if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", oid):
        raise ValueError(f"Cannot resolve one commit for {rev}")
    paths = sorted({PLAN, KINDS, GRAPH} | {path for path, _ in m7.M6_SOURCE_PINS}
                   | {rust_path(stem) for _, _, stem, _ in FORMATS} | set(MOVED.values())
                   | {target for _, target, _ in (citations or {}).get(oid, ())})
    batch = "".join(f"{oid}:{path}\n" for path in paths).encode()
    stream = BytesIO(git("cat-file", "--batch", data=batch))
    blobs = {}
    missing = []
    for path in paths:
        header = stream.readline()
        if header == f"{oid}:{path} missing\n".encode():
            missing.append(path)
            continue
        match = re.fullmatch(rb"([0-9a-f]+) (blob|tree|commit|tag) ([0-9]+)\n", header)
        if not match or len(match[1]) != len(oid):
            raise ValueError(f"Invalid Git batch response for {path}")
        size = int(match[3])
        payload = stream.read(size)
        if len(payload) != size or stream.read(1) != b"\n":
            raise ValueError(f"Truncated Git object for {path}")
        if match[2] == b"blob":
            blobs[path] = payload.decode("utf-8")
    if stream.read(1):
        raise ValueError("Unexpected trailing Git batch data")
    # With lazy fetching disabled, cat-file reports the same "missing"
    # for a deletion and for a blob absent from the local object store.
    # The commit tree distinguishes them without reading any blob data.
    if missing:
        records = git("ls-tree", "-z", "--full-tree", oid, "--", *missing)
        for entry in records.split(b"\0"):
            if not entry:
                continue
            header, path = entry.decode().split("\t", 1)
            _, kind, digest = header.split()
            if kind == "blob":
                raise ValueError(f"Incomplete local Git objects at {oid}. Missing blob {digest} for {path}")
    return oid, blobs


# Mask data and comments before reading literal Rust declarations. A raw
# string may contain entire example programs, including comment delimiters.
RUST_LITERAL = re.compile(r'''//[^\n]*|/\*|'(?:\\.|[^'\\\n])'|\b[bc]?r(#*)"|"(?:\\.|[^"\\])*"''', re.S)
BLOCK_DELIMITER = re.compile(r"/\*|\*/")
CONDITIONAL = re.compile(r"#\s*\[\s*cfg(?:_attr)?\b[^\]]*\]\s*(?:#\s*\[[^\]]*\]\s*)*\Z")


def rust_code(source):
    chunks, start = [], 0
    while (token := RUST_LITERAL.search(source, start)) is not None:
        end = token.end()
        if token[0] == "/*":
            depth = 1
            for marker in BLOCK_DELIMITER.finditer(source, end):
                depth += 1 if marker[0] == "/*" else -1
                if not depth:
                    end = marker.end()
                    break
            else:
                return ""  # Unterminated comment. Do not infer any declarations.
        elif token[1] is not None:
            close = '"' + token[1]
            index = source.find(close, end)
            if index < 0:
                return ""
            end = index + len(close)
        chunks.append(source[start:token.start()])
        # Retain simple quoted suffixes only. They cannot contain Rust syntax.
        if re.fullmatch(r'"[a-z0-9]+"', token[0]):
            chunks.append(token[0])
        else:
            chunks.append(" " + "\n" * source.count("\n", token.start(), end))
        start = end
    return "".join(chunks) + source[start:]


def direct_items(pattern, source):
    """Find unconditional items at the current Rust scope after masking literals."""
    def nested(prefix):
        return any(prefix.count(left) != prefix.count(right) for left, right in ("{}", "()", "[]"))

    guards = re.finditer(r"^[ \t]*#!\s*\[\s*cfg(?:_attr)?\b", source, re.M)
    if any(not nested(source[:guard.start()]) for guard in guards):
        return []  # Conditional module.
    items = []
    for match in re.finditer(r"^[ \t]*" + pattern, source, re.M):
        before = source[:match.start()]
        if nested(before):
            continue  # Nested module, local item, attribute or macro argument.
        if CONDITIONAL.search(before):
            continue
        items.append(match)
    return items


def declaration(source, owner, visibility=None):
    """Recognize the engine's literal declarations. Ambiguity is an unknown."""
    if owner.isupper():
        prefix = rf"(?:(pub(?:\(crate\))?)\s+)?const\s+{owner}\b"
    else:
        prefix = rf"impl\s+Versioned\s+for\s+{owner}\b"
    starts = direct_items(prefix, source)
    if len(starts) != 1 or (visibility is not None and (starts[0][1] or "") != visibility):
        return None, None
    suffix = owner.endswith("_EXTENSION")
    if suffix:
        body = r'\s*:\s*&str\s*=\s*"([a-z0-9]+)"\s*;'
    else:
        body = "" if owner.isupper() else r"\s*\{\s*const\s+VERSION"
        body += r"\s*:\s*u32\s*=\s*([0-9]+)\s*;"
    match = re.compile(body).match(source, starts[0].end())
    if not match:
        return None, None
    value = "." + match[1] if suffix else int(match[1])
    return value, source.count("\n", 0, match.start(1)) + 1


def allow_edge(source, needle):
    """Only count same-layer permissions inside the allow.edges list."""
    if '"""' in source or "'''" in source:
        return None, None  # Unsupported multiline TOML strings can contain example sections.
    sections = list(re.finditer(r"^\[allow\]\s*edges\s*=\s*\[\s*\n(.*?)^\]", source, re.M | re.S))
    if len(sections) != 1:
        return None, None
    section = sections[0]
    hits = [n for n, line in enumerate(section[1].split("\n")) if line.strip() == needle]
    if len(hits) != 1:
        return False, None
    return True, source.count("\n", 0, section.start(1)) + hits[0] + 1


def kind_methods(source):
    """Limit each search to a complete inherent impl, regardless of indentation."""
    bodies = []
    for start in direct_items(r"impl\s+AssetKind\s*\{", source):
        depth = 1
        for index in range(start.end(), len(source)):
            if source[index] == "{":
                depth += 1
            elif source[index] == "}":
                depth -= 1
                if not depth:
                    bodies.append(source[start.end():index])
                    break
        else:
            return ""
    return "\n".join(bodies)


def asset_slots(source):
    """Compare both explicit enum values and wire decodes, including new IDs."""
    enum = direct_items(r"#\[repr\(u8\)\]\s*pub enum AssetKind\s*\{([^{}]*)\}", source)
    decode = direct_items(
        r"pub const fn from_u8\(value: u8\) -> Option<Self>\s*\{\s*match value\s*\{([^{}]*)\}\s*\}",
        kind_methods(source),
    )
    variants = enum[0][1] if len(enum) == 1 else ""
    cases = decode[0][1] if len(decode) == 1 else ""
    enum_valid = re.fullmatch(r"(?:\s*\w+\s*=\s*[0-9]+\s*,)+\s*", variants)
    match_valid = re.fullmatch(r"(?:\s*[0-9]+\s*=>\s*Some\(Self::\w+\)\s*,)+\s*_\s*=>\s*None,?\s*", cases)
    names = re.findall(r"(\w+)\s*=\s*([0-9]+)", variants)
    pairs = re.findall(r"([0-9]+)\s*=>\s*Some\(Self::(\w+)\)", cases)
    return (
        sorted((int(i), name) for name, i in names) if enum_valid else None,
        sorted((int(i), name) for i, name in pairs) if match_valid else None,
    )


def extension_slots(rust):
    """Follow AssetKind::extension arms to literal suffixes in their owning modules."""
    methods = kind_methods(rust.get(KINDS, ""))
    bodies = direct_items(
        r"pub const fn extension\(self\) -> &'static str\s*\{\s*match self\s*\{([^{}]*)\}\s*\}", methods,
    )
    arm = r"Self::(\w+)\s*=>\s*([A-Z0-9_]+_EXTENSION)\s*,"
    if len(bodies) != 1 or not re.fullmatch(r"(?:\s*" + arm + r")+\s*", bodies[0][1]):
        return None
    pairs = re.findall(arm, bodies[0][1])
    if Counter(name for name, _ in pairs) != Counter(row[0] for row in FORMATS):
        return None
    symbols = dict(pairs)
    slots = []
    for tag, (name, _, stem, _) in enumerate(FORMATS, 1):
        path = current_path(GRAPH if name == "AnimGraph" else rust_path(stem), rust)
        suffix, _ = declaration(rust.get(path, ""), symbols[name], visibility="pub")
        slots.append((tag, suffix))
    return slots


def input_rows(plan, *, ids=None, allow_parent=True):
    """Keep reporting other dependencies if a single row is missing or ambiguous."""
    rows = defaultdict(list)
    for number, line in enumerate(check_links.prose_lines(plan), 1):
        if line.startswith("| "):
            cells = m7.split_table_cells(line)
            # The pipeline inventory also has a W9 row. Package tables put a size third.
            if len(cells) >= 5 and m7.M6_SIZE.match(cells[2].strip()):
                rows[cells[0].strip()].append((number, line))
    for dep in sorted(m7.M6_IDS if ids is None else ids):
        hits = rows[dep]
        if not hits and allow_parent:
            hits = rows[re.sub(r"(?<=\d)[a-z]$", "", dep)]
        if len(hits) != 1:
            yield dep, "duplicate" if hits else "missing", None
        else:
            number, line = hits[0]
            yield dep, m7.m6_input_statuses(line, {dep})[dep], number


def compare(oid, blobs):
    report = dict(assumptions=m7.M6, revision=oid, release_handoff="unverified",
                  source_pins=[], asset_slots=[], cooked_versions=[], inputs=[])
    # Preserve source line numbers. This intentionally handles literal source
    # shapes only, with no macro expansion or inference from neighboring types.
    rust = {path: rust_code(text) for path, text in blobs.items() if path.endswith(".rs")}

    def record(group, name, expected, observed, path, line=None, matches=None):
        if matches is None:
            matches = expected == observed
        report[group].append(dict(name=name, expected=expected, observed=observed,
                                  path=path, line=line, matches=matches))

    for name, version, stem, owner in FORMATS:
        path = current_path(rust_path(stem), rust)
        value, line = declaration(rust.get(path, ""), owner, visibility="pub" if owner.isupper() else None)
        record("cooked_versions", name, version, value, path, line)

    slots = [(i, entry[0]) for i, entry in enumerate(FORMATS, 1)]
    enum, decoded = asset_slots(rust.get(KINDS, ""))
    record("asset_slots", "AssetKind", slots, enum, KINDS)
    record("asset_slots", "from_u8", slots, decoded, KINDS)
    record("asset_slots", "extension", list(enumerate(check_links.M6_PACKED_EXTS, 1)), extension_slots(rust), KINDS)

    for path, needle in m7.M6_SOURCE_PINS:
        if path == "xtask/layers.toml":
            label, expected = needle, True
            observed, number = allow_edge(blobs.get(path, ""), needle)
        elif needle.startswith("const VERSION"):
            entry, = (row for row in report["cooked_versions"] if row["path"] == path)
            label, observed, number = entry["name"], entry["observed"], entry["line"]
            expected = int(re.search(r"= (\d+)", needle)[1])
        elif "const " in needle:
            label, value = re.search(r"const (\w+): u32 = (\d+);", needle).groups()
            expected = int(value)
            observed, number = declaration(rust.get(path, ""), label, needle.partition("const ")[0].strip())
        elif path == KINDS:
            label, value = re.search(r"(\w+) = (\d+)", needle).groups()
            expected = int(value)
            ids = [i for i, name in enum or [] if name == label]
            observed = ids[0] if len(ids) == 1 else None
            number = next((n for n, line in enumerate(rust.get(path, "").split("\n"), 1)
                           if re.match(rf"^\s*{label}\s*=", line)), None)
        else:
            raise ValueError(f"Unsupported historical source pin in {path}: {needle!r}")
        record("source_pins", label, expected, observed, path, number)

    for dep, status, number in input_rows(blobs.get(PLAN, "")):
        expected = "pending" if dep in m7.M6_PENDING_GATES else "as-built marker"
        matches = expected == status or (expected == "as-built marker" and status == "review")
        record("inputs", dep, expected, status, PLAN, number, matches)
    return report


GROUPS = ("source_pins", "asset_slots", "cooked_versions", "inputs")


def summarize(report):
    print(f"Historical assumptions {report['assumptions']}\nObserved commit {report['revision']}")
    for group in GROUPS:
        rows = report[group]
        differences = [row for row in rows if not row["matches"]]
        print(f"{group}  {len(rows) - len(differences)}/{len(rows)} match")
        for row in differences:
            old, new = row["expected"], row["observed"]
            if group == "asset_slots":
                if new is None:
                    old = f"{len(old)} wire IDs"
                else:
                    before, after = Counter(old), Counter(new)
                    old, new = sorted((before - after).elements()), sorted((after - before).elements())
            location = row["path"] + (f":{row['line']}" if row["line"] else "")
            print(f"  {row['name']}  {old} -> {new if new is not None else 'unknown'}  ({location})")
    markers = sum(row["observed"] in ("as-built marker", "review") for row in report["inputs"])
    print(f"Inputs with As-built markers  {markers}")
    for status in ("pending", "review"):
        ids = [row["name"] for row in report["inputs"] if row["observed"] == status]
        print(f"{status} ({len(ids)}) ", *ids)
    if "citations" in report:
        checks = report["citations"]
        print(f"Source links to this commit  {checks['count']} checked, {len(checks['errors'])} errors")
        for error in checks["errors"]:
            print(f"  {error}")
    print("Static declarations and plan markers only. Release handoff and performance unverified.")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--engine", required=True, type=Path, help="Local Sapphire Git checkout")
    parser.add_argument("--rev", default="HEAD", help="Local commit or ref (default HEAD)")
    parser.add_argument("--json", action="store_true", help="Include all observations and source locations")
    parser.add_argument("--check", action="store_true", help="Exit 1 if any planning assumption differs or is missing")
    parser.add_argument("--citations", action="store_true",
                        help="Require and validate M7's pinned Sapphire blob links to this commit")
    args = parser.parse_args(argv)
    errors = []
    try:
        citations = source_citations(m7.D.parent) if args.citations else {}
        oid, blobs = snapshot(args.engine, args.rev, citations)
        report = compare(oid, blobs)
        if args.citations:
            items = citations.get(oid, [])
            errors = citation_errors(items, blobs)
            if not items:
                errors.append(f"No Sapphire blob links to {oid}")
            report["citations"] = dict(count=len(items), errors=errors)
    except subprocess.CalledProcessError as exc:
        parser.error(exc.stderr.decode(errors="replace").strip() or "Cannot read requested Git revision")
    except (OSError, RuntimeError, ValueError, OverflowError) as exc:
        parser.error(str(exc))
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        summarize(report)
    drift = any(not row["matches"] for group in GROUPS for row in report[group])
    return int(bool(errors) or (args.check and drift))


if __name__ == "__main__":
    raise SystemExit(main())
