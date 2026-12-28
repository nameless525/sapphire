"""Whole-task M7 content bookings, in working days after signed S107.Q.

The engineering solver prices the delay to LC8. These separate staff and
studio reservations show how the content work can fit that delay. Real
handoffs, staffing, throughput and signatures remain open evidence.
"""
from collections import Counter, defaultdict

LOCALES = ("en", "ja", "zh-Hans", "zh-Hant", "ko", "es", "fr", "de", "ar")

# One token per writer, one character per uninterrupted task. N = 12 days
# per neighborhood, 6 practice, 4 situation, 3 fixture, 1 closure.
# Each row gives cumulative releases, writer queues, art tasks by duration
# and batch, art slots and translators per target language.
PLANS = {
    34: ((6, 10, 15, 19),
         "3446 34N 433411 43441 43N 443311 44431 444311 4444 44441 4446 446111 4464 46411 46411 4644 6N",
         (7, 8, 5, 0), (1, 0, 4, 12), 17, 4),
    40: ((6, 12, 18, 23),
         "333N 4344311 434441 4344411 444441 444441 4446111 4646 4N41 63344 63444 644411 6444111 64N",
         (7, 8, 5, 0), (2, 0, 4, 11), 16, 3),
    59: ((10, 20, 30, 40),
         "433444344111 443446344 4434634441 4444444611 44N3434111 46444464 6446N1111 644N34111",
         (5, 5, 5, 5), (4, 4, 4, 5), 8, 2),
}

EVIDENCE = {
    "S107.Q": [
        "Require joint, dated LC0, ED7 and GK0 signatures for the same revision before production or LC1–LC17.",
        "Before relying on these dates, demonstrate a route and its neighbors, two locale handoffs and a "
        "complete recording cycle on separate pilot material. Confirm named specialists, equipment, "
        "throughput, stable keys and change costs. Keep ordered Q approval separate.",
    ],
    "batch": [
        "Sign each complete set of story, asset, text and spoken keys with its revision, owners, "
        "dependencies and actual quantities before downstream work. Confirm the modeled partition fits.",
        "Track each delivery through art and sound, eight translations and English recording. "
        "Reopen affected batches, recordings, recooks, captures and checks after any change.",
    ],
    "LC8": [
        "Require all four signed deliveries, accepted outputs and all nine independent locale reviews "
        "on the same revisions before assembly. Record the actual completion and approval times.",
        "Price retakes, localized performances, eight alignment suites and integration separately. "
        "Keep live LC9 runs and all release evidence.",
    ],
}


def _require(test, message):
    if not test:
        raise ValueError(message)


def _duration(item):
    return 12 if item == "N" else int(item)


def audit(days, bookings):
    """Replay occupied days, whole units, per-language coverage and final review."""
    releases, queues, eight, four, artists, per_language = PLANS[days]
    writers = queues.split()
    staff = dict(writing=len(writers), art=artists, translation=8 * per_language, review=9, studio=1)
    counts = [Counter() for _ in range(days)]
    taken = set()
    writing = defaultdict(list)
    art, translation, studio, review = Counter(), Counter(), Counter(), Counter()
    last = Counter()
    effort = Counter()
    for role, slot, batch, start, end in bookings:
        _require(all(type(n) is int for n in (slot, batch, start, end)) and
                 1 <= slot <= staff.get(role, 0) and 0 <= start < end <= days and
                 (batch == 0 if role == "review" else 1 <= batch <= 4), "Invalid production booking")
        duration = end - start
        if role == "writing":
            _require(end <= releases[batch - 1], "Late writing")
            writing[slot].append((start, batch, duration))
        elif role == "review":
            _require(start == days - 11 and end == days, "Incomplete locale review")
            review[slot] += 1
        else:
            _require(start >= releases[batch - 1] and end <= days - 11, "Outside downstream window")
            if role == "translation":
                locale = LOCALES[1 + (slot - 1) // per_language]
                translation[batch, locale, duration] += 1
            elif role == "art":
                art[batch, duration] += 1
            else:
                studio[batch, duration] += 1
        for day in range(start, end):
            key = role, slot, day
            _require(key not in taken, "Production overlap")
            taken.add(key)
            counts[day][role] += 1
        last[role] = max(last[role], end)
        effort[role] += duration

    _require(Counter("".join(writers)) == {"N": 3, "6": 8, "4": 40, "3": 10, "1": 16},
             "Writing scope changed")
    writer_days = [0] * 4
    for slot, queue in enumerate(writers, 1):
        tasks = sorted(writing[slot])
        _require([n for _, _, n in tasks] == list(map(_duration, queue)), "Writer queue changed")
        for start, batch, duration in tasks:
            _require(batch == 1 or start + duration > releases[batch - 2], "Writing in wrong batch")
            writer_days[batch - 1] += duration
    # 12 locations, 5 phenomena and 3 states at eight days. 8 characters,
    # 3 sound sets and 6 variants at four days.
    _require((sum(eight), sum(four)) == (20, 17) and
             art == Counter({(b, n): count for n, units in ((8, eight), (4, four))
                             for b, count in enumerate(units, 1) if count}), "Art scope changed")
    _require(translation == {(b, locale, 1): 16 for b in range(1, 5) for locale in LOCALES[1:]},
             "Missing or changed translation batch")
    _require(studio == {(b, 4): 1 for b in range(1, 5)}, "Missing or changed recording batch")
    _require(review == dict.fromkeys(range(1, 10), 1), "Review coverage changed")
    _require(max(last[r] for r in ("studio", "art", "translation")) == days - 11 and
             effort == dict(writing=290, art=228, translation=512, review=99, studio=16),
             "Production budget changed")
    people = [sum(c.values()) - c["studio"] for c in counts]
    return dict(days=days, handoffs=list(releases), writer_days=writer_days,
                asset_days=[8 * u + 4 * v for u, v in zip(eight, four)],
                asset_units_8d=list(eight), asset_units_4d=list(four), review_start=days - 11,
                staff=staff, effort=dict(effort), daily_peak_people=max(people),
                daily_mean_people=round(sum(people) / days, 2), peak_studios=max(c["studio"] for c in counts),
                last_day=dict(last), daily_load=[dict(c) for c in counts])


def production(days, full=False):
    """Construct and audit a candidate allocation with separate role-local slots."""
    releases, queues, eight, four, artists, per_language = PLANS[days]
    bookings = []
    free = Counter()

    def book(role, batch, earliest, duration, eligible):
        slot = min(eligible, key=lambda s: free[role, s])
        start = max(earliest, free[role, slot])
        end = free[role, slot] = start + duration
        bookings.append([role, slot, batch, start, end])

    for slot, queue in enumerate(queues.split(), 1):
        for item in queue:
            duration = _duration(item)
            end = free["writing", slot] + duration
            batch = next(b for b, ready in enumerate(releases, 1) if end <= ready)
            book("writing", batch, 0, duration, [slot])
    for b, day in enumerate(releases, 1):
        for duration in [8] * eight[b - 1] + [4] * four[b - 1]:
            book("art", b, day, duration, range(1, artists + 1))
        for i in range(8):
            team = range(1 + i * per_language, 1 + (i + 1) * per_language)
            for _ in range(16):  # 16 x 1,500 words per target per batch
                book("translation", b, day, 1, team)
        book("studio", b, day, 4, [1])  # 400 accepted English lines
    done = max(free.values())
    for slot in range(1, 10):
        book("review", 0, done, 11, [slot])
    result = audit(days, bookings)
    if full:
        result.update(writer_lanes=queues.split(), bookings=bookings,
                      columns=["role", "slot", "batch (0 for review)", "start", "end"],
                      units="Working days after joint S107.Q approval, start inclusive, end exclusive",
                      review_locales=list(LOCALES), translation_locales=list(LOCALES[1:]),
                      translators_per_locale=per_language, words_per_batch=24000,
                      accepted_english_lines_per_batch=400,
                      evidence_required={k: list(v) for k, v in EVIDENCE.items()})
    else:
        del result["daily_load"]
    return result
