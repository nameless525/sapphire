"""FIFO contents at every store size, including individual recalls.

Offers arrive with increasing positive serials. The setting is a sealed
Studio comparison of one fixed event stream. No stock-dependent bookings.
Keep one immutable admission rank per live offer in the largest store.
See tools/baskets/expiry.md for the proof and the faster ordered case.
"""
from typing import NamedTuple

from ..fixtures import integer

SERIAL_MAX = (1 << 64) - 1


class _Branch:
    """Path-compressed binary tree of active serials. Leaves are integers."""
    __slots__ = ("left", "right", "bit", "last", "size")

    def __init__(self, left, right, bit):
        self.left, self.right, self.bit = left, right, bit
        self.refresh()

    def refresh(self):
        self.last = _last(self.right)
        self.size = _size(self.left) + _size(self.right)


def _size(node):
    return node.size if isinstance(node, _Branch) else int(node is not None)


def _last(node):
    return node.last if isinstance(node, _Branch) else node


def _append(node, key):
    """Insert a key greater than all present. Only the right spine changes."""
    if node is None:
        return key
    split = (key ^ _last(node)).bit_length() - 1
    if type(node) is int or split > node.bit:
        return _Branch(node, key, split)
    node.right = _append(node.right, key)
    node.refresh()
    return node


def _drop(node, key):
    """Remove a present key and suppress any one-child branch."""
    if type(node) is int:
        if node != key:
            raise AssertionError("bad live serial index")
        return None
    if key <= _last(node.left):
        node.left = _drop(node.left, key)
        if node.left is None:
            return node.right
    else:
        node.right = _drop(node.right, key)
        if node.right is None:
            return node.left
    node.refresh()
    return node


def _newer(node, key):
    """Number of live serials strictly greater than key."""
    total = 0
    while isinstance(node, _Branch):
        if key < _last(node.left):
            total += _size(node.right)
            node = node.left
        else:
            node = node.right
    return total + int(node is not None and node > key)


def _select(roots, place):
    """One-based rank from newest in a disjoint union, in one radix walk."""
    if len(roots) == 1 and place == 1:
        return _last(roots[0])
    for bit in range(max(map(_last, roots)).bit_length() - 1, -1, -1):
        left, right = [], []
        for node in roots:
            if isinstance(node, _Branch) and node.bit == bit:
                left.append(node.left)
                right.append(node.right)
            elif _last(node) >> bit & 1:
                right.append(node)
            else:
                left.append(node)
        newer = sum(map(_size, right))
        if newer >= place:
            roots = right
        else:
            roots = left
            place -= newer
        if len(roots) == 1 and type(roots[0]) is int:
            return roots[0]
    raise AssertionError("bad selection rank")


class Span(NamedTuple):
    first: int
    last: int
    serial: int


class Shelves:
    """A finite range 0..limit, all stores initially empty.

    offer, serve and recall return the *least* capacity with that change,
    or None if no store changed. Test with 'is None', never by comparing
    serials to thresholds. O(log limit) Fenwick buckets per operation.
    """
    __slots__ = ("_limit", "_last", "_live", "_stock", "_ids")

    def __init__(self, limit):
        self._limit = integer("maximum capacity", limit, 1, (1 << 32) - 1)
        self._last = 0
        self._live = {}     # active serial -> immutable admission threshold
        self._stock = {}    # Fenwick sums of s(k) - s(k-1)
        self._ids = {}      # same rank intervals, live serials by admission

    @property
    def limit(self):
        return self._limit

    def _change(self, serial, admitted, rank, delta):
        # Two different point updates. The rank affected by a withdrawal or
        # recall need not be the one which first admitted this offer.
        while rank <= self.limit:
            value = self._stock.get(rank, 0) + delta
            if value:
                self._stock[rank] = value
            else:
                del self._stock[rank]
            rank += rank & -rank
        edit = _append if delta == 1 else _drop
        while admitted <= self.limit:
            row = edit(self._ids.get(admitted), serial)
            if row is None:
                del self._ids[admitted]
            else:
                self._ids[admitted] = row
            admitted += admitted & -admitted

    def _first(self, before=None, *, vacancy=False):
        """First nonempty, first vacancy, or first with an ID <= before.

        s(k) minus the number of newer admissions need not be monotone.
        Its positivity *is* monotone. Binary lifting needs only this sign.
        """
        end = total = 0
        bit = 1 << (self.limit.bit_length() - 1)
        while bit:
            nxt = end + bit
            if nxt <= self.limit:
                count = total + self._stock.get(nxt, 0)
                if before is not None:
                    count -= _newer(self._ids.get(nxt), before)
                skip = count == nxt if vacancy else count <= 0
                if skip:
                    end, total = nxt, count
            bit >>= 1
        return end + 1 if end < self.limit else None

    def offer(self, serial):
        """A new unit, accepted independently wherever there is room."""
        integer("new serial", serial, self._last + 1, SERIAL_MAX)
        self._last = serial
        rank = self._first(vacancy=True)
        if rank is not None:
            self._live[serial] = rank
            self._change(serial, rank, rank, 1)
        return rank

    def serve(self):
        """Take the oldest available unit from each nonempty store."""
        rank = self._first()
        if rank is not None:
            serial = self.item(self.limit)
            self._change(serial, self._live.pop(serial), rank, -1)
        return rank

    def retained(self, serial):
        """Smallest store still holding this serial, without changing it."""
        integer("existing serial range", serial, 1, self._last)
        admitted = self._live.get(serial)
        return None if admitted is None else max(admitted, self._first(serial))

    def recall(self, serial):
        """Retire this serial everywhere it is still held, in any order."""
        rank = self.retained(serial)
        if rank is not None:
            self._change(serial, self._live.pop(serial), rank, -1)
        return rank

    def stock(self, capacity):
        k = integer("capacity", capacity, 0, self.limit)
        total = 0
        while k:
            total += self._stock.get(k, 0)
            k &= k - 1
        return total

    def item(self, capacity, index=0):
        """Zero-based index in 0..limit. Return None past the stored items."""
        count = self.stock(capacity)
        if integer("index", index, 0, self.limit) >= count:
            return None
        roots = []
        while capacity:
            root = self._ids.get(capacity)
            if root is not None:
                roots.append(root)
            capacity &= capacity - 1
        return _select(roots, count - index)

    def heads(self):
        """Group all nonempty sizes by the offer the next order would take."""
        first = self._first()
        while first is not None:
            serial = self.item(first)
            older = self._first(serial - 1)
            yield Span(first, self.limit if older is None else older - 1, serial)
            first = older
