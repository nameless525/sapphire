#!/usr/bin/env python3
"""Check local M7 Markdown links, anchors, line ranges, pipe tables, and hygiene offline.

Run from anywhere with Python 3.9+ (stdlib only). External URLs are never fetched.
Returns 1 on any broken link, duplicate anchor, malformed table, or cruft/terminology violation.
"""
import argparse
from bisect import bisect_right
from functools import lru_cache
from html import unescape
from html.parser import HTMLParser
import os
from pathlib import Path
import re
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[2]
FENCE = re.compile(r"^ {0,3}(~{3,}|`{3,})(.*)$")
CODE = re.compile(r"(?<!`)(`+)(?!`)(.+?)(?<!`)\1(?!`)", re.S)
TITLE_MARKUP = re.compile(CODE.pattern + r"|<[^>]*>|(?<!\w)(_{1,2})(?=\S)(.+?)(?<=\S)\3(?!\w)")
TITLE_LINK = re.compile(r"\[([^\]]+)\]\([^)]+\)")
SLUG_STRIP = re.compile(r"[^\w -]")
TAG = re.compile(r"<[\w:-]+\s+[^>]+>")
ATTR = re.compile(r"""\s(id|href|src)\s*=\s*(?:(["'])(.*?)\2|([^\s"'<>=`]+))""", re.I)
HEADING = re.compile(r"^ {0,3}#{1,6}\s+(.+?)\s*#*\s*$")
DEFINITION = re.compile(r"^ {0,3}\[([^\]]+)\]:\s*(?:<([^>]+)>|([^<\s]\S*))")
REFERENCE = re.compile(r"(?<!\\)\[([^\[\]]+)\]\[([^\[\]]*)\]")
LINK_END = re.compile(r"""(?:\s+(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\((?:\\.|[^)\\])*\)))?\s*\)""")
LINK_TOKEN = re.compile(r"\\.|[\[\]]")
LINK_UNESCAPE = re.compile(r"\\([() ])")
DEST_SCAN = re.compile(r"\\.|[()\s]")
AUTOLINK = re.compile(r"<(https?://[^<>\s]+)>", re.I)
LINES = re.compile(r"L([0-9]+)(?:-L?([0-9]+))?")
BAD_ESCAPE = re.compile(r"%(?![0-9A-Fa-f]{2})")
CONTROL_CHAR = re.compile(r"[\x00-\x1f]")
EXT_TOKEN = re.compile(r"\.\w+")
HTML_DECL = re.compile(r"<![A-Z]")
SEPARATOR = re.compile(r":?-+:?")
HTML_RAW = re.compile(r"<(pre|script|style|textarea)(?=\s|>|$)", re.I)
HTML_BLOCK = re.compile(
    r"</?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|"
    r"dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset|"
    r"h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|nav|noframes|ol|"
    r"optgroup|option|p|param|search|section|source|summary|table|tbody|td|tfoot|th|thead|"
    r"title|tr|track|ul)(?=\s|/?>|$)", re.I)
HTML_STANDALONE = re.compile(r"</?[a-zA-Z][\w-]*(?:\s+[^<>]*)?/?>\s*$")
BLOCK_LINE = re.compile(r"^ {0,3}(?:\||#{1,6}(?:\s|$))")
ITEM = re.compile(r"^\s*(?:[-*+]|\d{1,9}[.)])\s+")
DEFINITION_START = re.compile(r"^ {0,3}\[[^\]]+\]:")

# Canonical 33-rule hygiene and regression ban-list (H01–H33).
FORBIDDEN_PATTERNS = [
    # H01: Process/pass chronology & scratch bug IDs (case-sensitive preserves 'single-pass 2-MRT').
    (
        re.compile(r"\b(?:Pass\s+(?:[0-9]|[1-9][0-9]|100)|pass(?:0?[0-9]|[1-9][0-9]|100)\.md|P(?:[1-9][0-9])-(?:BUG|FIX|CAL)(?:-[0-9a-z]+)?)\b"),
        "H01: process pass chronology or scratch bug ID cruft",
    ),
    # H02: Epoch chronology cruft (case-sensitive preserves WorldForge Epoch A/B/C).
    (
        re.compile(r"\b(?:Epoch\s+(?:[1-9]|10)|epoch(?:0?[1-9]|10)(?:\.md)?)\b"),
        "H02: process epoch chronology cruft",
    ),
    # H03: OPT-*, Bundle 3/4, Ruling N, ordinal review cruft (preserves opt-in / opt-out).
    (
        re.compile(r"\b(?:OPT-[A-Z0-9-]+|Bundle\s+[34]|Ruling\s+[0-9]+)\b|\b(?:[Ss]econd|[Tt]hird|[Ff]ourth|[Ff]ifth|[Ss]ixth|[Ss]eventh)\s+(?:pass|review)\b"),
        "H03: review pass/bundle/ruling/OPT chronology cruft",
    ),
    # H04: Deleted draft/archive/review links.
    (
        re.compile(
            r"m7-pass[0-9]+|m7-review|ruling39|ruling40|0521e81|m7-plan-draft\.md|"
            r"m7-reconciliation(?:-jolt)?\.md|m7-verification\.md|m7-execution\.md|"
            r"m7-experiments\.md|m7-plan-jolt-integrated\.md|\.\./reports/|\.\./research_notes/",
            re.I,
        ),
        "H04: reference to deleted/consolidated legacy document",
    ),
    # H05: AI model names (allows RFC 6716 Opus and mistral.rs).
    (
        re.compile(
            r"\b(?:Claude(?:\s+(?:Opus|Sonnet|Haiku))?|Opus\s+[34](?:\.\d+)?|Sonnet\s+[34](?:\.\d+)?|"
            r"Haiku\s+[34](?:\.\d+)?|Gemini(?:\s+[123](?:\.\d+)?)?|ChatGPT|GPT(?:-[345o][A-Za-z0-9.-]*)?|"
            r"o[134]-(?:mini|pro)|DeepSeek|Qwen|Mistral(?!\.rs)|Grok|Astra|Copilot)\b",
            re.I,
        ),
        "H05: AI/model attribution cruft (RFC 6716 Opus and mistral.rs are permitted)",
    ),
    # H06: Capitalized Neon attribution cruft.
    (re.compile(r"\bNeon\b"), "H06: capitalized Neon attribution cruft (use ASIMD)"),
    # H07: NEON / ARM NEON / AArch64 NEON.
    (re.compile(r"\b(?:ARM(?:64)?[\s-]+NEON|AArch64[\s-]+NEON|NEON)\b"), "H07: forbidden ARM NEON term (use ASIMD)"),
    # H08: toon / cel-toon.
    (re.compile(r"\btoon\b", re.I), "H08: forbidden term 'toon' (use 'anime-aesthetic' / 'anime shading')"),
    # H09: Kaiser & beta = 5.6 (use M=7 Ord-15 Elliptic HIIR -88.03 dB and 4-Term Blackman-Nuttall 3:2 Q15 FIR -92.02 dB).
    (
        re.compile(r"(?<!than\s)\bKaiser\b|(?:β|beta)\s*=\s*5\.6\b", re.I),
        "H09: retired Kaiser / beta = 5.6 FIR (use M=7 Ord-15 Elliptic HIIR -88.03 dB and 4-Term Blackman-Nuttall 3:2 Q15 FIR -92.02 dB)",
    ),
    # H10: Retired ruzstd / rust-zstd.
    (re.compile(r"\b(?:ruzstd|rust-zstd)\b", re.I), "H10: retired ruzstd / phantom rust-zstd (use live M6 zstd 0.14.3 / libzstd 1.5.7)"),
    # H11: Bare -fp-contract=off.
    (
        re.compile(r"(?<!llvm-args=)(?<!-f)-fp-contract=off"),
        "H11: bare -fp-contract=off is invalid for rustc (use -C llvm-args=-fp-contract=off for Rust or -ffp-contract=off for C/C++)",
    ),
    # H12: Non-commercial STBN & C++ XGrammar.
    (
        re.compile(r"NVIDIA-RTX/STBN|\bXGrammar\b", re.I),
        "H12: non-commercial NVIDIA STBN or C++ XGrammar dependency",
    ),
    # H13: Retired DesktopStandard & Dl2LaneProfileB.
    (
        re.compile(r"\bDesktopStandard\b|\bDl2LaneProfileB\b"),
        "H13: retired profile name (use MobileCompact and DesktopAAA only)",
    ),
    # H14: Phantom Session Scratch arena.
    (re.compile(r"\bSession\s+Scratch\b", re.I), "H14: phantom 'Session Scratch' arena (Pr2RamDeltaRing v3 lives in Pool 5 WorldSimArena)"),
    # H15: Nonexistent stage.actor namespace.
    (re.compile(r"\bstage\.actor\b", re.I), "H15: nonexistent stage.actor namespace (use stage.anim)"),
    # H16: Custom Jolt cNumSplits = 4 patch.
    (re.compile(r"\bcNumSplits\s*=\s*4\b"), "H16: custom Jolt cNumSplits = 4 patch (use stock cNumSplits = 32, 0 extra patches)"),
    # H17: Unsafe null-page Wasm ABI region.
    (re.compile(r"\b0x0000\.\.=?0x2000\b", re.I), "H17: unsafe null-page Wasm ABI 0x0000..0x2000 (use pinned 0x1000..0x3000)"),
    # H18: Stale WorldHostAbi / SapphireHostApi v1/v2/v3.
    (
        re.compile(r"\b(?:WorldHostAbi|SapphireHostApi)\s+v(?:1(?:\.0)?|2(?:\.[01])?|3(?:\.0)?)\b|\b10-namespace\s+`?WorldHostAbi\b", re.I),
        "H18: stale WorldHostAbi / SapphireHostApi version (use the api_version in luau_api_idl.toml)",
    ),
    # H19: Colliding open M6 gap AssetKind 43..=63 (permits range literal Kind 43..=63 and live M6 Kind 1..=42).
    (
        re.compile(r"\b(?:Asset)?Kind(?:\s+|\s*[:=]\s*)`?(?!43\.\.=63\b)(?:4[3-9]|5[0-9]|6[0-3])\b"),
        "H19: colliding open M6 gap AssetKind 43..=63 (use live M6 1..=42, M7 Expansion 64..=82, Core-M7 83..=98, or SRDL sidecar)",
    ),
    # H20: Unsound WebGPU vertex formats, Send+Sync PhantomData, i32 origin, fixed array.
    (
        re.compile(
            r"\bSnorm16x3\b|\bSnorm16x4\b[^\n.]{0,30}oct16|PhantomData<&'arb mut ArbContext>|"
            r"world_birth_origin_min\s*:\s*i32|ancient_epoch_hi\s*:\s*&'a\s*\[u8;\s*25_600\]",
            re.I,
        ),
        "H20: unsound Snorm16x3/Snorm16x4 oct16, SO6 PhantomData, i32 origin, or hardcoded 25,600 array",
    ),
    # H21: Zero-Console Lock (strictly Desktop + Mobile only; preserves verb "Switch...").
    (
        re.compile(
            r"\b(?:PS[45]|PlayStation(?:\s*[45])?|Xbox(?:\s+(?:One|Series|XR|Live))?|"
            r"GDK|XDK|AGC|GNM|GNMX|LibSce|NVN|Lotcheck|TRC|Prospero|Scarlett|Orbis|Durango|"
            r"DualSense|DualShock|Joy-?Con|"
            r"Nintendo(?:\s+Switch(?:\s*2)?)?|Switch\s+(?:2|SDK|RHI|port|target|tier|console|cert|build|NVN))\b|"
            r"/\s*Switch\b|\bSwitch\s*/"
        ),
        "H21: zero-console scope violation (strictly Desktop + Mobile only; use neutral HID ABXY / Cross-Circle / BAYX / KB+M)",
    ),
    # H22: Superseded M6 commit pin d2665400f.
    (re.compile(r"\bd266540[0-9a-f]{0,33}\b"), "H22: stale M6 commit pin d2665400f (use the historical pin bed1a153d or the reviewed revision)"),
    # H23: Stale scan.rs v2/v3/v4, .sscript v3, .sloc v2.
    (
        re.compile(r"\bscan\.rs`?\s+v[234]\b|(?<!\w)\.sscript`?\s+v3\b|(?<!\w)\.sloc`?\s+v2\b", re.I),
        "H23: stale asset/scanner version (use scan.rs v5, .sscript v5, .sloc v3.1)",
    ),
    # H24: Stale PSO counts 88 (93 ext) / 79 / 58 / 36 and undercounted 60 (63 ext) / 53 / 38 / 26.
    (
        re.compile(
            r"\b88`?\s*\(`?93(?:\s*ext)?`?\)\s*/\s*`?79`?\s*/\s*`?58`?\s*/\s*`?36\b|"
            r"\b60`?\s*(?:\(`?63(?:\s*ext)?`?\)\s*)?/\s*`?53`?\s*/\s*`?38`?\s*/\s*`?26\b"
        ),
        "H24: stale closed-set shipping PSO count 88(93)/79/58/36 or 60(63)/53/38/26 (use Uber-PSO 45 (51 ext) / 41 / 35 / 30; reconciled 89 (92 ext) / 82 / 65 / 49)",
    ),
    # H25: Superseded dependency forecasts or early-interface totals.
    (
        re.compile(
            r"\b(?:80\.[05]|100\.5|113\.5|114\.0|121\.0|135\.5|145\.5|147\.5|246\.0)`?\s*d(?:ays?)?\b|"
            r"\b(?:16\.(?:00|10)|20\.10|22\.70|22\.80|24\.20|27\.10|29\.10|29\.50|49\.20)`?\s*(?:(?-i:w)|weeks?)\b|"
            r"\b(?:(?:80(?:\.0)?|100\.5|113\.5|114(?:\.0)?|121(?:\.0)?|135\.5|145\.5|147\.5)[-‐‑–]day|"
            r"(?:16(?:\.00)?|20\.10|22\.70|22\.80|24\.20|27\.10|29\.10|29\.50)[-‐‑–]week)`?\s+(?:dependency|critical)\b|"
            r"\b`?55`?\s+early\s+interfaces\b", re.I,
        ),
        "H25: stale global critical path or early-interface count (copy the values printed by m7.py)",
    ),
    # H26: Stale pre-consolidation Pool 5 totals 976.0 KiB / 61/244 / 8,336.0 KiB / 521/1,536.
    (
        re.compile(r"\b976\.0`?\s*KiB\b|\b61\s*/\s*244\b|\b8,336\.0`?\s*KiB\b|\b521\s*/\s*1,536\b", re.I),
        "H26: stale Pool 5 footprint (use 688.0 KiB [43/244p] ML / 5,568.0 KiB [348/1,536p] DA / 7,744.0 KiB [484p] UC)",
    ),
    # H27: Stale Audio SPSC 1,056.0 KiB / 2.49 us / 48-62 us SILK / 144.0 KiB NetRollbackRingV2.
    (
        re.compile(
            r"\b1,056\.0`?\s*KiB\b|\b2\.49`?\s*µs\b|\b48[–-]62`?\s*µs\b|"
            r"\b144\.0`?\s*KiB`?\s*(?:\(`?9`?p\)|`?NetRollbackRingV2)|\bNetRollbackRingV2\b",
            re.I,
        ),
        "H27: stale Audio/SILK/co-op ring metric (use 768.0 KiB SPSC, 1.07–1.37 us quantum, 22.2–29.6 us SILK, 96.0 KiB NetRollbackRingV3)",
    ),
    # H28: Stale 0.750 MiB ML ModSandboxArena.
    (
        re.compile(
            r"\bModSandboxArena\b[^\n.;]{0,35}\b0\.750?`?\s*MiB\b|"
            r"\b0\.750?`?\s*MiB\b[^\n.;]{0,35}\bModSandboxArena\b",
            re.I,
        ),
        "H28: stale 0.750 MiB ML ModSandboxArena (use 0.500 MiB [32p = 524,288 B])",
    ),
    # H29: Colliding Group 0 O8=@23 / O6=@24 bindings.
    (
        re.compile(r"\b(?:O8[^\n]{0,20}@(?:binding\()?23\b|O6[^\n]{0,20}@(?:binding\()?24\b)", re.I),
        "H29: colliding Group 0 O8=@23 / O6=@24 binding (live M6 owns @23/@24; use O8=@30 and O6=@31)",
    ),
    # H30: Pruned micro-hack exclusion guard.
    (
        re.compile(
            r"\b(?:VertexDeformMl24|MorphDelta2B|MorphRomBank|T-MAC-3|K02b|"
            r"cs_skin_fast_1b2b|PALETTE_SCALE_16|subgroupShuffleXor|UMONITOR|UMWAIT|WFET|"
            r"Ws1CallerShadowSlot|pageSizeShift|SZR-512)\b"
        ),
        "H30: pruned micro-hack identifier (use VertexDeformMl32, RomFacialMorphSlab, 3-mode CompactBone16, portable L34, ISB/YIELD/PAUSE, 4 KiB Luau pages, unified SZV-512)",
    ),
    # H31: Retired ALT / Cut-Alt / 2x-scaled ALT stopping bug.
    (
        re.compile(r"\b(?:top_f_cost\s*\+\s*top_r_cost\s*>\s*mu_cost|Cut-Alt|4-LM\s+ALT)\b"),
        "H31: retired ALT / Cut-Alt routing (use Sapphire-HHL/DCO + K_dec-Portal)",
    ),
    # H32: Direct L4 mutation from stage.narrative skip.
    (
        re.compile(
            r"stage\.narrative\.(?:request_line_skip|skip_current_line)[^\n]{0,60}(?<!zero\s)(?<!no\s)(?<!without\s)(?<!never\s)\b(?:direct(?:ly)?\s+(?:L4|mutat|advanc)|mutat(?:e|es|ing)\s+L4)|"
            r"(?<!zero\s)(?<!no\s)(?<!without\s)(?<!never\s)\b(?:direct(?:ly)?\s+(?:L4|mutat|advanc)|mutat(?:e|es|ing)\s+L4)[^\n]{0,60}stage\.narrative\.(?:request_line_skip|skip_current_line)",
            re.I,
        ),
        "H32: Stage.narrative.request_line_skip / skip_current_line direct L4 mutation violates G5/G8 (must emit deterministic InputOrigin::StageScript TickInput)",
    ),
    # H33: Digests that a kernel change has retired. Add the old one here when m7_core_truth.CORE changes.
    (
        re.compile(
            r"0x(?:db8695e48d416af9|59bca4037565b13c|70ad56d6192e1323|576923447d3feb13|"
            r"5daccd29b3620a5e|a386de9d007a9f7a|e970b4545a0a6598|e0e5581d7cd2ab9f|"
            r"6e0329c810fb23fd|f1f6fa25f9bdf41b|2de2a6118351712d|"
            r"d181e9c234f4b3ef|399ff8e8c4d33be9|dc582f768eac09d7|"
            r"77be2420bcaa7c7e|f92ce84f9abda5c5)"
        ),
        "H33: retired native suite digest (use m7_core_truth.CORE)",
    ),
]

# One of these substrings must occur in every match of the corresponding
# regex. They only reject impossible candidates. New rules default to a full
# search. Keep new alternatives covered in test_m7_links.py.
_REQUIRED_LITERALS = {
    "H01": "Pass pass -BUG -FIX -CAL",
    "H02": "Epoch epoch",
    "H03": "OPT- Bundle Ruling pass review",
    "H04": ("m7-pass m7-review ruling39 ruling40 0521e81 m7-plan-draft m7-reconciliation "
            "m7-verification m7-execution m7-experiments m7-plan-jolt ../reports/ ../research_notes/"),
    "H05": "claude opus sonnet haiku gemini gpt o1- o3- o4- deepseek qwen mistral grok astra copilot",
    "H06": "Neon",
    "H07": "NEON",
    "H08": "toon",
    "H09": "kaiser 5.6",
    "H10": "ruzstd rust-zstd",
    "H11": "-fp-contract=off",
    "H12": "nvidia-rtx/stbn xgrammar",
    "H13": "DesktopStandard Dl2LaneProfileB",
    "H14": "scratch",
    "H15": "stage.actor",
    "H16": "cNumSplits",
    "H17": "0x0000",
    "H18": "worldhostabi sapphirehostapi",
    "H19": "Kind",
    "H20": "snorm16x3 snorm16x4 phantomdata world_birth_origin_min ancient_epoch_hi",
    "H21": ("PS4 PS5 PlayStation Xbox GDK XDK AGC GNM LibSce NVN Lotcheck TRC Prospero Scarlett "
            "Orbis Durango DualSense DualShock JoyCon Joy-Con Nintendo Switch"),
    "H22": "d266540",
    "H23": "scan.rs .sscript .sloc",
    "H24": "93 63 53",
    "H25": "80 100.5 113.5 114 121 135.5 145.5 147.5 16 20.10 22.70 22.80 24.20 27.10 29.10 29.50 246.0 49.20 interfaces",
    "H26": "976.0 244 8,336.0 521",
    "H27": "1,056.0 2.49 48-62 48–62 144.0 netrollbackringv2",
    "H28": "0.75",
    "H29": "@",
    "H30": ("VertexDeformMl24 MorphDelta2B MorphRomBank T-MAC-3 K02b cs_skin_fast_1b2b PALETTE_SCALE_16 "
            "subgroupShuffleXor UMONITOR UMWAIT WFET Ws1CallerShadowSlot pageSizeShift SZR-512"),
    "H31": "top_f_cost Cut-Alt 4-LM",
    "H32": "stage.narrative.",
    "H33": ("0xdb8695e48d416af9 0x59bca4037565b13c 0x70ad56d6192e1323 0x576923447d3feb13 "
            "0x5daccd29b3620a5e 0xa386de9d007a9f7a 0xe970b4545a0a6598 0xe0e5581d7cd2ab9f "
            "0x6e0329c810fb23fd 0xf1f6fa25f9bdf41b 0x2de2a6118351712d "
            "0xd181e9c234f4b3ef 0x399ff8e8c4d33be9 0xdc582f768eac09d7 "
            "0x77be2420bcaa7c7e 0xf92ce84f9abda5c5"),
}

_PEER = re.compile(r"\bonly\b[^.\n]{0,40}`?sapphire_anim\s*(?:->|→)\s*sapphire_body_pose`?", re.I)

# Complete 90-extension collision-free registry: 77 packed AssetKind (1..=42, 64..=98) + 13 non-pack extensions.
M6_PACKED_EXTS = (
    ".smesh", ".ktx2", ".smat", ".srig", ".sprobe", ".sskel", ".sclip", ".scol",
    ".ssound", ".scue", ".smoves", ".sgraph", ".szone", ".sloc", ".sfont", ".sfontc",
    ".snav", ".stimeline", ".sui", ".sencounter", ".sscript", ".sdialogue", ".senemy", ".sscore",
    ".svoice", ".smip", ".sreflect", ".splayable", ".smotion", ".sambient", ".smix", ".seffects",
    ".ssheet", ".sfoliage", ".sscatter", ".swater", ".svariant", ".sterrain", ".sterrainlayers", ".sragdoll",
    ".sshelter", ".sambience",
)
M7_EXP_EXTS = (
    ".seff", ".sobj", ".sdoc", ".sbio", ".mstamp", ".sprog", ".sdisc", ".sstory",
    ".smorph", ".smod", ".suitheme", ".scarto", ".slife", ".scult", ".sclin",
    ".squest", ".sloot", ".scontraption", ".sapphireugc",
)
M7_CORE_EXTS = (
    ".sphysique", ".sinteract", ".sactorscene", ".ssoft", ".spcol", ".sdestruct", ".stet", ".icell",
    ".sheight", ".spolicy", ".schar", ".wtopo", ".srag", ".sretarget", ".sbonesdf", ".sprefab",
)
NON_PACK_EXTS = (
    ".spack", ".smanifest", ".sav", ".srdelta", ".swb", ".ptrhash", ".spso",
    ".srepro", ".sminrepro", ".simport", ".sterrain_edit", ".sapphireworld", ".sscript.dbg",
)
H1_EXTS = M6_PACKED_EXTS + M7_EXP_EXTS + M7_CORE_EXTS + NON_PACK_EXTS
H1_EXP_REQUIRED_EXTS = M7_EXP_EXTS + (".srdelta",)
if not (len(M6_PACKED_EXTS) == 42 and len(M7_EXP_EXTS) == 19 and len(M7_CORE_EXTS) == 16 and len(NON_PACK_EXTS) == 13):
    raise RuntimeError("Extension registry tier counts violated")
if not (len(H1_EXTS) == len(set(H1_EXTS)) == 90):
    raise RuntimeError("Extension registry collision or count mismatch (expected 90 unique extensions)")


def source_files(root):
    canonical = root.resolve()
    for path in (root / "README.md", *sorted((root / "designs").rglob("*.md"))):
        if not path.resolve().is_relative_to(canonical) or not path.is_file():
            raise ValueError(f"Missing or unsafe Markdown source {path}")
        yield path


def _html_end(text, paragraph):
    """GFM HTML blocks end at a delimiter or (for ordinary tags) the next blank line."""
    raw = HTML_RAW.match(text)
    if raw:
        return f"</{raw[1].lower()}>"
    if text.startswith("<?"):
        return "?>"
    if text.startswith("<![CDATA["):
        return "]]>"
    if HTML_DECL.match(text):
        return ">"
    if HTML_BLOCK.match(text) or (not paragraph and HTML_STANDALONE.fullmatch(text)):
        return ""
    return None


class _HTMLTags(HTMLParser):
    """Keep real tags by source line, excluding comments and literal script bodies."""
    CDATA_CONTENT_ELEMENTS = ("script", "style", "textarea")

    def __init__(self, lines):
        super().__init__()
        self.rows = [""] * len(lines)
        try:
            self.feed("\n".join(lines))
            self.close()
        except AssertionError as exc:  # HTMLParser rejects malformed declarations.
            raise ValueError(f"malformed HTML block: {exc}") from None

    def handle_starttag(self, tag, attrs):
        if any(key in ("href", "src", "id") for key, _ in attrs):
            self.rows[self.getpos()[0] - 1] += self.get_starttag_text().replace("\n", " ")


def prose_lines(source, *, code_blocks=None):
    """Mask non-Markdown blocks in place, retaining real HTML links and explicit IDs."""
    if "\r" in source:
        source = source.replace("\r\n", "\n").replace("\r", "\n")
    result, fence, comment = [], None, None
    html_end, paragraph = None, False
    lines = source.split("\n")[:line_count(source)]
    n_lines = len(lines)
    append = result.append
    fence_match = FENCE.match
    for text in lines:
        if not fence and not comment:
            if html_end is None:
                if not text:
                    append("")
                    paragraph = False
                    continue
                c0 = text[0]
                if c0 == " " or c0 == "\t":
                    stripped = text.lstrip(" \t")
                    if not paragraph and (text.startswith("    ") or text.lstrip(" ").startswith("\t")):
                        append("")
                        continue
                    if stripped.startswith("<") and len(text) - len(stripped) <= 3:
                        html_end = _html_end(stripped, paragraph)
                        html_start = len(result)
                else:
                    stripped = text
                    if c0 == "<":
                        html_end = _html_end(stripped, paragraph)
                        html_start = len(result)
            else:
                stripped = text.lstrip(" \t")
            if html_end is not None:
                append(text)
                done = html_end in text.lower() if html_end else not stripped
                if done or len(result) == n_lines:
                    if html_end in (">", "?>", "]]>"):
                        result[html_start:] = [""] * (len(result) - html_start)
                    else:
                        result[html_start:] = _HTMLTags(result[html_start:]).rows
                    html_end = None
                paragraph = False
                continue
        else:
            stripped = text.lstrip(" ")
        if fence:
            marker = fence_match(text) if (stripped and stripped[0] in ("`", "~")) else None
            if marker and marker[1].startswith(fence) and not marker[2].strip():
                if code_blocks is not None:
                    body = "".join(line + "\n" for line in lines[opening:len(result)])
                    code_blocks.append((language, body))
                fence = None
            text = ""
        elif not comment and stripped and stripped[0] in ("`", "~"):
            marker = fence_match(text)
            if marker and not (marker[1].startswith("`") and "`" in marker[2]):
                opening = len(result) + 1
                language = (marker[2].split(maxsplit=1) or [""])[0]
                fence, text = marker[1], ""
            elif "<!--" in text:
                start = without_code(text).find("<!--")
                while start >= 0:
                    end = text.find("-->", start + 4)
                    if end < 0:
                        comment = len(result) + 1
                        text = text[:start]
                        break
                    text = text[:start] + " " * (end + 3 - start) + text[end + 3:]
                    start = without_code(text).find("<!--", end + 3)
        elif comment or "<!--" in text:
            start = 0 if comment else without_code(text).find("<!--")
            while start >= 0:
                end = text.find("-->", start if comment else start + 4)
                if end < 0:
                    comment = comment or len(result) + 1
                    text = text[:start]
                    break
                comment = None
                text = text[:start] + " " * (end + 3 - start) + text[end + 3:]
                start = without_code(text).find("<!--", end + 3)
        append(text)
        if not text:
            paragraph = False
        else:
            s = text.lstrip(" ")
            if not s or not s.strip():
                paragraph = False
            elif len(text) - len(s) <= 3 and (s[0] == "|" or (s[0] == "#" and BLOCK_LINE.match(text))):
                paragraph = False
            else:
                paragraph = True
    if fence:
        raise ValueError(f"unclosed fence at line {opening}")
    if comment:
        raise ValueError(f"unclosed HTML comment at line {comment}")
    return result


@lru_cache(None)
def prose(path):
    return prose_lines(path.read_text(encoding="utf-8"))


def without_code(text):
    if "`" not in text:
        return text
    if "``" not in text:
        parts = text.split("`")
        n = len(parts)
        if n < 3:
            return text
        # Replace each paired `...` span with spaces of equal length; keep trailing unpaired `.
        out = [parts[0]]
        limit = n - 1 if (n & 1) else n - 2
        for i in range(1, limit, 2):
            out.append(" " * (len(parts[i]) + 2))
            out.append(parts[i + 1])
        if not (n & 1):
            out.append("`")
            out.append(parts[-1])
        return "".join(out)
    return CODE.sub(lambda m: " " * len(m[0]), text)


def link_blocks(lines):
    """Join soft wraps without crossing paragraph, heading, table or list boundaries."""
    pending = []
    for number, line in enumerate(lines, 1):
        standalone = not line.strip() or BLOCK_LINE.match(line)
        if pending and (standalone or ITEM.match(line) or DEFINITION_START.match(line)):
            yield number - len(pending), "\n".join(pending)
            pending.clear()
        if standalone:
            if line:
                yield number, line
        else:
            pending.append(line)
    if pending:
        yield number + 1 - len(pending), "\n".join(pending)


def attributes(text):
    for tag in TAG.finditer(text):
        for attr in ATTR.finditer(tag[0]):
            yield tag.start(), attr[1].lower(), attr[3] if attr[2] else attr[4]


def _anchors_from_blocks(blocks):
    """Explicit HTML IDs plus GitHub-style heading slugs from precomputed link blocks."""
    names, headings, repeated = {}, set(), []
    for number, line in blocks:
        if "<" in line and ">" in line and "=" in line and ("id" in line or "ID" in line or "Id" in line):
            for offset, attr, value in attributes(without_code(line)):
                if attr == "id":
                    origin = number + line.count("\n", 0, offset)
                    key = unescape(value)
                    if key in names:
                        repeated.append((origin, f"duplicate id {key!r}, first at line {names[key]}"))
                    names[key] = origin
        if "#" in line[:4]:
            heading = HEADING.match(line)
            if heading:
                title = TITLE_LINK.sub(r"\1", heading[1])
                # Code spans render generic type names such as Vec<T> literally;
                # HTML tags and _word_ / __word__ emphasis delimiters are stripped.
                title = TITLE_MARKUP.sub(lambda m: m[2] if m[2] is not None else (m[4] or ""), title)
                base = SLUG_STRIP.sub("", unescape(title).lower()).replace(" ", "-")
                key, suffix = base, 0
                while key in headings:
                    suffix += 1
                    key = f"{base}-{suffix}"
                if key in names:
                    repeated.append((number, f"duplicate id {key!r}, first at line {names[key]}"))
                headings.add(key)
                names[key] = number
    return names, repeated


@lru_cache(None)
def anchors(path):
    """Explicit HTML IDs plus GitHub-style heading slugs."""
    return _anchors_from_blocks(link_blocks(prose(path)))


def located_links(number, line):
    """Yield (source line, destination) for each link in a possibly wrapped block."""
    has_angle = "<" in line and ">" in line
    if "](" not in line and "]:" not in line and not has_angle:
        return
    safe = without_code(line)
    has_nl = "\n" in line
    definition = DEFINITION.match(safe) if "]:" in safe else None
    if definition:
        yield number, definition[2] or definition[3]
    if has_angle and "<" in safe and ">" in safe:
        if "=" in safe:
            for offset, attr, value in attributes(safe):
                if attr != "id":
                    yield (number + line.count("\n", 0, offset) if has_nl else number), value
        if "://" in safe:
            for url in AUTOLINK.finditer(safe):
                if definition and url.start() < definition.end():
                    continue
                if not safe[:url.start()].rstrip().endswith("]("):
                    yield (number + line.count("\n", 0, url.start()) if has_nl else number), url[1]
    if "](" not in safe:
        return
    labels, consumed = [], 0
    for token in LINK_TOKEN.finditer(safe):
        if token.start() < consumed:
            continue
        tok = token[0]
        if tok == "[":
            labels.append(token.start())
            continue
        if tok != "]" or not labels:
            continue
        label = labels.pop()
        if not safe.startswith("(", token.end()):
            continue
        start = token.end() + 1
        n_safe = len(safe)
        while start < n_safe and safe[start].isspace():
            start += 1
        origin = number + line.count("\n", 0, label) if has_nl else number
        if safe.startswith("<", start):
            end = safe.find(">", start)
            if end < 0 or "\n" in safe[start:end]:
                raise ValueError("unterminated angle-bracket destination")
            dest = line[start + 1:end]
            end += 1
        else:
            depth = 0
            end = None
            for scan in DEST_SCAN.finditer(safe, start):
                ch = scan[0]
                if len(ch) == 2:
                    continue
                if ch == "(":
                    depth += 1
                elif ch == ")" and depth:
                    depth -= 1
                else:
                    end = scan.start()
                    break
            if end is None:
                raise ValueError("unterminated link destination")
            raw_dest = line[start:end]
            dest = LINK_UNESCAPE.sub(r"\1", raw_dest) if "\\" in raw_dest else raw_dest
        closing = LINK_END.match(safe, end)
        if not closing:
            raise ValueError("malformed link title or missing closing parenthesis")
        consumed = closing.end()
        yield origin, dest


def links(line):
    for _, dest in located_links(1, line):
        yield dest


def _reference_errors_from_blocks(blocks):
    """Check explicit and collapsed references, including forward definitions."""
    refs, definitions = [], {}
    for number, line in blocks:
        if "]:" not in line and "][" not in line:
            continue
        safe = without_code(line)
        definition = DEFINITION.match(safe)
        if definition:
            key = " ".join(definition[1].casefold().split())
            if key in definitions:
                yield number, f"duplicate reference {key!r}, first at line {definitions[key]}"
            definitions[key] = number
        elif DEFINITION_START.match(safe):
            yield number, "malformed reference definition"
        for match in REFERENCE.finditer(safe):
            origin = number + line.count("\n", 0, match.start())
            refs.append((origin, " ".join((match[2] or match[1]).casefold().split())))
    for number, key in refs:
        if key not in definitions:
            yield number, f"undefined reference {key!r}"


def reference_errors(lines):
    """Check explicit and collapsed references, including forward definitions."""
    yield from _reference_errors_from_blocks(link_blocks(lines))


def line_count(source):
    """Git counts LF-delimited lines, including an unterminated final line."""
    lf = b"\n" if isinstance(source, bytes) else "\n"
    return source.count(lf) + int(bool(source) and not source.endswith(lf))


def link_tree(root):
    """Links may reach the engine's own documents where the kit sits in its repository, at docs/m7."""
    engine = root.parents[1] if root.parts[-2:] == ("docs", "m7") else root
    return engine if (engine / "Cargo.toml").is_file() else root


def _resolve_with_caches(path, root, root_resolved, dir_cache):
    target = path.resolve()
    if not target.is_relative_to(root_resolved):
        raise ValueError("target outside repository tree")
    # Case-insensitive development volumes otherwise accept links that
    # fail when the same tree is published or checked out on Linux.
    if target.exists():
        directory = str(root_resolved)
        for part in target.relative_to(root_resolved).parts:
            entries = dir_cache.get(directory)
            if entries is None:
                entries = frozenset(os.listdir(directory))
                dir_cache[directory] = entries
            if part not in entries:
                raise ValueError(f"incorrect path case at {part!r}")
            directory = os.path.join(directory, part)
    return target


def resolve_target(path, root):
    return _resolve_with_caches(path, root, root.resolve(), {})


def _make_resolver(root, *, file_status=None):
    root_resolved = root.resolve()
    root_str = str(root_resolved)
    root_prefix = root_str + os.sep
    dir_cache = {}
    scandir_cache = {}
    path_cache = {}

    def _scan(directory):
        entries = scandir_cache.get(directory)
        if entries is None:
            entries = {}
            try:
                with os.scandir(directory) as it:
                    for e in it:
                        is_link = e.is_symlink()
                        if is_link:
                            entries[e.name] = (False, False, True)
                        else:
                            entries[e.name] = (e.is_file(follow_symlinks=False),
                                               e.is_dir(follow_symlinks=False),
                                               False)
            except OSError:
                entries = None
            scandir_cache[directory] = entries
        return entries

    def resolve(path, _root):
        key = os.path.normpath(str(path))
        cached = path_cache.get(key)
        if cached is not None:
            if isinstance(cached, Exception):
                raise cached
            return cached
        # Fast lexical resolution via cached os.scandir when path stays inside
        # root_resolved and traverses no symlinks (avoids Path.resolve lstat chains).
        if key == root_str:
            resolved = root_resolved
            if file_status is not None:
                file_status[resolved] = (False, True)
            path_cache[key] = resolved
            return resolved
        if key.startswith(root_prefix):
            rel = key[len(root_prefix):]
            parts = rel.split(os.sep)
            cur = root_str
            fast_ok = True
            last_info = None
            for part in parts:
                entries = _scan(cur)
                if entries is None:
                    fast_ok = False
                    break
                info = entries.get(part)
                if info is None or info[2]:  # missing, wrong case, or symlink -> exact check
                    fast_ok = False
                    break
                last_info = info
                cur = cur + os.sep + part
            if fast_ok and last_info is not None:
                resolved = Path(cur)
                if file_status is not None:
                    file_status[resolved] = (last_info[0], last_info[1])
                path_cache[key] = resolved
                return resolved
        try:
            resolved = _resolve_with_caches(Path(key), _root, root_resolved, dir_cache)
        except ValueError as exc:
            path_cache[key] = exc
            raise
        path_cache[key] = resolved
        return resolved

    return resolve


def check_target(source, dest, root, *, resolve=resolve_target, line_counts=None, anchor_lookup=None,
                 file_status=None):
    """Return True for a valid checked local link, False for external URLs."""
    if "&" in dest:
        dest = unescape(dest)
    if dest.startswith(("https://", "http://")):
        rest = dest.split("://", 1)[1]
        host = rest.split("/", 1)[0].split("?", 1)[0].split("#", 1)[0]
        if not host or (any(c in host for c in ":@[]\t\r\n") and not urlsplit(dest).hostname):
            raise ValueError("missing URL hostname")
        return False
    # Fast path for common repo-relative links with no scheme/query/percent escapes.
    if ":" not in dest and "%" not in dest and "?" not in dest and not dest.startswith("//"):
        raw, _, fragment = dest.partition("#")
    else:
        parts = urlsplit(dest)
        if parts.scheme == "file" or len(parts.scheme) == 1:
            raise ValueError("local links must be repository-relative")
        if parts.scheme in ("http", "https") and not parts.hostname:
            raise ValueError("missing URL hostname")
        if parts.scheme or parts.netloc:
            return False
        if "%" in dest and BAD_ESCAPE.search(dest):
            raise ValueError("malformed percent escape")
        raw = unquote(parts.path, errors="strict") if "%" in parts.path else parts.path
        fragment = unquote(parts.fragment, errors="strict") if "%" in parts.fragment else parts.fragment
    if (raw.startswith("/") or "\\" in raw
            or (raw and not raw.isprintable() and CONTROL_CHAR.search(raw))
            or (fragment and not fragment.isprintable() and CONTROL_CHAR.search(fragment))):
        raise ValueError("invalid repository-relative link")
    if not raw and file_status is not None and source in file_status:
        target = source
    elif resolve is not resolve_target:
        target = resolve(os.path.join(str(source.parent), raw) if raw else source, root)
    else:
        target = resolve(source.parent / raw if raw else source, root)
    if file_status is not None:
        status = file_status.get(target)
        if status is None:
            status = (target.is_file(), target.is_dir())
            file_status[target] = status
        is_file, is_dir = status
    else:
        is_file, is_dir = target.is_file(), target.is_dir()
    if raw.endswith("/"):
        if not is_dir or fragment:
            raise ValueError("invalid directory link")
        return True
    if not is_file:
        raise ValueError("missing file")
    if not fragment:
        return True
    span = LINES.fullmatch(fragment)
    if span:
        lo, hi = int(span[1]), int(span[2] or span[1])
        if line_counts is not None:
            count = line_counts.get(target)
            if count is None:
                count = line_count(target.read_bytes())
                line_counts[target] = count
        else:
            count = line_count(target.read_bytes())
        if not 1 <= lo <= hi <= count:
            raise ValueError(f"line range outside 1–{count} or reversed")
    else:
        names = anchor_lookup(target) if anchor_lookup is not None else anchors(target)[0]
        if fragment not in names:
            raise ValueError(f"unknown fragment #{fragment}")
    return True


def split_table_cells(row):
    """Split a GFM table row on unescaped pipes (honoring escaped backslashes like \\\\|)."""
    if "\\" not in row:
        cells = row.split("|")[1:]
        if cells and not cells[-1].strip():
            cells.pop()
        return cells
    cells, buf, escaped = [], [], False
    for ch in row:
        if escaped:
            buf.append(ch)
            escaped = False
        elif ch == "\\":
            buf.append(ch)
            escaped = True
        elif ch == "|":
            cells.append("".join(buf))
            buf = []
        else:
            buf.append(ch)
    cells.append("".join(buf))
    cells = cells[1:]
    if cells and not cells[-1].strip():
        cells.pop()
    return cells


def _has_unbalanced_backticks(cell):
    """Return True if a GFM table cell has an unclosed inline-code backtick span (TBL guard)."""
    if "`" not in cell:
        return False
    if "\\" not in cell and "``" not in cell:
        return bool(cell.count("`") % 2)
    open_len = 0
    i, n = 0, len(cell)
    while i < n:
        ch = cell[i]
        if ch == "\\" and open_len == 0 and i + 1 < n:
            i += 2
            continue
        if ch == "`":
            j = i
            while j < n and cell[j] == "`":
                j += 1
            run = j - i
            if open_len == 0:
                open_len = run
            elif run == open_len:
                open_len = 0
            i = j
            continue
        i += 1
    return open_len != 0


def check_unescaped_table_pipes(lines):
    """GFM counts unescaped pipes even inside code spans (TBL structural + odd-backtick guard)."""
    width = None
    first = 0
    for number, text in enumerate(lines, 1):
        row = text.strip()
        if not row.startswith("|"):
            if width is not None and number == first + 1:
                yield first, "missing table separator"
            width = None
            continue
        cells = split_table_cells(row)
        if "`" in row and any(_has_unbalanced_backticks(cell) for cell in cells):
            yield number, "TBL: unbalanced inline backticks in table cell (likely unescaped '|' inside code span)"
        if width is None:
            width, first = len(cells), number
            continue
        if number == first + 1 and (not cells or not all(SEPARATOR.fullmatch(x.strip()) for x in cells)):
            yield number, "malformed table separator"
        if len(cells) != width:
            yield number, f"table has {len(cells)} cells, expected {width} from line {first}"
    if width is not None and number == first:
        yield first, "missing table separator"


table_errors = check_unescaped_table_pipes


def _fold(line):
    # Python re.I additionally matches both forms of Turkish I. Casefold
    # handles long s and the Kelvin sign. Always match the original line.
    return line.replace("İ", "i").replace("ı", "i").casefold()


_EXOTIC_BYTE_NEEDLES = (
    b"\r", b"\x0b", b"\x0c", b"\x1c", b"\x1d", b"\x1e",
    b"\xc2\x85", b"\xe2\x80\xa8", b"\xe2\x80\xa9",
    b"\xc4\xb0", b"\xc4\xb1", b"\xc5\xbf", b"\xe2\x84\xaa",
)
_PASS_NUM_RE = re.compile(rb"pass[0-9]")
_H02_WORDS = frozenset(
    [b"Epoch"]
    + [f"epoch{i}".encode() for i in range(1, 11)]
    + [f"epoch0{i}".encode() for i in range(1, 10)]
)
_ALNUM_TABLE = bytes(
    b if (48 <= b <= 57 or 65 <= b <= 90 or 97 <= b <= 122 or b == 95) else 32
    for b in range(256)
)
_ALNUM_LOWER_TABLE = bytes(
    (b + 32 if 65 <= b <= 90 else b) if (48 <= b <= 57 or 65 <= b <= 90 or 97 <= b <= 122 or b == 95) else 32
    for b in range(256)
)


def _has_exotic_bytes(raw_b):
    """Fast memchr-guarded check for any of _EXOTIC_BYTE_NEEDLES."""
    if (b"\r" in raw_b or b"\x0b" in raw_b or b"\x0c" in raw_b
            or b"\x1c" in raw_b or b"\x1d" in raw_b or b"\x1e" in raw_b):
        return True
    if b"\xc4" in raw_b and (b"\xc4\xb0" in raw_b or b"\xc4\xb1" in raw_b):
        return True
    if b"\xc5" in raw_b and b"\xc5\xbf" in raw_b:
        return True
    if b"\xc2" in raw_b and b"\xc2\x85" in raw_b:
        return True
    if b"\xe2" in raw_b and (b"\xe2\x80\xa8" in raw_b or b"\xe2\x80\xa9" in raw_b or b"\xe2\x84\xaa" in raw_b):
        return True
    return False

# Sound necessary token-set preconditions + narrow byte jump-triggers for H01–H32.
# Every match of H01–H32 in pure-ASCII/LF text MUST satisfy the corresponding
# condition AND contain at least one returned byte trigger on the matching line.
# Unknown or monkeypatched rules automatically fall back to exact line scanning.
_DEFAULT_FORBIDDEN_PATTERNS = tuple(FORBIDDEN_PATTERNS)
_DEFAULT_FORBIDDEN_SET = frozenset(_DEFAULT_FORBIDDEN_PATTERNS)

_H03_ORD = frozenset((b"second", b"third", b"fourth", b"fifth", b"sixth", b"seventh"))
_H03_NOUN = frozenset((b"pass", b"review"))
_H05_UNCOND = frozenset((b"claude", b"gemini", b"chatgpt", b"gpt", b"deepseek", b"qwen",
                          b"mistral", b"grok", b"astra", b"copilot"))
_H05_34 = frozenset((b"opus", b"sonnet", b"haiku"))
_H05_O = frozenset((b"o1", b"o3", b"o4"))
_H18_VERS = frozenset((b"v1", b"v2", b"v3", b"10"))
_H19_NUMS = frozenset(str(n).encode() for n in range(43, 64))
_H23_SCAN_VERS = frozenset((b"v2", b"v3", b"v4"))
_H21_WORDS = frozenset((b"PS4", b"PS5", b"PlayStation", b"PlayStation4", b"PlayStation5", b"Xbox",
                        b"GDK", b"XDK", b"AGC", b"GNM", b"GNMX", b"LibSce", b"NVN", b"Lotcheck", b"TRC",
                        b"Prospero", b"Scarlett", b"Orbis", b"Durango", b"DualSense", b"DualShock",
                        b"JoyCon", b"Joy", b"Nintendo", b"Switch"))
_H30_WORDS = frozenset((b"VertexDeformMl24", b"MorphDelta2B", b"MorphRomBank", b"MAC", b"K02b",
                        b"cs_skin_fast_1b2b", b"PALETTE_SCALE_16", b"subgroupShuffleXor",
                        b"UMONITOR", b"UMWAIT", b"WFET", b"Ws1CallerShadowSlot", b"pageSizeShift", b"SZR"))


# These rules also match a number glued to its unit, as in "80.5d", or a phrase
# whose words touch other word characters. Word sets would miss both, so look for
# the required literals themselves.
_SUBSTRING_RULES = frozenset("H04 H11 H12 H20 H24 H25 H26 H27 H32 H33".split())


def _rule_triggers(code, cs, ci, raw_b, raw_lo):
    """Return tuple of byte triggers to jump-scan (or () if impossible, None for full scan)."""
    if code in _SUBSTRING_RULES:
        hay = raw_b if code in ("H11", "H24", "H33") else raw_lo
        return tuple(lit.encode() for lit in _REQUIRED_LITERALS[code].split() if lit.encode() in hay)
    if code == "H01":
        out = []
        if b"Pass" in cs:
            out.append(b"Pass")
        if b"BUG" in cs and b"-BUG" in raw_b:
            out.append(b"-BUG")
        if b"FIX" in cs and b"-FIX" in raw_b:
            out.append(b"-FIX")
        if b"CAL" in cs and b"-CAL" in raw_b:
            out.append(b"-CAL")
        if b"md" in cs and b"pass" in raw_b and _PASS_NUM_RE.search(raw_b):
            out.append(b"pass")
        return tuple(out)
    if code == "H02":
        hit = cs & _H02_WORDS
        return tuple(hit) if hit else ()
    if code == "H03":
        out = []
        if b"OPT" in cs and b"OPT-" in raw_b:
            out.append(b"OPT-")
        if b"Bundle" in cs and (b"3" in cs or b"4" in cs):
            out.append(b"Bundle")
        if b"Ruling" in cs:
            out.append(b"Ruling")
        if not cs.isdisjoint(_H03_NOUN) and not ci.isdisjoint(_H03_ORD):
            for w in _H03_ORD & ci:
                if w in cs:
                    out.append(w)
                cap = w.capitalize()
                if cap in cs:
                    out.append(cap)
        return tuple(out)
    if code == "H05":
        out = list(ci & _H05_UNCOND)
        if b"3" in cs or b"4" in cs:
            out.extend(ci & _H05_34)
        for o_tok in ci & _H05_O:
            needle = o_tok + b"-"
            if needle in raw_lo:
                out.append(needle)
        return tuple(out)
    if code == "H06":
        return (b"Neon",) if b"Neon" in cs else ()
    if code == "H07":
        return (b"NEON",) if b"NEON" in cs else ()
    if code == "H08":
        return (b"toon",) if b"toon" in ci else ()
    if code == "H09":
        out = []
        if b"kaiser" in ci:
            out.append(b"kaiser")
        if b"5" in cs and b"6" in cs and b"5.6" in raw_b:
            out.append(b"5.6")
        return tuple(out)
    if code == "H10":
        out = []
        if b"ruzstd" in ci:
            out.append(b"ruzstd")
        if b"rust" in ci and b"zstd" in ci:
            out.append(b"rust-zstd")
        return tuple(out)
    if code == "H13":
        return tuple(w for w in (b"DesktopStandard", b"Dl2LaneProfileB") if w in cs)
    if code == "H14":
        return (b"scratch",) if (b"session" in ci and b"scratch" in ci) else ()
    if code == "H15":
        return (b"stage.actor",) if (b"stage" in ci and b"actor" in ci and b"stage.actor" in raw_lo) else ()
    if code == "H16":
        return (b"cNumSplits",) if (b"cNumSplits" in cs and b"4" in cs) else ()
    if code == "H17":
        return (b"0x0000",) if (b"0x0000" in ci and b"0x2000" in ci) else ()
    if code == "H18":
        if ci.isdisjoint(_H18_VERS):
            return ()
        return tuple(w for w in (b"worldhostabi", b"sapphirehostapi") if w in ci)
    if code == "H19":
        if cs.isdisjoint(_H19_NUMS):
            return ()
        return tuple(w for w in (b"Kind", b"AssetKind") if w in cs)
    if code == "H21":
        hit = cs & _H21_WORDS
        return tuple(hit) if hit else ()
    if code == "H22":
        return (b"d266540",) if b"d266540" in raw_b else ()
    if code == "H23":
        out = []
        if b"scan" in ci and b"rs" in ci and not ci.isdisjoint(_H23_SCAN_VERS) and b"scan.rs" in raw_lo:
            out.append(b"scan.rs")
        if b"sscript" in ci and b"v3" in ci and b".sscript" in raw_lo:
            out.append(b".sscript")
        if b"sloc" in ci and b"v2" in ci and b".sloc" in raw_lo:
            out.append(b".sloc")
        return tuple(out)
    if code == "H28":
        return (b"0.75",) if (b"modsandboxarena" in ci and b"0" in cs and b"0.75" in raw_b) else ()
    if code == "H29":
        out = []
        if b"23" in cs and b"o8" in raw_lo:
            out.extend((b"@23", b"@binding(23"))
        if b"24" in cs and b"o6" in raw_lo:
            out.extend((b"@24", b"@binding(24"))
        return tuple(out)
    if code == "H30":
        hit = cs & _H30_WORDS
        return tuple(hit) if hit else ()
    if code == "H31":
        out = []
        if b"top_f_cost" in cs:
            out.append(b"top_f_cost")
        if b"Cut" in cs and b"Alt" in cs:
            out.append(b"Cut-Alt")
        if b"LM" in cs and b"ALT" in cs:
            out.append(b"4-LM")
        return tuple(out)
    return None


@lru_cache(maxsize=8)
def _compiled_hygiene(patterns):
    return tuple(
        (
            idx,
            pattern,
            reason,
            reason.partition(":")[0],
            bool(pattern.flags & re.I),
            tuple(_REQUIRED_LITERALS.get(reason.partition(":")[0], "").split())
            if (pattern, reason) in _DEFAULT_FORBIDDEN_SET else (),
        )
        for idx, (pattern, reason) in enumerate(patterns)
    )


def _hygiene_line_by_line(raw, rules, check_peers):
    for number, line in enumerate(raw.splitlines(), 1):
        folded = _fold(line)
        for _, pattern, reason, _, insensitive, literals in rules:
            hay = folded if insensitive else line
            if literals and not any(lit in hay for lit in literals):
                continue
            m = pattern.search(line)
            if m:
                yield number, f"{reason}: {m.group(0)!r}"
        if check_peers and "sapphire_anim" in folded and "sapphire_ui" not in line and _PEER.search(line):
            yield number, "L3 peer exception omits inherited M6 sapphire_ui -> sapphire_text"


def hygiene_errors(path, *, check_peers=False, text=None, raw_bytes=None):
    """Check full file text (including code blocks) for forbidden cruft and terminology."""
    current_patterns = tuple(FORBIDDEN_PATTERNS)
    rules = _compiled_hygiene(current_patterns)
    raw = path.read_text(encoding="utf-8") if text is None else text
    if "\r\n" in raw:
        raw = raw.replace("\r\n", "\n")
        raw_bytes = None
    raw_b = raw.encode("utf-8") if raw_bytes is None else raw_bytes
    if current_patterns != _DEFAULT_FORBIDDEN_PATTERNS or _has_exotic_bytes(raw_b):
        yield from _hygiene_line_by_line(raw, rules, check_peers)
        return
    cs = set(raw_b.translate(_ALNUM_TABLE).split())
    ci = set(map(bytes.lower, cs))
    raw_lo = raw_b.lower()
    line_starts_b = None
    by_line_start = {}
    peer_starts = set()

    def scan_triggers(hay_b, triggers, rule_idx, code):
        for trig in triggers:
            pos = hay_b.find(trig)
            while pos != -1:
                ls = raw_b.rfind(b"\n", 0, pos) + 1
                le = raw_b.find(b"\n", pos)
                seg = hay_b[ls:] if le == -1 else hay_b[ls:le]
                keep = True
                if code == "H03":
                    keep = (b"OPT-" in seg or b"Bundle" in seg or b"Ruling" in seg
                            or b"pass" in seg or b"review" in seg)
                elif code == "H14":
                    keep = b"session" in seg
                elif code == "H18":
                    keep = b"v1" in seg or b"v2" in seg or b"v3" in seg or b"10-namespace" in seg
                elif code == "H23":
                    keep = b"v2" in seg or b"v3" in seg or b"v4" in seg
                elif code == "H24":
                    keep = (b"79" in seg and b"58" in seg) or (b"38" in seg and b"26" in seg)
                if keep:
                    entry = by_line_start.get(ls)
                    if entry is None:
                        by_line_start[ls] = [rule_idx]
                    elif rule_idx not in entry:
                        entry.append(rule_idx)
                if le == -1:
                    break
                pos = hay_b.find(trig, le + 1)

    fallback_rules = []
    for rule_idx, pattern, reason, code, insensitive, literals in rules:
        triggers = _rule_triggers(code, cs, ci, raw_b, raw_lo)
        if triggers is None:
            fallback_rules.append((rule_idx, pattern, reason, insensitive, literals))
            continue
        if not triggers:
            continue
        if insensitive:
            scan_triggers(raw_lo, triggers, rule_idx, code)
        else:
            scan_triggers(raw_b, triggers, rule_idx, code)

    if check_peers and b"sapphire_anim" in raw_lo:
        pos = raw_lo.find(b"sapphire_anim")
        while pos != -1:
            ls = raw_b.rfind(b"\n", 0, pos) + 1
            peer_starts.add(ls)
            le = raw_b.find(b"\n", pos)
            if le == -1:
                break
            pos = raw_lo.find(b"sapphire_anim", le + 1)

    if fallback_rules:
        # Handle custom/patched rules without a hardcoded token precondition.
        yield from _hygiene_line_by_line(raw, rules, check_peers)
        return

    if not by_line_start and not peer_starts:
        return

    def byte_offset_to_line(offset):
        nonlocal line_starts_b
        if line_starts_b is None:
            line_starts_b = [0]
            idx = raw_b.find(b"\n")
            while idx != -1:
                line_starts_b.append(idx + 1)
                idx = raw_b.find(b"\n", idx + 1)
        return bisect_right(line_starts_b, offset)

    for ls in sorted(by_line_start.keys() | peer_starts):
        le = raw_b.find(b"\n", ls)
        line = (raw_b[ls:] if le == -1 else raw_b[ls:le]).decode("utf-8")
        ln = byte_offset_to_line(ls)
        for rule_idx in sorted(by_line_start.get(ls, ())):
            _, pattern, reason, _, _, _ = rules[rule_idx]
            m = pattern.search(line)
            if m:
                yield ln, f"{reason}: {m.group(0)!r}"
        if ls in peer_starts and "sapphire_ui" not in line and _PEER.search(line):
            yield ln, "L3 peer exception omits inherited M6 sapphire_ui -> sapphire_text"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--no-hygiene", action="store_true", help="skip anti-cruft hygiene checks")
    args = parser.parse_args(argv)
    try:
        return audit(args.no_hygiene)
    except (OSError, RuntimeError, ValueError) as exc:
        print(f"Markdown audit failed: {exc}")
        return 1


def _audit_source_chunk(args):
    sources_chunk, no_hygiene, ext_check_set = args
    chunk_errors = []
    chunk_anchors = {}
    chunk_line_counts = {}
    chunk_links = []
    chunk_ext_found = {}
    for source in sources_chunk:
        try:
            raw_bytes = source.read_bytes()
            text = raw_bytes.decode("utf-8")
            chunk_line_counts[source] = line_count(text)
            lines = prose_lines(text)
        except (ValueError, OSError) as exc:
            chunk_errors.append((source, 1, str(exc)))
            continue
        blocks = list(link_blocks(lines))
        names, repeated = _anchors_from_blocks(blocks)
        chunk_anchors[source] = names
        for number, message in [*repeated, *check_unescaped_table_pipes(lines), *_reference_errors_from_blocks(blocks)]:
            chunk_errors.append((source, number, message))
        if not no_hygiene:
            for number, message in hygiene_errors(source, check_peers=True, text=text, raw_bytes=raw_bytes):
                chunk_errors.append((source, number, message))
            if source in ext_check_set:
                chunk_ext_found[source] = set(EXT_TOKEN.findall(text))
        src_links = []
        for number, line in blocks:
            try:
                for origin, dest in located_links(number, line):
                    if dest.startswith(("https://", "http://")) and "&" not in dest:
                        rest = dest.split("://", 1)[1]
                        host = rest.split("/", 1)[0].split("?", 1)[0].split("#", 1)[0]
                        if host and not any(c in host for c in ":@[]\t\r\n"):
                            continue
                    src_links.append((origin, dest))
            except ValueError as exc:
                chunk_errors.append((source, number, str(exc)))
        if src_links:
            chunk_links.append((source, src_links))
    return chunk_errors, chunk_anchors, chunk_line_counts, chunk_links, chunk_ext_found


def audit(no_hygiene=False):
    # All path and document caches are scoped to one audit. A second call
    # must see edited headings, new line counts and retargeted symlinks.
    prose.cache_clear()
    anchors.cache_clear()
    file_status = {}
    tree = link_tree(ROOT)
    resolve = _make_resolver(tree, file_status=file_status)
    sources = list(source_files(ROOT))
    ext_check_paths = (
        ROOT / "designs/m7-plan.md",
        ROOT / "designs/m7-architecture.md",
        ROOT / "designs/m7-acceptance.md",
        ROOT / "designs/subsystems/03-living-world/m7-d25-worldsim-governor-platform.md",
    )
    ext_check_set = frozenset(ext_check_paths)

    anchor_cache = {}
    line_counts = {}
    all_links = []
    ext_found = {}
    errors, checked = [], 0

    use_fork = (
        os.name == "posix"
        and hasattr(os, "fork")
        and len(sources) >= 16
        and (os.cpu_count() or 1) >= 2
    )
    if use_fork:
        import threading
        use_fork = threading.active_count() == 1
    if use_fork:
        import pickle
        def _safe_size(p):
            try:
                return p.stat().st_size
            except OSError:
                return 0

        workers = min(10, os.cpu_count() or 2)
        sized = sorted(((p, _safe_size(p)) for p in sources), key=lambda kv: kv[1], reverse=True)
        # True LPT bin-packing; fork heaviest buckets first and keep lightest for parent.
        buckets = [[] for _ in range(workers)]
        loads = [0] * workers
        for p, sz in sized:
            idx = min(range(workers), key=loads.__getitem__)
            buckets[idx].append(p)
            loads[idx] += sz
        children = []
        try:
            for bucket in buckets[:-1]:
                if not bucket:
                    continue
                r_fd, w_fd = os.pipe()
                try:
                    pid = os.fork()
                except BaseException:
                    os.close(r_fd)
                    os.close(w_fd)
                    raise
                if pid == 0:
                    os.close(r_fd)
                    for _, prev_r_fd in children:
                        os.close(prev_r_fd)
                    try:
                        try:
                            payload = pickle.dumps(
                                (True, _audit_source_chunk((bucket, no_hygiene, ext_check_set))),
                                protocol=pickle.HIGHEST_PROTOCOL,
                            )
                        except BaseException as exc:
                            payload = pickle.dumps(
                                (False, f"{type(exc).__name__}: {exc}"),
                                protocol=pickle.HIGHEST_PROTOCOL,
                            )
                        view = memoryview(payload)
                        while view:
                            written = os.write(w_fd, view)
                            view = view[written:]
                    except BaseException:
                        pass
                    finally:
                        os.close(w_fd)
                        os._exit(0)
                os.close(w_fd)
                children.append((pid, r_fd))
            results = [_audit_source_chunk((buckets[-1], no_hygiene, ext_check_set))] if buckets[-1] else []
            first_error = None
            for i, (pid, r_fd) in enumerate(children):
                chunks_b = []
                try:
                    while True:
                        part = os.read(r_fd, 65536)
                        if not part:
                            break
                        chunks_b.append(part)
                finally:
                    os.close(r_fd)
                    children[i] = (pid, None)
                    _, status = os.waitpid(pid, 0)
                    children[i] = (None, None)
                if first_error is not None:
                    continue
                raw_payload = b"".join(chunks_b)
                if not raw_payload:
                    first_error = RuntimeError(f"Audit worker {pid} exited without output (status={status})")
                    continue
                ok, item = pickle.loads(raw_payload)
                if not ok:
                    first_error = RuntimeError(f"Audit worker failed: {item}")
                    continue
                results.append(item)
            if first_error is not None:
                raise first_error
        finally:
            # Close any remaining read FDs first so blocked children receive EPIPE, then reap all PIDs.
            for i, (pid, r_fd) in enumerate(children):
                if r_fd is not None:
                    try:
                        os.close(r_fd)
                    except OSError:
                        pass
            for pid, _ in children:
                if pid is not None:
                    try:
                        os.waitpid(pid, 0)
                    except ChildProcessError:
                        pass
        for chunk_errors, chunk_anchors, chunk_lc, chunk_links, chunk_ext in results:
            errors.extend(chunk_errors)
            anchor_cache.update(chunk_anchors)
            line_counts.update(chunk_lc)
            for src in chunk_lc:
                file_status[src] = (True, False)
            all_links.extend(chunk_links)
            ext_found.update(chunk_ext)
    else:
        chunk_errors, chunk_anchors, chunk_lc, chunk_links, chunk_ext = _audit_source_chunk(
            (sources, no_hygiene, ext_check_set)
        )
        errors.extend(chunk_errors)
        anchor_cache.update(chunk_anchors)
        line_counts.update(chunk_lc)
        for src in chunk_lc:
            file_status[src] = (True, False)
        all_links.extend(chunk_links)
        ext_found.update(chunk_ext)

    def lookup_anchors(target):
        cached = anchor_cache.get(target)
        if cached is not None:
            return cached
        names = anchors(target)[0]
        anchor_cache[target] = names
        return names

    target_cache = {}
    resolved_path_cache = {}
    for source, src_links in all_links:
        parent = source.parent
        parent_str = str(parent)
        for origin, dest in src_links:
            # Ultra-fast path for plain local links (no HTML entities, scheme, query, escapes, slashes).
            if ("&" not in dest and ":" not in dest and "%" not in dest and "?" not in dest
                    and "\\" not in dest and not dest.startswith("/")):
                raw_path, _, frag = dest.partition("#")
                if not raw_path:
                    if not frag:
                        checked += 1
                        continue
                    if frag in anchor_cache[source]:
                        checked += 1
                        continue
                    # Fall through to check_target for line spans or exact error message.
                elif not raw_path.endswith("/") and raw_path.isprintable() and (not frag or frag.isprintable()):
                    rp_key = (parent_str, raw_path)
                    target = resolved_path_cache.get(rp_key)
                    if target is None:
                        try:
                            target = resolve(os.path.join(parent_str, raw_path), tree)
                            status = file_status.get(target)
                            if status is None:
                                status = (target.is_file(), target.is_dir())
                                file_status[target] = status
                            if status[0]:
                                resolved_path_cache[rp_key] = target
                            else:
                                target = None
                        except (OSError, RuntimeError, ValueError):
                            target = None
                    if target is not None:
                        if not frag:
                            checked += 1
                            continue
                        names = anchor_cache.get(target)
                        if names is not None and frag in names:
                            checked += 1
                            continue
            raw_dest = unescape(dest) if "&" in dest else dest
            is_self = not raw_dest or raw_dest[0] in ("#", "?")
            cache_key = (source if is_self else parent, dest)
            cached = target_cache.get(cache_key)
            if cached is not None:
                if isinstance(cached, Exception):
                    errors.append((source, origin, f"{cached} — {dest}"))
                else:
                    checked += cached
                continue
            try:
                res = check_target(
                    source, dest, tree, resolve=resolve,
                    line_counts=line_counts, anchor_lookup=lookup_anchors,
                    file_status=file_status,
                )
                target_cache[cache_key] = res
                checked += res
            except (OSError, RuntimeError, ValueError) as exc:
                target_cache[cache_key] = exc
                errors.append((source, origin, f"{exc} — {dest}"))

    if not no_hygiene:
        for check_path in ext_check_paths:
            if check_path not in ext_found:
                errors.append((check_path, 1, "missing required registry"))
                continue
            extensions = ext_found[check_path]
            for ext in H1_EXP_REQUIRED_EXTS:
                if ext not in extensions:
                    errors.append((check_path, 1, f"missing cooked M7 Kind 64..=82 / SRDL extension {ext}"))

    for source, number, message in sorted(errors):
        print(f"{source.relative_to(ROOT)}:{number}: {message}")
    print(f"{len(sources)} Markdown files, {checked} valid local links, {len(errors)} errors")
    return int(bool(errors))


if __name__ == "__main__":
    raise SystemExit(main())
