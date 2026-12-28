"""Nell brings the wrong strap. A private Studio replay of one Valley workshop."""

from dataclasses import dataclass
from pathlib import Path
import sys
from typing import NamedTuple

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from recollection.oracle import analyze, implications
else:
    from .oracle import analyze, implications

if "." in (__package__ or ""):
    from ..test_m7_disclosure import Proof, witness_view
    from ..test_m7_native_life import known
    from ..valley import customs, society
    from ..valley.fixtures import flag, integer
else:
    from test_m7_disclosure import Proof, witness_view
    from test_m7_native_life import known
    from valley import customs, society
    from valley.fixtures import flag, integer


LISE, NELL = society.HOLDERS[0], society.LEARNER
PAIR = LISE, NELL
ASK = ("ask.yesterday", "silence", "leave")
TRY = ("ask.change", "ask.keep", "silence", "leave")
EARLY, FULL = 0b0011, 0b1011
MAX_DATE = society.LAST_DATE
# Static authoring results for each permitted package. No owner values here.
IMPLICATIONS = {(n, r): implications(n, r) for n, r in ((2, EARLY), (4, EARLY), (4, FULL))}


def history(first=5, bram=(0, 1, 1, 1), *, branch=1, reference=False):
    """Trusted Studio inputs. Returns full *private* cuts for the four fittings."""
    if type(bram) is not tuple or len(bram) != 4:
        raise ValueError("four independent decisions")
    state = society.Society(7, histories=(first, 0), branch=branch)
    cuts = []
    for day in range(1, 8):
        partner = -1 if day < 4 else integer("choice", bram[day - 4], 0, 1)
        control = society.Day(day, day <= 2, repair=False, adopt=(-1, partner))
        state, _ = society.step(state, control, reference=reference)
        if day >= 4:
            cuts.append(state)
    return tuple(cuts)


def workshop(last, demo, *, teach, study, carrier, clearance, cover, packer=-1, reference=False):
    """New, independent decisions. This path has no conversation input."""
    if type(last) is not society.Society or last.day != 7:
        raise ValueError("workshop cut")
    choices = integer("packer", packer, -1, 1), integer("carrier", carrier, 0, 1)
    lesson = society.Day(8, False, repair=False, adopt=choices,
                         teach=int(flag("teach", teach)), study=int(flag("study", study)),
                         clearance=clearance, demonstration=demo)
    later = society.Day(9, False, available=6, willing=6, vacancy=1, cover=int(flag("cover", cover)))
    today, first = society.step(last, lesson, reference=reference)
    tomorrow, second = society.step(today, later, reference=reference)
    return today, first, tomorrow, second


@dataclass(frozen=True)
class Source:
    """For one dated root, one direct maker and Nell's proof membership."""
    direct: bool = True
    disclose: bool = True
    live: bool = True
    revision: int = 1
    expiry: int = 100
    retired: int = 0
    paths: int = 1

    def __post_init__(self):
        for value in (self.direct, self.disclose, self.live):
            flag("source", value)
        integer("proof revision", self.revision, 1, 2**64 - 1)
        integer("withdrawal", self.retired, 0, 2**64 - 1)
        integer("expiry", self.expiry, 1, MAX_DATE)
        integer("paths", self.paths, 0, 2)


@dataclass(frozen=True)
class Visit:
    """Owner predicates at one boundary. An interruption retains none of these."""
    day: int
    session: int
    run: int = 1
    branch: int = 1
    revision: int = 1       # document
    interval: int = 1       # uninterrupted authority and listener binding
    present: tuple = PAIR
    willing: tuple = (True, True)
    clear: bool = True      # present, recognized, able to hear and respond
    ordinary: int = 15      # independently released chronology and rule
    sources: tuple = (Source(), Source(), Source(disclose=False), Source())
    protected: tuple = (2, 4, 64)  # each group must keep all its assignments possible
    joint: bool = True      # separate permission for the full exchange and correlations
    volunteer: bool = True  # Lise wants to answer this question
    speculate: bool = True  # Nell may share this interpretation

    def __post_init__(self):
        if integer("day", self.day, 5, 8) not in (5, 8):
            raise ValueError("meeting date")
        integer("run", self.run, 1, 2**64 - 1)
        for value in (self.branch, self.session, self.revision, self.interval):
            integer("session binding", value, 1, MAX_DATE)
        for value in (self.clear, self.joint, self.volunteer, self.speculate):
            flag("visit", value)
        integer("chronology", self.ordinary, 0, 15)
        if type(self.protected) is not tuple or len(self.protected) > 127:
            raise ValueError("protected groups")
        for group in self.protected:
            integer("protected group", group, 1, 127)
        if (type(self.present) is not tuple or any(type(p) is not str for p in self.present)
                or type(self.willing) is not tuple or len(self.willing) != 2
                or any(type(w) is not bool for w in self.willing)
                or type(self.sources) is not tuple or len(self.sources) != 4
                or any(type(r) is not Source for r in self.sources)):
            raise ValueError("participants or sources")

    def panel(self, turn):
        return (self.run, self.branch, self.day, self.session, self.revision, self.interval,
                integer("turn", turn, 1, 2), NELL)

    def select(self, turn, action):
        panel = self.panel(turn)
        if type(action) is not str or action not in (ASK if turn == 1 else TRY):
            raise ValueError("choice")
        return panel, action


def _bound(choice, panel, options):
    return (type(choice) is tuple and len(choice) == 2 and type(choice[0]) is tuple
            and tuple(map(type, choice[0])) == (int, int, int, int, int, int, int, str)
            and choice[0] == panel and type(choice[1]) is str and choice[1] in options)


class Report(NamedTuple):
    root: tuple
    revision: int
    sign: int


def _project(cuts, visit, requested):
    """Trusted controls check applicability. Only the selected reports leave."""
    if type(visit) is not Visit:
        raise ValueError("visit")
    n = 2 if visit.day == 5 else 4
    axis = (1 << n) - 1
    if (type(cuts) is not tuple or len(cuts) != n or not visit.clear or visit.present != PAIR
            or not all(visit.willing) or not visit.joint or visit.ordinary & axis != axis):
        return None
    groups, unspoken = IMPLICATIONS[n, requested]
    if unspoken or any(g & secret == g for g in groups for secret in visit.protected):
        return None
    reports = []
    for j, state in enumerate(cuts):
        if (type(state) is not society.Society or state.day != 4 + j or state.last_trial != state.day
                or state.opened_on != 4 or state.trials != j + 1 or state.covering or state.samples
                or state.sample or state.decisions[0] != -1 or state.revision != state.built_revision
                or (state.run, state.branch, state.revision) !=
                   (visit.run, visit.branch, cuts[0].revision)):
            return None
        # Dated cuts from different rehearsals can share every stamp. Check
        # continuity privately, including days with no report for Nell.
        if j:
            pair, histories, _ = customs.fit(cuts[j - 1].histories, state.decisions)
            if pair != state.packing or histories != state.histories:
                return None
        if not requested & (1 << j):
            continue
        root = state.run, state.branch, state.built_revision, state.trials, state.day, LISE
        source = visit.sources[j]
        evidence = [(root, root, (LISE,) if source.direct else (), set(PAIR) if source.disclose else {LISE})]
        if not known(LISE, root, evidence, visit.present, (root,) if source.live else ()):
            return None
        proof = Proof(b"Lise", 32767, source.revision, source.expiry)
        rows, _, _ = witness_view([proof] * source.paths, now=visit.day,
                                  retired={proof.key: source.retired})
        if rows != [proof]:
            return None
        reports.append(Report(root, source.revision, state.packing[0]))
    return tuple(reports)


class Line(NamedTuple):
    speaker: str
    intent: str
    text: str


@dataclass(frozen=True)
class Topic:
    """Dated reason to resume. On day five the question closed on interruption."""
    day: int
    session: int
    revision: int
    prior: tuple

    def current(self, visit):
        if self.day == 5:
            return visit.day == 8 and visit.session > self.session
        return (self.day == 8 and
                (visit.day, visit.session, visit.revision) == (8, self.session, self.revision))

    @property
    def guess(self):
        return self.prior[-1].sign

    def question(self):
        word = customs.PATTERNS[self.guess]
        return Line(NELL, "Speculate", f"A {word}, then? Could I try one?")


def opening(cuts, visit):
    """Two verified, acknowledged recollections and an optional tentative guess."""
    prior = _project(cuts, visit, EARLY)
    if prior and visit.speculate:
        return Topic(visit.day, visit.session, visit.revision, prior)
    return None


def _reading(reports, heard):
    # Use only acknowledged reports for the learner. Private preparation
    # may additionally use the single volunteered answer at this meeting.
    signs = sum(r.sign << (r.root[4] - 4) for r in reports)
    released = sum(1 << (r.root[4] - 4) for r in reports)
    return analyze(4, released, signs, heard)


@dataclass(frozen=True)
class Draft:
    """Private answer under review. Never a learner hint or a returned menu."""
    panel: tuple
    topic: Topic
    reports: tuple

    def plan(self):
        return _reading(self.reports, EARLY)


def propose(cuts, topic, visit, choice):
    if (type(visit) is not Visit or not _bound(choice, visit.panel(1), ASK[:1])
            or type(topic) is not Topic or not topic.current(visit) or not visit.volunteer):
        return None
    reports = _project(cuts, visit, FULL)
    if reports and reports[:2] == topic.prior:
        return Draft(visit.panel(1), topic, reports)
    return None


class Reply(NamedTuple):
    line: Line
    panel: tuple
    topic: Topic
    heard: tuple

    def reading(self):
        return _reading(self.heard, FULL if len(self.heard) == 3 else EARLY)

    def prediction(self):
        return self.heard[-1].sign if self.reading().basis else None


def _answer(report):
    word = customs.PATTERNS[report.sign]
    return Line(LISE, "AssertKnown", f"I made a {word} yesterday.")


def present(cuts, draft, commit, delivery, *, acknowledge):
    """Recheck before commitment and before presentation. Suppress on change."""
    flag("acknowledgement", acknowledge)
    if type(draft) is not Draft:
        return None
    for visit in (commit, delivery):
        if draft != propose(cuts, draft.topic, visit, (draft.panel, ASK[0])):
            return None
    heard = draft.reports if acknowledge else draft.topic.prior
    return Reply(_answer(draft.reports[-1]), delivery.panel(2), draft.topic, heard)


def respond(cuts, reply, commit, delivery, choice):
    """An optional personal interpretation. No attendance or lesson credit."""
    if (type(reply) is not Reply or len(reply.heard) != 3 or reply.heard[:2] != reply.topic.prior
            or not _bound(choice, reply.panel, TRY[:2])):
        return None
    for visit in (commit, delivery):
        if (type(visit) is not Visit or not reply.topic.current(visit) or visit.panel(2) != reply.panel
                or not visit.speculate or reply.heard != _project(cuts, visit, FULL)
                or reply.line != _answer(reply.heard[-1])):
            return None
    if choice[1] == TRY[1]:
        word = customs.PATTERNS[reply.topic.guess]
        return Line(NELL, "Speculate", f"Could I try the {word} anyway?")
    guess = reply.prediction()
    if guess is not None and guess != reply.topic.guess:
        word = customs.PATTERNS[guess]
        return Line(NELL, "Speculate", f"I might have it backwards. May I try a {word}?")
    return None


def bench():
    """Price projection, withdrawals and the full directed exchange separately."""
    from dataclasses import replace
    from statistics import median
    from time import perf_counter_ns

    cuts, visit = history(), Visit(8, 2)
    topic = opening(cuts[:2], Visit(5, 1))
    retired = replace(visit, sources=visit.sources[:3] + (Source(retired=1),))
    ask, change = visit.select(1, ASK[0]), visit.select(2, TRY[0])

    def exchange():
        draft = propose(cuts, topic, visit, ask)
        plan = draft.plan()
        reply = present(cuts, draft, visit, visit, acknowledge=True)
        return plan, respond(cuts, reply, visit, visit, change)

    cases = (("project", lambda: _project(cuts, visit, FULL)),
             ("withdrawn", lambda: _project(cuts, retired, FULL)), ("exchange", exchange))
    if cases[0][1]() is None or cases[1][1]() is not None or exchange()[1] is None:
        raise ValueError("unexpected benchmark result")
    times = {label: [] for label, _ in cases}
    for i in range(9):
        k = i % len(cases)
        for label, run in cases[k:] + cases[:k]:
            start = perf_counter_ns()
            for _ in range(1024):
                run()
            times[label].append((perf_counter_ns() - start) / 1024000)
    for label, samples in times.items():
        print(label, f"{median(samples):.2f} us")


def studio():
    cuts = history()
    topic = opening(cuts[:2], Visit(5, 1))
    visit = Visit(8, 2)
    draft = propose(cuts, topic, visit, visit.select(1, ASK[0]))
    reply = present(cuts, draft, visit, visit, acknowledge=True)
    print("Day five")
    print(f"{NELL}  “{topic.question().text}”")
    print("Day eight")
    print(f"{NELL}  “What did you make yesterday?”")
    print(f"{LISE}  “{reply.line.text}”")
    request = respond(cuts, reply, visit, visit, visit.select(2, TRY[0]))
    print(f"{NELL}  “{request.text}”")
    print("Studio comparison with two willing makers and an open bench")
    print("Additional reports needed before and after the answer",
          bin(draft.plan().needed).count("1"), bin(reply.reading().needed).count("1"))
    for demo in (topic.guess, reply.prediction()):
        _, a, _, b = workshop(cuts[-1], demo, teach=True, study=True,
                              carrier=1, clearance=True, cover=True)
        print(customs.PATTERNS[demo].title(), *a.events, *b.events)


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--bench", action="store_true")
    if parser.parse_args().bench:
        bench()
    else:
        studio()
