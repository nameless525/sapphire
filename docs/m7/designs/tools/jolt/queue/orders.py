#!/usr/bin/env python3
"""Check the memory orders of the circular pair queue against the C++20 memory model.

ThreadSanitizer cannot do this: with atomic slots a missing order is not a data race.

The program reads the orders from lifetime.patch and from the shipping pair-ring.patch. It lists every execution of a small queue. One producer writes
pairs 0..M-1 into Q slots. Each of the first N pairs has its own reader, which loads the read index, the write
index and the slot, and then claims the pair with a compare-and-swap. A model execution is consistent when
happens-before has no cycle and agrees with the coherence order of each variable. It is wrong when a winning
reader holds a pair other than the one it claimed.

Left out, because each can only add happens-before edges and so removes executions: failed claims, empty
queues, inline pairs and two pairs handled by one thread. The model does not ask for an order between a load and
a later store of the same thread (load buffering). C++ and ARM64 permit that reordering.
"""
import itertools
from pathlib import Path
import re

HERE = Path(__file__).resolve().parent
PATCHES = (HERE / "lifetime.patch", HERE.parent / "patches/pair-ring.patch")
ACCESS = re.compile(r"(mReadIdx|mWriteIdx|mBits|mBodyPairs\[[^;\]]*\])\.(load|store|compare_exchange_\w+)\(([^;]*?memory_order_[^;]*?)\)")
# Every queue access that a patch adds, in program order, with the name of its order here.
# Only the producer's own index loads and the slot itself may be relaxed without a control.
EXPECTED = (("mWriteIdx", "load", None), ("mWriteIdx", "load", None), ("mReadIdx", "load", "free"),
            ("slot", "store", None), ("mWriteIdx", "store", "publish"), ("mReadIdx", "load", None),
            ("mWriteIdx", "load", "observe"), ("slot", "load", None), ("mReadIdx", "compare_exchange_weak", "claim"))
RELEASE, ACQUIRE = {"release", "acq_rel", "seq_cst"}, {"acquire", "acq_rel", "seq_cst"}
SIZES = ((1, 3), (2, 4))  # (Q, M)


def read(patch):
    """Return the orders {free, publish, observe, claim} of the four accesses that must synchronize."""
    added = "\n".join(line[1:] for line in patch.splitlines() if line.startswith("+"))
    found = [(m[1] if m[1].endswith("Idx") else "slot", m[2], re.findall(r"memory_order_(\w+)", m[3])) for m in ACCESS.finditer(added)]
    if [(v, op) for v, op, _ in found] != [(v, op) for v, op, _ in EXPECTED]:
        raise ValueError("the queue accesses of the patch changed: review EXPECTED and the model")
    return {name: orders[0] for (_, _, name), (_, _, orders) in zip(EXPECTED, found) if name}


def consistent(order, pushes, seen, writes, victim, slot):
    """Is there a C++20 execution in which push i read index seen[i], the reader of pair r saw write index
    writes[r], and the reader of pair `victim` got the value of push `slot` (-1: never written)?"""
    events = []  # (variable, position); a write at p has position 2p, a read of it 2p + 1
    before = []  # bit set of the events that happen after event i
    def add(variable, position, previous=None):
        events.append((variable, position))
        before.append(0)
        if previous is not None:
            before[previous] |= 1 << (len(events) - 1)
        return len(events) - 1
    q, m = pushes
    free, stores, last = [], [], None
    for i in range(m):
        free.append(add("read", 2 * seen[i] + 1, last))
        last = add(i % q, 2 * (i // q + 1), free[-1])
        stores.append(add("write", 2 * (i + 1), last))
        last = stores[-1]
    claims = []
    for r, w in enumerate(writes):
        last = add("read", 2 * r + 1)
        last = look = add("write", 2 * w + 1, last)
        if order["publish"] in RELEASE and order["observe"] in ACQUIRE:
            before[stores[w - 1]] |= 1 << look
        if r == victim:
            last = add(r % q, 2 * (slot // q + 1) + 1 if slot >= 0 else 1, last)
        claims.append(add("read", 2 * (r + 1), last))
    if order["claim"] in RELEASE:
        # Later claims are read-modify-writes, so they belong to the release sequence of earlier ones.
        for i, k in enumerate(seen):
            if order["free"] in ACQUIRE:
                for claim in claims[:k]:
                    before[claim] |= 1 << free[i]
        if order["claim"] in ACQUIRE:
            for a, b in itertools.combinations(claims, 2):
                before[a] |= 1 << b
    for k in range(len(events)):
        for i in range(len(events)):
            if before[i] >> k & 1:
                before[i] |= before[k]
    for i, (variable, position) in enumerate(events):
        for j, (other, later) in enumerate(events):
            if before[i] >> j & 1 and (i == j or variable == other and position > later):
                return False
    return True


def executions(order, q, m):
    """Count the consistent executions of a queue with a right and with a wrong pair."""
    right = wrong = 0
    for n in range(1, m + 1):
        # A read index above the own write index wraps the difference, and the pair then runs inline.
        choices = [range(max(0, i - q + 1), min(i, n) + 1) for i in range(m)]
        for seen in itertools.product(*choices):
            for writes in itertools.product(*(range(r + 1, m + 1) for r in range(n))):
                for victim in range(n):
                    for slot in (-1, *range(victim % q, m, q)):
                        if consistent(order, (q, m), seen, writes, victim, slot):
                            right += slot == victim
                            wrong += slot != victim
    return right, wrong


def total(order):
    return tuple(map(sum, zip(*(executions(order, q, m) for q, m in SIZES))))


def verify(patches=None):
    """Require no wrong pair with the orders of each patch, and a wrong pair when any one of them is missing."""
    found = [read(patch) for patch in patches or [path.read_text() for path in PATCHES]]
    lines = []
    for order in [order for i, order in enumerate(found) if order not in found[:i]]:
        right, wrong = total(order)
        if wrong or not right:
            raise ValueError(f"orders {order}: {wrong} executions give a reader the wrong pair, {right} the right one")
        lines.append(f"orders {order}: {right} executions, no wrong pair")
        for name, weak in (("free", "relaxed"), ("publish", "relaxed"), ("observe", "relaxed"), ("claim", "acquire")):
            _, wrong = total({**order, name: weak})
            if not wrong:
                raise ValueError(f"control {name}={weak} gives no wrong pair")
            lines.append(f"control {name}={weak}: {wrong} executions with a wrong pair")
    return lines


if __name__ == "__main__":
    print("\n".join(verify()))
