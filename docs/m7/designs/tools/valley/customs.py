"""Two independent freight fittings learned from direct observation.

Each private three-bit history is oldest first, newest in bit zero. Its
starting value represents three prior witnessed trials in the authored
fixture. There is no shared convention variable. The two patterns actually
presented at the packing bench are public demonstrations.
"""

PATTERNS = ("loop", "cross")
UNDECIDED = (-1, -1)
_MAJORITY = (0, 0, 0, 1, 0, 1, 1, 1)


def choose(history, decision, *, reference=False):
    if decision != -1:
        return decision
    if reference:
        witnessed = [int(digit) for digit in format(history, "03b")]
        return int(witnessed.count(1) > witnessed.count(0))
    return _MAJORITY[history]


def fit(histories, decisions=UNDECIDED, sample=(), *, reference=False):
    """Return actual presentations, new personal histories and sample use.

    Ordinary choices are simultaneous. An ordered inspection needs an actual
    sample (sender, pattern) from the previous booking, live permission from
    both parties, and an unchanged pattern. It cannot override adoption.
    """
    if reference:
        rows = [[int(bit) for bit in format(history, "03b")] for history in histories]
        choices = []
        for index, row in enumerate(rows):
            if decisions[index] == -1:
                choices.append(int(sum(row) >= 2))
            else:
                choices.append(decisions[index])
        inspected = False
        if sample:
            sender, pattern = sample
            if choices[sender] == pattern and decisions[1 - sender] == -1:
                choices[1 - sender] = pattern
                inspected = True
        result = []
        for index, row in enumerate(rows):
            row.pop(0)
            row.append(choices[1 - index])
            result.append(int("".join(map(str, row)), 2))
        return tuple(choices), tuple(result), inspected

    h, k = histories
    a, b = choose(h, decisions[0]), choose(k, decisions[1])
    inspected = False
    if sample:
        sender, pattern = sample
        if sender == 0 and a == pattern and decisions[1] == -1:
            b, inspected = a, True
        elif sender == 1 and b == pattern and decisions[0] == -1:
            a, inspected = b, True
    return (a, b), (((h << 1) & 7) | b, ((k << 1) & 7) | a), inspected


def relief(histories, decisions, role, technique, *, reference=False):
    """One replacement uses her own demonstrated technique on this shift.

    Only the remaining incumbent observes a new counterpart. The absent
    original holder's decisions and private history remain untouched.
    """
    if reference:
        pair = [technique, technique]
        updated = list(histories)
        for index in (0, 1):
            if role == index + 1:
                continue
            row = [int(bit) for bit in format(histories[index], "03b")]
            pattern = decisions[index] if decisions[index] >= 0 else int(sum(row) >= 2)
            pair[index] = pattern
            updated[index] = 4 * row[1] + 2 * row[2] + technique
        return tuple(pair), tuple(updated)
    h, k = histories
    if role == 1:
        return (technique, choose(k, decisions[1])), (h, ((k << 1) & 7) | technique)
    return (choose(h, decisions[0]), technique), (((h << 1) & 7) | technique, k)
