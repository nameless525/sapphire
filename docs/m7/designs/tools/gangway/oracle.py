"""Offline differential checks for the two queues. Requires only Python 3.9+."""
from fractions import Fraction
from itertools import chain, combinations
from random import Random
import subprocess
import sys


H = 72
CLEAR = 504
FOREVER = 2**31 - 1
SCALE = 4 * (3 * 2592)**3


def heads(queues, a, b):
    if a < len(queues[0]):
        yield 0, queues[0][a], a + 1, b
    if b < len(queues[1]):
        yield 1, queues[1][b], a, b + 1


def ticks(queues, budget, duration, fixed=None):
    """Solve the finite, adversarial game at EVERY integral time.

    At a tick the gate may wait one more tick or launch a ready head.
    A player can preempt either action, including an intentional wait.
    Each bit of live[p] is a distinct launch time for the preceding
    person. No truncation to a latest start is used in this solver.
    """
    size = tuple(map(len, queues))
    end = max((row[2] for row in chain(*queues)), default=0)
    full = (1 << (end + 1)) - 1
    rows = {}
    for left in range(budget + 1):
        for a in reversed(range(size[0] + 1)):
            for b in reversed(range(size[1] + 1)):
                if (a, b) == size:
                    rows[left, a, b] = (full, full, full)
                    continue
                allowed = []
                for side, (_, ready, due, lag), i, j in heads(queues, a, b):
                    if fixed and fixed[a+b] != "AB"[side]:
                        continue
                    window = (1 << (due + 1)) - (1 << ready)
                    successor = rows[left, i, j][side + 1]
                    allowed.append((side, lag, window & successor))
                if left:
                    # For the empty gate a hold arriving now ends at t+C.
                    # A person launched at s who is still crossing holds
                    # the gate until s+CLEAR, then the hold consumes C.
                    restart = rows[left - 1, a, b][0] >> duration
                    draining = restart >> CLEAR
                else:
                    restart = draining = full

                live = [0, 0]
                waiting = False
                success = [0, 0, 0]
                for t in reversed(range(end + 1)):
                    bit = 1 << t
                    carried = (1 << max(0, t + 1 - CLEAR)) - 1
                    for n, lag, starts in allowed:
                        if starts & bit:
                            waiting = True
                            live[n] |= (1 << max(0, t + 1 - H - lag)) - 1
                            live[1 - n] |= carried
                    waiting = waiting and bool(restart & bit)
                    if waiting:
                        success[0] |= bit
                    # Every predecessor bit considers BOTH branches, player
                    # hold and no hold. The player always has precedence.
                    if restart & bit:
                        interrupt = carried | draining
                    else:
                        interrupt = draining & ~carried
                    for p in (0, 1):
                        if (a, b)[p]:
                            live[p] &= interrupt
                            success[p + 1] |= live[p] & bit
                assert all(not x & (x + 1) for x in success)
                rows[left, a, b] = tuple(success)
    return rows


def latest(queues, budget, rows):
    size = tuple(map(len, queues))
    for k in range(budget + 1):
        for a in range(size[0] + 1):
            for b in range(size[1] + 1):
                for mask in rows[k, a, b]:
                    yield FOREVER if (a, b) == size else mask.bit_length() - 1


def policy(queues, budget, duration, rows, requests):
    """Consider every interruption tick before each actual decision."""
    if not rows[budget, 0, 0][0] & 1:
        return None
    last = None
    a = b = start = now = used = 0
    launches = []
    holds = []
    while (a, b) != tuple(map(len, queues)):
        opts = []
        k = budget - used
        clear = start + CLEAR if last is not None else 0
        for n, (ticket, ready, due, lag), i, j in heads(queues, a, b):
            t = max(now, ready)
            if last is not None:
                t = max(t, start + (H + lag if n == last else CLEAR))
            if t > due or not (rows[k, i, j][n + 1] >> t) & 1:
                continue
            if k and any(not (rows[k - 1, a, b][0] >> (max(q, clear) + duration)) & 1
                         for q in range(now, t + 1)):
                continue
            opts.append((t, ticket, n, i, j))
        assert opts, (a, b, now, last, start, requests)
        t, ticket, side, i, j = min(opts)
        if used < len(requests) and requests[used] <= t:
            begin = max(now, clear, requests[used])
            now = begin + duration
            holds.append((begin, now))
            used += 1
            last = None
        else:
            launches.append((ticket, t))
            a, b, start, now, last = i, j, t, t, side
    return launches, holds


def step(t):
    if t <= 0:
        return 0
    if t <= H // 2:
        return 2 * Fraction(t, H)**2
    if t < H:
        return 1 - 2 * Fraction(H - t, H)**2
    return 1


def launched(t, distance):
    end = (distance + 1) * H // 2
    if t <= H // 2:
        return step(t)
    if t >= end - H // 2:
        return distance - step(end - t)
    return Fraction(2*t, H) - Fraction(1, 2)


def poses(queues, starts, time):
    """Brute force. Sum every preceding queue step for each waiting person."""
    for side, people in enumerate(queues):
        for j, row in enumerate(people):
            age = time - starts[row[0]]
            if age >= 0:
                x = launched(age, 12 + len(people) - j)
            else:
                x = -j
                for r in range(j):
                    delay = sum(other[3] for other in people[r+1:j+1])
                    x += step(time - starts[people[r][0]] - delay)
            u = Fraction(max(0, min(3, x, 12 - x)), 3)
            z = Fraction(3, 4) * (1 - u*u*(3 - 2*u))
            if side:
                x, z = 12 - x, -z
            xx, zz = x * SCALE, z * SCALE
            assert xx == int(xx) and zz == int(zz)
            yield int(xx), int(zz)


def frame_rows(queues, path, times):
    launches, holds = path
    starts = dict(launches)
    for t in times:
        actors = tuple(poses(queues, starts, t))
        for (x, z), (xx, zz) in combinations(actors, 2):
            assert (x-xx)**2 + (z-zz)**2 >= SCALE**2
        if any(begin <= t < end for begin, end in holds):
            assert all(x <= 0 or x >= 12*SCALE for x, _ in actors)
        yield from chain(*actors)


FOUR = (((1, 300, 1320, 12), (3, 480, 1860, 12)),
        ((2, 180, 1020, 12), (4, 180, 1800, 12)))


def four_walkers():
    """All six fixed direction words, with arbitrary waiting and retiming."""
    for word, limit in (("AABB", None), ("ABAB", None), ("ABBA", 48),
                        ("BAAB", 108), ("BABA", 168), ("BBAA", 132)):
        if limit is not None:
            assert ticks(FOUR, 1, limit, word)[1, 0, 0][0] & 1, word
        assert not ticks(FOUR, 1, (limit or 0) + 1, word)[1, 0, 0][0] & 1, word
    rows = ticks(FOUR, 1, 528)
    assert policy(FOUR, 1, 528, rows, (264,)) == (
        [(2, 180), (1, 1212), (3, 1296), (4, 1800)], [(684, 1212)])
    assert policy(FOUR, 1, 528, rows, (265,)) == (
        [(2, 180), (4, 264), (1, 1296), (3, 1380)], [(768, 1296)])
    assert not ticks(FOUR, 1, 529)[1, 0, 0][0] & 1


def examples():
    # Deliberately conflicting, impossible, idle, one-sided and exact ties.
    a = (1, 0, 0, 8)
    b = (16385, 0, 504, 18)
    yield FOUR, 1, 528
    yield FOUR, 1, 529
    yield ((), ()), 2, 10
    yield ((a,), (b,)), 0, 5
    yield ((a,), (b,)), 1, 1
    yield (((1, 0, 10, 18),), ((2, 0, 514, 8),)), 2, 5
    yield (((1, 350, 490, 8),), ((2, 250, 1700, 9),)), 2, 10
    yield (((1, 0, 50, 8), (3, 0, 600, 8)), ((2, 0, 514, 9),)), 0, 5
    yield (((1, 0, 2000, 8), (3, 0, 2000, 8)), ((2, 0, 515, 9),)), 0, 5
    yield (((1, 0, 3000, 8), (3, 0, 3000, 10), (5, 0, 3000, 17)),
           ((2, 0, 3000, 18), (4, 0, 3000, 9))), 2, 100
    yield (((2**64-3, 0, 2280, 9), (2**64-1, 0, 2280, 8)),
           ((1, 0, 2280, 10), (2**32+1, 8, 2280, 15))), 2, 503


def generated(count):
    rng = Random(0xA55A)
    for _ in range(count):
        queues = []
        for side in (0, 1):
            queue = []
            for rank in range(rng.randrange(4)):
                start = rng.choice((0, 1, 79, 80, 90, 503, 504, rng.randrange(1500)))
                end = start + rng.choice((0, 81, 504, 1000, rng.randrange(1600)))
                queue.append((1 + side + 2*rank, start, end, rng.randrange(8, 19)))
            queues.append(tuple(queue))
        yield tuple(queues), rng.randrange(3), rng.choice((1, 10, 100, 504, 510))


def wire(seq):
    return " ".join(map(str, seq))


def check(exe, switch, inputs):
    data = "".join(line + "\n" for line, _ in inputs)
    out = subprocess.run([exe, switch], input=data, check=True, capture_output=True,
                         text=True, timeout=60).stdout.splitlines()
    assert len(out) == len(inputs), (switch, len(out), len(inputs))
    for (line, expected), answer in zip(inputs, out):
        if answer.split() != expected.split():
            first = next((i for i, (want, got) in enumerate(zip(expected.split(), answer.split()))
                          if want != got), None)
            raise AssertionError((switch, line, first, answer[:420], expected[:420]))


def compare(exe=None, count=64):
    four_walkers()
    cases, traces, samples = [], [], []
    points = labels = 0
    for number, (queues, k, c) in enumerate(chain(examples(), generated(count))):
        args = wire(chain(map(len, queues), (k, c), chain.from_iterable(chain(*queues))))
        rows = ticks(queues, k, c)
        want = tuple(latest(queues, k, rows))
        labels += len(want)
        cases.append((args, wire(want)))
        requests = [()]
        if k:
            requests += [(0,), (1,), (504,), (21000,)]
        if k > 1:
            requests += [(0, 0), (0, c), (1, 2), (503, 504)]
        plain = policy(queues, k, c, rows, ())
        if k and plain is not None:
            for _, t in plain[0]:
                for q in range(max(t-1, 0), t+2):
                    requests.append((q,))
                    if k > 1:
                        requests.append((q, q))
        exposed = set(requests)
        if queues == FOUR and c == 528:
            requests.extend((t,) for t in range(1862))
        for request in sorted(set(requests)):
            line = args + " " + wire((len(request), *request))
            path = policy(queues, k, c, rows, request)
            expected = "DENY" if path is None else wire(chain(*path[0]))
            traces.append((line, expected))
            if not path or not path[0] or request not in exposed or (number >= 11 and request):
                continue
            times = {0, 65535}
            for _, tick in path[0]:
                for cut in (0, 17, 36, 72, 80, 90, 504, 540, 576):
                    for offset in (-1, 0, 1):
                        times.add(max(0, tick + cut + offset))
            for start, end in path[1]:
                times.update((start, end - 1, end))
            times = sorted(times)
            points += len(times) * len(path[0])
            samples.append((line + " " + wire((len(times), *times)),
                            wire(frame_rows(queues, path, times))))
    if exe:
        for kind, inputs in (("--oracle", cases), ("--trace", traces), ("--sample", samples)):
            check(exe, kind, inputs)
    return dict(cases=len(cases), labels=labels, traces=len(traces), actor_samples=points)


if __name__ == "__main__":
    print(compare(sys.argv[1]))
