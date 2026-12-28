"""Offline fixtures for m7_reference.py. Run with python3 -B designs/tools/test_m7_reference.py."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import json
import os
import subprocess
import unittest
from unittest.mock import patch

if __package__:
    from . import m7, m7_reference as ref
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_reference as ref


def fixture():
    blobs = {}
    arms = []
    for (name, version, stem, owner), suffix in zip(ref.FORMATS, ref.check_links.M6_PACKED_EXTS):
        path = ref.rust_path(stem)
        if name == "Texture":
            text = f"pub const TEXTURE_VERSION: u32 = {version};"
        else:
            text = f"impl Versioned for {owner} {{\n    const VERSION: u32 = {version};\n}}"
        blobs[path] = blobs.get(path, "") + text + "\n"
        if name == "AnimGraph":
            path = ref.GRAPH
        symbol = "GRAPH_EXTENSION" if name == "AnimGraph" else name.upper() + "_EXTENSION"
        arms.append(f"    Self::{name} => {symbol},\n")
        blobs[path] = blobs.get(path, "") + f'pub const {symbol}: &str = "{suffix[1:]}";\n'
    names = [row[0] for row in ref.FORMATS]
    blobs[ref.KINDS] = (
        "#[repr(u8)]\npub enum AssetKind {\n"
        + "".join(f"    {name} = {i},\n" for i, name in enumerate(names, 1))
        + "}\nimpl AssetKind {\n    pub const fn from_u8(value: u8) -> Option<Self> {\n    match value {\n"
        + "".join(f"    {i} => Some(Self::{name}),\n" for i, name in enumerate(names, 1))
        + "    _ => None,\n    }\n    }\n"
        + "    pub const fn extension(self) -> &'static str {\n    match self {\n"
        + "".join(arms) + "    }\n    }\n}\n"
    )
    blobs["xtask/layers.toml"] = """[allow]
edges = [
    ["sapphire_anim", "sapphire_body_pose"],
    ["sapphire_ui", "sapphire_text"],
]
"""
    for path, declaration in m7.M6_SOURCE_PINS:
        blobs.setdefault(path, declaration + "\n")
    rows = []
    for dep in sorted(m7.M6_IDS):
        marker = "" if dep in ("N14", "W10") else f"**As built (M6 {dep}):** documented."
        rows.append(f"| {dep} | package | S | A0 | {marker} |")
    blobs[ref.PLAN] = "\n".join(rows)
    return blobs


def indexed(report, group):
    return {row["name"]: row for row in report[group]}


class ReferenceTests(unittest.TestCase):
    def test_git_rows_keep_unicode_separators_and_caveats_inside_fields(self):
        for sep in ("\u2028", "\u2029", "\x85", "\t"):
            plan = f"| W10 | A{sep}B | S | A0 | **As built (M6 W10):** complete.{sep}not{sep}built |"
            self.assertEqual(list(ref.input_rows(plan, ids={"W10"})), [("W10", "review", 1)])
            masked = f"```\n{plan}\n```\n{plan}\r\n"
            self.assertEqual(m7.m6_input_statuses(masked, {"W10"}), {"W10": "review"})
            self.assertEqual(list(ref.input_rows(masked, ids={"W10"})), [("W10", "review", 4)])
        toml = '[allow]\nedges = [\n# near\u2028"old",\n"new",\n]'
        self.assertEqual(ref.allow_edge(toml, '"old",'), (False, None))
        self.assertEqual(ref.allow_edge(toml, '"new",'), (True, 4))

    def test_planning_snapshot_and_check_exit(self):
        blobs = fixture()
        with patch.object(ref, "snapshot", return_value=(m7.M6, blobs)), redirect_stdout(StringIO()) as out:
            self.assertEqual(ref.main(["--engine", "fixture", "--check", "--json"]), 0)
            report = json.loads(out.getvalue())
        self.assertEqual(report["release_handoff"], "unverified")
        self.assertEqual([len(report[group]) for group in ref.GROUPS], [9, 3, 42, 46])
        self.assertEqual(indexed(report, "cooked_versions")["Zone"]["observed"], 29)

    def test_occupied_formats_and_gate_change(self):
        blobs = fixture()
        for stem, old, new in (("zone/foliage", 4, 7), ("zone/cooked", 29, 31), ("moves/enemy", 1, 2)):
            path = ref.rust_path(stem)
            blobs[path] = blobs[path].replace(f"= {old};", f"= {new};")
        path = ref.rust_path("zone/foliage")
        blobs[path] = "impl Versioned for FoliageDocument { const VERSION: u32 = 4; }\n" + blobs[path]
        blobs[ref.PLAN] = blobs[ref.PLAN].replace("| W10 | package | S | A0 |  |",
                                                  "| W10 | package | S | A0 | **As built (M6 W10):** Left: probes. |")
        with patch.object(ref, "snapshot", return_value=("a" * 40, blobs)), redirect_stdout(StringIO()) as out:
            self.assertEqual(ref.main(["--engine", "fixture", "--check"]), 1)
        for change in ("Foliage  4 -> 7", "Enemy  1 -> 2", "Zone  29 -> 31", "W10  pending -> review",
                       "Inputs with As-built markers  45", "pending (1)  N14", "unverified"):
            self.assertIn(change, out.getvalue())

    def test_ambiguous_or_missing_evidence_cannot_pass(self):
        blobs = fixture()
        path = ref.rust_path("zone/cooked")
        blobs[path] *= 2
        blobs.pop(ref.rust_path("assets/mesh/mod"))
        blobs[ref.rust_path("assets/material/mod")] = "/*\nimpl Versioned for Material { const VERSION: u32 = 18; }\n*/"
        blobs["xtask/layers.toml"] = blobs["xtask/layers.toml"].replace("[allow]", "[other]")
        rows = blobs[ref.PLAN].splitlines()
        a1 = next(s for s in rows if s.startswith("| A1 |"))
        blobs[ref.PLAN] = "\n".join(s for s in rows + [a1] if not s.startswith("| N14 |"))
        report = ref.compare("b" * 40, blobs)
        pins = indexed(report, "source_pins")
        for name in ("Zone", "Material", "Mesh", '["sapphire_anim", "sapphire_body_pose"],'):
            self.assertIsNone(pins[name]["observed"])
            self.assertFalse(pins[name]["matches"])
        inputs = indexed(report, "inputs")
        self.assertEqual(inputs["A1"]["observed"], "duplicate")
        self.assertEqual(inputs["N14"]["observed"], "missing")
        self.assertTrue(inputs["W10"]["matches"])

    def test_reserved_slot_and_bad_decode_are_independent(self):
        blobs = fixture()
        blobs[ref.KINDS] = blobs[ref.KINDS].replace("Ambience = 42,", "Ambience = 42, Unexpected = 43,")
        slots = indexed(ref.compare("c" * 40, blobs), "asset_slots")
        self.assertFalse(slots["AssetKind"]["matches"])
        self.assertTrue(slots["from_u8"]["matches"])
        blobs[ref.KINDS] = fixture()[ref.KINDS].replace("Some(Self::Texture)", "Some(Self::Mesh)")
        slots = indexed(ref.compare("c" * 40, blobs), "asset_slots")
        self.assertTrue(slots["AssetKind"]["matches"])
        self.assertFalse(slots["from_u8"]["matches"])

    def test_only_the_asset_kind_implementation_can_claim_decoder_coverage(self):
        blobs = fixture()
        blobs[ref.KINDS] = blobs[ref.KINDS].replace("impl AssetKind", "impl OtherKind")
        slots = indexed(ref.compare(m7.M6, blobs), "asset_slots")
        self.assertTrue(slots["AssetKind"]["matches"])
        self.assertFalse(slots["from_u8"]["matches"])
        blobs[ref.KINDS] = fixture()[ref.KINDS].replace("repr(u8)", "repr(u16)")
        slots = indexed(ref.compare(m7.M6, blobs), "asset_slots")
        self.assertFalse(slots["AssetKind"]["matches"])
        self.assertTrue(slots["from_u8"]["matches"])

    def test_extension_drift_in_mapping_or_declaration_fails_independently(self):
        path = ref.rust_path("assets/mesh/mod")
        for file, old, new in (
            (ref.KINDS, "Self::Font => FONT_EXTENSION", "Self::Font => FONTCHAINS_EXTENSION"),
            (ref.KINDS, "Self::Mesh =>", "Self::Texture =>"),
            (ref.GRAPH, '"sgraph"', '"wrong"'),
            (path, "pub const MESH_EXTENSION", "// pub const MESH_EXTENSION"),
            (path, "pub const MESH_EXTENSION", "#[cfg(test)]\npub const MESH_EXTENSION"),
            (path, '"smesh";', '"new";\n/*\npub const MESH_EXTENSION: &str = "smesh";\n*/'),
            (path, '"smesh";', '"smesh";\npub const MESH_EXTENSION: &str = "smesh";'),
        ):
            with self.subTest(file=file, new=new):
                blobs = fixture()
                blobs[file] = blobs[file].replace(old, new)
                slots = indexed(ref.compare(m7.M6, blobs), "asset_slots")
                self.assertTrue(slots["AssetKind"]["matches"])
                self.assertTrue(slots["from_u8"]["matches"])
                self.assertFalse(slots["extension"]["matches"])

    def test_examples_in_comments_strings_and_fences_are_not_evidence(self):
        path = ref.rust_path("zone/cooked")
        blobs = fixture()
        original = blobs[path]
        extra = '/* /* nested */\n' + original + '*/\nconst DEMO: &str = r##"\n' + original + '"##;\n'
        blobs[path] = extra
        blobs[ref.PLAN] = "~~~md\n" + blobs[ref.PLAN] + "\n~~~"
        report = ref.compare(m7.M6, blobs)
        self.assertIsNone(indexed(report, "cooked_versions")["Zone"]["observed"])
        self.assertTrue(all(row["observed"] == "missing" for row in report["inputs"]))
        blobs[path] += original
        row = indexed(ref.compare(m7.M6, blobs), "cooked_versions")["Zone"]
        self.assertEqual((row["observed"], row["line"]), (29, extra.count("\n") + 2))
        blobs[path] += original.replace("= 29;", "= OTHER;")
        self.assertIsNone(indexed(ref.compare(m7.M6, blobs), "cooked_versions")["Zone"]["observed"])

    def test_visibility_scope_and_conditional_declarations_matter(self):
        blobs = fixture()
        path = ref.rust_path("assets/pack/mod")
        blobs[path] = blobs[path].replace("pub const", "const")
        zone = ref.rust_path("zone/cooked")
        blobs[zone] = "#[cfg(\n test\n)]\n#[allow(unused)]\n" + blobs[zone]
        mesh = ref.rust_path("assets/mesh/mod")
        blobs[mesh] = "mod tests {\n" + blobs[mesh] + "}\n"
        pins = indexed(ref.compare(m7.M6, blobs), "source_pins")
        for name in ("PACK_VERSION", "Zone", "Mesh"):
            self.assertFalse(pins[name]["matches"])

    def test_conditional_wire_maps_are_not_proof(self):
        for anchor, affected in (
            ("#[repr(u8)]", ["AssetKind"]),
            ("impl AssetKind", ["from_u8", "extension"]),
            ("pub const fn from_u8", ["from_u8"]),
            ("pub const fn extension", ["extension"]),
        ):
            with self.subTest(anchor=anchor):
                blobs = fixture()
                blobs[ref.KINDS] = blobs[ref.KINDS].replace(anchor, "#[cfg(test)]\n#[allow(unused)]\n" + anchor)
                report = ref.compare(m7.M6, blobs)
                self.assertEqual([row["name"] for row in report["asset_slots"] if not row["matches"]], affected)

    def test_nested_wire_maps_are_neither_evidence_nor_duplicates(self):
        blobs = fixture()
        source = blobs[ref.KINDS]
        for nested in ("#[cfg(test)]\nmod tests {\n" + source + "}\n",
                       "mod tests {\n#![cfg(test)]\n" + source + "}\n",
                       "examples!(\n" + source + ");\n",
                       "/* { /* nested */\n" + source + "*/\n",
                       'const DEMO: &str = r#"\n' + source + '"#;\n'):
            for include_live in (False, True):
                with self.subTest(wrapper=nested[:16], live=include_live):
                    blobs[ref.KINDS] = nested + (source if include_live else "")
                    report = ref.compare(m7.M6, blobs)
                    rows = report["asset_slots"] + [indexed(report, "source_pins")["Ambience"]]
                    self.assertEqual([row["matches"] for row in rows], [include_live] * 4)

    def test_reader_signatures_and_direct_implementation_scope(self):
        blobs = fixture()
        source = blobs[ref.KINDS]
        for before, after, failed in (
            ("value: u8", "value: u16", ["from_u8"]),
            ("Option<Self>", "Option<Other>", ["from_u8"]),
            ("extension(self)", "extension(&self)", ["extension"]),
            ("pub const fn extension", "const fn extension", ["extension"]),
            ("impl AssetKind {", "impl AssetKind { }\nimpl Other {", ["from_u8", "extension"]),
            ("impl AssetKind {", "impl AssetKind {\n    fn local() {", ["from_u8", "extension"]),
        ):
            with self.subTest(after=after):
                blobs[ref.KINDS] = source.replace(before, after) + ("}\n" if "local()" in after else "")
                report = ref.compare(m7.M6, blobs)
                self.assertEqual([row["name"] for row in report["asset_slots"] if not row["matches"]], failed)

    def test_texture_version_must_be_public(self):
        path = ref.rust_path("assets/texture")
        for prefix in ("const", "pub(crate) const", "#[cfg(test)]\npub const"):
            with self.subTest(prefix=prefix):
                blobs = fixture()
                blobs[path] = blobs[path].replace("pub const TEXTURE_VERSION", prefix + " TEXTURE_VERSION")
                report = ref.compare(m7.M6, blobs)
                self.assertEqual([row["name"] for group in ref.GROUPS for row in report[group]
                                  if not row["matches"]], ["Texture"])

    def test_formats_are_read_in_either_crate(self):
        blobs = fixture()
        old = ref.compare(m7.M6, blobs)
        for before, after in ref.MOVED.items():
            blobs[after] = blobs.pop(before)
        new = ref.compare(m7.M6, blobs)
        self.assertEqual([row for group in ref.GROUPS for row in new[group] if not row["matches"]], [])
        moved = {}
        for a, b in zip(old["cooked_versions"], new["cooked_versions"]):
            self.assertEqual({**a, "path": b["path"]}, b)
            if a["path"] != b["path"]:
                moved[a["name"]] = (b["observed"], b["path"])
        crate = "crates/sapphire_pose_formats/src/"
        self.assertEqual(moved, {"Rig": (2, crate + "rig.rs"), "Skeleton": (1, crate + "skeleton.rs"),
                                 "Clip": (2, crate + "clip.rs"), "AnimGraph": (8, crate + "graph/v2/program.rs")})
        # Absent from both crates, a format is unknown at its historical path.
        del blobs[crate + "rig.rs"]
        row, = (row for row in ref.compare(m7.M6, blobs)["cooked_versions"] if row["name"] == "Rig")
        self.assertEqual((row["observed"], row["path"]), (None, ref.rust_path("assets/rig")))

    def test_snapshot_resolves_once_and_keeps_batch_alignment(self):
        oid = "a" * 40
        def run(cmd, **kwargs):
            self.assertIn("--no-lazy-fetch", cmd)
            self.assertIn("--no-replace-objects", cmd)
            self.assertNotIn("GIT_DIR", kwargs["env"])
            self.assertNotIn("GIT_OBJECT_DIRECTORY", kwargs["env"])
            if "rev-parse" in cmd:
                self.assertEqual(cmd[-2:], ["--end-of-options", "feature^{commit}"])
                return oid.encode()
            if "ls-tree" in cmd:
                self.assertEqual(cmd[cmd.index("ls-tree") + 1:cmd.index("--")], ["-z", "--full-tree", oid])
                missing = cmd[cmd.index("--") + 1:]
                self.assertIn(ref.PLAN, missing)
                self.assertNotIn(ref.KINDS, missing)
                self.assertNotIn("xtask/layers.toml", missing)
                return b""
            self.assertEqual(cmd[-2:], ["cat-file", "--batch"])
            requested = kwargs["input"].decode().splitlines()
            self.assertIn(f"{oid}:{ref.GRAPH}", requested)
            self.assertEqual(requested, sorted(set(requested)))
            result = bytearray()
            for name in requested:
                self.assertTrue(name.startswith(oid + ":"))
                if name.endswith("xtask/layers.toml") or name.endswith(ref.KINDS):
                    payload = ("line\n" + name + "→").encode()
                    result.extend(f"{oid} blob {len(payload)}\n".encode() + payload + b"\n")
                else:
                    result.extend((name + " missing\n").encode())
            return bytes(result)
        with patch.dict(os.environ, GIT_DIR="/other/repo", GIT_OBJECT_DIRECTORY="/other/objects"), \
             patch.object(subprocess, "check_output", side_effect=run) as git:
            rev, blobs = ref.snapshot("engine", "feature")
        self.assertEqual(git.call_count, 3)
        self.assertEqual(rev, oid)
        self.assertEqual(set(blobs), {ref.KINDS, "xtask/layers.toml"})
        self.assertEqual(blobs[ref.KINDS], f"line\n{oid}:{ref.KINDS}→")

    def test_local_blob_absence_is_an_input_error_before_comparison(self):
        def run(cmd, **kwargs):
            self.assertIn("--no-lazy-fetch", cmd)
            if "rev-parse" in cmd:
                return m7.M6.encode()
            if "cat-file" in cmd:
                return b"".join(name + b" missing\n" for name in kwargs["input"].splitlines())
            self.assertIn("ls-tree", cmd)
            self.assertIn(ref.PLAN, cmd)
            return f"100644 blob {'b' * 40}\t{ref.PLAN}\0".encode()

        with patch.object(subprocess, "check_output", side_effect=run), patch.object(ref, "compare") as compare, \
             redirect_stdout(StringIO()) as output, redirect_stderr(StringIO()) as errors, \
             self.assertRaises(SystemExit) as failure:
            ref.main(["--engine", "fixture", "--json", "--check"])
        self.assertEqual(failure.exception.code, 2)
        self.assertEqual(output.getvalue(), "")
        self.assertIn(ref.PLAN, errors.getvalue())
        self.assertIn("Missing blob", errors.getvalue())
        compare.assert_not_called()

    def test_only_check_citations_for_resolved_commit(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            base = "https://github.com/nameless525/sapphire/blob/"
            (root / "README.md").write_text(
                f"[full]({base}{m7.M6}/src/file.rs#L1-L2) [plain]({base}{m7.M6}/src/file.rs)\n"
                f"[other]({base}{'b' * 40}/missing.rs#L14)\n", encoding="utf-8")
            refs = ref.source_citations(root)
        self.assertEqual(len(refs[m7.M6]), 2)
        self.assertEqual(len(refs["b" * 40]), 1)
        data = {"src/file.rs": "one\ntwo"}
        self.assertEqual(ref.citation_errors(refs[m7.M6], data), [])
        self.assertEqual(len(ref.citation_errors(refs["b" * 40], data)), 1)
        for anchor in ("L0", "L3", "L1-L3", "L2-L1", "Lx", "l2", "L٢", "line"):
            self.assertEqual(len(ref.citation_errors([("README.md:9", "src/file.rs", anchor)], data)), 1)

    def test_pinned_reference_definitions_and_html_are_audited(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            readme = root / "README.md"
            base = "https://github.com/nameless525/sapphire/blob/"
            link = base + m7.M6 + "/file.rs#L2"
            readme.write_text(f'[c]: {link}\n<a href="{link}">src</a>\n[a]({link} "ref")\n'
                              f'<{link}> [angle](<{link}>)\n~~~\n[ignored]({link})\n~~~\n', encoding="utf-8")
            items = ref.source_citations(root)[m7.M6]
            self.assertEqual(len(items), 5)
            self.assertEqual(len(ref.citation_errors(items, {"file.rs": "one\u2028two\n"})), 5)
            for invalid in ("main/file.rs", m7.M6 + "/../file.rs", m7.M6 + "/file.rs#"):
                readme.write_text(f"[bad]({base}{invalid})", encoding="utf-8")
                with self.assertRaises(ValueError):
                    ref.source_citations(root)

    def test_citations_cannot_pass_without_evidence(self):
        with patch.object(ref, "source_citations", return_value={}), \
             patch.object(ref, "snapshot", return_value=(m7.M6, fixture())), redirect_stdout(StringIO()) as out:
            self.assertEqual(ref.main(["--engine", "fixture", "--citations", "--json"]), 1)
        self.assertEqual(json.loads(out.getvalue())["citations"]["count"], 0)

    def test_wrapped_pins_keep_source_location_and_skip_examples(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            readme = root / "README.md"
            base = "https://github.com/nameless525/sapphire/blob/"
            pin = base + m7.M6 + "/file.rs#L9"
            readme.write_text(f"Intro\n[Release\nchecklist](\n  {pin}\n)\n"
                              f"<pre>\n[example]({pin})\n</pre>\n", encoding="utf-8")
            self.assertEqual(ref.source_citations(root)[m7.M6], [("README.md:2", "file.rs", "L9")])
            readme.write_text(f"[Release\nchecklist]({base}main/file.rs)", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "invalid pinned blob URL"):
                ref.source_citations(root)

    def test_empty_revision_and_corrupt_git_batch_are_rejected(self):
        with patch.object(subprocess, "check_output") as git:
            with self.assertRaises(ValueError):
                ref.snapshot("repo", "")
            git.assert_not_called()
        for batch in (b"other missing\n", b"x blob 1\ny\n", m7.M6.encode() + b" blob 5\nabc\n"):
            with patch.object(subprocess, "check_output", side_effect=[m7.M6.encode(), batch]):
                with self.assertRaises(ValueError):
                    ref.snapshot("repo", "HEAD")

    def test_broken_citations_fail_even_when_drift_is_informational(self):
        refs = {m7.M6: [("README.md:5", "missing.rs", "L1")]}
        with patch.object(ref, "source_citations", return_value=refs), \
             patch.object(ref, "snapshot", return_value=(m7.M6, fixture())), redirect_stdout(StringIO()) as out:
            self.assertEqual(ref.main(["--engine", "fixture", "--citations", "--json"]), 1)
            self.assertEqual(len(json.loads(out.getvalue())["citations"]["errors"]), 1)

    def test_unknown_revision_never_substitutes_head(self):
        failure = subprocess.CalledProcessError(1, "git", stderr=b"missing revision")
        with patch.object(subprocess, "check_output", side_effect=failure) as git, redirect_stderr(StringIO()):
            with self.assertRaises(SystemExit) as error:
                ref.main(["--engine", "repo", "--rev", "absent"])
        self.assertEqual(error.exception.code, 2)
        self.assertEqual(git.call_count, 1)


if __name__ == "__main__":
    unittest.main()
