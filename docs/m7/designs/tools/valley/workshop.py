"""Private Valley workshop decisions. Each mask has a specific owner and lifetime.

Relay addresses, directed read-backs, worker decisions and public votes are
different spaces. An address never signs a contract. The scalar paths spell out
the fixture rules without the compiled masks used by the ordinary path.
"""

PRICE = 6
BOARDS = 2
WAGES = (2, 2, 2)  # Packer's jig and sample, carrier's haul, fitter's frame
CONTACTS = (2, 8, 8, 0)  # Foreperson -> clerk. Clerk and weaver -> fitter.
OUTSIDE = (2, 0, 1)


def check_contacts(rows):
    """Each of four adults can personally vouch for up to two other contacts."""
    if type(rows) is not tuple or len(rows) != 4:
        raise ValueError("contacts")
    for actor, row in enumerate(rows):
        if (type(row) is not int or not 0 <= row < 16 or row & (1 << actor)
                or bin(row).count("1") > 2):
            raise ValueError("contacts")


def relay(rows, senders, present, grants=65535, *, reference=False):
    """One paid hop, using current local rows. New recipients cannot send yet.

    A bit represents receipt of the same request. A recipient reached by two
    authorized paths still gets one copy. The caller schedules the next hop.
    """
    if (type(senders) is not int or not 0 <= senders < 16
            or type(present) is not int or not 0 <= present < 16
            or type(grants) is not int or not 0 <= grants < 65536):
        raise ValueError("relay mask")
    if reference:
        recipients = set()
        for person in range(4):
            if not (senders & present & (1 << person)):
                continue
            for other in range(4):
                if (rows[person] & present & (1 << other)
                        and grants & (1 << (4 * person + other))):
                    recipients.add(other)
        return sum(1 << person for person in recipients)

    active = senders & present
    received = 0
    while active:
        low = active & -active
        actor = low.bit_length() - 1
        received |= rows[actor] & (grants >> (4 * actor))
        active ^= low
    return received & present


def applications(proofs, outside=OUTSIDE, *, reference=False):
    """Which roles would apply? A hears B,C. B hears A,C. C hears A,B.

    Only a delivered and still authorized proof for these exact terms counts.
    Ties preserve an outside job. These inclinations convey no willingness.
    """
    if reference:
        result = 0
        for actor, weights in enumerate(((2, 1), (1, 1), (2, 1))):
            benefit = sum(w for j, w in enumerate(weights)
                          if proofs & (1 << (2 * actor + j)))
            if benefit > outside[actor]:
                result |= 1 << actor
        return result
    if outside == OUTSIDE:
        # The strict comparisons reduce to both, either and first respectively.
        return int(proofs & 3 == 3) | (2 if proofs & 12 else 0) | (4 if proofs & 16 else 0)
    a, b, c = outside
    return (int(2 * (proofs & 1) + ((proofs >> 1) & 1) > a)
            | (int(((proofs >> 2) & 1) + ((proofs >> 3) & 1) > b) << 1)
            | (int(2 * ((proofs >> 4) & 1) + ((proofs >> 5) & 1) > c) << 2))


def ballot(materials, short, walkable, opposed, *, reference=False):
    """Posted rules of this council, after lawful admission and title checks.

    The steward requires the full stock, boat owners want a continuing
    shortfall, the hill ward wants pedestrian access. Each can vote against
    the motion independently. A majority cannot waive a delivery check.
    """
    if reference:
        support = []
        for seat, interest in enumerate((materials >= 2, short, walkable)):
            support.append("yes" if interest and not opposed & (1 << seat) else "no")
        return tuple(support), support.count("yes") >= 2
    votes = (int(materials >= BOARDS) | (short << 1) | (walkable << 2)) & ~opposed
    return tuple("yes" if votes & seat else "no" for seat in (1, 2, 4)), votes in (3, 5, 6, 7)
