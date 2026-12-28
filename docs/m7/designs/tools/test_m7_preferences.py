"""D41/S90. Model decoded settings and crash-visible bytes, not RON or filesystem qualification."""

import json
from pathlib import Path
import re
import unittest


spec, = (Path(__file__).resolve().parents[1] / "subsystems").glob("*/m7-d41-*.md")
section = spec.read_text(encoding="utf-8").split("### M7 preferences")[1].split("### Active controls")[0]
LIMIT = int(re.search(r"Bound each file to (\d+) KiB", section)[1]) * 1024
DEPTH = int(re.search(r"nesting to (\d+)", section)[1])
MAX = (1 << 64) - 1
# Named subset of the M6 combat document. Device evidence never enters this table.
BASE = {"light.keyboard": ("light", "J"), "light.mouse": ("light", "Left"),
        "heavy.keyboard": ("heavy", "K"), "heavy.mouse": ("heavy", "Right"),
        "light.gamepad": ("light", "West"), "dodge.gamepad": ("dodge", "South"),
        "jump.gamepad": ("jump", "LeftShoulder")}
DEFAULT = dict(sdh=False, radar=False, speech=False, reduce_motion=False,
               severity=0, cvd="Off", opacity=None, scale=None, text_scale=None, fov=None,
               head_bob=0, blur=0, speedlines=0)
LANGUAGES = ("en", "ja", "zh-Hans", "zh-Hant", "ko", "es", "fr", "de", "ar")
VOICES = ("en", "ja", "ko", "zh")  # recorded languages. An empty setting follows the text.


def pack(value):
    return json.dumps(value, sort_keys=True).encode()


def unpack(raw):
    def unique(pairs):
        if len(dict(pairs)) != len(pairs):
            raise ValueError("duplicate field")
        return dict(pairs)

    if len(raw) > LIMIT:
        raise ValueError("oversized")
    # Match the fixture's JSON grammar. Reject excessive depth before building
    # collections, even in legacy extras. Brackets inside strings are data.
    text = raw.decode("utf-8")
    depth = 0
    quoted = escape = False
    for ch in text:
        if escape:
            escape = False
        elif quoted and ch == "\\":
            escape = True
        elif ch == '"':
            quoted = not quoted
        elif not quoted and ch in "[{":
            depth += 1
            if depth > DEPTH:
                raise ValueError("nesting limit")
        elif not quoted and ch in "]}":
            depth -= 1
            if depth < 0:
                raise ValueError("unmatched delimiter")
    return json.loads(text, object_pairs_hook=unique)


def migrate(version, data):
    if type(version) is not int or version not in range(1, 5) or type(data) is not dict:
        raise ValueError("unsupported legacy source")
    bindings = []
    remapped = data.get("remapped", []) if version == 4 else []
    if type(remapped) is not list:
        raise ValueError("invalid remap table")
    for pair in remapped:
        if type(pair) is not list or len(pair) != 2 or any(type(v) is not str for v in pair):
            raise ValueError("invalid remap")
        name, key = pair
        if name not in BASE:
            raise ValueError("unknown binding")
        bindings.append(["Combat", BASE[name][0], name, key])
    return dict(version=1, revision=1, language=data.get("language", "en"),
                sound=data.get("sound", 100), rumble=data.get("rumble", True),
                voice_language=data.get("voice_language", "") if version == 4 else "",
                auto_target=data.get("auto_target", "Normal") if version >= 2 else "Normal",
                timing_assist=data.get("timing_assist", "Off") if version == 4 else "Off",
                toggle=data.get("toggle", []) if version >= 2 else [],
                bindings=bindings, **DEFAULT)


def split_scale(doc):
    """Load a test-build profile that had one 80-200 scale for the interface and the text."""
    if type(doc) is not dict or "text_scale" in doc:
        return doc
    doc = dict(doc, text_scale=None)
    old = doc.get("scale")
    if type(old) is int and old > 150:
        doc.update(scale=150, text_scale=min(200, old))
    return doc


def text_percent(profile):
    """Final text size as a percentage of the authored size, limited to 200."""
    scale, text = (100 if profile[k] is None else profile[k] for k in ("scale", "text_scale"))
    return min(200, scale * text / 100)


def voice(profile, installed=VOICES):
    """Resolve the voice pack. An explicit choice must name an installed pack."""
    choice, language = profile["voice_language"], profile["language"]
    if not choice:
        choice = ("zh" if language in ("zh-Hans", "zh-Hant") else
                  language if language in ("en", "ja", "ko") else "en")
    if choice not in installed:
        raise ValueError("voice pack")
    return choice


class SourceConflict(ValueError):
    """A well-formed profile needs the player's choice before publication."""


def check_ron_depth(text, max_depth=DEPTH):
    """Verify RON nesting depth while skipping // line comments, nested /* */ comments,
    quoted strings, and r#"..."# raw strings so delimiters inside data never trip the cap.
    """
    depth = 0
    block_comment = 0
    i, n = 0, len(text)
    while i < n:
        ch = text[i]
        if block_comment:
            if ch == "/" and i + 1 < n and text[i + 1] == "*":
                block_comment += 1
                i += 2
            elif ch == "*" and i + 1 < n and text[i + 1] == "/":
                block_comment -= 1
                i += 2
            else:
                i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            end = text.find("\n", i + 2)
            i = n if end < 0 else end + 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            block_comment = 1
            i += 2
            continue
        if ch == "r" and i + 1 < n and text[i + 1] in ('"', "#"):
            j = i + 1
            while j < n and text[j] == "#":
                j += 1
            if j < n and text[j] == '"':
                hashes = j - (i + 1)
                closer = '"' + "#" * hashes
                end = text.find(closer, j + 1)
                if end < 0:
                    raise ValueError("unterminated raw string")
                i = end + len(closer)
                continue
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    i += 2
                elif text[i] == '"':
                    i += 1
                    break
                else:
                    i += 1
            continue
        if ch in "([{":
            depth += 1
            if depth > max_depth:
                raise ValueError("nesting limit")
        elif ch in ")]}":
            depth -= 1
            if depth < 0:
                raise ValueError("unmatched delimiter")
        i += 1
    if block_comment or depth != 0:
        raise ValueError("unmatched delimiter")
    return True


CONTEXTS = ("Exploration", "Combat", "Menu", "Vehicle", "Architect")


def normalize_context(context):
    return "Exploration" if context == "play" else context


def compile_map(profile, device, catalog=BASE):
    if (not isinstance(profile, dict) or profile.keys() != migrate(4, {}).keys()
            or type(profile["version"]) is not int or profile["version"] != 1):
        raise ValueError("unsupported M7 schema")
    for field, lo, hi in [("revision", 1, MAX), ("scale", 80, 150), ("text_scale", 80, 200), ("fov", 60, 110)] + [
            (k, 0, 100) for k in ("opacity", "severity", "head_bob", "blur", "speedlines", "sound")]:
        x = profile[field]
        if x is None and field in ("scale", "text_scale", "opacity", "fov"):
            continue
        if type(x) is not int or not lo <= x <= hi:
            raise ValueError(field)
    for field, values in (("language", LANGUAGES),
                          ("voice_language", ("", *VOICES)),
                          ("auto_target", ("Weak", "Normal", "Strong")),
                          ("timing_assist", ("Off", "Wide", "Wider")),
                          ("cvd", ("Off", "Protan", "Deutan", "Tritan", "Achromatopsia"))):
        if profile[field] not in values:
            raise ValueError(field)
    if any(type(profile[field]) is not bool for field in
           ("speech", "reduce_motion", "radar", "sdh", "rumble")):
        raise ValueError("flag type")
    modes = profile["toggle"]
    if (not isinstance(modes, list)
            or any(x not in ("dodge", "light", "heavy", "skill", "lock_on") for x in modes)
            or len(modes) != len(set(modes))):
        raise ValueError("invalid hold modes")
    live = {name: source for name, (_, source) in catalog.items()}
    seen = set()
    extra_contexts = {}
    allowed = {"keyboard": ("J", "H", "K"), "mouse": ("Left", "Right"),
               "gamepad": ("South", "West", "LeftShoulder")}
    if type(profile["bindings"]) is not list:
        raise ValueError("invalid binding table")
    for binding in profile["bindings"]:
        if type(binding) is not list or len(binding) != 4 or any(type(v) is not str for v in binding):
            raise ValueError("invalid binding")
        raw_context, action, name, source = binding
        context = normalize_context(raw_context)
        if (context not in CONTEXTS or name not in catalog or catalog[name][0] != action
                or (context, name) in seen or source not in allowed[name.split(".")[-1]]):
            raise ValueError("binding conflict")
        seen.add((context, name))
        if context == "Combat":
            live[name] = source
        else:
            extra_contexts.setdefault(context, {})[name] = source
    claimed = {}
    for name, source in live.items():
        control = name.split(".")[-1], source
        if control in claimed:
            first, second = sorted((claimed[control], name))
            raise SourceConflict(f"Combat {source} is assigned to both {first} and {second}")
        claimed[control] = name
    for context, overrides in extra_contexts.items():
        ctx_claimed = {}
        for name, source in overrides.items():
            control = name.split(".")[-1], source
            if control in ctx_claimed:
                first, second = sorted((ctx_claimed[control], name))
                raise SourceConflict(f"{context} {source} is assigned to both {first} and {second}")
            ctx_claimed[control] = name
    if device not in ("keyboard", "gamepad", "mouse"):
        return {"menu.cancel": "Back", "menu.reset": "Reset"}
    return {name: value for name, value in live.items() if name.endswith("." + device)}


class Store:
    """Each call represents one locked attempt. A crash drops any unrenamed sibling."""
    def __init__(self, legacy=None):
        self.old = legacy
        self.current = None

    def read(self, *, reviewed=None, correction=None):
        if reviewed is not None and (self.current is not None or type(reviewed) is not bytes
                                     or reviewed != self.old):
            raise ValueError("stale import")
        if self.current is None:
            legacy = unpack(self.old) if self.old is not None else [4, {}]
            if type(legacy) is not list or len(legacy) != 2:
                raise ValueError("invalid legacy envelope")
            version, data = legacy
            doc = migrate(version, data)
        else:
            doc = split_scale(unpack(self.current))
        try:
            compile_map(doc, "keyboard")
        except SourceConflict:
            if reviewed is None:
                raise
            doc["bindings"] = correction
            compile_map(doc, "keyboard")
        else:
            if reviewed is not None:
                raise ValueError("no import conflict")
        return doc

    def publish(self, prior, stop=None, *, reviewed=None, **changes):
        if prior != self.current:
            raise ValueError("stale edit")
        if "revision" in changes or "version" in changes:
            raise ValueError("writer-owned fields")
        if reviewed is not None and changes.keys() != {"bindings"}:
            raise ValueError("review bindings only")
        doc = self.read(reviewed=reviewed, correction=changes.get("bindings"))
        doc.update(changes)
        doc["revision"] += int(prior is not None)
        compile_map(doc, "keyboard")
        sibling = pack(doc)
        if len(sibling) > LIMIT:
            raise ValueError("oversized")
        if stop in ("write", "sync", "readback", "before rename"):
            return False
        # Both outcomes are possible on restart before durable directory sync.
        if stop == "rename lost":
            return False
        self.current = sibling
        return stop != "rename visible"


class Preferences(unittest.TestCase):
    def test_frozen_v4_shoulder_conflict_requires_explicit_resolution(self):
        # M6 settings_formats.rs VERSION_4. This fixture projects only these fields.
        raw = pack([4, dict(language="ja", sound=80, rumble=False, auto_target="Weak",
                            timing_assist="Wide", toggle=["dodge"],
                            remapped=[["light.gamepad", "LeftShoulder"]])])
        store = Store(raw)
        swap = [["Combat", "light", "light.gamepad", "LeftShoulder"],
                ["Combat", "jump", "jump.gamepad", "West"]]
        for catalog in (BASE, dict(reversed(list(BASE.items())))):
            with self.assertRaisesRegex(SourceConflict, "LeftShoulder.*jump.gamepad.*light.gamepad"):
                compile_map(migrate(*unpack(raw)), "keyboard", catalog)
        self.assertRaises(SourceConflict, store.publish, None, bindings=swap)
        self.assertRaises(SourceConflict, store.publish, None, reviewed=raw, bindings=swap[:1])
        self.assertFalse(store.publish(None, "before rename", reviewed=raw, bindings=swap))
        self.assertEqual((store.old, store.current), (raw, None))
        store.old = raw + b" "
        self.assertRaisesRegex(ValueError, "stale import", store.publish, None, reviewed=raw, bindings=swap)
        self.assertIsNone(store.current)
        store.old = raw
        self.assertTrue(store.publish(None, reviewed=raw, bindings=swap))
        self.assertEqual(store.read(), dict(migrate(*unpack(raw)), bindings=swap))
        self.assertEqual(compile_map(store.read(), "gamepad"),
                         {"light.gamepad": "LeftShoulder", "jump.gamepad": "West", "dodge.gamepad": "South"})
        self.assertRaisesRegex(ValueError, "stale import", store.publish, store.current,
                               reviewed=raw, bindings=[])
        self.assertEqual(store.old, raw)

    def test_unchanged_mouse_binding_participates_and_hold_names_survive(self):
        store = Store(pack([2, {"toggle": ["skill", "lock_on"]}]))
        self.assertTrue(store.publish(None))
        self.assertEqual(store.read()["toggle"], ["skill", "lock_on"])
        before = store.current
        pair = [["Combat", "light", "light.mouse", "Right"], ["Combat", "heavy", "heavy.mouse", "Left"]]
        with self.assertRaisesRegex(SourceConflict, "Right.*heavy.mouse.*light.mouse"):
            store.publish(before, bindings=pair[:1])
        self.assertEqual(store.current, before)
        self.assertTrue(store.publish(before, bindings=pair))
        self.assertEqual(compile_map(store.read(), "mouse"), {"light.mouse": "Right", "heavy.mouse": "Left"})

    def test_bounded_decode_and_writer_owned_revision(self):
        literal = pack('["\\' * 32)
        self.assertIsInstance(unpack(b"[" * DEPTH + literal + b"]" * DEPTH), list)
        for raw in (b"[" * (DEPTH + 1) + b"]" * (DEPTH + 1), pack([4, []]), pack(42),
                    pack([4, {"remapped": {}}]), pack([4, {"language": 1}]),
                    pack([4, {"voice_language": "unmounted"}]), "[4,{}]".encode("utf-16")):
            store = Store(raw)
            self.assertRaises(ValueError, store.publish, None)
            self.assertEqual((store.old, store.current), (raw, None))
        store = Store()
        store.publish(None)
        store.publish(store.current, language="ja")
        before = store.current
        for changes in (dict(revision=0), dict(revision=1), dict(version=1),
                        dict(bindings={}), dict(bindings=[None])):
            self.assertRaises(ValueError, store.publish, before, **changes)
            self.assertEqual(store.current, before)

    def test_import_then_independent_alternation(self):
        for version in range(1, 5):
            data = dict(language="ja", sound=40, rumble=False, extra="kept in M6")
            if version >= 2:
                data.update(auto_target="Strong", toggle=["dodge"])
            if version == 4:
                data.update(timing_assist="Wide", remapped=[["light.keyboard", "H"]])
            original = pack([version, data])
            store = Store(original)
            self.assertTrue(store.publish(None))
            doc = store.read()
            self.assertEqual(("ja", "", 40, False), tuple(doc[k] for k in
                             ("language", "voice_language", "sound", "rumble")))
            self.assertEqual(doc["toggle"], ["dodge"] if version >= 2 else [])
            self.assertEqual(doc["auto_target"], "Strong" if version >= 2 else "Normal")
            self.assertEqual(doc["timing_assist"], "Wide" if version == 4 else "Off")
            self.assertEqual(compile_map(doc, "keyboard")["light.keyboard"], "H" if version == 4 else "J")
            self.assertEqual(store.old, original)
            m6_edit = store.old = pack([4, {"language": "en"}])
            self.assertTrue(store.publish(store.current, speech=True, sdh=True, radar=True,
                                          head_bob=17, fov=110, cvd="Tritan", severity=51))
            self.assertEqual(store.old, m6_edit)
            store.old = pack([5, {}])
            self.assertEqual(store.read(), dict(doc, revision=2, speech=True, sdh=True,
                              radar=True, head_bob=17, fov=110, cvd="Tritan", severity=51))

    def test_first_and_later_commit_crash_windows(self):
        for first in (True, False):
            for stop in ("write", "sync", "readback", "before rename", "rename lost",
                         "rename visible", "durable"):
                with self.subTest(first=first, stop=stop):
                    original = pack([4, {"language": "ja"}])
                    store = Store(original)
                    if not first:
                        store.publish(None)
                    prior, old_doc = store.current, store.read()
                    saved = store.publish(prior, stop, sdh=True, scale=150)
                    self.assertEqual(saved, stop == "durable")
                    visible = stop in ("rename visible", "durable")
                    self.assertEqual(store.current, pack(dict(old_doc, revision=1 if first else 2,
                                     sdh=True, scale=150)) if visible else prior)
                    self.assertEqual(store.old, original)
                    store.old = pack([4, {"language": "en"}])
                    self.assertEqual(store.read()["language"], "en" if first and not visible else "ja")
                    if visible:
                        self.assertRaisesRegex(ValueError, "stale", store.publish, prior)

    def test_read_only_failure_and_no_legacy_fallback(self):
        valid = migrate(4, {})
        for bad in (dict(version=2), dict(unknown=1), dict(revision=MAX), dict(revision=0),
                    dict(fov=111), dict(scale=79), dict(opacity=-1), dict(severity=True),
                    dict(device_id=42), dict(grants=[]), dict(held=True), dict(controls=[]),
                    dict(toggle=["dodge", "dodge"]), dict(timing_assist=3), dict(auto_target=""),
                    dict(cvd="invalid"), dict(speech=1)):
            store = Store(pack([4, {"language": "ja"}]))
            before = store.current = pack(dict(valid, **bad))
            self.assertRaises(ValueError, store.publish, before)
            self.assertEqual(store.current, before)
        for raw in (b"{", b" " * LIMIT + pack([4, {}]), pack([5, {}])):
            store = Store(raw)
            self.assertRaises(ValueError, store.publish, None)
            self.assertEqual((store.old, store.current), (raw, None))
            store.current = raw
            store.old = pack([4, {}])
            self.assertRaises(ValueError, store.publish, raw)
            self.assertEqual(store.current, raw)

        base = pack(valid)
        for raw in (base.replace(b'"version": 1', b'"version": 2, "version": 1'),
                    b" " * (LIMIT - len(base) + 1) + base):
            store.current = raw
            self.assertRaises(ValueError, store.publish, raw)
            self.assertEqual(store.current, raw)
        store.current = b" " * (LIMIT - len(base)) + base
        self.assertEqual(store.read(), valid)

    def test_stable_keys_final_conflict_and_device_fallback(self):
        pair = [["Combat", "light", "light.keyboard", "K"], ["Combat", "heavy", "heavy.keyboard", "J"]]
        store = Store()
        store.publish(None, bindings=pair)
        before = store.current
        doc = store.read()
        fallback = compile_map(doc, "unknown")
        self.assertEqual(set(fallback), {"menu.cancel", "menu.reset"})
        reordered = dict(reversed(list(BASE.items())))
        self.assertEqual(compile_map(doc, "keyboard", reordered), {"light.keyboard": "K", "heavy.keyboard": "J"})
        for invalid in (pair[:1], pair + pair, [["Combat", "light", "heavy.keyboard", "J"]],
                        [["Combat", "light", "light.keyboard", "South"]],
                        [["Combat", "heavy", "heavy.keyboard", "Escape"]]):
            self.assertRaises(ValueError, store.publish, before, bindings=invalid)
            self.assertEqual(store.current, before)

    def test_sequence_floor_and_fresh_edge_after_reload(self):
        store = Store()
        store.publish(None)
        keys = compile_map(store.read(), "keyboard")
        sealed = [(1, keys["light.keyboard"])]
        store.publish(store.current, bindings=[["Combat", "light", "light.keyboard", "H"]])
        # H is already down at the boundary. No activation on install or repeat.
        active = compile_map(store.read(), "keyboard")["light.keyboard"]
        floor, down = 5, True
        for seq, key, level in [(4, "H", True), (5, "H", True), (6, "H", True),
                                (7, "H", False), (8, "H", True), (9, "H", True)]:
            if seq > floor and key == active:
                if level and not down:
                    sealed.append((seq, key))
                down = level
        self.assertEqual(sealed, [(1, "J"), (8, "H")])

    def test_interface_and_text_scales_are_separate(self):
        store = Store()
        self.assertTrue(store.publish(None))
        for scale, text, final in ((None, None, 100), (150, None, 150), (None, 200, 200), (80, 200, 160),
                                   (150, 200, 200), (150, 120, 180), (80, 80, 64)):
            self.assertTrue(store.publish(store.current, scale=scale, text_scale=text))
            self.assertEqual(text_percent(store.read()), final)
        # A test build saved one scale up to 200.
        for old, scale, text in ((None, None, None), (120, 120, None), (150, 150, None),
                                 (151, 150, 151), (200, 150, 200), (240, 150, 200)):
            doc = dict(store.read(), scale=old)
            del doc["text_scale"]
            store.current = pack(doc)
            loaded = store.read()
            self.assertEqual((loaded["scale"], loaded["text_scale"]), (scale, text))
            self.assertTrue(store.publish(store.current, radar=True))
            self.assertEqual(store.read()["text_scale"], text)
        # With both fields present the old range is refused, not converted.
        store.current = pack(dict(store.read(), scale=200, text_scale=100))
        self.assertRaisesRegex(ValueError, "scale", store.read)

    def test_d41_expanded_a11y_schema_contexts_and_ron_depth(self):
        # D41 bounds: scale 80..=150, text_scale 80..=200, 9 text and 4 voice languages, Achromatopsia,
        # 5 contexts (Exploration/Combat/Menu/Vehicle/Architect + play -> Exploration).
        store = Store()
        self.assertTrue(store.publish(None, scale=150, text_scale=200, language="ar", voice_language="ko",
                                      cvd="Achromatopsia"))
        doc = store.read()
        self.assertEqual((doc["scale"], doc["text_scale"], doc["language"], doc["voice_language"], doc["cvd"]),
                         (150, 200, "ar", "ko", "Achromatopsia"))
        for bad in (dict(scale=151), dict(scale=79), dict(text_scale=201), dict(text_scale=79),
                    dict(text_scale=True), dict(text_scale=100.0), dict(language="xx"), dict(language="zh"),
                    dict(voice_language="ar"), dict(voice_language="zh-Hans"), dict(cvd="Mono")):
            with self.assertRaises(ValueError):
                store.publish(store.current, **bad)
        spoken = dict(en="en", ja="ja", ko="ko", es="en", fr="en", de="en", ar="en")
        spoken.update({"zh-Hans": "zh", "zh-Hant": "zh"})
        self.assertEqual(sorted(spoken), sorted(LANGUAGES))
        for loc in LANGUAGES:
            self.assertTrue(store.publish(store.current, language=loc, voice_language=""))
            self.assertEqual(voice(store.read()), spoken[loc])
            for choice in VOICES:
                self.assertTrue(store.publish(store.current, voice_language=choice))
                self.assertEqual(voice(store.read()), choice)
        self.assertRaisesRegex(ValueError, "voice pack", voice, store.read(), ("en", "ja"))
        # 5 contexts + legacy "play" -> "Exploration" normalization; duplicate within normalized context rejected.
        bindings = [
            ["play", "light", "light.keyboard", "H"],
            ["Menu", "light", "light.keyboard", "J"],
            ["Vehicle", "light", "light.keyboard", "K"],
            ["Architect", "light", "light.keyboard", "H"],
            ["Combat", "light", "light.keyboard", "H"],
        ]
        self.assertTrue(store.publish(store.current, bindings=bindings))
        with self.assertRaisesRegex(ValueError, "binding conflict"):
            store.publish(store.current, bindings=[
                ["play", "light", "light.keyboard", "H"],
                ["Exploration", "light", "light.keyboard", "J"],
            ])
        with self.assertRaisesRegex(SourceConflict, "Exploration H"):
            store.publish(store.current, bindings=[
                ["play", "light", "light.keyboard", "H"],
                ["Exploration", "heavy", "heavy.keyboard", "H"],
            ])
        # RON nesting guard ignores brackets in // comments, nested /* */ comments, and r#"..."# raw strings.
        ron_ok = (
            "// " + "(" * (DEPTH + 10) + "\n"
            "/* outer /* " + "[" * (DEPTH + 10) + " */ */\n"
            'Config(note: r#"' + "{" * (DEPTH + 10) + '"#, val: ' + "(" * (DEPTH - 1) + "1" + ")" * (DEPTH - 1) + ")\n"
        )
        self.assertTrue(check_ron_depth(ron_ok))
        with self.assertRaisesRegex(ValueError, "nesting limit"):
            check_ron_depth("(" * (DEPTH + 1) + "1" + ")" * (DEPTH + 1))


if __name__ == "__main__":
    unittest.main()
