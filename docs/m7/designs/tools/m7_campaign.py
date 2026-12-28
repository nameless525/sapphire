#!/usr/bin/env python3
"""S108 Sapphire Valley campaign record checker (offline, Python 3.9+).

Generate a blank schedule or inspect a privately held JSON record. Use random
16-digit lowercase hex IDs. Never include names, contact information or notes.
Use SHA-256 of the candidate manifest and each retained evidence file. Times
are UTC to the second. Log choices per five active hours. H requires the S
record, including all follow-ups before any H play. Have the witness archive
each completed form's --digest separately. Supply copies as S.sha256 and
H.sha256 in --artifacts. See designs/m7-campaign.md for custody and review.
After a fix, add a top-level "repairs" object with the sealed sample's
sample_sha256 and one entry per retained or repeated cell. Give each entry
its candidate_sha256, impact_sha256 and reruns. The form's own candidate is
always the latest. A cell kept from an earlier one needs its impact report.
A check exits 0 for human records ready for independent review, 1 for
incomplete, sample or unmet targets, 2 for invalid input. No command certifies
a campaign.
"""
import argparse
from bisect import bisect_left
import codecs
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from hashlib import sha256
import json
import os
from pathlib import Path
import re
from stat import S_ISREG
import sys


ROUTES = ("adventurer", "merchant", "scholar", "noble", "farmer", "monster", "explorer", "founder")
MAGIC = ("mundane", "selective", "widespread")
TIERS = ("DH", "DL", "MH", "ML")
REHEARSAL = {
    ("adventurer", "mundane"),
    ("merchant", "selective"),
    ("scholar", "selective"),
    ("founder", "widespread"),
}
HOURS = (10, 25, 50, 75, 100)
BLOCK_US = 5 * 3600 * 10**6
RUN_FLAGS = ("integrity_ok", "ending_ok", "history_ok", "quiet_interval_ok",
             "career_change_ok", "opportunity_loss_ok", "changed_return_ok", "ecology_revisit_ok",
             "ecology_livelihood_ok", "ecology_cause_ok", "recalled_companion",
             "recalled_world_change", "recalled_decision_cost")
MINIMUM = dict(calendar_skips=1, npc_callbacks=3, longest_callback_delay_seconds=25*3600,
               companion_arcs=1, generational_changes=1, capital_consequences=1,
               unaided_navigation=3, blind_cultures=3)
INTERVAL = ("start_utc", "end_utc", "active_seconds", "fresh_activities",
            "player_goals", "pursuit_choices", "mandatory_grind_minutes", "breaches", "cold_restores", "fun", "agency")
LIMITS = ("Qualification unverified. File hashes do not verify the contents of play logs or traces. "
          "Independently check provenance, active sessions, save continuity, participants, "
          "devices, language coverage and outcomes.")
# Reruns per cell after a fix, and the share of ratings below 3 that both arms of a stage may have.
MAX_RERUNS = 2
LOW_PERCENT = 2
REPAIR = ("candidate_sha256", "impact_sha256", "reruns")
READ_SIZE = 128 << 10
# A log often starts with a schema string followed by its own payload key.
# Only use complete, unescaped top-level keys to rule out a worksheet copy.
FIRST_FIELDS = re.compile(rb'\{\s*"([^"\\]*)"(?:\s*:\s*"[^"\\]*"\s*,\s*"([^"\\]*)")?')
UTC_SECOND = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z")
LOWER_HEX = re.compile("[a-f0-9]+")


def template(stage):
    """Assign the full matrix first so S uses exactly the corresponding H devices."""
    if stage not in ("S", "H"):
        raise ValueError("stage must be S or H")
    scripted, runs = [], []
    desktop = ("Windows", "macOS", "Linux")
    systems = dict(DH=desktop, DL=desktop, MH=("iOS", "Android"), ML=("Android", "iOS"))
    counts = dict.fromkeys(TIERS, 0)
    for i, route in enumerate(ROUTES):
        for j, magic in enumerate(MAGIC):
            tier = TIERS[(i+j) % len(TIERS)]
            os = systems[tier][counts[tier] % len(systems[tier])]
            counts[tier] += 1
            cell = dict(route=route, magic=magic, tier=tier, os=os)
            scripted.append(dict(**cell, trace_sha256=None, breaches=None,
                                 ending_a_sha256=None, ending_b_sha256=None,
                                 reference_seconds=None, choices=[None]*(HOURS[-1]//5),
                                 missing_encounters=None, excluded_beats=None,
                                 ambient_beats=None, ambient_stale_indices=None,
                                 consequential_beats=None, stale_consequential=None))
            if stage == "H" or (route, magic) in REHEARSAL:
                runs.append(dict(**cell, run_id=None, participant_id=None, play_log_sha256=None,
                                 recall_sha256=None, recall_utc=None, recall_incidents=[None]*3,
                                 ecology_change_sha256=None, ecology_consequence_sha256=None,
                                 **dict.fromkeys(RUN_FLAGS),
                                 **dict.fromkeys(MINIMUM),
                                 intervals=[dict(hour=h, choices=[None]*((h-prev)//5), **dict.fromkeys(INTERVAL))
                                            for prev, h in zip((0,) + HOURS, HOURS)]))
    form = dict(schema="S108.v2", stage=stage, source="pending", candidate_sha256=None,
                campaign_lock_sha256=None, scripted=scripted, runs=runs)
    if stage == "H":
        form["rehearsal_digest"] = None
    return form


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key] = value
    return result


def invalid_constant(_):
    raise ValueError("non-finite JSON number")


def read(path):
    record = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique,
                        parse_constant=invalid_constant)
    if type(record) is not dict:
        raise ValueError("expected a JSON object")
    return record


_CANONICAL_ENCODE = json.JSONEncoder(sort_keys=True, separators=(",", ":"), allow_nan=False).encode


def canonical_form(record):
    return _CANONICAL_ENCODE(record).encode("utf-8")


def form_digest(record):
    """Bind a validated stage's claims, candidate and evidence without hashing JSON whitespace."""
    return sha256(canonical_form(record)).hexdigest()


def receipt_copies(digest):
    return tuple(digest.encode("ascii") + suffix for suffix in (b"", b"\n", b"\r\n"))


def fields(row, expected, where):
    if type(row) is not dict:
        raise ValueError(f"{where} must be an object")
    if row.keys() == expected.keys():
        return
    missing = expected.keys() - row.keys()
    if missing:
        raise ValueError(f"{where} missing fields " + ", ".join(sorted(missing)))
    raise ValueError(f"{where} contains unexpected fields. Use only the template fields")


def cells(rows, expected, where):
    if type(rows) is not list:
        raise ValueError(f"{where} must be an array")
    todo = {(r["route"], r["magic"]): r for r in expected}
    for i, row in enumerate(rows):
        fields(row, expected[0], f"{where}[{i}]")
        key = row["route"], row["magic"]
        if not all(type(k) is str for k in key) or key not in todo:
            raise ValueError(f"{where}[{i}] unexpected or duplicate route/magic pair")
        cell = todo.pop(key)
        label = f"{where}.{key[0]}/{key[1]}"
        if (row["tier"], row["os"]) != (cell["tier"], cell["os"]):
            raise ValueError(f"{label} requires {cell['tier']} on {cell['os']}")
        yield row, label
    if todo:
        raise ValueError(f"{where} missing " + ", ".join("/".join(key) for key in todo))


def timestamp(value, where):
    if type(value) is not str or not UTC_SECOND.fullmatch(value):
        raise ValueError(f"{where} requires UTC YYYY-MM-DDTHH:MM:SSZ")
    try:
        return datetime.fromisoformat(value[:-1] + "+00:00")
    except ValueError:
        raise ValueError(f"{where} invalid calendar time") from None


_WS = frozenset(b" \t\r\n")
_STRUCT = frozenset(b"{}[]:,\" \t\r\n")


class _CandidateScanner:
    """Streaming structural JSON scanner for form-reuse verification.

    Preserves string literals verbatim (no regex whitespace mangling), strips
    whitespace outside strings, rejects duplicate keys at every nesting depth
    even past 8x padding, and aborts immediately on unknown top-level keys or
    non-JSON bytes.
    """

    def __init__(self, form_keys, max_bytes, path):
        self.form_keys = form_keys
        self.max_bytes = max_bytes
        self.path = path
        self.buf = bytearray()
        self.too_big = False
        self.aborted = False
        self.array_ready = False  # an array may take a primitive (after [ or a comma)
        self.done = False
        self.dup_detected = False
        self.top_keys = set()
        self.in_str = False
        self.esc = False
        self.capturing_key = False
        self.key_buf = bytearray()
        self.max_key_bytes = 256
        # Stack entries: None for array, or [expect, seen_keys_set] for object.
        # expect: 0=key_or_end, 1=colon, 2=value, 3=comma_or_end.
        self.stack = []
        self.in_prim = False

    def _emit(self, data):
        if not self.too_big:
            self.buf.extend(data)
            if len(self.buf) > self.max_bytes:
                self.too_big = True
                self.buf.clear()

    def _append_key(self, data):
        self.key_buf.extend(data)
        if len(self.key_buf) > self.max_key_bytes:
            self.key_buf.clear()
            self.capturing_key = False
            self.aborted = True
            self.dup_detected = False
            return False
        return True

    def _finish_key(self):
        raw = bytes(self.key_buf)
        self.key_buf.clear()
        self.capturing_key = False
        if b"\\" not in raw:
            try:
                key = raw[1:-1].decode("utf-8")
            except UnicodeDecodeError:
                self.aborted = True
                return False
        else:
            try:
                key = json.loads(raw.decode("utf-8"))
            except (ValueError, UnicodeDecodeError):
                self.aborted = True
                return False
        if len(self.stack) == 1:
            if key.encode("utf-8") not in self.form_keys:
                self.aborted = True
                self.dup_detected = False
                return False
            self.top_keys.add(key)
        seen = self.stack[-1][1]
        if key in seen:
            self.dup_detected = True
        else:
            seen.add(key)
        self.stack[-1][0] = 1
        return True

    def feed(self, chunk):
        if self.aborted:
            return
        n = len(chunk)
        i = 0
        ws = _WS
        struct_bytes = _STRUCT
        while i < n:
            if self.in_str:
                if self.esc:
                    b = chunk[i:i + 1]
                    self._emit(b)
                    if self.capturing_key and not self._append_key(b):
                        return
                    self.esc = False
                    i += 1
                    continue
                q = chunk.find(b'"', i)
                bs = chunk.find(b"\\", i)
                if bs != -1 and (q == -1 or bs < q):
                    seg = chunk[i:bs + 1]
                    self._emit(seg)
                    if self.capturing_key and not self._append_key(seg):
                        return
                    self.esc = True
                    i = bs + 1
                    continue
                if q != -1:
                    seg = chunk[i:q + 1]
                    self._emit(seg)
                    if self.capturing_key:
                        if not self._append_key(seg) or not self._finish_key():
                            return
                    self.in_str = False
                    i = q + 1
                    continue
                seg = chunk[i:]
                self._emit(seg)
                if self.capturing_key and not self._append_key(seg):
                    return
                return

            b = chunk[i]
            if b in ws:
                self.in_prim = False
                i += 1
                while i < n and chunk[i] in ws:
                    i += 1
                continue

            if self.done:
                self.aborted = True
                return

            if b == 34:  # '"'
                if self.in_prim:
                    self.aborted = True
                    return
                if not self.stack:
                    self.aborted = True
                    return
                top = self.stack[-1]
                if top is not None:
                    if top[0] == 0:
                        self.capturing_key = True
                        self.key_buf.clear()
                        self.key_buf.append(34)
                    elif top[0] == 2:
                        top[0] = 3
                    else:
                        self.aborted = True
                        return
                self._emit(b'"')
                self.in_str = True
                self.esc = False
                i += 1
                continue

            if b == 123:  # '{'
                self.in_prim = False
                if self.stack:
                    top = self.stack[-1]
                    if top is not None:
                        if top[0] != 2:
                            self.aborted = True
                            return
                        top[0] = 3
                if len(self.stack) >= 64:
                    self.aborted = True
                    return
                self.stack.append([0, set()])
                self._emit(b"{")
                i += 1
                continue

            if b == 125:  # '}'
                self.in_prim = False
                if not self.stack or self.stack[-1] is None or self.stack[-1][0] not in (0, 3):
                    self.aborted = True
                    return
                self.stack.pop()
                self._emit(b"}")
                if not self.stack:
                    self.done = True
                i += 1
                continue

            if b == 91:  # '['
                self.in_prim = False
                if not self.stack:
                    self.aborted = True
                    return
                top = self.stack[-1]
                if top is not None:
                    if top[0] != 2:
                        self.aborted = True
                        return
                    top[0] = 3
                if len(self.stack) >= 64:
                    self.aborted = True
                    return
                self.stack.append(None)
                self.array_ready = True
                self._emit(b"[")
                i += 1
                continue

            if b == 93:  # ']'
                self.in_prim = False
                if not self.stack or self.stack[-1] is not None:
                    self.aborted = True
                    return
                self.stack.pop()
                self._emit(b"]")
                i += 1
                continue

            if b == 58:  # ':'
                self.in_prim = False
                if not self.stack or self.stack[-1] is None or self.stack[-1][0] != 1:
                    self.aborted = True
                    return
                self.stack[-1][0] = 2
                self._emit(b":")
                i += 1
                continue

            if b == 44:  # ','
                self.in_prim = False
                if not self.stack:
                    self.aborted = True
                    return
                top = self.stack[-1]
                if top is not None:
                    if top[0] != 3:
                        self.aborted = True
                        return
                    top[0] = 0
                else:
                    self.array_ready = True
                self._emit(b",")
                i += 1
                continue

            # Primitive token (number, true, false, null).
            if not self.stack:
                self.aborted = True
                return
            top = self.stack[-1]
            if not self.in_prim:
                if top is not None:
                    if top[0] != 2:
                        self.aborted = True
                        return
                    top[0] = 3
                elif not self.array_ready:
                    self.aborted = True
                    return
                self.array_ready = False
                self.in_prim = True
            start = i
            i += 1
            while i < n and chunk[i] not in struct_bytes:
                i += 1
            self._emit(chunk[start:i])


class Review:
    """Keep identity and evidence checks shared across the stages under review."""

    def __init__(self):
        self.used = {}
        self.blobs = {}
        self.forms = {}
        self.reserved = {}
        self.form_keys = set()
        self.form_key_sets = set()
        self.max_form_bytes = 0
        self.missing = []
        self.issues = []
        self.now = datetime.now(timezone.utc)
        self.last_rehearsal_recall = None
        self.repairs = {}  # form label -> cell -> (candidate, impact report, reruns)
        self.ratings = {}  # form label -> [ratings below 3, all ratings]

    def require(self, condition, where, message):
        if not condition:
            self.issues.append(f"{where} {message}")

    def identity(self, name, value, path):
        size = 16 if name.endswith("_id") else 64
        if (type(value) is not str or len(value) != size
                or not LOWER_HEX.fullmatch(value) or int(value, 16) == 0):
            raise ValueError(f"{path} requires {size} lowercase hex digits, nonzero")
        # Canonical outcomes and candidate manifests can legitimately recur.
        # Play logs, recall records, scripted traces and opaque IDs cannot.
        role = "ending" if name.startswith("ending_") else name
        if value in self.reserved:
            raise ValueError(f"{path} reuses a {self.reserved[value]} as evidence")
        if value in self.used:
            previous_role, previous_path = self.used[value]
            shared = (role in ("candidate_sha256", "campaign_lock_sha256", "ending")
                      or role.endswith((" impact report", " rerun sample")))
            if previous_role != role or not shared:
                raise ValueError(f"{path} duplicates {previous_path}")
        self.used[value] = role, path
        if size == 64:
            self.blobs[value] = path

    def reserve_form(self, digest):
        """Even --digest alone knows the declared form and receipt hashes."""
        entries = {digest: "completed form"}
        for copy in receipt_copies(digest):
            entries[sha256(copy).hexdigest()] = "witness receipt"
        for value, role in entries.items():
            if value in self.blobs:
                raise ValueError(f"{self.blobs[value]} reuses a {role} as evidence")
        self.reserved.update(entries)

    def retain_form(self, label, record):
        body = canonical_form(record)
        digest = sha256(body).hexdigest()
        self.reserve_form(digest)
        self.form_keys.update(key.encode("utf-8") for key in record)
        self.form_key_sets.add(frozenset(record))
        self.max_form_bytes = max(self.max_form_bytes, len(body))
        self.forms[label] = digest

    def validate(self, row, where, source):
        times = {}
        for name, value in row.items():
            if name in ("route", "magic", "tier", "os", "hour", "intervals", "choices", "recall_incidents"):
                continue
            path = f"{where}.{name}"
            if value is None:
                if source == "human":
                    raise ValueError(f"{path} missing in human record")
                self.missing.append(path)
            elif name.endswith(("_sha256", "_id")):
                self.identity(name, value, path)
            elif name.endswith("_utc"):
                times[name] = timestamp(value, path)
                if times[name] > self.now and source == "human":
                    raise ValueError(f"{path} is in the future")
            elif name == "ambient_stale_indices":
                if type(value) is not list:
                    raise ValueError(f"{path} requires strictly increasing zero-based indices")
                previous = -1
                for index in value:
                    if type(index) is not int or index <= previous:
                        raise ValueError(f"{path} requires strictly increasing zero-based indices")
                    previous = index
                if value and value[0] == 0:
                    raise ValueError(f"{path} first eligible beat cannot be stale")
            elif name in RUN_FLAGS:
                if type(value) is not bool:
                    raise ValueError(f"{path} requires a boolean")
                self.require(value, path, "must be true")
            else:
                if type(value) is not int or value < 0:
                    raise ValueError(f"{path} requires a nonnegative integer")
                if name in ("fun", "agency") and not 1 <= value <= 5:
                    raise ValueError(f"{path} requires a 1–5 rating")
                if name in ("unaided_navigation", "blind_cultures") and value > 3:
                    raise ValueError(f"{path} exceeds three trials")
                if name == "longest_callback_delay_seconds" and value > HOURS[-1]*3600:
                    raise ValueError(f"{path} exceeds campaign duration")
                if name in MINIMUM:
                    self.require(value >= MINIMUM[name], path, f"needs at least {MINIMUM[name]}")
                if name in ("breaches", "mandatory_grind_minutes", "missing_encounters", "stale_consequential"):
                    self.require(value == 0, path, "must be zero")
                if name in ("ambient_beats", "consequential_beats"):
                    self.require(value > 0, path, "requires a nonempty eligible sample")
                if name == "reference_seconds":
                    self.require(value == 360000, path, "requires 100 scripted hours")
        return times

    def check_choices(self, counts, expected, at, source):
        if type(counts) is not list or len(counts) != expected:
            raise ValueError(f"{at}.choices requires one count per five-hour block")
        for i, count in enumerate(counts):
            if type(count) is int and count > 0:
                continue
            block = f"{at}.choices[{i}]"
            self.validate({"count": count}, block, source)
            self.require(count != 0, block, "requires a consequential choice in this five-hour block")

    def script(self, row, label, source):
        """Report D37 for this trace only. Classifications still need independent review."""
        self.validate(row, label, source)
        self.check_choices(row["choices"], HOURS[-1]//5, label, source)
        if row["ending_a_sha256"] is not None:
            self.require(row["ending_a_sha256"] != row["ending_b_sha256"], label, "identical paired endings")
        consequential = row["consequential_beats"]
        if consequential is not None and (row["stale_consequential"] or 0) > consequential:
            raise ValueError(f"{label} stale consequential count exceeds eligible count")
        if consequential is not None:
            # Each distinct decision in the continuous reference run is a D37 beat.
            self.require(sum(c for c in row["choices"] if c is not None) <= consequential,
                         label, "consequential_beats must include all counted choices")
        ambient, indices = row["ambient_beats"], row["ambient_stale_indices"]
        worst = None
        if ambient is not None and indices is not None:
            if indices and indices[-1] >= ambient:
                raise ValueError(f"{label} stale index outside eligible ambient sample")
            self.require(len(indices)*5 <= ambient, label, "more than 20% stale ambient beats")
            if ambient >= 20:
                # One more index can improve the maximum by at most one.
                # The closest such group ends here and starts worst places back.
                worst = 0
                for right, index in enumerate(indices):
                    if index - indices[right - worst] < 20:
                        worst += 1
                        # Distinct integer positions exhaust a 20-beat window.
                        # Validation and the overall ratio already cover the tail.
                        if worst == 20:
                            break
                self.require(worst <= 4, label, "more than four stale ambient beats in a window of 20")
        return dict(route=row["route"], magic=row["magic"], reference_seconds=row["reference_seconds"],
                    ambient_beats=ambient, stale_ambient=len(indices) if indices is not None else None,
                    worst_window_stale=worst, consequential_beats=consequential,
                    stale_consequential=row["stale_consequential"], excluded_beats=row["excluded_beats"],
                    missing_encounters=row["missing_encounters"])

    def checkpoint(self, row, at, source, stage, previous_hour, last):
        """Check the same active clock and interview boundaries in both S108 arms."""
        times = self.validate(row, at, source)
        start, end = times.get("start_utc"), times.get("end_utc")
        if stage == "H" and not previous_hour and start and self.last_rehearsal_recall:
            self.require(start > self.last_rehearsal_recall, at, "must start after all S recalls")
        if start and last:
            if start < last:
                raise ValueError(f"{at} overlaps preceding interval")
            self.require(start > last, at, "no pause for the previous checkpoint interview")
        seconds = row["active_seconds"]
        if start and end:
            elapsed = (end - start) // timedelta(seconds=1)
            if elapsed <= 0 or elapsed < (seconds or 0):
                raise ValueError(f"{at} invalid elapsed time for logged active seconds")
            # A restore can precede the first active instant. Two verified
            # returns require at least one interruption inside this interval.
            # The worksheet supplies no minimum load or interview duration.
            # Clock-only probes omit this field. Full forms check their
            # required keys before reaching the shared clock helper.
            if (row.get("cold_restores") or 0) > 1:
                self.require(seconds != elapsed, at, "multiple cold restores without excluded time")
        if seconds is not None:
            target = (row["hour"] - previous_hour) * 3600
            self.require(seconds == target, at, f"expected {target} active seconds")
        return end

    def check_recall(self, stage, label, last, recall):
        if last and recall:
            delay = recall - last
            self.require(timedelta(days=7) <= delay <= timedelta(days=14), label, "recall outside 7–14 days")
        if stage == "S" and recall:
            self.last_rehearsal_recall = max(recall, self.last_rehearsal_recall or recall)

    def record_repairs(self, record, form, stage, known, source):
        """Read the optional list of retained and repeated cells. Call match_candidates next."""
        self.repairs[form] = {}
        if "repairs" not in record:
            return
        where = form + ".repairs"
        repairs = record["repairs"]
        fields(repairs, dict.fromkeys(("sample_sha256", "cells")), where)

        def digest(role, value, path):
            if value is None and source != "human":
                self.missing.append(path)
            else:
                # One report or sample can serve both arms, but only within its stage.
                self.identity(role, value, path)

        digest(stage + " rerun sample", repairs["sample_sha256"], where + ".sample_sha256")
        if type(repairs["cells"]) is not dict or not repairs["cells"]:
            raise ValueError(f"{where}.cells requires at least one retained or repeated cell")
        for cell, row in repairs["cells"].items():
            path = f"{where}.{cell}"
            if cell not in known:
                raise ValueError(f"{path} is not a cell of this form")
            fields(row, dict.fromkeys(REPAIR), path)
            candidate, impact, reruns = (row[k] for k in REPAIR)
            digest("candidate_sha256", candidate, path + ".candidate_sha256")
            if impact is not None:
                self.identity(stage + " impact report", impact, path + ".impact_sha256")
            if reruns is None and source != "human":
                self.missing.append(path + ".reruns")
            elif type(reruns) is not int or reruns < 0:
                raise ValueError(f"{path}.reruns requires a nonnegative integer")
            else:
                self.require(reruns <= MAX_RERUNS, path, f"more than {MAX_RERUNS} reruns")
            self.repairs[form][cell] = candidate, impact, reruns

    def match_candidates(self, form, latest):
        """Compare each listed cell with the stage's latest candidate."""
        for cell, (candidate, impact, reruns) in self.repairs[form].items():
            path = f"{form}.repairs.{cell}"
            if candidate is None or latest is None:
                continue
            if candidate != latest:
                self.require(impact is not None, path, "kept from an earlier candidate without an impact report")
            elif impact is not None or reruns == 0:
                raise ValueError(f"{path} lists a cell of the latest candidate that was not repeated")

    def candidate(self, form, cell, latest):
        return self.repairs[form][cell][0] if cell in self.repairs[form] else latest

    def rate(self, form, label, rows, enough, target):
        """Apply the rating rule of one run. The limit across a stage needs both arms."""
        low = [row["hour"] for row in rows for name in ("fun", "agency")
               if row[name] is not None and row[name] < 3]
        count = self.ratings.setdefault(form, [0, 0])
        count[0] += len(low)
        count[1] += sum(row[name] is not None for row in rows for name in ("fun", "agency"))
        self.require(len(low) <= 1, label, "more than one rating below 3 in one run")
        self.require(HOURS[-1] not in low, label, f"rating below 3 at hour {HOURS[-1]}")
        for name in ("fun", "agency"):
            scores = [row[name] for row in rows]
            if None not in scores:
                self.require(scores[-1] >= 4 and enough(sum(s >= 4 for s in scores), len(scores)),
                             label, f"{name} {target}")

    def campaign(self, run, label, blanks, source, stage):
        recall = self.validate(run, label, source).get("recall_utc")
        incidents = run["recall_incidents"]
        if type(incidents) is not list or len(incidents) != 3:
            raise ValueError(f"{label}.recall_incidents requires three distinct incident hashes")
        for i, digest in enumerate(incidents):
            self.validate({"incident_sha256": digest}, f"{label}.recall_incidents[{i}]", source)
        total = 0
        intervals = run["intervals"]
        if type(intervals) is not list or len(intervals) != len(HOURS):
            raise ValueError(f"{label} requires five intervals")
        previous_hour, last = 0, None
        for row, blank in zip(intervals, blanks):
            hour = blank["hour"]
            at = f"{label}.{hour}h"
            fields(row, blank, at)
            if type(row["hour"]) is not int or row["hour"] != hour:
                raise ValueError(f"{at} expected ordered checkpoint hour {hour}")
            last = self.checkpoint(row, at, source, stage, previous_hour, last)
            total += row["active_seconds"] or 0
            counts = row["choices"]
            self.check_choices(counts, len(blank["choices"]), at, source)
            pursuit = row["pursuit_choices"]
            self.require(pursuit != 0, at, "requires a choice in the assigned pursuit")
            if pursuit is not None and None not in counts and pursuit > sum(counts):
                raise ValueError(f"{at}.pursuit_choices exceeds all consequential choices")
            self.require(row["fresh_activities"] != 0, at, "requires at least one fresh activity")
            self.require(row["player_goals"] != 0, at, "requires at least one player goal")
            previous_hour = hour
        self.check_recall(stage, label, last, recall)
        self.rate(stage, label, intervals, lambda good, _: good >= 4,
                  "requires four ratings ≥4 including 100h")
        if all(row["cold_restores"] is not None for row in intervals):
            self.require(sum(row["cold_restores"] for row in intervals) >= 2 and
                         any(row["cold_restores"] for row in intervals if row["hour"] > 50),
                         label, "requires two cold restores, at least one after 50h")
        return total

    def inspect(self, record):
        if type(record) is not dict:
            raise ValueError("record must be an object")
        if record.get("schema") != "S108.v2":
            raise ValueError("expected S108.v2 with the original campaign lock and witnessed rehearsal")
        expected = template(record.get("stage"))
        if "repairs" in record:
            expected["repairs"] = None
        fields(record, expected, "record")
        stage, source = record["stage"], record["source"]
        if source not in ("pending", "sample", "human"):
            raise ValueError("expected source pending, sample or human")
        self.validate({k: record[k] for k in ("candidate_sha256", "campaign_lock_sha256")}, stage, source)
        self.record_repairs(record, stage, stage,
                            {f"{r['route']}/{r['magic']}" for r in expected["runs"]}, source)
        self.match_candidates(stage, record["candidate_sha256"])
        if stage == "H":
            # Refers to the actual S form, already checked independently. No second blob.
            prior = record["rehearsal_digest"]
            if prior is None and source != "human":
                self.missing.append("H.rehearsal_digest")
            elif (type(prior) is not str or not re.fullmatch("[a-f0-9]{64}", prior)
                  or int(prior, 16) == 0):
                raise ValueError("H.rehearsal_digest requires the retained S form digest")
            else:
                self.reserve_form(prior)
        scripts = [self.script(row, label, source)
                   for row, label in cells(record["scripted"], expected["scripted"], stage + ".scripted")]

        total = 0
        for run, label in cells(record["runs"], expected["runs"], stage + ".runs"):
            total += self.campaign(run, label, expected["runs"][0]["intervals"], source, stage)
        if source == "human":
            self.retain_form(stage, record)
        return dict(stage=stage, source=source, scripted_slots=len(record["scripted"]),
                    run_slots=len(record["runs"]), logged_active_seconds=total, scripted_results=scripts,
                    low_ratings=self.ratings[stage][0], ratings=self.ratings[stage][1])

    def check_blob(self, stream, digest, path):
        """Stream even very large traces. Keep only possible copies of a worksheet."""
        actual = sha256()
        scanner = _CandidateScanner(self.form_keys, 8 * self.max_form_bytes, path) if self.forms else None
        started = False
        decoder = None
        for chunk in iter(lambda: stream.read(READ_SIZE), b""):
            if decoder is None and scanner is not None:
                # Even a short first read must include the complete encoding prefix.
                while len(chunk) < 4:
                    extra = stream.read(4 - len(chunk))
                    if not extra:
                        break
                    chunk += extra
            actual.update(chunk)
            if scanner is None or scanner.aborted:
                continue
            # Recognize the same UTF encodings as json.loads(bytes), including
            # a byte order mark. Hash the original bytes regardless of encoding.
            if decoder is None:
                encoding = json.detect_encoding(chunk)
                if encoding == "utf-8":
                    decoder = False
                else:
                    decoder = codecs.getincrementaldecoder(encoding)()
            if decoder:
                try:
                    chunk = decoder.decode(chunk).encode("utf-8")
                except UnicodeError:
                    scanner = None
                    continue
            if not started:
                chunk = chunk.lstrip(b" \t\r\n")
                if not chunk:
                    continue
                if not chunk.startswith(b"{"):
                    scanner = None
                    continue
                fields = FIRST_FIELDS.match(chunk[:256])
                if fields and any(key is not None and key not in self.form_keys for key in fields.groups()):
                    scanner = None
                    continue
                started = True
            scanner.feed(chunk)
        if actual.hexdigest() != digest:
            raise ValueError(f"{path} artifact SHA-256 mismatch")
        if scanner is not None and not scanner.aborted:
            if decoder:
                try:
                    tail = decoder.decode(b"", final=True)
                except UnicodeError:
                    return
                if tail:
                    tail_bytes = tail.encode("utf-8")
                    if not started:
                        tail_bytes = tail_bytes.lstrip(b" \t\r\n")
                        if not tail_bytes or not tail_bytes.startswith(b"{"):
                            return
                        started = True
                    scanner.feed(tail_bytes)
            if scanner.aborted or not scanner.done:
                return
            if scanner.dup_detected:
                if frozenset(scanner.top_keys) in self.form_key_sets:
                    raise ValueError(f"{path} duplicate JSON key")
                return
            if not scanner.too_big and scanner.buf:
                try:
                    record = json.loads(scanner.buf.decode("utf-8"),
                                        object_pairs_hook=unique,
                                        parse_constant=invalid_constant)
                    reserved = form_digest(record) in self.forms.values()
                except (ValueError, RecursionError):
                    # Ordinary evidence need not be JSON.
                    return
                if reserved:
                    raise ValueError(f"{path} reuses a completed form as evidence")

    def rehash(self, artifacts):
        if not artifacts.is_dir():
            raise ValueError("--artifacts requires a directory of SHA-256 named files")

        def signature(info):
            return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns

        def snapshot_path(filepath, path, witness=False):
            try:
                info = os.lstat(filepath)
            except FileNotFoundError:
                info = None
            if info and S_ISREG(info.st_mode) and (witness or info.st_size):
                return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns
            if witness:
                raise ValueError(f"{path} requires the independently retained form digest")
            raise ValueError(f"{path} missing or empty regular artifact")

        def unchanged(observed, expected, path):
            if observed != expected:
                raise ValueError(f"{path} artifact changed during review")

        def reader(name, flags):
            # Avoid following a replacement symlink or blocking on a pipe
            # between inventory and open. Also check the descriptor itself.
            return os.open(name, flags | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0))

        base_dir = os.fspath(artifacts)
        # Compare with separately retained witness copies before streaming large traces.
        # A local match alone cannot establish custody or authenticate a witness.
        receipts = {}
        for stage, digest in self.forms.items():
            fname = f"{stage}.sha256"
            fpath = os.path.join(base_dir, fname)
            receipts[fpath] = (fname, snapshot_path(fpath, fname, witness=True))
            with open(fpath, "rb", opener=reader) as stream:
                unchanged(signature(os.fstat(stream.fileno())), receipts[fpath][1], fname)
                retained = stream.read(67)  # 64 hex digits, optional CRLF, one byte to detect extra data
            if retained not in receipt_copies(digest):
                raise ValueError(f"{fname} form digest mismatch or invalid format")
        # Find missing evidence before streaming any of the multi-hour traces.
        blob_paths = {d: os.path.join(base_dir, d) for d in self.blobs}
        pending = {d: snapshot_path(blob_paths[d], path) for d, path in self.blobs.items()}

        def verify_one(item):
            digest, path = item
            with open(blob_paths[digest], "rb", opener=reader) as stream:
                unchanged(signature(os.fstat(stream.fileno())), pending[digest], path)
                self.check_blob(stream, digest, path)

        total_bytes = sum(info[2] for info in pending.values())
        workers = min(16, os.cpu_count() or 4, len(self.blobs))
        if workers > 1 and total_bytes >= 256 * 1024:
            with ThreadPoolExecutor(max_workers=workers) as pool:
                for _ in pool.map(verify_one, self.blobs.items()):
                    pass
        else:
            for item in self.blobs.items():
                verify_one(item)
        # Earlier logs may have been replaced while the last trace was read.
        # This detects ordinary edits, not a substitute for an immutable archive.
        for digest, path in self.blobs.items():
            unchanged(snapshot_path(blob_paths[digest], path), pending[digest], path)
        for fpath, (fname, expected) in receipts.items():
            unchanged(snapshot_path(fpath, fname, witness=True), expected, fname)


def audit_decisions(checks, forms, stream):
    """Check an optional private, sorted extract against the original S108 counts.

    The caller has already validated each worksheet. The digest identifies the
    exact export for independent review. It cannot establish choice semantics.
    """
    claims = {}
    for form in forms:
        if form["source"] != "human":
            raise ValueError("decision audit requires complete human worksheets")
        for arm, field in (("scripted", "trace_sha256"), ("runs", "play_log_sha256")):
            for row in form[arm]:
                label = f"{form['stage']}.{arm}.{row['route']}/{row['magic']}"
                if arm == "scripted":
                    counts, pursuit = row["choices"], None
                else:
                    counts = [n for period in row["intervals"] for n in period["choices"]]
                    pursuit = [period["pursuit_choices"] for period in row["intervals"]]
                claims[row[field]] = label, counts, pursuit

    # Exactly one counter per block or checkpoint. Ordering makes repeated
    # semantic IDs detectable without accumulating an unbounded set of IDs.
    state = {key: ([0]*len(counts), [0]*len(HOURS) if pursuit else None)
             for key, (_, counts, pursuit) in claims.items()}
    digest = sha256()
    previous = None
    invalid = assigned = total = 0
    for number, raw in enumerate(iter(lambda: stream.readline(513), b""), 1):
        if len(raw) > 512:
            raise ValueError(f"decision row {number} exceeds 512 bytes")
        digest.update(raw)
        entry = json.loads(raw.decode("utf-8"), parse_constant=invalid_constant)
        if type(entry) is not list or len(entry) != 5:
            raise ValueError(f"decision row {number} requires five fields")
        source, key, commit, effect, pursuit = entry
        if type(source) is not str or source not in claims:
            raise ValueError(f"decision row {number} unknown source")
        if (type(key) is not str or len(key) != 16 or not LOWER_HEX.fullmatch(key)
                or not int(key, 16) or (previous is not None and (source, key) <= previous)):
            raise ValueError(f"decision row {number} invalid, duplicate or unordered decision ID")
        previous = source, key
        counts, goals = state[source]
        if (type(commit) is not int or not 0 < commit <= len(counts)*BLOCK_US
                or effect is not None and (type(effect) is not int or effect < 0)
                or (pursuit is not None if goals is None else type(pursuit) is not bool)):
            raise ValueError(f"decision row {number} invalid active clock or pursuit flag")
        total += 1
        if effect is None or not commit < effect <= len(counts)*BLOCK_US:
            invalid += 1
            continue
        # A commitment at exactly five hours belongs to block one. The
        # consequence may arrive in a later block but cannot move the credit.
        block = (commit-1) // BLOCK_US
        counts[block] += 1
        if pursuit:
            goals[bisect_left(HOURS, 5*(block+1))] += 1
            assigned += 1
    checks.require(not invalid, "decisions", f"{invalid} missing, early or late consequences")
    for source, (label, counts, pursuit) in claims.items():
        observed, goals = state[source]
        for i, (actual, expected) in enumerate(zip(observed, counts), 1):
            checks.require(actual == expected, label, f"decision count mismatch in block {i}")
        if pursuit:
            for hour, actual, expected in zip(HOURS, goals, pursuit):
                checks.require(actual == expected, label, f"pursuit count mismatch at {hour}h")
    return dict(extract_sha256=digest.hexdigest(), expected_logs=len(claims), rows=total,
                invalid_consequences=invalid, timely_pursuit_choices=assigned)


def review(data, rehearsal=None, artifacts=None, decisions=None):
    """Check a single stage or the joint packet without emitting private IDs."""
    checks = Review()
    summaries = []
    if rehearsal is not None:
        summaries.append(checks.inspect(rehearsal))
        if rehearsal["stage"] != "S" or not isinstance(data, dict) or data.get("stage") != "H":
            raise ValueError("--rehearsal requires an S record and --check requires H for this comparison")
    summaries.append(checks.inspect(data))
    if data["stage"] == "H" and rehearsal is None:
        checks.issues.append("H requires --rehearsal with the complete S record")
    if rehearsal is not None:
        checks.require(data["campaign_lock_sha256"] == rehearsal["campaign_lock_sha256"],
                       "H.campaign_lock_sha256", "campaign lock changed since rehearsal")
        if data["source"] == rehearsal["source"] == "human":
            checks.require(data["rehearsal_digest"] == checks.forms["S"],
                           "H.rehearsal_digest", "different witnessed rehearsal")
    audit = None
    if decisions is not None:
        with decisions.open("rb") as stream:
            audit = audit_decisions(checks, [data] if rehearsal is None else [rehearsal, data], stream)
    if artifacts is not None:
        checks.rehash(artifacts)
    status = "human_review_required"
    if any(s["source"] != "human" for s in summaries):
        status = "no_human_review_packet"
    elif checks.issues:
        status = "targets_unmet"
    elif artifacts is None:
        status = "artifacts_required"
    return dict(status=status, qualification="unverified", stages=summaries, decision_audit=audit,
                checked_artifacts=len(checks.blobs) if artifacts is not None else None,
                matched_form_digests=list(checks.forms) if artifacts is not None else [],
                compared_rehearsal=rehearsal is not None, missing=checks.missing, issues=checks.issues, limits=LIMITS)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--template", choices=("S", "H"), help="print an unfilled JSON schedule")
    action.add_argument("--digest", type=Path, metavar="FILE",
                        help="print a completed human form's digest for independent retention")
    action.add_argument("--check", type=Path, metavar="FILE", help="check a completed or partial JSON schedule")
    parser.add_argument("--rehearsal", type=Path, metavar="FILE", help="required S record for H readiness")
    parser.add_argument("--artifacts", type=Path, metavar="DIR", help="required for review readiness, rehash files named by lowercase SHA-256")
    parser.add_argument("--decisions", type=Path, metavar="JSONL",
                        help="compare a sorted private choice extract for all supplied S108 worksheets")
    parser.add_argument("--json", action="store_true", help="print the report as JSON")
    args = parser.parse_args(argv)
    if not args.check and (args.rehearsal or args.artifacts or args.decisions):
        parser.error("--rehearsal, --artifacts and --decisions require --check")
    if args.template:
        print(json.dumps(template(args.template), indent=2))
        return 0
    try:
        if args.digest:
            if args.json:
                parser.error("--digest prints a single hexadecimal digest without --json")
            checks = Review()
            form = read(args.digest)
            checks.inspect(form)
            if form["source"] != "human":
                raise ValueError("--digest requires a completed human form")
            # Archive failed observations too. This command does not decide readiness.
            print(checks.forms[form["stage"]])
            return 0
        report = review(read(args.check), read(args.rehearsal) if args.rehearsal else None,
                        args.artifacts, args.decisions)
    except (OSError, ValueError, RecursionError) as exc:
        parser.error(str(exc))
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(report["status"], "·", LIMITS)
        audit = report["decision_audit"]
        if audit:
            print("Decision rows", audit["rows"], "· Extract SHA-256", audit["extract_sha256"])
        else:
            print("Decision extract not checked")
        for row in report["stages"]:
            print(f"{row['stage']} ({row['source']}) · {row['scripted_slots']} scripted slots · "
                  f"{row['run_slots']} campaign slots · {row['logged_active_seconds']} logged active seconds")
        print("Rehearsal comparison", "included" if args.rehearsal else "omitted",
              "· Form digests matched", ", ".join(report["matched_form_digests"]) or "none",
              "· Artifacts rehashed", report["checked_artifacts"] if args.artifacts else "none")
        if report["missing"]:
            print(len(report["missing"]), "blank fields, starting with", *report["missing"][:3])
        for issue in report["issues"]:
            print("  -", issue)
    return int(report["status"] != "human_review_required")


if __name__ == "__main__":
    sys.exit(main())
