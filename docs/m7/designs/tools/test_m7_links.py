"""Differential and boundary tests for the offline Markdown checker."""
from contextlib import redirect_stdout
from io import StringIO
import os
from pathlib import Path
import re
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import check_links as checker, m7
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links as checker
    import m7


# Exercise each alternative in isolation. Combining all samples on one line
# could let a different alternative satisfy a faulty prefilter.
WITNESSES = {
    "H01": "Pass 100|pass02.md|P20-BUG|P21-FIX-abc|P40-CAL",
    "H02": "Epoch 10|epoch01.md",
    "H03": "OPT-3|Bundle 4|Ruling 22|Second pass|seventh review",
    "H04": ("m7-pass3|m7-review|ruling39|ruling40|0521e81|m7-plan-draft.md|m7-reconciliation.md|"
            "m7-reconciliation-jolt.md|m7-verification.md|m7-execution.md|m7-experiments.md|"
            "m7-plan-jolt-integrated.md|../reports/|../research_notes/"),
    "H05": ("Claude|Opus 4|Sonnet 3|Haiku 3.2|Gemini|ChatGPT|GPT-4|o1-mini|o3-pro|o4-mini|"
            "DeepSeek|Qwen|Mistral|Grok|Astra|Copilot"),
    "H06": "Neon",
    "H07": "NEON|ARM64-NEON|AArch64 NEON",
    "H08": "toon",
    "H09": "Kaiser|β = 5.6|beta=5.6",
    "H10": "ruzstd|rust-zstd",
    "H11": "-fp-contract=off",
    "H12": "NVIDIA-RTX/STBN|XGrammar",
    "H13": "DesktopStandard|Dl2LaneProfileB",
    "H14": "Session Scratch",
    "H15": "stage.actor",
    "H16": "cNumSplits = 4",
    "H17": "0x0000..=0x2000",
    "H18": "WorldHostAbi v3.0|SapphireHostApi v2|10-namespace WorldHostAbi",
    "H19": "Kind 43|Kind 54|Kind 63|AssetKind 43|AssetKind=54|AssetKind: 63",
    "H20": ("Snorm16x3|Snorm16x4 oct16|PhantomData<&'arb mut ArbContext>|"
            "world_birth_origin_min: i32|ancient_epoch_hi: &'a [u8; 25_600]"),
    "H21": ("PS4|PS5|PlayStation|Xbox|GDK|XDK|AGC|GNM|GNMX|LibSce|NVN|Lotcheck|TRC|Prospero|"
            "Scarlett|Orbis|Durango|DualSense|DualShock|JoyCon|Joy-Con|Nintendo|Switch SDK|/Switch|Switch/"),
    "H22": "d2665400f",
    "H23": "scan.rs v4|.sscript v3|.sloc v2",
    "H24": "88 (93 ext) / 79 / 58 / 36",
    "H25": ("80.5 days|16.10 weeks|80.0 d|16.00 weeks|80-day dependency path|16-week dependency|"
            "80‑day critical path|16.00 w|55 early interfaces|100.5 d|20.10 weeks|100.5-day dependency|113.5 d|22.70 weeks|114.0 d|114-day dependency|22.80 weeks|121.0 d|24.20 weeks|121.0-day dependency|"
            "135.5 d|27.10 weeks|145.5 d|29.10 weeks|145.5-day critical|29.10-week dependency"),
    "H26": "976.0 KiB|61 / 244|8,336.0 KiB|521 / 1,536",
    "H27": "1,056.0 KiB|2.49 µs|48–62 µs|48-62 µs|144.0 KiB (9p)|NetRollbackRingV2",
    "H28": "ModSandboxArena 0.750 MiB|0.75 MiB ModSandboxArena",
    "H29": "O8=@binding(23)|O6=@24",
    "H30": ("VertexDeformMl24|MorphDelta2B|MorphRomBank|T-MAC-3|K02b|cs_skin_fast_1b2b|PALETTE_SCALE_16|"
            "subgroupShuffleXor|UMONITOR|UMWAIT|WFET|Ws1CallerShadowSlot|pageSizeShift|SZR-512"),
    "H31": "top_f_cost + top_r_cost > mu_cost|Cut-Alt|4-LM ALT",
    "H32": "stage.narrative.request_line_skip directly mutates L4|mutate L4 stage.narrative.skip_current_line",
    "H33": ("0xdb8695e48d416af9|0x59bca4037565b13c|0x70ad56d6192e1323|0x576923447d3feb13|"
            "0x5daccd29b3620a5e|0xa386de9d007a9f7a|0xe970b4545a0a6598|0xe0e5581d7cd2ab9f|"
            "0x6e0329c810fb23fd|0xf1f6fa25f9bdf41b|0x2de2a6118351712d|"
            "0xd181e9c234f4b3ef|0x399ff8e8c4d33be9|0xdc582f768eac09d7|"
            "0x77be2420bcaa7c7e|0xf92ce84f9abda5c5"),
}


class LinkAuditTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.readme = self.root / "README.md"

    def test_hygiene_matches_unfiltered_regexes(self):
        patterns = {reason.partition(":")[0]: pattern for pattern, reason in checker.FORBIDDEN_PATTERNS}
        self.assertEqual(patterns.keys(), WITNESSES.keys())
        lines = ["```", "Pass 2, Pass 3, Neon and NEON", "```", "Mistral.rs", "than Kaiser",
                 "Kind 43..=63", "-C llvm-args=-fp-contract=off", "Ħéłłø\u2028ß Kaıſer"]
        for rule, samples in WITNESSES.items():
            for sample in samples.split("|"):
                self.assertRegex(sample, patterns[rule])
                lines.extend([sample, sample.swapcase(), sample.replace(" ", "\u2003"), "字" + sample + "字"])
                for i in ("ı", "İ"):
                    lines.append(sample.lower().translate(str.maketrans({"i": i, "s": "ſ", "k": "K"})))
        text = "\n".join(lines)
        self.readme.write_text(text, encoding="utf-8")
        expected = []
        for number, line in enumerate(text.splitlines(), 1):
            for pattern, reason in checker.FORBIDDEN_PATTERNS:
                match = pattern.search(line)
                if match:
                    expected.append((number, f"{reason}: {match[0]!r}"))
        self.assertEqual(list(checker.hygiene_errors(self.readme)), expected)

    def test_glued_units_are_found_in_a_file_of_their_own(self):
        # The samples above share one file, so another sample can supply a missing word.
        for text, rule in (("80.5d", "H25"), ("16.10w", "H25"), ("976.0KiB", "H26"),
                           ("144.0KiB(9p)", "H27"), ("88(93ext)/79/58/36", "H24")):
            with self.subTest(text=text):
                self.readme.write_text(text, encoding="utf-8")
                self.assertEqual([reason[:3] for _, reason in checker.hygiene_errors(self.readme)], [rule])

    def test_new_rules_fall_back_to_full_search_and_peers_still_ignore_case(self):
        text = "custom\nOnly `ſapphİre_anım → sapphire_body_pose`\nonly sapphire_anim -> sapphire_body_pose sapphire_ui"
        self.readme.write_text(text, encoding="utf-8")
        with patch.object(checker, "FORBIDDEN_PATTERNS", [(re.compile(r"^custom$"), "new rule")]):
            errors = list(checker.hygiene_errors(self.readme, check_peers=True))
        self.assertEqual([n for n, _ in errors], [1, 2])
        self.assertIn("L3 peer", errors[1][1])

    def test_schedule_rule_allows_unrelated_durations_and_power(self):
        self.readme.write_text("16.00 W thermal budget, 16-week season, 80-day lease, 180-day dependency path",
                               encoding="utf-8")
        self.assertEqual(list(checker.hygiene_errors(self.readme)), [])

    def test_fenced_examples_preserve_language_body_and_visibility(self):
        source = ("<!--\n```luau\nhidden\n```\n-->\n"
                  "~~~~ LuAu title\n```\n~~~\n~~~~\n"
                  "```luau\nlocal n = 1\n\n```\n~~~\n~~~\n")
        blocks = []
        self.assertEqual(checker.prose_lines(source, code_blocks=blocks), checker.prose_lines(source))
        self.assertEqual(blocks, [("LuAu", "```\n~~~\n"), ("luau", "local n = 1\n\n"), ("", "")])

    def test_wrapped_links_use_the_opening_line(self):
        for broken in ("[Release\nchecklist](designs/missing-release-checklist.md)",
                       "[Release](\n    designs/missing-release-checklist.md\n)",
                       "![Release\nimage](\n<designs/missing-release-checklist.md>\n\"image\")",
                       "[Release\nchecklist][guide]\n\n[guide]:\n designs/missing-release-checklist.md"):
            self.readme.write_text("Intro\n" + broken, encoding="utf-8")
            with self.subTest(broken=broken), patch.object(checker, "ROOT", self.root), \
                 redirect_stdout(StringIO()) as out:
                self.assertEqual(checker.main(["--no-hygiene"]), 1)
                line = 5 if "[guide]:" in broken else 2
                self.assertIn(f"README.md:{line}: missing file — designs/missing-release-checklist.md",
                              out.getvalue())

    def test_soft_wraps_respect_blocks_code_and_escaped_labels(self):
        self.readme.write_text(
            "[release\nnotes](\n<README.md>\n\"release\nnotes\"\n) [more](README.md)\n"
            "Example `[release\nnotes](missing.md)` and \\[escaped\nlabel](missing.md)\n"
            "[ordinary text]\nstray](missing.md)\n"
            "[unrelated\n\ntext](missing.md)\n\n[code\n~~~\n~~~\nexample](missing.md)\n"
            "- [item\n- next](missing.md)\n\n| [x | y |\n| - | - |\n| label](missing.md) | y |\n",
            encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
            self.assertEqual(checker.main(["--no-hygiene"]), 0, out.getvalue())
            self.assertIn("2 valid local links", out.getvalue())

    def test_raw_html_cannot_supply_contract_tables_or_fenced_examples(self):
        table = "| Gate | Release |\n| --- | --- |\n| G1 | Yes |"
        for start, end in (('<PRE class="sample">', "</pre>"), ("<textarea>", "</textarea>"),
                           ("<script>", "</script>"), ("<style>", "</style>"), ("<div>", "</div>"),
                           ("<details open>", "</details>"), ("<code>", "</code>"),
                           ("<![CDATA[", "]]>"), ("<?example", "?>")):
            with self.subTest(start=start):
                text = f"{start}\n{table}\n~~~luau\nhidden\n~~~\n{end}\n\n{table}\n"
                blocks = []
                lines = checker.prose_lines(text, code_blocks=blocks)
                self.assertEqual(blocks, [])
                self.assertEqual(len(lines), checker.line_count(text))
                self.readme.write_text(text, encoding="utf-8")
                self.assertEqual(list(m7.visible_tables(self.readme)), [[["Gate", "Release"], ["G1", "Yes"]]])

    def test_html_and_indented_code_do_not_create_phantom_anchors(self):
        self.readme.write_text(
            '    <a id="indent"></a>\n\t[ignored](missing.md)\n\n'
            '<pre id="example">\n\n# Hidden\n[ignored](missing.md)\n</pre>\n'
            '<div>\n<a href="README.md" id="actual">ok</a>\n</div>\n\n'
            '[ok](#example) [ok](#actual) [bad](#hidden) [bad](#indent)\n',
            encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
            self.assertEqual(checker.main(["--no-hygiene"]), 1)
            self.assertIn("unknown fragment #hidden", out.getvalue())
            self.assertIn("unknown fragment #indent", out.getvalue())
            self.assertIn("3 valid local links, 2 errors", out.getvalue())

    def test_html_attribute_wraps_and_comments_keep_visibility_and_locations(self):
        self.readme.write_text(
            '<div>\n<!--\n<a id="comment"></a>\n-->\n<script>\n<a id="literal"></a>\n</script>\n'
            '<a\n href="missing.md" id="actual">go</a>\n</div>\n\n'
            '[actual](#actual) [literal](#literal) [comment](#comment)\n', encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
            self.assertEqual(checker.main(["--no-hygiene"]), 1)
            self.assertIn("README.md:8: missing file — missing.md", out.getvalue())
            self.assertIn("unknown fragment #literal", out.getvalue())
            self.assertIn("unknown fragment #comment", out.getvalue())
            self.assertIn("1 valid local links, 3 errors", out.getvalue())

    def test_repeated_audits_recheck_heading_line_range_and_nested_sources(self):
        target = self.root / "designs" / "nested" / "a.md"
        target.parent.mkdir(parents=True)
        target.write_text("# π 📦\ntext\n", encoding="utf-8")
        self.readme.write_text("[a](designs/nested/a.md#%CF%80-)\n[ref]: designs/nested/a.md#L1-L2\n"
                               '<img src="designs/nested/a.md">\n`[ignored](missing.md)`\n', encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
            self.assertEqual(checker.main(["--no-hygiene"]), 0)
            self.assertIn("2 Markdown files, 3 valid local links, 0 errors", out.getvalue())
            target.write_text("# Changed [bad](missing.md)\n", encoding="utf-8")
            self.assertEqual(checker.main(["--no-hygiene"]), 1)
            self.assertIn("unknown fragment", out.getvalue())
            self.assertIn("line range outside", out.getvalue())
            self.assertIn("missing file", out.getvalue())

    def test_table_escapes_and_nested_code(self):
        for row, expected in (
            ("|a||b|", ["a", "", "b"]),
            ("|a|b  ", ["a", "b  "]),
            (r"|a\|b|c|", [r"a\|b", "c"]),
            (r"|a\\|b|c|", [r"a\\", "b", "c"]),
        ):
            self.assertEqual(checker.split_table_cells(row), expected)
        for cell in ("plain", "`a` `b`", "``a`b``", r"\`x"):
            self.assertFalse(checker._has_unbalanced_backticks(cell))
        for cell in ("`a", "`a` `", "``x`", r"\\`x"):
            self.assertTrue(checker._has_unbalanced_backticks(cell))

    def test_malformed_tables_links_fences_and_references_fail(self):
        for line in ("| name | value |", "| x | y |\n", "~~~\n[hidden](missing.md)",
                     "[a](<README.md>", '[a](README.md "missing end"',
                     "[a](README.md unquoted)", "[a][missing]", "[a][]",
                     "[a]: README.md\n[A]: README.md", "[a]: <README.md", "<img src=missing.md>"):
            self.readme.write_text(line, encoding="utf-8")
            with self.subTest(line=line), patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()):
                self.assertEqual(checker.main(["--no-hygiene"]), 1)
        self.readme.write_text('[A][] and [title][a] and [ok](README.md "title")\n\n[a]: README.md\n',
                               encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()):
            self.assertEqual(checker.main(["--no-hygiene"]), 0)

    def test_anchors_collide_independently_of_order(self):
        lines = ['<a id="same"></a>', "# Same"]
        for order in (lines, lines[::-1]):
            self.readme.write_text("\n".join(order), encoding="utf-8")
            with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
                self.assertEqual(checker.main(["--no-hygiene"]), 1)
                self.assertIn("duplicate id", out.getvalue())
        self.readme.write_text("# Same\n# Same\n[a](#same-1)", encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()):
            self.assertEqual(checker.main(["--no-hygiene"]), 0)

    def test_hidden_anchors_cannot_rescue_links(self):
        self.readme.write_text('`<!--` <!--\n<a id="hidden"></a>\n--> [link](#hidden)', encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
            self.assertEqual(checker.main(["--no-hygiene"]), 1)
            self.assertIn("README.md:3: unknown fragment #hidden", out.getvalue())
        with self.assertRaises(ValueError):
            checker.prose_lines("<!--\n[link](missing.md)")

    def test_generic_types_in_titles_and_escaped_link_labels(self):
        self.readme.write_text("# Code `Vec<T>` <em>item</em>\n[ok](#code-vect-item) \\[literal](missing.md)",
                               encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
            self.assertEqual(checker.main(["--no-hygiene"]), 0)
            self.assertIn("1 valid local links", out.getvalue())

    def test_local_links_stay_inside_tree_and_count_git_lines(self):
        self.readme.write_text("first\u2028still first\nsecond", encoding="utf-8")
        self.assertTrue(checker.check_target(self.readme, "#L2", self.root))
        self.assertFalse(checker.check_target(self.readme, "https://example.com", self.root))
        for target in ("#L3", "#L0", "#L2-L1", "%2e%2e/out", "README.md%00", "Readme.MD", "#%ff", "#%ZZ",
                       "README.md/", "file:///local/doc.md", "C:/local/doc.md", "https:///missing-host"):
            with self.subTest(target=target), self.assertRaises(ValueError):
                checker.check_target(self.readme, target, self.root)

    @unittest.skipUnless(os.name == "posix", "requires symlinks")
    def test_sources_and_targets_cannot_escape_via_symlinks(self):
        with TemporaryDirectory() as outside:
            target = Path(outside) / "outside.md"
            target.write_text("# Outside", encoding="utf-8")
            local = self.root / "link.md"
            local.symlink_to(target)
            with self.assertRaises(ValueError):
                checker.check_target(self.readme, local.name, self.root)
            self.readme.symlink_to(target)
            with self.assertRaises(ValueError):
                list(checker.source_files(self.root))

    def test_the_kit_may_link_to_the_engine_it_sits_in(self):
        root = self.root / "docs/m7"
        root.mkdir(parents=True)
        (self.root / "docs/plan.md").write_text("# Plan", encoding="utf-8")
        for home, want in ((root, root), (self.root, self.root)):
            self.assertEqual(checker.link_tree(home), want)
        (self.root / "Cargo.toml").write_text("", encoding="utf-8")
        self.assertEqual(checker.link_tree(root), self.root)
        readme = root / "README.md"
        self.assertTrue(checker.check_target(readme, "../plan.md#plan", checker.link_tree(root)))
        for target in ("../../../out.md", "../plan.md#gone", "../missing.md"):
            with self.subTest(target=target), self.assertRaises(ValueError):
                checker.check_target(readme, target, checker.link_tree(root))

    def test_registry_requires_whole_extension(self):
        paths = [self.root / "designs" / name for name in (
            "m7-plan.md", "m7-acceptance.md", "m7-architecture.md",
            "subsystems/03-living-world/m7-d25-worldsim-governor-platform.md")]
        self.readme.write_text("", encoding="utf-8")
        registry = " ".join(checker.H1_EXP_REQUIRED_EXTS)
        for path in paths:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(registry, encoding="utf-8")
        with patch.object(checker, "ROOT", self.root), redirect_stdout(StringIO()) as out:
            self.assertEqual(checker.main([]), 0)
            paths[0].write_text(registry.replace(".seff", ".seffects"), encoding="utf-8")
            self.assertEqual(checker.main([]), 1)
            self.assertIn("extension .seff", out.getvalue())


if __name__ == "__main__":
    unittest.main()
